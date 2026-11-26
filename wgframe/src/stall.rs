//! Spots a client stream that swallows WireGuard handshakes: initiations go up, and nothing at
//! all comes back.
//!
//! WireGuard retries an unanswered initiation every 5 seconds, and on a working stream the
//! response comes back within one round trip. Keepalives are not counted, because an idle
//! tunnel can send them for about 2 minutes with nothing coming back.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use tokio::time::{Instant, MissedTickBehavior, interval};

/// A handshake initiation is 148 bytes and starts with message type 1 as a little-endian u32.
const INITIATION_LEN: usize = 148;
const INITIATION_TYPE: [u8; 4] = [1, 0, 0, 0];
const NOT_WAITING: u64 = u64::MAX;
const MIN_CHECK_INTERVAL: Duration = Duration::from_millis(10);
const MAX_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Reports whether `datagram` is a WireGuard handshake initiation.
pub(crate) fn is_handshake_initiation(datagram: &[u8]) -> bool {
    datagram.len() == INITIATION_LEN && datagram.starts_with(&INITIATION_TYPE)
}

/// Tracks one stream's oldest handshake initiation that nothing has come back since.
#[derive(Debug)]
pub(crate) struct StallWatch {
    origin: Instant,
    /// Milliseconds after `origin`, or `NOT_WAITING`.
    waiting_since: AtomicU64,
}

impl StallWatch {
    pub(crate) fn new(origin: Instant) -> Self {
        Self {
            origin,
            waiting_since: AtomicU64::new(NOT_WAITING),
        }
    }

    /// Records an initiation sent up the stream at `now`, keeping the oldest one.
    pub(crate) fn initiation_sent(&self, now: Instant) {
        let _ = self.waiting_since.compare_exchange(
            NOT_WAITING,
            self.millis(now),
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }

    /// Records a datagram that came down the stream.
    pub(crate) fn received(&self) {
        // Nearly every datagram arrives with nothing waiting; loading first spares the shared
        // cache line a write per datagram.
        if self.waiting_since.load(Ordering::Relaxed) != NOT_WAITING {
            self.waiting_since.store(NOT_WAITING, Ordering::Relaxed);
        }
    }

    /// Returns how long the oldest unanswered initiation has waited at `now`.
    pub(crate) fn unanswered_for(&self, now: Instant) -> Option<Duration> {
        let since = self.waiting_since.load(Ordering::Relaxed);
        (since != NOT_WAITING)
            .then(|| Duration::from_millis(self.millis(now).saturating_sub(since)))
    }

    /// Waits until an initiation has gone unanswered for `limit`, and returns how long it waited.
    pub(crate) async fn stalled(&self, limit: Duration) -> Duration {
        let mut checks = interval((limit / 4).clamp(MIN_CHECK_INTERVAL, MAX_CHECK_INTERVAL));
        checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            checks.tick().await;
            if let Some(waited) = self.unanswered_for(Instant::now())
                && waited >= limit
            {
                return waited;
            }
        }
    }

    fn millis(&self, at: Instant) -> u64 {
        // Only a stream older than 500 million years would saturate; staying below NOT_WAITING
        // keeps such a time readable as a wait.
        u64::try_from(at.saturating_duration_since(self.origin).as_millis())
            .unwrap_or(NOT_WAITING - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn initiation() -> Vec<u8> {
        let mut datagram = vec![0; INITIATION_LEN];
        datagram[0] = 1;
        datagram
    }

    #[test]
    fn test_is_handshake_initiation_type_1_of_148_bytes_is_true() {
        assert!(is_handshake_initiation(&initiation()));
    }

    #[test]
    fn test_is_handshake_initiation_other_type_or_length_is_false() {
        let mut response = initiation();
        response[0] = 2;
        let mut data = initiation();
        data[0] = 4;
        let mut reserved_set = initiation();
        reserved_set[3] = 1;
        let mut short = initiation();
        short.pop();
        let mut long = initiation();
        long.push(0);
        for datagram in [response, data, reserved_set, short, long, Vec::new()] {
            assert!(!is_handshake_initiation(&datagram), "{datagram:?}");
        }
    }

    #[test]
    fn test_stall_watch_fresh_is_not_waiting() {
        let origin = Instant::now();
        let watch = StallWatch::new(origin);
        assert_eq!(watch.unanswered_for(origin + Duration::from_secs(60)), None);
    }

    #[test]
    fn test_stall_watch_retried_initiations_count_from_the_oldest() {
        let origin = Instant::now();
        let watch = StallWatch::new(origin);
        watch.initiation_sent(origin + Duration::from_secs(1));
        watch.initiation_sent(origin + Duration::from_secs(6));
        let waited = watch.unanswered_for(origin + Duration::from_secs(11));
        assert_eq!(waited, Some(Duration::from_secs(10)));
    }

    #[test]
    fn test_stall_watch_received_datagram_clears_the_wait() {
        let origin = Instant::now();
        let watch = StallWatch::new(origin);
        watch.initiation_sent(origin);
        watch.received();
        assert_eq!(watch.unanswered_for(origin + Duration::from_secs(30)), None);
    }

    #[tokio::test]
    async fn test_stall_watch_unanswered_past_limit_reports_stall() {
        let watch = StallWatch::new(Instant::now());
        watch.initiation_sent(Instant::now());
        let limit = Duration::from_millis(50);
        let waited = tokio::time::timeout(Duration::from_secs(5), watch.stalled(limit))
            .await
            .expect("stall reported in time");
        assert!(waited >= limit);
    }
}
