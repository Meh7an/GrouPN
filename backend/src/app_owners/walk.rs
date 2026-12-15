//! The sockets of every process on macOS, read from the descriptors each process holds (what
//! `lsof` does): the process list, each process' descriptor list, and for each socket descriptor
//! libproc's `struct socket_fdinfo`.
//!
//! The sockets table of the kernel (`pcblist_n`) is no way to find an owner: it shows a process
//! only its own sockets unless it is root, and the pid it records is the last process to touch a
//! socket, which becomes the TUN's owner once the router writes a reply into the utun. Only the
//! process that holds the descriptor is the owner. This reads one `socket_fdinfo` of
//! [`FDINFO_SIZE`] bytes per socket, at offsets printed from the SDK's `sys/proc_info.h`; the
//! decoding only reads bytes, so it runs and is tested on every OS, and the calls that fill the
//! bytes are in `macos::owners`.
//!
//! The walk lists only sockets some process holds: a TCP connection that has been closed and
//! lingers in TIME_WAIT has no descriptor and is not seen, so a flow that ended before the read
//! is [`Found::Missing`](crate::sockets::Found), where Windows' table says it ended. A socket
//! whose state says it is closed is kept and counts as closed.

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
};

use shared::Protocol;

use crate::{batch::Table, sockets::Socket};

/// `sizeof(struct socket_fdinfo)`.
pub const FDINFO_SIZE: usize = 792;
/// `socket_info.soi_protocol`.
const SOI_PROTOCOL: usize = 180;
/// `socket_info.soi_state`, a `short`.
const SOI_STATE: usize = 192;
/// `socket_info.soi_kind`: which member of the union that follows is valid.
const SOI_KIND: usize = 256;
/// `in_sockinfo.insi_fport` and `insi_lport`: an `int` whose first two bytes are the port in
/// network order. `pri_in` and `pri_tcp.tcpsi_ini` start at the same place.
const INSI_FPORT: usize = 264;
const INSI_LPORT: usize = 268;
/// `in_sockinfo.insi_vflag`.
const INSI_VFLAG: usize = 288;
/// The IPv4 address in the last word of `insi_faddr` and `insi_laddr` (an `in4in6_addr`).
const INSI_FADDR4: usize = 308;
const INSI_LADDR4: usize = 324;
/// `tcp_sockinfo.tcpsi_state`, the `int` after the `in_sockinfo`.
const TCPSI_STATE: usize = 344;

/// `SOCKINFO_IN`: a UDP (or raw) socket, only an `in_sockinfo`.
const SOCKINFO_IN: i32 = 1;
/// `SOCKINFO_TCP`: a TCP socket, a `tcp_sockinfo`.
const SOCKINFO_TCP: i32 = 2;
/// `INP_IPV4` in `insi_vflag`: the socket's addresses are IPv4 ones, which a dual-stack socket
/// with an IPv4-mapped peer has too.
const INP_IPV4: u8 = 0x1;
/// `SS_NOFDREF` in `soi_state`: no descriptor refers to the socket any more.
const SS_NOFDREF: i16 = 0x001;
/// `TSI_S_CLOSED` and `TSI_S_TIME_WAIT`: the connection has ended.
const TSI_S_CLOSED: i32 = 0;
const TSI_S_TIME_WAIT: i32 = 10;

const IPPROTO_TCP: i32 = 6;
const IPPROTO_UDP: i32 = 17;

/// `len` bytes at `at`, or `None` where the buffer is too short.
fn bytes<const N: usize>(info: &[u8], at: usize) -> Option<[u8; N]> {
    info.get(at..at.checked_add(N)?)?.try_into().ok()
}

/// A native-endian `int` of `socket_fdinfo`.
fn int(info: &[u8], at: usize) -> Option<i32> {
    bytes(info, at).map(i32::from_ne_bytes)
}

/// A port: the first two bytes of an `int` hold it in network order.
fn port(info: &[u8], at: usize) -> Option<u16> {
    bytes(info, at).map(u16::from_be_bytes)
}

fn address(info: &[u8], at: usize) -> Option<Ipv4Addr> {
    bytes::<4>(info, at).map(Ipv4Addr::from)
}

/// The IPv4 TCP or UDP socket `info` describes, held by `pid`; `None` for any other kind of
/// descriptor information (a Unix or IPv6-only socket, a raw socket, or one of the other
/// protocol) and for bytes that are too short.
pub fn decode(info: &[u8], protocol: Protocol, pid: u32) -> Option<Socket> {
    let (wanted_kind, wanted_protocol) = match protocol {
        Protocol::Tcp => (SOCKINFO_TCP, IPPROTO_TCP),
        Protocol::Udp => (SOCKINFO_IN, IPPROTO_UDP),
    };
    if int(info, SOI_KIND)? != wanted_kind
        || int(info, SOI_PROTOCOL)? != wanted_protocol
        || bytes::<1>(info, INSI_VFLAG)?[0] & INP_IPV4 == 0
    {
        return None;
    }
    let no_descriptor = i16::from_ne_bytes(bytes(info, SOI_STATE)?) & SS_NOFDREF != 0;
    let ended = protocol == Protocol::Tcp
        && matches!(int(info, TCPSI_STATE)?, TSI_S_CLOSED | TSI_S_TIME_WAIT);
    Some(Socket {
        local: SocketAddrV4::new(address(info, INSI_LADDR4)?, port(info, INSI_LPORT)?),
        remote: SocketAddrV4::new(address(info, INSI_FADDR4)?, port(info, INSI_FPORT)?),
        pid,
        closed: no_descriptor || ended || pid == 0,
    })
}

