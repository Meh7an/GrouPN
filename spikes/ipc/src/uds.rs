//! gRPC over a Unix socket on Linux, with every caller checked twice:
//!
//! - the kernel checks the socket file's mode (0660, owned by the agent's group) at
//!   `connect()`, so callers outside the group never reach the server;
//! - the accept loop checks SO_PEERCRED and SO_PEERGROUPS, so a socket file left with the
//!   wrong mode still admits only root and the group.

use std::{
    fs, io, mem,
    os::{
        fd::AsRawFd,
        unix::fs::{PermissionsExt, chown},
    },
    path::Path,
    time::Duration,
};

use hyper_util::rt::TokioIo;
use tokio::{
    net::{UnixListener, UnixStream},
    sync::mpsc,
};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Channel, Endpoint, Uri};
use tower::service_fn;

use crate::peer::{PeerConn, PeerInfo};

/// The socket file's mode: read and write for the owner (root) and the agent's group.
pub const SOCKET_MODE: u32 = 0o660;

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const INCOMING_BUFFER: usize = 16;
const INITIAL_GROUPS: usize = 32;

/// An accepted socket connection with its caller's identity.
pub type UdsConn = PeerConn<UnixStream>;

/// Binds `path` and accepts root and members of group `gid`.
///
/// # Errors
/// See [`bind`].
pub fn incoming(path: &Path, gid: u32) -> io::Result<ReceiverStream<io::Result<UdsConn>>> {
    Ok(accept(bind(path, gid)?, gid))
}

/// Binds the socket at `path`, then gives it to group `gid` with [`SOCKET_MODE`].
///
/// # Errors
/// Fails when the socket cannot be bound, or its group or mode cannot be set; only root and
/// members of `gid` may give the file to `gid`.
pub fn bind(path: &Path, gid: u32) -> io::Result<UnixListener> {
    let listener = UnixListener::bind(path)?;
    chown(path, None, Some(gid))?;
    fs::set_permissions(path, fs::Permissions::from_mode(SOCKET_MODE))?;
    Ok(listener)
}

/// Accepts callers on `listener`: uid 0, or a process whose primary or supplementary groups
/// include `gid`. Others are dropped before any byte is read from them.
pub fn accept(listener: UnixListener, gid: u32) -> ReceiverStream<io::Result<UdsConn>> {
    let (sender, receiver) = mpsc::channel(INCOMING_BUFFER);
    tokio::spawn(accept_loop(listener, gid, sender));
    ReceiverStream::new(receiver)
}

/// Connects a tonic channel over the socket at `path`.
///
/// # Errors
/// Fails when the socket cannot be reached (the kernel refuses callers outside the group with
/// `PermissionDenied`) or the HTTP/2 handshake fails.
pub async fn channel(path: &Path) -> Result<Channel, tonic::transport::Error> {
    let path = path.to_owned();
    Endpoint::from_static("http://localhost")
        .connect_with_connector(service_fn(move |_: Uri| {
            let path = path.clone();
            async move { UnixStream::connect(path).await.map(TokioIo::new) }
        }))
        .await
}

async fn accept_loop(listener: UnixListener, gid: u32, sender: mpsc::Sender<io::Result<UdsConn>>) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                eprintln!("socket accept failed: {error}");
                tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                continue;
            }
        };
        match authorize(&stream, gid) {
            Ok(peer) => {
                if sender.send(Ok(PeerConn::new(stream, peer))).await.is_err() {
                    return;
                }
            }
            Err(error) => eprintln!("refused a socket client: {error}"),
        }
    }
}

fn authorize(stream: &UnixStream, gid: u32) -> io::Result<PeerInfo> {
    let credentials = stream.peer_cred()?;
    let groups = peer_groups(stream)?;
    let admin = credentials.uid() == 0;
    if !(admin || credentials.gid() == gid || groups.contains(&gid)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("uid {} is not in group {gid}", credentials.uid()),
        ));
    }
    Ok(PeerInfo {
        user: credentials.uid().to_string(),
        pid: credentials
            .pid()
            .and_then(|pid| u32::try_from(pid).ok())
            .unwrap_or(0),
        admin,
        detail: format!("gid {}, groups {groups:?}", credentials.gid()),
    })
}

/// Reads the caller's supplementary groups as the kernel recorded them at `connect()`.
///
/// SO_PEERGROUPS (Linux 4.13+) gives the process's real groups, not the user database's, so a
/// user just added to the group stays refused until they log in again, as with the kernel's
/// own check on the socket file.
fn peer_groups(stream: &UnixStream) -> io::Result<Vec<libc::gid_t>> {
    let unit = mem::size_of::<libc::gid_t>();
    let mut groups: Vec<libc::gid_t> = vec![0; INITIAL_GROUPS];
    loop {
        let capacity = groups.len() * unit;
        let mut length = libc::socklen_t::try_from(capacity).map_err(io::Error::other)?;
        // SAFETY: the buffer holds `length` writable bytes, and the descriptor is a live socket
        // borrowed from `stream`.
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERGROUPS,
                groups.as_mut_ptr().cast(),
                &mut length,
            )
        };
        let length = length as usize;
        if result == 0 {
            groups.truncate(length / unit);
            return Ok(groups);
        }
        let error = io::Error::last_os_error();
        // On ERANGE the kernel reports in `length` how many bytes the groups need.
        if error.raw_os_error() == Some(libc::ERANGE) && length > capacity {
            groups.resize(length / unit, 0);
        } else {
            return Err(error);
        }
    }
}
