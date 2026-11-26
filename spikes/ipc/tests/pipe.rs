#![cfg(windows)]

use std::{
    io,
    os::windows::io::OwnedHandle,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use ipc_spike::{
    SpikeService, pipe,
    proto::{
        Caller, WatchRequest, WhoAmIRequest, spike_client::SpikeClient, spike_server::SpikeServer,
    },
    win_security::{self, Restriction},
};
use tokio::{net::windows::named_pipe::ServerOptions, task};
use tonic::transport::{Channel, Server};
use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

/// A caller that holds INTERACTIVE but neither its own user SID nor Administrators: what the
/// DACL sees from a normal user when the agent runs as SYSTEM.
const INTERACTIVE_ONLY: &[Restriction] = &[Restriction::User, Restriction::Administrators];
/// A caller that holds none of the SIDs the DACL allows.
const NOT_ALLOWED: &[Restriction] = &[
    Restriction::User,
    Restriction::Administrators,
    Restriction::Interactive,
];

static NEXT_PIPE: AtomicU32 = AtomicU32::new(0);

fn unique_name() -> String {
    let index = NEXT_PIPE.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\groupn-spike-test-{}-{index}", std::process::id())
}

fn sddl() -> String {
    win_security::pipe_sddl(&win_security::current_user_sid().expect("own SID"))
}

fn start_server() -> String {
    let name = unique_name();
    let incoming = pipe::incoming(&name, &sddl()).expect("first pipe instance");
    tokio::spawn(
        Server::builder()
            .add_service(SpikeServer::new(SpikeService))
            .serve_with_incoming(incoming),
    );
    name
}

fn token(restrictions: &[Restriction]) -> Arc<OwnedHandle> {
    Arc::new(win_security::restricted_token(restrictions).expect("restricted token"))
}

/// Runs `f` on a blocking thread that impersonates `token`.
async fn as_token<T: Send + 'static>(
    token: Arc<OwnedHandle>,
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    task::spawn_blocking(move || win_security::with_token(&token, f)?)
        .await
        .expect("blocking task joined")
}

async fn who_am_i(channel: Channel) -> Caller {
    SpikeClient::new(channel)
        .who_am_i(WhoAmIRequest {})
        .await
        .expect("WhoAmI answered")
        .into_inner()
}

fn interactive_or_skip() -> bool {
    let interactive = win_security::process_is_interactive().expect("membership check");
    if !interactive {
        eprintln!("skipped: this process's token has no INTERACTIVE group (a service or CI)");
    }
    interactive
}

fn assert_access_denied<T>(result: io::Result<T>) {
    let Err(error) = result else {
        panic!("the DACL must refuse this")
    };
    assert_eq!(
        error.raw_os_error(),
        Some(ERROR_ACCESS_DENIED as i32),
        "{error}"
    );
}

#[tokio::test]
async fn test_pipe_watch_streams_ticks_in_order() {
    let name = start_server();
    let channel = pipe::channel(&name).await.expect("channel");
    let mut stream = SpikeClient::new(channel)
        .watch(WatchRequest { interval_ms: 10 })
        .await
        .expect("Watch started")
        .into_inner();
    for expected in 0..20 {
        let tick = stream
            .message()
            .await
            .expect("stream healthy")
            .expect("a tick");
        assert_eq!(tick.seq, expected);
    }
}

#[tokio::test]
async fn test_pipe_whoami_reports_caller_pid_and_sid() {
    let name = start_server();
    let caller = who_am_i(pipe::channel(&name).await.expect("channel")).await;
    assert_eq!(caller.pid, std::process::id());
    assert_eq!(
        caller.user,
        win_security::current_user_sid().expect("own SID")
    );
    assert_eq!(
        caller.admin,
        win_security::process_is_admin().expect("membership check")
    );
    assert!(caller.detail.starts_with("session "), "{}", caller.detail);
}

#[tokio::test]
async fn test_pipe_concurrent_clients_all_connect() {
    let name = start_server();
    let clients: Vec<_> = (0..16)
        .map(|_| {
            let name = name.clone();
            tokio::spawn(
                async move { who_am_i(pipe::channel(&name).await.expect("channel")).await },
            )
        })
        .collect();
    for client in clients {
        assert_eq!(client.await.expect("client task").pid, std::process::id());
    }
}

#[tokio::test]
async fn test_pipe_second_server_on_same_name_refused() {
    let name = start_server();
    let squatter = pipe::incoming(&name, &sddl());
    assert!(
        squatter.is_err(),
        "first_pipe_instance must refuse a name that already exists"
    );
}

#[tokio::test]
async fn test_pipe_interactive_only_token_connects() {
    if !interactive_or_skip() {
        return;
    }
    let name = start_server();
    let token = token(INTERACTIVE_ONLY);
    let opener_name = name.clone();
    let channel =
        pipe::channel_with(move || win_security::with_token(&token, || pipe::open(&opener_name))?)
            .await
            .expect("INTERACTIVE alone may connect");
    assert_eq!(who_am_i(channel).await.pid, std::process::id());
}

#[tokio::test]
async fn test_pipe_token_without_allowed_sids_refused() {
    let name = start_server();
    assert_access_denied(as_token(token(NOT_ALLOWED), move || pipe::open(&name)).await);
}

#[tokio::test]
async fn test_pipe_interactive_only_token_cannot_add_server_instance() {
    if !interactive_or_skip() {
        return;
    }
    let name = start_server();
    let rogue = as_token(token(INTERACTIVE_ONLY), move || {
        ServerOptions::new().create(&name)
    });
    assert_access_denied(rogue.await);
}

#[tokio::test]
async fn test_pipe_unrestricted_token_can_add_server_instance() {
    let name = start_server();
    as_token(token(&[]), move || ServerOptions::new().create(&name))
        .await
        .expect("the control: impersonation alone does not block CreateNamedPipe");
}

#[tokio::test]
async fn test_pipe_protected_prefix_only_admins_create() {
    let name = format!(
        r"\\.\pipe\ProtectedPrefix\Administrators\groupn-spike-test-{}",
        std::process::id()
    );
    let admin = win_security::process_is_admin().expect("membership check");
    match (pipe::incoming(&name, &sddl()), admin) {
        (Ok(_), true) => {}
        (Err(error), false) => {
            assert_eq!(
                error.raw_os_error(),
                Some(ERROR_ACCESS_DENIED as i32),
                "{error}"
            );
        }
        (created, admin) => panic!("admin {admin}, but created: {:?}", created.err()),
    }
}
