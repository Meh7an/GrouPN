//! When one LAN peer's traffic goes direct and when it goes back to the hub (v0.3 M3.2): the
//! decisions, with no clock and no socket of their own.
//!
//! Both sides send each other a probe through the direct link every [`PROBE_EVERY`], so the bytes
//! received from a peer that is there grow even when no traffic flows. WireGuard's own keepalive
//! cannot stand in for it: a received packet re-arms its timer, so of two idle sides only one ever
//! sends (v0.3 M0.2).

use std::time::Duration;

use shared::direct::LanAddress;
use tokio::time::Instant;

/// How often a peer that is tried or direct is sent a probe.
pub(super) const PROBE_EVERY: Duration = Duration::from_secs(2);
/// A direct peer nothing was received from for this long goes back to the hub: three probes.
const DEAD: Duration = Duration::from_secs(6);
/// How many times in a row the received bytes must grow before a peer goes direct.
const GROWTHS: u32 = 2;
/// How long each of a peer's addresses is tried.
const TRY_FOR: Duration = Duration::from_secs(10);
/// How long a peer that was direct is still probed after it went back to the hub.
const RECOVER_FOR: Duration = Duration::from_secs(120);
/// The pauses between the rounds of a peer that does not answer; the last one repeats.
const PAUSES: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// One reading of a peer's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sample {
    pub received: u64,
    /// Whether the peer has completed a handshake on this link.
    pub shook_hands: bool,
}

/// What to do for a peer now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// Send its traffic through the direct link.
    Direct,
    /// Send its traffic to the hub again.
    Hub,
    /// Point the direct link at [`Tracker::address`].
    Readdress,
    /// Leave the peer alone, WireGuard's own tries to reach it included, but let it call.
    Rest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// On the hub path and probed, at one address until then.
    Trying {
        until: Instant,
    },
    Direct,
    /// Back on the hub path after being direct, and probed until then.
    Recovering {
        until: Instant,
    },
    /// On the hub path and left alone until then, or until something is received.
    Resting {
        until: Instant,
    },
}

/// One peer's state. It starts on the hub path, tried at its first address.
#[derive(Debug)]
pub(super) struct Tracker {
    addresses: Vec<LanAddress>,
    at: usize,
    phase: Phase,
    received: u64,
    grew_at: Instant,
    growths: u32,
    /// Rounds that ended with no answer since the peer was last direct.
    failed_rounds: usize,
}

impl Tracker {
    /// Follows a peer announced at `addresses`, of which there is at least one.
    pub fn new(addresses: Vec<LanAddress>, now: Instant) -> Self {
        Self {
            addresses,
            at: 0,
            phase: Phase::Trying {
                until: now + TRY_FOR,
            },
            received: 0,
            grew_at: now,
            growths: 0,
            failed_rounds: 0,
        }
    }

    /// The address the direct link should be pointed at.
    pub fn address(&self) -> Option<LanAddress> {
        self.addresses.get(self.at).copied()
    }

    /// Whether the peer's traffic goes through the direct link.
    pub fn is_direct(&self) -> bool {
        self.phase == Phase::Direct
    }

    /// Whether the peer is sent probes now.
    pub fn wants_probes(&self) -> bool {
        !matches!(self.phase, Phase::Resting { .. })
    }

    /// Takes a reading, `None` when the link could not be read, and returns what to do. A link
    /// that cannot be read counts as silent, so its peers go back to the hub.
    pub fn observe(&mut self, sample: Option<Sample>, now: Instant) -> Option<Step> {
        // A peer made anew counts from zero again.
        let grew =
            sample.is_some_and(|sample| sample.received > 0 && sample.received != self.received);
        if let Some(sample) = sample {
            self.received = sample.received;
        }
        if grew {
            self.grew_at = now;
            self.growths = self.growths.saturating_add(1);
        }
        let silent = now.duration_since(self.grew_at) >= DEAD;
        if silent {
            self.growths = 0;
        }
        if self.is_direct() {
            if !silent {
                return None;
            }
            self.phase = Phase::Recovering {
                until: now + RECOVER_FOR,
            };
            return Some(Step::Hub);
        }
        if self.growths >= GROWTHS && sample.is_some_and(|sample| sample.shook_hands) {
            self.phase = Phase::Direct;
            self.failed_rounds = 0;
            return Some(Step::Direct);
        }
        self.advance(grew, now)
    }

