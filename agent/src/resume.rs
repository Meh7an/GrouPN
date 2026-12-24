//! What carries the agent across a restart for an upgrade (M1.1), in its runtime folder. The
//! package scripts and the MSI (M1.2) use it, the auto-update (M1.3) next:
//!
//! - `handover`: root or SYSTEM writes it just before restarting the agent. The agent that stops
//!   then leaves WireGuard and the router's TUN up, with their routes and DNS where the OS can
//!   keep them, instead of taking them down. Without it a stop takes everything down, as before.
//! - `resume.json`: what that agent left, which the next start takes over before anything else.
//! - `ready`: written once the new agent serves its socket and has applied its saved state. The
//!   scripts and the MSI put the old agent back when it does not come.
//! - `need-connected`: the auto-update (M1.3) writes it before installing on a device connected
//!   to the hub. The scripts and the MSI then wait for `connected` instead of `ready`.
//! - `connected`: written once the new agent has reached the hub after its start.
//! - `progress`: written again after each step of a start (M2.6). The wait for a mark goes on
//!   while it keeps changing, so a slow start is kept and a stuck one is not.
//!
//! A reboot empties the folder on Linux and macOS; on Windows, where it is in ProgramData, the
//! age limit does the same.

use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use router::Steps;
use serde::{Deserialize, Serialize};
use shared::tunnel::Slot;
use tracing::{info, warn};

use crate::update::Updates;

/// The hand-over request's name in the runtime folder.
pub const HANDOVER_FILE: &str = "handover";
/// What a hand-over left, for the next start.
pub const LEFT_FILE: &str = "resume.json";
/// Written by an agent that serves and has applied its saved state.
pub const READY_FILE: &str = "ready";
/// Written by an agent once it reached the hub after its start.
pub const CONNECTED_FILE: &str = "connected";
/// Asks the upgrade's wait for [`CONNECTED_FILE`] instead of [`READY_FILE`].
pub const NEED_CONNECTED_FILE: &str = "need-connected";
/// Changes with each step a starting agent finishes: its pid and how many there were.
pub const PROGRESS_FILE: &str = "progress";
/// A start reports its steps for this long; what runs later is not a start.
pub const STEPS_FOR: Duration = Duration::from_secs(120);
/// A [`NEED_CONNECTED_FILE`] older than this belongs to an update whose installer never got to
/// the restart. The agent gives such an install up after the same time.
pub const NEED_CONNECTED_MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// The `format` of [`LEFT_FILE`] this build writes; another is ignored.
pub const LEFT_FORMAT: &str = "groupn-agent-resume/1";
/// A request or a record older than this belongs to an upgrade whose restart never came.
pub const HANDOVER_MAX_AGE: Duration = Duration::from_secs(120);
/// An app that disconnected this recently was most likely closed by the installer, so the next
/// run reopens it.
pub const APP_RECENT: Duration = Duration::from_secs(60);

/// What an agent handed over to the next run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// Whether the selected profile's WireGuard was left up, for the next run to take over.
    pub tunnel: bool,
    /// The selected profile's link slot (v0.3 M2.1).
    pub slot: Slot,
    /// The link slots of the other connected profiles left up (v0.3 M2.1). This and `slot` are
    /// written only when they say more than 0.2.x's one link did, so a 0.2.x agent, which refuses
    /// fields it does not know, reads a record of one profile on the first slot as before.
    pub links: Vec<Slot>,
    /// The CDN edge's address last looked up. The next run dials it without a lookup; a failed
    /// connect looks the name up again, so a stale address costs one dial.
    pub edge: Option<Ipv4Addr>,
    /// The signed-in sessions (Windows) whose app the next run reopens once the installer is
    /// done.
    pub apps: Vec<u32>,
}

impl Left {
    /// Every link slot left up: the selected profile's, then the others'.
    pub fn left_slots(&self) -> Vec<Slot> {
        let selected = self.tunnel.then_some(self.slot);
        selected
            .into_iter()
            .chain(self.links.iter().copied())
            .collect()
    }
}

fn is_first(slot: &Slot) -> bool {
    *slot == Slot::FIRST
}

/// What a start gives the agent's service: what the run before left, where this run marks
/// itself ready, the sessions with an app, and the updater, which judges an install the run
/// before started. The default is a start with none, as in tests.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub left: Left,
    pub run_dir: Option<RunDir>,
    pub apps: AppSessions,
    pub updates: Option<Updates>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeftRecord {
    format: String,
    /// Unix seconds.
    written_at: u64,
    tunnel: bool,
    #[serde(default, skip_serializing_if = "is_first")]
    slot: Slot,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    links: Vec<Slot>,
    edge: Option<Ipv4Addr>,
    #[serde(default)]
    apps: Vec<u32>,
}

/// The sessions whose app is connected or was lately, and those an earlier run asked this one to
/// reopen it in, for the next run after a hand-over.
#[derive(Debug, Clone, Default)]
pub struct AppSessions {
    inner: Arc<Mutex<Sessions>>,
}

