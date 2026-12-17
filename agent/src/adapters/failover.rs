//! Which adapter carries the tunnel and the direct traffic, and when that moves: a state machine
//! that takes events and returns what the agent must do. It touches no socket and reads no clock;
//! every call is given the time, so a test steps through minutes without waiting.
//!
//! - The adapter in use (the *carrier*) moves at once when its link goes, it is removed, a rule
//!   stops it from being used, or the exit does not answer through it. No probe comes first:
//!   anything beats a dead path, and the next probe tells whether the new one is any better. The
//!   one exception is an adapter that failed a probe itself and has not answered one since: a
//!   carrier that is up but dead moves to it only once it answers, so two dead paths (the hub
//!   down) do not trade places every pass-over.
//! - A failed dial to the exit brings the carrier's next probe forward.
//! - A path that is up but dead raises no event, so the carrier is probed every
//!   [`FailoverConfig::probe_every`]; a probe that fails passes the adapter over for
//!   [`FailoverConfig::failing_for`].
//! - The carrier is probed only while another adapter could take over. With nowhere to move, a
//!   probe would change nothing: the agent's own check of the exit after a failed dial is all
//!   the tunnel needs then.
//! - A better adapter, one that comes back or that a rule now puts first, takes over only when it
//!   has been ready for [`FailoverConfig::return_after`] and then answers a probe asked on a
//!   client of its own, so the carrier keeps running meanwhile. One that flaps starts its time
//!   again.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use shared::AdapterId;

use super::AdapterTable;

/// How often the carrier's exit is probed, to catch a path that is up but dead, while another
/// adapter could take over.
pub const EXIT_PROBE_EVERY: Duration = Duration::from_secs(5);
/// How long a probe may take before its adapter counts as dead: as long as a dial to the exit.
pub const EXIT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a better adapter must have been ready before the tunnel moves back to it.
pub const RETURN_AFTER: Duration = Duration::from_secs(10);
/// How long an adapter the exit did not answer through is passed over.
pub const FAILING_FOR: Duration = Duration::from_secs(10);
/// How much longer than the timeout a probe may stay without a report before the machine counts
/// it as failed, in case the report was lost.
const REPORT_GRACE: Duration = Duration::from_secs(2);
/// The least time between two probes of the carrier that failed dials bring forward, so that a
/// burst of failures asks once.
const DIAL_PROBE_GAP: Duration = Duration::from_secs(1);

/// The timings, which tests shorten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailoverConfig {
    pub probe_every: Duration,
    pub probe_timeout: Duration,
    pub return_after: Duration,
    pub failing_for: Duration,
}

impl Default for FailoverConfig {
    fn default() -> Self {
        Self {
            probe_every: EXIT_PROBE_EVERY,
            probe_timeout: EXIT_PROBE_TIMEOUT,
            return_after: RETURN_AFTER,
            failing_for: FAILING_FOR,
        }
    }
}

/// What the agent tells the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The table changed: a link event, an adapter that came or went, or a rule edit. The table
    /// passed with it is the new one.
    Changed,
    /// Time passed; the agent sends this about every second.
    Tick,
    /// A probe the machine asked for ended: the exit answered through `adapter`, or did not
    /// within [`FailoverConfig::probe_timeout`].
    Probed { adapter: AdapterId, answered: bool },
    /// A dial to the exit through the carrier failed: the carrier is probed now rather than at
    /// its next turn.
    DialFailed,
}

/// What the agent must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing.
    Stay,
    /// Bind the tunnel's outer socket, the router's direct sockets and the dial to the hub to
    /// `to`; they move together. The machine already counts `to` as the carrier.
    Move {
        from: Option<AdapterId>,
        to: AdapterId,
        why: MoveReason,
    },
    /// Ask whether the exit answers through `adapter` and report it with [`Event::Probed`]. For
    /// the carrier, on its own client; for a candidate, on a client of its own so that the
    /// carrier keeps running.
    Probe { adapter: AdapterId, role: ProbeRole },
    /// A better adapter is there but is not trusted yet; it is probed at `ready_at`, once it has
    /// been ready long enough.
    Pending {
        candidate: AdapterId,
        ready_at: Instant,
    },
    /// No adapter can carry the tunnel. What the tunnel does then is not this machine's to say.
    NoAdapter,
}

/// Why the carrier moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveReason {
    /// There was no carrier, and an adapter is usable.
    First,
    /// The carrier's link went, it was removed, or a rule stopped it being used.
    CarrierLost,
    /// The exit did not answer through the carrier.
    CarrierFailing,
    /// A better adapter was ready long enough and answered.
    Returned,
}

/// Whose exit a probe asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeRole {
    Carrier,
    Candidate,
}

#[derive(Debug)]
struct InFlight {
    adapter: AdapterId,
    role: ProbeRole,
    started: Instant,
}

