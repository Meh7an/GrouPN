//! What the agent reports: the connection state, where each kind of traffic goes, and health.

use std::{fmt, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::{
    Ipv4Network, ProfileId, ProfileName,
    adapter::AdapterStatus,
    adapter_exception::AdapterExceptionStatus,
    app::AppId,
    direct::HubLanDirect,
    profile::{Exit, Profile},
    rules::RuleCounts,
    time::Timestamp,
    tunnel::Slot,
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

/// One hub profile as the status shows it (v0.3 M2.1): the selected one carries the agent's
/// connection, each other one its overlay through its own hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileStatus {
    pub id: ProfileId,
    pub name: ProfileName,
    pub overlay: Ipv4Network,
    /// This device's address on the profile's overlay.
    pub address: Ipv4Addr,
    pub slot: Slot,
    /// Whether it is the selected ("global") profile.
    pub selected: bool,
    /// Off, or how far its hub's exit and link are. A profile that is not selected uses its
    /// selection's exit route and carries its overlay alone.
    pub connection: ConnectionState,
    /// Why the agent did not connect it although the user asked, such as an overlay that
    /// overlaps another connected profile's.
    #[serde(default)]
    pub refused: Option<String>,
    /// Whether its hub's exit answers, which is all a rule that names the hub needs: an off
    /// profile that a rule names keeps its exit. `None` while the exit is not kept or was not
    /// tried yet, and from agents before contract revision 25.
    #[serde(default)]
    pub exit_up: Option<bool>,
    /// LAN direct on this hub: whether it takes part, and the peers that are direct now.
    #[serde(default)]
    pub lan_direct: HubLanDirect,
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
    /// Why the router's plan could not be applied, while the agent has not got it applied: the
    /// platform's own words. The agent keeps trying while it is connected; `None` when the plan
    /// is applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_problem: Option<String>,
}

/// How far this device's agent enforces application rules, which depends on how the OS lets it
/// find the application that owns a flow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppEnforcement {
    /// Every flow's application is found: a rule holds for all of its application's flows.
    Exact,
    /// The application is found by a lookup that can miss, so a flow may escape its rule; the
    /// apps say so next to the setting.
    BestEffort,
    /// Rules are stored and listed, but this agent does not enforce them yet.
    #[default]
    NotYet,
}

impl AppEnforcement {
    /// Whether the agent acts on application rules at all.
    pub const fn is_enforced(self) -> bool {
        !matches!(self, Self::NotYet)
    }
}

impl fmt::Display for AppEnforcement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Exact => "exact",
            Self::BestEffort => "best-effort",
            Self::NotYet => "not yet",
        })
    }
}

/// How far this device's agent enforces adapter rules, which depends on whether the OS lets it
/// keep a socket on one adapter and read the adapters as they change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterEnforcement {
    /// The tunnel's outer socket, the dial to the hub and the router's direct sockets are kept
    /// on the adapter the rules choose, and move together when it changes.
    Exact,
    /// The sockets follow the rules, but the OS can send some traffic another way; the apps say
    /// so next to the setting.
    BestEffort,
    /// Rules are stored and listed, but this agent does not enforce them yet: it reads no
    /// adapters and binds nothing.
    #[default]
    NotYet,
}

impl AdapterEnforcement {
    /// Whether the agent acts on adapter rules at all.
    pub const fn is_enforced(self) -> bool {
        !matches!(self, Self::NotYet)
    }
}

impl fmt::Display for AdapterEnforcement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Exact => "exact",
            Self::BestEffort => "best-effort",
            Self::NotYet => "not yet",
        })
    }
}

/// The application rules, as the status shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRuleStatus {
    /// How many application rules are stored, in both lists.
    pub stored: u32,
    /// How many of them the agent acts on in this state: none while it does not enforce them;
    /// otherwise the *always* ones while off or in the LAN profile, where a *never* rule has
    /// nothing to keep direct, and all of them in the Internet and Full profiles. Off with some
    /// is "off, N app rules active".
    pub active: u32,
    pub enforcement: AppEnforcement,
    /// The stored rules this agent cannot enforce at all, whatever its `enforcement`, because the
    /// application's traffic is made by a process other applications share (macOS: Safari). They
    /// are stored, listed and shared as any rule, and change nothing here; the apps mark each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_enforceable: Vec<AppId>,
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
    /// The application rules, which `rules` counts too.
    #[serde(default)]
    pub app_rules: AppRuleStatus,
    /// The network adapters the agent knows, in the order it would try them, then the ones a rule
    /// names that are not present. Empty while the agent does not read adapters, which is every
    /// OS but Linux until its watcher arrives.
    #[serde(default)]
    pub adapters: Vec<AdapterStatus>,
    /// How far the agent enforces the adapter rules; apps tell stored-only from enforced by it.
    #[serde(default)]
    pub adapter_enforcement: AdapterEnforcement,
    /// The applications that prefer an adapter over the device-wide order, in the order they
    /// were set. The agent holds to them as far as it does to application rules and to adapter
    /// rules, whichever is less.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapter_exceptions: Vec<AdapterExceptionStatus>,
    /// This device's overlay address; `None` until a profile is imported.
    pub address: Option<Ipv4Addr>,
    /// The latest health check; `None` before the first one.
    pub health: Option<HealthCheck>,
    /// Every hub profile, the selected one first (v0.3 M2.1); empty before a profile is
    /// imported, and from agents before contract revision 23.
    #[serde(default)]
    pub profiles: Vec<ProfileStatus>,
    /// How many hub profiles the device can hold; 0 from agents before contract revision 25.
    #[serde(default)]
    pub max_profiles: u32,
    /// Whether the user has LAN direct on; `None` from agents before contract revision 26.
    #[serde(default)]
    pub lan_direct: Option<bool>,
}

