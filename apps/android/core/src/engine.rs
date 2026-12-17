//! The agent on Android's parts, and the state it keeps across a restart of the app's process:
//! the agent's own state file, in the app's private folder.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
    time::Duration,
};

use agent::{
    Agent, AgentHandle, Parts, Resumed, Settings, VpnExit,
    apps::AppRuleSupport,
    parts::SystemClock,
    pins::Known,
    relay_events, relay_network_changes, relay_router_events,
    resume::Left,
    store::{Saved, Store},
};
use router::Limits;
use shared::{
    AdapterEnforcement, AdapterRules, AppEnforcement, AppPlatform, Exit, Profile, RuleLists,
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use tracing::warn;
use transport::Client;

use crate::{
    CoreError, Host, PhysicalNetwork, RulesImport, SkippedRule, Status, StatusListener,
    platform::{AndroidPlatform, Physical, Protector},
    transport::{AndroidProbe, ProtectedTransport},
    tun::Tun,
    wireguard::GotaTun,
};

/// The phone's stack: 128 KiB each way and 512 flows, 128 MiB at worst. Its flows face apps
/// over the TUN, a sub-millisecond path, so the smaller window costs little throughput.
const PHONE_LIMITS: Limits = Limits {
    tcp_buffer: 128 * 1024,
    max_flows: 512,
};
const EVENT_QUEUE: usize = 16;
/// How long the agent may take to take the tunnel down at shutdown.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// The running agent, its handle and its saved state.
pub struct Engine {
    handle: RwLock<Option<AgentHandle>>,
    running: Mutex<Option<JoinHandle<()>>>,
    physical: Arc<Physical>,
    store: Store,
    saved: Mutex<Saved>,
}

impl Engine {
    /// Builds the parts, starts the agent off, and gives it the saved profile and rules.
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
        let router = router::Router::new(platform, VpnExit::new(client.clone()), router_events)
            .with_limits(PHONE_LIMITS);
        let network_changes = router.physical_changes();
        let settings = Settings {
            apps: AppRuleSupport {
                platform: AppPlatform::Linux,
                enforcement: AppEnforcement::NotYet,
                needs_capture: false,
            },
            adapter_enforcement: AdapterEnforcement::NotYet,
            ..Settings::default()
        };
        let (agent, handle) = Agent::new(
            Parts {
                transport: ProtectedTransport::new(client, protector),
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
        let resumed = Resumed {
            profile: saved.profile.clone(),
            selection: saved.selection.unwrap_or(shared::Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            rules: saved.rules.clone(),
            adapter_rules: saved.adapter_rules.clone(),
            connect: false,
            left: Left::default(),
            known: Known::new(&saved.directory, &saved.service_levels),
        };
        if let Err(error) = handle.resume(resumed).await {
            warn!(%error, "the saved state was refused");
        }
        Ok(Self {
            handle: RwLock::new(Some(handle)),
            running: Mutex::new(Some(running)),
            physical,
            store,
            saved: Mutex::new(saved),
        })
    }

    pub async fn import(
        &self,
        bundle: &[u8],
        selection: shared::Selection,
    ) -> Result<(), CoreError> {
        let profile = crate::bundle::phone_profile(bundle)?;
        self.handle()?.import(profile.clone(), selection).await?;
        self.save(|saved| {
            saved.profile = Some(profile);
            saved.selection = Some(selection);
        })
    }

    pub async fn connect(&self, selection: Option<shared::Selection>) -> Result<(), CoreError> {
        self.handle()?.connect(selection).await?;
        self.save(|saved| {
            saved.connected = true;
            if selection.is_some() {
                saved.selection = selection;
            }
        })
    }

    pub async fn disconnect(&self) -> Result<(), CoreError> {
        self.handle()?.disconnect().await?;
        self.save(|saved| saved.connected = false)
    }

    pub async fn select(&self, selection: shared::Selection) -> Result<(), CoreError> {
        self.handle()?.select(selection).await?;
        self.save(|saved| saved.selection = Some(selection))
    }

    /// Replaces both rule lists and the adapter rules with a rules file's.
    pub async fn set_rules(&self, rules_file: &[u8]) -> Result<RulesImport, CoreError> {
        let mut lists = RuleLists::new();
        let import = lists.import(rules_file);
        let mut adapter_rules = AdapterRules::new();
        let adapter_import = adapter_rules.import(rules_file);
        let handle = self.handle()?;
        handle.set_rules(lists.clone()).await?;
        handle.set_adapter_rules(adapter_rules.clone()).await?;
        self.save(|saved| {
            saved.rules = lists;
            saved.adapter_rules = adapter_rules;
        })?;
        Ok(RulesImport {
            always: import.added.always,
            never: import.added.never,
            skipped: import
                .skipped
                .into_iter()
                .chain(adapter_import.skipped)
                .map(|line| SkippedRule {
                    line: line.line,
                    text: line.text,
                    reason: format!("{:?}", line.reason),
                })
                .collect(),
        })
    }

    pub fn rules(&self) -> String {
        let saved = self.saved();
        saved.rules.to_rules_file_with(&saved.adapter_rules)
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

    /// Disconnects, then drops the handle so the agent takes its parts down and stops.
    pub async fn shutdown(&self) {
        let handle = self
            .handle
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(handle) = handle else {
            return;
        };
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

    fn handle(&self) -> Result<AgentHandle, CoreError> {
        self.handle
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| CoreError::Failed {
                reason: "the core was shut down".to_owned(),
            })
    }

    fn saved(&self) -> MutexGuard<'_, Saved> {
        lock(&self.saved)
    }

    fn save(&self, change: impl FnOnce(&mut Saved)) -> Result<(), CoreError> {
        let mut saved = self.saved();
        change(&mut saved);
        self.store.save(&saved)?;
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
            },
            cdn: None,
            lan_routes: vec!["10.66.0.0/24".parse().unwrap()],
            app_hosts: vec![host(13)],
            node_mtu: 60000,
            app_mtu: 9000,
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_bundle_and_rules_are_kept_across_a_restart() {
        let state = tempfile::tempdir().unwrap();
        let engine = Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap();

        engine
            .import(&phone_bundle(), lan_over_reality())
            .await
            .unwrap();
        let import = engine
            .set_rules(b"[never]\nexample.com\nnot a rule\n")
            .await
            .unwrap();
        let address = engine.status().address;
        engine.shutdown().await;

        assert_eq!((import.always, import.never), (0, 1));
        assert_eq!(import.skipped.len(), 1);
        assert!(address.is_some());
        let again = Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap();
        let status = again.status();
        assert_eq!(status.address, address);
        assert_eq!(status.selection, Some(lan_over_reality().into()));
        assert!(again.rules().contains("example.com"));
        again.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_bytes_that_are_not_a_bundle_are_invalid() {
        let state = tempfile::tempdir().unwrap();
        let engine = Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap();

        let refused = engine.import(b"{}", lan_over_reality()).await;

        assert!(matches!(refused, Err(CoreError::Invalid { .. })));
        engine.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_a_sing_box_phones_bundle_is_previewed_and_refused() {
        let state = tempfile::tempdir().unwrap();
        let engine = Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap();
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
        let engine = Engine::start(state.path().to_owned(), Arc::new(NoTun))
            .await
            .unwrap();

        engine.shutdown().await;

        assert!(matches!(
            engine.disconnect().await,
            Err(CoreError::Failed { .. })
        ));
        assert_eq!(engine.status(), Status::stopped());
    }
}
