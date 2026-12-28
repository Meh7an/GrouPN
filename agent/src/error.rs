use contract::PlaceRefusal;
use shared::{Exit, ProfileConflict};

use crate::parts::{BackendError, PlaceError};

/// Why the agent refused a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("no profile is imported yet")]
    NoProfile,
    /// This device cannot use the exit, such as the CDN before the server has it.
    #[error("the {exit} exit route is not available")]
    ExitUnavailable { exit: Exit },
    /// Another program holds a port the tunnel needs. Nothing is stopped on its behalf.
    #[error("UDP port {port} is held by {}", by.as_deref().unwrap_or("another program"))]
    PortInUse { port: u16, by: Option<String> },
    /// WireGuard or the router refused; the details are in the agent's log.
    #[error("bringing the tunnel up failed: {0}")]
    Backend(#[from] BackendError),
    /// A change of the rules could not be applied, so the agent kept the rules it had. The
    /// platform's own words say why; `restore_failure` says why putting the old rules back
    /// failed too, when it did.
    #[error("{}", refusal_text(.cause, .restore_failure))]
    RulesNotApplied {
        cause: String,
        restore_failure: Option<String>,
    },
    /// A process was not placed in an application group, for a reason the caller can act on.
    #[error("{0}")]
    Placement(PlaceRefusal),
    /// No hub profile has this id or name (v0.3 M2.1).
    #[error("no profile is called {0}")]
    UnknownProfile(String),
    /// A profile cannot be connected or added next to the others (v0.3 M2.1).
    #[error("{0}")]
    Conflict(#[from] ProfileConflict),
    /// This device holds one hub at a time, as Android does until several reach it (v0.3 M2.4).
    #[error("this device connects one profile at a time")]
    OneProfileOnly,
    /// The agent only keeps the state now ([`Settings::resting`](crate::Settings::resting)).
    #[error("the VPN is off, so nothing can connect")]
    Resting,
    /// The agent stopped while the request waited.
    #[error("the agent has stopped")]
    Stopped,
}

/// The sentence a refused rules change is shown as.
fn refusal_text(cause: &str, restore_failure: &Option<String>) -> String {
    match restore_failure {
        None => format!("could not apply the rules: {cause}; the previous rules are back"),
        Some(second) => format!(
            "could not apply the rules: {cause}; putting the previous rules back failed too: \
             {second}"
        ),
    }
}

impl Error {
    /// The refusal of a rules change, with the platform's words for `cause`.
    pub(crate) fn not_applied(cause: &Self, restore: Result<(), Self>) -> Self {
        Self::RulesNotApplied {
            cause: cause.platform_words(),
            restore_failure: restore.err().map(|error| error.platform_words()),
        }
    }

    /// What went wrong without the "bringing the tunnel up failed" of a [`Backend`](Self::Backend)
    /// error, which is about the tunnel and misleads for a rules change.
    fn platform_words(&self) -> String {
        match self {
            Self::Backend(error) => error.to_string(),
            other => other.to_string(),
        }
    }
}

impl From<PlaceError> for Error {
    fn from(error: PlaceError) -> Self {
        match error {
            PlaceError::UnknownCaller => Self::Placement(PlaceRefusal::UnknownCaller),
            PlaceError::Failed(error) => Self::Backend(error),
        }
    }
}
