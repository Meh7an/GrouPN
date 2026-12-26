//! Auto-update (M1.3): the agent finds a newer GrouPN release, checks it against the release key
//! built into it, and installs it with the platform installer, which hands the tunnel over and
//! rolls a failed upgrade back (M1.1, M1.2).
//!
//! - **Finding it.** `releases/latest/download/SHA256SUMS` and its minisign signature, no API
//!   call: the signed comment names the version and the file names carry it. Drafts and
//!   prereleases are never "latest". A check runs 2 minutes after the start, every 6 hours with
//!   some spread, and after a wake; a failed one waits from an hour on.
//! - **Refusing it.** An unsigned release, a signature from another key, a file whose checksum
//!   differs, an older or equal version, or one given up: nothing is installed.
//! - **Installing it.** The files go to the state folder, readable by root or SYSTEM only. On a
//!   device connected to the hub the upgrade's wait also requires the new agent to reach the hub
//!   ([`RunDir::require_connected`]); otherwise the installer puts the old agent back.
//! - **Judging it.** The agent that runs next reads `update.json`: the new version means
//!   installed; the old one means it was put back. That is a failed install as any other (M2.6):
//!   the version is tried again after 6 hours, then after 24 more, and given up for good after
//!   [`state::MAX_ATTEMPTS`] tries. "Check now" does not wait.

mod install;
pub mod state;

