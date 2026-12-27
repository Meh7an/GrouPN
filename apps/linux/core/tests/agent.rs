//! The gateway and the status loop against the fake agent, over a real Unix socket.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use contract::{AgentError, Error, ServiceLevelChange, v1::UpdateResult};
use fake_agent::{
    FakeAgent, Options, Scenario, Timings,
    transport::{self, Endpoint},
};
use groupn_linux_core::{
    CallFailure,
    admin::{
        AdminAnswer, AdminDone, AdminFailure, AdminRequest,
        ssh::{SshAgentClient, SshKey},
    },
    agent::{GRACE, Gateway, StatusEvent, follow_status},
    app_adapters::AppAdaptersCall,
    first_run::ImportRequest,
    hubs::HubCall,
    rules::RuleChange,
    updates,
};
use shared::{
    AccessLevel, AdapterException, AdapterId, AdapterRule, AdminAction, AppId, AuditOutcome,
    CdnPort, CdnSettings, ConnectionState, DeviceKind, DomainMatch, Exit, HostNumber, LoggedEntry,
    Peer, Profile, Protocol, RoutingRule, RuleCounts, RuleListKind, ServiceSpec,
    api::{ApiError, CDN_OFF_STEP, CDN_ON_STEP},
};
use ssh_key::{PrivateKey, Signature, SigningKey, private::Ed25519Keypair};
use tokio::sync::{Notify, mpsc};

const NODE: &[u8] = include_bytes!("../../../../fake-agent/fixtures/laptop-07.groupn");
const PHONE: &[u8] = include_bytes!("../../../../fake-agent/fixtures/phone-03.groupn");
const WAIT: Duration = Duration::from_secs(5);

/// Removes the socket file when the test ends.
struct SocketFile(PathBuf);

impl Drop for SocketFile {
    fn drop(&mut self) {
        // The file is gone already if the listener never bound it.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Gives each test its own socket in the temp folder, so tests run in parallel.
fn unique_endpoint() -> Endpoint {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Endpoint::named(&format!("groupn-linux-test-{}-{n}", std::process::id()))
}

fn start(scenario: Scenario, connect: Duration) -> (Gateway, SocketFile) {
    serve(fake(scenario, connect))
}

fn fake(scenario: Scenario, connect: Duration) -> FakeAgent {
    FakeAgent::new(Options {
        scenario,
        connect_fails: false,
        timings: Timings {
            connect,
            reconnect: connect,
            ..Timings::default()
        },
        log: false,
    })
}

fn serve(agent: FakeAgent) -> (Gateway, SocketFile) {
    let endpoint = unique_endpoint();
    let incoming = transport::listen(&endpoint).unwrap();
    tokio::spawn(transport::serve(agent, incoming));
    let path = endpoint.path().to_owned();
    (Gateway::new(path.clone()), SocketFile(path))
}

async fn next(events: &mut mpsc::UnboundedReceiver<StatusEvent>) -> StatusEvent {
    tokio::time::timeout(WAIT, events.recv())
        .await
        .unwrap()
        .unwrap()
}

/// Waits for a status that passes `check`, skipping the ones before it.
async fn status_where(
    events: &mut mpsc::UnboundedReceiver<StatusEvent>,
    check: impl Fn(&shared::AgentStatus) -> bool,
) -> shared::AgentStatus {
    loop {
        if let StatusEvent::Status(status) = next(events).await
            && check(&status)
        {
            return *status;
        }
    }
}

fn follow(gateway: Gateway, retry: std::sync::Arc<Notify>) -> mpsc::UnboundedReceiver<StatusEvent> {
    let (sender, receiver) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        follow_status(&gateway, &retry, |event| {
            let _ = sender.send(event);
        })
        .await;
    });
    receiver
}

