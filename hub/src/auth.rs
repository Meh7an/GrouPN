//! REALITY's client authentication: the ClientHello's session id is AES-GCM sealed under a key
//! agreed between the client's X25519 share and the server's REALITY key, and carries the
//! client's version, time and short id. The check keeps no state, as Xray's and sing-box's do:
//! a replayed hello passes it again, and its handshake fails at the client's Finished.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    agreement::{self, PrivateKey, UnparsedPublicKey, X25519},
    constant_time, error, hkdf,
};

use crate::hello::{self, RANDOM_LEN, SESSION_ID_LEN, SESSION_ID_OFFSET};

const SALT_LEN: usize = 20;
const AUTH_KEY_INFO: &[u8] = b"REALITY";
const PLAINTEXT_LEN: usize = 16;
pub(crate) const SHORT_ID_LEN: usize = 8;
pub(crate) const AUTH_KEY_LEN: usize = 32;

/// Why a ClientHello is not an authenticated REALITY client. Every one of them is relayed to
/// the target unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Rejection {
    #[error("not a ClientHello")]
    NotClientHello,
    #[error("no TLS 1.3")]
    NoTls13,
    #[error("another server name")]
    ServerName,
    #[error("no X25519 key share")]
    NoX25519Share,
    #[error("a key share that cannot be agreed with")]
    KeyAgreement,
    #[error("a session id not sealed for this server")]
    Seal,
    #[error("an unknown short id")]
    ShortId,
    #[error("a clock outside the time limit")]
    Time,
}

/// An authenticated client: the key its certificate is made with.
pub(crate) struct Authenticated {
    pub(crate) auth_key: [u8; AUTH_KEY_LEN],
}

impl std::fmt::Debug for Authenticated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authenticated").finish_non_exhaustive()
    }
}

/// The server's REALITY secrets and the clients it accepts.
pub(crate) struct Keys {
    private_key: PrivateKey,
    short_ids: Vec<[u8; SHORT_ID_LEN]>,
    server_name: String,
    max_time_difference: Option<Duration>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys")
            .field("server_name", &self.server_name)
            .field("max_time_difference", &self.max_time_difference)
            .finish_non_exhaustive()
    }
}

impl Keys {
    /// Keys from the raw X25519 private key, as `sing-box generate reality-keypair` makes it.
    /// `max_time_difference` of `None` accepts any time, as sing-box does by default.
    ///
    /// # Errors
    /// When the private key is not a valid X25519 key.
    pub(crate) fn new(
        private_key: &[u8; 32],
        short_ids: Vec<[u8; SHORT_ID_LEN]>,
        server_name: String,
        max_time_difference: Option<Duration>,
    ) -> Result<Self, error::KeyRejected> {
        Ok(Self {
            private_key: PrivateKey::from_private_key(&X25519, private_key)?,
            short_ids,
            server_name,
            max_time_difference,
        })
    }

    /// Authenticates `message`, an encoded ClientHello handshake message, at time `now`.
    ///
    /// # Errors
    /// The first check the hello failed.
    pub(crate) fn authenticate(
        &self,
        message: &[u8],
        now: SystemTime,
    ) -> Result<Authenticated, Rejection> {
        let hello = hello::parse(message).ok_or(Rejection::NotClientHello)?;
        if !hello.offers_tls13 {
            return Err(Rejection::NoTls13);
        }
        let named = hello
            .server_name
            .is_some_and(|name| self.server_name.as_bytes().eq_ignore_ascii_case(name));
        if !named {
            return Err(Rejection::ServerName);
        }
        let share = hello.x25519_share.ok_or(Rejection::NoX25519Share)?;
        let auth_key = self.auth_key(share, hello.random)?;
        let plaintext = open(&auth_key, hello.random, hello.session_id, message)?;
        let short_id = &plaintext[PLAINTEXT_LEN - SHORT_ID_LEN..];
        let known = self
            .short_ids
            .iter()
            .any(|id| constant_time::verify_slices_are_equal(id, short_id).is_ok());
        if !known {
            return Err(Rejection::ShortId);
        }
        if let Some(max) = self.max_time_difference {
            let unix_time =
                u32::from_be_bytes([plaintext[4], plaintext[5], plaintext[6], plaintext[7]]);
            let sent = UNIX_EPOCH + Duration::from_secs(u64::from(unix_time));
            let difference = now
                .duration_since(sent)
                .unwrap_or_else(|ahead| ahead.duration());
            if difference > max {
                return Err(Rejection::Time);
            }
        }
        Ok(Authenticated { auth_key })
    }

