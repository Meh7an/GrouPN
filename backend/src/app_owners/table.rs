//! The IP Helper tables of the TCP and UDP sockets, which carry each socket's owning pid
//! (`GetExtendedTcpTable` with `TCP_TABLE_OWNER_PID_ALL`, `GetExtendedUdpTable` with
//! `UDP_TABLE_OWNER_PID`).
//!
//! Both tables are a `DWORD` count followed by that many rows of `DWORD`s, little endian. An
//! address is a `DWORD` holding its octets in order, and a port is a `DWORD` whose low 16 bits
//! hold it in network order. Only the bytes are read here, so the parsing runs on every OS.

use std::net::{Ipv4Addr, SocketAddrV4};

use crate::sockets::Socket;

/// `MIB_TCP_STATE_TIME_WAIT`: the socket's connection has ended.
const TIME_WAIT: u32 = 11;
/// `MIB_TCPROW_OWNER_PID`: state, local address and port, remote address and port, pid.
const TCP_ROW: usize = 24;
/// `MIB_UDPROW_OWNER_PID`: local address and port, pid.
const UDP_ROW: usize = 12;

/// The `DWORD` at `at` of a row.
fn word(row: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([row[at], row[at + 1], row[at + 2], row[at + 3]])
}

fn address(row: &[u8], at: usize) -> Ipv4Addr {
    Ipv4Addr::new(row[at], row[at + 1], row[at + 2], row[at + 3])
}

/// The port in the low half of the `DWORD` at `at`, which is in network order.
fn port(row: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([row[at], row[at + 1]])
}

/// The rows of a table: its count, then that many rows of `row_len` bytes. A buffer shorter than
/// its count says yields the rows it holds.
fn rows(bytes: &[u8], row_len: usize) -> impl Iterator<Item = &[u8]> {
    let count = bytes
        .get(..4)
        .map_or(0, |count| word(count, 0))
        .try_into()
        .unwrap_or(usize::MAX);
    bytes
        .get(4..)
        .unwrap_or_default()
        .chunks_exact(row_len)
        .take(count)
}

/// Reads a `MIB_TCPTABLE_OWNER_PID`.
pub fn parse_tcp(bytes: &[u8]) -> Vec<Socket> {
    rows(bytes, TCP_ROW)
        .map(|row| {
            let pid = word(row, 20);
            Socket {
                local: SocketAddrV4::new(address(row, 4), port(row, 8)),
                remote: SocketAddrV4::new(address(row, 12), port(row, 16)),
                pid,
                closed: word(row, 0) == TIME_WAIT || pid == 0,
            }
        })
        .collect()
}

/// Reads a `MIB_UDPTABLE_OWNER_PID`.
pub fn parse_udp(bytes: &[u8]) -> Vec<Socket> {
    rows(bytes, UDP_ROW)
        .map(|row| {
            let pid = word(row, 8);
            Socket {
                local: SocketAddrV4::new(address(row, 0), port(row, 4)),
                remote: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0),
                pid,
                closed: pid == 0,
            }
        })
        .collect()
}

/// Test fixtures: tables as Windows writes them.
#[cfg(test)]
pub mod fixtures {
    use super::*;

    /// `address` as the `DWORD` Windows keeps it in.
    fn address_word(address: Ipv4Addr) -> [u8; 4] {
        address.octets()
    }

    /// `port` as the `DWORD` Windows keeps it in: network order in the low 16 bits.
    fn port_word(port: u16) -> [u8; 4] {
        let [high, low] = port.to_be_bytes();
        [high, low, 0, 0]
    }

    /// A `MIB_TCPTABLE_OWNER_PID` of `rows`: state, local, remote, pid.
    pub fn tcp_table(rows: &[(u32, SocketAddrV4, SocketAddrV4, u32)]) -> Vec<u8> {
        let mut bytes = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        for (state, local, remote, pid) in rows {
            bytes.extend(state.to_le_bytes());
            bytes.extend(address_word(*local.ip()));
            bytes.extend(port_word(local.port()));
            bytes.extend(address_word(*remote.ip()));
            bytes.extend(port_word(remote.port()));
            bytes.extend(pid.to_le_bytes());
        }
        bytes
    }

    /// A `MIB_UDPTABLE_OWNER_PID` of `rows`: local, pid.
    pub fn udp_table(rows: &[(SocketAddrV4, u32)]) -> Vec<u8> {
        let mut bytes = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        for (local, pid) in rows {
            bytes.extend(address_word(*local.ip()));
            bytes.extend(port_word(local.port()));
            bytes.extend(pid.to_le_bytes());
        }
        bytes
    }

