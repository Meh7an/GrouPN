//! Packets on the TUN, parsed and built by hand: smoltcp's UDP sockets need a fixed port, and the
//! router must see every port; and what the router refuses is answered at once.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        Icmpv4DstUnreachable, Icmpv4Packet, Icmpv4Repr, Icmpv6DstUnreachable, Icmpv6Packet,
        Icmpv6Repr, IpAddress, IpProtocol, Ipv4Packet, Ipv4Repr, Ipv6Packet, Ipv6Repr, TcpControl,
        TcpPacket, TcpRepr, UDP_HEADER_LEN, UdpPacket, UdpRepr,
    },
};

const HOP_LIMIT: u8 = 64;
/// What an ICMP error may quote of the packet it refuses.
const ICMPV4_QUOTE: usize = 8;
/// RFC 4443, 2.4: an ICMPv6 error stays within IPv6's minimum MTU of 1280, headers included.
const ICMPV6_QUOTE: usize = 1280 - 2 * 40 - 8;

/// One datagram from the TUN's client.
#[derive(Debug, PartialEq, Eq)]
pub struct Datagram<'a> {
    pub source: SocketAddr,
    pub destination: SocketAddr,
    pub payload: &'a [u8],
}

/// The IP version of a packet.
pub fn version(packet: &[u8]) -> Option<u8> {
    packet.first().map(|byte| byte >> 4)
}

/// Whether `packet` is IPv4 and carries UDP, whole or in part.
pub fn is_udp_v4(packet: &[u8]) -> bool {
    Ipv4Packet::new_checked(packet).is_ok_and(|ip| ip.next_header() == IpProtocol::Udp)
}

/// Whether `packet` is IPv6 and carries TCP to `port`.
pub fn is_tcp_v6_to(packet: &[u8], port: u16) -> bool {
    Ipv6Packet::new_checked(packet).is_ok_and(|ip| {
        ip.next_header() == IpProtocol::Tcp
            && TcpPacket::new_checked(ip.payload()).is_ok_and(|tcp| tcp.dst_port() == port)
    })
}

/// The datagram a packet carries, unless it is not UDP or is a fragment.
pub fn parse(packet: &[u8]) -> Option<Datagram<'_>> {
    let (source, destination, body): (IpAddr, IpAddr, &[u8]) = match version(packet)? {
        4 => {
            let ip = Ipv4Packet::new_checked(packet).ok()?;
            if ip.next_header() != IpProtocol::Udp || ip.more_frags() || ip.frag_offset() != 0 {
                return None;
            }
            let body = &packet[usize::from(ip.header_len())..usize::from(ip.total_len())];
            (ip.src_addr().into(), ip.dst_addr().into(), body)
        }
        6 => {
            let ip = Ipv6Packet::new_checked(packet).ok()?;
            if ip.next_header() != IpProtocol::Udp {
                return None;
            }
            let body = &packet[ip.header_len()..ip.total_len()];
            (ip.src_addr().into(), ip.dst_addr().into(), body)
        }
        _ => return None,
    };
    let udp = UdpPacket::new_checked(body).ok()?;
    Some(Datagram {
        source: SocketAddr::new(source, udp.src_port()),
        destination: SocketAddr::new(destination, udp.dst_port()),
        payload: body.get(UDP_HEADER_LEN..usize::from(udp.len()))?,
    })
}

/// A packet carrying `payload` from `source` to `destination`, checksums filled in; `None` when
/// the two are of different families.
pub fn build(source: SocketAddr, destination: SocketAddr, payload: &[u8]) -> Option<Vec<u8>> {
    let caps = ChecksumCapabilities::default();
    let udp_repr = UdpRepr {
        src_port: source.port(),
        dst_port: destination.port(),
    };
    let len = UDP_HEADER_LEN + payload.len();
    let (mut buf, body) = match (source.ip(), destination.ip()) {
        (IpAddr::V4(from), IpAddr::V4(to)) => ipv4(from, to, IpProtocol::Udp, len),
        (IpAddr::V6(from), IpAddr::V6(to)) => ipv6(from, to, IpProtocol::Udp, len),
        _ => return None,
    };
    let mut udp = UdpPacket::new_unchecked(&mut buf[body..]);
    udp_repr.emit(
        &mut udp,
        &IpAddress::from(source.ip()),
        &IpAddress::from(destination.ip()),
        payload.len(),
        |slot| slot.copy_from_slice(payload),
        &caps,
    );
    Some(buf)
}