use std::{
    hash::{BuildHasher, RandomState},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use shared::{AgentStatus, ConnectionState, Timestamp};
use tokio::{
    sync::{Notify, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use tracing::{info, warn};
use transport::Client;
use update_core::{
    NewestError, Release,
    fetch::{FetchError, Fetcher},
    release::{self, ReleaseError, Version},
};

use crate::{
    diagnostics::EventLog,
    restart::Scoped,
    resume::RunDir,
    start_wait::READY_LIMIT,
    update::state::{
        Outcome, PENDING_LIMIT_SECS, Pending, Settled, StateFile, UpdateState, Verdict,
    },
};

/// The `User-Agent` of every fetch.
const USER_AGENT: &str = concat!("groupn-agent/", env!("CARGO_PKG_VERSION"));

/// The first check after a start.
const FIRST_CHECK: Duration = Duration::from_secs(2 * 60);
/// Between checks.
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Up to this much is added to [`EVERY`], so devices do not all ask at once.
const SPREAD: Duration = Duration::from_secs(30 * 60);
/// The first wait after a failed check; each failure in a row doubles it, up to [`EVERY`].
const BACKOFF: Duration = Duration::from_secs(60 * 60);
/// How often the clock is compared with the monotonic one to notice a wake.
const WAKE_TICK: Duration = Duration::from_secs(60);
/// A clock that ran this much further than the monotonic one slept in between.
const WAKE_GAP: Duration = Duration::from_secs(2 * 60);
/// The check after a wake waits this long for the network.
const AFTER_WAKE: Duration = Duration::from_secs(30);
/// How long an agent that was put back waits to reach the hub before it judges the version.
const BACK_WAIT: Duration = Duration::from_secs(60);
/// After this long the upgrade's wait, in the scripts and the MSI, has accepted a new agent that
/// still runs: a little more than its longest.
const ACCEPT_AFTER: Duration = READY_LIMIT.saturating_add(Duration::from_secs(15));
/// How often an installer this agent started is looked at.
#[cfg(any(target_os = "macos", windows))]
const INSTALLER_POLL: Duration = Duration::from_secs(1);
/// How long a new agent may take to reach the hub before it stops writing its mark.
const CONNECTED_WAIT: Duration = Duration::from_secs(5 * 60);

/// What the updater needs from the agent.
#[derive(Debug)]
pub struct Config {
    /// The agent's state folder: `update.json`, and the downloads in `updates`.
    pub state_dir: PathBuf,
    pub run_dir: Option<RunDir>,
    pub client: Client,
    pub status: watch::Receiver<AgentStatus>,
    pub events: EventLog,
}

/// What the apps and the diagnostics show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateView {
    pub enabled: bool,
    pub installed: String,
    pub last_check: Option<Outcome>,
    pub last_install: Option<Outcome>,
    pub latest: Option<String>,
}

impl UpdateView {
    /// The view as aligned lines, for the diagnostics report.
    pub fn describe(&self) -> String {
        let outcome = |outcome: &Option<Outcome>| {
            outcome.as_ref().map_or_else(
                || "none yet".to_owned(),
                |outcome| {
                    format!(
                        "{} UTC, {:?}: {}",
                        crate::diagnostics::utc(outcome.at),
                        outcome.result,
                        outcome.detail
                    )
                },
            )
        };
        format!(
            "automatic  {}\ninstalled  {}\nlatest     {}\nchecked    {}\ninstall    {}\n",
            if self.enabled { "on" } else { "off" },
            self.installed,
            self.latest.as_deref().unwrap_or("unknown"),
            outcome(&self.last_check),
            outcome(&self.last_install),
        )
    }
}

/// The updater. Clones share one.
#[derive(Debug, Clone)]
pub struct Updates {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    file: StateFile,
    state: Mutex<UpdateState>,
    downloads: PathBuf,
    run_dir: Option<RunDir>,
    fetcher: Fetcher,
    status: watch::Receiver<AgentStatus>,
    events: EventLog,
    check: Notify,
    /// Whether the next check was asked for by the user, and so tries a version that waits.
    asked: AtomicBool,
}

/// How a check went, for the next wait.
enum Round {
    Done,
    Failed,
}

impl Updates {
    pub fn new(config: Config) -> Self {
        let file = StateFile::new(config.state_dir.join(state::UPDATE_FILE));
        let state = file.load();
        Self {
            shared: Arc::new(Shared {
                file,
                state: Mutex::new(state),
                downloads: config.state_dir.join("updates"),
                run_dir: config.run_dir,
                fetcher: Fetcher::new(config.client, update_core::web_roots(), USER_AGENT),
                status: config.status,
                events: config.events,
                check: Notify::new(),
                asked: AtomicBool::new(false),
            }),
        }
    }

    /// Starts checking on the schedule; it stops when the returned task is dropped.
    #[must_use]
    pub fn spawn(&self) -> Scoped {
        Scoped::spawn(self.clone().run())
    }

    /// What there is to show.
    pub fn view(&self) -> UpdateView {
        let state = self.state();
        UpdateView {
            enabled: state.enabled,
            installed: installed_version().to_string(),
            last_check: state.last_check.clone(),
            last_install: state.last_install.clone(),
            latest: state.latest.clone(),
        }
    }

    /// Turns automatic installs on or off for this device. Checks still run while off, so the
    /// apps can say a newer release is out.
    pub fn set_enabled(&self, enabled: bool) {
        let changed = self.change(|state| {
            let changed = state.enabled != enabled;
            state.enabled = enabled;
            changed
        });
        if changed {
            let word = if enabled { "on" } else { "off" };
            self.record(format!("automatic updates turned {word}"));
            if enabled {
                self.shared.check.notify_one();
            }
        }
    }

    /// Checks now, and installs what it finds when updates are on, also a version that waits
    /// after a failed install.
    pub fn check_now(&self) {
        self.shared.asked.store(true, Ordering::Release);
        self.shared.check.notify_one();
    }

    async fn run(self) {
        if let Some(run_dir) = self.shared.run_dir.clone() {
            tokio::spawn(mark_connected(run_dir, self.shared.status.clone()));
        }
        self.settle().await;
        let mut next = Instant::now() + FIRST_CHECK;
        let mut failures = 0u32;
        let mut wake = WakeWatch::new();
        loop {
            tokio::select! {
                () = sleep_until(next) => {}
                () = self.shared.check.notified() => {}
                () = sleep(WAKE_TICK) => {
                    self.give_up_stale();
                    if wake.woke() {
                        info!("checking for an update after a wake");
                        next = next.min(Instant::now() + AFTER_WAKE);
                    }
                    continue;
                }
            }
            next = match self.round().await {
                Round::Done => {
                    failures = 0;
                    Instant::now() + EVERY + spread()
                }
                Round::Failed => {
                    failures = failures.saturating_add(1);
                    Instant::now() + backoff(failures)
                }
            };
        }
    }

    /// Reads what became of an install the run before started.
    async fn settle(&self) {
        let current = installed_version();
        let mut judged = self.state();
        let need_connected = judged.pending.as_ref().is_some_and(|p| p.need_connected);
        let settled = judged.settle(current, Timestamp::now());
        match settled {
            Settled::Nothing => {
                if judged.pending.is_none() && self.state().pending.is_some() {
                    self.change(|state| state.pending = None);
                }
                return;
            }
            Settled::Installed(version) => {
                // Until the upgrade's wait is over the installer may still put the old agent
                // back, which then judges the install itself: the record stays for it.
                sleep(ACCEPT_AFTER).await;
                if need_connected && !self.reaches_hub(BACK_WAIT).await {
                    warn!("installed, but the hub is not reached yet");
                }
                self.change(|state| {
                    state.pending = None;
                    state.forget_failures(version);
                    state.last_install = Some(Outcome::now(
                        Verdict::Installed,
                        Some(version),
                        format!("GrouPN {version} is installed"),
                    ));
                });
                self.record(format!("update: GrouPN {version} is installed"));
            }
            Settled::Back(version) => {
                let why = if need_connected && !self.reaches_hub(BACK_WAIT).await {
                    format!("{current} came back, which cannot reach the hub either")
                } else {
                    format!("{current} came back")
                };
                self.change(|state| {
                    state.pending = None;
                    let (verdict, then) = if state.count_failure(version, Timestamp::now()) {
                        (Verdict::RolledBack, "is skipped now")
                    } else {
                        (Verdict::Failed, "is tried again later")
                    };
                    let detail = format!(
                        "GrouPN {version} did not start or reach the hub, so {why}; {version} {then}"
                    );
                    state.last_install = Some(Outcome::now(verdict, Some(version), detail));
                });
                let detail = self
                    .state()
                    .last_install
                    .map(|o| o.detail)
                    .unwrap_or_default();
                self.record(format!("update: {detail}"));
            }
        }
        remove_downloads(&self.shared.downloads);
    }

    async fn round(&self) -> Round {
        let asked = self.shared.asked.swap(false, Ordering::AcqRel);
        if self.state().pending.is_some() {
            return Round::Done;
        }
        let current = installed_version();
        let Release { version, sums } = match update_core::newest(&self.shared.fetcher).await {
            Ok(release) => release,
            Err(error) => {
                let (verdict, round) = unusable(&error);
                self.checked(verdict, None, error.to_string());
                return round;
            }
        };
        let (wants, enabled) = {
            let mut state = self.lock();
            state.latest = Some(version.to_string());
            (state.wants(version, current), state.enabled)
        };
        if !wants {
            let detail = if version > current {
                format!("GrouPN {version} was skipped after a failed install")
            } else {
                format!("GrouPN {current} is the newest release")
            };
            self.checked(Verdict::UpToDate, Some(version), detail);
            return Round::Done;
        }
        if !enabled {
            let detail = format!("GrouPN {version} is out; automatic updates are off");
            self.checked(Verdict::Available, Some(version), detail);
            return Round::Done;
        }
        if !asked && let Some(at) = self.state().waits_until(version, Timestamp::now()) {
            let detail = format!(
                "GrouPN {version} failed to install and is tried again after {} UTC",
                crate::diagnostics::utc(at)
            );
            self.checked(Verdict::Failed, Some(version), detail);
            return Round::Done;
        }
        self.checked(
            Verdict::Installing,
            Some(version),
            format!("installing GrouPN {version}"),
        );
        self.install(current, version, &sums).await
    }

    async fn install(
        &self,
        current: Version,
        version: Version,
        sums: &std::collections::BTreeMap<String, release::Digest>,
    ) -> Round {
        let device = tokio::task::spawn_blocking(install::detect)
            .await
            .ok()
            .flatten();
        let Some(device) = device else {
            self.checked(
                Verdict::NoBuild,
                Some(version),
                "GrouPN was not installed by a release package here, so it is not updated",
            );
            return Round::Done;
        };
        let files = match release::select(sums, version, device) {
            Ok(files) => files,
            Err(ReleaseError::NoBuild) => {
                let detail = "the release has no build for this device";
                self.checked(Verdict::NoBuild, Some(version), detail);
                return Round::Done;
            }
            Err(error) => {
                self.checked(Verdict::Refused, Some(version), error.to_string());
                return Round::Done;
            }
        };
        let downloads = self.shared.downloads.clone();
        remove_downloads(&downloads);
        if let Err(error) = std::fs::create_dir_all(&downloads) {
            let detail = format!("cannot make {}: {error}", downloads.display());
            self.checked(Verdict::Failed, Some(version), detail);
            return Round::Failed;
        }
        let mut paths = Vec::new();
        for (name, digest) in &files {
            let url = update_core::file_url(version, name);
            let path = downloads.join(name);
            match self.shared.fetcher.file(&url, &path, digest).await {
                Ok(()) => self.record(format!("update: downloaded and checked {name}")),
                Err(FetchError::Checksum(name)) => {
                    let detail = format!("{name} does not match the signed checksum");
                    self.checked(Verdict::Refused, Some(version), detail);
                    remove_downloads(&downloads);
                    return Round::Done;
                }
                Err(error) => {
                    let detail = format!("downloading {name} failed: {error}");
                    self.checked(Verdict::Failed, Some(version), detail);
                    remove_downloads(&downloads);
                    return Round::Failed;
                }
            }
            paths.push(path);
        }
        let need_connected = connected(&self.shared.status.borrow());
        if need_connected
            && let Some(run_dir) = &self.shared.run_dir
            && let Err(error) = run_dir.require_connected()
        {
            warn!(%error, "asking the upgrade to wait for the hub failed");
        }
        self.change(|state| {
            state.pending = Some(Pending {
                from: current.to_string(),
                to: version.to_string(),
                at: Timestamp::now(),
                need_connected,
            });
        });
        self.record(format!(
            "update: installing GrouPN {version} over {current}"
        ));
        let launched = tokio::task::spawn_blocking({
            let downloads = downloads.clone();
            move || install::launch(device, &paths, &downloads)
        })
        .await
        .unwrap_or_else(|error| Err(std::io::Error::other(error.to_string())));
        match launched {
            #[cfg(target_os = "linux")]
            Ok(install::Launched::Detached) => Round::Done,
            #[cfg(any(target_os = "macos", windows))]
            Ok(install::Launched::Child(child)) => {
                tokio::spawn(self.clone().watch_installer(child, version));
                Round::Done
            }
            Err(error) => {
                self.install_failed(version, format!("the installer did not start: {error}"));
                Round::Failed
            }
        }
    }

    /// An installer that ends while this agent still runs failed before its restart. It is
    /// polled, never waited on from a blocking thread: the runtime cannot shut down while such a
    /// thread runs, so the agent could not stop for the very restart the installer waits for.
    #[cfg(any(target_os = "macos", windows))]
    async fn watch_installer(self, mut child: std::process::Child, version: Version) {
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => sleep(INSTALLER_POLL).await,
                Err(error) => {
                    warn!(%error, "the installer's state cannot be read");
                    return;
                }
            }
        };
        if status.success() {
            return;
        }
        let code = status
            .code()
            .map_or_else(|| "a signal".to_owned(), |code| code.to_string());
        self.install_failed(
            version,
            format!("the installer failed ({code}); see install.log in the state folder"),
        );
    }

    /// An install still in flight long after it started never restarted this agent.
    fn give_up_stale(&self) {
        let stale = self.state().pending.filter(|pending| {
            Timestamp::now().seconds_since(pending.at) > PENDING_LIMIT_SECS
                && pending.from == installed_version().to_string()
        });
        if let Some(pending) = stale
            && let Ok(version) = pending.to.parse()
        {
            self.install_failed(
                version,
                "the installer never restarted the agent".to_owned(),
            );
        }
    }

    fn install_failed(&self, version: Version, detail: String) {
        self.change(|state| {
            state.pending = None;
            let given_up = state.count_failure(version, Timestamp::now());
            let detail = if given_up {
                format!("{detail}; GrouPN {version} is skipped now")
            } else {
                detail.clone()
            };
            state.last_install = Some(Outcome::now(Verdict::Failed, Some(version), detail));
        });
        self.record(format!(
            "update: installing GrouPN {version} failed: {detail}"
        ));
    }

    async fn reaches_hub(&self, wait: Duration) -> bool {
        let mut status = self.shared.status.clone();
        matches!(timeout(wait, status.wait_for(connected)).await, Ok(Ok(_)))
    }

    fn checked(&self, verdict: Verdict, version: Option<Version>, detail: impl Into<String>) {
        let detail = detail.into();
        self.record(format!("update check: {detail}"));
        self.change(|state| state.last_check = Some(Outcome::now(verdict, version, detail)));
    }

    fn record(&self, text: String) {
        info!("{text}");
        self.shared.events.record(text);
    }

    fn state(&self) -> UpdateState {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, UpdateState> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state and saves it.
    fn change<T>(&self, change: impl FnOnce(&mut UpdateState) -> T) -> T {
        let mut state = self.lock();
        let result = change(&mut state);
        if let Err(error) = self.shared.file.save(&state) {
            warn!(%error, "saving update.json failed");
        }
        result
    }
}

/// The version this agent was built as.
fn installed_version() -> Version {
    env!("CARGO_PKG_VERSION")
        .parse()
        .unwrap_or(Version::new(0, 0, 0))
}

/// What a newest release that cannot be used means for the check, and for the next wait: one
/// that was refused reads the same on an early retry.
fn unusable(error: &NewestError) -> (Verdict, Round) {
    if error.is_refusal() {
        (Verdict::Refused, Round::Done)
    } else {
        (Verdict::Failed, Round::Failed)
    }
}

fn connected(status: &AgentStatus) -> bool {
    matches!(status.connection, ConnectionState::Connected { .. })
}

/// Marks the run connected once it reaches the hub, for an upgrade waiting on it.
async fn mark_connected(run_dir: RunDir, mut status: watch::Receiver<AgentStatus>) {
    if let Ok(Ok(_)) = timeout(CONNECTED_WAIT, status.wait_for(connected)).await {
        run_dir.mark_connected();
    }
}

fn remove_downloads(downloads: &std::path::Path) {
    match std::fs::remove_dir_all(downloads) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warn!(%error, "removing old update downloads failed"),
    }
}

