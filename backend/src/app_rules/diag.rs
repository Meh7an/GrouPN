//! `sock_diag`: one netlink dump of the TCP or UDP table, each socket with the cgroup v2 id it was
//! made in (`INET_DIAG_CGROUP_ID`). No pid: on Linux the cgroup is what a rule matches. One read
//! costs 0.1 to 1.6 ms and holds no descriptor past its end (M0.3).

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
};

use shared::Protocol;

const NLMSG_DONE: u16 = 3;
const NLMSG_ERROR: u16 = 2;
const INET_DIAG_CGROUP_ID: u16 = 21;
const NLMSG_HEADER: usize = 16;
/// `struct inet_diag_msg`: family, state, timer, retrans, the 48-byte socket id, expires,
/// rqueue, wqueue, uid, inode.
const DIAG_MSG: usize = 72;
const TCP_TIME_WAIT: u8 = 6;
const AF_INET: u8 = 2;

/// One IPv4 socket of a table read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Socket {
    pub local: SocketAddrV4,
    /// Unspecified for a UDP socket that never connected.
    pub remote: SocketAddrV4,
    /// The cgroup the socket was made in; `None` where the kernel does not say.
    pub cgroup: Option<u64>,
    /// What a closed TCP socket left (TIME_WAIT): its flow has ended and its owner is gone.
    pub closed: bool,
}

/// The OS table of sockets, one read at a time.
pub trait SocketTable: Send {
    /// Reads every IPv4 socket of `protocol`.
    ///
    /// # Errors
    /// The OS refused the table read.
    fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>>;
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_ne_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn align4(len: usize) -> usize {
    (len + 3) & !3
}

/// One message of the dump as a socket; `None` for what is not an IPv4 socket's message.
fn parse_socket(message: &[u8]) -> Option<Socket> {
    let diag = message.get(NLMSG_HEADER..)?;
    if diag.len() < DIAG_MSG || diag[0] != AF_INET {
        return None;
    }
    let closed = diag[1] == TCP_TIME_WAIT;
    // The socket id: sport and dport (big endian), src[16] and dst[16] (an IPv4 address in the
    // first four bytes), interface, cookie.
    let id = &diag[4..52];
    let local_port = u16::from_be_bytes([id[0], id[1]]);
    let remote_port = u16::from_be_bytes([id[2], id[3]]);
    let local = Ipv4Addr::new(id[4], id[5], id[6], id[7]);
    let remote = Ipv4Addr::new(id[20], id[21], id[22], id[23]);
    let mut cgroup = None;
    let mut at = DIAG_MSG;
    while at + 4 <= diag.len() {
        let len = usize::from(u16_at(diag, at));
        let kind = u16_at(diag, at + 2) & 0x3fff;
        if len < 4 || at + len > diag.len() {
            break;
        }
        if kind == INET_DIAG_CGROUP_ID && len >= 12 {
            cgroup = Some(u64::from_ne_bytes(diag[at + 4..at + 12].try_into().ok()?));
        }
        at += align4(len);
    }
    Some(Socket {
        local: SocketAddrV4::new(local, local_port),
        remote: SocketAddrV4::new(remote, remote_port),
        cgroup,
        closed,
    })
}

/// Reads the netlink messages in `bytes`, one datagram of the dump, into `out`. Returns whether
/// the dump ended with it.
///
/// # Errors
/// The kernel answered with an error message.
fn parse_datagram(bytes: &[u8], out: &mut Vec<Socket>) -> io::Result<bool> {
    let mut at = 0;
    while at + NLMSG_HEADER <= bytes.len() {
        let message_len = u32_at(bytes, at) as usize;
        let kind = u16_at(bytes, at + 4);
        if message_len < NLMSG_HEADER || at + message_len > bytes.len() {
            break;
        }
        match kind {
            NLMSG_DONE => return Ok(true),
            NLMSG_ERROR => {
                let code = bytes
                    .get(at + NLMSG_HEADER..at + NLMSG_HEADER + 4)
                    .map_or(0, |code| {
                        i32::from_ne_bytes(code.try_into().unwrap_or([0; 4]))
                    });
                return Err(io::Error::from_raw_os_error(-code));
            }
            _ => {}
        }
        out.extend(parse_socket(&bytes[at..at + message_len]));
        at += align4(message_len);
    }
    Ok(false)
}

#[cfg(target_os = "linux")]
pub use netlink::SockDiag;

#[cfg(target_os = "linux")]
mod netlink {
    use std::{
        io, mem,
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
    };

