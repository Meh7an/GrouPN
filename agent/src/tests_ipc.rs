//! The agent behind its service over a real pipe or socket, on fake parts (M3.1): what the apps
//! and the CLI see, the state the agent saves, and a restart that restores it.

use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use contract::{AgentError, CONTRACT_REVISION, v1};
#[cfg(unix)]
use router::AppGroup;
use shared::{
    AgentStatus, ConnectionState, DeviceKind, Exit, Peer, PortHealth, Profile, RuleListKind,
    bundle::BundleFile,
};
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use tonic::transport::Channel;
use tracing_subscriber::fmt::MakeWriter;

use crate::{
    Agent, Parts, ServeError, Settings,
    apps::AppRuleSupport,
    diagnostics::DiagnosticsSources,
    fake::{FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, sample_profile},
    resume::{AppSessions, HANDOVER_FILE, LEFT_FILE, READY_FILE, RunDir, Start},
    serve,
    store::{Saved, Store},
    update::{Config as UpdateConfig, Updates, state::UPDATE_FILE},
};

type Client = v1::agent_client::AgentClient<Channel>;

const WAIT: Duration = Duration::from_secs(20);

const NOT_ENFORCED: AppRuleSupport = AppRuleSupport {
    platform: shared::AppPlatform::Linux,
    enforcement: shared::AppEnforcement::NotYet,
    needs_capture: false,
};

/// What Linux's agent does: enforces exactly, by placing processes, with no capture.
const PLACING: AppRuleSupport = AppRuleSupport {
    platform: shared::AppPlatform::Linux,
    enforcement: shared::AppEnforcement::Exact,
    needs_capture: false,
};

/// One agent on fake parts, served on its own endpoint, with its state folder.
struct Served {
    client: Client,
    probe: Arc<FakeProbe>,
    tunnel: Arc<FakeTunnel>,
    router: Arc<FakeRouter>,
    stop: Option<oneshot::Sender<()>>,
    served: JoinHandle<Result<(), ServeError>>,
}

/// The folders one test's agents share: the state folder, the runtime folder and the
/// endpoint's.
struct Place {
    state: TempDir,
    run: TempDir,
    #[cfg(unix)]
    socket: TempDir,
    diagnostics: DiagnosticsSources,
}

impl Place {
    fn new() -> Self {
        Self {
            state: tempfile::tempdir().unwrap(),
            run: tempfile::tempdir().unwrap(),
            diagnostics: DiagnosticsSources::default(),
            // macOS's per-user temp path eats into the 104 bytes a socket path may have.
            #[cfg(unix)]
            socket: tempfile::Builder::new()
                .prefix("groupn-agent-")
                .tempdir_in(if cfg!(target_os = "macos") {
                    std::path::PathBuf::from("/tmp")
                } else {
                    std::env::temp_dir()
                })
                .unwrap(),
        }
    }

    fn store(&self) -> Store {
        Store::in_dir(self.state.path())
    }

    fn saved(&self) -> Saved {
        self.store().load().unwrap()
    }

    #[cfg(unix)]
    fn endpoint(&self) -> ipc::Endpoint {
        ipc::Endpoint::named(self.socket.path().join("run").join("agent.sock"))
    }

    #[cfg(windows)]
    fn endpoint(&self) -> ipc::Endpoint {
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT: AtomicU32 = AtomicU32::new(0);
        let index = NEXT.fetch_add(1, Ordering::Relaxed);
        ipc::Endpoint::named(&format!("groupn-agent-test-{}-{index}", std::process::id()))
    }

    fn run_dir(&self) -> RunDir {
        RunDir::new(self.run.path())
    }

    async fn serve(&self) -> Served {
        self.serve_with(Arc::new(FakeTunnel::default())).await
    }

    /// Serves an agent that enforces application rules by placing processes, as Linux's does.
    async fn serve_placing(&self) -> Served {
        self.serve_as(Arc::new(FakeTunnel::default()), PLACING)
            .await
    }

    /// Serves an agent over `tunnel`, starting from what the run before left in the runtime
    /// folder, as the real agent does. It enforces no application rule, whatever OS this is.
    async fn serve_with(&self, tunnel: Arc<FakeTunnel>) -> Served {
        self.serve_as(tunnel, NOT_ENFORCED).await
    }

    async fn serve_as(&self, tunnel: Arc<FakeTunnel>, apps: AppRuleSupport) -> Served {
        let probe = Arc::new(FakeProbe::default());
        let router = Arc::new(FakeRouter::default());
        let parts = Parts {
            transport: Arc::new(FakeTransport::default()),
            router: Arc::clone(&router),
            tunnel: Arc::clone(&tunnel),
            probe: Arc::clone(&probe),
            clock: FakeClock::default(),
        };
        let settings = Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            apps,
            ..Settings::default()
        };
        let (agent, handle) = Agent::new(parts, settings);
        let endpoint = self.endpoint();
        #[cfg(unix)]
        let incoming = ipc::uds::incoming(endpoint.socket(), ipc::uds::current_gid()).unwrap();
        #[cfg(windows)]
        let incoming = ipc::pipe::incoming(endpoint.pipe()).unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let shutdown = async {
            let _ = stopped.await;
        };
        let run_dir = self.run_dir();
        // No run folder for the updater: these tests never install, and its marks are the
        // resume tests'.
        let updates = Updates::new(UpdateConfig {
            state_dir: self.state.path().to_owned(),
            run_dir: None,
            client: transport::Client::new(None),
            status: handle.status(),
            events: handle.events().clone(),
        });
        let start = Start {
            left: run_dir.take_left(),
            run_dir: Some(run_dir),
            apps: AppSessions::default(),
            updates: Some(updates),
        };
        let served = tokio::spawn(serve(
            agent,
            handle,
            self.store(),
            self.diagnostics.clone(),
            start,
            incoming,
            shutdown,
        ));
        let client = Client::new(ipc::channel(&endpoint).await.unwrap());
        Served {
            client,
            probe,
            tunnel,
            router,
            stop: Some(stop),
            served,
        }
    }
}

