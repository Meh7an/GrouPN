//! Network adapters (v0.2 M3.3): which adapter the tunnel and the direct traffic leave from, by
//! the rules the user set and by what the machine has.
//!
//! This module is the decision core, with no OS code and no socket: [`AdapterTable`] holds the
//! adapters an [`AdapterSource`] reads and the rules, and chooses by them; [`Failover`] turns
//! events (a change, a probe's result, a tick) into decisions; [`Adapters`] ties a source, a
//! table and a failover together for the agent. It lives in the agent because the agent owns what
//! the decisions move, the tunnel's outer socket, the router's direct sockets and the dial to the
//! hub, and it keeps to what a test can run on fakes.
//!
//! Until an OS has its source, [`system_source`] reads no adapter, the status says so, and the
//! rules are only stored.

mod adapter;
mod failover;
mod source;
mod table;
#[cfg(test)]
pub(crate) mod testing;

use std::time::Instant;

pub use adapter::{Adapter, Owner};
pub use failover::{
    Decision, EXIT_PROBE_EVERY, EXIT_PROBE_TIMEOUT, Event, FAILING_FOR, Failover, FailoverConfig,
    MoveReason, ProbeRole, RETURN_AFTER,
};
use shared::{AdapterRules, AdapterStatus};
pub use source::{AdapterSource, NoAdapters, system_source};
pub use table::AdapterTable;
use tracing::warn;

/// What the agent keeps: the source it reads, the table it builds, and the failover that says
/// which adapter carries.
#[derive(Debug)]
pub struct Adapters {
    source: Box<dyn AdapterSource>,
    table: AdapterTable,
    failover: Failover,
}

impl Adapters {
    pub fn new(source: Box<dyn AdapterSource>) -> Self {
        Self {
            source,
            table: AdapterTable::default(),
            failover: Failover::new(FailoverConfig::default()),
        }
    }

    /// Replaces the rules; they apply to the adapters at once.
    pub fn set_rules(&mut self, rules: AdapterRules, now: Instant) -> Decision {
        self.table.set_rules(rules);
        self.failover.handle(&self.table, Event::Changed, now)
    }

    /// Reads the adapters again, as after a link event. A source that cannot be read leaves the
    /// adapters as they were.
    pub fn refresh(&mut self, now: Instant) -> Decision {
        match self.source.read() {
            Ok(adapters) => self.table.set_adapters(adapters),
            Err(error) => warn!(%error, "the adapters could not be read; keeping the last ones"),
        }
        self.failover.handle(&self.table, Event::Changed, now)
    }

    /// The adapters as the status shows them.
    pub fn status(&self) -> Vec<AdapterStatus> {
        self.table
            .status(self.failover.carrier(), &self.failover.failing())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use shared::{AdapterId, AdapterRule, AdapterRuleEntry, AdapterSkip};

    use super::*;
    use crate::adapters::testing::{FakeSource, wired};

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn never(text: &str) -> AdapterRules {
        let mut rules = AdapterRules::new();
        rules.set(AdapterRuleEntry::new(id(text), AdapterRule::Never, None));
        rules
    }

    fn carriers(adapters: &Adapters) -> Vec<String> {
        adapters
            .status()
            .into_iter()
            .filter(|entry| entry.carries_tunnel)
            .map(|entry| entry.name)
            .collect()
    }

    #[test]
    fn test_with_the_empty_source_the_status_knows_no_adapter() {
        let mut adapters = Adapters::new(system_source());

        let decision = adapters.refresh(Instant::now());

        assert_eq!(decision, Decision::NoAdapter);
        assert!(adapters.status().is_empty());
    }

    #[test]
    fn test_with_the_empty_source_a_rule_is_stored_and_shown_as_not_present() {
        let mut adapters = Adapters::new(system_source());

        adapters.set_rules(never("{GONE}"), Instant::now());

        let status = adapters.status();
        assert_eq!(status.len(), 1);
        assert!(!status[0].present);
        assert_eq!(status[0].rule, AdapterRule::Never);
    }

    #[test]
    fn test_a_refresh_reads_the_source_and_the_status_names_the_carrier() {
        let source = FakeSource::new(vec![wired("eth0", 100), wired("wlan0", 600)]);
        let mut adapters = Adapters::new(Box::new(source.clone()));

        adapters.refresh(Instant::now());

        assert_eq!(carriers(&adapters), ["eth0"]);
        assert_eq!(adapters.status().len(), 2);
    }

    #[test]
    fn test_a_rule_edit_moves_the_carrier_at_once_and_a_removal_moves_it_too() {
        let source = FakeSource::new(vec![wired("eth0", 100), wired("wlan0", 600)]);
        let mut adapters = Adapters::new(Box::new(source.clone()));
        let now = Instant::now();
        adapters.refresh(now);

        adapters.set_rules(never("eth0"), now);
        assert_eq!(carriers(&adapters), ["wlan0"]);
        assert_eq!(
            adapters
                .status()
                .iter()
                .find(|entry| entry.id == id("eth0"))
                .and_then(|entry| entry.skipped),
            Some(AdapterSkip::Never)
        );

        adapters.set_rules(AdapterRules::new(), now);
        source.set(vec![wired("eth0", 100)]);
        adapters.refresh(now + Duration::from_secs(1));
        assert_eq!(carriers(&adapters), ["eth0"]);
    }

    #[test]
    fn test_a_source_that_cannot_be_read_leaves_the_adapters_as_they_were() {
        let source = FakeSource::new(vec![wired("eth0", 100)]);
        let mut adapters = Adapters::new(Box::new(source.clone()));
        adapters.refresh(Instant::now());
        source.break_reads(true);

        let decision = adapters.refresh(Instant::now());

        assert_eq!(decision, Decision::Stay);
        assert_eq!(carriers(&adapters), ["eth0"]);
    }
}
