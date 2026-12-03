//! REALITY's client side over the fork's hooks: Chrome's hello with our session id sealed into
//! it, and a server certificate checked against the secret we share with the server's REALITY
//! key. The verifier follows cfal/shoes v0.3.8 (MIT, see THIRD-PARTY.md).

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use aws_lc_rs::{constant_time, hmac, signature};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, Error,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{ActiveKeyExchange, SupportedKxGroup},
    pki_types::{CertificateDer, ServerName, UnixTime},
    reality::ClientHooks,
};
use zeroize::Zeroizing;

use crate::{
    der,
    hello::{
        self, Shape,
        session_id::{SessionIdFields, seal},
    },
    kx::{ChromeExchange, Shares, x25519},
    tls,
};

/// REALITY's version bytes: 1.8.0, as shoes and sing-box send.
const VERSION: [u8; 3] = [1, 8, 0];

/// What a REALITY connection checks the server with.
#[derive(Clone)]
pub(crate) struct RealitySettings {
    pub(crate) server_key: [u8; 32],
    pub(crate) short_id: [u8; 8],
    pub(crate) server_name: String,
}

impl fmt::Debug for RealitySettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealitySettings")
            .field("server_name", &self.server_name)
            .finish_non_exhaustive()
    }
}

/// Builds one REALITY connection: the hello is Chrome's page hello with our session id, and the
/// server's certificate must be bound to the secret we share with its REALITY key.
pub(crate) fn connection(settings: &RealitySettings) -> Result<ClientConnection, Error> {
    let provider = tls::provider();
    let verifier = RealityVerifier {
        context: Arc::default(),
        schemes: provider
            .signature_verification_algorithms
            .supported_schemes(),
    };
    let hooks = RealityHooks {
        settings: settings.clone(),
        shared: None,
        shares: None,
        context: Arc::clone(&verifier.context),
    };
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    // Chrome's page hello offers both, and REALITY's server picks neither.
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    // The server's temporary certificate is never compressed, though the hello offers brotli.
    config.cert_decompressors.clear();
    let name = server_name(&settings.server_name)?;
    ClientConnection::new_reality(Arc::new(config), name, Box::new(hooks))
}

/// A DNS name for SNI.
pub(crate) fn server_name(name: &str) -> Result<ServerName<'static>, Error> {
    ServerName::try_from(name.to_owned()).map_err(|_| Error::General("not a DNS name".into()))
}

/// What the hooks learn and the verifier checks, for one connection.
#[derive(Default)]
struct Context {
    auth_key: Option<Zeroizing<[u8; 32]>>,
    public_key: Option<[u8; der::ED25519_KEY_LEN]>,
}

struct RealityHooks {
    settings: RealitySettings,
    shared: Option<Zeroizing<[u8; 32]>>,
    shares: Option<Shares>,
    context: Arc<Mutex<Context>>,
}

impl fmt::Debug for RealityHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealityHooks").finish_non_exhaustive()
    }
}

fn failed(message: &'static str) -> Error {
    Error::General(message.into())
}

impl ClientHooks for RealityHooks {
    fn start_key_exchange(
        &mut self,
        group: &'static dyn SupportedKxGroup,
    ) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let exchange = ChromeExchange::start(group)?;
        self.shared = Some(x25519(exchange.auth_key(), &self.settings.server_key)?);
        self.shares = Some(exchange.shares());
        Ok(Box::new(exchange))
    }

    fn client_hello(&mut self, hello: Vec<u8>) -> Result<Vec<u8>, Error> {
        let shares = self
            .shares
            .as_ref()
            .ok_or_else(|| failed("no key exchange"))?;
        hello::encode(Shape::Page, &self.settings.server_name, &hello, shares)
    }

    fn session_id(&mut self, hello: &[u8]) -> Result<[u8; 32], Error> {
        let shared = self
            .shared
            .take()
            .ok_or_else(|| failed("no key exchange"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::FailedToGetCurrentTime)?;
        let fields = SessionIdFields {
            version: VERSION,
            unix_time: now.as_secs() as u32,
            short_id: self.settings.short_id,
        };
        let sealed = seal(&shared, hello, &fields).map_err(|_| failed("sealing failed"))?;
        lock(&self.context).auth_key = Some(Zeroizing::new(sealed.auth_key));
        Ok(sealed.session_id)
    }

    fn server_hello(&mut self, _client: &[u8], _server: &[u8]) -> Result<(), Error> {
        // Only the ML-DSA certificate check needs the hellos, and the server sends no ML-DSA key.
        Ok(())
    }
}

struct RealityVerifier {
    context: Arc<Mutex<Context>>,
    schemes: Vec<SignatureScheme>,
}

impl fmt::Debug for RealityVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealityVerifier").finish_non_exhaustive()
    }
}

fn lock(context: &Mutex<Context>) -> std::sync::MutexGuard<'_, Context> {
    context.lock().unwrap_or_else(PoisonError::into_inner)
}

fn not_reality() -> Error {
    Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)
}

/// The server's certificate is a REALITY one: its signature field is HMAC-SHA512 of its Ed25519
/// key under the auth key, so only the server that knows our REALITY key made it.
fn verify_certificate(der: &[u8], auth_key: &[u8; 32]) -> Option<[u8; der::ED25519_KEY_LEN]> {
    let certificate = der::reality_certificate(der)?;
    let key = hmac::Key::new(hmac::HMAC_SHA512, auth_key);
    let expected = hmac::sign(&key, certificate.public_key);
    constant_time::verify_slices_are_equal(expected.as_ref(), certificate.signature).ok()?;
    Some(*certificate.public_key)
}

impl ServerCertVerifier for RealityVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if !intermediates.is_empty() {
            return Err(not_reality());
        }
        let mut context = lock(&self.context);
        let auth_key = context.auth_key.take().ok_or_else(not_reality)?;
        context.public_key =
            Some(verify_certificate(end_entity, &auth_key).ok_or_else(not_reality)?);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(not_reality())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        _cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        // The certificate was bound to this key above, so only the key needs checking here.
        let public_key = lock(&self.context).public_key.ok_or_else(not_reality)?;
        if dss.scheme != SignatureScheme::ED25519 {
            return Err(not_reality());
        }
        signature::UnparsedPublicKey::new(&signature::ED25519, public_key)
            .verify(message, dss.signature())
            .map_err(|_| not_reality())?;
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::der::tests::certificate;

    #[test]
    fn test_verify_certificate_accepts_only_our_hmac() {
        let auth_key = [3; 32];
        let public_key = [9; 32];
        let key = hmac::Key::new(hmac::HMAC_SHA512, &auth_key);
        let tag = hmac::sign(&key, &public_key);
        let der = certificate(&public_key, tag.as_ref().try_into().unwrap());
        assert_eq!(verify_certificate(&der, &auth_key), Some(public_key));
        assert_eq!(verify_certificate(&der, &[4; 32]), None);
    }

    #[test]
    fn test_settings_debug_hides_the_key_and_short_id() {
        let settings = RealitySettings {
            server_key: [0xab; 32],
            short_id: [0xcd; 8],
            server_name: "www.microsoft.com".into(),
        };
        let text = format!("{settings:?}");
        assert!(text.contains("www.microsoft.com"));
        assert!(!text.contains("171") && !text.contains("ab, ab"));
    }
}
