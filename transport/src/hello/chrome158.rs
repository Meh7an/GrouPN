//! Chrome 158's ClientHello, as captured from Chrome 158.0.8127.37 on macOS (royalmac,
//! 2026-11-30 for a page, 2026-12-01 for a WebSocket), with caller-supplied random and key
//! shares and a zeroed session id that REALITY seals or rustls fills afterwards.

use super::session_id::SESSION_ID_LEN;

pub const X25519: u16 = 0x001d;
pub const X25519_MLKEM768: u16 = 0x11ec;
pub const X25519_LEN: usize = 32;
pub const X25519_MLKEM768_LEN: usize = 1216;

const CLIENT_HELLO: u8 = 1;
const LEGACY_VERSION: u16 = 0x0303;
const TLS13: u16 = 0x0304;

const CIPHER_SUITES: [u16; 15] = [
    0x1301, 0x1302, 0x1303, 0xc02b, 0xc02f, 0xc02c, 0xc030, 0xcca9, 0xcca8, 0xc013, 0xc014, 0x009c,
    0x009d, 0x002f, 0x0035,
];
const SUPPORTED_GROUPS: [u16; 4] = [X25519_MLKEM768, X25519, 0x0017, 0x0018];
const SIGNATURE_ALGORITHMS: [u16; 11] = [
    0x0904, 0x0905, 0x0906, 0x0403, 0x0804, 0x0401, 0x0503, 0x0805, 0x0501, 0x0806, 0x0601,
];
const ALPN_PAGE: [&[u8]; 2] = [b"h2", b"http/1.1"];
const ALPN_WEBSOCKET: [&[u8]; 1] = [b"http/1.1"];
const ALPS: [&[u8]; 1] = [b"h2"];
const CERT_COMPRESSION_BROTLI: u16 = 0x0002;

/// Chrome's trust anchor ids (draft-ietf-tls-trust-anchor-ids), grouped by shared prefix.
const TRUST_ANCHOR_FAMILIES: [(&[u8], &[u8]); 3] = [
    (
        &[0x82, 0xdf, 0x13, 0x02],
        &[0x01, 0x06, 0x0d, 0x0e, 0x0f, 0x12, 0x13, 0x14],
    ),
    (
        &[0x83, 0x9a, 0x64, 0x8c, 0x9b, 0x2d, 0x01],
        &[0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x12, 0x13],
    ),
    (
        &[0xd6, 0x79, 0x09],
        &[
            0x01, 0x04, 0x05, 0x06, 0x07, 0x08, 0x0a, 0x0b, 0x0c, 0x0d, 0x0f,
        ],
    ),
];

const ECH_OUTER: u8 = 0;
const ECH_KDF_HKDF_SHA256: u16 = 0x0001;
const ECH_AEAD_AES128_GCM: u16 = 0x0001;
const ECH_ENC_LEN: usize = 32;
const ECH_AEAD_OVERHEAD: usize = 16;

pub mod ext {
    pub const SERVER_NAME: u16 = 0x0000;
    pub const STATUS_REQUEST: u16 = 0x0005;
    pub const SUPPORTED_GROUPS: u16 = 0x000a;
    pub const EC_POINT_FORMATS: u16 = 0x000b;
    pub const SIGNATURE_ALGORITHMS: u16 = 0x000d;
    pub const ALPN: u16 = 0x0010;
    pub const SIGNED_CERTIFICATE_TIMESTAMP: u16 = 0x0012;
    pub const EXTENDED_MASTER_SECRET: u16 = 0x0017;
    pub const COMPRESS_CERTIFICATE: u16 = 0x001b;
    pub const SESSION_TICKET: u16 = 0x0023;
    pub const SUPPORTED_VERSIONS: u16 = 0x002b;
    pub const PSK_KEY_EXCHANGE_MODES: u16 = 0x002d;
    pub const KEY_SHARE: u16 = 0x0033;
    pub const APPLICATION_SETTINGS: u16 = 0x44cd;
    pub const TRUST_ANCHORS: u16 = 0xca34;
    pub const ENCRYPTED_CLIENT_HELLO: u16 = 0xfe0d;
    pub const RENEGOTIATION_INFO: u16 = 0xff01;
}