#[derive(Debug, Default)]
struct Sessions {
    /// Live app connections per session.
    open: HashMap<u32, usize>,
    /// When each session's last app connection closed.
    closed: HashMap<u32, Instant>,
    /// Sessions to reopen the app in, not yet done.
    pending: BTreeSet<u32>,
}

impl AppSessions {
    /// An app in `session` connected.
    pub fn opened(&self, session: u32) {
        let mut sessions = self.lock();
        *sessions.open.entry(session).or_default() += 1;
        sessions.pending.remove(&session);
    }

    /// An app connection in `session` closed at `now`.
    pub fn closed(&self, session: u32, now: Instant) {
        let mut sessions = self.lock();
        if let Some(count) = sessions.open.get_mut(&session) {
            *count -= 1;
            if *count == 0 {
                sessions.open.remove(&session);
                sessions.closed.insert(session, now);
            }
        }
    }

    /// Records the sessions the last run asked this one to reopen the app in.
    pub fn ask_reopen(&self, sessions: &[u32]) {
        self.lock().pending.extend(sessions);
    }

    /// The sessions to reopen the app in now: asked for and with no app connected since.
    pub fn to_reopen(&self) -> Vec<u32> {
        let sessions = self.lock();
        sessions
            .pending
            .iter()
            .filter(|session| !sessions.open.contains_key(session))
            .copied()
            .collect()
    }

    /// The app was started in `session`.
    pub fn reopened(&self, session: u32) {
        self.lock().pending.remove(&session);
    }

    /// The sessions the next run should reopen the app in, as of `now`: with an app connected,
    /// with one closed within [`APP_RECENT`], or still waiting to be reopened by this run.
    pub fn for_next_run(&self, now: Instant) -> Vec<u32> {
        let sessions = self.lock();
        let recent = sessions
            .closed
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) <= APP_RECENT)
            .map(|(session, _)| *session);
        let all: BTreeSet<u32> = sessions
            .open
            .keys()
            .copied()
            .chain(recent)
            .chain(sessions.pending.iter().copied())
            .collect();
        all.into_iter().collect()
    }

    fn lock(&self) -> MutexGuard<'_, Sessions> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The agent's runtime folder: `/run/groupn` on Linux, `/var/run/groupn` on macOS,
/// `%ProgramData%\GrouPN\run` on Windows.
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
            .is_ok_and(|at| within(at, HANDOVER_MAX_AGE))
    }

    /// Reports this run's start: each step goes to the log with the time it took, so a slow start
    /// says where it was slow, and into [`PROGRESS_FILE`] for the upgrade that waits.
    pub fn steps(&self) -> Steps {
        let progress = self.file(PROGRESS_FILE);
        let started = Instant::now();
        let last = Mutex::new((0u32, started));
        Steps::new(move |step| {
            let now = Instant::now();
            let total = now.saturating_duration_since(started);
            if total > STEPS_FOR {
                return;
            }
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            let (count, before) = *last;
            *last = (count + 1, now);
            info!(
                step,
                ms = now.saturating_duration_since(before).as_millis(),
                total_ms = total.as_millis(),
                "start step"
            );
            let text = format!("{} {}\n", std::process::id(), count + 1);
            if let Err(error) = fs::write(&progress, text) {
                warn!(%error, "writing the start's progress failed");
            }
        })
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
            slot: left.slot,
            links: left.links,
            edge: left.edge,
            apps: left.apps,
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
            .filter(|record| {
                let written_at = UNIX_EPOCH + Duration::from_secs(record.written_at);
                within(written_at, HANDOVER_MAX_AGE)
            })
            .map(|record| Left {
                tunnel: record.tunnel,
                slot: record.slot,
                links: record.links,
                edge: record.edge,
                apps: record.apps,
            })
            .unwrap_or_default();
        for name in [
            LEFT_FILE,
            HANDOVER_FILE,
            READY_FILE,
            CONNECTED_FILE,
            PROGRESS_FILE,
        ] {
            remove(&self.file(name));
        }
        if left != Left::default() {
            info!(
                tunnel = left.tunnel,
                links = left.links.len(),
                apps = left.apps.len(),
                "taking over what the last run handed over"
            );
        }
        left
    }

    /// Marks this run ready for the upgrade scripts, with its pid.
    pub fn mark_ready(&self) {
        self.mark(READY_FILE, "ready");
    }

    /// Marks that this run reached the hub, with its pid.
    pub fn mark_connected(&self) {
        self.mark(CONNECTED_FILE, "reached the hub after the start");
    }

    /// Asks the next upgrade's wait to require that the new agent reach the hub.
    ///
    /// # Errors
    /// Returns why the request could not be written.
    pub fn require_connected(&self) -> io::Result<()> {
        fs::create_dir_all(&self.path)?;
        fs::write(self.file(NEED_CONNECTED_FILE), b"")
    }

    /// The mark an upgrade waits for: [`CONNECTED_FILE`] when asked recently enough, else
    /// [`READY_FILE`]. The request is used once.
    pub fn take_awaited_mark(&self) -> &'static str {
        let path = self.file(NEED_CONNECTED_FILE);
        let asked = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|at| within(at, NEED_CONNECTED_MAX_AGE));
        remove(&path);
        if asked { CONNECTED_FILE } else { READY_FILE }
    }

    /// The path of `name` in this folder.
    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn mark(&self, name: &str, what: &str) {
        let written = fs::create_dir_all(&self.path)
            .and_then(|()| fs::write(self.file(name), format!("{}\n", std::process::id())));
        match written {
            Ok(()) => info!("{what}"),
            Err(error) => warn!(%error, "writing the {name} mark failed"),
        }
    }
}

