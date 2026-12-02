//! Child processes the agent runs (wireguard-go on macOS, M2.5), restarted when they stop, with
//! their output captured into rotating logs.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use shared::ProcessHealth;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    sync::watch,
    time::timeout,
};
use tracing::warn;

use crate::{
    logs::RotatingLog,
    restart::{Scoped, supervise},
};

/// How long the last output of an ended child may take to reach its log; a grandchild that
/// keeps the pipe open would otherwise hold the restart forever.
const OUTPUT_DRAIN: Duration = Duration::from_secs(1);

/// What to start, and the name its log and health go by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSpec {
    pub name: &'static str,
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// How a child ended: its exit code, or `None` when a signal stopped it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildExit {
    pub code: Option<i32>,
}

impl fmt::Display for ChildExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "exited with code {code}"),
            None => f.write_str("stopped by a signal"),
        }
    }
}

/// Starts child processes; the OS backends provide the real one.
pub trait ProcessRunner: Send + Sync + 'static {
    type Child: RunningChild;

    /// Starts `spec` with its stdout and stderr piped.
    ///
    /// # Errors
    /// Returns the OS error from starting it.
    fn spawn(&self, spec: &ChildSpec) -> io::Result<Self::Child>;
}

/// A started child. Dropping it kills the child, so a stopped supervisor leaves none behind.
pub trait RunningChild: Send + 'static {
    type Output: AsyncRead + Send + Unpin + 'static;

    /// Takes the child's stdout and stderr, once.
    fn take_output(&mut self) -> Vec<Self::Output>;

    /// Waits for the child to end.
    ///
    /// # Errors
    /// Returns the OS error from waiting.
    fn wait(&mut self) -> impl Future<Output = io::Result<ChildExit>> + Send;
}

/// Why one run of a child ended.
#[derive(Debug, thiserror::Error)]
pub enum ChildError {
    #[error("starting it failed: {0}")]
    Spawn(io::Error),
    #[error("waiting for it failed: {0}")]
    Wait(io::Error),
    #[error("{0}")]
    Exited(ChildExit),
}

/// Runs `spec` under `runner` forever, restarting it with backoff, its output appended to
/// `<log_dir>/<name>.log`. Returns the supervising task (drop it to stop the child) and its
/// health.
///
/// # Errors
/// Returns the OS error from opening the log.
pub fn supervise_child<R: ProcessRunner>(
    runner: Arc<R>,
    spec: ChildSpec,
    log_dir: &Path,
) -> io::Result<(Scoped, watch::Receiver<ProcessHealth>)> {
    let log = Arc::new(Mutex::new(RotatingLog::open(log_dir, spec.name)?));
    let (health, seen) = watch::channel(ProcessHealth::Stopped);
    let name = spec.name;
    let task = supervise(
        name,
        move || run_child(Arc::clone(&runner), spec.clone(), Arc::clone(&log)),
        health,
    );
    Ok((task, seen))
}

async fn run_child<R: ProcessRunner>(
    runner: Arc<R>,
    spec: ChildSpec,
    log: Arc<Mutex<RotatingLog>>,
) -> Result<(), ChildError> {
    let mut child = runner.spawn(&spec).map_err(ChildError::Spawn)?;
    let mut captures: Vec<Scoped> = child
        .take_output()
        .into_iter()
        .map(|output| Scoped::spawn(capture(spec.name, output, Arc::clone(&log))))
        .collect();
    let exit = child.wait().await.map_err(ChildError::Wait)?;
    let drained = timeout(OUTPUT_DRAIN, async {
        for capture in &mut captures {
            capture.join().await;
        }
    })
    .await;
    if drained.is_err() {
        warn!(
            part = spec.name,
            "the child's output stayed open after it ended"
        );
    }
    Err(ChildError::Exited(exit))
}

/// Copies `output` into the log line by line until it ends.
async fn capture(name: &'static str, output: impl AsyncRead + Unpin, log: Arc<Mutex<RotatingLog>>) {
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) => return,
            Ok(_) => {
                let text = line.strip_suffix(b"\n").unwrap_or(&line);
                let text = text.strip_suffix(b"\r").unwrap_or(text);
                let written = log
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .write_line(text);
                if let Err(error) = written {
                    warn!(part = name, %error, "writing the child's log failed");
                }
            }
            Err(error) => {
                warn!(part = name, %error, "reading the child's output failed");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;

    #[tokio::test(start_paused = true)]
    async fn test_child_that_keeps_exiting_is_a_crash_loop_with_its_output_logged() {
        let dir = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::exiting_with(
            b"configure tun interface: not found\n",
        ));
        let spec = ChildSpec {
            name: "wireguard-go",
            program: PathBuf::from("wireguard-go"),
            args: vec!["utun".to_owned()],
        };
        let (_task, mut health) = supervise_child(Arc::clone(&runner), spec, dir.path()).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while !matches!(*health.borrow_and_update(), ProcessHealth::CrashLoop { .. }) {
            assert!(tokio::time::Instant::now() < deadline, "no crash loop");
            health.changed().await.unwrap();
        }
        assert_eq!(runner.spawned(), 5);
        let log = std::fs::read_to_string(dir.path().join("wireguard-go.log")).unwrap();
        assert_eq!(log.lines().count(), 5);
        assert!(
            log.lines()
                .all(|line| line == "configure tun interface: not found")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_child_that_cannot_start_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::failing_to_spawn());
        let spec = ChildSpec {
            name: "missing",
            program: PathBuf::from("missing"),
            args: Vec::new(),
        };
        let (_task, _health) = supervise_child(Arc::clone(&runner), spec, dir.path()).unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(runner.spawned(), 3, "runs at 0 s, 1 s and 3 s");
    }
}
