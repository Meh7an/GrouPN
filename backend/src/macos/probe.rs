//! Read-only checks of this Mac: who holds a UDP port.

use std::{
    process::Stdio,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use shared::PortHealth;
use tokio::{process::Command, time::timeout};

use crate::macos_output::lsof_pids;

/// The wait after the first failed `lsof` run; it doubles with each failure after it.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait between two `lsof` runs while they fail.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// How long one `lsof` run may take before it is killed and counts as failed. The agent's
/// health pass waits for it, so a hung run would stall the agent.
const LSOF_LIMIT: Duration = Duration::from_secs(5);

/// The system checks of this Mac.
#[derive(Debug)]
pub struct MacProbe {
    program: &'static str,
    limit: Duration,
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
        Self::with_program("lsof", LSOF_LIMIT)
    }
}

impl MacProbe {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_program(program: &'static str, limit: Duration) -> Self {
        Self {
            program,
            limit,
            memory: Mutex::default(),
        }
    }

    /// Reports UDP `port`: free, held by this process, or held by another. While `lsof` cannot
    /// be started or does not finish within its limit, the last answer stands and no new run is
    /// tried until the backoff ends: a spawn takes several descriptors, and the usual reason it
    /// fails is that none are left.
    pub async fn udp_port(&self, port: u16) -> PortHealth {
        let now = Instant::now();
        if !self.memory().backoff.is_due(now) {
            return self.memory().remembered(port);
        }
        let run = Command::new(self.program)
            .args(["-nP", &format!("-iUDP:{port}"), "-F", "p"])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        // lsof exits with 1 when nothing matches, so only its output counts.
        let error = match timeout(self.limit, run).await {
            Ok(Ok(output)) => {
                let health = holder(&lsof_pids(&String::from_utf8_lossy(&output.stdout)));
                let mut memory = self.memory();
                memory.backoff.succeeded();
                memory.last = Some((port, health.clone()));
                return health;
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => format!("no answer within {:?}", self.limit),
        };
        let mut memory = self.memory();
        let wait = memory.backoff.failed(now);
        tracing::warn!(%error, port, ?wait, "running lsof failed");
        memory.remembered(port)
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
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
    use std::{
        fs,
        net::{Ipv4Addr, UdpSocket},
        os::unix::fs::PermissionsExt,
    };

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

    #[tokio::test]
    async fn test_a_port_this_process_holds_is_listening() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(MacProbe::new().udp_port(port).await, PortHealth::Listening);
        drop(socket);
        assert_eq!(
            MacProbe::new().udp_port(port).await,
            PortHealth::NotListening
        );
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

    #[tokio::test]
    async fn test_failed_spawn_keeps_the_last_answer_and_waits_before_trying_again() {
        let probe = MacProbe::with_program("/nonexistent/lsof", LSOF_LIMIT);
        let listening = (51821, PortHealth::Listening);
        probe.memory.lock().unwrap().last = Some(listening.clone());

        assert_eq!(probe.udp_port(listening.0).await, listening.1);
        let retry_at = probe.memory.lock().unwrap().backoff.retry_at;
        assert!(retry_at.is_some(), "the failure started a backoff");

        assert_eq!(probe.udp_port(listening.0).await, listening.1);
        assert_eq!(
            probe.memory.lock().unwrap().backoff.retry_at,
            retry_at,
            "no spawn was tried during the backoff"
        );
        assert_eq!(probe.udp_port(1).await, PortHealth::NotListening);
    }

    #[tokio::test]
    async fn test_a_hung_lsof_is_cut_off_at_its_limit_and_the_last_answer_stands() {
        let dir = std::env::temp_dir().join(format!("groupn-probe-hang-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("lsof");
        fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let program: &'static str = script.to_str().unwrap().to_owned().leak();
        let probe = MacProbe::with_program(program, Duration::from_millis(200));
        let listening = (51821, PortHealth::Listening);
        probe.memory.lock().unwrap().last = Some(listening.clone());

        let started = Instant::now();
        assert_eq!(probe.udp_port(listening.0).await, listening.1);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the run was cut off"
        );
        assert!(
            probe.memory.lock().unwrap().backoff.retry_at.is_some(),
            "the hung run started a backoff"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
