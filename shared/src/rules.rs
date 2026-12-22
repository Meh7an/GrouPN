//! Routing rules (decision 9): per-device *always via VPN* and *never via VPN* lists.
//!
//! This module checks entries, keeps the lists consistent, and orders them the way the router
//! decides, which the apps show too. Matching names and addresses against that order and
//! rendering rules into sing-box configs belong to `core` (M2.1).
//!
//! An application rule (M3.2) is a rule of the same lists, written `app:` before the
//! application's identifier, such as `app:/usr/bin/firefox`. A domain never holds a colon, so the
//! prefix is unambiguous. Application rules decide before every domain and address rule.
//!
//! A port rule (v0.3 M2.2, [`PortRule`]) decides after them, as the broadest kind.
//!
//! An *always* rule may name the hub profile its traffic goes through ([`RuleLists::via`]); one
//! that names none goes through the selected profile. The profile is no part of what a rule is:
//! one target is in one list once, whichever profile it names. A *never* rule goes direct, so it
//! names none.

use std::{cmp::Reverse, collections::HashMap, fmt, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::{
    app::AppRule,
    error::ValidationError,
    hub_profile::ProfileId,
    net::{DomainName, Ipv4Network, looks_like_ipv4},
    port_rule::PortRule,
    rules_saved::SavedRules,
};

/// What an application rule's value starts with.
pub const APP_RULE_PREFIX: &str = "app:";

/// One routing rule. Each kind matches one sing-box rule field.
///
/// A range is never `/32` (that is stored as an address, so both spellings are the same rule)
/// and never `/0`. Only IPv4 is accepted, as the method is IPv4-only.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", try_from = "UncheckedRule")]
pub enum RoutingRule {
    /// This domain only (sing-box `domain`).
    Domain(DomainName),
    /// This domain and its subdomains (sing-box `domain_suffix`).
    DomainSuffix(DomainName),
    /// One IPv4 address (sing-box `ip_cidr` with `/32`).
    Ip(Ipv4Addr),
    /// An IPv4 range (sing-box `ip_cidr`).
    Cidr(Ipv4Network),
    /// Every flow of one application.
    App(AppRule),
    /// Every flow to a port of a public destination.
    Port(PortRule),
}

/// How a domain rule matches, as the add form's Match choice sets it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainMatch {
    /// This domain and its subdomains: the default.
    #[default]
    WithSubdomains,
    /// This domain only.
    Exact,
}

impl RoutingRule {
    /// Parses one value as the add form takes it: an IPv4 address (`203.0.113.7`), an IPv4
    /// range (`203.0.113.0/24`), an application (`app:/usr/bin/firefox`), a port or a range of
    /// ports (`tcp/443`, `udp/50000-65535`) or a domain. `domain_match` applies to domains only.
    ///
    /// # Errors
    /// [`ValidationError::Address`] for a malformed address or range (such as `300.1.1.1`),
    /// [`ValidationError::HostBitsSet`], [`ValidationError::ZeroPrefix`],
    /// [`ValidationError::AppId`], [`ValidationError::Ports`], or [`ValidationError::Domain`].
    pub fn parse(input: &str, domain_match: DomainMatch) -> Result<Self, ValidationError> {
        if let Some(app) = input.strip_prefix(APP_RULE_PREFIX) {
            return Ok(Self::App(AppRule::new(app.parse()?)));
        }
        if PortRule::is_written(input) {
            return input.parse().map(Self::Port);
        }
        if input.contains('/') {
            return input.parse::<Ipv4Network>().and_then(Self::from_network);
        }
        if looks_like_ipv4(input) {
            return input
                .parse()
                .map(Self::Ip)
                .map_err(|_| ValidationError::Address {
                    input: input.to_owned(),
                });
        }
        let name = input.parse()?;
        Ok(match domain_match {
            DomainMatch::WithSubdomains => Self::DomainSuffix(name),
            DomainMatch::Exact => Self::Domain(name),
        })
    }

    /// Whether the rule names a domain rather than addresses.
    pub fn is_domain(&self) -> bool {
        matches!(self, Self::Domain(_) | Self::DomainSuffix(_))
    }

