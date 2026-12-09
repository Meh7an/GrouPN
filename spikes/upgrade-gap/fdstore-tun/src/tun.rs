use std::{
    env,
    ffi::CStr,
    fs::File,
    io::{self, Read, Write},
    mem,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::ffi::OsStrExt,
    },
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const NAME: &CStr = c"m01tun0";
const ADDRESS: &str = "198.18.99.1/24";
const FD_NAME: &str = "tun";
const FIRST_LISTEN_FD: RawFd = 3;
const ICMP: u8 = 1;
const ECHO_REQUEST: u8 = 8;
const ECHO_REPLY: u8 = 0;

fn stamp(text: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    println!("[{}.{:06}] {text}", now.as_secs(), now.subsec_micros());
}

pub fn run() -> io::Result<()> {
    let (mut tun, reclaimed) = match reclaimed_fd() {
        // SAFETY: systemd passed this fd to this process and nothing else owns it.
        Some(fd) => (unsafe { File::from_raw_fd(fd) }, true),
        None => (open_tun()?, false),
    };
    if reclaimed {
        stamp(&format!(
            "reclaimed the TUN from the fdstore: fd {}",
            tun.as_raw_fd()
        ));
    } else {
        configure()?;
        // M01_FDPOLL0=1 stores the fd unpolled, so systemd never drops it on EPOLLHUP or
        // EPOLLERR.
        let state = if env::var_os("M01_FDPOLL0").is_some() {
            "FDSTORE=1\nFDNAME=tun\nFDPOLL=0"
        } else {
            "FDSTORE=1\nFDNAME=tun"
        };
        notify(state, Some(tun.as_raw_fd()))?;
        stamp(&format!(
            "opened a new TUN and stored fd {}",
            tun.as_raw_fd()
        ));
    }
    notify("READY=1", None)?;
    answer_pings(&mut tun)
}

/// The stored TUN, when systemd handed this process one named `tun`.
fn reclaimed_fd() -> Option<RawFd> {
    let pid: u32 = env::var("LISTEN_PID").ok()?.parse().ok()?;
    if pid != std::process::id() {
        return None;
    }
    let count: usize = env::var("LISTEN_FDS").ok()?.parse().ok()?;
    let names = env::var("LISTEN_FDNAMES").unwrap_or_default();
    let index = names.split(':').position(|name| name == FD_NAME)?;
    (index < count).then(|| FIRST_LISTEN_FD + index as RawFd)
}

fn open_tun() -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .open("/dev/net/tun")?;
    // SAFETY: an all-zero ifreq is valid; the name fits IFNAMSIZ with its NUL.
    let mut request: libc::ifreq = unsafe { mem::zeroed() };
    for (slot, byte) in request.ifr_name.iter_mut().zip(NAME.to_bytes_with_nul()) {
        *slot = *byte as libc::c_char;
    }
    request.ifr_ifru.ifru_flags = (libc::IFF_TUN | libc::IFF_NO_PI) as libc::c_short;
    // SAFETY: TUNSETIFF reads an ifreq on a /dev/net/tun fd.
    if unsafe { libc::ioctl(file.as_raw_fd(), libc::TUNSETIFF, &request) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

fn configure() -> io::Result<()> {
    let name = NAME.to_str().map_err(io::Error::other)?;
    for args in [
        vec!["address", "replace", ADDRESS, "dev", name],
        vec!["link", "set", name, "up"],
    ] {
        let status = Command::new("ip").args(&args).status()?;
        if !status.success() {
            return Err(io::Error::other(format!("ip {} failed", args.join(" "))));
        }
    }
    Ok(())
}

/// Sends `state` to systemd, with `fd` attached as SCM_RIGHTS when given.
fn notify(state: &str, fd: Option<RawFd>) -> io::Result<()> {
    let path = env::var_os("NOTIFY_SOCKET").ok_or_else(|| io::Error::other("no NOTIFY_SOCKET"))?;
    // SAFETY: plain socket call; the fd is closed below.
    let socket = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the fd was just created and is owned here.
    let socket = unsafe { File::from_raw_fd(socket) };

    // SAFETY: an all-zero sockaddr_un is valid.
    let mut address: libc::sockaddr_un = unsafe { mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let mut bytes = path.as_bytes().to_vec();
    if bytes.first() == Some(&b'@') {
        bytes[0] = 0;
    }
    if bytes.len() >= address.sun_path.len() {
        return Err(io::Error::other("NOTIFY_SOCKET is too long"));
    }
    for (slot, byte) in address.sun_path.iter_mut().zip(&bytes) {
        *slot = *byte as libc::c_char;
    }
    let address_len = (mem::size_of::<libc::sa_family_t>() + bytes.len()) as libc::socklen_t;

    let mut payload = libc::iovec {
        iov_base: state.as_ptr() as *mut libc::c_void,
        iov_len: state.len(),
    };
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE(mem::size_of::<RawFd>() as u32) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: an all-zero msghdr is valid; every pointer set below outlives sendmsg.
    let mut message: libc::msghdr = unsafe { mem::zeroed() };
    message.msg_name = (&raw mut address).cast();
    message.msg_namelen = address_len;
    message.msg_iov = &raw mut payload;
    message.msg_iovlen = 1;
    if let Some(fd) = fd {
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = space as _;
        // SAFETY: the control buffer holds one cmsg with room for one fd.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(mem::size_of::<RawFd>() as u32) as _;
            std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<RawFd>(), fd);
        }
    }
    // SAFETY: `message` points at live buffers for the whole call.
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &message, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn answer_pings(tun: &mut File) -> io::Result<()> {
    let mut packet = [0u8; 2048];
    let mut answered = 0u64;
    loop {
        let len = tun.read(&mut packet)?;
        let Some(seq) = echo_request_seq(&packet[..len]) else {
            continue;
        };
        if answered == 0 {
            stamp(&format!("first echo request read: seq {seq}"));
        }
        turn_into_reply(&mut packet[..len]);
        tun.write_all(&packet[..len])?;
        answered += 1;
    }
}

fn echo_request_seq(packet: &[u8]) -> Option<u16> {
    let header_len = usize::from(packet.first()? & 0x0f) * 4;
    let is_echo = packet.first()? >> 4 == 4
        && *packet.get(9)? == ICMP
        && *packet.get(header_len)? == ECHO_REQUEST;
    is_echo.then(|| u16::from_be_bytes([packet[header_len + 6], packet[header_len + 7]]))
}

/// Swaps the addresses and makes the ICMP an echo reply; the IP checksum does not change
/// when its two address words swap places.
fn turn_into_reply(packet: &mut [u8]) {
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    for index in 12..16 {
        packet.swap(index, index + 4);
    }
    let icmp = &mut packet[header_len..];
    icmp[0] = ECHO_REPLY;
    icmp[2] = 0;
    icmp[3] = 0;
    let checksum = internet_checksum(icmp);
    icmp[2..4].copy_from_slice(&checksum.to_be_bytes());
}

fn internet_checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = bytes
        .chunks(2)
        .map(|pair| u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)])))
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_internet_checksum_known_header_is_zero_when_checked() {
        let header = [
            0x45, 0x00, 0x00, 0x73, 0x00, 0x00, 0x40, 0x00, 0x40, 0x11, 0xb8, 0x61, 0xc0, 0xa8,
            0x00, 0x01, 0xc0, 0xa8, 0x00, 0xc7,
        ];
        assert_eq!(internet_checksum(&header), 0);
    }
}
