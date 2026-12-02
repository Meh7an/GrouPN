//! Keys, IDs and certificates in the encodings sing-box 1.14 writes (`sing-box generate`).
//!
//! Private keys, the short_id, VLESS UUIDs and the CDN's TLS key are secrets: `Debug` and
//! `Display` print `[redacted]`, and only the `expose_*` methods give the value.

use std::{fmt, str::FromStr};

use zeroize::Zeroizing;

use crate::{
    encoding::{self, serde_via_text},
    error::{EncodedKind, ValidationError},
    secret::{Secret, redacted_display},
};

/// Defines a secret 32-byte x25519 private key type with the given text encoding.
macro_rules! private_key {
    ($(#[$doc:meta])* $name:ident, $kind:ident, $decode:path, $encode:path) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        #[cfg_attr(
            feature = "diesel",
            derive(diesel::AsExpression, diesel::FromSqlRow),
            diesel(sql_type = diesel::sql_types::Binary)
        )]
        pub struct $name(Secret<[u8; 32]>);

        impl $name {
            /// Wraps raw key bytes.
            pub fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(Secret::new(bytes))
            }

            /// Returns the raw key bytes, for deriving the public key.
            pub fn expose_bytes(&self) -> &[u8; 32] {
                self.0.expose()
            }

            /// Returns the key's text form, for writing configs. The text is wiped when dropped.
            pub fn expose_text(&self) -> Zeroizing<String> {
                Zeroizing::new($encode(self.0.expose()))
            }
        }

        impl FromStr for $name {
            type Err = ValidationError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                $decode(text)
                    .map(Self::from_bytes)
                    .ok_or(ValidationError::Encoding(EncodedKind::$kind))
            }
        }

        redacted_display!($name);
        serde_via_text!($name, expose_text);
    };
}

/// Defines a public 32-byte x25519 key type with the given text encoding.
macro_rules! public_key {
    ($(#[$doc:meta])* $name:ident, $kind:ident, $decode:path, $encode:path) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        #[cfg_attr(
            feature = "diesel",
            derive(diesel::AsExpression, diesel::FromSqlRow),
            diesel(sql_type = diesel::sql_types::Binary)
        )]
        pub struct $name([u8; 32]);

        impl $name {
            /// Wraps raw key bytes.
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            /// Returns the raw key bytes.
            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }

            /// Returns the key's text form.
            pub fn to_text(&self) -> String {
                $encode(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = ValidationError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                $decode(text)
                    .map(Self::from_bytes)
                    .ok_or(ValidationError::Encoding(EncodedKind::$kind))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.to_text())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.to_text())
            }
        }

        serde_via_text!($name, to_text);
    };
}

private_key!(
    /// A WireGuard private key: standard base64 with padding (44 characters), as
    /// `sing-box generate wg-keypair` and `wg genkey` print it.
    WgPrivateKey,
    WgPrivateKey,
    encoding::decode_std_base64_32,
    encoding::encode_std_base64
);

public_key!(
    /// A WireGuard public key: standard base64 with padding (44 characters).
    WgPublicKey,
    WgPublicKey,
    encoding::decode_std_base64_32,
    encoding::encode_std_base64
);

private_key!(
    /// The server's REALITY private key: URL-safe base64 without padding (43 characters), as
    /// `sing-box generate reality-keypair` prints it.
    RealityPrivateKey,
    RealityPrivateKey,
    encoding::decode_url_base64_32,
    encoding::encode_url_base64
);

public_key!(
    /// The server's REALITY public key: URL-safe base64 without padding (43 characters).
    RealityPublicKey,
    RealityPublicKey,
    encoding::decode_url_base64_32,
    encoding::encode_url_base64
);

/// The REALITY short_id the server accepts: 8 bytes as 16 lowercase hex digits, as
/// `sing-box generate rand --hex 8` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct ShortId(Secret<[u8; 8]>);

