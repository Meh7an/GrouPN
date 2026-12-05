//! The rules file (`groupn-rules/1`): both rule lists as plain UTF-8 text, for import and
//! export.
//!
//! ```text
//! [always]
//! example.com
//! =intranet.example.org
//! 203.0.113.0/24
//! [never]
//! 198.51.100.7
//! ```
//!
//! A domain matches its subdomains unless `=` comes before it. `#` starts a comment, blank lines
//! are ignored, headers ignore case, and CRLF line ends and a byte-order mark are accepted.

use crate::{
    PRODUCT_NAME,
    error::ValidationError,
    rules::{DomainMatch, RoutingRule, RuleCounts, RuleError, RuleListKind, RuleLists},
};

/// The format's name, written in the first line of every export.
pub const RULES_FILE_FORMAT: &str = "groupn-rules/1";

/// The file name an export suggests.
pub const RULES_FILE_NAME: &str = "groupn-rules.txt";

const EXACT_MARK: char = '=';
const COMMENT_MARK: char = '#';
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// What a rules-file import adds, or would add with a dry run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImport {
    pub added: RuleCounts,
    pub skipped: Vec<SkippedLine>,
}

/// A line of a rules file that an import skips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLine {
    /// The line number, from 1.
    pub line: u32,
    /// The line's value, as the file has it, without its comment.
    pub text: String,
    pub reason: SkipReason,
}

/// Why an import skips a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The rule is in this list already, or earlier in the same file.
    AlreadyIn(RuleListKind),
    /// The value is not a valid rule, or the line is not under a list's header.
    Invalid(ValidationError),
}

impl RuleLists {
    /// Adds every rule of a rules file to the end of its list, in file order, and reports the
    /// lines it skipped. An import never removes or moves a rule.
    pub fn import(&mut self, content: &[u8]) -> RuleImport {
        let content = content.strip_prefix(UTF8_BOM).unwrap_or(content);
        let mut import = RuleImport {
            added: RuleCounts::default(),
            skipped: Vec::new(),
        };
        let mut list = None;
        for (index, raw) in String::from_utf8_lossy(content).lines().enumerate() {
            let text = raw.split(COMMENT_MARK).next().unwrap_or_default().trim();
            if text.is_empty() {
                continue;
            }
            let reason = if let Some(header) = header(text) {
                list = list_named(header);
                list.is_none().then(|| {
                    SkipReason::Invalid(ValidationError::RuleListHeader {
                        input: text.to_owned(),
                    })
                })
            } else {
                list.map_or(
                    Some(SkipReason::Invalid(ValidationError::RuleOutsideList)),
                    |kind| self.import_line(kind, text, &mut import.added).err(),
                )
            };
            if let Some(reason) = reason {
                import.skipped.push(SkippedLine {
                    line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                    text: text.to_owned(),
                    reason,
                });
            }
        }
        import
    }

    /// Writes both lists as a rules file: a short header, then `[always]` and `[never]` with
    /// each list's rules in order.
    pub fn to_rules_file(&self) -> String {
        let mut file = format!(
            "{COMMENT_MARK} {PRODUCT_NAME} routing rules ({RULES_FILE_FORMAT})\n\
             {COMMENT_MARK} A domain matches its subdomains too; \"{EXACT_MARK}\" before it \
             matches that domain only.\n"
        );
        for (kind, name) in [
            (RuleListKind::Always, "always"),
            (RuleListKind::Never, "never"),
        ] {
            file.push_str(&format!("\n[{name}]\n"));
            for rule in self.list(kind) {
                if matches!(rule, RoutingRule::Domain(_)) {
                    file.push(EXACT_MARK);
                }
                file.push_str(&format!("{rule}\n"));
            }
        }
        file
    }

    fn import_line(
        &mut self,
        kind: RuleListKind,
        text: &str,
        added: &mut RuleCounts,
    ) -> Result<(), SkipReason> {
        let (value, domain_match) = match text.strip_prefix(EXACT_MARK) {
            Some(rest) => (rest.trim(), DomainMatch::Exact),
            None => (text, DomainMatch::WithSubdomains),
        };
        let rule = RoutingRule::parse(value, domain_match).map_err(SkipReason::Invalid)?;
        self.add(kind, rule).map_err(|error| match error {
            RuleError::AlreadyInList { list, .. } => SkipReason::AlreadyIn(list),
        })?;
        match kind {
            RuleListKind::Always => added.always += 1,
            RuleListKind::Never => added.never += 1,
        }
        Ok(())
    }
}