#[tokio::test]
async fn test_first_run_preview_import_and_connect_through_the_stream() {
    let (gateway, _socket) = start(Scenario::FirstRun, Duration::from_millis(50));
    let mut events = follow(gateway.clone(), Default::default());

    let first = status_where(&mut events, |_| true).await;
    assert!(first.selection.is_none());

    let refused = gateway.preview_bundle(PHONE.to_vec()).await.unwrap_err();
    assert!(matches!(
        refused,
        CallFailure::Refused(Error::Agent(AgentError::BundleForPhone { .. }))
    ));

    let summary = gateway.preview_bundle(NODE.to_vec()).await.unwrap();
    assert_eq!(summary.peer.name().as_str(), "laptop-07");

    gateway
        .import_bundle(ImportRequest {
            bundle: NODE.to_vec(),
            start_profile: Profile::Lan,
            connect: true,
            name: None,
            connect_after: None,
        })
        .await
        .unwrap();
    let connected = status_where(&mut events, |status| {
        matches!(status.connection, ConnectionState::Connected { .. })
    })
    .await;
    assert_eq!(connected.selection.unwrap().profile, Profile::Lan);

    gateway.disconnect().await.unwrap();
    status_where(&mut events, |status| {
        status.connection == ConnectionState::Off
    })
    .await;
}

#[tokio::test]
async fn test_connect_twice_while_connecting_is_refused_busy() {
    let (gateway, _socket) = start(Scenario::Ready, Duration::from_secs(5));

    gateway.connect().await.unwrap();
    let second = gateway.connect().await;

    assert!(matches!(
        second,
        Err(CallFailure::Refused(Error::Agent(AgentError::Busy)))
    ));
}

#[tokio::test]
async fn test_profile_and_exit_switches_reach_the_stream() {
    let (gateway, _socket) = start(Scenario::Ready, Duration::from_millis(50));
    let mut events = follow(gateway.clone(), Default::default());

    gateway.set_profile(Profile::Lan).await.unwrap();
    let picked = status_where(&mut events, |status| {
        status
            .selection
            .is_some_and(|selection| selection.profile == Profile::Lan)
    })
    .await;
    assert_eq!(picked.connection, ConnectionState::Off);

    let refused = gateway.set_exit(Exit::Cdn).await;
    assert_eq!(
        refused,
        Err(CallFailure::Refused(Error::Agent(
            AgentError::ExitUnavailable { exit: Exit::Cdn }
        )))
    );
}

#[tokio::test]
async fn test_lan_lists_need_a_connected_lan() {
    let (gateway, _socket) = start(Scenario::Ready, Duration::from_millis(50));

    let refused = gateway.list_lan().await;
    assert!(matches!(refused, Err(CallFailure::Refused(_))));

    let (gateway, _socket) = start(Scenario::Connected, Duration::from_millis(50));
    let (peers, services) = gateway.list_lan().await.unwrap();
    assert_eq!(peers.peers.len(), 6);
    // The sample's six, plus this device's announced Game server, which the app leaves out.
    assert_eq!(services.len(), 7);
}

#[tokio::test]
async fn test_devices_of_every_hub_are_listed_unless_the_agent_is_older() {
    let agent = fake(Scenario::Hubs, Duration::from_millis(50));
    let (gateway, _socket) = serve(agent.clone());

    let list = gateway.list_devices().await.unwrap().unwrap();
    assert_eq!(list.hubs.len(), 2);
    assert_eq!(list.devices.len(), 7);

    agent.set_lists_devices(false);
    assert_eq!(gateway.list_devices().await, Ok(None));
}

