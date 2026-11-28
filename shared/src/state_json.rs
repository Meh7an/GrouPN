//! gen.py's `out/state.json`, read strictly and written back byte for byte.
//!
//! The file holds keys only. Each peer's kind, host number and subnets live in gen.py's
//! `CLIENTS`, and the server settings in its edit block, so an import needs all three.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

use crate::{
    keys::{
        CertificatePem, RealityPrivateKey, RealityPublicKey, ShortId, TlsPrivateKeyPem, VlessUuid,
        WgPrivateKey, WgPublicKey,
    },
    net::DomainName,
    peer::PeerName,
    profile::CdnPath,
};

/// The contents of gen.py's `out/state.json`: every key the server holds.
///
/// Reading is strict, so an import never drops data: unknown keys are refused, the four CDN
/// keys come together or not at all, and each client appears once. Writing reproduces gen.py's
/// `json.dumps(st, indent=2)`: the same key order, clients in file order, 2-space indent, no
/// final newline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerState {
    pub server: ServerKeys,
    #[serde(with = "client_map")]
    clients: Vec<ClientKeys>,
}

impl ServerState {
    /// Starts a state with the server's keys and no clients.
    pub fn new(server: ServerKeys) -> Self {
        Self {
            server,
            clients: Vec::new(),
        }
    }

    /// Reads the text of a `state.json`.
    ///
    /// # Errors
    /// [`StateError::Json`] when the text is not a valid `state.json`. The message names the
    /// key or the problem, never a secret value.
    pub fn from_json(text: &str) -> Result<Self, StateError> {
        Ok(serde_json::from_str(text)?)
    }

    /// Writes the state exactly as gen.py does. The text holds every secret and is wiped when
    /// dropped; gen.py's file mode is 0600.
    ///
    /// # Errors
    /// [`StateError::Json`] if serialization fails, which these types never cause.
    pub fn to_json(&self) -> Result<Zeroizing<String>, StateError> {
        Ok(Zeroizing::new(serde_json::to_string_pretty(self)?))
    }

    /// Returns the clients in file order: each in the order gen.py first added it.
    pub fn clients(&self) -> &[ClientKeys] {
        &self.clients
    }

    /// Returns one client's keys.
    pub fn client(&self, name: &PeerName) -> Option<&ClientKeys> {
        self.clients.iter().find(|client| &client.name == name)
    }

    /// Adds a client at the end, as gen.py does for a new name in `CLIENTS`.
    ///
    /// # Errors
    /// [`StateError::DuplicateClient`] when the name is in the state already.
    pub fn add_client(&mut self, client: ClientKeys) -> Result<(), StateError> {
        if self.client(&client.name).is_some() {
            return Err(StateError::DuplicateClient(client.name));
        }
        self.clients.push(client);
        Ok(())
    }
}

/// The `server` object: the server's own keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerKeys {
    pub reality_private_key: RealityPrivateKey,
    pub reality_public_key: RealityPublicKey,
    pub short_id: ShortId,
    pub wg_private_key: WgPrivateKey,
    pub wg_public_key: WgPublicKey,
    /// The CDN fallback's keys, written once `CDN_DOMAIN` was first set. gen.py never removes
    /// them, so they can be present while the CDN is off.
    pub cdn: Option<CdnKeys>,
}

/// The CDN fallback's keys. gen.py makes a new key and certificate when `CDN_DOMAIN` changes,
/// and keeps the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdnKeys {
    /// The domain the certificate was made for (`cdn_domain`).
    pub domain: DomainName,
    pub private_key: TlsPrivateKeyPem,
    pub certificate: CertificatePem,
    pub path: CdnPath,
}

/// One entry of the `clients` object: a device's VLESS UUID and WireGuard keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientKeys {
    pub name: PeerName,
    pub vless_uuid: VlessUuid,
    pub wg_private_key: WgPrivateKey,
    pub wg_public_key: WgPublicKey,
}

/// Why a `state.json` was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StateError {
    #[error("state.json is not valid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the CDN keys are incomplete: {missing} is missing")]
    IncompleteCdn { missing: &'static str },
    #[error("client {0} appears twice")]
    DuplicateClient(PeerName),
}

