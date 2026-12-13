//! The CDN origin's TLS: the self-signed certificate and key the hub reads from the paths in its
//! config, as sing-box reads them for `cdn-in`, and the rustls server configuration built from
//! them. Cloudflare connects to the origin without verifying the certificate, so it is the same
//! for every name. The WebSocket and VLESS above it are `transport`'s and [`crate::server`]'s.

use std::{fs, net::SocketAddr, path::Path, sync::Arc};

use rustls::{
    ServerConfig,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use shared::hub::HubCdn;

use crate::server::Error;

/// The CDN origin as one config gives it: where it listens, the secret path and the TLS server
/// configuration, which a reload replaces whole.
pub(crate) struct Origin {
    pub(crate) listen: SocketAddr,
    pub(crate) path: String,
    pub(crate) tls: Arc<ServerConfig>,
}

impl std::fmt::Debug for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Origin")
            .field("listen", &self.listen)
            .finish_non_exhaustive()
    }
}

impl Origin {
    /// Reads the certificate and key files and builds the TLS configuration: TLS 1.3, and 1.2
    /// when the vendored rustls is built with its `tls12` feature, HTTP/1.1 only.
    ///
    /// # Errors
    /// [`Error::Config`] for port 0, [`Error::CdnFile`] for a file that cannot be read,
    /// [`Error::CdnPem`] for one with no usable PEM, [`Error::Tls`] when rustls refuses the pair.
    /// No error holds the key or the path.
    pub(crate) fn load(cdn: &HubCdn) -> Result<Self, Error> {
        if cdn.listen.port() == 0 {
            return Err(Error::Config("the CDN origin has no port"));
        }
        let certificate = read(&cdn.certificate, "certificate")?;
        let key = read(&cdn.key, "key")?;
        let chain = CertificateDer::pem_slice_iter(&certificate)
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .filter(|chain| !chain.is_empty())
            .ok_or(Error::CdnPem("certificate"))?;
        let key = PrivateKeyDer::from_pem_slice(&key).map_err(|_| Error::CdnPem("key"))?;
        let provider = Arc::new(aws_lc_rs::default_provider());
        let mut tls = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            listen: cdn.listen,
            path: cdn.path.as_str().to_owned(),
            tls: Arc::new(tls),
        })
    }
}

fn read(path: &Path, what: &'static str) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|source| Error::CdnFile { what, source })
}