impl Served {
    /// The automatic updates as the apps read them.
    async fn updates(&mut self) -> v1::Updates {
        let answer = self
            .client
            .get_updates(v1::GetUpdatesRequest {})
            .await
            .unwrap()
            .into_inner();
        let Some(v1::get_updates_response::Result::Updates(updates)) = answer.result else {
            panic!("GetUpdates is refused");
        };
        updates
    }

    /// Stops the server and waits until the agent has taken everything down.
    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(WAIT, self.served)
            .await
            .expect("serving stopped in time")
            .unwrap()
            .unwrap();
    }

    /// Waits on a fresh status stream until `check` holds.
    async fn until(&mut self, check: impl Fn(&AgentStatus) -> bool) -> AgentStatus {
        let mut stream = self
            .client
            .watch_status(v1::WatchStatusRequest {})
            .await
            .unwrap()
            .into_inner();
        let found = async {
            loop {
                let message = stream.message().await.unwrap().expect("a status");
                let status = AgentStatus::try_from(message.status.unwrap()).unwrap();
                if check(&status) {
                    return status;
                }
            }
        };
        timeout(WAIT, found)
            .await
            .expect("the status changed in time")
    }

    async fn import(&mut self, bundle: Vec<u8>, connect: bool) -> v1::ImportBundleResponse {
        self.client
            .import_bundle(v1::ImportBundleRequest {
                bundle,
                start_profile: v1::Profile::Lan.into(),
                connect,
                name: None,
            })
            .await
            .unwrap()
            .into_inner()
    }

    #[cfg(unix)]
    async fn place(&mut self, list: v1::RuleList) -> v1::place_caller_response::Result {
        self.client
            .place_caller(v1::PlaceCallerRequest {
                list: list.into(),
                profile: None,
                app: None,
            })
            .await
            .unwrap()
            .into_inner()
            .result
            .expect("an answer")
    }

    async fn except(&mut self, app: &str, adapters: &[&str]) -> v1::SetAdapterExceptionResponse {
        self.client
            .set_adapter_exception(v1::SetAdapterExceptionRequest {
                exception: Some(v1::AdapterException {
                    app: app.to_owned(),
                    adapters: adapters.iter().map(ToString::to_string).collect(),
                }),
            })
            .await
            .unwrap()
            .into_inner()
    }

    async fn exceptions(&mut self) -> shared::AdapterExceptions {
        let answer = self
            .client
            .list_adapter_exceptions(v1::ListAdapterExceptionsRequest {})
            .await
            .unwrap()
            .into_inner();
        let Some(v1::list_adapter_exceptions_response::Result::Exceptions(exceptions)) =
            answer.result
        else {
            panic!("exceptions listed");
        };
        exceptions.try_into().unwrap()
    }

    async fn add_rule(&mut self, list: v1::RuleList, value: &str) -> v1::AddRuleResponse {
        self.client
            .add_rule(v1::AddRuleRequest {
                list: list.into(),
                value: value.to_owned(),
                domain_match: v1::DomainMatch::WithSubdomains.into(),
                profile: None,
            })
            .await
            .unwrap()
            .into_inner()
    }
}

fn node_bundle() -> Vec<u8> {
    BundleFile::new(sample_profile())
        .to_json()
        .unwrap()
        .into_bytes()
}

fn phone_bundle() -> Vec<u8> {
    let mut profile = sample_profile();
    let host = profile.peer.host();
    profile.peer = Peer::new("phone-03".parse().unwrap(), DeviceKind::App, host, vec![]).unwrap();
    BundleFile::new(profile).to_json().unwrap().into_bytes()
}

fn agent_error(error: Option<v1::Error>) -> AgentError {
    match contract::Error::try_from(error.expect("an error")).unwrap() {
        contract::Error::Agent(error) => error,
        other => panic!("expected an agent error, got {other:?}"),
    }
}

fn is_connected(status: &AgentStatus) -> bool {
    matches!(status.connection, ConnectionState::Connected { .. })
}

