//! The agent's status as plain text, one field per line: what `groupn status` prints and what
//! the diagnostics export holds.

use std::fmt::Write;

use crate::{
    status::{
        AgentStatus, ConnectionState, ExitHealth, HealthCheck, PortHealth, ProcessHealth,
        ReconnectCause, RouteState, Selection, StreamHealth, TunnelHealth,
    },
    time::Timestamp,
};

/// The status, one field per line, with durations counted up to `now`.
pub fn status(status: &AgentStatus, now: Timestamp) -> String {
    let mut text = String::new();
    let mut line = |name: &str, value: String| {
        let _ = writeln!(text, "{name:<12}{value}");
    };
    line(
        "connection",
        connection(&status.connection, status.services_kept, now),
    );
    if let Some(selection) = status.selection {
        line("selection", selection_text(selection));
    }
    if let Some(address) = status.address {
        line("address", address.to_string());
    }
    if !status.exits.is_empty() {
        let exits: Vec<String> = status.exits.iter().map(ToString::to_string).collect();
        line("exits", exits.join(", "));
    }
    let routes = [
        ("lan", status.routes.lan),
        ("internet", status.routes.internet),
        ("always", status.routes.always),
        ("never", status.routes.never),
    ];
    let routes: Vec<String> = routes
        .iter()
        .filter_map(|(name, state)| state.map(|state| format!("{name} {}", route(state))))
        .collect();
    if !routes.is_empty() {
        line("routes", routes.join(", "));
    }
    line(
        "rules",
        format!(
            "{} always, {} never",
            status.rules.always, status.rules.never
        ),
    );
    if status.services_kept > 0 && status.connection != ConnectionState::Off {
        line("services", format!("{} kept", status.services_kept));
    }
    if let Some(health) = &status.health {
        for (name, value) in health_lines(health, now) {
            line(name, value);
        }
    }
    text
}

/// "1 service kept" or "3 services kept".
fn kept_text(count: u32) -> String {
    let noun = if count == 1 { "service" } else { "services" };
    format!("{count} {noun} kept")
}

fn connection(state: &ConnectionState, services_kept: u32, now: Timestamp) -> String {
    match *state {
        ConnectionState::Off if services_kept > 0 => format!("off, {}", kept_text(services_kept)),
        ConnectionState::Off => "off".to_owned(),
        ConnectionState::Connecting { selection } => {
            format!("connecting ({})", selection_text(selection))
        }
        ConnectionState::Connected { selection, since } => {
            format!(
                "connected ({}) for {}",
                selection_text(selection),
                ago(since, now)
            )
        }
        ConnectionState::Reconnecting {
            selection,
            since,
            cause,
        } => format!(
            "reconnecting ({}) for {}{}",
            selection_text(selection),
            ago(since, now),
            cause.map_or("", cause_text)
        ),
        ConnectionState::Down { selection, since } => format!(
            "down ({}) for {}, always rules go direct",
            selection_text(selection),
            ago(since, now)
        ),
    }
}

fn selection_text(selection: Selection) -> String {
    format!("{} via {}", selection.profile, selection.exit)
}

fn cause_text(cause: ReconnectCause) -> &'static str {
    match cause {
        ReconnectCause::Exit => ", replacing the exit connection",
        ReconnectCause::Stream => ", replacing the stream (no reply)",
        ReconnectCause::Tunnel => ", bringing the tunnel back",
        ReconnectCause::Network => ", after a network change or wake",
    }
}

fn route(state: RouteState) -> &'static str {
    match state {
        RouteState::Through => "through the VPN",
        RouteState::Direct => "direct",
        RouteState::Waiting => "waiting",
        RouteState::Unreachable => "unreachable",
        RouteState::Bypassed => "bypassed (direct while down)",
    }
}

fn health_lines(health: &HealthCheck, now: Timestamp) -> Vec<(&'static str, String)> {
    let mut lines = vec![("checked", format!("{} ago", ago(health.checked_at, now)))];
    if let Some(tunnel) = &health.tunnel {
        lines.push(("wireguard", tunnel_text(tunnel, now)));
    }
    if let Some(port) = &health.frame_port {
        lines.push(("frame port", port_text(port)));
    }
    if let Some(exit) = &health.exit {
        lines.push(("exit", exit_text(exit, now)));
    }
    if let Some(up) = health.router_tun_up {
        lines.push(("router tun", if up { "up" } else { "down" }.to_owned()));
    }
    for process in &health.processes {
        let state = match process.health {
            ProcessHealth::Running { restarts_24h } => {
                format!("running, {restarts_24h} restarts in 24 h")
            }
            ProcessHealth::CrashLoop { restarts_24h } => {
                format!("crash loop, {restarts_24h} restarts in 24 h")
            }
            ProcessHealth::Stopped => "stopped".to_owned(),
        };
        lines.push(("process", format!("{}: {state}", process.name)));
    }
    lines
}

