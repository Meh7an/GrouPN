#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use ipc::{PeerInfo, uds};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};
use tokio_stream::StreamExt;

/// A gid no test process belongs to.
const FOREIGN_GID: u32 = 4_242_424;
const WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(300);

/// A fresh folder for one test, with the socket in its own `run` directory as the agent's.
struct SocketDir(TempDir);

impl SocketDir {
    /// macOS's per-user temp folder is long enough to eat into the 104 bytes a socket path may
    /// have, so the tests use `/tmp` there.
    fn new() -> Self {
        let base = if cfg!(target_os = "macos") {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = tempfile::Builder::new()
            .prefix("groupn-ipc-")
            .tempdir_in(base)
            .expect("temp folder");
        Self(dir)
    }

    fn run(&self) -> PathBuf {
        self.0.path().join("run")
    }

    fn socket(&self) -> PathBuf {
        self.run().join("agent.sock")
    }
}

fn own_gid() -> u32 {
    // SAFETY: getegid takes no arguments and cannot fail.
    unsafe { libc::getegid() }
}

fn own_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

/// Connects, sends a byte and returns what the server side accepted, if anything.
async fn admitted(incoming: &mut uds::Incoming, path: &Path) -> Option<PeerInfo> {
    let mut client = UnixStream::connect(path).await.expect("kernel let us in");
    client.write_all(b"x").await.expect("written");
    let Ok(Some(conn)) = timeout(QUIET, incoming.next()).await else {
        let mut byte = [0_u8; 1];
        let read = timeout(WAIT, client.read(&mut byte)).await.expect("closed");
        assert!(
            matches!(read, Ok(0) | Err(_)),
            "a refused caller is cut off"
        );
        return None;
    };
    Some(conn.expect("accepted").peer().clone())
}

#[tokio::test]
async fn test_incoming_socket_and_directory_have_group_and_modes() {
    let dir = SocketDir::new();
    let _incoming = uds::incoming(&dir.socket(), own_gid()).expect("listening");
    let socket = fs::metadata(dir.socket()).expect("socket metadata");
    assert_eq!(socket.mode() & 0o777, uds::SOCKET_MODE);
    assert_eq!(socket.gid(), own_gid());
    let run = fs::metadata(dir.run()).expect("directory metadata");
    assert_eq!(run.mode() & 0o777, uds::DIR_MODE);
    assert_eq!(run.gid(), own_gid());
}

#[tokio::test]
async fn test_group_member_admitted_with_uid_and_pid() {
    let dir = SocketDir::new();
    let mut incoming = uds::incoming(&dir.socket(), own_gid()).expect("listening");
    let peer = admitted(&mut incoming, &dir.socket())
        .await
        .expect("a group member is admitted");
    assert_eq!(peer.user, own_uid().to_string());
    assert_eq!(peer.pid, std::process::id());
    assert_eq!(peer.admin, own_uid() == 0);
}

#[tokio::test]
async fn test_caller_outside_group_refused_by_server() {
    if own_uid() == 0 {
        eprintln!("skipped: root is always admitted");
        return;
    }
    let dir = SocketDir::new();
    // The file is ours, so the kernel lets this process in; only the server's check refuses it.
    uds::prepare(&dir.socket(), own_gid()).expect("prepared");
    let listener = uds::bind(&dir.socket(), own_gid()).expect("bound");
    let mut incoming = uds::accept(listener, FOREIGN_GID);
    assert_eq!(admitted(&mut incoming, &dir.socket()).await, None);
}

#[tokio::test]
async fn test_socket_without_write_permission_refused_by_kernel() {
    if own_uid() == 0 {
        eprintln!("skipped: root passes every file mode");
        return;
    }
    let dir = SocketDir::new();
    let _incoming = uds::incoming(&dir.socket(), own_gid()).expect("listening");
    fs::set_permissions(dir.socket(), fs::Permissions::from_mode(0o440)).expect("read-only");
    let refused = UnixStream::connect(dir.socket())
        .await
        .expect_err("connect() needs write permission on the socket file");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn test_prepare_fixes_directory_and_clears_stale_socket() {
    let dir = SocketDir::new();
    fs::create_dir(dir.run()).expect("a directory left at the default mode");
    fs::set_permissions(dir.run(), fs::Permissions::from_mode(0o755)).expect("mode");
    uds::prepare(&dir.socket(), own_gid()).expect("prepared");
    let run = fs::metadata(dir.run()).expect("directory metadata");
    assert_eq!(run.mode() & 0o777, uds::DIR_MODE);

    drop(std::os::unix::net::UnixListener::bind(dir.socket()).expect("a stale socket"));
    uds::prepare(&dir.socket(), own_gid()).expect("stale socket removed");
    assert!(!dir.socket().exists());

    fs::write(dir.socket(), b"not a socket").expect("a plain file");
    let error = uds::prepare(&dir.socket(), own_gid()).expect_err("a plain file is kept");
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
}

#[test]
fn test_prepare_refuses_shared_sticky_folder() {
    let dir = SocketDir::new();
    fs::create_dir(dir.run()).expect("directory");
    fs::set_permissions(dir.run(), fs::Permissions::from_mode(0o1777)).expect("sticky");
    let error = uds::prepare(&dir.socket(), own_gid()).expect_err("a shared folder is refused");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    let run = fs::metadata(dir.run()).expect("directory metadata");
    assert_eq!(
        run.mode() & 0o7777,
        0o1777,
        "the shared folder is left as it was"
    );
}
