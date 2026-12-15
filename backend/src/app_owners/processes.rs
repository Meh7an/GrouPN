//! From a pid to the application a rule names: the executable's DOS path on Windows, the
//! application's bundle or the executable's path on macOS.
//!
//! A pid is reused once its process ends, so a name is cached by the pid and the process'
//! creation time together: a reused pid has another creation time, and is looked up again. The
//! cache is bounded in size and in age.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use shared::AppId;

/// The pid of the System process on Windows, which has no executable a rule can name.
const SYSTEM: u32 = 4;
/// How many processes the cache remembers.
const CAPACITY: usize = 1024;
/// How long a name is remembered.
const TTL: Duration = Duration::from_secs(10 * 60);

/// What the OS says about a process. Both questions fail alike for a process that is gone, that
/// the caller may not open (protected, another user's), or that has no path.
pub trait Processes: Send + Sync {
    /// When the process `pid` was created, in any unit that is the same for the same process.
    fn started(&self, pid: u32) -> Option<u64>;

    /// The text a rule names the application of the process by, and the process' creation time
    /// as seen by the same open handle, so that a pid reused in between is not named after the
    /// old process: the DOS path of the executable on Windows.
    fn image(&self, pid: u32) -> Option<(u64, String)>;

    /// Whether `pid` is no process a rule can name: the idle process and the System process on
    /// Windows.
    fn is_system(&self, pid: u32) -> bool {
        pid == 0 || pid == SYSTEM
    }

    /// The other names of the application [`image`](Self::image) gave `owner` for, which a rule
    /// may use instead. None where one name is all there is.
    fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        let _ = owner;
        Vec::new()
    }
}

#[derive(Debug)]
struct Entry {
    started: u64,
    app: AppId,
    at: Instant,
}

/// The names of the processes seen lately.
#[derive(Debug)]
struct Cache {
    entries: HashMap<u32, Entry>,
    capacity: usize,
    ttl: Duration,
}

impl Cache {
    fn new(capacity: usize, ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            capacity,
            ttl,
        }
    }

    /// The name of the process `pid` created at `started`, while it is remembered.
    fn get(&self, pid: u32, started: u64, now: Instant) -> Option<AppId> {
        let entry = self.entries.get(&pid)?;
        (entry.started == started && now.saturating_duration_since(entry.at) < self.ttl)
            .then(|| entry.app.clone())
    }

    /// Remembers the name of the process `pid` created at `started`, in place of any other of
    /// that pid. A full cache drops what has expired, then its oldest entry.
    fn put(&mut self, pid: u32, started: u64, app: AppId, now: Instant) {
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&pid) {
            let ttl = self.ttl;
            self.entries
                .retain(|_, entry| now.saturating_duration_since(entry.at) < ttl);
        }
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&pid) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.at)
                .map(|(&pid, _)| pid);
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(
            pid,
            Entry {
                started,
                app,
                at: now,
            },
        );
    }
}

/// Names processes as applications, remembering what it has found out.
#[derive(Debug)]
pub struct Apps<P> {
    processes: P,
    cache: Mutex<Cache>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<P: Processes> Apps<P> {
    pub fn new(processes: P) -> Self {
        Self::with_limits(processes, CAPACITY, TTL)
    }

    fn with_limits(processes: P, capacity: usize, ttl: Duration) -> Self {
        Self {
            processes,
            cache: Mutex::new(Cache::new(capacity, ttl)),
        }
    }

    /// The application the process `pid` runs. `None` for pid 0 and the System process, for a
    /// process the OS will not tell about, and for a path no rule can name: never an error.
    pub fn app(&self, pid: u32) -> Option<AppId> {
        self.app_at(pid, Instant::now())
    }

    /// The other names of the application `owner`, an answer of [`app`](Self::app).
    pub fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        self.processes.aliases(owner)
    }

    fn app_at(&self, pid: u32, now: Instant) -> Option<AppId> {
        if self.processes.is_system(pid) {
            return None;
        }
        let started = self.processes.started(pid)?;
        if let Some(app) = lock(&self.cache).get(pid, started, now) {
            return Some(app);
        }
        let (started, path) = self.processes.image(pid)?;
        let app: AppId = path.parse().ok()?;
        lock(&self.cache).put(pid, started, app.clone(), now);
        Some(app)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::atomic::{AtomicU32, Ordering},
    };

    use super::*;

    /// Processes that a test names, counting how often each question was asked.
    #[derive(Debug, Default)]
    struct Fake {
        running: Mutex<HashMap<u32, (u64, String)>>,
        started: AtomicU32,
        images: AtomicU32,
    }

    impl Fake {
        fn run(&self, pid: u32, started: u64, path: &str) {
            lock(&self.running).insert(pid, (started, path.to_owned()));
        }

        fn end(&self, pid: u32) {
            lock(&self.running).remove(&pid);
        }

        fn images(&self) -> u32 {
            self.images.load(Ordering::Relaxed)
        }
    }

    impl Processes for Fake {
        fn started(&self, pid: u32) -> Option<u64> {
            self.started.fetch_add(1, Ordering::Relaxed);
            lock(&self.running).get(&pid).map(|(started, _)| *started)
        }

        fn image(&self, pid: u32) -> Option<(u64, String)> {
            self.images.fetch_add(1, Ordering::Relaxed);
            lock(&self.running).get(&pid).cloned()
        }
    }

    const FOO: &str = r"C:\Program Files\Foo\foo.exe";

    fn id(text: &str) -> Option<AppId> {
        Some(text.parse().unwrap())
    }

