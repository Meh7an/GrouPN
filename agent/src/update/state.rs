//! What the updater remembers in `update.json`, beside the agent's state file: the off switch,
//! the last check and install, the versions never to try again, and an install in flight. It is
//! its own file because `agent.json` refuses fields it does not know: an agent rolled back to
//! an older version must still read its own state. This one ignores what it does not know.

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};
use shared::Timestamp;
use tracing::warn;
use update_core::release::Version;

use crate::store::replace_private;

/// The file's name in the agent's state folder.
pub const UPDATE_FILE: &str = "update.json";
/// The `format` this build writes.
pub const UPDATE_FORMAT: &str = "groupn-update/1";
/// Failed installs of one version, a rollback among them, before it is given up.
pub const MAX_ATTEMPTS: u32 = 3;
/// How long after its first and its second failed install a version is tried again: what made a
/// start fail, such as a busy device or a hub that is down, may be over by then.
const RETRY_AFTER_SECS: [i64; 2] = [6 * 60 * 60, 24 * 60 * 60];
/// An install not settled after this long never restarted the agent: the installer failed
/// before its swap.
pub const PENDING_LIMIT_SECS: i64 = 10 * 60;

/// How a check or an install ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// No newer release than this agent.
    UpToDate,
    /// A newer release is out, and automatic updates are off.
    Available,
    /// A newer release is being downloaded or installed.
    Installing,
    /// The newer release is installed and its agent connected.
    Installed,
    /// The new agent did not start or reach the hub, the old one came back, and it was the last
    /// try of that version. A rollback with tries left is [`Failed`](Self::Failed).
    RolledBack,
    /// The check, download or install failed; a later check tries again.
    Failed,
    /// The release's signature or a checksum did not match; nothing was installed.
    Refused,
    /// The release has no file for this device, or GrouPN was not installed by a package.
    NoBuild,
}

/// One check's or install's end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub at: Timestamp,
    pub result: Verdict,
    /// The release it concerns, when one was read.
    #[serde(default)]
    pub version: Option<String>,
    /// Why, in a sentence, for the apps and the diagnostics.
    #[serde(default)]
    pub detail: String,
}

impl Outcome {
    pub fn now(result: Verdict, version: Option<Version>, detail: impl Into<String>) -> Self {
        Self {
            at: Timestamp::now(),
            result,
            version: version.map(|version| version.to_string()),
            detail: detail.into(),
        }
    }
}

/// An install started by an agent that may not live to see it end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub from: String,
    pub to: String,
    pub at: Timestamp,
    /// Whether the upgrade's wait required the new agent to reach the hub.
    #[serde(default)]
    pub need_connected: bool,
}

/// The file's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    pub format: String,
    /// The per-device switch; on unless the user turned it off.
    pub enabled: bool,
    pub last_check: Option<Outcome>,
    pub last_install: Option<Outcome>,
    /// The newest release the last good check found.
    pub latest: Option<String>,
    /// Versions never tried again.
    pub bad: Vec<String>,
    /// Failed installs per version, short of [`MAX_ATTEMPTS`].
    pub attempts: BTreeMap<String, u32>,
    /// When each version in `attempts` is tried again (M2.6). An older agent's file has none.
    pub retry_at: BTreeMap<String, Timestamp>,
    pub pending: Option<Pending>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            format: UPDATE_FORMAT.to_owned(),
            enabled: true,
            last_check: None,
            last_install: None,
            latest: None,
            bad: Vec::new(),
            attempts: BTreeMap::new(),
            retry_at: BTreeMap::new(),
            pending: None,
        }
    }
}

/// What became of an install an earlier run started, read by the run after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// No install was in flight, or it was too old to judge.
    Nothing,
    /// This agent is the version that was installed.
    Installed(Version),
    /// This agent is the version the install started from: the installer put it back.
    Back(Version),
}

impl UpdateState {
    /// Whether `version` may be installed over `current`: newer, and not given up.
    pub fn wants(&self, version: Version, current: Version) -> bool {
        version > current && !self.is_bad(version)
    }

