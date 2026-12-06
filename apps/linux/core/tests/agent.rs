//! The gateway and the status loop against the fake agent, over a real Unix socket.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use contract::{AgentError, Error};
use fake_agent::{
    FakeAgent, Options, Scenario, Timings,
    transport::{self, Endpoint},
};
use groupn_linux_core::{
    CallFailure,
    agent::{Gateway, StatusEvent, follow_status},
    rules::RuleChange,
};
use shared::{
    ConnectionState, DomainMatch, Exit, HostNumber, Profile, RoutingRule, RuleCounts, RuleListKind,
    api::ApiError,
};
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
    let agent = FakeAgent::new(Options {
        scenario,
        connect_fails: false,
        timings: Timings {
            connect,
            reconnect: connect,
            ..Timings::default()
        },
        log: false,
    });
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
        follow_status(&gateway, &retry, Duration::from_secs(60), |event| {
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
        .import_bundle(NODE.to_vec(), Profile::Lan, true)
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
    assert_eq!(services.services.len(), 7);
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
        .add_rule(RuleListKind::Never, "cdn.example.net", DomainMatch::Exact)
        .await
        .unwrap();
    assert_eq!(added.to_string(), "cdn.example.net");
    let twice = gateway
        .add_rule(RuleListKind::Always, "cdn.example.net", DomainMatch::Exact)
        .await;
    assert!(matches!(twice, Err(CallFailure::Refused(Error::Rule(_)))));

    let moved = gateway
        .update_rule(
            added,
            RuleListKind::Always,
            "203.0.113.9/32",
            DomainMatch::WithSubdomains,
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
    let preview = gateway.import_rules(file.clone(), true).await.unwrap();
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
    assert_eq!(
        imported.change,
        Ok(Some(RuleCounts {
            always: 0,
            never: 1
        }))
    );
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
async fn test_missing_socket_reports_unreachable_and_retries_on_notify() {
    let endpoint = unique_endpoint();
    let gateway = Gateway::new(endpoint.path().to_owned());
    let retry = std::sync::Arc::new(Notify::new());
    let mut events = follow(gateway.clone(), retry.clone());

    assert_eq!(next(&mut events).await, StatusEvent::Unreachable);
    assert_eq!(gateway.connect().await, Err(CallFailure::Unavailable));

    retry.notify_one();
    assert_eq!(next(&mut events).await, StatusEvent::Unreachable);
}