    /// Whether the rule names an application.
    pub fn is_app(&self) -> bool {
        matches!(self, Self::App(_))
    }

    /// Whether the rule names ports.
    pub fn is_port(&self) -> bool {
        matches!(self, Self::Port(_))
    }

    /// Where the rule's kind stands in the order of decision, the first being 0: applications,
    /// domains, addresses, then ports.
    const fn rank(&self) -> u8 {
        match self {
            Self::App(_) => 0,
            Self::Domain(_) | Self::DomainSuffix(_) => 1,
            Self::Ip(_) | Self::Cidr(_) => 2,
            Self::Port(_) => 3,
        }
    }

    /// How specific the rule is among rules of its kind: domains, addresses or ports; where two
    /// overlap, the more specific wins. A domain counts its labels twice, plus one when exact;
    /// an address counts its prefix length; ports count the ports left out. Applications never
    /// overlap, so they count zero.
    pub fn specificity(&self) -> usize {
        let labels = |name: &DomainName| name.as_str().split('.').count();
        match self {
            Self::Domain(name) => labels(name) * 2 + 1,
            Self::DomainSuffix(name) => labels(name) * 2,
            Self::Ip(_) => 32,
            Self::Cidr(network) => usize::from(network.prefix_len()),
            Self::App(_) => 0,
            Self::Port(ports) => usize::from(u16::MAX) - ports.width(),
        }
    }

    /// Turns a network into a rule: `/32` becomes an address, `/0` is refused.
    fn from_network(network: Ipv4Network) -> Result<Self, ValidationError> {
        match network.prefix_len() {
            0 => Err(ValidationError::ZeroPrefix),
            32 => Ok(Self::Ip(network.network())),
            _ => Ok(Self::Cidr(network)),
        }
    }
}

impl fmt::Display for RoutingRule {
    /// Writes the rule's value, without its match kind. An application is written as
    /// [`RoutingRule::parse`] reads it, with its `app:` prefix.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain(name) | Self::DomainSuffix(name) => write!(f, "{name}"),
            Self::Ip(address) => write!(f, "{address}"),
            Self::Cidr(network) => write!(f, "{network}"),
            Self::App(rule) => write!(f, "{APP_RULE_PREFIX}{}", rule.id()),
            Self::Port(ports) => write!(f, "{ports}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum UncheckedRule {
    Domain(DomainName),
    DomainSuffix(DomainName),
    Ip(Ipv4Addr),
    Cidr(Ipv4Network),
    App(AppRule),
    Port(PortRule),
}

impl TryFrom<UncheckedRule> for RoutingRule {
    type Error = ValidationError;

    fn try_from(rule: UncheckedRule) -> Result<Self, Self::Error> {
        match rule {
            UncheckedRule::Domain(name) => Ok(Self::Domain(name)),
            UncheckedRule::DomainSuffix(name) => Ok(Self::DomainSuffix(name)),
            UncheckedRule::Ip(address) => Ok(Self::Ip(address)),
            UncheckedRule::Cidr(network) => Self::from_network(network),
            UncheckedRule::App(rule) => Ok(Self::App(rule)),
            UncheckedRule::Port(ports) => Ok(Self::Port(ports)),
        }
    }
}

/// Which of the two lists a rule is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleListKind {
    /// Always via VPN, even while GrouPN is off.
    Always,
    /// Never via VPN, even while connected.
    Never,
}

impl fmt::Display for RuleListKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Always => "always via VPN",
            Self::Never => "never via VPN",
        })
    }
}

/// Why a change to the rule lists was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    /// The same rule is in a list already: this one or the other. A rule is in one list only.
    #[error("{rule} is already in {list}")]
    AlreadyInList {
        rule: RoutingRule,
        list: RuleListKind,
    },
}

/// How many rules each list holds, for "Off, 3 rules active" and the tray tooltip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleCounts {
    pub always: u32,
    pub never: u32,
}

impl RuleCounts {
    /// Returns the number of rules in both lists.
    pub const fn total(self) -> u32 {
        self.always.saturating_add(self.never)
    }
}

