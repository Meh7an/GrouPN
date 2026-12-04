//! gRPC over a Unix socket on Linux and macOS, with every caller checked twice:
//!
//! - the kernel checks the socket file's mode (0660, owned by the agent's group) at
//!   `connect()`, and the directory's (0750, the same group) before that, so callers outside
//!   the group never reach the server;
//! - the accept loop checks the caller's credentials, so a socket file left with the wrong mode
//!   still admits only root and the group. Linux reads SO_PEERCRED and SO_PEERGROUPS; macOS
//!   reads `getpeereid`, LOCAL_PEERCRED and the directory's group membership.

use std::{
    ffi::CString,
    fs, io, mem,
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, chown},
    },
    path::Path,
    ptr,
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
use tracing::{info, warn};

use crate::peer::{PeerConn, PeerInfo};

/// The socket file's mode: read and write for the owner (root) and the agent's group.
pub const SOCKET_MODE: u32 = 0o660;
/// The socket directory's mode: only root and the group may reach the socket inside, so it is
/// never exposed while `bind` sets its final mode.
pub const DIR_MODE: u32 = 0o750;

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const INCOMING_BUFFER: usize = 16;
#[cfg(target_os = "linux")]
const INITIAL_GROUPS: usize = 32;
const INITIAL_GROUP_BUFFER: usize = 1024;
const STICKY: u32 = 0o1000;

/// An accepted socket connection with its caller's identity.
pub type UdsConn = PeerConn<UnixStream>;

/// The connections the server takes, as the accept loop hands them over.
pub type Incoming = ReceiverStream<io::Result<UdsConn>>;

/// Readies the socket's directory with [`prepare`], binds `path` and accepts root and members
/// of group `gid`.
///
/// # Errors
/// See [`prepare`] and [`bind`].
pub fn incoming(path: &Path, gid: u32) -> io::Result<Incoming> {
    prepare(path, gid)?;
    Ok(accept(bind(path, gid)?, gid))
}

/// Readies `path`'s directory, which belongs to the agent alone: creates it if missing, gives
/// it to group `gid` with [`DIR_MODE`] (an earlier run or the tunnel backend may have created it
/// with the default mode), and removes a socket that an earlier run left behind.
///
/// # Errors
/// Fails when the directory cannot be created or given to `gid`, when it is a shared folder
/// such as `/tmp` (sticky), or when something other than a socket sits at `path`.
pub fn prepare(path: &Path, gid: u32) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no directory", path.display()),
        )
    })?;
    fs::create_dir_all(dir)?;
    if fs::metadata(dir)?.mode() & STICKY != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} is a shared folder; the socket needs its own",
                dir.display()
            ),
        ));
    }
    chown(dir, None, Some(gid))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(DIR_MODE))?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(path),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists and is not a socket", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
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
/// include `gid` (on macOS, also a user the directory lists as a member). Others are dropped
/// before any byte is read from them.
pub fn accept(listener: UnixListener, gid: u32) -> Incoming {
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

/// The effective group this process runs with: the group to serve when a test or a run by
/// hand should admit callers from its own user.
pub fn current_gid() -> u32 {
    // SAFETY: getegid takes no arguments and cannot fail.
    unsafe { libc::getegid() }
}

/// Resolves a group given as a number or a name, so the agent can find the group an installer
/// created with a gid it did not choose.
///
/// # Errors
/// Fails when no group has that name, or the group database cannot be read.
pub fn resolve_group(group: &str) -> io::Result<u32> {
    if let Ok(gid) = group.parse() {
        return Ok(gid);
    }
    let name = CString::new(group).map_err(io::Error::other)?;
    let mut buffer: Vec<libc::c_char> = vec![0; INITIAL_GROUP_BUFFER];
    loop {
        // SAFETY: `group` is plain old data that getgrnam_r overwrites on success.
        let mut entry: libc::group = unsafe { mem::zeroed() };
        let mut found: *mut libc::group = ptr::null_mut();
        // SAFETY: every pointer is valid for the call, and the buffer holds `buffer.len()`
        // writable bytes for the strings that `entry` points into.
        let status = unsafe {
            libc::getgrnam_r(
                name.as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &raw mut found,
            )
        };
        match status {
            0 if found.is_null() => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no group named {group}"),
                ));
            }
            0 => return Ok(entry.gr_gid),
            libc::ERANGE => buffer.resize(buffer.len() * 2, 0),
            error => return Err(io::Error::from_raw_os_error(error)),
        }
    }
}

async fn accept_loop(listener: UnixListener, gid: u32, sender: mpsc::Sender<io::Result<UdsConn>>) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                warn!("socket accept failed: {error}");
                tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                continue;
            }
        };
        match authorize(&stream, gid) {
            Ok(peer) => {
                info!("caller connected: {peer}");
                if sender.send(Ok(PeerConn::new(stream, peer))).await.is_err() {
                    return;
                }
            }
            Err(error) => warn!("refused a socket client: {error}"),
        }
    }
}

