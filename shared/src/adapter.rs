//! Network adapter rules (v0.2 M3.3): how a rule names an adapter, what a rule can say, and what
//! the status shows for each adapter.
//!
//! An adapter is named by an id that survives a reboot and a rename: the GUID on Windows, else the
//! MAC address, else the name. A rule is one of three: *automatic* (the OS's metric decides, a tie
//! broken by id), a *priority* (lower numbers are tried first, before every automatic adapter), or
//! *never* (GrouPN uses the adapter for neither the tunnel nor direct traffic). There is no
//! per-adapter capture.
//!
//! Adapters come and go, so a rule for an adapter that is not present is kept and shown as such.

use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    num::NonZeroU16,
    str::FromStr,
};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{TextProblem, ValidationError},
};

/// The longest adapter id, in characters.
pub const MAX_ADAPTER_ID_CHARS: usize = 256;

/// How a rule names an adapter: its GUID, MAC address or name, as the OS reports it.
///
/// 1 to 256 characters, no control characters, no space at either end. Two ids are the same when
/// they differ only in ASCII case, since a GUID or a MAC address is written either way.
#[derive(Debug, Clone)]
pub struct AdapterId(String);

impl AdapterId {
    /// Returns the id as it was given.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn folded(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.bytes().map(|byte| byte.to_ascii_lowercase())
    }
}

impl FromStr for AdapterId {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let problem = if text.is_empty() {
            Some(TextProblem::Empty)
        } else if text.chars().count() > MAX_ADAPTER_ID_CHARS {
            Some(TextProblem::TooLong)
        } else if text.chars().any(char::is_control) {
            Some(TextProblem::ControlCharacter)
        } else if text.trim() != text {
            Some(TextProblem::EdgeWhitespace)
        } else {
            None
        };
        match problem {
            Some(problem) => Err(ValidationError::AdapterId(problem)),
            None => Ok(Self(text.to_owned())),
        }
    }
}

impl fmt::Display for AdapterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq for AdapterId {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for AdapterId {}

impl Hash for AdapterId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.folded().for_each(|byte| byte.hash(state));
    }
}

impl PartialOrd for AdapterId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for AdapterId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.folded().cmp(other.folded())
    }
}

serde_via_text!(AdapterId, as_str);

/// What an adapter is, as far as the OS tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    Wired,
    Wireless,
    /// A VPN or other tunnel: WireGuard, Tailscale, GrouPN's own.
    Tunnel,
    /// A virtual adapter: a VM bridge, Docker's network.
    Virtual,
    Loopback,
}

impl fmt::Display for AdapterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Wired => "wired",
            Self::Wireless => "wireless",
            Self::Tunnel => "tunnel",
            Self::Virtual => "virtual",
            Self::Loopback => "loopback",
        })
    }
}

/// What a rule says about one adapter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AdapterRule {
    /// The OS's metric decides, a tie broken by id. No rule is the same as this one.
    #[default]
    Automatic,
    /// Tried before every adapter with a higher number and every automatic one. Adapters with
    /// the same number are tried in id order.
    Prefer { priority: NonZeroU16 },
    /// Never used for the tunnel or for direct traffic.
    Never,
}

impl fmt::Display for AdapterRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Automatic => f.write_str("automatic"),
            Self::Prefer { priority } => write!(f, "priority {priority}"),
            Self::Never => f.write_str("never"),
        }
    }
}

/// A rule for one adapter, with the profile it is for.
///
/// `profile` is always `None` in v0.2, which has one profile: the rule then applies to the
/// current profile. It is in the stored schema, the contract and the rules file already, so that
/// several profiles need neither a migration nor a wire change.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "UncheckedAdapterRuleEntry")]
pub struct AdapterRuleEntry {
    id: AdapterId,
    #[serde(flatten)]
    rule: AdapterRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
}

impl AdapterRuleEntry {
    /// Makes a rule for `id`. An empty profile name means the current profile, as `None` does.
    pub fn new(id: AdapterId, rule: AdapterRule, profile: Option<String>) -> Self {
        Self {
            id,
            rule,
            profile: profile.filter(|name| !name.is_empty()),
        }
    }

    /// Returns the adapter the rule names.
    pub fn id(&self) -> &AdapterId {
        &self.id
    }

    /// Returns what the rule says.
    pub fn rule(&self) -> AdapterRule {
        self.rule
    }

