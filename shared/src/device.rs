//! How one device is recognized on several hubs (v0.3 M3.5): each hub gives it a WireGuard key, an
//! address and a name of its own, and nothing in those links them.
//!
//! The device makes a [`DeviceKey`] and signs, for each hub, that it is the one with that hub's
//! WireGuard key for it. The hub lists the [`DeviceProof`] with its peers, and the device that
//! reads two hubs' lists checks both proofs itself. A proof names one WireGuard key on one hub, so
//! copying it, or listing it on another hub, proves nothing. The hub makes the WireGuard keys and
//! may keep them, which is why they cannot be the proof.
//!
//! What a hub says of its own peers is taken as it is: it names them and carries their traffic.

use std::{fmt, str::FromStr};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    HostNumber, ProfileId, WgPublicKey,
    encoding::{self, serde_via_text},
    secret::{REDACTED, Secret, redacted_display},
};

/// What every signature starts with, so that no other use of the key can be taken for a proof.
const PROOF_CONTEXT: &[u8] = b"groupn-device/1\0";

/// A device's key, ID or signature that does not parse. It leaves the text out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a device key, its ID or its signature")]
pub struct DeviceTextError;

/// The private half of a device's own key (Ed25519). It is made on the device and never leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKey(Secret<[u8; 32]>);

impl DeviceKey {
    /// The key grown from 32 random bytes.
    pub fn from_bytes(seed: [u8; 32]) -> Self {
        Self(Secret::new(seed))
    }

    /// Returns the key's text form, for the state file. The text is wiped when dropped.
    pub fn expose_text(&self) -> Zeroizing<String> {
        Zeroizing::new(encoding::encode_std_base64(self.0.expose()))
    }

    /// The public half, by which other devices recognize this one.
    pub fn id(&self) -> DeviceId {
        DeviceId(self.signing().verifying_key().to_bytes())
    }

    /// Signs that this device is the one `hub` knows by `wg_public_key`.
    pub fn prove(&self, hub: ProfileId, wg_public_key: WgPublicKey) -> DeviceProof {
        let signature = self.signing().sign(&statement(hub, wg_public_key));
        DeviceProof {
            device: self.id(),
            signature: DeviceSignature(signature.to_bytes()),
        }
    }

    fn signing(&self) -> SigningKey {
        SigningKey::from_bytes(self.0.expose())
    }
}

impl FromStr for DeviceKey {
    type Err = DeviceTextError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_std_base64_32(text)
            .map(Self::from_bytes)
            .ok_or(DeviceTextError)
    }
}

redacted_display!(DeviceKey);
serde_via_text!(DeviceKey, expose_text);

/// Which device it is: the public half of its [`DeviceKey`]. It is the same on every hub, so
/// `Debug` prints [`REDACTED`] and it never reaches a log by accident.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct DeviceId([u8; 32]);

impl DeviceId {
    /// Wraps raw key bytes, which need not be a valid key: a proof by one that is not never holds.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the raw key bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Returns the ID's text form: standard base64.
    pub fn to_text(&self) -> String {
        encoding::encode_std_base64(&self.0)
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl FromStr for DeviceId {
    type Err = DeviceTextError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_std_base64_32(text)
            .map(Self)
            .ok_or(DeviceTextError)
    }
}

serde_via_text!(DeviceId, to_text);

/// A device's signature under one [`DeviceProof`].
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct DeviceSignature([u8; 64]);

impl DeviceSignature {
    /// Wraps raw signature bytes.
    pub const fn from_bytes(bytes: [u8; 64]) -> Self {
        Self(bytes)
    }

    /// Returns the raw signature bytes.
    pub const fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }

    /// Returns the signature's text form: lowercase hex.
    pub fn to_text(&self) -> String {
        encoding::encode_lower_hex(&self.0)
    }
}

impl fmt::Debug for DeviceSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl FromStr for DeviceSignature {
    type Err = DeviceTextError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_lower_hex(text)
            .map(Self)
            .ok_or(DeviceTextError)
    }
}

serde_via_text!(DeviceSignature, to_text);

/// A device's word, for one hub, that a WireGuard key there is its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProof {
    pub device: DeviceId,
    pub signature: DeviceSignature,
}

impl DeviceProof {
    /// Whether the device really signed for `wg_public_key` on `hub`.
    pub fn holds(&self, hub: ProfileId, wg_public_key: WgPublicKey) -> bool {
        let signature = Signature::from_bytes(self.signature.as_bytes());
        VerifyingKey::from_bytes(self.device.as_bytes()).is_ok_and(|key| {
            // The strict check refuses the weak keys whose one signature fits many statements.
            key.verify_strict(&statement(hub, wg_public_key), &signature)
                .is_ok()
        })
    }
}