/// The failover state machine.
#[derive(Debug)]
pub struct Failover {
    config: FailoverConfig,
    carrier: Option<AdapterId>,
    /// Since when each adapter has been ready to carry traffic, whatever the rules say.
    ready_since: HashMap<AdapterId, Instant>,
    /// The adapters the exit did not answer through, and until when they are passed over.
    failing: Vec<(AdapterId, Instant)>,
    /// The adapters that failed a probe and have neither answered one nor come back from a lost
    /// link since. A failing carrier moves to one of them only after it answers a probe, so two
    /// dead paths do not trade places each time a pass-over ends.
    suspect: HashSet<AdapterId>,
    probe: Option<InFlight>,
    next_carrier_probe: Option<Instant>,
    last_carrier_probe: Option<Instant>,
}

impl Failover {
    pub fn new(config: FailoverConfig) -> Self {
        Self {
            config,
            carrier: None,
            ready_since: HashMap::new(),
            failing: Vec::new(),
            suspect: HashSet::new(),
            probe: None,
            next_carrier_probe: None,
            last_carrier_probe: None,
        }
    }

    /// The adapter the tunnel and the direct traffic leave from.
    pub fn carrier(&self) -> Option<&AdapterId> {
        self.carrier.as_ref()
    }

    /// The adapters the exit did not answer through lately, as of the last event.
    pub fn failing(&self) -> Vec<AdapterId> {
        self.failing_ids()
    }

    /// When the machine next needs an [`Event::Tick`] with `table` as it is: the next probe of
    /// the carrier, the end of the wait for a probe's report, the end of a pass-over, or the
    /// moment a better adapter has been ready long enough. `None` when nothing waits on the
    /// clock. A time that has passed means a tick is due now.
    pub fn next_wake(&self, table: &AdapterTable) -> Option<Instant> {
        let mut wakes: Vec<Instant> = self.failing.iter().map(|(_, until)| *until).collect();
        match &self.probe {
            Some(flight) => {
                wakes.push(flight.started + self.config.probe_timeout + REPORT_GRACE);
            }
            None => {
                // A carrier that is passed over is not probed until the pass ends.
                let probed = self.carrier.as_ref().is_some_and(|carrier| {
                    !self.failing.iter().any(|(id, _)| id == carrier)
                        && has_alternative(table, carrier)
                });
                if probed {
                    wakes.extend(self.next_carrier_probe);
                }
                wakes.extend(self.candidate_ready_at(table));
            }
        }
        wakes.into_iter().min()
    }

    /// When the adapter that should replace the carrier has been ready long enough to be probed.
    fn candidate_ready_at(&self, table: &AdapterTable) -> Option<Instant> {
        let carrier = self.carrier.as_ref()?;
        let best = table.choose(&self.failing_ids())?;
        if best.id == *carrier {
            return None;
        }
        self.ready_since
            .get(&best.id)
            .map(|since| *since + self.config.return_after)
    }

    /// Carries what the machine knows of adapter `from` over to `to`, the same link under a new
    /// id.
    pub fn rename(&mut self, from: &AdapterId, to: &AdapterId) {
        if self.carrier.as_ref() == Some(from) {
            self.carrier = Some(to.clone());
        }
        if let Some(since) = self.ready_since.remove(from) {
            self.ready_since.insert(to.clone(), since);
        }
        for (id, _) in &mut self.failing {
            if id == from {
                *id = to.clone();
            }
        }
        if self.suspect.remove(from) {
            self.suspect.insert(to.clone());
        }
        // Its report would name the old id: the probe is forgotten with no verdict and asked again.
        self.probe.take_if(|flight| flight.adapter == *from);
    }

    /// Forgets the probe in flight without a verdict, as when its task was stopped: the
    /// adapter it was for is neither passed over nor trusted because of it.
    pub fn cancel_probe(&mut self) {
        self.probe = None;
    }

    /// Takes an event, with `table` as it is and `now`, and says what to do.
    pub fn handle(&mut self, table: &AdapterTable, event: Event, now: Instant) -> Decision {
        self.observe(table, now);
        match event {
            Event::Changed => self.evaluate(table, now),
            Event::Tick => {
                self.expire_probe(now);
                self.evaluate(table, now)
            }
            Event::Probed { adapter, answered } => self.probed(table, &adapter, answered, now),
            Event::DialFailed => {
                self.expire_probe(now);
                self.hurry_carrier_probe(now);
                self.evaluate(table, now)
            }
        }
    }

    /// Brings the carrier's next probe forward to now, or to [`DIAL_PROBE_GAP`] after the last
    /// one.
    fn hurry_carrier_probe(&mut self, now: Instant) {
        if self.carrier.is_none() {
            return;
        }
        let soonest = self
            .last_carrier_probe
            .map_or(now, |last| now.max(last + DIAL_PROBE_GAP));
        if self.next_carrier_probe.is_none_or(|due| due > soonest) {
            self.next_carrier_probe = Some(soonest);
        }
    }

