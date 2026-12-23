//! The address swap that lets several hubs share the one VpnService interface (v0.3 M2.4). The
//! kernel gives every packet into the interface its first address as the source, whichever hub's
//! overlay it is for, and each hub's WireGuard accepts only the address that hub gave this phone.
//! So a packet leaves with its hub's own address, and the reply gets back the address the socket
//! has, from the flow remembered when the packet left. Ports are never changed.

use std::{
    collections::HashMap,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

const ICMP: u8 = 1;
const TCP: u8 = 6;
const UDP: u8 = 17;

/// Where the source and destination are in an IPv4 header.
const SOURCE: usize = 12;
const DESTINATION: usize = 16;
const MIN_HEADER: usize = 20;
/// The ICMP header, after which an error quotes the packet it is about.
const ICMP_HEADER: usize = 8;
/// The bytes of a quoted transport header the swap can change: up to TCP's checksum.
const QUOTED_TRANSPORT: usize = 18;

const ECHO_REPLY: u8 = 0;
const ECHO_REQUEST: u8 = 8;
/// Destination unreachable, time exceeded and parameter problem, which quote a packet.
const ICMP_ERRORS: [u8; 3] = [3, 11, 12];

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;

const MAX_FLOWS: usize = 4096;
const MAX_FRAGMENTED: usize = 256;

/// RFC 5382's least for an established connection, which keepalives of 2 h stay within.
const TCP_IDLE: Duration = Duration::from_secs(2 * 60 * 60 + 4 * 60);
/// A connection that closed, or that nothing has answered yet.
const TCP_SHORT: Duration = Duration::from_secs(2 * 60);
const UDP_IDLE: Duration = Duration::from_secs(5 * 60);
const PING_IDLE: Duration = Duration::from_secs(60);
/// How long the later fragments of a packet may follow its first.
const FRAGMENT_WAIT: Duration = Duration::from_secs(30);

/// What becomes of a packet.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Drop,
}

/// A flow as both its directions name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Flow {
    /// This phone's address on the flow's hub, which stands for the hub: the overlays of the
    /// connected ones never overlap.
    hub: Ipv4Addr,
    protocol: u8,
    /// This phone's port, or the id of its ping.
    port: u16,
    remote: Ipv4Addr,
    /// Zero for a ping.
    remote_port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ping,
    Udp,
    /// A connection this phone asked for that nothing has answered yet.
    Opening,
    Open {
        sent_fin: bool,
        got_fin: bool,
    },
    Closed,
}

impl Phase {
    const OPEN: Self = Self::Open {
        sent_fin: false,
        got_fin: false,
    };

    /// The phase after a packet this phone sent; `None` starts a flow, which for a connection
    /// may be one from before the swap began.
    fn sent(before: Option<Self>, segment: Segment) -> Self {
        let Segment::Tcp(flags) = segment else {
            return segment.start();
        };
        if flags & (SYN | ACK | RST) == SYN {
            return Self::Opening;
        }
        match before.unwrap_or(Self::OPEN) {
            _ if flags & RST != 0 => Self::Closed,
            Self::Open { got_fin, sent_fin } => Self::open(sent_fin || flags & FIN != 0, got_fin),
            before => before,
        }
    }

    fn received(self, segment: Segment) -> Self {
        let Segment::Tcp(flags) = segment else {
            return self;
        };
        let got = flags & FIN != 0;
        match self {
            _ if flags & RST != 0 => Self::Closed,
            Self::Opening => Self::open(false, got),
            Self::Open { sent_fin, got_fin } => Self::open(sent_fin, got_fin || got),
            before => before,
        }
    }

    fn open(sent_fin: bool, got_fin: bool) -> Self {
        if sent_fin && got_fin {
            Self::Closed
        } else {
            Self::Open { sent_fin, got_fin }
        }
    }

    fn lifetime(self) -> Duration {
        match self {
            Self::Ping => PING_IDLE,
            Self::Udp => UDP_IDLE,
            Self::Opening | Self::Closed => TCP_SHORT,
            Self::Open { .. } => TCP_IDLE,
        }
    }
}

/// What a packet of a flow says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Ping,
    Udp,
    /// The TCP flags.
    Tcp(u8),
}

impl Segment {
    fn start(self) -> Phase {
        match self {
            Self::Ping => Phase::Ping,
            Self::Udp => Phase::Udp,
            Self::Tcp(_) => Phase::OPEN,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    /// The address the flow's socket has.
    source: Ipv4Addr,
    phase: Phase,
    last: Instant,
}

impl Entry {
    fn is_live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) < self.phase.lifetime()
    }
}

