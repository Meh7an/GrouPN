//! The SNI of a QUIC v1 or v2 connection, from the client's Initial packets (RFC 9001, 5;
//! RFC 9369). A ClientHello with a post-quantum key share fills more than one Initial, and
//! Chrome scatters its CRYPTO frames out of order, so frames are gathered across datagrams.

use aes::{
    Aes128,
    cipher::{BlockCipherEncrypt, KeyInit},
};
use aes_gcm::{Aes128Gcm, aead::AeadInOut};
use hkdf::Hkdf;
use sha2::Sha256;

use super::{Reader, Sniff, tls::hello_sni};

const V1: u32 = 0x0000_0001;
const V2: u32 = 0x6b33_43cf;
const V1_SALT: [u8; 20] = [
    0x38, 0x76, 0x2c, 0xf7, 0xf5, 0x59, 0x34, 0xb3, 0x4d, 0x17, 0x9a, 0xe6, 0xa4, 0xc8, 0x0c, 0xad,
    0xcc, 0xbb, 0x7f, 0x0a,
];
const V2_SALT: [u8; 20] = [
    0x0d, 0xed, 0xe3, 0xde, 0xf7, 0x00, 0xa6, 0xdb, 0x81, 0x93, 0x81, 0xbe, 0x6e, 0x26, 0x9d, 0xcb,
    0xf9, 0xbd, 0x2e, 0xd9,
];
const TAG_LEN: usize = 16;
const SAMPLE_LEN: usize = 16;

/// Datagrams looked at before a flow counts as not sniffable.
const DATAGRAM_LIMIT: usize = 6;
/// CRYPTO bytes kept while the ClientHello is gathered.
const CRYPTO_LIMIT: usize = 64 * 1024;

const FRAME_PADDING: u64 = 0x00;
const FRAME_PING: u64 = 0x01;
const FRAME_ACK: u64 = 0x02;
const FRAME_ACK_ECN: u64 = 0x03;
const FRAME_CRYPTO: u64 = 0x06;

/// Gathers one flow's client Initials until the ClientHello is complete.
#[derive(Debug, Default)]
pub struct QuicSniffer {
    datagrams: usize,
    fragments: Vec<(u64, Vec<u8>)>,
    stored: usize,
}

impl QuicSniffer {
    /// Takes the flow's next client datagram.
    pub fn push(&mut self, datagram: &[u8]) -> Sniff {
        self.datagrams += 1;
        match open_initial(datagram) {
            Some(payload) => self.gather(&payload),
            None if self.fragments.is_empty() => return Sniff::None,
            None => {}
        }
        match hello_sni(&self.contiguous()) {
            Sniff::More if self.datagrams >= DATAGRAM_LIMIT => Sniff::None,
            result => result,
        }
    }

    fn gather(&mut self, payload: &[u8]) {
        let mut frames = Reader::new(payload);
        while let Some(kind) = frames.varint() {
            match kind {
                FRAME_PADDING | FRAME_PING => {}
                FRAME_ACK | FRAME_ACK_ECN => {
                    if skip_ack(&mut frames, kind == FRAME_ACK_ECN).is_none() {
                        return;
                    }
                }
                FRAME_CRYPTO => {
                    let Some((offset, data)) = crypto(&mut frames) else {
                        return;
                    };
                    if self.stored + data.len() > CRYPTO_LIMIT {
                        return;
                    }
                    self.stored += data.len();
                    self.fragments.push((offset, data.to_vec()));
                }
                // An Initial carries nothing else a client sends first.
                _ => return,
            }
        }
    }

    /// The CRYPTO stream from offset 0 up to its first gap.
    fn contiguous(&self) -> Vec<u8> {
        let mut fragments: Vec<&(u64, Vec<u8>)> = self.fragments.iter().collect();
        fragments.sort_by_key(|fragment| fragment.0);
        let mut stream = Vec::new();
        for (offset, data) in fragments {
            let Ok(start) = usize::try_from(*offset) else {
                break;
            };
            if start > stream.len() {
                break;
            }
            let skip = stream.len() - start;
            if skip < data.len() {
                stream.extend_from_slice(&data[skip..]);
            }
        }
        stream
    }
}

fn skip_ack(frames: &mut Reader<'_>, ecn: bool) -> Option<()> {
    frames.varint()?;
    frames.varint()?;
    let ranges = frames.varint()?;
    frames.varint()?;
    for _ in 0..ranges {
        frames.varint()?;
        frames.varint()?;
    }
    if ecn {
        for _ in 0..3 {
            frames.varint()?;
        }
    }
    Some(())
}

fn crypto<'a>(frames: &mut Reader<'a>) -> Option<(u64, &'a [u8])> {
    let offset = frames.varint()?;
    let len = usize::try_from(frames.varint()?).ok()?;
    Some((offset, frames.take(len)?))
}