    #[test]
    fn test_a_process_is_named_by_its_dos_path_and_remembered() {
        let apps = Apps::new(Fake::default());
        apps.processes.run(100, 5, FOO);
        let now = Instant::now();

        assert_eq!(apps.app_at(100, now), id(FOO));
        assert_eq!(apps.app_at(100, now), id(FOO));

        assert_eq!(
            apps.processes.images(),
            1,
            "the second answer came from the cache"
        );
    }

    #[test]
    fn test_a_reused_pid_is_not_mistaken_for_the_old_process() {
        let apps = Apps::new(Fake::default());
        apps.processes.run(100, 5, FOO);
        let now = Instant::now();
        assert_eq!(apps.app_at(100, now), id(FOO));

        apps.processes.end(100);
        apps.processes.run(100, 9, r"C:\Bar\bar.exe");

        assert_eq!(apps.app_at(100, now), id(r"C:\Bar\bar.exe"));
        assert_eq!(apps.processes.images(), 2);
        assert_eq!(apps.app_at(100, now), id(r"C:\Bar\bar.exe"));
        assert_eq!(
            apps.processes.images(),
            2,
            "the new process is remembered in its turn"
        );
    }

    #[test]
    fn test_pids_0_and_4_and_unopenable_processes_have_no_owner() {
        let apps = Apps::new(Fake::default());
        apps.processes.run(0, 1, FOO);
        apps.processes.run(4, 1, FOO);
        let now = Instant::now();

        assert_eq!(apps.app_at(0, now), None);
        assert_eq!(apps.app_at(4, now), None);
        assert_eq!(
            apps.app_at(999, now),
            None,
            "a process that cannot be opened"
        );
        assert_eq!(
            apps.processes.started.load(Ordering::Relaxed),
            1,
            "only 999 was asked"
        );
    }

    /// A source for which only pid 0 is no process, and that names a second way to call FOO.
    struct Mac(Fake);

    impl Processes for Mac {
        fn started(&self, pid: u32) -> Option<u64> {
            self.0.started(pid)
        }

        fn image(&self, pid: u32) -> Option<(u64, String)> {
            self.0.image(pid)
        }

        fn is_system(&self, pid: u32) -> bool {
            pid == 0
        }

        fn aliases(&self, owner: &AppId) -> Vec<AppId> {
            (owner.as_str() == FOO)
                .then(|| "org.foo.app".parse().unwrap())
                .into_iter()
                .collect()
        }
    }

    #[test]
    fn test_a_source_decides_which_pids_are_no_process_and_what_else_an_owner_is_called() {
        let apps = Apps::new(Mac(Fake::default()));
        apps.processes.0.run(0, 1, FOO);
        apps.processes.0.run(4, 1, FOO);
        let now = Instant::now();

        assert_eq!(apps.app_at(0, now), None);
        assert_eq!(apps.app_at(4, now), id(FOO), "pid 4 is a process here");
        assert_eq!(
            apps.aliases(&FOO.parse().unwrap()),
            [id("org.foo.app").unwrap()]
        );
        assert!(apps.aliases(&"/other".parse().unwrap()).is_empty());
        assert!(
            Apps::new(Fake::default())
                .aliases(&FOO.parse().unwrap())
                .is_empty()
        );
    }

    #[test]
    fn test_a_path_no_rule_can_name_has_no_owner_and_is_not_remembered() {
        let apps = Apps::new(Fake::default());
        apps.processes
            .run(100, 5, &format!("C:\\{}", "a".repeat(2000)));
        apps.processes.run(101, 5, "");

        assert_eq!(apps.app_at(100, Instant::now()), None);
        assert_eq!(apps.app_at(101, Instant::now()), None);
    }

    #[test]
    fn test_a_name_expires() {
        let apps = Apps::with_limits(Fake::default(), 8, Duration::from_secs(60));
        apps.processes.run(100, 5, FOO);
        let now = Instant::now();
        apps.app_at(100, now);

        apps.app_at(100, now + Duration::from_secs(59));
        assert_eq!(apps.processes.images(), 1);
        apps.app_at(100, now + Duration::from_secs(60));
        assert_eq!(apps.processes.images(), 2);
    }

    #[test]
    fn test_a_full_cache_drops_the_expired_then_the_oldest() {
        let apps = Apps::with_limits(Fake::default(), 3, Duration::from_secs(60));
        let now = Instant::now();
        for pid in 100..103 {
            apps.processes.run(pid, 5, FOO);
            apps.app_at(pid, now + Duration::from_secs(u64::from(pid - 100)));
        }
        assert_eq!(lock(&apps.cache).entries.len(), 3);

        apps.processes.run(200, 5, FOO);
        apps.app_at(200, now + Duration::from_secs(10));

        let cache = lock(&apps.cache);
        assert_eq!(cache.entries.len(), 3);
        assert!(!cache.entries.contains_key(&100), "the oldest went");
        drop(cache);

        apps.processes.run(201, 5, FOO);
        apps.app_at(
            201,
            now + Duration::from_secs(61) + Duration::from_millis(1),
        );
        let cache = lock(&apps.cache);
        assert!(!cache.entries.contains_key(&101), "expired");
        assert!(cache.entries.contains_key(&201));
        assert!(cache.entries.len() <= 3);
    }

    #[test]
    fn test_a_pid_remembered_again_does_not_grow_the_cache() {
        let apps = Apps::with_limits(Fake::default(), 2, Duration::from_secs(60));
        let now = Instant::now();
        for pid in [100, 101] {
            apps.processes.run(pid, 5, FOO);
            apps.app_at(pid, now);
        }

        apps.processes.run(100, 6, FOO);
        apps.app_at(100, now);

        let cache = lock(&apps.cache);
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.entries.contains_key(&101), "the other one stayed");
    }
}
