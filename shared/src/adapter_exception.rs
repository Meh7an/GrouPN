//! Per-app adapter exceptions (v0.3 M4.1): the network adapters one application prefers over the
//! device-wide order of the adapter rules.
//!
//! An exception says only which adapter an application's connections leave by. Where they go, direct
//! or through a hub, stays with the rules and the profile. Its adapters are tried in the order they
//! are listed; while none of them can carry traffic, the device-wide order decides, as it does for
//! every other application.
//!
//! An exception overrides a *never* rule for the adapters it names, as the more specific setting of
//! the two, but never leads into GrouPN's own tunnel.

use serde::{Deserialize, Serialize};

use crate::{
    adapter::{AdapterId, AdapterSkip},
    app::AppId,
    hub_profile::ProfileId,
};

/// The most adapters one exception lists.
pub const MAX_EXCEPTION_ADAPTERS: usize = 4;

/// The adapters one application prefers, the first tried first.
///
/// It lists 1 to [`MAX_EXCEPTION_ADAPTERS`] adapters, each once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "UncheckedException")]
pub struct AdapterException {
    app: AppId,
    adapters: Vec<AdapterId>,
}

impl AdapterException {
    /// Makes an exception for `app`. An adapter listed twice keeps its first place. `None` when
    /// `adapters` holds none, or more than [`MAX_EXCEPTION_ADAPTERS`].
    pub fn new(app: AppId, adapters: impl IntoIterator<Item = AdapterId>) -> Option<Self> {
        let mut distinct: Vec<AdapterId> = Vec::new();
        for adapter in adapters {
            if !distinct.contains(&adapter) {
                distinct.push(adapter);
            }
        }
        (1..=MAX_EXCEPTION_ADAPTERS)
            .contains(&distinct.len())
            .then_some(Self {
                app,
                adapters: distinct,
            })
    }

    /// Returns the application the exception is for.
    pub fn app(&self) -> &AppId {
        &self.app
    }

    /// Returns the adapters it prefers, the first tried first.
    pub fn adapters(&self) -> &[AdapterId] {
        &self.adapters
    }
}

#[derive(Deserialize)]
struct UncheckedException {
    app: AppId,
    adapters: Vec<AdapterId>,
}

impl TryFrom<UncheckedException> for AdapterException {
    type Error = String;

    fn try_from(unchecked: UncheckedException) -> Result<Self, Self::Error> {
        Self::new(unchecked.app, unchecked.adapters)
            .ok_or_else(|| format!("an exception lists 1 to {MAX_EXCEPTION_ADAPTERS} adapters"))
    }
}

/// A device's exceptions: at most one per application, in the order they were first set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<AdapterException>")]
pub struct AdapterExceptions(Vec<AdapterException>);

impl AdapterExceptions {
    /// Returns no exceptions, which leaves every application on the device-wide order.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the exceptions in the order they were first set.
    pub fn entries(&self) -> &[AdapterException] {
        &self.0
    }

    /// Whether no application has an exception.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns `app`'s exception.
    pub fn get(&self, app: &AppId) -> Option<&AdapterException> {
        self.0.iter().find(|exception| exception.app == *app)
    }

    /// Sets an application's exception, in the old one's place when it has one, at the end
    /// otherwise. Returns whether anything changed.
    pub fn set(&mut self, exception: AdapterException) -> bool {
        match self.0.iter_mut().find(|kept| kept.app == exception.app) {
            Some(kept) if *kept == exception => false,
            Some(kept) => {
                *kept = exception;
                true
            }
            None => {
                self.0.push(exception);
                true
            }
        }
    }

    /// Takes `app`'s exception away. Returns whether it had one.
    pub fn clear(&mut self, app: &AppId) -> bool {
        let before = self.0.len();
        self.0.retain(|exception| exception.app != *app);
        self.0.len() != before
    }
}

impl From<Vec<AdapterException>> for AdapterExceptions {
    /// Reads stored exceptions, setting them one after another: a repeated application keeps its
    /// last one.
    fn from(entries: Vec<AdapterException>) -> Self {
        let mut exceptions = Self::new();
        for entry in entries {
            exceptions.set(entry);
        }
        exceptions
    }
}