/// An ICMP port unreachable for the datagram `payload` that `source` sent to `destination`.
pub fn port_unreachable(
    source: SocketAddr,
    destination: SocketAddr,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let refused = build(source, destination, payload)?;
    match (source.ip(), destination.ip()) {
        (IpAddr::V4(client), IpAddr::V4(target)) => {
            let ip = Ipv4Packet::new_checked(refused.as_slice()).ok()?;
            let body = ip.payload();
            let repr = Icmpv4Repr::DstUnreachable {
                reason: Icmpv4DstUnreachable::PortUnreachable,
                header: Ipv4Repr {
                    src_addr: client,
                    dst_addr: target,
                    next_header: IpProtocol::Udp,
                    payload_len: body.len(),
                    hop_limit: HOP_LIMIT,
                },
                data: &body[..body.len().min(ICMPV4_QUOTE)],
            };
            let (mut buf, start) = ipv4(target, client, IpProtocol::Icmp, repr.buffer_len());
            let mut icmp = Icmpv4Packet::new_unchecked(&mut buf[start..]);
            repr.emit(&mut icmp, &ChecksumCapabilities::default());
            Some(buf)
        }
        _ => reject_v6(&refused),
    }
}

/// The answer that refuses an IPv6 packet at once: a TCP reset, else an ICMPv6 unreachable.
/// `None` for what must not be answered: resets, ICMPv6 other than an echo request, multicast.
pub fn reject_v6(packet: &[u8]) -> Option<Vec<u8>> {
    let ip = Ipv6Packet::new_checked(packet).ok()?;
    let (client, target) = (ip.src_addr(), ip.dst_addr());
    if client.is_unspecified() || client.is_multicast() || target.is_multicast() {
        return None;
    }
    let reason = match ip.next_header() {
        IpProtocol::Tcp => return reset_v6(client, target, ip.payload()),
        IpProtocol::Udp => Icmpv6DstUnreachable::PortUnreachable,
        IpProtocol::Icmpv6 if ip.payload().first() != Some(&ECHO_REQUEST_V6) => return None,
        _ => Icmpv6DstUnreachable::AdminProhibit,
    };
    let body = ip.payload();
    let repr = Icmpv6Repr::DstUnreachable {
        reason,
        header: Ipv6Repr {
            src_addr: client,
            dst_addr: target,
            next_header: ip.next_header(),
            payload_len: body.len(),
            hop_limit: ip.hop_limit(),
        },
        data: &body[..body.len().min(ICMPV6_QUOTE)],
    };
    let (mut buf, start) = ipv6(target, client, IpProtocol::Icmpv6, repr.buffer_len());
    let mut icmp = Icmpv6Packet::new_unchecked(&mut buf[start..]);
    repr.emit(
        &target,
        &client,
        &mut icmp,
        &ChecksumCapabilities::default(),
    );
    Some(buf)
}

const ECHO_REQUEST_V6: u8 = 128;