#[tokio::test]
async fn test_hub_changes_reach_the_agent() {
    let (gateway, _socket) = start(Scenario::Hubs, Duration::from_millis(50));
    let mut events = follow(gateway.clone(), Default::default());
    let first = status_where(&mut events, |_| true).await;
    let id = |name: &str| {
        first
            .profiles
            .iter()
            .find(|hub| hub.name.as_str() == name)
            .unwrap()
            .id
    };
    let (office, lab) = (id("office"), id("lab"));

    let overlap = gateway.change_hub(HubCall::Connect(lab)).await;
    assert!(matches!(
        overlap,
        Err(CallFailure::Refused(Error::Agent(
            AgentError::ProfileConflict { .. }
        )))
    ));
    gateway
        .change_hub(HubCall::Disconnect(office))
        .await
        .unwrap();
    gateway.change_hub(HubCall::Select(office)).await.unwrap();
    gateway
        .change_hub(HubCall::Rename(lab, "bench".to_owned()))
        .await
        .unwrap();
    let changed = status_where(&mut events, |status| {
        status
            .profiles
            .iter()
            .any(|hub| hub.name.as_str() == "bench")
    })
    .await;
    let selected = changed.profiles.iter().find(|hub| hub.selected).unwrap();
    assert_eq!(selected.id, office);

    gateway.change_hub(HubCall::Remove(lab)).await.unwrap();
    let removed = status_where(&mut events, |status| status.profiles.len() == 2).await;
    assert!(removed.profiles.iter().all(|hub| hub.id != lab));
    assert!(matches!(
        gateway.change_hub(HubCall::Select(lab)).await,
        Err(CallFailure::Refused(Error::Agent(
            AgentError::ProfileNotFound { .. }
        )))
    ));
}

#[tokio::test]
async fn test_a_rule_goes_through_the_hub_it_names() {
    let (gateway, _socket) = start(Scenario::Hubs, Duration::from_millis(50));
    let mut events = follow(gateway.clone(), Default::default());
    let status = status_where(&mut events, |_| true).await;
    let office = status
        .profiles
        .iter()
        .find(|hub| hub.name.as_str() == "office")
        .unwrap()
        .id;

    let rule = gateway
        .add_rule(
            RuleListKind::Always,
            "tcp/8443",
            DomainMatch::Exact,
            Some(office.to_text()),
        )
        .await
        .unwrap();
    assert_eq!(gateway.list_rules().await.unwrap().via(&rule), Some(office));

    let same = gateway
        .update_rule(
            rule,
            RuleListKind::Always,
            "udp/8443",
            DomainMatch::Exact,
            None,
        )
        .await
        .unwrap();
    assert_eq!(gateway.list_rules().await.unwrap().via(&same), Some(office));

    let cleared = gateway
        .update_rule(
            same,
            RuleListKind::Always,
            "udp/8443",
            DomainMatch::Exact,
            Some(String::new()),
        )
        .await
        .unwrap();
    assert_eq!(gateway.list_rules().await.unwrap().via(&cleared), None);
}

#[tokio::test]
async fn test_a_service_level_and_adapter_rules_reach_the_agent() {
    let (gateway, _socket) = start(Scenario::Connected, Duration::from_millis(50));

    gateway
        .set_service_level(ServiceLevelChange {
            peer: "desk-01".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: 3389.try_into().unwrap(),
            level: Some(AccessLevel::Full),
            profile: None,
        })
        .await
        .unwrap();
    let (_, services) = gateway.list_lan().await.unwrap();
    let desktop = services
        .iter()
        .find(|view| view.entry.service.port.get() == 3389)
        .unwrap();
    assert_eq!(desktop.local_level, Some(AccessLevel::Full));
    let live = gateway.list_services().await.unwrap();
    assert_eq!(live.services.len(), services.len());

    let id: AdapterId = "wlp2s0".parse().unwrap();
    gateway
        .set_adapter_rule(
            &id,
            AdapterRule::Prefer {
                priority: 10.try_into().unwrap(),
            },
        )
        .await
        .unwrap();
    gateway.clear_adapter_rule(&id).await.unwrap();
}