fn rule(value: &str) -> v1::RoutingRule {
    shared::RoutingRule::parse(value, shared::DomainMatch::WithSubdomains)
        .unwrap()
        .into()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_first_run_reports_revision_and_refuses_connect_without_profile() {
    let place = Place::new();
    let mut served = place.serve().await;
    let info = served
        .client
        .get_agent_info(v1::GetAgentInfoRequest {})
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_agent_info_response::Result::Info(info)) = info.result else {
        panic!("no info");
    };
    assert_eq!(info.contract_revision, CONTRACT_REVISION);

    let status = served.until(|_| true).await;
    assert_eq!(status.selection, None);
    let refused = served
        .client
        .connect(v1::ConnectRequest { selection: None })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::connect_response::Result::Error(error)) = refused.result else {
        panic!("connect without a profile must be refused");
    };
    assert_eq!(agent_error(Some(error)), AgentError::NoProfile);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_bundles_previewed_phone_and_garbage_refused() {
    let place = Place::new();
    let mut served = place.serve().await;
    let preview = |bundle| v1::PreviewBundleRequest { bundle };
    let node = served
        .client
        .preview_bundle(preview(node_bundle()))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::preview_bundle_response::Result::Summary(summary)) = node.result else {
        panic!("a node bundle is described");
    };
    assert_eq!(summary.peer.unwrap().name, "desk-01");
    assert_eq!(summary.exits.len(), 2);
    let hub = summary.hub.unwrap();
    assert_eq!(
        (hub.overlay.as_str(), hub.name.as_str(), hub.replaces),
        ("10.66.0.0/24", "hub-66", false)
    );

    for (bundle, expected) in [
        (
            phone_bundle(),
            AgentError::BundleForPhone {
                name: "phone-03".parse().unwrap(),
            },
        ),
        (b"{}".to_vec(), AgentError::BundleNotRecognized),
    ] {
        let answer = served
            .client
            .preview_bundle(preview(bundle))
            .await
            .unwrap()
            .into_inner();
        let Some(v1::preview_bundle_response::Result::Error(error)) = answer.result else {
            panic!("refused");
        };
        assert_eq!(agent_error(Some(error)), expected);
    }
    let new_device = Saved {
        lan_direct: Some(true),
        ..Saved::default()
    };
    assert_eq!(place.saved(), new_device, "a preview changes nothing");
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_import_and_connect_then_disconnect_is_saved() {
    let place = Place::new();
    let mut served = place.serve().await;
    let imported = served.import(node_bundle(), true).await;
    assert!(matches!(
        imported.result,
        Some(v1::import_bundle_response::Result::Summary(_))
    ));
    served.until(is_connected).await;
    let saved = place.saved();
    assert!(saved.connected);
    assert_eq!(saved.profile, Some(sample_profile()));

    let exit = served
        .client
        .set_exit(v1::SetExitRequest {
            exit: v1::Exit::Cdn.into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(
        matches!(exit.result, Some(v1::set_exit_response::Result::Done(_))),
        "{exit:?}"
    );
    assert_eq!(place.saved().selection.unwrap().exit, Exit::Cdn);

    served
        .client
        .disconnect(v1::DisconnectRequest {})
        .await
        .unwrap();
    served
        .until(|status| status.connection == ConnectionState::Off)
        .await;
    assert!(!place.saved().connected);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_frame_port_held_is_refused_as_port_in_use() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.import(node_bundle(), false).await;
    served.probe.set_port(PortHealth::InUse {
        by: Some("wgframe.exe".to_owned()),
    });
    let answer = served
        .client
        .connect(v1::ConnectRequest { selection: None })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::connect_response::Result::Error(error)) = answer.result else {
        panic!("a held frame port refuses the connect");
    };
    assert!(matches!(
        agent_error(Some(error)),
        AgentError::PortInUse { by: Some(by), .. } if by == "wgframe.exe"
    ));
    assert!(!place.saved().connected);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_rules_added_updated_removed_and_saved() {
    let place = Place::new();
    let mut served = place.serve().await;
    let added = served.add_rule(v1::RuleList::Always, "example.com").await;
    assert!(matches!(
        added.result,
        Some(v1::add_rule_response::Result::Rule(_))
    ));
    served
        .add_rule(v1::RuleList::Always, "203.0.113.0/24")
        .await;
    let twice = served.add_rule(v1::RuleList::Never, "example.com").await;
    let Some(v1::add_rule_response::Result::Error(error)) = twice.result else {
        panic!("the same rule in both lists is refused");
    };
    assert!(matches!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Rule(_)
    ));

    let updated = served
        .client
        .update_rule(v1::UpdateRuleRequest {
            rule: Some(rule("example.com")),
            list: v1::RuleList::Never.into(),
            value: "example.org".to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: None,
        })
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        updated.result,
        Some(v1::update_rule_response::Result::Rule(_))
    ));
    let removed = served
        .client
        .remove_rule(v1::RemoveRuleRequest {
            rule: Some(rule("203.0.113.0/24")),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        removed.result,
        Some(v1::remove_rule_response::Result::RemovedFrom(
            v1::RuleList::Always.into()
        ))
    );
    let missing = served
        .client
        .remove_rule(v1::RemoveRuleRequest {
            rule: Some(rule("203.0.113.0/24")),
        })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::remove_rule_response::Result::Error(error)) = missing.result else {
        panic!("a rule no list holds is not found");
    };
    assert!(matches!(
        agent_error(Some(error)),
        AgentError::RuleNotFound { .. }
    ));

    let saved = place.saved().rules;
    assert!(saved.list(RuleListKind::Always).is_empty());
    assert_eq!(saved.list(RuleListKind::Never).len(), 1);
    let listed = served
        .client
        .list_rules(v1::ListRulesRequest {})
        .await
        .unwrap()
        .into_inner();
    let Some(v1::list_rules_response::Result::Rules(listed)) = listed.result else {
        panic!("rules listed");
    };
    assert_eq!(shared::RuleLists::try_from(listed).unwrap(), saved);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_rules_import_previews_then_adds_and_export_writes_the_file() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.add_rule(v1::RuleList::Never, "198.51.100.7").await;
    let file = b"[always]\nexample.com\n198.51.100.7\n[never]\n=media.example.com\n300.1.1.1\n";
    let import = |dry_run| v1::ImportRulesRequest {
        content: file.to_vec(),
        dry_run,
    };

    let preview = served.client.import_rules(import(true)).await.unwrap();
    let Some(v1::import_rules_response::Result::Report(preview)) = preview.into_inner().result
    else {
        panic!("a dry run answers its report");
    };
    let preview = contract::RuleImport::try_from(preview).unwrap();
    assert_eq!(
        preview.added,
        shared::RuleCounts {
            always: 1,
            never: 1
        }
    );
    assert_eq!(
        preview
            .skipped
            .iter()
            .map(|skipped| skipped.line)
            .collect::<Vec<_>>(),
        [3, 6]
    );
    assert_eq!(place.saved().rules.counts().total(), 1);

    let done = served.client.import_rules(import(false)).await.unwrap();
    let Some(v1::import_rules_response::Result::Report(done)) = done.into_inner().result else {
        panic!("an import answers its report");
    };
    assert_eq!(contract::RuleImport::try_from(done).unwrap(), preview);
    let status = served
        .until(|status| status.rules.always == 1 && status.rules.never == 2)
        .await;
    assert_eq!(status.rules.total(), 3);

    let exported = served
        .client
        .export_rules(v1::ExportRulesRequest {})
        .await
        .unwrap()
        .into_inner();
    let Some(v1::export_rules_response::Result::File(exported)) = exported.result else {
        panic!("rules exported");
    };
    assert_eq!(exported.name, shared::RULES_FILE_NAME);
    let text = String::from_utf8(exported.content).unwrap();
    assert!(text.ends_with("[always]\nexample.com\n\n[never]\n198.51.100.7\n=media.example.com\n"));
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_application_rules_are_stored_and_listed_and_the_status_says_they_wait() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.import(node_bundle(), false).await;

    for (list, value) in [
        (v1::RuleList::Always, "app:/usr/bin/firefox"),
        (v1::RuleList::Never, "app:com.apple.Safari"),
    ] {
        let added = served.add_rule(list, value).await;
        assert!(matches!(
            added.result,
            Some(v1::add_rule_response::Result::Rule(v1::RoutingRule {
                rule: Some(v1::routing_rule::Rule::App(_)),
                profile: None,
            }))
        ));
    }
    let bad = served.add_rule(v1::RuleList::Always, "app:").await;
    let Some(v1::add_rule_response::Result::Error(error)) = bad.result else {
        panic!("an empty application is refused");
    };
    assert!(matches!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Invalid(shared::ValidationError::AppId(_))
    ));

    let status = served.until(|status| status.app_rules.stored == 2).await;
    assert_eq!(status.rules.total(), 2);
    assert_eq!(status.app_rules.active, 0, "not enforced by this agent yet");
    assert_eq!(status.app_rules.enforcement, shared::AppEnforcement::NotYet);
    let saved = place.saved().rules;
    assert_eq!(saved.app_counts().total(), 2);
    served.stop().await;
}

