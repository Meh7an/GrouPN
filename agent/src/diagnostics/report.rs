//! The diagnostics report: one UTF-8 text file built from an allow-list of what the agent knows,
//! every line redacted. It never holds the profile, `agent.json`, a bundle or admin material.

use std::fmt::Write;

use router::PhysicalPath;
use shared::{AgentStatus, Timestamp, status_text};

use super::{EVENT_AGE_SECS, Event, LOG_LINES, Redactor};
use crate::agent::describe_path;

/// The largest report; the oldest log lines are dropped to stay under it.
pub const REPORT_LIMIT: usize = 2 * 1024 * 1024;
/// The most characters of the app's own line kept.
pub const CLIENT_LIMIT: usize = 120;
/// The most lines kept from each child process's log.
pub const CHILD_LOG_LINES: usize = 1000;
const PRODUCT: &str = "GrouPN";
/// Room for a log section's title and its note of lines left out.
const SECTION_RESERVE: usize = 256;

/// A child process's recent log lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildLog {
    pub name: String,
    pub lines: Vec<String>,
}

/// What the report is built from.
#[derive(Debug)]
pub struct ReportInput<'a> {
    /// The app asking, as it names itself.
    pub client: &'a str,
    pub now: Timestamp,
    /// When the agent started: the events and the log kept in memory begin there.
    pub started: Timestamp,
    /// This OS and its version, as the agent read it.
    pub system: &'a str,
    pub status: &'a AgentStatus,
    pub events: &'a [Event],
    pub path: &'a PhysicalPath,
    /// The services pinned in the current mode, one line each: no address, no secret.
    pub kept: &'a [String],
    /// The updater's state as lines, when it runs.
    pub updates: Option<&'a str>,
    pub agent_log: &'a [String],
    pub child_logs: &'a [ChildLog],
}

/// A finished report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub file_name: String,
    pub text: String,
}

/// `status` with the applications of its adapter exceptions numbered: a path may hold the user's
/// name, and which programs a device runs is not the report's to tell.
fn unnamed(status: &AgentStatus) -> AgentStatus {
    let mut status = status.clone();
    for (index, exception) in status.adapter_exceptions.iter_mut().enumerate() {
        if let Ok(numbered) = format!("application {}", index + 1).parse() {
            exception.app = numbered;
        }
    }
    status
}

/// Builds the report from `input`, passing every line through `redactor`.
pub fn build(input: &ReportInput<'_>, redactor: &Redactor) -> Report {
    let mut head = String::new();
    let client: String = input
        .client
        .chars()
        .filter(|c| !c.is_control())
        .take(CLIENT_LIMIT)
        .collect();
    let _ = writeln!(head, "{PRODUCT} diagnostics");
    let _ = writeln!(head, "Created     {} UTC", utc(input.now));
    let _ = writeln!(
        head,
        "Agent       groupn-agent {}, contract revision {}",
        env!("CARGO_PKG_VERSION"),
        contract::CONTRACT_REVISION
    );
    let _ = writeln!(head, "App         {client}");
    let _ = writeln!(head, "System      {}", input.system);
    section(&mut head, "Status and health");
    head.push_str(&status_text::status(&unnamed(input.status), input.now));
    section(&mut head, "Network");
    let _ = writeln!(head, "physical    {}", describe_path(input.path));
    if !input.kept.is_empty() {
        section(&mut head, "Services kept");
        for line in input.kept {
            let _ = writeln!(head, "{line}");
        }
    }
    if let Some(updates) = input.updates {
        section(&mut head, "Updates");
        head.push_str(updates);
    }
    section(&mut head, &events_title(input.now, input.started));
    for event in input.events {
        let _ = writeln!(head, "{} UTC  {}", utc(event.at), event.text);
    }
    let mut text = redactor.text(&head);

    let sections = input.child_logs.len() + 1;
    let budget = REPORT_LIMIT.saturating_sub(text.len() + SECTION_RESERVE * sections);
    let child_budget = budget / 4 / input.child_logs.len().max(1);
    let mut logs = String::new();
    for child in input.child_logs {
        let lines = newest(&child.lines, CHILD_LOG_LINES);
        log_section(
            &mut logs,
            &format!("{} log", child.name),
            None,
            lines,
            child_budget,
            redactor,
        );
    }
    let agent_budget = budget.saturating_sub(logs.len());
    let mut agent = String::new();
    let note = format!(
        "The agent keeps its last {LOG_LINES} lines in memory, from its start at {} UTC; older \
         lines are only in agent.log on the device.",
        utc(input.started)
    );
    log_section(
        &mut agent,
        "Agent log",
        Some(&note),
        input.agent_log,
        agent_budget,
        redactor,
    );
    text.push_str(&agent);
    text.push_str(&logs);
    Report {
        file_name: file_name(input.now),
        text,
    }
}

