#![cfg(windows)]

use std::{
    io,
    os::windows::io::OwnedHandle,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use ipc::{
    PeerInfo, pipe,
    win_security::{self, Restriction},
};
use tokio::{
    io::AsyncWriteExt,
    net::windows::named_pipe::{NamedPipeClient, ServerOptions},
    task,
    time::timeout,
};
use tokio_stream::StreamExt;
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
const WAIT: Duration = Duration::from_secs(5);

static NEXT_PIPE: AtomicU32 = AtomicU32::new(0);

fn unique_name() -> String {
    let index = NEXT_PIPE.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\groupn-ipc-test-{}-{index}", std::process::id())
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

async fn open(name: &str) -> io::Result<NamedPipeClient> {
    let name = name.to_owned();
    task::spawn_blocking(move || pipe::open(&name))
        .await
        .expect("blocking task joined")
}

/// Writes a byte as the client and returns the caller the server side accepted.
async fn accepted(incoming: &mut pipe::Incoming, mut client: NamedPipeClient) -> PeerInfo {
    client.write_all(b"x").await.expect("written");
    let conn = timeout(WAIT, incoming.next())
        .await
        .expect("accepted in time")
        .expect("the server is listening")
        .expect("an identified caller");
    conn.peer().clone()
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
async fn test_caller_identified_by_pid_sid_and_session() {
    let name = unique_name();
    let mut incoming = pipe::incoming(&name).expect("first pipe instance");
    let peer = accepted(&mut incoming, open(&name).await.expect("opened")).await;
    assert_eq!(peer.pid, std::process::id());
    assert_eq!(
        peer.user,
        win_security::current_user_sid().expect("own SID")
    );
    assert_eq!(
        peer.admin,
        win_security::process_is_admin().expect("membership check")
    );
    assert!(peer.detail.starts_with("session "), "{}", peer.detail);
}

#[tokio::test]
async fn test_concurrent_clients_all_accepted() {
    let name = unique_name();
    let mut incoming = pipe::incoming(&name).expect("first pipe instance");
    let mut clients = Vec::new();
    for _ in 0..16 {
        clients.push(open(&name).await.expect("opened"));
    }
    for client in clients {
        assert_eq!(
            accepted(&mut incoming, client).await.pid,
            std::process::id()
        );
    }
}

#[tokio::test]
async fn test_second_server_on_same_name_refused() {
    let name = unique_name();
    let _incoming = pipe::incoming(&name).expect("first pipe instance");
    assert!(
        pipe::incoming(&name).is_err(),
        "first_pipe_instance must refuse a name that already exists"
    );
}

#[tokio::test]
async fn test_interactive_only_token_connects() {
    if !interactive_or_skip() {
        return;
    }
    let name = unique_name();
    let mut incoming = pipe::incoming(&name).expect("first pipe instance");
    let opener = name.clone();
    let client = as_token(token(INTERACTIVE_ONLY), move || pipe::open(&opener))
        .await
        .expect("INTERACTIVE alone may connect");
    assert_eq!(
        accepted(&mut incoming, client).await.pid,
        std::process::id()
    );
}

#[tokio::test]
async fn test_token_without_allowed_sids_refused() {
    let name = unique_name();
    let _incoming = pipe::incoming(&name).expect("first pipe instance");
    assert_access_denied(as_token(token(NOT_ALLOWED), move || pipe::open(&name)).await);
}

#[tokio::test]
async fn test_interactive_only_token_cannot_add_server_instance() {
    if !interactive_or_skip() {
        return;
    }
    let name = unique_name();
    let _incoming = pipe::incoming(&name).expect("first pipe instance");
    let rogue = as_token(token(INTERACTIVE_ONLY), move || {
        ServerOptions::new().create(&name)
    });
    assert_access_denied(rogue.await);
}

#[tokio::test]
async fn test_unrestricted_token_can_add_server_instance() {
    let name = unique_name();
    let _incoming = pipe::incoming(&name).expect("first pipe instance");
    as_token(token(&[]), move || ServerOptions::new().create(&name))
        .await
        .expect("the control: impersonation alone does not block CreateNamedPipe");
}

#[tokio::test]
async fn test_protected_prefix_only_admins_create() {
    let name = format!(
        r"\\.\pipe\ProtectedPrefix\Administrators\groupn-ipc-test-{}",
        std::process::id()
    );
    let admin = win_security::process_is_admin().expect("membership check");
    match (pipe::incoming(&name), admin) {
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
