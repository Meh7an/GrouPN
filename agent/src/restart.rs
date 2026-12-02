//! Restarting a part that stops: backoff, crash-loop detection, and the loop that runs it.

use std::{collections::VecDeque, fmt, time::Duration};

use shared::ProcessHealth;
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, sleep},
};
use tracing::{info, warn};

/// The wait before the first restart; it doubles with each restart after it.
pub const FIRST_DELAY: Duration = Duration::from_secs(1);
/// The longest wait between two restarts.
pub const MAX_DELAY: Duration = Duration::from_secs(60);
/// A run this long counts as healthy, and the wait starts over from [`FIRST_DELAY`].
pub const HEALTHY_RUN: Duration = Duration::from_secs(5 * 60);
/// A run shorter than this is a quick exit.
pub const QUICK_EXIT: Duration = Duration::from_secs(60);
/// This many quick exits inside [`LOOP_WINDOW`] make a crash loop.
pub const LOOP_EXITS: usize = 5;
pub const LOOP_WINDOW: Duration = Duration::from_secs(10 * 60);
const RESTART_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// One part's restart history: how long to wait next, and whether it is crash-looping.
#[derive(Debug)]
pub struct RestartTracker {
    delay: Duration,
    quick_exits: VecDeque<Instant>,
    restarts: VecDeque<Instant>,
}

impl Default for RestartTracker {
    fn default() -> Self {
        Self {
            delay: FIRST_DELAY,
            quick_exits: VecDeque::new(),
            restarts: VecDeque::new(),
        }
    }
}

impl RestartTracker {
    /// Records a run that started at `started` and stopped at `stopped`, and returns how long
    /// to wait before the next start.
    pub fn stopped(&mut self, started: Instant, stopped: Instant) -> Duration {
        let ran = stopped.saturating_duration_since(started);
        if ran >= HEALTHY_RUN {
            self.delay = FIRST_DELAY;
        }
        if ran < QUICK_EXIT {
            self.quick_exits.push_back(stopped);
        }
        self.restarts.push_back(stopped);
        self.forget_before(stopped);
        let wait = self.delay;
        self.delay = (self.delay * 2).min(MAX_DELAY);
        wait
    }

    /// The part's health at `now`, while it runs or waits to run again.
    pub fn health(&mut self, now: Instant) -> ProcessHealth {
        self.forget_before(now);
        let restarts_24h = u32::try_from(self.restarts.len()).unwrap_or(u32::MAX);
        if self.quick_exits.len() >= LOOP_EXITS {
            ProcessHealth::CrashLoop { restarts_24h }
        } else {
            ProcessHealth::Running { restarts_24h }
        }
    }

    fn forget_before(&mut self, now: Instant) {
        forget_older(&mut self.quick_exits, now, LOOP_WINDOW);
        forget_older(&mut self.restarts, now, RESTART_WINDOW);
    }
}

fn forget_older(times: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while times
        .front()
        .is_some_and(|&at| now.saturating_duration_since(at) >= window)
    {
        times.pop_front();
    }
}

/// A spawned task that is aborted when dropped, so a stopped supervisor stops its part too.
#[derive(Debug)]
pub struct Scoped(JoinHandle<()>);

impl Scoped {
    pub fn spawn(future: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(tokio::spawn(future))
    }

    /// Waits for the task to end.
    pub async fn join(&mut self) {
        let _ = (&mut self.0).await;
    }
}