fn reset_v6(client: Ipv6Addr, target: Ipv6Addr, segment: &[u8]) -> Option<Vec<u8>> {
    let tcp = TcpPacket::new_checked(segment).ok()?;
    if tcp.rst() {
        return None;
    }
    let repr = TcpRepr {
        src_port: tcp.dst_port(),
        dst_port: tcp.src_port(),
        control: TcpControl::Rst,
        seq_number: if tcp.ack() {
            tcp.ack_number()
        } else {
            smoltcp::wire::TcpSeqNumber(0)
        },
        ack_number: Some(tcp.seq_number() + tcp.segment_len()),
        window_len: 0,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: &[],
    };
    let (mut buf, start) = ipv6(target, client, IpProtocol::Tcp, repr.buffer_len());
    let mut out = TcpPacket::new_unchecked(&mut buf[start..]);
    repr.emit(
        &mut out,
        &IpAddress::from(target),
        &IpAddress::from(client),
        &ChecksumCapabilities::default(),
    );
    Some(buf)
}

/// A packet with its IPv4 header filled in and room for `len` bytes, and where those start.
fn ipv4(from: Ipv4Addr, to: Ipv4Addr, protocol: IpProtocol, len: usize) -> (Vec<u8>, usize) {
    let repr = Ipv4Repr {
        src_addr: from,
        dst_addr: to,
        next_header: protocol,
        payload_len: len,
        hop_limit: HOP_LIMIT,
    };
    let start = repr.buffer_len();
    let mut buf = vec![0; start + len];
    let mut ip = Ipv4Packet::new_unchecked(&mut buf);
    repr.emit(&mut ip, &ChecksumCapabilities::default());
    (buf, start)
}