    fn auth_key(
        &self,
        share: &[u8; 32],
        random: &[u8; RANDOM_LEN],
    ) -> Result<[u8; AUTH_KEY_LEN], Rejection> {
        let peer = UnparsedPublicKey::new(&X25519, share);
        agreement::agree(&self.private_key, peer, Rejection::KeyAgreement, |shared| {
            let mut key = [0; AUTH_KEY_LEN];
            hkdf::Salt::new(hkdf::HKDF_SHA256, &random[..SALT_LEN])
                .extract(shared)
                .expand(&[AUTH_KEY_INFO], hkdf::HKDF_SHA256)
                .and_then(|okm| okm.fill(&mut key))
                .map_err(|_| Rejection::KeyAgreement)?;
            Ok(key)
        })
    }
}

/// Opens the sealed session id; the associated data is the whole hello with the id zeroed.
fn open(
    auth_key: &[u8; AUTH_KEY_LEN],
    random: &[u8; RANDOM_LEN],
    session_id: &[u8; SESSION_ID_LEN],
    message: &[u8],
) -> Result<[u8; PLAINTEXT_LEN], Rejection> {
    let key = UnboundKey::new(&AES_256_GCM, auth_key).map_err(|_| Rejection::Seal)?;
    let nonce: [u8; NONCE_LEN] = random[SALT_LEN..].try_into().map_err(|_| Rejection::Seal)?;
    let mut aad = message.to_vec();
    aad[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN].fill(0);
    let mut sealed = *session_id;
    let opened = LessSafeKey::new(key)
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&aad[..]),
            &mut sealed,
        )
        .map_err(|_| Rejection::Seal)?;
    opened.try_into().map_err(|_| Rejection::Seal)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER_KEY: [u8; 32] = [3; 32];
    const CLIENT_KEY: [u8; 32] = [9; 32];
    const SHORT_ID: [u8; SHORT_ID_LEN] = [0xab, 0xcd, 0, 0, 0, 0, 0, 0];
    const NAME: &str = "www.example.com";
    const NOW: u32 = 0x6950_0000;

    fn public(private: &[u8; 32]) -> [u8; 32] {
        PrivateKey::from_private_key(&X25519, private)
            .unwrap()
            .compute_public_key()
            .unwrap()
            .as_ref()
            .try_into()
            .unwrap()
    }

    fn extension(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend((body.len() as u16).to_be_bytes());
        out.extend(body);
        out
    }

    /// A ClientHello sealed as a REALITY client seals it, under `server_public`.
    fn sealed_hello(server_public: &[u8; 32], short_id: [u8; 8], unix_time: u32) -> Vec<u8> {
        let name = [&[0, 18, 0, 0, 15][..], NAME.as_bytes()].concat();
        let share = [&[0, 36, 0, 0x1d, 0, 32][..], &public(&CLIENT_KEY)].concat();
        let extensions = [
            extension(0x0000, &name),
            extension(0x002b, &[2, 3, 4]),
            extension(0x0033, &share),
        ]
        .concat();
        let mut body = vec![3, 3];
        body.extend([0x42; RANDOM_LEN]);
        body.push(SESSION_ID_LEN as u8);
        body.extend([0; SESSION_ID_LEN]);
        body.extend([0, 2, 0x13, 0x01, 1, 0]);
        body.extend((extensions.len() as u16).to_be_bytes());
        body.extend(extensions);
        let mut hello = vec![1];
        hello.extend(&(body.len() as u32).to_be_bytes()[1..]);
        hello.extend(body);

        let client = PrivateKey::from_private_key(&X25519, &CLIENT_KEY).unwrap();
        let random: [u8; RANDOM_LEN] = [0x42; RANDOM_LEN];
        let peer = UnparsedPublicKey::new(&X25519, server_public);
        let key = agreement::agree(&client, peer, (), |shared| {
            let mut key = [0; AUTH_KEY_LEN];
            hkdf::Salt::new(hkdf::HKDF_SHA256, &random[..SALT_LEN])
                .extract(shared)
                .expand(&[AUTH_KEY_INFO], hkdf::HKDF_SHA256)
                .unwrap()
                .fill(&mut key)
                .unwrap();
            Ok(key)
        })
        .unwrap();
        let mut plaintext = [0; PLAINTEXT_LEN];
        plaintext[..3].copy_from_slice(&[1, 8, 0]);
        plaintext[4..8].copy_from_slice(&unix_time.to_be_bytes());
        plaintext[8..].copy_from_slice(&short_id);
        let nonce: [u8; NONCE_LEN] = random[SALT_LEN..].try_into().unwrap();
        let sealing = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap());
        let tag = sealing
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&hello[..]),
                &mut plaintext,
            )
            .unwrap();
        hello[SESSION_ID_OFFSET..SESSION_ID_OFFSET + PLAINTEXT_LEN].copy_from_slice(&plaintext);
        hello[SESSION_ID_OFFSET + PLAINTEXT_LEN..SESSION_ID_OFFSET + SESSION_ID_LEN]
            .copy_from_slice(tag.as_ref());
        hello
    }

    fn keys(limit: Option<Duration>) -> Keys {
        Keys::new(&SERVER_KEY, vec![SHORT_ID], NAME.to_string(), limit).unwrap()
    }

    fn at(unix_time: u32) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(u64::from(unix_time))
    }

    #[test]
    fn test_authenticate_opens_a_sealed_hello_and_again_when_replayed() {
        let hello = sealed_hello(&public(&SERVER_KEY), SHORT_ID, NOW);
        assert!(keys(None).authenticate(&hello, at(NOW)).is_ok());
        assert!(keys(None).authenticate(&hello, at(NOW + 3600)).is_ok());
    }

    #[test]
    fn test_authenticate_rejects_another_key_short_id_or_name() {
        let other_key = sealed_hello(&public(&[4; 32]), SHORT_ID, NOW);
        assert_eq!(
            keys(None).authenticate(&other_key, at(NOW)).unwrap_err(),
            Rejection::Seal
        );
        let other_id = sealed_hello(&public(&SERVER_KEY), [1; 8], NOW);
        assert_eq!(
            keys(None).authenticate(&other_id, at(NOW)).unwrap_err(),
            Rejection::ShortId
        );
        let hello = sealed_hello(&public(&SERVER_KEY), SHORT_ID, NOW);
        let other_name = Keys::new(&SERVER_KEY, vec![SHORT_ID], "a.b".into(), None).unwrap();
        assert_eq!(
            other_name.authenticate(&hello, at(NOW)).unwrap_err(),
            Rejection::ServerName
        );
    }

    #[test]
    fn test_authenticate_checks_time_only_with_a_limit() {
        let stale = sealed_hello(&public(&SERVER_KEY), SHORT_ID, NOW - 600);
        let limit = Some(Duration::from_secs(60));
        assert!(keys(None).authenticate(&stale, at(NOW)).is_ok());
        assert_eq!(
            keys(limit).authenticate(&stale, at(NOW)).unwrap_err(),
            Rejection::Time
        );
        let ahead = sealed_hello(&public(&SERVER_KEY), SHORT_ID, NOW + 30);
        assert!(keys(limit).authenticate(&ahead, at(NOW)).is_ok());
    }

    #[test]
    fn test_authenticate_rejects_a_flipped_byte_anywhere_in_the_hello() {
        let hello = sealed_hello(&public(&SERVER_KEY), SHORT_ID, NOW);
        let mut flipped = hello.clone();
        let at_random = 4 + 2 + 3;
        flipped[at_random] ^= 1;
        assert!(keys(None).authenticate(&flipped, at(NOW)).is_err());
        let mut flipped = hello;
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(keys(None).authenticate(&flipped, at(NOW)).is_err());
    }

    #[test]
    fn test_keys_debug_shows_no_secret() {
        let debug = format!("{:?}", keys(None));
        assert!(debug.contains(NAME));
        assert!(
            !debug.contains("private_key") && !debug.contains("short_ids"),
            "{debug}"
        );
    }
}
