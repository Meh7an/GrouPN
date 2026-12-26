//! The status stream: connection state, routes and health.

use shared::{
    AdapterEnforcement, AgentStatus, AppEnforcement, AppRuleStatus, ConnectionState, Exit,
    ExitFailure, ExitHealth, HealthCheck, PortHealth, ProcessEntry, ProcessHealth, Profile,
    ProfileStatus, ReconnectCause, RouteState, Routes, Selection, StreamHealth, TunnelHealth,
    direct::{HubLanDirect, LanDirectOffer},
    tunnel::Slot,
};

use super::{
    EnumField, convert, convert_all, convert_optional, decode_enums, encode_all, encode_enums,
    number, optional_timestamp, parse, parse_address, required, required_timestamp, timestamp,
};
use crate::{
    MappingError,
    v1::{self, connection_state, port_health, process_health, stream_health},
};

enum_mapping!(Profile <=> Profile {
    Lan <=> Lan,
    Internet <=> Internet,
    Full <=> Full,
});

enum_mapping!(Exit <=> Exit {
    Reality <=> Reality,
    Cdn <=> Cdn,
});

enum_mapping!(ExitFailure <=> ExitFailure {
    Refused <=> Refused,
    Timeout <=> Timeout,
    Tls <=> Tls,
    Auth <=> Auth,
    Other <=> Other,
});

enum_mapping!(ReconnectCause <=> ReconnectCause {
    Exit <=> Exit,
    Stream <=> Stream,
    Tunnel <=> Tunnel,
    Network <=> Network,
});

enum_mapping!(RouteState <=> RouteState {
    Through <=> Through,
    Direct <=> Direct,
    Waiting <=> Waiting,
    Unreachable <=> Unreachable,
    Bypassed <=> Bypassed,
});

enum_mapping!(LanDirectOffer <=> LanDirectOffer {
    Offered <=> Offered,
    TurnedOff <=> TurnedOff,
    TooOld <=> TooOld,
});

impl From<Selection> for v1::Selection {
    fn from(selection: Selection) -> Self {
        Self {
            profile: selection.profile.encode(),
            exit: selection.exit.encode(),
        }
    }
}

impl TryFrom<v1::Selection> for Selection {
    type Error = MappingError;

    fn try_from(selection: v1::Selection) -> Result<Self, Self::Error> {
        Ok(Self {
            profile: Profile::decode(selection.profile, "Selection.profile")?,
            exit: Exit::decode(selection.exit, "Selection.exit")?,
        })
    }
}