#[tokio::test]
async fn test_an_apps_own_adapters_reach_the_agent_unless_it_is_older() {
    let agent = fake(Scenario::Connected, Duration::from_millis(50));
    let (gateway, _socket) = serve(agent.clone());
    let app: AppId = "/usr/bin/firefox".parse().unwrap();
    let wifi: AdapterId = "wlp2s0".parse().unwrap();

    assert_eq!(gateway.knows_app_adapters().await, Ok(true));
    let exception = AdapterException::new(app.clone(), [wifi.clone()]).unwrap();
    gateway
        .change_app_adapters(AppAdaptersCall::Set(exception))
        .await
        .unwrap();
    let shown = agent.status().adapter_exceptions;
    assert_eq!(shown.len(), 1);
    assert_eq!((&shown[0].app, &shown[0].adapters[0].id), (&app, &wifi));

    let file = b"[app adapters]\napp:/usr/bin/vlc\nprefer 1 wlp2s0\n".to_vec();
    let report = gateway.import_rules(file, true).await.unwrap();
    assert_eq!((report.adapters, report.apps), (0, 1));

    gateway
        .change_app_adapters(AppAdaptersCall::Clear(app))
        .await
        .unwrap();
    assert!(agent.status().adapter_exceptions.is_empty());

    agent.set_has_exceptions(false);
    assert_eq!(gateway.knows_app_adapters().await, Ok(false));
}

/// A fixed ed25519 key, made in memory for the test.
fn private_key(seed: u8, comment: &str) -> PrivateKey {
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]));
    key.set_comment(comment);
    key
}

fn field(bytes: &[u8]) -> Vec<u8> {
    let length = u32::try_from(bytes.len()).unwrap();
    [length.to_be_bytes().as_slice(), bytes].concat()
}

/// The bound brings `SigningKey`'s supertrait `Signer` into reach without naming its crate.
fn raw_signature<K: SigningKey>(key: &K, data: &[u8]) -> Signature {
    key.try_sign(data).unwrap()
}

/// Answers one SSH agent request as ssh-agent does, holding only `key`.
fn ssh_agent_answer(key: &PrivateKey, request: &[u8]) -> Vec<u8> {
    let blob = key.public_key().to_bytes().unwrap();
    match request.first() {
        Some(11) => [
            vec![12],
            1_u32.to_be_bytes().to_vec(),
            field(&blob),
            field(key.comment().as_bytes()),
        ]
        .concat(),
        Some(13) => {
            let key_length = u32::from_be_bytes(request[1..5].try_into().unwrap()) as usize;
            let rest = &request[5 + key_length..];
            let data_length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let signature = raw_signature(key, &rest[4..4 + data_length]);
            let blob = [
                field(signature.algorithm().as_str().as_bytes()),
                field(signature.as_bytes()),
            ]
            .concat();
            [vec![14], field(&blob)].concat()
        }
        _ => vec![5],
    }
}

/// An SSH agent on a Unix socket that holds `key`, serving until the test ends.
fn start_ssh_agent(key: PrivateKey) -> (SshAgentClient, SocketFile) {
    use std::{
        io::{Read as _, Write as _},
        os::unix::net::UnixListener,
    };

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "groupn-linux-ssh-agent-{}-{n}.sock",
        std::process::id()
    ));
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let mut length = [0; 4];
            if stream.read_exact(&mut length).is_err() {
                continue;
            }
            let mut request = vec![0; u32::from_be_bytes(length) as usize];
            if stream.read_exact(&mut request).is_err() {
                continue;
            }
            let _ = stream.write_all(&field(&ssh_agent_answer(&key, &request)));
        }
    });
    (SshAgentClient::new(Some(path.clone())), SocketFile(path))
}