    /// Returns the profile the rule is for; `None` is the current profile.
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    fn is_for(&self, id: &AdapterId, profile: Option<&str>) -> bool {
        self.id == *id && self.profile() == profile
    }
}

#[derive(Deserialize)]
struct UncheckedAdapterRuleEntry {
    id: AdapterId,
    #[serde(flatten)]
    rule: AdapterRule,
    #[serde(default)]
    profile: Option<String>,
}

impl From<UncheckedAdapterRuleEntry> for AdapterRuleEntry {
    fn from(unchecked: UncheckedAdapterRuleEntry) -> Self {
        Self::new(unchecked.id, unchecked.rule, unchecked.profile)
    }
}

/// A device's adapter rules: at most one per adapter and profile, in the order they were first
/// set. An adapter with no rule is automatic, so an automatic rule is never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<AdapterRuleEntry>")]
pub struct AdapterRules(Vec<AdapterRuleEntry>);

impl AdapterRules {
    /// Returns no rules, which leaves every adapter automatic.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the rules in the order they were first set.
    pub fn entries(&self) -> &[AdapterRuleEntry] {
        &self.0
    }

    /// Whether no adapter has a rule.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the rule `profile` has for `id`; `None` is the current profile. An adapter with no
    /// rule is [`AdapterRule::Automatic`].
    pub fn rule_for(&self, id: &AdapterId, profile: Option<&str>) -> AdapterRule {
        self.0
            .iter()
            .find(|entry| entry.is_for(id, profile))
            .map_or(AdapterRule::Automatic, AdapterRuleEntry::rule)
    }

    /// Sets an adapter's rule: in the old rule's place when it has one, at the end otherwise.
    /// An automatic rule takes the adapter's rule away. Returns whether anything changed.
    pub fn set(&mut self, entry: AdapterRuleEntry) -> bool {
        let position = self
            .0
            .iter()
            .position(|kept| kept.is_for(entry.id(), entry.profile()));
        match (position, entry.rule()) {
            (None, AdapterRule::Automatic) => false,
            (None, _) => {
                self.0.push(entry);
                true
            }
            (Some(position), AdapterRule::Automatic) => {
                self.0.remove(position);
                true
            }
            (Some(position), _) if self.0[position] == entry => false,
            (Some(position), _) => {
                self.0[position] = entry;
                true
            }
        }
    }

    /// Takes `profile`'s rule for `id` away, which leaves the adapter automatic. Returns whether
    /// it had one.
    pub fn clear(&mut self, id: &AdapterId, profile: Option<&str>) -> bool {
        self.set(AdapterRuleEntry::new(
            id.clone(),
            AdapterRule::Automatic,
            profile.map(str::to_owned),
        ))
    }
}

impl From<Vec<AdapterRuleEntry>> for AdapterRules {
    /// Reads stored rules, setting them one after another: a repeated adapter keeps its last
    /// rule, and an automatic rule is dropped.
    fn from(entries: Vec<AdapterRuleEntry>) -> Self {
        let mut rules = Self::new();
        for entry in entries {
            rules.set(entry);
        }
        rules
    }
}

/// Why GrouPN does not use an adapter right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterSkip {
    /// No link: no cable, or not associated.
    LinkDown,
    /// No IPv4 address.
    NoAddress,
    /// No IPv4 default route through it.
    NoDefaultRoute,
    /// The loopback adapter, which reaches nothing.
    Loopback,
    /// GrouPN's own TUN: an outer socket on it would loop into the tunnel. Skipped unless a
    /// rule names it.
    GroupnTunnel,
    /// Tailscale's adapter. Skipped unless a rule names it.
    Tailscale,
    /// Another VPN or WireGuard tunnel. Skipped unless a rule names it.
    Vpn,
    /// A virtual adapter, such as Docker's or a VM bridge. Skipped unless a rule names it.
    Virtual,
    /// The rule for this adapter is *never*.
    Never,
    /// The exit did not answer through it a moment ago, so it is passed over for a while.
    Failing,
}

impl fmt::Display for AdapterSkip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LinkDown => "link is down",
            Self::NoAddress => "no IPv4 address",
            Self::NoDefaultRoute => "no default route",
            Self::Loopback => "loopback",
            Self::GroupnTunnel => "GrouPN's own tunnel",
            Self::Tailscale => "Tailscale",
            Self::Vpn => "another VPN",
            Self::Virtual => "a virtual adapter",
            Self::Never => "never, by its rule",
            Self::Failing => "the exit did not answer through it",
        })
    }
}

