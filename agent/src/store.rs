//! What the agent remembers across restarts and reboots (M3.1): the imported profile, the
//! selection, the rules, whether the user left it connected, the device's own services (M3.4),
//! this device's levels for other peers' services, and the peers and services last read from the
//! server, so that services kept while off are kept again after a restart. One JSON file,
//! readable by root or SYSTEM only (the folder is locked down at start), replaced whole on every
//! change.
//!
//! Application rules (M3.2) are rules of the same lists, so the format is the same: a file saved
//! before them loads unchanged. A build from before them cannot read a file that holds one, and
//! sets it aside as damaged.
//!
//! Adapter rules (M3.3) are a list of their own, `adapter_rules`, which a file saved before them
//! lacks and reads as empty, so the format stays the same. A build from before them refuses the
//! unknown field and sets the file aside as damaged.
//!
//! From v0.2's routing release on, a field this build does not know is kept and written back
//! unchanged, so a newer build can add fields without a new format, and going back to this build
//! and forward again loses none of them.

use std::{
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use shared::{
    AdapterRules, ClientProfile, LocalService, Peer, PeerName, Protocol, RuleLists, Selection,
    ServiceEntry, ServiceLevelOverride, Timestamp,
};
use tracing::error;

/// The `format` of the file this build writes; a file of another format, but the one before, is
/// set aside.
pub const STATE_FORMAT: &str = "groupn-agent-state/2";

/// The format before service levels: it has neither list that format 2 added, which read as
/// empty.
const STATE_FORMAT_PREVIOUS: &str = "groupn-agent-state/1";

/// The state file's name inside the agent's state folder.
pub const STATE_FILE: &str = "agent.json";

/// The peers and services as the server last listed them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directory {
    pub peers: Vec<Peer>,
    pub services: Vec<ServiceEntry>,
    /// When `services` was last read from the server; `None` before the first sync.
    #[serde(default)]
    pub services_as_of: Option<Timestamp>,
}

impl Directory {
    /// Whether `peer` announces a service on `protocol` and `port`.
    pub fn announces(&self, peer: &PeerName, protocol: Protocol, port: NonZeroU16) -> bool {
        self.services.iter().any(|entry| {
            &entry.peer == peer && entry.service.protocol == protocol && entry.service.port == port
        })
    }
}

/// The fields of the file that this build does not know, written by a newer one. `Debug` shows
/// only their names, since a newer build may keep a secret in one.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Unknown(serde_json::Map<String, serde_json::Value>);

impl Unknown {
    /// Whether the file held no field this build does not know.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Unknown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.0.keys()).finish()
    }
}