/// Every non-GREASE extension Chrome 158 sends for a page, before its per-connection shuffle.
/// A WebSocket's own connection sends the same without ALPS.
pub const EXTENSIONS: [u16; 17] = [
    ext::SERVER_NAME,
    ext::EXTENDED_MASTER_SECRET,
    ext::RENEGOTIATION_INFO,
    ext::SUPPORTED_GROUPS,
    ext::EC_POINT_FORMATS,
    ext::ALPN,
    ext::STATUS_REQUEST,
    ext::SIGNATURE_ALGORITHMS,
    ext::SIGNED_CERTIFICATE_TIMESTAMP,
    ext::KEY_SHARE,
    ext::PSK_KEY_EXCHANGE_MODES,
    ext::SUPPORTED_VERSIONS,
    ext::COMPRESS_CERTIFICATE,
    ext::SESSION_TICKET,
    ext::APPLICATION_SETTINGS,
    ext::TRUST_ANCHORS,
    ext::ENCRYPTED_CLIENT_HELLO,
];

/// The two key shares Chrome sends after its GREASE share. Chrome uses separate X25519 keys
/// for the hybrid and the standalone share.
#[derive(Debug, Clone, Copy)]
pub struct KeyShares<'a> {
    pub x25519_mlkem768: &'a [u8; X25519_MLKEM768_LEN],
    pub x25519: &'a [u8; X25519_LEN],
}

/// Which of Chrome's connections the hello copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A page load: ALPN h2 and http/1.1, with ALPS for h2.
    Page,
    /// A `wss://` WebSocket on a fresh connection: ALPN http/1.1 only, no ALPS.
    WebSocket,
}

impl Shape {
    fn alpn(self) -> &'static [&'static [u8]] {
        match self {
            Self::Page => &ALPN_PAGE,
            Self::WebSocket => &ALPN_WEBSOCKET,
        }
    }

    fn sends(self, kind: u16) -> bool {
        self == Self::Page || kind != ext::APPLICATION_SETTINGS
    }
}

/// What the caller decides; everything else is Chrome's or drawn from `fill`.
#[derive(Debug, Clone, Copy)]
pub struct Params<'a> {
    pub shape: Shape,
    pub random: &'a [u8; 32],
    pub server_name: &'a str,
    pub key_shares: KeyShares<'a>,
}

/// GREASE values (RFC 8701), one per place Chrome puts one. The key share reuses the group's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Grease {
    cipher: u16,
    group: u16,
    first_extension: u16,
    last_extension: u16,
    version: u16,
    signature: u16,
}

fn grease_value(seed: u8) -> u16 {
    let byte = (seed & 0xf0) | 0x0a;
    u16::from_be_bytes([byte, byte])
}