#[tokio::test]
async fn test_admin_actions_are_signed_by_the_ssh_agent_and_verified() {
    let admin = private_key(7, "you@laptop-07");
    let line = admin.public_key().to_openssh().unwrap();
    let agent = fake(Scenario::Connected, Duration::from_millis(50))
        .with_admin_key(&line)
        .unwrap();
    let (gateway, _socket) = serve(agent);
    let (ssh, _ssh_socket) = start_ssh_agent(admin);

    let keys = ssh.list_keys().await.unwrap();
    assert_eq!(keys.others, 0);
    let key: SshKey = keys.usable[0].clone();
    assert_eq!(key.comment(), "you@laptop-07");
    let run = |action| {
        let request = AdminRequest {
            key: key.clone(),
            action,
            overlay: shared::Overlay::DEFAULT,
        };
        gateway.admin(&ssh, request)
    };

    assert_eq!(run(AdminAction::Unlock).await, Ok(AdminDone::Done));
    let peer = Peer::new(
        "test-01".parse().unwrap(),
        DeviceKind::Node,
        HostNumber::new(30).unwrap(),
        vec![],
    )
    .unwrap();
    assert_eq!(
        run(AdminAction::AddPeer { peer }).await,
        Ok(AdminDone::PeerAdded(Some("test-01".to_owned())))
    );
    assert_eq!(gateway.list_peers().await.unwrap().peers.len(), 7);
    let name: shared::PeerName = "test-01".parse().unwrap();
    let Ok(AdminDone::BundleExported(files, None)) =
        run(AdminAction::ExportBundle { name: name.clone() }).await
    else {
        panic!("no bundle came back");
    };
    assert_eq!(files.len(), 1);
    assert_eq!(
        run(AdminAction::RevokePeer { name }).await,
        Ok(AdminDone::Done)
    );
    assert_eq!(gateway.list_peers().await.unwrap().peers.len(), 6);

    let log = gateway.get_audit_log(200).await.unwrap();
    assert_eq!(log.entries.len(), 4);
    let entries: Vec<_> = log
        .entries
        .iter()
        .map(|entry| match entry {
            LoggedEntry::Known(entry) => entry,
            LoggedEntry::Newer(entry) => panic!("{entry:?}"),
        })
        .collect();
    assert!(matches!(entries[0].action, AdminAction::RevokePeer { .. }));
    assert!(
        entries
            .iter()
            .all(|entry| entry.outcome == AuditOutcome::Done)
    );
}

/// The fake agent with an admin key, and an SSH agent holding that key.
fn admin_fixture() -> (Gateway, SshAgentClient, [SocketFile; 2]) {
    let admin = private_key(7, "you@laptop-07");
    let agent = fake(Scenario::Connected, Duration::from_millis(50))
        .with_admin_key(&admin.public_key().to_openssh().unwrap())
        .unwrap();
    let (gateway, socket) = serve(agent);
    let (ssh, ssh_socket) = start_ssh_agent(admin);
    (gateway, ssh, [socket, ssh_socket])
}

async fn run_admin(gateway: &Gateway, ssh: &SshAgentClient, action: AdminAction) -> AdminAnswer {
    let key = ssh.list_keys().await.unwrap().usable.remove(0);
    let overlay = shared::Overlay::DEFAULT;
    gateway
        .admin(
            ssh,
            AdminRequest {
                key,
                action,
                overlay,
            },
        )
        .await
}

#[tokio::test]
async fn test_a_peers_services_are_replaced_by_a_signed_whole_list() {
    let (gateway, ssh, _sockets) = admin_fixture();
    let web = ServiceSpec {
        name: "Web".parse().unwrap(),
        protocol: Protocol::Tcp,
        port: 8443.try_into().unwrap(),
        level: Default::default(),
    };

    let answer = run_admin(
        &gateway,
        &ssh,
        AdminAction::SetPeerServices {
            name: "nas-04".parse().unwrap(),
            services: vec![web.clone()],
        },
    )
    .await;

    assert_eq!(answer, Ok(AdminDone::Done));
    let (_, services) = gateway.list_lan().await.unwrap();
    let nas: Vec<&ServiceSpec> = services
        .iter()
        .filter(|view| view.entry.peer.as_str() == "nas-04")
        .map(|view| &view.entry.service)
        .collect();
    assert_eq!(nas, [&web]);
}

