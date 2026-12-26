//! The import preview.

use contract::{MappingError, v1};
use shared::{RuleCounts, RuleImport, RuleListKind, SkipReason, SkippedLine};

use crate::{names, strings};

/// What an import of a rules file did, or would do with a dry run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub rules: RuleImport,
    /// How many adapters' rules it set.
    pub adapters: u32,
    /// How many apps' own adapters it set.
    pub apps: u32,
}

impl TryFrom<v1::RuleImport> for ImportReport {
    type Error = MappingError;

    fn try_from(import: v1::RuleImport) -> Result<Self, Self::Error> {
        Ok(Self {
            adapters: import.adapters_applied,
            apps: import.exceptions_applied,
            rules: import.try_into()?,
        })
    }
}

impl ImportReport {
    /// "rules for 2 adapters and the adapters of 1 app"; `None` when the file sets neither.
    fn adapters_text(&self) -> Option<String> {
        (self.adapters > 0 || self.apps > 0)
            .then(|| strings::import_adapters_what(self.adapters, self.apps))
    }

    /// The line the view shows after the import: "Added 3 rules. Set the adapters of 2 apps."
    pub(super) fn notice(&self) -> String {
        let adapters = self.adapters_text();
        let rules = match self.rules.added.total() {
            0 if adapters.is_some() => None,
            1 => Some(strings::RULES_IMPORTED_ONE.to_owned()),
            total => Some(strings::rules_imported_many(total)),
        };
        rules
            .into_iter()
            .chain(adapters.map(|what| strings::imported_adapters(&what)))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImportPreview {
    /// The file as read, sent again for the import itself.
    pub(super) content: Vec<u8>,
    /// Whether the file changes anything here.
    has_changes: bool,
    /// "Import rules from rules.txt?"
    pub title: String,
    /// "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
    pub summary: String,
    /// "The adapters of 2 apps will be set. …"; `None` when the file sets none.
    pub adapters: Option<String>,
    /// "3 lines are skipped."; `None` when none is.
    pub skipped_summary: Option<String>,
    /// "Line 7: 300.1.1.1, not a valid address", one per skipped line.
    pub skipped_lines: Vec<String>,
    /// "Import 9 Rules", or "Import Adapters" for a file that holds only those.
    pub import_label: String,
    pub(super) importing: bool,
}

impl RuleImportPreview {
    pub(super) fn new(file_name: &str, content: Vec<u8>, report: &ImportReport) -> Self {
        let added = report.rules.added;
        let adapters = report.adapters_text().map(|what| {
            format!(
                "{} {}",
                strings::import_adapters_set(&what),
                strings::IMPORT_ADAPTER_WAITS
            )
        });
        let summary = match added_text(added) {
            Some(text) => text,
            None if adapters.is_some() => strings::IMPORT_NO_NEW_RULES.to_owned(),
            None => strings::IMPORT_NOTHING_NEW.to_owned(),
        };
        let import_label = match added.total() {
            0 if adapters.is_some() => strings::IMPORT_ADAPTERS.to_owned(),
            1 => strings::IMPORT_RULES_ONE.to_owned(),
            total => strings::import_rules_many(total),
        };
        Self {
            content,
            has_changes: added.total() > 0 || adapters.is_some(),
            title: strings::import_rules_title(file_name),
            summary,
            adapters,
            skipped_summary: match report.rules.skipped.len() {
                0 => None,
                1 => Some(strings::IMPORT_SKIPPED_ONE.to_owned()),
                count => Some(strings::import_skipped_many(count)),
            },
            skipped_lines: report.rules.skipped.iter().map(line).collect(),
            import_label,
            importing: false,
        }
    }

    pub fn can_import(&self) -> bool {
        self.has_changes && !self.importing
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

/// What the file adds to the lists; `None` when it adds nothing.
fn added_text(added: RuleCounts) -> Option<String> {
    let subject = match added.total() {
        0 => return None,
        1 => strings::IMPORT_NEW_ONE.to_owned(),
        total => strings::import_new_many(total),
    };
    if added.always > 0 && added.never > 0 {
        return Some(strings::import_added_both(
            &subject,
            added.always,
            added.never,
        ));
    }
    let list = if added.never > 0 {
        RuleListKind::Never
    } else {
        RuleListKind::Always
    };
    Some(strings::import_added_one(&subject, names::rule_list(list)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(always: u32, adapters: u32, apps: u32) -> (RuleImportPreview, ImportReport) {
        let report = ImportReport {
            rules: RuleImport {
                added: RuleCounts { always, never: 0 },
                skipped: Vec::new(),
            },
            adapters,
            apps,
        };
        (
            RuleImportPreview::new("rules.txt", Vec::new(), &report),
            report,
        )
    }

    #[test]
    fn test_a_file_with_only_adapters_can_be_imported() {
        let (shown, report) = preview(0, 2, 1);

        assert_eq!(
            shown.summary,
            "There are no new always or never rules in this file."
        );
        assert_eq!(
            shown.adapters.as_deref(),
            Some(
                "Rules for 2 adapters and the adapters of 1 app will be set. An adapter this \
                 device doesn't have waits until it is connected."
            )
        );
        assert_eq!(shown.import_label, "Import Adapters");
        assert!(shown.can_import());
        assert_eq!(
            report.notice(),
            "Set rules for 2 adapters and the adapters of 1 app."
        );
    }

    #[test]
    fn test_rules_and_adapters_are_both_counted() {
        let (shown, report) = preview(3, 0, 2);

        assert_eq!(
            shown.summary,
            "3 new rules will be added to Always via VPN."
        );
        assert!(
            shown
                .adapters
                .unwrap()
                .starts_with("The adapters of 2 apps will be set.")
        );
        assert_eq!(shown.import_label, "Import 3 Rules");
        assert_eq!(
            report.notice(),
            "Added 3 rules. Set the adapters of 2 apps."
        );
        assert_eq!(preview(0, 1, 0).1.notice(), "Set a rule for 1 adapter.");
        assert_eq!(preview(1, 0, 0).1.notice(), "Added 1 rule.");
    }

    #[test]
    fn test_the_agents_counts_are_read() {
        let message = contract::rule_import_to_proto(preview(1, 0, 0).1.rules, 2, 3);

        let report = ImportReport::try_from(message).unwrap();

        assert_eq!((report.adapters, report.apps), (2, 3));
        assert_eq!(report.rules.added.always, 1);
    }
}
