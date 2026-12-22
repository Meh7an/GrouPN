//! Decision 9's resolution: which list, if any, a domain or an address falls in, and the lists
//! in the order a first-match engine needs. The more specific entry wins on overlap: a longer
//! domain over its parents, an exact domain over a suffix of the same name, a longer prefix over
//! a shorter one. Domain entries are decided before address entries. The order itself is
//! `shared`'s, so the apps list the rules as the router decides them.
//!
//! Application rules (M3.2) decide before both. They never overlap, so they have a lookup of
//! their own, [`AppMatcher`], and no entry of the other tables. Port rules (v0.3 M2.2) decide
//! after both.
//!
//! An *always* rule may name the hub profile it sends traffic through (v0.3 M2.2). While that
//! hub is not reachable the rule is skipped and the next match decides, so the lookups give every
//! match in order ([`Verdict`]), not the first alone.

use std::{cmp::Reverse, collections::HashMap, net::Ipv4Addr};

pub use shared::most_specific_first;
use shared::{
    AppId, AppPlatform, AppRule, PortRule, ProfileId, Protocol, RoutingRule, RuleEntry,
    RuleListKind, RuleLists,
};

use crate::router::Mode;

/// What a rule that matches a flow says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub list: RuleListKind,
    /// The profile an *always* rule names; `None` is the selected one.
    pub via: Option<ProfileId>,
}

impl From<RuleListKind> for Verdict {
    /// The verdict of a rule on `list` that names no profile.
    fn from(list: RuleListKind) -> Self {
        Self { list, via: None }
    }
}

impl From<RuleEntry<'_>> for Verdict {
    fn from(entry: RuleEntry<'_>) -> Self {
        Self {
            list: entry.list,
            via: entry.via,
        }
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
        self.rules.first().is_some_and(|rule| rule.is_domain())
    }
}