fn tunnel_text(tunnel: &TunnelHealth, now: Timestamp) -> String {
    let mut text = if tunnel.up { "up" } else { "down" }.to_owned();
    if let Some(mtu) = tunnel.mtu {
        let _ = write!(text, ", mtu {mtu}");
    }
    match tunnel.latest_handshake {
        Some(handshake) => {
            let _ = write!(text, ", handshake {} ago", ago(handshake, now));
        }
        None => text.push_str(", no handshake yet"),
    }
    let stream = match tunnel.stream {
        StreamHealth::Flowing => "flowing".to_owned(),
        StreamHealth::SendOnly { since } => format!("send-only for {}", ago(since, now)),
        StreamHealth::Idle => "idle".to_owned(),
        StreamHealth::Closed => "closed".to_owned(),
    };
    let _ = write!(
        text,
        ", stream {stream}, {} received, {} sent",
        bytes(tunnel.received_bytes),
        bytes(tunnel.sent_bytes)
    );
    text
}

fn port_text(port: &PortHealth) -> String {
    match port {
        PortHealth::Listening => "listening".to_owned(),
        PortHealth::NotListening => "not listening".to_owned(),
        PortHealth::InUse { by } => {
            format!("held by {}", by.as_deref().unwrap_or("another program"))
        }
    }
}

fn exit_text(exit: &ExitHealth, now: Timestamp) -> String {
    let mut text = exit.exit.to_string();
    match exit.last_success {
        Some(success) => {
            let _ = write!(text, ", last handshake {} ago", ago(success, now));
        }
        None => text.push_str(", no handshake yet"),
    }
    if exit.failures > 0 {
        let _ = write!(text, ", {} failures in a row", exit.failures);
    }
    if let Some(failure) = exit.last_failure {
        let _ = write!(text, ", last failure {failure:?}");
    }
    text
}

/// A duration such as `1h 2m`, `3m 4s` or `5s`, from `since` to `now`.
pub fn ago(since: Timestamp, now: Timestamp) -> String {
    let seconds = now.seconds_since(since).max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {seconds}s"),
        _ => format!("{hours}h {minutes}m"),
    }
}

fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = count;
    let mut unit = 0;
    while value >= 10 * 1024 && unit < UNITS.len() - 1 {
        value /= 1024;
        unit += 1;
    }
    format!("{value} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        profile::{Exit, Profile},
        rules::RuleCounts,
        status::Routes,
    };

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(seconds)
    }

    #[test]
    fn test_ago_scales_its_units() {
        assert_eq!(ago(at(100), at(105)), "5s");
        assert_eq!(ago(at(0), at(185)), "3m 5s");
        assert_eq!(ago(at(0), at(3 * 3600 + 120)), "3h 2m");
        assert_eq!(ago(at(10), at(5)), "0s");
    }

    #[test]
    fn test_status_connected_shows_selection_routes_and_rules() {
        let selection = Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        };
        let status = AgentStatus {
            connection: ConnectionState::Connected {
                selection,
                since: at(0),
            },
            selection: Some(selection),
            exits: vec![Exit::Reality],
            routes: Routes {
                lan: Some(RouteState::Through),
                internet: Some(RouteState::Through),
                always: None,
                never: None,
            },
            rules: RuleCounts {
                always: 2,
                never: 0,
            },
            services_kept: 0,
            address: Some("10.66.0.22".parse().unwrap()),
            health: None,
        };

        let text = self::status(&status, at(60));

        assert!(
            text.contains("connected (full via reality) for 1m 0s"),
            "{text}"
        );
        assert!(text.contains("routes      lan through the VPN, internet through the VPN"));
        assert!(text.contains("rules       2 always, 0 never"));
        assert!(text.contains("address     10.66.0.22"));
    }

    #[test]
    fn test_status_reconnecting_names_its_cause() {
        let selection = Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        };
        let status = AgentStatus {
            connection: ConnectionState::Reconnecting {
                selection,
                since: at(0),
                cause: Some(ReconnectCause::Network),
            },
            selection: Some(selection),
            exits: vec![Exit::Reality],
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept: 0,
            address: None,
            health: None,
        };

        let text = self::status(&status, at(3));

        assert!(
            text.contains("reconnecting (lan via reality) for 3s, after a network change or wake"),
            "{text}"
        );
    }

    fn off_keeping(services_kept: u32) -> AgentStatus {
        AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: Vec::new(),
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept,
            address: None,
            health: None,
        }
    }

    #[test]
    fn test_status_off_says_how_many_services_are_kept() {
        let none = self::status(&off_keeping(0), at(0));
        assert!(none.contains("connection  off\n"), "{none}");
        assert!(!none.contains("services"), "{none}");

        let one = self::status(&off_keeping(1), at(0));
        assert!(one.contains("connection  off, 1 service kept\n"), "{one}");
        assert!(!one.contains("\nservices"), "{one}");

        let three = self::status(&off_keeping(3), at(0));
        assert!(
            three.contains("connection  off, 3 services kept\n"),
            "{three}"
        );
    }

    #[test]
    fn test_status_connected_in_internet_lists_the_services_kept() {
        let selection = Selection {
            profile: Profile::Internet,
            exit: Exit::Reality,
        };
        let status = AgentStatus {
            connection: ConnectionState::Connected {
                selection,
                since: at(0),
            },
            selection: Some(selection),
            services_kept: 2,
            ..off_keeping(2)
        };

        let text = self::status(&status, at(60));

        assert!(
            text.contains("connected (internet via reality) for 1m 0s\n"),
            "{text}"
        );
        assert!(text.contains("services    2 kept\n"), "{text}");
    }

    #[test]
    fn test_bytes_scales_its_units() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(20 * 1024), "20 KiB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3072 MiB");
    }
}
