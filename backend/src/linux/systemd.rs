//! The part of systemd's service protocol the router's TUN uses: the file descriptor store, which
//! keeps the TUN open across `systemctl restart` (M0.1), filled by a notification on
//! `$NOTIFY_SOCKET` with the descriptor attached and emptied the same way, and handed back at the
//! next start in `$LISTEN_FDS`. Outside a unit with a store every call does nothing.

use std::{
    env, fs, io, mem,
    os::{
        fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    sync::Mutex,
};

/// The name the TUN is stored under.
pub const TUN_NAME: &str = "tun";
/// The first descriptor systemd hands over (`SD_LISTEN_FDS_START`).
const FIRST_LISTEN_FD: RawFd = 3;

/// The descriptors systemd handed this process, taken one by one by name.
static HANDED: Mutex<Option<Vec<(String, OwnedFd)>>> = Mutex::new(None);

/// Puts `fd` in the store as `name`, replacing one stored under that name. Returns whether there
/// is a store.
///
/// # Errors
/// Returns why systemd could not be told.
pub fn store(name: &str, fd: BorrowedFd<'_>) -> io::Result<bool> {
    notify(&format!("FDSTORE=1\nFDNAME={name}"), Some(fd.as_raw_fd()))
}

/// Takes the descriptor stored as `name` out of the store, which closes systemd's copy. Returns
/// whether there is a store.
///
/// # Errors
/// Returns why systemd could not be told.
pub fn remove(name: &str) -> io::Result<bool> {
    notify(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), None)
}

/// The descriptor systemd handed back as `name` at this start, once.
pub fn take(name: &str) -> Option<OwnedFd> {
    let mut handed = HANDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let handed = handed.get_or_insert_with(listened);
    let index = handed.iter().position(|(handed, _)| handed == name)?;
    Some(handed.swap_remove(index).1)
}

/// Takes ownership of what systemd handed this process, closing it on exec so programs the agent
/// runs never hold the TUN.
fn listened() -> Vec<(String, OwnedFd)> {
    let ours = env::var("LISTEN_PID")
        .ok()
        .and_then(|pid| pid.parse::<u32>().ok())
        .is_some_and(|pid| pid == std::process::id());
    let count = env::var("LISTEN_FDS")
        .ok()
        .and_then(|count| count.parse::<RawFd>().ok())
        .unwrap_or(0);
    if !ours || count <= 0 {
        return Vec::new();
    }
    let names = env::var("LISTEN_FDNAMES").unwrap_or_default();
    let mut names = names.split(':');
    (FIRST_LISTEN_FD..FIRST_LISTEN_FD.saturating_add(count))
        .filter(|fd| is_open(*fd))
        .map(|fd| {
            // SAFETY: systemd passes these descriptors to this process (LISTEN_PID) and nothing
            // else in it owns them; each is taken once, under the lock.
            let owned = unsafe { OwnedFd::from_raw_fd(fd) };
            // SAFETY: fcntl on a descriptor this process owns.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            (names.next().unwrap_or_default().to_owned(), owned)
        })
        .collect()
}

fn is_open(fd: RawFd) -> bool {
    fs::metadata(format!("/proc/self/fd/{fd}")).is_ok()
}

/// Sends `state` to systemd, with `fd` attached as `SCM_RIGHTS` when given; returns whether
/// there is a socket to send it to.
fn notify(state: &str, fd: Option<RawFd>) -> io::Result<bool> {
    let Some(path) = env::var_os("NOTIFY_SOCKET") else {
        return Ok(false);
    };
    // SAFETY: a plain socket call; the descriptor is owned right after.
    let socket = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor was just created and nothing else owns it.
    let socket = unsafe { OwnedFd::from_raw_fd(socket) };

    // SAFETY: an all-zero sockaddr_un is valid.
    let mut address: libc::sockaddr_un = unsafe { mem::zeroed() };
    address.sun_family = libc::sa_family_t::try_from(libc::AF_UNIX).map_err(io::Error::other)?;
    let mut bytes = path.as_bytes().to_vec();
    // An abstract socket is written with a leading '@'.
    if bytes.first() == Some(&b'@') {
        bytes[0] = 0;
    }
    if bytes.len() >= address.sun_path.len() {
        return Err(io::Error::other("NOTIFY_SOCKET is too long"));
    }
    for (slot, byte) in address.sun_path.iter_mut().zip(&bytes) {
        *slot = libc::c_char::from_ne_bytes([*byte]);
    }
    let address_len = libc::socklen_t::try_from(mem::size_of::<libc::sa_family_t>() + bytes.len())
        .map_err(io::Error::other)?;

    let mut payload = libc::iovec {
        iov_base: state.as_ptr().cast_mut().cast(),
        iov_len: state.len(),
    };
    let fd_len = u32::try_from(mem::size_of::<RawFd>()).map_err(io::Error::other)?;
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE(fd_len) } as usize;
    let mut control = vec![0_u8; space];
    // SAFETY: an all-zero msghdr is valid; every pointer set below outlives sendmsg.
    let mut message: libc::msghdr = unsafe { mem::zeroed() };
    message.msg_name = (&raw mut address).cast();
    message.msg_namelen = address_len;
    message.msg_iov = &raw mut payload;
    message.msg_iovlen = 1;
    if let Some(fd) = fd {
        message.msg_control = control.as_mut_ptr().cast();
        // glibc and musl give the length fields different types.
        message.msg_controllen = space as _;
        // SAFETY: the control buffer holds one header with room for one descriptor.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(fd_len) as _;
            std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<RawFd>(), fd);
        }
    }
    // SAFETY: `message` points at live buffers for the whole call.
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &message, libc::MSG_NOSIGNAL) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::os::{fd::AsFd, unix::net::UnixDatagram};

    use super::*;

    #[test]
    fn test_take_without_a_handed_descriptor_is_none() {
        assert!(take(TUN_NAME).is_none());
    }

    #[test]
    fn test_notify_sends_the_state_with_the_descriptor() {
        let dir = std::env::temp_dir().join(format!("groupn-notify-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify");
        let receiver = UnixDatagram::bind(&path).unwrap();
        // SAFETY: tests in this module are the only readers of NOTIFY_SOCKET, and this one sets
        // it before any of them reads it.
        unsafe { env::set_var("NOTIFY_SOCKET", &path) };
        let file = fs::File::open("/dev/null").unwrap();

        assert!(store(TUN_NAME, file.as_fd()).unwrap());
        assert!(remove(TUN_NAME).unwrap());

        let mut buffer = [0_u8; 128];
        let stored = receiver.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..stored], b"FDSTORE=1\nFDNAME=tun");
        let removed = receiver.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..removed], b"FDSTOREREMOVE=1\nFDNAME=tun");
        // SAFETY: as above.
        unsafe { env::remove_var("NOTIFY_SOCKET") };
        fs::remove_dir_all(&dir).unwrap();
    }
}
