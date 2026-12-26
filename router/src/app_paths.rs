//! The network adapters that applications with an adapter exception leave by (v0.3 M4.1).
//!
//! The agent says which adapters each such application may use now, the preferred one first
//! ([`AppPaths`]). An adapter can be up and still carry nothing, which only a connection shows: one
//! that fails through an adapter is tried through the next, and at last on the device-wide path.
//! When a later one works, the ones before it are passed over for that application for a while. When
//! all of them fail, the target is at fault and nothing is passed over, so no probe is needed and a
//! dead target costs an adapter nothing.
//!
//! A direct connection and one to a hub are kept apart ([`Toward`]): a network that blocks a hub
//! may still reach everything else.

use std::{collections::HashMap, sync::Mutex, time::Duration};

use shared::{AppId, AppPlatform, ProfileId};
use tokio::time::Instant;

use crate::lock;

/// How long an adapter is passed over after its first failure; each further one in a row doubles
/// it, up to [`PASS_LONGEST`].
pub const PASS_FIRST: Duration = Duration::from_secs(10);
pub const PASS_LONGEST: Duration = Duration::from_secs(300);

/// The adapters that applications with an exception may use now, by interface index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppPaths {
    /// Each application and the adapters it tries, in order, before the device-wide path.
    pub apps: Vec<(AppId, Vec<u32>)>,
    /// Every adapter that can carry traffic now. A flow that left by one that is no longer here
    /// is ended, so that its application connects again instead of waiting on a dead path.
    pub ready: Vec<u32>,
}

/// Where a connection leads, as far as an adapter's failures are concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Toward {
    /// Straight to its target.
    Direct,
    /// To this profile's hub, which passes it on.
    Hub(ProfileId),
}

/// An adapter that is passed over for an application now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFailure {
    pub app: AppId,
    /// The adapter's interface index.
    pub adapter: u32,
    pub toward: Toward,
}

#[derive(Debug)]
struct Passed {
    until: Instant,
    /// How many times in a row the adapter was passed over.
    times: u32,
}

#[derive(Debug, Default)]
struct Inner {
    apps: Vec<(AppId, Vec<u32>)>,
    passed: HashMap<(AppId, u32, Toward), Passed>,
}

/// What the router keeps of [`AppPaths`], with the adapters it passes over.
#[derive(Debug, Default)]
pub struct Paths {
    inner: Mutex<Inner>,
}

impl Paths {
    /// Replaces the paths. What an adapter that is not ready failed at is forgotten: once it is
    /// back, it starts afresh.
    pub fn set(&self, paths: &AppPaths) {
        let mut inner = lock(&self.inner);
        inner.apps.clone_from(&paths.apps);
        inner.passed.retain(|(app, adapter, _), _| {
            paths.ready.contains(adapter) && paths.apps.iter().any(|(known, _)| known == app)
        });
    }

    /// The adapters a new connection of `app` tries, in order, before the device-wide path.
    pub fn candidates(&self, app: &AppId, toward: Toward) -> Vec<u32> {
        let now = Instant::now();
        let inner = lock(&self.inner);
        let Some((_, adapters)) = inner.apps.iter().find(|(known, _)| known == app) else {
            return Vec::new();
        };
        adapters
            .iter()
            .copied()
            .filter(|&adapter| {
                inner
                    .passed
                    .get(&(app.clone(), adapter, toward))
                    .is_none_or(|passed| passed.until <= now)
            })
            .collect()
    }

    /// Passes `adapters` over for `app`: a connection failed through each of them and then worked
    /// another way. One that is passed over already stays as it is, so a burst of failures counts
    /// once. Returns whether anything changed.
    pub fn failed(&self, app: &AppId, adapters: &[u32], toward: Toward) -> bool {
        let now = Instant::now();
        let mut inner = lock(&self.inner);
        let mut changed = false;
        for &adapter in adapters {
            let passed = inner
                .passed
                .entry((app.clone(), adapter, toward))
                .or_insert(Passed {
                    until: now,
                    times: 0,
                });
            if passed.until > now {
                continue;
            }
            passed.until = now + pass_for(passed.times);
            passed.times += 1;
            changed = true;
        }
        changed
    }

    /// Notes that a connection of `app` worked through `adapter`, which ends its run of failures.
    /// Returns whether there was one.
    pub fn worked(&self, app: &AppId, adapter: u32, toward: Toward) -> bool {
        lock(&self.inner)
            .passed
            .remove(&(app.clone(), adapter, toward))
            .is_some()
    }

    /// The adapters passed over now.
    pub fn failures(&self) -> Vec<AppFailure> {
        let now = Instant::now();
        lock(&self.inner)
            .passed
            .iter()
            .filter(|(_, passed)| passed.until > now)
            .map(|((app, adapter, toward), _)| AppFailure {
                app: app.clone(),
                adapter: *adapter,
                toward: *toward,
            })
            .collect()
    }
}

/// How long the failure after `times` others in a row passes an adapter over.
fn pass_for(times: u32) -> Duration {
    PASS_FIRST
        .saturating_mul(2_u32.saturating_pow(times))
        .min(PASS_LONGEST)
}

