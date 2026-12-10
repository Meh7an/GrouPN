//! Read-only checks of this Mac: who holds a UDP port.

use std::{
    process::Command,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use shared::PortHealth;

use crate::macos_output::lsof_pids;

/// The wait after the first failed `lsof` spawn; it doubles with each failure after it.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait between two `lsof` spawns while spawning fails.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// The system checks of this Mac.
#[derive(Debug)]
pub struct MacProbe {
    program: &'static str,
    memory: Mutex<Memory>,
}

/// What the last `lsof` runs left behind.
#[derive(Debug, Default)]
struct Memory {
    backoff: Backoff,
    last: Option<(u16, PortHealth)>,
}

impl Default for MacProbe {
    fn default() -> Self {
        Self::with_program("lsof")
    }
}

impl MacProbe {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_program(program: &'static str) -> Self {
        Self {
            program,
            memory: Mutex::default(),
        }
    }

    /// Reports UDP `port`: free, held by this process, or held by another. While `lsof` cannot
    /// be started, the last answer stands and no new start is tried until the backoff ends:
    /// a spawn takes several descriptors, and the usual reason it fails is that none are left.
    pub fn udp_port(&self, port: u16) -> PortHealth {
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if !memory.backoff.is_due(now) {
            return memory.remembered(port);
        }
        // lsof exits with 1 when nothing matches, so only its output counts.
        match Command::new(self.program)
            .args(["-nP", &format!("-iUDP:{port}"), "-F", "p"])
            .output()
        {
            Ok(output) => {
                memory.backoff.succeeded();
                let health = holder(&lsof_pids(&String::from_utf8_lossy(&output.stdout)));
                memory.last = Some((port, health.clone()));
                health
            }
            Err(error) => {
                let wait = memory.backoff.failed(now);
                tracing::warn!(%error, port, ?wait, "starting lsof failed");
                memory.remembered(port)
            }
        }
    }
}

impl Memory {
    fn remembered(&self, port: u16) -> PortHealth {
        match &self.last {
            Some((last_port, health)) if *last_port == port => health.clone(),
            _ => PortHealth::NotListening,
        }
    }
}

/// When the next spawn may be tried after failed ones.
#[derive(Debug)]
struct Backoff {
    delay: Duration,
    retry_at: Option<Instant>,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            delay: FIRST_BACKOFF,
            retry_at: None,
        }
    }
}

impl Backoff {
    fn is_due(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|at| now >= at)
    }

    /// Records a failure at `now`; returns the wait before the next try.
    fn failed(&mut self, now: Instant) -> Duration {
        let wait = self.delay;
        self.retry_at = Some(now + wait);
        self.delay = (self.delay * 2).min(MAX_BACKOFF);
        wait
    }

    fn succeeded(&mut self) {
        *self = Self::default();
    }
}

fn holder(pids: &[u32]) -> PortHealth {
    let this = std::process::id();
    if pids.contains(&this) {
        return PortHealth::Listening;
    }
    match pids.first() {
        Some(pid) => PortHealth::InUse {
            by: Some(format!("process {pid}")),
        },
        None => PortHealth::NotListening,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, UdpSocket};

    use super::*;

    #[test]
    fn test_holder_tells_this_process_from_another() {
        assert_eq!(holder(&[]), PortHealth::NotListening);
        assert_eq!(holder(&[std::process::id()]), PortHealth::Listening);
        assert_eq!(
            holder(&[1]),
            PortHealth::InUse {
                by: Some("process 1".to_owned())
            }
        );
    }

    #[test]
    fn test_a_port_this_process_holds_is_listening() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(MacProbe::new().udp_port(port), PortHealth::Listening);
        drop(socket);
        assert_eq!(MacProbe::new().udp_port(port), PortHealth::NotListening);
    }

    #[test]
    fn test_backoff_doubles_to_the_cap_and_a_success_starts_over() {
        let mut backoff = Backoff::default();
        let start = Instant::now();
        let waits: Vec<u64> = (0..8).map(|_| backoff.failed(start).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert!(!backoff.is_due(start + Duration::from_secs(59)));
        assert!(backoff.is_due(start + MAX_BACKOFF));
        backoff.succeeded();
        assert!(backoff.is_due(start));
        assert_eq!(backoff.failed(start), FIRST_BACKOFF);
    }

    #[test]
    fn test_failed_spawn_keeps_the_last_answer_and_waits_before_trying_again() {
        let probe = MacProbe::with_program("/nonexistent/lsof");
        let listening = (51821, PortHealth::Listening);
        probe.memory.lock().unwrap().last = Some(listening.clone());

        assert_eq!(probe.udp_port(listening.0), listening.1);
        let retry_at = probe.memory.lock().unwrap().backoff.retry_at;
        assert!(retry_at.is_some(), "the failure started a backoff");

        assert_eq!(probe.udp_port(listening.0), listening.1);
        assert_eq!(
            probe.memory.lock().unwrap().backoff.retry_at,
            retry_at,
            "no spawn was tried during the backoff"
        );
        assert_eq!(probe.udp_port(1), PortHealth::NotListening);
    }
}
