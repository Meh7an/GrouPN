//! Text encodings of keys and IDs, matching what sing-box prints, and serde through text forms.

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use zeroize::{Zeroize, Zeroizing};

/// Characters in standard base64 of 32 bytes, with padding (WireGuard keys).
const STD_BASE64_32_LEN: usize = 44;
/// Characters in base64 of 32 bytes without padding (REALITY keys, SSH fingerprints).
const NO_PAD_BASE64_32_LEN: usize = 43;
/// Characters in a hyphenated UUID.
const UUID_LEN: usize = 36;
/// Where the hyphens sit in a hyphenated UUID (8-4-4-4-12).
const UUID_HYPHENS: [usize; 4] = [8, 13, 18, 23];
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Implements `Serialize` and `Deserialize` through a type's text form.
///
/// `$text` names a method whose result derefs to `str`; `FromStr` parses the text back. The
/// parsed text is wiped afterwards, because for secret types it holds the secret.
macro_rules! serde_via_text {
    ($type:ty, $text:ident) => {
        impl serde::Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.$text())
            }
        }

        impl<'de> serde::Deserialize<'de> for $type {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(deserializer)?;
                let text = zeroize::Zeroizing::new(text);
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

pub(crate) use serde_via_text;

/// Decodes standard base64 with padding, as WireGuard writes a 32-byte key.
pub(crate) fn decode_std_base64_32(text: &str) -> Option<[u8; 32]> {
    decode_32(&STANDARD, STD_BASE64_32_LEN, text)
}

/// Decodes URL-safe base64 without padding, as sing-box writes a REALITY key.
pub(crate) fn decode_url_base64_32(text: &str) -> Option<[u8; 32]> {
    decode_32(&URL_SAFE_NO_PAD, NO_PAD_BASE64_32_LEN, text)
}

/// Decodes standard base64 without padding, as `ssh-keygen` writes a SHA256 fingerprint.
pub(crate) fn decode_std_no_pad_base64_32(text: &str) -> Option<[u8; 32]> {
    decode_32(&STANDARD_NO_PAD, NO_PAD_BASE64_32_LEN, text)
}

/// Decodes exactly 32 bytes from text of exactly `text_len` characters.
///
/// The engines refuse non-canonical text (wrong padding, or padding bits that are set), so a
/// decoded value always encodes back to the same text.
fn decode_32(engine: &impl Engine, text_len: usize, text: &str) -> Option<[u8; 32]> {
    if text.len() != text_len {
        return None;
    }
    let mut bytes = [0_u8; 32];
    if let Ok(32) = engine.decode_slice(text, &mut bytes) {
        Some(bytes)
    } else {
        bytes.zeroize();
        None
    }
}

/// `bytes` in standard, padded base64.
pub fn encode_std_base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub(crate) fn encode_url_base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn encode_std_no_pad_base64(bytes: &[u8]) -> String {
    STANDARD_NO_PAD.encode(bytes)
}

/// Decodes lowercase hex of exactly `N` bytes, as Go's `hex.EncodeToString` writes it.
pub(crate) fn decode_lower_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let (pairs, _) = digits.as_chunks::<2>();
    let mut bytes = [0_u8; N];
    let complete = bytes.iter_mut().zip(pairs).all(|(byte, &[high, low])| {
        match (hex_value(high), hex_value(low)) {
            (Some(high), Some(low)) => {
                *byte = (high << 4) | low;
                true
            }
            _ => false,
        }
    });
    if complete {
        Some(bytes)
    } else {
        bytes.zeroize();
        None
    }
}

fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

pub(crate) fn encode_lower_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

/// Decodes a lowercase hyphenated UUID, as sing-box's `generate uuid` writes it. Any UUID
/// version is accepted, because VLESS takes any 16 bytes.
pub(crate) fn decode_uuid(text: &str) -> Option<[u8; 16]> {
    let bytes = text.as_bytes();
    if bytes.len() != UUID_LEN || UUID_HYPHENS.iter().any(|&at| bytes[at] != b'-') {
        return None;
    }
    let digits: Zeroizing<String> = Zeroizing::new(text.chars().filter(|&c| c != '-').collect());
    decode_lower_hex::<16>(&digits)
}

pub(crate) fn encode_uuid(bytes: &[u8; 16]) -> String {
    let hex = Zeroizing::new(encode_lower_hex(bytes));
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_std_base64_32_canonical_round_trips() {
        let text = format!("{}U=", "V".repeat(42));
        assert_eq!(decode_std_base64_32(&text), Some([0x55; 32]));
        assert_eq!(encode_std_base64(&[0x55; 32]), text);
    }

    #[test]
    fn test_decode_std_base64_32_set_padding_bits_is_refused() {
        // The last symbol's two low bits are padding and must be zero: 'U' clears them, 'V' not.
        assert_eq!(decode_std_base64_32(&format!("{}V=", "V".repeat(42))), None);
    }

    #[test]
    fn test_decode_std_base64_32_wrong_length_is_refused() {
        assert_eq!(decode_std_base64_32("VVVV"), None);
        assert_eq!(decode_std_base64_32(&format!("{}U", "V".repeat(42))), None);
    }

    #[test]
    fn test_decode_url_base64_32_canonical_round_trips() {
        let text = format!("{}8", "_".repeat(42));
        assert_eq!(decode_url_base64_32(&text), Some([0xff; 32]));
        assert_eq!(encode_url_base64(&[0xff; 32]), text);
    }

    #[test]
    fn test_decode_url_base64_32_standard_alphabet_is_refused() {
        assert_eq!(decode_url_base64_32(&format!("{}8", "/".repeat(42))), None);
    }

    #[test]
    fn test_decode_std_no_pad_base64_32_round_trips() {
        let text = format!("{}8", "/".repeat(42));
        assert_eq!(decode_std_no_pad_base64_32(&text), Some([0xff; 32]));
        assert_eq!(encode_std_no_pad_base64(&[0xff; 32]), text);
    }

    #[test]
    fn test_decode_lower_hex_round_trips_and_refuses_uppercase() {
        assert_eq!(decode_lower_hex::<2>("0aff"), Some([0x0a, 0xff]));
        assert_eq!(encode_lower_hex(&[0x0a, 0xff]), "0aff");
        assert_eq!(decode_lower_hex::<2>("0AFF"), None);
        assert_eq!(decode_lower_hex::<2>("0af"), None);
    }

    #[test]
    fn test_decode_uuid_round_trips() {
        let text = "0123abcd-4567-4890-a1b2-c3d4e5f60718";
        let bytes = decode_uuid(text).unwrap();
        assert_eq!(encode_uuid(&bytes), text);
    }

    #[test]
    fn test_decode_uuid_other_forms_are_refused() {
        assert_eq!(decode_uuid("0123ABCD-4567-4890-A1B2-C3D4E5F60718"), None);
        assert_eq!(decode_uuid("0123abcd45674890a1b2c3d4e5f60718"), None);
        assert_eq!(decode_uuid("{0123abcd-4567-4890-a1b2-c3d4e5f6071}"), None);
        assert_eq!(decode_uuid("0123abcd-4567-4890-a1b2c-3d4e5f60718"), None);
    }
}
