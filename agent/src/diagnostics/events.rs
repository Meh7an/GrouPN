//! What the agent saw happen, kept in memory for the diagnostics export.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use shared::Timestamp;

/// The most events kept; older ones are dropped first.
pub const EVENT_LIMIT: usize = 500;
/// Events older than this are dropped.
pub const EVENT_AGE_SECS: i64 = 24 * 60 * 60;

/// One thing the agent saw happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: Timestamp,
    pub text: String,
}

/// The agent's recent events: connects, drops, recoveries, network changes, wakes and crash
/// loops. Clones share one log.
#[derive(Debug, Clone)]
pub struct EventLog {
    events: Arc<Mutex<VecDeque<Event>>>,
    /// When the log was made, at the agent's start: it holds nothing older.
    started: Timestamp,
}

impl Default for EventLog {
    fn default() -> Self {
        Self {
            events: Arc::default(),
            started: Timestamp::now(),
        }
    }
}

impl EventLog {
    /// When the log began, which is when the agent started.
    pub fn started(&self) -> Timestamp {
        self.started
    }

    /// Records `text` as happening now.
    pub fn record(&self, text: impl Into<String>) {
        self.record_at(Timestamp::now(), text);
    }

    /// Records `text` as happening `at`, dropping what is past [`EVENT_LIMIT`] or
    /// [`EVENT_AGE_SECS`].
    pub fn record_at(&self, at: Timestamp, text: impl Into<String>) {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        events.push_back(Event {
            at,
            text: text.into(),
        });
        while events.len() > EVENT_LIMIT
            || events
                .front()
                .is_some_and(|oldest| at.seconds_since(oldest.at) > EVENT_AGE_SECS)
        {
            events.pop_front();
        }
    }

    /// The events kept, oldest first.
    pub fn snapshot(&self) -> Vec<Event> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(1_764_320_000 + seconds)
    }

    #[test]
    fn test_event_log_keeps_the_newest_up_to_its_limit() {
        let log = EventLog::default();
        for index in 0..EVENT_LIMIT + 3 {
            log.record_at(at(0), format!("event {index}"));
        }

        let events = log.snapshot();

        assert_eq!(events.len(), EVENT_LIMIT);
        assert_eq!(events[0].text, "event 3");
    }

    #[test]
    fn test_event_log_drops_events_older_than_a_day() {
        let log = EventLog::default();
        log.record_at(at(0), "old");
        log.record_at(at(10), "kept");

        log.record_at(at(EVENT_AGE_SECS + 5), "new");

        let texts: Vec<String> = log.snapshot().into_iter().map(|event| event.text).collect();
        assert_eq!(texts, ["kept", "new"]);
    }

    #[test]
    fn test_event_log_clones_share_one_log() {
        let log = EventLog::default();
        log.clone().record("from a clone");

        assert_eq!(log.snapshot().len(), 1);
    }
}
