//! Services peers announce over the VPN, with their ports and reachability.

use std::{fmt, num::NonZeroU16, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{TextProblem, ValidationError},
    hub_profile::ProfileId,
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

impl Protocol {
    /// The lowercase name used in JSON and the database: `tcp` or `udp`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How far a service is reachable, from the lowest level to the highest: [`Lan`](Self::Lan) <
/// [`Internet`](Self::Internet) < [`Full`](Self::Full).
///
/// The announcing device or admin sets a default level with the service. Each device that uses
/// the service may override it locally; the effective level is that override if there is one,
/// else the announced default.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum AccessLevel {
    /// Follows the device's profile: reachable in the LAN and Full profiles while connected,
    /// not in the Internet profile and not while GrouPN is off.
    #[default]
    Lan,
    /// Also reachable in the Internet profile while connected, through a pinned address and
    /// port in the tunnel.
    Internet,
    /// Also reachable while GrouPN is off.
    Full,
}

impl AccessLevel {
    /// The lowercase word used in JSON, the database and the command line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Internet => "internet",
            Self::Full => "full",
        }
    }
}

impl FromStr for AccessLevel {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "lan" => Ok(Self::Lan),
            "internet" => Ok(Self::Internet),
            "full" => Ok(Self::Full),
            _ => Err(ValidationError::AccessLevel {
                input: text.to_owned(),
            }),
        }
    }
}

impl fmt::Display for AccessLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A device's own access level for one service another peer announces, which replaces the
/// announced default on this device. Removing the override brings the default back.
///
/// Displayed as `nas-04 tcp/8080 internet`, with ` (profile NAME)` added when `profile` is set.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServiceLevelOverride {
    pub peer: PeerName,
    pub protocol: Protocol,
    pub port: NonZeroU16,
    pub level: AccessLevel,
    /// The hub profile the override acts under, while that one is the selected profile (v0.3
    /// M2.2). `None`, all that v0.2 writes, acts under whichever is selected, unless one naming
    /// it is set too. A 0.2.x agent keeps an override that names a profile and does not use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
}

impl fmt::Display for ServiceLevelOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}/{} {}",
            self.peer, self.protocol, self.port, self.level
        )?;
        match &self.profile {
            Some(profile) => write!(f, " (profile {profile})"),
            None => Ok(()),
        }
    }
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

/// A service as its peer announces it: a name, a protocol, a port and a default access level.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServiceSpec {
    pub name: ServiceName,
    pub protocol: Protocol,
    pub port: NonZeroU16,
    /// The default level the announcer gives the service. Without it (an older announcer) the
    /// service is [`AccessLevel::Lan`].
    #[serde(default)]
    pub level: AccessLevel,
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
                level: AccessLevel::Internet,
            },
            reachability: Reachability::Unreachable {
                checked_at: Timestamp::from_unix_seconds(1_764_320_520),
            },
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains(r#""level":"internet""#));
        assert!(json.contains(r#""reachability":{"state":"unreachable","checked_at":1764320520}"#));
        assert_eq!(serde_json::from_str::<ServiceEntry>(&json).unwrap(), entry);
    }

    #[test]
    fn test_service_spec_port_zero_is_refused() {
        let json = r#"{"name":"SSH","protocol":"tcp","port":0}"#;
        assert!(serde_json::from_str::<ServiceSpec>(json).is_err());
    }

    #[test]
    fn test_service_spec_without_a_level_is_lan() {
        let json = r#"{"name":"SSH","protocol":"tcp","port":22}"#;
        let spec: ServiceSpec = serde_json::from_str(json).unwrap();
        assert_eq!(spec.level, AccessLevel::Lan);
        let full = r#"{"name":"SSH","protocol":"tcp","port":22,"level":"full"}"#;
        assert_eq!(
            serde_json::from_str::<ServiceSpec>(full).unwrap().level,
            AccessLevel::Full
        );
    }

    #[test]
    fn test_service_spec_with_an_unknown_level_is_refused() {
        let json = r#"{"name":"SSH","protocol":"tcp","port":22,"level":"wan"}"#;
        assert!(serde_json::from_str::<ServiceSpec>(json).is_err());
    }

    #[test]
    fn test_access_level_orders_lan_below_internet_below_full_and_defaults_to_lan() {
        assert!(AccessLevel::Lan < AccessLevel::Internet);
        assert!(AccessLevel::Internet < AccessLevel::Full);
        assert_eq!(AccessLevel::default(), AccessLevel::Lan);
        assert_eq!(
            [AccessLevel::Full, AccessLevel::Lan, AccessLevel::Internet]
                .into_iter()
                .max(),
            Some(AccessLevel::Full)
        );
    }

    #[test]
    fn test_access_level_text_and_serde_use_the_lowercase_words() {
        for (level, word) in [
            (AccessLevel::Lan, "lan"),
            (AccessLevel::Internet, "internet"),
            (AccessLevel::Full, "full"),
        ] {
            assert_eq!(level.as_str(), word);
            assert_eq!(level.to_string(), word);
            assert_eq!(word.parse::<AccessLevel>(), Ok(level));
            assert_eq!(
                serde_json::to_string(&level).unwrap(),
                format!("\"{word}\"")
            );
            assert_eq!(
                serde_json::from_str::<AccessLevel>(&format!("\"{word}\"")).unwrap(),
                level
            );
        }
    }

    #[test]
    fn test_access_level_refuses_other_text() {
        for text in ["", "LAN", "Lan", " lan", "wan", "lan "] {
            assert_eq!(
                text.parse::<AccessLevel>(),
                Err(ValidationError::AccessLevel {
                    input: text.to_owned()
                })
            );
        }
    }

    fn level_override(profile: Option<ProfileId>) -> ServiceLevelOverride {
        ServiceLevelOverride {
            peer: "nas-04".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(8080).unwrap(),
            level: AccessLevel::Internet,
            profile,
        }
    }

    fn hub() -> ProfileId {
        ProfileId::from_hub_key(crate::WgPublicKey::from_bytes([7; 32]))
    }

    #[test]
    fn test_service_level_override_displays_stably() {
        assert_eq!(level_override(None).to_string(), "nas-04 tcp/8080 internet");
        assert_eq!(
            level_override(Some(hub())).to_string(),
            format!("nas-04 tcp/8080 internet (profile {})", hub().to_text())
        );
    }

    #[test]
    fn test_service_level_override_serde_leaves_out_an_empty_profile() {
        let json = serde_json::to_string(&level_override(None)).unwrap();
        assert_eq!(
            json,
            r#"{"peer":"nas-04","protocol":"tcp","port":8080,"level":"internet"}"#
        );
        assert_eq!(
            serde_json::from_str::<ServiceLevelOverride>(&json).unwrap(),
            level_override(None)
        );
        let with_profile = serde_json::to_string(&level_override(Some(hub()))).unwrap();
        assert!(with_profile.ends_with(&format!(r#""profile":"{}"}}"#, hub().to_text())));
        assert_eq!(
            serde_json::from_str::<ServiceLevelOverride>(&with_profile).unwrap(),
            level_override(Some(hub()))
        );
    }
}
