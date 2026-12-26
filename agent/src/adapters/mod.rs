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
//! the status says so, and the rules are only stored. Linux (`LinuxAdapters`), Windows
//! (`WindowsAdapters`) and macOS (`MacAdapters`) have theirs; each OS's constant below says how
//! far its agent enforces the rules.
//!
//! An application may prefer adapters of its own (v0.3 M4.1): [`Preferences`] says which of them
//! can be used now, and the router dials that application's connections by them.

mod adapter;
mod exceptions;
mod failover;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod source;
mod table;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(windows)]
mod windows;

use std::time::Instant;

pub use adapter::{Adapter, Owner};
pub use exceptions::Preferences;
pub use failover::{
    Decision, EXIT_PROBE_EVERY, EXIT_PROBE_TIMEOUT, Event, FAILING_FOR, Failover, FailoverConfig,
    MoveReason, ProbeRole, RETURN_AFTER,
};
#[cfg(target_os = "linux")]
pub use linux::LinuxAdapters;
#[cfg(target_os = "macos")]
pub use macos::MacAdapters;
use router::{AppFailure, AppPaths};
use shared::{
    AdapterEnforcement, AdapterExceptionStatus, AdapterExceptions, AdapterId, AdapterRules,
    AdapterStatus, AppId, Overlay, direct::LanAddress,
};
pub use source::{AdapterSource, NoAdapters, system_source};
pub use table::AdapterTable;
use tracing::warn;
#[cfg(windows)]
pub use windows::WindowsAdapters;

/// How far the Linux agent enforces adapter rules: exactly, for the sockets it makes. The
/// tunnel's outer socket and the dial to the hub (one `transport::Client`) and every socket the
/// router dials direct are kept on the chosen adapter with `SO_BINDTOIFINDEX`, and move together
/// when it changes, and the *never* applications' IPv4 table takes the chosen adapter's default
/// route. Connections already open keep the adapter they were made on.
pub const LINUX_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::Exact;

/// How far the Windows agent enforces adapter rules: exactly, for the sockets it makes, as on
/// Linux, with `IP_UNICAST_IF`. The *never* applications' flows reach the router and leave on its
/// direct sockets, so they follow the chosen adapter too.
pub const WINDOWS_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::Exact;

/// How far the macOS agent enforces adapter rules: best-effort. Its sockets are kept on the
/// chosen interface with `IP_BOUND_IF` and move together as on the other OSes, but another VPN
/// that sets `includeAllNetworks` can override `IP_BOUND_IF`, and the M3.3 check on a real Mac
/// was read-only (no failover was run there).
pub const MACOS_ADAPTER_ENFORCEMENT: AdapterEnforcement = AdapterEnforcement::BestEffort;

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
    preferences: Preferences,
}

impl Adapters {
    pub fn new(source: Box<dyn AdapterSource>) -> Self {
        Self {
            source,
            table: AdapterTable::default(),
            failover: Failover::new(FailoverConfig::default()),
            preferences: Preferences::default(),
        }
    }

    /// Replaces the adapters that applications prefer; [`app_paths`](Self::app_paths) has them.
    pub fn set_exceptions(&mut self, exceptions: AdapterExceptions) {
        self.preferences.set(exceptions);
    }

    /// The adapters each application of `enforced` with an exception tries before the
    /// device-wide path.
    pub fn app_paths(&self, enforced: impl Fn(&AppId) -> bool, now: Instant) -> AppPaths {
        self.preferences
            .paths(&self.table, self.failover.carrier(), enforced, now)
    }

    /// When [`app_paths`](Self::app_paths) next changes by itself, as an adapter that came back
    /// has been ready long enough.
    pub fn next_path_wake(&self, now: Instant) -> Option<Instant> {
        self.preferences.next_wake(now)
    }

    /// The exceptions as the status shows them; see [`Preferences::status`].
    pub fn exception_status(
        &self,
        failures: &[AppFailure],
        cannot_enforce: impl Fn(&AppId) -> bool,
        now: Instant,
    ) -> Vec<AdapterExceptionStatus> {
        self.preferences
            .status(&self.table, failures, cannot_enforce, now)
    }