impl Served {
    async fn set_adapter_rule(
        &mut self,
        id: &str,
        rule: v1::AdapterRule,
    ) -> Result<v1::SetAdapterRuleResponse, tonic::Status> {
        self.client
            .set_adapter_rule(v1::SetAdapterRuleRequest {
                id: id.to_owned(),
                rule: Some(rule),
                profile: None,
            })
            .await
            .map(tonic::Response::into_inner)
    }

    async fn clear_adapter_rule(&mut self, id: &str) -> v1::ClearAdapterRuleResponse {
        self.client
            .clear_adapter_rule(v1::ClearAdapterRuleRequest {
                id: id.to_owned(),
                profile: None,
            })
            .await
            .unwrap()
            .into_inner()
    }

    async fn adapter_rules(&mut self) -> shared::AdapterRules {
        let listed = self
            .client
            .list_adapter_rules(v1::ListAdapterRulesRequest {})
            .await
            .unwrap()
            .into_inner();
        let Some(v1::list_adapter_rules_response::Result::Rules(rules)) = listed.result else {
            panic!("adapter rules listed");
        };
        shared::AdapterRules::try_from(rules).unwrap()
    }
}

fn prefer_rule(priority: u32) -> v1::AdapterRule {
    v1::AdapterRule {
        kind: v1::AdapterRuleKind::Prefer.into(),
        priority,
    }
}

