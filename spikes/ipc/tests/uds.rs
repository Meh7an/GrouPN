#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    env, fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering},
};

use ipc_spike::{
    SpikeService,
    proto::{
        Caller, WatchRequest, WhoAmIRequest, spike_client::SpikeClient, spike_server::SpikeServer,
    },
    uds,
};
use tokio::{
    net::{UnixListener, UnixStream},
    task,
};
use tonic::transport::Server;

/// A gid no test process belongs to.
const FOREIGN_GID: u32 = 4_242_424;
/// The group the root-only test gives the socket, and the uids it runs clients as.
const LAB_GID: u32 = 4242;
const OUTSIDER_UID: u32 = 4243;
const MEMBER_UID: u32 = 4244;
const PRIMARY_GROUP_UID: u32 = 4245;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

/// A fresh directory for one test's socket, removed when the test ends.
struct SocketDir(PathBuf);

impl SocketDir {
    fn new() -> Self {
        let index = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = temp_base().join(format!("groupn-spike-{}-{index}", std::process::id()));
        fs::create_dir(&dir).expect("socket directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("directory mode");
        Self(dir)
    }

    fn socket(&self) -> PathBuf {
        self.0.join("agent.sock")
    }
}

impl Drop for SocketDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// macOS's per-user temp folder sits under a 0700 directory that the root test's other uids
/// cannot cross, and its long path eats into the 104 bytes a socket path may have.
fn temp_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        env::temp_dir()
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

fn serve(listener: UnixListener, allowed_gid: u32) {
    tokio::spawn(
        Server::builder()
            .add_service(SpikeServer::new(SpikeService))
            .serve_with_incoming(uds::accept(listener, allowed_gid)),
    );
}

async fn who_am_i(path: &Path) -> Result<Caller, String> {
    let channel = uds::channel(path)
        .await
        .map_err(|error| format!("{error:?}"))?;
    let caller = SpikeClient::new(channel)
        .who_am_i(WhoAmIRequest {})
        .await
        .map_err(|status| format!("{status:?}"))?;
    Ok(caller.into_inner())
}

#[tokio::test]
async fn test_uds_watch_streams_ticks_in_order() {
    let dir = SocketDir::new();
    serve(
        uds::bind(&dir.socket(), own_gid()).expect("bound"),
        own_gid(),
    );
    let channel = uds::channel(&dir.socket()).await.expect("channel");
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
async fn test_uds_socket_file_has_group_and_mode() {
    let dir = SocketDir::new();
    let _listener = uds::bind(&dir.socket(), own_gid()).expect("bound");
    let metadata = fs::metadata(dir.socket()).expect("socket metadata");
    assert_eq!(metadata.mode() & 0o777, uds::SOCKET_MODE);
    assert_eq!(metadata.gid(), own_gid());
}

#[tokio::test]
async fn test_uds_group_member_whoami_reports_uid_and_pid() {
    let dir = SocketDir::new();
    serve(
        uds::bind(&dir.socket(), own_gid()).expect("bound"),
        own_gid(),
    );
    let caller = who_am_i(&dir.socket())
        .await
        .expect("a group member is accepted");
    assert_eq!(caller.user, own_uid().to_string());
    assert_eq!(caller.pid, std::process::id());
    assert_eq!(caller.admin, own_uid() == 0);
}

#[tokio::test]
async fn test_uds_caller_outside_group_refused_by_server() {
    if own_uid() == 0 {
        eprintln!("skipped: root is always allowed");
        return;
    }
    let dir = SocketDir::new();
    // The file mode lets this process in as the owner; only the server's check refuses it.
    serve(
        uds::bind(&dir.socket(), own_gid()).expect("bound"),
        FOREIGN_GID,
    );
    let refused = who_am_i(&dir.socket()).await;
    assert!(
        refused.is_err(),
        "the server must drop a caller outside the group: {refused:?}"
    );
}

#[tokio::test]
async fn test_uds_socket_without_write_permission_refused_by_kernel() {
    if own_uid() == 0 {
        eprintln!("skipped: root passes every file mode");
        return;
    }
    let dir = SocketDir::new();
    serve(
        uds::bind(&dir.socket(), own_gid()).expect("bound"),
        own_gid(),
    );
    fs::set_permissions(dir.socket(), fs::Permissions::from_mode(0o440)).expect("read-only");
    let refused = UnixStream::connect(dir.socket())
        .await
        .expect_err("connect() needs write permission on the socket file");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn test_uds_prepare_creates_group_directory_and_clears_stale_socket() {
    let dir = SocketDir::new();
    let socket = dir.0.join("run").join("agent.sock");
    uds::prepare(&socket, own_gid()).expect("prepared");
    let metadata = fs::metadata(dir.0.join("run")).expect("directory metadata");
    assert_eq!(metadata.mode() & 0o777, uds::DIR_MODE);
    assert_eq!(metadata.gid(), own_gid());

    drop(std::os::unix::net::UnixListener::bind(&socket).expect("a stale socket"));
    uds::prepare(&socket, own_gid()).expect("stale socket removed");
    assert!(!socket.exists());

    fs::write(&socket, b"not a socket").expect("a plain file");
    let error = uds::prepare(&socket, own_gid()).expect_err("a plain file is kept");
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
}

/// Runs the spike binary's `whoami` against `path` as another uid, through util-linux setpriv.
///
/// A binary cross-built on Windows carries a Windows path in `CARGO_BIN_EXE_ipc-spike`, so the
/// WSL run passes the Linux path in `IPC_SPIKE_BIN`.
#[cfg(target_os = "linux")]
async fn whoami_as(path: &Path, uid: u32, gid: u32, groups: Option<u32>) -> Output {
    let binary = env::var_os("IPC_SPIKE_BIN").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_ipc-spike")),
        PathBuf::from,
    );
    let mut command = Command::new("setpriv");
    command
        .arg(format!("--reuid={uid}"))
        .arg(format!("--regid={gid}"));
    match groups {
        Some(group) => command.arg(format!("--groups={group}")),
        None => command.arg("--clear-groups"),
    };
    command.arg(binary).arg("whoami").arg(path);
    task::spawn_blocking(move || command.output().expect("setpriv ran"))
        .await
        .expect("blocking task joined")
}

/// Runs the spike binary's `whoami` against `path` as another uid, switching credentials in
/// the child before exec, since macOS has no setpriv.
///
/// The binary is copied beside the socket first: macOS home folders are 0750, so the other
/// uids cannot reach `target/`.
#[cfg(target_os = "macos")]
async fn whoami_as(path: &Path, uid: u32, gid: u32, groups: Option<u32>) -> Output {
    use std::os::unix::process::CommandExt;

    let binary = path.with_file_name("ipc-spike");
    if !binary.exists() {
        fs::copy(env!("CARGO_BIN_EXE_ipc-spike"), &binary).expect("binary copied");
    }
    // XNU keeps the effective gid in the first slot of the group list, so the list starts
    // with `gid` and setgid() cannot push the supplementary group out.
    let list: Vec<libc::gid_t> = std::iter::once(gid).chain(groups).collect();
    let count = libc::c_int::try_from(list.len()).expect("a short group list");
    let mut command = Command::new(binary);
    command.arg("whoami").arg(path);
    // SAFETY: the closure runs in the forked child before exec and only makes the
    // async-signal-safe setgroups, setgid and setuid calls.
    unsafe {
        command.pre_exec(move || {
            if libc::setgroups(count, list.as_ptr()) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    task::spawn_blocking(move || command.output().expect("whoami ran"))
        .await
        .expect("blocking task joined")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "linux",
    ignore = "needs root and setpriv; run in the WSL lab"
)]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs root; run the test binary with sudo"
)]
async fn test_uds_other_users_checked_by_kernel_then_server() {
    let dir = SocketDir::new();
    let socket = dir.socket();
    serve(uds::bind(&socket, LAB_GID).expect("bound"), LAB_GID);

    let outsider = whoami_as(&socket, OUTSIDER_UID, OUTSIDER_UID, None).await;
    assert!(!outsider.status.success(), "an outsider must be refused");
    assert!(
        stderr(&outsider).contains("Permission denied"),
        "{}",
        stderr(&outsider)
    );

    let member = whoami_as(&socket, MEMBER_UID, MEMBER_UID, Some(LAB_GID)).await;
    assert!(member.status.success(), "{}", stderr(&member));
    let stdout = String::from_utf8_lossy(&member.stdout);
    assert!(
        stdout.starts_with(&format!("user {MEMBER_UID} ")),
        "{stdout}"
    );

    let primary = whoami_as(&socket, PRIMARY_GROUP_UID, LAB_GID, None).await;
    assert!(primary.status.success(), "{}", stderr(&primary));

    // With the file opened to everyone, the kernel lets the outsider connect and only the
    // server's own credential check stands.
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o666)).expect("loosened mode");
    let past_kernel = whoami_as(&socket, OUTSIDER_UID, OUTSIDER_UID, None).await;
    assert!(
        !past_kernel.status.success(),
        "the server must refuse the outsider"
    );
    assert!(
        !stderr(&past_kernel).contains("Permission denied"),
        "{}",
        stderr(&past_kernel)
    );
}