/// A client Initial's keys, for one destination connection id.
#[derive(Debug, PartialEq, Eq)]
struct Keys {
    key: [u8; 16],
    iv: [u8; 12],
    hp: [u8; 16],
}

impl Keys {
    fn client(version: u32, dcid: &[u8]) -> Option<Self> {
        let (salt, labels): (&[u8], [&[u8]; 3]) = match version {
            V1 => (&V1_SALT, [b"quic key", b"quic iv", b"quic hp"]),
            V2 => (&V2_SALT, [b"quicv2 key", b"quicv2 iv", b"quicv2 hp"]),
            _ => return None,
        };
        let (initial, _) = Hkdf::<Sha256>::extract(Some(salt), dcid);
        let initial = Hkdf::<Sha256>::from_prk(&initial).ok()?;
        let mut secret = [0; 32];
        expand_label(&initial, b"client in", &mut secret)?;
        let client = Hkdf::<Sha256>::from_prk(&secret).ok()?;
        let mut keys = Self {
            key: [0; 16],
            iv: [0; 12],
            hp: [0; 16],
        };
        expand_label(&client, labels[0], &mut keys.key)?;
        expand_label(&client, labels[1], &mut keys.iv)?;
        expand_label(&client, labels[2], &mut keys.hp)?;
        Some(keys)
    }

    fn mask(&self, sample: &[u8]) -> Option<[u8; SAMPLE_LEN]> {
        let cipher = Aes128::new_from_slice(&self.hp).ok()?;
        let mut block = aes::Block::try_from(sample).ok()?;
        cipher.encrypt_block(&mut block);
        Some(block.into())
    }
}

/// TLS 1.3's HKDF-Expand-Label with an empty context.
fn expand_label(hkdf: &Hkdf<Sha256>, label: &[u8], out: &mut [u8]) -> Option<()> {
    let len = u16::try_from(out.len()).ok()?;
    let full_len = u8::try_from(6 + label.len()).ok()?;
    let info = [&len.to_be_bytes()[..], &[full_len], b"tls13 ", label, &[0]];
    hkdf.expand_multi_info(&info, out).ok()
}