pub(crate) fn runs<'a>(entries: &[RuleEntry<'a>]) -> Vec<Run<'a>> {
    let mut runs: Vec<Run<'a>> = Vec::new();
    for &RuleEntry { rule, list, .. } in entries {
        match runs.last_mut() {
            Some(run) if run.list == list && run.is_domains() == rule.is_domain() => {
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

/// An address entry as a network and prefix length; `None` for any other kind.
pub(crate) fn network(rule: &RoutingRule) -> Option<(Ipv4Addr, u8)> {
    match rule {
        RoutingRule::Ip(address) => Some((*address, 32)),
        RoutingRule::Cidr(network) => Some((network.network(), network.prefix_len())),
        RoutingRule::Domain(_)
        | RoutingRule::DomainSuffix(_)
        | RoutingRule::App(_)
        | RoutingRule::Port(_) => None,
    }
}

/// The application rules, each with its list, in the lists' order.
pub(crate) fn apps(lists: &RuleLists) -> impl Iterator<Item = (&AppRule, RuleListKind)> {
    lists.entries().filter_map(|entry| match entry.rule {
        RoutingRule::App(app) => Some((app, entry.list)),
        _ => None,
    })
}

/// Whether an *always* rule names ports. Its traffic goes to any address, so only a TUN that
/// takes everything sees it.
pub(crate) fn has_always_port(lists: &RuleLists) -> bool {
    lists
        .list(RuleListKind::Always)
        .iter()
        .any(RoutingRule::is_port)
}

/// How many application rules act in `mode`: the *always* ones, which send an application
/// through the VPN whatever the profile says, and in the Internet and Full profiles the *never*
/// ones too, which keep an application out of what the profile sends through it. In `off` and
/// `lan` a *never* rule has nothing to keep direct, except from an *always* port rule.
pub fn active_app_rules(lists: &RuleLists, mode: Mode) -> u32 {
    let never_acts = mode.captures_all() || has_always_port(lists);
    let active = apps(lists)
        .filter(|&(_, list)| list == RuleListKind::Always || never_acts)
        .count();
    u32::try_from(active).unwrap_or(u32::MAX)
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
            RoutingRule::Ip(_)
            | RoutingRule::Cidr(_)
            | RoutingRule::App(_)
            | RoutingRule::Port(_) => None,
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

/// Looks up the rules a name, an address or a port matches, for the agent's router.
#[derive(Debug, Default)]
pub struct Matcher {
    exact: HashMap<String, Verdict>,
    suffix: HashMap<String, Verdict>,
    /// Network, prefix length and verdict, longest prefix first.
    networks: Vec<(u32, u8, Verdict)>,
    /// Ports and verdict, the narrowest range first.
    ports: Vec<(PortRule, Verdict)>,
}

impl Matcher {
    /// Builds the lookup tables for both lists.
    pub fn new(lists: &RuleLists) -> Self {
        Self::from_entries(most_specific_first(lists))
    }

    /// Builds the lookup tables from entries in any order, as a `RouterPlan` carries them.
    pub fn from_entries<'a>(entries: impl IntoIterator<Item = RuleEntry<'a>>) -> Self {
        let mut matcher = Self::default();
        for entry in entries {
            matcher.insert(entry);
        }
        matcher
            .networks
            .sort_by_key(|&(_, prefix, _)| Reverse(prefix));
        matcher.ports.sort_by_key(|(ports, _)| ports.width());
        matcher
    }

    fn insert(&mut self, entry: RuleEntry<'_>) {
        let verdict = Verdict::from(entry);
        match entry.rule {
            RoutingRule::Domain(name) => {
                self.exact.insert(name.as_str().to_owned(), verdict);
            }
            RoutingRule::DomainSuffix(name) => {
                self.suffix.insert(name.as_str().to_owned(), verdict);
            }
            rule @ (RoutingRule::Ip(_) | RoutingRule::Cidr(_)) => {
                if let Some((network, prefix)) = network(rule) {
                    self.networks.push((u32::from(network), prefix, verdict));
                }
            }
            RoutingRule::Port(ports) => self.ports.push((*ports, verdict)),
            RoutingRule::App(_) => {}
        }
    }

    /// Returns the list a name falls in. `name` may carry a trailing dot and any case.
    pub fn domain(&self, name: &str) -> Option<RuleListKind> {
        self.domain_verdicts(name)
            .first()
            .map(|verdict| verdict.list)
    }

    /// Returns the list an address falls in.
    pub fn ip(&self, address: Ipv4Addr) -> Option<RuleListKind> {
        self.ip_verdicts(address).next().map(|verdict| verdict.list)
    }

    /// Every rule a name matches, most specific first. `name` may carry a trailing dot and any
    /// case.
    pub fn domain_verdicts(&self, name: &str) -> Vec<Verdict> {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        let mut verdicts: Vec<Verdict> = self.exact.get(&name).copied().into_iter().collect();
        let mut rest = Some(name.as_str());
        while let Some(suffix) = rest {
            verdicts.extend(self.suffix.get(suffix));
            rest = suffix.split_once('.').map(|(_, parent)| parent);
        }
        verdicts
    }

    /// Every rule an address matches, most specific first.
    pub fn ip_verdicts(&self, address: Ipv4Addr) -> impl Iterator<Item = Verdict> {
        let address = u32::from(address);
        self.networks
            .iter()
            .filter(move |&&(network, prefix, _)| address & mask(prefix) == network)
            .map(|&(_, _, verdict)| verdict)
    }

    /// Every rule a port matches, the narrowest range first.
    pub fn port_verdicts(&self, protocol: Protocol, port: u16) -> impl Iterator<Item = Verdict> {
        self.ports
            .iter()
            .filter(move |(ports, _)| ports.holds(protocol, port))
            .map(|&(_, verdict)| verdict)
    }
}

/// Looks up which list an application falls in, for the agent's router. Applications are
/// compared as `platform` compares them: see [`AppId::match_key`].
#[derive(Debug)]
pub struct AppMatcher {
    platform: AppPlatform,
    verdicts: HashMap<String, Verdict>,
}

impl AppMatcher {
    /// Builds the lookup from entries in any order, as a `RouterPlan` carries them. Where two
    /// rules name the same application on `platform`, which only a case-insensitive OS lets two
    /// spellings do, the *never* rule decides, else the first.
    pub fn from_entries<'a>(
        platform: AppPlatform,
        entries: impl IntoIterator<Item = RuleEntry<'a>>,
    ) -> Self {
        let mut verdicts: HashMap<String, Verdict> = HashMap::new();
        for entry in entries {
            let RoutingRule::App(app) = entry.rule else {
                continue;
            };
            let verdict = Verdict::from(entry);
            let key = app.id().match_key(platform).into_owned();
            let held = verdicts.entry(key).or_insert(verdict);
            if verdict.list == RuleListKind::Never {
                *held = verdict;
            }
        }
        Self { platform, verdicts }
    }

    /// Whether no application has a rule.
    pub fn is_empty(&self) -> bool {
        self.verdicts.is_empty()
    }

    /// Returns the list an application falls in.
    pub fn list(&self, app: &AppId) -> Option<RuleListKind> {
        self.verdict(app).map(|verdict| verdict.list)
    }

    /// Returns what an application's rule says.
    pub fn verdict(&self, app: &AppId) -> Option<Verdict> {
        self.verdicts
            .get(app.match_key(self.platform).as_ref())
            .copied()
    }

    /// Returns the one of `names`, all of them names of the same application, that has a rule: a
    /// *never* one before an *always* one, and the earlier of two on the same list. `None` when
    /// no name has a rule.
    pub fn claim<'a>(&self, names: impl IntoIterator<Item = &'a AppId>) -> Option<&'a AppId> {
        let mut always = None;
        for name in names {
            match self.list(name) {
                Some(RuleListKind::Never) => return Some(name),
                Some(RuleListKind::Always) => {
                    always.get_or_insert(name);
                }
                None => {}
            }
        }
        always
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
            entries.iter().find_map(|entry| match entry.rule {
                RoutingRule::Domain(domain) => (domain.as_str() == name).then_some(entry.list),
                RoutingRule::DomainSuffix(domain) => {
                    let domain = domain.as_str();
                    let hit = name == domain || name.ends_with(&format!(".{domain}"));
                    hit.then_some(entry.list)
                }
                RoutingRule::Ip(_)
                | RoutingRule::Cidr(_)
                | RoutingRule::App(_)
                | RoutingRule::Port(_) => None,
            })
        });
        by_name.or_else(|| {
            entries.iter().find_map(|entry| {
                let (network, prefix) = network(entry.rule)?;
                (u32::from(address) & mask(prefix) == u32::from(network)).then_some(entry.list)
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

    fn app(text: &str) -> AppId {
        text.parse().unwrap()
    }

    fn app_lists(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, ids) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for id in ids {
                let rule = RoutingRule::App(AppRule::new(app(id)));
                lists.add(kind, rule).unwrap();
            }
        }
        lists
    }

    fn app_matcher(platform: AppPlatform, lists: &RuleLists) -> AppMatcher {
        AppMatcher::from_entries(platform, most_specific_first(lists))
    }

    #[test]
    fn test_app_matcher_finds_the_list_of_each_application() {
        let lists = app_lists(&["/usr/bin/a"], &["/usr/bin/b"]);
        let matcher = app_matcher(AppPlatform::Linux, &lists);

        assert_eq!(matcher.list(&app("/usr/bin/a")), Some(RuleListKind::Always));
        assert_eq!(matcher.list(&app("/usr/bin/b")), Some(RuleListKind::Never));
        assert_eq!(matcher.list(&app("/usr/bin/c")), None);
        assert_eq!(matcher.list(&app("/usr/bin/A")), None);
        assert!(!matcher.is_empty());
    }

    #[test]
    fn test_app_matcher_ignores_domains_addresses_and_ports() {
        let lists = lists(
            &[
                ("example.com", SUFFIX),
                ("203.0.113.0/24", SUFFIX),
                ("tcp/443", SUFFIX),
            ],
            &[],
        );

        let matcher = app_matcher(AppPlatform::Linux, &lists);

        assert!(matcher.is_empty());
        assert_eq!(active_app_rules(&lists, Mode::Full), 0);
    }

    fn hub(byte: u8) -> ProfileId {
        ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([byte; 32]))
    }

    fn via(profile: ProfileId) -> Verdict {
        Verdict {
            list: RuleListKind::Always,
            via: Some(profile),
        }
    }

    /// Makes the *always* rule `value` go through `profile`.
    fn send(lists: &mut RuleLists, (value, kind): (&str, DomainMatch), profile: ProfileId) {
        let rule = RoutingRule::parse(value, kind).unwrap();
        assert!(lists.set_via(&rule, Some(profile)));
    }

    #[test]
    fn test_app_matcher_gives_the_profile_a_rule_names() {
        let mut lists = app_lists(&["/usr/bin/a", "/usr/bin/b"], &[]);
        send(&mut lists, ("app:/usr/bin/a", EXACT), hub(7));

        let matcher = app_matcher(AppPlatform::Linux, &lists);

        assert_eq!(matcher.verdict(&app("/usr/bin/a")), Some(via(hub(7))));
        assert_eq!(
            matcher.verdict(&app("/usr/bin/b")),
            Some(RuleListKind::Always.into())
        );
    }

    #[test]
    fn test_verdicts_give_every_match_most_specific_first() {
        let mut lists = lists(
            &[
                ("example.com", SUFFIX),
                ("cdn.example.com", EXACT),
                ("203.0.113.7", SUFFIX),
                ("tcp/1-1000", SUFFIX),
                ("tcp/443", SUFFIX),
            ],
            &[("cdn.example.com", SUFFIX), ("203.0.113.0/24", SUFFIX)],
        );
        send(&mut lists, ("cdn.example.com", EXACT), hub(7));
        send(&mut lists, ("203.0.113.7", SUFFIX), hub(8));
        send(&mut lists, ("tcp/443", SUFFIX), hub(9));
        let matcher = Matcher::new(&lists);
        let always = Verdict::from(RuleListKind::Always);
        let never = Verdict::from(RuleListKind::Never);

        assert_eq!(
            matcher.domain_verdicts("CDN.example.com."),
            [via(hub(7)), never, always]
        );
        let by_address: Vec<Verdict> = matcher.ip_verdicts(Ipv4Addr::new(203, 0, 113, 7)).collect();
        assert_eq!(by_address, [via(hub(8)), never]);
        let by_port =
            |protocol, port| -> Vec<Verdict> { matcher.port_verdicts(protocol, port).collect() };
        assert_eq!(by_port(Protocol::Tcp, 443), [via(hub(9)), always]);
        assert_eq!(by_port(Protocol::Tcp, 80), [always]);
        assert_eq!(by_port(Protocol::Udp, 443), []);
    }

    #[test]
    fn test_app_matcher_on_windows_ignores_case_and_separators() {
        let lists = app_lists(&[r"C:\Apps\Foo.exe"], &["bar.exe"]);
        let matcher = app_matcher(AppPlatform::Windows, &lists);

        assert_eq!(
            matcher.list(&app("c:/apps/FOO.EXE")),
            Some(RuleListKind::Always)
        );
        assert_eq!(matcher.list(&app("BAR.exe")), Some(RuleListKind::Never));
        assert_eq!(matcher.list(&app(r"C:\Apps\Other.exe")), None);
    }

    #[test]
    fn test_app_matcher_on_unix_is_exact_for_the_same_rules() {
        let lists = app_lists(&[r"C:\Apps\Foo.exe"], &["bar.exe"]);

        for platform in [AppPlatform::Linux, AppPlatform::MacOs] {
            let matcher = app_matcher(platform, &lists);

            assert_eq!(matcher.list(&app(r"c:\apps\foo.exe")), None);
            assert_eq!(matcher.list(&app("BAR.exe")), None);
            assert_eq!(matcher.list(&app("bar.exe")), Some(RuleListKind::Never));
        }
    }

    #[test]
    fn test_app_matcher_never_decides_when_two_spellings_meet_on_windows() {
        let lists = app_lists(&["Foo.exe"], &["foo.EXE"]);

        let windows = app_matcher(AppPlatform::Windows, &lists);
        let linux = app_matcher(AppPlatform::Linux, &lists);

        assert_eq!(windows.list(&app("FOO.exe")), Some(RuleListKind::Never));
        assert_eq!(linux.list(&app("Foo.exe")), Some(RuleListKind::Always));
        assert_eq!(linux.list(&app("foo.EXE")), Some(RuleListKind::Never));
    }

    #[test]
    fn test_app_matcher_claims_the_name_that_has_a_rule_and_never_wins() {
        let lists = app_lists(
            &["org.foo.app", "/Apps/Foo.app"],
            &["/Apps/Foo.app/Contents/M/foo"],
        );
        let matcher = app_matcher(AppPlatform::MacOs, &lists);
        let names = [
            app("/Apps/Foo.app"),
            app("org.foo.app"),
            app("/Apps/Foo.app/Contents/M/foo"),
        ];

        assert_eq!(matcher.claim(&names), Some(&names[2]));
        assert_eq!(matcher.claim(&names[..2]), Some(&names[0]));
        assert_eq!(matcher.claim(&names[1..2]), Some(&names[1]));
        assert_eq!(matcher.claim(&[app("org.other.app")]), None);
        assert_eq!(matcher.claim([]), None);
    }

    #[test]
    fn test_active_app_rules_count_the_never_ones_only_where_the_tun_takes_everything() {
        let lists = app_lists(&["/usr/bin/a", "/usr/bin/b"], &["/usr/bin/c"]);

        assert_eq!(active_app_rules(&lists, Mode::Off), 2);
        assert_eq!(active_app_rules(&lists, Mode::Lan), 2);
        assert_eq!(active_app_rules(&lists, Mode::Internet), 3);
        assert_eq!(active_app_rules(&lists, Mode::Full), 3);
        assert_eq!(active_app_rules(&RuleLists::new(), Mode::Full), 0);
    }

    #[test]
    fn test_active_app_rules_count_the_never_ones_beside_an_always_port_rule() {
        let mut lists = app_lists(&[], &["/usr/bin/c"]);
        assert_eq!(active_app_rules(&lists, Mode::Off), 0);
        let ports = RoutingRule::parse("tcp/443", EXACT).unwrap();
        lists.add(RuleListKind::Always, ports).unwrap();

        assert_eq!(active_app_rules(&lists, Mode::Off), 1);
    }

    #[test]
    fn test_other_tables_leave_application_rules_out() {
        let mut lists = lists(&[("example.com", SUFFIX)], &[("203.0.113.7", SUFFIX)]);
        let rule = RoutingRule::App(AppRule::new(app("/usr/bin/a")));
        lists.add(RuleListKind::Always, rule).unwrap();

        assert_eq!(domain_names(&lists, RuleListKind::Always), ["example.com"]);
        assert_eq!(networks(&lists, RuleListKind::Always), []);
        let matcher = Matcher::new(&lists);
        assert_eq!(matcher.domain("example.com"), Some(RuleListKind::Always));
        assert_eq!(
            matcher.ip(Ipv4Addr::new(203, 0, 113, 7)),
            Some(RuleListKind::Never)
        );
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
