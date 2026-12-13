//! REALITY's temporary certificate: one Ed25519 key for the server's life, and per connection a
//! certificate whose signature field is HMAC-SHA512 of that key under the client's auth key.

use std::sync::Arc;

use aws_lc_rs::{
    error::Unspecified,
    hmac,
    signature::{Ed25519KeyPair, KeyPair},
};
use rustls::{
    SignatureAlgorithm, SignatureScheme,
    pki_types::CertificateDer,
    server::{ClientHello, ResolvesServerCert},
    sign::{CertifiedKey, Signer, SigningKey},
};

use crate::auth::AUTH_KEY_LEN;

const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const GENERALIZED_TIME: u8 = 0x18;
const VERSION: u8 = 0xa0;
/// `id-Ed25519`, 1.3.101.112, as an encoded OID.
const ED25519_OID: &[u8] = &[0x06, 0x03, 0x2b, 0x65, 0x70];
/// Go's zero time, which Xray's template certificate leaves in both validity fields.
const ZERO_TIME: &[u8] = b"00010101000000Z";
const SIGNATURE_LEN: usize = 64;

/// The server's Ed25519 key and the certificate template around it.
#[derive(Debug)]
pub(crate) struct Identity {
    key_pair: Arc<Ed25519KeyPair>,
    template: Vec<u8>,
}

impl Identity {
    /// A fresh Ed25519 key.
    ///
    /// # Errors
    /// When aws-lc-rs cannot generate a key.
    pub(crate) fn generate() -> Result<Self, Unspecified> {
        let key_pair = Ed25519KeyPair::generate()?;
        let template = certificate(key_pair.public_key().as_ref(), &[0; SIGNATURE_LEN]);
        Ok(Self {
            key_pair: Arc::new(key_pair),
            template,
        })
    }

    /// The length of the TLS 1.3 Certificate message carrying our one certificate: header,
    /// empty context, list length, then the certificate's length, bytes and empty extensions.
    pub(crate) fn certificate_message_len(&self) -> usize {
        4 + 1 + 3 + 3 + self.template.len() + 2
    }

    /// The certificate and key one authenticated client gets.
    pub(crate) fn resolver(&self, auth_key: &[u8; AUTH_KEY_LEN]) -> Arc<dyn ResolvesServerCert> {
        let key = hmac::Key::new(hmac::HMAC_SHA512, auth_key);
        let tag = hmac::sign(&key, self.key_pair.public_key().as_ref());
        let mut der = self.template.clone();
        let signature_at = der.len() - SIGNATURE_LEN;
        der[signature_at..].copy_from_slice(tag.as_ref());
        let signing = Arc::new(RealityKey(Arc::clone(&self.key_pair)));
        Arc::new(Resolved(Arc::new(CertifiedKey::new(
            vec![CertificateDer::from(der)],
            signing,
        ))))
    }
}

#[derive(Debug)]
struct Resolved(Arc<CertifiedKey>);

impl ResolvesServerCert for Resolved {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

#[derive(Debug)]
struct RealityKey(Arc<Ed25519KeyPair>);

impl SigningKey for RealityKey {
    fn choose_scheme(&self, _offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        // REALITY clients check an Ed25519 CertificateVerify though Chrome's hello never
        // offers Ed25519, so the offer cannot decide.
        Some(Box::new(RealitySigner(Arc::clone(&self.0))))
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ED25519
    }
}

#[derive(Debug)]
struct RealitySigner(Arc<Ed25519KeyPair>);

impl Signer for RealitySigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        Ok(self.0.sign(message).as_ref().to_vec())
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ED25519
    }
}

fn wrap(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match content.len() {
        len @ 0..0x80 => out.push(len as u8),
        len @ 0x80..0x100 => out.extend([0x81, len as u8]),
        len => {
            out.push(0x82);
            out.extend((len as u16).to_be_bytes());
        }
    }
    out.extend_from_slice(content);
    out
}

fn bits(content: &[u8]) -> Vec<u8> {
    wrap(BIT_STRING, &[&[0], content].concat())
}

/// The shape of Xray's certificate: version 3, serial 0, empty names, zero validity, no
/// extensions, with `signature` in the signature field.
fn certificate(public_key: &[u8], signature: &[u8; SIGNATURE_LEN]) -> Vec<u8> {
    let algorithm = wrap(SEQUENCE, ED25519_OID);
    let name = wrap(SEQUENCE, &[]);
    let time = wrap(GENERALIZED_TIME, ZERO_TIME);
    let validity = wrap(SEQUENCE, &[time.clone(), time].concat());
    let key = wrap(SEQUENCE, &[algorithm.clone(), bits(public_key)].concat());
    let tbs = [
        wrap(VERSION, &wrap(INTEGER, &[2])),
        wrap(INTEGER, &[0]),
        algorithm.clone(),
        name.clone(),
        validity,
        name,
        key,
    ]
    .concat();
    let body = [wrap(SEQUENCE, &tbs), algorithm, bits(signature)].concat();
    wrap(SEQUENCE, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_certificate_ends_with_the_signature_field() {
        let der = certificate(&[9; 32], &[5; SIGNATURE_LEN]);
        assert_eq!(&der[der.len() - SIGNATURE_LEN..], &[5; SIGNATURE_LEN]);
        assert_eq!(der[der.len() - SIGNATURE_LEN - 1], 0);
        assert_eq!(der[1], 0x81);
        assert_eq!(usize::from(der[2]) + 3, der.len());
    }

    #[test]
    fn test_certificate_message_len_counts_the_template() {
        let identity = Identity::generate().unwrap();
        assert_eq!(
            identity.certificate_message_len(),
            13 + identity.template.len()
        );
    }
}
