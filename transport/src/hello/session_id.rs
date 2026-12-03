//! REALITY's authenticated session id: the client proves it knows the server's public key by
//! sealing a short id into the ClientHello's 32-byte legacy session id, with the whole hello
//! (session id zeroed) as associated data.

use std::{error::Error, fmt};

use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{AeadInOut, Nonce},
};
use hkdf::Hkdf;
use sha2::Sha256;

pub const SESSION_ID_LEN: usize = 32;

const HANDSHAKE_HEADER_LEN: usize = 4;
const RANDOM_OFFSET: usize = HANDSHAKE_HEADER_LEN + 2;
const RANDOM_LEN: usize = 32;
const SESSION_ID_LEN_OFFSET: usize = RANDOM_OFFSET + RANDOM_LEN;
const SESSION_ID_OFFSET: usize = SESSION_ID_LEN_OFFSET + 1;
const SALT_LEN: usize = 20;
const AUTH_KEY_INFO: &[u8] = b"REALITY";
const PLAINTEXT_LEN: usize = 16;

/// Why a session id could not be sealed.
#[derive(Debug, PartialEq, Eq)]
pub enum SealError {
    /// The bytes are not a ClientHello handshake message with a 32-byte session id.
    NotClientHello,
    /// AES-GCM refused the input.
    Encryption,
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotClientHello => write!(f, "not a ClientHello with a 32-byte session id"),
            Self::Encryption => write!(f, "AES-GCM failed"),
        }
    }
}

impl Error for SealError {}

/// The plaintext REALITY puts in the session id: client version, time and short id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionIdFields {
    pub version: [u8; 3],
    pub unix_time: u32,
    pub short_id: [u8; 8],
}

impl SessionIdFields {
    fn encode(&self) -> [u8; PLAINTEXT_LEN] {
        let mut plaintext = [0; PLAINTEXT_LEN];
        plaintext[..3].copy_from_slice(&self.version);
        plaintext[4..8].copy_from_slice(&self.unix_time.to_be_bytes());
        plaintext[8..].copy_from_slice(&self.short_id);
        plaintext
    }
}

/// A sealed session id, and the auth key the client later checks the server certificate with.
#[derive(Debug)]
pub struct Sealed {
    pub session_id: [u8; SESSION_ID_LEN],
    pub auth_key: [u8; 32],
}

/// Derive REALITY's auth key from the X25519 secret shared with the server's REALITY key.
pub fn auth_key(shared_secret: &[u8; 32], random: &[u8; RANDOM_LEN]) -> [u8; 32] {
    let mut key = [0; 32];
    // HKDF-SHA256 expands up to 255 * 32 bytes, so 32 bytes always fit.
    Hkdf::<Sha256>::new(Some(&random[..SALT_LEN]), shared_secret)
        .expand(AUTH_KEY_INFO, &mut key)
        .expect("32 bytes is within HKDF-SHA256's output limit");
    key
}

/// The client random of an encoded ClientHello handshake message.
///
/// # Errors
///
/// [`SealError::NotClientHello`] when `hello` is too short or has no 32-byte session id.
pub fn client_random(hello: &[u8]) -> Result<[u8; RANDOM_LEN], SealError> {
    check_layout(hello)?;
    let mut random = [0; RANDOM_LEN];
    random.copy_from_slice(&hello[RANDOM_OFFSET..SESSION_ID_LEN_OFFSET]);
    Ok(random)
}

/// Seal `fields` into the session id of `hello`, an encoded ClientHello handshake message
/// (with its 4-byte header, without a record header). The slot's current bytes are ignored.
///
/// # Errors
///
/// [`SealError::NotClientHello`] for a malformed hello, [`SealError::Encryption`] if AES-GCM
/// refuses the input.
pub fn seal(
    shared_secret: &[u8; 32],
    hello: &[u8],
    fields: &SessionIdFields,
) -> Result<Sealed, SealError> {
    let random = client_random(hello)?;
    let key = auth_key(shared_secret, &random);
    let mut aad = hello.to_vec();
    aad[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN].fill(0);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| SealError::Encryption)?;
    let nonce =
        <&Nonce<Aes256Gcm>>::try_from(&random[SALT_LEN..]).map_err(|_| SealError::Encryption)?;
    let mut text = fields.encode();
    let tag = cipher
        .encrypt_inout_detached(nonce, &aad, text.as_mut_slice().into())
        .map_err(|_| SealError::Encryption)?;
    let mut session_id = [0; SESSION_ID_LEN];
    session_id[..PLAINTEXT_LEN].copy_from_slice(&text);
    session_id[PLAINTEXT_LEN..].copy_from_slice(&tag);
    Ok(Sealed {
        session_id,
        auth_key: key,
    })
}

