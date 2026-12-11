//! What carries the agent across a restart for an upgrade (M1.1), in its runtime folder, which a
//! reboot empties. The package scripts use it now, the auto-update (M1.3) and Windows (M1.2)
//! next:
//!
//! - `handover`: root writes it just before restarting the agent. The agent that stops then
//!   leaves WireGuard and the router's TUN up, with their routes and DNS where the OS can keep
//!   them, instead of taking them down. Without it a stop takes everything down, as before.
//! - `resume.json`: what that agent left, which the next start takes over before anything else.
//! - `ready`: written once the new agent serves its socket and has applied its saved state. The
//!   scripts put the old agent back when it does not come.

use std::{
    fs, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// The hand-over request's name in the runtime folder.
pub const HANDOVER_FILE: &str = "handover";
/// What a hand-over left, for the next start.
pub const LEFT_FILE: &str = "resume.json";
/// Written by an agent that serves and has applied its saved state.
pub const READY_FILE: &str = "ready";
/// The `format` of [`LEFT_FILE`] this build writes; another is ignored.
pub const LEFT_FORMAT: &str = "groupn-agent-resume/1";
/// A request or a record older than this belongs to an upgrade whose restart never came.
pub const HANDOVER_MAX_AGE: Duration = Duration::from_secs(120);

/// What an agent handed over to the next run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// Whether WireGuard was left up, for the next run to take over.
    pub tunnel: bool,
    /// The CDN edge's address last looked up. The next run dials it without a lookup; a failed
    /// connect looks the name up again, so a stale address costs one dial.
    pub edge: Option<Ipv4Addr>,
}

/// What a start gives the agent's service: what the run before left, and where this run marks
/// itself ready. The default is a start with neither, as in tests.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub left: Left,
    pub run_dir: Option<RunDir>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeftRecord {
    format: String,
    /// Unix seconds.
    written_at: u64,
    tunnel: bool,
    edge: Option<Ipv4Addr>,
}

/// The agent's runtime folder: `/run/groupn` on Linux, `/var/run/groupn` on macOS.
#[derive(Debug, Clone)]
pub struct RunDir {
    path: PathBuf,
}

impl RunDir {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Whether root asked, recently enough, that this stop hand the tunnel over.
    pub fn handover_requested(&self) -> bool {
        fs::metadata(self.file(HANDOVER_FILE))
            .and_then(|metadata| metadata.modified())
            .is_ok_and(recent)
    }

    /// Records what this run leaves up for the next one.
    ///
    /// # Errors
    /// Returns why the record could not be written.
    pub fn save_left(&self, left: Left) -> io::Result<()> {
        let record = LeftRecord {
            format: LEFT_FORMAT.to_owned(),
            written_at: unix_seconds(SystemTime::now()),
            tunnel: left.tunnel,
            edge: left.edge,
        };
        let mut text = serde_json::to_vec(&record).map_err(io::Error::other)?;
        text.push(b'\n');
        fs::create_dir_all(&self.path)?;
        let temporary = self.file("resume.json.new");
        fs::write(&temporary, text)?;
        fs::rename(temporary, self.file(LEFT_FILE))
    }

    /// Takes what the last run handed over and removes it with the request it answered and any
    /// stale ready mark, so each is used once. A missing, foreign or stale record is nothing
    /// handed over.
    pub fn take_left(&self) -> Left {
        let left = fs::read(self.file(LEFT_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<LeftRecord>(&bytes).ok())
            .filter(|record| record.format == LEFT_FORMAT)
            .filter(|record| recent(UNIX_EPOCH + Duration::from_secs(record.written_at)))
            .map(|record| Left {
                tunnel: record.tunnel,
                edge: record.edge,
            })
            .unwrap_or_default();
        for name in [LEFT_FILE, HANDOVER_FILE, READY_FILE] {
            remove(&self.file(name));
        }
        if left != Left::default() {
            info!(
                tunnel = left.tunnel,
                "taking over what the last run handed over"
            );
        }
        left
    }

    /// Marks this run ready for the upgrade scripts, with its pid.
    pub fn mark_ready(&self) {
        let written = fs::create_dir_all(&self.path)
            .and_then(|()| fs::write(self.file(READY_FILE), format!("{}\n", std::process::id())));
        match written {
            Ok(()) => info!("ready"),
            Err(error) => warn!(%error, "writing the ready mark failed"),
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

fn recent(at: SystemTime) -> bool {
    SystemTime::now()
        .duration_since(at)
        .is_ok_and(|age| age <= HANDOVER_MAX_AGE)
}

fn unix_seconds(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn remove(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => warn!(%error, path = %path.display(), "removing a file failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_dir() -> (tempfile::TempDir, RunDir) {
        let dir = tempfile::tempdir().unwrap();
        let run = RunDir::new(dir.path());
        (dir, run)
    }

    #[test]
    fn test_left_is_taken_once_with_its_request() {
        let (dir, run) = run_dir();
        let left = Left {
            tunnel: true,
            edge: Some(Ipv4Addr::new(104, 16, 0, 1)),
        };
        fs::write(dir.path().join(HANDOVER_FILE), b"").unwrap();
        fs::write(dir.path().join(READY_FILE), b"1\n").unwrap();
        run.save_left(left).unwrap();

        assert_eq!(run.take_left(), left);

        assert_eq!(run.take_left(), Left::default());
        for name in [LEFT_FILE, HANDOVER_FILE, READY_FILE] {
            assert!(!dir.path().join(name).exists(), "{name}");
        }
    }

    #[test]
    fn test_stale_or_foreign_left_is_nothing() {
        let (dir, run) = run_dir();
        let stale = LeftRecord {
            format: LEFT_FORMAT.to_owned(),
            written_at: unix_seconds(SystemTime::now()) - HANDOVER_MAX_AGE.as_secs() - 10,
            tunnel: true,
            edge: None,
        };
        fs::write(
            dir.path().join(LEFT_FILE),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        assert_eq!(run.take_left(), Left::default());

        let foreign = LeftRecord {
            format: "groupn-agent-resume/9".to_owned(),
            written_at: unix_seconds(SystemTime::now()),
            ..stale
        };
        fs::write(
            dir.path().join(LEFT_FILE),
            serde_json::to_vec(&foreign).unwrap(),
        )
        .unwrap();
        assert_eq!(run.take_left(), Left::default());

        fs::write(dir.path().join(LEFT_FILE), b"{ not json").unwrap();
        assert_eq!(run.take_left(), Left::default());
    }

    #[test]
    fn test_handover_is_requested_only_by_a_recent_marker() {
        let (dir, run) = run_dir();
        assert!(!run.handover_requested());

        let marker = dir.path().join(HANDOVER_FILE);
        fs::write(&marker, b"").unwrap();
        assert!(run.handover_requested());

        let old = SystemTime::now() - HANDOVER_MAX_AGE - Duration::from_secs(5);
        fs::File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!run.handover_requested());
    }

    #[test]
    fn test_ready_mark_holds_the_pid() {
        let (dir, run) = run_dir();
        run.mark_ready();
        assert_eq!(
            fs::read_to_string(dir.path().join(READY_FILE)).unwrap(),
            format!("{}\n", std::process::id())
        );
    }
}
