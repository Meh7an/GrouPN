//! What the agent reports: the connection state, where each kind of traffic goes, and health.

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::{
    profile::{Exit, Profile},
    rules::RuleCounts,
    time::Timestamp,
};

/// The profile and exit route a connection uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Selection {
    pub profile: Profile,
    pub exit: Exit,
}

/// The tunnel's state, as the status view and the tray show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    /// Not connected. *always* rules may still be active (see [`AgentStatus::rules`]).
    Off,
    /// Bringing the tunnel up for the first time.
    Connecting { selection: Selection },
    /// Up since `since`.
    Connected {
        selection: Selection,
        since: Timestamp,
    },
    /// Lost briefly; the agent is bringing it back. `since` is when it dropped. `cause` is unset
    /// from agents before contract revision 8.
    Reconnecting {
        selection: Selection,
        since: Timestamp,
        #[serde(default)]
        cause: Option<ReconnectCause>,
    },
    /// REALITY has been unreachable since `since`; *always* rules go direct until it returns.
    Down {
        selection: Selection,
        since: Timestamp,
    },
}

impl ConnectionState {
    /// Returns the selection the agent is connecting or connected with; `None` while off.
    pub const fn selection(&self) -> Option<Selection> {
        match self {
            Self::Off => None,
            Self::Connecting { selection }
            | Self::Connected { selection, .. }
            | Self::Reconnecting { selection, .. }
            | Self::Down { selection, .. } => Some(*selection),
        }
    }
}

/// Why the agent is reconnecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconnectCause {
    /// The exit route is being replaced: an exit switch, or its connection closed.
    Exit,
    /// The stream sent and got nothing back, so it is being replaced.
    Stream,
    /// The tunnel's interface disappeared.
    Tunnel,
    /// The network changed or the device woke from sleep.
    Network,
}

/// Where one kind of traffic goes right now: the route line's patterns in the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    /// Through the VPN (solid).
    Through,
    /// Direct, as configured (dashed).
    Direct,
    /// Held until the tunnel is up (dotted).
    Waiting,
    /// Not reachable (dotted, red).
    Unreachable,
    /// Meant for the VPN, but going direct while it is down (dashed, amber).
    Bypassed,
}

/// Where each kind of traffic goes. `None` means the kind does not apply in this state, such
/// as the overlay in the `internet` profile or a rule list that is empty.
///
/// The agent decides these, so the policy for internet traffic while REALITY is down (direct,
/// or waiting) lives in one place (M2.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routes {
    /// Traffic to peers and published subnets.
    pub lan: Option<RouteState>,
    /// All other internet traffic.
    pub internet: Option<RouteState>,
    /// Traffic matching *always via VPN* rules.
    pub always: Option<RouteState>,
    /// Traffic matching *never via VPN* rules.
    pub never: Option<RouteState>,
}

/// Whether the local wgframe stream carries traffic both ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StreamHealth {
    /// Packets go both ways.
    Flowing,
    /// Packets go out and nothing comes back, since `since`: the one-way stream of M0.2.
    SendOnly { since: Timestamp },
    /// No traffic either way, which is normal while idle.
    Idle,
    /// No stream is open.
    Closed,
}

/// The state of a local port the agent needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PortHealth {
    Listening,
    NotListening,
    /// Another program holds the port, named when the agent can tell.
    InUse {
        by: Option<String>,
    },
}

/// The state of a part the agent supervises: one of its own tasks or a child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProcessHealth {
    Running {
        restarts_24h: u32,
    },
    /// It keeps exiting soon after each start; the agent backs off.
    CrashLoop {
        restarts_24h: u32,
    },
    Stopped,
}

/// One part the agent supervises and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessEntry {
    /// The part's name, as in `transport` or `wireguard-go`.
    pub name: String,
    pub health: ProcessHealth,
}

/// Why the exit route's latest attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitFailure {
    /// The server or the network refused the connection.
    Refused,
    /// Nothing answered in time.
    Timeout,
    /// The TLS or REALITY handshake failed.
    Tls,
    /// The server took the handshake but refused this device's VLESS user.
    Auth,
    /// Any other error, such as a reset mid-handshake.
    Other,
}

/// The health of the exit route the agent uses (REALITY or the CDN).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitHealth {
    pub exit: Exit,
    /// The latest handshake that went through; `None` before the first.
    pub last_success: Option<Timestamp>,
    /// Failed attempts in a row; zero once one goes through.
    pub failures: u32,
    /// Why the latest failed attempt failed; `None` before the first failure.
    pub last_failure: Option<ExitFailure>,
}

/// The WireGuard tunnel's health.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelHealth {
    /// Whether the interface (wg0) is up.
    pub up: bool,
    pub mtu: Option<u16>,
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
    pub stream: StreamHealth,
}

