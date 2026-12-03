use std::io;

use shared::ExitFailure;

/// Why a connection through the exit could not be made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Nothing was connected yet, or [`crate::Client::disconnect`] was called since.
    #[error("no exit is connected")]
    NotConnected,
    /// The exit did not answer within the dial timeout.
    #[error("the exit did not answer in time")]
    Timeout,
    /// The TCP connection to the exit failed.
    #[error("connecting to the exit failed")]
    Connect(#[source] io::Error),
    /// The TLS or REALITY handshake failed.
    #[error("the TLS handshake failed")]
    Tls(#[source] rustls::Error),
    /// The CDN edge or the server refused the WebSocket.
    #[error("the WebSocket was refused: {0}")]
    WebSocket(String),
    /// Reading from or writing to the exit failed.
    #[error("the exit's connection failed")]
    Io(#[source] io::Error),
    /// A target's domain is longer than a VLESS request can carry.
    #[error("the target domain is longer than 255 bytes")]
    TargetTooLong,
    /// A target's domain is empty.
    #[error("the target domain is empty")]
    TargetEmpty,
}

impl Error {
    /// The agent's health category for this failure.
    pub fn failure(&self) -> ExitFailure {
        match self {
            Self::Timeout => ExitFailure::Timeout,
            Self::Connect(error) => match error.kind() {
                io::ErrorKind::ConnectionRefused => ExitFailure::Refused,
                io::ErrorKind::TimedOut => ExitFailure::Timeout,
                _ => ExitFailure::Other,
            },
            Self::Tls(_) => ExitFailure::Tls,
            Self::NotConnected
            | Self::WebSocket(_)
            | Self::Io(_)
            | Self::TargetTooLong
            | Self::TargetEmpty => ExitFailure::Other,
        }
    }
}

impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Connect(error) | Error::Io(error) => error,
            Error::Timeout => io::Error::new(io::ErrorKind::TimedOut, Error::Timeout),
            Error::NotConnected => io::Error::new(io::ErrorKind::NotConnected, Error::NotConnected),
            other => io::Error::other(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_failure_maps_connect_errors_to_health_categories() {
        let refused = Error::Connect(io::ErrorKind::ConnectionRefused.into());
        assert_eq!(refused.failure(), ExitFailure::Refused);
        let reset = Error::Connect(io::ErrorKind::ConnectionReset.into());
        assert_eq!(reset.failure(), ExitFailure::Other);
        assert_eq!(Error::Timeout.failure(), ExitFailure::Timeout);
        let tls = Error::Tls(rustls::Error::DecryptError);
        assert_eq!(tls.failure(), ExitFailure::Tls);
    }
}