    /// Moves a peer on the hub path on when its time is up.
    fn advance(&mut self, grew: bool, now: Instant) -> Option<Step> {
        match self.phase {
            // The peer is trying this device: its handshake has set the link's endpoint already.
            Phase::Resting { .. } if grew => {
                self.phase = Phase::Trying {
                    until: now + TRY_FOR,
                };
                None
            }
            Phase::Resting { until } if now >= until => Some(self.try_address(0, now)),
            Phase::Trying { until } if now >= until => {
                if self.at + 1 < self.addresses.len() {
                    return Some(self.try_address(self.at + 1, now));
                }
                self.rest(now);
                Some(Step::Rest)
            }
            Phase::Recovering { until } if now >= until => {
                self.rest(now);
                Some(Step::Rest)
            }
            _ => None,
        }
    }

    fn try_address(&mut self, at: usize, now: Instant) -> Step {
        self.at = at;
        self.phase = Phase::Trying {
            until: now + TRY_FOR,
        };
        Step::Readdress
    }

    fn rest(&mut self, now: Instant) {
        let pause = PAUSES[self.failed_rounds.min(PAUSES.len() - 1)];
        self.failed_rounds += 1;
        self.phase = Phase::Resting { until: now + pause };
    }

    /// Starts over from the hub path, as a changed network or a wake asks. Returns the steps to
    /// take, in order.
    pub fn restart(&mut self, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.is_direct() {
            steps.push(Step::Hub);
        }
        self.growths = 0;
        self.failed_rounds = 0;
        steps.push(self.try_address(0, now));
        steps
    }

    /// Takes the addresses the peer is announced at now. One in use that is still among them is
    /// kept; otherwise, and for a peer that was left alone, the tries start over.
    pub fn readdress(&mut self, addresses: Vec<LanAddress>, now: Instant) -> Vec<Step> {
        if addresses == self.addresses {
            return Vec::new();
        }
        let kept = self
            .address()
            .and_then(|current| addresses.iter().position(|address| *address == current));
        self.addresses = addresses;
        match kept {
            Some(at) if self.wants_probes() => {
                self.at = at;
                Vec::new()
            }
            _ => self.restart(now),
        }
    }