    pub fn is_bad(&self, version: Version) -> bool {
        self.bad.iter().any(|bad| bad == &version.to_string())
    }

    /// Never tries `version` again.
    pub fn give_up(&mut self, version: Version) {
        if !self.is_bad(version) {
            self.bad.push(version.to_string());
        }
        self.forget_failures(version);
    }

    /// Drops what is remembered of `version`'s failed installs.
    pub fn forget_failures(&mut self, version: Version) {
        self.attempts.remove(&version.to_string());
        self.retry_at.remove(&version.to_string());
    }

    /// Counts a failed install of `version` at `now`; returns whether it is now given up. Until
    /// then the version waits before it is tried again.
    pub fn count_failure(&mut self, version: Version, now: Timestamp) -> bool {
        let attempts = self.attempts.entry(version.to_string()).or_insert(0);
        *attempts += 1;
        let wait = RETRY_AFTER_SECS.get(*attempts as usize - 1);
        match wait {
            Some(wait) if *attempts < MAX_ATTEMPTS => {
                let at = Timestamp::from_unix_seconds(now.unix_seconds() + wait);
                self.retry_at.insert(version.to_string(), at);
                false
            }
            _ => {
                self.give_up(version);
                true
            }
        }
    }

    /// When `version` is tried again, while that is still ahead of `now`. A time further ahead
    /// than the longest wait was written under a wrong clock and holds nothing back.
    pub fn waits_until(&self, version: Version, now: Timestamp) -> Option<Timestamp> {
        let at = *self.retry_at.get(&version.to_string())?;
        let ahead = at.seconds_since(now);
        let longest = RETRY_AFTER_SECS.into_iter().max().unwrap_or_default();
        (ahead > 0 && ahead <= longest).then_some(at)
    }

    /// Takes the install in flight and says what became of it, judged by the version this run
    /// is and how long ago it started.
    pub fn settle(&mut self, current: Version, now: Timestamp) -> Settled {
        let Some(pending) = self.pending.take() else {
            return Settled::Nothing;
        };
        if now.seconds_since(pending.at) > PENDING_LIMIT_SECS {
            return Settled::Nothing;
        }
        let (Ok(from), Ok(to)) = (pending.from.parse(), pending.to.parse()) else {
            return Settled::Nothing;
        };
        if current == to {
            Settled::Installed(to)
        } else if current == from {
            Settled::Back(to)
        } else {
            Settled::Nothing
        }
    }
}

/// `update.json` in the agent's state folder.
#[derive(Debug, Clone)]
pub struct StateFile {
    path: PathBuf,
}

