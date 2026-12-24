//! The macOS adapter source: the interfaces, their types and the active services' routers (the
//! `backend` crate reads them through `getifaddrs` and SystemConfiguration), kept as a snapshot
//! that a task refreshes whenever the routing socket says something changed, and a
//! [`Signal::AdaptersChanged`] for the agent when the snapshot differs.
//!
//! The agent reads the snapshot synchronously, as the [`AdapterSource`] trait has it, so no
//! configd round trip happens on its event loop.

use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use backend::macos::{read_adapters, route_notices};
use tokio::{sync::mpsc, task::spawn_blocking, time::sleep};
use tracing::warn;

use super::{Adapter, AdapterSource};
use crate::{parts::Signal, restart::Scoped};

/// A burst of routing messages (a link goes, its addresses and routes follow) is read once, this
/// long after the first; configd updates the services' state a moment after the kernel.
const SETTLE: Duration = Duration::from_millis(300);
/// macOS is read again after this long without a message, in case one was lost.
const POLL: Duration = Duration::from_secs(30);

/// The machine's adapters as macOS last listed them.
#[derive(Debug, Clone, Default)]
pub struct MacAdapters {
    found: Arc<Mutex<Vec<Adapter>>>,
}

impl MacAdapters {
    /// Reads the adapters once and starts following the routing socket on the current runtime.
    /// The task stops when the returned handle is dropped.
    ///
    /// # Errors
    /// Returns why the routing socket could not be opened or the adapters not read.
    pub async fn start(signals: mpsc::Sender<Signal>) -> io::Result<(Self, Scoped)> {
        let notices = route_notices()?;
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

impl AdapterSource for MacAdapters {
    fn read(&self) -> io::Result<Vec<Adapter>> {
        Ok(self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }
}

/// Reads macOS off the runtime's threads: configd is asked synchronously.
async fn read_all() -> io::Result<Vec<Adapter>> {
    let found = spawn_blocking(read_adapters)
        .await
        .map_err(io::Error::other)??;
    Ok(found.into_iter().map(Adapter::from).collect())
}

impl From<backend::macos::Adapter> for Adapter {
    fn from(found: backend::macos::Adapter) -> Self {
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

/// Reads macOS again after each settled burst of routing messages and at every [`POLL`], and
/// tells the agent whenever the adapters differ, until the agent's side is gone.
async fn follow(
    source: MacAdapters,
    mut notices: mpsc::Receiver<()>,
    signals: mpsc::Sender<Signal>,
) {
    let mut listening = true;
    loop {
        tokio::select! {
            more = notices.recv(), if listening => {
                if more.is_some() {
                    sleep(SETTLE).await;
                    while notices.try_recv().is_ok() {}
                } else {
                    warn!("the routing socket stopped; the adapters are read by polling only");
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
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};

    use router::socket2::{Domain, Protocol, Socket, Type};
    use shared::{AdapterRules, AdapterSkip};

    use super::*;
    use crate::adapters::{AdapterTable, testing::wired};

    #[test]
    fn test_a_snapshot_reports_whether_it_changed() {
        let source = MacAdapters::default();

        assert!(source.store(vec![wired("en0", 0)]));
        assert!(!source.store(vec![wired("en0", 0)]));
        assert!(source.store(vec![wired("en0", 1)]));
        assert_eq!(source.read().unwrap().len(), 1);
    }

    /// The read-only check on a real Mac (M3.3): what the source reads, the adapter the table
    /// would carry by, every tunnel and virtual adapter kept out, and a TCP connect kept on the
    /// carrier with `IP_BOUND_IF`. Run by hand: `cargo test -p agent macos_adapters_on_this_mac
    /// -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "reads this Mac's adapters and connects out; run by hand"]
    async fn test_macos_adapters_on_this_mac() {
        let adapters = read_all().await.unwrap();
        let mut table = AdapterTable::new(AdapterRules::new());
        table.set_adapters(adapters.clone());
        for entry in table.status(None, &[]) {
            println!(
                "{:<10} {:<9} {:<18} {:?}",
                entry.name,
                format!("{:?}", entry.kind).to_lowercase(),
                entry.id.as_str(),
                entry.skipped
            );
        }
        let carrier = table.choose(&[]).expect("an adapter can carry").clone();
        println!("carrier: {} (index {})", carrier.name, carrier.index);
        for adapter in &adapters {
            let overlay = shared::Overlay::DEFAULT;
            if adapter.owner(overlay).is_some() || adapter.protection(overlay).is_some() {
                assert_ne!(adapter.id, carrier.id, "{} is protected", adapter.name);
                println!(
                    "kept out: {} ({:?})",
                    adapter.name,
                    adapter.protection(overlay)
                );
            }
        }
        assert_ne!(
            table.skip_reason(&carrier),
            Some(AdapterSkip::Tailscale),
            "the carrier is no Tailscale"
        );
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
        socket
            .bind_device_by_index_v4(std::num::NonZeroU32::new(carrier.index))
            .unwrap();
        let target = SocketAddr::from((Ipv4Addr::new(1, 1, 1, 1), 443));
        socket
            .connect_timeout(&target.into(), Duration::from_secs(5))
            .unwrap();
        let stream: TcpStream = socket.into();
        println!(
            "connected {} -> {} bound to {}",
            stream.local_addr().unwrap(),
            stream.peer_addr().unwrap(),
            carrier.name
        );
    }
}
