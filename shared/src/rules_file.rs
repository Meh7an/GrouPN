//! The rules file (`groupn-rules/5`): both rule lists, the adapter rules and the per-app adapter
//! exceptions as plain UTF-8 text, for import and export.
//!
//! ```text
//! [always]
//! example.com
//! =intranet.example.org
//! 203.0.113.0/24
//! app:/usr/bin/firefox
//! [always profile=oracle]
//! app:com.hnc.Discord
//! udp/50000-65535
//! [never]
//! 198.51.100.7
//! app:C:\Program Files\Foo\foo.exe
//! [adapters]
//! prefer 1 {3F2504E0-4F89-11D3-9A0C-0305E82C3301}
//! never aa:bb:cc:dd:ee:ff
//! [app adapters]
//! app:/usr/bin/firefox
//! prefer 1 wlan0
//! prefer 2 eth0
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
//! an import reads every version alike and does not look at it, so a file of a later version
//! imports what this one knows and skips the rest. An agent that only knows version 1 skips the
//! `app:` lines as invalid values and imports the rest.
//!
//! Version 3 adds the `[adapters]` section, one line per adapter: `prefer NUMBER ID` (lower
//! numbers are tried first) or `never ID`, the ID being the rest of the line, kept whole since a
//! name may hold a `#`. An adapter with no line is automatic. A version 2 file is a valid
//! version 3 file; an agent that only knows version 2 skips the section as an unknown header and
//! its lines as outside a list. An adapter line sets the adapter's rule, replacing the one it
//! has, since an adapter has one; a line that changes nothing is not counted.
//!
//! Version 4 adds port lines, `tcp/443` or `udp/50000-65535`, and the hub profile the rules of an
//! *always* section go through: `[always profile=NAME]`, the NAME being a profile's name or its
//! id's text. A header with no name (`profile=`) is the same as one without the field, meaning
//! the selected profile. An export writes the id of a hub this device has not joined, and an
//! import takes any id, so such a rule waits for its hub; a name this device does not know is
//! skipped with its section. A *never* rule goes direct, so its header names no profile, and an
//! `[adapters]` section for a named profile is skipped. A version 3 file is a valid version 4
//! file; an agent that only knows version 3 skips the port lines and the sections that name a
//! profile.
//!
//! Version 5 adds the `[app adapters]` section: an `app:` line, then the adapters that application
//! prefers as `prefer NUMBER ID` lines, lower numbers tried first and the same number in the
//! file's order. It replaces the exception the application has. An application with no such line
//! below it is skipped, and so is a line past the most adapters an exception takes. A version 4
//! file is a valid version 5 file; an agent that only knows version 4 skips the section as an
//! unknown header and its lines as outside a list.

use std::num::NonZeroU16;

use crate::{
    PRODUCT_NAME,
    adapter::{AdapterId, AdapterRule, AdapterRuleEntry, AdapterRules},
    adapter_exception::{AdapterException, AdapterExceptions, MAX_EXCEPTION_ADAPTERS},
    app::AppId,
    error::ValidationError,
    hub_profile::{ProfileId, ProfileNames},
    rules::{
        APP_RULE_PREFIX, DomainMatch, RoutingRule, RuleCounts, RuleError, RuleListKind, RuleLists,
    },
};

/// The format's name, written in the first line of every export.
pub const RULES_FILE_FORMAT: &str = "groupn-rules/5";

/// The format before adapter exceptions, which an import still reads.
pub const RULES_FILE_FORMAT_V4: &str = "groupn-rules/4";

/// The format before port rules and rules for a named profile, which an import still reads.
pub const RULES_FILE_FORMAT_V3: &str = "groupn-rules/3";

/// The format before adapter rules, which an import still reads.
pub const RULES_FILE_FORMAT_V2: &str = "groupn-rules/2";

/// The format before application rules, which an import still reads.
pub const RULES_FILE_FORMAT_V1: &str = "groupn-rules/1";

/// The file name an export suggests.
pub const RULES_FILE_NAME: &str = "groupn-rules.txt";

const EXACT_MARK: char = '=';
const COMMENT_MARK: char = '#';
const PROFILE_KEY: &str = "profile";
const ADAPTERS_SECTION: &str = "adapters";
const EXCEPTIONS_SECTION: [&str; 2] = ["app", ADAPTERS_SECTION];
const PREFER_WORD: &str = "prefer";
const NEVER_WORD: &str = "never";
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

/// What an import of adapter rules or of adapter exceptions applied, or would apply with a dry
/// run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdapterImport {
    /// How many adapters' rules, or applications' exceptions, the file changed.
    pub applied: u32,
    pub skipped: Vec<SkippedLine>,
}