/// Write a sealed session id into its slot in `hello`.
///
/// # Errors
///
/// [`SealError::NotClientHello`] for a malformed hello.
#[cfg(test)]
pub fn write(hello: &mut [u8], session_id: &[u8; SESSION_ID_LEN]) -> Result<(), SealError> {
    check_layout(hello)?;
    hello[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN].copy_from_slice(session_id);
    Ok(())
}

fn check_layout(hello: &[u8]) -> Result<(), SealError> {
    const CLIENT_HELLO: u8 = 1;
    let long_enough = hello.len() >= SESSION_ID_OFFSET + SESSION_ID_LEN;
    if !long_enough
        || hello[0] != CLIENT_HELLO
        || usize::from(hello[SESSION_ID_LEN_OFFSET]) != SESSION_ID_LEN
    {
        return Err(SealError::NotClientHello);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: [u8; 32] = [7; 32];
    const FIELDS: SessionIdFields = SessionIdFields {
        version: [1, 8, 0],
        unix_time: 0x6929_0000,
        short_id: [0xa1, 0xb2, 0xc3, 0xd4, 0, 0, 0, 0],
    };

    fn hello() -> Vec<u8> {
        let mut hello = vec![1, 0, 0, 0x60, 3, 3];
        hello.extend((0..32).map(|i| i as u8));
        hello.push(32);
        hello.extend([0xee; 32]);
        hello.extend([0, 2, 0x13, 0x01, 1, 0, 0, 0]);
        hello
    }

    fn open(hello: &[u8], session_id: &[u8; 32]) -> Option<[u8; PLAINTEXT_LEN]> {
        let random = client_random(hello).ok()?;
        let key = auth_key(&SHARED, &random);
        let mut aad = hello.to_vec();
        aad[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN].fill(0);
        let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
        let nonce = <&Nonce<Aes256Gcm>>::try_from(&random[SALT_LEN..]).ok()?;
        let mut text = [0; PLAINTEXT_LEN];
        text.copy_from_slice(&session_id[..PLAINTEXT_LEN]);
        let tag = <&aes_gcm::Tag>::try_from(&session_id[PLAINTEXT_LEN..]).ok()?;
        cipher
            .decrypt_inout_detached(nonce, &aad, text.as_mut_slice().into(), tag)
            .ok()?;
        Some(text)
    }

    #[test]
    fn test_seal_server_view_opens_to_fields() {
        let mut hello = hello();
        let sealed = seal(&SHARED, &hello, &FIELDS).unwrap();
        write(&mut hello, &sealed.session_id).unwrap();
        let plaintext = open(&hello, &sealed.session_id).unwrap();
        assert_eq!(plaintext, FIELDS.encode());
        assert_eq!(&plaintext[..4], &[1, 8, 0, 0]);
        assert_eq!(&plaintext[4..8], &0x6929_0000_u32.to_be_bytes());
    }

    #[test]
    fn test_seal_ignores_slot_contents() {
        let mut other = hello();
        other[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN].fill(0);
        let a = seal(&SHARED, &hello(), &FIELDS).unwrap();
        let b = seal(&SHARED, &other, &FIELDS).unwrap();
        assert_eq!(a.session_id, b.session_id);
    }

    #[test]
    fn test_seal_changed_hello_fails_to_open() {
        let mut hello = hello();
        let sealed = seal(&SHARED, &hello, &FIELDS).unwrap();
        write(&mut hello, &sealed.session_id).unwrap();
        let last = hello.len() - 1;
        hello[last] ^= 1;
        assert!(open(&hello, &sealed.session_id).is_none());
    }

    #[test]
    fn test_seal_auth_key_matches_hkdf_of_random_prefix() {
        let hello = hello();
        let sealed = seal(&SHARED, &hello, &FIELDS).unwrap();
        let random = client_random(&hello).unwrap();
        assert_eq!(sealed.auth_key, auth_key(&SHARED, &random));
        let mut later = random;
        later[SALT_LEN] ^= 1;
        assert_eq!(auth_key(&SHARED, &later), sealed.auth_key);
    }

    #[test]
    fn test_seal_short_or_wrong_session_len_is_rejected() {
        let short = &hello()[..60];
        assert_eq!(
            seal(&SHARED, short, &FIELDS).unwrap_err(),
            SealError::NotClientHello
        );
        let mut wrong = hello();
        wrong[SESSION_ID_LEN_OFFSET] = 16;
        assert_eq!(
            seal(&SHARED, &wrong, &FIELDS).unwrap_err(),
            SealError::NotClientHello
        );
    }
}
