//! The fake agent over its real transport, with the generated Rust client.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use contract::{AgentError, CONTRACT_REVISION, v1, v1::agent_client::AgentClient};
use fake_agent::{
    FakeAgent, Options, Scenario, Timings,
    transport::{self, Endpoint},
};
use hyper_util::rt::TokioIo;
use tonic::{
    Streaming,
    transport::{Channel, Uri},
};
use tower::service_fn;

const NODE: &[u8] = include_bytes!("../fixtures/laptop-07.groupn");
const PHONE: &[u8] = include_bytes!("../fixtures/phone-03.groupn");

/// Gives each test its own pipe or socket, so tests run in parallel.
fn unique_endpoint() -> Endpoint {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Endpoint::named(&format!(
        "groupn-fake-agent-test-{}-{n}",
        std::process::id()
    ))
}

async fn start(scenario: Scenario) -> (AgentClient<Channel>, SocketFile) {
    let timings = Timings {
        connect: Duration::from_millis(50),
        ..Timings::default()
    };
    let agent = FakeAgent::new(Options {
        scenario,
        connect_fails: false,
        timings,
        log: false,
    });
    let endpoint = unique_endpoint();
    let incoming = transport::listen(&endpoint).unwrap();
    tokio::spawn(transport::serve(agent, incoming));
    let client = AgentClient::new(connect(endpoint.clone()).await);
    (client, SocketFile(endpoint))
}

#[cfg(windows)]
async fn connect(endpoint: Endpoint) -> Channel {
    use tokio::net::windows::named_pipe::ClientOptions;

    let path = endpoint.path().to_owned();
    tonic::transport::Endpoint::from_static("http://localhost")
        .connect_with_connector(service_fn(move |_: Uri| {
            let path = path.clone();
            async move { ClientOptions::new().open(&path).map(TokioIo::new) }
        }))
        .await
        .unwrap()
}

#[cfg(unix)]
async fn connect(endpoint: Endpoint) -> Channel {
    use tokio::net::UnixStream;

    let path = endpoint.path().to_owned();
    tonic::transport::Endpoint::from_static("http://localhost")
        .connect_with_connector(service_fn(move |_: Uri| {
            let path = path.clone();
            async move { UnixStream::connect(&path).await.map(TokioIo::new) }
        }))
        .await
        .unwrap()
}

async fn next_status(stream: &mut Streaming<v1::WatchStatusResponse>) -> v1::AgentStatus {
    let message = tokio::time::timeout(Duration::from_secs(5), stream.message());
    message.await.unwrap().unwrap().unwrap().status.unwrap()
}

fn state(status: &v1::AgentStatus) -> v1::connection_state::State {
    status.connection.unwrap().state.unwrap()
}

#[tokio::test]
async fn test_first_run_import_and_connect_over_the_transport() {
    let (mut client, _socket) = start(Scenario::FirstRun).await;

    let info = client
        .get_agent_info(v1::GetAgentInfoRequest {})
        .await
        .unwrap();
    let Some(v1::get_agent_info_response::Result::Info(info)) = info.into_inner().result else {
        panic!("expected agent info");
    };
    assert_eq!(info.contract_revision, CONTRACT_REVISION);

    let mut stream = client
        .watch_status(v1::WatchStatusRequest {})
        .await
        .unwrap()
        .into_inner();
    let first = next_status(&mut stream).await;
    assert!(first.selection.is_none());
    assert!(first.address.is_none());

    let preview = client
        .preview_bundle(v1::PreviewBundleRequest {
            bundle: NODE.to_vec(),
        })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::preview_bundle_response::Result::Summary(summary)) = preview.result else {
        panic!("expected a summary");
    };
    let peer = summary.peer.unwrap();
    assert_eq!(peer.name, "laptop-07");
    assert_eq!(peer.host.unwrap().address, "10.66.0.21");

    client
        .import_bundle(v1::ImportBundleRequest {
            bundle: NODE.to_vec(),
            start_profile: v1::Profile::Full.into(),
            connect: true,
            name: None,
        })
        .await
        .unwrap();
    loop {
        let status = next_status(&mut stream).await;
        if let v1::connection_state::State::Connected(connected) = state(&status) {
            let selection = connected.selection.unwrap();
            assert_eq!(selection.profile(), v1::Profile::Full);
            assert_eq!(status.address.as_deref(), Some("10.66.0.21"));
            break;
        }
    }

    client.disconnect(v1::DisconnectRequest {}).await.unwrap();
    loop {
        let status = next_status(&mut stream).await;
        if matches!(state(&status), v1::connection_state::State::Off(_)) {
            break;
        }
    }
}

#[tokio::test]
async fn test_phone_bundle_is_refused_with_its_name() {
    let (mut client, _socket) = start(Scenario::FirstRun).await;
    let preview = client
        .preview_bundle(v1::PreviewBundleRequest {
            bundle: PHONE.to_vec(),
        })
        .await
        .unwrap()
        .into_inner();
    let Some(v1::preview_bundle_response::Result::Error(error)) = preview.result else {
        panic!("expected an error");
    };
    let error = contract::Error::try_from(error).unwrap();
    let contract::Error::Agent(AgentError::BundleForPhone { name }) = error else {
        panic!("expected BundleForPhone, got {error:?}");
    };
    assert_eq!(name.as_str(), "phone-03");
}

#[tokio::test]
async fn test_second_listener_on_one_name_is_refused() {
    let endpoint = unique_endpoint();
    let _socket = SocketFile(endpoint.clone());
    let _first = transport::listen(&endpoint).unwrap();
    // A pipe's first instance refuses a held name; a live socket is never removed.
    assert!(transport::listen(&endpoint).is_err());
}

/// Removes a test's socket file at the end; pipes vanish with their last handle.
struct SocketFile(Endpoint);

impl Drop for SocketFile {
    fn drop(&mut self) {
        if cfg!(unix) {
            // The file is gone already if the listener never bound it.
            let _ = std::fs::remove_file(self.0.path());
        }
    }
}