/// What a section header of a rules file names.
enum Header<'a> {
    /// `[always]` or `[never]`, with the profile it names, if any.
    List(RuleListKind, Option<&'a str>),
    /// `[adapters]`; `current_profile` is false for one that names a profile.
    Adapters { current_profile: bool },
    /// `[app adapters]`.
    Exceptions,
    /// Any other header.
    Other,
}

/// Where in the file a line is, for one of the three imports.
enum Section<T> {
    /// No header yet, or one that no import reads.
    Outside,
    /// A section this import reads.
    Read(T),
    /// A section another import reads, whose lines this one passes over.
    Passed,
}

/// The lines of a file with something on them, numbered from 1, each without its comment.
fn lines(content: &[u8]) -> impl Iterator<Item = (u32, String)> {
    let content = content.strip_prefix(UTF8_BOM).unwrap_or(content);
    let text = String::from_utf8_lossy(content).into_owned();
    let numbered: Vec<(u32, String)> = text
        .lines()
        .enumerate()
        .map(|(index, raw)| (u32::try_from(index + 1).unwrap_or(u32::MAX), value_of(raw)))
        .filter(|(_, value)| !value.is_empty())
        .map(|(line, value)| (line, value.to_owned()))
        .collect();
    numbered.into_iter()
}

impl RuleLists {
    /// Adds every rule of a rules file to the end of its list, in file order, and reports the
    /// lines it skipped. An import never removes or moves a rule. The `[adapters]` and
    /// `[app adapters]` sections are not this import's: [`AdapterRules::import`] and
    /// [`AdapterExceptions::import`] read them. No profile's name is known here, as
    /// [`import_with`](Self::import_with) knows them.
    pub fn import(&mut self, content: &[u8]) -> RuleImport {
        self.import_with(content, &ProfileNames::default())
    }

    /// Imports a rules file as [`import`](Self::import) does, on a device whose hub profiles are
    /// `names`, which a section's `profile=` is looked up in.
    pub fn import_with(&mut self, content: &[u8], names: &ProfileNames) -> RuleImport {
        let mut import = RuleImport {
            added: RuleCounts::default(),
            skipped: Vec::new(),
        };
        let mut section = Section::Outside;
        for (line, text) in lines(content) {
            let reason = if let Some(name) = header(&text) {
                section = match header_named(name) {
                    Header::List(kind, None) => Section::Read((kind, None)),
                    Header::List(RuleListKind::Always, Some(key)) => profile_named(key, names)
                        .map_or(Section::Outside, |profile| {
                            Section::Read((RuleListKind::Always, Some(profile)))
                        }),
                    Header::Adapters { .. } | Header::Exceptions => Section::Passed,
                    Header::List(RuleListKind::Never, Some(_)) | Header::Other => Section::Outside,
                };
                matches!(section, Section::Outside).then(|| invalid_header(&text))
            } else {
                match section {
                    Section::Read(target) => {
                        self.import_line(target, &text, &mut import.added).err()
                    }
                    Section::Passed => None,
                    Section::Outside => Some(SkipReason::Invalid(ValidationError::RuleOutsideList)),
                }
            };
            if let Some(reason) = reason {
                import.skipped.push(SkippedLine { line, text, reason });
            }
        }
        import
    }

    /// Writes both lists as a rules file: a short header, then `[always]` and `[never]` with
    /// each list's rules in order. The rules that name a profile follow their list under a header
    /// that names it, by its id.
    pub fn to_rules_file(&self) -> String {
        self.to_rules_file_with(
            &AdapterRules::new(),
            &AdapterExceptions::new(),
            &ProfileNames::default(),
        )
    }

    /// Writes both lists as [`to_rules_file`](Self::to_rules_file) does, with the name `names` has
    /// for a profile, then `adapters` under `[adapters]` and `exceptions` under `[app adapters]`,
    /// when there are any.
    pub fn to_rules_file_with(
        &self,
        adapters: &AdapterRules,
        exceptions: &AdapterExceptions,
        names: &ProfileNames,
    ) -> String {
        let mut file = format!(
            "{COMMENT_MARK} {PRODUCT_NAME} routing rules ({RULES_FILE_FORMAT})\n\
             {COMMENT_MARK} A domain matches its subdomains too; \"{EXACT_MARK}\" before it \
             matches that domain only.\n\
             {COMMENT_MARK} \"{APP_RULE_PREFIX}\" before a path or an ID names an application; \
             \"tcp/443\" and \"udp/50000-65535\" name ports.\n"
        );
        if !adapters.is_empty() {
            file.push_str(&format!(
                "{COMMENT_MARK} \"{PREFER_WORD} NUMBER\" or \"{NEVER_WORD}\" before an adapter's \
                 ID sets its rule; lower numbers are tried first.\n"
            ));
        }
        for (kind, name) in [
            (RuleListKind::Always, "always"),
            (RuleListKind::Never, "never"),
        ] {
            let rules = self.list(kind);
            file.push_str(&format!("\n[{name}]\n"));
            push_rules(
                &mut file,
                rules.iter().filter(|rule| self.via(rule).is_none()),
            );
            let mut profiles: Vec<(String, ProfileId)> = rules
                .iter()
                .filter_map(|rule| self.via(rule))
                .map(|profile| (names.label(profile), profile))
                .collect();
            profiles.sort_unstable();
            profiles.dedup();
            for (label, profile) in profiles {
                file.push_str(&format!("\n[{name} {PROFILE_KEY}={label}]\n"));
                let scoped = rules.iter().filter(|rule| self.via(rule) == Some(profile));
                push_rules(&mut file, scoped);
            }
        }
        adapters.push_section(&mut file);
        exceptions.push_section(&mut file);
        file
    }