#[tokio::test]
async fn test_a_peers_names_are_replaced_by_a_signed_whole_list_and_an_older_hub_says_so() {
    let admin = private_key(7, "you@laptop-07");
    let agent = fake(Scenario::Hubs, Duration::from_millis(50))
        .with_admin_key(&admin.public_key().to_openssh().unwrap())
        .unwrap();
    let (gateway, _socket) = serve(agent.clone());
    let (ssh, _ssh_socket) = start_ssh_agent(admin);
    let set = || AdminAction::SetPeerNames {
        name: "nas-04".parse().unwrap(),
        names: vec!["cloud".parse().unwrap()],
    };
    let names = async || {
        let list = gateway.list_peer_names().await.unwrap().unwrap();
        let home = list
            .entries
            .into_iter()
            .filter(|entry| entry.peer.as_str() == "nas-04" && entry.hub_name.as_str() == "home");
        home.map(|entry| entry.name.to_string()).collect::<Vec<_>>()
    };

    assert_eq!(names().await, ["nas-04", "bank", "files"]);
    let answer = run_admin(&gateway, &ssh, set()).await;
    assert_eq!(answer, Ok(AdminDone::Done));
    assert_eq!(names().await, ["nas-04", "cloud"]);

    agent.set_hub_takes_names("home", false).unwrap();
    assert_eq!(gateway.list_peers().await.unwrap().names, None);
    let Err(AdminFailure::Call(old)) = run_admin(&gateway, &ssh, set()).await else {
        panic!("an older hub takes no names");
    };
    assert!(groupn_linux_core::names::describe(&old).starts_with("home is too old"));

    agent.set_names(None);
    assert_eq!(gateway.list_peer_names().await, Ok(None));
}

#[tokio::test]
async fn test_server_settings_are_read_and_a_cdn_change_returns_its_root_step() {
    let (gateway, ssh, _sockets) = admin_fixture();
    let settings = gateway.get_server_settings().await.unwrap();
    assert_eq!(settings.reality_sni.as_str(), "www.example.com");
    assert_eq!(settings.cdn, None);
    let cdn = |port| {
        Some(CdnSettings {
            domain: "cdn.example.com".parse().unwrap(),
            origin_port: CdnPort::new(port).unwrap(),
            edge: None,
        })
    };
    let step = |step: &str| Ok(AdminDone::SettingsChanged(Some(step.to_owned())));

    let on = run_admin(&gateway, &ssh, AdminAction::SetCdn { cdn: cdn(2053) }).await;
    assert_eq!(on, step(CDN_ON_STEP));
    let read = gateway.get_server_settings().await.unwrap();
    assert_eq!(read.cdn, cdn(2053));

    let moved = run_admin(&gateway, &ssh, AdminAction::SetCdn { cdn: cdn(8443) }).await;
    assert!(matches!(
        moved,
        Err(AdminFailure::Call(CallFailure::Refused(Error::Server(
            ApiError::Invalid { .. }
        ))))
    ));

    let sni = AdminAction::SetRealitySni {
        sni: "www.example.org".parse().unwrap(),
    };
    assert_eq!(
        run_admin(&gateway, &ssh, sni).await,
        Ok(AdminDone::SettingsChanged(None))
    );
    let off = run_admin(&gateway, &ssh, AdminAction::SetCdn { cdn: None }).await;
    assert_eq!(off, step(CDN_OFF_STEP));
    let read = gateway.get_server_settings().await.unwrap();
    assert_eq!(read.reality_sni.as_str(), "www.example.org");
    assert_eq!(read.cdn, None);
}