/// A fragmented packet on its way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Fragmented {
    hub: Ipv4Addr,
    remote: Ipv4Addr,
    protocol: u8,
    id: u16,
}

/// The flows of every hub, and the packets arriving in fragments.
#[derive(Debug, Default)]
pub struct Flows {
    flows: HashMap<Flow, Entry>,
    /// Where each fragmented packet's first fragment went, and when it came.
    fragmented: HashMap<Fragmented, (Ipv4Addr, Instant)>,
}

impl Flows {
    /// Gives a packet for a hub's overlay this phone's address there, `hub`, as its source, and
    /// remembers the flow. A packet whose flow another socket holds is dropped: the two would
    /// look the same to the hub.
    pub fn outgoing(&mut self, packet: &mut [u8], hub: Ipv4Addr, now: Instant) -> Verdict {
        let Some(header) = Header::read(packet) else {
            return Verdict::Pass;
        };
        if let Some((port, remote_port, segment)) = header.sent(packet) {
            let flow = Flow {
                hub,
                protocol: header.protocol,
                port,
                remote: header.destination,
                remote_port,
            };
            if !self.follow(flow, header.source, segment, now) {
                return Verdict::Drop;
            }
        }
        if header.source != hub {
            swap_quoted(packet, &header, DESTINATION, header.source, hub);
            swap(packet, &header, SOURCE, hub);
        }
        Verdict::Pass
    }

    /// Gives a packet from a hub the address its flow's socket has as its destination. One that
    /// is no remembered flow's, such as a connection from a peer, stays as it is.
    pub fn incoming(&mut self, packet: &mut [u8], hub: Ipv4Addr, now: Instant) -> Verdict {
        let Some(header) = Header::read(packet).filter(|header| header.destination == hub) else {
            return Verdict::Pass;
        };
        let id = Fragmented {
            hub,
            remote: header.source,
            protocol: header.protocol,
            id: header.id,
        };
        let target = if header.is_first() {
            let target = self.socket_of(packet, &header, now).unwrap_or(hub);
            if header.more_fragments {
                self.expect_fragments(id, target, now);
            }
            target
        } else {
            match self.fragmented.get(&id) {
                Some((target, since)) if is_awaited(*since, now) => *target,
                _ => return Verdict::Drop,
            }
        };
        if target != hub {
            swap_quoted(packet, &header, SOURCE, hub, target);
            swap(packet, &header, DESTINATION, target);
        }
        Verdict::Pass
    }

    /// Forgets every flow, once the interface they belong to is gone.
    pub fn clear(&mut self) {
        self.flows.clear();
        self.fragmented.clear();
    }

    /// Notes a packet `source` sent in `flow`; false when another address holds the flow.
    fn follow(&mut self, flow: Flow, source: Ipv4Addr, segment: Segment, now: Instant) -> bool {
        let held = self.flows.get(&flow).filter(|entry| entry.is_live(now));
        if held.is_some_and(|entry| entry.source != source) {
            return false;
        }
        let phase = Phase::sent(held.map(|entry| entry.phase), segment);
        if !self.flows.contains_key(&flow) && self.flows.len() >= MAX_FLOWS {
            self.make_room(now);
        }
        self.flows.insert(
            flow,
            Entry {
                source,
                phase,
                last: now,
            },
        );
        true
    }

    /// Drops what has expired or, when nothing has, the flow unused the longest: a short-lived
    /// one before any open connection.
    fn make_room(&mut self, now: Instant) {
        self.flows.retain(|_, entry| entry.is_live(now));
        if self.flows.len() < MAX_FLOWS {
            return;
        }
        let oldest = self
            .flows
            .iter()
            .min_by_key(|(_, entry)| (matches!(entry.phase, Phase::Open { .. }), entry.last))
            .map(|(flow, _)| *flow);
        if let Some(oldest) = oldest {
            self.flows.remove(&oldest);
        }
    }

