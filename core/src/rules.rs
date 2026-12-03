//! Decision 9's resolution: which list, if any, a domain or an address falls in, and the lists
//! in the order a first-match engine needs. The more specific entry wins on overlap: a longer
//! domain over its parents, an exact domain over a suffix of the same name, a longer prefix over
//! a shorter one. Domain entries are decided before address entries.

use std::{cmp::Reverse, collections::HashMap, net::Ipv4Addr};

use shared::{RoutingRule, RuleListKind, RuleLists};

/// Every entry of both lists with its list, most specific first: domains by label count, an
/// exact entry before a suffix entry of the same length, then addresses by prefix length.
/// Entries of equal rank keep the lists' order.
pub fn most_specific_first(lists: &RuleLists) -> Vec<(&RoutingRule, RuleListKind)> {
    let mut entries: Vec<_> = [RuleListKind::Always, RuleListKind::Never]
        .into_iter()
        .flat_map(|kind| lists.list(kind).iter().map(move |rule| (rule, kind)))
        .collect();
    entries.sort_by_key(|(rule, _)| rank(rule));
    entries
}

fn rank(rule: &RoutingRule) -> (bool, Reverse<usize>) {
    let labels = |name: &shared::DomainName| name.as_str().split('.').count();
    match rule {
        RoutingRule::Domain(name) => (false, Reverse(labels(name) * 2 + 1)),
        RoutingRule::DomainSuffix(name) => (false, Reverse(labels(name) * 2)),
        RoutingRule::Ip(_) => (true, Reverse(32)),
        RoutingRule::Cidr(network) => (true, Reverse(usize::from(network.prefix_len()))),
    }
}

/// Consecutive entries of one list and one kind (domains or addresses), which a first-match
/// engine can take as a single rule.
#[derive(Debug)]
pub(crate) struct Run<'a> {
    pub list: RuleListKind,
    pub rules: Vec<&'a RoutingRule>,
}

impl Run<'_> {
    pub fn is_domains(&self) -> bool {
        self.rules.first().is_some_and(|rule| is_domain(rule))
    }
}

pub(crate) fn runs<'a>(entries: &[(&'a RoutingRule, RuleListKind)]) -> Vec<Run<'a>> {
    let mut runs: Vec<Run<'a>> = Vec::new();
    for &(rule, list) in entries {
        match runs.last_mut() {
            Some(run) if run.list == list && run.is_domains() == is_domain(rule) => {
                run.rules.push(rule)
            }
            _ => runs.push(Run {
                list,
                rules: vec![rule],
            }),
        }
    }
    runs
}

pub(crate) fn is_domain(rule: &RoutingRule) -> bool {
    matches!(rule, RoutingRule::Domain(_) | RoutingRule::DomainSuffix(_))
}

/// An address entry as a network and prefix length; `None` for a domain.
pub(crate) fn network(rule: &RoutingRule) -> Option<(Ipv4Addr, u8)> {
    match rule {
        RoutingRule::Ip(address) => Some((*address, 32)),
        RoutingRule::Cidr(network) => Some((network.network(), network.prefix_len())),
        RoutingRule::Domain(_) | RoutingRule::DomainSuffix(_) => None,
    }
}

pub(crate) fn cidr_text((address, prefix): (Ipv4Addr, u8)) -> String {
    format!("{address}/{prefix}")
}

/// One list's address entries, in the lists' order.
pub(crate) fn networks(lists: &RuleLists, kind: RuleListKind) -> Vec<(Ipv4Addr, u8)> {
    lists.list(kind).iter().filter_map(network).collect()
}

/// The *never* address entries that can leave the capture entirely: those holding no *always*
/// entry, which must still be captured to go through the VPN.
pub(crate) fn excludable_never_networks(lists: &RuleLists) -> Vec<(Ipv4Addr, u8)> {
    let always = networks(lists, RuleListKind::Always);
    networks(lists, RuleListKind::Never)
        .into_iter()
        .filter(|&never| !always.iter().any(|&inner| holds(never, inner)))
        .collect()
}

/// One list's domain entries as names, exact and suffix alike, in the lists' order.
pub(crate) fn domain_names(lists: &RuleLists, kind: RuleListKind) -> Vec<String> {
    lists
        .list(kind)
        .iter()
        .filter_map(|rule| match rule {
            RoutingRule::Domain(name) | RoutingRule::DomainSuffix(name) => {
                Some(name.as_str().to_owned())
            }
            RoutingRule::Ip(_) | RoutingRule::Cidr(_) => None,
        })
        .collect()
}