#[tokio::test]
async fn test_a_key_off_the_admin_list_is_refused_after_signing() {
    let admin = private_key(7, "you@laptop-07");
    let agent = fake(Scenario::Connected, Duration::from_millis(50))
        .with_admin_key(&admin.public_key().to_openssh().unwrap())
        .unwrap();
    let (gateway, _socket) = serve(agent);
    let (ssh, _ssh_socket) = start_ssh_agent(private_key(8, "someone@else"));
    let key = ssh.list_keys().await.unwrap().usable.remove(0);

    let refused = gateway
        .admin(
            &ssh,
            AdminRequest {
                key,
                action: AdminAction::Unlock,
                overlay: shared::Overlay::DEFAULT,
            },
        )
        .await;

    assert_eq!(
        refused,
        Err(AdminFailure::Call(CallFailure::Refused(Error::Server(
            ApiError::KeyNotAdmin
        ))))
    );
}

#[tokio::test]
async fn test_address_change_moves_this_device_to_a_free_number() {
    let (gateway, _socket) = start(Scenario::Connected, Duration::from_millis(50));

    let free = gateway.list_free_addresses().await.unwrap();
    let host = free.hosts[0];
    let lease = gateway.request_address(host).await.unwrap();
    assert_eq!(lease.host, host);

    let taken = HostNumber::new(22).unwrap();
    let refused = gateway.request_address(taken).await;
    assert!(matches!(
        refused,
        Err(CallFailure::Refused(Error::Server(
            ApiError::AddressTaken { .. }
        )))
    ));
}

#[tokio::test]
async fn test_local_services_are_read_and_replaced_whole() {
    let (gateway, _socket) = start(Scenario::Ready, Duration::from_millis(50));

    let mut services = gateway.list_local_services().await.unwrap();
    assert_eq!(services.len(), 2);

    services.remove(0);
    let saved = gateway.set_local_services(services.clone()).await.unwrap();
    assert_eq!(saved, services);
    assert_eq!(gateway.list_local_services().await.unwrap(), services);
}

#[tokio::test]
async fn test_rules_are_added_moved_removed_imported_and_exported() {
    let (gateway, _socket) = start(Scenario::Rules, Duration::from_millis(50));
    let sample = gateway.list_rules().await.unwrap();
    assert_eq!(
        sample.counts(),
        RuleCounts {
            always: 3,
            never: 2
        }
    );

    let added = gateway
        .add_rule(
            RuleListKind::Never,
            "cdn.example.net",
            DomainMatch::Exact,
            None,
        )
        .await
        .unwrap();
    assert_eq!(added.to_string(), "cdn.example.net");
    let twice = gateway
        .add_rule(
            RuleListKind::Always,
            "cdn.example.net",
            DomainMatch::Exact,
            None,
        )
        .await;
    assert!(matches!(twice, Err(CallFailure::Refused(Error::Rule(_)))));

    let moved = gateway
        .update_rule(
            added,
            RuleListKind::Always,
            "203.0.113.9/32",
            DomainMatch::WithSubdomains,
            None,
        )
        .await
        .unwrap();
    assert_eq!(moved.to_string(), "203.0.113.9");
    gateway.remove_rule(moved.clone()).await.unwrap();
    assert!(matches!(
        gateway.remove_rule(moved).await,
        Err(CallFailure::Refused(Error::Agent(
            AgentError::RuleNotFound { .. }
        )))
    ));

    let file = b"[never]\nexample.com\nnew.example.net\n".to_vec();
    let report = gateway.import_rules(file.clone(), true).await.unwrap();
    let preview = &report.rules;
    assert_eq!(
        preview.added,
        RuleCounts {
            always: 0,
            never: 1
        }
    );
    assert_eq!(preview.skipped.len(), 1);
    assert_eq!(gateway.list_rules().await.unwrap(), sample);
    let imported = gateway.change_rules(RuleChange::Import(file)).await;
    assert_eq!(imported.change, Ok(Some(report)));
    let lists = imported.lists.unwrap().unwrap();
    assert_eq!(
        lists.counts(),
        RuleCounts {
            always: 3,
            never: 3
        }
    );

    let removed = RoutingRule::parse("203.0.113.9", DomainMatch::WithSubdomains).unwrap();
    let refused = gateway.change_rules(RuleChange::Remove(removed)).await;
    assert!(refused.change.is_err());
    assert_eq!(refused.lists, None);

    let exported = gateway.export_rules().await.unwrap();
    assert_eq!(exported.name, shared::RULES_FILE_NAME);
    assert!(
        String::from_utf8(exported.content)
            .unwrap()
            .contains("new.example.net")
    );
}