    /// The address of the socket a packet from a hub is for, or that the packet an error quotes
    /// came from; `None` when no flow says.
    fn socket_of(&mut self, packet: &[u8], header: &Header, now: Instant) -> Option<Ipv4Addr> {
        if let Some((port, remote_port, segment)) = header.received(packet) {
            let flow = Flow {
                hub: header.destination,
                protocol: header.protocol,
                port,
                remote: header.source,
                remote_port,
            };
            let entry = self
                .flows
                .get_mut(&flow)
                .filter(|entry| entry.is_live(now))?;
            entry.phase = entry.phase.received(segment);
            entry.last = now;
            return Some(entry.source);
        }
        let quoted = &packet[header.quoted(packet)?..];
        let inner = Header::read(quoted).filter(|inner| inner.source == header.destination)?;
        let (port, remote_port, _) = inner.sent(quoted)?;
        let flow = Flow {
            hub: header.destination,
            protocol: inner.protocol,
            port,
            remote: inner.destination,
            remote_port,
        };
        self.flows
            .get(&flow)
            .filter(|entry| entry.is_live(now))
            .map(|entry| entry.source)
    }

    fn expect_fragments(&mut self, id: Fragmented, target: Ipv4Addr, now: Instant) {
        if self.fragmented.len() >= MAX_FRAGMENTED {
            self.fragmented
                .retain(|_, (_, since)| is_awaited(*since, now));
        }
        if self.fragmented.len() >= MAX_FRAGMENTED {
            let oldest = self
                .fragmented
                .iter()
                .min_by_key(|(_, (_, since))| *since)
                .map(|(id, _)| *id);
            if let Some(oldest) = oldest {
                self.fragmented.remove(&oldest);
            }
        }
        self.fragmented.insert(id, (target, now));
    }
}

fn is_awaited(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) < FRAGMENT_WAIT
}

/// What the swap reads of an IPv4 header.
#[derive(Debug, Clone, Copy)]
struct Header {
    /// The header's length in bytes, its options included.
    len: usize,
    protocol: u8,
    id: u16,
    offset: u16,
    more_fragments: bool,
    source: Ipv4Addr,
    destination: Ipv4Addr,
}

impl Header {
    /// `None` for anything but a whole IPv4 header.
    fn read(packet: &[u8]) -> Option<Self> {
        if packet.len() < MIN_HEADER || packet[0] >> 4 != 4 {
            return None;
        }
        let len = usize::from(packet[0] & 0x0f) * 4;
        if len < MIN_HEADER || packet.len() < len {
            return None;
        }
        let fragment = word(packet, 6)?;
        Some(Self {
            len,
            protocol: packet[9],
            id: word(packet, 4)?,
            offset: fragment & 0x1fff,
            more_fragments: fragment & 0x2000 != 0,
            source: address(packet, SOURCE)?,
            destination: address(packet, DESTINATION)?,
        })
    }

    /// Whether the packet holds the transport's header: it is whole, or a first fragment.
    fn is_first(&self) -> bool {
        self.offset == 0
    }

    /// The sender's port, the receiver's and what the packet says of the flow, for one this
    /// phone sends; `None` for what no flow is kept for.
    fn sent(&self, packet: &[u8]) -> Option<(u16, u16, Segment)> {
        self.ports(packet, ECHO_REQUEST)
    }

    /// As [`sent`](Self::sent), for a packet from a hub: this phone's port first.
    fn received(&self, packet: &[u8]) -> Option<(u16, u16, Segment)> {
        self.ports(packet, ECHO_REPLY)
            .map(|(from, to, segment)| match segment {
                Segment::Ping => (from, to, segment),
                _ => (to, from, segment),
            })
    }

    fn ports(&self, packet: &[u8], echo: u8) -> Option<(u16, u16, Segment)> {
        if !self.is_first() {
            return None;
        }
        let transport = &packet[self.len..];
        match self.protocol {
            // A quoted segment may end before its flags, which say nothing of the flow then.
            TCP => Some((
                word(transport, 0)?,
                word(transport, 2)?,
                Segment::Tcp(transport.get(13).copied().unwrap_or(ACK)),
            )),
            UDP => Some((word(transport, 0)?, word(transport, 2)?, Segment::Udp)),
            ICMP if transport.first() == Some(&echo) => {
                Some((word(transport, 4)?, 0, Segment::Ping))
            }
            _ => None,
        }
    }

    /// Where the packet an ICMP error is about begins; `None` for any other packet.
    fn quoted(&self, packet: &[u8]) -> Option<usize> {
        let kind = packet.get(self.len)?;
        let at = self.len + ICMP_HEADER;
        (self.protocol == ICMP
            && self.is_first()
            && ICMP_ERRORS.contains(kind)
            && packet.len() >= at)
            .then_some(at)
    }
}

