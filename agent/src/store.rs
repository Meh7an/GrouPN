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
//!
//! Several hubs (v0.3 M2.1) keep that format. The fields above stay the selected profile's, so a
//! 0.2.x build rolled back to runs it as before; `hub` gives its name and link slot, and
//! `profiles` holds the other hubs. Both are written only once they say something, so a file of
//! one profile with its default name on the first slot is exactly what 0.2.x wrote.
//!
//! Rules for ports and rules that name a hub (v0.3 M2.2) are saved in `newer_rules`, beside
//! `rules`, which keeps what 0.2.x reads: rolled back to, such a build runs the rules it knows
//! and writes the others back untouched.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use contract::BundleHub;
use serde::{Deserialize, Serialize};
use shared::{
    AdapterExceptions, AdapterRules, ClientProfile, Exit, HubProfile, LocalService, Peer, PeerName,
    Profile, ProfileConflict, ProfileId, ProfileName, ProfileNames, Protocol, RuleLists, Selection,
    ServiceEntry, ServiceLevelOverride, Timestamp,
    device::{DeviceId, DeviceKey},
    device_list::{DeviceAddress, ProvenPeer},
    tunnel::Slot,
};
use tracing::error;

use crate::{SelectedHub, pins::Known};

/// The `format` of the file this build writes; a file of another format, but the one before, is
/// set aside.
pub const STATE_FORMAT: &str = "groupn-agent-state/2";

/// The format before service levels: it has neither list that format 2 added, which read as
/// empty.
const STATE_FORMAT_PREVIOUS: &str = "groupn-agent-state/1";

/// The state file's name inside the agent's state folder.
pub const STATE_FILE: &str = "agent.json";

/// The encrypted state file's name.
#[cfg(feature = "sealed-state")]
pub const SEALED_STATE_FILE: &str = "state.sealed";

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

/// The peers a hub last listed (v0.3 M5.1), without whether they were online.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubPeerList {
    pub hub: ProfileId,
    pub peers: Vec<ListedPeer>,
}

/// One peer of a [`HubPeerList`], with the device its proof held for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPeer {
    pub peer: Peer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
    /// The names the hub's admin gave it besides its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<PeerName>,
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
    /// The fields `rules` and, for the rules 0.2.x does not read, `newer_rules`.
    #[serde(flatten)]
    pub rules: RuleLists,
    /// The rules for network adapters, which may name an adapter that is not present now; absent
    /// in files written before them.
    #[serde(default)]
    pub adapter_rules: AdapterRules,
    /// The adapters that applications prefer (v0.3 M4.1); absent while there are none. A build
    /// from before them keeps the field and does nothing for it.
    #[serde(default, skip_serializing_if = "AdapterExceptions::is_empty")]
    pub adapter_exceptions: AdapterExceptions,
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
    /// The selected profile's name and link slot (v0.3 M2.1); absent while they are the
    /// defaults, as in every 0.2.x file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<SelectedHub>,
    /// The other hub profiles, each with its own selection and whether it is connected (v0.3
    /// M2.1); absent while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<HubProfile>,
    /// Whether LAN direct is on (v0.3 M3.3): on from the start on a new device, and as the user
    /// switched it since. Absent on one from before the setting until they switch it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_direct: Option<bool>,
    /// The key this device proves itself with on its hubs (v0.3 M3.5), which `Debug` redacts.
    /// Absent on a device with one hub, which has nothing to link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_key: Option<DeviceKey>,
    /// The peers each hub last listed (v0.3 M5.1), so their names answer after a restart while a
    /// hub does not; absent until one listed any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hub_peers: Vec<HubPeerList>,
    /// Fields a newer build wrote, kept for it.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// What an import does with the bundle's profile (v0.3 M2.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Imported {
    /// The first profile, which becomes the selected one.
    First,
    /// The selected profile's hub, whose profile it replaces.
    Selected,
    /// Another profile's hub, whose profile it replaces.
    Updated(ProfileId),
    /// A hub of its own, added beside the others.
    Added(ProfileId),
}

