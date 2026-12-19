//! Reading the IPv4 TCP packets the toy censor is handed by NFQUEUE.

use std::net::Ipv4Addr;

pub const FLAG_FIN: u8 = 0x01;
pub const FLAG_SYN: u8 = 0x02;
pub const FLAG_RST: u8 = 0x04;
pub const FLAG_ACK: u8 = 0x10;

const PROTOCOL_TCP: u8 = 6;
const OPTION_END: u8 = 0;
const OPTION_NOP: u8 = 1;
const OPTION_TIMESTAMP: u8 = 8;
const OPTION_MD5: u8 = 19;

/// One TCP segment in an IPv4 packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment<'a> {
    pub source: Ipv4Addr,
    pub destination: Ipv4Addr,
    pub ttl: u8,
    pub source_port: u16,
    pub destination_port: u16,
    pub seq: u32,
    pub ack: u32,
    pub flags: u8,
    pub options: &'a [u8],
    pub payload: &'a [u8],
    pub checksum_ok: bool,
}

impl Segment<'_> {
    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// How much sequence space the segment takes: its payload, plus one for SYN and for FIN.
    pub fn seq_len(&self) -> u32 {
        let mut len = u32::try_from(self.payload.len()).unwrap_or(u32::MAX);
        if self.has(FLAG_SYN) {
            len += 1;
        }
        if self.has(FLAG_FIN) {
            len += 1;
        }
        len
    }

    /// TSval of the timestamp option, if present.
    pub fn timestamp(&self) -> Option<u32> {
        option(self.options, OPTION_TIMESTAMP)
            .filter(|data| data.len() >= 4)
            .map(|data| u32::from_be_bytes([data[0], data[1], data[2], data[3]]))
    }

    pub fn has_md5(&self) -> bool {
        option(self.options, OPTION_MD5).is_some()
    }
}

/// Reads an IPv4 packet carrying TCP; anything else is `None`.
pub fn parse(packet: &[u8]) -> Option<Segment<'_>> {
    let version_ihl = *packet.first()?;
    if version_ihl >> 4 != 4 {
        return None;
    }
    let ip_len = usize::from(version_ihl & 0x0f) * 4;
    let total = usize::from(u16::from_be_bytes([*packet.get(2)?, *packet.get(3)?]));
    if packet.get(9) != Some(&PROTOCOL_TCP) || ip_len < 20 || total > packet.len() {
        return None;
    }
    let tcp = packet.get(ip_len..total)?;
    let tcp_len = usize::from(tcp.get(12)? >> 4) * 4;
    if tcp_len < 20 || tcp_len > tcp.len() {
        return None;
    }
    let source = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
    let destination = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
    Some(Segment {
        source,
        destination,
        ttl: packet[8],
        source_port: u16::from_be_bytes([tcp[0], tcp[1]]),
        destination_port: u16::from_be_bytes([tcp[2], tcp[3]]),
        seq: u32::from_be_bytes([tcp[4], tcp[5], tcp[6], tcp[7]]),
        ack: u32::from_be_bytes([tcp[8], tcp[9], tcp[10], tcp[11]]),
        flags: tcp[13],
        options: &tcp[20..tcp_len],
        payload: &tcp[tcp_len..],
        checksum_ok: tcp_checksum(source, destination, tcp) == 0,
    })
}

/// The one's-complement sum over the pseudo-header and the segment; zero when the checksum
/// field in `tcp` is right.
fn tcp_checksum(source: Ipv4Addr, destination: Ipv4Addr, tcp: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for word in [source.octets(), destination.octets()] {
        sum += u32::from(u16::from_be_bytes([word[0], word[1]]));
        sum += u32::from(u16::from_be_bytes([word[2], word[3]]));
    }
    sum += u32::from(PROTOCOL_TCP);
    sum += u32::try_from(tcp.len()).unwrap_or(u32::MAX);
    let (words, remainder) = tcp.as_chunks::<2>();
    for word in words {
        sum += u32::from(u16::from_be_bytes(*word));
    }
    if let [last] = remainder {
        sum += u32::from(u16::from_be_bytes([*last, 0]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn option(mut options: &[u8], wanted: u8) -> Option<&[u8]> {
    loop {
        match *options.first()? {
            OPTION_END => return None,
            OPTION_NOP => options = &options[1..],
            kind => {
                let len = usize::from(*options.get(1)?);
                if len < 2 || len > options.len() {
                    return None;
                }
                if kind == wanted {
                    return Some(&options[2..len]);
                }
                options = &options[len..];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-made SYN from 10.211.55.2:50000 to 10.99.3.2:443 with Linux's option order (MSS,
    /// SACK permitted, timestamps, window scale); the tests fill in the checksum.
    const SYN: [u8; 60] = [
        0x45, 0x00, 0x00, 0x3c, 0x1c, 0x46, 0x40, 0x00, 0x40, 0x06, 0x00, 0x00, 0x0a, 0xd3, 0x37,
        0x02, 0x0a, 0x63, 0x03, 0x02, 0xc3, 0x50, 0x01, 0xbb, 0x12, 0x34, 0x56, 0x78, 0x00, 0x00,
        0x00, 0x00, 0xa0, 0x02, 0xfa, 0xf0, 0x00, 0x00, 0x00, 0x00, 0x02, 0x04, 0x05, 0xb4, 0x04,
        0x02, 0x08, 0x0a, 0x00, 0x01, 0x02, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x03, 0x03, 0x07,
    ];

    fn with_checksum(mut packet: Vec<u8>) -> Vec<u8> {
        packet[36] = 0;
        packet[37] = 0;
        let source = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
        let destination = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
        let sum = tcp_checksum(source, destination, &packet[20..]);
        packet[36..38].copy_from_slice(&sum.to_be_bytes());
        packet
    }

    #[test]
    fn test_parse_syn_reads_fields_and_options() {
        let packet = with_checksum(SYN.to_vec());
        let segment = parse(&packet).expect("a TCP packet");
        assert_eq!(segment.source, Ipv4Addr::new(10, 211, 55, 2));
        assert_eq!(segment.destination_port, 443);
        assert_eq!(segment.seq, 0x1234_5678);
        assert_eq!(segment.ttl, 64);
        assert!(segment.has(FLAG_SYN) && !segment.has(FLAG_ACK));
        assert_eq!(segment.seq_len(), 1);
        assert_eq!(segment.timestamp(), Some(0x0001_0203));
        assert!(!segment.has_md5());
        assert!(segment.checksum_ok);
    }

    #[test]
    fn test_parse_changed_byte_fails_the_checksum() {
        let mut packet = with_checksum(SYN.to_vec());
        packet[25] ^= 0x01;
        assert!(!parse(&packet).expect("a TCP packet").checksum_ok);
    }

    #[test]
    fn test_parse_udp_is_none() {
        let mut packet = SYN.to_vec();
        packet[9] = 17;
        assert_eq!(parse(&packet), None);
    }
}