/// The bytes a proof signs. Every part has a fixed length, so two statements never read the same.
fn statement(hub: ProfileId, wg_public_key: WgPublicKey) -> Vec<u8> {
    [
        PROOF_CONTEXT,
        hub.hub_key().as_bytes(),
        wg_public_key.as_bytes(),
    ]
    .concat()
}

/// The proof the caller wants its hub to list, or `None` to withdraw it; the hub answers with
/// what it keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAnnouncement {
    pub proof: Option<DeviceProof>,
}

/// A peer's proof as its hub lists it, with the WireGuard key it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedDevice {
    /// The peer's host number, which names it in the same list.
    pub host: HostNumber,
    pub wg_public_key: WgPublicKey,
    pub proof: DeviceProof,
}

impl ListedDevice {
    /// The device it proves to be, as `hub` lists it; `None` when the proof does not hold.
    pub fn device(&self, hub: ProfileId) -> Option<DeviceId> {
        self.proof
            .holds(hub, self.wg_public_key)
            .then_some(self.proof.device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub(seed: u8) -> ProfileId {
        ProfileId::from_hub_key(wg(seed))
    }

    fn wg(seed: u8) -> WgPublicKey {
        WgPublicKey::from_bytes([seed; 32])
    }

    fn key(seed: u8) -> DeviceKey {
        DeviceKey::from_bytes([seed; 32])
    }

    #[test]
    fn test_a_proof_holds_for_its_own_hub_and_key_only() {
        let proof = key(1).prove(hub(10), wg(20));

        assert!(proof.holds(hub(10), wg(20)));
        assert!(!proof.holds(hub(11), wg(20)), "listed by another hub");
        assert!(!proof.holds(hub(10), wg(21)), "copied by another device");
        assert!(!proof.holds(hub(20), wg(10)), "the two keys swapped");
    }

    #[test]
    fn test_a_proof_with_another_devices_id_does_not_hold() {
        let own = key(2).prove(hub(10), wg(20));
        let posing = DeviceProof {
            device: key(1).id(),
            ..own
        };

        assert!(!posing.holds(hub(10), wg(20)));
    }

    #[test]
    fn test_a_weak_key_proves_nothing() {
        // The curve's neutral point: with it, one signature fits every statement in a loose check.
        let mut neutral = [0; 32];
        neutral[0] = 1;
        let mut signature = [0; 64];
        signature[0] = 1;
        let proof = DeviceProof {
            device: DeviceId::from_bytes(neutral),
            signature: DeviceSignature::from_bytes(signature),
        };

        assert!(!proof.holds(hub(10), wg(20)));
    }

    #[test]
    fn test_a_device_has_one_id_on_every_hub() {
        let first = key(1).prove(hub(10), wg(20));
        let second = key(1).prove(hub(11), wg(21));

        assert_eq!(first.device, second.device);
        assert_ne!(first.signature, second.signature);
        assert_ne!(first.device, key(2).id());
    }

    #[test]
    fn test_a_proof_and_its_key_round_trip_through_json() {
        let listed = ListedDevice {
            host: HostNumber::new(24).unwrap(),
            wg_public_key: wg(20),
            proof: key(1).prove(hub(10), wg(20)),
        };
        let json = serde_json::to_string(&listed).unwrap();
        let read: ListedDevice = serde_json::from_str(&json).unwrap();
        assert_eq!(read, listed);
        assert_eq!(read.device(hub(10)), Some(key(1).id()));
        assert_eq!(read.device(hub(11)), None);

        let saved = serde_json::to_string(&key(1)).unwrap();
        assert_eq!(serde_json::from_str::<DeviceKey>(&saved).unwrap(), key(1));
        assert!(serde_json::from_str::<DeviceKey>("\"short\"").is_err());
    }

    #[test]
    fn test_debug_shows_neither_the_key_nor_the_id() {
        let key = key(1);
        let proof = key.prove(hub(10), wg(20));
        let shown = format!("{key:?} {key} {proof:?}");

        assert!(shown.contains(REDACTED));
        assert!(!shown.contains(&*key.expose_text()));
        assert!(!shown.contains(&key.id().to_text()));
        assert!(!shown.contains(&proof.signature.to_text()));
    }
}
