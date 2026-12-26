//! The adapter table: the adapters the OS lists with the rules applied to them, and the choice
//! of the adapter the tunnel and the direct traffic leave from.
//!
//! The order the agent tries adapters in is: every adapter with a priority rule, lower numbers
//! first; then every automatic one, by the OS's metric. A tie in either is broken by id, so the
//! choice never flips by itself. An adapter is left out of the order when its rule is *never*,
//! when it cannot carry traffic, and, unless a priority rule names it, when it is a tunnel or a
//! virtual adapter: GrouPN's own TUN, Tailscale, another VPN, Docker or a VM bridge.

use shared::{
    AdapterId, AdapterKind, AdapterRule, AdapterRules, AdapterSkip, AdapterStatus, Overlay,
    direct::{LanAddress, MAX_LAN_ADDRESSES},
};

use super::Adapter;

/// The adapters and the rules, which only the current profile's are acted on in this version.
#[derive(Debug, Clone, Default)]
pub struct AdapterTable {
    adapters: Vec<Adapter>,
    rules: AdapterRules,
    /// The current profile's overlay, whose addresses mark GrouPN's own WireGuard interface.
    overlay: Overlay,
}

impl AdapterTable {
    pub fn new(rules: AdapterRules) -> Self {
        Self {
            adapters: Vec::new(),
            rules,
            overlay: Overlay::DEFAULT,
        }
    }

    /// Replaces the adapters with what the OS lists now.
    pub fn set_adapters(&mut self, adapters: Vec<Adapter>) {
        self.adapters = adapters;
    }

    /// Sets the overlay of the profile in use.
    pub fn set_overlay(&mut self, overlay: Overlay) {
        self.overlay = overlay;
    }

    /// Replaces the rules, which apply to the adapters at once.
    pub fn set_rules(&mut self, rules: AdapterRules) {
        self.rules = rules;
    }

    pub fn rules(&self) -> &AdapterRules {
        &self.rules
    }

    pub fn adapters(&self) -> &[Adapter] {
        &self.adapters
    }

    /// Returns the adapter with `id`, if it is present.
    pub fn get(&self, id: &AdapterId) -> Option<&Adapter> {
        self.adapters.iter().find(|adapter| adapter.id == *id)
    }

    /// Returns the rule for `id` in the current profile; automatic when it has none.
    pub fn rule(&self, id: &AdapterId) -> AdapterRule {
        self.rules.rule_for(id, None)
    }

    /// Why the agent does not use `adapter`, or `None` while it may be chosen. A *never* rule
    /// comes first, then what the adapter lacks. A priority rule overrides loop protection, so a
    /// rule can name a VPN or a virtual adapter, but not one that cannot carry traffic, and never
    /// GrouPN's own tunnel, which would loop the outer socket back into itself.
    pub fn skip_reason(&self, adapter: &Adapter) -> Option<AdapterSkip> {
        let rule = self.rule(&adapter.id);
        if rule == AdapterRule::Never {
            return Some(AdapterSkip::Never);
        }
        if let Err(missing) = adapter.readiness() {
            return Some(missing);
        }
        match (rule, adapter.protection(self.overlay)) {
            (_, Some(AdapterSkip::GroupnTunnel)) => Some(AdapterSkip::GroupnTunnel),
            (AdapterRule::Prefer { .. }, _) => None,
            (AdapterRule::Automatic | AdapterRule::Never, protection) => protection,
        }
    }

    /// Why an application whose exception names `adapter` does not use it, or `None` while it
    /// may. The exception stands in for the rule and for loop protection, but an adapter that
    /// cannot carry traffic or is GrouPN's own tunnel is no use to it either.
    pub fn exception_skip(&self, adapter: &Adapter) -> Option<AdapterSkip> {
        if let Err(missing) = adapter.readiness() {
            return Some(missing);
        }
        adapter
            .protection(self.overlay)
            .filter(|skip| *skip == AdapterSkip::GroupnTunnel)
    }