    pub const ESTABLISHED: u32 = 5;
    pub const SYN_SENT: u32 = 3;
    pub const LISTEN: u32 = 2;
    pub const TIME_WAIT_STATE: u32 = super::TIME_WAIT;
}

#[cfg(test)]
mod tests {
    use super::{fixtures::*, *};

    const TUN: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    const REMOTE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
    const NOWHERE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);

    fn at(address: Ipv4Addr, port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(address, port)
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
    fn test_a_tcp_table_is_read_byte_for_byte() {
        // 2 rows: ESTABLISHED 198.19.0.1:49152 -> 203.0.113.7:443 pid 4321, and a TIME_WAIT one.
        let bytes: Vec<u8> = [
            2u32.to_le_bytes().to_vec(),
            [5, 0, 0, 0].to_vec(),
            [198, 19, 0, 1].to_vec(),
            [0xc0, 0x00, 0, 0].to_vec(),
            [203, 0, 113, 7].to_vec(),
            [0x01, 0xbb, 0, 0].to_vec(),
            4321u32.to_le_bytes().to_vec(),
            [11, 0, 0, 0].to_vec(),
            [10, 0, 0, 2].to_vec(),
            [0x1f, 0x90, 0, 0].to_vec(),
            [10, 0, 0, 3].to_vec(),
            [0x00, 0x50, 0, 0].to_vec(),
            77u32.to_le_bytes().to_vec(),
        ]
        .concat();

        let sockets = parse_tcp(&bytes);

        assert_eq!(
            sockets,
            [
                Socket {
                    local: at(TUN, 49152),
                    remote: REMOTE,
                    pid: 4321,
                    closed: false,
                },
                Socket {
                    local: at(Ipv4Addr::new(10, 0, 0, 2), 8080),
                    remote: at(Ipv4Addr::new(10, 0, 0, 3), 80),
                    pid: 77,
                    closed: true,
                },
            ]
        );
    }

    #[test]
    fn test_a_udp_table_is_read_byte_for_byte() {
        // 0.0.0.0:5353 pid 1200 and 198.19.0.1:49153 pid 0.
        let bytes: Vec<u8> = [
            2u32.to_le_bytes().to_vec(),
            [0, 0, 0, 0].to_vec(),
            [0x14, 0xe9, 0, 0].to_vec(),
            1200u32.to_le_bytes().to_vec(),
            [198, 19, 0, 1].to_vec(),
            [0xc0, 0x01, 0, 0].to_vec(),
            0u32.to_le_bytes().to_vec(),
        ]
        .concat();

        let sockets = parse_udp(&bytes);

        assert_eq!(
            sockets,
            [
                udp(at(Ipv4Addr::UNSPECIFIED, 5353), 1200),
                udp(at(TUN, 49153), 0)
            ]
        );
        assert!(sockets[1].closed, "pid 0 is no live socket");
    }

    #[test]
    fn test_the_fixtures_round_trip_every_state_and_port_order() {
        let table = tcp_table(&[
            (ESTABLISHED, at(TUN, 1), REMOTE, 10),
            (SYN_SENT, at(TUN, 0x1234), REMOTE, 11),
            (TIME_WAIT_STATE, at(TUN, 65535), REMOTE, 12),
            (LISTEN, at(Ipv4Addr::UNSPECIFIED, 443), NOWHERE, 13),
        ]);

        let sockets = parse_tcp(&table);

        let ports: Vec<u16> = sockets.iter().map(|socket| socket.local.port()).collect();
        assert_eq!(ports, [1, 0x1234, 65535, 443]);
        let closed: Vec<bool> = sockets.iter().map(|socket| socket.closed).collect();
        assert_eq!(closed, [false, false, true, false]);
        let udp = parse_udp(&udp_table(&[(at(TUN, 0xff00), 5), (at(TUN, 0x00ff), 6)]));
        assert_eq!((udp[0].local.port(), udp[1].local.port()), (0xff00, 0x00ff));
    }

    #[test]
    fn test_a_table_cut_short_yields_the_rows_it_holds_and_never_panics() {
        let table = tcp_table(&[
            (ESTABLISHED, at(TUN, 1), REMOTE, 10),
            (ESTABLISHED, at(TUN, 2), REMOTE, 11),
        ]);

        assert_eq!(parse_tcp(&table[..table.len() - 1]).len(), 1);
        assert_eq!(parse_tcp(&table[..4]).len(), 0);
        assert!(parse_tcp(&table[..3]).is_empty());
        assert!(parse_tcp(&[]).is_empty());
        assert!(parse_udp(&[0xff; 7]).is_empty());
        let mut lying = table.clone();
        lying[..4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            parse_tcp(&lying).len(),
            1,
            "the count says how many are read"
        );
    }
}