/// One adapter as the status shows it, or one a rule names that is not present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterStatus {
    pub id: AdapterId,
    /// The adapter's name as the OS shows it; empty when it is not present.
    pub name: String,
    /// `None` when the adapter is not present.
    pub kind: Option<AdapterKind>,
    /// Whether the adapter is present, so that a rule for one that came and went is shown as such.
    pub present: bool,
    /// Whether the adapter can carry traffic as it is: link up, an IPv4 address and a default
    /// route, and not the loopback. Rules and loop protection are not counted here; see
    /// `skipped`.
    pub usable: bool,
    /// The adapter's rule; automatic when it has none.
    pub rule: AdapterRule,
    /// Why GrouPN does not use it now; `None` while it may be chosen. Unset for an adapter that
    /// is not present, which `present` says.
    pub skipped: Option<AdapterSkip>,
    /// Whether the tunnel's outer socket, and the dial to the hub, leave from this adapter.
    pub carries_tunnel: bool,
    /// Whether the router's direct sockets leave from this adapter.
    pub carries_direct: bool,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn prefer(number: u16) -> AdapterRule {
        AdapterRule::Prefer {
            priority: NonZeroU16::new(number).unwrap(),
        }
    }

    fn entry(text: &str, rule: AdapterRule) -> AdapterRuleEntry {
        AdapterRuleEntry::new(id(text), rule, None)
    }

    #[test]
    fn test_adapter_id_accepts_guids_macs_and_names() {
        for text in [
            "{3F2504E0-4F89-11D3-9A0C-0305E82C3301}",
            "aa:bb:cc:dd:ee:ff",
            "Wi-Fi 2",
            "eth0",
        ] {
            assert_eq!(id(text).as_str(), text);
        }
    }

    #[test]
    fn test_adapter_id_refuses_empty_long_and_control_characters() {
        let refused = |text: &str| match text.parse::<AdapterId>() {
            Err(ValidationError::AdapterId(problem)) => problem,
            other => panic!("{other:?}"),
        };

        assert_eq!(refused(""), TextProblem::Empty);
        assert_eq!(
            refused(&"a".repeat(MAX_ADAPTER_ID_CHARS + 1)),
            TextProblem::TooLong
        );
        assert_eq!(refused("eth\n0"), TextProblem::ControlCharacter);
        assert_eq!(refused(" eth0"), TextProblem::EdgeWhitespace);
        assert_eq!(refused("eth0 "), TextProblem::EdgeWhitespace);
        assert!(
            "a".repeat(MAX_ADAPTER_ID_CHARS)
                .parse::<AdapterId>()
                .is_ok()
        );
    }

    #[test]
    fn test_adapter_id_is_the_same_whatever_the_ascii_case() {
        let mut set = HashSet::new();

        assert_eq!(id("AA:BB:CC:DD:EE:FF"), id("aa:bb:cc:dd:ee:ff"));
        assert!(set.insert(id("{ABCD}")));
        assert!(!set.insert(id("{abcd}")));
        assert_eq!(id("AA:01").cmp(&id("aa:02")), Ordering::Less);
        assert_ne!(id("eth0"), id("eth1"));
    }

    #[test]
    fn test_adapter_id_serde_is_its_text() {
        let json = serde_json::to_string(&id("Wi-Fi 2")).unwrap();

        assert_eq!(json, r#""Wi-Fi 2""#);
        assert_eq!(
            serde_json::from_str::<AdapterId>(&json).unwrap(),
            id("Wi-Fi 2")
        );
        assert!(serde_json::from_str::<AdapterId>(r#""""#).is_err());
    }

    #[test]
    fn test_adapter_rule_entry_serde_is_flat_and_omits_an_empty_profile() {
        let plain = entry("eth0", prefer(2));
        let json = serde_json::to_string(&plain).unwrap();
        assert_eq!(json, r#"{"id":"eth0","kind":"prefer","priority":2}"#);
        assert_eq!(
            serde_json::from_str::<AdapterRuleEntry>(&json).unwrap(),
            plain
        );

        let never = entry("eth1", AdapterRule::Never);
        let json = serde_json::to_string(&never).unwrap();
        assert_eq!(json, r#"{"id":"eth1","kind":"never"}"#);

        let scoped = AdapterRuleEntry::new(id("eth0"), prefer(1), Some("work".to_owned()));
        let json = serde_json::to_string(&scoped).unwrap();
        assert_eq!(
            json,
            r#"{"id":"eth0","kind":"prefer","priority":1,"profile":"work"}"#
        );
        assert_eq!(
            serde_json::from_str::<AdapterRuleEntry>(&json).unwrap(),
            scoped
        );

        let empty: AdapterRuleEntry =
            serde_json::from_str(r#"{"id":"eth0","kind":"never","profile":""}"#).unwrap();
        assert_eq!(empty.profile(), None);
    }

    #[test]
    fn test_adapter_rule_entry_refuses_a_zero_priority_and_an_unknown_rule() {
        assert!(
            serde_json::from_str::<AdapterRuleEntry>(
                r#"{"id":"eth0","kind":"prefer","priority":0}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<AdapterRuleEntry>(r#"{"id":"eth0","kind":"always"}"#).is_err()
        );
        assert!(serde_json::from_str::<AdapterRuleEntry>(r#"{"id":"","kind":"never"}"#).is_err());
    }

    #[test]
    fn test_set_replaces_in_place_and_adds_at_the_end() {
        let mut rules = AdapterRules::new();

        assert!(rules.set(entry("eth0", prefer(1))));
        assert!(rules.set(entry("wlan0", AdapterRule::Never)));
        assert!(rules.set(entry("ETH0", prefer(3))));
        assert!(!rules.set(entry("eth0", prefer(3))));

        assert_eq!(
            rules.entries(),
            [entry("eth0", prefer(3)), entry("wlan0", AdapterRule::Never)]
        );
    }

    #[test]
    fn test_an_automatic_rule_takes_the_adapters_rule_away() {
        let mut rules = AdapterRules::new();
        rules.set(entry("eth0", prefer(1)));

        assert!(!rules.set(entry("eth1", AdapterRule::Automatic)));
        assert!(rules.set(entry("eth0", AdapterRule::Automatic)));

        assert!(rules.is_empty());
        assert_eq!(rules.rule_for(&id("eth0"), None), AdapterRule::Automatic);
    }

    #[test]
    fn test_clear_says_whether_the_adapter_had_a_rule() {
        let mut rules = AdapterRules::new();
        rules.set(entry("eth0", AdapterRule::Never));

        assert!(rules.clear(&id("ETH0"), None));
        assert!(!rules.clear(&id("eth0"), None));
    }

    #[test]
    fn test_a_rule_for_another_profile_is_another_rule() {
        let mut rules = AdapterRules::new();
        rules.set(entry("eth0", prefer(1)));
        rules.set(AdapterRuleEntry::new(
            id("eth0"),
            AdapterRule::Never,
            Some("work".to_owned()),
        ));

        assert_eq!(rules.entries().len(), 2);
        assert_eq!(rules.rule_for(&id("eth0"), None), prefer(1));
        assert_eq!(
            rules.rule_for(&id("eth0"), Some("work")),
            AdapterRule::Never
        );
        assert!(rules.clear(&id("eth0"), Some("work")));
        assert_eq!(rules.rule_for(&id("eth0"), None), prefer(1));
    }

    #[test]
    fn test_stored_rules_read_with_the_last_of_a_repeated_adapter_and_no_automatic_one() {
        let json = r#"[
            {"id":"eth0","kind":"prefer","priority":1},
            {"id":"eth1","kind":"automatic"},
            {"id":"ETH0","kind":"never"}
        ]"#;

        let rules: AdapterRules = serde_json::from_str(json).unwrap();

        assert_eq!(rules.entries(), [entry("eth0", AdapterRule::Never)]);
        assert_eq!(serde_json::to_string(&AdapterRules::new()).unwrap(), "[]");
    }

    #[test]
    fn test_rule_names_are_worded_for_the_cli() {
        assert_eq!(AdapterRule::Automatic.to_string(), "automatic");
        assert_eq!(prefer(2).to_string(), "priority 2");
        assert_eq!(AdapterRule::Never.to_string(), "never");
    }

    #[test]
    fn test_adapter_status_serde_round_trips() {
        let status = AdapterStatus {
            id: id("{3F25}"),
            name: "Ethernet".to_owned(),
            kind: Some(AdapterKind::Wired),
            present: true,
            usable: true,
            rule: prefer(1),
            skipped: Some(AdapterSkip::Failing),
            carries_tunnel: true,
            carries_direct: true,
        };

        let json = serde_json::to_string(&status).unwrap();

        assert_eq!(
            serde_json::from_str::<AdapterStatus>(&json).unwrap(),
            status
        );
    }
}