    fn observe(&mut self, table: &AdapterTable, now: Instant) {
        self.ready_since.retain(|id, _| {
            table
                .get(id)
                .is_some_and(|adapter| adapter.readiness().is_ok())
        });
        let ready_since = &self.ready_since;
        self.suspect.retain(|id| ready_since.contains_key(id));
        for adapter in table.adapters() {
            if adapter.readiness().is_ok() {
                self.ready_since.entry(adapter.id.clone()).or_insert(now);
            }
        }
        self.failing.retain(|(_, until)| *until > now);
    }

    fn failing_ids(&self) -> Vec<AdapterId> {
        self.failing.iter().map(|(id, _)| id.clone()).collect()
    }

    fn mark_failing(&mut self, adapter: &AdapterId, now: Instant) {
        self.failing.retain(|(id, _)| id != adapter);
        self.failing
            .push((adapter.clone(), now + self.config.failing_for));
        self.suspect.insert(adapter.clone());
    }

    /// A probe nobody reported on counts as failed, once it is past the timeout and the grace.
    fn expire_probe(&mut self, now: Instant) {
        let limit = self.config.probe_timeout + REPORT_GRACE;
        if let Some(flight) = self
            .probe
            .take_if(|flight| now.duration_since(flight.started) >= limit)
        {
            self.mark_failing(&flight.adapter, now);
        }
    }

    fn evaluate(&mut self, table: &AdapterTable, now: Instant) -> Decision {
        let avoid = self.failing_ids();
        let best = table.choose(&avoid).map(|adapter| adapter.id.clone());
        let Some(carrier) = self.carrier.clone() else {
            return match best {
                Some(to) => self.move_to(to, None, MoveReason::First, now),
                None => Decision::NoAdapter,
            };
        };
        let present = table.is_eligible(&carrier);
        if !present || avoid.contains(&carrier) {
            return match best {
                // Both may be dead: the other answers a probe of its own before the tunnel moves.
                Some(to) if present && self.suspect.contains(&to) => {
                    if self.probe.is_some() {
                        Decision::Stay
                    } else {
                        self.start_probe(to, ProbeRole::Candidate, now)
                    }
                }
                Some(to) => {
                    let why = if present {
                        MoveReason::CarrierFailing
                    } else {
                        MoveReason::CarrierLost
                    };
                    self.move_to(to, Some(carrier), why, now)
                }
                None if present => Decision::Stay,
                None => {
                    self.carrier = None;
                    self.probe = None;
                    self.next_carrier_probe = None;
                    Decision::NoAdapter
                }
            };
        }
        match best {
            Some(candidate) if candidate != carrier => self.consider(&carrier, candidate, now),
            _ if has_alternative(table, &carrier) => self.probe_carrier(&carrier, now),
            _ => Decision::Stay,
        }
    }

    fn move_to(
        &mut self,
        to: AdapterId,
        from: Option<AdapterId>,
        why: MoveReason,
        now: Instant,
    ) -> Decision {
        self.carrier = Some(to.clone());
        self.probe = None;
        self.next_carrier_probe = Some(now + self.config.probe_every);
        Decision::Move { from, to, why }
    }

    /// A better adapter than the carrier exists: wait until it has been ready long enough, then
    /// probe it. Meanwhile the carrier keeps being probed on its schedule.
    fn consider(&mut self, carrier: &AdapterId, candidate: AdapterId, now: Instant) -> Decision {
        let ready_at = self.ready_at(&candidate, now);
        if now < ready_at {
            return match self.probe_carrier(carrier, now) {
                Decision::Stay => Decision::Pending {
                    candidate,
                    ready_at,
                },
                probe => probe,
            };
        }
        if self.probe.is_some() {
            return Decision::Stay;
        }
        self.start_probe(candidate, ProbeRole::Candidate, now)
    }

    fn ready_at(&self, adapter: &AdapterId, now: Instant) -> Instant {
        self.ready_since.get(adapter).copied().unwrap_or(now) + self.config.return_after
    }

    fn probe_carrier(&mut self, carrier: &AdapterId, now: Instant) -> Decision {
        let due = self.next_carrier_probe.is_some_and(|due| due <= now);
        if due && self.probe.is_none() {
            self.start_probe(carrier.clone(), ProbeRole::Carrier, now)
        } else {
            Decision::Stay
        }
    }

    fn start_probe(&mut self, adapter: AdapterId, role: ProbeRole, now: Instant) -> Decision {
        if role == ProbeRole::Carrier {
            self.last_carrier_probe = Some(now);
        }
        self.probe = Some(InFlight {
            adapter: adapter.clone(),
            role,
            started: now,
        });
        Decision::Probe { adapter, role }
    }

