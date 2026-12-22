//! How [`RuleLists`] are saved (v0.3 M2.2). An agent of 0.2.x refuses a whole state file for one
//! rule of a kind it does not know, and drops a field it does not know inside `rules` at its next
//! write. So `rules` holds what 0.2.x knows, as it always has, and a field beside it, which that
//! agent keeps untouched, holds the rest: port rules, and rules that name a profile. After a
//! rollback and an upgrade both are there again.

use serde::{Deserialize, Serialize};

use crate::{
    hub_profile::ProfileId,
    rules::{RoutingRule, RuleError, RuleListKind, RuleLists},
};

/// The two fields the lists are saved as.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedRules {
    rules: KnownLists,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    newer_rules: Vec<NewerRule>,
}

/// The rules every version reads.
#[derive(Clone, Default, Serialize, Deserialize)]
struct KnownLists {
    #[serde(default)]
    always: Vec<RoutingRule>,
    #[serde(default)]
    never: Vec<RoutingRule>,
}

/// A rule 0.2.x does not read.
#[derive(Clone, Serialize, Deserialize)]
struct NewerRule {
    list: RuleListKind,
    /// Its place in the whole list, from 0.
    position: usize,
    rule: RoutingRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<ProfileId>,
}

impl From<RuleLists> for SavedRules {
    fn from(lists: RuleLists) -> Self {
        let mut rules = KnownLists::default();
        let mut newer_rules = Vec::new();
        for list in [RuleListKind::Always, RuleListKind::Never] {
            for (position, rule) in lists.list(list).iter().enumerate() {
                let profile = lists.via(rule);
                if rule.is_port() || profile.is_some() {
                    newer_rules.push(NewerRule {
                        list,
                        position,
                        rule: rule.clone(),
                        profile,
                    });
                    continue;
                }
                match list {
                    RuleListKind::Always => rules.always.push(rule.clone()),
                    RuleListKind::Never => rules.never.push(rule.clone()),
                }
            }
        }
        Self { rules, newer_rules }
    }
}

impl TryFrom<SavedRules> for RuleLists {
    type Error = RuleError;

    fn try_from(saved: SavedRules) -> Result<Self, Self::Error> {
        let mut lists = Self::new();
        for rule in saved.rules.always {
            lists.add(RuleListKind::Always, rule)?;
        }
        for rule in saved.rules.never {
            lists.add(RuleListKind::Never, rule)?;
        }
        for newer in saved.newer_rules {
            // A rule already in a list was added by a 0.2.x agent after this one was saved, so it
            // is the user's last word.
            if lists
                .insert(newer.list, newer.position, newer.rule.clone())
                .is_ok()
            {
                lists.set_via(&newer.rule, newer.profile);
            }
        }
        Ok(lists)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{DomainMatch, WgPublicKey};

    fn rule(input: &str) -> RoutingRule {
        RoutingRule::parse(input, DomainMatch::WithSubdomains).unwrap()
    }

    fn hub(byte: u8) -> ProfileId {
        ProfileId::from_hub_key(WgPublicKey::from_bytes([byte; 32]))
    }

    /// Two rules of 0.2.x with a port rule and a rule for a hub among them.
    fn mixed() -> RuleLists {
        let mut lists = RuleLists::new();
        for value in ["udp/50000-65535", "example.com", "app:discord", "1.2.3.4"] {
            lists.add(RuleListKind::Always, rule(value)).unwrap();
        }
        lists.add(RuleListKind::Never, rule("tcp/25")).unwrap();
        assert!(lists.set_via(&rule("app:discord"), Some(hub(7))));
        lists
    }

    #[test]
    fn test_saved_rules_keep_the_known_field_readable_by_0_2() {
        let saved = serde_json::to_value(mixed()).unwrap();

        assert_eq!(
            saved["rules"],
            json!({
                "always": [{"domain_suffix": "example.com"}, {"ip": "1.2.3.4"}],
                "never": [],
            })
        );
        assert_eq!(
            saved["newer_rules"],
            json!([
                {"list": "always", "position": 0, "rule": {"port": "udp/50000-65535"}},
                {
                    "list": "always",
                    "position": 2,
                    "rule": {"app": {"id": "discord"}},
                    "profile": hub(7).to_text(),
                },
                {"list": "never", "position": 0, "rule": {"port": "tcp/25"}},
            ])
        );
    }

    #[test]
    fn test_saved_rules_round_trip_in_order_with_their_profiles() {
        let saved = serde_json::to_value(mixed()).unwrap();

        assert_eq!(serde_json::from_value::<RuleLists>(saved).unwrap(), mixed());
    }

    #[test]
    fn test_saved_rules_of_0_2_alone_write_no_other_field() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();

        let saved = serde_json::to_value(&lists).unwrap();

        assert_eq!(saved.as_object().unwrap().len(), 1);
        assert_eq!(serde_json::from_value::<RuleLists>(saved).unwrap(), lists);
    }

    #[test]
    fn test_saved_rules_after_0_2_changed_its_own_keep_the_newer_ones() {
        let mut saved = serde_json::to_value(mixed()).unwrap();
        saved["rules"] = json!({"always": [], "never": [{"ip": "5.6.7.8"}]});

        let lists: RuleLists = serde_json::from_value(saved).unwrap();

        assert_eq!(
            lists.list(RuleListKind::Always),
            [rule("udp/50000-65535"), rule("app:discord")]
        );
        assert_eq!(
            lists.list(RuleListKind::Never),
            [rule("tcp/25"), rule("5.6.7.8")]
        );
        assert_eq!(lists.via(&rule("app:discord")), Some(hub(7)));
    }

    #[test]
    fn test_saved_rules_of_one_target_follow_what_0_2_wrote() {
        let mut saved = serde_json::to_value(mixed()).unwrap();
        saved["rules"]["never"] = json!([{"app": {"id": "discord"}}]);

        let lists: RuleLists = serde_json::from_value(saved).unwrap();

        assert_eq!(lists.find(&rule("app:discord")), Some(RuleListKind::Never));
        assert_eq!(lists.via(&rule("app:discord")), None);
    }

    #[test]
    fn test_saved_rules_without_their_field_are_refused() {
        assert!(serde_json::from_value::<RuleLists>(Value::Object(Default::default())).is_err());
    }
}
