//! `sock_diag`: one netlink dump of the TCP or UDP table, each socket with its owner's uid and
//! the cgroup v2 id it was made in (`INET_DIAG_CGROUP_ID`). No pid: on Linux the cgroup is what
//! a rule matches.

use std::{
    io, mem,
    net::{Ipv4Addr, SocketAddrV4},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

use super::{Lookup, Owner, Socket};
use crate::flow::Protocol;

const NETLINK_SOCK_DIAG: i32 = 4;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_DUMP: u16 = 0x300;
const NLMSG_DONE: u16 = 3;
const NLMSG_ERROR: u16 = 2;
const INET_DIAG_CGROUP_ID: u16 = 21;
const NLMSG_HEADER: usize = 16;
/// `struct inet_diag_msg`: family, state, timer, retrans, the 48-byte socket id, expires,
/// rqueue, wqueue, uid, inode.
const DIAG_MSG: usize = 72;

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

#[derive(Debug)]
pub struct SockDiag {
    socket: OwnedFd,
    buffer: Vec<u8>,
    seq: u32,
}

impl SockDiag {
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
        self.seq += 1;
        let request = Request {
            len: mem::size_of::<Request>() as u32,
            kind: SOCK_DIAG_BY_FAMILY,
            flags: NLM_F_REQUEST | NLM_F_DUMP,
            seq: self.seq,
            pid: 0,
            family: libc::AF_INET as u8,
            protocol: match protocol {
                Protocol::Tcp => libc::IPPROTO_TCP as u8,
                Protocol::Udp => libc::IPPROTO_UDP as u8,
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

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_ne_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn align4(len: usize) -> usize {
    (len + 3) & !3
}

const TCP_TIME_WAIT: u8 = 6;

/// One socket of the dump: its addresses, uid, cgroup id and whether it is a closed remnant.
fn socket(message: &[u8]) -> Option<(SocketAddrV4, SocketAddrV4, u32, Option<u64>, bool)> {
    let diag = message.get(NLMSG_HEADER..)?;
    if diag.len() < DIAG_MSG {
        return None;
    }
    let closed = diag[1] == TCP_TIME_WAIT;
    // The socket id: sport and dport (big endian), src[4] and dst[4], interface, cookie.
    let id = &diag[4..52];
    let local_port = u16::from_be_bytes([id[0], id[1]]);
    let remote_port = u16::from_be_bytes([id[2], id[3]]);
    let local = Ipv4Addr::new(id[4], id[5], id[6], id[7]);
    let remote = Ipv4Addr::new(id[20], id[21], id[22], id[23]);
    let uid = u32_at(diag, 64);
    let mut cgroup = None;
    let mut at = DIAG_MSG;
    while at + 4 <= diag.len() {
        let len = usize::from(u16_at(diag, at));
        let kind = u16_at(diag, at + 2) & 0x3fff;
        if len < 4 || at + len > diag.len() {
            break;
        }
        if kind == INET_DIAG_CGROUP_ID && len >= 12 {
            let value = &diag[at + 4..at + 12];
            cgroup = Some(u64::from_ne_bytes(value.try_into().ok()?));
        }
        at += align4(len);
    }
    Some((
        SocketAddrV4::new(local, local_port),
        SocketAddrV4::new(remote, remote_port),
        uid,
        cgroup,
        closed,
    ))
}

impl Lookup for SockDiag {
    fn snapshot(&mut self, protocol: Protocol, out: &mut Vec<Socket>) -> io::Result<()> {
        out.clear();
        self.request(protocol)?;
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
            let bytes = &self.buffer[..len as usize];
            let mut at = 0;
            while at + NLMSG_HEADER <= bytes.len() {
                let message_len = u32_at(bytes, at) as usize;
                let kind = u16_at(bytes, at + 4);
                if message_len < NLMSG_HEADER || at + message_len > bytes.len() {
                    break;
                }
                match kind {
                    NLMSG_DONE => return Ok(()),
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
                if let Some((local, remote, uid, cgroup, closed)) =
                    socket(&bytes[at..at + message_len])
                {
                    out.push(Socket {
                        local,
                        remote,
                        owner: Owner {
                            uid: Some(uid),
                            cgroup,
                            closed,
                            ..Owner::default()
                        },
                    });
                }
                at += align4(message_len);
            }
        }
    }
}

pub fn descriptors() -> Option<usize> {
    // The listing itself holds one descriptor while it runs.
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count().saturating_sub(1))
}
