//! Per-app routing rules (v0.2 M3.2): how a rule names an application, and how a name the OS
//! reports for a flow's owner is matched against it.
//!
//! A rule names an application the way the OS names it, and nothing else is stored: no icon, no
//! label. On Linux that is the executable's path, on Windows the executable's path, on macOS the
//! bundle id or the executable's path. A bare executable name is accepted too.
//!
//! Matching is a string comparison, done here and nowhere else, with one normalisation per OS
//! ([`AppPlatform`]): Windows ignores case and treats `/` and `\` alike, Linux and macOS compare
//! exactly.

use std::{
    borrow::Cow,
    fmt,
    hash::{Hash, Hasher},
    str::FromStr,
};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{TextProblem, ValidationError},
};

/// The longest application identifier, in characters.
pub const MAX_APP_ID_CHARS: usize = 1024;

/// Applications whose network traffic macOS makes in a process that other applications share, as
/// `com.apple.WebKit.Networking` does for every WebKit client: a flow of that process cannot be
/// told apart by application, so a rule naming one of them cannot be enforced. Safari and the
/// shared process itself, by bundle id and by the paths Safari lives at (the cryptex one is
/// where macOS keeps it since 13). Only what is certain is listed: Mail, Notes and Messages are
/// not, since which of their flows WebKit makes was not measured.
const MACOS_SHARED_NETWORK: [&str; 5] = [
    "com.apple.Safari",
    "com.apple.SafariTechnologyPreview",
    "com.apple.WebKit.Networking",
    "/Applications/Safari.app",
    "/System/Cryptexes/App/System/Applications/Safari.app",
];

/// The OS whose rules for naming an application apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppPlatform {
    Linux,
    Windows,
    MacOs,
}

impl AppPlatform {
    /// The OS this build runs on; any Unix other than macOS counts as Linux.
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// How a rule names an application: the identifier the OS lookup gives for a flow's owner.
///
/// 1 to 1024 characters, no control characters, no space at either end. Two identifiers are the
/// same rule when they are the same text, or both are Windows paths (a drive letter or `\\`
/// first) that differ only in case or in `/` against `\`, so that a rule is in one list once
/// whichever way it was typed.
#[derive(Debug, Clone)]
pub struct AppId(String);

impl AppId {
    /// Returns the identifier as it was given.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The text this identifier is compared by on `platform`: itself on Linux and macOS, in
    /// lowercase with `\` for `/` on Windows.
    pub fn match_key(&self, platform: AppPlatform) -> Cow<'_, str> {
        match platform {
            AppPlatform::Windows => Cow::Owned(windows_key(&self.0)),
            AppPlatform::Linux | AppPlatform::MacOs => Cow::Borrowed(&self.0),
        }
    }

    /// Whether `observed`, the owner the OS reported for a flow, is this application on
    /// `platform`.
    pub fn matches(&self, platform: AppPlatform, observed: &AppId) -> bool {
        self.match_key(platform) == observed.match_key(platform)
    }

    /// Whether no agent on `platform` can enforce a rule naming this application, because its
    /// traffic is made by a process shared with other applications (see
    /// [`MACOS_SHARED_NETWORK`]): macOS only.
    pub fn not_enforceable(&self, platform: AppPlatform) -> bool {
        platform == AppPlatform::MacOs && MACOS_SHARED_NETWORK.contains(&self.0.as_str())
    }

    /// The text two identifiers are the same rule by.
    fn identity(&self) -> Cow<'_, str> {
        if is_windows_path(&self.0) {
            Cow::Owned(windows_key(&self.0))
        } else {
            Cow::Borrowed(&self.0)
        }
    }
}

impl FromStr for AppId {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let problem = if text.is_empty() {
            Some(TextProblem::Empty)
        } else if text.chars().count() > MAX_APP_ID_CHARS {
            Some(TextProblem::TooLong)
        } else if text.chars().any(char::is_control) {
            Some(TextProblem::ControlCharacter)
        } else if text.trim() != text {
            Some(TextProblem::EdgeWhitespace)
        } else {
            None
        };
        match problem {
            Some(problem) => Err(ValidationError::AppId(problem)),
            None => Ok(Self(text.to_owned())),
        }
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq for AppId {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl Eq for AppId {}

impl Hash for AppId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identity().hash(state);
    }
}

