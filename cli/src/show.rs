//! Plain-text views of what the agent answers. `status --json` prints every field instead.

use std::{fmt::Write, num::NonZeroU16};

use anyhow::{Context, Result};
use contract::{BundleSummary, v1};
use shared::{
    AgentStatus, AuditOutcome, ConnectionState, DeviceKind, ExitHealth, HealthCheck, LocalService,
    PortHealth, Presence, ProcessHealth, Protocol, Reachability, RouteState, RoutingRule,
    RuleImport, RuleListKind, RuleLists, Selection, SkipReason, StreamHealth, Timestamp,
    TunnelHealth,
    api::{AuditLog, PeerList, ServiceList},
};

/// The status, one field per line.
pub fn status(status: &AgentStatus, now: Timestamp) -> String {
    let mut text = String::new();
    let mut line = |name: &str, value: String| {
        let _ = writeln!(text, "{name:<12}{value}");
    };
    line("connection", connection(&status.connection, now));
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
    if let Some(health) = &status.health {
        for (name, value) in health_lines(health, now) {
            line(name, value);
        }
    }
    text
}

fn connection(state: &ConnectionState, now: Timestamp) -> String {
    match *state {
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
        ConnectionState::Reconnecting { selection, since } => format!(
            "reconnecting ({}) for {}",
            selection_text(selection),
            ago(since, now)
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
    if !health.legacy_services.is_empty() {
        lines.push(("legacy", health.legacy_services.join(", ")));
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
fn ago(since: Timestamp, now: Timestamp) -> String {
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

/// A rule as the lists show it and as `rules update` and `rules remove` take it.
pub fn rule(rule: &RoutingRule) -> String {
    rule.to_string()
}

/// Both lists, one rule per line, exact domains marked.
pub fn rules(rules: &RuleLists) -> String {
    let mut text = String::new();
    for kind in [RuleListKind::Always, RuleListKind::Never] {
        let _ = writeln!(text, "{kind}:");
        let list = rules.list(kind);
        if list.is_empty() {
            text.push_str("  (none)\n");
        }
        for entry in list {
            let exact = if matches!(entry, RoutingRule::Domain(_)) {
                "  (exact)"
            } else {
                ""
            };
            let _ = writeln!(text, "  {}{exact}", rule(entry));
        }
    }
    text
}

/// What a rules-file import added, or would add, and each line it skipped with the reason.
pub fn rule_import(report: &RuleImport, dry_run: bool) -> String {
    let verb = if dry_run { "would add" } else { "added" };
    let mut text = format!(
        "{verb} {} always and {} never\n",
        report.added.always, report.added.never
    );
    for skipped in &report.skipped {
        let reason = match &skipped.reason {
            SkipReason::AlreadyIn(list) => format!("already in {list}"),
            SkipReason::Invalid(error) => error.to_string(),
        };
        let _ = writeln!(
            text,
            "skipped line {}: {}, {reason}",
            skipped.line, skipped.text
        );
    }
    text
}

/// The audit log, newest first: when, the action, who signed it, and how it ended.
pub fn audit(log: &AuditLog, now: Timestamp) -> Result<String> {
    let mut text = String::new();
    if log.entries.is_empty() {
        text.push_str("(no entries)\n");
    }
    for entry in &log.entries {
        let signer = entry
            .signer
            .as_ref()
            .map_or("no admin key", |signer| signer.comment.as_str());
        let outcome = match &entry.outcome {
            AuditOutcome::Done => "done".to_owned(),
            AuditOutcome::Refused { reason } => format!("refused: {reason}"),
        };
        let _ = writeln!(
            text,
            "{:>8} ago  {}  {signer}  {outcome}",
            ago(entry.at, now),
            serde_json::to_string(&entry.action)?
        );
    }
    Ok(text)
}

/// Every peer, one per line: name, node or phone, address, presence, and published subnets.
pub fn peers(list: &PeerList, now: Timestamp) -> String {
    let mut text = String::new();
    if list.peers.is_empty() {
        text.push_str("(no peers)\n");
    }
    for status in &list.peers {
        let peer = &status.peer;
        let kind = match peer.kind() {
            DeviceKind::Node => "node",
            DeviceKind::App => "phone",
        };
        let presence = match status.presence {
            Presence::Online { last_handshake } => {
                format!("online, handshake {} ago", ago(last_handshake, now))
            }
            Presence::Offline {
                last_seen: Some(seen),
            } => format!("offline, last seen {} ago", ago(seen, now)),
            Presence::Offline { last_seen: None } => "offline, never seen".to_owned(),
        };
        let _ = write!(
            text,
            "{:<16}{kind:<7}{:<14}{presence}",
            peer.name().as_str(),
            peer.address().to_string()
        );
        if !peer.subnets().is_empty() {
            let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
            let _ = write!(text, ", publishes {}", subnets.join(", "));
        }
        text.push('\n');
    }
    text
}

/// A service's protocol and port as the CLI takes and shows them, such as `tcp/445`.
pub fn service_key(protocol: Protocol, port: NonZeroU16) -> String {
    let protocol = match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    };
    format!("{protocol}/{port}")
}

/// Every announced service, one per line: the peer, the port, the name and the last probe.
pub fn services(list: &ServiceList, now: Timestamp) -> String {
    let mut text = String::new();
    if list.services.is_empty() {
        text.push_str("(no services)\n");
    }
    for entry in &list.services {
        let spec = &entry.service;
        let reachability = match entry.reachability {
            Reachability::NotChecked => "not checked".to_owned(),
            Reachability::Checking => "checking".to_owned(),
            Reachability::Reachable { checked_at } => {
                format!("reachable {} ago", ago(checked_at, now))
            }
            Reachability::Unreachable { checked_at } => {
                format!("unreachable {} ago", ago(checked_at, now))
            }
        };
        let _ = writeln!(
            text,
            "{:<16}{:<11}{:<24}{reachability}",
            entry.peer.as_str(),
            service_key(spec.protocol, spec.port),
            spec.name.as_str()
        );
    }
    text
}

/// This device's services, announced or hidden.
pub fn local_services(services: &[LocalService]) -> String {
    let mut text = String::new();
    if services.is_empty() {
        text.push_str("(no services)\n");
    }
    for local in services {
        let spec = &local.service;
        let shown = if local.announced {
            "announced"
        } else {
            "hidden"
        };
        let _ = writeln!(
            text,
            "{:<11}{:<24}{shown}",
            service_key(spec.protocol, spec.port),
            spec.name.as_str()
        );
    }
    text
}

/// What a bundle is for.
pub fn bundle(summary: v1::BundleSummary) -> Result<String> {
    let summary = BundleSummary::try_from(summary)
        .context("the agent described the bundle in a way this build cannot read")?;
    let peer = &summary.peer;
    let exits: Vec<String> = summary.exits.iter().map(ToString::to_string).collect();
    let mut text = format!(
        "device      {} ({}), host {}\nexits       {}\n",
        peer.name(),
        peer.kind(),
        peer.host(),
        exits.join(", ")
    );
    if !peer.subnets().is_empty() {
        let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
        let _ = writeln!(text, "subnets     {}", subnets.join(", "));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Profile, RuleCounts};

    use super::*;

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
            routes: shared::Routes {
                lan: Some(RouteState::Through),
                internet: Some(RouteState::Through),
                always: None,
                never: None,
            },
            rules: RuleCounts {
                always: 2,
                never: 0,
            },
            address: Some("10.66.0.22".parse().unwrap()),
            health: None,
        };
        let text = status_text(&status);
        assert!(
            text.contains("connected (full via reality) for 1m 0s"),
            "{text}"
        );
        assert!(text.contains("routes      lan through the VPN, internet through the VPN"));
        assert!(text.contains("rules       2 always, 0 never"));
        assert!(text.contains("address     10.66.0.22"));
    }

    fn status_text(status: &AgentStatus) -> String {
        self::status(status, at(60))
    }

    #[test]
    fn test_bytes_scales_its_units() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(20 * 1024), "20 KiB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3072 MiB");
    }

    #[test]
    fn test_rule_import_lists_each_skipped_line_with_its_reason() {
        let mut lists = RuleLists::new();
        let report = lists.import(b"[always]\nexample.com\nexample.com\n[never]\n300.1.1.1\n");
        assert_eq!(
            rule_import(&report, true),
            "would add 1 always and 0 never\n\
             skipped line 3: example.com, already in always via VPN\n\
             skipped line 5: 300.1.1.1, \"300.1.1.1\" is not a valid address\n"
        );
        assert!(rule_import(&report, false).starts_with("added 1 always"));
    }
}