    fn import_line(
        &mut self,
        (kind, profile): (RuleListKind, Option<ProfileId>),
        text: &str,
        added: &mut RuleCounts,
    ) -> Result<(), SkipReason> {
        let (value, domain_match) = match text.strip_prefix(EXACT_MARK) {
            Some(rest) => (rest.trim(), DomainMatch::Exact),
            None => (text, DomainMatch::WithSubdomains),
        };
        let rule = RoutingRule::parse(value, domain_match).map_err(SkipReason::Invalid)?;
        self.add(kind, rule.clone()).map_err(|error| match error {
            RuleError::AlreadyInList { list, .. } => SkipReason::AlreadyIn(list),
        })?;
        self.set_via(&rule, profile);
        match kind {
            RuleListKind::Always => added.always += 1,
            RuleListKind::Never => added.never += 1,
        }
        Ok(())
    }
}

impl AdapterRules {
    /// Sets the rule of every adapter an `[adapters]` section of a rules file names, in file
    /// order, and reports the lines it skipped. The lists are not this import's:
    /// [`RuleLists::import`] reads them, and reports a line outside every section.
    pub fn import(&mut self, content: &[u8]) -> AdapterImport {
        let mut import = AdapterImport::default();
        let mut section = Section::Passed;
        for (line, text) in lines(content) {
            let reason = if let Some(name) = header(&text) {
                section = match header_named(name) {
                    Header::Adapters {
                        current_profile: true,
                    } => Section::Read(()),
                    Header::Adapters {
                        current_profile: false,
                    } => Section::Outside,
                    Header::List(..) | Header::Exceptions | Header::Other => Section::Passed,
                };
                matches!(section, Section::Outside).then(|| invalid_header(&text))
            } else {
                match section {
                    Section::Read(()) => self.import_line(&text, &mut import.applied).err(),
                    Section::Outside => Some(SkipReason::Invalid(ValidationError::RuleOutsideList)),
                    Section::Passed => None,
                }
            };
            if let Some(reason) = reason {
                import.skipped.push(SkippedLine { line, text, reason });
            }
        }
        import
    }

    fn import_line(&mut self, text: &str, applied: &mut u32) -> Result<(), SkipReason> {
        let (rule, id) = parse_adapter_line(text).map_err(SkipReason::Invalid)?;
        if self.set(AdapterRuleEntry::new(id, rule, None)) {
            *applied += 1;
        }
        Ok(())
    }

    /// Writes the `[adapters]` sections: one line per adapter with a rule, and a section of its
    /// own for each named profile, which this version never makes. Nothing when there are none.
    fn push_section(&self, file: &mut String) {
        let mut profiles: Vec<Option<&str>> = self.entries().iter().map(|e| e.profile()).collect();
        profiles.sort_unstable();
        profiles.dedup();
        for profile in profiles {
            match profile {
                None => file.push_str(&format!("\n[{ADAPTERS_SECTION}]\n")),
                Some(name) => {
                    file.push_str(&format!("\n[{ADAPTERS_SECTION} {PROFILE_KEY}={name}]\n"));
                }
            }
            for entry in self.entries().iter().filter(|e| e.profile() == profile) {
                match entry.rule() {
                    AdapterRule::Prefer { priority } => {
                        file.push_str(&format!("{PREFER_WORD} {priority} {}\n", entry.id()));
                    }
                    AdapterRule::Never => file.push_str(&format!("{NEVER_WORD} {}\n", entry.id())),
                    AdapterRule::Automatic => {}
                }
            }
        }
    }
}

/// An application of an `[app adapters]` section, while the lines below it are read.
struct ReadException {
    line: u32,
    text: String,
    app: AppId,
    adapters: Vec<(NonZeroU16, AdapterId)>,
}