impl StateFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Reads the file; a missing or unreadable one is a fresh start with updates on.
    pub fn load(&self) -> UpdateState {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                warn!(%error, "cannot read {}; starting it again", self.path.display());
                UpdateState::default()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => UpdateState::default(),
            Err(error) => {
                warn!(%error, "cannot read {}; starting it again", self.path.display());
                UpdateState::default()
            }
        }
    }

    /// Replaces the file with `state`.
    ///
    /// # Errors
    /// Returns the OS error from writing or renaming.
    pub fn save(&self, state: &UpdateState) -> io::Result<()> {
        let mut text = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
        text.push(b'\n');
        replace_private(&self.path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: Version = Version::new(0, 2, 0);
    const V2: Version = Version::new(0, 2, 1);

    fn pending(at: i64) -> Pending {
        Pending {
            from: V1.to_string(),
            to: V2.to_string(),
            at: Timestamp::from_unix_seconds(at),
            need_connected: true,
        }
    }

    #[test]
    fn test_a_missing_file_starts_with_updates_on() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateFile::new(dir.path().join(UPDATE_FILE)).load();
        assert!(state.enabled);
        assert_eq!(state, UpdateState::default());
    }

    #[test]
    fn test_the_file_round_trips_and_ignores_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let file = StateFile::new(dir.path().join(UPDATE_FILE));
        let mut state = UpdateState {
            enabled: false,
            ..UpdateState::default()
        };
        state.give_up(V2);
        state.last_check = Some(Outcome::now(Verdict::UpToDate, Some(V1), ""));
        file.save(&state).unwrap();
        assert_eq!(file.load(), state);

        let newer = r#"{"format":"groupn-update/1","enabled":false,"bad":["0.2.1"],"later":1}"#;
        fs::write(dir.path().join(UPDATE_FILE), newer).unwrap();
        let read = file.load();
        assert!(!read.enabled);
        assert!(read.is_bad(V2));
    }

    #[test]
    fn test_a_damaged_file_starts_again_with_updates_on() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(UPDATE_FILE), "{").unwrap();
        assert!(StateFile::new(dir.path().join(UPDATE_FILE)).load().enabled);
    }

    #[test]
    fn test_wants_only_newer_versions_not_given_up() {
        let mut state = UpdateState::default();
        assert!(state.wants(V2, V1));
        assert!(!state.wants(V1, V1));
        assert!(!state.wants(V1, V2));
        state.give_up(V2);
        assert!(!state.wants(V2, V1));
        assert!(state.wants(Version::new(0, 2, 2), V1));
    }

    #[test]
    fn test_failures_wait_longer_each_time_and_give_up_after_the_limit() {
        let mut state = UpdateState::default();
        let at = Timestamp::from_unix_seconds;
        for (failed, wait) in [(1_000, 6 * 60 * 60), (100_000, 24 * 60 * 60)] {
            assert!(!state.count_failure(V2, at(failed)));
            let due = at(failed + wait);
            assert_eq!(state.waits_until(V2, at(failed)), Some(due));
            assert_eq!(state.waits_until(V2, at(failed + wait - 1)), Some(due));
            assert_eq!(state.waits_until(V2, due), None);
            assert_eq!(state.waits_until(Version::new(0, 2, 2), at(failed)), None);
        }
        assert!(state.count_failure(V2, at(200_000)));
        assert!(state.is_bad(V2));
        assert!(state.attempts.is_empty());
        assert!(state.retry_at.is_empty());
    }

    #[test]
    fn test_a_retry_time_written_under_a_wrong_clock_holds_nothing_back() {
        let mut state = UpdateState::default();
        let now = Timestamp::from_unix_seconds(1_000);
        state.count_failure(V2, Timestamp::from_unix_seconds(500_000));
        assert_eq!(state.waits_until(V2, now), None);
    }

    /// As 0.3.0 writes it: a version it gave up after one rollback, one it counted a failure of,
    /// and an install in flight, with no retry times.
    #[test]
    fn test_an_older_agents_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let older = r#"{
            "format": "groupn-update/1",
            "enabled": true,
            "last_check": {"at": 990, "result": "installing", "version": "0.2.1", "detail": "x"},
            "last_install": {"at": 900, "result": "rolled_back", "version": "0.1.9", "detail": "y"},
            "latest": "0.2.1",
            "bad": ["0.1.9"],
            "attempts": {"0.2.1": 2},
            "pending": {"from": "0.2.0", "to": "0.2.1", "at": 990, "need_connected": true}
        }"#;
        fs::write(dir.path().join(UPDATE_FILE), older).unwrap();
        let mut state = StateFile::new(dir.path().join(UPDATE_FILE)).load();
        let now = Timestamp::from_unix_seconds(1_000);

        assert!(state.is_bad(Version::new(0, 1, 9)));
        assert_eq!(state.waits_until(V2, now), None);
        assert_eq!(state.settle(V1, now), Settled::Back(V2));
        assert!(state.count_failure(V2, now), "the third failure");
    }

    #[test]
    fn test_settle_reads_the_version_this_run_is() {
        let now = Timestamp::from_unix_seconds(1000);
        let mut state = UpdateState {
            pending: Some(pending(990)),
            ..UpdateState::default()
        };
        assert_eq!(state.settle(V2, now), Settled::Installed(V2));
        assert_eq!(state.pending, None);

        state.pending = Some(pending(990));
        assert_eq!(state.settle(V1, now), Settled::Back(V2));

        state.pending = Some(pending(1000 - PENDING_LIMIT_SECS - 1));
        assert_eq!(state.settle(V1, now), Settled::Nothing);
        assert_eq!(state.settle(V1, now), Settled::Nothing);
    }
}