    /// Sets the overlay of the profile in use, whose addresses mark GrouPN's own interface. It
    /// changes only with the profile, before the tunnel comes up on it.
    pub fn set_overlay(&mut self, overlay: Overlay) {
        self.table.set_overlay(overlay);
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
            Ok(adapters) => {
                let carrier = self
                    .failover
                    .carrier()
                    .and_then(|id| self.table.get(id))
                    .map(|adapter| (adapter.id.clone(), adapter.index, adapter.name.clone()));
                self.table.set_adapters(adapters);
                self.preferences.observe(&self.table, now);
                if let Some((id, index, name)) = carrier {
                    self.follow_new_id(&id, index, &name);
                }
            }
            Err(error) => warn!(%error, "the adapters could not be read; keeping the last ones"),
        }
        self.failover.handle(&self.table, Event::Changed, now)
    }

    /// The carrier's link took another id, as when a VLAN shares its MAC and both fall back to
    /// their names: it is the same link, so the tunnel stays on it under its new id.
    fn follow_new_id(&mut self, id: &AdapterId, index: u32, name: &str) {
        if self.table.get(id).is_some() {
            return;
        }
        let renamed = self
            .table
            .adapters()
            .iter()
            .find(|adapter| adapter.index == index && adapter.name == name)
            .map(|adapter| adapter.id.clone());
        if let Some(renamed) = renamed {
            self.failover.rename(id, &renamed);
        }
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

    /// A dial to the exit through the carrier failed; its probe is brought forward.
    pub fn dial_failed(&mut self, now: Instant) -> Decision {
        self.failover.handle(&self.table, Event::DialFailed, now)
    }

    /// Forgets the probe in flight, whose task was stopped, without a verdict on its adapter.
    pub fn cancel_probe(&mut self) {
        self.failover.cancel_probe();
    }

    /// When the next [`tick`](Self::tick) is due, if anything waits on the clock.
    pub fn next_wake(&self) -> Option<Instant> {
        self.failover.next_wake(&self.table)
    }

    /// The interface index of the adapter that carries, while there is one.
    pub fn carrier_index(&self) -> Option<u32> {
        self.index_of(self.failover.carrier()?)
    }

    /// The interface index of the adapter `id` names, while it is present.
    pub fn index_of(&self, id: &AdapterId) -> Option<u32> {
        self.table.get(id).map(|adapter| adapter.index)
    }

    /// The interface index every socket the agent makes must be kept on, or `None` to leave them
    /// to the OS's routing, which is what they did before adapter rules existed.
    ///
    /// Sockets follow the OS while nothing asks otherwise: no rule is set, the exit answers
    /// through every adapter but perhaps the carrier, and the carrier is the adapter the OS itself
    /// routes by. Any rule, a carrier the OS would not pick (a tunnel holds its default route, a
    /// dead path is passed over) or two adapters the OS cannot be told apart by bind them to the
    /// carrier. A carrier that is failing but still carries had nowhere to go, so binding to it
    /// would change nothing.
    pub fn binding(&self) -> Option<u32> {
        let carrier = self.table.get(self.failover.carrier()?)?;
        let follows_os = self.table.rules().is_empty()
            && self
                .failover
                .failing()
                .iter()
                .all(|failing| *failing == carrier.id)
            && self
                .table
                .os_default()
                .is_some_and(|default| default.id == carrier.id);
        (!follows_os).then_some(carrier.index)
    }

    /// This device's addresses on its LANs, which a direct path announces.
    pub fn lans(&self) -> Vec<LanAddress> {
        self.table.lans()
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
    fn test_a_failing_carrier_with_nowhere_to_go_is_left_unbound() {
        let source = two_indexed();
        let mut adapters = Adapters::new(Box::new(source.clone()));
        let now = Instant::now();
        adapters.refresh(now);
        let later = now + Duration::from_secs(5);
        let decision = adapters.tick(later);
        assert!(matches!(decision, Decision::Probe { .. }), "{decision:?}");

        source.set(vec![indexed(wired("eth0", 100), 2)]);
        adapters.refresh(later);
        let decision = adapters.probed(id("eth0"), false, later);

        assert_eq!(decision, Decision::Stay);
        assert_eq!(carriers(&adapters), ["eth0"]);
        assert_eq!(adapters.binding(), None);
    }

    #[test]
    fn test_a_single_adapter_is_never_probed() {
        let mut adapters = Adapters::new(Box::new(FakeSource::new(vec![indexed(
            wired("eth0", 100),
            2,
        )])));
        let now = Instant::now();
        adapters.refresh(now);

        let decision = adapters.dial_failed(now + Duration::from_secs(1));

        assert_eq!(decision, Decision::Stay);
        assert_eq!(adapters.next_wake(), None);
        assert_eq!(adapters.binding(), None);
    }

    #[test]
    fn test_a_carrier_whose_id_changes_on_the_same_link_stays_the_carrier() {
        let mut by_mac = indexed(wired("00:1c:42:b5:6c:4d", 100), 2);
        by_mac.name = "enp0s5".to_owned();
        let source = FakeSource::new(vec![by_mac]);
        let mut adapters = Adapters::new(Box::new(source.clone()));
        let now = Instant::now();
        adapters.refresh(now);
        source.set(vec![indexed(wired("enp0s5", 100), 2)]);

        let decision = adapters.refresh(now + Duration::from_secs(1));

        assert_eq!(decision, Decision::Stay);
        assert_eq!(adapters.carrier_index(), Some(2));
    }

    #[test]
    fn test_a_carrier_replaced_by_another_link_is_still_lost() {
        let source = FakeSource::new(vec![indexed(wired("eth0", 100), 2)]);
        let mut adapters = Adapters::new(Box::new(source.clone()));
        let now = Instant::now();
        adapters.refresh(now);
        source.set(vec![indexed(wired("eth1", 100), 3)]);

        let decision = adapters.refresh(now + Duration::from_secs(1));

        assert!(
            matches!(
                decision,
                Decision::Move {
                    why: MoveReason::CarrierLost,
                    ..
                }
            ),
            "{decision:?}"
        );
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
