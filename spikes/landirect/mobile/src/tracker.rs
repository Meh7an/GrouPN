//! Decides, from the direct link's counters, which peers go direct and which fall back. Both
//! sides probe each other over the direct link, so a live peer's received bytes grow at least
//! once per probe even when no traffic flows. WireGuard's persistent keepalive cannot do this: a
//! received packet re-arms its timer too, so of two idle sides only one ever sends. A peer whose
//! counter stops growing for
//! `dead` is cut, and one whose counter grows `promote` times in a row (each within `dead` of
//! the last) is up again.

use std::time::{Duration, Instant};

/// One peer's counters as the link reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub received: u64,
    pub handshake_unix: u64,
}

/// A switch to make on one peer, by its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Direct(usize),
    Hub(usize),
}

#[derive(Debug, Clone)]
struct Peer {
    received: u64,
    grew_at: Instant,
    growths: u32,
    direct: bool,
    /// The handshake time seen when the peer last went back to the hub.
    handshake_at_hub: u64,
}

/// What brings a peer on the hub to direct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Promote {
    /// `n` received-byte increases in a row: the peer's probes arrive.
    Growths(u32),
    /// A handshake newer than the one seen when the peer went to the hub. For a direct peer
    /// that shares its link with the hub peer (Windows): until it holds the /32, WireGuard
    /// drops the peer's probes before counting them, so only handshakes show it is there.
    #[cfg_attr(not(test), allow(dead_code))]
    Handshake,
}

/// Every peer's state, in the order the command line named them.
#[derive(Debug, Clone)]
pub struct Tracker {
    dead: Duration,
    promote: Promote,
    peers: Vec<Peer>,
}

impl Tracker {
    /// Starts every peer on the hub path.
    pub fn new(count: usize, dead: Duration, promote: Promote, now: Instant) -> Self {
        let peer = Peer {
            received: 0,
            grew_at: now,
            growths: 0,
            direct: false,
            handshake_at_hub: 0,
        };
        Self {
            dead,
            promote,
            peers: vec![peer; count],
        }
    }

    /// Whether the peer at `index` is direct now.
    pub fn is_direct(&self, index: usize) -> bool {
        self.peers.get(index).is_some_and(|peer| peer.direct)
    }

    /// Takes one sample per peer and returns the switches to make.
    pub fn observe(&mut self, samples: &[Option<Sample>], now: Instant) -> Vec<Switch> {
        let mut switches = Vec::new();
        for (index, (peer, sample)) in self.peers.iter_mut().zip(samples).enumerate() {
            let Some(sample) = sample else {
                continue;
            };
            let grew = sample.received > peer.received;
            if grew {
                peer.received = sample.received;
                peer.grew_at = now;
                peer.growths = peer.growths.saturating_add(1);
            }
            let up = match self.promote {
                Promote::Growths(needed) => {
                    grew && sample.handshake_unix != 0 && peer.growths >= needed
                }
                Promote::Handshake => {
                    sample.handshake_unix != 0 && sample.handshake_unix != peer.handshake_at_hub
                }
            };
            if !peer.direct && up {
                peer.direct = true;
                peer.grew_at = now;
                switches.push(Switch::Direct(index));
            } else if !grew && now.duration_since(peer.grew_at) >= self.dead {
                peer.growths = 0;
                if peer.direct {
                    peer.direct = false;
                    peer.handshake_at_hub = sample.handshake_unix;
                    switches.push(Switch::Hub(index));
                }
            }
        }
        switches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEAD: Duration = Duration::from_secs(6);

    fn sample(received: u64) -> Option<Sample> {
        Some(Sample {
            received,
            handshake_unix: 1,
        })
    }

    #[test]
    fn test_observe_two_growths_go_direct() {
        let start = Instant::now();
        let mut tracker = Tracker::new(1, DEAD, Promote::Growths(2), start);

        assert!(tracker.observe(&[sample(148)], start).is_empty());
        let switches = tracker.observe(&[sample(180)], start + Duration::from_secs(2));

        assert_eq!(switches, vec![Switch::Direct(0)]);
        assert!(tracker.is_direct(0));
    }

    #[test]
    fn test_observe_no_handshake_stays_on_the_hub() {
        let start = Instant::now();
        let mut tracker = Tracker::new(1, DEAD, Promote::Growths(1), start);
        let none = Some(Sample {
            received: 92,
            handshake_unix: 0,
        });

        assert!(tracker.observe(&[none], start).is_empty());
        assert!(!tracker.is_direct(0));
    }

    #[test]
    fn test_observe_silence_for_dead_falls_back_and_needs_new_growths() {
        let start = Instant::now();
        let mut tracker = Tracker::new(1, DEAD, Promote::Growths(2), start);
        tracker.observe(&[sample(1)], start);
        tracker.observe(&[sample(2)], start + Duration::from_secs(1));

        let before = tracker.observe(&[sample(2)], start + Duration::from_secs(6));
        let after = tracker.observe(&[sample(2)], start + Duration::from_secs(7));
        let one = tracker.observe(&[sample(3)], start + Duration::from_secs(8));
        let two = tracker.observe(&[sample(4)], start + Duration::from_secs(9));

        assert!(before.is_empty());
        assert_eq!(after, vec![Switch::Hub(0)]);
        assert!(one.is_empty());
        assert_eq!(two, vec![Switch::Direct(0)]);
    }

    #[test]
    fn test_observe_handshake_mode_needs_a_new_handshake_after_falling_back() {
        let start = Instant::now();
        let mut tracker = Tracker::new(1, DEAD, Promote::Handshake, start);
        let at = |received, handshake_unix| {
            Some(Sample {
                received,
                handshake_unix,
            })
        };

        let first = tracker.observe(&[at(148, 100)], start);
        let silent = tracker.observe(&[at(148, 100)], start + Duration::from_secs(6));
        let same = tracker.observe(&[at(180, 100)], start + Duration::from_secs(7));
        let newer = tracker.observe(&[at(328, 130)], start + Duration::from_secs(8));

        assert_eq!(first, vec![Switch::Direct(0)]);
        assert_eq!(silent, vec![Switch::Hub(0)]);
        assert!(same.is_empty());
        assert_eq!(newer, vec![Switch::Direct(0)]);
    }

    #[test]
    fn test_observe_missing_sample_changes_nothing() {
        let start = Instant::now();
        let mut tracker = Tracker::new(2, DEAD, Promote::Growths(1), start);

        let switches = tracker.observe(&[None, sample(5)], start);

        assert_eq!(switches, vec![Switch::Direct(1)]);
        assert!(!tracker.is_direct(0));
    }
}