/// Returns the name inside `[...]`, or `None` when the line is not a header.
fn header(text: &str) -> Option<&str> {
    text.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

fn list_named(name: &str) -> Option<RuleListKind> {
    if name.eq_ignore_ascii_case("always") {
        Some(RuleListKind::Always)
    } else if name.eq_ignore_ascii_case("never") {
        Some(RuleListKind::Never)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(input: &str) -> RoutingRule {
        RoutingRule::parse(input, DomainMatch::WithSubdomains).unwrap()
    }

    fn exact(input: &str) -> RoutingRule {
        RoutingRule::parse(input, DomainMatch::Exact).unwrap()
    }

    fn skipped(line: u32, text: &str, reason: SkipReason) -> SkippedLine {
        SkippedLine {
            line,
            text: text.to_owned(),
            reason,
        }
    }

    #[test]
    fn test_import_adds_each_kind_to_its_list_in_file_order() {
        let mut lists = RuleLists::new();
        let file = "# mine\n[always]\nexample.com\n=intranet.example.org\n\
                    203.0.113.0/24\n\n[never]\nmedia.example.com  # streaming\n198.51.100.7\n";
        let import = lists.import(file.as_bytes());
        assert_eq!(
            import.added,
            RuleCounts {
                always: 3,
                never: 2
            }
        );
        assert!(import.skipped.is_empty());
        assert_eq!(
            lists.list(RuleListKind::Always),
            [
                rule("example.com"),
                exact("intranet.example.org"),
                rule("203.0.113.0/24")
            ]
        );
        assert_eq!(
            lists.list(RuleListKind::Never),
            [rule("media.example.com"), rule("198.51.100.7")]
        );
    }

    #[test]
    fn test_import_skips_rules_already_in_either_list_or_earlier_in_the_file() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Never, rule("198.51.100.7"))
            .unwrap();
        let import = lists.import(b"[always]\nexample.com\n198.51.100.7\nEXAMPLE.com\n");
        assert_eq!(
            import.added,
            RuleCounts {
                always: 1,
                never: 0
            }
        );
        assert_eq!(
            import.skipped,
            [
                skipped(
                    3,
                    "198.51.100.7",
                    SkipReason::AlreadyIn(RuleListKind::Never)
                ),
                skipped(
                    4,
                    "EXAMPLE.com",
                    SkipReason::AlreadyIn(RuleListKind::Always)
                ),
            ]
        );
    }

    #[test]
    fn test_import_skips_invalid_values_and_lines_outside_a_list() {
        let mut lists = RuleLists::new();
        let import =
            lists.import(b"stray.example\n[sometimes]\nlost.example\n[never]\n300.1.1.1\n");
        assert_eq!(import.added, RuleCounts::default());
        assert_eq!(
            import.skipped,
            [
                skipped(
                    1,
                    "stray.example",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
                skipped(
                    2,
                    "[sometimes]",
                    SkipReason::Invalid(ValidationError::RuleListHeader {
                        input: "[sometimes]".to_owned()
                    })
                ),
                skipped(
                    3,
                    "lost.example",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
                skipped(
                    5,
                    "300.1.1.1",
                    SkipReason::Invalid(ValidationError::Address {
                        input: "300.1.1.1".to_owned()
                    })
                ),
            ]
        );
        assert!(lists.is_empty());
    }

    #[test]
    fn test_import_accepts_bom_crlf_and_header_case() {
        let mut lists = RuleLists::new();
        let mut file = UTF8_BOM.to_vec();
        file.extend_from_slice(b"[ Always ]\r\nexample.com\r\n[NEVER]\r\n= media.example.com\r\n");
        let import = lists.import(&file);
        assert_eq!(
            import.added,
            RuleCounts {
                always: 1,
                never: 1
            }
        );
        assert!(import.skipped.is_empty());
        assert_eq!(
            lists.list(RuleListKind::Never),
            [exact("media.example.com")]
        );
    }

    #[test]
    fn test_export_then_import_gives_the_same_lists() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();
        lists
            .add(RuleListKind::Always, exact("intranet.example.org"))
            .unwrap();
        lists
            .add(RuleListKind::Never, rule("203.0.113.0/24"))
            .unwrap();
        let file = lists.to_rules_file();
        assert!(file.starts_with("# GrouPN routing rules (groupn-rules/1)\n"));
        assert!(file.contains("\n[always]\nexample.com\n=intranet.example.org\n"));
        assert!(file.ends_with("\n[never]\n203.0.113.0/24\n"));

        let mut imported = RuleLists::new();
        let import = imported.import(file.as_bytes());
        assert!(import.skipped.is_empty());
        assert_eq!(imported, lists);
    }

    #[test]
    fn test_export_of_empty_lists_has_both_headers() {
        let file = RuleLists::new().to_rules_file();
        assert!(file.ends_with("\n[always]\n\n[never]\n"));
        assert_eq!(
            RuleLists::new().import(file.as_bytes()).added,
            RuleCounts::default()
        );
    }
}