    use shared::Protocol;

    use super::{AF_INET, Socket, SocketTable, parse_datagram};

    const NETLINK_SOCK_DIAG: i32 = 4;
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const NLM_F_REQUEST: u16 = 0x1;
    const NLM_F_DUMP: u16 = 0x300;
    const IPPROTO_TCP: u8 = 6;
    const IPPROTO_UDP: u8 = 17;

    /// `struct nlmsghdr` and `struct inet_diag_req_v2`.
    #[repr(C)]
    struct Request {
        len: u32,
        kind: u16,
        flags: u16,
        seq: u32,
        pid: u32,
        family: u8,
        protocol: u8,
        ext: u8,
        pad: u8,
        states: u32,
        id: [u8; 48],
    }

    /// A `sock_diag` netlink socket.
    #[derive(Debug)]
    pub struct SockDiag {
        socket: OwnedFd,
        buffer: Vec<u8>,
        seq: u32,
    }

    impl SockDiag {
        /// Opens the netlink socket. It needs root for the other users' sockets.
        ///
        /// # Errors
        /// The kernel has no `sock_diag` or refused the socket.
        pub fn open() -> io::Result<Self> {
            // SAFETY: plain socket creation; the descriptor is owned at once.
            let fd = unsafe {
                libc::socket(
                    libc::AF_NETLINK,
                    libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                    NETLINK_SOCK_DIAG,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                // SAFETY: `fd` was just opened and nothing else owns it.
                socket: unsafe { OwnedFd::from_raw_fd(fd) },
                buffer: vec![0; 64 * 1024],
                seq: 0,
            })
        }