fn authorize(stream: &UnixStream, gid: u32) -> io::Result<PeerInfo> {
    let credentials = stream.peer_cred()?;
    let groups = peer_groups(stream)?;
    let admin = credentials.uid() == 0;
    let in_group = credentials.gid() == gid || groups.contains(&gid);
    if !(admin || in_group || directory_member(credentials.uid(), gid)?) {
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
#[cfg(target_os = "linux")]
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

/// Reads the caller's groups from LOCAL_PEERCRED, a snapshot of its credential taken at
/// `connect()` that holds at most 16 groups.
#[cfg(target_os = "macos")]
fn peer_groups(stream: &UnixStream) -> io::Result<Vec<libc::gid_t>> {
    // SAFETY: `xucred` is plain old data that getsockopt overwrites on success.
    let mut credentials: libc::xucred = unsafe { mem::zeroed() };
    let mut length =
        libc::socklen_t::try_from(mem::size_of::<libc::xucred>()).map_err(io::Error::other)?;
    // SAFETY: the buffer is one writable `xucred` of `length` bytes, and the descriptor is a
    // live socket borrowed from `stream`.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERCRED,
            (&raw mut credentials).cast(),
            &mut length,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    if credentials.cr_version != libc::XUCRED_VERSION {
        return Err(io::Error::other(format!(
            "unexpected xucred version {}",
            credentials.cr_version
        )));
    }
    let count = usize::try_from(credentials.cr_ngroups)
        .unwrap_or(0)
        .min(credentials.cr_groups.len());
    Ok(credentials.cr_groups[..count].to_vec())
}

#[cfg(target_os = "linux")]
fn directory_member(_uid: u32, _gid: u32) -> io::Result<bool> {
    Ok(false)
}

/// Asks the directory whether user `uid` belongs to group `gid`, as the kernel itself does
/// for the socket file once the caller's 16-group credential has no match. A user added to
/// the group passes here, as at the file, without logging in again.
#[cfg(target_os = "macos")]
fn directory_member(uid: u32, gid: u32) -> io::Result<bool> {
    use membership::{mbr_check_membership, mbr_gid_to_uuid, mbr_uid_to_uuid};

    let mut user = [0_u8; 16];
    let mut group = [0_u8; 16];
    let mut is_member: libc::c_int = 0;
    // SAFETY: each buffer is a writable 16-byte uuid_t, and `is_member` is a writable int.
    unsafe {
        membership::result(mbr_uid_to_uuid(uid, user.as_mut_ptr()))?;
        membership::result(mbr_gid_to_uuid(gid, group.as_mut_ptr()))?;
        membership::result(mbr_check_membership(
            user.as_ptr(),
            group.as_ptr(),
            &raw mut is_member,
        ))?;
    }
    Ok(is_member != 0)
}

/// membership.h from libSystem, which the libc crate does not bind.
#[cfg(target_os = "macos")]
mod membership {
    use std::io;

    unsafe extern "C" {
        pub fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> libc::c_int;
        pub fn mbr_gid_to_uuid(gid: libc::gid_t, uuid: *mut u8) -> libc::c_int;
        pub fn mbr_check_membership(
            user: *const u8,
            group: *const u8,
            is_member: *mut libc::c_int,
        ) -> libc::c_int;
    }

    /// The membership calls return 0 or an errno value; they do not set `errno`.
    pub fn result(status: libc::c_int) -> io::Result<()> {
        match status {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    fn own_ids() -> (u32, u32) {
        // SAFETY: geteuid and getegid take no arguments and cannot fail.
        unsafe { (libc::geteuid(), libc::getegid()) }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_directory_member_own_primary_group_true() {
        let (uid, gid) = own_ids();
        assert!(directory_member(uid, gid).expect("directory lookup"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_directory_member_unknown_group_false() {
        let (uid, _) = own_ids();
        assert!(!directory_member(uid, 4_242_424).expect("directory lookup"));
    }

    #[test]
    fn test_resolve_group_number_parsed() {
        assert_eq!(resolve_group("4242").expect("a number"), 4242);
    }

    #[test]
    fn test_resolve_group_root_group_name_found() {
        // gid 0 is "root" on Linux and "wheel" on macOS.
        let name = if cfg!(target_os = "macos") {
            "wheel"
        } else {
            "root"
        };
        assert_eq!(resolve_group(name).expect("the gid 0 group"), 0);
    }

    #[test]
    fn test_resolve_group_unknown_name_not_found() {
        let error = resolve_group("groupn-no-such-group").expect_err("no such group");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
