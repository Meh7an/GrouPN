//! How an iPhone's VPN extension opens the core (v0.3 M7.3): the state encrypted with a key from
//! the Keychain, one process on it at a time, and a core at rest for the changes made while the
//! VPN is off.

use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::Path,
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};

use agent::{
    seal::{KEY_LEN, Seal},
    store::{SEALED_STATE_FILE, Store},
};

use crate::{Core, CoreError, Host};

const LOCK_FILE: &str = "state.lock";
/// How long a process waits for the one before it, which iOS ends about when it starts the next.
const LOCK_WAIT: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(50);

/// Where the state is and what opens it.
#[derive(Clone, uniffi::Record)]
pub struct SealedState {
    /// The folder of the encrypted state, which must exist.
    pub state_dir: String,
    /// A folder of the extension alone for the lock: iOS may end a process that it pauses while
    /// it holds a lock in a folder shared with the app.
    pub lock_dir: String,
    /// [`state_key_length`] random bytes from the Keychain.
    pub key: Vec<u8>,
}

impl fmt::Debug for SealedState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedState")
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
}

/// Why the core did not open. The state is as it was.
#[derive(Debug, PartialEq, Eq, uniffi::Error)]
pub enum OpenError {
    /// Another process has the state open.
    Busy,
    /// iOS lets nobody read the state yet: the phone was not unlocked since it started.
    Locked,
    /// The key does not open the state, or the state is damaged. Only [`start_over`] helps.
    Unopenable {
        reason: String,
    },
    Failed {
        reason: String,
    },
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("another process has the state open"),
            Self::Locked => f.write_str("the phone was not unlocked since it started"),
            Self::Unopenable { reason } | Self::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        let reason = error.to_string();
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::Locked,
            io::ErrorKind::InvalidData => Self::Unopenable { reason },
            _ => Self::Failed { reason },
        }
    }
}

impl From<CoreError> for OpenError {
    fn from(error: CoreError) -> Self {
        Self::Failed {
            reason: error.to_string(),
        }
    }
}

/// How many random bytes a key for [`SealedState`] is.
#[uniffi::export]
pub fn state_key_length() -> u32 {
    u32::try_from(KEY_LEN).unwrap_or(u32::MAX)
}

/// Whether `state_dir` holds a saved state, which can be told while the phone is locked too. With
/// one there, a missing key is no new device.
///
/// # Errors
/// When the folder cannot be asked.
#[uniffi::export]
pub fn has_sealed_state(state_dir: String) -> Result<bool, OpenError> {
    Ok(Path::new(&state_dir).join(SEALED_STATE_FILE).try_exists()?)
}

/// Puts a state that does not open aside, under a name of its own, so that the next core starts
/// as on a new device. For the user to ask for, never the app by itself.
///
/// # Errors
/// [`OpenError::Busy`] while a core has the state open, or why the file could not be renamed.
#[uniffi::export]
pub fn start_over(state_dir: String, lock_dir: String) -> Result<(), OpenError> {
    let _lock = lock(Path::new(&lock_dir), LOCK_WAIT)?;
    let state = Path::new(&state_dir).join(SEALED_STATE_FILE);
    for number in 1_u32.. {
        let aside = state.with_extension(format!("sealed.old-{number}"));
        if !aside.try_exists()? {
            fs::rename(&state, aside)?;
            break;
        }
    }
    Ok(())
}

#[uniffi::export]
impl Core {
    /// Opens the core on an encrypted state, for as long as [`Core::shutdown`] is not called.
    /// `at_rest` is for while the VPN is off: every change is taken and saved, nothing connects,
    /// and no interface is asked for, also with *always* rules. The VPN's start closes that core
    /// and opens one that is not at rest. Blocks while another process has the state open.
    ///
    /// # Errors
    /// See [`OpenError`].
    #[uniffi::constructor]
    pub fn open(
        state: SealedState,
        at_rest: bool,
        host: Arc<dyn Host>,
    ) -> Result<Arc<Self>, OpenError> {
        let seal = Seal::new(&state.key).map_err(|error| OpenError::Failed {
            reason: error.to_string(),
        })?;
        let lock = lock(Path::new(&state.lock_dir), LOCK_WAIT)?;
        let store = Store::sealed_in(Path::new(&state.state_dir), seal);
        let saved = store.load()?;
        Ok(Self::run(store, saved, at_rest, Some(lock), host)?)
    }
}

