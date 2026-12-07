//! The Diagnostics page (design/screens/ScreenSystem.dc.html): the agent's latest status and
//! health check as a definition list in technical terms (D018), and the export of a redacted
//! report the agent builds.

use std::net::Ipv4Addr;

pub use contract::v1::DiagnosticsReport;
use shared::{
    AgentStatus, ConnectionState, ExitFailure, ExitHealth, HealthCheck, PortHealth, ProcessHealth,
    ReconnectCause, StreamHealth, TunnelHealth, method::LOCAL_FRAME_UDP_PORT,
};

use crate::{CallFailure, lan::LanText, names, rules::SaveOutcome, status::TimeText, strings};

const BYTE_UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
const BYTES_PER_UNIT: f64 = 1000.0;

/// One line of the list: a name and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsRow {
    pub title: String,
    pub value: String,
    /// A crash loop, drawn as a warning.
    pub warning: bool,
}

/// The page's state: the status it lists and the export in flight.
pub struct DiagnosticsModel {
    status: Option<AgentStatus>,
    busy: bool,
    error: Option<String>,
    notice: Option<&'static str>,
    time: Box<dyn TimeText>,
}

impl std::fmt::Debug for DiagnosticsModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiagnosticsModel")
            .field("status", &self.status)
            .field("busy", &self.busy)
            .field("error", &self.error)
            .field("notice", &self.notice)
            .finish_non_exhaustive()
    }
}

impl DiagnosticsModel {
    pub fn new(time: Box<dyn TimeText>) -> Self {
        Self {
            status: None,
            busy: false,
            error: None,
            notice: None,
            time,
        }
    }

    /// Takes a status from the agent's stream; the list follows it.
    pub fn apply(&mut self, status: &AgentStatus) {
        self.status = Some(status.clone());
    }

    /// Clears an earlier export's line as the page opens.
    pub fn open(&mut self) {
        self.error = None;
        self.notice = None;
    }

    /// The list, in the design's order; empty before the first status.
    pub fn rows(&self) -> Vec<DiagnosticsRow> {
        let Some(status) = &self.status else {
            return Vec::new();
        };
        let mut rows = vec![row(
            strings::DIAG_CONNECTION,
            self.connection(status.connection),
        )];
        if let Some(selection) = status.connection.selection().or(status.selection) {
            rows.push(row(
                strings::DIAG_SELECTION,
                strings::diag_selection(
                    names::profile(selection.profile),
                    names::exit(selection.exit),
                ),
            ));
        }
        if let Some(health) = &status.health {
            self.health_rows(health, &mut rows);
        }
        rows
    }

    /// The legacy services warning, when the agent found any.
    pub fn legacy_warning(&self) -> Option<String> {
        let services = &self.health()?.legacy_services;
        (!services.is_empty()).then(|| strings::diag_legacy(&strings::and_list(services)))
    }