    /// The adapter the OS's own routing sends traffic through: the one that can carry traffic
    /// with the lowest default-route metric, whatever the rules and loop protection say. `None`
    /// when there is none, or when two share the lowest metric and the OS's pick between them is
    /// not in what the table holds.
    pub fn os_default(&self) -> Option<&Adapter> {
        let ready = || {
            self.adapters
                .iter()
                .filter(|adapter| adapter.readiness().is_ok())
        };
        let lowest = ready().filter_map(|adapter| adapter.metric).min()?;
        let mut at_lowest = ready().filter(|adapter| adapter.metric == Some(lowest));
        let only = at_lowest.next()?;
        at_lowest.next().is_none().then_some(only)
    }

    /// Whether `id` is present and may be chosen.
    pub fn is_eligible(&self, id: &AdapterId) -> bool {
        self.get(id)
            .is_some_and(|adapter| self.skip_reason(adapter).is_none())
    }

    /// The adapter to use: the first in the order that is not in `avoid`, or `None` when there is
    /// none.
    pub fn choose(&self, avoid: &[AdapterId]) -> Option<&Adapter> {
        self.in_order()
            .into_iter()
            .find(|adapter| !avoid.contains(&adapter.id))
    }

    /// Every adapter that may be chosen, in the order they are tried.
    fn in_order(&self) -> Vec<&Adapter> {
        let mut eligible: Vec<&Adapter> = self
            .adapters
            .iter()
            .filter(|adapter| self.skip_reason(adapter).is_none())
            .collect();
        eligible.sort_by(|a, b| self.rank(a).cmp(&self.rank(b)));
        eligible
    }