impl ReadException {
    fn into_exception(mut self) -> Result<AdapterException, SkippedLine> {
        self.adapters.sort_by_key(|(priority, _)| *priority);
        let adapters = self.adapters.into_iter().map(|(_, id)| id);
        AdapterException::new(self.app, adapters).ok_or_else(|| SkippedLine {
            line: self.line,
            reason: SkipReason::Invalid(ValidationError::AdapterLine {
                input: self.text.clone(),
            }),
            text: self.text,
        })
    }
}

impl AdapterExceptions {
    /// Sets the exception of every application an `[app adapters]` section of a rules file names,
    /// in file order, and reports the lines it skipped. The other sections are not this import's,
    /// which passes over them.
    pub fn import(&mut self, content: &[u8]) -> AdapterImport {
        let mut import = AdapterImport::default();
        let mut inside = false;
        let mut current: Option<ReadException> = None;
        for (line, text) in lines(content) {
            if let Some(name) = header(&text) {
                self.finish(current.take(), &mut import);
                inside = matches!(header_named(name), Header::Exceptions);
                continue;
            }
            if !inside {
                continue;
            }
            let read = match text.strip_prefix(APP_RULE_PREFIX) {
                Some(app) => {
                    self.finish(current.take(), &mut import);
                    app.trim().parse().map(|app| {
                        current = Some(ReadException {
                            line,
                            text: text.clone(),
                            app,
                            adapters: Vec::new(),
                        });
                    })
                }
                None => match &mut current {
                    Some(exception) => read_preference(&text, &mut exception.adapters),
                    None => Err(ValidationError::RuleOutsideList),
                },
            };
            if let Err(error) = read {
                import.skipped.push(SkippedLine {
                    line,
                    text,
                    reason: SkipReason::Invalid(error),
                });
            }
        }
        self.finish(current, &mut import);
        import.skipped.sort_by_key(|skipped| skipped.line);
        import
    }

    fn finish(&mut self, read: Option<ReadException>, import: &mut AdapterImport) {
        match read.map(ReadException::into_exception) {
            Some(Ok(exception)) => import.applied += u32::from(self.set(exception)),
            Some(Err(skipped)) => import.skipped.push(skipped),
            None => {}
        }
    }

    /// Writes the `[app adapters]` section, when there is an exception to write.
    fn push_section(&self, file: &mut String) {
        if self.is_empty() {
            return;
        }
        file.push_str(&format!("\n[{}]\n", EXCEPTIONS_SECTION.join(" ")));
        for exception in self.entries() {
            file.push_str(&format!("{APP_RULE_PREFIX}{}\n", exception.app()));
            for (place, id) in exception.adapters().iter().enumerate() {
                file.push_str(&format!("{PREFER_WORD} {} {id}\n", place + 1));
            }
        }
    }
}

/// Reads one `prefer NUMBER ID` line below an application of `[app adapters]`.
fn read_preference(
    text: &str,
    adapters: &mut Vec<(NonZeroU16, AdapterId)>,
) -> Result<(), ValidationError> {
    match parse_adapter_line(text)? {
        (AdapterRule::Prefer { priority }, id) if adapters.len() < MAX_EXCEPTION_ADAPTERS => {
            adapters.push((priority, id));
            Ok(())
        }
        _ => Err(ValidationError::AdapterLine {
            input: text.to_owned(),
        }),
    }
}

/// Reads `prefer NUMBER ID` or `never ID`; the ID is the rest of the line.
fn parse_adapter_line(text: &str) -> Result<(AdapterRule, AdapterId), ValidationError> {
    let malformed = || ValidationError::AdapterLine {
        input: text.to_owned(),
    };
    let (word, rest) = split_word(text).ok_or_else(malformed)?;
    if word.eq_ignore_ascii_case(NEVER_WORD) {
        return Ok((AdapterRule::Never, rest.parse()?));
    }
    if !word.eq_ignore_ascii_case(PREFER_WORD) {
        return Err(malformed());
    }
    let (number, id) = split_word(rest).ok_or_else(malformed)?;
    let priority: NonZeroU16 = number.parse().map_err(|_| malformed())?;
    Ok((AdapterRule::Prefer { priority }, id.parse()?))
}

/// Splits off the first word; what follows it is trimmed, and is empty after a lone word.
fn split_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let (word, rest) = text.split_at(end);
    (!word.is_empty()).then_some((word, rest.trim()))
}

/// Whether `line` is an adapter line, which holds the adapter's ID to its end.
fn is_adapter_line(line: &str) -> bool {
    split_word(line).is_some_and(|(word, rest)| {
        (word.eq_ignore_ascii_case(NEVER_WORD) || word.eq_ignore_ascii_case(PREFER_WORD))
            && !rest.is_empty()
    })
}