    /// Leaves the peer on the hub path for the longest pause, because its traffic could not be
    /// sent through the direct link.
    pub fn refused(&mut self, now: Instant) {
        self.growths = 0;
        self.failed_rounds = PAUSES.len();
        self.rest(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan(host: u8) -> LanAddress {
        format!("192.168.1.{host}/24").parse().unwrap()
    }

    /// A tracker read once a second, as the link's task does.
    struct Lab {
        tracker: Tracker,
        now: Instant,
        received: u64,
    }

    impl Lab {
        fn new(hosts: &[u8]) -> Self {
            let now = Instant::now();
            Self {
                tracker: Tracker::new(hosts.iter().map(|&host| lan(host)).collect(), now),
                now,
                received: 0,
            }
        }

        fn read(&mut self, shook_hands: bool) -> Option<Step> {
            self.now += Duration::from_secs(1);
            let sample = Sample {
                received: self.received,
                shook_hands,
            };
            self.tracker.observe(Some(sample), self.now)
        }

        fn hear(&mut self) -> Option<Step> {
            self.received += 32;
            self.read(true)
        }

        /// The steps of `seconds` silent seconds, each with the second it came in.
        fn silence(&mut self, seconds: u32) -> Vec<(u32, Step)> {
            (1..=seconds)
                .filter_map(|second| self.read(true).map(|step| (second, step)))
                .collect()
        }

        fn direct(hosts: &[u8]) -> Self {
            let mut lab = Self::new(hosts);
            assert_eq!(lab.hear(), None);
            assert_eq!(lab.hear(), Some(Step::Direct));
            lab
        }
    }

    #[test]
    fn test_a_peer_goes_direct_at_the_second_growth_and_only_after_a_handshake() {
        let lab = Lab::direct(&[30]);
        assert!(lab.tracker.is_direct());

        let mut unproven = Lab::new(&[30]);
        for _ in 0..4 {
            unproven.received += 148;
            assert_eq!(unproven.read(false), None);
        }
        assert!(!unproven.tracker.is_direct());
    }

    #[test]
    fn test_two_growths_too_far_apart_do_not_go_direct() {
        let mut lab = Lab::new(&[30]);
        lab.hear();
        lab.silence(6);

        assert_eq!(lab.hear(), None);
        assert_eq!(lab.hear(), Some(Step::Direct));
    }

    #[test]
    fn test_six_silent_seconds_go_back_to_the_hub_and_the_peer_returns_within_two_growths() {
        let mut lab = Lab::direct(&[30]);

        assert_eq!(lab.silence(30), [(6, Step::Hub)]);
        assert!(lab.tracker.wants_probes(), "it is still looked for");

        assert_eq!(lab.hear(), None);
        assert_eq!(lab.hear(), Some(Step::Direct));
    }

    #[test]
    fn test_a_link_that_cannot_be_read_counts_as_silent() {
        let mut lab = Lab::direct(&[30]);
        let steps: Vec<_> = (0..6)
            .filter_map(|_| {
                lab.now += Duration::from_secs(1);
                lab.tracker.observe(None, lab.now)
            })
            .collect();

        assert_eq!(steps, [Step::Hub]);
    }

    #[test]
    fn test_a_new_peer_is_tried_at_each_address_then_with_growing_pauses() {
        let mut lab = Lab::new(&[30, 31]);
        assert_eq!(lab.silence(10), [(10, Step::Readdress)]);
        assert_eq!(lab.tracker.address(), Some(lan(31)));
        assert_eq!(lab.silence(10), [(10, Step::Rest)]);
        assert!(!lab.tracker.wants_probes());

        for pause in [30, 60, 120, 300, 300] {
            assert_eq!(lab.silence(pause), [(pause, Step::Readdress)]);
            assert_eq!(lab.tracker.address(), Some(lan(30)));
            assert_eq!(lab.silence(20), [(10, Step::Readdress), (20, Step::Rest)]);
            assert!(!lab.tracker.wants_probes());
        }
    }

    #[test]
    fn test_a_peer_that_was_direct_is_probed_for_two_minutes_then_left_alone() {
        let mut lab = Lab::direct(&[30]);
        lab.silence(6);

        lab.silence(119);
        assert!(lab.tracker.wants_probes());
        assert_eq!(lab.silence(1), [(1, Step::Rest)]);
        assert!(!lab.tracker.wants_probes());
        assert_eq!(lab.silence(30), [(30, Step::Readdress)], "the first pause");
    }

    #[test]
    fn test_hearing_from_a_peer_left_alone_ends_the_pause() {
        let mut lab = Lab::new(&[30]);
        lab.silence(15);
        assert!(!lab.tracker.wants_probes());

        assert_eq!(lab.hear(), None);
        assert!(lab.tracker.wants_probes());
        assert_eq!(lab.hear(), Some(Step::Direct));
    }

    #[test]
    fn test_a_peer_left_alone_is_heard_though_its_counters_started_over() {
        let mut lab = Lab::direct(&[30]);
        lab.received = 1_000_000;
        lab.read(true);
        lab.silence(126);
        assert!(!lab.tracker.wants_probes());

        lab.received = 0;
        assert_eq!(lab.read(false), None);
        assert!(!lab.tracker.wants_probes());
        assert_eq!(lab.hear(), None);
        assert!(lab.tracker.wants_probes());
        assert_eq!(lab.hear(), Some(Step::Direct));
    }

    #[test]
    fn test_a_restart_goes_to_the_hub_first_and_forgets_the_pauses() {
        let mut lab = Lab::direct(&[30, 31]);
        assert_eq!(
            lab.tracker.restart(lab.now),
            [Step::Hub, Step::Readdress],
            "a direct peer"
        );

        let mut resting = Lab::new(&[30]);
        resting.silence(130);
        assert_eq!(resting.tracker.restart(resting.now), [Step::Readdress]);
        assert!(resting.tracker.wants_probes());
        assert_eq!(
            resting.silence(40),
            [(10, Step::Rest), (40, Step::Readdress)]
        );
    }

    #[test]
    fn test_new_addresses_keep_a_direct_peer_whose_address_stays_and_restart_any_other() {
        let mut lab = Lab::direct(&[30]);
        let steps = lab.tracker.readdress(vec![lan(40), lan(30)], lab.now);
        assert!(steps.is_empty());
        assert_eq!(lab.tracker.address(), Some(lan(30)));
        assert!(lab.tracker.is_direct());

        let steps = lab.tracker.readdress(vec![lan(40)], lab.now);
        assert_eq!(steps, [Step::Hub, Step::Readdress]);
        assert_eq!(lab.tracker.address(), Some(lan(40)));
    }

    #[test]
    fn test_new_addresses_end_a_pause_and_the_same_ones_do_not() {
        let mut lab = Lab::new(&[30]);
        lab.silence(15);

        let steps = lab.tracker.readdress(vec![lan(30)], lab.now);
        assert!(steps.is_empty());
        assert!(!lab.tracker.wants_probes());

        let steps = lab.tracker.readdress(vec![lan(30), lan(31)], lab.now);
        assert_eq!(steps, [Step::Readdress]);
        assert!(lab.tracker.wants_probes());
    }

    #[test]
    fn test_counters_that_start_over_are_no_growth() {
        let mut lab = Lab::direct(&[30]);
        lab.received = 0;

        assert_eq!(lab.silence(6), [(6, Step::Hub)]);
    }

    #[test]
    fn test_a_refused_peer_waits_the_longest_pause() {
        let mut lab = Lab::direct(&[30]);
        lab.tracker.refused(lab.now);

        assert!(!lab.tracker.is_direct());
        assert_eq!(lab.silence(300), [(300, Step::Readdress)]);
    }
}
