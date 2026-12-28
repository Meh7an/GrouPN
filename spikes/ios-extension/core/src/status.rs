//! The agent's status as Kotlin sees it: the parts of [`shared::AgentStatus`] the Android
//! screens show, as UniFFI records. Times are Unix seconds.

use shared::{AgentStatus, ConnectionState, ProfileStatus, Timestamp, direct, tunnel::Slot};

/// The traffic a connection carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Profile {
    /// The overlay and published subnets only.
    Lan,
    /// All internet traffic through the exit, and no overlay.
    Internet,
    /// Both.
    Full,
}

/// How the tunnel reaches the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ExitRoute {
    /// VLESS + REALITY + Vision on TCP 443.
    Reality,
    /// VLESS over WebSocket and TLS through Cloudflare.
    Cdn,
}

/// The profile and exit route a connection uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Selection {
    pub profile: Profile,
    pub exit: ExitRoute,
}

/// Why the agent is reconnecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReconnectCause {
    Exit,
    Stream,
    Tunnel,
    Network,
}

/// The tunnel's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Connection {
    Off,
    Connecting {
        selection: Selection,
    },
    Connected {
        selection: Selection,
        since: i64,
    },
    Reconnecting {
        selection: Selection,
        since: i64,
        cause: Option<ReconnectCause>,
    },
    /// REALITY unreachable since `since`; *always* rules go direct meanwhile.
    Down {
        selection: Selection,
        since: i64,
    },
}

/// Where one kind of traffic goes now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouteState {
    Through,
    Direct,
    Waiting,
    Unreachable,
    Bypassed,
}

/// Where each kind of traffic goes; `None` where the kind does not apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Routes {
    pub lan: Option<RouteState>,
    pub internet: Option<RouteState>,
    pub always: Option<RouteState>,
    pub never: Option<RouteState>,
}

/// WireGuard as the last health check saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TunnelStatus {
    pub up: bool,
    pub latest_handshake: Option<i64>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// One of the hubs this phone has a bundle of.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HubRecord {
    /// What the calls about a hub take; it stays when the name changes.
    pub id: String,
    pub name: String,
    /// The hub's overlay, as `address/prefix`.
    pub overlay: String,
    /// This phone's address there.
    pub address: String,
    /// Its place, which stays whichever hub is selected; a list in this order keeps its rows.
    pub slot: u8,
    /// The one the rest of the status is about.
    pub selected: bool,
    pub connection: Connection,
    /// Why it stays off although the user turned it on.
    pub refused: Option<String>,
    /// Whether its exit answers; `None` while nothing uses it. A hub that is off has one while a
    /// rule goes through it.
    pub exit_up: Option<bool>,
    /// Whether it takes part in LAN direct; `None` while it was not asked.
    #[uniffi(default = None)]
    pub lan_direct: Option<LanDirectOffer>,
    /// Why this phone cannot open its direct link for it.
    #[uniffi(default = None)]
    pub lan_direct_problem: Option<String>,
    /// The addresses there of the peers whose traffic goes over the LAN now.
    #[uniffi(default = [])]
    pub direct_peers: Vec<String>,
}

/// Whether a hub takes part in LAN direct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LanDirectOffer {
    Offered,
    TurnedOff,
    /// The hub is older than the feature.
    TooOld,
}

impl From<direct::LanDirectOffer> for LanDirectOffer {
    fn from(offer: direct::LanDirectOffer) -> Self {
        match offer {
            direct::LanDirectOffer::Offered => Self::Offered,
            direct::LanDirectOffer::TurnedOff => Self::TurnedOff,
            direct::LanDirectOffer::TooOld => Self::TooOld,
        }
    }
}

