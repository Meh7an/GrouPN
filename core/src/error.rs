use shared::{DomainName, HostNumber, PeerName, StateError, ValidationError};

/// Why a config, key or certificate could not be generated.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not encode a config as JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    State(#[from] StateError),
    #[error(transparent)]
    Validation(#[from] ValidationError),
    #[error("peer {0} is listed twice")]
    DuplicatePeer(PeerName),
    #[error("host number {0} is used by two peers")]
    DuplicateHost(HostNumber),
    #[error("state.json has no keys for peer {0}")]
    MissingKeys(PeerName),
    #[error("the CDN is on, but state.json has no CDN keys for {0}")]
    MissingCdnKeys(DomainName),
    #[error("this device has no CDN exit")]
    CdnNotSetUp,
    #[error("the system random source failed: {0}")]
    Random(getrandom::Error),
    #[error("could not make the CDN certificate: {0}")]
    Certificate(String),
}
