//! The state file encrypted (v0.3 M7.3), for an iPhone, whose backups may take the file along: iOS
//! only promises to leave the Keychain's items of this device out of them, so the key lies there.
//!
//! The file is a line with the format and the key's id, a random nonce, and the JSON that every
//! other system saves, encrypted with XChaCha20-Poly1305. The line is authenticated with it.

use std::fmt;

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, Payload},
};

/// The first word of a sealed file.
const FORMAT: &str = "groupn-sealed-state/1";

const ID_LEN: usize = 16;
const SECRET_LEN: usize = 32;
const NONCE_LEN: usize = 24;

/// How many random bytes a key is: its id, which the file names, then the secret.
pub const KEY_LEN: usize = ID_LEN + SECRET_LEN;

/// Why a sealed file was not opened. Nothing was changed then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    #[error("the key is not {KEY_LEN} bytes long")]
    KeyLength,
    #[error("the state was saved with another key")]
    OtherKey,
    #[error("the saved state is damaged")]
    Damaged,
    #[error("the saved state could not be encrypted")]
    NotSealed,
}

/// The key the state file is sealed with; `Debug` does not show it, and it is wiped when dropped.
#[derive(Clone)]
pub struct Seal {
    /// The file's first line, without the line's end.
    header: String,
    cipher: XChaCha20Poly1305,
}

impl fmt::Debug for Seal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Seal([redacted])")
    }
}

impl Seal {
    /// Takes a key of [`KEY_LEN`] random bytes.
    ///
    /// # Errors
    /// [`SealError::KeyLength`] for any other length.
    pub fn new(key: &[u8]) -> Result<Self, SealError> {
        if key.len() != KEY_LEN {
            return Err(SealError::KeyLength);
        }
        let (id, secret) = key.split_at(ID_LEN);
        let id: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(Self {
            header: format!("{FORMAT} {id}"),
            cipher: XChaCha20Poly1305::new_from_slice(secret).map_err(|_| SealError::KeyLength)?,
        })
    }

    /// The file for `text`, with a nonce of its own.
    ///
    /// # Errors
    /// [`SealError::NotSealed`] when the cipher refuses.
    pub(crate) fn seal(&self, text: &[u8]) -> Result<Vec<u8>, SealError> {
        let nonce = XNonce::generate();
        let sealed = self
            .cipher
            .encrypt(&nonce, self.payload(text))
            .map_err(|_| SealError::NotSealed)?;
        Ok([self.header.as_bytes(), b"\n", nonce.as_slice(), &sealed].concat())
    }

    /// The text in `file`.
    ///
    /// # Errors
    /// [`SealError::OtherKey`] for a file that names another key, and [`SealError::Damaged`] for
    /// one that is not whole or not of this format.
    pub(crate) fn open(&self, file: &[u8]) -> Result<Vec<u8>, SealError> {
        let end = file.iter().position(|byte| *byte == b'\n');
        let (header, rest) = file.split_at(end.ok_or(SealError::Damaged)?);
        if header != self.header.as_bytes() {
            let known = header.starts_with(FORMAT.as_bytes()) && header.len() == self.header.len();
            return Err(if known {
                SealError::OtherKey
            } else {
                SealError::Damaged
            });
        }
        let (nonce, sealed) = rest[1..]
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(SealError::Damaged)?;
        self.cipher
            .decrypt(&XNonce::from(*nonce), self.payload(sealed))
            .map_err(|_| SealError::Damaged)
    }

    fn payload<'a>(&'a self, msg: &'a [u8]) -> Payload<'a, 'a> {
        Payload {
            msg,
            aad: self.header.as_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = b"{\"wg_private_key\":\"secret\"}";

    fn seal(byte: u8) -> Seal {
        Seal::new(&[byte; KEY_LEN]).unwrap()
    }

    #[test]
    fn test_a_sealed_file_opens_with_its_key_and_shows_nothing() {
        let file = seal(7).seal(TEXT).unwrap();

        assert_eq!(seal(7).open(&file).unwrap(), TEXT);
        assert!(!file.windows(6).any(|part| part == b"secret"));
        assert_ne!(
            file,
            seal(7).seal(TEXT).unwrap(),
            "each save has its own nonce"
        );
        assert_eq!(format!("{:?}", seal(7)), "Seal([redacted])");
    }

    #[test]
    fn test_another_key_is_told_from_a_damaged_file() {
        let file = seal(7).seal(TEXT).unwrap();
        assert_eq!(seal(8).open(&file), Err(SealError::OtherKey));

        let mut same_id = [7; KEY_LEN];
        same_id[KEY_LEN - 1] = 8;
        let wrong_secret = Seal::new(&same_id).unwrap();
        assert_eq!(wrong_secret.open(&file), Err(SealError::Damaged));

        for position in [file.len() - 1, file.len() / 2, FORMAT.len() + 40] {
            let mut damaged = file.clone();
            damaged[position] ^= 1;
            assert_eq!(seal(7).open(&damaged), Err(SealError::Damaged));
        }
        for length in [0, 10, FORMAT.len() + 34, FORMAT.len() + 40, file.len() - 1] {
            assert_eq!(seal(7).open(&file[..length]), Err(SealError::Damaged));
        }
        assert_eq!(seal(7).open(b"{ not sealed\n}"), Err(SealError::Damaged));
    }

    #[test]
    fn test_a_key_of_another_length_is_refused() {
        assert_eq!(Seal::new(&[7; 32]).unwrap_err(), SealError::KeyLength);
    }
}