serde_via_text!(AppId, as_str);

/// Whether `text` starts like a Windows path: a drive letter and a separator, or `\\`.
fn is_windows_path(text: &str) -> bool {
    match text.as_bytes() {
        [drive, b':', b'\\' | b'/', ..] => drive.is_ascii_alphabetic(),
        [b'\\', b'\\', ..] => true,
        _ => false,
    }
}

fn windows_key(text: &str) -> String {
    text.chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .flat_map(char::to_lowercase)
        .collect()
}

/// A rule for one application, with the profile it is for.
///
/// `profile` is always `None` in v0.2, which has one profile: the rule then applies to the
/// current profile. It is in the stored schema, the contract and the rules file already, so that
/// several profiles need neither a migration nor a wire change.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "UncheckedAppRule")]
pub struct AppRule {
    id: AppId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
}

impl AppRule {
    /// Makes a rule for `id`. An empty profile name means the current profile, as `None` does.
    pub fn new(id: AppId, profile: Option<String>) -> Self {
        Self {
            id,
            profile: profile.filter(|name| !name.is_empty()),
        }
    }

    /// Returns the application the rule names.
    pub fn id(&self) -> &AppId {
        &self.id
    }

    /// Returns the profile the rule is for; `None` is the current profile.
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }
}

#[derive(Deserialize)]
struct UncheckedAppRule {
    id: AppId,
    #[serde(default)]
    profile: Option<String>,
}