impl Saved {
    /// The state of a device on its first run.
    fn new_device() -> Self {
        Self {
            lan_direct: Some(true),
            ..Self::default()
        }
    }

    /// Whether LAN direct is on. A device from before the setting has it on, except on Linux:
    /// its owner's firewall rules may name `groupn`, which do not cover the direct link, and an
    /// update must not go past them on its own.
    pub fn lan_direct_on(&self) -> bool {
        self.lan_direct.unwrap_or(!cfg!(target_os = "linux"))
    }

    /// The selected profile as a hub profile; `None` without one.
    pub fn selected_hub(&self) -> Option<HubProfile> {
        let profile = self.profile.clone()?;
        let hub = self
            .hub
            .clone()
            .unwrap_or_else(|| SelectedHub::default_for(&profile));
        Some(HubProfile {
            name: hub.name,
            slot: hub.slot,
            connected: self.connected,
            selection: self.selection.unwrap_or(Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            profile,
        })
    }

    /// Every hub profile, the selected one first.
    pub fn hubs(&self) -> Vec<HubProfile> {
        self.selected_hub()
            .into_iter()
            .chain(self.profiles.iter().cloned())
            .collect()
    }

    /// The selected profile's id; `None` without one.
    pub fn selected_id(&self) -> Option<ProfileId> {
        self.profile.as_ref().map(ProfileId::of)
    }

    /// The name of every hub profile.
    pub fn names(&self) -> ProfileNames {
        self.hubs()
            .into_iter()
            .map(|hub| (hub.id(), hub.name))
            .collect()
    }

    /// The id of the profile `key` names: its name, or its id's text.
    pub fn find(&self, key: &str) -> Option<ProfileId> {
        self.names().find(key)
    }

    /// The peers and services last read, with this device's levels under the selected profile.
    pub fn known(&self) -> Known {
        Known::new(&self.directory, &self.service_levels, self.selected_id())
    }

    /// Keeps what each hub in `listed` lists now, and forgets the lists of hubs no longer here.
    /// Returns whether that changed anything.
    pub fn keep_peers(&mut self, listed: &BTreeMap<ProfileId, Vec<ProvenPeer>>) -> bool {
        let ids: Vec<ProfileId> = self.hubs().iter().map(HubProfile::id).collect();
        let mut kept: Vec<HubPeerList> = self
            .hub_peers
            .iter()
            .filter(|list| ids.contains(&list.hub) && !listed.contains_key(&list.hub))
            .cloned()
            .collect();
        kept.extend(
            listed
                .iter()
                .filter(|(hub, _)| ids.contains(hub))
                .map(|(hub, peers)| HubPeerList {
                    hub: *hub,
                    peers: peers
                        .iter()
                        .map(|proven| ListedPeer {
                            peer: proven.place.peer.clone(),
                            device: proven.device,
                            names: proven.names.clone(),
                        })
                        .collect(),
                }),
        );
        kept.sort_by_key(|list| list.hub);
        let changed = kept != self.hub_peers;
        self.hub_peers = kept;
        changed
    }

    /// The peers each hub last listed, whether they are online not known. The selected hub's come
    /// from the directory on a device that has not kept its list yet.
    pub fn listed_peers(&self) -> BTreeMap<ProfileId, Vec<ProvenPeer>> {
        let selected = self.selected_id();
        self.hubs()
            .into_iter()
            .map(|hub| {
                let (id, overlay) = (hub.id(), hub.profile.overlay);
                let place = |peer: &Peer, device, names| ProvenPeer {
                    place: DeviceAddress {
                        hub: id,
                        address: peer.address(overlay),
                        peer: peer.clone(),
                        presence: None,
                    },
                    device,
                    names,
                };
                let kept = self.hub_peers.iter().find(|list| list.hub == id);
                let peers = match kept {
                    Some(list) => list
                        .peers
                        .iter()
                        .map(|listed| place(&listed.peer, listed.device, listed.names.clone()))
                        .collect(),
                    None if Some(id) == selected => {
                        let peers = self.directory.peers.iter();
                        peers.map(|peer| place(peer, None, Vec::new())).collect()
                    }
                    None => Vec::new(),
                };
                (id, peers)
            })
            .collect()
    }

    /// The name `name` asked for, or the profile's default, made unique among the profiles
    /// other than `id` by a `-2`, `-3` and on.
    fn unique_name(&self, id: ProfileId, name: ProfileName) -> ProfileName {
        let taken: Vec<ProfileName> = self
            .hubs()
            .into_iter()
            .filter(|hub| hub.id() != id)
            .map(|hub| hub.name)
            .collect();
        if !taken.contains(&name) {
            return name;
        }
        (2..)
            .filter_map(|number| format!("{name}-{number}").parse::<ProfileName>().ok())
            .find(|candidate| !taken.contains(candidate))
            .unwrap_or(name)
    }

    /// The hub of a bundle's `profile`, with the name an import that gives none would leave it.
    pub fn bundle_hub(&self, profile: &ClientProfile) -> BundleHub {
        let id = ProfileId::of(profile);
        let known = self.hubs().into_iter().find(|hub| hub.id() == id);
        BundleHub {
            id,
            replaces: known.is_some(),
            name: known.map_or_else(
                || self.unique_name(id, ProfileName::default_for(profile)),
                |hub| hub.name,
            ),
        }
    }

    /// Takes a bundle's `profile`: the first profile becomes the selected one, a profile of a hub
    /// already here replaces that hub's, and any other is added beside the rest, on a slot of its
    /// own, not connected. `name` names the profile (kept unique); `selection` is what it starts
    /// with. A profile replaced keeps its name unless `name` is given.
    ///
    /// # Errors
    /// [`ProfileConflict::NoSlot`] when every slot is taken.
    pub fn import(
        &mut self,
        profile: ClientProfile,
        name: Option<ProfileName>,
        selection: Selection,
    ) -> Result<Imported, ProfileConflict> {
        let id = ProfileId::of(&profile);
        let Some(selected) = self.selected_hub() else {
            let name = name.unwrap_or_else(|| ProfileName::default_for(&profile));
            let name = self.unique_name(id, name);
            self.hub = Some(SelectedHub {
                name,
                slot: Slot::FIRST,
            })
            .filter(|hub| *hub != SelectedHub::default_for(&profile));
            self.profile = Some(profile);
            self.selection = Some(selection);
            self.directory = Directory::default();
            return Ok(Imported::First);
        };
        if selected.id() == id {
            if let Some(name) = name {
                let name = self.unique_name(id, name);
                self.hub = Some(SelectedHub {
                    name,
                    slot: selected.slot,
                });
            }
            self.profile = Some(profile);
            return Ok(Imported::Selected);
        }
        if let Some(position) = self.profiles.iter().position(|hub| hub.id() == id) {
            if let Some(name) = name {
                self.profiles[position].name = self.unique_name(id, name);
            }
            self.profiles[position].profile = profile;
            return Ok(Imported::Updated(id));
        }
        let name = name.unwrap_or_else(|| ProfileName::default_for(&profile));
        let name = self.unique_name(id, name);
        let slot = Slot::first_free(self.hubs().iter().map(|hub| hub.slot)).ok_or(
            ProfileConflict::NoSlot {
                name: name.clone(),
                count: Slot::COUNT,
            },
        )?;
        self.profiles.push(HubProfile {
            name,
            slot,
            connected: false,
            selection,
            profile,
        });
        Ok(Imported::Added(id))
    }

    /// Marks the profile `id` connected or not; returns it as it is now. The selected profile's
    /// mark is `connected`.
    pub fn mark(&mut self, id: ProfileId, connected: bool) -> Option<HubProfile> {
        if self.selected_hub().is_some_and(|hub| hub.id() == id) {
            self.connected = connected;
            return self.selected_hub();
        }
        let hub = self.profiles.iter_mut().find(|hub| hub.id() == id)?;
        hub.connected = connected;
        Some(hub.clone())
    }

    /// Names the profile `id` `name`, kept unique; returns the name given.
    pub fn rename(&mut self, id: ProfileId, name: ProfileName) -> Option<ProfileName> {
        let name = self.unique_name(id, name);
        if let Some(selected) = self.selected_hub().filter(|hub| hub.id() == id) {
            self.hub = Some(SelectedHub {
                name: name.clone(),
                slot: selected.slot,
            });
            return Some(name);
        }
        let hub = self.profiles.iter_mut().find(|hub| hub.id() == id)?;
        hub.name = name.clone();
        Some(name)
    }

    /// Makes the profile `id` the selected one: the selected profile joins the others as it is
    /// (connected or not), and `id`'s fields move up. The peers and services last read belong to
    /// the hub that was selected, so they go. Returns the new selected profile, or `None` when
    /// `id` is no other profile.
    pub fn select(&mut self, id: ProfileId) -> Option<HubProfile> {
        let position = self.profiles.iter().position(|hub| hub.id() == id)?;
        let to = self.profiles.remove(position);
        if let Some(previous) = self.selected_hub() {
            self.profiles.insert(position, previous);
        }
        self.hub = Some(SelectedHub {
            name: to.name.clone(),
            slot: to.slot,
        });
        self.profile = Some(to.profile.clone());
        self.selection = Some(to.selection);
        self.connected = to.connected;
        self.directory = Directory::default();
        Some(to)
    }

    /// Forgets the profile `id`, which must not be the selected one; returns it.
    pub fn remove(&mut self, id: ProfileId) -> Option<HubProfile> {
        let position = self.profiles.iter().position(|hub| hub.id() == id)?;
        Some(self.profiles.remove(position))
    }
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            format: STATE_FORMAT.to_owned(),
            profile: None,
            selection: None,
            rules: RuleLists::new(),
            adapter_rules: AdapterRules::new(),
            adapter_exceptions: AdapterExceptions::new(),
            connected: false,
            services: Vec::new(),
            service_levels: Vec::new(),
            directory: Directory::default(),
            hub: None,
            profiles: Vec::new(),
            lan_direct: None,
            device_key: None,
            hub_peers: Vec::new(),
            unknown: Unknown::default(),
        }
    }
}

