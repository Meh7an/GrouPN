//! Why a call was refused, and why a message could not be read.

use std::num::NonZeroU16;

use shared::{
    Exit, PeerName, Profile, Protocol, RoutingRule, RuleError, ValidationError, api::ApiError,
};

/// Why the agent itself refused a call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentError {
    #[error("no profile is imported yet")]
    NoProfile,
    #[error("the call needs a connected tunnel")]
    NotConnected,
    /// The call needs the overlay, which this profile does not use.
    #[error("the {profile} profile does not reach the overlay")]
    LanUnavailable { profile: Profile },
    #[error("the server did not answer")]
    ServerUnreachable,
    /// A change is in progress (connecting, reconnecting or importing).
    #[error("a change is in progress; try again once it settles")]
    Busy,
    /// This device cannot use the exit route, such as the CDN before the server has it.
    #[error("the {exit} exit route is not available")]
    ExitUnavailable { exit: Exit },
    #[error("no list holds {rule}")]
    RuleNotFound { rule: RoutingRule },
    #[error("the file is not a bundle")]
    BundleNotRecognized,
    /// The bundle is for a phone; it belongs in the sing-box app there.
    #[error("the bundle is for the phone {name}")]
    BundleForPhone { name: PeerName },
    /// The agent failed; the details are in its log, never in the answer.
    #[error("the agent failed")]
    AgentFailure,
    /// The agent says what it could not do, in a sentence that is safe to show: a rules change
    /// the OS could not apply. It travels as `AgentFailure` with its `detail`, so an older reader
    /// sees a plain failure.
    #[error("{detail}")]
    ApplyFailed { detail: String },
    /// Another program holds a UDP port the tunnel needs. The agent stops nothing for it.
    #[error("UDP port {port} is held by {}", by.as_deref().unwrap_or("another program"))]
    PortInUse { port: u16, by: Option<String> },
    /// No announced service matches the peer, protocol and port.
    #[error("{peer} announces no {protocol} service on port {port}")]
    ServiceNotFound {
        peer: PeerName,
        protocol: Protocol,
        port: NonZeroU16,
    },
    /// No hub profile has this name or id (revision 23).
    #[error("no profile is called {profile}")]
    ProfileNotFound { profile: String },
    /// A profile cannot be connected or added beside the others, said in a sentence that is safe
    /// to show (revision 23).
    #[error("{detail}")]
    ProfileConflict { detail: String },
}

/// Why a call was refused: the `Error` message every unary response can hold.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The server companion refused it.
    #[error(transparent)]
    Server(#[from] ApiError),
    /// A value is not valid.
    #[error(transparent)]
    Invalid(#[from] ValidationError),
    /// A change to the rule lists is not allowed.
    #[error(transparent)]
    Rule(#[from] RuleError),
    /// The agent refused it.
    #[error(transparent)]
    Agent(#[from] AgentError),
}

/// Why a message from the other side could not be read into `shared` types.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MappingError {
    /// A message field the contract requires is unset, or a oneof holds a case this build does
    /// not know.
    #[error("{field} is missing")]
    Missing { field: &'static str },
    /// An enum field holds its `_UNSPECIFIED` value.
    #[error("{field} is unspecified")]
    Unspecified { field: &'static str },
    /// An enum field holds a value this build does not know.
    #[error("{field} has the unknown value {value}")]
    UnknownValue { field: &'static str, value: i32 },
    /// A number is outside the range its field allows.
    #[error("{field} is out of range: {value}")]
    OutOfRange { field: &'static str, value: u64 },
    /// A time has a fraction of a second; the contract carries whole seconds.
    #[error("{field} is not whole seconds")]
    FractionalSeconds { field: &'static str },
    /// A value failed `shared`'s validation.
    #[error("{field}: {source}")]
    Invalid {
        field: &'static str,
        source: ValidationError,
    },
    /// The rule lists hold the same rule twice.
    #[error(transparent)]
    Rule(RuleError),
}

impl MappingError {
    /// Returns the validation error when a value was refused.
    ///
    /// A refused value is usually one a person typed, such as a peer name in the add form, so
    /// the agent answers it as [`Error::Invalid`]. Every other mapping error is a malformed
    /// message, answered with `INVALID_ARGUMENT` (the `tonic::Status` conversion).
    pub fn validation(&self) -> Option<&ValidationError> {
        match self {
            Self::Invalid { source, .. } => Some(source),
            Self::Missing { .. }
            | Self::Unspecified { .. }
            | Self::UnknownValue { .. }
            | Self::OutOfRange { .. }
            | Self::FractionalSeconds { .. }
            | Self::Rule(_) => None,
        }
    }
}

impl From<MappingError> for tonic::Status {
    fn from(error: MappingError) -> Self {
        Self::invalid_argument(error.to_string())
    }
}
