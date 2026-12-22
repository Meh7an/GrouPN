//! The exits VPN flows can take (v0.3 M2.1): one per connected profile, each with its own DNS over
//! HTTPS, so a flow and the query for its name go through the hub that carries it.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex},
};

use shared::ProfileId;

use crate::{doh::Doh, exit::Exit, lock};

/// One profile's way out: its exit and the resolver connections through it.
pub struct ExitWay<E: Exit> {
    pub exit: E,
    pub doh: Doh<E>,
}

impl<E: Exit> fmt::Debug for ExitWay<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExitWay").finish_non_exhaustive()
    }
}

impl<E: Exit> ExitWay<E> {
    fn new(exit: E) -> Arc<Self> {
        Arc::new(Self {
            doh: Doh::new(exit.clone()),
            exit,
        })
    }
}

/// The exits by profile. Until any is set, every profile's flows take the exit the router was
/// made with, as a router for one hub does.
pub struct Exits<E: Exit> {
    first: Arc<ExitWay<E>>,
    by_profile: Mutex<HashMap<ProfileId, Arc<ExitWay<E>>>>,
}

impl<E: Exit> fmt::Debug for Exits<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let profiles: Vec<ProfileId> = lock(&self.by_profile).keys().copied().collect();
        f.debug_struct("Exits")
            .field("profiles", &profiles)
            .finish_non_exhaustive()
    }
}

impl<E: Exit> Exits<E> {
    pub fn new(first: E) -> Self {
        Self {
            first: ExitWay::new(first),
            by_profile: Mutex::default(),
        }
    }

    /// The way out for `profile`'s flows; `None` when exits are set and none is `profile`'s,
    /// which the flow takes as its exit being down.
    pub fn way(&self, profile: ProfileId) -> Option<Arc<ExitWay<E>>> {
        let by_profile = lock(&self.by_profile);
        if by_profile.is_empty() {
            return Some(Arc::clone(&self.first));
        }
        by_profile.get(&profile).cloned()
    }

    /// Replaces the exits with `exits`; each starts with no resolver connection open.
    pub fn set(&self, exits: Vec<(ProfileId, E)>) {
        let ways = exits
            .into_iter()
            .map(|(profile, exit)| (profile, ExitWay::new(exit)))
            .collect();
        *lock(&self.by_profile) = ways;
    }

    /// Closes every resolver connection, as when the TUN closes.
    pub fn forget(&self) {
        self.forget_all_but(&[]);
    }

    /// Closes the resolver connections of every profile but those of `up`, whose exits went down.
    pub fn forget_all_but(&self, up: &[ProfileId]) {
        if up.is_empty() {
            self.first.doh.forget();
        }
        for (profile, way) in lock(&self.by_profile).iter() {
            if !up.contains(profile) {
                way.doh.forget();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::WgPublicKey;

    use super::*;
    use crate::fake::FakeExit;

    fn profile(byte: u8) -> ProfileId {
        ProfileId::from_hub_key(WgPublicKey::from_bytes([byte; 32]))
    }

    #[test]
    fn test_without_exits_set_every_profile_takes_the_first() {
        let exits = Exits::new(FakeExit::default());

        assert!(exits.way(profile(1)).is_some());
        assert!(exits.way(profile(2)).is_some());
    }

    #[test]
    fn test_once_set_a_profile_without_an_exit_has_no_way_out() {
        let exits = Exits::new(FakeExit::default());
        exits.set(vec![(profile(1), FakeExit::default())]);

        assert!(exits.way(profile(1)).is_some());
        assert!(exits.way(profile(2)).is_none());

        exits.set(Vec::new());
        assert!(exits.way(profile(2)).is_some());
    }
}
