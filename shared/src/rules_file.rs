//! The rules file (`groupn-rules/2`): both rule lists as plain UTF-8 text, for import and
//! export.
//!
//! ```text
//! [always]
//! example.com
//! =intranet.example.org
//! 203.0.113.0/24
//! app:/usr/bin/firefox
//! [never]
//! 198.51.100.7
//! app:C:\Program Files\Foo\foo.exe
//! ```
//!
//! A domain matches its subdomains unless `=` comes before it. `app:` before a value names an
//! application by the identifier the OS reports (see [`AppId`](crate::AppId)): an executable's
//! path, or a macOS bundle id. `#` starts a comment, blank lines are ignored, headers ignore
//! case, and CRLF line ends and a byte-order mark are accepted.
//!
//! An application line has no comment at its end, because `#` may be part of a path; a comment
//! on a line of its own works as everywhere.
//!
//! Version 2 adds the `app:` lines to version 1, which has none, so a version 1 file is a valid
//! version 2 file and imports exactly as before. The first line of an export names the version;
//! an import reads every version alike and does not look at it. An agent that only knows
//! version 1 skips the `app:` lines as invalid values and imports the rest.
//!
//! The profile a rule is for is reserved for several profiles: a header may carry it as
//! `[always profile=NAME]`. It is empty in version 2, and a header with no name (`profile=`) is
//! the same as one without the field, meaning the current profile. This version has one profile
//! and skips a section for a named one.

use crate::{
    PRODUCT_NAME,
    error::ValidationError,
    rules::{
        APP_RULE_PREFIX, DomainMatch, RoutingRule, RuleCounts, RuleError, RuleListKind, RuleLists,
    },
};

/// The format's name, written in the first line of every export.
pub const RULES_FILE_FORMAT: &str = "groupn-rules/2";

/// The format before application rules, which an import still reads.
pub const RULES_FILE_FORMAT_V1: &str = "groupn-rules/1";

/// The file name an export suggests.
pub const RULES_FILE_NAME: &str = "groupn-rules.txt";