/// Replaces the address at `at`, with the checksums that cover it: the header's own, and TCP's
/// or UDP's, whose pseudo-header holds it.
fn swap(packet: &mut [u8], header: &Header, at: usize, to: Ipv4Addr) {
    let Some(from) = address(packet, at) else {
        return;
    };
    let (from, to) = (from.octets(), to.octets());
    packet[at..at + 4].copy_from_slice(&to);
    adjust(packet, 10, &from, &to);
    if !header.is_first() {
        return;
    }
    match header.protocol {
        TCP => adjust(packet, header.len + 16, &from, &to),
        UDP => adjust_udp(packet, header.len + 6, &from, &to),
        _ => {}
    }
}

/// Replaces the address at `at` of the packet an ICMP error quotes when it is `from`, with the
/// quoted checksums and the error's own.
fn swap_quoted(packet: &mut [u8], header: &Header, at: usize, from: Ipv4Addr, to: Ipv4Addr) {
    let Some(start) = header.quoted(packet) else {
        return;
    };
    let quoted = &mut packet[start..];
    let Some(inner) = Header::read(quoted) else {
        return;
    };
    if address(quoted, at) != Some(from) {
        return;
    }
    // Only whole words change, so an odd last byte is left out of the sum on both sides.
    let changed = quoted.len().min(inner.len + QUOTED_TRANSPORT) & !1;
    let before = quoted[..changed].to_vec();
    swap(quoted, &inner, at, to);
    let after = quoted[..changed].to_vec();
    adjust(packet, header.len + 2, &before, &after);
}

