//! Where the adapters come from: the OS, read by one source per OS.

use std::{fmt, io};

use super::Adapter;

/// What the agent reads the machine's adapters from. An OS source answers a read from the OS's
/// own tables; the wake-up on each change comes through the agent's signals, not through this
/// trait.
pub trait AdapterSource: fmt::Debug + Send + Sync + 'static {
    /// Every adapter the OS lists now, tunnels and virtual ones included.
    ///
    /// # Errors
    /// Returns why the OS could not be read; the agent then keeps the adapters it knows.
    fn read(&self) -> io::Result<Vec<Adapter>>;
}

/// A source that knows no adapter: what every OS has until its own source is written. The status
/// then says "adapters: none known", and no rule changes anything.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAdapters;

impl AdapterSource for NoAdapters {
    fn read(&self) -> io::Result<Vec<Adapter>> {
        Ok(Vec::new())
    }
}

/// The source for this OS.
pub fn system_source() -> Box<dyn AdapterSource> {
    Box::new(NoAdapters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_adapters_reads_an_empty_table() {
        assert!(NoAdapters.read().unwrap().is_empty());
        assert!(system_source().read().unwrap().is_empty());
    }
}