/// The line's value: it without its comment, and trimmed. An application line and an adapter
/// line are kept whole, as `#` may be part of a path or a name.
fn value_of(raw: &str) -> &str {
    let line = raw.trim();
    if line.starts_with(APP_RULE_PREFIX) || is_adapter_line(line) {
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

/// The profile a header names: one of `names`, or any hub by its id's text.
fn profile_named(key: &str, names: &ProfileNames) -> Option<ProfileId> {
    names.find(key).or_else(|| key.parse().ok())
}

/// Returns the name inside `[...]`, or `None` when the line is not a header.
fn header(text: &str) -> Option<&str> {
    text.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

/// What a header names: `app adapters`, or `always`, `never` or `adapters`, with the `profile=`
/// field at most after it. The field with no name is the same as none.
fn header_named(header: &str) -> Header<'_> {
    let mut words = header.split_whitespace();
    if words
        .clone()
        .map(str::to_ascii_lowercase)
        .eq(EXCEPTIONS_SECTION)
    {
        return Header::Exceptions;
    }
    let Some(name) = words.next() else {
        return Header::Other;
    };
    let field = words.next();
    if words.next().is_some() {
        return Header::Other;
    }
    // The first `=` ends the key; an id's text may end in one of its own.
    let profile = match field.map(|field| field.split_once('=')) {
        None => None,
        Some(Some((key, value))) if key.eq_ignore_ascii_case(PROFILE_KEY) => {
            Some(value).filter(|value| !value.is_empty())
        }
        Some(_) => return Header::Other,
    };
    if name.eq_ignore_ascii_case(ADAPTERS_SECTION) {
        Header::Adapters {
            current_profile: profile.is_none(),
        }
    } else if name.eq_ignore_ascii_case("always") {
        Header::List(RuleListKind::Always, profile)
    } else if name.eq_ignore_ascii_case("never") {
        Header::List(RuleListKind::Never, profile)
    } else {
        Header::Other
    }
}

fn invalid_header(text: &str) -> SkipReason {
    SkipReason::Invalid(ValidationError::RuleListHeader {
        input: text.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WgPublicKey, error::TextProblem};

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
        assert!(file.starts_with("# GrouPN routing rules (groupn-rules/5)\n"));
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
    fn test_import_skips_a_section_for_a_profile_this_device_does_not_know() {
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

    fn hub(byte: u8) -> ProfileId {
        ProfileId::from_hub_key(WgPublicKey::from_bytes([byte; 32]))
    }

    fn names() -> ProfileNames {
        [(hub(7), "oracle".parse().unwrap())].into_iter().collect()
    }

    #[test]
    fn test_import_sends_a_named_profiles_section_through_it() {
        let mut lists = RuleLists::new();
        let file = format!(
            "[always]\nexample.com\n[Always Profile=Oracle]\napp:com.hnc.Discord\n\
             udp/50000-65535  # voice\n[always profile={}]\n203.0.113.7\n",
            hub(9).to_text()
        );

        let import = lists.import_with(file.as_bytes(), &names());

        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(import.added.always, 4);
        assert_eq!(lists.via(&rule("example.com")), None);
        assert_eq!(lists.via(&rule("app:com.hnc.Discord")), Some(hub(7)));
        assert_eq!(lists.via(&rule("udp/50000-65535")), Some(hub(7)));
        assert_eq!(lists.via(&rule("203.0.113.7")), Some(hub(9)));
    }

    #[test]
    fn test_import_refuses_a_never_section_for_a_named_profile() {
        let mut lists = RuleLists::new();

        let import = lists.import_with(b"[never profile=oracle]\nexample.com\n", &names());

        assert_eq!(import.skipped.len(), 2);
        assert!(lists.is_empty());
    }

    #[test]
    fn test_import_leaves_the_profile_of_a_rule_already_there_alone() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();

        let import = lists.import_with(b"[always profile=oracle]\nexample.com\n", &names());

        assert_eq!(
            import.skipped[0].reason,
            SkipReason::AlreadyIn(RuleListKind::Always)
        );
        assert_eq!(lists.via(&rule("example.com")), None);
    }

    #[test]
    fn test_export_writes_the_rules_of_each_profile_under_its_own_header() {
        let mut lists = RuleLists::new();
        for value in [
            "app:/usr/bin/a",
            "app:/usr/bin/work",
            "tcp/443",
            "x.example",
        ] {
            lists.add(RuleListKind::Always, rule(value)).unwrap();
        }
        lists.set_via(&rule("app:/usr/bin/work"), Some(hub(7)));
        lists.set_via(&rule("x.example"), Some(hub(9)));

        let file =
            lists.to_rules_file_with(&AdapterRules::new(), &AdapterExceptions::new(), &names());

        assert!(file.contains("\n[always]\napp:/usr/bin/a\ntcp/443\n"));
        assert!(file.contains("\n[always profile=oracle]\napp:/usr/bin/work\n"));
        assert!(file.contains(&format!(
            "\n[always profile={}]\nx.example\n",
            hub(9).to_text()
        )));
        let mut imported = RuleLists::new();
        let import = imported.import_with(file.as_bytes(), &names());
        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(imported.counts(), lists.counts());
        for entry in lists.entries() {
            assert_eq!(imported.via(entry.rule), entry.via, "{}", entry.rule);
        }
    }

    #[test]
    fn test_import_of_a_version_3_file_is_as_before() {
        let mut lists = RuleLists::new();
        let file = "# GrouPN routing rules (groupn-rules/3)\n[always]\nexample.com\n\
                    [adapters]\nnever eth0\n";

        let import = lists.import_with(file.as_bytes(), &names());

        assert!(import.skipped.is_empty());
        assert_eq!(lists.via(&rule("example.com")), None);
        assert_eq!(RULES_FILE_FORMAT_V3, "groupn-rules/3");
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

    fn adapter_id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    fn prefer(number: u16) -> AdapterRule {
        AdapterRule::Prefer {
            priority: NonZeroU16::new(number).unwrap(),
        }
    }

    fn adapter_entry(text: &str, rule: AdapterRule) -> AdapterRuleEntry {
        AdapterRuleEntry::new(adapter_id(text), rule, None)
    }

    const V2_FILE: &str = "# GrouPN routing rules (groupn-rules/2)\n\
        \n[always]\nexample.com\napp:/usr/bin/firefox\n\
        \n[always profile=]\napp:/usr/bin/a\n\
        \n[never]\n198.51.100.7\napp:C:\\Program Files\\Foo\\foo.exe\n";

    #[test]
    fn test_a_version_2_file_imports_in_both_imports_as_before() {
        let mut lists = RuleLists::new();
        let mut adapters = AdapterRules::new();

        let import = lists.import(V2_FILE.as_bytes());
        let adapter_import = adapters.import(V2_FILE.as_bytes());

        assert!(import.skipped.is_empty());
        assert_eq!(
            import.added,
            RuleCounts {
                always: 3,
                never: 2
            }
        );
        assert_eq!(adapter_import, AdapterImport::default());
        assert!(adapters.is_empty());
        assert_eq!(RULES_FILE_FORMAT_V2, "groupn-rules/2");
    }

    #[test]
    fn test_a_file_of_a_later_version_imports_what_this_one_knows() {
        let file = "# GrouPN routing rules (groupn-rules/9)\n[always]\nexample.com\n\
                    [adapters]\nnever eth0\n[teleport]\nsomewhere\n";
        let mut lists = RuleLists::new();
        let mut adapters = AdapterRules::new();

        let import = lists.import(file.as_bytes());
        let adapter_import = adapters.import(file.as_bytes());

        assert_eq!(import.added.always, 1);
        assert_eq!(
            import.skipped,
            [
                skipped(
                    6,
                    "[teleport]",
                    SkipReason::Invalid(ValidationError::RuleListHeader {
                        input: "[teleport]".to_owned()
                    })
                ),
                skipped(
                    7,
                    "somewhere",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
            ]
        );
        assert_eq!(adapter_import.applied, 1);
        assert!(adapter_import.skipped.is_empty());
    }

    #[test]
    fn test_the_lists_import_leaves_the_adapters_section_alone() {
        let mut lists = RuleLists::new();
        let file = "[always]\nexample.com\n[adapters]\nprefer 1 eth0\nnever wlan0\n\
                    [adapters profile=work]\nnever eth1\n[never]\n198.51.100.7\n";

        let import = lists.import(file.as_bytes());

        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(
            import.added,
            RuleCounts {
                always: 1,
                never: 1
            }
        );
    }

    #[test]
    fn test_adapter_import_sets_each_line_in_order_and_keeps_the_whole_id() {
        let mut adapters = AdapterRules::new();
        let file = "[always]\nexample.com\n[adapters]\n# mine\nprefer 2 {3F25-0001}\n\
                    PREFER 1 Wi-Fi #2\nNever AA:BB:CC:DD:EE:FF\n  never   Ethernet 3  \n";

        let import = adapters.import(file.as_bytes());

        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(import.applied, 4);
        assert_eq!(
            adapters.entries(),
            [
                adapter_entry("{3F25-0001}", prefer(2)),
                adapter_entry("Wi-Fi #2", prefer(1)),
                adapter_entry("aa:bb:cc:dd:ee:ff", AdapterRule::Never),
                adapter_entry("Ethernet 3", AdapterRule::Never),
            ]
        );
    }

    #[test]
    fn test_adapter_import_replaces_a_rule_and_counts_only_what_changed() {
        let mut adapters = AdapterRules::new();
        adapters.set(adapter_entry("eth0", prefer(1)));
        adapters.set(adapter_entry("eth1", AdapterRule::Never));

        let import = adapters.import(b"[adapters]\nprefer 1 eth0\nprefer 5 eth1\nnever eth2\n");

        assert_eq!(import.applied, 2);
        assert!(import.skipped.is_empty());
        assert_eq!(adapters.rule_for(&adapter_id("eth1"), None), prefer(5));
        assert_eq!(adapters.entries().len(), 3);
    }

    #[test]
    fn test_adapter_import_skips_lines_it_cannot_read_and_says_why() {
        let mut adapters = AdapterRules::new();
        let file = "[adapters]\nprefer x eth0\nprefer 0 eth0\nprefer 70000 eth0\nprefer 2\n\
                    sometimes eth0\nnever\n";

        let import = adapters.import(file.as_bytes());

        let malformed = |line, text: &str| {
            skipped(
                line,
                text,
                SkipReason::Invalid(ValidationError::AdapterLine {
                    input: text.to_owned(),
                }),
            )
        };
        assert_eq!(
            import.skipped,
            [
                malformed(2, "prefer x eth0"),
                malformed(3, "prefer 0 eth0"),
                malformed(4, "prefer 70000 eth0"),
                skipped(
                    5,
                    "prefer 2",
                    SkipReason::Invalid(ValidationError::AdapterId(TextProblem::Empty))
                ),
                malformed(6, "sometimes eth0"),
                skipped(
                    7,
                    "never",
                    SkipReason::Invalid(ValidationError::AdapterId(TextProblem::Empty))
                ),
            ]
        );
        assert_eq!(import.applied, 0);
        assert!(adapters.is_empty());
    }

    #[test]
    fn test_adapter_import_skips_a_section_for_a_named_profile() {
        let mut adapters = AdapterRules::new();
        let file = "[adapters]\nnever eth0\n[adapters profile=work]\nnever eth1\n\
                    [adapters profile=]\nnever eth2\n";

        let import = adapters.import(file.as_bytes());

        assert_eq!(
            import.skipped,
            [
                skipped(
                    3,
                    "[adapters profile=work]",
                    SkipReason::Invalid(ValidationError::RuleListHeader {
                        input: "[adapters profile=work]".to_owned()
                    })
                ),
                skipped(
                    4,
                    "never eth1",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
            ]
        );
        assert_eq!(adapters.entries().len(), 2);
    }

    #[test]
    fn test_export_with_adapters_then_import_gives_the_same_lists_and_adapters() {
        let mut lists = RuleLists::new();
        lists
            .add(RuleListKind::Always, rule("example.com"))
            .unwrap();
        let mut adapters = AdapterRules::new();
        adapters.set(adapter_entry("{3F25}", prefer(1)));
        adapters.set(adapter_entry("Wi-Fi #2", AdapterRule::Never));

        let file = lists.to_rules_file_with(
            &adapters,
            &AdapterExceptions::new(),
            &ProfileNames::default(),
        );

        assert!(file.contains("(groupn-rules/5)"));
        assert!(
            file.ends_with("\n[adapters]\nprefer 1 {3F25}\nnever Wi-Fi #2\n"),
            "{file}"
        );
        let mut imported_lists = RuleLists::new();
        let mut imported_adapters = AdapterRules::new();
        let import = imported_lists.import(file.as_bytes());
        let adapter_import = imported_adapters.import(file.as_bytes());
        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert!(
            adapter_import.skipped.is_empty(),
            "{:?}",
            adapter_import.skipped
        );
        assert_eq!(imported_lists, lists);
        assert_eq!(imported_adapters, adapters);
    }

    #[test]
    fn test_export_without_adapters_has_no_adapters_section() {
        let mut lists = RuleLists::new();
        lists.import(V2_FILE.as_bytes());

        let file = lists.to_rules_file_with(
            &AdapterRules::new(),
            &AdapterExceptions::new(),
            &ProfileNames::default(),
        );

        assert!(!file.contains("adapters"));
        assert_eq!(file, lists.to_rules_file());
    }

    #[test]
    fn test_export_writes_an_adapter_rule_for_a_named_profile_under_its_own_header() {
        let mut adapters = AdapterRules::new();
        adapters.set(adapter_entry("eth0", prefer(1)));
        adapters.set(AdapterRuleEntry::new(
            adapter_id("eth1"),
            AdapterRule::Never,
            Some("work".to_owned()),
        ));

        let file = RuleLists::new().to_rules_file_with(
            &adapters,
            &AdapterExceptions::new(),
            &ProfileNames::default(),
        );

        assert!(
            file.ends_with("\n[adapters]\nprefer 1 eth0\n\n[adapters profile=work]\nnever eth1\n")
        );
        let mut imported = AdapterRules::new();
        imported.import(file.as_bytes());
        assert_eq!(imported.entries(), [adapter_entry("eth0", prefer(1))]);
    }

    fn exception(app: &str, adapters: &[&str]) -> AdapterException {
        let adapters = adapters.iter().map(|id| adapter_id(id));
        AdapterException::new(app.parse().unwrap(), adapters).unwrap()
    }

    #[test]
    fn test_export_with_exceptions_then_import_gives_the_same_ones() {
        let mut exceptions = AdapterExceptions::new();
        exceptions.set(exception("/usr/bin/firefox", &["wlan0", "Ethernet #2"]));
        exceptions.set(exception(r"C:\Apps\a # b\foo.exe", &["{3F25}"]));

        let file = RuleLists::new().to_rules_file_with(
            &AdapterRules::new(),
            &exceptions,
            &ProfileNames::default(),
        );

        assert!(
            file.ends_with(
                "\n[app adapters]\napp:/usr/bin/firefox\nprefer 1 wlan0\nprefer 2 Ethernet #2\n\
                 app:C:\\Apps\\a # b\\foo.exe\nprefer 1 {3F25}\n"
            ),
            "{file}"
        );
        let mut imported = AdapterExceptions::new();
        let import = imported.import(file.as_bytes());
        assert_eq!(import.applied, 2);
        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(imported, exceptions);
        assert_eq!(imported.import(file.as_bytes()).applied, 0);
    }

    #[test]
    fn test_the_other_imports_pass_over_exceptions_and_the_exceptions_import_over_theirs() {
        let file = b"[always]\napp:/usr/bin/a\n[adapters]\nnever eth0\n\
                     [App Adapters]\napp:/usr/bin/b\nprefer 1 wlan0\n[never]\napp:/usr/bin/c\n";
        let mut lists = RuleLists::new();
        let mut adapters = AdapterRules::new();
        let mut exceptions = AdapterExceptions::new();

        let import = lists.import(file);
        let adapter_import = adapters.import(file);
        let exception_import = exceptions.import(file);

        assert!(import.skipped.is_empty(), "{:?}", import.skipped);
        assert_eq!(
            import.added,
            RuleCounts {
                always: 1,
                never: 1
            }
        );
        assert_eq!(adapter_import.applied, 1);
        assert!(adapter_import.skipped.is_empty());
        assert_eq!(exception_import.applied, 1);
        assert!(exception_import.skipped.is_empty());
        assert_eq!(exceptions.entries(), [exception("/usr/bin/b", &["wlan0"])]);
    }

    #[test]
    fn test_exceptions_import_orders_by_number_and_says_what_it_skips() {
        let malformed = |line, text: &str| {
            skipped(
                line,
                text,
                SkipReason::Invalid(ValidationError::AdapterLine {
                    input: text.to_owned(),
                }),
            )
        };
        let file = b"[app adapters]\nprefer 1 eth9\napp:a\nprefer 2 eth0\nprefer 1 wlan0\n\
                     never eth1\napp:none\napp:b\nprefer 1 1\nprefer 1 2\nprefer 1 3\n\
                     prefer 1 4\nprefer 1 5\n";
        let mut exceptions = AdapterExceptions::new();

        let import = exceptions.import(file);

        assert_eq!(
            import.skipped,
            [
                skipped(
                    2,
                    "prefer 1 eth9",
                    SkipReason::Invalid(ValidationError::RuleOutsideList)
                ),
                malformed(6, "never eth1"),
                malformed(7, "app:none"),
                malformed(13, "prefer 1 5"),
            ]
        );
        assert_eq!(import.applied, 2);
        assert_eq!(
            exceptions.entries(),
            [
                exception("a", &["wlan0", "eth0"]),
                exception("b", &["1", "2", "3", "4"]),
            ]
        );
    }

    #[test]
    fn test_a_version_4_file_imports_as_before() {
        let file = format!("# GrouPN routing rules ({RULES_FILE_FORMAT_V4})\n[never]\ntcp/443\n");
        let mut lists = RuleLists::new();
        let mut exceptions = AdapterExceptions::new();

        let import = lists.import(file.as_bytes());

        assert_eq!(import.added.never, 1);
        assert!(import.skipped.is_empty());
        assert_eq!(exceptions.import(file.as_bytes()), AdapterImport::default());
        assert_eq!(RULES_FILE_FORMAT_V4, "groupn-rules/4");
    }
}