        fn request(&mut self, protocol: Protocol) -> io::Result<()> {
            self.seq = self.seq.wrapping_add(1);
            let request = Request {
                len: mem::size_of::<Request>() as u32,
                kind: SOCK_DIAG_BY_FAMILY,
                flags: NLM_F_REQUEST | NLM_F_DUMP,
                seq: self.seq,
                pid: 0,
                family: AF_INET,
                protocol: match protocol {
                    Protocol::Tcp => IPPROTO_TCP,
                    Protocol::Udp => IPPROTO_UDP,
                },
                ext: 0,
                pad: 0,
                states: u32::MAX,
                id: [0; 48],
            };
            // SAFETY: `request` is plain data of the given size.
            let sent = unsafe {
                libc::send(
                    self.socket.as_raw_fd(),
                    (&raw const request).cast(),
                    mem::size_of::<Request>(),
                    0,
                )
            };
            if sent < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    impl SocketTable for SockDiag {
        fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>> {
            self.request(protocol)?;
            let mut sockets = Vec::new();
            loop {
                // SAFETY: `buffer` holds its length in writable bytes.
                let len = unsafe {
                    libc::recv(
                        self.socket.as_raw_fd(),
                        self.buffer.as_mut_ptr().cast(),
                        self.buffer.len(),
                        0,
                    )
                };
                if len < 0 {
                    return Err(io::Error::last_os_error());
                }
                if parse_datagram(&self.buffer[..len as usize], &mut sockets)? {
                    return Ok(sockets);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};

        use super::*;

        /// Needs a Linux kernel with `sock_diag`; any user sees its own sockets. Run with
        /// `cargo test -p backend -- --ignored sock_diag` on a Linux machine or in a VM.
        #[test]
        #[ignore = "reads the kernel's socket table; run on Linux"]
        fn test_sock_diag_finds_this_processs_own_socket_with_its_cgroup() {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (_server, _) = listener.accept().unwrap();
            let local = client.local_addr().unwrap();

            let sockets = SockDiag::open().unwrap().read(Protocol::Tcp).unwrap();

            let ours = sockets
                .iter()
                .find(|socket| std::net::SocketAddr::V4(socket.local) == local)
                .expect("the socket is in the table");
            assert!(ours.cgroup.is_some_and(|id| id > 0));
            assert!(!ours.closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message of the dump: the netlink header, an `inet_diag_msg` and an attribute.
    fn message(
        local: ([u8; 4], u16),
        remote: ([u8; 4], u16),
        state: u8,
        cgroup: Option<u64>,
    ) -> Vec<u8> {
        let mut diag = vec![0u8; DIAG_MSG];
        diag[0] = AF_INET;
        diag[1] = state;
        diag[4..6].copy_from_slice(&local.1.to_be_bytes());
        diag[6..8].copy_from_slice(&remote.1.to_be_bytes());
        diag[8..12].copy_from_slice(&local.0);
        diag[24..28].copy_from_slice(&remote.0);
        if let Some(cgroup) = cgroup {
            diag.extend_from_slice(&12u16.to_ne_bytes());
            diag.extend_from_slice(&INET_DIAG_CGROUP_ID.to_ne_bytes());
            diag.extend_from_slice(&cgroup.to_ne_bytes());
        }
        netlink(20, &diag)
    }

    fn netlink(kind: u16, payload: &[u8]) -> Vec<u8> {
        let len = u32::try_from(NLMSG_HEADER + payload.len()).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&len.to_ne_bytes());
        bytes.extend_from_slice(&kind.to_ne_bytes());
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(payload);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes
    }

    fn address(octets: [u8; 4], port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::from(octets), port)
    }

    #[test]
    fn test_a_socket_is_read_with_its_addresses_and_cgroup() {
        let bytes = message(
            ([198, 19, 0, 1], 40000),
            ([203, 0, 113, 7], 443),
            1,
            Some(8327),
        );

        let mut out = Vec::new();
        let done = parse_datagram(&bytes, &mut out).unwrap();

        assert!(!done);
        assert_eq!(
            out,
            [Socket {
                local: address([198, 19, 0, 1], 40000),
                remote: address([203, 0, 113, 7], 443),
                cgroup: Some(8327),
                closed: false,
            }]
        );
    }

    #[test]
    fn test_a_time_wait_socket_is_closed_and_one_without_the_attribute_has_no_cgroup() {
        let wait = message(([10, 0, 0, 2], 1), ([10, 0, 0, 3], 2), TCP_TIME_WAIT, None);

        let mut out = Vec::new();
        parse_datagram(&wait, &mut out).unwrap();

        assert!(out[0].closed);
        assert_eq!(out[0].cgroup, None);
    }

    #[test]
    fn test_several_messages_of_a_datagram_and_the_end_of_the_dump() {
        let mut bytes = message(([1, 1, 1, 1], 1), ([2, 2, 2, 2], 2), 1, Some(1));
        bytes.extend(message(([3, 3, 3, 3], 3), ([4, 4, 4, 4], 4), 1, Some(2)));
        bytes.extend(netlink(NLMSG_DONE, &0i32.to_ne_bytes()));

        let mut out = Vec::new();
        let done = parse_datagram(&bytes, &mut out).unwrap();

        assert!(done);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].cgroup, Some(2));
    }

    #[test]
    fn test_an_error_message_is_the_os_error_it_carries() {
        let bytes = netlink(NLMSG_ERROR, &(-1i32).to_ne_bytes());

        let error = parse_datagram(&bytes, &mut Vec::new()).unwrap_err();

        assert_eq!(error.raw_os_error(), Some(1));
    }

    #[test]
    fn test_a_non_ipv4_message_and_a_truncated_one_are_skipped() {
        let mut ipv6 = message(([1, 1, 1, 1], 1), ([2, 2, 2, 2], 2), 1, Some(1));
        ipv6[NLMSG_HEADER] = 10;
        let short = netlink(20, &[AF_INET; 20]);
        let mut cut = message(([1, 1, 1, 1], 1), ([2, 2, 2, 2], 2), 1, Some(1));
        cut.truncate(cut.len() - 6);
        let mut out = Vec::new();

        for bytes in [ipv6, short, cut] {
            parse_datagram(&bytes, &mut out).unwrap();
        }

        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn test_an_attribute_that_overruns_the_message_is_ignored() {
        let mut bytes = message(([1, 1, 1, 1], 1), ([2, 2, 2, 2], 2), 1, Some(5));
        let at = bytes.len() - 12;
        bytes[at..at + 2].copy_from_slice(&200u16.to_ne_bytes());

        let mut out = Vec::new();
        parse_datagram(&bytes, &mut out).unwrap();

        assert_eq!(out[0].cgroup, None);
    }
}