/// `server` as gen.py writes it: its key names, in its order.
#[derive(Serialize)]
struct ServerKeysOut<'a> {
    reality_priv: &'a RealityPrivateKey,
    reality_pub: &'a RealityPublicKey,
    short_id: &'a ShortId,
    wg_priv: &'a WgPrivateKey,
    wg_pub: &'a WgPublicKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    cdn_domain: Option<&'a DomainName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cdn_key: Option<&'a TlsPrivateKeyPem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cdn_cert: Option<&'a CertificatePem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cdn_path: Option<&'a CdnPath>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerKeysIn {
    reality_priv: RealityPrivateKey,
    reality_pub: RealityPublicKey,
    short_id: ShortId,
    wg_priv: WgPrivateKey,
    wg_pub: WgPublicKey,
    cdn_domain: Option<DomainName>,
    cdn_key: Option<TlsPrivateKeyPem>,
    cdn_cert: Option<CertificatePem>,
    cdn_path: Option<CdnPath>,
}

impl Serialize for ServerKeys {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let cdn = self.cdn.as_ref();
        ServerKeysOut {
            reality_priv: &self.reality_private_key,
            reality_pub: &self.reality_public_key,
            short_id: &self.short_id,
            wg_priv: &self.wg_private_key,
            wg_pub: &self.wg_public_key,
            cdn_domain: cdn.map(|cdn| &cdn.domain),
            cdn_key: cdn.map(|cdn| &cdn.private_key),
            cdn_cert: cdn.map(|cdn| &cdn.certificate),
            cdn_path: cdn.map(|cdn| &cdn.path),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ServerKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ServerKeysIn::deserialize(deserializer)?
            .try_into()
            .map_err(serde::de::Error::custom)
    }
}

impl TryFrom<ServerKeysIn> for ServerKeys {
    type Error = StateError;

    fn try_from(keys: ServerKeysIn) -> Result<Self, Self::Error> {
        let cdn = match (keys.cdn_domain, keys.cdn_key, keys.cdn_cert, keys.cdn_path) {
            (None, None, None, None) => None,
            (Some(domain), Some(private_key), Some(certificate), Some(path)) => Some(CdnKeys {
                domain,
                private_key,
                certificate,
                path,
            }),
            (domain, key, certificate, _) => {
                let missing = if domain.is_none() {
                    "cdn_domain"
                } else if key.is_none() {
                    "cdn_key"
                } else if certificate.is_none() {
                    "cdn_cert"
                } else {
                    "cdn_path"
                };
                return Err(StateError::IncompleteCdn { missing });
            }
        };
        Ok(Self {
            reality_private_key: keys.reality_priv,
            reality_public_key: keys.reality_pub,
            short_id: keys.short_id,
            wg_private_key: keys.wg_priv,
            wg_public_key: keys.wg_pub,
            cdn,
        })
    }
}

/// The `clients` object, read into and written from a list, so file order survives.
mod client_map {
    use std::fmt;

    use serde::{
        Deserialize, Deserializer, Serialize, Serializer,
        de::{self, MapAccess, Visitor},
        ser::SerializeMap,
    };

    use super::{ClientKeys, StateError};
    use crate::{
        keys::{VlessUuid, WgPrivateKey, WgPublicKey},
        peer::PeerName,
    };

    /// Caps the capacity reserved from a size hint, so a hostile hint cannot reserve much.
    const MAX_RESERVED_CLIENTS: usize = 256;

    #[derive(Serialize)]
    struct ClientKeysOut<'a> {
        uuid: &'a VlessUuid,
        wg_priv: &'a WgPrivateKey,
        wg_pub: &'a WgPublicKey,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ClientKeysIn {
        uuid: VlessUuid,
        wg_priv: WgPrivateKey,
        wg_pub: WgPublicKey,
    }

    pub(super) fn serialize<S: Serializer>(
        clients: &[ClientKeys],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(clients.len()))?;
        for client in clients {
            let keys = ClientKeysOut {
                uuid: &client.vless_uuid,
                wg_priv: &client.wg_private_key,
                wg_pub: &client.wg_public_key,
            };
            map.serialize_entry(&client.name, &keys)?;
        }
        map.end()
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<ClientKeys>, D::Error> {
        deserializer.deserialize_map(ClientMapVisitor)
    }

    struct ClientMapVisitor;

    impl<'de> Visitor<'de> for ClientMapVisitor {
        type Value = Vec<ClientKeys>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object of client names and their keys")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let reserve = entries.size_hint().unwrap_or(0).min(MAX_RESERVED_CLIENTS);
            let mut clients: Vec<ClientKeys> = Vec::with_capacity(reserve);
            while let Some((name, keys)) = entries.next_entry::<PeerName, ClientKeysIn>()? {
                if clients.iter().any(|client| client.name == name) {
                    return Err(de::Error::custom(StateError::DuplicateClient(name)));
                }
                clients.push(ClientKeys {
                    name,
                    vless_uuid: keys.uuid,
                    wg_private_key: keys.wg_priv,
                    wg_public_key: keys.wg_pub,
                });
            }
            Ok(clients)
        }
    }
}
