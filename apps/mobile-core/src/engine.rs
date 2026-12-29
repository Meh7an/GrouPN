//! The agent on the phone's parts, served by the agent's own [`AgentService`] as the desktop apps
//! are, without its RPC server: the saved state in the app's private folder, the sync with the
//! companion, peers, services, addresses and rules.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
    time::Duration,
};

use agent::{
    Agent, AgentHandle, AgentService, Parts, Resumed, Scoped, Settings, VpnExit,
    apps::AppRuleSupport,
    companion::Companion,
    diagnostics::DiagnosticsSources,
    parts::SystemClock,
    relay_events, relay_network_changes, relay_router_events,
    resume::Left,
    store::{Imported, Saved, Store},
};
use router::{Limits, socket2::SockRef};
use shared::{
    AdapterEnforcement, AppEnforcement, AppPlatform, AppRule, Exit, HostNumber, Profile, ProfileId,
    RoutingRule, RuleImport, RuleListKind, RuleLists, api::AddressChangeRequest,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::timeout,
};
use tracing::warn;
use transport::Client;

use crate::{
    CoreError, DiagnosticsReport, Host, HubsLeftOn, PhysicalNetwork, RulesImport, SkippedRule,
    Status, StatusListener,
    bundle::{HubImport, HubPreview},
    devices::DeviceListRecord,
    direct::while_in_use,
    directory::{
        Level, LocalServiceRecord, PeerRecord, RuleList, RuleRecord, ServiceList, ServiceProtocol,
        ServiceRecord, parse_rule,
    },
    logging,
    names::PeerNameList,
    platform::{Inside, PhonePlatform, Physical, Protector},
    transport::{PhoneProbe, ProtectedTransport},
    tun::{AppLists, Tun},
    wireguard::GotaTun,
};

/// An Android phone's flows: 128 KiB each way and 512 of them. They face apps over the TUN, a
/// sub-millisecond path, so the smaller window costs little throughput. At worst, with nobody
/// reading any of them, they take over 1 GiB.
const ANDROID_LIMITS: Limits = Limits {
    tcp_buffer: 128 * 1024,
    max_flows: 512,
    ..Limits::DESKTOP
};

/// An iPhone's flows. iOS ends the extension at 50 MiB, and at rest the core takes about 5. Beside
/// what is counted here, a flow holds its transport's buffers: 128 stalled downloads with 64 KiB
/// buffers and reads took 48 MiB on an iPhone 15 Pro Max (v0.3 M7.3). Apple's allocator gives 48 KiB
/// for 32, and 28 for 28.
const IOS_LIMITS: Limits = Limits {
    tcp_buffer: 28 * 1024,
    max_flows: 128,
    piece: 12 * 1024,
    pieces: 2,
    max_udp_flows: 64,
    udp_queue: 32,
    spare_packets: 64,
};

const PHONE_LIMITS: Limits = if cfg!(target_os = "ios") {
    IOS_LIMITS
} else {
    ANDROID_LIMITS
};

/// Whether the system lets the VPN take or leave applications. iOS does so on managed devices
/// only.
const TAKES_APPS: bool = !cfg!(target_os = "ios");

const EVENT_QUEUE: usize = 16;
/// How long the agent may take to take the tunnel down at shutdown.
const STOP_WAIT: Duration = Duration::from_secs(10);
/// How long the LAN direct links may take to close before the rest is stopped without them.
const DIRECT_STOP_WAIT: Duration = Duration::from_secs(3);

/// The running agent, the service over it, and the sync that keeps it current.
pub struct Engine {
    handle: RwLock<Option<AgentHandle>>,
    service: RwLock<Option<AgentService>>,
    sync: Mutex<Option<Scoped>>,
    /// Tells the hubs which device this phone is while it has several.
    identity: Mutex<Option<Scoped>>,
    /// The LAN direct path, `None` once stopped.
    direct: Mutex<Option<DirectPath>>,
    screen: watch::Sender<bool>,
    running: Mutex<Option<JoinHandle<()>>>,
    physical: Arc<Physical>,
    tun: Arc<Tun>,
    store: Store,
}

/// The tasks of the LAN direct path.
struct DirectPath {
    /// Tells the hubs where the phone is on its LAN while the phone is in use.
    agreement: Scoped,
    in_use: Scoped,
    /// Keeps the links to the peers the hubs name; it closes them once the agreement ends.
    links: Scoped,
}

impl DirectPath {
    fn start(
        service: &AgentService,
        physical: &Physical,
        screen: watch::Receiver<bool>,
        tunnel: GotaTun,
    ) -> Self {
        let (sender, lans) = watch::channel(Vec::new());
        let in_use = Scoped::spawn(while_in_use(physical.lans(), screen, sender));
        let (agreement, candidates) = service.spawn_direct(lans);
        let links = service.spawn_direct_links(tunnel, physical.paths(), candidates);
        Self {
            agreement,
            in_use,
            links,
        }
    }