impl From<&ProfileStatus> for HubRecord {
    fn from(status: &ProfileStatus) -> Self {
        Self {
            id: status.id.to_text(),
            name: status.name.to_string(),
            overlay: status.overlay.to_string(),
            address: status.address.to_string(),
            slot: status.slot.index(),
            selected: status.selected,
            connection: status.connection.into(),
            refused: status.refused.clone(),
            exit_up: status.exit_up,
            lan_direct: status.lan_direct.offer.map(Into::into),
            lan_direct_problem: status.lan_direct.problem.clone(),
            direct_peers: status
                .lan_direct
                .peers
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

/// The agent's status. All but `hubs` is about the selected hub.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Status {
    pub connection: Connection,
    /// What the next connect uses; `None` until a bundle is imported.
    pub selection: Option<Selection>,
    /// The exit routes the profile has.
    pub exits: Vec<ExitRoute>,
    pub routes: Routes,
    pub always_rules: u32,
    pub never_rules: u32,
    /// Peer services the tunnel carries by pin although the profile would not route them.
    pub services_kept: u32,
    /// This device's overlay address; `None` until a bundle is imported.
    pub address: Option<String>,
    pub tunnel: Option<TunnelStatus>,
    /// When the last health check ran.
    pub checked_at: Option<i64>,
    /// Every hub, the selected one first.
    #[uniffi(default = [])]
    pub hubs: Vec<HubRecord>,
    /// How many hubs a phone holds.
    #[uniffi(default = 1)]
    pub max_hubs: u32,
    /// Whether the user has LAN direct on.
    #[uniffi(default = false)]
    pub lan_direct: bool,
}

impl Status {
    /// What a core that was shut down reports: off, knowing nothing.
    pub fn stopped() -> Self {
        Self {
            connection: Connection::Off,
            selection: None,
            exits: Vec::new(),
            routes: Routes {
                lan: None,
                internet: None,
                always: None,
                never: None,
            },
            always_rules: 0,
            never_rules: 0,
            services_kept: 0,
            address: None,
            tunnel: None,
            checked_at: None,
            hubs: Vec::new(),
            max_hubs: u32::from(Slot::COUNT),
            lan_direct: false,
        }
    }
}

impl From<&AgentStatus> for Status {
    fn from(status: &AgentStatus) -> Self {
        let health = status.health.as_ref();
        Self {
            connection: status.connection.into(),
            selection: status.selection.map(Into::into),
            exits: status.exits.iter().copied().map(Into::into).collect(),
            routes: Routes {
                lan: status.routes.lan.map(Into::into),
                internet: status.routes.internet.map(Into::into),
                always: status.routes.always.map(Into::into),
                never: status.routes.never.map(Into::into),
            },
            always_rules: status.rules.always,
            never_rules: status.rules.never,
            services_kept: status.services_kept,
            address: status.address.map(|address| address.to_string()),
            tunnel: health
                .and_then(|health| health.tunnel.as_ref())
                .map(|tunnel| TunnelStatus {
                    up: tunnel.up,
                    latest_handshake: tunnel.latest_handshake.map(Timestamp::unix_seconds),
                    received_bytes: tunnel.received_bytes,
                    sent_bytes: tunnel.sent_bytes,
                }),
            checked_at: health.map(|health| health.checked_at.unix_seconds()),
            hubs: status.profiles.iter().map(Into::into).collect(),
            max_hubs: status.max_profiles,
            lan_direct: status.lan_direct.unwrap_or(false),
        }
    }
}

impl From<ConnectionState> for Connection {
    fn from(state: ConnectionState) -> Self {
        match state {
            ConnectionState::Off => Self::Off,
            ConnectionState::Connecting { selection } => Self::Connecting {
                selection: selection.into(),
            },
            ConnectionState::Connected { selection, since } => Self::Connected {
                selection: selection.into(),
                since: since.unix_seconds(),
            },
            ConnectionState::Reconnecting {
                selection,
                since,
                cause,
            } => Self::Reconnecting {
                selection: selection.into(),
                since: since.unix_seconds(),
                cause: cause.map(Into::into),
            },
            ConnectionState::Down { selection, since } => Self::Down {
                selection: selection.into(),
                since: since.unix_seconds(),
            },
        }
    }
}

impl From<shared::Selection> for Selection {
    fn from(selection: shared::Selection) -> Self {
        Self {
            profile: selection.profile.into(),
            exit: selection.exit.into(),
        }
    }
}

impl From<Selection> for shared::Selection {
    fn from(selection: Selection) -> Self {
        Self {
            profile: selection.profile.into(),
            exit: selection.exit.into(),
        }
    }
}

impl From<shared::Profile> for Profile {
    fn from(profile: shared::Profile) -> Self {
        match profile {
            shared::Profile::Lan => Self::Lan,
            shared::Profile::Internet => Self::Internet,
            shared::Profile::Full => Self::Full,
        }
    }
}

impl From<Profile> for shared::Profile {
    fn from(profile: Profile) -> Self {
        match profile {
            Profile::Lan => Self::Lan,
            Profile::Internet => Self::Internet,
            Profile::Full => Self::Full,
        }
    }
}

impl From<shared::Exit> for ExitRoute {
    fn from(exit: shared::Exit) -> Self {
        match exit {
            shared::Exit::Reality => Self::Reality,
            shared::Exit::Cdn => Self::Cdn,
        }
    }
}

impl From<ExitRoute> for shared::Exit {
    fn from(exit: ExitRoute) -> Self {
        match exit {
            ExitRoute::Reality => Self::Reality,
            ExitRoute::Cdn => Self::Cdn,
        }
    }
}

impl From<shared::ReconnectCause> for ReconnectCause {
    fn from(cause: shared::ReconnectCause) -> Self {
        match cause {
            shared::ReconnectCause::Exit => Self::Exit,
            shared::ReconnectCause::Stream => Self::Stream,
            shared::ReconnectCause::Tunnel => Self::Tunnel,
            shared::ReconnectCause::Network => Self::Network,
        }
    }
}

impl From<shared::RouteState> for RouteState {
    fn from(state: shared::RouteState) -> Self {
        match state {
            shared::RouteState::Through => Self::Through,
            shared::RouteState::Direct => Self::Direct,
            shared::RouteState::Waiting => Self::Waiting,
            shared::RouteState::Unreachable => Self::Unreachable,
            shared::RouteState::Bypassed => Self::Bypassed,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn full_over_cdn() -> shared::Selection {
        shared::Selection {
            profile: shared::Profile::Full,
            exit: shared::Exit::Cdn,
        }
    }

    #[test]
    fn test_status_from_agent_carries_connection_and_address() {
        let agent = AgentStatus {
            connection: ConnectionState::Reconnecting {
                selection: full_over_cdn(),
                since: Timestamp::from_unix_seconds(1_800_000_000),
                cause: Some(shared::ReconnectCause::Network),
            },
            selection: Some(full_over_cdn()),
            exits: vec![shared::Exit::Reality, shared::Exit::Cdn],
            routes: shared::Routes::default(),
            rules: shared::RuleCounts {
                always: 2,
                never: 3,
            },
            services_kept: 1,
            app_rules: shared::AppRuleStatus::default(),
            adapters: Vec::new(),
            adapter_enforcement: shared::AdapterEnforcement::NotYet,
            adapter_exceptions: Vec::new(),
            address: Some(Ipv4Addr::new(10, 66, 0, 202)),
            health: None,
            profiles: vec![ProfileStatus {
                id: format!("{}REQ=", "RERE".repeat(10)).parse().unwrap(),
                name: "home".parse().unwrap(),
                overlay: shared::Overlay::DEFAULT.network(),
                address: Ipv4Addr::new(10, 66, 0, 202),
                slot: Slot::new(2).unwrap(),
                selected: true,
                connection: ConnectionState::Off,
                refused: None,
                exit_up: Some(true),
                lan_direct: direct::HubLanDirect {
                    offer: Some(direct::LanDirectOffer::Offered),
                    problem: None,
                    peers: vec![Ipv4Addr::new(10, 66, 0, 12)],
                },
            }],
            max_profiles: 8,
            lan_direct: Some(true),
        };

        let status = Status::from(&agent);

        assert_eq!(status.max_hubs, 8);
        assert!(status.lan_direct);
        let hub = &status.hubs[0];
        assert_eq!(hub.lan_direct, Some(LanDirectOffer::Offered));
        assert_eq!(hub.direct_peers, ["10.66.0.12"]);
        assert_eq!(hub.id.parse(), Ok(agent.profiles[0].id));
        assert_eq!(
            (
                hub.name.as_str(),
                hub.overlay.as_str(),
                hub.slot,
                hub.selected
            ),
            ("home", "10.66.0.0/24", 2, true)
        );

        let selection = Selection {
            profile: Profile::Full,
            exit: ExitRoute::Cdn,
        };
        assert_eq!(
            status.connection,
            Connection::Reconnecting {
                selection,
                since: 1_800_000_000,
                cause: Some(ReconnectCause::Network),
            }
        );
        assert_eq!(status.selection, Some(selection));
        assert_eq!(status.exits, vec![ExitRoute::Reality, ExitRoute::Cdn]);
        assert_eq!((status.always_rules, status.never_rules), (2, 3));
        assert_eq!(status.address.as_deref(), Some("10.66.0.202"));
        assert_eq!(status.tunnel, None);
    }

    #[test]
    fn test_selection_round_trips_through_shared() {
        let selection = Selection {
            profile: Profile::Lan,
            exit: ExitRoute::Reality,
        };

        let shared: shared::Selection = selection.into();

        assert_eq!(Selection::from(shared), selection);
    }
}
