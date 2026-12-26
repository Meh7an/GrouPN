//! Which adapters the applications with an exception use now (v0.3 M4.1): those they prefer that can
//! carry traffic, in their order, up to the adapter every other application uses.
//!
//! It asks nothing through an adapter. The router finds a dead one by the connections that fail
//! through it ([`router::AppFailure`]), since the device-wide probe asks the hub only, and a
//! network that blocks the hub may still reach everything else. A lost link counts at once; an
//! adapter that comes back is used only once it has been ready for [`RETURN_AFTER`], so one that
//! flaps does not pull connections back and forth.

use std::{collections::HashMap, time::Instant};

use router::{AppFailure, AppPaths, Toward};
use shared::{
    AdapterException, AdapterExceptionStatus, AdapterExceptions, AdapterId, AdapterSkip, AppId,
    PreferredAdapter,
};

use super::{Adapter, AdapterTable, RETURN_AFTER};

/// The exceptions, and since when each adapter may be used for them.
#[derive(Debug, Default)]
pub struct Preferences {
    exceptions: AdapterExceptions,
    /// From when each adapter that can carry traffic may be used; `None` before the adapters
    /// were first read, whose first ones may be used at once.
    usable_from: Option<HashMap<AdapterId, Instant>>,
}

impl Preferences {
    /// Replaces the exceptions; they apply to the adapters at once.
    pub fn set(&mut self, exceptions: AdapterExceptions) {
        self.exceptions = exceptions;
    }

    /// Takes the adapters as `table` has them now.
    pub fn observe(&mut self, table: &AdapterTable, now: Instant) {
        let from = if self.usable_from.is_some() {
            now + RETURN_AFTER
        } else {
            now
        };
        let known = self.usable_from.get_or_insert_default();
        let ready: Vec<&Adapter> = table
            .adapters()
            .iter()
            .filter(|adapter| adapter.readiness().is_ok())
            .collect();
        known.retain(|id, _| ready.iter().any(|adapter| adapter.id == *id));
        for adapter in ready {
            known.entry(adapter.id.clone()).or_insert(from);
        }
    }

    /// When an adapter that came back may next be used, if one waits for it.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        self.usable_from
            .iter()
            .flatten()
            .filter(|(id, _)| {
                self.exceptions
                    .entries()
                    .iter()
                    .any(|exception| exception.adapters().contains(id))
            })
            .map(|(_, from)| *from)
            .filter(|from| *from > now)
            .min()
    }

    /// The adapters each application of `enforced` tries before the device-wide path, which
    /// leaves by `carrier`.
    pub fn paths(
        &self,
        table: &AdapterTable,
        carrier: Option<&AdapterId>,
        enforced: impl Fn(&AppId) -> bool,
        now: Instant,
    ) -> AppPaths {
        let apps = self
            .exceptions
            .entries()
            .iter()
            .filter(|exception| enforced(exception.app()))
            .map(|exception| {
                let adapters = self
                    .usable(table, exception, now)
                    .take_while(|adapter| Some(&adapter.id) != carrier)
                    .map(|adapter| adapter.index)
                    .collect();
                (exception.app().clone(), adapters)
            })
            .collect();
        let ready = table
            .adapters()
            .iter()
            .filter(|adapter| adapter.readiness().is_ok())
            .map(|adapter| adapter.index)
            .collect();
        AppPaths { apps, ready }
    }

    /// The exceptions as the status shows them. `failures` are the adapters the router passes
    /// over now, and `cannot_enforce` tells the applications this agent can hold to nothing.
    pub fn status(
        &self,
        table: &AdapterTable,
        failures: &[AppFailure],
        cannot_enforce: impl Fn(&AppId) -> bool,
        now: Instant,
    ) -> Vec<AdapterExceptionStatus> {
        self.exceptions
            .entries()
            .iter()
            .map(|exception| {
                let app = exception.app();
                let failing = |adapter: &Adapter| -> Vec<Toward> {
                    failures
                        .iter()
                        .filter(|failure| failure.app == *app && failure.adapter == adapter.index)
                        .map(|failure| failure.toward)
                        .collect()
                };
                let not_enforceable = cannot_enforce(app);
                let in_use = self
                    .usable(table, exception, now)
                    .find(|adapter| !failing(adapter).contains(&Toward::Direct))
                    .filter(|_| !not_enforceable)
                    .map(|adapter| adapter.id.clone());
                AdapterExceptionStatus {
                    app: app.clone(),
                    adapters: exception
                        .adapters()
                        .iter()
                        .map(|id| match table.get(id) {
                            Some(adapter) => preferred(table, adapter, &failing(adapter)),
                            None => absent(id),
                        })
                        .collect(),
                    in_use,
                    not_enforceable,
                }
            })
            .collect()
    }

    /// The adapters `exception` prefers that may be used now, in its order.
    fn usable<'a>(
        &'a self,
        table: &'a AdapterTable,
        exception: &'a AdapterException,
        now: Instant,
    ) -> impl Iterator<Item = &'a Adapter> {
        exception
            .adapters()
            .iter()
            .filter_map(|id| table.get(id))
            .filter(move |adapter| {
                table.exception_skip(adapter).is_none()
                    && self
                        .usable_from
                        .as_ref()
                        .and_then(|known| known.get(&adapter.id))
                        .is_some_and(|from| *from <= now)
            })
    }
}

