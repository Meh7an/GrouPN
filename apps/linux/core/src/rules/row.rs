//! One rule on the Rules view.

use shared::{AppId, RoutingRule, RuleListKind};

use super::text;
use crate::{apps::AppLook, hubs::RuleHub, names, strings};

/// What an *always* rule's row says of the hub the rule goes through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RowHub {
    /// Nothing: a *never* rule, or a device with one hub.
    Unsaid,
    /// The rule names no hub, on a device with several.
    Selected,
    Named(RuleHub),
}

/// The line under a rule whose hub does not simply carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowProblem {
    pub text: String,
    /// The rule is skipped now: the line shows as a warning.
    pub is_warning: bool,
}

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
    /// "And subdomains · overrides example.com", then the hub where there are several.
    pub detail: String,
    /// "selected hub" or "through office"; an app rule's line ends with it too.
    pub through: Option<String>,
    /// "Skipped: office can't be reached".
    pub problem: Option<RowProblem>,
    /// The rule's hub was removed, so the rule does nothing: its tag is drawn faint.
    pub is_inactive: bool,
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
        hub: &RowHub,
    ) -> Self {
        let value = rule.to_string();
        let overrides = overrides.map(|broader| strings::rule_overrides(&broader.to_string()));
        let (through, problem) = hub_texts(hub);
        let detail = [
            Some(text::kind(rule)),
            overrides.as_deref(),
            through.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(strings::LINE_SEPARATOR);
        let tag_name = names::rule_list(list);
        let spoken: Vec<&str> = [tag_name, &value, &detail]
            .into_iter()
            .chain(problem.as_ref().map(|problem| problem.text.as_str()))
            .collect();
        Self {
            rule: rule.clone(),
            list,
            tag: match list {
                RuleListKind::Always => strings::RULE_TAG_ALWAYS,
                RuleListKind::Never => strings::RULE_TAG_NEVER,
            },
            tag_name,
            accessible_name: spoken.join(strings::NAME_SEPARATOR),
            options_name: strings::rule_options(&value),
            move_label: strings::rule_move_to(names::rule_list(text::other(list))),
            remove_label: strings::rule_remove(&value),
            is_inactive: *hub == RowHub::Named(RuleHub::Removed),
            detail,
            through,
            problem,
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
    /// cannot apply the rule here at all; `prefers` names the app's own adapters, if it has some.
    pub fn app_text(
        &self,
        look: &AppLook,
        running_outside: bool,
        not_enforceable: bool,
        prefers: Option<String>,
    ) -> AppRowText {
        let line = strings::app_rule_line(&look.detail);
        let line = match &self.through {
            Some(through) => [&line, through.as_str()].join(strings::LINE_SEPARATOR),
            None => line,
        };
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
        .chain([
            prefers.as_deref(),
            self.problem.as_ref().map(|problem| problem.text.as_str()),
            note.as_deref(),
        ])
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
            prefers,
            note,
            can_have_adapters: !look.is_snap,
        }
    }
}

/// The row's words on the hub, and its problem line.
fn hub_texts(hub: &RowHub) -> (Option<String>, Option<RowProblem>) {
    let (name, text, is_warning) = match hub {
        RowHub::Unsaid => return (None, None),
        RowHub::Selected => return (Some(strings::RULE_SELECTED_HUB.to_owned()), None),
        RowHub::Named(RuleHub::Through(name)) => return (Some(strings::rule_through(name)), None),
        RowHub::Named(RuleHub::OffButUsed(name)) => {
            (Some(name), strings::rule_hub_off(name), false)
        }
        RowHub::Named(RuleHub::Skipped(name)) => {
            (Some(name), strings::rule_hub_skipped(name), true)
        }
        RowHub::Named(RuleHub::Removed) => (None, strings::RULE_HUB_REMOVED.to_owned(), false),
    };
    (
        name.map(|name| strings::rule_through(name)),
        Some(RowProblem { text, is_warning }),
    )
}

/// An app rule's row texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRowText {
    /// "Firefox".
    pub title: String,
    /// "App · /usr/bin/firefox".
    pub line: String,
    /// "Prefers Wi-Fi", for an app with adapters of its own.
    pub prefers: Option<String>,
    /// "Running now. Quit it and open it again so the rule applies.", or how to start a
    /// program that has no menu entry.
    pub note: Option<String>,
    /// Whether the app can prefer adapters of its own: a Snap app leaves GrouPN's group.
    pub can_have_adapters: bool,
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
