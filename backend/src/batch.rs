//! An OS table that is read once for every caller that waits for it.
//!
//! A flow's socket is in the table before its first packet is on the wire, so a read that
//! *starts* after a caller arrived finds that caller's socket. Callers that wait behind a read
//! in progress therefore share the next one, however many they are (M0.3: one read per batch of
//! waiting flows kept a burst from falling behind, one read per flow fell 15 ms behind).

use std::{
    fmt, io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use shared::Protocol;

/// The OS table of sockets, one read at a time.
pub trait Table: Send {
    /// One socket of the table.
    type Row: fmt::Debug;

    /// Reads every IPv4 socket of `protocol`.
    ///
    /// # Errors
    /// The OS refused the table read.
    fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Self::Row>>;
}

#[derive(Debug)]
pub struct Batched<T: Table> {
    started: AtomicU64,
    reader: Mutex<Reader<T>>,
}

#[derive(Debug)]
struct Reader<T: Table> {
    table: T,
    tcp: Cached<T::Row>,
    udp: Cached<T::Row>,
}

#[derive(Debug)]
struct Cached<R> {
    /// The number of the read this is the result of, in the order the reads began.
    read: u64,
    rows: Arc<Vec<R>>,
}

impl<R> Default for Cached<R> {
    fn default() -> Self {
        Self {
            read: 0,
            rows: Arc::default(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Table> Batched<T> {
    pub fn new(table: T) -> Self {
        Self {
            started: AtomicU64::new(0),
            reader: Mutex::new(Reader {
                table,
                tcp: Cached::default(),
                udp: Cached::default(),
            }),
        }
    }

    /// The sockets of `protocol` as of now or later.
    ///
    /// # Errors
    /// The OS refused the table read.
    pub fn rows(&self, protocol: Protocol) -> io::Result<Arc<Vec<T::Row>>> {
        self.rows_since(protocol, self.started.load(Ordering::Acquire))
    }

    /// The sockets of `protocol` from a read that began after `arrived` reads had begun.
    fn rows_since(&self, protocol: Protocol, arrived: u64) -> io::Result<Arc<Vec<T::Row>>> {
        let mut reader = lock(&self.reader);
        let reader = &mut *reader;
        let cached = match protocol {
            Protocol::Tcp => &mut reader.tcp,
            Protocol::Udp => &mut reader.udp,
        };
        if cached.read > arrived {
            return Ok(Arc::clone(&cached.rows));
        }
        let read = self.started.fetch_add(1, Ordering::AcqRel) + 1;
        let rows = Arc::new(reader.table.read(protocol)?);
        *cached = Cached {
            read,
            rows: Arc::clone(&rows),
        };
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    /// A table of one number per protocol that counts its reads.
    #[derive(Debug, Default)]
    struct Counting {
        reads: Arc<AtomicU32>,
    }

    impl Table for Counting {
        type Row = u32;

        fn read(&mut self, protocol: Protocol) -> io::Result<Vec<u32>> {
            let read = self.reads.fetch_add(1, Ordering::Relaxed) + 1;
            Ok(vec![read, u32::from(protocol == Protocol::Udp)])
        }
    }

    #[test]
    fn test_a_caller_that_arrived_before_a_read_began_shares_it_and_a_later_one_reads_again() {
        let reads = Arc::new(AtomicU32::new(0));
        let batched = Batched::new(Counting {
            reads: Arc::clone(&reads),
        });

        let first = batched.rows_since(Protocol::Tcp, 0).unwrap();
        let shared = batched.rows_since(Protocol::Tcp, 0).unwrap();
        assert_eq!(
            reads.load(Ordering::Relaxed),
            1,
            "both arrived before read 1"
        );
        assert!(Arc::ptr_eq(&first, &shared));

        batched.rows_since(Protocol::Tcp, 1).unwrap();
        assert_eq!(
            reads.load(Ordering::Relaxed),
            2,
            "arrived after read 1 began"
        );
        batched.rows(Protocol::Tcp).unwrap();
        assert_eq!(reads.load(Ordering::Relaxed), 3);
        let udp = batched.rows_since(Protocol::Udp, 0).unwrap();
        assert_eq!(
            reads.load(Ordering::Relaxed),
            4,
            "the protocols are cached apart"
        );
        assert_eq!(udp[1], 1);
    }

    #[test]
    fn test_a_failed_read_is_not_kept() {
        struct Failing(bool);
        impl Table for Failing {
            type Row = u8;

            fn read(&mut self, _: Protocol) -> io::Result<Vec<u8>> {
                self.0 = !self.0;
                if self.0 {
                    Err(io::Error::other("refused"))
                } else {
                    Ok(vec![7])
                }
            }
        }
        let batched = Batched::new(Failing(false));

        assert!(batched.rows(Protocol::Tcp).is_err());
        assert_eq!(*batched.rows(Protocol::Tcp).unwrap(), [7]);
    }
}