fn section(text: &mut String, title: &str) {
    let _ = write!(text, "\n{title}\n{}\n", "-".repeat(title.len()));
}

/// The last `count` of `lines`.
fn newest(lines: &[String], count: usize) -> &[String] {
    &lines[lines.len().saturating_sub(count)..]
}

/// The events' heading: they are kept for a day, but only from the agent's start.
fn events_title(now: Timestamp, started: Timestamp) -> String {
    if now.seconds_since(started) < EVENT_AGE_SECS {
        format!(
            "Events, oldest first (since the agent started, {} UTC)",
            utc(started)
        )
    } else {
        "Events, oldest first (last 24 h)".to_owned()
    }
}

/// Adds a log's section: its newest redacted lines that fit in `budget` bytes, oldest first,
/// under `note` when there is one.
fn log_section(
    text: &mut String,
    title: &str,
    note: Option<&str>,
    lines: &[String],
    budget: usize,
    redactor: &Redactor,
) {
    let mut kept = Vec::new();
    let mut used = 0;
    for line in lines.iter().rev() {
        let line = redactor.line(line);
        used += line.len() + 1;
        if used > budget {
            break;
        }
        kept.push(line);
    }
    let dropped = lines.len() - kept.len();
    section(
        text,
        &format!("{title}, oldest first ({} lines)", kept.len()),
    );
    if let Some(note) = note {
        let _ = writeln!(text, "{note}");
    }
    if dropped > 0 {
        let _ = writeln!(
            text,
            "[{dropped} older lines left out to keep the report small]"
        );
    }
    for line in kept.iter().rev() {
        text.push_str(line);
        text.push('\n');
    }
}

/// The report's file name, from its UTC time: `GrouPN-diagnostics-20261207-0914.txt`.
pub fn file_name(now: Timestamp) -> String {
    let (year, month, day, hour, minute, _) = parts(now);
    format!("{PRODUCT}-diagnostics-{year:04}{month:02}{day:02}-{hour:02}{minute:02}.txt")
}

/// `2026-12-07 09:14:22`.
pub fn utc(time: Timestamp) -> String {
    let (year, month, day, hour, minute, second) = parts(time);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

/// The UTC date and time of `time`, by the days-to-civil conversion of the proleptic
/// Gregorian calendar.
fn parts(time: Timestamp) -> (i64, i64, i64, i64, i64, i64) {
    let seconds = time.unix_seconds();
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        year,
        month,
        day,
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
    )
}

#[cfg(test)]
mod tests {
    use shared::{ConnectionState, Routes, RuleCounts};

