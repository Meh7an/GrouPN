//! The sockets of an OS table, as the owner lookups of Windows (the IP Helper tables) and macOS
//! (the descriptors of every process) read them, and the search for the socket behind a flow.

use std::net::SocketAddrV4;

use router::FlowKey;
use shared::Protocol;

/// One IPv4 socket of a table read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Socket {
    pub local: SocketAddrV4,
    /// Unspecified for a UDP socket whose table does not say where it sent to, and for one that
    /// is not connected.
    pub remote: SocketAddrV4,
    pub pid: u32,
    /// What a closed socket left (TCP TIME_WAIT), or a socket no process holds (pid 0): its flow
    /// has ended and its owner is gone.
    pub closed: bool,
}

/// What the search for a flow's socket found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// A live socket, held by this process.
    Process(u32),
    /// A socket, but not a live one with one holder: a closed socket's remnant, or two sockets of
    /// different processes that match alike. Reading again would not change it.
    Unknown,
    /// No socket: it is not in the table yet, or was gone before the read.
    Missing,
}

/// The process behind the socket of `flow` in `sockets`.
///
/// A socket matches by its local port and address (an unspecified local address matches any, for
/// UDP sockets bound to all) and, for TCP, its remote address. A UDP socket that is not
/// connected has no remote address, so it matches by its local one alone. A live socket wins
/// over what a closed one left, and one bound to the flow's own address over one bound to all;
/// sockets of different processes that match equally leave the flow's owner unknown.
pub fn find(sockets: &[Socket], flow: &FlowKey) -> Found {
    /// How well sockets match: live, then bound to the flow's own address; and the pids of all
    /// the sockets that match that well.
    type Best = ((bool, bool), Vec<u32>);
    let mut best: Option<Best> = None;
    for socket in sockets {
        if socket.local.port() != flow.local.port() {
            continue;
        }
        let own = socket.local.ip() == flow.local.ip();
        if !own && !socket.local.ip().is_unspecified() {
            continue;
        }
        let connected = socket.remote == flow.remote;
        let unconnected = flow.protocol == Protocol::Udp
            && socket.remote.ip().is_unspecified()
            && socket.remote.port() == 0;
        if !connected && !unconnected {
            continue;
        }
        let rank = (!socket.closed, own);
        match &mut best {
            Some((held, _)) if rank < *held => {}
            Some((held, pids)) if rank == *held => pids.push(socket.pid),
            _ => best = Some((rank, vec![socket.pid])),
        }
    }
    let Some(((live, _), pids)) = best else {
        return Found::Missing;
    };
    match pids.first() {
        Some(&first) if live && pids.iter().all(|&pid| pid == first) => Found::Process(first),
        _ => Found::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    const TUN: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    const PHYSICAL: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);
    const REMOTE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
    const NOWHERE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);

    fn at(address: Ipv4Addr, port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(address, port)
    }

    fn flow(protocol: Protocol, port: u16) -> FlowKey {
        FlowKey {
            protocol,
            local: at(TUN, port),
            remote: REMOTE,
        }
    }

    fn tcp(local: SocketAddrV4, remote: SocketAddrV4, pid: u32, closed: bool) -> Socket {
        Socket {
            local,
            remote,
            pid,
            closed: closed || pid == 0,
        }
    }

    fn udp(local: SocketAddrV4, pid: u32) -> Socket {
        Socket {
            local,
            remote: NOWHERE,
            pid,
            closed: pid == 0,
        }
    }

    #[test]
    fn test_a_tcp_flow_is_found_by_its_addresses() {
        let sockets = [
            tcp(at(TUN, 40000), REMOTE, 100, false),
            tcp(at(TUN, 40001), REMOTE, 101, false),
        ];

        assert_eq!(
            find(&sockets, &flow(Protocol::Tcp, 40001)),
            Found::Process(101)
        );
        assert_eq!(find(&sockets, &flow(Protocol::Tcp, 40002)), Found::Missing);
    }

    #[test]
    fn test_another_remote_or_protocol_or_port_does_not_match() {
        let other = at(Ipv4Addr::new(203, 0, 113, 8), 443);
        let sockets = [
            tcp(at(TUN, 40000), other, 100, false),
            tcp(at(PHYSICAL, 40000), REMOTE, 101, false),
        ];

        assert_eq!(find(&sockets, &flow(Protocol::Tcp, 40000)), Found::Missing);
        assert_eq!(find(&sockets, &flow(Protocol::Udp, 40000)), Found::Missing);
    }

    #[test]
    fn test_a_closed_remnant_is_unknown_and_a_live_socket_wins_over_it() {
        let remnant = tcp(at(TUN, 40000), REMOTE, 100, true);
        let live = tcp(at(TUN, 40000), REMOTE, 200, false);

        assert_eq!(
            find(std::slice::from_ref(&remnant), &flow(Protocol::Tcp, 40000)),
            Found::Unknown
        );
        assert_eq!(
            find(&[remnant, live], &flow(Protocol::Tcp, 40000)),
            Found::Process(200)
        );
    }

    #[test]
    fn test_pid_zero_is_unknown() {
        let sockets = [tcp(at(TUN, 40000), REMOTE, 0, false)];

        assert_eq!(find(&sockets, &flow(Protocol::Tcp, 40000)), Found::Unknown);
        assert_eq!(
            find(&[udp(at(TUN, 5000), 0)], &flow(Protocol::Udp, 5000)),
            Found::Unknown
        );
    }

    #[test]
    fn test_a_udp_socket_matches_by_its_local_address_and_a_wildcard_matches_any() {
        let sockets = [
            udp(at(Ipv4Addr::UNSPECIFIED, 5000), 300),
            udp(at(TUN, 5001), 301),
            udp(at(PHYSICAL, 5002), 302),
        ];

        assert_eq!(
            find(&sockets, &flow(Protocol::Udp, 5000)),
            Found::Process(300)
        );
        assert_eq!(
            find(&sockets, &flow(Protocol::Udp, 5001)),
            Found::Process(301)
        );
        assert_eq!(
            find(&sockets, &flow(Protocol::Udp, 5002)),
            Found::Missing,
            "bound to another address"
        );
    }

    #[test]
    fn test_a_connected_udp_socket_matches_by_its_remote_address_too() {
        let connected = Socket {
            remote: REMOTE,
            ..udp(at(TUN, 5000), 300)
        };
        let elsewhere = Socket {
            remote: at(Ipv4Addr::new(203, 0, 113, 9), 53),
            ..udp(at(TUN, 5001), 301)
        };

        assert_eq!(
            find(&[connected, elsewhere], &flow(Protocol::Udp, 5000)),
            Found::Process(300)
        );
        assert_eq!(
            find(&[udp(at(TUN, 5001), 301)], &flow(Protocol::Udp, 5001)),
            Found::Process(301)
        );
    }

    #[test]
    fn test_a_socket_bound_to_the_flows_address_wins_over_one_bound_to_all() {
        let sockets = [
            udp(at(Ipv4Addr::UNSPECIFIED, 5000), 300),
            udp(at(TUN, 5000), 301),
        ];

        assert_eq!(
            find(&sockets, &flow(Protocol::Udp, 5000)),
            Found::Process(301)
        );
    }

    #[test]
    fn test_two_processes_that_match_equally_leave_the_owner_unknown() {
        let sockets = [
            udp(at(Ipv4Addr::UNSPECIFIED, 5000), 300),
            udp(at(Ipv4Addr::UNSPECIFIED, 5000), 301),
            udp(at(Ipv4Addr::UNSPECIFIED, 5001), 302),
            udp(at(Ipv4Addr::UNSPECIFIED, 5001), 302),
        ];

        assert_eq!(find(&sockets, &flow(Protocol::Udp, 5000)), Found::Unknown);
        assert_eq!(
            find(&sockets, &flow(Protocol::Udp, 5001)),
            Found::Process(302),
            "one process with two sockets is still one owner"
        );
    }

    #[test]
    fn test_listeners_do_not_match_a_tcp_flow() {
        let sockets = [tcp(at(Ipv4Addr::UNSPECIFIED, 40000), NOWHERE, 100, false)];

        assert_eq!(find(&sockets, &flow(Protocol::Tcp, 40000)), Found::Missing);
    }
}