    fn rank<'a>(&self, adapter: &'a Adapter) -> (u8, u32, &'a AdapterId, u32) {
        let (group, number) = match self.rule(&adapter.id) {
            AdapterRule::Prefer { priority } => (0, u32::from(priority.get())),
            AdapterRule::Automatic | AdapterRule::Never => (1, adapter.metric.unwrap_or(u32::MAX)),
        };
        (group, number, &adapter.id, adapter.index)
    }

    /// This device's addresses on its LANs, as a direct path announces them (v0.3 M3.1): those of
    /// every wired and Wi-Fi adapter that has a link and no *never* rule, a default route or not.
    /// Past [`MAX_LAN_ADDRESSES`] the ones on adapters without a default route go first, then
    /// those tried last. A tunnel or a virtual adapter leads to no LAN, even when a rule prefers it.
    pub fn lans(&self) -> Vec<LanAddress> {
        let mut adapters: Vec<&Adapter> = self
            .adapters
            .iter()
            .filter(|adapter| {
                adapter.up
                    && adapter.kind != AdapterKind::Loopback
                    && self.rule(&adapter.id) != AdapterRule::Never
                    && adapter.protection(self.overlay).is_none()
            })
            .collect();
        adapters.sort_by(|a, b| {
            (a.gateway.is_none(), self.rank(a)).cmp(&(b.gateway.is_none(), self.rank(b)))
        });
        let mut lans = Vec::new();
        for lan in adapters.iter().flat_map(|adapter| &adapter.lans) {
            if !lans.contains(lan) {
                lans.push(*lan);
            }
        }
        lans.truncate(MAX_LAN_ADDRESSES);
        lans
    }

    /// The adapters as the status shows them: those that may be chosen in the order they are
    /// tried, then the others by id, then the adapters a rule names that are not present.
    /// `carrier` is the adapter the tunnel and the direct traffic leave from, `failing` the ones
    /// the exit did not answer through.
    pub fn status(&self, carrier: Option<&AdapterId>, failing: &[AdapterId]) -> Vec<AdapterStatus> {
        let ordered = self.in_order();
        let mut skipped: Vec<&Adapter> = self
            .adapters
            .iter()
            .filter(|adapter| !ordered.iter().any(|chosen| std::ptr::eq(*chosen, *adapter)))
            .collect();
        skipped.sort_by(|a, b| (&a.id, a.index).cmp(&(&b.id, b.index)));
        let present = ordered.into_iter().chain(skipped).map(|adapter| {
            let carries = carrier == Some(&adapter.id);
            let skip = self.skip_reason(adapter).or_else(|| {
                failing
                    .contains(&adapter.id)
                    .then_some(AdapterSkip::Failing)
            });
            AdapterStatus {
                id: adapter.id.clone(),
                name: adapter.name.clone(),
                kind: Some(adapter.kind),
                present: true,
                usable: adapter.readiness().is_ok(),
                rule: self.rule(&adapter.id),
                skipped: skip,
                carries_tunnel: carries,
                carries_direct: carries,
            }
        });
        let mut absent: Vec<&AdapterId> = self
            .rules
            .entries()
            .iter()
            .filter(|entry| entry.profile().is_none() && self.get(entry.id()).is_none())
            .map(|entry| entry.id())
            .collect();
        absent.sort();
        let absent = absent.into_iter().map(|id| AdapterStatus {
            id: id.clone(),
            name: String::new(),
            kind: None,
            present: false,
            usable: false,
            rule: self.rule(id),
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        });
        present.chain(absent).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::AdapterRuleEntry;

    use super::*;
    use crate::adapters::testing::{adapter, wired};

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn rules(entries: &[(&str, AdapterRule)]) -> AdapterRules {
        let mut rules = AdapterRules::new();
        for (name, rule) in entries {
            rules.set(AdapterRuleEntry::new(id(name), *rule, None));
        }
        rules
    }

    fn prefer(number: u16) -> AdapterRule {
        AdapterRule::Prefer {
            priority: std::num::NonZeroU16::new(number).unwrap(),
        }
    }

    fn table(adapters: Vec<Adapter>, rules: AdapterRules) -> AdapterTable {
        let mut table = AdapterTable::new(rules);
        table.set_adapters(adapters);
        table
    }

    fn chosen(table: &AdapterTable) -> Option<String> {
        table.choose(&[]).map(|adapter| adapter.name.clone())
    }

    #[test]
    fn test_automatic_takes_the_lowest_metric() {
        let table = table(
            vec![wired("wlan0", 600), wired("eth0", 100)],
            AdapterRules::new(),
        );

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
    }

    #[test]
    fn test_an_automatic_tie_goes_to_the_lowest_id_whatever_the_order_the_os_lists_them() {
        let forward = table(
            vec![wired("eth2", 100), wired("eth1", 100), wired("eth3", 100)],
            AdapterRules::new(),
        );
        let backward = table(
            vec![wired("eth3", 100), wired("eth1", 100), wired("eth2", 100)],
            AdapterRules::new(),
        );

        assert_eq!(chosen(&forward).as_deref(), Some("eth1"));
        assert_eq!(chosen(&backward).as_deref(), Some("eth1"));
    }

    #[test]
    fn test_a_priority_beats_the_metric_and_a_lower_number_beats_a_higher_one() {
        let adapters = vec![wired("eth0", 100), wired("wlan0", 600), wired("usb0", 700)];
        let table = table(
            adapters,
            rules(&[("wlan0", prefer(2)), ("usb0", prefer(1))]),
        );

        assert_eq!(chosen(&table).as_deref(), Some("usb0"));
        let order: Vec<String> = table.in_order().iter().map(|a| a.name.clone()).collect();
        assert_eq!(order, ["usb0", "wlan0", "eth0"]);
    }

    #[test]
    fn test_adapters_with_the_same_priority_are_tried_in_id_order() {
        let adapters = vec![wired("wlan0", 100), wired("eth0", 600)];
        let table = table(
            adapters,
            rules(&[("wlan0", prefer(1)), ("eth0", prefer(1))]),
        );

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
    }

    #[test]
    fn test_a_never_rule_leaves_the_adapter_out_even_when_it_is_the_only_one() {
        let table = table(
            vec![wired("eth0", 100), wired("wlan0", 600)],
            rules(&[("eth0", AdapterRule::Never)]),
        );
        assert_eq!(chosen(&table).as_deref(), Some("wlan0"));

        let only = AdapterTable {
            rules: rules(&[("wlan0", AdapterRule::Never)]),
            adapters: vec![wired("wlan0", 600)],
            overlay: Overlay::DEFAULT,
        };
        assert_eq!(chosen(&only), None);
        assert_eq!(
            only.skip_reason(&only.adapters[0]),
            Some(AdapterSkip::Never)
        );
    }

    #[test]
    fn test_an_adapter_that_cannot_carry_traffic_is_never_chosen_even_with_a_priority() {
        let mut down = wired("eth0", 100);
        down.up = false;
        let mut loopback = adapter("lo", AdapterKind::Loopback);
        loopback.metric = Some(1);
        let table = table(
            vec![down, loopback, wired("wlan0", 600)],
            rules(&[("eth0", prefer(1)), ("lo", prefer(1))]),
        );

        assert_eq!(chosen(&table).as_deref(), Some("wlan0"));
    }

    fn protected_adapters() -> Vec<Adapter> {
        let mut tailscale = adapter("tailscale0", AdapterKind::Tunnel);
        tailscale.ipv4 = vec![Ipv4Addr::new(100, 100, 7, 1)];
        let mut own = adapter("GrouPN Router", AdapterKind::Virtual);
        own.ipv4 = vec![Ipv4Addr::new(198, 19, 0, 1)];
        let mut wireguard = adapter("wg-other", AdapterKind::Tunnel);
        wireguard.ipv4 = vec![Ipv4Addr::new(10, 9, 0, 2)];
        let docker = adapter("docker0", AdapterKind::Virtual);
        [tailscale, own, wireguard, docker]
            .into_iter()
            .map(|adapter| Adapter {
                metric: Some(1),
                ..adapter
            })
            .collect()
    }

    #[test]
    fn test_our_own_tun_tailscale_other_vpns_and_virtual_adapters_are_never_chosen_by_themselves() {
        let mut adapters = protected_adapters();
        adapters.push(wired("eth0", 100));
        let table = table(adapters, AdapterRules::new());

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
        let reasons: Vec<Option<AdapterSkip>> = table
            .adapters()
            .iter()
            .map(|adapter| table.skip_reason(adapter))
            .collect();
        assert_eq!(
            reasons,
            [
                Some(AdapterSkip::Tailscale),
                Some(AdapterSkip::GroupnTunnel),
                Some(AdapterSkip::Vpn),
                Some(AdapterSkip::Virtual),
                None,
            ]
        );
    }

    #[test]
    fn test_a_priority_rule_can_still_name_a_protected_adapter() {
        for name in ["tailscale0", "wg-other", "docker0"] {
            let mut adapters = protected_adapters();
            adapters.push(wired("eth0", 100));
            let table = table(adapters, rules(&[(name, prefer(1))]));

            assert_eq!(chosen(&table).as_deref(), Some(name));
            assert_eq!(table.skip_reason(table.get(&id(name)).unwrap()), None);
        }
    }

    #[test]
    fn test_a_priority_rule_cannot_name_our_own_tunnel() {
        let mut adapters = protected_adapters();
        adapters.push(wired("eth0", 100));
        let table = table(adapters, rules(&[("GrouPN Router", prefer(1))]));

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
        assert_eq!(
            table.skip_reason(table.get(&id("GrouPN Router")).unwrap()),
            Some(AdapterSkip::GroupnTunnel)
        );
    }

    #[test]
    fn test_an_automatic_rule_does_not_unprotect_an_adapter_and_never_still_wins() {
        let mut adapters = protected_adapters();
        adapters.push(wired("eth0", 100));
        let mut explicit = rules(&[("docker0", AdapterRule::Automatic)]);
        explicit.set(AdapterRuleEntry::new(
            id("wg-other"),
            AdapterRule::Never,
            None,
        ));
        let table = table(adapters, explicit);

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
        assert_eq!(
            table.skip_reason(table.get(&id("wg-other")).unwrap()),
            Some(AdapterSkip::Never)
        );
    }

    #[test]
    fn test_choose_passes_over_avoided_adapters_and_says_none_when_all_are() {
        let table = table(
            vec![wired("eth0", 100), wired("wlan0", 600)],
            AdapterRules::new(),
        );

        let first = table.choose(&[id("eth0")]).map(|a| a.name.clone());
        let none = table.choose(&[id("eth0"), id("wlan0")]);

        assert_eq!(first.as_deref(), Some("wlan0"));
        assert!(none.is_none());
    }

    #[test]
    fn test_a_missing_metric_ranks_last_among_automatic_adapters() {
        let mut unknown = wired("eth0", 100);
        unknown.metric = None;
        let table = table(vec![unknown, wired("wlan0", 9000)], AdapterRules::new());

        assert_eq!(chosen(&table).as_deref(), Some("wlan0"));
    }

    #[test]
    fn test_a_rule_for_another_profile_changes_nothing() {
        let mut other = AdapterRules::new();
        other.set(AdapterRuleEntry::new(
            id("eth0"),
            AdapterRule::Never,
            Some("work".to_owned()),
        ));
        let table = table(vec![wired("eth0", 100)], other);

        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
        assert!(
            table.status(None, &[]).len() == 1,
            "and shows no absent entry for it"
        );
    }

    #[test]
    fn test_status_lists_the_order_then_the_skipped_then_the_absent_rules() {
        let mut down = wired("aaa", 1);
        down.up = false;
        let adapters = vec![down, wired("wlan0", 600), wired("eth0", 100)];
        let table = table(
            adapters,
            rules(&[
                ("zzz-gone", prefer(1)),
                ("eth0", prefer(2)),
                ("old", AdapterRule::Never),
            ]),
        );

        let status = table.status(Some(&id("eth0")), &[]);

        let names: Vec<&str> = status.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(names, ["eth0", "wlan0", "aaa", "old", "zzz-gone"]);
    }

    #[test]
    fn test_status_marks_the_carrier_and_says_why_each_other_adapter_is_skipped() {
        let mut down = wired("eth1", 50);
        down.up = false;
        let mut no_route = wired("eth2", 50);
        no_route.gateway = None;
        let mut adapters = vec![wired("eth0", 100), wired("wlan0", 600), down, no_route];
        adapters.extend(protected_adapters());
        let table = table(
            adapters,
            rules(&[("wlan0", AdapterRule::Never), ("eth0", prefer(3))]),
        );

        let status = table.status(Some(&id("eth0")), &[]);

        let entry = |name: &str| status.iter().find(|entry| entry.id == id(name)).unwrap();
        assert!(entry("eth0").carries_tunnel && entry("eth0").carries_direct);
        assert_eq!(entry("eth0").rule, prefer(3));
        assert_eq!(entry("eth0").skipped, None);
        assert!(!entry("wlan0").carries_tunnel);
        assert_eq!(entry("wlan0").skipped, Some(AdapterSkip::Never));
        assert!(
            entry("wlan0").usable,
            "never is a rule, not a fault of the adapter"
        );
        assert_eq!(entry("eth1").skipped, Some(AdapterSkip::LinkDown));
        assert!(!entry("eth1").usable);
        assert_eq!(entry("eth2").skipped, Some(AdapterSkip::NoDefaultRoute));
        assert_eq!(entry("tailscale0").skipped, Some(AdapterSkip::Tailscale));
        assert_eq!(
            entry("GrouPN Router").skipped,
            Some(AdapterSkip::GroupnTunnel)
        );
        assert_eq!(entry("wg-other").skipped, Some(AdapterSkip::Vpn));
        assert_eq!(entry("docker0").skipped, Some(AdapterSkip::Virtual));
        assert!(status.iter().filter(|entry| entry.carries_tunnel).count() == 1);
    }

    #[test]
    fn test_status_shows_a_rule_for_an_adapter_that_is_not_present_as_such() {
        let table = table(
            vec![wired("eth0", 100)],
            rules(&[("{GONE}", prefer(1)), ("eth0", AdapterRule::Automatic)]),
        );

        let status = table.status(None, &[]);

        let gone = status
            .iter()
            .find(|entry| entry.id == id("{GONE}"))
            .unwrap();
        assert!(!gone.present && !gone.usable);
        assert_eq!(gone.rule, prefer(1));
        assert_eq!(gone.kind, None);
        assert_eq!(gone.name, "");
        assert_eq!(gone.skipped, None);
        assert_eq!(status.len(), 2);
    }

    #[test]
    fn test_status_says_failing_for_an_adapter_the_exit_did_not_answer_through() {
        let table = table(vec![wired("eth0", 100)], AdapterRules::new());

        let status = table.status(Some(&id("eth0")), &[id("eth0")]);

        assert_eq!(status[0].skipped, Some(AdapterSkip::Failing));
        assert!(status[0].carries_tunnel, "a failing carrier still carries");
    }

    #[test]
    fn test_status_of_a_table_with_no_adapter_and_no_rule_is_empty() {
        assert!(AdapterTable::default().status(None, &[]).is_empty());
    }

    #[test]
    fn test_status_when_no_adapter_is_usable_says_so_for_each_and_carries_nowhere() {
        let mut down = wired("eth0", 100);
        down.up = false;
        let table = table(vec![down], AdapterRules::new());

        let status = table.status(None, &[]);

        assert!(table.choose(&[]).is_none());
        assert_eq!(status.len(), 1);
        assert!(!status[0].usable);
        assert!(!status[0].carries_tunnel && !status[0].carries_direct);
        assert_eq!(status[0].skipped, Some(AdapterSkip::LinkDown));
    }

    fn on_lans(adapter: Adapter, lans: &[&str]) -> Adapter {
        Adapter {
            lans: lans.iter().map(|text| text.parse().unwrap()).collect(),
            ..adapter
        }
    }

    fn lans_of(table: &AdapterTable) -> Vec<String> {
        table.lans().iter().map(LanAddress::to_text).collect()
    }

    #[test]
    fn test_lans_are_those_of_wired_and_wifi_adapters_with_a_link_and_no_never_rule() {
        let mut down = on_lans(wired("eth1", 1), &["192.168.2.10/24"]);
        down.up = false;
        let mut adapters = protected_adapters();
        adapters.extend([
            down,
            on_lans(wired("eth2", 1), &["192.168.3.10/24"]),
            on_lans(adapter("wlan0", AdapterKind::Wireless), &["10.1.2.3/24"]),
            on_lans(adapter("lo", AdapterKind::Loopback), &["10.9.9.9/24"]),
        ]);
        let rules = rules(&[("eth2", AdapterRule::Never), ("docker0", prefer(1))]);

        assert_eq!(lans_of(&table(adapters, rules)), ["10.1.2.3/24"]);
    }

    #[test]
    fn test_lans_past_the_limit_drop_those_without_a_default_route_first() {
        let mut lab = on_lans(wired("eth1", 1), &["172.16.0.5/24"]);
        lab.gateway = None;
        let home = ["192.168.1.10/24", "192.168.1.11/24", "192.168.1.12/24"];
        let adapters = vec![
            lab,
            on_lans(wired("wlan0", 600), &["192.168.1.10/24", "10.1.2.3/24"]),
            on_lans(wired("eth0", 100), &home),
        ];

        let mut kept = table(adapters.clone(), AdapterRules::new());
        assert_eq!(lans_of(&kept), [&home[..], &["10.1.2.3/24"]].concat());

        kept.set_adapters(adapters[..2].to_vec());
        assert_eq!(
            lans_of(&kept),
            ["192.168.1.10/24", "10.1.2.3/24", "172.16.0.5/24"]
        );
    }

    fn os_default_of(table: &AdapterTable) -> Option<String> {
        table.os_default().map(|adapter| adapter.name.clone())
    }

    #[test]
    fn test_the_os_default_is_the_lowest_metric_whatever_the_rules_say() {
        let table = table(
            vec![wired("eth0", 100), wired("wlan0", 600)],
            rules(&[("eth0", AdapterRule::Never), ("wlan0", prefer(1))]),
        );

        assert_eq!(os_default_of(&table).as_deref(), Some("eth0"));
        assert_eq!(chosen(&table).as_deref(), Some("wlan0"));
    }

    #[test]
    fn test_the_os_default_can_be_a_tunnel_that_the_agent_never_chooses() {
        let mut tailscale = adapter("tailscale0", AdapterKind::Tunnel);
        tailscale.ipv4 = vec![Ipv4Addr::new(100, 100, 7, 1)];
        tailscale.metric = Some(1);
        let table = table(vec![tailscale, wired("eth0", 100)], AdapterRules::new());

        assert_eq!(os_default_of(&table).as_deref(), Some("tailscale0"));
        assert_eq!(chosen(&table).as_deref(), Some("eth0"));
    }

    #[test]
    fn test_the_os_default_is_unknown_when_two_adapters_tie_or_none_can_carry_traffic() {
        let tied = table(
            vec![wired("eth0", 100), wired("wlan0", 100)],
            AdapterRules::new(),
        );
        let mut down = wired("eth0", 100);
        down.up = false;
        let none = table(vec![down], AdapterRules::new());

        assert_eq!(os_default_of(&tied), None);
        assert_eq!(os_default_of(&none), None);
        assert_eq!(os_default_of(&AdapterTable::default()), None);
    }

    #[test]
    fn test_the_os_default_skips_an_adapter_that_is_down() {
        let mut down = wired("eth0", 100);
        down.up = false;
        let table = table(vec![down, wired("wlan0", 600)], AdapterRules::new());

        assert_eq!(os_default_of(&table).as_deref(), Some("wlan0"));
    }
}