    /// Takes every peer back to its hub.
    async fn stop(mut self) {
        drop(self.agreement);
        drop(self.in_use);
        if timeout(DIRECT_STOP_WAIT, self.links.join()).await.is_err() {
            warn!("the LAN direct links did not close within {DIRECT_STOP_WAIT:?}");
        }
    }
}

impl Engine {
    /// [`Engine::run`] with the state in `state_dir`.
    ///
    /// # Errors
    /// As [`Engine::run`], and when the saved state could not be read.
    #[cfg(test)]
    async fn start(state_dir: std::path::PathBuf, host: Arc<dyn Host>) -> Result<Self, CoreError> {
        let store = Store::in_dir(&state_dir);
        let saved = store.load()?;
        Self::run(store, saved, false, host).await
    }

    /// Builds the parts, starts the agent off, gives it the hubs and rules `saved` in `store`,
    /// and starts the sync, which waits until the overlay is up. Every hub stays off, those the
    /// user left on too, until the VpnService runs and calls [`Engine::release_hubs`]. A
    /// `resting` one only changes and saves the state: it dials no hub and asks for no interface.
    ///
    /// # Errors
    /// Returns why the TUN's reader could not start.
    pub async fn run(
        store: Store,
        saved: Saved,
        resting: bool,
        host: Arc<dyn Host>,
    ) -> Result<Self, CoreError> {
        let protector = Arc::new(Protector::new(Arc::clone(&host)));
        let tun = Tun::new(host)?;
        let inside = Arc::new(Inside::new(Arc::clone(&tun)));
        let physical = Arc::new(Physical::default());
        let (transport_events, transport_received) = mpsc::channel(EVENT_QUEUE);
        let client = Client::new(Some(transport_events));
        let (router_events, router_received) = mpsc::channel(EVENT_QUEUE);
        let platform = PhonePlatform::new(
            Arc::clone(&tun),
            Arc::clone(&protector),
            Arc::clone(&inside),
            Arc::clone(&physical),
        );
        let router = router::Router::new(platform, VpnExit::new(client.clone()), router_events)
            .with_limits(PHONE_LIMITS);
        let network_changes = router.physical_changes();
        let settings = Settings {
            apps: AppRuleSupport {
                platform: AppPlatform::Linux,
                enforcement: if TAKES_APPS {
                    AppEnforcement::Exact
                } else {
                    AppEnforcement::NotYet
                },
                needs_capture: false,
            },
            adapter_enforcement: AdapterEnforcement::NotYet,
            resting,
            ..Settings::default()
        };
        let frame_listen = settings.frame_listen;
        let tunnel = || GotaTun::new(Arc::clone(&tun), frame_listen, Arc::clone(&protector));
        let (agent, handle) = Agent::new(
            Parts {
                transport: ProtectedTransport::new(client, Arc::clone(&protector)),
                router,
                tunnel: tunnel(),
                probe: PhoneProbe,
                clock: SystemClock,
            },
            settings,
        );
        tun.report_loss_to(handle.signals());
        let running = tokio::spawn(agent.run());
        tokio::spawn(relay_events(transport_received, handle.signals()));
        tokio::spawn(relay_router_events(router_received, handle.signals()));
        tokio::spawn(relay_network_changes(network_changes, handle.signals()));

        if let Err(error) = tun.set_apps(app_lists(&saved.rules)) {
            warn!(%error, "the saved application lists were refused");
        }
        let resumed = Resumed {
            profile: saved.profile.clone(),
            hub: saved.hub.clone(),
            others: saved.profiles.clone(),
            selection: saved.selection.unwrap_or(shared::Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            rules: saved.rules.clone(),
            adapter_rules: saved.adapter_rules.clone(),
            adapter_exceptions: saved.adapter_exceptions.clone(),
            connect: false,
            left: Left::default(),
            known: saved.known(),
            peers: saved.listed_peers(),
        };
        if let Err(error) = handle.resume(resumed).await {
            warn!(%error, "the saved state was refused");
        }
        handle.hold_profiles(true).await?;
        let service = AgentService::embedded(handle.clone(), store.clone(), saved)
            .with_companion(
                Companion::default().within(move |socket| inside.keep(&SockRef::from(socket))),
            )
            .with_diagnostics(DiagnosticsSources {
                log_ring: logging::ring().clone(),
                child_logs: Vec::new(),
            });
        let sync = service.spawn_sync();
        let identity = service.spawn_identity();
        let screen = watch::Sender::new(true);
        let direct = DirectPath::start(&service, &physical, screen.subscribe(), tunnel());
        Ok(Self {
            handle: RwLock::new(Some(handle)),
            service: RwLock::new(Some(service)),
            sync: Mutex::new(Some(sync)),
            identity: Mutex::new(Some(identity)),
            direct: Mutex::new(Some(direct)),
            screen,
            running: Mutex::new(Some(running)),
            physical,
            tun,
            store,
        })
    }

    /// Whether the last change is on the disk: the agent makes a change it could not save all the
    /// same, and it would be gone at the next start.
    ///
    /// # Errors
    /// [`CoreError::Failed`] with why it is not.
    pub fn check_saved(&self) -> Result<(), CoreError> {
        match self.store.failure() {
            None => Ok(()),
            Some(reason) => Err(CoreError::Failed {
                reason: format!("the change could not be saved: {reason}"),
            }),
        }
    }

    pub async fn import(
        &self,
        bundle: &[u8],
        selection: shared::Selection,
    ) -> Result<(), CoreError> {
        let profile = crate::bundle::phone_profile(bundle)?;
        Ok(self.service()?.replace_profile(profile, selection).await?)
    }

    /// The hub of a GrouPN phone's bundle, without importing it.
    pub async fn preview_hub(&self, bundle: &[u8]) -> Result<HubPreview, CoreError> {
        let profile = crate::bundle::phone_profile(bundle)?;
        let hub = self.service()?.bundle_hub(&profile).await;
        Ok(HubPreview {
            id: hub.id.to_text(),
            name: hub.name.to_string(),
            replaces: hub.replaces,
        })
    }

    /// Adds the hub of a GrouPN phone's bundle beside the others, starting with `selection`, or
    /// replaces the keys and address of one already here, which keeps its own selection and,
    /// unless `name` is given, its name.
    pub async fn import_hub(
        &self,
        bundle: &[u8],
        selection: shared::Selection,
        name: Option<&str>,
    ) -> Result<HubImport, CoreError> {
        let profile = crate::bundle::phone_profile(bundle)?;
        let name = name.map(str::parse).transpose().map_err(invalid)?;
        let service = self.service()?;
        let id = ProfileId::of(&profile);
        let known = service
            .saved_hubs()
            .await
            .into_iter()
            .find(|hub| hub.id() == id);
        let mut selection = known.as_ref().map_or(selection, |hub| hub.selection);
        if !profile.exits().contains(&selection.exit) {
            selection.exit = Exit::Reality;
        }
        let imported = service
            .import_profile(profile.clone(), selection, name)
            .await?;
        Ok(HubImport {
            id: id.to_text(),
            name: service.bundle_hub(&profile).await.name.to_string(),
            selected: matches!(imported, Imported::First | Imported::Selected),
            was_on: known.is_some_and(|hub| hub.connected),
        })
    }

    /// Turns the hub `id` on, as [`Engine::connect`] does for the selected one. While the hubs
    /// are held it only counts as left on.
    pub async fn connect_hub(&self, id: &str) -> Result<(), CoreError> {
        self.service()?.connect_profile(id).await?;
        Ok(())
    }

    pub async fn disconnect_hub(&self, id: &str) -> Result<(), CoreError> {
        self.service()?.disconnect_profile(id).await?;
        Ok(())
    }

    /// Makes the hub `id` the selected one; each stays on or off as it is.
    pub async fn select_hub(&self, id: &str) -> Result<(), CoreError> {
        self.service()?.select_profile(id).await?;
        Ok(())
    }

    pub async fn rename_hub(&self, id: &str, name: &str) -> Result<String, CoreError> {
        let given = self.service()?.rename_profile(id, name).await?;
        Ok(given.to_string())
    }

    pub async fn remove_hub(&self, id: &str) -> Result<(), CoreError> {
        self.service()?.remove_profile(id).await?;
        Ok(())
    }

    /// Turns the hubs off, the selected one too `with_selected`, and keeps which ones the user
    /// left on. Always rules and kept services may keep a narrow VPN up.
    pub async fn hold_hubs(&self, with_selected: bool) -> Result<(), CoreError> {
        let handle = self.handle()?;
        handle.hold_profiles(true).await?;
        if with_selected {
            handle.disconnect().await?;
        }
        Ok(())
    }

    /// Notes that the user left the selected hub on, before [`Engine::connect`] can run.
    pub async fn leave_on(&self) -> Result<(), CoreError> {
        self.service()?.leave_connected().await;
        Ok(())
    }

    /// Brings back the hubs the user left on, but for the selected one, which
    /// [`Engine::connect`] does.
    pub async fn release_hubs(&self) -> Result<(), CoreError> {
        Ok(self.handle()?.hold_profiles(false).await?)
    }

    /// Which hubs the user left on, whether or not they run now.
    pub async fn hubs_left_on(&self) -> Result<HubsLeftOn, CoreError> {
        let hubs = self.service()?.saved_hubs().await;
        let mut on = hubs.iter().map(|hub| hub.connected);
        Ok(HubsLeftOn {
            selected: on.next().unwrap_or(false),
            others: on.any(|connected| connected),
        })
    }

    pub async fn connect(&self, selection: Option<shared::Selection>) -> Result<(), CoreError> {
        self.service()?.connect_with(selection).await?;
        Ok(())
    }

    pub async fn disconnect(&self) -> Result<(), CoreError> {
        self.service()?.disconnect_now().await?;
        Ok(())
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

    /// Adds a domain, address, range or ports rule, an *always* one through the hub `hub` names,
    /// or the selected one for `None`; applications go through [`Engine::set_apps`].
    pub async fn add_rule(
        &self,
        list: RuleList,
        value: &str,
        subdomains: bool,
        hub: Option<&str>,
    ) -> Result<(), CoreError> {
        let rule = parse_rule(value, subdomains, false)?;
        let via = self.rule_hub(list, hub, None).await?;
        let result = self
            .service()?
            .edit_rules(|rules| {
                rules.add(list.into(), rule.clone())?;
                rules.set_via(&rule, via);
                Ok(())
            })
            .await;
        self.follow_apps().await;
        Ok(result?)
    }

    /// Makes the rule `record` names the one the other arguments say, as
    /// [`Engine::add_rule`] takes them, in its place when it stays in its list.
    pub async fn update_rule(
        &self,
        record: &RuleRecord,
        list: RuleList,
        value: &str,
        subdomains: bool,
        hub: Option<&str>,
    ) -> Result<(), CoreError> {
        let old = record.rule()?;
        let new = parse_rule(value, subdomains, false)?;
        let via = self.rule_hub(list, hub, record.hub.as_deref()).await?;
        let replaced = self
            .service()?
            .edit_rules(|rules| {
                let replaced = rules
                    .replace(&old, list.into(), new.clone())
                    .transpose()?
                    .is_some();
                rules.set_via(&new, via);
                Ok(replaced)
            })
            .await;
        self.follow_apps().await;
        if replaced? {
            Ok(())
        } else {
            Err(no_rule(&old))
        }
    }

    /// The hub a rule on `list` is asked to go through. `kept` is the one it went through
    /// before, which may be a hub this phone no longer has: the rule waits for it.
    async fn rule_hub(
        &self,
        list: RuleList,
        hub: Option<&str>,
        kept: Option<&str>,
    ) -> Result<Option<ProfileId>, CoreError> {
        let Some(id) = hub else {
            return Ok(None);
        };
        if list == RuleList::Never {
            return Err(CoreError::Invalid {
                reason: "a never rule goes direct, through no hub".to_owned(),
            });
        }
        let hub: ProfileId = id.parse().map_err(invalid)?;
        let hubs = self.service()?.saved_hubs().await;
        if kept != Some(id) && !hubs.iter().any(|known| known.id() == hub) {
            return Err(CoreError::Invalid {
                reason: "this phone does not have that hub".to_owned(),
            });
        }
        Ok(Some(hub))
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
            None => Err(no_rule(&rule)),
        }
    }

    /// Makes `packages` the only application rules, all in `list`: VpnService takes one list,
    /// so the other list's applications go.
    pub async fn set_apps(&self, list: RuleList, packages: &[String]) -> Result<(), CoreError> {
        if !TAKES_APPS {
            return Err(CoreError::Invalid {
                reason: "iOS lets no app choose which applications use its VPN".to_owned(),
            });
        }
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
    /// the *never* ones are skipped: VpnService takes one list. An application under a hub's
    /// section is kept without the hub, which VpnService cannot tell apart. iOS takes none, so all
    /// of them are skipped there.
    pub async fn import_rules(&self, content: &[u8]) -> Result<RulesImport, CoreError> {
        let service = self.service()?;
        let names = service
            .saved_hubs()
            .await
            .into_iter()
            .map(|hub| (hub.id(), hub.name))
            .collect();
        let result = service
            .edit_rules(|rules| {
                let import = rules.import_with(content, &names);
                let dropped = drop_apps(rules, TAKES_APPS);
                let unhubbed = drop_app_hubs(rules);
                Ok((import, dropped, unhubbed))
            })
            .await;
        self.follow_apps().await;
        let (import, dropped, unhubbed) = result?;
        Ok(RulesImport {
            apps_without_hub: unhubbed,
            ..rules_import(import, &dropped, content)
        })
    }

    /// The other peers; this phone has its own place on the Status tab.
    pub async fn peers(&self) -> Result<Vec<PeerRecord>, CoreError> {
        let service = self.service()?;
        let me = service.own_name().await;
        let peers = service.peers().await?;
        let overlay = service.overlay();
        Ok(peers
            .peers
            .iter()
            .filter(|status| Some(status.peer.name()) != me.as_ref())
            .map(|status| PeerRecord::new(status, overlay))
            .collect())
    }

    /// The other devices on every connected hub, a device on several of them once.
    pub async fn devices(&self) -> Result<DeviceListRecord, CoreError> {
        Ok(self.service()?.devices().await.into())
    }

    /// The names this phone and its hubs' peers are reached by.
    pub fn peer_names(&self) -> Result<PeerNameList, CoreError> {
        Ok(self.service()?.peer_names().into())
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

    /// Sets the level under every hub, or under the hub `hub` names alone.
    pub async fn set_service_level(
        &self,
        peer: &str,
        protocol: ServiceProtocol,
        port: u16,
        level: Option<Level>,
        hub: Option<String>,
    ) -> Result<(), CoreError> {
        let peer = peer.parse().map_err(invalid)?;
        let port = std::num::NonZeroU16::new(port).ok_or_else(|| CoreError::Invalid {
            reason: "the port must be 1 to 65535".to_owned(),
        })?;
        self.service()?
            .set_level_under(peer, protocol.into(), port, level.map(Into::into), hub)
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

    /// Moves this phone to `<overlay>.<host>` and returns its new address.
    pub async fn request_address(&self, host: u32) -> Result<String, CoreError> {
        let host = u8::try_from(host)
            .map_err(invalid)
            .and_then(|host| HostNumber::new(host).map_err(invalid))?;
        let request = AddressChangeRequest { host };
        let service = self.service()?;
        let lease = service.move_to_address(&request).await?;
        Ok(lease.address(service.overlay()).to_string())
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

    /// Turns LAN direct on or off and saves it.
    pub async fn set_lan_direct(&self, on: bool) -> Result<(), CoreError> {
        self.service()?.switch_lan_direct(on).await;
        Ok(())
    }

    /// Whether the phone's screen is on, which the LAN direct path follows.
    pub fn set_screen_on(&self, on: bool) {
        self.screen.send_replace(on);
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
        drop(lock(&self.sync).take());
        drop(lock(&self.identity).take());
        let direct = lock(&self.direct).take();
        if let Some(direct) = direct {
            direct.stop().await;
        }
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

fn records(rules: &RuleLists) -> Vec<RuleRecord> {
    [RuleListKind::Always, RuleListKind::Never]
        .into_iter()
        .flat_map(|kind| {
            rules
                .list(kind)
                .iter()
                .map(move |rule| RuleRecord::new(kind, rule, rules.via(rule)))
        })
        .collect()
}

fn no_rule(rule: &RoutingRule) -> CoreError {
    CoreError::Invalid {
        reason: format!("no list holds {rule}"),
    }
}

/// The application rules an import could not keep, by package name.
#[derive(Debug, Default)]
struct DroppedApps {
    always: Vec<String>,
    never: Vec<String>,
    /// What the app is told of each, as of a line that was not read.
    reason: &'static str,
}

/// Removes the application rules the system's VPN cannot follow: all of them when it takes no
/// applications, or the *never* ones beside *always* ones, since VpnService takes one list.
fn drop_apps(rules: &mut RuleLists, takes_apps: bool) -> DroppedApps {
    if !takes_apps {
        return DroppedApps {
            always: remove_apps(rules, RuleListKind::Always),
            never: remove_apps(rules, RuleListKind::Never),
            reason: "NoAppRules",
        };
    }
    if !has_apps(rules, RuleListKind::Always) {
        return DroppedApps::default();
    }
    DroppedApps {
        always: Vec::new(),
        never: remove_apps(rules, RuleListKind::Never),
        reason: "OneAppList",
    }
}

/// Takes the hub off every application rule that names one, and returns their package names.
fn drop_app_hubs(rules: &mut RuleLists) -> Vec<String> {
    let named: Vec<RoutingRule> = rules
        .list(RuleListKind::Always)
        .iter()
        .filter(|rule| rule.is_app() && rules.via(rule).is_some())
        .cloned()
        .collect();
    for rule in &named {
        rules.set_via(rule, None);
    }
    named.iter().filter_map(package).collect()
}

fn package(rule: &RoutingRule) -> Option<String> {
    match rule {
        RoutingRule::App(app) => Some(app.id().to_string()),
        _ => None,
    }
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
    apps.iter().filter_map(package).collect()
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

/// What an import took, with the applications it dropped reported at their lines.
fn rules_import(import: RuleImport, dropped: &DroppedApps, content: &[u8]) -> RulesImport {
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
    for package in dropped.always.iter().chain(&dropped.never) {
        let wanted = format!("{}{package}", shared::APP_RULE_PREFIX);
        let line = text
            .lines()
            .position(|line| line.split('#').next().unwrap_or("").trim() == wanted)
            .and_then(|index| u32::try_from(index + 1).ok())
            .unwrap_or(0);
        skipped.push(SkippedRule {
            line,
            text: wanted,
            reason: dropped.reason.to_owned(),
        });
    }
    skipped.sort_by_key(|rule| rule.line);
    let count = |packages: &[String]| u32::try_from(packages.len()).unwrap_or(u32::MAX);
    RulesImport {
        always: import.added.always.saturating_sub(count(&dropped.always)),
        never: import.added.never.saturating_sub(count(&dropped.never)),
        skipped,
        apps_without_hub: Vec::new(),
    }
}

#[cfg(test)]
pub mod tests {
    use std::{
        net::Ipv4Addr,
        os::{fd::IntoRawFd, unix::net::UnixStream},
    };

    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, PhoneApp, ServerEndpoint, bundle::BundleFile,
    };

    use super::*;
    use crate::{
        LogLevel, TunRequest,
        bundle::{BundleKind, preview_bundle},
    };

    /// A GrouPN phone's bundle with the REALITY exit only, as in the agent's tests.
    pub fn phone_bundle() -> Vec<u8> {
        bundle_for(PhoneApp::Groupn)
    }

    fn bundle_for(app: PhoneApp) -> Vec<u8> {
        BundleFile::new(profile_for(app))
            .to_json()
            .unwrap()
            .into_bytes()
    }

    /// The same phone's bundle from another hub, on 10.67.0.0/24.
    pub fn second_bundle() -> Vec<u8> {
        let mut profile = profile_for(PhoneApp::Groupn);
        profile.server.wg_public_key = format!("{}VVU=", "VVVV".repeat(10)).parse().unwrap();
        profile.lan_routes = vec!["10.67.0.0/24".parse().unwrap()];
        profile.overlay = shared::Overlay::containing(Ipv4Addr::new(10, 67, 0, 0));
        BundleFile::new(profile).to_json().unwrap().into_bytes()
    }

    fn profile_for(app: PhoneApp) -> ClientProfile {
        let host = |number| HostNumber::new(number).unwrap();
        let peer = Peer::new(
            "phone-03".parse().unwrap(),
            DeviceKind::App,
            host(13),
            vec![],
        )
        .unwrap()
        .with_phone_app(app);
        ClientProfile {
            peer,
            wg_private_key: format!("{}d3c=", "d3d3".repeat(10)).parse().unwrap(),
            vless_uuid: "22222222-2222-4222-8222-222222222222".parse().unwrap(),
            server: ServerEndpoint {
                // Refuses at once: a rule dials its hub's exit.
                address: Ipv4Addr::LOCALHOST,
                reality_sni: "www.example.com".parse().unwrap(),
                reality_public_key: format!("{}IiI", "IiIi".repeat(10)).parse().unwrap(),
                short_id: "0123456789abcdef".parse().unwrap(),
                wg_public_key: format!("{}REQ=", "RERE".repeat(10)).parse().unwrap(),
                reality_port: 1,
            },
            cdn: None,
            lan_routes: vec!["10.66.0.0/24".parse().unwrap()],
            app_hosts: vec![host(13)],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: shared::Overlay::DEFAULT,
        }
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

        fn close_tun(&self) {}

        fn log(&self, _level: LogLevel, _target: String, _message: String) {}
    }

    /// As [`NoTun`], with an interface that carries nothing, which an *always* rule needs once a
    /// hub is there.
    #[derive(Default)]
    struct IdleTun {
        far_ends: Mutex<Vec<UnixStream>>,
    }

    impl Host for IdleTun {
        fn protect(&self, _fd: i32) -> bool {
            true
        }

        fn open_tun(&self, _request: TunRequest) -> i32 {
            let (near, far) = UnixStream::pair().unwrap();
            self.far_ends.lock().unwrap().push(far);
            near.into_raw_fd()
        }

        fn close_tun(&self) {}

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
    async fn test_lan_direct_is_on_until_switched_and_kept_across_a_restart() {
        let state = tempfile::tempdir().unwrap();
        let switched = async |engine: &Engine, on: bool| {
            let mut status = engine.handle().unwrap().status();
            let seen = status.wait_for(|status| status.lan_direct == Some(on));
            timeout(Duration::from_secs(5), seen)
                .await
                .unwrap()
                .unwrap();
        };
        let engine = started(&state).await;
        switched(&engine, true).await;
        engine.set_lan_direct(false).await.unwrap();
        switched(&engine, false).await;
        engine.shutdown().await;

        let engine = started(&state).await;
        switched(&engine, false).await;
        engine.shutdown().await;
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

    /// An engine with the hubs `home` (selected) and `work`, and their ids.
    async fn with_two_hubs(state: &tempfile::TempDir) -> (Engine, String, String) {
        let engine = Engine::start(state.path().to_owned(), Arc::new(IdleTun::default()))
            .await
            .unwrap();
        let home = engine
            .import_hub(&phone_bundle(), lan_over_reality(), Some("home"))
            .await
            .unwrap();
        let work = engine
            .import_hub(&second_bundle(), lan_over_reality(), Some("work"))
            .await
            .unwrap();
        assert!(home.selected && !work.selected);
        (engine, home.id, work.id)
    }

    fn names(engine: &Engine) -> Vec<String> {
        let hubs = engine.status().hubs;
        hubs.into_iter().map(|hub| hub.name).collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_hubs_are_previewed_added_renamed_selected_and_removed() {
        let state = tempfile::tempdir().unwrap();
        let (engine, home, work) = with_two_hubs(&state).await;
        assert_eq!(names(&engine), ["home", "work"]);

        let known = engine.preview_hub(&second_bundle()).await.unwrap();
        assert_eq!((known.name.as_str(), known.replaces), ("work", true));
        assert_eq!(known.id, work);
        let replaced = engine
            .import_hub(&second_bundle(), lan_over_reality(), None)
            .await
            .unwrap();
        assert_eq!(
            (replaced.name.as_str(), replaced.selected, replaced.was_on),
            ("work", false, false)
        );

        engine.rename_hub(&work, "office").await.unwrap();
        assert!(engine.rename_hub(&work, "not a name").await.is_err());
        engine.select_hub(&work).await.unwrap();
        let status = engine.status();
        assert_eq!(names(&engine), ["office", "home"]);
        assert_eq!(status.address.as_deref(), Some("10.67.0.13"));
        assert_eq!(status.hubs[0].overlay, "10.67.0.0/24");
        assert_eq!(status.max_hubs, 8);

        assert!(engine.remove_hub(&work).await.is_err(), "the selected one");
        engine.remove_hub(&home).await.unwrap();
        assert_eq!(names(&engine), ["office"]);
        engine.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_a_hub_left_on_waits_for_the_vpn_across_a_restart() {
        let state = tempfile::tempdir().unwrap();
        let (engine, _, work) = with_two_hubs(&state).await;
        engine.connect_hub(&work).await.unwrap();
        let held = engine.status().hubs[1].connection;
        engine.shutdown().await;

        let again = started(&state).await;
        let left = again.hubs_left_on().await.unwrap();
        let after = again.status().hubs[1].connection;
        again.leave_on().await.unwrap();
        again.hold_hubs(true).await.unwrap();
        let both = again.hubs_left_on().await.unwrap();
        again.disconnect().await.unwrap();
        again.disconnect_hub(&work).await.unwrap();
        let off = again.hubs_left_on().await.unwrap();
        again.shutdown().await;

        assert_eq!(held, crate::Connection::Off, "no VpnService runs yet");
        assert_eq!(after, crate::Connection::Off);
        assert_eq!((left.selected, left.others), (false, true));
        assert_eq!((both.selected, both.others), (true, true), "held, not off");
        assert_eq!((off.selected, off.others), (false, false));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_a_rule_goes_through_the_hub_it_names_and_keeps_one_that_is_gone() {
        let state = tempfile::tempdir().unwrap();
        let (engine, home, work) = with_two_hubs(&state).await;
        let add = |list, value, hub| engine.add_rule(list, value, false, hub);

        add(RuleList::Always, "tcp/8443", Some(work.as_str()))
            .await
            .unwrap();
        let never = add(RuleList::Never, "example.org", Some(work.as_str())).await;
        let unknown = format!("{}ZmY=", "ZmZm".repeat(10));
        let stranger = add(RuleList::Always, "example.org", Some(unknown.as_str())).await;
        assert!(matches!(never, Err(CoreError::Invalid { .. })));
        assert!(matches!(stranger, Err(CoreError::Invalid { .. })));
        let first = engine.rules().await.unwrap().remove(0);
        assert_eq!((first.port, first.hub.as_deref()), (true, Some(&*work)));

        engine.remove_hub(&work).await.unwrap();
        let update = |rule, list, value, hub| engine.update_rule(rule, list, value, false, hub);
        update(&first, RuleList::Always, "udp/8443", Some(work.as_str()))
            .await
            .unwrap();
        let waiting = engine.rules().await.unwrap().remove(0);
        assert_eq!(waiting.value, "udp/8443");
        assert_eq!(waiting.hub.as_deref(), Some(&*work), "it waits for its hub");
        update(&waiting, RuleList::Always, "udp/8443", Some(home.as_str()))
            .await
            .unwrap();
        let moved = engine.rules().await.unwrap().remove(0);
        assert_eq!(moved.hub.as_deref(), Some(&*home));
        update(&moved, RuleList::Never, "udp/8443", None)
            .await
            .unwrap();
        let direct = engine.rules().await.unwrap().remove(0);
        assert_eq!((direct.list, direct.hub.clone()), (RuleList::Never, None));
        assert!(
            update(&moved, RuleList::Always, "udp/1", None)
                .await
                .is_ok(),
            "the record names the rule, whichever list it was in"
        );
        engine.shutdown().await;
    }

    #[cfg(not(target_os = "ios"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_an_imported_app_loses_its_hub_and_the_import_says_so() {
        let state = tempfile::tempdir().unwrap();
        let (engine, _, work) = with_two_hubs(&state).await;

        let import = engine
            .import_rules(
                b"[always profile=work]\nexample.com\napp:com.discord\n[always]\napp:org.mozilla.firefox\n",
            )
            .await
            .unwrap();
        let rules = engine.rules().await.unwrap();
        engine.shutdown().await;

        assert_eq!((import.always, import.skipped.len()), (3, 0));
        assert_eq!(import.apps_without_hub, ["com.discord"]);
        let hub = |value| {
            let rule = rules.iter().find(|rule| rule.value == value).unwrap();
            rule.hub.as_deref()
        };
        assert_eq!(hub("example.com"), Some(work.as_str()));
        assert_eq!(hub("com.discord"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_domain_rules_are_added_listed_and_removed() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        engine
            .add_rule(RuleList::Always, "example.com", true, None)
            .await
            .unwrap();
        engine
            .add_rule(RuleList::Never, "203.0.113.7", false, None)
            .await
            .unwrap();
        let twice = engine
            .add_rule(RuleList::Never, "example.com", true, None)
            .await;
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

    #[cfg(target_os = "ios")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_ios_keeps_no_app_rules() {
        let state = tempfile::tempdir().unwrap();
        let engine = started(&state).await;

        let chosen = engine
            .set_apps(RuleList::Never, &["com.discord".to_owned()])
            .await;
        let import = engine
            .import_rules(b"[never]\napp:com.discord\nexample.com\n")
            .await
            .unwrap();
        let rules = engine.rules().await.unwrap();
        engine.shutdown().await;

        assert!(matches!(chosen, Err(CoreError::Invalid { .. })));
        assert_eq!((import.never, import.skipped.len()), (1, 1));
        assert!(rules.iter().all(|rule| !rule.app));
    }

    #[cfg(not(target_os = "ios"))]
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

    #[cfg(not(target_os = "ios"))]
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

    #[test]
    fn test_import_where_the_vpn_takes_no_apps_leaves_them_out_and_says_so() {
        let content = b"[always]\napp:org.mozilla.firefox\nexample.org\n[never]\napp:com.discord\n";
        let mut rules = RuleLists::new();
        let import = rules.import(content);

        let dropped = drop_apps(&mut rules, false);
        let import = rules_import(import, &dropped, content);

        assert_eq!((import.always, import.never), (1, 0));
        let skipped: Vec<_> = import
            .skipped
            .iter()
            .map(|rule| (rule.line, rule.text.as_str(), rule.reason.as_str()))
            .collect();
        assert_eq!(
            skipped,
            [
                (2, "app:org.mozilla.firefox", "NoAppRules"),
                (5, "app:com.discord", "NoAppRules"),
            ]
        );
        assert_eq!(records(&rules).len(), 1);
    }

    #[test]
    fn test_an_iphones_flows_fit_the_extension_at_their_worst() {
        const EXTENSION: usize = 50 * 1024 * 1024;
        const AT_REST: usize = 5 * 1024 * 1024;
        /// What the transport holds for a flow, as measured in the simulator: 28 KiB read and not yet
        /// decrypted, 48 for the record in work, and Vision's 16.
        const TRANSPORT: usize = 96 * 1024;

        let tcp = IOS_LIMITS.max_flows * (IOS_LIMITS.flow_bytes() + TRANSPORT);
        let datagrams = IOS_LIMITS.udp_queue * 1500;
        let udp = IOS_LIMITS.max_udp_flows * (datagrams + TRANSPORT);

        assert!(AT_REST + tcp + udp < EXTENSION, "{tcp} and {udp} bytes");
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
        let devices = engine.devices().await.unwrap();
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
        assert!(devices.hubs.is_empty() && devices.devices.is_empty());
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
