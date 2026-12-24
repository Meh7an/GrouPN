//! How long an upgrade waits for the new agent (M2.6): for as long as it finishes steps of its
//! start, and no longer than it has to for one that is dead or stuck. The MSI's wait uses this;
//! the package scripts on Linux and macOS hold the same rule in shell.

use std::time::{Duration, Instant};

/// A running agent that finishes no step for this long is stuck, or its hub does not answer.
pub const STALL_WAIT: Duration = Duration::from_secs(20);
/// The whole wait, steps or not.
pub const READY_LIMIT: Duration = Duration::from_secs(60);
/// The service has a process by then, or it did not start.
pub const START_WAIT: Duration = Duration::from_secs(10);

/// One wait for a starting agent. Its marks are the caller's to read; this says when to stop
/// waiting for them.
#[derive(Debug)]
pub struct StartWait {
    began: Instant,
    /// When a step was last seen, or the process.
    moved: Instant,
    pid: Option<u32>,
    progress: Option<String>,
}

impl StartWait {
    pub fn new(now: Instant) -> Self {
        Self {
            began: now,
            moved: now,
            pid: None,
            progress: None,
        }
    }

    /// Takes the service's process and the content of its progress file as of `now`.
    ///
    /// # Errors
    /// Why there is nothing to wait for any more.
    pub fn look(
        &mut self,
        now: Instant,
        pid: Option<u32>,
        progress: Option<String>,
    ) -> Result<(), &'static str> {
        match (self.pid, pid) {
            (Some(first), current) if current != Some(first) => return Err("it exited"),
            (None, Some(_)) => {
                self.pid = pid;
                self.moved = now;
            }
            _ => {}
        }
        if progress != self.progress {
            self.progress = progress;
            self.moved = now;
        }
        if self.pid.is_none() && now.saturating_duration_since(self.began) >= START_WAIT {
            return Err("it did not start");
        }
        if now.saturating_duration_since(self.moved) >= STALL_WAIT {
            return Err("it stopped making progress, or its hub did not answer");
        }
        if now.saturating_duration_since(self.began) >= READY_LIMIT {
            return Err("it was still starting when the time was up");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: Option<u32> = Some(7);

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    fn step(count: u32) -> Option<String> {
        Some(format!("7 {count}\n"))
    }

    #[test]
    fn test_a_slow_start_is_waited_for_while_it_makes_steps() {
        let began = Instant::now();
        let mut wait = StartWait::new(began);
        for (count, at) in [(1, 0), (2, 15), (3, 34), (4, 53)] {
            assert_eq!(wait.look(began + seconds(at), PID, step(count)), Ok(()));
        }
        assert!(wait.look(began + READY_LIMIT, PID, step(5)).is_err());
    }

    #[test]
    fn test_a_start_without_steps_ends_the_wait_early() {
        let began = Instant::now();
        let mut wait = StartWait::new(began);
        assert_eq!(wait.look(began + seconds(1), PID, step(1)), Ok(()));
        assert_eq!(wait.look(began + seconds(20), PID, step(1)), Ok(()));
        assert!(wait.look(began + seconds(21), PID, step(1)).is_err());
    }

    #[test]
    fn test_an_agent_that_exited_ends_the_wait_at_once() {
        for next in [None, Some(8)] {
            let began = Instant::now();
            let mut wait = StartWait::new(began);
            assert_eq!(wait.look(began, PID, None), Ok(()));
            assert_eq!(
                wait.look(began + seconds(1), next, step(1)),
                Err("it exited")
            );
        }
    }

    #[test]
    fn test_a_service_without_a_process_ends_the_wait_soon() {
        let began = Instant::now();
        let mut wait = StartWait::new(began);
        assert_eq!(wait.look(began + seconds(9), None, None), Ok(()));
        assert_eq!(
            wait.look(began + seconds(10), None, None),
            Err("it did not start")
        );
    }
}