    fn probed(
        &mut self,
        table: &AdapterTable,
        adapter: &AdapterId,
        answered: bool,
        now: Instant,
    ) -> Decision {
        let Some(flight) = self.probe.take_if(|flight| flight.adapter == *adapter) else {
            return Decision::Stay;
        };
        if answered {
            self.suspect.remove(adapter);
        }
        match (flight.role, answered) {
            (ProbeRole::Carrier, true) => {
                self.next_carrier_probe = Some(flight.started + self.config.probe_every);
            }
            (_, false) => self.mark_failing(adapter, now),
            (ProbeRole::Candidate, true) => {
                let avoid = self.failing_ids();
                let still_best = table.choose(&avoid).is_some_and(|best| best.id == *adapter);
                if still_best && now >= self.ready_at(adapter, now) {
                    let from = self.carrier.clone();
                    let why = if from.as_ref().is_some_and(|carrier| avoid.contains(carrier)) {
                        MoveReason::CarrierFailing
                    } else {
                        MoveReason::Returned
                    };
                    return self.move_to(adapter.clone(), from, why, now);
                }
            }
        }
        self.evaluate(table, now)
    }
}

/// Whether an adapter other than `carrier` may be chosen, so a probe of the carrier could move
/// the tunnel.
fn has_alternative(table: &AdapterTable, carrier: &AdapterId) -> bool {
    table.choose(std::slice::from_ref(carrier)).is_some()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use shared::{AdapterKind, AdapterRule, AdapterRuleEntry, AdapterRules};

    use super::*;
    use crate::adapters::{
        Adapter,
        testing::{adapter, wired},
    };

    const SECOND: Duration = Duration::from_secs(1);

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn prefer(number: u16) -> AdapterRule {
        AdapterRule::Prefer {
            priority: NonZeroU16::new(number).unwrap(),
        }
    }

    /// A machine, a table and a clock a test moves by hand.
    struct Bench {
        failover: Failover,
        table: AdapterTable,
        start: Instant,
        elapsed: Duration,
    }

    impl Bench {
        fn new(adapters: Vec<Adapter>) -> Self {
            Self::with_config(adapters, FailoverConfig::default())
        }

        /// A bench whose carrier is never probed, for tests about candidates alone.
        fn quiet(adapters: Vec<Adapter>) -> Self {
            Self::with_config(
                adapters,
                FailoverConfig {
                    probe_every: Duration::from_secs(100_000),
                    ..FailoverConfig::default()
                },
            )
        }

        fn with_config(adapters: Vec<Adapter>, config: FailoverConfig) -> Self {
            let mut table = AdapterTable::new(AdapterRules::new());
            table.set_adapters(adapters);
            Self {
                failover: Failover::new(config),
                table,
                start: Instant::now(),
                elapsed: Duration::ZERO,
            }
        }

        fn now(&self) -> Instant {
            self.start + self.elapsed
        }

        fn send(&mut self, event: Event) -> Decision {
            let now = self.now();
            self.failover.handle(&self.table, event, now)
        }

        fn changed(&mut self) -> Decision {
            self.send(Event::Changed)
        }

        fn tick(&mut self) -> Decision {
            self.send(Event::Tick)
        }

        fn probed(&mut self, adapter: &str, answered: bool) -> Decision {
            self.send(Event::Probed {
                adapter: id(adapter),
                answered,
            })
        }

        /// Moves the clock on and ticks once a second until something other than Stay or Pending
        /// comes, or `by` has passed; returns what ended it.
        fn run(&mut self, by: u64) -> Decision {
            for _ in 0..by {
                self.elapsed += SECOND;
                match self.tick() {
                    Decision::Stay | Decision::Pending { .. } => {}
                    other => return other,
                }
            }
            Decision::Stay
        }

        fn set_rules(&mut self, entries: &[(&str, AdapterRule)]) {
            let mut rules = AdapterRules::new();
            for (name, rule) in entries {
                rules.set(AdapterRuleEntry::new(id(name), *rule, None));
            }
            self.table.set_rules(rules);
        }

        fn set_adapters(&mut self, adapters: Vec<Adapter>) {
            self.table.set_adapters(adapters);
        }

        fn carrier(&self) -> Option<&str> {
            self.failover.carrier().map(AdapterId::as_str)
        }
    }

    fn moved(to: &str, from: Option<&str>, why: MoveReason) -> Decision {
        Decision::Move {
            from: from.map(id),
            to: id(to),
            why,
        }
    }

    fn probe(adapter: &str, role: ProbeRole) -> Decision {
        Decision::Probe {
            adapter: id(adapter),
            role,
        }
    }

    fn two_adapters() -> Vec<Adapter> {
        vec![wired("eth0", 100), wired("wlan0", 600)]
    }

    #[test]
    fn test_the_first_event_picks_the_best_adapter_at_once() {
        let mut bench = Bench::new(two_adapters());

        assert_eq!(bench.changed(), moved("eth0", None, MoveReason::First));
        assert_eq!(bench.carrier(), Some("eth0"));
    }

    #[test]
    fn test_with_no_adapter_at_all_every_event_answers_no_adapter() {
        let mut bench = Bench::new(Vec::new());

        assert_eq!(bench.changed(), Decision::NoAdapter);
        assert_eq!(bench.tick(), Decision::NoAdapter);
        assert_eq!(bench.carrier(), None);
    }

    #[test]
    fn test_a_stable_carrier_with_nothing_better_only_gets_a_probe_every_five_seconds() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();

        assert_eq!(bench.run(4), Decision::Stay);
        bench.elapsed += SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Carrier));
        assert_eq!(bench.tick(), Decision::Stay, "one probe at a time");
        assert_eq!(bench.probed("eth0", true), Decision::Stay);
        assert_eq!(bench.run(4), Decision::Stay);
        bench.elapsed += SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Carrier));
    }

    #[test]
    fn test_the_carriers_link_going_down_moves_the_tunnel_at_once_without_a_probe() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);

        let decision = bench.changed();

        assert_eq!(
            decision,
            moved("wlan0", Some("eth0"), MoveReason::CarrierLost)
        );
        assert_eq!(bench.carrier(), Some("wlan0"));
    }

    #[test]
    fn test_removing_the_carrier_moves_the_tunnel_and_removing_the_last_adapter_says_no_adapter() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        bench.set_adapters(vec![wired("wlan0", 600)]);
        assert_eq!(
            bench.changed(),
            moved("wlan0", Some("eth0"), MoveReason::CarrierLost)
        );

        bench.set_adapters(Vec::new());

        assert_eq!(bench.changed(), Decision::NoAdapter);
        assert_eq!(bench.carrier(), None);
        bench.set_adapters(two_adapters());
        assert_eq!(bench.changed(), moved("eth0", None, MoveReason::First));
    }

    #[test]
    fn test_an_up_but_dead_path_is_found_by_the_probe_and_the_tunnel_moves_off_it() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));

        let decision = bench.probed("eth0", false);

        assert_eq!(
            decision,
            moved("wlan0", Some("eth0"), MoveReason::CarrierFailing)
        );
        assert_eq!(bench.failover.failing(), [id("eth0")]);
    }

    #[test]
    fn test_a_probe_that_never_reports_counts_as_failed_after_the_timeout_and_a_grace() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));

        assert_eq!(bench.run(6), Decision::Stay);
        bench.elapsed += SECOND;
        let decision = bench.tick();

        assert_eq!(
            decision,
            moved("wlan0", Some("eth0"), MoveReason::CarrierFailing)
        );
    }

    #[test]
    fn test_a_single_adapter_is_never_probed_since_a_probe_could_move_nothing() {
        let mut bench = Bench::new(vec![wired("eth0", 100)]);
        bench.changed();

        assert_eq!(bench.run(60), Decision::Stay);
        assert_eq!(bench.send(Event::DialFailed), Decision::Stay);
        assert_eq!(bench.run(60), Decision::Stay);
        assert_eq!(bench.wake_in(), None);
        assert_eq!(bench.carrier(), Some("eth0"));
    }

    #[test]
    fn test_a_failing_carrier_whose_alternative_left_stays_and_is_probed_no_more() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));
        bench.set_adapters(vec![wired("eth0", 100)]);
        assert_eq!(bench.changed(), Decision::Stay);

        assert_eq!(bench.probed("eth0", false), Decision::Stay);

        assert_eq!(bench.carrier(), Some("eth0"));
        assert_eq!(bench.run(60), Decision::Stay);
    }

    #[test]
    fn test_a_second_adapter_starts_the_carriers_probes_again() {
        let mut bench = Bench::new(vec![wired("eth0", 100)]);
        bench.changed();
        bench.elapsed += 60 * SECOND;
        assert_eq!(bench.tick(), Decision::Stay);

        bench.set_adapters(two_adapters());

        assert_eq!(bench.changed(), probe("eth0", ProbeRole::Carrier));
    }

    #[test]
    fn test_two_dead_paths_do_not_trade_places_faster_than_the_failing_time() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));
        bench.probed("eth0", false);
        assert_eq!(bench.carrier(), Some("wlan0"));
        assert_eq!(bench.run(5), probe("wlan0", ProbeRole::Carrier));

        let decision = bench.probed("wlan0", false);

        assert_eq!(decision, Decision::Stay, "eth0 is still passed over");
        assert_eq!(bench.carrier(), Some("wlan0"));
    }

    /// The hub down: eth0 fails, the tunnel moves to wlan0, wlan0 fails too.
    fn both_dead() -> Bench {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));
        bench.probed("eth0", false);
        assert_eq!(bench.run(5), probe("wlan0", ProbeRole::Carrier));
        assert_eq!(bench.probed("wlan0", false), Decision::Stay);
        bench
    }

    #[test]
    fn test_two_dead_paths_do_not_trade_places_when_a_pass_over_ends() {
        let mut bench = both_dead();

        assert_eq!(
            bench.run(10),
            probe("eth0", ProbeRole::Candidate),
            "eth0 failed and has not answered since: probed, not moved to"
        );
        assert_eq!(bench.probed("eth0", false), Decision::Stay);
        assert_eq!(bench.carrier(), Some("wlan0"));
        assert_eq!(bench.run(10), probe("wlan0", ProbeRole::Carrier));
        assert_eq!(bench.probed("wlan0", true), Decision::Stay);
        assert_eq!(bench.carrier(), Some("wlan0"));
    }

    #[test]
    fn test_a_failing_carrier_moves_to_an_adapter_that_failed_before_once_it_answers() {
        let mut bench = both_dead();
        assert_eq!(bench.run(10), probe("eth0", ProbeRole::Candidate));

        let decision = bench.probed("eth0", true);

        assert_eq!(
            decision,
            moved("eth0", Some("wlan0"), MoveReason::CarrierFailing)
        );
    }

    #[test]
    fn test_an_adapter_whose_link_came_back_since_it_failed_is_moved_to_at_once() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));
        bench.probed("eth0", false);
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        bench.changed();
        bench.elapsed += SECOND;
        bench.set_adapters(two_adapters());
        bench.changed();
        assert_eq!(bench.run(4), probe("wlan0", ProbeRole::Carrier));
        assert_eq!(bench.probed("wlan0", false), Decision::Stay);

        assert_eq!(
            bench.run(10),
            moved("eth0", Some("wlan0"), MoveReason::CarrierFailing)
        );
    }

    #[test]
    fn test_a_failed_dial_probes_the_carrier_at_once_but_not_twice_a_second() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        bench.elapsed += SECOND;

        assert_eq!(
            bench.send(Event::DialFailed),
            probe("eth0", ProbeRole::Carrier)
        );
        assert_eq!(bench.send(Event::DialFailed), Decision::Stay, "one is out");
        assert_eq!(bench.probed("eth0", true), Decision::Stay);
        assert_eq!(bench.send(Event::DialFailed), Decision::Stay);
        bench.elapsed += SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Carrier));
    }

    #[test]
    fn test_a_failed_dial_with_no_carrier_changes_nothing() {
        let mut bench = Bench::new(Vec::new());
        bench.changed();

        assert_eq!(bench.send(Event::DialFailed), Decision::NoAdapter);
        assert_eq!(bench.wake_in(), None);
    }

    #[test]
    fn test_a_better_adapter_that_returns_waits_ten_seconds_then_a_probe_then_takes_over() {
        let mut bench = Bench::quiet(vec![wired("eth0", 100), wired("wlan0", 600)]);
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        assert_eq!(bench.changed(), moved("wlan0", None, MoveReason::First));
        bench.set_adapters(two_adapters());

        let decision = bench.changed();
        let ready_at = bench.now() + 10 * SECOND;

        assert_eq!(
            decision,
            Decision::Pending {
                candidate: id("eth0"),
                ready_at
            }
        );
        bench.elapsed += 9 * SECOND;
        assert!(
            matches!(bench.tick(), Decision::Pending { .. }),
            "no probe and no move before the ten seconds"
        );
        assert_eq!(bench.carrier(), Some("wlan0"));
        bench.elapsed += SECOND;
        let asked = bench.tick();
        assert_eq!(asked, probe("eth0", ProbeRole::Candidate));
        assert_eq!(
            bench.carrier(),
            Some("wlan0"),
            "still on the old one while it is asked"
        );
        let moved_back = bench.probed("eth0", true);
        assert_eq!(
            moved_back,
            moved("eth0", Some("wlan0"), MoveReason::Returned)
        );
        assert_eq!(bench.carrier(), Some("eth0"));
    }

    #[test]
    fn test_a_returned_adapter_that_does_not_answer_its_probe_is_not_moved_to_and_waits_out_the_failing_time()
     {
        let mut bench = Bench::quiet(two_adapters());
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        bench.changed();
        bench.set_adapters(two_adapters());
        bench.changed();
        bench.elapsed += 10 * SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Candidate));

        let decision = bench.probed("eth0", false);

        assert_ne!(decision, moved("eth0", Some("wlan0"), MoveReason::Returned));
        assert_eq!(bench.carrier(), Some("wlan0"));
        bench.elapsed += 9 * SECOND;
        assert!(!matches!(
            bench.tick(),
            Decision::Probe {
                role: ProbeRole::Candidate,
                ..
            }
        ));
        bench.elapsed += 2 * SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Candidate));
    }

    #[test]
    fn test_a_flapping_better_adapter_starts_its_ten_seconds_again_each_time() {
        let mut bench = Bench::quiet(two_adapters());
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down.clone(), wired("wlan0", 600)]);
        bench.changed();
        bench.set_adapters(two_adapters());
        bench.changed();
        bench.elapsed += 6 * SECOND;
        bench.tick();
        bench.set_adapters(vec![down.clone(), wired("wlan0", 600)]);
        bench.changed();
        bench.elapsed += 2 * SECOND;
        bench.set_adapters(two_adapters());
        bench.changed();
        let came_back = bench.now();

        bench.elapsed += 9 * SECOND;
        let before = bench.tick();
        assert!(
            !matches!(
                before,
                Decision::Probe {
                    role: ProbeRole::Candidate,
                    ..
                }
            ),
            "{before:?}: nine seconds after the last flap is too early"
        );
        bench.elapsed += SECOND;
        let after = bench.tick();

        assert_eq!(after, probe("eth0", ProbeRole::Candidate));
        assert!(bench.now() >= came_back + 10 * SECOND);
        assert_eq!(bench.carrier(), Some("wlan0"));
    }

    #[test]
    fn test_an_adapter_that_flaps_while_its_probe_is_out_is_not_moved_to() {
        let mut bench = Bench::quiet(two_adapters());
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down.clone(), wired("wlan0", 600)]);
        bench.changed();
        bench.set_adapters(two_adapters());
        bench.changed();
        bench.elapsed += 10 * SECOND;
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Candidate));
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        bench.elapsed += SECOND;
        bench.changed();
        bench.set_adapters(two_adapters());
        bench.changed();

        let decision = bench.probed("eth0", true);

        assert_eq!(bench.carrier(), Some("wlan0"));
        assert_ne!(decision, moved("eth0", Some("wlan0"), MoveReason::Returned));
    }

    #[test]
    fn test_a_never_rule_on_the_carrier_moves_the_tunnel_at_once() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();

        bench.set_rules(&[("eth0", AdapterRule::Never)]);
        let decision = bench.changed();

        assert_eq!(
            decision,
            moved("wlan0", Some("eth0"), MoveReason::CarrierLost)
        );
    }

    #[test]
    fn test_a_priority_rule_edited_live_moves_the_tunnel_after_its_probe_not_before() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        bench.elapsed += 20 * SECOND;
        bench.tick();
        bench.probed("eth0", true);

        bench.set_rules(&[("wlan0", prefer(1))]);
        let asked = bench.changed();

        assert_eq!(asked, probe("wlan0", ProbeRole::Candidate));
        assert_eq!(bench.carrier(), Some("eth0"));
        assert_eq!(
            bench.probed("wlan0", true),
            moved("wlan0", Some("eth0"), MoveReason::Returned)
        );
    }

    #[test]
    fn test_a_rule_edit_for_an_adapter_that_is_up_a_moment_waits_for_its_ten_seconds() {
        let mut bench = Bench::new(vec![wired("eth0", 100)]);
        bench.changed();
        bench.elapsed += 20 * SECOND;
        bench.set_adapters(two_adapters());
        bench.changed();
        bench.set_rules(&[("wlan0", prefer(1))]);

        let decision = bench.changed();

        assert!(matches!(decision, Decision::Pending { .. }), "{decision:?}");
    }

    #[test]
    fn test_taking_a_rule_away_puts_the_order_back_to_the_metric() {
        let mut bench = Bench::new(two_adapters());
        bench.set_rules(&[("wlan0", prefer(1))]);
        assert_eq!(bench.changed(), moved("wlan0", None, MoveReason::First));
        bench.elapsed += 20 * SECOND;
        bench.tick();
        bench.probed("wlan0", true);

        bench.set_rules(&[]);
        let asked = bench.changed();

        assert_eq!(asked, probe("eth0", ProbeRole::Candidate));
    }

    #[test]
    fn test_a_rule_that_names_a_protected_adapter_lets_the_tunnel_move_to_it_and_never_moves_it_back()
     {
        let mut tailscale = adapter("tailscale0", AdapterKind::Tunnel);
        tailscale.ipv4 = vec![std::net::Ipv4Addr::new(100, 100, 7, 1)];
        let mut bench = Bench::new(vec![wired("eth0", 100), tailscale]);
        assert_eq!(bench.changed(), moved("eth0", None, MoveReason::First));
        bench.elapsed += 20 * SECOND;

        bench.set_rules(&[("tailscale0", prefer(1))]);
        let asked = bench.changed();
        assert_eq!(asked, probe("tailscale0", ProbeRole::Candidate));
        assert_eq!(
            bench.probed("tailscale0", true),
            moved("tailscale0", Some("eth0"), MoveReason::Returned)
        );

        bench.set_rules(&[("tailscale0", AdapterRule::Never)]);
        assert_eq!(
            bench.changed(),
            moved("eth0", Some("tailscale0"), MoveReason::CarrierLost)
        );
    }

    #[test]
    fn test_an_adapter_that_is_not_ready_is_not_counted_as_up_by_the_ten_seconds() {
        let mut bench = Bench::new(two_adapters());
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        bench.changed();
        bench.elapsed += 60 * SECOND;
        bench.tick();
        bench.set_adapters(two_adapters());

        let decision = bench.changed();
        assert_eq!(
            decision,
            probe("wlan0", ProbeRole::Carrier),
            "the carrier's probe waited while there was no alternative"
        );
        let decision = bench.probed("wlan0", true);

        assert!(matches!(decision, Decision::Pending { .. }), "{decision:?}");
    }

    #[test]
    fn test_a_candidate_is_probed_only_when_no_other_probe_is_out() {
        let mut bench = Bench::new(two_adapters());
        let mut down = wired("eth0", 100);
        down.up = false;
        bench.set_adapters(vec![down, wired("wlan0", 600)]);
        bench.changed();
        bench.elapsed += SECOND;
        bench.set_adapters(two_adapters());
        bench.changed();
        assert_eq!(bench.run(4), probe("wlan0", ProbeRole::Carrier));
        assert!(matches!(
            bench.probed("wlan0", true),
            Decision::Pending { .. }
        ));
        assert_eq!(bench.run(5), probe("wlan0", ProbeRole::Carrier));

        bench.elapsed += SECOND;
        let waiting = bench.tick();

        assert_eq!(waiting, Decision::Stay, "the carrier's probe is still out");
        assert_eq!(
            bench.probed("wlan0", true),
            probe("eth0", ProbeRole::Candidate)
        );
    }

    #[test]
    fn test_a_report_for_a_probe_nobody_asked_for_changes_nothing() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();

        assert_eq!(bench.probed("wlan0", false), Decision::Stay);
        assert!(bench.failover.failing().is_empty());
        assert_eq!(bench.carrier(), Some("eth0"));
    }

    #[test]
    fn test_the_failing_time_ends_and_the_adapter_is_a_candidate_again() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));
        bench.probed("eth0", false);
        assert_eq!(bench.carrier(), Some("wlan0"));

        bench.elapsed += 10 * SECOND;
        let decision = bench.tick();

        assert!(bench.failover.failing().is_empty());
        assert_eq!(decision, probe("eth0", ProbeRole::Candidate));
    }

    impl Bench {
        fn wake_in(&self) -> Option<Duration> {
            self.failover
                .next_wake(&self.table)
                .map(|at| at.saturating_duration_since(self.now()))
        }
    }

    #[test]
    fn test_with_no_carrier_and_nothing_failing_nothing_waits_on_the_clock() {
        let mut bench = Bench::new(Vec::new());
        bench.changed();

        assert_eq!(bench.wake_in(), None);
    }

    #[test]
    fn test_a_new_carrier_wakes_the_machine_when_its_probe_is_due() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();

        assert_eq!(bench.wake_in(), Some(5 * SECOND));
        bench.elapsed += 2 * SECOND;
        assert_eq!(bench.wake_in(), Some(3 * SECOND));
    }

    #[test]
    fn test_a_probe_in_flight_wakes_the_machine_when_its_report_is_overdue() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));

        assert_eq!(bench.wake_in(), Some(7 * SECOND));
        bench.probed("eth0", true);
        assert_eq!(bench.wake_in(), Some(5 * SECOND));
    }

    #[test]
    fn test_a_better_adapter_wakes_the_machine_when_it_has_been_ready_long_enough() {
        let mut bench = Bench::quiet(vec![wired("eth0", 100)]);
        bench.changed();
        bench.elapsed += 20 * SECOND;
        bench.set_adapters(two_adapters());
        bench.set_rules(&[("wlan0", prefer(1))]);
        assert!(matches!(bench.changed(), Decision::Pending { .. }));

        assert_eq!(bench.wake_in(), Some(10 * SECOND));
        bench.elapsed += 10 * SECOND;
        assert_eq!(bench.tick(), probe("wlan0", ProbeRole::Candidate));
        assert_eq!(
            bench.wake_in(),
            Some(7 * SECOND),
            "the wait for the report, not the passed ready time"
        );
    }

    #[test]
    fn test_a_passed_over_adapter_wakes_the_machine_when_the_pass_ends() {
        let mut bench = Bench::quiet(two_adapters());
        bench.changed();
        assert_eq!(
            bench.send(Event::DialFailed),
            probe("eth0", ProbeRole::Carrier)
        );
        assert_eq!(
            bench.probed("eth0", false),
            moved("wlan0", Some("eth0"), MoveReason::CarrierFailing)
        );

        assert_eq!(bench.wake_in(), Some(10 * SECOND));
    }

    #[test]
    fn test_a_cancelled_probe_leaves_no_verdict_and_the_next_tick_asks_again() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        assert_eq!(bench.run(5), probe("eth0", ProbeRole::Carrier));

        bench.failover.cancel_probe();
        bench.elapsed += 20 * SECOND;

        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Carrier));
        assert!(bench.failover.failing().is_empty());
    }

    #[test]
    fn test_a_wake_that_has_passed_is_acted_on_by_the_tick_it_asks_for_and_does_not_repeat() {
        let mut bench = Bench::new(two_adapters());
        bench.changed();
        bench.elapsed += 30 * SECOND;

        assert_eq!(bench.wake_in(), Some(Duration::ZERO));
        assert_eq!(bench.tick(), probe("eth0", ProbeRole::Carrier));
        assert!(bench.wake_in().is_some_and(|wake| wake >= SECOND));
    }
}
