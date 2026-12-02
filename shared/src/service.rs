//! Services peers announce over the VPN, with their ports and reachability.

use std::{fmt, num::NonZeroU16, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{TextProblem, ValidationError},
    peer::PeerName,
    time::Timestamp,
};

/// The longest service name, in characters.
const MAX_SERVICE_NAME_CHARS: usize = 64;

/// A service's transport protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum Protocol {
    Tcp,
    Udp,
}

/// A service's display name, such as "File share": 1 to 64 characters, no control characters,
/// no space at either end.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct ServiceName(String);

impl ServiceName {
    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ServiceName {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let problem = if text.is_empty() {
            Some(TextProblem::Empty)
        } else if text.chars().count() > MAX_SERVICE_NAME_CHARS {
            Some(TextProblem::TooLong)
        } else if text.chars().any(char::is_control) {
            Some(TextProblem::ControlCharacter)
        } else if text.trim() != text {
            Some(TextProblem::EdgeWhitespace)
        } else {
            None
        };
        match problem {
            Some(problem) => Err(ValidationError::ServiceName(problem)),
            None => Ok(Self(text.to_owned())),
        }
    }
}

impl fmt::Display for ServiceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_via_text!(ServiceName, as_str);

/// A service as its peer announces it: a name, a protocol and a port.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServiceSpec {
    pub name: ServiceName,
    pub protocol: Protocol,
    pub port: NonZeroU16,
}

/// Whether the server's last probe reached a service. Only TCP services are probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Reachability {
    /// Not probed: a UDP service, or one announced moments ago.
    NotChecked,
    /// A probe is running.
    Checking,
    Reachable {
        checked_at: Timestamp,
    },
    Unreachable {
        checked_at: Timestamp,
    },
}

/// An announced service as other peers see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEntry {
    pub peer: PeerName,
    pub service: ServiceSpec,
    pub reachability: Reachability,
}

/// A service on this device. Switched off, it stays on the device but is hidden from peers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalService {
    pub service: ServiceSpec,
    pub announced: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_service_name_checks_its_text() {
        assert_eq!(
            "File share".parse::<ServiceName>().unwrap().as_str(),
            "File share"
        );
        let cases = [
            (String::new(), TextProblem::Empty),
            ("x".repeat(65), TextProblem::TooLong),
            ("File\nshare".to_owned(), TextProblem::ControlCharacter),
            (" File share".to_owned(), TextProblem::EdgeWhitespace),
        ];
        for (text, expected) in cases {
            assert_eq!(
                text.parse::<ServiceName>(),
                Err(ValidationError::ServiceName(expected))
            );
        }
    }

    #[test]
    fn test_service_entry_serde_round_trips() {
        let entry = ServiceEntry {
            peer: "nas-04".parse().unwrap(),
            service: ServiceSpec {
                name: "Photos web app".parse().unwrap(),
                protocol: Protocol::Tcp,
                port: NonZeroU16::new(8080).unwrap(),
            },
            reachability: Reachability::Unreachable {
                checked_at: Timestamp::from_unix_seconds(1_764_320_520),
            },
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains(r#""reachability":{"state":"unreachable","checked_at":1764320520}"#));
        assert_eq!(serde_json::from_str::<ServiceEntry>(&json).unwrap(), entry);
    }

    #[test]
    fn test_service_spec_port_zero_is_refused() {
        let json = r#"{"name":"SSH","protocol":"tcp","port":0}"#;
        assert!(serde_json::from_str::<ServiceSpec>(json).is_err());
    }
}