#[tokio::test]
async fn test_missing_socket_is_lost_then_unreachable_after_the_grace_and_retries_on_notify() {
    let endpoint = unique_endpoint();
    let gateway = Gateway::new(endpoint.path().to_owned());
    let retry = std::sync::Arc::new(Notify::new());
    let mut events = follow(gateway.clone(), retry.clone());

    assert_eq!(next(&mut events).await, StatusEvent::Lost);
    let lost_at = std::time::Instant::now();
    assert_eq!(gateway.connect().await, Err(CallFailure::Unavailable));
    let unreachable = tokio::time::timeout(GRACE + WAIT, events.recv()).await;
    assert_eq!(unreachable.unwrap(), Some(StatusEvent::Unreachable));
    let waited = lost_at.elapsed();
    assert!(
        waited >= GRACE - Duration::from_millis(100) && waited < GRACE + Duration::from_secs(1),
        "unreachable after {waited:?}"
    );

    retry.notify_one();
    assert_eq!(next(&mut events).await, StatusEvent::Unreachable);
}

#[tokio::test]
async fn test_an_agent_back_within_the_grace_is_never_unreachable() {
    let endpoint = unique_endpoint();
    let mut events = follow(Gateway::new(endpoint.path().to_owned()), Default::default());
    assert_eq!(next(&mut events).await, StatusEvent::Lost);

    tokio::time::sleep(Duration::from_millis(1200)).await;
    let incoming = transport::listen(&endpoint).unwrap();
    let _socket = SocketFile(endpoint.path().to_owned());
    tokio::spawn(transport::serve(
        fake(Scenario::Connected, Duration::from_millis(50)),
        incoming,
    ));

    assert!(matches!(next(&mut events).await, StatusEvent::Status(_)));
}

#[tokio::test]
async fn test_export_diagnostics_names_the_client_in_the_report() {
    let (gateway, _socket) = start(Scenario::CrashLoop, Duration::from_millis(50));

    let report = gateway
        .export_diagnostics("GrouPN for Linux 0.1.0".to_owned())
        .await
        .unwrap();

    assert!(report.file_name.ends_with(".txt"), "{}", report.file_name);
    assert!(report.text.contains("GrouPN for Linux 0.1.0"));
}

#[tokio::test]
async fn test_the_local_network_switch_reaches_the_agent() {
    let agent = fake(Scenario::Ready, Duration::from_millis(50));
    let (gateway, _socket) = serve(agent.clone());

    gateway.set_lan_direct(false).await.unwrap();
    assert_eq!(agent.status().lan_direct, Some(false));
    gateway.set_lan_direct(true).await.unwrap();
    assert_eq!(agent.status().lan_direct, Some(true));

    agent.set_lan_direct_as(None);
    assert_eq!(gateway.set_lan_direct(true).await, Err(CallFailure::Fault));
}

#[tokio::test]
async fn test_updates_read_switch_and_check_now() {
    let (gateway, _socket) = start(Scenario::Ready, Duration::from_millis(50));

    let read = gateway.read_updates().await.unwrap();
    assert!(updates::serves_updates(read.info.contract_revision));
    let first = read.updates.unwrap().unwrap();
    assert!(first.enabled);
    assert_eq!(first.last_check, None);
    assert!(!first.installed_version.is_empty());

    gateway.set_auto_update(false).await.unwrap();
    gateway.check_for_updates().await.unwrap();
    let after = gateway.get_updates().await.unwrap();
    assert!(!after.enabled);
    let check = after.last_check.unwrap();
    assert_eq!(check.result, i32::from(UpdateResult::UpToDate));
}
