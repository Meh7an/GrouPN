//! The Windows adapter source: the adapters and IPv4 default routes from the IP Helper API (the
//! `backend` crate reads them), kept as a snapshot that the backend's watcher refreshes on its
//! own thread after each settled route or interface notice and every 30 s, and a
//! [`Signal::AdaptersChanged`] for the agent when the snapshot differs.
//!
//! The agent reads the snapshot synchronously, as the [`AdapterSource`] trait has it, so no
//! Windows call happens on its event loop.

use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
};

use backend::windows::{Watch, read_adapters};
use tokio::sync::mpsc;
use tracing::warn;

use super::{Adapter, AdapterSource};
use crate::parts::Signal;

/// The machine's adapters as Windows last listed them.
#[derive(Debug, Clone, Default)]
pub struct WindowsAdapters {
    found: Arc<Mutex<Vec<Adapter>>>,
}

impl WindowsAdapters {
    /// Reads the adapters once and starts following Windows' notices. The watcher stops when the
    /// returned [`Watch`] is dropped.
    ///
    /// # Errors
    /// Returns why the adapters could not be read or the watcher could not start.
    pub fn start(signals: mpsc::Sender<Signal>) -> io::Result<(Self, Watch)> {
        let source = Self::default();
        source.store(read_all()?);
        let following = source.clone();
        let watch = Watch::start(move || match read_all() {
            Ok(found) => {
                if following.store(found) {
                    // The watcher's own thread, not the runtime's: waiting here is fine.
                    let _ = signals.blocking_send(Signal::AdaptersChanged);
                }
            }
            Err(error) => warn!(%error, "reading the adapters failed; keeping the last ones"),
        })?;
        Ok((source, watch))
    }

    /// Keeps `adapters` as the snapshot; returns whether it differs from the one before.
    fn store(&self, adapters: Vec<Adapter>) -> bool {
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *found != adapters;
        *found = adapters;
        changed
    }
}

impl AdapterSource for WindowsAdapters {
    fn read(&self) -> io::Result<Vec<Adapter>> {
        Ok(self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }
}

fn read_all() -> io::Result<Vec<Adapter>> {
    Ok(read_adapters()?.into_iter().map(Adapter::from).collect())
}

impl From<backend::windows::Adapter> for Adapter {
    fn from(found: backend::windows::Adapter) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::testing::wired;

    #[test]
    fn test_a_snapshot_reports_whether_it_changed() {
        let source = WindowsAdapters::default();

        assert!(source.store(vec![wired("Ethernet", 25)]));
        assert!(!source.store(vec![wired("Ethernet", 25)]));
        assert!(source.store(vec![wired("Ethernet", 35)]));
        assert_eq!(source.read().unwrap().len(), 1);
    }

    #[test]
    fn test_this_machines_adapters_are_read_with_the_loopback_among_them() {
        let adapters = read_all().unwrap();

        assert!(
            adapters
                .iter()
                .any(|adapter| adapter.kind == shared::AdapterKind::Loopback),
            "{adapters:?}"
        );
        assert!(adapters.iter().all(|adapter| adapter.index > 0));
    }
}