/// RFC 1624's update of the checksum at `at` for `old` replaced by `new`, both whole words. A
/// checksum the packet ends before is left out.
fn adjust(packet: &mut [u8], at: usize, old: &[u8], new: &[u8]) {
    let Some(checksum) = word(packet, at) else {
        return;
    };
    let mut sum = u32::from(!checksum);
    for (old, new) in old.as_chunks().0.iter().zip(new.as_chunks().0) {
        sum += u32::from(!u16::from_be_bytes(*old));
        sum += u32::from(u16::from_be_bytes(*new));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    let checksum = !(sum as u16);
    packet[at..at + 2].copy_from_slice(&checksum.to_be_bytes());
}

/// As [`adjust`], for UDP: a checksum of zero means there is none, so none is made, and one that
/// comes out as zero is sent as its other form.
fn adjust_udp(packet: &mut [u8], at: usize, old: &[u8], new: &[u8]) {
    if word(packet, at).is_none_or(|checksum| checksum == 0) {
        return;
    }
    adjust(packet, at, old, new);
    if word(packet, at) == Some(0) {
        packet[at..at + 2].copy_from_slice(&[0xff, 0xff]);
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn address(packet: &[u8], at: usize) -> Option<Ipv4Addr> {
    let bytes = packet.get(at..at + 4)?;
    Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The interface's first address, which the kernel gives every packet.
    const ANCHOR: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    /// This phone on two hubs.
    const ON_A: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 16);
    const ON_B: Ipv4Addr = Ipv4Addr::new(10, 67, 0, 16);
    const PEER_B: Ipv4Addr = Ipv4Addr::new(10, 67, 0, 5);
    const PHONE_PORT: u16 = 40000;
    const PEER_PORT: u16 = 8080;

    fn sum(bytes: &[u8]) -> u32 {
        bytes
            .chunks(2)
            .map(|pair| u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)])))
            .sum()
    }

    fn fold(mut sum: u32) -> u16 {
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }

    fn put(bytes: &mut [u8], at: usize, value: u16) {
        bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn checksum_at(protocol: u8) -> usize {
        MIN_HEADER
            + match protocol {
                TCP => 16,
                UDP => 6,
                _ => 2,
            }
    }

    fn transport_sum(packet: &[u8]) -> u32 {
        let pseudo = if packet[9] == ICMP {
            0
        } else {
            let length = u32::try_from(packet.len() - MIN_HEADER).unwrap();
            sum(&packet[SOURCE..MIN_HEADER]) + u32::from(packet[9]) + length
        };
        pseudo + sum(&packet[MIN_HEADER..])
    }

    /// An IPv4 packet around `transport`, its checksums computed whole.
    fn ip(protocol: u8, source: Ipv4Addr, destination: Ipv4Addr, transport: &[u8]) -> Vec<u8> {
        let mut packet = vec![0u8; MIN_HEADER];
        packet[0] = 0x45;
        packet[8] = 64;
        packet[9] = protocol;
        packet[SOURCE..SOURCE + 4].copy_from_slice(&source.octets());
        packet[DESTINATION..DESTINATION + 4].copy_from_slice(&destination.octets());
        packet.extend_from_slice(transport);
        let total = u16::try_from(packet.len()).unwrap();
        put(&mut packet, 2, total);
        put(&mut packet, 4, 77);
        let header = fold(sum(&packet[..MIN_HEADER]));
        put(&mut packet, 10, header);
        let at = checksum_at(protocol);
        put(&mut packet, at, 0);
        let transport = match fold(transport_sum(&packet)) {
            0 if protocol == UDP => 0xffff,
            transport => transport,
        };
        put(&mut packet, at, transport);
        packet
    }

    fn udp(from: (Ipv4Addr, u16), to: (Ipv4Addr, u16)) -> Vec<u8> {
        let mut transport = vec![0u8; 8];
        transport.extend_from_slice(b"hello");
        put(&mut transport, 0, from.1);
        put(&mut transport, 2, to.1);
        put(&mut transport, 4, 13);
        ip(UDP, from.0, to.0, &transport)
    }

    fn tcp(from: (Ipv4Addr, u16), to: (Ipv4Addr, u16), flags: u8) -> Vec<u8> {
        let mut transport = vec![0u8; 20];
        transport.extend_from_slice(b"hello");
        put(&mut transport, 0, from.1);
        put(&mut transport, 2, to.1);
        transport[12] = 0x50;
        transport[13] = flags;
        ip(TCP, from.0, to.0, &transport)
    }

    fn echo(kind: u8, source: Ipv4Addr, destination: Ipv4Addr, id: u16) -> Vec<u8> {
        let mut transport = vec![kind, 0, 0, 0, 0, 0, 0, 1];
        put(&mut transport, 4, id);
        transport.extend_from_slice(b"ping");
        ip(ICMP, source, destination, &transport)
    }

    /// An ICMP error about the first `quoted` bytes of `about`.
    fn error(source: Ipv4Addr, destination: Ipv4Addr, about: &[u8], quoted: usize) -> Vec<u8> {
        let mut transport = vec![3, 4, 0, 0, 0, 0, 5, 0xdc];
        transport.extend_from_slice(&about[..quoted.min(about.len())]);
        ip(ICMP, source, destination, &transport)
    }

    #[track_caller]
    fn assert_sums(packet: &[u8]) {
        assert_eq!(fold(sum(&packet[..MIN_HEADER])), 0, "the IPv4 header");
        assert_eq!(fold(transport_sum(packet)), 0, "the transport");
    }

    #[track_caller]
    fn pass_out(flows: &mut Flows, mut packet: Vec<u8>, hub: Ipv4Addr, now: Instant) -> Vec<u8> {
        assert_eq!(flows.outgoing(&mut packet, hub, now), Verdict::Pass);
        packet
    }

    #[track_caller]
    fn pass_in(flows: &mut Flows, mut packet: Vec<u8>, hub: Ipv4Addr, now: Instant) -> Vec<u8> {
        assert_eq!(flows.incoming(&mut packet, hub, now), Verdict::Pass);
        packet
    }

    fn source(packet: &[u8]) -> Ipv4Addr {
        address(packet, SOURCE).unwrap()
    }

    fn destination(packet: &[u8]) -> Ipv4Addr {
        address(packet, DESTINATION).unwrap()
    }

    #[test]
    fn test_a_swapped_flow_keeps_its_checksums_both_ways() {
        let now = Instant::now();
        let phone = (ANCHOR, PHONE_PORT);
        let peer = (PEER_B, PEER_PORT);
        let own = (ON_B, PHONE_PORT);
        let cases = [
            (udp(phone, peer), udp(peer, own)),
            (tcp(phone, peer, SYN), tcp(peer, own, SYN | ACK)),
            (
                echo(ECHO_REQUEST, ANCHOR, PEER_B, 9),
                echo(ECHO_REPLY, PEER_B, ON_B, 9),
            ),
        ];
        for (request, reply) in cases {
            let mut flows = Flows::default();

            let request = pass_out(&mut flows, request, ON_B, now);
            assert_eq!(source(&request), ON_B);
            assert_sums(&request);

            let reply = pass_in(&mut flows, reply, ON_B, now);
            assert_eq!(destination(&reply), ANCHOR);
            assert_sums(&reply);
        }
    }

    #[test]
    fn test_a_udp_checksum_of_zero_is_not_made_and_never_comes_out() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let mut without = udp((ANCHOR, PHONE_PORT), (PEER_B, PEER_PORT));
        put(&mut without, checksum_at(UDP), 0);

        let without = pass_out(&mut flows, without, ON_B, now);

        assert_eq!(word(&without, checksum_at(UDP)), Some(0));
        for port in 1..=u16::MAX {
            let packet = pass_out(
                &mut Flows::default(),
                udp((ANCHOR, port), (PEER_B, PEER_PORT)),
                ON_B,
                now,
            );
            assert_ne!(word(&packet, checksum_at(UDP)), Some(0), "port {port}");
        }
    }

    #[test]
    fn test_two_hubs_with_the_same_port_and_destination_are_told_apart() {
        let now = Instant::now();
        let mut flows = Flows::default();
        // A subnet both hubs could reach, from one socket each.
        let shared = Ipv4Addr::new(192, 168, 7, 9);
        let peer = (shared, PEER_PORT);

        let first = pass_out(&mut flows, udp((ANCHOR, PHONE_PORT), peer), ON_A, now);
        let second = pass_out(&mut flows, udp((ON_A, PHONE_PORT), peer), ON_B, now);

        assert_eq!((source(&first), source(&second)), (ON_A, ON_B));
        let from_a = pass_in(&mut flows, udp(peer, (ON_A, PHONE_PORT)), ON_A, now);
        let from_b = pass_in(&mut flows, udp(peer, (ON_B, PHONE_PORT)), ON_B, now);
        assert_eq!((destination(&from_a), destination(&from_b)), (ANCHOR, ON_A));
    }

    #[test]
    fn test_what_is_no_swapped_flow_stays_as_it_is() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let own = (ON_B, PHONE_PORT);
        let peer = (PEER_B, PEER_PORT);

        for packet in [
            tcp(peer, own, SYN),
            echo(ECHO_REQUEST, PEER_B, ON_B, 9),
            ip(47, PEER_B, ON_B, &[0; 12]),
        ] {
            assert_eq!(pass_in(&mut flows, packet.clone(), ON_B, now), packet);
        }
        let answer = tcp(own, peer, SYN | ACK);
        assert_eq!(pass_out(&mut flows, answer.clone(), ON_B, now), answer);
        let more = tcp(peer, own, ACK);
        assert_eq!(pass_in(&mut flows, more.clone(), ON_B, now), more);
    }

    #[test]
    fn test_a_ping_from_a_peer_is_not_taken_for_an_answer() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let _ = pass_out(&mut flows, echo(ECHO_REQUEST, ANCHOR, PEER_B, 9), ON_B, now);

        let asked = pass_in(&mut flows, echo(ECHO_REQUEST, PEER_B, ON_B, 9), ON_B, now);

        assert_eq!(destination(&asked), ON_B);
    }

    #[test]
    fn test_the_first_owner_of_a_flow_keeps_it_until_it_expires() {
        let start = Instant::now();
        let mut flows = Flows::default();
        let peer = (PEER_B, PEER_PORT);
        let swapped = udp((ANCHOR, PHONE_PORT), peer);
        let bound = udp((ON_B, PHONE_PORT), peer);
        let _ = pass_out(&mut flows, swapped, ON_B, start);

        let early = flows.outgoing(&mut bound.clone(), ON_B, start + Duration::from_secs(60));
        let late = flows.outgoing(&mut bound.clone(), ON_B, start + UDP_IDLE);

        assert_eq!((early, late), (Verdict::Drop, Verdict::Pass));
        let reply = udp(peer, (ON_B, PHONE_PORT));
        let reply = pass_in(&mut flows, reply, ON_B, start + UDP_IDLE);
        assert_eq!(destination(&reply), ON_B);
    }

    /// Whether a reply `after` the last packet still finds its flow.
    fn is_kept(sent: &[u8], reply: &[u8], after: Duration) -> bool {
        let start = Instant::now();
        let mut flows = Flows::default();
        let _ = pass_out(&mut flows, sent.to_vec(), ON_B, start);
        let reply = pass_in(&mut flows, reply.to_vec(), ON_B, start + after);
        destination(&reply) == ANCHOR
    }

    #[test]
    fn test_each_kind_of_flow_expires_in_its_time() {
        let phone = (ANCHOR, PHONE_PORT);
        let peer = (PEER_B, PEER_PORT);
        let own = (ON_B, PHONE_PORT);
        let second = Duration::from_secs(1);
        let cases = [
            (udp(phone, peer), udp(peer, own), UDP_IDLE),
            (tcp(phone, peer, ACK), tcp(peer, own, ACK), TCP_IDLE),
            (tcp(phone, peer, SYN), tcp(peer, own, SYN | ACK), TCP_SHORT),
            (tcp(phone, peer, RST), tcp(peer, own, ACK), TCP_SHORT),
            (
                echo(ECHO_REQUEST, ANCHOR, PEER_B, 9),
                echo(ECHO_REPLY, PEER_B, ON_B, 9),
                PING_IDLE,
            ),
        ];
        for (sent, reply, lifetime) in cases {
            assert!(is_kept(&sent, &reply, lifetime - second), "{lifetime:?}");
            assert!(!is_kept(&sent, &reply, lifetime), "{lifetime:?}");
        }
    }

    #[test]
    fn test_a_connection_is_closed_once_both_sides_ended_it() {
        let start = Instant::now();
        let mut flows = Flows::default();
        let phone = (ANCHOR, PHONE_PORT);
        let peer = (PEER_B, PEER_PORT);
        let own = (ON_B, PHONE_PORT);
        let phase = |flows: &Flows| flows.flows.values().next().unwrap().phase;

        let _ = pass_out(&mut flows, tcp(phone, peer, SYN), ON_B, start);
        assert_eq!(phase(&flows), Phase::Opening);
        let _ = pass_in(&mut flows, tcp(peer, own, SYN | ACK), ON_B, start);
        assert_eq!(phase(&flows), Phase::OPEN);
        let _ = pass_out(&mut flows, tcp(phone, peer, FIN | ACK), ON_B, start);
        assert_eq!(phase(&flows).lifetime(), TCP_IDLE, "half closed is open");
        let _ = pass_in(&mut flows, tcp(peer, own, FIN | ACK), ON_B, start);
        assert_eq!(phase(&flows), Phase::Closed);
        let _ = pass_out(&mut flows, tcp(phone, peer, SYN), ON_B, start);
        assert_eq!(phase(&flows), Phase::Opening, "the port was used again");
    }

    #[test]
    fn test_a_full_table_gives_up_the_oldest_short_lived_flow_first() {
        let start = Instant::now();
        let mut flows = Flows::default();
        let peer = (PEER_B, PEER_PORT);
        let connection = tcp((ANCHOR, 1), peer, ACK);
        let _ = pass_out(&mut flows, connection, ON_B, start);
        for index in 1..MAX_FLOWS {
            let port = u16::try_from(index).unwrap();
            let at = start + Duration::from_millis(u64::from(port));
            let _ = pass_out(&mut flows, udp((ANCHOR, port), peer), ON_B, at);
        }

        let now = start + Duration::from_secs(10);
        let _ = pass_out(&mut flows, udp((ANCHOR, 50000), peer), ON_B, now);

        assert_eq!(flows.flows.len(), MAX_FLOWS);
        let kept = |protocol, port| {
            flows
                .flows
                .keys()
                .any(|flow| flow.protocol == protocol && flow.port == port)
        };
        assert!(kept(TCP, 1), "the open connection");
        assert!(!kept(UDP, 1), "the oldest UDP flow");
        assert!(kept(UDP, 2) && kept(UDP, 50000));
    }

    /// Splits a UDP packet into two fragments, the second without the ports.
    fn fragments(packet: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let cut = MIN_HEADER + 8;
        let piece = |payload: &[u8], fragment: u16| {
            let mut bytes = packet[..MIN_HEADER].to_vec();
            bytes.extend_from_slice(payload);
            let total = u16::try_from(bytes.len()).unwrap();
            put(&mut bytes, 2, total);
            put(&mut bytes, 6, fragment);
            put(&mut bytes, 10, 0);
            let header = fold(sum(&bytes[..MIN_HEADER]));
            put(&mut bytes, 10, header);
            bytes
        };
        (
            piece(&packet[MIN_HEADER..cut], 0x2000),
            piece(&packet[cut..], 1),
        )
    }

    #[test]
    fn test_later_fragments_follow_the_first_and_one_ahead_of_it_is_dropped() {
        let start = Instant::now();
        let mut flows = Flows::default();
        let peer = (PEER_B, PEER_PORT);
        let _ = pass_out(&mut flows, udp((ANCHOR, PHONE_PORT), peer), ON_B, start);
        let whole = udp(peer, (ON_B, PHONE_PORT));
        let (first, second) = fragments(&whole);

        let ahead = flows.incoming(&mut second.clone(), ON_B, start);
        let first = pass_in(&mut flows, first, ON_B, start);
        let after = pass_in(&mut flows, second.clone(), ON_B, start);
        let late = flows.incoming(&mut second.clone(), ON_B, start + FRAGMENT_WAIT);

        assert_eq!((ahead, late), (Verdict::Drop, Verdict::Drop));
        assert_eq!((destination(&first), destination(&after)), (ANCHOR, ANCHOR));
        assert_eq!(fold(sum(&after[..MIN_HEADER])), 0);
        let mut joined = first[..MIN_HEADER + 8].to_vec();
        joined.extend_from_slice(&after[MIN_HEADER..]);
        assert_eq!(fold(transport_sum(&joined)), 0, "the packet put together");
    }

    #[test]
    fn test_fragments_from_the_phone_all_get_the_hubs_address() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let (first, second) = fragments(&udp((ANCHOR, PHONE_PORT), (PEER_B, PEER_PORT)));

        let first = pass_out(&mut flows, first, ON_B, now);
        let second = pass_out(&mut flows, second, ON_B, now);

        assert_eq!((source(&first), source(&second)), (ON_B, ON_B));
        assert_eq!(fold(sum(&second[..MIN_HEADER])), 0);
        assert_eq!(second[MIN_HEADER..], *b"hello");
    }

    #[test]
    fn test_an_error_about_a_swapped_packet_names_the_socket_that_sent_it() {
        let now = Instant::now();
        let gateway = Ipv4Addr::new(10, 67, 0, 1);
        let phone = (ANCHOR, PHONE_PORT);
        let peer = (PEER_B, PEER_PORT);
        for about in [
            udp(phone, peer),
            tcp(phone, peer, ACK),
            echo(ECHO_REQUEST, ANCHOR, PEER_B, 9),
        ] {
            // The least a router quotes, an odd length, and all of it.
            for quoted in [MIN_HEADER + 8, MIN_HEADER + 13, usize::MAX] {
                let mut flows = Flows::default();
                let sent = pass_out(&mut flows, about.clone(), ON_B, now);
                let too_big = error(gateway, ON_B, &sent, quoted);

                let too_big = pass_in(&mut flows, too_big, ON_B, now);

                assert_eq!(destination(&too_big), ANCHOR);
                assert_sums(&too_big);
                let inner = &too_big[MIN_HEADER + ICMP_HEADER..];
                assert_eq!(inner, &about[..inner.len()], "quoted as it was sent");
            }
        }
    }

    #[test]
    fn test_an_error_the_phone_sends_quotes_the_packet_the_peer_sent() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let peer = (PEER_B, PEER_PORT);
        let _ = pass_out(&mut flows, udp((ANCHOR, PHONE_PORT), peer), ON_B, now);
        let sent = udp(peer, (ON_B, PHONE_PORT));
        let got = pass_in(&mut flows, sent.clone(), ON_B, now);

        let refused = pass_out(
            &mut flows,
            error(ANCHOR, PEER_B, &got, usize::MAX),
            ON_B,
            now,
        );

        assert_eq!(source(&refused), ON_B);
        assert_sums(&refused);
        assert_eq!(&refused[MIN_HEADER + ICMP_HEADER..], sent.as_slice());
    }

    #[test]
    fn test_short_and_odd_packets_are_left_alone() {
        let now = Instant::now();
        let mut flows = Flows::default();
        let mut cut_options = udp((ANCHOR, PHONE_PORT), (PEER_B, PEER_PORT));
        cut_options[0] = 0x4f;
        for packet in [vec![], vec![0x45; 8], vec![0x60; 40], cut_options] {
            assert_eq!(pass_out(&mut flows, packet.clone(), ON_B, now), packet);
            assert_eq!(pass_in(&mut flows, packet.clone(), ON_B, now), packet);
        }
        let no_ports = ip(ICMP, ANCHOR, PEER_B, &[ECHO_REQUEST, 0, 0, 0]);
        let no_ports = pass_out(&mut flows, no_ports, ON_B, now);
        assert_eq!(source(&no_ports), ON_B);
        assert!(flows.flows.is_empty());
    }
}