/// One rule with its list and the profile it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleEntry<'a> {
    pub rule: &'a RoutingRule,
    pub list: RuleListKind,
    /// The profile an *always* rule sends its traffic through; `None` is the selected one, and
    /// what every *never* rule has.
    pub via: Option<ProfileId>,
}

/// A device's two rule lists. A rule is in at most one list, once; each list keeps the order
/// rules were added in. They are saved in two fields, so a 0.2.x agent still reads its own rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "SavedRules", try_from = "SavedRules")]
pub struct RuleLists {
    always: Vec<RoutingRule>,
    never: Vec<RoutingRule>,
    /// The profile of each *always* rule that names one.
    via: HashMap<RoutingRule, ProfileId>,
}

impl RuleLists {
    /// Returns empty lists, which change nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns one list's rules, in the order they were added.
    pub fn list(&self, kind: RuleListKind) -> &[RoutingRule] {
        match kind {
            RuleListKind::Always => &self.always,
            RuleListKind::Never => &self.never,
        }
    }

    /// Whether both lists are empty.
    pub fn is_empty(&self) -> bool {
        self.always.is_empty() && self.never.is_empty()
    }

    /// Returns how many rules each list holds.
    pub fn counts(&self) -> RuleCounts {
        let count = |rules: &[RoutingRule]| u32::try_from(rules.len()).unwrap_or(u32::MAX);
        RuleCounts {
            always: count(&self.always),
            never: count(&self.never),
        }
    }

    /// Returns how many application rules each list holds; they are counted in
    /// [`counts`](Self::counts) too.
    pub fn app_counts(&self) -> RuleCounts {
        let count = |rules: &[RoutingRule]| {
            let apps = rules.iter().filter(|rule| rule.is_app()).count();
            u32::try_from(apps).unwrap_or(u32::MAX)
        };
        RuleCounts {
            always: count(&self.always),
            never: count(&self.never),
        }
    }

