//! What the keeper holds, and for how long. One agent talks to it at a time; the adapters it
//! made go when its connection closes, unless it asked to keep them for the next agent.

use std::{
    collections::HashMap,
    fmt,
    time::{Duration, Instant},
};

use crate::protocol::{Adapter, Reply, Request, agreed_version};

/// How long a kept adapter waits for the next agent: the age limit of the agent's hand-over
/// marker.
pub const KEEP_FOR: Duration = Duration::from_secs(120);

/// An adapter the keeper created. Dropping it removes the adapter.
pub trait Made: fmt::Debug {
    fn luid(&self) -> u64;
}

/// Creates adapters; the Windows DLLs, or a fake in tests.
pub trait Maker {
    type Adapter: Made;

    /// # Errors
    /// Returns why the adapter could not be created.
    fn make(&mut self, adapter: Adapter) -> Result<Self::Adapter, String>;
}

#[derive(Debug)]
enum Slot<A> {
    /// Held for the connected agent; `keep` once it asked to keep it.
    Held { adapter: A, keep: bool },
    /// Left by an agent that has gone, until the next claims it or `since + KEEP_FOR`.
    Kept { adapter: A, since: Instant },
}

impl<A> Slot<A> {
    fn into_adapter(self) -> A {
        match self {
            Self::Held { adapter, .. } | Self::Kept { adapter, .. } => adapter,
        }
    }

    fn adapter(&self) -> &A {
        match self {
            Self::Held { adapter, .. } | Self::Kept { adapter, .. } => adapter,
        }
    }
}

/// The adapters the keeper holds.
#[derive(Debug)]
pub struct Holds<M: Maker> {
    maker: M,
    slots: HashMap<Adapter, Slot<M::Adapter>>,
}

impl<M: Maker> Holds<M> {
    pub fn new(maker: M) -> Self {
        Self {
            maker,
            slots: HashMap::new(),
        }
    }

    /// Answers one request from the connected agent.
    pub fn answer(&mut self, request: Request) -> Reply {
        match request {
            Request::Hello { version } => match agreed_version(version) {
                Some(version) => Reply::Hello { version },
                None => Reply::Failed(format!("protocol version {version} is not spoken here")),
            },
            Request::Make(adapter) => self.make(adapter),
            Request::Claim(adapter) => Reply::Claimed(self.claim(adapter)),
            Request::Keep(adapter) => Reply::Kept(self.keep(adapter)),
            Request::Remove(adapter) => {
                self.slots.remove(&adapter);
                Reply::Removed
            }
        }
    }

    fn make(&mut self, adapter: Adapter) -> Reply {
        if let Some(luid) = self.claim(adapter) {
            return Reply::Made { fresh: false, luid };
        }
        match self.maker.make(adapter) {
            Ok(made) => {
                let luid = made.luid();
                self.slots.insert(
                    adapter,
                    Slot::Held {
                        adapter: made,
                        keep: false,
                    },
                );
                Reply::Made { fresh: true, luid }
            }
            Err(why) => Reply::Failed(why),
        }
    }

    /// Holds the adapter for the connected agent, which must ask again to keep it.
    fn claim(&mut self, adapter: Adapter) -> Option<u64> {
        let slot = self.slots.remove(&adapter)?;
        let luid = slot.adapter().luid();
        self.slots.insert(
            adapter,
            Slot::Held {
                adapter: slot.into_adapter(),
                keep: false,
            },
        );
        Some(luid)
    }

    fn keep(&mut self, adapter: Adapter) -> bool {
        match self.slots.get_mut(&adapter) {
            Some(Slot::Held { keep, .. }) => {
                *keep = true;
                true
            }
            _ => false,
        }
    }

    /// The agent's connection closed at `now`: what it asked to keep waits for the next agent,
    /// the rest goes.
    pub fn disconnected(&mut self, now: Instant) {
        let slots = std::mem::take(&mut self.slots);
        for (adapter, slot) in slots {
            match slot {
                Slot::Held {
                    adapter: made,
                    keep: true,
                } => {
                    self.slots.insert(
                        adapter,
                        Slot::Kept {
                            adapter: made,
                            since: now,
                        },
                    );
                }
                Slot::Kept { .. } => {
                    self.slots.insert(adapter, slot);
                }
                Slot::Held { keep: false, .. } => {}
            }
        }
    }

    /// Removes what was kept for longer than [`KEEP_FOR`] at `now`; returns what went.
    pub fn expire(&mut self, now: Instant) -> Vec<Adapter> {
        let expired: Vec<Adapter> = self
            .slots
            .iter()
            .filter(|(_, slot)| {
                matches!(slot, Slot::Kept { since, .. }
                    if now.saturating_duration_since(*since) >= KEEP_FOR)
            })
            .map(|(adapter, _)| *adapter)
            .collect();
        for adapter in &expired {
            self.slots.remove(adapter);
        }
        expired
    }

    /// Whether `adapter` is there, held or kept.
    pub fn has(&self, adapter: Adapter) -> bool {
        self.slots.contains_key(&adapter)
    }