fn never_rule() -> v1::AdapterRule {
    v1::AdapterRule {
        kind: v1::AdapterRuleKind::Never.into(),
        priority: 0,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_adapter_rules_are_set_listed_shown_cleared_and_kept_across_a_restart() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.import(node_bundle(), false).await;

    let stored = served
        .set_adapter_rule("{3F25}", prefer_rule(2))
        .await
        .unwrap();
    let Some(v1::set_adapter_rule_response::Result::Entry(entry)) = stored.result else {
        panic!("a rule for an adapter that is not present is stored");
    };
    assert_eq!(entry.id, "{3F25}");
    served
        .set_adapter_rule("aa:bb:cc:dd:ee:ff", never_rule())
        .await
        .unwrap();
    served
        .set_adapter_rule("{3F25}", prefer_rule(1))
        .await
        .unwrap();

    let status = served.until(|status| status.adapters.len() == 2).await;
    assert!(status.adapters.iter().all(|adapter| !adapter.present));
    let ids: Vec<&str> = status.adapters.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["aa:bb:cc:dd:ee:ff", "{3F25}"], "absent rules by id");
    assert_eq!(
        status.adapters[1].rule,
        shared::AdapterRule::Prefer {
            priority: std::num::NonZeroU16::new(1).unwrap()
        }
    );
    let rules = served.adapter_rules().await;
    assert_eq!(rules.entries().len(), 2);
    assert_eq!(rules, place.saved().adapter_rules);
    served.stop().await;

    let mut again = place.serve().await;
    let status = again.until(|status| status.adapters.len() == 2).await;
    assert_eq!(status.adapters[0].rule, shared::AdapterRule::Never);
    let cleared = again.clear_adapter_rule("{3f25}").await;
    assert_eq!(
        cleared.result,
        Some(v1::clear_adapter_rule_response::Result::Cleared(true))
    );
    let nothing = again.clear_adapter_rule("{3F25}").await;
    assert_eq!(
        nothing.result,
        Some(v1::clear_adapter_rule_response::Result::Cleared(false))
    );
    again.until(|status| status.adapters.len() == 1).await;
    assert_eq!(place.saved().adapter_rules.entries().len(), 1);
    again.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_bad_adapter_rule_is_refused_by_the_contract_or_as_a_malformed_message() {
    let place = Place::new();
    let mut served = place.serve().await;

    let empty = served.set_adapter_rule("", never_rule()).await.unwrap();
    let Some(v1::set_adapter_rule_response::Result::Error(error)) = empty.result else {
        panic!("an empty id is refused");
    };
    assert!(matches!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Invalid(shared::ValidationError::AdapterId(_))
    ));

    let automatic = v1::AdapterRule {
        kind: v1::AdapterRuleKind::Automatic.into(),
        priority: 0,
    };
    for rule in [automatic, prefer_rule(0), prefer_rule(70_000)] {
        let status = served.set_adapter_rule("eth0", rule).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }
    let named = served
        .client
        .set_adapter_rule(v1::SetAdapterRuleRequest {
            id: "eth0".to_owned(),
            rule: Some(never_rule()),
            profile: Some("work".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(named.code(), tonic::Code::InvalidArgument);
    assert!(served.adapter_rules().await.is_empty());
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_rules_file_sets_adapter_rules_and_the_export_writes_them_after_the_lists() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.add_rule(v1::RuleList::Always, "example.com").await;
    let file = b"[always]\nexample.com\nmedia.example.com\n[adapters]\nprefer 1 {3F25}\n\
                 never Wi-Fi #2\nprefer x eth0\n";
    let import = |dry_run| v1::ImportRulesRequest {
        content: file.to_vec(),
        dry_run,
    };

    let preview = served.client.import_rules(import(true)).await.unwrap();
    let Some(v1::import_rules_response::Result::Report(preview)) = preview.into_inner().result
    else {
        panic!("a dry run answers its report");
    };
    assert_eq!(preview.adapters_applied, 2);
    assert!(
        served.adapter_rules().await.is_empty(),
        "a dry run changes nothing"
    );
    let preview = contract::RuleImport::try_from(preview).unwrap();
    let lines: Vec<u32> = preview.skipped.iter().map(|skipped| skipped.line).collect();
    assert_eq!(
        lines,
        [2, 7],
        "the repeated domain, and the adapter line that is not valid"
    );

    let done = served.client.import_rules(import(false)).await.unwrap();
    let Some(v1::import_rules_response::Result::Report(done)) = done.into_inner().result else {
        panic!("an import answers its report");
    };
    assert_eq!(done.adapters_applied, 2);
    let status = served.until(|status| status.adapters.len() == 2).await;
    assert_eq!(status.rules.always, 2);

    let exported = served
        .client
        .export_rules(v1::ExportRulesRequest {})
        .await
        .unwrap()
        .into_inner();
    let Some(v1::export_rules_response::Result::File(exported)) = exported.result else {
        panic!("rules exported");
    };
    let text = String::from_utf8(exported.content).unwrap();
    assert!(text.contains("(groupn-rules/5)"), "{text}");
    assert!(
        text.ends_with("\n[adapters]\nprefer 1 {3F25}\nnever Wi-Fi #2\n"),
        "{text}"
    );
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_adapter_exceptions_are_set_listed_cleared_and_kept_across_a_restart() {
    let place = Place::new();
    let mut served = place.serve().await;

    let set = served.except("/usr/bin/firefox", &["wlan0", "eth0"]).await;
    let Some(v1::set_adapter_exception_response::Result::Exception(stored)) = set.result else {
        panic!("{set:?}");
    };
    assert_eq!(stored.adapters, ["wlan0", "eth0"]);
    served.except("/usr/bin/curl", &["wlan0"]).await;
    served
        .until(|status| status.adapter_exceptions.len() == 2)
        .await;
    served.stop().await;

    let mut served = place.serve().await;
    assert_eq!(served.exceptions().await.entries().len(), 2);
    let mut cleared = Vec::new();
    for _ in 0..2 {
        let answer = served
            .client
            .clear_adapter_exception(v1::ClearAdapterExceptionRequest {
                app: "/usr/bin/curl".to_owned(),
            })
            .await
            .unwrap()
            .into_inner();
        cleared.push(answer.result);
    }
    assert_eq!(
        cleared,
        [true, false].map(|had| Some(v1::clear_adapter_exception_response::Result::Cleared(had)))
    );
    assert_eq!(served.exceptions().await.entries().len(), 1);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_an_exception_with_no_or_too_many_adapters_or_a_bad_id_is_refused() {
    let place = Place::new();
    let mut served = place.serve().await;
    let request = |adapters: &[&str]| v1::SetAdapterExceptionRequest {
        exception: Some(v1::AdapterException {
            app: "/usr/bin/firefox".to_owned(),
            adapters: adapters.iter().map(ToString::to_string).collect(),
        }),
    };

    for adapters in [&[][..], &["1", "2", "3", "4", "5"]] {
        let refused = served
            .client
            .set_adapter_exception(request(adapters))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument);
    }
    let bad = served.except("/usr/bin/firefox", &["eth0\n"]).await;
    assert!(matches!(
        bad.result,
        Some(v1::set_adapter_exception_response::Result::Error(_))
    ));
    assert!(served.exceptions().await.is_empty());
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_rules_file_sets_adapter_exceptions_and_a_dry_run_only_counts_them() {
    let place = Place::new();
    let mut served = place.serve().await;
    let file = b"[app adapters]\napp:/usr/bin/firefox\nprefer 1 wlan0\napp:/usr/bin/none\n";

    for dry_run in [true, false] {
        let answer = served
            .client
            .import_rules(v1::ImportRulesRequest {
                content: file.to_vec(),
                dry_run,
            })
            .await
            .unwrap()
            .into_inner();
        let Some(v1::import_rules_response::Result::Report(report)) = answer.result else {
            panic!("an import answers its report");
        };
        assert_eq!(report.exceptions_applied, 1);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(served.exceptions().await.is_empty(), dry_run);
    }
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_a_caller_with_an_exception_is_placed_on_its_own_and_its_rule_still_counts() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    let firefox: shared::AppId = "/usr/bin/firefox".parse().unwrap();
    let ask = || v1::PlaceCallerRequest {
        app: Some("/usr/bin/firefox".to_owned()),
        ..v1::PlaceCallerRequest::default()
    };

    let without = served.client.place_caller(ask()).await.unwrap();
    assert_eq!(
        refused_as(without.into_inner().result.unwrap()),
        v1::PlaceRefusal::NoRule
    );
    served.except("/usr/bin/firefox", &["wlan0"]).await;
    served.client.place_caller(ask()).await.unwrap();
    served
        .add_rule(v1::RuleList::Always, "app:/usr/bin/firefox")
        .await;
    served.client.place_caller(ask()).await.unwrap();

    let groups: Vec<AppGroup> = served
        .router
        .placed()
        .into_iter()
        .map(|(_, _, group)| group)
        .collect();
    assert_eq!(
        groups,
        [
            AppGroup::own(&firefox, false),
            AppGroup::own(&firefox, true)
        ]
    );
    served.stop().await;
}

#[cfg(unix)]
fn refused_as(result: v1::place_caller_response::Result) -> v1::PlaceRefusal {
    let v1::place_caller_response::Result::Refused(refused) = result else {
        panic!("expected a refusal, got {result:?}");
    };
    refused.reason()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_a_caller_is_placed_by_the_pid_and_user_its_connection_has() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    served
        .add_rule(v1::RuleList::Never, "app:/usr/bin/curl")
        .await;
    served
        .add_rule(v1::RuleList::Always, "app:/usr/bin/firefox")
        .await;

    let never = served.place(v1::RuleList::Never).await;
    let always = served.place(v1::RuleList::Always).await;

    assert!(matches!(
        never,
        v1::place_caller_response::Result::Placed(_)
    ));
    assert!(matches!(
        always,
        v1::place_caller_response::Result::Placed(_)
    ));
    // SAFETY: getuid reads this process's user and cannot fail.
    let uid = unsafe { libc::getuid() };
    assert_eq!(
        served.router.placed(),
        [
            (std::process::id(), uid, AppGroup::Never),
            (std::process::id(), uid, AppGroup::Always(None)),
        ],
        "the process on the other end of the socket, and no other"
    );
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_a_caller_is_placed_in_the_group_of_the_profile_its_rule_names() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    let id = shared::ProfileId::of(&sample_profile());
    let added = served
        .client
        .add_rule(v1::AddRuleRequest {
            list: v1::RuleList::Always.into(),
            value: "app:/usr/bin/discord".to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: Some(id.to_text()),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        added.result,
        Some(v1::add_rule_response::Result::Rule(_))
    ));

    assert_eq!(
        refused_as(served.place(v1::RuleList::Always).await),
        v1::PlaceRefusal::NoRule,
        "no rule is for the group without a profile"
    );
    let placed = served
        .client
        .place_caller(v1::PlaceCallerRequest {
            list: v1::RuleList::Always.into(),
            profile: Some(id.to_text()),
            app: None,
        })
        .await
        .unwrap()
        .into_inner();

    assert!(matches!(
        placed.result,
        Some(v1::place_caller_response::Result::Placed(_))
    ));
    let groups: Vec<AppGroup> = served
        .router
        .placed()
        .into_iter()
        .map(|(_, _, group)| group)
        .collect();
    assert_eq!(groups, [AppGroup::Always(Some(id))]);
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_placing_is_refused_without_a_rule_of_the_list_or_a_profile() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    let v1::place_caller_response::Result::Error(error) = served.place(v1::RuleList::Never).await
    else {
        panic!("without a profile the rules do not act");
    };
    assert_eq!(agent_error(Some(error)), AgentError::NoProfile);

    served.import(node_bundle(), false).await;
    served
        .add_rule(v1::RuleList::Never, "app:/usr/bin/curl")
        .await;
    served.add_rule(v1::RuleList::Always, "example.com").await;

    assert_eq!(
        refused_as(served.place(v1::RuleList::Always).await),
        v1::PlaceRefusal::NoRule,
        "a domain rule is no application rule"
    );
    assert!(served.router.placed().is_empty());
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_placing_is_refused_where_the_agent_does_not_enforce_by_placing() {
    let place = Place::new();
    let mut served = place.serve().await;
    served.import(node_bundle(), false).await;
    served
        .add_rule(v1::RuleList::Never, "app:/usr/bin/curl")
        .await;

    assert_eq!(
        refused_as(served.place(v1::RuleList::Never).await),
        v1::PlaceRefusal::NotSupported
    );
    assert!(served.router.placed().is_empty());
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_placing_says_when_the_process_is_gone_and_when_the_os_refused() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    served
        .add_rule(v1::RuleList::Never, "app:/usr/bin/curl")
        .await;

    served
        .router
        .refuse_placing(Some(crate::parts::PlaceError::UnknownCaller));
    assert_eq!(
        refused_as(served.place(v1::RuleList::Never).await),
        v1::PlaceRefusal::UnknownCaller
    );
    served
        .router
        .refuse_placing(Some(crate::parts::PlaceError::Failed(
            crate::parts::BackendError::new("cgroup.procs: busy"),
        )));
    let v1::place_caller_response::Result::Error(error) = served.place(v1::RuleList::Never).await
    else {
        panic!("a failure of the OS is an error");
    };
    assert_eq!(agent_error(Some(error)), AgentError::AgentFailure);
    served.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_placing_without_a_list_is_a_malformed_call() {
    let place = Place::new();
    let mut served = place.serve_placing().await;

    let status = served
        .client
        .place_caller(v1::PlaceCallerRequest {
            list: 0,
            profile: None,
            app: None,
        })
        .await
        .unwrap_err();

    assert_eq!(status.code(), tonic::Code::InvalidArgument);
    served.stop().await;
}

/// The saved rules and the listed ones, which must agree.
async fn stored_and_listed(place: &Place, served: &mut Served) -> shared::RuleLists {
    let saved = place.saved().rules;
    let listed = served
        .client
        .list_rules(v1::ListRulesRequest {})
        .await
        .unwrap()
        .into_inner();
    let Some(v1::list_rules_response::Result::Rules(listed)) = listed.result else {
        panic!("rules listed");
    };
    assert_eq!(shared::RuleLists::try_from(listed).unwrap(), saved);
    saved
}

fn apply_failure(error: Option<v1::Error>) -> String {
    match agent_error(error) {
        AgentError::ApplyFailed { detail } => detail,
        other => panic!("expected a failed apply, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_rules_change_the_router_refuses_is_answered_with_why_and_changes_nothing() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    served.add_rule(v1::RuleList::Always, "example.com").await;
    served
        .add_rule(v1::RuleList::Never, "app:/usr/bin/curl")
        .await;
    let before = stored_and_listed(&place, &mut served).await;
    served.router.refuse_app_plans(Some(
        "setting the TUN's routes and DNS failed: nft is not installed",
    ));

    let added = served
        .add_rule(v1::RuleList::Always, "app:/usr/bin/firefox")
        .await;
    let Some(v1::add_rule_response::Result::Error(error)) = added.result else {
        panic!("{added:?}");
    };
    let detail = apply_failure(Some(error));
    assert_eq!(
        detail,
        "could not apply the rules: setting the TUN's routes and DNS failed: nft is not \
         installed; putting the previous rules back failed too: setting the TUN's routes and \
         DNS failed: nft is not installed",
        "the old rules hold an application rule too, so the router refuses them as well"
    );
    assert_eq!(stored_and_listed(&place, &mut served).await, before);

    let imported = served
        .client
        .import_rules(v1::ImportRulesRequest {
            content: b"[always]\napp:/usr/bin/vlc\n".to_vec(),
            dry_run: false,
        })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::import_rules_response::Result::Error(error)) = imported.result else {
        panic!("{imported:?}");
    };
    assert!(apply_failure(Some(error)).starts_with("could not apply the rules: "));
    assert_eq!(stored_and_listed(&place, &mut served).await, before);

    let status = served.until(|status| status.app_rules.stored == 1).await;
    assert_eq!(status.rules.total(), 2);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_removal_the_router_refuses_keeps_the_rule_and_the_old_plan() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    served.add_rule(v1::RuleList::Always, "example.com").await;
    served
        .add_rule(v1::RuleList::Always, "app:/usr/bin/firefox")
        .await;
    let before = stored_and_listed(&place, &mut served).await;
    served.router.refuse_plans(Some("ip is not installed"));

    let removed = served
        .client
        .remove_rule(v1::RemoveRuleRequest {
            rule: Some(rule("example.com")),
        })
        .await
        .unwrap()
        .into_inner();

    let Some(v1::remove_rule_response::Result::Error(error)) = removed.result else {
        panic!("{removed:?}");
    };
    assert!(apply_failure(Some(error)).contains("ip is not installed"));
    assert_eq!(stored_and_listed(&place, &mut served).await, before);
    served.router.refuse_plans(None);
    let again = served
        .client
        .remove_rule(v1::RemoveRuleRequest {
            rule: Some(rule("example.com")),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        again.result,
        Some(v1::remove_rule_response::Result::RemovedFrom(_))
    ));
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_connect_the_router_refuses_leaves_the_agent_off_with_its_rules() {
    let place = Place::new();
    let mut served = place.serve_placing().await;
    served.import(node_bundle(), false).await;
    served
        .add_rule(v1::RuleList::Always, "app:/usr/bin/firefox")
        .await;
    let before = stored_and_listed(&place, &mut served).await;
    served.router.refuse_plans(Some("nft is not installed"));

    let connected = served
        .client
        .connect(v1::ConnectRequest { selection: None })
        .await
        .unwrap()
        .into_inner();

    let Some(v1::connect_response::Result::Error(error)) = connected.result else {
        panic!("{connected:?}");
    };
    assert_eq!(agent_error(Some(error)), AgentError::AgentFailure);
    let status = served
        .until(|status| status.connection == ConnectionState::Off)
        .await;
    assert_eq!(status.app_rules.stored, 1);
    assert_eq!(stored_and_listed(&place, &mut served).await, before);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_rule_for_an_unknown_profile_or_on_never_with_one_is_refused() {
    let place = Place::new();
    let mut served = place.serve().await;
    let request = |list: v1::RuleList| v1::AddRuleRequest {
        list: list.into(),
        value: "app:/usr/bin/firefox".to_owned(),
        domain_match: v1::DomainMatch::WithSubdomains.into(),
        profile: Some("work".to_owned()),
    };

    let unknown = served
        .client
        .add_rule(request(v1::RuleList::Always))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::add_rule_response::Result::Error(error)) = unknown.result else {
        panic!("a rule for a profile this device does not have is refused");
    };
    assert!(matches!(
        agent_error(Some(error)),
        AgentError::ProfileNotFound { profile } if profile == "work"
    ));

    let never = served
        .client
        .add_rule(request(v1::RuleList::Never))
        .await
        .unwrap_err();
    assert_eq!(never.code(), tonic::Code::InvalidArgument);
    assert!(place.saved().rules.is_empty());
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_restart_restores_profile_rules_and_connection() {
    let place = Place::new();
    let mut first = place.serve().await;
    first.add_rule(v1::RuleList::Always, "example.com").await;
    first.import(node_bundle(), true).await;
    first.until(is_connected).await;
    first.stop().await;

    let mut second = place.serve().await;
    let status = second.until(is_connected).await;
    assert_eq!(status.rules.always, 1);
    assert_eq!(
        status.selection.map(|selection| selection.profile),
        Some(Profile::Lan)
    );
    assert!(second.tunnel.ups() > 0);
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_lan_direct_is_on_until_switched_shown_and_kept_across_a_restart() {
    let place = Place::new();
    let mut first = place.serve().await;
    first.until(|status| status.lan_direct == Some(true)).await;
    let answer = first
        .client
        .set_lan_direct(v1::SetLanDirectRequest { enabled: false })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        answer.result,
        Some(v1::set_lan_direct_response::Result::Done(v1::Done {}))
    );
    first.until(|status| status.lan_direct == Some(false)).await;
    assert_eq!(place.saved().lan_direct, Some(false));
    first.stop().await;

    let mut second = place.serve().await;
    second
        .until(|status| status.lan_direct == Some(false))
        .await;
    second.stop().await;
}

/// Waits until the runtime folder has `name`.
async fn until_file(place: &Place, name: &str) {
    let path = place.run.path().join(name);
    let found = async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(WAIT, found).await.expect("the file came in time");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_upgrade_restart_hands_wireguard_over_and_the_next_run_takes_it() {
    let place = Place::new();
    let mut first = place.serve().await;
    first.import(node_bundle(), true).await;
    first.until(is_connected).await;
    until_file(&place, READY_FILE).await;
    std::fs::write(place.run.path().join(HANDOVER_FILE), b"").unwrap();
    let old = Arc::clone(&first.tunnel);
    first.stop().await;
    assert_eq!(old.hand_overs(), 1);
    assert_eq!(old.downs(), 0, "a hand-over leaves WireGuard up");
    assert!(place.run.path().join(LEFT_FILE).exists());

    let tunnel = Arc::new(FakeTunnel::default());
    tunnel.left_up.store(true, Ordering::Relaxed);
    let mut second = place.serve_with(Arc::clone(&tunnel)).await;
    second.until(is_connected).await;
    until_file(&place, READY_FILE).await;
    assert_eq!((tunnel.adopts(), tunnel.ups()), (1, 0));
    for name in [LEFT_FILE, HANDOVER_FILE] {
        assert!(!place.run.path().join(name).exists(), "{name} is used once");
    }

    second.stop().await;
    assert_eq!(tunnel.downs(), 1, "a plain stop takes WireGuard down");
    assert!(!place.run.path().join(LEFT_FILE).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_hand_over_the_next_run_cannot_take_brings_wireguard_up_anew() {
    let place = Place::new();
    let mut first = place.serve().await;
    first.import(node_bundle(), true).await;
    first.until(is_connected).await;
    std::fs::write(place.run.path().join(HANDOVER_FILE), b"").unwrap();
    first.stop().await;

    let mut second = place.serve().await;
    second.until(is_connected).await;
    assert_eq!((second.tunnel.adopts(), second.tunnel.ups()), (1, 1));
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_address_change_while_off_is_refused_over_the_pipe() {
    let place = Place::new();
    let mut served = place.serve().await;
    let answer = served
        .client
        .request_address(v1::RequestAddressRequest { host: 20 })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::request_address_response::Result::Error(error)) = answer.result else {
        panic!("an address change while off must be refused");
    };
    assert_eq!(agent_error(Some(error)), AgentError::NotConnected);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_stop_ends_open_status_streams() {
    let place = Place::new();
    let mut served = place.serve().await;
    let mut stream = served
        .client
        .watch_status(v1::WatchStatusRequest {})
        .await
        .unwrap()
        .into_inner();
    stream.message().await.unwrap().expect("the first status");
    served.stop().await;
    // Statuses published before the stop may still be in flight; the stream must end after them.
    let ended = timeout(WAIT, async {
        while let Ok(Some(_)) = stream.message().await {}
    });
    ended.await.expect("the stream ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_diagnostics_export_holds_status_and_logs_but_no_secret() {
    let profile = sample_profile();
    let cdn = profile.cdn.clone().unwrap();
    let secrets = [
        profile.server.address.to_string(),
        profile.server.reality_sni.as_str().to_owned(),
        profile.server.reality_public_key.to_text(),
        profile.server.short_id.expose_text().to_string(),
        profile.server.wg_public_key.to_text(),
        profile.wg_private_key.expose_text().to_string(),
        profile.vless_uuid.expose_text().to_string(),
        cdn.domain.as_str().to_owned(),
        cdn.path.as_str().to_owned(),
        "104.16.1.1".to_owned(),
    ];
    let place = Place::new();
    {
        let mut writer = place.diagnostics.log_ring.make_writer();
        for secret in &secrets {
            writeln!(writer, "INFO a line that leaks {secret}").unwrap();
        }
    }
    let mut served = place.serve().await;
    served.import(node_bundle(), true).await;
    served.until(is_connected).await;

    let answer = served
        .client
        .export_diagnostics(v1::ExportDiagnosticsRequest {
            client: "GrouPN for tests 0.0.0".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();

    let Some(v1::export_diagnostics_response::Result::Report(report)) = answer.result else {
        panic!("the export is refused");
    };
    assert!(report.file_name.starts_with("GrouPN-diagnostics-"));
    assert!(report.text.contains("App         GrouPN for tests 0.0.0"));
    assert!(
        report
            .text
            .contains("connection  connected (lan via reality)")
    );
    assert!(report.text.contains("connected (lan via reality)\n"));
    assert!(report.text.contains("a line that leaks [server]"));
    assert!(report.text.contains("automatic  on\n"));
    for secret in &secrets {
        assert!(
            !report.text.contains(secret.as_str()),
            "{secret} left in the export"
        );
    }
    served.stop().await;
}

#[tokio::test]
async fn test_auto_update_starts_on_and_its_switch_is_saved() {
    let place = Place::new();
    let mut served = place.serve().await;

    let updates = served.updates().await;
    assert!(updates.enabled);
    assert_eq!(updates.installed_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(updates.last_check, None);

    let answer = served
        .client
        .set_auto_update(v1::SetAutoUpdateRequest { enabled: false })
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        answer.result,
        Some(v1::set_auto_update_response::Result::Done(_))
    ));
    assert!(!served.updates().await.enabled);
    let saved = std::fs::read_to_string(place.state.path().join(UPDATE_FILE)).unwrap();
    assert!(saved.contains("\"enabled\": false"), "{saved}");
    served.stop().await;

    let mut served = place.serve().await;
    assert!(!served.updates().await.enabled);
    served.stop().await;
}