    /// Every rule of both lists in the order they were added, *always* before *never*.
    pub fn entries(&self) -> impl Iterator<Item = RuleEntry<'_>> {
        [RuleListKind::Always, RuleListKind::Never]
            .into_iter()
            .flat_map(move |list| {
                self.list(list).iter().map(move |rule| RuleEntry {
                    rule,
                    list,
                    via: self.via(rule),
                })
            })
    }

    /// Returns the lists with only the rules `keep` is true for.
    pub fn filtered(&self, keep: impl Fn(RuleEntry<'_>) -> bool) -> Self {
        let mut kept = Self::new();
        for entry in self.entries().filter(|&entry| keep(entry)) {
            kept.list_mut(entry.list).push(entry.rule.clone());
            if let Some(profile) = entry.via {
                kept.via.insert(entry.rule.clone(), profile);
            }
        }
        kept
    }

    /// Returns the lists without their application rules, for an agent that does not enforce
    /// them.
    pub fn without_apps(&self) -> Self {
        self.filtered(|entry| !entry.rule.is_app())
    }

    /// The profile `rule` sends its traffic through; `None` when it names none, which is the
    /// selected one, or is in no list.
    pub fn via(&self, rule: &RoutingRule) -> Option<ProfileId> {
        self.via.get(rule).copied()
    }

    /// Makes the *always* rule `rule` go through `profile`, or through the selected profile again
    /// for `None`. Returns whether it is in that list; a *never* rule goes direct and names no
    /// profile.
    pub fn set_via(&mut self, rule: &RoutingRule, profile: Option<ProfileId>) -> bool {
        if !self.always.contains(rule) {
            return false;
        }
        match profile {
            Some(profile) => self.via.insert(rule.clone(), profile),
            None => self.via.remove(rule),
        };
        true
    }

    /// Returns the list that holds `rule`, if any.
    pub fn find(&self, rule: &RoutingRule) -> Option<RuleListKind> {
        if self.always.contains(rule) {
            Some(RuleListKind::Always)
        } else if self.never.contains(rule) {
            Some(RuleListKind::Never)
        } else {
            None
        }
    }

    /// Adds `rule` to the end of one list.
    ///
    /// # Errors
    /// [`RuleError::AlreadyInList`] when either list holds the same rule already.
    pub fn add(&mut self, kind: RuleListKind, rule: RoutingRule) -> Result<(), RuleError> {
        if let Some(list) = self.find(&rule) {
            return Err(RuleError::AlreadyInList { rule, list });
        }
        self.list_mut(kind).push(rule);
        Ok(())
    }

    /// Adds `rule` to list `kind` before its rule number `position`, or at its end when it holds
    /// fewer.
    ///
    /// # Errors
    /// As [`add`](Self::add).
    pub(crate) fn insert(
        &mut self,
        kind: RuleListKind,
        position: usize,
        rule: RoutingRule,
    ) -> Result<(), RuleError> {
        if let Some(list) = self.find(&rule) {
            return Err(RuleError::AlreadyInList { rule, list });
        }
        let list = self.list_mut(kind);
        list.insert(position.min(list.len()), rule);
        Ok(())
    }

    /// Removes `rule` from whichever list holds it, and returns that list.
    pub fn remove(&mut self, rule: &RoutingRule) -> Option<RuleListKind> {
        let kind = self.find(rule)?;
        self.list_mut(kind).retain(|kept| kept != rule);
        self.via.remove(rule);
        Some(kind)
    }

    /// Replaces `old` with `new` in list `kind`: in `old`'s place when `old` is in that list
    /// already, at its end otherwise. An *always* rule that stays one keeps its profile. Returns
    /// `None`, changing nothing, when no list holds `old`.
    ///
    /// # Errors
    /// [`RuleError::AlreadyInList`] when a list holds `new` as another rule than `old`.
    pub fn replace(
        &mut self,
        old: &RoutingRule,
        kind: RuleListKind,
        new: RoutingRule,
    ) -> Option<Result<(), RuleError>> {
        let from = self.find(old)?;
        if new != *old
            && let Some(list) = self.find(&new)
        {
            return Some(Err(RuleError::AlreadyInList { rule: new, list }));
        }
        if let Some(profile) = self.via.remove(old)
            && kind == RuleListKind::Always
        {
            self.via.insert(new.clone(), profile);
        }
        if from == kind {
            if let Some(slot) = self.list_mut(kind).iter_mut().find(|kept| *kept == old) {
                *slot = new;
            }
        } else {
            self.list_mut(from).retain(|kept| kept != old);
            self.list_mut(kind).push(new);
        }
        Some(Ok(()))
    }

    fn list_mut(&mut self, kind: RuleListKind) -> &mut Vec<RoutingRule> {
        match kind {
            RuleListKind::Always => &mut self.always,
            RuleListKind::Never => &mut self.never,
        }
    }
}

