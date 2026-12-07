//! The diagnostics export (M6.1): the agent's recent events and log lines kept in memory, and the
//! report built from them with every secret taken out ([`Redactor`]).

mod events;
mod log_ring;
mod redact;
mod report;

use std::{fs, path::PathBuf};

pub use events::{EVENT_AGE_SECS, EVENT_LIMIT, Event, EventLog};
pub use log_ring::{LOG_LINES, LogRing, RingWriter};
pub use redact::Redactor;
pub use report::{
    CHILD_LOG_LINES, CLIENT_LIMIT, ChildLog, REPORT_LIMIT, Report, ReportInput, build, file_name,
    utc,
};

/// Where the export finds its logs.
#[derive(Debug, Clone, Default)]
pub struct DiagnosticsSources {
    /// The agent's own recent lines.
    pub log_ring: LogRing,
    /// Child processes' log files by the child's name, such as wireguard-go's on macOS.
    pub child_logs: Vec<(String, PathBuf)>,
}

impl DiagnosticsSources {
    /// The last [`CHILD_LOG_LINES`] lines of each child log that can be read.
    pub fn read_child_logs(&self) -> Vec<ChildLog> {
        self.child_logs
            .iter()
            .filter_map(|(name, path)| {
                let text = fs::read(path).ok()?;
                let text = String::from_utf8_lossy(&text);
                let lines: Vec<&str> = text.lines().collect();
                let start = lines.len().saturating_sub(CHILD_LOG_LINES);
                Some(ChildLog {
                    name: name.clone(),
                    lines: lines[start..].iter().map(|&line| line.to_owned()).collect(),
                })
            })
            .collect()
    }
}

/// This OS, its version where the agent can read it, and the CPU architecture.
pub fn system_text() -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    match os_version() {
        Some(version) => format!("{os} {version}, {arch}"),
        None => format!("{os}, {arch}"),
    }
}

#[cfg(target_os = "linux")]
fn os_version() -> Option<String> {
    let release = fs::read_to_string("/etc/os-release").ok()?;
    release.lines().find_map(|line| {
        line.strip_prefix("PRETTY_NAME=")
            .map(|name| name.trim_matches('"').to_owned())
    })
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    let plist = fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok()?;
    let after = plist.split("<key>ProductVersion</key>").nth(1)?;
    let start = after.find("<string>")? + "<string>".len();
    let end = after[start..].find("</string>")? + start;
    Some(format!("macOS {}", &after[start..end]))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn os_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn test_child_logs_keep_their_newest_lines_and_skip_missing_files() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        for index in 0..CHILD_LOG_LINES + 5 {
            writeln!(file, "line {index}").unwrap();
        }
        let sources = DiagnosticsSources {
            log_ring: LogRing::default(),
            child_logs: vec![
                ("wireguard-go".to_owned(), file.path().to_owned()),
                (
                    "missing".to_owned(),
                    PathBuf::from("/nonexistent/groupn.log"),
                ),
            ],
        };

        let logs = sources.read_child_logs();

        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].lines.len(), CHILD_LOG_LINES);
        assert_eq!(logs[0].lines[0], "line 5");
    }

    #[test]
    fn test_system_text_names_the_os_and_architecture() {
        let text = system_text();

        assert!(text.starts_with(std::env::consts::OS), "{text}");
        assert!(text.ends_with(std::env::consts::ARCH), "{text}");
    }
}
