//! How shared types are stored in the server's SQLite database (feature `diesel`).
//!
//! - Keys, the short_id, VLESS UUIDs, key fingerprints and nonces are `BLOB`s of their raw
//!   bytes. Secrets are written straight from their bytes, with no text copy.
//! - Names, domains, networks, hosts, paths and PEM blocks are `TEXT` in their text form, and
//!   they are checked again when read.
//! - Enums are `TEXT` in the same spelling as their JSON form.
//! - Host numbers and ports are `INTEGER`; a [`Timestamp`] is a `BIGINT` of Unix seconds.
//! - Admin actions and API errors are `TEXT` holding their serde JSON.

use diesel::{
    deserialize::{self, FromSql},
    serialize::{self, IsNull, Output, ToSql},
    sql_types::{BigInt, Binary, Integer, Text},
    sqlite::{Sqlite, SqliteValue},
};

use crate::{
    AccessLevel, AdminAction, AdminKeyAlgorithm, CdnPath, CdnPort, CertificatePem, DeviceKind,
    DomainName, Host, HostNumber, Ipv4Network, KeyFingerprint, Overlay, PeerName, PhoneApp,
    Protocol, RealityPrivateKey, RealityPublicKey, ServiceName, ShortId, Timestamp,
    TlsPrivateKeyPem, VlessUuid, WgPrivateKey, WgPublicKey,
    api::{ApiError, Nonce},
    device::{DeviceId, DeviceSignature},
};

/// Stores a fixed-size byte type as a `BLOB`: `$bytes` borrows the bytes, `$from` wraps them.
macro_rules! blob_sql {
    ($type:ty, $bytes:ident, $from:path) => {
        impl ToSql<Binary, Sqlite> for $type {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
                out.set_value(self.$bytes().as_slice());
                Ok(IsNull::No)
            }
        }

        impl FromSql<Binary, Sqlite> for $type {
            fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
                fixed_bytes(value.read_blob()).map($from)
            }
        }
    };
}

/// Stores a type as `TEXT`: `$text` gives the text, and `FromStr` checks it when read.
macro_rules! text_sql {
    ($type:ty, $text:ident) => {
        impl ToSql<Text, Sqlite> for $type {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
                out.set_value(self.$text());
                Ok(IsNull::No)
            }
        }

        impl FromSql<Text, Sqlite> for $type {
            fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
                Ok(value.read_text().parse()?)
            }
        }
    };
}

/// Stores a fieldless enum as `TEXT`, one fixed spelling per variant.
macro_rules! enum_sql {
    ($type:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl ToSql<Text, Sqlite> for $type {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
                let text = match self {
                    $($type::$variant => $text,)+
                };
                out.set_value(text);
                Ok(IsNull::No)
            }
        }

        impl FromSql<Text, Sqlite> for $type {
            fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
                match value.read_text() {
                    $($text => Ok($type::$variant),)+
                    other => Err(format!(
                        "unknown {} {other:?}",
                        stringify!($type)
                    ).into()),
                }
            }
        }
    };
}

/// Stores a type as `TEXT` holding its serde JSON.
macro_rules! json_sql {
    ($type:ty) => {
        impl ToSql<Text, Sqlite> for $type {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
                out.set_value(serde_json::to_string(self)?);
                Ok(IsNull::No)
            }
        }

        impl FromSql<Text, Sqlite> for $type {
            fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
                Ok(serde_json::from_str(value.read_text())?)
            }
        }
    };
}

blob_sql!(WgPrivateKey, expose_bytes, WgPrivateKey::from_bytes);
blob_sql!(WgPublicKey, as_bytes, WgPublicKey::from_bytes);
blob_sql!(
    RealityPrivateKey,
    expose_bytes,
    RealityPrivateKey::from_bytes
);
blob_sql!(RealityPublicKey, as_bytes, RealityPublicKey::from_bytes);
blob_sql!(ShortId, expose_bytes, ShortId::from_bytes);
blob_sql!(VlessUuid, expose_bytes, VlessUuid::from_bytes);
blob_sql!(KeyFingerprint, digest, KeyFingerprint::from_digest);
blob_sql!(Nonce, as_bytes, Nonce::from_bytes);
blob_sql!(DeviceId, as_bytes, DeviceId::from_bytes);
blob_sql!(DeviceSignature, as_bytes, DeviceSignature::from_bytes);

text_sql!(PeerName, as_str);
text_sql!(DomainName, as_str);
text_sql!(CdnPath, as_str);
text_sql!(ServiceName, as_str);
text_sql!(CertificatePem, as_str);
text_sql!(TlsPrivateKeyPem, expose_text);
text_sql!(Ipv4Network, to_string);
text_sql!(Overlay, to_string);
text_sql!(Host, to_string);

enum_sql!(DeviceKind {
    Node => "node",
    App => "app",
});
enum_sql!(PhoneApp {
    SingBox => "sing-box",
    Groupn => "groupn",
});
enum_sql!(Protocol {
    Tcp => "tcp",
    Udp => "udp",
});
enum_sql!(AccessLevel {
    Lan => "lan",
    Internet => "internet",
    Full => "full",
});
enum_sql!(AdminKeyAlgorithm {
    Ed25519 => "ssh-ed25519",
    SkEd25519 => "sk-ssh-ed25519@openssh.com",
});

json_sql!(AdminAction);
json_sql!(ApiError);

impl ToSql<Integer, Sqlite> for HostNumber {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(i32::from(self.get()));
        Ok(IsNull::No)
    }
}

impl FromSql<Integer, Sqlite> for HostNumber {
    fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        let number = u8::try_from(value.read_integer())?;
        Ok(Self::new(number)?)
    }
}

impl ToSql<Integer, Sqlite> for CdnPort {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(i32::from(self.get()));
        Ok(IsNull::No)
    }
}

impl FromSql<Integer, Sqlite> for CdnPort {
    fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        let port = u16::try_from(value.read_integer())?;
        Ok(Self::new(port)?)
    }
}

impl ToSql<BigInt, Sqlite> for Timestamp {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.unix_seconds());
        Ok(IsNull::No)
    }
}

impl FromSql<BigInt, Sqlite> for Timestamp {
    fn from_sql(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        Ok(Self::from_unix_seconds(value.read_long()))
    }
}

/// Reads a `BLOB` of exactly `N` bytes. The error names the lengths, never the bytes.
fn fixed_bytes<const N: usize>(bytes: &[u8]) -> deserialize::Result<[u8; N]> {
    bytes
        .try_into()
        .map_err(|_| format!("expected {N} bytes, found {}", bytes.len()).into())
}