/// The decrypted payload of the client Initial that starts `datagram`.
fn open_initial(datagram: &[u8]) -> Option<Vec<u8>> {
    let mut reader = Reader::new(datagram);
    let first = reader.u8()?;
    if first & 0xc0 != 0xc0 {
        return None;
    }
    let version = u32::from_be_bytes(reader.take(4)?.try_into().ok()?);
    let initial_type = match version {
        V1 => 0,
        V2 => 1,
        _ => return None,
    };
    if (first >> 4) & 0x03 != initial_type {
        return None;
    }
    let dcid_len = reader.u8()?;
    if dcid_len > 20 {
        return None;
    }
    let dcid = reader.take(usize::from(dcid_len))?;
    let scid_len = reader.u8()?;
    reader.take(usize::from(scid_len))?;
    let token_len = usize::try_from(reader.varint()?).ok()?;
    reader.take(token_len)?;
    let length = usize::try_from(reader.varint()?).ok()?;
    let pn_offset = datagram.len() - reader.rest().len();
    let packet = datagram.get(..pn_offset.checked_add(length)?)?;
    let sample = packet.get(pn_offset + 4..pn_offset + 4 + SAMPLE_LEN)?;

    let keys = Keys::client(version, dcid)?;
    let mask = keys.mask(sample)?;
    let mut header = packet[..pn_offset].to_vec();
    header[0] ^= mask[0] & 0x0f;
    let pn_len = usize::from(header[0] & 0x03) + 1;
    let mut number = 0u64;
    for (index, &byte) in packet
        .get(pn_offset..pn_offset + pn_len)?
        .iter()
        .enumerate()
    {
        let byte = byte ^ mask[1 + index];
        header.push(byte);
        number = number << 8 | u64::from(byte);
    }
    let mut nonce = keys.iv;
    for (slot, byte) in nonce[4..].iter_mut().zip(number.to_be_bytes()) {
        *slot ^= byte;
    }

    let sealed = &packet[pn_offset + pn_len..];
    let (text, tag) = sealed.split_at(sealed.len().checked_sub(TAG_LEN)?);
    let mut text = text.to_vec();
    let cipher = Aes128Gcm::new_from_slice(&keys.key).ok()?;
    cipher
        .decrypt_inout_detached(
            (&nonce).into(),
            &header,
            text.as_mut_slice().into(),
            tag.try_into().ok()?,
        )
        .ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sniff::tls::tests::client_hello;

    /// RFC 9001, A and RFC 9369, A: the Destination Connection ID of the samples.
    const DCID: [u8; 8] = [0x83, 0x94, 0xc8, 0xf0, 0x3e, 0x51, 0x57, 0x08];

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn test_keys_v1_match_rfc9001() {
        let keys = Keys::client(V1, &DCID).unwrap();

        assert_eq!(keys.key.to_vec(), hex("1f369613dd76d5467730efcbe3b1a22d"));
        assert_eq!(keys.iv.to_vec(), hex("fa044b2f42a3fd3b46fb255c"));
        assert_eq!(keys.hp.to_vec(), hex("9f50449e04a0e810283a1e9933adedd2"));
    }

    #[test]
    fn test_keys_v2_match_rfc9369() {
        let keys = Keys::client(V2, &DCID).unwrap();

        assert_eq!(keys.key.to_vec(), hex("8b1a0bc121284290a29e0971b5cd045d"));
        assert_eq!(keys.iv.to_vec(), hex("91f73e2351d8fa91660e909f"));
        assert_eq!(keys.hp.to_vec(), hex("45b95e15235d6f45a6b19cbcb0294ba9"));
    }

    #[test]
    fn test_mask_v1_matches_rfc9001_sample() {
        let keys = Keys::client(V1, &DCID).unwrap();

        let mask = keys.mask(&hex("d1b1c98dd7689fb8ec11d242b123dc9b")).unwrap();

        assert_eq!(mask[..5].to_vec(), hex("437b9aec36"));
    }

    /// A client Initial as a client sends it: `frames` padded, sealed and header-protected.
    fn seal_initial(version: u32, number: u8, frames: &[u8]) -> Vec<u8> {
        let keys = Keys::client(version, &DCID).unwrap();
        let initial_type = if version == V2 { 0x10 } else { 0x00 };
        let mut payload = frames.to_vec();
        payload.resize(1162, 0);
        let length = 1 + payload.len() + TAG_LEN;
        let mut packet = vec![0xc0 | initial_type, 0, 0, 0, 0];
        packet[1..5].copy_from_slice(&version.to_be_bytes());
        packet.push(DCID.len() as u8);
        packet.extend_from_slice(&DCID);
        packet.extend_from_slice(&[0, 0]);
        packet.extend_from_slice(&(0x4000 | length as u16).to_be_bytes());
        let pn_offset = packet.len();
        packet.push(number);
        let mut nonce = keys.iv;
        nonce[11] ^= number;
        let cipher = Aes128Gcm::new_from_slice(&keys.key).unwrap();
        let tag = cipher
            .encrypt_inout_detached((&nonce).into(), &packet, payload.as_mut_slice().into())
            .unwrap();
        packet.extend_from_slice(&payload);
        packet.extend_from_slice(&tag);
        let mask = keys
            .mask(&packet[pn_offset + 4..pn_offset + 4 + SAMPLE_LEN])
            .unwrap();
        packet[0] ^= mask[0] & 0x0f;
        packet[pn_offset] ^= mask[1];
        packet
    }

    fn crypto_frame(offset: usize, data: &[u8]) -> Vec<u8> {
        let mut frame = vec![FRAME_CRYPTO as u8];
        frame.extend_from_slice(&(0x4000 | offset as u16).to_be_bytes());
        frame.extend_from_slice(&(0x4000 | data.len() as u16).to_be_bytes());
        frame.extend_from_slice(data);
        frame
    }

    #[test]
    fn test_sniffer_one_initial_finds_name() {
        for version in [V1, V2] {
            let hello = client_hello(Some("www.example.com"));
            let packet = seal_initial(version, 0, &crypto_frame(0, &hello));

            assert_eq!(
                QuicSniffer::default().push(&packet),
                Sniff::Found("www.example.com".to_owned())
            );
        }
    }

    #[test]
    fn test_sniffer_scattered_frames_over_two_initials_find_name() {
        let hello = client_hello(Some("ifconfig.me"));
        let cut = hello.len() / 2;
        let mut first = vec![FRAME_PING as u8];
        first.extend(crypto_frame(cut, &hello[cut..]));
        let second = crypto_frame(0, &hello[..cut]);
        let mut sniffer = QuicSniffer::default();

        assert_eq!(sniffer.push(&seal_initial(V1, 0, &first)), Sniff::More);
        assert_eq!(
            sniffer.push(&seal_initial(V1, 1, &second)),
            Sniff::Found("ifconfig.me".to_owned())
        );
    }

    #[test]
    fn test_sniffer_other_datagram_gives_none() {
        assert_eq!(QuicSniffer::default().push(&[0x40, 1, 2, 3]), Sniff::None);
        let mut tampered = seal_initial(V1, 0, &crypto_frame(0, &client_hello(Some("a.b"))));
        let last = tampered.len() - 1;
        tampered[last] ^= 1;

        assert_eq!(QuicSniffer::default().push(&tampered), Sniff::None);
    }
}
