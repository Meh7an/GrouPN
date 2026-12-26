//! The wording of peers, presence and services, from one clock: the Windows app's `LanText`,
//! so every app says the same.

use shared::{DeviceKind, Presence, Protocol, Reachability, ServiceSpec, Timestamp};

use crate::{status::TimeText, strings};

const SECONDS_PER_MINUTE: i64 = 60;
const SECONDS_PER_HOUR: i64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_DAY: i64 = 24 * SECONDS_PER_HOUR;

/// TCP ports a browser opens over plain HTTP.
const HTTP_PORTS: [u16; 7] = [80, 3000, 5000, 8000, 8008, 8080, 8888];
/// TCP ports a browser opens over HTTPS.
const HTTPS_PORTS: [u16; 2] = [443, 8443];

/// What the server's last check of a service found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    NotChecked,
    Checking,
    Reachable,
    Unreachable,
}

impl Reach {
    pub fn of(reachability: Reachability) -> Self {
        match reachability {
            Reachability::NotChecked => Self::NotChecked,
            Reachability::Checking => Self::Checking,
            Reachability::Reachable { .. } => Self::Reachable,
            Reachability::Unreachable { .. } => Self::Unreachable,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Reachable => strings::REACH_REACHABLE,
            Self::Unreachable => strings::REACH_UNREACHABLE,
            Self::Checking => strings::REACH_CHECKING,
            Self::NotChecked => strings::REACH_NOT_CHECKED,
        }
    }
}

/// The texts that need a clock.
#[derive(Clone, Copy)]
pub struct LanText<'a> {
    time: &'a dyn TimeText,
}

impl std::fmt::Debug for LanText<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanText").finish_non_exhaustive()
    }
}

impl<'a> LanText<'a> {
    pub fn new(time: &'a dyn TimeText) -> Self {
        Self { time }
    }

    /// "Online", "Last seen 2 h ago" or "Never seen", as the peers list says.
    pub fn presence_line(&self, presence: Presence) -> String {
        match presence {
            Presence::Online { .. } => strings::PRESENCE_ONLINE.to_owned(),
            Presence::Offline {
                last_seen: Some(seen),
            } => strings::presence_last_seen(&self.ago(seen)),
            Presence::Offline { last_seen: None } => strings::PRESENCE_NEVER_SEEN.to_owned(),
        }
    }

    /// The detail page's presence: "Online · seen 48 s ago" while online.
    pub fn detail_presence_line(&self, presence: Presence) -> String {
        match presence {
            Presence::Online { last_handshake } => {
                strings::presence_online_seen(&self.ago(last_handshake))
            }
            Presence::Offline { .. } => self.presence_line(presence),
        }
    }

    /// [`Self::presence_line`], or "Unknown" for a device whose hub does not answer.
    pub fn device_presence_line(&self, presence: Option<Presence>) -> String {
        presence.map_or_else(
            || strings::PRESENCE_UNKNOWN.to_owned(),
            |presence| self.presence_line(presence),
        )
    }

    /// [`Self::detail_presence_line`], or "Unknown" for a device whose hub does not answer.
    pub fn device_detail_line(&self, presence: Option<Presence>) -> String {
        presence.map_or_else(
            || strings::PRESENCE_UNKNOWN.to_owned(),
            |presence| self.detail_presence_line(presence),
        )
    }

    /// How long ago `at` was: seconds, minutes or hours under a day, then the date in this
    /// device's time zone.
    pub fn ago(&self, at: Timestamp) -> String {
        let seconds = self.time.now().seconds_since(at).max(0);
        if seconds < SECONDS_PER_MINUTE {
            strings::ago_seconds(seconds)
        } else if seconds < SECONDS_PER_HOUR {
            strings::ago_minutes(seconds / SECONDS_PER_MINUTE)
        } else if seconds < SECONDS_PER_DAY {
            strings::ago_hours(seconds / SECONDS_PER_HOUR)
        } else {
            self.time.describe(at)
        }
    }

    /// "No answer at 09:02" for a service the last check did not reach.
    pub fn reach_note(&self, reachability: Reachability) -> Option<String> {
        match reachability {
            Reachability::Unreachable { checked_at } => {
                Some(strings::no_answer_at(&self.time.describe(checked_at)))
            }
            Reachability::NotChecked | Reachability::Checking | Reachability::Reachable { .. } => {
                None
            }
        }
    }
}

pub fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Node => strings::KIND_NODE,
        DeviceKind::App => strings::KIND_PHONE,
    }
}

pub fn is_online(presence: Presence) -> bool {
    matches!(presence, Presence::Online { .. })
}

/// A no-break space, by its number since it looks like any other.
const NO_BREAK: char = 0xA0_u8 as char;

/// The parts of a row's line, which wraps between two of them and never inside one.
pub fn wrapping_line(parts: &[String]) -> String {
    let between = strings::LINE_SEPARATOR.replacen(' ', &NO_BREAK.to_string(), 1);
    parts
        .iter()
        .map(|part| part.replace(' ', &NO_BREAK.to_string()))
        .collect::<Vec<_>>()
        .join(&between)
}

/// The singular text for one, else the plural for `count`.
pub fn count(count: usize, one: &str, many: fn(usize) -> String) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        many(count)
    }
}

/// "10.66.0.24:445", as a copy puts it on the clipboard.
pub fn endpoint(address: &str, port: u16) -> String {
    format!("{address}:{port}")
}

/// The link a browser opens for a TCP service on a web port; `None` for every other service,
/// since a service carries no scheme of its own (Mehran, M5.2).
pub fn web_link(service: &ServiceSpec, address: &str) -> Option<String> {
    if service.protocol != Protocol::Tcp {
        return None;
    }
    let port = service.port.get();
    let scheme = if HTTP_PORTS.contains(&port) {
        "http"
    } else if HTTPS_PORTS.contains(&port) {
        "https"
    } else {
        return None;
    };
    let authority = if port == 80 || port == 443 {
        address.to_owned()
    } else {
        endpoint(address, port)
    };
    Some(format!("{scheme}://{authority}/"))
}

pub fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Tcp => strings::TRANSPORT_TCP,
        Protocol::Udp => strings::TRANSPORT_UDP,
    }
}

/// "TCP 445".
pub fn port(protocol: Protocol, port: u16) -> String {
    strings::service_port(protocol_name(protocol), port)
}