impl From<ConnectionState> for v1::ConnectionState {
    fn from(connection: ConnectionState) -> Self {
        use connection_state::{Connected, Connecting, Down, Off, Reconnecting, State};

        let state = match connection {
            ConnectionState::Off => State::Off(Off {}),
            ConnectionState::Connecting { selection } => State::Connecting(Connecting {
                selection: Some(selection.into()),
            }),
            ConnectionState::Connected { selection, since } => State::Connected(Connected {
                selection: Some(selection.into()),
                since: Some(timestamp(since)),
            }),
            ConnectionState::Reconnecting {
                selection,
                since,
                cause,
            } => State::Reconnecting(Reconnecting {
                selection: Some(selection.into()),
                since: Some(timestamp(since)),
                cause: cause.map(EnumField::encode),
            }),
            ConnectionState::Down { selection, since } => State::Down(Down {
                selection: Some(selection.into()),
                since: Some(timestamp(since)),
            }),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::ConnectionState> for ConnectionState {
    type Error = MappingError;

    fn try_from(connection: v1::ConnectionState) -> Result<Self, Self::Error> {
        use connection_state::State;

        const SELECTION: &str = "ConnectionState.selection";
        const SINCE: &str = "ConnectionState.since";
        Ok(match required(connection.state, "ConnectionState.state")? {
            State::Off(_) => Self::Off,
            State::Connecting(state) => Self::Connecting {
                selection: convert(state.selection, SELECTION)?,
            },
            State::Connected(state) => Self::Connected {
                selection: convert(state.selection, SELECTION)?,
                since: required_timestamp(state.since, SINCE)?,
            },
            State::Reconnecting(state) => Self::Reconnecting {
                selection: convert(state.selection, SELECTION)?,
                since: required_timestamp(state.since, SINCE)?,
                cause: state
                    .cause
                    .map(|cause| ReconnectCause::decode(cause, "ConnectionState.cause"))
                    .transpose()?,
            },
            State::Down(state) => Self::Down {
                selection: convert(state.selection, SELECTION)?,
                since: required_timestamp(state.since, SINCE)?,
            },
        })
    }
}

impl From<Routes> for v1::Routes {
    fn from(routes: Routes) -> Self {
        Self {
            lan: routes.lan.map(EnumField::encode),
            internet: routes.internet.map(EnumField::encode),
            always: routes.always.map(EnumField::encode),
            never: routes.never.map(EnumField::encode),
        }
    }
}

impl TryFrom<v1::Routes> for Routes {
    type Error = MappingError;

    fn try_from(routes: v1::Routes) -> Result<Self, Self::Error> {
        let read = |value: Option<i32>, field| {
            value
                .map(|value| RouteState::decode(value, field))
                .transpose()
        };
        Ok(Self {
            lan: read(routes.lan, "Routes.lan")?,
            internet: read(routes.internet, "Routes.internet")?,
            always: read(routes.always, "Routes.always")?,
            never: read(routes.never, "Routes.never")?,
        })
    }
}

impl From<StreamHealth> for v1::StreamHealth {
    fn from(health: StreamHealth) -> Self {
        use stream_health::{Closed, Flowing, Idle, SendOnly, State};

        let state = match health {
            StreamHealth::Flowing => State::Flowing(Flowing {}),
            StreamHealth::SendOnly { since } => State::SendOnly(SendOnly {
                since: Some(timestamp(since)),
            }),
            StreamHealth::Idle => State::Idle(Idle {}),
            StreamHealth::Closed => State::Closed(Closed {}),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::StreamHealth> for StreamHealth {
    type Error = MappingError;

    fn try_from(health: v1::StreamHealth) -> Result<Self, Self::Error> {
        use stream_health::State;

        Ok(match required(health.state, "StreamHealth.state")? {
            State::Flowing(_) => Self::Flowing,
            State::SendOnly(state) => Self::SendOnly {
                since: required_timestamp(state.since, "StreamHealth.SendOnly.since")?,
            },
            State::Idle(_) => Self::Idle,
            State::Closed(_) => Self::Closed,
        })
    }
}

impl From<PortHealth> for v1::PortHealth {
    fn from(health: PortHealth) -> Self {
        use port_health::{InUse, Listening, NotListening, State};

        let state = match health {
            PortHealth::Listening => State::Listening(Listening {}),
            PortHealth::NotListening => State::NotListening(NotListening {}),
            PortHealth::InUse { by } => State::InUse(InUse { by }),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::PortHealth> for PortHealth {
    type Error = MappingError;

    fn try_from(health: v1::PortHealth) -> Result<Self, Self::Error> {
        use port_health::State;

        Ok(match required(health.state, "PortHealth.state")? {
            State::Listening(_) => Self::Listening,
            State::NotListening(_) => Self::NotListening,
            State::InUse(state) => Self::InUse { by: state.by },
        })
    }
}

impl From<ProcessHealth> for v1::ProcessHealth {
    fn from(health: ProcessHealth) -> Self {
        use process_health::{CrashLoop, Running, State, Stopped};

        let state = match health {
            ProcessHealth::Running { restarts_24h } => State::Running(Running { restarts_24h }),
            ProcessHealth::CrashLoop { restarts_24h } => {
                State::CrashLoop(CrashLoop { restarts_24h })
            }
            ProcessHealth::Stopped => State::Stopped(Stopped {}),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::ProcessHealth> for ProcessHealth {
    type Error = MappingError;

    fn try_from(health: v1::ProcessHealth) -> Result<Self, Self::Error> {
        use process_health::State;

        Ok(match required(health.state, "ProcessHealth.state")? {
            State::Running(state) => Self::Running {
                restarts_24h: state.restarts_24h,
            },
            State::CrashLoop(state) => Self::CrashLoop {
                restarts_24h: state.restarts_24h,
            },
            State::Stopped(_) => Self::Stopped,
        })
    }
}

impl From<ProcessEntry> for v1::ProcessEntry {
    fn from(entry: ProcessEntry) -> Self {
        Self {
            name: entry.name,
            health: Some(entry.health.into()),
        }
    }
}

impl TryFrom<v1::ProcessEntry> for ProcessEntry {
    type Error = MappingError;

    fn try_from(entry: v1::ProcessEntry) -> Result<Self, Self::Error> {
        Ok(Self {
            name: entry.name,
            health: convert(entry.health, "ProcessEntry.health")?,
        })
    }
}

impl From<ExitHealth> for v1::ExitHealth {
    fn from(health: ExitHealth) -> Self {
        Self {
            exit: health.exit.encode(),
            last_success: health.last_success.map(timestamp),
            failures: health.failures,
            last_failure: health.last_failure.map(EnumField::encode),
        }
    }
}

impl TryFrom<v1::ExitHealth> for ExitHealth {
    type Error = MappingError;

    fn try_from(health: v1::ExitHealth) -> Result<Self, Self::Error> {
        Ok(Self {
            exit: Exit::decode(health.exit, "ExitHealth.exit")?,
            last_success: optional_timestamp(health.last_success, "ExitHealth.last_success")?,
            failures: health.failures,
            last_failure: health
                .last_failure
                .map(|failure| ExitFailure::decode(failure, "ExitHealth.last_failure"))
                .transpose()?,
        })
    }
}

impl From<TunnelHealth> for v1::TunnelHealth {
    fn from(tunnel: TunnelHealth) -> Self {
        Self {
            up: tunnel.up,
            mtu: tunnel.mtu.map(u32::from),
            latest_handshake: tunnel.latest_handshake.map(timestamp),
            received_bytes: tunnel.received_bytes,
            sent_bytes: tunnel.sent_bytes,
            stream: Some(tunnel.stream.into()),
        }
    }
}

impl TryFrom<v1::TunnelHealth> for TunnelHealth {
    type Error = MappingError;

    fn try_from(tunnel: v1::TunnelHealth) -> Result<Self, Self::Error> {
        Ok(Self {
            up: tunnel.up,
            mtu: tunnel
                .mtu
                .map(|mtu| number(mtu, "TunnelHealth.mtu"))
                .transpose()?,
            latest_handshake: optional_timestamp(
                tunnel.latest_handshake,
                "TunnelHealth.latest_handshake",
            )?,
            received_bytes: tunnel.received_bytes,
            sent_bytes: tunnel.sent_bytes,
            stream: convert(tunnel.stream, "TunnelHealth.stream")?,
        })
    }
}

impl From<HealthCheck> for v1::HealthCheck {
    fn from(health: HealthCheck) -> Self {
        Self {
            checked_at: Some(timestamp(health.checked_at)),
            tunnel: health.tunnel.map(Into::into),
            frame_port: health.frame_port.map(Into::into),
            processes: encode_all(health.processes),
            exit: health.exit.map(Into::into),
            router_tun_up: health.router_tun_up,
            router_problem: health.router_problem,
            ..Self::default()
        }
    }
}

impl TryFrom<v1::HealthCheck> for HealthCheck {
    type Error = MappingError;

    fn try_from(health: v1::HealthCheck) -> Result<Self, Self::Error> {
        Ok(Self {
            checked_at: required_timestamp(health.checked_at, "HealthCheck.checked_at")?,
            tunnel: convert_optional(health.tunnel)?,
            frame_port: convert_optional(health.frame_port)?,
            processes: convert_all(health.processes)?,
            exit: convert_optional(health.exit)?,
            router_tun_up: health.router_tun_up,
            router_problem: health.router_problem,
        })
    }
}

impl From<AppEnforcement> for v1::AppEnforcement {
    fn from(enforcement: AppEnforcement) -> Self {
        match enforcement {
            AppEnforcement::Exact => Self::Exact,
            AppEnforcement::BestEffort => Self::BestEffort,
            AppEnforcement::NotYet => Self::NotYet,
        }
    }
}

impl From<AdapterEnforcement> for v1::AdapterEnforcement {
    fn from(enforcement: AdapterEnforcement) -> Self {
        match enforcement {
            AdapterEnforcement::Exact => Self::Exact,
            AdapterEnforcement::BestEffort => Self::BestEffort,
            AdapterEnforcement::NotYet => Self::NotYet,
        }
    }
}

/// Reads how far adapter rules are enforced; one that is not reported reads as not yet, since an
/// agent that does not report it enforces nothing.
fn adapter_enforcement(value: i32) -> Result<AdapterEnforcement, MappingError> {
    let enforcement =
        v1::AdapterEnforcement::try_from(value).map_err(|_| MappingError::UnknownValue {
            field: "AgentStatus.adapter_enforcement",
            value,
        })?;
    Ok(match enforcement {
        v1::AdapterEnforcement::Unspecified | v1::AdapterEnforcement::NotYet => {
            AdapterEnforcement::NotYet
        }
        v1::AdapterEnforcement::Exact => AdapterEnforcement::Exact,
        v1::AdapterEnforcement::BestEffort => AdapterEnforcement::BestEffort,
    })
}

impl From<AppRuleStatus> for v1::AppRuleStatus {
    fn from(status: AppRuleStatus) -> Self {
        Self {
            stored: status.stored,
            active: status.active,
            enforcement: v1::AppEnforcement::from(status.enforcement).into(),
            not_enforceable: status
                .not_enforceable
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

/// Reads the status of the application rules; an enforcement that is not reported reads as not
/// yet, since an agent that does not report it enforces nothing.
impl TryFrom<v1::AppRuleStatus> for AppRuleStatus {
    type Error = MappingError;

    fn try_from(status: v1::AppRuleStatus) -> Result<Self, Self::Error> {
        let enforcement = v1::AppEnforcement::try_from(status.enforcement).map_err(|_| {
            MappingError::UnknownValue {
                field: "AppRuleStatus.enforcement",
                value: status.enforcement,
            }
        })?;
        let not_enforceable = status
            .not_enforceable
            .iter()
            .map(|id| {
                id.parse().map_err(|source| MappingError::Invalid {
                    field: "AppRuleStatus.not_enforceable",
                    source,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            stored: status.stored,
            active: status.active,
            enforcement: match enforcement {
                v1::AppEnforcement::Unspecified | v1::AppEnforcement::NotYet => {
                    AppEnforcement::NotYet
                }
                v1::AppEnforcement::Exact => AppEnforcement::Exact,
                v1::AppEnforcement::BestEffort => AppEnforcement::BestEffort,
            },
            not_enforceable,
        })
    }
}

impl From<AgentStatus> for v1::AgentStatus {
    fn from(status: AgentStatus) -> Self {
        Self {
            connection: Some(status.connection.into()),
            selection: status.selection.map(Into::into),
            exits: encode_enums(status.exits),
            routes: Some(status.routes.into()),
            rules: Some(status.rules.into()),
            address: status.address.map(|address| address.to_string()),
            health: status.health.map(Into::into),
            services_kept: status.services_kept,
            app_rules: Some(status.app_rules.into()),
            adapters: encode_all(status.adapters),
            adapter_enforcement: v1::AdapterEnforcement::from(status.adapter_enforcement).into(),
            adapter_exceptions: encode_all(status.adapter_exceptions),
            profiles: encode_all(status.profiles),
            max_profiles: status.max_profiles,
            lan_direct: status.lan_direct,
        }
    }
}

impl From<HubLanDirect> for v1::HubLanDirect {
    fn from(state: HubLanDirect) -> Self {
        Self {
            offer: state.offer.map(EnumField::encode).unwrap_or_default(),
            problem: state.problem,
            peers: state.peers.iter().map(ToString::to_string).collect(),
        }
    }
}

impl TryFrom<v1::HubLanDirect> for HubLanDirect {
    type Error = MappingError;

    fn try_from(state: v1::HubLanDirect) -> Result<Self, Self::Error> {
        let asked = state.offer != i32::from(v1::LanDirectOffer::Unspecified);
        Ok(Self {
            offer: asked
                .then(|| LanDirectOffer::decode(state.offer, "HubLanDirect.offer"))
                .transpose()?,
            problem: state.problem,
            peers: state
                .peers
                .iter()
                .map(|address| parse_address(address, "HubLanDirect.peers"))
                .collect::<Result<_, _>>()?,
        })
    }
}

impl From<ProfileStatus> for v1::ProfileStatus {
    fn from(status: ProfileStatus) -> Self {
        Self {
            id: status.id.to_text(),
            name: status.name.to_string(),
            overlay: status.overlay.to_string(),
            address: status.address.to_string(),
            slot: u32::from(status.slot.index()),
            selected: status.selected,
            connection: Some(status.connection.into()),
            refused: status.refused,
            exit_up: status.exit_up,
            lan_direct: Some(status.lan_direct.into()),
        }
    }
}

impl TryFrom<v1::ProfileStatus> for ProfileStatus {
    type Error = MappingError;

    fn try_from(status: v1::ProfileStatus) -> Result<Self, Self::Error> {
        let slot = Slot::new(number(status.slot, "ProfileStatus.slot")?).map_err(|source| {
            MappingError::Invalid {
                field: "ProfileStatus.slot",
                source,
            }
        })?;
        Ok(Self {
            id: parse(&status.id, "ProfileStatus.id")?,
            name: parse(&status.name, "ProfileStatus.name")?,
            overlay: parse(&status.overlay, "ProfileStatus.overlay")?,
            address: parse_address(&status.address, "ProfileStatus.address")?,
            slot,
            selected: status.selected,
            connection: convert(status.connection, "ProfileStatus.connection")?,
            refused: status.refused,
            exit_up: status.exit_up,
            lan_direct: convert_optional(status.lan_direct)?.unwrap_or_default(),
        })
    }
}

impl TryFrom<v1::AgentStatus> for AgentStatus {
    type Error = MappingError;

    fn try_from(status: v1::AgentStatus) -> Result<Self, Self::Error> {
        Ok(Self {
            connection: convert(status.connection, "AgentStatus.connection")?,
            selection: convert_optional(status.selection)?,
            exits: decode_enums(status.exits, "AgentStatus.exits")?,
            routes: convert(status.routes, "AgentStatus.routes")?,
            rules: required(status.rules, "AgentStatus.rules")?.into(),
            services_kept: status.services_kept,
            app_rules: convert_optional(status.app_rules)?.unwrap_or_default(),
            adapters: convert_all(status.adapters)?,
            adapter_enforcement: adapter_enforcement(status.adapter_enforcement)?,
            adapter_exceptions: convert_all(status.adapter_exceptions)?,
            address: status
                .address
                .map(|address| parse_address(&address, "AgentStatus.address"))
                .transpose()?,
            health: convert_optional(status.health)?,
            profiles: convert_all(status.profiles)?,
            max_profiles: status.max_profiles,
            lan_direct: status.lan_direct,
        })
    }
}