/// Takes the lock on the state, which goes with the file returned.
fn lock(dir: &Path, wait: Duration) -> Result<File, OpenError> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    let give_up = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => return Err(error.into()),
            Err(TryLockError::WouldBlock) if Instant::now() >= give_up => {
                return Err(OpenError::Busy);
            }
            Err(TryLockError::WouldBlock) => sleep(LOCK_POLL),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::{
        Connection, ExitRoute, LogLevel, Profile, RuleList, Selection, TunRequest,
        engine::tests::{phone_bundle, second_bundle},
    };

    const LAN: Selection = Selection {
        profile: Profile::Lan,
        exit: ExitRoute::Reality,
    };

    /// Counts what a core at rest must not ask for.
    #[derive(Default)]
    struct Asked {
        sockets: AtomicU32,
        interfaces: AtomicU32,
    }

    impl Asked {
        fn count(&self) -> (u32, u32) {
            let count = |asked: &AtomicU32| asked.load(Ordering::Relaxed);
            (count(&self.sockets), count(&self.interfaces))
        }
    }

    impl Host for Asked {
        fn protect(&self, _fd: i32) -> bool {
            self.sockets.fetch_add(1, Ordering::Relaxed);
            true
        }

        fn open_tun(&self, _request: TunRequest) -> i32 {
            self.interfaces.fetch_add(1, Ordering::Relaxed);
            -1
        }

        fn close_tun(&self) {}

        fn log(&self, _level: LogLevel, _target: String, _message: String) {}
    }

    struct Phone {
        state: tempfile::TempDir,
        own: tempfile::TempDir,
        host: Arc<Asked>,
    }

    impl Phone {
        fn new() -> Self {
            Self {
                state: tempfile::tempdir().unwrap(),
                own: tempfile::tempdir().unwrap(),
                host: Arc::default(),
            }
        }

        fn dirs(&self) -> (String, String) {
            let text = |dir: &tempfile::TempDir| dir.path().to_str().unwrap().to_owned();
            (text(&self.state), text(&self.own))
        }

        fn open(&self, key: u8, at_rest: bool) -> Result<Arc<Core>, OpenError> {
            let (state_dir, lock_dir) = self.dirs();
            let state = SealedState {
                state_dir,
                lock_dir,
                key: vec![key; KEY_LEN],
            };
            Core::open(state, at_rest, Arc::clone(&self.host) as Arc<dyn Host>)
        }
    }

    #[test]
    fn test_a_core_at_rest_keeps_every_change_and_asks_for_nothing() {
        let phone = Phone::new();
        let core = phone.open(7, true).unwrap();
        let home = core
            .import_hub(phone_bundle(), LAN, Some("home".to_owned()))
            .unwrap();
        let work = core
            .import_hub(second_bundle(), LAN, Some("work".to_owned()))
            .unwrap();
        core.leave_on().unwrap();
        core.connect_hub(work.id.clone()).unwrap();
        let add = |value: &str, hub| core.add_rule(RuleList::Always, value.to_owned(), false, hub);
        add("tcp/8443", Some(work.id.clone())).unwrap();
        add("203.0.113.0/24", None).unwrap();
        core.release_hubs().unwrap();
        assert!(core.connect(None).is_err());
        let off = |core: &Core| {
            let hubs = core.status().hubs;
            hubs.iter().all(|hub| hub.connection == Connection::Off)
        };
        assert!(off(&core));
        core.shutdown();

        let core = phone.open(7, true).unwrap();
        assert_eq!(core.rules().unwrap().len(), 2);
        assert_eq!(core.status().always_rules, 2);
        let left = core.hubs_left_on().unwrap();
        assert!(left.selected && left.others);
        assert!(core.status().hubs[0].id == home.id && off(&core));
        core.shutdown();
        assert_eq!(phone.host.count(), (0, 0));

        let core = phone.open(7, false).unwrap();
        core.shutdown();
        assert!(phone.host.count().0 > 0, "awake, it dials for its rules");
    }

    #[test]
    fn test_a_state_that_does_not_open_stays_until_the_user_starts_over() {
        let phone = Phone::new();
        let (state_dir, lock_dir) = phone.dirs();
        assert_eq!(has_sealed_state(state_dir.clone()), Ok(false));
        let core = phone.open(7, true).unwrap();
        core.import_hub(phone_bundle(), LAN, None).unwrap();
        core.shutdown();
        let state = phone.state.path().join(SEALED_STATE_FILE);
        let before = fs::read(&state).unwrap();

        for _ in 0..2 {
            let refused = phone.open(8, true).unwrap_err();
            assert!(matches!(refused, OpenError::Unopenable { .. }));
        }
        assert_eq!(fs::read(&state).unwrap(), before);
        assert_eq!(has_sealed_state(state_dir.clone()), Ok(true));

        start_over(state_dir.clone(), lock_dir).unwrap();
        assert_eq!(has_sealed_state(state_dir), Ok(false));
        let aside = phone.state.path().join("state.sealed.old-1");
        assert_eq!(fs::read(aside).unwrap(), before);
        let core = phone.open(8, true).unwrap();
        assert!(core.status().hubs.is_empty());
        core.shutdown();
    }

    #[test]
    fn test_one_core_at_a_time_has_the_state() {
        let phone = Phone::new();
        let core = phone.open(7, true).unwrap();
        let short = Duration::from_millis(100);
        assert_eq!(lock(phone.own.path(), short).unwrap_err(), OpenError::Busy);

        core.shutdown();
        lock(phone.own.path(), short).unwrap();
    }

    #[test]
    fn test_a_change_that_is_not_saved_is_an_error() {
        let phone = Phone::new();
        let core = phone.open(7, true).unwrap();
        core.import_hub(phone_bundle(), LAN, None).unwrap();
        let away = phone.own.path().join("away");
        fs::rename(phone.state.path(), &away).unwrap();
        let add = |value: &str| core.add_rule(RuleList::Never, value.to_owned(), false, None);

        let refused = add("example.com").unwrap_err();
        assert!(refused.to_string().contains("could not be saved"));

        fs::rename(&away, phone.state.path()).unwrap();
        add("example.org").unwrap();
        core.shutdown();
    }
}