/// As [`ipv4`], for IPv6.
fn ipv6(from: Ipv6Addr, to: Ipv6Addr, protocol: IpProtocol, len: usize) -> (Vec<u8>, usize) {
    let repr = Ipv6Repr {
        src_addr: from,
        dst_addr: to,
        next_header: protocol,
        payload_len: len,
        hop_limit: HOP_LIMIT,
    };
    let start = repr.buffer_len();
    let mut buf = vec![0; start + len];
    let mut ip = Ipv6Packet::new_unchecked(&mut buf);
    repr.emit(&mut ip);
    (buf, start)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const CLIENT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 19, 0, 1)), 50_000);
    const CLIENT_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1);
    const TARGET_V6: Ipv6Addr = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7);

    /// A TCP SYN over IPv6 from the TUN's client to `port`.
    pub fn syn_v6(port: u16) -> Vec<u8> {
        let repr = TcpRepr {
            src_port: 50_000,
            dst_port: port,
            control: TcpControl::Syn,
            seq_number: smoltcp::wire::TcpSeqNumber(41),
            ack_number: None,
            window_len: 1024,
            window_scale: None,
            max_seg_size: None,
            sack_permitted: false,
            sack_ranges: [None; 3],
            timestamp: None,
            payload: &[],
        };
        let (mut buf, start) = ipv6(CLIENT_V6, TARGET_V6, IpProtocol::Tcp, repr.buffer_len());
        let mut tcp = TcpPacket::new_unchecked(&mut buf[start..]);
        repr.emit(
            &mut tcp,
            &IpAddress::from(CLIENT_V6),
            &IpAddress::from(TARGET_V6),
            &ChecksumCapabilities::default(),
        );
        buf
    }

    /// A UDP datagram over IPv6 from the TUN's client to `port`.
    pub fn datagram_v6(port: u16, payload: &[u8]) -> Vec<u8> {
        build(
            SocketAddr::new(CLIENT_V6.into(), 50_000),
            SocketAddr::new(TARGET_V6.into(), port),
            payload,
        )
        .unwrap()
    }

    #[test]
    fn test_build_then_parse_round_trips_with_valid_checksums() {
        let source = SocketAddr::from(([198, 19, 0, 2], 53));

        let packet = build(source, CLIENT, b"answer").unwrap();
        let ip = Ipv4Packet::new_checked(&packet).unwrap();
        let udp = UdpPacket::new_checked(ip.payload()).unwrap();

        assert!(ip.verify_checksum());
        assert!(udp.verify_checksum(&source.ip().into(), &CLIENT.ip().into()));
        assert_eq!(
            parse(&packet),
            Some(Datagram {
                source,
                destination: CLIENT,
                payload: b"answer"
            })
        );
        let v6 = datagram_v6(53, b"query");
        assert_eq!(parse(&v6).unwrap().payload, b"query");
        assert_eq!(build(source, (TARGET_V6, 53).into(), b"x"), None);
    }

    #[test]
    fn test_parse_refuses_fragments_and_other_protocols() {
        let source = SocketAddr::from(([10, 0, 0, 1], 1));
        let destination = SocketAddr::from(([10, 0, 0, 2], 2));
        let mut fragment = build(source, destination, b"x").unwrap();
        fragment[6] |= 0x20;
        let mut tcp = build(source, destination, b"x").unwrap();
        tcp[9] = 6;

        assert_eq!(parse(&fragment), None);
        assert!(is_udp_v4(&fragment));
        assert_eq!(parse(&tcp), None);
        assert!(!is_udp_v4(&tcp));
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0x60, 0, 0]), None);
    }

    #[test]
    fn test_port_unreachable_quotes_the_refused_datagram() {
        let target = SocketAddr::from(([203, 0, 113, 7], 443));

        let packet = port_unreachable(CLIENT, target, b"payload").unwrap();

        let ip = Ipv4Packet::new_checked(packet.as_slice()).unwrap();
        assert!(ip.verify_checksum());
        assert_eq!(IpAddr::from(ip.src_addr()), target.ip());
        assert_eq!(IpAddr::from(ip.dst_addr()), CLIENT.ip());
        let icmp = Icmpv4Packet::new_checked(ip.payload()).unwrap();
        assert!(icmp.verify_checksum());
        assert_eq!((u8::from(icmp.msg_type()), icmp.msg_code()), (3, 3));
        let quoted = &ip.payload()[8 + 20..];
        assert_eq!(quoted[..2], 50_000u16.to_be_bytes());
        assert_eq!(quoted[2..4], 443u16.to_be_bytes());
    }

    #[test]
    fn test_reject_v6_resets_tcp_and_never_answers_a_reset() {
        let reset = reject_v6(&syn_v6(443)).unwrap();

        let ip = Ipv6Packet::new_checked(reset.as_slice()).unwrap();
        assert_eq!((ip.src_addr(), ip.dst_addr()), (TARGET_V6, CLIENT_V6));
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(tcp.rst() && tcp.ack());
        assert_eq!(tcp.ack_number(), smoltcp::wire::TcpSeqNumber(42));
        assert!(tcp.verify_checksum(&TARGET_V6.into(), &CLIENT_V6.into()));
        assert_eq!(reject_v6(&reset), None);
    }

    #[test]
    fn test_reject_v6_answers_udp_with_port_unreachable() {
        let packet = reject_v6(&datagram_v6(443, &[7; 3000])).unwrap();

        assert!(packet.len() <= 1280);
        let ip = Ipv6Packet::new_checked(packet.as_slice()).unwrap();
        let icmp = Icmpv6Packet::new_checked(ip.payload()).unwrap();
        assert!(icmp.verify_checksum(&TARGET_V6, &CLIENT_V6));
        assert_eq!((u8::from(icmp.msg_type()), icmp.msg_code()), (1, 4));
        assert_eq!(reject_v6(&packet), None, "an error is not answered");
    }

    #[test]
    fn test_reject_v6_ignores_multicast() {
        let multicast = build(
            SocketAddr::new(CLIENT_V6.into(), 5353),
            SocketAddr::new(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb).into(), 5353),
            b"mdns",
        )
        .unwrap();

        assert_eq!(reject_v6(&multicast), None);
    }

    #[test]
    fn test_is_tcp_v6_to_names_the_port() {
        assert!(is_tcp_v6_to(&syn_v6(53), 53));
        assert!(!is_tcp_v6_to(&syn_v6(443), 53));
        assert!(!is_tcp_v6_to(&datagram_v6(53, b"x"), 53));
    }
}