fn within(at: SystemTime, max_age: Duration) -> bool {
    SystemTime::now()
        .duration_since(at)
        .is_ok_and(|age| age <= max_age)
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
            slot: Slot::new(1).unwrap(),
            links: vec![Slot::new(2).unwrap()],
            edge: Some(Ipv4Addr::new(104, 16, 0, 1)),
            apps: vec![1, 3],
        };
        fs::write(dir.path().join(HANDOVER_FILE), b"").unwrap();
        fs::write(dir.path().join(READY_FILE), b"1\n").unwrap();
        run.save_left(left.clone()).unwrap();

        assert_eq!(run.take_left(), left);
        assert_eq!(
            left.left_slots(),
            [Slot::new(1).unwrap(), Slot::new(2).unwrap()]
        );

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
            slot: Slot::FIRST,
            links: Vec::new(),
            edge: None,
            apps: Vec::new(),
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
    fn test_a_record_without_apps_reads_as_none() {
        let (dir, run) = run_dir();
        let written_at = unix_seconds(SystemTime::now());
        let text = format!(
            r#"{{"format":"{LEFT_FORMAT}","written_at":{written_at},"tunnel":true,"edge":null}}"#
        );
        fs::write(dir.path().join(LEFT_FILE), text).unwrap();
        let left = run.take_left();
        assert!(left.tunnel);
        assert!(left.apps.is_empty());
        assert!(left.links.is_empty());
    }

    #[test]
    fn test_a_record_of_one_profile_has_no_field_a_0_2_agent_would_refuse() {
        let (dir, run) = run_dir();
        run.save_left(Left {
            tunnel: true,
            ..Left::default()
        })
        .unwrap();

        let text = fs::read_to_string(dir.path().join(LEFT_FILE)).unwrap();
        let fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&text).unwrap();
        let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["apps", "edge", "format", "tunnel", "written_at"]);
    }

    #[test]
    fn test_apps_open_or_lately_closed_go_to_the_next_run() {
        let apps = AppSessions::default();
        let now = Instant::now();
        apps.opened(1);
        apps.opened(2);
        apps.opened(2);
        apps.closed(2, now);
        apps.opened(3);
        apps.closed(3, now);

        assert_eq!(apps.for_next_run(now), vec![1, 2, 3]);
        assert_eq!(
            apps.for_next_run(now + APP_RECENT + Duration::from_secs(1)),
            vec![1, 2]
        );
    }

    #[test]
    fn test_reopen_skips_sessions_whose_app_is_back_and_carries_the_rest() {
        let apps = AppSessions::default();
        apps.ask_reopen(&[4, 5, 6]);
        apps.opened(5);
        assert_eq!(apps.to_reopen(), vec![4, 6]);

        apps.reopened(4);
        assert_eq!(apps.to_reopen(), vec![6]);
        let later = Instant::now() + APP_RECENT * 10;
        assert_eq!(apps.for_next_run(later), vec![5, 6]);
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

    #[test]
    fn test_each_step_changes_the_progress_and_the_next_start_removes_it() {
        let (dir, run) = run_dir();
        let progress = dir.path().join(PROGRESS_FILE);
        let steps = run.steps();
        assert!(!progress.exists());

        steps.done("first");
        let first = fs::read_to_string(&progress).unwrap();
        assert_eq!(first, format!("{} 1\n", std::process::id()));
        steps.clone().done("second");
        assert_ne!(fs::read_to_string(&progress).unwrap(), first);

        run.take_left();
        assert!(!progress.exists());
    }

    #[test]
    fn test_awaited_mark_is_connected_only_when_asked_and_once() {
        let (dir, run) = run_dir();
        assert_eq!(run.take_awaited_mark(), READY_FILE);
        run.require_connected().unwrap();
        assert_eq!(run.take_awaited_mark(), CONNECTED_FILE);
        assert!(!dir.path().join(NEED_CONNECTED_FILE).exists());
        assert_eq!(run.take_awaited_mark(), READY_FILE);
    }

    #[test]
    fn test_a_start_removes_a_stale_connected_mark_but_keeps_the_request() {
        let (dir, run) = run_dir();
        run.mark_connected();
        run.require_connected().unwrap();
        run.take_left();
        assert!(!dir.path().join(CONNECTED_FILE).exists());
        assert!(dir.path().join(NEED_CONNECTED_FILE).exists());
    }
}
