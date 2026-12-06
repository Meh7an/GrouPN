//! The import preview.

use shared::{RuleCounts, RuleImport, RuleListKind, SkipReason, SkippedLine};

use crate::{names, strings};

/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImportPreview {
    /// The file as read, sent again for the import itself.
    pub(super) content: Vec<u8>,
    /// How many rules the import adds; nothing to import when 0.
    pub added: u32,
    /// "Import rules from rules.txt?"
    pub title: String,
    /// "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
    pub summary: String,
    /// "3 lines are skipped."; `None` when none is.
    pub skipped_summary: Option<String>,
    /// "Line 7: 300.1.1.1, not a valid address", one per skipped line.
    pub skipped_lines: Vec<String>,
    /// "Import 9 Rules".
    pub import_label: String,
    pub(super) importing: bool,
}

impl RuleImportPreview {
    pub(super) fn new(file_name: &str, content: Vec<u8>, report: &RuleImport) -> Self {
        let added = report.added.total();
        Self {
            content,
            added,
            title: strings::import_rules_title(file_name),
            summary: added_text(report.added),
            skipped_summary: match report.skipped.len() {
                0 => None,
                1 => Some(strings::IMPORT_SKIPPED_ONE.to_owned()),
                count => Some(strings::import_skipped_many(count)),
            },
            skipped_lines: report.skipped.iter().map(line).collect(),
            import_label: if added == 1 {
                strings::IMPORT_RULES_ONE.to_owned()
            } else {
                strings::import_rules_many(added)
            },
            importing: false,
        }
    }

    pub fn can_import(&self) -> bool {
        self.added > 0 && !self.importing
    }

    pub fn has_skipped(&self) -> bool {
        self.skipped_summary.is_some()
    }

    pub fn is_importing(&self) -> bool {
        self.importing
    }
}

/// The short reason a rules-file line is skipped, as the preview lists it.
pub fn reason(skipped: &SkippedLine) -> String {
    match &skipped.reason {
        SkipReason::AlreadyIn(list) => strings::skip_already_in(names::rule_list(*list)),
        SkipReason::Invalid(error) => names::problem(error),
    }
}

fn line(skipped: &SkippedLine) -> String {
    strings::import_skipped_line(skipped.line, &skipped.text, &reason(skipped))
}

fn added_text(added: RuleCounts) -> String {
    let total = added.total();
    if total == 0 {
        return strings::IMPORT_NOTHING_NEW.to_owned();
    }
    let subject = if total == 1 {
        strings::IMPORT_NEW_ONE.to_owned()
    } else {
        strings::import_new_many(total)
    };
    if added.always > 0 && added.never > 0 {
        return strings::import_added_both(&subject, added.always, added.never);
    }
    let list = if added.never > 0 {
        RuleListKind::Never
    } else {
        RuleListKind::Always
    };
    strings::import_added_one(&subject, names::rule_list(list))
}