/// One pass of the agent's health checks (decision 8), as diagnostics shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCheck {
    pub checked_at: Timestamp,
    /// WireGuard, when the profile runs it (`lan` and `full`).
    pub tunnel: Option<TunnelHealth>,
    /// wgframe's UDP endpoint (127.0.0.1:51821), when the profile runs WireGuard.
    pub frame_port: Option<PortHealth>,
    /// The parts the agent supervises: its own tasks and any child process.
    pub processes: Vec<ProcessEntry>,
    /// The exit route, while the tunnel or the *always* rules use it.
    pub exit: Option<ExitHealth>,
    /// Whether the agent's own TUN is up; `None` when no TUN is needed.
    pub router_tun_up: Option<bool>,
}

/// Everything the status stream carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStatus {
    pub connection: ConnectionState,
    /// The profile and exit route the next connect uses, which the status view shows while
    /// off; `None` until a profile is imported.
    pub selection: Option<Selection>,
    /// The exit routes this device can use: REALITY, and the CDN once the server has it.
    #[serde(default)]
    pub exits: Vec<Exit>,
    pub routes: Routes,
    pub rules: RuleCounts,
    /// How many peer services the tunnel carries by pin although the profile would not route
    /// them: those whose level reaches the internet profile while connected in it, or is full
    /// while off. Zero in the other profiles, where the overlay is routed anyway. Off with
    /// some is "off, N services kept".
    #[serde(default)]
    pub services_kept: u32,
    /// This device's overlay address; `None` until a profile is imported.
    pub address: Option<Ipv4Addr>,
    /// The latest health check; `None` before the first one.
    pub health: Option<HealthCheck>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_over_reality() -> Selection {
        Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        }
    }

    #[test]
    fn test_connection_state_serde_is_tagged() {
        let state = ConnectionState::Connected {
            selection: full_over_reality(),
            since: Timestamp::from_unix_seconds(1_764_320_040),
        };
        let json = serde_json::to_string(&state).unwrap();
        let expected = concat!(
            r#"{"state":"connected","selection":{"profile":"full","exit":"reality"},"#,
            r#""since":1764320040}"#
        );
        assert_eq!(json, expected);
        assert_eq!(
            serde_json::from_str::<ConnectionState>(&json).unwrap(),
            state
        );
        assert_eq!(
            serde_json::to_string(&ConnectionState::Off).unwrap(),
            r#"{"state":"off"}"#
        );
    }

    #[test]
    fn test_connection_state_selection_is_none_only_while_off() {
        assert_eq!(ConnectionState::Off.selection(), None);
        let down = ConnectionState::Down {
            selection: full_over_reality(),
            since: Timestamp::from_unix_seconds(1),
        };
        assert_eq!(down.selection(), Some(full_over_reality()));
    }

    #[test]
    fn test_agent_status_serde_round_trips() {
        let status = AgentStatus {
            connection: ConnectionState::Down {
                selection: full_over_reality(),
                since: Timestamp::from_unix_seconds(1_764_320_100),
            },
            selection: Some(full_over_reality()),
            exits: vec![Exit::Reality],
            routes: Routes {
                lan: Some(RouteState::Unreachable),
                internet: Some(RouteState::Waiting),
                always: Some(RouteState::Bypassed),
                never: Some(RouteState::Direct),
            },
            rules: RuleCounts {
                always: 3,
                never: 2,
            },
            services_kept: 2,
            address: Some(Ipv4Addr::new(10, 66, 0, 21)),
            health: Some(HealthCheck {
                checked_at: Timestamp::from_unix_seconds(1_764_320_160),
                tunnel: Some(TunnelHealth {
                    up: true,
                    mtu: Some(60000),
                    latest_handshake: Some(Timestamp::from_unix_seconds(1_764_320_148)),
                    received_bytes: 1_200_000_000,
                    sent_bytes: 384_000_000,
                    stream: StreamHealth::SendOnly {
                        since: Timestamp::from_unix_seconds(1_764_320_100),
                    },
                }),
                frame_port: Some(PortHealth::InUse {
                    by: Some("wgframe".to_owned()),
                }),
                processes: vec![ProcessEntry {
                    name: "wireguard-go".to_owned(),
                    health: ProcessHealth::CrashLoop { restarts_24h: 120 },
                }],
                exit: Some(ExitHealth {
                    exit: Exit::Reality,
                    last_success: Some(Timestamp::from_unix_seconds(1_764_320_000)),
                    failures: 3,
                    last_failure: Some(ExitFailure::Refused),
                }),
                router_tun_up: Some(true),
            }),
        };
        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(serde_json::from_str::<AgentStatus>(&json).unwrap(), status);
    }

    #[test]
    fn test_agent_status_without_a_profile_reads_empty_exits() {
        let json = concat!(
            r#"{"connection":{"state":"off"},"selection":null,"#,
            r#""routes":{"lan":null,"internet":null,"always":null,"never":null},"#,
            r#""rules":{"always":0,"never":0},"address":null,"health":null}"#
        );
        let status: AgentStatus = serde_json::from_str(json).unwrap();
        assert!(status.exits.is_empty());
        assert_eq!(status.services_kept, 0);
        assert_eq!(status.selection, None);
    }
}
