//! UDP on the TUN, parsed and built by hand: smoltcp's UDP sockets need a fixed port, and the
//! router must see every port.

use std::net::SocketAddrV4;

use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{IpAddress, IpProtocol, Ipv4Packet, Ipv4Repr, UDP_HEADER_LEN, UdpPacket, UdpRepr},
};

const HOP_LIMIT: u8 = 64;

/// One datagram from the TUN's client.
#[derive(Debug, PartialEq, Eq)]
pub struct Datagram<'a> {
    pub source: SocketAddrV4,
    pub destination: SocketAddrV4,
    pub payload: &'a [u8],
}

/// The datagram an IPv4 packet carries, unless it is not UDP or is a fragment.
pub fn parse(packet: &[u8]) -> Option<Datagram<'_>> {
    let ip = Ipv4Packet::new_checked(packet).ok()?;
    if ip.next_header() != IpProtocol::Udp || ip.more_frags() || ip.frag_offset() != 0 {
        return None;
    }
    let source = ip.src_addr();
    let destination = ip.dst_addr();
    let payload_start = usize::from(ip.header_len());
    let udp = UdpPacket::new_checked(&packet[payload_start..usize::from(ip.total_len())]).ok()?;
    let payload_len = usize::from(udp.len()).checked_sub(UDP_HEADER_LEN)?;
    let start = payload_start + UDP_HEADER_LEN;
    Some(Datagram {
        source: SocketAddrV4::new(source, udp.src_port()),
        destination: SocketAddrV4::new(destination, udp.dst_port()),
        payload: packet.get(start..start + payload_len)?,
    })
}

/// An IPv4 packet carrying `payload` from `source` to `destination`, checksums filled in.
pub fn build(source: SocketAddrV4, destination: SocketAddrV4, payload: &[u8]) -> Vec<u8> {
    let caps = ChecksumCapabilities::default();
    let ip_repr = Ipv4Repr {
        src_addr: *source.ip(),
        dst_addr: *destination.ip(),
        next_header: IpProtocol::Udp,
        payload_len: UDP_HEADER_LEN + payload.len(),
        hop_limit: HOP_LIMIT,
    };
    let udp_repr = UdpRepr {
        src_port: source.port(),
        dst_port: destination.port(),
    };
    let mut buf = vec![0; ip_repr.buffer_len() + UDP_HEADER_LEN + payload.len()];
    let mut ip = Ipv4Packet::new_unchecked(&mut buf);
    ip_repr.emit(&mut ip, &caps);
    let mut udp = UdpPacket::new_unchecked(ip.payload_mut());
    udp_repr.emit(
        &mut udp,
        &IpAddress::Ipv4(*source.ip()),
        &IpAddress::Ipv4(*destination.ip()),
        payload.len(),
        |slot| slot.copy_from_slice(payload),
        &caps,
    );
    buf
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn test_build_then_parse_round_trips_with_valid_checksums() {
        let source = SocketAddrV4::new(Ipv4Addr::new(198, 19, 0, 2), 53);
        let destination = SocketAddrV4::new(Ipv4Addr::new(198, 19, 0, 1), 50_000);

        let packet = build(source, destination, b"answer");
        let ip = Ipv4Packet::new_checked(&packet).unwrap();
        let udp = UdpPacket::new_checked(ip.payload()).unwrap();

        assert!(ip.verify_checksum());
        assert!(udp.verify_checksum(
            &IpAddress::Ipv4(*source.ip()),
            &IpAddress::Ipv4(*destination.ip())
        ));
        assert_eq!(
            parse(&packet),
            Some(Datagram {
                source,
                destination,
                payload: b"answer"
            })
        );
    }

    #[test]
    fn test_parse_refuses_fragments_and_other_protocols() {
        let source = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 1);
        let destination = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 2);
        let mut fragment = build(source, destination, b"x");
        fragment[6] |= 0x20;
        let mut tcp = build(source, destination, b"x");
        tcp[9] = 6;

        assert_eq!(parse(&fragment), None);
        assert_eq!(parse(&tcp), None);
    }
}
