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

#[cfg(windows)]
fn os_version() -> Option<String> {
    let name = registry::text("ProductName")?;
    let build = registry::text("CurrentBuildNumber")?;
    let display = registry::text("DisplayVersion");
    Some(windows_version(
        &name,
        &build,
        display.as_deref(),
        registry::number("UBR"),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn os_version() -> Option<String> {
    None
}

/// The first build of Windows 11, whose registry still names it Windows 10.
#[cfg(any(windows, test))]
const WINDOWS_11_BUILD: u32 = 22_000;

/// Windows' name with its version and build, as "Windows 11 Pro 24H2 (26100.2605)".
#[cfg(any(windows, test))]
fn windows_version(name: &str, build: &str, display: Option<&str>, update: Option<u32>) -> String {
    let eleven = build
        .parse::<u32>()
        .is_ok_and(|number| number >= WINDOWS_11_BUILD);
    let mut text = if eleven {
        name.replacen("Windows 10", "Windows 11", 1)
    } else {
        name.to_owned()
    };
    if let Some(display) = display {
        text = format!("{text} {display}");
    }
    match update {
        Some(update) => format!("{text} ({build}.{update})"),
        None => format!("{text} ({build})"),
    }
}

/// Values of the key where Windows keeps its name and build.
#[cfg(windows)]
mod registry {
    use std::{ffi::c_void, ptr};

    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
    };

    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    /// Longer than any value read here, in UTF-16 units.
    const TEXT_LIMIT: usize = 256;

    pub fn text(value: &str) -> Option<String> {
        let mut buffer = [0u16; TEXT_LIMIT];
        let mut size = u32::try_from(size_of_val(&buffer)).ok()?;
        read(value, RRF_RT_REG_SZ, buffer.as_mut_ptr().cast(), &mut size)?;
        let units = usize::try_from(size).ok()? / size_of::<u16>();
        let text = String::from_utf16_lossy(&buffer[..units.min(TEXT_LIMIT)]);
        Some(text.trim_end_matches('\0').to_owned())
    }

    pub fn number(value: &str) -> Option<u32> {
        let mut number = 0u32;
        let mut size = u32::try_from(size_of::<u32>()).ok()?;
        read(value, RRF_RT_REG_DWORD, (&raw mut number).cast(), &mut size)?;
        Some(number)
    }

    /// Reads `value` of the type `kind` into `data`, which holds `size` bytes; `size` becomes the
    /// bytes written.
    fn read(value: &str, kind: u32, data: *mut c_void, size: &mut u32) -> Option<()> {
        let key = wide(KEY);
        let value = wide(value);
        // SAFETY: the key and value names are NUL-terminated and outlive the call, and `data`
        // holds the `size` bytes the call may write.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                kind,
                ptr::null_mut(),
                data,
                size,
            )
        };
        (status == ERROR_SUCCESS).then_some(())
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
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

    #[test]
    fn test_windows_version_names_windows_11_by_its_build() {
        assert_eq!(
            windows_version("Windows 10 Pro", "26100", Some("24H2"), Some(2605)),
            "Windows 11 Pro 24H2 (26100.2605)"
        );
        assert_eq!(
            windows_version("Windows 10 Pro", "19045", Some("22H2"), Some(5737)),
            "Windows 10 Pro 22H2 (19045.5737)"
        );
        assert_eq!(
            windows_version("Windows Server 2022 Datacenter", "20348", None, None),
            "Windows Server 2022 Datacenter (20348)"
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_system_text_names_the_windows_build() {
        let text = system_text();

        assert!(text.contains("Windows"), "{text}");
        assert!(text.contains(" ("), "{text}");
    }
}