/// What the walk reads: the process list and the socket descriptors of one process.
pub trait Descriptors: Send {
    /// The pids of every process.
    ///
    /// # Errors
    /// The list could not be read.
    fn pids(&mut self) -> io::Result<Vec<u32>>;

    /// Calls `visit` with the `socket_fdinfo` bytes of each socket descriptor of `pid`; for a
    /// process that is gone or that this one may not read, it calls nothing.
    fn sockets(&mut self, pid: u32, visit: &mut dyn FnMut(&[u8]));
}

/// The sockets of all processes, one walk per read.
#[derive(Debug)]
pub struct Walk<D>(D);

impl<D: Descriptors> Walk<D> {
    pub fn new(descriptors: D) -> Self {
        Self(descriptors)
    }
}

impl<D: Descriptors> Table for Walk<D> {
    type Row = Socket;

    fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>> {
        let mut found = Vec::new();
        for pid in self.0.pids()? {
            self.0.sockets(pid, &mut |info| {
                found.extend(decode(info, protocol, pid));
            });
        }
        Ok(found)
    }
}

/// Test fixtures: a `socket_fdinfo` as macOS writes it.
#[cfg(test)]
pub mod fixtures {
    use super::*;

    /// What a fixture socket is, besides its addresses.
    #[derive(Debug, Clone, Copy)]
    pub struct Shape {
        pub kind: i32,
        pub protocol: i32,
        pub vflag: u8,
        pub state: i16,
        pub tcp_state: i32,
    }

    pub const ESTABLISHED: i32 = 4;
    pub const LISTEN: i32 = 1;

    pub const TCP: Shape = Shape {
        kind: SOCKINFO_TCP,
        protocol: IPPROTO_TCP,
        vflag: INP_IPV4,
        state: 0,
        tcp_state: ESTABLISHED,
    };

    pub const UDP: Shape = Shape {
        kind: SOCKINFO_IN,
        protocol: IPPROTO_UDP,
        vflag: INP_IPV4,
        state: 0,
        tcp_state: 0,
    };

    fn put(info: &mut [u8], at: usize, value: &[u8]) {
        info[at..at + value.len()].copy_from_slice(value);
    }

    /// The `socket_fdinfo` of a socket from `local` to `remote`.
    pub fn fdinfo(shape: Shape, local: SocketAddrV4, remote: SocketAddrV4) -> Vec<u8> {
        let mut info = vec![0; FDINFO_SIZE];
        put(&mut info, SOI_PROTOCOL, &shape.protocol.to_ne_bytes());
        put(&mut info, SOI_STATE, &shape.state.to_ne_bytes());
        put(&mut info, SOI_KIND, &shape.kind.to_ne_bytes());
        put(&mut info, INSI_FPORT, &remote.port().to_be_bytes());
        put(&mut info, INSI_LPORT, &local.port().to_be_bytes());
        put(&mut info, INSI_VFLAG, &[shape.vflag]);
        put(&mut info, INSI_FADDR4, &remote.ip().octets());
        put(&mut info, INSI_LADDR4, &local.ip().octets());
        put(&mut info, TCPSI_STATE, &shape.tcp_state.to_ne_bytes());
        info
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{fixtures::*, *};

    const TUN: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    const REMOTE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
    const NOWHERE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);

    fn at(port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(TUN, port)
    }

    #[test]
    fn test_a_tcp_socket_is_decoded_from_the_offsets_of_the_sdks_struct() {
        // The bytes of one connection, written by hand at the offsets the SDK prints: 198.19.0.1
        // port 49152 (0xc000) to 203.0.113.7 port 443 (0x01bb), IPv4, TCP ESTABLISHED.
        let mut info = vec![0; FDINFO_SIZE];
        info[180..184].copy_from_slice(&6i32.to_ne_bytes());
        info[256..260].copy_from_slice(&2i32.to_ne_bytes());
        info[264..266].copy_from_slice(&[0x01, 0xbb]);
        info[268..270].copy_from_slice(&[0xc0, 0x00]);
        info[288] = 1;
        info[308..312].copy_from_slice(&[203, 0, 113, 7]);
        info[324..328].copy_from_slice(&[198, 19, 0, 1]);
        info[344..348].copy_from_slice(&4i32.to_ne_bytes());

        let socket = decode(&info, Protocol::Tcp, 4321);

        assert_eq!(
            socket,
            Some(Socket {
                local: at(49152),
                remote: REMOTE,
                pid: 4321,
                closed: false,
            })
        );
        assert_eq!(decode(&info, Protocol::Udp, 4321), None);
    }