const EXACT_MARK: char = '=';
const COMMENT_MARK: char = '#';
const PROFILE_KEY: &str = "profile";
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
            let text = value_of(raw);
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
    /// each list's rules in order. A rule for a named profile, which this version never makes,
    /// follows its list under a header that names the profile.
    pub fn to_rules_file(&self) -> String {
        let mut file = format!(
            "{COMMENT_MARK} {PRODUCT_NAME} routing rules ({RULES_FILE_FORMAT})\n\
             {COMMENT_MARK} A domain matches its subdomains too; \"{EXACT_MARK}\" before it \
             matches that domain only.\n\
             {COMMENT_MARK} \"{APP_RULE_PREFIX}\" before a path or an ID names an application.\n"
        );
        for (kind, name) in [
            (RuleListKind::Always, "always"),
            (RuleListKind::Never, "never"),
        ] {
            let rules = self.list(kind);
            file.push_str(&format!("\n[{name}]\n"));
            push_rules(
                &mut file,
                rules.iter().filter(|rule| profile_of(rule).is_none()),
            );
            let mut profiles: Vec<&str> = rules.iter().filter_map(profile_of).collect();
            profiles.sort_unstable();
            profiles.dedup();
            for profile in profiles {
                file.push_str(&format!("\n[{name} {PROFILE_KEY}={profile}]\n"));
                let scoped = rules
                    .iter()
                    .filter(|rule| profile_of(rule) == Some(profile));
                push_rules(&mut file, scoped);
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

/// The line's value: it without its comment, and trimmed. An application line is kept whole, as
/// `#` may be part of a path.
fn value_of(raw: &str) -> &str {
    let line = raw.trim();
    if line.starts_with(APP_RULE_PREFIX) {
        return line;
    }
    line.split(COMMENT_MARK).next().unwrap_or_default().trim()
}

/// Writes `rules` one per line.
fn push_rules<'a>(file: &mut String, rules: impl Iterator<Item = &'a RoutingRule>) {
    for rule in rules {
        if matches!(rule, RoutingRule::Domain(_)) {
            file.push(EXACT_MARK);
        }
        file.push_str(&format!("{rule}\n"));
    }
}

/// The profile a rule is for; `None` is the current profile.
fn profile_of(rule: &RoutingRule) -> Option<&str> {
    match rule {
        RoutingRule::App(rule) => rule.profile(),
        RoutingRule::Domain(_)
        | RoutingRule::DomainSuffix(_)
        | RoutingRule::Ip(_)
        | RoutingRule::Cidr(_) => None,
    }
}

/// Returns the name inside `[...]`, or `None` when the line is not a header.
fn header(text: &str) -> Option<&str> {
    text.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

/// The list a header names, for the current profile: `always` or `never`, with `profile=` and
/// no name after it at most. `None` for another name, or a header for a named profile.
fn list_named(header: &str) -> Option<RuleListKind> {
    let mut words = header.split_whitespace();
    let name = words.next()?;
    let kind = if name.eq_ignore_ascii_case("always") {
        RuleListKind::Always
    } else if name.eq_ignore_ascii_case("never") {
        RuleListKind::Never
    } else {
        return None;
    };
    let current_profile = |field: &str| {
        field
            .split_once('=')
            .is_some_and(|(key, value)| key.eq_ignore_ascii_case(PROFILE_KEY) && value.is_empty())
    };
    match (words.next(), words.next()) {
        (None, _) => Some(kind),
        (Some(field), None) if current_profile(field) => Some(kind),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::AppRule, error::TextProblem};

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
        assert!(file.starts_with("# GrouPN routing rules (groupn-rules/2)\n"));
        assert!(file.contains("\n[always]\nexample.com\n=intranet.example.org\n"));
        assert!(file.ends_with("\n[never]\n203.0.113.0/24\n"));

        let mut imported = RuleLists::new();
        let import = imported.import(file.as_bytes());
        assert!(import.skipped.is_empty());
        assert_eq!(imported, lists);
    }

    const V1_FILE: &str = "# GrouPN routing rules (groupn-rules/1)\n\
        # A domain matches its subdomains too; \"=\" before it matches that domain only.\n\
        \n[always]\nexample.com\n=intranet.example.org\n203.0.113.0/24\n\
        \n[never]\nmedia.example.com\n198.51.100.7\n";

    #[test]
    fn test_import_reads_a_version_1_file_as_before() {
        let mut lists = RuleLists::new();

        let import = lists.import(V1_FILE.as_bytes());

        assert!(import.skipped.is_empty());
        assert_eq!(
            import.added,
            RuleCounts {
                always: 3,
                never: 2
            }
        );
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
        assert_eq!(RULES_FILE_FORMAT_V1, "groupn-rules/1");
    }

    #[test]
    fn test_export_of_lists_without_apps_has_the_sections_of_a_version_1_file() {
        let mut lists = RuleLists::new();
        lists.import(V1_FILE.as_bytes());

        let file = lists.to_rules_file();

        let sections = |text: &str| {
            text.split_once("\n[always]")
                .map(|(_, rest)| rest.to_owned())
        };
        assert_eq!(sections(&file), sections(V1_FILE));
    }

    #[test]
    fn test_import_adds_app_lines_to_their_lists() {
        let mut lists = RuleLists::new();
        let file = "[always]\napp:/usr/bin/firefox\nexample.com\n\
                    [never]\napp:C:\\Program Files\\Foo\\foo.exe\napp:com.apple.Safari\n";

        let import = lists.import(file.as_bytes());

        assert!(import.skipped.is_empty());
        assert_eq!(
            import.added,
            RuleCounts {
                always: 2,
                never: 2
            }
        );
        assert_eq!(
            lists.list(RuleListKind::Never),
            [
                rule(r"app:C:\Program Files\Foo\foo.exe"),
                rule("app:com.apple.Safari")
            ]
        );
    }

    #[test]
    fn test_import_app_line_keeps_a_hash_and_spaces_inside_the_path() {
        let mut lists = RuleLists::new();
        let file = "[always]\n# a comment\n  app:/opt/C#/My App/run  \n  # another\n";

        let import = lists.import(file.as_bytes());

        assert!(import.skipped.is_empty());
        assert_eq!(
            lists.list(RuleListKind::Always),
            [rule("app:/opt/C#/My App/run")]
        );
    }

    #[test]
    fn test_import_skips_app_lines_that_repeat_or_are_not_valid() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Never, rule("app:/usr/bin/a"))
            .unwrap();
        let file = "[always]\napp:/usr/bin/a\napp:/usr/bin/b\napp:/usr/bin/b\napp:\napp:  \n";

        let import = lists.import(file.as_bytes());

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
                    2,
                    "app:/usr/bin/a",
                    SkipReason::AlreadyIn(RuleListKind::Never)
                ),
                skipped(
                    4,
                    "app:/usr/bin/b",
                    SkipReason::AlreadyIn(RuleListKind::Always)
                ),
                skipped(
                    5,
                    "app:",
                    SkipReason::Invalid(ValidationError::AppId(TextProblem::Empty))
                ),
                skipped(
                    6,
                    "app:",
                    SkipReason::Invalid(ValidationError::AppId(TextProblem::Empty))
                ),
            ]
        );
    }

    #[test]
    fn test_import_app_line_outside_a_list_is_skipped_like_any_rule() {
        let mut lists = RuleLists::new();

        let import = lists.import(b"app:/usr/bin/a\n");

        assert_eq!(
            import.skipped,
            [skipped(
                1,
                "app:/usr/bin/a",
                SkipReason::Invalid(ValidationError::RuleOutsideList)
            )]
        );
        assert!(lists.is_empty());
    }

    #[test]
    fn test_import_accepts_bom_and_crlf_around_app_lines() {
        let mut lists = RuleLists::new();
        let mut file = UTF8_BOM.to_vec();
        file.extend_from_slice(
            b"# GrouPN routing rules (groupn-rules/2)\r\n[always]\r\napp:/usr/bin/firefox\r\n\
              \r\n[Never]\r\napp:C:\\Apps\\a.exe\r\n",
        );

        let import = lists.import(&file);

        assert!(import.skipped.is_empty());
        assert_eq!(
            lists.list(RuleListKind::Always),
            [rule("app:/usr/bin/firefox")]
        );
        assert_eq!(
            lists.list(RuleListKind::Never),
            [rule(r"app:C:\Apps\a.exe")]
        );
    }

    #[test]
    fn test_import_treats_the_same_windows_path_typed_two_ways_as_one_rule() {
        let mut lists = RuleLists::new();
        let file = "[always]\napp:C:\\Apps\\a.exe\n[never]\napp:c:/apps/A.EXE\n";

        let import = lists.import(file.as_bytes());

        assert_eq!(
            import.skipped,
            [skipped(
                4,
                r"app:c:/apps/A.EXE",
                SkipReason::AlreadyIn(RuleListKind::Always)
            )]
        );
    }

    #[test]
    fn test_export_then_import_keeps_app_rules_in_order() {
        let mut lists = RuleLists::new();
        for (kind, value) in [
            (RuleListKind::Always, "example.com"),
            (RuleListKind::Always, "app:/usr/bin/firefox"),
            (RuleListKind::Always, r"app:C:\Program Files\Foo\foo.exe"),
            (RuleListKind::Never, "app:com.apple.Safari"),
            (RuleListKind::Never, "app:/opt/C#/run"),
        ] {
            lists.add(kind, rule(value)).unwrap();
        }

        let file = lists.to_rules_file();

        assert!(file.contains(
            "\n[always]\nexample.com\napp:/usr/bin/firefox\napp:C:\\Program Files\\Foo\\foo.exe\n"
        ));
        let mut imported = RuleLists::new();
        let import = imported.import(file.as_bytes());
        assert!(import.skipped.is_empty());
        assert_eq!(imported, lists);
    }

    #[test]
    fn test_import_reads_a_header_with_an_empty_profile_as_the_current_one() {
        let mut lists = RuleLists::new();
        let file = "[always profile=]\napp:/usr/bin/a\n[NEVER Profile=]\napp:/usr/bin/b\n";

        let import = lists.import(file.as_bytes());

        assert!(import.skipped.is_empty());
        assert_eq!(lists.list(RuleListKind::Always), [rule("app:/usr/bin/a")]);
        assert_eq!(lists.list(RuleListKind::Never), [rule("app:/usr/bin/b")]);
    }

    #[test]
    fn test_import_skips_a_section_for_a_named_profile() {
        let mut lists = RuleLists::new();
        let file = "[always]\napp:/usr/bin/a\n[always profile=work]\napp:/usr/bin/b\n\
                    [never]\napp:/usr/bin/c\n";

        let import = lists.import(file.as_bytes());

        assert_eq!(
            import.skipped,
            [
                skipped(
                    3,
                    "[always profile=work]",
                    SkipReason::Invalid(ValidationError::RuleListHeader {
                        input: "[always profile=work]".to_owned()
                    })
                ),
                skipped(
                    4,
                    "app:/usr/bin/b",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
            ]
        );
        assert_eq!(lists.list(RuleListKind::Always), [rule("app:/usr/bin/a")]);
        assert_eq!(lists.list(RuleListKind::Never), [rule("app:/usr/bin/c")]);
    }

    #[test]
    fn test_export_writes_a_rule_for_a_named_profile_under_its_own_header() {
        let mut lists = RuleLists::new();
        let scoped = RoutingRule::App(AppRule::new(
            "/usr/bin/work".parse().unwrap(),
            Some("work".to_owned()),
        ));
        lists
            .add(RuleListKind::Always, rule("app:/usr/bin/a"))
            .unwrap();
        lists.add(RuleListKind::Always, scoped).unwrap();

        let file = lists.to_rules_file();

        assert!(
            file.contains(
                "\n[always]\napp:/usr/bin/a\n\n[always profile=work]\napp:/usr/bin/work\n"
            )
        );
        let mut imported = RuleLists::new();
        imported.import(file.as_bytes());
        assert_eq!(
            imported.list(RuleListKind::Always),
            [rule("app:/usr/bin/a")]
        );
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
