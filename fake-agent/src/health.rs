//! The health the fake agent reports with its status, and its diagnostics report, so the apps'
//! crash-loop, stale-stream and Diagnostics states can be shown without a real tunnel.

use std::{fmt, str::FromStr};

use contract::v1;
use shared::{
    AgentStatus, ConnectionState, ExitFailure, ExitHealth, HealthCheck, PortHealth, ProcessEntry,
    ProcessHealth, Profile, ReconnectCause, StreamHealth, Timestamp, TunnelHealth, status_text,
};

use crate::ParseError;

/// The supervised part whose health the fake reports.
const PART: &str = "wgframe";
/// What the crash-loop health reports as restarts in the last day.
const CRASH_LOOP_RESTARTS: u32 = 7;
/// How long the stale stream has been sending with no reply.
const SEND_ONLY_SECS: i64 = 40;
/// The handshake age the stale stream reports: past the agent's 180 s rule.
const STALE_HANDSHAKE_SECS: i64 = 200;
const FRESH_HANDSHAKE_SECS: i64 = 12;

/// Which health the fake reports while the tunnel is not off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HealthMode {
    /// Everything runs and the stream flows.
    #[default]
    Healthy,
    /// wgframe keeps stopping soon after each start.
    CrashLoop,
    /// The stream sends and gets nothing back; a reconnect names it as the cause.
    StaleStream,
}

impl HealthMode {
    /// Every mode, in the order the console's help lists them.
    pub const ALL: [Self; 3] = [Self::Healthy, Self::CrashLoop, Self::StaleStream];

    /// The name the console takes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "ok",
            Self::CrashLoop => "crash-loop",
            Self::StaleStream => "stale-stream",
        }
    }

    /// Why a reconnect happens in this mode.
    pub const fn reconnect_cause(self) -> ReconnectCause {
        match self {
            Self::StaleStream => ReconnectCause::Stream,
            Self::Healthy | Self::CrashLoop => ReconnectCause::Exit,
        }
    }
}

impl fmt::Display for HealthMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HealthMode {
    type Err = ParseError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == name)
            .ok_or_else(|| ParseError::new(format!("unknown health {name:?}")))
    }
}

/// The health check of `mode` in `connection`; `None` while off, as no check runs then.
pub fn check(mode: HealthMode, connection: ConnectionState, now: Timestamp) -> Option<HealthCheck> {
    let selection = connection.selection()?;
    let ago = |seconds: i64| Timestamp::from_unix_seconds(now.unix_seconds() - seconds);
    let overlay = selection.profile.uses_overlay();
    let down = matches!(connection, ConnectionState::Down { .. });
    let stream = match mode {
        HealthMode::StaleStream => StreamHealth::SendOnly {
            since: ago(SEND_ONLY_SECS),
        },
        HealthMode::Healthy | HealthMode::CrashLoop => StreamHealth::Flowing,
    };
    let handshake = match mode {
        HealthMode::StaleStream => STALE_HANDSHAKE_SECS,
        HealthMode::Healthy | HealthMode::CrashLoop => FRESH_HANDSHAKE_SECS,
    };
    let part = match mode {
        HealthMode::CrashLoop => ProcessHealth::CrashLoop {
            restarts_24h: CRASH_LOOP_RESTARTS,
        },
        HealthMode::Healthy | HealthMode::StaleStream => ProcessHealth::Running { restarts_24h: 0 },
    };
    Some(HealthCheck {
        checked_at: now,
        tunnel: overlay.then(|| TunnelHealth {
            up: true,
            mtu: Some(60000),
            latest_handshake: Some(ago(handshake)),
            received_bytes: 1_288_490_188,
            sent_bytes: 402_653_184,
            stream,
        }),
        frame_port: overlay.then_some(PortHealth::Listening),
        processes: if overlay {
            vec![ProcessEntry {
                name: PART.to_owned(),
                health: part,
            }]
        } else {
            Vec::new()
        },
        exit: Some(ExitHealth {
            exit: selection.exit,
            last_success: Some(ago(if down { 95 } else { FRESH_HANDSHAKE_SECS })),
            failures: if down { 3 } else { 0 },
            last_failure: down.then_some(ExitFailure::Timeout),
        }),
        router_tun_up: (selection.profile != Profile::Lan).then_some(true),
        legacy_services: Vec::new(),
    })
}

/// The fake's diagnostics report: what the real one holds, minus logs the fake does not keep.
pub fn report(client: &str, status: &AgentStatus, now: Timestamp) -> v1::DiagnosticsReport {
    let text = format!(
        "GrouPN diagnostics (fake agent, sample values)\n\
         App         {client}\n\n\
         Status and health\n-----------------\n{}\n\
         Agent log\n---------\n\
         The fake agent keeps no log; the real agent's last 2000 lines go here, redacted.\n",
        status_text::status(status, now)
    );
    v1::DiagnosticsReport {
        file_name: "GrouPN-diagnostics-fake-agent.txt".to_owned(),
        text,
    }
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Selection};

    use super::*;

    const NOW: Timestamp = Timestamp::from_unix_seconds(1_796_634_840);
    const FULL: Selection = Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };

    #[test]
    fn test_health_mode_names_round_trip() {
        for mode in HealthMode::ALL {
            assert_eq!(mode.as_str().parse::<HealthMode>(), Ok(mode));
        }
    }

    #[test]
    fn test_check_is_absent_while_off() {
        assert_eq!(check(HealthMode::Healthy, ConnectionState::Off, NOW), None);
    }

    #[test]
    fn test_crash_loop_and_stale_stream_report_their_states() {
        let connected = ConnectionState::Connected {
            selection: FULL,
            since: NOW,
        };

        let looping = check(HealthMode::CrashLoop, connected, NOW).unwrap();
        let stale = check(HealthMode::StaleStream, connected, NOW).unwrap();

        assert!(matches!(
            looping.processes[0].health,
            ProcessHealth::CrashLoop { restarts_24h: 7 }
        ));
        assert!(matches!(
            stale.tunnel.unwrap().stream,
            StreamHealth::SendOnly { .. }
        ));
        assert_eq!(
            HealthMode::StaleStream.reconnect_cause(),
            ReconnectCause::Stream
        );
    }
}
