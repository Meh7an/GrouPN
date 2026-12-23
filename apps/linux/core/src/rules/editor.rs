//! The Add Rule and Edit dialogs.

use shared::{DomainMatch, RoutingRule, RuleListKind};

use super::{RuleRow, Through, text};
use crate::{names, strings};

/// The Match choices, in order.
pub const MATCHES: [DomainMatch; 2] = [DomainMatch::WithSubdomains, DomainMatch::Exact];
/// The Add to choices, in order.
pub const LISTS: [RuleListKind; 2] = [RuleListKind::Always, RuleListKind::Never];

/// The Add Rule and Edit dialogs (design/screens/ScreenRules.dc.html): the value, how a domain
/// matches, the list, and the hub an always rule goes through where there are several. The value
/// is checked as the agent checks it, and a rule that either list holds already is refused with
/// where it is. The value says what is wrong only once it was typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleEditor {
    editing: Option<RoutingRule>,
    others: Vec<(RoutingRule, RuleListKind)>,
    value: String,
    domain_match: DomainMatch,
    list: RuleListKind,
    through: Option<Through>,
    typed: bool,
    pub(super) save_error: Option<String>,
    pub(super) saving: bool,
}

impl RuleEditor {
    pub(super) fn new(
        editing: Option<&RuleRow>,
        start_list: RuleListKind,
        others: Vec<(RoutingRule, RuleListKind)>,
        through: Option<Through>,
    ) -> Self {
        Self {
            editing: editing.map(|row| row.rule.clone()),
            others,
            value: editing.map_or_else(String::new, |row| row.value.clone()),
            domain_match: editing.map_or(DomainMatch::WithSubdomains, |row| {
                text::domain_match(&row.rule)
            }),
            list: editing.map_or(start_list, |row| row.list),
            through,
            typed: editing.is_some(),
            save_error: None,
            saving: false,
        }
    }

    /// The short Match label a toggle shows: "And Subdomains".
    pub fn match_label(domain_match: DomainMatch) -> &'static str {
        match domain_match {
            DomainMatch::WithSubdomains => strings::RULE_MATCH_SUBDOMAINS_SHORT,
            DomainMatch::Exact => strings::RULE_MATCH_EXACT_SHORT,
        }
    }

    /// The Match choice in full, as a screen reader says it: "This domain and its subdomains".
    pub fn match_name(domain_match: DomainMatch) -> &'static str {
        match domain_match {
            DomainMatch::WithSubdomains => strings::RULE_MATCH_SUBDOMAINS,
            DomainMatch::Exact => strings::RULE_MATCH_EXACT,
        }
    }

    /// The Add to choice in full: "Always via VPN, even while GrouPN is off".
    pub fn list_description(list: RuleListKind) -> String {
        match list {
            RuleListKind::Always => strings::rule_add_to_always(),
            RuleListKind::Never => strings::RULE_ADD_TO_NEVER.to_owned(),
        }
    }

    pub fn is_new(&self) -> bool {
        self.editing.is_none()
    }

    /// The rule this dialog edits; `None` for a new one.
    pub fn editing(&self) -> Option<&RoutingRule> {
        self.editing.as_ref()
    }

    pub fn title(&self) -> String {
        self.editing.as_ref().map_or_else(
            || strings::ADD_RULE.to_owned(),
            |rule| strings::edit_rule_title(&rule.to_string()),
        )
    }

    pub fn save_label(&self) -> &'static str {
        if self.is_new() {
            strings::ADD
        } else {
            strings::SAVE
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn domain_match(&self) -> DomainMatch {
        self.domain_match
    }

    pub fn list(&self) -> RuleListKind {
        self.list
    }

    pub fn set_value(&mut self, value: &str) {
        self.value = value.to_owned();
        self.typed = true;
    }

    pub fn set_domain_match(&mut self, domain_match: DomainMatch) {
        self.domain_match = domain_match;
    }

    pub fn set_list(&mut self, list: RuleListKind) {
        self.list = list;
    }

    /// The Through field; `None` with one hub, and for a never rule, which goes direct.
    pub fn through(&self) -> Option<&Through> {
        self.through
            .as_ref()
            .filter(|_| self.list == RuleListKind::Always)
    }

    pub fn set_through(&mut self, index: usize) {
        if let Some(through) = &mut self.through {
            through.choose(index);
        }
    }

    /// The Match choice shows only for a domain; addresses and ports ignore it.
    pub fn is_match_shown(&self) -> bool {
        !text::looks_like_address(&self.value)
    }

    /// Whether the note on what port rules cover shows.
    pub fn is_ports_note_shown(&self) -> bool {
        text::looks_like_ports(&self.value)
    }

    /// What is wrong with the value; shown once it was typed in.
    pub fn value_error(&self) -> Option<String> {
        self.problem().filter(|_| self.typed)
    }

    /// Why the agent refused the last save; `None` before one.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_valid(&self) -> bool {
        self.problem().is_none()
    }

    pub fn can_save(&self) -> bool {
        self.is_valid() && !self.saving
    }

    /// The value to send, trimmed; `None` while the form is not valid.
    pub fn build(&self) -> Option<String> {
        self.is_valid().then(|| self.value.trim().to_owned())
    }

    fn problem(&self) -> Option<String> {
        match text::parse(&self.value, self.domain_match) {
            Ok(rule) => self.conflict(&rule),
            Err(error) => Some(error),
        }
    }

    fn conflict(&self, rule: &RoutingRule) -> Option<String> {
        let &(_, list) = self.others.iter().find(|(other, _)| other == rule)?;
        let value = rule.to_string();
        let name = names::rule_list(list);
        Some(if list == self.list {
            strings::rule_already_in_same(&value, name)
        } else {
            strings::rule_already_in_other(&value, name)
        })
    }
}
