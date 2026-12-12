//! What the agent remembers across restarts and reboots (M3.1): the imported profile, the
//! selection, the rules, whether the user left it connected, and the device's own services
//! (M3.4). One JSON file, readable by
//! root or SYSTEM only (the folder is locked down at start), replaced whole on every change.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use shared::{ClientProfile, LocalService, RuleLists, Selection};
use tracing::error;

/// The `format` of the file this build writes; a file of another format is set aside.
pub const STATE_FORMAT: &str = "groupn-agent-state/1";

/// The state file's name inside the agent's state folder.
pub const STATE_FILE: &str = "agent.json";

/// The agent's saved state. The profile holds the WireGuard private key and the VLESS UUID,
/// which `Debug` redacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub format: String,
    pub profile: Option<ClientProfile>,
    pub selection: Option<Selection>,
    pub rules: RuleLists,
    /// Whether the user's last word was Connect, so a restart connects again.
    pub connected: bool,
    /// This device's services, announced or hidden; absent in files written before M3.4.
    #[serde(default)]
    pub services: Vec<LocalService>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            format: STATE_FORMAT.to_owned(),
            profile: None,
            selection: None,
            rules: RuleLists::new(),
            connected: false,
            services: Vec::new(),
        }
    }
}

/// The state file.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// The state file in `dir`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(STATE_FILE),
        }
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the saved state; a missing file is a first run. A file that cannot be read as
    /// this format is moved to `agent.json.bad` and the agent starts empty, so a damaged file
    /// never keeps the service from starting.
    ///
    /// # Errors
    /// Returns the OS error when the file exists but cannot be read or set aside.
    pub fn load(&self) -> io::Result<Saved> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Saved::default()),
            Err(error) => return Err(error),
        };
        match serde_json::from_slice::<Saved>(&bytes) {
            Ok(saved) if saved.format == STATE_FORMAT => Ok(saved),
            outcome => {
                let reason = outcome.map_or_else(
                    |error| error.to_string(),
                    |saved| format!("format {:?}", saved.format),
                );
                let aside = self.path.with_extension("json.bad");
                error!(
                    "cannot read {} ({reason}); moved to {}, starting empty",
                    self.path.display(),
                    aside.display()
                );
                fs::rename(&self.path, aside)?;
                Ok(Saved::default())
            }
        }
    }

    /// Replaces the file with `saved`: written to a temporary file beside it, flushed to disk,
    /// then renamed over it, so a crash leaves the old file or the new one, never half of one.
    ///
    /// # Errors
    /// Returns the OS error from writing or renaming.
    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        let mut text = serde_json::to_vec_pretty(saved).map_err(io::Error::other)?;
        text.push(b'\n');
        replace_private(&self.path, &text)
    }
}

/// Replaces the JSON file at `path` with `text`, readable by root or SYSTEM only: written to a
/// temporary file beside it, flushed to disk, then renamed over it.
///
/// # Errors
/// Returns the OS error from writing or renaming.
pub(crate) fn replace_private(path: &Path, text: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("json.new");
    let mut file = private_file(&temporary)?;
    file.write_all(text)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(unix)]
fn private_file(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

/// The file takes the state folder's DACL, which allows SYSTEM and Administrators only.
#[cfg(windows)]
fn private_file(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
}

#[cfg(test)]
mod tests {
    use shared::{DomainMatch, Exit, Profile, RoutingRule, RuleListKind};

    use super::*;
    use crate::fake::sample_profile;

    fn saved() -> Saved {
        let mut rules = RuleLists::new();
        let rule = RoutingRule::parse("example.com", DomainMatch::WithSubdomains).unwrap();
        rules.add(RuleListKind::Always, rule).unwrap();
        Saved {
            profile: Some(sample_profile()),
            selection: Some(Selection {
                profile: Profile::Full,
                exit: Exit::Cdn,
            }),
            rules,
            connected: true,
            ..Saved::default()
        }
    }

    #[test]
    fn test_load_without_a_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Store::in_dir(dir.path()).load().unwrap(), Saved::default());
    }

    #[test]
    fn test_save_then_load_gives_the_same_state() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        store.save(&saved()).unwrap();
        store.save(&saved()).unwrap();
        assert_eq!(store.load().unwrap(), saved());
        assert!(!dir.path().join("agent.json.new").exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_saved_file_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        store.save(&saved()).unwrap();
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn test_damaged_or_foreign_file_is_set_aside_and_start_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        fs::write(store.path(), b"{ not json").unwrap();
        assert_eq!(store.load().unwrap(), Saved::default());
        assert_eq!(
            fs::read(dir.path().join("agent.json.bad")).unwrap(),
            b"{ not json"
        );
        assert!(!store.path().exists());

        let foreign = Saved {
            format: "groupn-agent-state/9".to_owned(),
            ..Saved::default()
        };
        fs::write(store.path(), serde_json::to_vec(&foreign).unwrap()).unwrap();
        assert_eq!(store.load().unwrap(), Saved::default());
    }
}
