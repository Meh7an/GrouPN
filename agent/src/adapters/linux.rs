//! The Linux adapter source: the kernel's links, addresses and routes over rtnetlink (the
//! `backend` crate reads them), kept as a snapshot that a task refreshes whenever the kernel says
//! something changed, and a [`Signal::AdaptersChanged`] for the agent when the snapshot differs.
//!
//! The agent reads the snapshot synchronously, as the [`AdapterSource`] trait has it, so no
//! netlink round trip happens on its event loop.

use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use backend::linux::{Notices, read_adapters};
use tokio::{sync::mpsc, time::sleep};
use tracing::warn;

use super::{Adapter, AdapterSource};
use crate::{parts::Signal, restart::Scoped};

/// A burst of notices (a link goes, its addresses and routes follow) is read once, this long
/// after the first.
const SETTLE: Duration = Duration::from_millis(100);
/// The kernel is read again after this long without a notice, in case one was lost.
const POLL: Duration = Duration::from_secs(30);

/// The machine's adapters as the kernel last listed them.
#[derive(Debug, Clone, Default)]
pub struct LinuxAdapters {
    found: Arc<Mutex<Vec<Adapter>>>,
}

impl LinuxAdapters {
    /// Reads the adapters once and starts following the kernel's notices on the current runtime.
    /// The task stops when the returned handle is dropped.
    ///
    /// # Errors
    /// Returns why the kernel's notices could not be listened to or the adapters not read.
    pub async fn start(signals: mpsc::Sender<Signal>) -> io::Result<(Self, Scoped)> {
        let notices = Notices::listen()?;
        let source = Self::default();
        source.store(read_all().await?);
        let task = Scoped::spawn(follow(source.clone(), notices, signals));
        Ok((source, task))
    }

    /// Keeps `adapters` as the snapshot; returns whether it differs from the one before.
    fn store(&self, adapters: Vec<Adapter>) -> bool {
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *found != adapters;
        *found = adapters;
        changed
    }
}

impl AdapterSource for LinuxAdapters {
    fn read(&self) -> io::Result<Vec<Adapter>> {
        Ok(self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }
}

async fn read_all() -> io::Result<Vec<Adapter>> {
    Ok(read_adapters()
        .await?
        .into_iter()
        .map(Adapter::from)
        .collect())
}

impl From<backend::linux::Adapter> for Adapter {
    fn from(found: backend::linux::Adapter) -> Self {
        Self {
            id: found.id,
            index: found.index,
            name: found.name,
            kind: found.kind,
            up: found.up,
            ipv4: found.ipv4,
            lans: found.lans,
            gateway: found.gateway,
            metric: found.metric,
        }
    }
}

/// Reads the kernel again after each settled notice and at every [`POLL`], and tells the agent
/// whenever the adapters differ, until the agent's side is gone.
async fn follow(source: LinuxAdapters, mut notices: Notices, signals: mpsc::Sender<Signal>) {
    let mut listening = true;
    loop {
        tokio::select! {
            more = notices.next(), if listening => {
                if more {
                    sleep(SETTLE).await;
                    notices.drain();
                } else {
                    warn!("the kernel's notices stopped; the adapters are read by polling only");
                    listening = false;
                }
            }
            () = sleep(POLL) => {}
        }
        match read_all().await {
            Ok(found) => {
                if source.store(found) && signals.send(Signal::AdaptersChanged).await.is_err() {
                    return;
                }
            }
            Err(error) => warn!(%error, "reading the adapters failed; keeping the last ones"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, process::Command, thread};

    use shared::AdapterKind;
    use tokio::time::timeout;

    use super::*;
    use crate::adapters::testing::wired;

    #[test]
    fn test_a_snapshot_reports_whether_it_changed() {
        let source = LinuxAdapters::default();

        assert!(source.store(vec![wired("eth0", 100)]));
        assert!(!source.store(vec![wired("eth0", 100)]));
        assert!(source.store(vec![wired("eth0", 200)]));
        assert_eq!(source.read().unwrap().len(), 1);
    }

    #[test]
    fn test_a_kernel_adapter_is_taken_over_field_for_field() {
        let found = backend::linux::Adapter {
            index: 4,
            name: "enp0s5".to_owned(),
            id: "52:54:00:ab:cd:01".parse().unwrap(),
            kind: AdapterKind::Wired,
            up: true,
            ipv4: vec![Ipv4Addr::new(192, 168, 1, 10)],
            lans: vec!["192.168.1.10/24".parse().unwrap()],
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
            metric: Some(100),
        };

        let adapter = Adapter::from(found);

        assert_eq!(adapter.index, 4);
        assert_eq!(adapter.id.as_str(), "52:54:00:ab:cd:01");
        assert_eq!(adapter.kind, AdapterKind::Wired);
        assert_eq!(adapter.metric, Some(100));
        assert_eq!(adapter.lans.len(), 1);
        assert_eq!(adapter.readiness(), Ok(()));
    }

    fn ip(arguments: &[&str]) -> bool {
        Command::new("ip")
            .args(arguments)
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Runs `work` on a thread of its own in a network namespace of its own, so the machine's
    /// adapters stay as they are; `false` when that is not possible here (not root, no `ip`).
    fn in_a_namespace(work: impl FnOnce() + Send + 'static) -> bool {
        thread::spawn(move || {
            // SAFETY: plain system calls with constant arguments.
            let root = unsafe { libc::geteuid() } == 0;
            // SAFETY: `unshare` takes only flags and changes this thread's namespace.
            if !root || unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                return false;
            }
            if Command::new("ip").arg("-V").output().is_err() {
                return false;
            }
            work();
            true
        })
        .join()
        .unwrap()
    }

    #[test]
    fn test_a_link_added_and_a_default_route_are_seen_and_signalled_in_a_namespace() {
        let ran = in_a_namespace(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let (signals, mut received) = mpsc::channel(8);
                let (source, _following) = LinuxAdapters::start(signals).await.unwrap();
                assert!(source.read().unwrap().iter().any(|a| a.name == "lo"));

                assert!(ip(&["link", "add", "gn-dummy0", "type", "dummy"]));
                assert!(ip(&["addr", "add", "192.0.2.10/24", "dev", "gn-dummy0"]));
                assert!(ip(&["link", "set", "gn-dummy0", "up"]));
                assert!(ip(&[
                    "route",
                    "add",
                    "default",
                    "via",
                    "192.0.2.1",
                    "dev",
                    "gn-dummy0",
                    "metric",
                    "42"
                ]));
                let wake = timeout(Duration::from_secs(2), received.recv()).await;

                assert_eq!(wake.unwrap(), Some(Signal::AdaptersChanged));
                let mut last = source.read().unwrap();
                while let Ok(Some(_)) = timeout(Duration::from_millis(500), received.recv()).await {
                    last = source.read().unwrap();
                }
                let dummy = last
                    .iter()
                    .find(|adapter| adapter.name == "gn-dummy0")
                    .expect("the new link is listed");
                assert_eq!(dummy.kind, AdapterKind::Virtual);
                assert_eq!(dummy.ipv4, [Ipv4Addr::new(192, 0, 2, 10)]);
                assert_eq!(dummy.gateway, Some(Ipv4Addr::new(192, 0, 2, 1)));
                assert_eq!(dummy.metric, Some(42));
            });
        });
        if !ran {
            eprintln!("skipped: needs root, `ip` and a network namespace of its own");
        }
    }
}