impl ShortId {
    /// Wraps raw short_id bytes.
    pub fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(Secret::new(bytes))
    }

    /// Returns the raw short_id bytes.
    pub fn expose_bytes(&self) -> &[u8; 8] {
        self.0.expose()
    }

    /// Returns the short_id in hex, for writing configs. The text is wiped when dropped.
    pub fn expose_text(&self) -> Zeroizing<String> {
        Zeroizing::new(encoding::encode_lower_hex(self.0.expose()))
    }
}

impl FromStr for ShortId {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_lower_hex::<8>(text)
            .map(Self::from_bytes)
            .ok_or(ValidationError::Encoding(EncodedKind::ShortId))
    }
}

redacted_display!(ShortId);
serde_via_text!(ShortId, expose_text);

/// A device's VLESS user ID: a lowercase hyphenated UUID, as `sing-box generate uuid` prints
/// it. It is the device's credential at the server's VLESS inbounds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct VlessUuid(Secret<[u8; 16]>);

impl VlessUuid {
    /// Wraps raw UUID bytes.
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(Secret::new(bytes))
    }

    /// Returns the raw UUID bytes.
    pub fn expose_bytes(&self) -> &[u8; 16] {
        self.0.expose()
    }

    /// Returns the UUID text, for writing configs. The text is wiped when dropped.
    pub fn expose_text(&self) -> Zeroizing<String> {
        Zeroizing::new(encoding::encode_uuid(self.0.expose()))
    }
}

impl FromStr for VlessUuid {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_uuid(text)
            .map(Self::from_bytes)
            .ok_or(ValidationError::Encoding(EncodedKind::VlessUuid))
    }
}

redacted_display!(VlessUuid);
serde_via_text!(VlessUuid, expose_text);

/// The CDN inbound's TLS private key, as one PEM block that ends with a newline (gen.py stores
/// the key part of `sing-box generate tls-keypair` that way).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct TlsPrivateKeyPem(Secret<String>);

impl TlsPrivateKeyPem {
    /// Returns the PEM text, for writing the server's key file.
    pub fn expose_text(&self) -> &str {
        self.0.expose()
    }
}

impl FromStr for TlsPrivateKeyPem {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_pem_block(text, |label| label.ends_with("PRIVATE KEY")) {
            Ok(Self(Secret::new(text.to_owned())))
        } else {
            Err(ValidationError::Encoding(EncodedKind::TlsPrivateKey))
        }
    }
}

redacted_display!(TlsPrivateKeyPem);
serde_via_text!(TlsPrivateKeyPem, expose_text);

/// The CDN inbound's self-signed certificate, as one PEM block that ends with a newline.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct CertificatePem(String);

impl CertificatePem {
    /// Returns the PEM text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for CertificatePem {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_pem_block(text, |label| label == "CERTIFICATE") {
            Ok(Self(text.to_owned()))
        } else {
            Err(ValidationError::Encoding(EncodedKind::Certificate))
        }
    }
}

serde_via_text!(CertificatePem, as_str);