/// The state file. Clones share what the last save came to.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    #[cfg(feature = "sealed-state")]
    seal: Option<crate::seal::Seal>,
    failure: Arc<Mutex<Option<String>>>,
}

impl Store {
    /// The state file in `dir`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(STATE_FILE),
            #[cfg(feature = "sealed-state")]
            seal: None,
            failure: Arc::default(),
        }
    }

    /// The state file in `dir`, encrypted with `seal`. One that does not open is left as it is:
    /// [`Store::load`] fails with [`io::ErrorKind::InvalidData`] then, and starts nothing anew.
    #[cfg(feature = "sealed-state")]
    pub fn sealed_in(dir: &Path, seal: crate::seal::Seal) -> Self {
        Self {
            path: dir.join(SEALED_STATE_FILE),
            seal: Some(seal),
            failure: Arc::default(),
        }
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Why the last save failed; `None` when what was saved last is on the disk.
    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[cfg(feature = "sealed-state")]
    fn load_sealed(&self, seal: &crate::seal::Seal) -> io::Result<Saved> {
        let file = match fs::read(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Saved::new_device());
            }
            Err(error) => return Err(error),
        };
        let refused = |reason: String| io::Error::new(io::ErrorKind::InvalidData, reason);
        let text = seal
            .open(&file)
            .map_err(|error| refused(error.to_string()))?;
        let saved: Saved =
            serde_json::from_slice(&text).map_err(|error| refused(error.to_string()))?;
        if saved.format == STATE_FORMAT {
            Ok(saved)
        } else {
            Err(refused(format!("its format is {:?}", saved.format)))
        }
    }

    /// Reads the saved state; a missing file is a new device's first run, unless a damaged one
    /// was set aside. A file of the format before this one is read as it is, its missing lists
    /// empty, and written in this format at the next save. A file that cannot be read as either
    /// is moved to `agent.json.bad` and the agent starts empty, so a damaged file never keeps
    /// the service from starting.
    ///
    /// # Errors
    /// Returns the OS error when the file exists but cannot be read or set aside.
    pub fn load(&self) -> io::Result<Saved> {
        #[cfg(feature = "sealed-state")]
        if let Some(seal) = &self.seal {
            return self.load_sealed(seal);
        }
        let aside = self.path.with_extension("json.bad");
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(if aside.exists() {
                    Saved::default()
                } else {
                    Saved::new_device()
                });
            }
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
    /// Returns the OS error from writing or renaming, which [`Store::failure`] keeps until a save
    /// succeeds.
    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        let written = self.write(saved);
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) =
            written.as_ref().err().map(ToString::to_string);
        written
    }

    fn write(&self, saved: &Saved) -> io::Result<()> {
        let mut text = serde_json::to_vec_pretty(saved).map_err(io::Error::other)?;
        text.push(b'\n');
        #[cfg(feature = "sealed-state")]
        if let Some(seal) = &self.seal {
            text = seal.seal(&text).map_err(io::Error::other)?;
        }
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

    /// The state file as 0.3.0 writes it with two hubs; a 0.2.x build rolled back to reads the
    /// selected one and keeps the rest, so this shape only grows too.
    const STATE_0_3_0: &str = include_str!("../tests/fixtures/agent-state-0.3.0.json");

    /// A second hub, on 10.67.0.0/24, connected beside the first.
    fn oracle() -> HubProfile {
        let mut profile = sample_profile();
        profile.overlay = "10.67.0.0/24".parse().unwrap();
        profile.lan_routes = vec![profile.overlay.network()];
        profile.server.address = std::net::Ipv4Addr::new(198, 51, 100, 20);
        profile.server.wg_public_key = shared::WgPublicKey::from_bytes([7; 32]);
        profile.cdn = None;
        HubProfile {
            name: "oracle".parse().unwrap(),
            slot: Slot::new(1).unwrap(),
            connected: true,
            selection: Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            },
            profile,
        }
    }

    /// The level `nas-04`'s SSH has while the second hub is the selected one.
    fn level_on_oracle() -> ServiceLevelOverride {
        ServiceLevelOverride {
            level: shared::AccessLevel::Internet,
            profile: Some(oracle().id()),
            ..full_state().service_levels[0].clone()
        }
    }

    /// `full_state` with its hub named and a second hub beside it, a rule and a level for that
    /// hub, and a port rule, as 0.3.0 saves them.
    fn full_state_0_3() -> Saved {
        let mut state = Saved {
            hub: Some(SelectedHub {
                name: "dehost".parse().unwrap(),
                slot: Slot::FIRST,
            }),
            profiles: vec![oracle()],
            ..full_state()
        };
        let discord = RoutingRule::parse("app:discord", DomainMatch::Exact).unwrap();
        let ports = RoutingRule::parse("udp/50000-65535", DomainMatch::Exact).unwrap();
        for rule in [&discord, &ports] {
            state.rules.add(RuleListKind::Always, rule.clone()).unwrap();
        }
        assert!(state.rules.set_via(&discord, Some(oracle().id())));
        state.service_levels.push(level_on_oracle());
        state
    }

    #[test]
    fn test_a_file_written_by_0_3_0_loads_and_saves_back_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        if std::env::var_os("AGENT_STATE_BLESS").is_some() {
            let fixture =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agent-state-0.3.0.json");
            Store {
                path: fixture.clone(),
                ..Store::in_dir(dir.path())
            }
            .save(&full_state_0_3())
            .unwrap();
        }
        fs::write(store.path(), STATE_0_3_0).unwrap();

        let loaded = store.load().unwrap();

        assert!(loaded.unknown.is_empty(), "{loaded:?}");
        assert_eq!(loaded, full_state_0_3());
        store.save(&loaded).unwrap();
        assert_eq!(fs::read_to_string(store.path()).unwrap(), STATE_0_3_0);
    }

    #[test]
    fn test_a_0_2_build_reads_a_0_3_file_as_its_selected_hub_and_keeps_the_others() {
        let mut fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(STATE_0_3_0).unwrap();
        let hub = fields.remove("hub").unwrap();
        let profiles = fields.remove("profiles").unwrap();
        let newer_rules = fields.remove("newer_rules").unwrap();
        let as_0_2: Saved = serde_json::from_value(serde_json::Value::Object(fields)).unwrap();
        let mut known = full_state();
        known.service_levels.push(level_on_oracle());
        assert_eq!(as_0_2, known);

        let mut unknown = serde_json::Map::new();
        unknown.insert("hub".to_owned(), hub);
        unknown.insert("profiles".to_owned(), profiles);
        unknown.insert("newer_rules".to_owned(), newer_rules);
        let written = serde_json::to_value(Saved {
            unknown: Unknown(unknown),
            ..as_0_2
        })
        .unwrap();
        let back: Saved = serde_json::from_value(written).unwrap();
        assert_eq!(back, full_state_0_3());
    }

    #[test]
    fn test_adapter_exceptions_are_written_only_when_there_are_some_and_survive_a_rollback() {
        const FIELD: &str = "adapter_exceptions";
        let mut state = saved();
        let plain = serde_json::to_value(&state).unwrap();
        assert!(plain.get(FIELD).is_none());
        let wifi = ["wlan0".parse().unwrap()];
        let exception =
            shared::AdapterException::new("/usr/bin/firefox".parse().unwrap(), wifi).unwrap();
        state.adapter_exceptions.set(exception);

        // A build from before them reads the field as unknown and writes it back.
        let mut fields = match serde_json::to_value(&state).unwrap() {
            serde_json::Value::Object(fields) => fields,
            other => panic!("{other}"),
        };
        let kept = fields.remove(FIELD).unwrap();
        let mut older: Saved = serde_json::from_value(serde_json::Value::Object(fields)).unwrap();
        assert_eq!(older, saved());
        older.unknown.0.insert(FIELD.to_owned(), kept);
        let written = serde_json::to_value(&older).unwrap();

        assert_eq!(serde_json::from_value::<Saved>(written).unwrap(), state);
    }

    /// What a device from before the setting has until its user switches it.
    const AFTER_AN_UPDATE: bool = !cfg!(target_os = "linux");

    /// The file as 0.3.1, which does not know the setting, writes it back after reading it.
    fn rewritten_by_0_3_1(store: &Store) {
        let mut fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        let setting = fields.remove("lan_direct");
        let mut state: Saved = serde_json::from_value(serde_json::Value::Object(fields)).unwrap();
        assert_eq!(state.lan_direct, None);
        if let Some(setting) = setting {
            state.unknown.0.insert("lan_direct".to_owned(), setting);
        }
        store.save(&state).unwrap();
    }

    #[test]
    fn test_lan_direct_is_on_for_a_new_device_and_stays_so_through_a_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let first = store.load().unwrap();
        assert!(first.lan_direct_on());

        store
            .save(&Saved {
                lan_direct: first.lan_direct,
                ..saved()
            })
            .unwrap();
        assert!(store.load().unwrap().lan_direct_on());

        rewritten_by_0_3_1(&store);
        let updated_again = store.load().unwrap();
        assert_eq!(updated_again.lan_direct, Some(true));
        assert!(updated_again.unknown.is_empty());
    }

    #[test]
    fn test_lan_direct_after_an_update_is_the_systems_default_until_switched() {
        for older in [STATE_0_2_5, STATE_0_3_0] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::in_dir(dir.path());
            fs::write(store.path(), older).unwrap();

            // Updated, saved, rolled back and updated again: nobody has switched it.
            let updated = store.load().unwrap();
            assert_eq!(updated.lan_direct_on(), AFTER_AN_UPDATE);
            store.save(&updated).unwrap();
            rewritten_by_0_3_1(&store);
            let state = store.load().unwrap();
            assert_eq!(state.lan_direct, None);
            assert_eq!(state.lan_direct_on(), AFTER_AN_UPDATE);

            for on in [true, false] {
                let switched = Saved {
                    lan_direct: Some(on),
                    ..state.clone()
                };
                store.save(&switched).unwrap();
                rewritten_by_0_3_1(&store);
                assert_eq!(store.load().unwrap().lan_direct_on(), on);
            }
        }
    }

    #[test]
    fn test_a_device_whose_file_was_damaged_is_not_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        fs::write(store.path(), b"{ not json").unwrap();

        for _ in 0..2 {
            let state = store.load().unwrap();
            assert_eq!(state.lan_direct, None);
            assert_eq!(state.lan_direct_on(), AFTER_AN_UPDATE);
        }
    }

    #[test]
    fn test_a_0_2_file_loads_as_one_connected_selected_profile() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        fs::write(store.path(), STATE_0_2_5).unwrap();

        let hubs = store.load().unwrap().hubs();

        assert_eq!(hubs.len(), 1);
        assert_eq!(hubs[0].name.as_str(), "hub-66");
        assert_eq!(hubs[0].slot, Slot::FIRST);
        assert!(hubs[0].connected);
        assert_eq!(hubs[0].profile, sample_profile());
    }

    #[test]
    fn test_import_selects_the_first_adds_the_next_and_updates_a_known_hub() {
        let mut state = Saved::default();
        let lan = Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        };

        let first = state.import(sample_profile(), None, lan).unwrap();
        let added = state.import(oracle().profile, None, lan).unwrap();
        let mut moved = oracle().profile;
        moved.peer = Peer::new(
            "desk-01".parse().unwrap(),
            shared::DeviceKind::Node,
            30.try_into().unwrap(),
            Vec::new(),
        )
        .unwrap();
        let updated = state.import(moved.clone(), None, lan).unwrap();
        let again = state.import(sample_profile(), None, lan).unwrap();

        let id = ProfileId::of(&moved);
        assert_eq!(first, Imported::First);
        assert_eq!(added, Imported::Added(id));
        assert_eq!(updated, Imported::Updated(id));
        assert_eq!(again, Imported::Selected);
        assert_eq!(
            state.hub, None,
            "the first keeps its default name on slot 0"
        );
        let hubs = state.hubs();
        assert_eq!(hubs.len(), 2);
        assert_eq!(hubs[1].name.as_str(), "hub-67");
        assert_eq!(hubs[1].slot, Slot::new(1).unwrap());
        assert!(!hubs[1].connected);
        assert_eq!(hubs[1].profile, moved);
    }

    #[test]
    fn test_names_stay_unique_and_slots_run_out_at_eight() {
        let mut state = Saved::default();
        let lan = Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        };
        state.import(sample_profile(), None, lan).unwrap();
        for key in 1..8 {
            let mut profile = sample_profile();
            profile.server.wg_public_key = shared::WgPublicKey::from_bytes([key; 32]);
            state.import(profile, None, lan).unwrap();
        }
        let mut ninth = sample_profile();
        ninth.server.wg_public_key = shared::WgPublicKey::from_bytes([9; 32]);

        let refused = state.import(ninth, None, lan).unwrap_err();

        let names: Vec<String> = state
            .hubs()
            .iter()
            .map(|hub| hub.name.to_string())
            .collect();
        assert_eq!(names[..3], ["hub-66", "hub-66-2", "hub-66-3"]);
        assert!(matches!(refused, ProfileConflict::NoSlot { count: 8, .. }));
    }

    #[test]
    fn test_select_swaps_the_selected_profile_with_another_and_forgets_the_directory() {
        let mut state = full_state_0_3();
        let dehost = ProfileId::of(&sample_profile());
        let oracle = oracle();

        let to = state.select(oracle.id()).unwrap();

        assert_eq!(to, oracle);
        assert_eq!(state.profile, Some(oracle.profile.clone()));
        assert_eq!(state.hub.as_ref().unwrap().slot, Slot::new(1).unwrap());
        assert_eq!(state.directory, Directory::default());
        assert_eq!(state.profiles.len(), 1);
        assert_eq!(state.profiles[0].id(), dehost);
        assert_eq!(state.profiles[0].name.as_str(), "dehost");
        assert!(state.profiles[0].connected);
        assert_eq!(state.find("DEHOST"), Some(dehost));
        assert_eq!(state.find(&oracle.id().to_text()), Some(oracle.id()));
        assert!(state.select(oracle.id()).is_none(), "already selected");
    }

    #[test]
    fn test_mark_and_rename_reach_the_selected_profile_and_the_others() {
        let mut state = full_state_0_3();
        let dehost = ProfileId::of(&sample_profile());

        state.mark(dehost, false).unwrap();
        state.mark(oracle().id(), false).unwrap();
        let renamed = state
            .rename(oracle().id(), "dehost".parse().unwrap())
            .unwrap();

        assert!(!state.connected);
        assert!(!state.profiles[0].connected);
        assert_eq!(renamed.as_str(), "dehost-2");
        assert_eq!(state.remove(oracle().id()).unwrap().name, renamed);
        assert!(
            state.remove(dehost).is_none(),
            "the selected one is not removed here"
        );
    }

    #[test]
    fn test_load_without_a_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let empty = Saved {
            lan_direct: Some(true),
            ..Saved::default()
        };
        assert_eq!(Store::in_dir(dir.path()).load().unwrap(), empty);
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

    #[test]
    fn test_a_failed_save_is_remembered_until_one_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("state");
        let store = Store::in_dir(&folder);
        let clone = store.clone();

        assert!(store.save(&saved()).is_err(), "there is no such folder");
        assert!(clone.failure().is_some());
        fs::create_dir(&folder).unwrap();
        store.save(&saved()).unwrap();
        assert_eq!(clone.failure(), None);
    }

    #[cfg(feature = "sealed-state")]
    #[test]
    fn test_a_sealed_state_loads_with_its_key_and_is_never_replaced_without_it() {
        use crate::seal::{KEY_LEN, Seal};

        let dir = tempfile::tempdir().unwrap();
        let sealed = |byte| Store::sealed_in(dir.path(), Seal::new(&[byte; KEY_LEN]).unwrap());
        assert_eq!(sealed(7).load().unwrap(), Saved::new_device());
        sealed(7).save(&saved()).unwrap();
        assert_eq!(sealed(7).load().unwrap(), saved());

        let file = fs::read(sealed(7).path()).unwrap();
        assert!(!file.windows(7).any(|part| part == b"example"));
        let refused = sealed(8).load().unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        fs::write(sealed(7).path(), &file[..file.len() - 1]).unwrap();
        let damaged = sealed(7).load().unwrap_err();
        assert_eq!(damaged.kind(), io::ErrorKind::InvalidData);

        assert_eq!(fs::read(sealed(7).path()).unwrap(), file[..file.len() - 1]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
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
    fn test_the_device_key_is_a_field_of_its_own_that_an_older_build_keeps_unread() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_dir(dir.path());
        let before = serde_json::to_value(saved()).unwrap();
        assert!(before.get("device_key").is_none(), "nothing without a key");

        let mut state = saved();
        state.device_key = Some(DeviceKey::from_bytes([7; 32]));
        store.save(&state).unwrap();

        assert_eq!(store.load().unwrap(), state);
        let mut written: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        let key = written.as_object_mut().unwrap().remove("device_key");
        assert!(key.unwrap().is_string());
        assert_eq!(written, before, "the rest reads as it did before the key");
        assert!(
            !format!("{state:?}").contains("BwcH"),
            "the key is redacted"
        );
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
