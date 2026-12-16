//! One rule on the Rules view.

use shared::{AppId, RoutingRule, RuleListKind};

use super::text;
use crate::{apps::AppLook, names, strings};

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

    /// The app an app rule names; `None` for a domain or address rule.
    pub fn app(&self) -> Option<&AppId> {
        match &self.rule {
            RoutingRule::App(app) => Some(app.id()),
            _ => None,
        }
    }

    /// How an app rule's row reads, from how its app looks on this device. `running_outside`
    /// says a process of the app runs outside its list's group; `not_enforceable` that the agent
    /// cannot apply the rule here at all.
    pub fn app_text(
        &self,
        look: &AppLook,
        running_outside: bool,
        not_enforceable: bool,
    ) -> AppRowText {
        let line = strings::app_rule_line(&look.detail);
        let note = if not_enforceable {
            Some(strings::APP_NOT_ENFORCEABLE.to_owned())
        } else if look.is_snap {
            Some(strings::APP_SNAP_NOT_HELD.to_owned())
        } else if running_outside {
            Some(strings::APP_RUNNING_NOW.to_owned())
        } else {
            self.app()
                .and_then(|app| look.start_command(app))
                .map(|command| strings::app_start_with(&command))
        };
        let spoken = [
            Some(self.tag_name),
            Some(look.name.as_str()),
            Some(line.as_str()),
        ]
        .into_iter()
        .chain([note.as_deref()])
        .flatten()
        .collect::<Vec<_>>()
        .join(strings::NAME_SEPARATOR);
        AppRowText {
            accessible_name: spoken,
            options_name: strings::rule_options(&look.name),
            remove_label: strings::rule_remove(&look.name),
            start_command: self.app().and_then(|app| look.start_command(app)),
            title: look.name.clone(),
            line,
            note,
        }
    }
}

/// An app rule's row texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRowText {
    /// "Firefox".
    pub title: String,
    /// "App · /usr/bin/firefox".
    pub line: String,
    /// "Running now. Quit it and open it again so the rule applies.", or how to start a
    /// program that has no menu entry.
    pub note: Option<String>,
    /// The command a Copy Command item copies, for a program without a menu entry.
    pub start_command: Option<String>,
    pub accessible_name: String,
    pub options_name: String,
    pub remove_label: String,
}

impl RuleRow {
    /// An address or range, which the row sets in a monospace face.
    pub fn is_address(&self) -> bool {
        !self.rule.is_domain()
    }
}
