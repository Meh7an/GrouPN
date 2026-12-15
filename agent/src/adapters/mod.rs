//! Network adapters (v0.2 M3.3): which adapter the tunnel and the direct traffic leave from, by
//! the rules the user set and by what the machine has.
//!
//! The decision core has no OS code and no socket: [`AdapterTable`] holds the adapters an
//! [`AdapterSource`] reads and the rules, and chooses by them; [`Failover`] turns events (a
//! change, a probe's result, a tick) into decisions; [`Adapters`] ties a source, a table and a
//! failover together for the agent, which executes the decisions: it binds the tunnel's outer
//! socket, the router's direct sockets and the dial to the hub, runs the probes and keeps the
//! timer. The core lives in the agent because the agent owns what the decisions move, and it
//! keeps to what a test can run on fakes.
//!
//! The OS sources sit beside it. Until an OS has its source, [`system_source`] reads no adapter,
//! the status says so, and the rules are only stored. Linux has its source ([`LinuxAdapters`]);
//! each OS's constant below says how far its agent enforces the rules.

mod adapter;
mod failover;
#[cfg(target_os = "linux")]
mod linux;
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
#[cfg(target_os = "linux")]
pub use linux::LinuxAdapters;
use shared::{AdapterEnforcement, AdapterId, AdapterRules, AdapterStatus};
pub use source::{AdapterSource, NoAdapters, system_source};
pub use table::AdapterTable;
use tracing::warn;

/// How far the Linux agent enforces adapter rules: exactly, for the sockets it makes. The
/// tunnel's outer socket and the dial to the hub (one `transport::Client`) and every socket the
/// router dials direct are kept on the chosen adapter with `SO_BINDTOIFINDEX`, and move together
/// when it changes. Connections already open keep the adapter they were made on, and the
/// application rules' own routing (the *never* applications' table) still follows the OS's
/// physical path.
pub const LINUX_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::Exact;

/// The Windows agent reads no adapter and binds no socket yet.
pub const WINDOWS_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::NotYet;

/// The macOS agent reads no adapter and binds no socket yet.
pub const MACOS_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::NotYet;

/// What this build's OS does with adapter rules.
pub const fn current_enforcement() -> AdapterEnforcement {
    if cfg!(target_os = "linux") {
        LINUX_ADAPTER_ENFORCEMENT
    } else if cfg!(windows) {
        WINDOWS_ADAPTER_ENFORCEMENT
    } else {
        MACOS_ADAPTER_ENFORCEMENT
    }
}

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

    /// Time passed: the next probe of the carrier may be due, or a better adapter ready.
    pub fn tick(&mut self, now: Instant) -> Decision {
        self.failover.handle(&self.table, Event::Tick, now)
    }

    /// A probe that a [`Decision::Probe`] asked for ended.
    pub fn probed(&mut self, adapter: AdapterId, answered: bool, now: Instant) -> Decision {
        self.failover
            .handle(&self.table, Event::Probed { adapter, answered }, now)
    }

    /// Forgets the probe in flight, whose task was stopped, without a verdict on its adapter.
    pub fn cancel_probe(&mut self) {
        self.failover.cancel_probe();
    }

    /// When the next [`tick`](Self::tick) is due, if anything waits on the clock.
    pub fn next_wake(&self) -> Option<Instant> {
        self.failover.next_wake(&self.table)
    }

    /// The interface index of the adapter `id` names, while it is present.
    pub fn index_of(&self, id: &AdapterId) -> Option<u32> {
        self.table.get(id).map(|adapter| adapter.index)
    }

    /// The interface index every socket the agent makes must be kept on, or `None` to leave them
    /// to the OS's routing, which is what they did before adapter rules existed.
    ///
    /// Sockets follow the OS while nothing asks otherwise: no rule is set, the exit answers
    /// through every adapter, and the carrier is the adapter the OS itself routes by. Any rule, a
    /// carrier the OS would not pick (a tunnel holds its default route, a dead path is passed
    /// over) or two adapters the OS cannot be told apart by bind them to the carrier.
    pub fn binding(&self) -> Option<u32> {
        let carrier = self.table.get(self.failover.carrier()?)?;
        let follows_os = self.table.rules().is_empty()
            && self.failover.failing().is_empty()
            && self
                .table
                .os_default()
                .is_some_and(|default| default.id == carrier.id);
        (!follows_os).then_some(carrier.index)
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
    use crate::adapters::testing::{FakeSource, indexed, wired};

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

    fn two_indexed() -> FakeSource {
        FakeSource::new(vec![
            indexed(wired("eth0", 100), 2),
            indexed(wired("wlan0", 600), 3),
        ])
    }

    #[test]
    fn test_with_no_carrier_nothing_is_bound() {
        let mut adapters = Adapters::new(Box::new(FakeSource::new(Vec::new())));

        adapters.refresh(Instant::now());

        assert_eq!(adapters.binding(), None);
    }

    #[test]
    fn test_a_carrier_that_is_the_os_default_with_no_rule_is_left_unbound() {
        let mut adapters = Adapters::new(Box::new(two_indexed()));

        adapters.refresh(Instant::now());

        assert_eq!(adapters.binding(), None);
        assert_eq!(adapters.index_of(&id("wlan0")), Some(3));
        assert_eq!(adapters.index_of(&id("gone0")), None);
    }

    #[test]
    fn test_any_rule_binds_the_carrier_even_when_it_is_the_os_default() {
        let mut adapters = Adapters::new(Box::new(two_indexed()));
        let now = Instant::now();
        adapters.refresh(now);

        adapters.set_rules(never("wlan0"), now);

        assert_eq!(adapters.binding(), Some(2));
    }

    #[test]
    fn test_a_carrier_the_os_would_not_choose_is_bound() {
        let mut adapters = Adapters::new(Box::new(two_indexed()));
        let now = Instant::now();
        adapters.refresh(now);

        adapters.set_rules(never("eth0"), now);

        assert_eq!(carriers(&adapters), ["wlan0"]);
        assert_eq!(adapters.binding(), Some(3));
    }

    #[test]
    fn test_a_failing_carrier_binds_the_one_that_replaced_it() {
        let mut adapters = Adapters::new(Box::new(two_indexed()));
        let now = Instant::now();
        adapters.refresh(now);

        let decision = adapters.probed(id("eth0"), false, now);
        assert_eq!(decision, Decision::Stay, "no probe was asked for");
        adapters.tick(now + Duration::from_secs(5));
        let decision = adapters.probed(id("eth0"), false, now + Duration::from_secs(5));

        assert!(matches!(decision, Decision::Move { .. }), "{decision:?}");
        assert_eq!(adapters.binding(), Some(3));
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