    use super::*;
    use crate::fake::{path_over, sample_profile};

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(seconds)
    }

    fn off() -> AgentStatus {
        AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: Vec::new(),
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept: 0,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            adapter_exceptions: Vec::new(),
            address: Some("10.66.0.22".parse().unwrap()),
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
        }
    }

    #[test]
    fn test_the_status_shows_adapter_exceptions_without_naming_their_applications() {
        let mut status = off();
        status
            .adapter_exceptions
            .push(shared::AdapterExceptionStatus {
                app: "/home/mina/bin/tool".parse().unwrap(),
                adapters: Vec::new(),
                in_use: None,
                not_enforceable: false,
            });

        let text = status_text::status(&unnamed(&status), at(0));

        assert!(text.contains("app adapter application 1: "), "{text}");
        assert!(!text.contains("mina"), "{text}");
    }

    #[test]
    fn test_utc_dates_follow_the_calendar() {
        assert_eq!(utc(at(0)), "1970-01-01 00:00:00");
        assert_eq!(utc(at(1_764_320_000)), "2025-11-28 08:53:20");
        assert_eq!(utc(at(951_782_400)), "2000-02-29 00:00:00");
        assert_eq!(
            file_name(at(1_796_634_840)),
            "GrouPN-diagnostics-20261207-0914.txt"
        );
    }

    #[test]
    fn test_report_holds_every_section_and_no_profile_secret() {
        let profile = sample_profile();
        let server = profile.server.address.to_string();
        let uuid = profile.vless_uuid.expose_text().to_string();
        let events = [Event {
            at: at(1_796_634_800),
            text: "connected (full via reality)".to_owned(),
        }];
        let agent_log = [
            format!("INFO dialing {server}:443 as {uuid}"),
            "INFO the physical network changed".to_owned(),
        ];
        let child_logs = [ChildLog {
            name: "wireguard-go".to_owned(),
            lines: vec![format!(
                "peer {} handshake",
                profile.server.wg_public_key.to_text()
            )],
        }];
        let input = ReportInput {
            client: "GrouPN for macOS 0.1.0\n",
            now: at(1_796_634_840),
            started: at(1_796_634_700),
            system: "macos aarch64",
            status: &off(),
            events: &events,
            path: &path_over("en0", [192, 168, 1, 1]),
            kept: &["nas-04  tcp/22  full".to_owned()],
            updates: Some("automatic  on\ninstalled  0.2.0\n"),
            agent_log: &agent_log,
            child_logs: &child_logs,
        };

        let report = build(&input, &Redactor::new(Some(&profile)));

        for title in [
            "Status and health",
            "Network",
            "Services kept",
            "nas-04  tcp/22  full",
            "Updates",
            "installed  0.2.0",
            "Events",
            "Agent log",
            "wireguard-go log",
        ] {
            assert!(
                report.text.contains(title),
                "{title} missing:\n{}",
                report.text
            );
        }
        assert!(report.text.contains("App         GrouPN for macOS 0.1.0\n"));
        assert!(
            report
                .text
                .contains("physical    IPv4 en0 with a gateway, no IPv6")
        );
        assert!(
            report
                .text
                .contains("2026-12-07 09:13:20 UTC  connected (full via reality)")
        );
        assert!(
            report.text.contains(
                "Events, oldest first (since the agent started, 2026-12-07 09:11:40 UTC)"
            )
        );
        assert!(
            report
                .text
                .contains("in memory, from its start at 2026-12-07 09:11:40 UTC")
        );
        for secret in [server, uuid, profile.server.wg_public_key.to_text()] {
            assert!(
                !report.text.contains(&secret),
                "{secret} left in the report"
            );
        }
    }

    #[test]
    fn test_events_heading_says_last_day_only_once_the_agent_ran_that_long() {
        let started = at(1_796_634_700);

        assert_eq!(
            events_title(at(1_796_634_700 + 3600), started),
            "Events, oldest first (since the agent started, 2026-12-07 09:11:40 UTC)"
        );
        assert_eq!(
            events_title(at(1_796_634_700 + EVENT_AGE_SECS), started),
            "Events, oldest first (last 24 h)"
        );
    }

    #[test]
    fn test_report_drops_the_oldest_log_lines_past_its_limit() {
        let line = "x".repeat(1000);
        let agent_log: Vec<String> = (0..3000).map(|index| format!("{index} {line}")).collect();
        let input = ReportInput {
            client: "test",
            now: at(0),
            started: at(0),
            system: "test",
            status: &off(),
            events: &[],
            path: &PhysicalPath::default(),
            kept: &[],
            updates: None,
            agent_log: &agent_log,
            child_logs: &[],
        };

        let report = build(&input, &Redactor::new(None));

        assert!(report.text.len() <= REPORT_LIMIT);
        assert!(report.text.contains("older lines left out"));
        assert!(report.text.contains("2999 x"));
        assert!(!report.text.contains("\n0 x"));
    }
}