impl AgentStatus {
    /// How far the agent holds an application to the adapters it prefers: as far as it can both
    /// find the application and keep a socket on an adapter.
    pub const fn exception_enforcement(&self) -> AdapterEnforcement {
        match (self.app_rules.enforcement, self.adapter_enforcement) {
            (AppEnforcement::NotYet, _) | (_, AdapterEnforcement::NotYet) => {
                AdapterEnforcement::NotYet
            }
            (AppEnforcement::BestEffort, _) | (_, AdapterEnforcement::BestEffort) => {
                AdapterEnforcement::BestEffort
            }
            (AppEnforcement::Exact, AdapterEnforcement::Exact) => AdapterEnforcement::Exact,
        }
    }

    /// How many adapter exceptions the agent acts on: none without a profile, which every rule
    /// needs, and none where it does not enforce them.
    pub fn active_exceptions(&self) -> usize {
        if self.selection.is_none() || !self.exception_enforcement().is_enforced() {
            return 0;
        }
        self.adapter_exceptions
            .iter()
            .filter(|exception| !exception.not_enforceable)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::{AdapterKind, AdapterRule},
        adapter_exception::PreferredAdapter,
    };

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
            app_rules: AppRuleStatus {
                stored: 2,
                active: 1,
                enforcement: AppEnforcement::BestEffort,
                not_enforceable: vec!["com.apple.Safari".parse().unwrap()],
            },
            adapters: vec![
                AdapterStatus {
                    id: "{3F25}".parse().unwrap(),
                    name: "Ethernet".to_owned(),
                    kind: Some(AdapterKind::Wired),
                    present: true,
                    usable: true,
                    rule: AdapterRule::Automatic,
                    skipped: None,
                    carries_tunnel: true,
                    carries_direct: true,
                },
                AdapterStatus {
                    id: "aa:bb:cc:dd:ee:ff".parse().unwrap(),
                    name: String::new(),
                    kind: None,
                    present: false,
                    usable: false,
                    rule: AdapterRule::Never,
                    skipped: None,
                    carries_tunnel: false,
                    carries_direct: false,
                },
            ],
            adapter_enforcement: AdapterEnforcement::Exact,
            adapter_exceptions: vec![AdapterExceptionStatus {
                app: "/usr/bin/firefox".parse().unwrap(),
                adapters: vec![PreferredAdapter {
                    id: "wlan0".parse().unwrap(),
                    name: "wlan0".to_owned(),
                    present: true,
                    skipped: None,
                    failing_hubs: Vec::new(),
                }],
                in_use: Some("wlan0".parse().unwrap()),
                not_enforceable: false,
            }],
            address: Some(Ipv4Addr::new(10, 66, 0, 21)),
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: Some(true),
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
                router_problem: None,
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
        assert_eq!(status.app_rules, AppRuleStatus::default());
        assert!(status.adapters.is_empty());
        assert_eq!(status.adapter_enforcement, AdapterEnforcement::NotYet);
        assert_eq!(status.selection, None);
    }

    #[test]
    fn test_adapter_enforcement_names_and_default() {
        assert_eq!(AdapterEnforcement::default(), AdapterEnforcement::NotYet);
        assert_eq!(AdapterEnforcement::Exact.to_string(), "exact");
        assert_eq!(AdapterEnforcement::BestEffort.to_string(), "best-effort");
        assert_eq!(AdapterEnforcement::NotYet.to_string(), "not yet");
        assert!(AdapterEnforcement::Exact.is_enforced());
        assert!(AdapterEnforcement::BestEffort.is_enforced());
        assert!(!AdapterEnforcement::NotYet.is_enforced());
        assert_eq!(
            serde_json::to_string(&AdapterEnforcement::BestEffort).unwrap(),
            r#""best_effort""#
        );
    }

    #[test]
    fn test_app_enforcement_names_and_default() {
        assert_eq!(AppEnforcement::default(), AppEnforcement::NotYet);
        assert_eq!(AppEnforcement::Exact.to_string(), "exact");
        assert_eq!(AppEnforcement::BestEffort.to_string(), "best-effort");
        assert_eq!(AppEnforcement::NotYet.to_string(), "not yet");
        assert!(AppEnforcement::Exact.is_enforced());
        assert!(AppEnforcement::BestEffort.is_enforced());
        assert!(!AppEnforcement::NotYet.is_enforced());
        assert_eq!(
            serde_json::to_string(&AppEnforcement::BestEffort).unwrap(),
            r#""best_effort""#
        );
    }
}