    /// Says why the health rows are missing: the agent checks only while the VPN is on.
    pub fn health_note(&self) -> Option<&'static str> {
        (self.status.is_some() && self.health().is_none()).then_some(strings::DIAG_HEALTH_OFF)
    }

    /// Whether Export Diagnostics… takes a press: no export on its way.
    pub fn can_export(&self) -> bool {
        !self.busy
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Starts an export; `false` while one is on its way.
    pub fn begin_export(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        true
    }

    /// Takes the agent's answer: the report to save, or why there is none. The export stays
    /// busy until [`Self::finish_save`].
    pub fn finish_export(
        &mut self,
        answer: Result<DiagnosticsReport, CallFailure>,
    ) -> Option<DiagnosticsReport> {
        match answer {
            Ok(report) => Some(report),
            Err(failure) => {
                self.busy = false;
                self.error = Some(names::describe(&failure));
                None
            }
        }
    }

    /// Takes how the save dialog ended.
    pub fn finish_save(&mut self, outcome: SaveOutcome) {
        self.busy = false;
        match outcome {
            SaveOutcome::Saved => self.notice = Some(strings::DIAGNOSTICS_SAVED),
            SaveOutcome::Failed => self.error = Some(strings::ERROR_DIAGNOSTICS_NOT_SAVED.into()),
            SaveOutcome::Cancelled => {}
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&'static str> {
        self.notice
    }

    fn health(&self) -> Option<&HealthCheck> {
        self.status.as_ref()?.health.as_ref()
    }

    fn connection(&self, state: ConnectionState) -> String {
        let at = |since| self.time.describe(since);
        match state {
            ConnectionState::Off => strings::DIAG_OFF.to_owned(),
            ConnectionState::Connecting { .. } => strings::DIAG_CONNECTING.to_owned(),
            ConnectionState::Connected { since, .. } => {
                strings::diag_since(strings::TITLE_CONNECTED, &at(since))
            }
            ConnectionState::Reconnecting { since, cause, .. } => {
                strings::diag_reconnecting(&at(since), cause.map(cause_text))
            }
            ConnectionState::Down { since, .. } => {
                strings::diag_since(strings::DIAG_DOWN, &at(since))
            }
        }
    }

    fn health_rows(&self, health: &HealthCheck, rows: &mut Vec<DiagnosticsRow>) {
        let text = LanText::new(&*self.time);
        if let Some(tunnel) = &health.tunnel {
            rows.push(row(strings::DIAG_WIREGUARD, interface(tunnel)));
            rows.push(row(
                strings::DIAG_HANDSHAKE,
                tunnel
                    .latest_handshake
                    .map_or_else(|| strings::DIAG_NONE_YET.to_owned(), |at| text.ago(at)),
            ));
            rows.push(row(strings::DIAG_STREAM, self.stream(tunnel.stream)));
        }
        if let Some(port) = &health.frame_port {
            rows.push(row(strings::DIAG_FRAME_PORT, frame_port(port)));
        }
        if let Some(exit) = &health.exit {
            rows.push(row(strings::DIAG_EXIT, exit_text(exit, &text)));
        }
        if let Some(up) = health.router_tun_up {
            rows.push(row(strings::DIAG_ROUTER_TUN, up_text(up)));
        }
        for part in &health.processes {
            let (value, warning) = match part.health {
                ProcessHealth::Running { restarts_24h } => {
                    (strings::diag_running(restarts_24h), false)
                }
                ProcessHealth::CrashLoop { restarts_24h } => {
                    (strings::diag_crash_loop(restarts_24h), true)
                }
                ProcessHealth::Stopped => (strings::DIAG_PART_STOPPED.to_owned(), false),
            };
            rows.push(DiagnosticsRow {
                title: part.name.clone(),
                value,
                warning,
            });
        }
        if let Some(tunnel) = &health.tunnel {
            rows.push(row(
                strings::DIAG_TRANSFER,
                strings::diag_transfer(&size(tunnel.received_bytes), &size(tunnel.sent_bytes)),
            ));
        }
        rows.push(row(strings::DIAG_CHECKED, text.ago(health.checked_at)));
    }

    fn stream(&self, stream: StreamHealth) -> String {
        match stream {
            StreamHealth::Flowing => strings::DIAG_STREAM_FLOWING.to_owned(),
            StreamHealth::SendOnly { since } => strings::diag_send_only(&self.time.describe(since)),
            StreamHealth::Idle => strings::DIAG_STREAM_IDLE.to_owned(),
            StreamHealth::Closed => strings::DIAG_STREAM_CLOSED.to_owned(),
        }
    }
}

fn row(title: &str, value: String) -> DiagnosticsRow {
    DiagnosticsRow {
        title: title.to_owned(),
        value,
        warning: false,
    }
}

fn cause_text(cause: ReconnectCause) -> &'static str {
    match cause {
        ReconnectCause::Exit => strings::DIAG_CAUSE_EXIT,
        ReconnectCause::Stream => strings::DIAG_CAUSE_STREAM,
        ReconnectCause::Tunnel => strings::DIAG_CAUSE_TUNNEL,
        ReconnectCause::Network => strings::DIAG_CAUSE_NETWORK,
    }
}

fn up_text(up: bool) -> String {
    if up {
        strings::DIAG_UP
    } else {
        strings::DIAG_DOWN
    }
    .to_owned()
}

fn interface(tunnel: &TunnelHealth) -> String {
    match (tunnel.up, tunnel.mtu) {
        (true, Some(mtu)) => strings::diag_mtu(strings::DIAG_UP, mtu),
        (up, _) => up_text(up),
    }
}

fn frame_port(port: &PortHealth) -> String {
    let endpoint = format!("{}:{LOCAL_FRAME_UDP_PORT}", Ipv4Addr::LOCALHOST);
    match port {
        PortHealth::Listening => strings::diag_port_listening(&endpoint),
        PortHealth::NotListening => strings::diag_port_not_listening(&endpoint),
        PortHealth::InUse { by } => strings::diag_port_in_use(&endpoint, by.as_deref()),
    }
}

