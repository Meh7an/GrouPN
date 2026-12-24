//! The IPv4 packets a LAN direct link looks at or makes itself, where its WireGuard runs inside
//! the agent (v0.3 M3.2): macOS and Android.

use std::net::Ipv4Addr;

/// The discard port, where a probe goes. The other side drops it, once WireGuard has counted it.
const DISCARD_PORT: u16 = 9;
const IPV4_HEADER: usize = 20;
const UDP_HEADER: usize = 8;
const ICMP_HEADER: usize = 8;
/// A probe carries one byte.
const PROBE_LEN: usize = IPV4_HEADER + UDP_HEADER + 1;
const ICMP: u8 = 1;
const UDP: u8 = 17;

/// Whether a peer's `packet` may enter this device: an IPv4 packet to its overlay address `own`,
/// and no probe, which has done its work when WireGuard counted it.
pub fn admits(packet: &[u8], own: Ipv4Addr) -> bool {
    let Some(header) = packet.first_chunk::<IPV4_HEADER>() else {
        return false;
    };
    header[0] >> 4 == 4 && header[16..20] == own.octets() && !is_probe(packet)
}

fn is_probe(packet: &[u8]) -> bool {
    packet.len() == PROBE_LEN
        && packet[0] == 0x45
        && packet[9] == UDP
        && packet[22..24] == DISCARD_PORT.to_be_bytes()
}

/// An IPv4 packet with one byte of UDP from `source` to `destination`'s discard port. The UDP
/// checksum is left at zero, which IPv4 allows.
pub fn probe(source: Ipv4Addr, destination: Ipv4Addr) -> Vec<u8> {
    let mut packet = ipv4(UDP, source, destination, PROBE_LEN);
    packet[20..22].copy_from_slice(&DISCARD_PORT.to_be_bytes());
    packet[22..24].copy_from_slice(&DISCARD_PORT.to_be_bytes());
    packet[24..26].copy_from_slice(&((PROBE_LEN - IPV4_HEADER) as u16).to_be_bytes());
    packet
}

/// What a router answers the sender of `packet`, which is longer than the `mtu` of its way: that
/// it needs to be smaller. It comes from the packet's destination. `None` for what no router
/// answers: a packet that is not IPv4, a later fragment, and an ICMP packet other than a ping.
pub fn too_big(packet: &[u8], mtu: u16) -> Option<Vec<u8>> {
    let header = packet.first_chunk::<IPV4_HEADER>()?;
    let header_len = usize::from(header[0] & 0x0f) * 4;
    let is_later_fragment = u16::from_be_bytes([header[6], header[7]]) & 0x1fff != 0;
    let quoted = packet.get(..header_len + 8)?;
    let is_ping = quoted[header_len] == 8;
    if header[0] >> 4 != 4
        || header_len < IPV4_HEADER
        || is_later_fragment
        || (header[9] == ICMP && !is_ping)
    {
        return None;
    }
    let address =
        |at: usize| Ipv4Addr::from([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    let start = IPV4_HEADER + ICMP_HEADER;
    let mut answer = ipv4(ICMP, address(16), address(12), start + quoted.len());
    answer[20] = 3;
    answer[21] = 4;
    answer[26..28].copy_from_slice(&mtu.to_be_bytes());
    answer[start..].copy_from_slice(quoted);
    let sum = checksum(&answer[IPV4_HEADER..]);
    answer[22..24].copy_from_slice(&sum.to_be_bytes());
    Some(answer)
}

/// A packet of `len` bytes with its header set and the rest zero.
fn ipv4(protocol: u8, source: Ipv4Addr, destination: Ipv4Addr, len: usize) -> Vec<u8> {
    let mut packet = vec![0_u8; len];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&(len as u16).to_be_bytes());
    packet[8] = 64;
    packet[9] = protocol;
    packet[12..16].copy_from_slice(&source.octets());
    packet[16..20].copy_from_slice(&destination.octets());
    let sum = checksum(&packet[..IPV4_HEADER]);
    packet[10..12].copy_from_slice(&sum.to_be_bytes());
    packet
}

/// The internet checksum of `bytes`, whose number is even.
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u32::from(u16::from_be_bytes(*pair)))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 22);
    const PEER: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 12);

    /// An IPv4 TCP packet from the peer to `destination`.
    fn packet(destination: Ipv4Addr) -> Vec<u8> {
        ipv4(6, PEER, destination, 40)
    }

    #[test]
    fn test_only_packets_to_this_devices_own_address_are_admitted() {
        assert!(admits(&packet(OWN), OWN));
        for other in [
            Ipv4Addr::new(10, 66, 0, 1),
            Ipv4Addr::new(192, 168, 1, 20),
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::BROADCAST,
        ] {
            assert!(!admits(&packet(other), OWN), "{other}");
        }
    }

    #[test]
    fn test_ipv6_and_short_packets_are_not_admitted() {
        let mut v6 = packet(OWN);
        v6[0] = 0x60;
        assert!(!admits(&v6, OWN));
        assert!(!admits(&packet(OWN)[..19], OWN));
        assert!(!admits(&[], OWN));
    }

    #[test]
    fn test_a_probe_has_a_valid_header_and_ends_at_the_other_side() {
        let probe = probe(PEER, OWN);

        assert_eq!(checksum(&probe[..IPV4_HEADER]), 0);
        assert!(!admits(&probe, OWN));
        let mut wake_on_lan = probe.clone();
        wake_on_lan.push(0);
        assert!(admits(&wake_on_lan, OWN), "only the probe itself");
    }

    #[test]
    fn test_a_packet_too_big_is_answered_from_its_destination_with_the_mtu() {
        let mut long = packet(PEER);
        long[12..16].copy_from_slice(&OWN.octets());
        long[20..28].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        long.resize(4000, 0);

        let answer = too_big(&long, 1420).unwrap();

        assert_eq!(answer.len(), 56);
        assert_eq!(checksum(&answer[..IPV4_HEADER]), 0);
        assert_eq!(checksum(&answer[IPV4_HEADER..]), 0);
        assert_eq!(answer[9], ICMP);
        assert_eq!(answer[12..16], PEER.octets());
        assert_eq!(answer[16..20], OWN.octets());
        assert_eq!(answer[20..22], [3, 4]);
        assert_eq!(answer[26..28], 1420_u16.to_be_bytes());
        assert_eq!(answer[28..], long[..28]);
    }

    #[test]
    fn test_what_no_router_answers_is_not_answered() {
        let mut fragment = packet(PEER);
        fragment[7] = 1;
        let mut error = packet(PEER);
        error[9] = ICMP;
        error[20] = 3;
        let mut ping = error.clone();
        ping[20] = 8;
        let mut v6 = packet(PEER);
        v6[0] = 0x65;

        assert_eq!(too_big(&fragment, 1420), None);
        assert_eq!(too_big(&error, 1420), None);
        assert!(too_big(&ping, 1420).is_some());
        assert_eq!(too_big(&v6, 1420), None);
        assert_eq!(too_big(&packet(PEER)[..27], 1420), None);
        assert_eq!(too_big(&[], 1420), None);
    }
}