fn spread() -> Duration {
    let random = RandomState::new().hash_one(SystemTime::now());
    SPREAD.mul_f64((random % 1000) as f64 / 1000.0)
}

fn backoff(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(8);
    BACKOFF.saturating_mul(1 << doublings).min(EVERY)
}

/// Notices a wake: the wall clock runs on while the device sleeps, the monotonic clock does
/// not (on Linux and macOS; on Windows the agent also sees the wake as a network change).
struct WakeWatch {
    wall: SystemTime,
    mono: std::time::Instant,
}

impl WakeWatch {
    fn new() -> Self {
        Self {
            wall: SystemTime::now(),
            mono: std::time::Instant::now(),
        }
    }

    fn woke(&mut self) -> bool {
        let (wall, mono) = (SystemTime::now(), std::time::Instant::now());
        let walked = wall.duration_since(self.wall).unwrap_or_default();
        let ran = mono.duration_since(self.mono);
        self.wall = wall;
        self.mono = mono;
        walked.saturating_sub(ran) > WAKE_GAP
    }
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Profile, Routes, RuleCounts, Selection};

    use super::*;

    fn status(connected: bool) -> AgentStatus {
        let selection = Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        };
        AgentStatus {
            connection: if connected {
                ConnectionState::Connected {
                    selection,
                    since: Timestamp::now(),
                }
            } else {
                ConnectionState::Connecting { selection }
            },
            selection: Some(selection),
            exits: Vec::new(),
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept: 0,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
        }
    }

    /// An updater whose state file holds an install from `from` to `to` that needed the hub.
    fn pending_install(
        from: Version,
        to: Version,
    ) -> (tempfile::TempDir, Updates, watch::Sender<AgentStatus>) {
        let dir = tempfile::tempdir().unwrap();
        let file = StateFile::new(dir.path().join(state::UPDATE_FILE));
        file.save(&UpdateState {
            pending: Some(Pending {
                from: from.to_string(),
                to: to.to_string(),
                at: Timestamp::now(),
                need_connected: true,
            }),
            ..UpdateState::default()
        })
        .unwrap();
        let (sender, status) = watch::channel(status(false));
        let updates = Updates::new(Config {
            state_dir: dir.path().to_owned(),
            run_dir: None,
            client: Client::new(None),
            status,
            events: EventLog::default(),
        });
        (dir, updates, sender)
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_new_agent_keeps_the_record_until_the_upgrade_accepted_it() {
        let current = installed_version();
        let (dir, updates, sender) = pending_install(Version::new(0, 0, 1), current);
        let settling = tokio::spawn({
            let updates = updates.clone();
            async move { updates.settle().await }
        });
        sleep(ACCEPT_AFTER / 2).await;
        let saved = StateFile::new(dir.path().join(state::UPDATE_FILE)).load();
        assert!(
            saved.pending.is_some(),
            "judged before the upgrade's wait was over"
        );

        sleep(ACCEPT_AFTER).await;
        sender.send_replace(status(true));
        settling.await.unwrap();
        let saved = StateFile::new(dir.path().join(state::UPDATE_FILE)).load();
        assert_eq!(saved.pending, None);
        assert_eq!(
            saved.last_install.map(|outcome| outcome.result),
            Some(Verdict::Installed)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_agent_put_back_that_reaches_the_hub_skips_the_version_after_three_tries() {
        let current = installed_version();
        let newer = Version::new(current.major, current.minor, current.patch + 1);
        let (dir, updates, sender) = pending_install(current, newer);
        sender.send_replace(status(true));
        let pending = updates.state().pending;
        for try_number in 1..=state::MAX_ATTEMPTS {
            updates.change(|state| state.pending.clone_from(&pending));
            updates.settle().await;
            let saved = StateFile::new(dir.path().join(state::UPDATE_FILE)).load();
            assert_eq!(saved.pending, None);
            let last = try_number == state::MAX_ATTEMPTS;
            assert_eq!(saved.is_bad(newer), last);
            let waits = saved.waits_until(newer, Timestamp::now()).is_some();
            assert_eq!(waits, !last);
            let verdict = if last {
                Verdict::RolledBack
            } else {
                Verdict::Failed
            };
            assert_eq!(
                saved.last_install.map(|install| install.result),
                Some(verdict)
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_agent_put_back_without_the_hub_tries_the_version_again() {
        let current = installed_version();
        let newer = Version::new(current.major, current.minor, current.patch + 1);
        let (_dir, updates, _status) = pending_install(current, newer);
        updates.settle().await;
        let state = updates.state();
        assert!(!state.is_bad(newer));
        assert_eq!(state.attempts.get(&newer.to_string()), Some(&1));
        assert_eq!(
            state.last_install.map(|outcome| outcome.result),
            Some(Verdict::Failed)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_a_running_installer_never_holds_the_agent_from_stopping() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let watched = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = i32::try_from(watched.id()).unwrap();
        let _dir = runtime.block_on(async {
            let (dir, updates, _sender) =
                pending_install(installed_version(), Version::new(9, 9, 9));
            tokio::spawn(updates.watch_installer(watched, Version::new(9, 9, 9)));
            sleep(Duration::from_millis(50)).await;
            dir
        });
        let stopping = std::time::Instant::now();
        drop(runtime);
        assert!(
            stopping.elapsed() < Duration::from_secs(5),
            "the runtime waited {:?} for the installer",
            stopping.elapsed()
        );
        // SAFETY: `pid` is the test's own child, still running: the watch never reaped it.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    }

    #[test]
    fn test_backoff_doubles_from_an_hour_up_to_the_check_interval() {
        assert_eq!(backoff(1), BACKOFF);
        assert_eq!(backoff(2), BACKOFF * 2);
        assert_eq!(backoff(3), BACKOFF * 4);
        assert_eq!(backoff(4), EVERY);
        assert_eq!(backoff(40), EVERY);
    }

    #[test]
    fn test_spread_stays_within_its_bound() {
        for _ in 0..100 {
            assert!(spread() < SPREAD);
        }
    }

    #[test]
    fn test_a_refused_release_waits_for_the_next_check_and_an_unread_one_is_retried() {
        let refused = unusable(&NewestError::Unsigned);
        assert!(matches!(refused, (Verdict::Refused, Round::Done)));
        let unread = NewestError::Sums(FetchError::Redirects);
        assert!(matches!(
            unusable(&unread),
            (Verdict::Failed, Round::Failed)
        ));
    }

    #[test]
    fn test_the_updater_goes_by_the_agents_own_version() {
        let agent = env!("CARGO_PKG_VERSION");
        assert_eq!(installed_version().to_string(), agent);
        assert_eq!(USER_AGENT, format!("groupn-agent/{agent}"));
    }
}
