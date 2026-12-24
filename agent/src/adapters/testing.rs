//! Fakes for the adapter tests: adapters to build tables from, and a source a test changes.

use std::{
    io,
    net::Ipv4Addr,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use shared::AdapterKind;

use super::{Adapter, AdapterSource};

/// A ready adapter named `name`, which is also its id, at metric 100.
pub fn adapter(name: &str, kind: AdapterKind) -> Adapter {
    Adapter {
        id: name.parse().unwrap(),
        index: 1,
        name: name.to_owned(),
        kind,
        up: true,
        ipv4: vec![Ipv4Addr::new(192, 168, 1, 10)],
        lans: vec!["192.168.1.10/24".parse().unwrap()],
        gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
        metric: Some(100),
    }
}

/// A ready wired adapter at `metric`.
pub fn wired(name: &str, metric: u32) -> Adapter {
    Adapter {
        metric: Some(metric),
        ..adapter(name, AdapterKind::Wired)
    }
}

/// `adapter` with the interface index `index`, which a socket is bound by.
pub fn indexed(adapter: Adapter, index: u32) -> Adapter {
    Adapter { index, ..adapter }
}

/// A source whose adapters a test sets and whose reads it can break; clones share them.
#[derive(Debug, Clone, Default)]
pub struct FakeSource {
    adapters: Arc<Mutex<Vec<Adapter>>>,
    broken: Arc<AtomicBool>,
}

impl FakeSource {
    pub fn new(adapters: Vec<Adapter>) -> Self {
        let source = Self::default();
        source.set(adapters);
        source
    }

    pub fn set(&self, adapters: Vec<Adapter>) {
        *self.adapters.lock().unwrap_or_else(PoisonError::into_inner) = adapters;
    }

    pub fn break_reads(&self, broken: bool) {
        self.broken.store(broken, Ordering::Relaxed);
    }
}

impl AdapterSource for FakeSource {
    fn read(&self) -> io::Result<Vec<Adapter>> {
        if self.broken.load(Ordering::Relaxed) {
            return Err(io::Error::other("the OS did not answer"));
        }
        Ok(self
            .adapters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }
}