/// Checks that `text` is one ASCII PEM block whose label passes `accepts`, from its BEGIN line
/// to its END line and a final newline.
fn is_pem_block(text: &str, accepts: impl Fn(&str) -> bool) -> bool {
    let Some((label, _)) = text
        .strip_prefix("-----BEGIN ")
        .and_then(|rest| rest.split_once("-----\n"))
    else {
        return false;
    };
    text.is_ascii() && accepts(label) && text.ends_with(&format!("\n-----END {label}-----\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::REDACTED;

    fn wg_private_key_text() -> String {
        format!("{}MzM=", "MzMz".repeat(10))
    }

    #[test]
    fn test_wg_private_key_redacts_debug_and_display() {
        let key: WgPrivateKey = wg_private_key_text().parse().unwrap();
        assert_eq!(format!("{key:?}"), "WgPrivateKey([redacted])");
        assert_eq!(format!("{key}"), REDACTED);
    }

    #[test]
    fn test_wg_private_key_text_round_trips_and_bytes_match() {
        let text = wg_private_key_text();
        let key: WgPrivateKey = text.parse().unwrap();
        assert_eq!(key.expose_bytes(), &[0x33; 32]);
        assert_eq!(*key.expose_text(), text);
    }

    #[test]
    fn test_wg_private_key_serde_round_trips() {
        let json = format!("\"{}\"", wg_private_key_text());
        let key: WgPrivateKey = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&key).unwrap(), json);
    }

    #[test]
    fn test_wg_private_key_error_does_not_echo_the_text() {
        let text = format!("{}MzN=", "MzMz".repeat(10));
        let error = serde_json::from_str::<WgPrivateKey>(&format!("\"{text}\"")).unwrap_err();
        assert!(!error.to_string().contains(&text));
        assert!(matches!(
            text.parse::<WgPrivateKey>(),
            Err(ValidationError::Encoding(EncodedKind::WgPrivateKey))
        ));
    }

    #[test]
    fn test_reality_keys_use_url_safe_base64() {
        let text = format!("{}8", "_".repeat(42));
        let private: RealityPrivateKey = text.parse().unwrap();
        let public: RealityPublicKey = text.parse().unwrap();
        assert_eq!(*private.expose_text(), text);
        assert_eq!(public.to_string(), text);
        assert_eq!(format!("{private}"), REDACTED);
        assert!(format!("{private:?}").ends_with("([redacted])"));
        assert!(
            "ERERERERERERERERERERERERERERERERERERERERERE="
                .parse::<RealityPublicKey>()
                .is_err()
        );
    }

    #[test]
    fn test_wg_public_key_prints_its_value() {
        let text = format!("{}REQ=", "RERE".repeat(10));
        let key: WgPublicKey = text.parse().unwrap();
        assert_eq!(key.to_string(), text);
        assert_eq!(format!("{key:?}"), format!("WgPublicKey({text})"));
    }

    #[test]
    fn test_short_id_redacts_and_round_trips() {
        let id: ShortId = "0123456789abcdef".parse().unwrap();
        assert_eq!(format!("{id:?}"), "ShortId([redacted])");
        assert_eq!(format!("{id}"), REDACTED);
        assert_eq!(*id.expose_text(), "0123456789abcdef");
        assert!("0123456789ABCDEF".parse::<ShortId>().is_err());
        assert!("0123456789abcd".parse::<ShortId>().is_err());
    }

    #[test]
    fn test_vless_uuid_redacts_and_round_trips() {
        let text = "11111111-1111-4111-8111-111111111111";
        let uuid: VlessUuid = text.parse().unwrap();
        assert_eq!(format!("{uuid:?}"), "VlessUuid([redacted])");
        assert_eq!(format!("{uuid}"), REDACTED);
        assert_eq!(*uuid.expose_text(), text);
        assert_eq!(serde_json::to_string(&uuid).unwrap(), format!("\"{text}\""));
    }

    #[test]
    fn test_tls_private_key_redacts_and_checks_the_block() {
        let text = "-----BEGIN PRIVATE KEY-----\nZmFrZQ==\n-----END PRIVATE KEY-----\n";
        let key: TlsPrivateKeyPem = text.parse().unwrap();
        assert_eq!(format!("{key:?}"), "TlsPrivateKeyPem([redacted])");
        assert_eq!(format!("{key}"), REDACTED);
        assert_eq!(key.expose_text(), text);
        assert!(text.trim_end().parse::<TlsPrivateKeyPem>().is_err());
        let certificate = text.replace("PRIVATE KEY", "CERTIFICATE");
        assert!(certificate.parse::<TlsPrivateKeyPem>().is_err());
    }

    #[test]
    fn test_certificate_checks_the_block() {
        let text = "-----BEGIN CERTIFICATE-----\nZmFrZQ==\n-----END CERTIFICATE-----\n";
        assert_eq!(text.parse::<CertificatePem>().unwrap().as_str(), text);
        let mismatched = "-----BEGIN CERTIFICATE-----\nZmFrZQ==\n-----END PRIVATE KEY-----\n";
        assert!(mismatched.parse::<CertificatePem>().is_err());
    }
}
