//! Chrome's key exchange for one connection, with private keys we hold: the X25519MLKEM768 share
//! plus a standalone X25519 share with its own key, as Chrome sends. REALITY derives its auth
//! secret from the standalone key. Adapted from cfal/shoes v0.3.8 (MIT, see THIRD-PARTY.md),
//! `src/reality/reality_rustls_adapter.rs`.

use std::fmt;

use aws_lc_rs::{agreement, kem};
use rustls::{
    Error, NamedGroup, PeerMisbehaved,
    crypto::{ActiveKeyExchange, SharedSecret, SupportedKxGroup},
};
use zeroize::Zeroizing;

use crate::random;

pub(crate) const X25519_LEN: usize = 32;
const MLKEM768_CIPHERTEXT_LEN: usize = 1088;

/// A private X25519 key, its public key, and what it agreed.
pub(crate) struct KeyPair {
    pub(crate) private: Zeroizing<[u8; X25519_LEN]>,
    pub(crate) public: [u8; X25519_LEN],
}

impl KeyPair {
    /// Draws a new X25519 key pair.
    pub(crate) fn generate() -> Result<Self, Error> {
        let mut private = Zeroizing::new([0; X25519_LEN]);
        random::fill(private.as_mut());
        let key = agreement::PrivateKey::from_private_key(&agreement::X25519, private.as_ref())
            .map_err(|_| failed())?;
        let public = key.compute_public_key().map_err(|_| failed())?;
        Ok(Self {
            private,
            public: public.as_ref().try_into().map_err(|_| failed())?,
        })
    }
}

/// X25519 between one of our private keys and a peer's public key.
pub(crate) fn x25519(
    private: &[u8; X25519_LEN],
    peer: &[u8; X25519_LEN],
) -> Result<Zeroizing<[u8; X25519_LEN]>, Error> {
    let key = agreement::PrivateKey::from_private_key(&agreement::X25519, private)
        .map_err(|_| failed())?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, peer);
    let mut shared = Zeroizing::new([0; X25519_LEN]);
    agreement::agree(&key, peer, failed(), |secret| {
        shared.copy_from_slice(secret);
        Ok(())
    })?;
    Ok(shared)
}

fn failed() -> Error {
    Error::General("key exchange failed".into())
}

/// The two public key shares a Chrome hello carries, in Chrome's order.
pub(crate) struct Shares {
    pub(crate) hybrid: Vec<u8>,
    pub(crate) x25519: [u8; X25519_LEN],
}

/// Chrome's exchange for one connection.
pub(crate) struct ChromeExchange {
    group: NamedGroup,
    x25519: KeyPair,
    mlkem: Option<kem::DecapsulationKey>,
    /// The classical share Chrome sends beside the hybrid one, with its own key.
    classic: Option<KeyPair>,
    public: Vec<u8>,
}

impl fmt::Debug for ChromeExchange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChromeExchange")
            .field("group", &self.group)
            .finish_non_exhaustive()
    }
}

impl ChromeExchange {
    /// Starts the exchange for `group`, which rustls picked from [`crate::tls::provider`].
    pub(crate) fn start(group: &'static dyn SupportedKxGroup) -> Result<Self, Error> {
        let name = group.name();
        let hybrid = match name {
            NamedGroup::X25519MLKEM768 => true,
            NamedGroup::X25519 => false,
            _ => return Err(failed()),
        };
        let x25519 = KeyPair::generate()?;
        let (mlkem, mut public) = if hybrid {
            let key = kem::DecapsulationKey::generate(&kem::ML_KEM_768).map_err(|_| failed())?;
            let encapsulation = key
                .encapsulation_key()
                .and_then(|key| key.key_bytes())
                .map_err(|_| failed())?;
            (Some(key), encapsulation.as_ref().to_vec())
        } else {
            (None, Vec::new())
        };
        public.extend_from_slice(&x25519.public);
        let classic = if hybrid {
            Some(KeyPair::generate()?)
        } else {
            None
        };
        Ok(Self {
            group: name,
            x25519,
            mlkem,
            classic,
            public,
        })
    }

    /// The private key REALITY agrees its auth secret with: the standalone X25519 key.
    pub(crate) fn auth_key(&self) -> &[u8; X25519_LEN] {
        match &self.classic {
            Some(classic) => &classic.private,
            None => &self.x25519.private,
        }
    }

    /// The public shares for the Chrome hello.
    pub(crate) fn shares(&self) -> Shares {
        Shares {
            hybrid: self.public.clone(),
            x25519: self
                .classic
                .as_ref()
                .map_or(self.x25519.public, |classic| classic.public),
        }
    }
}

impl ActiveKeyExchange for ChromeExchange {
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let invalid = || Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare);
        let (ciphertext, x25519_peer) = match &self.mlkem {
            Some(_) => {
                if peer.len() != MLKEM768_CIPHERTEXT_LEN + X25519_LEN {
                    return Err(invalid());
                }
                peer.split_at(MLKEM768_CIPHERTEXT_LEN)
            }
            None => (&[][..], peer),
        };
        let x25519_peer: &[u8; X25519_LEN] = x25519_peer.try_into().map_err(|_| invalid())?;
        let classical = x25519(&self.x25519.private, x25519_peer)?;
        let mut shared = Zeroizing::new(Vec::with_capacity(64));
        if let Some(mlkem) = &self.mlkem {
            let secret = mlkem
                .decapsulate(kem::Ciphertext::from(ciphertext))
                .map_err(|_| failed())?;
            shared.extend_from_slice(secret.as_ref());
        }
        shared.extend_from_slice(classical.as_ref());
        Ok(SharedSecret::from(shared.as_slice()))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn group(&self) -> NamedGroup {
        self.group
    }

    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        self.classic
            .as_ref()
            .map(|classic| (NamedGroup::X25519, classic.public.as_slice()))
    }

    fn complete_hybrid_component(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let classic = self.classic.as_ref().ok_or_else(failed)?;
        let peer = peer
            .try_into()
            .map_err(|_| Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;
        let shared = x25519(&classic.private, peer)?;
        Ok(SharedSecret::from(shared.as_slice()))
    }
}