impl From<UncheckedAppRule> for AppRule {
    fn from(unchecked: UncheckedAppRule) -> Self {
        Self::new(unchecked.id, unchecked.profile)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn id(text: &str) -> AppId {
        text.parse().unwrap()
    }

    #[test]
    fn test_app_id_accepts_paths_names_and_bundle_ids() {
        for text in [
            "/usr/bin/firefox",
            r"C:\Program Files\Foo\foo.exe",
            "com.apple.Safari",
            "firefox",
            "/opt/Some App/run",
        ] {
            assert_eq!(id(text).as_str(), text);
        }
    }

    #[test]
    fn test_app_id_refuses_empty_long_and_control_characters() {
        let refused = |text: &str| match text.parse::<AppId>() {
            Err(ValidationError::AppId(problem)) => problem,
            other => panic!("{other:?}"),
        };

        assert_eq!(refused(""), TextProblem::Empty);
        assert_eq!(
            refused(&"a".repeat(MAX_APP_ID_CHARS + 1)),
            TextProblem::TooLong
        );
        assert_eq!(refused("/usr/bin/\nfirefox"), TextProblem::ControlCharacter);
        assert_eq!(
            refused("/usr/bin/fire\u{7f}fox"),
            TextProblem::ControlCharacter
        );
        assert_eq!(refused(" /usr/bin/firefox"), TextProblem::EdgeWhitespace);
        assert_eq!(refused("/usr/bin/firefox "), TextProblem::EdgeWhitespace);
        assert!("a".repeat(MAX_APP_ID_CHARS).parse::<AppId>().is_ok());
    }

    #[test]
    fn test_app_id_length_counts_characters_not_bytes() {
        let wide = "\u{e9}".repeat(MAX_APP_ID_CHARS);

        assert!(wide.parse::<AppId>().is_ok());
    }

    #[test]
    fn test_matches_is_exact_on_linux_and_macos() {
        for platform in [AppPlatform::Linux, AppPlatform::MacOs] {
            let rule = id("/usr/bin/Firefox");

            assert!(rule.matches(platform, &id("/usr/bin/Firefox")));
            assert!(!rule.matches(platform, &id("/usr/bin/firefox")));
            assert!(!rule.matches(platform, &id("/usr/bin/Firefox/")));
            assert!(!id("com.apple.Safari").matches(platform, &id("com.apple.safari")));
        }
    }

    #[test]
    fn test_webkit_shared_applications_are_not_enforceable_on_macos_only() {
        for text in [
            "com.apple.Safari",
            "com.apple.WebKit.Networking",
            "/Applications/Safari.app",
        ] {
            assert!(id(text).not_enforceable(AppPlatform::MacOs), "{text}");
            assert!(!id(text).not_enforceable(AppPlatform::Linux), "{text}");
            assert!(!id(text).not_enforceable(AppPlatform::Windows), "{text}");
        }
        for text in [
            "org.mozilla.firefox",
            "com.google.Chrome",
            "/usr/bin/curl",
            "com.apple.safari",
        ] {
            assert!(!id(text).not_enforceable(AppPlatform::MacOs), "{text}");
        }
    }

    #[test]
    fn test_matches_on_windows_ignores_case_and_separator_style() {
        let rule = id(r"C:\Program Files\Foo\foo.exe");
        let windows = AppPlatform::Windows;

        assert!(rule.matches(windows, &id(r"c:\program files\foo\FOO.EXE")));
        assert!(rule.matches(windows, &id("C:/Program Files/Foo/foo.exe")));
        assert!(!rule.matches(windows, &id(r"C:\Program Files\Foo\bar.exe")));
        assert!(!rule.matches(windows, &id(r"D:\Program Files\Foo\foo.exe")));
        assert!(id("Foo.EXE").matches(windows, &id("foo.exe")));
    }

    #[test]
    fn test_same_windows_path_typed_two_ways_is_one_rule() {
        let typed = id(r"C:\Program Files\Foo\foo.exe");
        let other = id("c:/program files/foo/FOO.exe");
        let mut set = HashSet::new();

        assert_eq!(typed, other);
        assert!(set.insert(typed));
        assert!(!set.insert(other));
    }

    #[test]
    fn test_other_identifiers_are_one_rule_only_when_exact() {
        assert_ne!(id("/usr/bin/Firefox"), id("/usr/bin/firefox"));
        assert_ne!(id("com.apple.Safari"), id("com.apple.safari"));
        assert_ne!(id("Foo.exe"), id("foo.exe"));
        assert_eq!(id("/usr/bin/firefox"), id("/usr/bin/firefox"));
    }

    #[test]
    fn test_app_id_serde_is_its_text() {
        let json = serde_json::to_string(&id("/usr/bin/firefox")).unwrap();

        assert_eq!(json, r#""/usr/bin/firefox""#);
        assert_eq!(
            serde_json::from_str::<AppId>(&json).unwrap(),
            id("/usr/bin/firefox")
        );
        assert!(serde_json::from_str::<AppId>(r#""""#).is_err());
        assert!(serde_json::from_str::<AppId>(r#""a\nb""#).is_err());
    }

    #[test]
    fn test_app_rule_empty_profile_is_the_current_profile() {
        let rule = AppRule::new(id("firefox"), Some(String::new()));

        assert_eq!(rule, AppRule::new(id("firefox"), None));
        assert_eq!(rule.profile(), None);
        assert_eq!(
            AppRule::new(id("firefox"), Some("work".to_owned())).profile(),
            Some("work")
        );
    }

    #[test]
    fn test_app_rule_serde_omits_an_empty_profile_and_reads_it_back() {
        let plain = AppRule::new(id("firefox"), None);
        let json = serde_json::to_string(&plain).unwrap();
        assert_eq!(json, r#"{"id":"firefox"}"#);
        assert_eq!(serde_json::from_str::<AppRule>(&json).unwrap(), plain);

        let scoped = AppRule::new(id("firefox"), Some("work".to_owned()));
        let json = serde_json::to_string(&scoped).unwrap();
        assert_eq!(json, r#"{"id":"firefox","profile":"work"}"#);
        assert_eq!(serde_json::from_str::<AppRule>(&json).unwrap(), scoped);

        let empty: AppRule = serde_json::from_str(r#"{"id":"firefox","profile":""}"#).unwrap();
        assert_eq!(empty, plain);
    }

    #[test]
    fn test_app_rule_for_another_profile_is_another_rule() {
        let current = AppRule::new(id("firefox"), None);
        let scoped = AppRule::new(id("firefox"), Some("work".to_owned()));

        assert_ne!(current, scoped);
    }
}
