//! The agent's status as plain text, one field per line: what `groupn status` prints and what
//! the diagnostics export holds.

use std::fmt::Write;

use crate::{
    adapter::{AdapterSkip, AdapterStatus},
    adapter_exception::{AdapterExceptionStatus, PreferredAdapter},
    direct::LanDirectOffer,
    status::{
        AdapterEnforcement, AgentStatus, AppEnforcement, AppRuleStatus, ConnectionState,
        ExitHealth, HealthCheck, PortHealth, ProcessHealth, ProfileStatus, ReconnectCause,
        RouteState, Selection, StreamHealth, TunnelHealth,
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
        connection(&status.connection, &off_text(status), now),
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
    if status.app_rules.stored > 0 {
        line("app rules", app_rules_text(&status.app_rules));
    }
    line(
        "adapters",
        adapters_text(&status.adapters, status.adapter_enforcement),
    );
    for exception in &status.adapter_exceptions {
        let best_effort = match status.exception_enforcement() {
            AdapterEnforcement::BestEffort => " (best-effort)",
            AdapterEnforcement::Exact | AdapterEnforcement::NotYet => "",
        };
        line(
            "app adapter",
            format!(
                "{}: {}{best_effort}",
                exception.app,
                exception_text(status, exception)
            ),
        );
    }
    if status.services_kept > 0 && status.connection != ConnectionState::Off {
        line("services", format!("{} kept", status.services_kept));
    }
    if let Some(on) = status.lan_direct {
        line("lan direct", lan_direct_text(on, &status.profiles));
    }
    if let Some(health) = &status.health {
        for (name, value) in health_lines(health, now) {
            line(name, value);
        }
    }
    text
}

/// What the LAN direct line says: off, or the peers that are direct now and why a hub takes no
/// part.
fn lan_direct_text(on: bool, hubs: &[ProfileStatus]) -> String {
    if !on {
        return "off".to_owned();
    }
    let direct: Vec<String> = hubs
        .iter()
        .flat_map(|hub| &hub.lan_direct.peers)
        .map(ToString::to_string)
        .collect();
    let mut text = if direct.is_empty() {
        "on, no peer is direct now".to_owned()
    } else {
        format!("on, direct now: {}", direct.join(", "))
    };
    for hub in hubs {
        let name = &hub.name;
        if let Some(problem) = &hub.lan_direct.problem {
            let _ = write!(text, "; {name}: {problem}");
        }
        match hub.lan_direct.offer {
            Some(LanDirectOffer::TurnedOff) => {
                let _ = write!(text, "; {name} has it turned off");
            }
            Some(LanDirectOffer::TooOld) => {
                let _ = write!(text, "; {name} is too old for it");
            }
            Some(LanDirectOffer::Offered) | None => {}
        }
    }
    text
}

/// What the adapters line says: which adapter carries the tunnel and direct traffic, and how many
/// are known; that none is known; or that this device's agent does not enforce adapter rules yet,
/// which is the case until its OS reads and binds them.
fn adapters_text(adapters: &[AdapterStatus], enforcement: AdapterEnforcement) -> String {
    if !enforcement.is_enforced() {
        return "not enforced on this device yet".to_owned();
    }
    let known = adapters.iter().filter(|adapter| adapter.present).count();
    if known == 0 {
        return "none known".to_owned();
    }
    let carrying = |wanted: fn(&AdapterStatus) -> bool| {
        adapters
            .iter()
            .find(|adapter| adapter.present && wanted(adapter))
            .map(|adapter| adapter.name.as_str())
    };
    let tunnel = carrying(|adapter| adapter.carries_tunnel);
    let direct = carrying(|adapter| adapter.carries_direct);
    let carried = match (tunnel, direct) {
        (Some(tunnel), Some(direct)) if tunnel == direct => {
            format!("{tunnel} carries the tunnel and direct traffic")
        }
        (None, None) => "no adapter in use".to_owned(),
        (tunnel, direct) => format!(
            "the tunnel is on {}, direct traffic on {}",
            tunnel.unwrap_or("no adapter"),
            direct.unwrap_or("no adapter")
        ),
    };
    let best_effort = match enforcement {
        AdapterEnforcement::BestEffort => ", best-effort",
        AdapterEnforcement::Exact | AdapterEnforcement::NotYet => "",
    };
    format!("{carried} ({known} known{best_effort})")
}

/// What becomes of one of `status`'s adapter exceptions now: the preferred adapter its new
/// connections use, or that they follow the device's order, with why each adapter before the one
/// in use is not used, and the hubs that do not answer through one.
pub fn exception_text(status: &AgentStatus, exception: &AdapterExceptionStatus) -> String {
    if exception.not_enforceable {
        return "cannot be enforced here".to_owned();
    }
    if !status.exception_enforcement().is_enforced() {
        return "not enforced on this device yet".to_owned();
    }
    let label = |adapter: &PreferredAdapter| {
        if adapter.name.is_empty() {
            adapter.id.to_string()
        } else {
            adapter.name.clone()
        }
    };
    let in_use = |adapter: &PreferredAdapter| exception.in_use.as_ref() == Some(&adapter.id);
    let mut text = match exception.adapters.iter().find(|adapter| in_use(adapter)) {
        Some(adapter) => format!("uses {}", label(adapter)),
        None => "uses the device's adapter order".to_owned(),
    };
    for adapter in exception
        .adapters
        .iter()
        .take_while(|adapter| !in_use(adapter))
    {
        let why = match adapter.skipped {
            _ if !adapter.present => "not present now".to_owned(),
            Some(AdapterSkip::Failing) => "connections failed through it".to_owned(),
            Some(skip) => skip.to_string(),
            None => "not ready long enough yet".to_owned(),
        };
        let _ = write!(text, "; {}: {why}", label(adapter));
    }
    for adapter in &exception.adapters {
        for hub in &adapter.failing_hubs {
            let name = status
                .profiles
                .iter()
                .find(|profile| profile.id == *hub)
                .map_or_else(|| hub.to_text(), |profile| profile.name.to_string());
            let _ = write!(text, "; {name} does not answer through {}", label(adapter));
        }
    }
    text
}

/// "1 service kept" or "3 services kept".
fn kept_text(count: u32) -> String {
    let noun = if count == 1 { "service" } else { "services" };
    format!("{count} {noun} kept")
}

/// "1 app rule active" or "3 app rules active".
fn active_text(count: u32) -> String {
    let noun = if count == 1 { "app rule" } else { "app rules" };
    format!("{count} {noun} active")
}

/// What the app rules line says: the rules the agent acts on, or that it only keeps them.
fn app_rules_text(app_rules: &AppRuleStatus) -> String {
    let mut text = enforcement_text(app_rules);
    if !app_rules.not_enforceable.is_empty() {
        let _ = write!(
            text,
            "; {} cannot be enforced here",
            app_rules.not_enforceable.len()
        );
    }
    text
}

fn enforcement_text(app_rules: &AppRuleStatus) -> String {
    match app_rules.enforcement {
        AppEnforcement::NotYet => format!(
            "{} stored, not enforced on this device yet",
            app_rules.stored
        ),
        AppEnforcement::Exact => {
            format!("{} stored, {} active", app_rules.stored, app_rules.active)
        }
        AppEnforcement::BestEffort => format!(
            "{} stored, {} active (best-effort)",
            app_rules.stored, app_rules.active
        ),
    }
}

/// The state while off: "off", and what stays active meanwhile, as in "off, 2 services kept",
/// "off, 1 app rule active" or "off, 1 app adapter exception active".
fn off_text(status: &AgentStatus) -> String {
    let mut text = "off".to_owned();
    if status.services_kept > 0 {
        text.push_str(&format!(", {}", kept_text(status.services_kept)));
    }
    if status.app_rules.active > 0 {
        text.push_str(&format!(", {}", active_text(status.app_rules.active)));
    }
    match status.active_exceptions() {
        0 => {}
        1 => text.push_str(", 1 app adapter exception active"),
        count => text.push_str(&format!(", {count} app adapter exceptions active")),
    }
    text
}

fn connection(state: &ConnectionState, off: &str, now: Timestamp) -> String {
    match *state {
        ConnectionState::Off => off.to_owned(),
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
    if let Some(problem) = &health.router_problem {
        lines.push(("router", format!("not applied: {problem}")));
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
        direct::HubLanDirect,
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
            app_rules: AppRuleStatus::default(),
            adapters: Vec::new(),
            adapter_enforcement: AdapterEnforcement::NotYet,
            adapter_exceptions: Vec::new(),
            address: Some("10.66.0.22".parse().unwrap()),
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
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
            app_rules: AppRuleStatus::default(),
            adapters: Vec::new(),
            adapter_enforcement: AdapterEnforcement::NotYet,
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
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
            app_rules: AppRuleStatus::default(),
            adapters: Vec::new(),
            adapter_enforcement: AdapterEnforcement::NotYet,
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
        }
    }

    fn hub(name: &str, lan_direct: HubLanDirect) -> ProfileStatus {
        ProfileStatus {
            id: crate::ProfileId::from_hub_key(crate::WgPublicKey::from_bytes([1; 32])),
            name: name.parse().unwrap(),
            overlay: "10.66.0.0/24".parse().unwrap(),
            address: "10.66.0.22".parse().unwrap(),
            slot: crate::tunnel::Slot::FIRST,
            selected: true,
            connection: ConnectionState::Off,
            refused: None,
            exit_up: None,
            lan_direct,
        }
    }

    #[test]
    fn test_status_says_which_peers_are_direct_and_why_a_hub_takes_no_part() {
        let part = |offer| HubLanDirect {
            offer: Some(offer),
            ..HubLanDirect::default()
        };
        let status = |lan_direct, profiles| AgentStatus {
            lan_direct,
            profiles,
            ..off_keeping(0)
        };
        let direct = HubLanDirect {
            peers: vec!["10.66.0.12".parse().unwrap()],
            ..part(LanDirectOffer::Offered)
        };
        let blocked = HubLanDirect {
            problem: Some("nft is not installed".to_owned()),
            ..part(LanDirectOffer::Offered)
        };
        let hubs = vec![
            hub("home", direct),
            hub("office", part(LanDirectOffer::TurnedOff)),
            hub("lab", part(LanDirectOffer::TooOld)),
            hub("den", blocked),
            hub("away", HubLanDirect::default()),
        ];

        let on = self::status(&status(Some(true), hubs.clone()), at(0));
        let off = self::status(&status(Some(false), hubs), at(0));
        let older = self::status(&status(None, Vec::new()), at(0));

        assert!(
            on.contains(
                "lan direct  on, direct now: 10.66.0.12; office has it turned off; \
                 lab is too old for it; den: nft is not installed\n"
            ),
            "{on}"
        );
        assert!(off.contains("lan direct  off\n"), "{off}");
        assert!(!older.contains("lan direct"), "{older}");
    }

    fn adapter(name: &str, carries: bool) -> AdapterStatus {
        AdapterStatus {
            id: name.parse().unwrap(),
            name: name.to_owned(),
            kind: Some(crate::adapter::AdapterKind::Wired),
            present: true,
            usable: true,
            rule: crate::adapter::AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: carries,
            carries_direct: carries,
        }
    }

    fn enforcing(adapters: Vec<AdapterStatus>) -> AgentStatus {
        AgentStatus {
            adapters,
            adapter_enforcement: AdapterEnforcement::Exact,
            ..off_keeping(0)
        }
    }

    #[test]
    fn test_status_adapters_line_says_the_rules_are_not_enforced_where_the_agent_does_not() {
        let text = self::status(&off_keeping(0), at(0));

        assert!(
            text.contains("adapters    not enforced on this device yet\n"),
            "{text}"
        );
    }

    #[test]
    fn test_status_adapters_line_says_none_known_when_enforced_and_none_is_read() {
        let text = self::status(&enforcing(Vec::new()), at(0));

        assert!(text.contains("adapters    none known\n"), "{text}");
    }

    #[test]
    fn test_status_adapters_line_names_the_carrier_and_counts_the_present_ones() {
        let mut absent = adapter("gone", false);
        absent.present = false;
        let status = enforcing(vec![adapter("eth0", true), adapter("wlan0", false), absent]);

        let text = self::status(&status, at(0));

        assert!(
            text.contains("adapters    eth0 carries the tunnel and direct traffic (2 known)\n"),
            "{text}"
        );
    }

    #[test]
    fn test_status_adapters_line_marks_a_best_effort_enforcement() {
        let status = AgentStatus {
            adapter_enforcement: AdapterEnforcement::BestEffort,
            ..enforcing(vec![adapter("eth0", true)])
        };

        let text = self::status(&status, at(0));

        assert!(
            text.contains(
                "adapters    eth0 carries the tunnel and direct traffic (1 known, best-effort)\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn test_status_adapters_line_says_when_no_adapter_is_in_use() {
        let status = enforcing(vec![adapter("eth0", false)]);

        let text = self::status(&status, at(0));

        assert!(
            text.contains("adapters    no adapter in use (1 known)\n"),
            "{text}"
        );
    }

    #[test]
    fn test_status_adapters_line_names_both_when_the_two_kinds_of_traffic_are_apart() {
        let mut tunnel = adapter("eth0", false);
        tunnel.carries_tunnel = true;
        let mut direct = adapter("wlan0", false);
        direct.carries_direct = true;
        let status = enforcing(vec![tunnel, direct]);

        let text = self::status(&status, at(0));

        assert!(
            text.contains("adapters    the tunnel is on eth0, direct traffic on wlan0 (2 known)\n"),
            "{text}"
        );
    }

    fn preferred(name: &str, skipped: Option<AdapterSkip>) -> PreferredAdapter {
        PreferredAdapter {
            id: name.parse().unwrap(),
            name: name.to_owned(),
            present: true,
            skipped,
            failing_hubs: Vec::new(),
        }
    }

    fn preferring(adapters: Vec<PreferredAdapter>, in_use: Option<&str>) -> AgentStatus {
        AgentStatus {
            app_rules: AppRuleStatus {
                enforcement: AppEnforcement::Exact,
                ..AppRuleStatus::default()
            },
            selection: Some(Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            adapter_exceptions: vec![AdapterExceptionStatus {
                app: "/usr/bin/firefox".parse().unwrap(),
                adapters,
                in_use: in_use.map(|id| id.parse().unwrap()),
                not_enforceable: false,
            }],
            ..enforcing(vec![adapter("eth0", true)])
        }
    }

    #[test]
    fn test_status_names_the_adapter_an_application_uses_and_counts_it_while_off() {
        let status = preferring(vec![preferred("wlan0", None)], Some("wlan0"));

        let text = self::status(&status, at(0));

        assert!(
            text.contains("connection  off, 1 app adapter exception active\n"),
            "{text}"
        );
        assert!(
            text.contains("app adapter /usr/bin/firefox: uses wlan0\n"),
            "{text}"
        );
    }

    #[test]
    fn test_status_says_why_each_adapter_before_the_one_in_use_is_not_used() {
        let mut gone = preferred("usb0", None);
        gone.present = false;
        gone.name = String::new();
        let mut last = preferred("eth1", None);
        last.failing_hubs = vec![hub("home", HubLanDirect::default()).id];
        let mut status = preferring(
            vec![
                preferred("wlan0", Some(AdapterSkip::LinkDown)),
                gone,
                preferred("eth2", Some(AdapterSkip::Failing)),
                last,
            ],
            Some("eth1"),
        );
        status.profiles = vec![hub("home", HubLanDirect::default())];

        let text = exception_text(&status, &status.adapter_exceptions[0]);

        assert_eq!(
            text,
            "uses eth1; wlan0: link is down; usb0: not present now; \
             eth2: connections failed through it; home does not answer through eth1"
        );
    }

    #[test]
    fn test_status_says_when_an_exception_falls_back_or_cannot_act() {
        let waiting = preferring(vec![preferred("wlan0", None)], None);
        let mut shared_process = waiting.clone();
        shared_process.adapter_exceptions[0].not_enforceable = true;
        let mut stored = waiting.clone();
        stored.app_rules.enforcement = AppEnforcement::NotYet;
        let mut best = waiting.clone();
        best.app_rules.enforcement = AppEnforcement::BestEffort;

        let of = |status: &AgentStatus| exception_text(status, &status.adapter_exceptions[0]);

        assert_eq!(
            of(&waiting),
            "uses the device's adapter order; wlan0: not ready long enough yet"
        );
        assert_eq!(of(&shared_process), "cannot be enforced here");
        assert_eq!(shared_process.active_exceptions(), 0);
        assert_eq!(of(&stored), "not enforced on this device yet");
        assert!(self::status(&best, at(0)).contains(" (best-effort)\n"));
    }

    fn off_with_app_rules(
        services_kept: u32,
        stored: u32,
        active: u32,
        enforcement: AppEnforcement,
    ) -> AgentStatus {
        AgentStatus {
            app_rules: AppRuleStatus {
                stored,
                active,
                enforcement,
                not_enforceable: Vec::new(),
            },
            ..off_keeping(services_kept)
        }
    }

    #[test]
    fn test_status_app_rules_line_counts_the_rules_that_cannot_be_enforced() {
        let mut status = off_with_app_rules(0, 3, 1, AppEnforcement::BestEffort);
        status.app_rules.not_enforceable = vec!["com.apple.Safari".parse().unwrap()];

        let text = self::status(&status, at(0));

        let line = "app rules   3 stored, 1 active (best-effort); 1 cannot be enforced here\n";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn test_status_off_says_how_many_app_rules_are_active() {
        let one = self::status(&off_with_app_rules(0, 1, 1, AppEnforcement::Exact), at(0));
        assert!(
            one.contains("connection  off, 1 app rule active\n"),
            "{one}"
        );

        let both = self::status(
            &off_with_app_rules(2, 4, 3, AppEnforcement::BestEffort),
            at(0),
        );
        assert!(
            both.contains("connection  off, 2 services kept, 3 app rules active\n"),
            "{both}"
        );
    }

    #[test]
    fn test_status_says_why_the_router_is_not_applied_only_while_it_is_not() {
        let check = |router_problem: Option<&str>| HealthCheck {
            checked_at: at(0),
            tunnel: None,
            frame_port: None,
            processes: Vec::new(),
            exit: None,
            router_tun_up: Some(false),
            router_problem: router_problem.map(str::to_owned),
        };
        let with = |health| AgentStatus {
            health: Some(health),
            ..off_keeping(0)
        };

        let broken = self::status(&with(check(Some("nft is not installed"))), at(0));
        let fine = self::status(&with(check(None)), at(0));

        assert!(
            broken.contains("router tun  down\nrouter      not applied: nft is not installed\n"),
            "{broken}"
        );
        assert!(!fine.contains("not applied"), "{fine}");
    }

    #[test]
    fn test_status_app_rules_line_says_what_is_enforced() {
        let exact = self::status(&off_with_app_rules(0, 2, 2, AppEnforcement::Exact), at(0));
        assert!(
            exact.contains("app rules   2 stored, 2 active\n"),
            "{exact}"
        );

        let best = self::status(
            &off_with_app_rules(0, 2, 1, AppEnforcement::BestEffort),
            at(0),
        );
        assert!(
            best.contains("app rules   2 stored, 1 active (best-effort)\n"),
            "{best}"
        );

        let not_yet = self::status(&off_with_app_rules(0, 2, 0, AppEnforcement::NotYet), at(0));
        assert!(
            not_yet.contains("app rules   2 stored, not enforced on this device yet\n"),
            "{not_yet}"
        );
        assert!(not_yet.contains("connection  off\n"), "{not_yet}");

        let none = self::status(&off_with_app_rules(0, 0, 0, AppEnforcement::NotYet), at(0));
        assert!(!none.contains("app rules"), "{none}");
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
