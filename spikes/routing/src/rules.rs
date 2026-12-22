//! Decision 9's lookup: which list, if any, a domain or an address falls in. The more specific
//! entry wins on overlap: a longer domain over its parents, an exact domain over a suffix of the
//! same name, a longer prefix over a shorter one.

use std::{collections::HashMap, net::Ipv4Addr};

use shared::{RoutingRule, RuleListKind, RuleLists};

#[derive(Debug, Default)]
pub struct Matcher {
    exact: HashMap<String, RuleListKind>,
    suffix: HashMap<String, RuleListKind>,
    /// Network, prefix length and list, longest prefix first.
    networks: Vec<(u32, u8, RuleListKind)>,
}

impl Matcher {
    pub fn new(lists: &RuleLists) -> Self {
        let mut matcher = Self::default();
        for kind in [RuleListKind::Always, RuleListKind::Never] {
            for rule in lists.list(kind) {
                matcher.insert(rule, kind);
            }
        }
        matcher
            .networks
            .sort_by_key(|&(_, prefix, _)| std::cmp::Reverse(prefix));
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
            RoutingRule::Ip(address) => self.networks.push((u32::from(*address), 32, kind)),
            RoutingRule::Cidr(network) => {
                self.networks
                    .push((u32::from(network.network()), network.prefix_len(), kind))
            }
            RoutingRule::App(_) | RoutingRule::Port(_) => {}
        }
    }

    /// The list a name falls in. `name` may carry a trailing dot and any case.
    pub fn domain(&self, name: &str) -> Option<RuleListKind> {
        let name = normalize(name);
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

    pub fn ip(&self, address: Ipv4Addr) -> Option<RuleListKind> {
        let address = u32::from(address);
        self.networks
            .iter()
            .find(|&&(network, prefix, _)| address & mask(prefix) == network)
            .map(|&(_, _, kind)| kind)
    }

    /// One list's addresses and ranges, as routes take them.
    pub fn networks(&self, kind: RuleListKind) -> Vec<(Ipv4Addr, u8)> {
        self.networks
            .iter()
            .filter(|&&(_, _, entry)| entry == kind)
            .map(|&(network, prefix, _)| (Ipv4Addr::from(network), prefix))
            .collect()
    }

    /// One list's domains, both kinds; each is a name whose queries must reach the agent.
    pub fn domains(&self, kind: RuleListKind) -> Vec<String> {
        let mut names: Vec<String> = self
            .exact
            .iter()
            .chain(&self.suffix)
            .filter(|&(_, &entry)| entry == kind)
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

pub fn normalize(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use shared::DomainMatch;

    use super::*;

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

    const SUFFIX: DomainMatch = DomainMatch::WithSubdomains;
    const EXACT: DomainMatch = DomainMatch::Exact;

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
    fn test_networks_and_domains_list_one_kind() {
        let matcher = Matcher::new(&lists(
            &[
                ("203.0.113.7", SUFFIX),
                ("b.example", SUFFIX),
                ("a.example", EXACT),
            ],
            &[("198.51.100.0/24", SUFFIX), ("c.example", SUFFIX)],
        ));

        assert_eq!(
            matcher.networks(RuleListKind::Always),
            vec![(Ipv4Addr::new(203, 0, 113, 7), 32)]
        );
        assert_eq!(
            matcher.domains(RuleListKind::Always),
            vec!["a.example", "b.example"]
        );
        assert_eq!(matcher.domains(RuleListKind::Never), vec!["c.example"]);
    }
}