fn preferred(table: &AdapterTable, adapter: &Adapter, failing: &[Toward]) -> PreferredAdapter {
    let skipped = table.exception_skip(adapter).or_else(|| {
        failing
            .contains(&Toward::Direct)
            .then_some(AdapterSkip::Failing)
    });
    PreferredAdapter {
        id: adapter.id.clone(),
        name: adapter.name.clone(),
        present: true,
        skipped,
        failing_hubs: failing
            .iter()
            .filter_map(|toward| match toward {
                Toward::Hub(profile) => Some(*profile),
                Toward::Direct => None,
            })
            .collect(),
    }
}

fn absent(id: &AdapterId) -> PreferredAdapter {
    PreferredAdapter {
        id: id.clone(),
        name: String::new(),
        present: false,
        skipped: None,
        failing_hubs: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use shared::{AdapterKind, AdapterRule, AdapterRuleEntry, AdapterRules};

    use super::*;
    use crate::adapters::testing::{adapter, indexed, wired};

    const APP: &str = "/usr/bin/firefox";

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn table(adapters: Vec<Adapter>) -> AdapterTable {
        let mut table = AdapterTable::default();
        table.set_adapters(adapters);
        table
    }

    fn eth() -> Adapter {
        indexed(wired("eth0", 100), 2)
    }

    fn wifi() -> Adapter {
        indexed(wired("wlan0", 600), 3)
    }

    fn down(mut adapter: Adapter) -> Adapter {
        adapter.up = false;
        adapter
    }

    fn preferring(adapters: &[&str]) -> Preferences {
        let mut exceptions = AdapterExceptions::new();
        let adapters = adapters.iter().map(|text| id(text));
        exceptions.set(AdapterException::new(APP.parse().unwrap(), adapters).unwrap());
        let mut preferences = Preferences::default();
        preferences.set(exceptions);
        preferences
    }

    fn tried(preferences: &Preferences, table: &AdapterTable, now: Instant) -> Vec<u32> {
        let paths = preferences.paths(table, Some(&id("eth0")), |_| true, now);
        paths.apps[0].1.clone()
    }

    #[test]
    fn test_a_preferred_adapter_is_tried_at_once_after_a_start() {
        let mut preferences = preferring(&["wlan0"]);
        let table = table(vec![eth(), wifi()]);
        let now = Instant::now();

        preferences.observe(&table, now);

        assert_eq!(tried(&preferences, &table, now), [3]);
        assert_eq!(preferences.next_wake(now), None);
        let paths = preferences.paths(&table, Some(&id("eth0")), |_| true, now);
        assert_eq!(paths.ready, [2, 3]);
    }

    #[test]
    fn test_a_lost_link_counts_at_once_and_a_return_after_the_hold() {
        let mut preferences = preferring(&["wlan0"]);
        let both = table(vec![eth(), wifi()]);
        let lost = table(vec![eth(), down(wifi())]);
        let start = Instant::now();
        preferences.observe(&both, start);

        preferences.observe(&lost, start);
        assert!(tried(&preferences, &lost, start).is_empty());

        let back = start + Duration::from_secs(5);
        preferences.observe(&both, back);
        assert!(tried(&preferences, &both, back).is_empty());
        assert_eq!(preferences.next_wake(back), Some(back + RETURN_AFTER));
        let later = back + RETURN_AFTER;
        assert_eq!(tried(&preferences, &both, later), [3]);
        assert_eq!(preferences.next_wake(later), None);
    }

    #[test]
    fn test_the_order_stops_at_the_adapter_every_application_uses() {
        let mut preferences = preferring(&["usb0", "eth0", "wlan0"]);
        let table = table(vec![eth(), wifi(), indexed(wired("usb0", 900), 4)]);
        let now = Instant::now();
        preferences.observe(&table, now);

        assert_eq!(tried(&preferences, &table, now), [4]);
    }

    #[test]
    fn test_an_exception_beats_a_never_rule_and_loop_protection_but_not_the_own_tunnel() {
        let mut preferences = preferring(&["groupn-router", "tailscale0", "wlan0"]);
        let own = indexed(adapter("groupn-router", AdapterKind::Tunnel), 8);
        let tailscale = indexed(adapter("tailscale0", AdapterKind::Tunnel), 9);
        let mut table = table(vec![eth(), wifi(), own, tailscale]);
        let mut rules = AdapterRules::new();
        rules.set(AdapterRuleEntry::new(id("wlan0"), AdapterRule::Never, None));
        table.set_rules(rules);
        let now = Instant::now();
        preferences.observe(&table, now);

        assert_eq!(tried(&preferences, &table, now), [9, 3]);
        let status = &preferences.status(&table, &[], |_| false, now)[0];
        assert_eq!(status.adapters[0].skipped, Some(AdapterSkip::GroupnTunnel));
        assert_eq!(status.in_use, Some(id("tailscale0")));
    }

    #[test]
    fn test_an_application_this_agent_cannot_hold_has_no_path_and_says_so() {
        let mut preferences = preferring(&["wlan0"]);
        let table = table(vec![eth(), wifi()]);
        let now = Instant::now();
        preferences.observe(&table, now);

        let paths = preferences.paths(&table, None, |_| false, now);
        let status = &preferences.status(&table, &[], |_| true, now)[0];

        assert!(paths.apps.is_empty());
        assert!(status.not_enforceable);
        assert_eq!(status.in_use, None);
    }

    #[test]
    fn test_the_status_tells_a_dead_adapter_from_a_blocked_hub_and_an_absent_one() {
        let mut preferences = preferring(&["usb0", "wlan0", "eth0"]);
        let table = table(vec![eth(), wifi()]);
        let now = Instant::now();
        preferences.observe(&table, now);
        let hub = shared::ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([4; 32]));
        let failure = |toward| AppFailure {
            app: APP.parse().unwrap(),
            adapter: 3,
            toward,
        };

        let blocked = &preferences.status(&table, &[failure(Toward::Hub(hub))], |_| false, now)[0];
        let dead = &preferences.status(&table, &[failure(Toward::Direct)], |_| false, now)[0];

        assert!(!blocked.adapters[0].present);
        assert_eq!(blocked.adapters[1].skipped, None);
        assert_eq!(blocked.adapters[1].failing_hubs, [hub]);
        assert_eq!(blocked.in_use, Some(id("wlan0")));
        assert_eq!(dead.adapters[1].skipped, Some(AdapterSkip::Failing));
        assert_eq!(dead.in_use, Some(id("eth0")));
    }
}