/// Whether the network `outer` holds all of `inner`.
pub(crate) fn holds(outer: (Ipv4Addr, u8), inner: (Ipv4Addr, u8)) -> bool {
    inner.1 >= outer.1 && u32::from(inner.0) & mask(outer.1) == u32::from(outer.0)
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

/// Looks up which list a name or an address falls in, for the agent's router.
#[derive(Debug, Default)]
pub struct Matcher {
    exact: HashMap<String, RuleListKind>,
    suffix: HashMap<String, RuleListKind>,
    /// Network, prefix length and list, longest prefix first.
    networks: Vec<(u32, u8, RuleListKind)>,
}

impl Matcher {
    /// Builds the lookup tables for both lists.
    pub fn new(lists: &RuleLists) -> Self {
        Self::from_entries(most_specific_first(lists))
    }

    /// Builds the lookup tables from entries in any order, as a `RouterPlan` carries them.
    pub fn from_entries<'a>(
        entries: impl IntoIterator<Item = (&'a RoutingRule, RuleListKind)>,
    ) -> Self {
        let mut matcher = Self::default();
        for (rule, kind) in entries {
            matcher.insert(rule, kind);
        }
        matcher
            .networks
            .sort_by_key(|&(_, prefix, _)| Reverse(prefix));
        matcher
    }

    fn insert(&mut self, rule: &RoutingRule, kind: RuleListKind) {
        match rule {
            RoutingRule::Domain(name) => {
                self.exact.insert(name.as_str().to_owned(), kind);
            }
            RoutingRule::DomainSuffix(name) => {
                self.suffix.insert(name.as_str().to_owned(), kind);
            }
            RoutingRule::Ip(_) | RoutingRule::Cidr(_) => {
                if let Some((network, prefix)) = network(rule) {
                    self.networks.push((u32::from(network), prefix, kind));
                }
            }
        }
    }

    /// Returns the list a name falls in. `name` may carry a trailing dot and any case.
    pub fn domain(&self, name: &str) -> Option<RuleListKind> {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        if let Some(&kind) = self.exact.get(&name) {
            return Some(kind);
        }
        let mut rest = name.as_str();
        loop {
            if let Some(&kind) = self.suffix.get(rest) {
                return Some(kind);
            }
            rest = rest.split_once('.')?.1;
        }
    }

    /// Returns the list an address falls in.
    pub fn ip(&self, address: Ipv4Addr) -> Option<RuleListKind> {
        let address = u32::from(address);
        self.networks
            .iter()
            .find(|&&(network, prefix, _)| address & mask(prefix) == network)
            .map(|&(_, _, kind)| kind)
    }
}

#[cfg(test)]
mod tests {
    use shared::DomainMatch;

    use super::*;

    const SUFFIX: DomainMatch = DomainMatch::WithSubdomains;
    const EXACT: DomainMatch = DomainMatch::Exact;

    fn lists(always: &[(&str, DomainMatch)], never: &[(&str, DomainMatch)]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, entries) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for &(value, domain_match) in entries {
                lists
                    .add(kind, RoutingRule::parse(value, domain_match).unwrap())
                    .unwrap();
            }
        }
        lists
    }

    /// What a first-match engine decides when it walks `most_specific_first`.
    fn first_match(
        lists: &RuleLists,
        name: Option<&str>,
        address: Ipv4Addr,
    ) -> Option<RuleListKind> {
        let entries = most_specific_first(lists);
        let by_name = name.and_then(|name| {
            entries.iter().find_map(|&(rule, kind)| match rule {
                RoutingRule::Domain(entry) => (entry.as_str() == name).then_some(kind),
                RoutingRule::DomainSuffix(entry) => {
                    let entry = entry.as_str();
                    let hit = name == entry || name.ends_with(&format!(".{entry}"));
                    hit.then_some(kind)
                }
                RoutingRule::Ip(_) | RoutingRule::Cidr(_) => None,
            })
        });
        by_name.or_else(|| {
            entries.iter().find_map(|&(rule, kind)| {
                let (network, prefix) = network(rule)?;
                (u32::from(address) & mask(prefix) == u32::from(network)).then_some(kind)
            })
        })
    }

    fn matcher_verdict(
        lists: &RuleLists,
        name: Option<&str>,
        address: Ipv4Addr,
    ) -> Option<RuleListKind> {
        let matcher = Matcher::new(lists);
        name.and_then(|name| matcher.domain(name))
            .or_else(|| matcher.ip(address))
    }

    #[test]
    fn test_domain_suffix_matches_name_and_subdomains_only() {
        let matcher = Matcher::new(&lists(&[("example.com", SUFFIX)], &[]));

        assert_eq!(matcher.domain("example.com"), Some(RuleListKind::Always));
        assert_eq!(
            matcher.domain("a.b.Example.COM."),
            Some(RuleListKind::Always)
        );
        assert_eq!(matcher.domain("notexample.com"), None);
        assert_eq!(matcher.domain("com"), None);
    }

    #[test]
    fn test_domain_exact_skips_subdomains() {
        let matcher = Matcher::new(&lists(&[("example.com", EXACT)], &[]));

        assert_eq!(matcher.domain("example.com"), Some(RuleListKind::Always));
        assert_eq!(matcher.domain("www.example.com"), None);
    }

    #[test]
    fn test_domain_longer_entry_wins() {
        let matcher = Matcher::new(&lists(
            &[("example.com", SUFFIX)],
            &[("cdn.example.com", SUFFIX)],
        ));

        assert_eq!(
            matcher.domain("x.cdn.example.com"),
            Some(RuleListKind::Never)
        );
        assert_eq!(
            matcher.domain("www.example.com"),
            Some(RuleListKind::Always)
        );
    }

    #[test]
    fn test_domain_exact_beats_suffix_of_same_name() {
        let matcher = Matcher::new(&lists(
            &[("example.com", SUFFIX)],
            &[("example.com", EXACT)],
        ));

        assert_eq!(matcher.domain("example.com"), Some(RuleListKind::Never));
        assert_eq!(
            matcher.domain("www.example.com"),
            Some(RuleListKind::Always)
        );
    }

    #[test]
    fn test_ip_longest_prefix_wins() {
        let matcher = Matcher::new(&lists(
            &[("203.0.113.0/24", SUFFIX)],
            &[("203.0.113.7", SUFFIX), ("203.0.112.0/23", SUFFIX)],
        ));

        assert_eq!(
            matcher.ip(Ipv4Addr::new(203, 0, 113, 7)),
            Some(RuleListKind::Never)
        );
        assert_eq!(
            matcher.ip(Ipv4Addr::new(203, 0, 113, 8)),
            Some(RuleListKind::Always)
        );
        assert_eq!(
            matcher.ip(Ipv4Addr::new(203, 0, 112, 1)),
            Some(RuleListKind::Never)
        );
        assert_eq!(matcher.ip(Ipv4Addr::new(198, 51, 100, 1)), None);
    }

    #[test]
    fn test_most_specific_first_orders_domains_then_addresses() {
        let lists = lists(
            &[
                ("example.com", SUFFIX),
                ("203.0.113.0/24", SUFFIX),
                ("api.service.test", EXACT),
            ],
            &[
                ("203.0.113.7", SUFFIX),
                ("cdn.example.com", SUFFIX),
                ("example.com", EXACT),
            ],
        );

        let order: Vec<String> = most_specific_first(&lists)
            .into_iter()
            .map(|(rule, kind)| format!("{kind:?} {rule}"))
            .collect();

        assert_eq!(
            order,
            [
                "Always api.service.test",
                "Never cdn.example.com",
                "Never example.com",
                "Always example.com",
                "Never 203.0.113.7",
                "Always 203.0.113.0/24",
            ]
        );
    }

    #[test]
    fn test_runs_merge_neighbours_of_one_list_and_kind() {
        let lists = lists(
            &[
                ("a.example", SUFFIX),
                ("b.example", EXACT),
                ("198.51.100.0/24", SUFFIX),
            ],
            &[("c.d.example", SUFFIX), ("203.0.113.0/24", SUFFIX)],
        );
        let entries = most_specific_first(&lists);

        let shape: Vec<(RuleListKind, bool, usize)> = runs(&entries)
            .iter()
            .map(|run| (run.list, run.is_domains(), run.rules.len()))
            .collect();

        assert_eq!(
            shape,
            [
                (RuleListKind::Never, true, 1),
                (RuleListKind::Always, true, 2),
                (RuleListKind::Always, false, 1),
                (RuleListKind::Never, false, 1),
            ]
        );
    }

    #[test]
    fn test_first_match_order_agrees_with_matcher() {
        let lists = lists(
            &[
                ("example.com", SUFFIX),
                ("deep.cdn.example.com", EXACT),
                ("203.0.113.0/24", SUFFIX),
                ("10.9.0.0/16", SUFFIX),
            ],
            &[
                ("cdn.example.com", SUFFIX),
                ("example.com", EXACT),
                ("203.0.113.7", SUFFIX),
                ("10.0.0.0/8", SUFFIX),
            ],
        );
        let names = [
            None,
            Some("example.com"),
            Some("www.example.com"),
            Some("cdn.example.com"),
            Some("x.cdn.example.com"),
            Some("deep.cdn.example.com"),
            Some("x.deep.cdn.example.com"),
            Some("other.test"),
        ];
        let addresses = [
            Ipv4Addr::new(203, 0, 113, 7),
            Ipv4Addr::new(203, 0, 113, 8),
            Ipv4Addr::new(10, 9, 1, 1),
            Ipv4Addr::new(10, 1, 1, 1),
            Ipv4Addr::new(198, 51, 100, 1),
        ];

        for name in names {
            for address in addresses {
                assert_eq!(
                    first_match(&lists, name, address),
                    matcher_verdict(&lists, name, address),
                    "{name:?} {address}"
                );
            }
        }
    }

    #[test]
    fn test_excludable_never_networks_keep_ones_holding_always_entries() {
        let lists = lists(
            &[("10.9.0.0/16", SUFFIX)],
            &[("10.0.0.0/8", SUFFIX), ("203.0.113.7", SUFFIX)],
        );

        assert_eq!(
            excludable_never_networks(&lists),
            [(Ipv4Addr::new(203, 0, 113, 7), 32)]
        );
    }
}
