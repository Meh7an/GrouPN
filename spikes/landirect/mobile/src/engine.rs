//! The agent on Android's parts, served by the agent's own [`AgentService`] as the desktop apps
//! are, without its RPC server: the saved state in the app's private folder, the sync with the
//! companion, peers, services, addresses and rules.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, atomic::AtomicU64},
    time::Duration,
};

use agent::{
    Agent, AgentHandle, AgentService, Parts, Resumed, Scoped, Settings, apps::AppRuleSupport,
    diagnostics::DiagnosticsSources, parts::SystemClock, relay_events, relay_network_changes,
    relay_router_events, resume::Left, store::Store,
};
use router::Limits;
use shared::{
    AdapterEnforcement, AppEnforcement, AppPlatform, AppRule, Exit, HostNumber, Profile,
    RoutingRule, RuleImport, RuleListKind, RuleLists, api::AddressChangeRequest,
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use tracing::warn;
use transport::Client;

use crate::{
    CoreError, DiagnosticsReport, Host, PhysicalNetwork, RulesImport, SkippedRule, Status,
    StatusListener,
    direct::{Config as DirectConfig, Direct},
    directory::{
        Level, LocalServiceRecord, PeerRecord, RuleList, RuleRecord, ServiceList, ServiceProtocol,
        ServiceRecord, parse_rule,
    },
    exit::{Dispatch, Matcher, Way},
    logging,
    platform::{AndroidPlatform, Physical, Protector},
    second::{self, Config as SecondConfig, Second},
    transport::{AndroidProbe, ProtectedTransport},
    tun::{AppLists, Tun},
    wireguard::GotaTun,
};

/// The phone's stack: 128 KiB each way and 512 flows, 128 MiB at worst. Its flows face apps
/// over the TUN, a sub-millisecond path, so the smaller window costs little throughput.
const PHONE_LIMITS: Limits = Limits {
    tcp_buffer: 128 * 1024,
    max_flows: 512,
    ..Limits::DESKTOP
};
const EVENT_QUEUE: usize = 16;
/// How long the agent may take to take the tunnel down at shutdown.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// The running agent, the service over it, and the sync that keeps it current.
pub struct Engine {
    handle: RwLock<Option<AgentHandle>>,
    service: RwLock<Option<AgentService>>,
    sync: Mutex<Option<Scoped>>,
    running: Mutex<Option<JoinHandle<()>>>,
    physical: Arc<Physical>,
    tun: Arc<Tun>,
    second_config: Option<SecondConfig>,
    second_client: Client,
    second: tokio::sync::Mutex<Option<Second>>,
    protector: Arc<Protector>,
    direct_config: Option<DirectConfig>,
    direct: tokio::sync::Mutex<Option<Direct>>,
}

impl Engine {
    /// Builds the parts, starts the agent off, gives it the saved profile and rules, and starts
    /// the sync, which waits until the overlay is up.
    ///
    /// # Errors
    /// Returns why the TUN's reader could not start or the saved state could not be read.
    pub async fn start(state_dir: PathBuf, host: Arc<dyn Host>) -> Result<Self, CoreError> {
        let protector = Arc::new(Protector::new(Arc::clone(&host)));
        let tun = Tun::new(host)?;
        let physical = Arc::new(Physical::default());
        let (transport_events, transport_received) = mpsc::channel(EVENT_QUEUE);
        let client = Client::new(Some(transport_events));
        let (router_events, router_received) = mpsc::channel(EVENT_QUEUE);
        let platform = AndroidPlatform::new(
            Arc::clone(&tun),
            Arc::clone(&protector),
            Arc::clone(&physical),
        );
        let direct_config = DirectConfig::read(&state_dir);
        let second_config = SecondConfig::read(&state_dir);
        let second_client = Client::new(None);
        second::protect(&second_client, Arc::clone(&protector));
        let rules = second_config.as_ref().map_or_else(Vec::new, |config| {
            config
                .via
                .iter()
                .map(|rule| (Matcher::parse(rule), 1))
                .collect()
        });
        let ways = vec![
            Way {
                name: "agent".to_owned(),
                client: client.clone(),
                flows: AtomicU64::new(0),
            },
            Way {
                name: "second".to_owned(),
                client: second_client.clone(),
                flows: AtomicU64::new(0),
            },
        ];
        let router = router::Router::new(platform, Dispatch::new(ways, rules, 0), router_events)
            .with_limits(PHONE_LIMITS);
        let network_changes = router.physical_changes();
        let settings = Settings {
            apps: AppRuleSupport {
                platform: AppPlatform::Linux,
                enforcement: AppEnforcement::Exact,
                needs_capture: false,
            },
            adapter_enforcement: AdapterEnforcement::NotYet,
            ..Settings::default()
        };
        let (agent, handle) = Agent::new(
            Parts {
                transport: ProtectedTransport::new(client, Arc::clone(&protector)),
                router,
                tunnel: GotaTun::new(Arc::clone(&tun), settings.frame_listen),
                probe: AndroidProbe,
                clock: SystemClock,
            },
            settings,
        );
        tun.report_loss_to(handle.signals());
        let running = tokio::spawn(agent.run());
        tokio::spawn(relay_events(transport_received, handle.signals()));
        tokio::spawn(relay_router_events(router_received, handle.signals()));
        tokio::spawn(relay_network_changes(network_changes, handle.signals()));

        let store = Store::in_dir(&state_dir);
        let saved = store.load()?;
        if let Err(error) = tun.set_apps(app_lists(&saved.rules)) {
            warn!(%error, "the saved application lists were refused");
        }
        let resumed = Resumed {
            peers: saved.listed_peers(),
            profile: saved.profile.clone(),
            hub: saved.hub.clone(),
            others: saved.profiles.clone(),
            selection: saved.selection.unwrap_or(shared::Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            rules: {
                let mut rules = saved.rules.clone();
                if let Some(config) = &second_config {
                    config.add_rules(&mut rules);
                }
                rules
            },
            adapter_rules: saved.adapter_rules.clone(),
            adapter_exceptions: saved.adapter_exceptions.clone(),
            connect: false,
            left: Left::default(),
            known: saved.known(),
        };
        if let Err(error) = handle.resume(resumed).await {
            warn!(%error, "the saved state was refused");
        }
        let has_profile = saved.profile.is_some();
        let service = AgentService::embedded(handle.clone(), store, saved).with_diagnostics(
            DiagnosticsSources {
                log_ring: logging::ring().clone(),
                child_logs: Vec::new(),
            },
        );
        if !has_profile {
            import_first(&service, &state_dir).await;
        }
        let sync = service.spawn_sync();
        Ok(Self {
            handle: RwLock::new(Some(handle)),
            service: RwLock::new(Some(service)),
            sync: Mutex::new(Some(sync)),
            running: Mutex::new(Some(running)),
            physical,
            tun,
            second_config,
            second_client,
            second: tokio::sync::Mutex::new(None),
            protector,
            direct_config,
            direct: tokio::sync::Mutex::new(None),
        })
    }

    pub async fn import(
        &self,
        bundle: &[u8],
        selection: shared::Selection,
    ) -> Result<(), CoreError> {
        let profile = crate::bundle::phone_profile(bundle)?;
        Ok(self.service()?.replace_profile(profile, selection).await?)
    }

    pub async fn connect(&self, selection: Option<shared::Selection>) -> Result<(), CoreError> {
        self.service()?.connect_with(selection).await?;
        self.start_second().await;
        self.start_direct().await;
        Ok(())
    }

    pub async fn disconnect(&self) -> Result<(), CoreError> {
        self.stop_direct().await;
        self.stop_second().await;
        self.service()?.disconnect_now().await?;
        Ok(())
    }

    async fn start_second(&self) {
        let Some(config) = &self.second_config else {
            return;
        };
        let mut second = self.second.lock().await;
        if second.is_some() {
            return;
        }
        match Second::start(config, self.second_client.clone(), &self.tun).await {
            Ok(started) => *second = Some(started),
            Err(error) => warn!(%error, "the second hub did not start"),
        }
    }

    async fn stop_second(&self) {
        let second = self.second.lock().await.take();
        if let Some(second) = second {
            second.stop(&self.tun).await;
        }
    }

    async fn start_direct(&self) {
        let Some(config) = &self.direct_config else {
            return;
        };
        let mut direct = self.direct.lock().await;
        if direct.is_some() {
            return;
        }
        match Direct::start(config, Arc::clone(&self.protector), &self.tun).await {
            Ok(started) => *direct = Some(started),
            Err(error) => warn!(%error, "the direct link did not start"),
        }
    }

    async fn stop_direct(&self) {
        let direct = self.direct.lock().await.take();
        if let Some(direct) = direct {
            direct.stop(&self.tun).await;
        }
    }

    pub async fn select(&self, selection: shared::Selection) -> Result<(), CoreError> {
        self.service()?
            .change_selection(|current| *current = selection)
            .await?;
        Ok(())
    }

    pub async fn rules(&self) -> Result<Vec<RuleRecord>, CoreError> {
        Ok(records(&self.service()?.rule_lists().await))
    }

    pub async fn rules_file(&self) -> Result<String, CoreError> {
        Ok(self.service()?.rules_file().await)
    }

    /// Adds a domain, address or range rule; applications go through [`Engine::set_apps`].
    pub async fn add_rule(
        &self,
        list: RuleList,
        value: &str,
        subdomains: bool,
    ) -> Result<(), CoreError> {
        let rule = parse_rule(value, subdomains, false)?;
        let result = self
            .service()?
            .edit_rules(|rules| Ok(rules.add(list.into(), rule)?))
            .await;
        self.follow_apps().await;
        Ok(result?)
    }

    /// Removes the rule `record` names from whichever list holds it.
    pub async fn remove_rule(&self, record: &RuleRecord) -> Result<(), CoreError> {
        let rule = record.rule()?;
        let removed = self
            .service()?
            .edit_rules(|rules| Ok(rules.remove(&rule)))
            .await;
        self.follow_apps().await;
        match removed? {
            Some(_) => Ok(()),
            None => Err(CoreError::Invalid {
                reason: format!("no list holds {rule}"),
            }),
        }
    }

    /// Makes `packages` the only application rules, all in `list`: VpnService takes one list,
    /// so the other list's applications go.
    pub async fn set_apps(&self, list: RuleList, packages: &[String]) -> Result<(), CoreError> {
        let rules = packages
            .iter()
            .map(|package| parse_rule(package, false, true))
            .collect::<Result<Vec<_>, _>>()?;
        let result = self
            .service()?
            .edit_rules(|lists| {
                remove_apps(lists, RuleListKind::Always);
                remove_apps(lists, RuleListKind::Never);
                for rule in rules {
                    lists.add(list.into(), rule)?;
                }
                Ok(())
            })
            .await;
        self.follow_apps().await;
        Ok(result?)
    }

    /// Adds a rules file's rules to the lists. Where the file leaves applications in both lists,
    /// the *never* ones are skipped: VpnService takes one list.
    pub async fn import_rules(&self, content: &[u8]) -> Result<RulesImport, CoreError> {
        let result = self
            .service()?
            .edit_rules(|rules| {
                let import = rules.import(content);
                let dropped = if has_apps(rules, RuleListKind::Always) {
                    remove_apps(rules, RuleListKind::Never)
                } else {
                    Vec::new()
                };
                Ok((import, dropped))
            })
            .await;
        self.follow_apps().await;
        let (import, dropped) = result?;
        Ok(rules_import(import, &dropped, content))
    }

    /// The other peers; this phone has its own place on the Status tab.
    pub async fn peers(&self) -> Result<Vec<PeerRecord>, CoreError> {
        let service = self.service()?;
        let me = service.own_name().await;
        let peers = service.peers().await?;
        Ok(peers
            .peers
            .iter()
            .filter(|status| Some(status.peer.name()) != me.as_ref())
            .map(PeerRecord::from)
            .collect())
    }

    /// The other peers' services; this phone's own come from [`Engine::local_services`].
    pub async fn services(&self) -> Result<ServiceList, CoreError> {
        let service = self.service()?;
        let me = service.own_name().await;
        let (views, as_of) = service.services().await?;
        Ok(ServiceList {
            services: views
                .iter()
                .filter(|view| Some(&view.entry.peer) != me.as_ref())
                .map(ServiceRecord::from)
                .collect(),
            as_of: as_of.map(shared::Timestamp::unix_seconds),
        })
    }

    pub async fn set_service_level(
        &self,
        peer: &str,
        protocol: ServiceProtocol,
        port: u16,
        level: Option<Level>,
    ) -> Result<(), CoreError> {
        let peer = peer.parse().map_err(invalid)?;
        let port = std::num::NonZeroU16::new(port).ok_or_else(|| CoreError::Invalid {
            reason: "the port must be 1 to 65535".to_owned(),
        })?;
        self.service()?
            .set_level_for(peer, protocol.into(), port, level.map(Into::into))
            .await?;
        Ok(())
    }

    pub async fn local_services(&self) -> Result<Vec<LocalServiceRecord>, CoreError> {
        let services = self.service()?.local_services().await;
        Ok(services.iter().map(LocalServiceRecord::from).collect())
    }

    pub async fn set_local_services(
        &self,
        records: Vec<LocalServiceRecord>,
    ) -> Result<Vec<LocalServiceRecord>, CoreError> {
        let services = records
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, CoreError>>()?;
        let saved = self.service()?.replace_local_services(services).await?;
        Ok(saved.iter().map(LocalServiceRecord::from).collect())
    }

    pub async fn free_addresses(&self) -> Result<Vec<u32>, CoreError> {
        let free = self.service()?.free_addresses().await?;
        Ok(free
            .hosts
            .iter()
            .map(|host| u32::from(host.get()))
            .collect())
    }

    /// Moves this phone to `10.66.0.<host>` and returns its new address.
    pub async fn request_address(&self, host: u32) -> Result<String, CoreError> {
        let host = u8::try_from(host)
            .map_err(invalid)
            .and_then(|host| HostNumber::new(host).map_err(invalid))?;
        let request = AddressChangeRequest { host };
        let lease = self.service()?.move_to_address(&request).await?;
        Ok(lease.address(shared::Overlay::DEFAULT).to_string())
    }

    pub async fn diagnostics(&self, client: &str) -> Result<DiagnosticsReport, CoreError> {
        let report = self.service()?.diagnostics_report(client).await;
        Ok(DiagnosticsReport {
            file_name: report.file_name,
            text: report.text,
        })
    }

    pub fn set_network(&self, network: Option<&PhysicalNetwork>) -> Result<(), CoreError> {
        self.physical
            .set(network)
            .map_err(|reason| CoreError::Invalid { reason })
    }

    pub fn status(&self) -> Status {
        self.handle().map_or_else(
            |_| Status::stopped(),
            |handle| Status::from(&*handle.status().borrow()),
        )
    }

    /// Sends the status to `listener` now and at each change, until the agent stops.
    pub fn watch(
        &self,
        listener: Arc<dyn StatusListener>,
    ) -> impl Future<Output = ()> + Send + 'static {
        let status = self.handle().ok().map(|handle| handle.status());
        async move {
            let Some(mut status) = status else {
                return;
            };
            loop {
                let now = Status::from(&*status.borrow_and_update());
                listener.on_status(now);
                if status.changed().await.is_err() {
                    return;
                }
            }
        }
    }

    /// Stops the sync, disconnects (leaving the saved choice to connect as it was: the app
    /// decides at the next start), then drops every handle so the agent takes its parts down and
    /// stops.
    pub async fn shutdown(&self) {
        self.stop_second().await;
        drop(lock(&self.sync).take());
        let service = self
            .service
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let handle = self
            .handle
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(handle) = handle else {
            return;
        };
        drop(service);
        if let Err(error) = handle.disconnect().await {
            warn!(%error, "disconnecting at shutdown failed");
        }
        drop(handle);
        let running = lock(&self.running).take();
        if let Some(running) = running
            && timeout(STOP_WAIT, running).await.is_err()
        {
            warn!("the agent did not stop within {STOP_WAIT:?}");
        }
    }

    /// Gives the interface the application lists the saved rules hold now.
    async fn follow_apps(&self) {
        let Ok(service) = self.service() else {
            return;
        };
        let lists = app_lists(&service.rule_lists().await);
        if let Err(error) = self.tun.set_apps(lists) {
            warn!(%error, "the interface with the new application lists was refused");
        }
    }

    fn handle(&self) -> Result<AgentHandle, CoreError> {
        self.handle
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(shut_down)
    }

    fn service(&self) -> Result<AgentService, CoreError> {
        self.service
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(shut_down)
    }
}

fn shut_down() -> CoreError {
    CoreError::Failed {
        reason: "the core was shut down".to_owned(),
    }
}

fn invalid(error: impl std::fmt::Display) -> CoreError {
    CoreError::Invalid {
        reason: error.to_string(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Imports `multihub/first.groupn` as the agent's profile, in Full, so the lab needs no taps.
async fn import_first(service: &AgentService, state_dir: &std::path::Path) {
    let Ok(bundle) = std::fs::read(state_dir.join("multihub").join("first.groupn")) else {
        return;
    };
    let selection = shared::Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };
    match crate::bundle::phone_profile(&bundle) {
        Ok(profile) => {
            if let Err(error) = service.replace_profile(profile, selection).await {
                warn!(?error, "importing the first hub failed");
            }
        }
        Err(error) => warn!(%error, "the first hub's bundle was refused"),
    }
}

fn records(rules: &RuleLists) -> Vec<RuleRecord> {
    [RuleListKind::Always, RuleListKind::Never]
        .into_iter()
        .flat_map(|kind| {
            rules
                .list(kind)
                .iter()
                .map(move |rule| RuleRecord::new(kind, rule))
        })
        .collect()
}

fn apps_of(rules: &RuleLists, kind: RuleListKind) -> Vec<&AppRule> {
    rules
        .list(kind)
        .iter()
        .filter_map(|rule| match rule {
            RoutingRule::App(app) => Some(app),
            _ => None,
        })
        .collect()
}

fn has_apps(rules: &RuleLists, kind: RuleListKind) -> bool {
    !apps_of(rules, kind).is_empty()
}

/// Removes every application rule of `kind`'s list, and returns their package names.
fn remove_apps(rules: &mut RuleLists, kind: RuleListKind) -> Vec<String> {
    let apps: Vec<RoutingRule> = apps_of(rules, kind)
        .into_iter()
        .map(|app| RoutingRule::App(app.clone()))
        .collect();
    for app in &apps {
        rules.remove(app);
    }
    apps.iter()
        .filter_map(|rule| match rule {
            RoutingRule::App(app) => Some(app.id().to_string()),
            _ => None,
        })
        .collect()
}

/// The packages VpnService takes or leaves for `rules`.
fn app_lists(rules: &RuleLists) -> AppLists {
    let ids = |kind| {
        apps_of(rules, kind)
            .into_iter()
            .map(|app| app.id().to_string())
            .collect()
    };
    AppLists {
        allowed: ids(RuleListKind::Always),
        disallowed: ids(RuleListKind::Never),
    }
}

/// What an import took, with the *never* applications it dropped reported at their lines.
fn rules_import(import: RuleImport, dropped: &[String], content: &[u8]) -> RulesImport {
    let text = String::from_utf8_lossy(content);
    let mut skipped: Vec<SkippedRule> = import
        .skipped
        .into_iter()
        .map(|line| SkippedRule {
            line: line.line,
            text: line.text,
            reason: format!("{:?}", line.reason),
        })
        .collect();
    for package in dropped {
        let wanted = format!("{}{package}", shared::APP_RULE_PREFIX);
        let line = text
            .lines()
            .position(|line| line.split('#').next().unwrap_or("").trim() == wanted)
            .and_then(|index| u32::try_from(index + 1).ok())
            .unwrap_or(0);
        skipped.push(SkippedRule {
            line,
            text: wanted,
            reason: "OneAppList".to_owned(),
        });
    }
    skipped.sort_by_key(|rule| rule.line);
    let never_dropped = u32::try_from(dropped.len()).unwrap_or(u32::MAX);
    RulesImport {
        always: import.added.always,
        never: import.added.never.saturating_sub(never_dropped),
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, PhoneApp, ServerEndpoint, bundle::BundleFile,
    };

    use super::*;
    use crate::{
        LogLevel, TunRequest,
        bundle::{BundleKind, preview_bundle},
    };

    /// A GrouPN phone's bundle with the REALITY exit only, as in the agent's tests.
    fn phone_bundle() -> Vec<u8> {
        bundle_for(PhoneApp::Groupn)
    }

    fn bundle_for(app: PhoneApp) -> Vec<u8> {
        let host = |number| HostNumber::new(number).unwrap();
        let peer = Peer::new(
            "phone-03".parse().unwrap(),
            DeviceKind::App,
            host(13),
            vec![],
        )
        .unwrap()
        .with_phone_app(app);
        let profile = ClientProfile {
            peer,
            wg_private_key: format!("{}d3c=", "d3d3".repeat(10)).parse().unwrap(),
            vless_uuid: "22222222-2222-4222-8222-222222222222".parse().unwrap(),
            server: ServerEndpoint {
                address: Ipv4Addr::new(198, 51, 100, 10),
                reality_sni: "www.example.com".parse().unwrap(),
                reality_public_key: format!("{}IiI", "IiIi".repeat(10)).parse().unwrap(),
                short_id: "0123456789abcdef".parse().unwrap(),
                wg_public_key: format!("{}REQ=", "RERE".repeat(10)).parse().unwrap(),
                reality_port: 443,
            },
            cdn: None,
            lan_routes: vec!["10.66.0.0/24".parse().unwrap()],
            app_hosts: vec![host(13)],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: shared::Overlay::DEFAULT,
        };
        BundleFile::new(profile).to_json().unwrap().into_bytes()
    }

    /// An app that protects every socket and never establishes an interface: nothing here
    /// connects.
    struct NoTun;

    impl Host for NoTun {
        fn protect(&self, _fd: i32) -> bool {
            true
        }

        fn open_tun(&self, _request: TunRequest) -> i32 {
            -1
        }

        fn log(&self, _level: LogLevel, _target: String, _message: String) {}
    }

    fn lan_over_reality() -> shared::Selection {
        shared::Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        }
    }

    async fn started(state: &tempfile::TempDir) -> Engine {
        Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_bundle_and_rules_are_kept_across_a_restart() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        engine
            .import(&phone_bundle(), lan_over_reality())
            .await
            .unwrap();
        let import = engine
            .import_rules(b"[never]\nexample.com\nnot a rule\n")
            .await
            .unwrap();
        let address = engine.status().address;
        engine.shutdown().await;

        assert_eq!((import.always, import.never), (0, 1));
        assert_eq!(import.skipped.len(), 1);
        assert!(address.is_some());
        let again = started(&state).await;
        let status = again.status();
        assert_eq!(status.address, address);
        assert_eq!(status.selection, Some(lan_over_reality().into()));
        assert!(again.rules_file().await.unwrap().contains("example.com"));
        again.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_domain_rules_are_added_listed_and_removed() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        engine
            .add_rule(RuleList::Always, "example.com", true)
            .await
            .unwrap();
        engine
            .add_rule(RuleList::Never, "203.0.113.7", false)
            .await
            .unwrap();
        let twice = engine.add_rule(RuleList::Never, "example.com", true).await;
        let listed = engine.rules().await.unwrap();
        engine.remove_rule(&listed[0]).await.unwrap();
        let after = engine.rules().await.unwrap();
        engine.shutdown().await;

        assert!(twice.is_err());
        assert_eq!(listed.len(), 2);
        assert_eq!(
            (
                listed[0].list,
                listed[0].value.as_str(),
                listed[0].subdomains
            ),
            (RuleList::Always, "example.com", true)
        );
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].value, "203.0.113.7");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_apps_live_in_one_list_at_a_time() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;
        let packages = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };

        engine
            .set_apps(
                RuleList::Never,
                &packages(&["com.discord", "com.example.bank"]),
            )
            .await
            .unwrap();
        engine
            .set_apps(RuleList::Always, &packages(&["org.mozilla.firefox"]))
            .await
            .unwrap();
        let rules = engine.rules().await.unwrap();
        let lists = app_lists(&engine.service().unwrap().rule_lists().await);
        engine.shutdown().await;

        assert_eq!(rules.len(), 1);
        assert!(rules[0].app);
        assert_eq!(rules[0].list, RuleList::Always);
        assert_eq!(lists.allowed, ["org.mozilla.firefox"]);
        assert!(lists.disallowed.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_import_with_apps_in_both_lists_keeps_the_always_ones() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        let import = engine
            .import_rules(
                b"[always]\napp:org.mozilla.firefox\n[never]\napp:com.discord\nexample.com\n",
            )
            .await
            .unwrap();
        let rules = engine.rules().await.unwrap();
        engine.shutdown().await;

        assert_eq!((import.always, import.never), (1, 1));
        assert_eq!(import.skipped.len(), 1);
        assert_eq!(
            (import.skipped[0].line, import.skipped[0].text.as_str()),
            (4, "app:com.discord")
        );
        assert_eq!(rules.iter().filter(|rule| rule.app).count(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_server_calls_while_off_are_offline_and_local_services_are_kept() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;
        engine
            .import(&phone_bundle(), lan_over_reality())
            .await
            .unwrap();

        let peers = engine.peers().await;
        let free = engine.free_addresses().await;
        let services = engine.services().await.unwrap();
        let saved = engine
            .set_local_services(vec![LocalServiceRecord {
                name: "Phone file share".to_owned(),
                protocol: ServiceProtocol::Tcp,
                port: 8080,
                level: Level::Lan,
                announced: true,
            }])
            .await
            .unwrap();
        let listed = engine.local_services().await.unwrap();
        engine.shutdown().await;

        assert!(matches!(peers, Err(CoreError::Offline { .. })));
        assert!(matches!(free, Err(CoreError::Offline { .. })));
        assert!(services.services.is_empty());
        assert_eq!(saved, listed);
        assert_eq!(listed[0].port, 8080);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_bytes_that_are_not_a_bundle_are_invalid() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        let refused = engine.import(b"{}", lan_over_reality()).await;

        assert!(matches!(refused, Err(CoreError::Invalid { .. })));
        engine.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_a_sing_box_phones_bundle_is_previewed_and_refused() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;
        let sing_box = bundle_for(PhoneApp::SingBox);

        let preview = preview_bundle(sing_box.clone()).unwrap();
        let refused = engine.import(&sing_box, lan_over_reality()).await;

        assert_eq!(preview.kind, BundleKind::SingBoxPhone);
        assert_eq!(preview.name, "phone-03");
        assert_eq!(preview.address, "10.66.0.13");
        assert_eq!(preview.exits, [crate::ExitRoute::Reality]);
        assert!(matches!(refused, Err(CoreError::Invalid { .. })));
        assert_eq!(
            preview_bundle(phone_bundle()).unwrap().kind,
            BundleKind::GroupnPhone
        );
        assert!(preview_bundle(b"not json".to_vec()).is_err());
        engine.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_a_core_shut_down_refuses_calls_and_reports_off() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        engine.shutdown().await;

        assert!(matches!(
            engine.disconnect().await,
            Err(CoreError::Failed { .. })
        ));
        assert_eq!(engine.status(), Status::stopped());
    }
}
