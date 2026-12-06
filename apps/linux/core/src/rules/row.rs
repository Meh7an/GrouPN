//! One rule on the Rules view.

use shared::{RoutingRule, RuleListKind};

use super::text;
use crate::{names, strings};

/// One rule on the Rules view, in the order the router decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    pub rule: RoutingRule,
    pub list: RuleListKind,
    pub value: String,
    /// The rule tag's word: "Always" or "Never".
    pub tag: &'static str,
    /// The tag as a screen reader says it: "Always via VPN".
    pub tag_name: &'static str,
    /// "And subdomains · overrides example.com".
    pub detail: String,
    /// The row as a screen reader says it, the list first.
    pub accessible_name: String,
    /// The row's menu button: "More options for example.com".
    pub options_name: String,
    /// "Move to Never via VPN".
    pub move_label: String,
    /// "Remove example.com".
    pub remove_label: String,
}

impl RuleRow {
    /// The row for `rule`; `overrides` is the rule of the other list it wins over, if any.
    pub(super) fn new(
        rule: &RoutingRule,
        list: RuleListKind,
        overrides: Option<&RoutingRule>,
    ) -> Self {
        let value = rule.to_string();
        let kind = text::kind(rule);
        let detail = match overrides {
            Some(broader) => {
                [kind, &strings::rule_overrides(&broader.to_string())].join(strings::LINE_SEPARATOR)
            }
            None => kind.to_owned(),
        };
        let tag_name = names::rule_list(list);
        Self {
            rule: rule.clone(),
            list,
            tag: match list {
                RuleListKind::Always => strings::RULE_TAG_ALWAYS,
                RuleListKind::Never => strings::RULE_TAG_NEVER,
            },
            tag_name,
            accessible_name: [tag_name, &value, &detail].join(strings::NAME_SEPARATOR),
            options_name: strings::rule_options(&value),
            move_label: strings::rule_move_to(names::rule_list(text::other(list))),
            remove_label: strings::rule_remove(&value),
            detail,
            value,
        }
    }

    pub fn is_always(&self) -> bool {
        self.list == RuleListKind::Always
    }

    /// An address or range, which the row sets in a monospace face.
    pub fn is_address(&self) -> bool {
        !self.rule.is_domain()
    }
}