impl Grease {
    fn draw(fill: &mut dyn FnMut(&mut [u8])) -> Self {
        let mut seeds = [0; 6];
        fill(&mut seeds);
        let first_extension = grease_value(seeds[2]);
        let mut last_extension = grease_value(seeds[3]);
        // BoringSSL never sends the same extension type twice.
        if last_extension == first_extension {
            last_extension ^= 0x1010;
        }
        Self {
            cipher: grease_value(seeds[0]),
            group: grease_value(seeds[1]),
            first_extension,
            last_extension,
            version: grease_value(seeds[4]),
            signature: grease_value(seeds[5]),
        }
    }
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn with_len(out: &mut Vec<u8>, width: usize, body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.resize(start + width, 0);
    body(out);
    let len = out.len() - start - width;
    let bytes = (len as u32).to_be_bytes();
    out[start..start + width].copy_from_slice(&bytes[4 - width..]);
}

fn with_len8(out: &mut Vec<u8>, body: impl FnOnce(&mut Vec<u8>)) {
    with_len(out, 1, body);
}

fn with_len16(out: &mut Vec<u8>, body: impl FnOnce(&mut Vec<u8>)) {
    with_len(out, 2, body);
}

fn put_u16_list(out: &mut Vec<u8>, values: impl IntoIterator<Item = u16>) {
    for value in values {
        put_u16(out, value);
    }
}

fn put_protocol_list(out: &mut Vec<u8>, names: &[&[u8]]) {
    with_len16(out, |out| {
        for name in names {
            with_len8(out, |out| out.extend_from_slice(name));
        }
    });
}

fn random_below(fill: &mut dyn FnMut(&mut [u8]), bound: usize) -> usize {
    let mut bytes = [0; 4];
    fill(&mut bytes);
    u32::from_be_bytes(bytes) as usize % bound
}

/// Chrome's order for one connection: BoringSSL shuffles every non-GREASE extension.
fn shuffled_extensions(shape: Shape, fill: &mut dyn FnMut(&mut [u8])) -> Vec<u16> {
    let mut order: Vec<u16> = EXTENSIONS
        .into_iter()
        .filter(|kind| shape.sends(*kind))
        .collect();
    for i in (1..order.len()).rev() {
        order.swap(i, random_below(fill, i + 1));
    }
    order
}

/// BoringSSL's GREASE ECH: an outer ECH with a random config id, a random encapsulated key and
/// a random payload sized like a real one (32 * 4..=7 bytes plus the AEAD tag).
fn put_ech_grease(out: &mut Vec<u8>, fill: &mut dyn FnMut(&mut [u8])) {
    out.push(ECH_OUTER);
    put_u16(out, ECH_KDF_HKDF_SHA256);
    put_u16(out, ECH_AEAD_AES128_GCM);
    let mut config_id = [0; 1];
    fill(&mut config_id);
    out.extend_from_slice(&config_id);
    with_len16(out, |out| {
        let mut enc = [0; ECH_ENC_LEN];
        fill(&mut enc);
        // A real X25519 public key is below 2^255, so its top bit (little endian) is clear.
        enc[ECH_ENC_LEN - 1] &= 0x7f;
        out.extend_from_slice(&enc);
    });
    let payload_len = 32 * (4 + random_below(fill, 4)) + ECH_AEAD_OVERHEAD;
    with_len16(out, |out| {
        let start = out.len();
        out.resize(start + payload_len, 0);
        fill(&mut out[start..]);
    });
}

fn put_extension_body(
    out: &mut Vec<u8>,
    kind: u16,
    params: &Params<'_>,
    grease: &Grease,
    fill: &mut dyn FnMut(&mut [u8]),
) {
    match kind {
        ext::SERVER_NAME => with_len16(out, |out| {
            out.push(0);
            with_len16(out, |out| {
                out.extend_from_slice(params.server_name.as_bytes())
            });
        }),
        ext::STATUS_REQUEST => out.extend_from_slice(&[1, 0, 0, 0, 0]),
        ext::SUPPORTED_GROUPS => with_len16(out, |out| {
            put_u16_list(out, [grease.group].into_iter().chain(SUPPORTED_GROUPS));
        }),
        ext::EC_POINT_FORMATS => out.extend_from_slice(&[1, 0]),
        ext::SIGNATURE_ALGORITHMS => with_len16(out, |out| {
            put_u16_list(
                out,
                [grease.signature].into_iter().chain(SIGNATURE_ALGORITHMS),
            );
        }),
        ext::ALPN => put_protocol_list(out, params.shape.alpn()),
        ext::KEY_SHARE => with_len16(out, |out| {
            put_u16(out, grease.group);
            with_len16(out, |out| out.push(0));
            put_u16(out, X25519_MLKEM768);
            with_len16(out, |out| {
                out.extend_from_slice(params.key_shares.x25519_mlkem768);
            });
            put_u16(out, X25519);
            with_len16(out, |out| out.extend_from_slice(params.key_shares.x25519));
        }),
        ext::PSK_KEY_EXCHANGE_MODES => out.extend_from_slice(&[1, 1]),
        ext::SUPPORTED_VERSIONS => with_len8(out, |out| {
            put_u16_list(out, [grease.version, TLS13, LEGACY_VERSION]);
        }),
        ext::COMPRESS_CERTIFICATE => with_len8(out, |out| put_u16(out, CERT_COMPRESSION_BROTLI)),
        ext::APPLICATION_SETTINGS => put_protocol_list(out, &ALPS),
        ext::TRUST_ANCHORS => with_len16(out, |out| {
            for (prefix, suffixes) in TRUST_ANCHOR_FAMILIES {
                for suffix in suffixes {
                    with_len8(out, |out| {
                        out.extend_from_slice(prefix);
                        out.push(*suffix);
                    });
                }
            }
        }),
        ext::ENCRYPTED_CLIENT_HELLO => put_ech_grease(out, fill),
        ext::RENEGOTIATION_INFO => out.push(0),
        _ => {}
    }
}

fn put_extension(
    out: &mut Vec<u8>,
    kind: u16,
    params: &Params<'_>,
    grease: &Grease,
    fill: &mut dyn FnMut(&mut [u8]),
) {
    put_u16(out, kind);
    with_len16(out, |out| {
        put_extension_body(out, kind, params, grease, fill)
    });
}

/// Encode a Chrome 158 ClientHello handshake message (4-byte header, no record header). The
/// session id is 32 zero bytes for [`super::session_id::seal`] or rustls to fill. `fill`
/// supplies the per-connection randomness: GREASE values, the extension order and the GREASE
/// ECH.
pub fn client_hello(params: &Params<'_>, fill: &mut dyn FnMut(&mut [u8])) -> Vec<u8> {
    let grease = Grease::draw(fill);
    let order = shuffled_extensions(params.shape, fill);
    let mut out = vec![CLIENT_HELLO];
    with_len(&mut out, 3, |out| {
        put_u16(out, LEGACY_VERSION);
        out.extend_from_slice(params.random);
        with_len8(out, |out| out.resize(out.len() + SESSION_ID_LEN, 0));
        with_len16(out, |out| {
            put_u16_list(out, [grease.cipher].into_iter().chain(CIPHER_SUITES));
        });
        out.extend_from_slice(&[1, 0]);
        with_len16(out, |out| {
            put_u16(out, grease.first_extension);
            put_u16(out, 0);
            for kind in order {
                put_extension(out, kind, params, &grease, fill);
            }
            put_u16(out, grease.last_extension);
            with_len16(out, |out| out.push(0));
        });
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME_RECORD: &[u8] = include_bytes!("../../fixtures/chrome158.bin");
    const CHROME_WSS_RECORD: &[u8] = include_bytes!("../../fixtures/chrome158-wss.bin");
    const RECORD_HEADER_LEN: usize = 5;
    const SESSION_ID_OFFSET: usize = 39;

    struct Parsed {
        session_id: Vec<u8>,
        ciphers: Vec<u16>,
        extensions: Vec<(u16, Vec<u8>)>,
    }

    impl Parsed {
        fn extension(&self, kind: u16) -> &[u8] {
            &self.extensions.iter().find(|(k, _)| *k == kind).unwrap().1
        }

        fn kinds_without_grease(&self) -> Vec<u16> {
            let mut kinds: Vec<u16> = self
                .extensions
                .iter()
                .map(|(kind, _)| *kind)
                .filter(|kind| !is_grease(*kind))
                .collect();
            kinds.sort_unstable();
            kinds
        }
    }

    fn is_grease(value: u16) -> bool {
        value & 0x0f0f == 0x0a0a && value >> 8 == value & 0xff
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([bytes[at], bytes[at + 1]])
    }

    fn parse(hello: &[u8]) -> Parsed {
        let body = &hello[4..];
        let mut at = 2 + 32;
        let session_len = usize::from(body[at]);
        let session_id = body[at + 1..at + 1 + session_len].to_vec();
        at += 1 + session_len;
        let ciphers_len = usize::from(u16_at(body, at));
        let ciphers = (0..ciphers_len / 2)
            .map(|i| u16_at(body, at + 2 + 2 * i))
            .collect();
        at += 2 + ciphers_len;
        at += 1 + usize::from(body[at]);
        let end = at + 2 + usize::from(u16_at(body, at));
        at += 2;
        let mut extensions = Vec::new();
        while at < end {
            let kind = u16_at(body, at);
            let len = usize::from(u16_at(body, at + 2));
            extensions.push((kind, body[at + 4..at + 4 + len].to_vec()));
            at += 4 + len;
        }
        Parsed {
            session_id,
            ciphers,
            extensions,
        }
    }

    /// Replace every GREASE value in a list of u16s that starts at `from`.
    fn without_grease(data: &[u8], from: usize) -> Vec<u8> {
        let mut data = data.to_vec();
        for at in (from..data.len()).step_by(2) {
            if is_grease(u16_at(&data, at)) {
                data[at..at + 2].copy_from_slice(&[0x0a, 0x0a]);
            }
        }
        data
    }

    fn chrome() -> Parsed {
        parse(&CHROME_RECORD[RECORD_HEADER_LEN..])
    }

    fn chrome_wss() -> Parsed {
        parse(&CHROME_WSS_RECORD[RECORD_HEADER_LEN..])
    }

    fn seeded(seed: u64) -> impl FnMut(&mut [u8]) {
        let mut state = seed | 1;
        move |out: &mut [u8]| {
            for byte in out {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                *byte = state as u8;
            }
        }
    }

    const MLKEM: [u8; X25519_MLKEM768_LEN] = [0x5c; X25519_MLKEM768_LEN];
    const CLASSIC: [u8; X25519_LEN] = [0x3d; X25519_LEN];

    fn shaped(shape: Shape, seed: u64) -> Vec<u8> {
        let params = Params {
            shape,
            random: &[0x42; 32],
            server_name: "www.microsoft.com",
            key_shares: KeyShares {
                x25519_mlkem768: &MLKEM,
                x25519: &CLASSIC,
            },
        };
        client_hello(&params, &mut seeded(seed))
    }

    fn ours(seed: u64) -> Vec<u8> {
        shaped(Shape::Page, seed)
    }

    fn ours_wss(seed: u64) -> Vec<u8> {
        shaped(Shape::WebSocket, seed)
    }

    const FIXED_EXTENSIONS: [u16; 10] = [
        ext::STATUS_REQUEST,
        ext::EC_POINT_FORMATS,
        ext::ALPN,
        ext::SIGNED_CERTIFICATE_TIMESTAMP,
        ext::EXTENDED_MASTER_SECRET,
        ext::COMPRESS_CERTIFICATE,
        ext::SESSION_TICKET,
        ext::PSK_KEY_EXCHANGE_MODES,
        ext::TRUST_ANCHORS,
        ext::RENEGOTIATION_INFO,
    ];

    const GREASED_LISTS: [(u16, usize); 3] = [
        (ext::SUPPORTED_GROUPS, 2),
        (ext::SIGNATURE_ALGORITHMS, 2),
        (ext::SUPPORTED_VERSIONS, 1),
    ];

    fn assert_extension_bytes_match(ours: &Parsed, chrome: &Parsed) {
        for kind in FIXED_EXTENSIONS {
            assert_eq!(ours.extension(kind), chrome.extension(kind), "{kind:04x}");
        }
        for (kind, from) in GREASED_LISTS {
            assert_eq!(
                without_grease(ours.extension(kind), from),
                without_grease(chrome.extension(kind), from),
                "{kind:04x}"
            );
        }
    }

    #[test]
    fn test_client_hello_ciphers_match_chrome_in_order() {
        let (ours, chrome) = (parse(&ours(1)), chrome());
        assert!(is_grease(ours.ciphers[0]));
        assert_eq!(ours.ciphers[1..], chrome.ciphers[1..]);
    }

    #[test]
    fn test_client_hello_extension_set_matches_chrome() {
        let (ours, chrome) = (parse(&ours(2)), chrome());
        assert_eq!(ours.kinds_without_grease(), chrome.kinds_without_grease());
        assert_eq!(ours.extensions.len(), chrome.extensions.len());
        let first = &ours.extensions[0];
        let last = &ours.extensions[ours.extensions.len() - 1];
        assert!(is_grease(first.0) && first.1.is_empty());
        assert!(is_grease(last.0) && last.1 == [0]);
    }

    #[test]
    fn test_client_hello_fixed_extensions_match_chrome_bytes() {
        let (ours, chrome) = (parse(&ours(3)), chrome());
        assert_extension_bytes_match(&ours, &chrome);
        let alps = ext::APPLICATION_SETTINGS;
        assert_eq!(ours.extension(alps), chrome.extension(alps));
    }

    #[test]
    fn test_websocket_hello_extension_set_matches_chrome() {
        let (ours, chrome) = (parse(&ours_wss(9)), chrome_wss());
        assert_eq!(ours.kinds_without_grease(), chrome.kinds_without_grease());
        assert_eq!(ours.extensions.len(), chrome.extensions.len());
        assert!(
            !ours
                .kinds_without_grease()
                .contains(&ext::APPLICATION_SETTINGS)
        );
    }

    #[test]
    fn test_websocket_hello_extensions_match_chrome_bytes() {
        let (ours, chrome) = (parse(&ours_wss(10)), chrome_wss());
        assert_extension_bytes_match(&ours, &chrome);
        assert_eq!(ours.extension(ext::ALPN), b"\x00\x09\x08http/1.1");
        assert_eq!(ours.ciphers[1..], chrome.ciphers[1..]);
    }

    #[test]
    fn test_websocket_hello_key_shares_have_chrome_layout() {
        let (ours, chrome) = (parse(&ours_wss(11)), chrome_wss());
        let (share, theirs) = (
            ours.extension(ext::KEY_SHARE),
            chrome.extension(ext::KEY_SHARE),
        );
        assert_eq!(share.len(), theirs.len());
        assert_eq!(share[4..11], theirs[4..11]);
        let classic = 11 + X25519_MLKEM768_LEN;
        assert_eq!(share[classic..classic + 4], theirs[classic..classic + 4]);
    }

    #[test]
    fn test_client_hello_key_shares_have_chrome_layout_and_our_keys() {
        let (ours, chrome) = (parse(&ours(4)), chrome());
        let (share, theirs) = (
            ours.extension(ext::KEY_SHARE),
            chrome.extension(ext::KEY_SHARE),
        );
        assert_eq!(share.len(), theirs.len());
        assert!(is_grease(u16_at(share, 2)));
        assert_eq!(share[4..7], theirs[4..7]);
        assert_eq!(share[7..11], theirs[7..11]);
        assert_eq!(share[11..11 + X25519_MLKEM768_LEN], MLKEM);
        let classic = 11 + X25519_MLKEM768_LEN;
        assert_eq!(share[classic..classic + 4], theirs[classic..classic + 4]);
        assert_eq!(share[classic + 4..], CLASSIC);
        assert_eq!(
            u16_at(share, 2),
            u16_at(ours.extension(ext::SUPPORTED_GROUPS), 2)
        );
    }

    #[test]
    fn test_client_hello_ech_grease_is_shaped_like_boringssl() {
        let chrome = chrome();
        for seed in 1..40 {
            let ours = parse(&ours(seed));
            let ech = ours.extension(ext::ENCRYPTED_CLIENT_HELLO);
            assert_eq!(ech[..5], chrome.extension(ext::ENCRYPTED_CLIENT_HELLO)[..5]);
            assert_eq!(u16_at(ech, 6), 32);
            assert_eq!(ech[6 + 2 + 31] & 0x80, 0);
            let payload = usize::from(u16_at(ech, 40));
            assert!([144, 176, 208, 240].contains(&payload), "{payload}");
            assert_eq!(ech.len(), 42 + payload);
        }
    }

    #[test]
    fn test_client_hello_session_id_is_zero_at_seal_offset() {
        let hello = ours(5);
        assert_eq!(parse(&hello).session_id, [0; SESSION_ID_LEN]);
        assert_eq!(hello[SESSION_ID_OFFSET - 1], 32);
        assert!(
            hello[SESSION_ID_OFFSET..SESSION_ID_OFFSET + 32]
                .iter()
                .all(|b| *b == 0)
        );
        assert_eq!(
            usize::from(hello[1]) << 16 | usize::from(u16_at(&hello, 2)),
            hello.len() - 4
        );
    }

    #[test]
    fn test_client_hello_server_name_is_ours() {
        let ours = parse(&ours(6));
        let sni = ours.extension(ext::SERVER_NAME);
        assert_eq!(&sni[5..], b"www.microsoft.com");
    }

    #[test]
    fn test_client_hello_order_changes_per_connection() {
        let order = |seed| -> Vec<u16> {
            parse(&ours(seed))
                .extensions
                .iter()
                .map(|(kind, _)| *kind)
                .filter(|kind| !is_grease(*kind))
                .collect()
        };
        assert_ne!(order(7), order(8));
        assert_eq!(order(7), order(7));
    }

    #[test]
    fn test_grease_extensions_never_repeat() {
        let mut same = |out: &mut [u8]| out.fill(0x30);
        let grease = Grease::draw(&mut same);
        assert_eq!(grease.first_extension, 0x3a3a);
        assert_eq!(grease.last_extension, 0x2a2a);
    }
}