    /// Removes every adapter, as the keeper stops.
    pub fn clear(&mut self) {
        self.slots.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::protocol::VERSION;

    /// Adapters that record their removal.
    #[derive(Debug, Default)]
    struct Fake {
        next: u64,
        removed: Rc<RefCell<Vec<u64>>>,
        refuse: bool,
    }

    #[derive(Debug)]
    struct FakeAdapter {
        luid: u64,
        removed: Rc<RefCell<Vec<u64>>>,
    }

    impl Made for FakeAdapter {
        fn luid(&self) -> u64 {
            self.luid
        }
    }

    impl Drop for FakeAdapter {
        fn drop(&mut self) {
            self.removed.borrow_mut().push(self.luid);
        }
    }

    impl Maker for Fake {
        type Adapter = FakeAdapter;

        fn make(&mut self, _adapter: Adapter) -> Result<FakeAdapter, String> {
            if self.refuse {
                return Err("no driver".to_owned());
            }
            self.next += 1;
            Ok(FakeAdapter {
                luid: self.next,
                removed: Rc::clone(&self.removed),
            })
        }
    }

    fn holds() -> (Holds<Fake>, Rc<RefCell<Vec<u64>>>) {
        let fake = Fake::default();
        let removed = Rc::clone(&fake.removed);
        (Holds::new(fake), removed)
    }

    #[test]
    fn test_make_creates_once_then_hands_over_the_held_adapter() {
        let (mut holds, removed) = holds();
        assert_eq!(
            holds.answer(Request::Make(Adapter::WireGuard)),
            Reply::Made {
                fresh: true,
                luid: 1
            }
        );
        assert_eq!(
            holds.answer(Request::Make(Adapter::WireGuard)),
            Reply::Made {
                fresh: false,
                luid: 1
            }
        );
        assert!(removed.borrow().is_empty());
    }

    #[test]
    fn test_a_disconnect_without_keep_removes_everything() {
        let (mut holds, removed) = holds();
        holds.answer(Request::Make(Adapter::WireGuard));
        holds.answer(Request::Make(Adapter::Router));

        holds.disconnected(Instant::now());

        assert!(!holds.has(Adapter::WireGuard));
        assert!(!holds.has(Adapter::Router));
        assert_eq!(removed.borrow().len(), 2);
    }

    #[test]
    fn test_kept_adapters_wait_for_the_next_agent_to_claim_them() {
        let (mut holds, removed) = holds();
        holds.answer(Request::Make(Adapter::WireGuard));
        holds.answer(Request::Make(Adapter::Router));
        assert_eq!(
            holds.answer(Request::Keep(Adapter::WireGuard)),
            Reply::Kept(true)
        );
        let left = Instant::now();
        holds.disconnected(left);
        assert_eq!(removed.borrow().as_slice(), &[2]);

        assert_eq!(
            holds.answer(Request::Claim(Adapter::WireGuard)),
            Reply::Claimed(Some(1))
        );
        assert_eq!(
            holds.answer(Request::Claim(Adapter::Router)),
            Reply::Claimed(None)
        );
        assert!(holds.expire(left + KEEP_FOR * 2).is_empty());
        holds.disconnected(left + KEEP_FOR);
        assert!(!holds.has(Adapter::WireGuard));
    }

    #[test]
    fn test_a_kept_adapter_nobody_claims_goes_after_keep_for() {
        let (mut holds, removed) = holds();
        holds.answer(Request::Make(Adapter::WireGuard));
        holds.answer(Request::Keep(Adapter::WireGuard));
        let left = Instant::now();
        holds.disconnected(left);

        assert!(holds.expire(left + KEEP_FOR / 2).is_empty());
        holds.disconnected(left + KEEP_FOR / 2);
        assert!(holds.has(Adapter::WireGuard));
        assert_eq!(holds.expire(left + KEEP_FOR), vec![Adapter::WireGuard]);
        assert_eq!(removed.borrow().as_slice(), &[1]);
    }

    #[test]
    fn test_keep_needs_a_held_adapter_and_remove_needs_none() {
        let (mut holds, _) = holds();
        assert_eq!(
            holds.answer(Request::Keep(Adapter::Router)),
            Reply::Kept(false)
        );
        assert_eq!(
            holds.answer(Request::Remove(Adapter::Router)),
            Reply::Removed
        );
    }

    #[test]
    fn test_a_maker_failure_is_reported_and_holds_nothing() {
        let (mut holds, _) = holds();
        holds.maker.refuse = true;
        assert_eq!(
            holds.answer(Request::Make(Adapter::Router)),
            Reply::Failed("no driver".to_owned())
        );
        assert!(!holds.has(Adapter::Router));
    }

    #[test]
    fn test_clear_removes_kept_adapters_too() {
        let (mut holds, removed) = holds();
        holds.answer(Request::Make(Adapter::WireGuard));
        holds.answer(Request::Keep(Adapter::WireGuard));
        holds.disconnected(Instant::now());
        holds.clear();
        assert_eq!(removed.borrow().as_slice(), &[1]);
    }

    #[test]
    fn test_hello_answers_this_version_or_an_older_agents() {
        let (mut holds, _) = holds();
        assert_eq!(
            holds.answer(Request::Hello { version: 9 }),
            Reply::Hello { version: VERSION }
        );
        assert_eq!(
            holds.answer(Request::Hello { version: 1 }),
            Reply::Hello { version: 1 }
        );
        assert!(matches!(
            holds.answer(Request::Hello { version: 0 }),
            Reply::Failed(_)
        ));
    }

    #[test]
    fn test_each_wireguard_slot_is_held_and_kept_apart() {
        let (mut holds, removed) = holds();
        let second = Adapter::wireguard(1).unwrap();
        holds.answer(Request::Make(Adapter::WireGuard));
        holds.answer(Request::Make(second));
        holds.answer(Request::Keep(second));
        holds.disconnected(Instant::now());

        assert!(holds.has(second));
        assert!(!holds.has(Adapter::WireGuard));
        assert_eq!(removed.borrow().as_slice(), &[1]);
        assert_eq!(
            holds.answer(Request::Claim(second)),
            Reply::Claimed(Some(2))
        );
    }
}