fn exit_text(exit: &ExitHealth, text: &LanText<'_>) -> String {
    let name = names::exit(exit.exit);
    let line = exit.last_success.map_or_else(
        || strings::diag_exit_no_success(name),
        |at| strings::diag_exit_success(name, &text.ago(at)),
    );
    match exit.last_failure {
        Some(failure) if exit.failures > 0 => {
            strings::diag_exit_failures(&line, exit.failures, failure_text(failure))
        }
        Some(_) | None => line,
    }
}

fn failure_text(failure: ExitFailure) -> &'static str {
    match failure {
        ExitFailure::Refused => strings::DIAG_FAILURE_REFUSED,
        ExitFailure::Timeout => strings::DIAG_FAILURE_TIMEOUT,
        ExitFailure::Tls => strings::DIAG_FAILURE_TLS,
        ExitFailure::Auth => strings::DIAG_FAILURE_AUTH,
        ExitFailure::Other => strings::DIAG_FAILURE_OTHER,
    }
}

/// A byte count in decimal units with one decimal, as GNOME Files writes sizes.
fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / BYTES_PER_UNIT;
    let mut unit = 0;
    while value >= BYTES_PER_UNIT && unit < BYTE_UNITS.len() - 1 {
        value /= BYTES_PER_UNIT;
        unit += 1;
    }
    format!("{value:.1} {}", BYTE_UNITS[unit])
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Routes, Timestamp};

    use super::*;
    use crate::status::tests::{FULL, FixedTime, NOW, RUNNING, SINCE, health, status};

    fn model_with(status: AgentStatus) -> DiagnosticsModel {
        let mut model = DiagnosticsModel::new(Box::new(FixedTime));
        model.apply(&status);
        model
    }

    fn connected(health: Option<HealthCheck>) -> AgentStatus {
        let mut connected = status(
            ConnectionState::Connected {
                selection: FULL,
                since: SINCE,
            },
            Routes::default(),
        );
        connected.health = health;
        connected
    }

    fn pairs(model: &DiagnosticsModel) -> Vec<(String, String)> {
        model
            .rows()
            .into_iter()
            .map(|row| (row.title, row.value))
            .collect()
    }

    fn pair(title: &str, value: &str) -> (String, String) {
        (title.to_owned(), value.to_owned())
    }

    #[test]
    fn test_connected_rows_follow_the_design_order() {
        let model = model_with(connected(Some(health(StreamHealth::Flowing, RUNNING))));

        assert_eq!(
            pairs(&model),
            vec![
                pair("Connection", "Connected since 09:14"),
                pair("Profile and Exit Route", "Full profile over REALITY"),
                pair("WireGuard Interface", "Up, MTU 60000"),
                pair("Latest Handshake", "12 s ago"),
                pair("Stream", "Sending and receiving"),
                pair("wgframe Port", "127.0.0.1:51821, listening"),
                pair("Exit Route", "REALITY, last success 12 s ago"),
                pair("Router TUN", "Up"),
                pair("wgframe", "Running, 0 restarts in 24 h"),
                pair("Transfer", "1.3 GB received, 402.7 MB sent"),
                pair("Health Checked", "0 s ago"),
            ]
        );
        assert_eq!(model.health_note(), None);
        assert_eq!(model.legacy_warning(), None);
    }

    #[test]
    fn test_off_lists_the_state_and_the_next_selection_with_a_note() {
        let model = model_with(status(ConnectionState::Off, Routes::default()));

        assert_eq!(
            pairs(&model),
            vec![
                pair("Connection", "Off"),
                pair("Profile and Exit Route", "Full profile over REALITY"),
            ]
        );
        assert_eq!(
            model.health_note(),
            Some("Health checks run while the VPN is on.")
        );
    }

    #[test]
    fn test_no_status_yet_lists_nothing() {
        let model = DiagnosticsModel::new(Box::new(FixedTime));

        assert!(model.rows().is_empty());
        assert_eq!(model.health_note(), None);
    }

    #[test]
    fn test_a_crash_loop_part_is_a_warning_row() {
        let looping = ProcessHealth::CrashLoop { restarts_24h: 1 };
        let model = model_with(connected(Some(health(StreamHealth::Flowing, looping))));

        let part = model
            .rows()
            .into_iter()
            .find(|row| row.title == "wgframe")
            .unwrap();
        assert_eq!(part.value, "Crash loop, 1 restart in 24 h");
        assert!(part.warning);
    }

    #[test]
    fn test_reconnecting_names_its_cause_and_a_send_only_stream_its_time() {
        let mut check = health(
            StreamHealth::SendOnly {
                since: Timestamp::from_unix_seconds(NOW.unix_seconds() - 40),
            },
            RUNNING,
        );
        check.exit = Some(ExitHealth {
            exit: Exit::Cdn,
            last_success: None,
            failures: 3,
            last_failure: Some(ExitFailure::Timeout),
        });
        check.frame_port = Some(PortHealth::InUse { by: None });
        check.router_tun_up = Some(false);
        let mut stale = status(
            ConnectionState::Reconnecting {
                selection: FULL,
                since: SINCE,
                cause: Some(ReconnectCause::Stream),
            },
            Routes::default(),
        );
        stale.health = Some(check);
        let rows = pairs(&model_with(stale));

        assert!(rows.contains(&pair(
            "Connection",
            "Reconnecting since 09:14, replacing the stream after no reply"
        )));
        assert!(rows.contains(&pair("Stream", "Sending only, no reply since 09:14")));
        assert!(rows.contains(&pair(
            "wgframe Port",
            "127.0.0.1:51821, in use by another program"
        )));
        assert!(rows.contains(&pair(
            "Exit Route",
            "CDN fallback, no success yet; 3 failures in a row, the latest timed out"
        )));
        assert!(rows.contains(&pair("Router TUN", "Down")));
    }

    #[test]
    fn test_an_agent_before_revision_eight_reconnects_without_a_cause() {
        let model = model_with(status(
            ConnectionState::Reconnecting {
                selection: FULL,
                since: SINCE,
                cause: None,
            },
            Routes::default(),
        ));

        assert_eq!(
            pairs(&model)[0],
            pair("Connection", "Reconnecting since 09:14")
        );
    }

    #[test]
    fn test_legacy_services_read_as_one_warning() {
        let mut check = health(StreamHealth::Idle, RUNNING);
        check.legacy_services = vec!["StealthSingBox".to_owned(), "wgframe".to_owned()];
        let model = model_with(connected(Some(check)));

        assert_eq!(
            model.legacy_warning().as_deref(),
            Some(
                "Old stealth-lan services found: StealthSingBox and wgframe. They can hold the \
                 ports GrouPN uses. Stop them before connecting."
            )
        );
    }

    #[test]
    fn test_export_hands_over_the_report_then_says_it_was_saved() {
        let mut model = model_with(connected(None));
        assert!(model.begin_export());
        assert!(!model.begin_export(), "one export at a time");
        assert!(!model.can_export());

        let report = DiagnosticsReport {
            file_name: "GrouPN-diagnostics-20261207-0914.txt".to_owned(),
            text: "report".to_owned(),
        };
        assert_eq!(model.finish_export(Ok(report.clone())), Some(report));
        assert!(model.is_busy(), "busy until the save ends");

        model.finish_save(SaveOutcome::Saved);
        assert_eq!(model.notice(), Some("Diagnostics saved"));
        assert!(model.can_export());

        model.open();
        assert_eq!(model.notice(), None);
    }

    #[test]
    fn test_a_refused_export_or_failed_save_says_why() {
        let mut model = model_with(connected(None));
        model.begin_export();
        assert_eq!(model.finish_export(Err(CallFailure::Unavailable)), None);
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert!(model.can_export());

        model.begin_export();
        assert_eq!(model.error(), None);
        model.finish_export(Ok(DiagnosticsReport::default()));
        model.finish_save(SaveOutcome::Failed);
        assert_eq!(
            model.error(),
            Some("The diagnostics file couldn't be saved. Pick another place.")
        );

        model.begin_export();
        model.finish_export(Ok(DiagnosticsReport::default()));
        model.finish_save(SaveOutcome::Cancelled);
        assert_eq!(model.error(), None);
        assert_eq!(model.notice(), None);
    }

    #[test]
    fn test_sizes_read_in_decimal_units() {
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(1000), "1.0 kB");
        assert_eq!(size(402_653_184), "402.7 MB");
        assert_eq!(size(1_288_490_188), "1.3 GB");
        assert_eq!(size(5_000_000_000_000_000), "5000.0 TB");
    }
}
