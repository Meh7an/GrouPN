//! The first packet of a flow, as the router reads it from the TUN.

use std::{
    collections::HashMap,
    fmt,
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

const TCP: u8 = 6;
const UDP: u8 = 17;
const SYN: u8 = 0x02;
const ACK: u8 = 0x10;
/// A UDP 4-tuple quiet this long counts as a new flow when it shows up again.
const UDP_IDLE: Duration = Duration::from_secs(30);
const UDP_REMEMBERED: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
}

/// A flow as its owner's socket sees it: `local` is the socket's own address on the TUN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub protocol: Protocol,
    pub local: SocketAddrV4,
    pub remote: SocketAddrV4,
}

impl FlowKey {
    /// The kind of flow the measurements group by.
    pub fn class(&self) -> &'static str {
        match (self.protocol, self.remote.port()) {
            (Protocol::Udp, 53) => "dns",
            (Protocol::Tcp, 53) => "dns-tcp",
            (Protocol::Udp, _) => "udp",
            (Protocol::Tcp, _) => "tcp",
        }
    }
}

impl fmt::Display for FlowKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let protocol = match self.protocol {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
        };
        write!(f, "{protocol} {} -> {}", self.local, self.remote)
    }
}

/// Picks the packets that start a flow: a TCP SYN, or a UDP 4-tuple not seen lately.
#[derive(Debug, Default)]
pub struct NewFlows {
    udp: HashMap<(SocketAddrV4, SocketAddrV4), Instant>,
}

impl NewFlows {
    pub fn first_packet(&mut self, packet: &[u8], now: Instant) -> Option<FlowKey> {
        let (protocol, local, remote, flags) = parse(packet)?;
        match protocol {
            Protocol::Tcp => (flags & (SYN | ACK) == SYN).then_some(FlowKey {
                protocol,
                local,
                remote,
            }),
            Protocol::Udp => {
                if self.udp.len() > UDP_REMEMBERED {
                    self.udp
                        .retain(|_, seen| now.duration_since(*seen) < UDP_IDLE);
                }
                let last = self.udp.insert((local, remote), now);
                let new = last.is_none_or(|seen| now.duration_since(seen) >= UDP_IDLE);
                new.then_some(FlowKey {
                    protocol,
                    local,
                    remote,
                })
            }
        }
    }
}

fn parse(packet: &[u8]) -> Option<(Protocol, SocketAddrV4, SocketAddrV4, u8)> {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return None;
    }
    let header = usize::from(packet[0] & 0x0f) * 4;
    let fragment = u16::from_be_bytes([packet[6], packet[7]]) & 0x1fff;
    if fragment != 0 {
        return None;
    }
    let protocol = match packet[9] {
        TCP => Protocol::Tcp,
        UDP => Protocol::Udp,
        _ => return None,
    };
    let source = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
    let destination = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
    let transport = packet.get(header..)?;
    let source_port = u16::from_be_bytes([*transport.first()?, *transport.get(1)?]);
    let destination_port = u16::from_be_bytes([*transport.get(2)?, *transport.get(3)?]);
    let flags = match protocol {
        Protocol::Tcp => *transport.get(13)?,
        Protocol::Udp => 0,
    };
    Some((
        protocol,
        SocketAddrV4::new(source, source_port),
        SocketAddrV4::new(destination, destination_port),
        flags,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(protocol: u8, flags: u8) -> Vec<u8> {
        let mut packet = vec![0u8; 40];
        packet[0] = 0x45;
        packet[9] = protocol;
        packet[12..16].copy_from_slice(&[198, 19, 200, 1]);
        packet[16..20].copy_from_slice(&[10, 0, 0, 9]);
        packet[20..22].copy_from_slice(&50_000u16.to_be_bytes());
        packet[22..24].copy_from_slice(&7_001u16.to_be_bytes());
        packet[33] = flags;
        packet
    }

    #[test]
    fn test_first_packet_syn_is_new_ack_is_not() {
        let mut flows = NewFlows::default();
        let now = Instant::now();
        let key = flows.first_packet(&packet(TCP, SYN), now).unwrap();
        assert_eq!(key.local, "198.19.200.1:50000".parse().unwrap());
        assert_eq!(key.remote, "10.0.0.9:7001".parse().unwrap());
        assert!(flows.first_packet(&packet(TCP, ACK), now).is_none());
        assert!(flows.first_packet(&packet(TCP, SYN | ACK), now).is_none());
    }

    #[test]
    fn test_first_packet_udp_new_once_until_idle() {
        let mut flows = NewFlows::default();
        let now = Instant::now();
        assert!(flows.first_packet(&packet(UDP, 0), now).is_some());
        assert!(flows.first_packet(&packet(UDP, 0), now).is_none());
        assert!(
            flows
                .first_packet(&packet(UDP, 0), now + UDP_IDLE)
                .is_some()
        );
    }
}