/// One adapter an exception prefers, as the status shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferredAdapter {
    pub id: AdapterId,
    /// The adapter's name as the OS shows it; empty when it is not present.
    pub name: String,
    pub present: bool,
    /// Why the application's new connections do not use it now; `None` while they may, and for
    /// an adapter that is not present. [`AdapterSkip::Failing`] means that a direct connection
    /// failed through it and then worked through another adapter, a moment ago.
    pub skipped: Option<AdapterSkip>,
    /// The hubs that did not answer through it a moment ago but did through another adapter:
    /// connections to them leave by the next adapter for a while, whatever `skipped` says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_hubs: Vec<ProfileId>,
}

/// One exception as the status shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterExceptionStatus {
    pub app: AppId,
    /// The adapters it prefers, the first tried first.
    pub adapters: Vec<PreferredAdapter>,
    /// The adapter new direct connections of the application leave by, when it is one of
    /// `adapters`; `None` while the device-wide order decides.
    pub in_use: Option<AdapterId>,
    /// Whether this agent cannot act on it at all, whatever the enforcement: the application's
    /// traffic is made by a process that other applications share (macOS: Safari).
    #[serde(default)]
    pub not_enforceable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(text: &str) -> AppId {
        text.parse().unwrap()
    }

    fn ids(texts: &[&str]) -> Vec<AdapterId> {
        texts.iter().map(|text| text.parse().unwrap()).collect()
    }

    fn exception(name: &str, adapters: &[&str]) -> AdapterException {
        AdapterException::new(app(name), ids(adapters)).unwrap()
    }

    #[test]
    fn test_an_exception_keeps_the_order_and_drops_a_repeated_adapter() {
        let made = exception("/usr/bin/firefox", &["wlan0", "eth0", "WLAN0"]);

        assert_eq!(made.adapters(), ids(&["wlan0", "eth0"]));
    }

    #[test]
    fn test_an_exception_needs_one_to_four_adapters() {
        let none = AdapterException::new(app("a"), ids(&[]));
        let five = AdapterException::new(app("a"), ids(&["1", "2", "3", "4", "5"]));

        assert_eq!(none, None);
        assert_eq!(five, None);
        assert!(AdapterException::new(app("a"), ids(&["1", "2", "3", "4"])).is_some());
    }

    #[test]
    fn test_setting_replaces_in_place_and_reports_a_change() {
        let mut exceptions = AdapterExceptions::new();

        assert!(exceptions.set(exception("a", &["wlan0"])));
        assert!(exceptions.set(exception("b", &["wlan0"])));
        assert!(!exceptions.set(exception("a", &["wlan0"])));
        assert!(exceptions.set(exception("a", &["eth0"])));

        let apps: Vec<&str> = exceptions
            .entries()
            .iter()
            .map(|entry| entry.app().as_str())
            .collect();
        assert_eq!(apps, ["a", "b"]);
        assert_eq!(
            exceptions.get(&app("a")).unwrap().adapters(),
            ids(&["eth0"])
        );
    }

    #[test]
    fn test_two_spellings_of_a_windows_path_are_one_application() {
        let mut exceptions = AdapterExceptions::new();
        exceptions.set(exception(r"C:\Apps\Foo.exe", &["{1}"]));

        assert!(exceptions.set(exception("c:/apps/foo.exe", &["{2}"])));

        assert_eq!(exceptions.entries().len(), 1);
    }

    #[test]
    fn test_clearing_says_whether_there_was_one() {
        let mut exceptions = AdapterExceptions::new();
        exceptions.set(exception("a", &["wlan0"]));

        assert!(exceptions.clear(&app("a")));
        assert!(!exceptions.clear(&app("a")));
        assert!(exceptions.is_empty());
    }

    #[test]
    fn test_exceptions_serde_round_trips_and_checks_what_it_reads() {
        let mut exceptions = AdapterExceptions::new();
        exceptions.set(exception("/usr/bin/firefox", &["wlan0", "eth0"]));

        let json = serde_json::to_string(&exceptions).unwrap();

        assert_eq!(
            json,
            r#"[{"app":"/usr/bin/firefox","adapters":["wlan0","eth0"]}]"#
        );
        assert_eq!(
            serde_json::from_str::<AdapterExceptions>(&json).unwrap(),
            exceptions
        );
        assert!(
            serde_json::from_str::<AdapterExceptions>(r#"[{"app":"a","adapters":[]}]"#).is_err()
        );
    }
}