/// The applications with an exception, compared as the OS compares them.
#[derive(Debug)]
pub struct Excepted {
    platform: AppPlatform,
    apps: HashMap<String, AppId>,
}

impl Excepted {
    pub fn new(platform: AppPlatform, apps: &[AppId]) -> Self {
        Self {
            platform,
            apps: apps
                .iter()
                .map(|app| (app.match_key(platform).into_owned(), app.clone()))
                .collect(),
        }
    }

    /// Whether no application has an exception.
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// The application, as its exception names it, that one of `names` is; all of them are names
    /// of the same application.
    pub fn find<'a>(&self, names: impl IntoIterator<Item = &'a AppId>) -> Option<&AppId> {
        names
            .into_iter()
            .find_map(|name| self.apps.get(name.match_key(self.platform).as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use shared::WgPublicKey;
    use tokio::time::advance;

    use super::*;

    const WIFI: u32 = 3;
    const USB: u32 = 4;
    const HUB: Toward = Toward::Hub(ProfileId::from_hub_key(WgPublicKey::from_bytes([4; 32])));

    fn app() -> AppId {
        "/usr/bin/firefox".parse().unwrap()
    }

    fn paths(ready: &[u32]) -> AppPaths {
        AppPaths {
            apps: vec![(app(), vec![WIFI, USB])],
            ready: ready.to_vec(),
        }
    }

    fn set() -> Paths {
        let kept = Paths::default();
        kept.set(&paths(&[WIFI, USB]));
        kept
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_application_with_no_exception_has_no_candidate() {
        assert!(
            set()
                .candidates(&"/usr/bin/curl".parse().unwrap(), Toward::Direct)
                .is_empty()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_failure_passes_the_adapter_over_for_that_way_only_and_for_a_while() {
        let paths = set();

        assert!(paths.failed(&app(), &[WIFI], Toward::Direct));

        assert_eq!(paths.candidates(&app(), Toward::Direct), [USB]);
        assert_eq!(paths.candidates(&app(), HUB), [WIFI, USB]);
        assert_eq!(
            paths.failures(),
            [AppFailure {
                app: app(),
                adapter: WIFI,
                toward: Toward::Direct
            }]
        );
        advance(PASS_FIRST).await;
        assert_eq!(paths.candidates(&app(), Toward::Direct), [WIFI, USB]);
        assert!(paths.failures().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_burst_of_failures_counts_once_and_a_run_of_them_doubles_the_wait() {
        let paths = set();
        paths.failed(&app(), &[WIFI], Toward::Direct);
        assert!(!paths.failed(&app(), &[WIFI], Toward::Direct));

        advance(PASS_FIRST).await;
        paths.failed(&app(), &[WIFI], Toward::Direct);
        advance(PASS_FIRST).await;
        assert_eq!(paths.candidates(&app(), Toward::Direct), [USB]);
        advance(PASS_FIRST).await;
        assert_eq!(paths.candidates(&app(), Toward::Direct), [WIFI, USB]);
    }

    #[test]
    fn test_the_wait_is_never_longer_than_the_longest() {
        assert_eq!(pass_for(0), PASS_FIRST);
        assert_eq!(pass_for(3), PASS_FIRST * 8);
        assert_eq!(pass_for(5), PASS_LONGEST);
        assert_eq!(pass_for(u32::MAX), PASS_LONGEST);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_connection_that_works_ends_the_run_of_failures() {
        let paths = set();
        paths.failed(&app(), &[WIFI], Toward::Direct);
        advance(PASS_FIRST).await;

        assert!(paths.worked(&app(), WIFI, Toward::Direct));
        assert!(!paths.worked(&app(), WIFI, Toward::Direct));

        paths.failed(&app(), &[WIFI], Toward::Direct);
        advance(PASS_FIRST).await;
        assert_eq!(paths.candidates(&app(), Toward::Direct), [WIFI, USB]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_adapter_that_was_away_starts_afresh() {
        let kept = set();
        kept.failed(&app(), &[WIFI], Toward::Direct);

        kept.set(&paths(&[USB]));
        kept.set(&paths(&[WIFI, USB]));

        assert_eq!(kept.candidates(&app(), Toward::Direct), [WIFI, USB]);
    }

    #[test]
    fn test_an_excepted_application_is_found_by_any_name_as_the_platform_compares() {
        let bundle: AppId = "org.mozilla.firefox".parse().unwrap();
        let path: AppId = "/Applications/Firefox.app".parse().unwrap();
        let mac = Excepted::new(AppPlatform::MacOs, std::slice::from_ref(&bundle));
        let windows = Excepted::new(AppPlatform::Windows, &[r"C:\Apps\Foo.exe".parse().unwrap()]);

        assert_eq!(mac.find([&path, &bundle]), Some(&bundle));
        assert_eq!(mac.find([&path]), None);
        assert!(
            windows
                .find([&"c:/apps/foo.exe".parse().unwrap()])
                .is_some()
        );
    }
}
