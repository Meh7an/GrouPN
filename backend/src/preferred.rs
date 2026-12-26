//! The DNS servers of the network adapters that applications prefer (v0.3 M4.1), kept in memory for
//! the router: a name such an application is sent direct to is looked up through its adapter, by
//! the servers of that adapter's network.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// The adapters, by interface index, each with its DNS servers as last read.
#[derive(Debug, Default)]
pub struct PreferredAdapters(Mutex<BTreeMap<u32, Vec<SocketAddr>>>);

impl PreferredAdapters {
    /// Keeps exactly `adapters`. Returns whether one is new, whose servers are then to be read.
    pub fn set(&self, adapters: &[u32]) -> bool {
        let mut kept = self.lock();
        kept.retain(|index, _| adapters.contains(index));
        let known = kept.len();
        for &index in adapters {
            kept.entry(index).or_default();
        }
        kept.len() > known
    }

    /// The adapters kept.
    pub fn indexes(&self) -> Vec<u32> {
        self.lock().keys().copied().collect()
    }

    /// Notes the servers of the adapter `index`, if it is still kept.
    pub fn store(&self, index: u32, servers: Vec<SocketAddr>) {
        if let Some(known) = self.lock().get_mut(&index) {
            *known = servers;
        }
    }

    /// The servers of the adapter `index`; none before they are read, or when it has none.
    pub fn resolvers(&self, index: u32) -> Vec<SocketAddr> {
        self.lock().get(&index).cloned().unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<u32, Vec<SocketAddr>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_servers_are_kept_for_the_adapters_still_preferred() {
        let adapters = PreferredAdapters::default();
        let server: SocketAddr = "192.168.1.1:53".parse().unwrap();

        assert!(adapters.set(&[3, 4]));
        adapters.store(3, vec![server]);
        assert!(!adapters.set(&[3]), "nothing new to read");
        adapters.store(4, vec![server]);

        assert_eq!(adapters.indexes(), [3]);
        assert_eq!(adapters.resolvers(3), [server]);
        assert!(adapters.resolvers(4).is_empty());
        assert!(adapters.set(&[3, 5]));
        assert_eq!(adapters.resolvers(3), [server]);
    }
}