    #[test]
    fn test_a_udp_socket_is_decoded_with_or_without_a_peer() {
        let bound = fdinfo(UDP, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 5353), NOWHERE);
        let connected = fdinfo(UDP, at(5000), REMOTE);

        assert_eq!(
            decode(&bound, Protocol::Udp, 7),
            Some(Socket {
                local: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 5353),
                remote: NOWHERE,
                pid: 7,
                closed: false,
            })
        );
        assert_eq!(decode(&connected, Protocol::Udp, 7).unwrap().remote, REMOTE);
        assert_eq!(decode(&connected, Protocol::Tcp, 7), None);
    }

    #[test]
    fn test_every_port_byte_order_and_address_round_trips() {
        for port in [1, 0x00ff, 0xff00, 0x1234, 65535] {
            let info = fdinfo(
                TCP,
                at(port),
                SocketAddrV4::new(Ipv4Addr::new(1, 2, 3, 4), port),
            );

            let socket = decode(&info, Protocol::Tcp, 1).unwrap();

            assert_eq!(socket.local, at(port));
            assert_eq!(socket.remote.ip(), &Ipv4Addr::new(1, 2, 3, 4));
            assert_eq!(socket.remote.port(), port);
        }
    }

    #[test]
    fn test_a_socket_that_has_ended_or_has_no_descriptor_counts_as_closed() {
        let state = |shape: Shape| decode(&fdinfo(shape, at(1), REMOTE), Protocol::Tcp, 9);

        assert!(!state(TCP).unwrap().closed);
        assert!(
            state(Shape {
                tcp_state: 0,
                ..TCP
            })
            .unwrap()
            .closed,
            "CLOSED"
        );
        assert!(
            state(Shape {
                tcp_state: 10,
                ..TCP
            })
            .unwrap()
            .closed,
            "TIME_WAIT"
        );
        assert!(
            state(Shape { state: 1, ..TCP }).unwrap().closed,
            "SS_NOFDREF"
        );
        assert!(
            !state(Shape {
                tcp_state: LISTEN,
                ..TCP
            })
            .unwrap()
            .closed
        );
        assert!(
            decode(&fdinfo(TCP, at(1), REMOTE), Protocol::Tcp, 0)
                .unwrap()
                .closed
        );
    }

    #[test]
    fn test_other_kinds_of_descriptor_are_not_ipv4_sockets() {
        let ipv6 = fdinfo(Shape { vflag: 0x2, ..TCP }, at(1), REMOTE);
        let mapped = fdinfo(Shape { vflag: 0x3, ..TCP }, at(1), REMOTE);
        let unix = fdinfo(
            Shape {
                kind: 3,
                protocol: 0,
                ..TCP
            },
            at(1),
            REMOTE,
        );

        assert_eq!(decode(&ipv6, Protocol::Tcp, 1), None);
        assert!(decode(&mapped, Protocol::Tcp, 1).is_some());
        assert_eq!(decode(&unix, Protocol::Tcp, 1), None);
        assert_eq!(decode(&[0; 100], Protocol::Tcp, 1), None, "too short");
        assert_eq!(decode(&[], Protocol::Udp, 1), None);
    }

    /// Descriptors that a test lists by pid; a pid that is not in it is unreadable.
    struct Fake {
        pids: Vec<u32>,
        sockets: HashMap<u32, Vec<Vec<u8>>>,
        failing: bool,
    }

    impl Descriptors for Fake {
        fn pids(&mut self) -> io::Result<Vec<u32>> {
            if self.failing {
                return Err(io::Error::other("no process list"));
            }
            Ok(self.pids.clone())
        }

        fn sockets(&mut self, pid: u32, visit: &mut dyn FnMut(&[u8])) {
            for info in self.sockets.get(&pid).into_iter().flatten() {
                visit(info);
            }
        }
    }

    fn fake(failing: bool) -> Fake {
        Fake {
            pids: vec![1, 100, 101, 999],
            sockets: HashMap::from([
                (
                    100,
                    vec![
                        fdinfo(TCP, at(40000), REMOTE),
                        fdinfo(UDP, at(5000), NOWHERE),
                        vec![0; 12],
                    ],
                ),
                (101, vec![fdinfo(TCP, at(40001), REMOTE)]),
            ]),
            failing,
        }
    }

    #[test]
    fn test_a_walk_reads_the_sockets_of_the_protocol_asked_from_every_readable_process() {
        let mut walk = Walk::new(fake(false));

        let tcp = walk.read(Protocol::Tcp).unwrap();
        let udp = walk.read(Protocol::Udp).unwrap();

        let ports = |sockets: &[Socket]| -> Vec<(u16, u32)> {
            sockets
                .iter()
                .map(|socket| (socket.local.port(), socket.pid))
                .collect()
        };
        assert_eq!(ports(&tcp), [(40000, 100), (40001, 101)]);
        assert_eq!(ports(&udp), [(5000, 100)]);
    }

    #[test]
    fn test_a_walk_that_cannot_list_the_processes_is_an_error() {
        assert!(Walk::new(fake(true)).read(Protocol::Tcp).is_err());
    }
}