impl Drop for Scoped {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs a part forever: each run is a fresh task from `start`, and after it ends (an error, a
/// panic, or a clean return) the next one starts after the tracker's wait. `health` follows
/// every change. Stop it by dropping the returned task.
pub fn supervise<F, Fut, E>(
    name: &'static str,
    mut start: F,
    health: watch::Sender<ProcessHealth>,
) -> Scoped
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), E>> + Send + 'static,
    E: fmt::Display + Send + 'static,
{
    Scoped::spawn(async move {
        let mut tracker = RestartTracker::default();
        loop {
            let started = Instant::now();
            health.send_replace(tracker.health(started));
            let run = tokio::spawn(start());
            let guard = AbortGuard(run.abort_handle());
            let outcome = match run.await {
                Ok(Ok(())) => "returned".to_owned(),
                Ok(Err(error)) => error.to_string(),
                Err(join) => format!("panicked or was cancelled: {join}"),
            };
            drop(guard);
            let stopped = Instant::now();
            let wait = tracker.stopped(started, stopped);
            let state = tracker.health(stopped);
            if matches!(state, ProcessHealth::CrashLoop { .. }) {
                warn!(part = name, %outcome, ?wait, "crash loop, restarting after a wait");
            } else {
                info!(part = name, %outcome, ?wait, "stopped, restarting after a wait");
            }
            health.send_replace(state);
            sleep(wait).await;
        }
    })
}

struct AbortGuard(tokio::task::AbortHandle);

impl Drop for AbortGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };

    use super::*;

    #[test]
    fn test_tracker_wait_doubles_to_the_cap() {
        let mut tracker = RestartTracker::default();
        let mut now = Instant::now();
        let mut waits = Vec::new();
        for _ in 0..8 {
            let started = now;
            now += Duration::from_secs(1);
            waits.push(tracker.stopped(started, now).as_secs());
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
    }

    #[test]
    fn test_tracker_healthy_run_starts_the_wait_over() {
        let mut tracker = RestartTracker::default();
        let start = Instant::now();
        for second in 1..=4 {
            tracker.stopped(start, start + Duration::from_secs(second));
        }
        let long_run_end = start + Duration::from_secs(10) + HEALTHY_RUN;
        let wait = tracker.stopped(start + Duration::from_secs(10), long_run_end);
        assert_eq!(wait, FIRST_DELAY);
    }

    #[test]
    fn test_tracker_five_quick_exits_in_ten_minutes_is_a_crash_loop() {
        let mut tracker = RestartTracker::default();
        let mut now = Instant::now();
        for _ in 0..4 {
            let started = now;
            now += Duration::from_secs(5);
            tracker.stopped(started, now);
        }
        assert_eq!(
            tracker.health(now),
            ProcessHealth::Running { restarts_24h: 4 }
        );
        let started = now;
        now += Duration::from_secs(5);
        tracker.stopped(started, now);
        assert_eq!(
            tracker.health(now),
            ProcessHealth::CrashLoop { restarts_24h: 5 }
        );
        assert_eq!(
            tracker.health(now + LOOP_WINDOW),
            ProcessHealth::Running { restarts_24h: 5 },
            "quick exits older than the window no longer count"
        );
    }

    #[test]
    fn test_tracker_slow_exits_are_no_crash_loop() {
        let mut tracker = RestartTracker::default();
        let mut now = Instant::now();
        for _ in 0..6 {
            let started = now;
            now += QUICK_EXIT;
            tracker.stopped(started, now);
        }
        assert_eq!(
            tracker.health(now),
            ProcessHealth::Running { restarts_24h: 6 }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_supervise_part_that_keeps_failing_reports_a_crash_loop() {
        let runs = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&runs);
        let (health, mut seen) = watch::channel(ProcessHealth::Stopped);
        let _part = supervise(
            "failing",
            move || {
                counted.fetch_add(1, Ordering::Relaxed);
                async { Err::<(), _>("configure tun interface: file not found") }
            },
            health,
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        while !matches!(*seen.borrow_and_update(), ProcessHealth::CrashLoop { .. }) {
            assert!(Instant::now() < deadline, "no crash loop reported");
            seen.changed().await.unwrap();
        }
        assert_eq!(runs.load(Ordering::Relaxed), 5);
        assert_eq!(*seen.borrow(), ProcessHealth::CrashLoop { restarts_24h: 5 });
        tokio::time::sleep(Duration::from_secs(31 * 60)).await;
        assert!(
            runs.load(Ordering::Relaxed) <= 40,
            "backoff caps the restarts in 31 minutes, ran {}",
            runs.load(Ordering::Relaxed)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_supervise_panicking_part_is_restarted() {
        let runs = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&runs);
        let (health, _seen) = watch::channel(ProcessHealth::Stopped);
        let _part = supervise(
            "panicking",
            move || {
                let run = counted.fetch_add(1, Ordering::Relaxed);
                async move {
                    assert!(run > 0, "first run panics");
                    std::future::pending::<Result<(), &str>>().await
                }
            },
            health,
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(runs.load(Ordering::Relaxed), 2);
    }
}