/// Every entry of both lists, in the order the router decides: applications first, then domains
/// by label count, an exact entry before a suffix entry of the same length, then addresses by
/// prefix length, then ports, the narrower range first. Entries of equal rank keep the lists'
/// order, *always* before *never*.
pub fn most_specific_first(lists: &RuleLists) -> Vec<RuleEntry<'_>> {
    let mut entries: Vec<_> = lists.entries().collect();
    entries.sort_by_key(|entry| (entry.rule.rank(), Reverse(entry.rule.specificity())));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(input: &str) -> RoutingRule {
        RoutingRule::parse(input, DomainMatch::WithSubdomains).unwrap()
    }

    fn order(lists: &RuleLists) -> Vec<String> {
        most_specific_first(lists)
            .into_iter()
            .map(|entry| format!("{:?} {}", entry.list, entry.rule))
            .collect()
    }

    fn hub(byte: u8) -> ProfileId {
        ProfileId::from_hub_key(crate::WgPublicKey::from_bytes([byte; 32]))
    }

    #[test]
    fn test_most_specific_first_orders_domains_then_addresses() {
        let mut lists = RuleLists::new();
        for value in ["example.com", "203.0.113.0/24"] {
            lists.add(RuleListKind::Always, rule(value)).unwrap();
        }
        let exact = |value| RoutingRule::parse(value, DomainMatch::Exact).unwrap();
        lists
            .add(RuleListKind::Always, exact("api.service.test"))
            .unwrap();
        for value in ["203.0.113.7", "cdn.example.com"] {
            lists.add(RuleListKind::Never, rule(value)).unwrap();
        }
        lists
            .add(RuleListKind::Never, exact("example.com"))
            .unwrap();

        assert_eq!(
            order(&lists),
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
    fn test_routing_rule_parse_each_kind() {
        assert!(matches!(rule("example.com"), RoutingRule::DomainSuffix(_)));
        assert!(matches!(
            RoutingRule::parse("example.com", DomainMatch::Exact).unwrap(),
            RoutingRule::Domain(_)
        ));
        assert_eq!(
            rule("203.0.113.7"),
            RoutingRule::Ip(Ipv4Addr::new(203, 0, 113, 7))
        );
        assert!(matches!(rule("203.0.113.0/24"), RoutingRule::Cidr(_)));
    }

    #[test]
    fn test_routing_rule_slash_32_is_the_same_rule_as_the_address() {
        assert_eq!(rule("203.0.113.7/32"), rule("203.0.113.7"));
        assert_eq!(rule("203.0.113.7/32").to_string(), "203.0.113.7");
    }

    #[test]
    fn test_routing_rule_bad_address_is_not_a_domain() {
        assert!(matches!(
            RoutingRule::parse("300.1.1.1", DomainMatch::WithSubdomains),
            Err(ValidationError::Address { .. })
        ));
        assert!(matches!(
            RoutingRule::parse("203.0.113.7/24", DomainMatch::WithSubdomains),
            Err(ValidationError::HostBitsSet { .. })
        ));
        assert!(matches!(
            RoutingRule::parse("0.0.0.0/0", DomainMatch::WithSubdomains),
            Err(ValidationError::ZeroPrefix)
        ));
        assert!(RoutingRule::parse("2001:db8::1", DomainMatch::WithSubdomains).is_err());
        assert!(RoutingRule::parse("https://example.com/", DomainMatch::Exact).is_err());
    }

    #[test]
    fn test_routing_rule_serde_names_the_kind() {
        let json = serde_json::to_string(&rule("media.example.com")).unwrap();
        assert_eq!(json, r#"{"domain_suffix":"media.example.com"}"#);
        assert_eq!(
            serde_json::from_str::<RoutingRule>(&json).unwrap(),
            rule("media.example.com")
        );
        let stored_slash_32: RoutingRule =
            serde_json::from_str(r#"{"cidr":"1.2.3.4/32"}"#).unwrap();
        assert_eq!(stored_slash_32, rule("1.2.3.4"));
        assert!(serde_json::from_str::<RoutingRule>(r#"{"cidr":"0.0.0.0/0"}"#).is_err());
    }

    fn lists(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for value in always {
            lists.add(RuleListKind::Always, rule(value)).unwrap();
        }
        for value in never {
            lists.add(RuleListKind::Never, rule(value)).unwrap();
        }
        lists
    }

    #[test]
    fn test_rule_lists_replace_in_same_list_keeps_the_place() {
        let mut replaced = lists(&["a.example", "b.example", "c.example"], &[]);
        let done = replaced.replace(&rule("b.example"), RuleListKind::Always, rule("x.example"));
        assert_eq!(done, Some(Ok(())));
        assert_eq!(
            replaced,
            lists(&["a.example", "x.example", "c.example"], &[])
        );
    }

    #[test]
    fn test_rule_lists_replace_into_other_list_goes_to_its_end() {
        let mut replaced = lists(&["a.example", "b.example"], &["10.1.0.0/16"]);
        let done = replaced.replace(&rule("a.example"), RuleListKind::Never, rule("a.example"));
        assert_eq!(done, Some(Ok(())));
        assert_eq!(
            replaced,
            lists(&["b.example"], &["10.1.0.0/16", "a.example"])
        );
    }

    #[test]
    fn test_rule_lists_replace_missing_or_taken_changes_nothing() {
        let original = lists(&["a.example"], &["b.example"]);
        let mut replaced = original.clone();
        let missing = replaced.replace(&rule("z.example"), RuleListKind::Always, rule("y.example"));
        assert_eq!(missing, None);
        let taken = replaced.replace(&rule("a.example"), RuleListKind::Always, rule("b.example"));
        assert_eq!(
            taken,
            Some(Err(RuleError::AlreadyInList {
                rule: rule("b.example"),
                list: RuleListKind::Never
            }))
        );
        assert_eq!(replaced, original);
    }

    #[test]
    fn test_rule_lists_same_rule_in_other_list_is_refused() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();
        assert_eq!(
            lists.add(RuleListKind::Never, rule("example.com")),
            Err(RuleError::AlreadyInList {
                rule: rule("example.com"),
                list: RuleListKind::Always
            })
        );
    }

    #[test]
    fn test_rule_lists_same_rule_twice_is_refused() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Never, rule("198.51.100.7"))
            .unwrap();
        assert!(matches!(
            lists.add(RuleListKind::Never, rule("198.51.100.7/32")),
            Err(RuleError::AlreadyInList {
                list: RuleListKind::Never,
                ..
            })
        ));
    }

    #[test]
    fn test_rule_lists_exact_and_suffix_of_one_domain_may_differ() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();
        let exact = RoutingRule::parse("example.com", DomainMatch::Exact).unwrap();
        lists.add(RuleListKind::Never, exact).unwrap();
        assert_eq!(
            lists.counts(),
            RuleCounts {
                always: 1,
                never: 1
            }
        );
        assert_eq!(lists.counts().total(), 2);
    }

    #[test]
    fn test_rule_lists_remove_reports_the_list() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("intranet.example.org"))
            .unwrap();
        assert_eq!(
            lists.remove(&rule("intranet.example.org")),
            Some(RuleListKind::Always)
        );
        assert_eq!(lists.remove(&rule("intranet.example.org")), None);
        assert!(lists.is_empty());
    }

    #[test]
    fn test_rule_lists_serde_round_trips_in_order() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("media.example.com"))
            .unwrap();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();
        lists
            .add(RuleListKind::Never, rule("203.0.113.0/24"))
            .unwrap();
        let json = serde_json::to_string(&lists).unwrap();
        let back: RuleLists = serde_json::from_str(&json).unwrap();
        assert_eq!(back, lists);
        assert_eq!(
            back.list(RuleListKind::Always)[0],
            rule("media.example.com")
        );
    }

    #[test]
    fn test_rule_lists_serde_refuses_a_rule_in_both_lists() {
        let json = r#"{"rules":{"always":[{"ip":"1.2.3.4"}],"never":[{"cidr":"1.2.3.4/32"}]}}"#;
        assert!(serde_json::from_str::<RuleLists>(json).is_err());
    }

    #[test]
    fn test_routing_rule_parse_app_takes_everything_after_the_prefix() {
        for (input, id) in [
            ("app:/usr/bin/firefox", "/usr/bin/firefox"),
            (
                r"app:C:\Program Files\Foo\foo.exe",
                r"C:\Program Files\Foo\foo.exe",
            ),
            ("app:com.apple.Safari", "com.apple.Safari"),
            ("app:firefox", "firefox"),
        ] {
            let parsed = rule(input);
            assert!(parsed.is_app(), "{input}");
            assert_eq!(parsed, RoutingRule::App(AppRule::new(id.parse().unwrap())));
            assert_eq!(parsed.to_string(), input);
        }
    }

    #[test]
    fn test_routing_rule_parse_app_refuses_what_an_identifier_refuses() {
        for input in [
            "app:",
            "app: /usr/bin/x",
            "app:/usr/bin/x ",
            "app:/usr/\tbin",
        ] {
            assert!(
                matches!(
                    RoutingRule::parse(input, DomainMatch::WithSubdomains),
                    Err(ValidationError::AppId(_))
                ),
                "{input:?}"
            );
        }
        let long = format!("app:{}", "a".repeat(2000));
        assert!(RoutingRule::parse(&long, DomainMatch::Exact).is_err());
    }

    #[test]
    fn test_routing_rule_app_prefix_is_not_a_domain_or_an_address() {
        assert!(RoutingRule::parse("App:/usr/bin/x", DomainMatch::Exact).is_err());
        assert!(RoutingRule::parse("app.example.com", DomainMatch::Exact).is_ok());
        assert!(!rule("app.example.com").is_app());
        assert!(!rule("203.0.113.0/24").is_app());
    }

    #[test]
    fn test_rule_lists_app_rule_is_in_one_list_once() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("app:/usr/bin/firefox"))
            .unwrap();

        assert_eq!(
            lists.add(RuleListKind::Never, rule("app:/usr/bin/firefox")),
            Err(RuleError::AlreadyInList {
                rule: rule("app:/usr/bin/firefox"),
                list: RuleListKind::Always
            })
        );
        assert!(
            lists
                .add(RuleListKind::Never, rule("app:/usr/bin/firefox-esr"))
                .is_ok()
        );
    }

    #[test]
    fn test_rule_lists_windows_path_typed_two_ways_is_one_rule() {
        let mut lists = RuleLists::new();
        lists
            .add(
                RuleListKind::Always,
                rule(r"app:C:\Program Files\Foo\foo.exe"),
            )
            .unwrap();

        let same = rule("app:c:/program files/foo/FOO.EXE");

        assert!(lists.add(RuleListKind::Never, same.clone()).is_err());
        assert_eq!(lists.find(&same), Some(RuleListKind::Always));
        assert_eq!(lists.remove(&same), Some(RuleListKind::Always));
        assert!(lists.is_empty());
    }

    #[test]
    fn test_rule_lists_app_rule_replaces_and_counts_like_any_rule() {
        let mut lists = lists(&["app:/usr/bin/a", "a.example"], &["app:/usr/bin/b"]);
        assert_eq!(
            lists.counts(),
            RuleCounts {
                always: 2,
                never: 1
            }
        );
        assert_eq!(
            lists.app_counts(),
            RuleCounts {
                always: 1,
                never: 1
            }
        );

        let done = lists.replace(
            &rule("app:/usr/bin/a"),
            RuleListKind::Never,
            rule("app:/usr/bin/c"),
        );

        assert_eq!(done, Some(Ok(())));
        assert_eq!(
            lists.list(RuleListKind::Never),
            [rule("app:/usr/bin/b"), rule("app:/usr/bin/c")]
        );
    }

    #[test]
    fn test_rule_lists_without_apps_keeps_the_rest_in_order() {
        let both = lists(
            &["a.example", "app:/usr/bin/a", "203.0.113.0/24"],
            &["app:/usr/bin/b", "b.example"],
        );

        assert_eq!(
            both.without_apps(),
            lists(&["a.example", "203.0.113.0/24"], &["b.example"])
        );
        assert_eq!(RuleLists::new().without_apps(), RuleLists::new());
    }

    #[test]
    fn test_rule_lists_filtered_drops_only_what_it_is_told_to() {
        let both = lists(
            &["a.example", "app:/usr/bin/a", "app:/usr/bin/keep"],
            &["app:/usr/bin/b", "b.example"],
        );

        let kept = both.filtered(|entry| match entry.rule {
            RoutingRule::App(app) => app.id().as_str() == "/usr/bin/keep",
            _ => true,
        });

        assert_eq!(
            kept,
            lists(&["a.example", "app:/usr/bin/keep"], &["b.example"])
        );
        assert_eq!(both.filtered(|_| true), both);
    }

    #[test]
    fn test_routing_rule_parse_reads_ports_before_a_range() {
        assert!(rule("tcp/443").is_port());
        assert_eq!(rule("UDP/50000-65535").to_string(), "udp/50000-65535");
        assert!(matches!(
            RoutingRule::parse("tcp/0", DomainMatch::Exact),
            Err(ValidationError::Ports { .. })
        ));
        assert!(matches!(
            RoutingRule::parse("sctp/443", DomainMatch::Exact),
            Err(ValidationError::Address { .. })
        ));
        assert_eq!(
            serde_json::to_string(&rule("tcp/443")).unwrap(),
            r#"{"port":"tcp/443"}"#
        );
    }

    #[test]
    fn test_most_specific_first_puts_ports_last_and_the_narrower_first() {
        let lists = lists(
            &["tcp/1-65535", "0.0.0.0/1", "udp/50000-65535"],
            &["tcp/443"],
        );

        assert_eq!(
            order(&lists),
            [
                "Always 0.0.0.0/1",
                "Never tcp/443",
                "Always udp/50000-65535",
                "Always tcp/1-65535",
            ]
        );
    }

    #[test]
    fn test_rule_lists_only_an_always_rule_names_a_profile() {
        let mut lists = lists(&["a.example"], &["b.example"]);

        assert!(lists.set_via(&rule("a.example"), Some(hub(7))));
        assert!(!lists.set_via(&rule("b.example"), Some(hub(7))));
        assert!(!lists.set_via(&rule("c.example"), Some(hub(7))));

        assert_eq!(lists.via(&rule("a.example")), Some(hub(7)));
        assert_eq!(lists.via(&rule("b.example")), None);
        assert!(lists.set_via(&rule("a.example"), None));
        assert_eq!(lists.via(&rule("a.example")), None);
    }

    #[test]
    fn test_rule_lists_one_target_is_in_one_list_once_whatever_its_profile() {
        let mut lists = lists(&["a.example"], &[]);
        lists.set_via(&rule("a.example"), Some(hub(7)));

        assert!(lists.add(RuleListKind::Always, rule("a.example")).is_err());
        assert!(lists.add(RuleListKind::Never, rule("a.example")).is_err());
    }

    #[test]
    fn test_rule_lists_replace_keeps_the_profile_until_the_rule_goes_direct() {
        let mut lists = lists(&["a.example"], &[]);
        lists.set_via(&rule("a.example"), Some(hub(7)));

        lists.replace(&rule("a.example"), RuleListKind::Always, rule("b.example"));
        assert_eq!(lists.via(&rule("b.example")), Some(hub(7)));
        assert_eq!(lists.via(&rule("a.example")), None);

        lists.replace(&rule("b.example"), RuleListKind::Never, rule("b.example"));
        assert_eq!(lists.via(&rule("b.example")), None);
        lists.replace(&rule("b.example"), RuleListKind::Always, rule("b.example"));
        assert_eq!(lists.via(&rule("b.example")), None);
    }

    #[test]
    fn test_rule_lists_a_removed_rule_forgets_its_profile() {
        let mut lists = lists(&["a.example"], &[]);
        lists.set_via(&rule("a.example"), Some(hub(7)));

        lists.remove(&rule("a.example"));
        lists.add(RuleListKind::Always, rule("a.example")).unwrap();

        assert_eq!(lists.via(&rule("a.example")), None);
    }

    #[test]
    fn test_rule_lists_filtered_keeps_the_profiles_of_what_it_keeps() {
        let mut both = lists(&["a.example", "app:/usr/bin/a"], &[]);
        both.set_via(&rule("a.example"), Some(hub(7)));
        both.set_via(&rule("app:/usr/bin/a"), Some(hub(8)));

        let kept = both.without_apps();

        let mut expected = lists(&["a.example"], &[]);
        expected.set_via(&rule("a.example"), Some(hub(7)));
        assert_eq!(kept, expected);
    }

    #[test]
    fn test_most_specific_first_puts_applications_before_every_domain_and_address() {
        let lists = lists(
            &["deep.cdn.example.com", "203.0.113.7", "app:/usr/bin/a"],
            &["app:/usr/bin/b", "cdn.example.com"],
        );

        assert_eq!(
            order(&lists),
            [
                "Always app:/usr/bin/a",
                "Never app:/usr/bin/b",
                "Always deep.cdn.example.com",
                "Never cdn.example.com",
                "Always 203.0.113.7",
            ]
        );
    }

    #[test]
    fn test_routing_rule_serde_names_an_app_and_reads_a_list_saved_before_apps() {
        let app = rule("app:/usr/bin/firefox");
        let json = serde_json::to_string(&app).unwrap();
        assert_eq!(json, r#"{"app":{"id":"/usr/bin/firefox"}}"#);
        assert_eq!(serde_json::from_str::<RoutingRule>(&json).unwrap(), app);

        let before =
            r#"{"rules":{"always":[{"domain_suffix":"example.com"},{"ip":"1.2.3.4"}],"never":[]}}"#;
        let lists: RuleLists = serde_json::from_str(before).unwrap();
        assert_eq!(lists.counts().total(), 2);
        assert!(serde_json::from_str::<RoutingRule>(r#"{"app":{"id":""}}"#).is_err());
    }
}