/// The agent's saved state. The profile holds the WireGuard private key and the VLESS UUID,
/// which `Debug` redacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub format: String,
    pub profile: Option<ClientProfile>,
    pub selection: Option<Selection>,
    pub rules: RuleLists,
    /// The rules for network adapters, which may name an adapter that is not present now; absent
    /// in files written before them.
    #[serde(default)]
    pub adapter_rules: AdapterRules,
    /// Whether the user's last word was Connect, so a restart connects again.
    pub connected: bool,
    /// This device's services, announced or hidden; absent in files written before M3.4.
    #[serde(default)]
    pub services: Vec<LocalService>,
    /// This device's levels for other peers' services, kept for a peer that is away too; absent
    /// in files written before service levels.
    #[serde(default)]
    pub service_levels: Vec<ServiceLevelOverride>,
    /// The peers and services last read from the server; absent in files written before service
    /// levels.
    #[serde(default)]
    pub directory: Directory,
    /// Fields a newer build wrote, kept for it.
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            format: STATE_FORMAT.to_owned(),
            profile: None,
            selection: None,
            rules: RuleLists::new(),
            adapter_rules: AdapterRules::new(),
            connected: false,
            services: Vec::new(),
            service_levels: Vec::new(),
            directory: Directory::default(),
            unknown: Unknown::default(),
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

    /// Reads the saved state; a missing file is a first run. A file of the format before this
    /// one is read as it is, its missing lists empty, and written in this format at the next
    /// save. A file that cannot be read as either is moved to `agent.json.bad` and the agent
    /// starts empty, so a damaged file never keeps the service from starting.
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
            Ok(saved) if saved.format == STATE_FORMAT_PREVIOUS => Ok(Saved {
                format: STATE_FORMAT.to_owned(),
                ..saved
            }),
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

    /// The state file as 0.2.5 wrote it, every field set; an older agent rolled back to must read
    /// what a newer one saved, so this shape only grows.
    const STATE_0_2_5: &str = include_str!("../tests/fixtures/agent-state-0.2.5.json");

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

    /// A state with every field set, as `agent-state-0.2.5.json` holds it.
    fn full_state() -> Saved {
        let mut state = saved();
        let app = RoutingRule::parse("app:/usr/bin/firefox", DomainMatch::Exact).unwrap();
        state.rules.add(RuleListKind::Never, app).unwrap();
        state.adapter_rules.set(shared::AdapterRuleEntry::new(
            "aa:bb:cc:dd:ee:ff".parse().unwrap(),
            shared::AdapterRule::Prefer {
                priority: NonZeroU16::new(10).unwrap(),
            },
            None,
        ));
        let ssh = shared::ServiceSpec {
            name: "SSH".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
            level: shared::AccessLevel::Lan,
        };
        state.services.push(LocalService {
            service: ssh.clone(),
            announced: true,
        });
        state.service_levels.push(ServiceLevelOverride {
            peer: "nas-04".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
            level: shared::AccessLevel::Full,
            profile: None,
        });
        state.directory = Directory {
            peers: vec![
                Peer::new(
                    "nas-04".parse().unwrap(),
                    shared::DeviceKind::Node,
                    21.try_into().unwrap(),
                    Vec::new(),
                )
                .unwrap(),
            ],
            services: vec![ServiceEntry {
                peer: "nas-04".parse().unwrap(),
                service: ssh,
                reachability: shared::Reachability::NotChecked,
            }],
            services_as_of: Some(Timestamp::from_unix_seconds(1_797_552_000)),
        };
        state
    }

    #[test]
    fn test_the_format_stays_the_one_that_0_2_3_to_0_2_5_read() {
        assert_eq!(STATE_FORMAT, "groupn-agent-state/2");
    }

    #[test]
    fn test_a_file_written_by_0_2_5_loads_and_saves_back_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        fs::write(store.path(), STATE_0_2_5).unwrap();

        let loaded = store.load().unwrap();

        assert!(!dir.path().join("agent.json.bad").exists());
        assert!(loaded.unknown.is_empty(), "{loaded:?}");
        assert_eq!(loaded, full_state());
        store.save(&loaded).unwrap();
        assert_eq!(fs::read_to_string(store.path()).unwrap(), STATE_0_2_5);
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

    #[test]
    fn test_load_reads_the_previous_format_with_empty_service_lists() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut old = serde_json::to_value(saved()).unwrap();
        let fields = old.as_object_mut().unwrap();
        fields.insert("format".to_owned(), STATE_FORMAT_PREVIOUS.into());
        fields.remove("service_levels");
        fields.remove("directory");
        fs::write(store.path(), serde_json::to_vec(&old).unwrap()).unwrap();

        let loaded = store.load().unwrap();

        assert_eq!(loaded, saved());
        assert_eq!(loaded.format, STATE_FORMAT);
        assert!(loaded.service_levels.is_empty());
        assert_eq!(loaded.directory, Directory::default());
        assert!(!dir.path().join("agent.json.bad").exists());
    }

    #[test]
    fn test_a_file_saved_before_adapter_rules_loads_with_none_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut old = serde_json::to_value(saved()).unwrap();
        old.as_object_mut().unwrap().remove("adapter_rules");
        fs::write(store.path(), serde_json::to_vec(&old).unwrap()).unwrap();

        let loaded = store.load().unwrap();

        assert_eq!(loaded, saved());
        assert!(loaded.adapter_rules.is_empty());
        assert!(!dir.path().join("agent.json.bad").exists());
    }

    #[test]
    fn test_adapter_rules_are_saved_without_a_profile_field_and_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut state = saved();
        state.adapter_rules.set(shared::AdapterRuleEntry::new(
            "{3F25}".parse().unwrap(),
            shared::AdapterRule::Prefer {
                priority: std::num::NonZeroU16::new(2).unwrap(),
            },
            None,
        ));
        state.adapter_rules.set(shared::AdapterRuleEntry::new(
            "aa:bb:cc:dd:ee:ff".parse().unwrap(),
            shared::AdapterRule::Never,
            None,
        ));

        store.save(&state).unwrap();

        assert_eq!(store.load().unwrap(), state);
        let written: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        let first = &written["adapter_rules"][0];
        assert_eq!(first["id"], "{3F25}");
        assert_eq!(first["kind"], "prefer");
        assert!(first.get("profile").is_none(), "{first}");
    }

    #[test]
    fn test_a_field_from_a_newer_build_is_kept_and_written_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut newer = serde_json::to_value(saved()).unwrap();
        newer["coming_list"] = serde_json::json!([{ "secret": "kept-value" }]);
        fs::write(store.path(), serde_json::to_vec(&newer).unwrap()).unwrap();

        let loaded = store.load().unwrap();

        assert!(!dir.path().join("agent.json.bad").exists());
        assert_eq!(loaded.profile, saved().profile);
        assert!(!loaded.unknown.is_empty());
        let shown = format!("{loaded:?}");
        assert!(shown.contains("coming_list"), "{shown}");
        assert!(!shown.contains("kept-value"), "{shown}");
        store.save(&loaded).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(written, newer);
    }

    #[test]
    fn test_local_services_saved_without_levels_load_as_lan() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut old = serde_json::to_value(saved()).unwrap();
        old["format"] = STATE_FORMAT_PREVIOUS.into();
        old["services"] = serde_json::json!([
            { "service": { "name": "SSH", "protocol": "tcp", "port": 22 }, "announced": true }
        ]);
        fs::write(store.path(), serde_json::to_vec(&old).unwrap()).unwrap();

        let loaded = store.load().unwrap();

        assert_eq!(loaded.services.len(), 1);
        assert_eq!(loaded.services[0].service.level, shared::AccessLevel::Lan);
    }

    #[test]
    fn test_a_file_saved_before_application_rules_loads_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let before = serde_json::to_vec(&saved()).unwrap();
        assert!(!String::from_utf8_lossy(&before).contains("\"app\""));
        fs::write(store.path(), &before).unwrap();

        let loaded = store.load().unwrap();

        assert_eq!(loaded, saved());
        assert_eq!(loaded.format, STATE_FORMAT);
        assert_eq!(loaded.rules.app_counts().total(), 0);
        assert!(!dir.path().join("agent.json.bad").exists());
    }

    #[test]
    fn test_application_rules_survive_a_save_in_the_same_format() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut state = saved();
        for (kind, value) in [
            (RuleListKind::Always, "app:/usr/bin/firefox"),
            (RuleListKind::Never, r"app:C:\Program Files\Foo\foo.exe"),
        ] {
            let rule = RoutingRule::parse(value, DomainMatch::Exact).unwrap();
            state.rules.add(kind, rule).unwrap();
        }

        store.save(&state).unwrap();

        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("groupn-agent-state/2"));
        assert!(text.contains(r#""id": "/usr/bin/firefox""#), "{text}");
        assert!(!text.contains("profile\": null"), "{text}");
        assert_eq!(store.load().unwrap(), state);
    }

    #[test]
    fn test_service_levels_and_directory_survive_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let mut state = saved();
        state.service_levels.push(ServiceLevelOverride {
            peer: "nas-04".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
            level: shared::AccessLevel::Full,
            profile: None,
        });
        state.directory.peers.push(
            Peer::new(
                "nas-04".parse().unwrap(),
                shared::DeviceKind::Node,
                21.try_into().unwrap(),
                Vec::new(),
            )
            .unwrap(),
        );
        store.save(&state).unwrap();
        assert_eq!(store.load().unwrap(), state);
    }

    #[test]
    fn test_directory_announces_matches_peer_protocol_and_port() {
        let service = |protocol, port| ServiceEntry {
            peer: "nas-04".parse().unwrap(),
            service: shared::ServiceSpec {
                name: "SSH".parse().unwrap(),
                protocol,
                port: NonZeroU16::new(port).unwrap(),
                level: shared::AccessLevel::Lan,
            },
            reachability: shared::Reachability::NotChecked,
        };
        let directory = Directory {
            peers: Vec::new(),
            services: vec![service(Protocol::Tcp, 22)],
            services_as_of: None,
        };
        let peer: PeerName = "nas-04".parse().unwrap();
        let other: PeerName = "nas-05".parse().unwrap();
        let port = |port| NonZeroU16::new(port).unwrap();

        assert!(directory.announces(&peer, Protocol::Tcp, port(22)));
        assert!(!directory.announces(&peer, Protocol::Udp, port(22)));
        assert!(!directory.announces(&peer, Protocol::Tcp, port(23)));
        assert!(!directory.announces(&other, Protocol::Tcp, port(22)));
    }
}
