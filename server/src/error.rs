use shared::api::ApiError;

use crate::{db::DbError, host::HostError, render::Mismatch};

/// Why a companion operation did not complete. No variant carries a key or a stored value.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The request was refused; the API answers it as it is.
    #[error(transparent)]
    Refused(#[from] ApiError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("cannot render the server files: {0}")]
    Render(#[from] overlay_core::Error),
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("the database holds no server keys or settings; run the import first")]
    NotImported,
    #[error("the rendering has no {0}")]
    NotRendered(&'static str),
    #[error("{0} has no installed path on the hub")]
    NotInstallable(String),
    /// The installed server files are not what the database renders: something other than
    /// the companion changed them, or its last apply failed. No change is made until they
    /// match again (Mehran, 2026-12-04).
    #[error("the installed server files differ from the database's rendering: {0:?}")]
    Drift(Vec<Mismatch>),
    /// The engine marker holds something else than `hub` or `sing-box`. `preview` is the start
    /// of what it holds, cut short, so a wrong file never lands whole in a log.
    #[error(
        "{} must hold `hub` or `sing-box` and a newline, not {preview:?}",
        crate::engine::ENGINE_MARKER
    )]
    EngineMarker { preview: String },
    /// The interface marker holds something else than one interface name and a newline.
    #[error(
        "{} must hold one interface name and a newline, not {preview:?}",
        crate::link::INTERFACE_MARKER
    )]
    InterfaceMarker { preview: String },
    #[error("the system random source failed")]
    Random,
}

impl Error {
    /// The answer for the caller: a refusal as it is, anything else as [`ApiError::Internal`],
    /// whose details stay in the server's log.
    pub fn api_error(&self) -> ApiError {
        match self {
            Self::Refused(refusal) => refusal.clone(),
            _ => ApiError::Internal,
        }
    }
}

impl From<diesel::result::Error> for Error {
    fn from(error: diesel::result::Error) -> Self {
        Self::Db(DbError::Query(error))
    }
}
