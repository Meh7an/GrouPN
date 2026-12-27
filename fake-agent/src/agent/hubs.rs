//! The fake device's hub profiles (v0.3 M2.3): the selected one, which the rest of the agent
//! plays, and the others, which each connect, answer or fail on their own.

use contract::{AgentError, BundleHub, BundleSummary};
use shared::{
    ConnectionState, Exit, HostNumber, Overlay, PeerName, Presence, Profile, ProfileId,
    ProfileName, ProfileNames, ProfileStatus, RuleListKind, Selection, Timestamp, WgPublicKey,
    device_list::{self, DeviceAddress, DeviceList, HubListing, ListedHub, ProvenPeer},
    direct::{HubLanDirect, LanDirectOffer, LinkProblem},
    peer_names::{NameList, NameSupport, NamedHub, NamedPeer, PeerNames},
    tunnel::Slot,
};

use super::{FakeAgent, Phase, World};
use crate::{
    bundle,
    lan::{Lan, NotOnLan},
};

/// The design's sample hubs: the name and overlay of each. lab has home's overlay, so it cannot
/// connect beside it.
const SAMPLES: [(&str, &str); 3] = [
    ("home", "10.66.0.0/24"),
    ("office", "10.67.0.0/24"),
    ("lab", "10.66.0.0/24"),
];

/// What the first hub is called before anybody names it.
const SAMPLE_FIRST: &str = "hub-66";

/// This device's host number on each sample hub.
const SAMPLE_HOSTS: [u8; 3] = [21, 12, 9];

/// What names a hub on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    pub id: ProfileId,
    pub name: ProfileName,
    pub slot: Slot,
    /// Whether the hub's exit answers; the console changes it.
    pub answers: bool,
    /// Whether it ever listed its peers; the console makes one that is connected and never did.
    pub lists_peers: bool,
    /// What the hub, or this device's link for it, does with LAN direct.
    pub lan_direct: HubPart,
}

/// What a hub does with LAN direct, as the console sets it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HubPart {
    /// The hub names the peers on this device's LAN.
    #[default]
    Offered,
    TurnedOff,
    TooOld,
    /// The hub offers it, and this device cannot open its link.
    Blocked,
}

/// Why the direct link is not open on a blocked hub: what an agent on this OS can run into.
const BLOCKED: LinkProblem = if cfg!(target_os = "linux") {
    LinkProblem::NoNftables
} else if cfg!(windows) {
    LinkProblem::ForwardsPackets
} else {
    LinkProblem::Other
};

impl Identity {
    pub(super) fn new(hub: &BundleHub, slot: Slot) -> Self {
        Self {
            id: hub.id,
            name: hub.name.clone(),
            slot,
            answers: true,
            lists_peers: true,
            lan_direct: HubPart::default(),
        }
    }
}

/// How an import starts its hub, as `ImportBundleRequest` asks for it.
#[derive(Debug)]
pub(super) struct Start {
    pub profile: Profile,
    pub connect: bool,
    pub name: Option<ProfileName>,
}

/// A hub beside the selected one.
#[derive(Debug, Clone)]
pub(super) struct Other {
    pub hub: Identity,
    pub device: BundleSummary,
    pub selection: Selection,
    pub connection: ConnectionState,
    pub refused: Option<String>,
    pub lan: Lan,
}

impl Other {
    fn is_on(&self) -> bool {
        self.connection != ConnectionState::Off
    }

    /// Ends a connect, or follows a hub that started or stopped answering while on.
    fn settle(&mut self) {
        let (selection, since) = (self.selection, Timestamp::now());
        self.connection = if self.hub.answers {
            ConnectionState::Connected { selection, since }
        } else {
            ConnectionState::Down { selection, since }
        };
    }
}

/// How the hub's part of the list of devices stands; `None` for one that is off.
fn listing(hub: &Identity, status: &ProfileStatus) -> Option<HubListing> {
    let selection = status.connection.selection()?;
    if status.selected && !selection.profile.uses_overlay() {
        return Some(HubListing::Unused);
    }
    Some(match status.connection {
        ConnectionState::Connecting { .. } => HubListing::Connecting,
        _ if !hub.lists_peers => HubListing::Unanswered,
        ConnectionState::Down { .. } => HubListing::LastKnown,
        _ => HubListing::Current,
    })
}

/// The id of the fake hub `number`: a key nobody holds.
pub(crate) fn hub_id(number: u8) -> ProfileId {
    ProfileId::from_hub_key(WgPublicKey::from_bytes([number; 32]))
}

/// The name a new hub on `overlay` gets when the user gives none, as the real agent makes it.
pub(crate) fn default_name(overlay: Overlay) -> ProfileName {
    let [_, second, third, _] = overlay.network().network().octets();
    let name = match third {
        0 => format!("hub-{second}"),
        _ => format!("hub-{second}-{third}"),
    };
    name.parse()
        .unwrap_or_else(|_| unreachable!("hub- and numbers make a DNS label"))
}

/// The sample hub at `index`: the design's three, then ones on overlays of their own.
fn sample(index: u8) -> BundleSummary {
    let place = usize::from(index);
    let (name, overlay, host) = match SAMPLES.get(place) {
        Some((name, overlay)) => (
            (*name).to_owned(),
            (*overlay).to_owned(),
            SAMPLE_HOSTS[place],
        ),
        None => (
            format!("branch-{index}"),
            format!("10.{}.0.0/24", 70 + index),
            21,
        ),
    };
    bundle::node(index + 1, &name, &overlay, host)
}

impl World {
    /// The selected hub's overlay.
    pub(super) fn overlay(&self) -> Overlay {
        self.device
            .as_ref()
            .map_or(Overlay::DEFAULT, |device| device.overlay)
    }

    pub(super) fn selected_id(&self) -> Option<ProfileId> {
        self.hub.as_ref().map(|hub| hub.id)
    }

    /// Names the selected hub: `name` if the import gave one, else the name `hub` has here.
    pub(super) fn name_selected(&mut self, hub: &BundleHub, name: Option<ProfileName>) {
        let name = self.unique_name(hub.id, name.unwrap_or_else(|| hub.name.clone()));
        let slot = self.hub.as_ref().map_or(Slot::FIRST, |hub| hub.slot);
        self.hub = Some(Identity {
            name,
            ..Identity::new(hub, slot)
        });
    }

    /// The hub a call names; `None` when it names none, which is the selected one for a rule and
    /// every one for a service's level.
    pub(super) fn named_hub(&self, key: Option<&str>) -> Result<Option<ProfileId>, AgentError> {
        key.filter(|key| !key.is_empty())
            .map(|key| self.find_hub(key))
            .transpose()
    }

    /// Every hub's name, the selected one's first.
    pub(super) fn names(&self) -> ProfileNames {
        self.identities()
            .map(|hub| (hub.id, hub.name.clone()))
            .collect()
    }

    fn identities(&self) -> impl Iterator<Item = &Identity> {
        self.hub
            .iter()
            .chain(self.others.iter().map(|other| &other.hub))
    }

    /// The hub `key` names, by name or id.
    pub(super) fn find_hub(&self, key: &str) -> Result<ProfileId, AgentError> {
        self.names()
            .find(key)
            .ok_or_else(|| AgentError::ProfileNotFound {
                profile: key.to_owned(),
            })
    }

    fn other(&mut self, id: ProfileId) -> Option<&mut Other> {
        self.others.iter_mut().find(|other| other.hub.id == id)
    }

    /// `name`, or `name` with the first number that no hub but `id` has.
    fn unique_name(&self, id: ProfileId, name: ProfileName) -> ProfileName {
        let is_free = |name: &ProfileName| {
            self.identities()
                .all(|hub| hub.id == id || hub.name != *name)
        };
        if is_free(&name) {
            return name;
        }
        (2..)
            .filter_map(|number| format!("{name}-{number}").parse().ok())
            .find(is_free)
            .unwrap_or(name)
    }

    /// What an import of a bundle from `hub` would do on this device.
    pub(super) fn bundle_hub(&self, hub: &BundleHub) -> BundleHub {
        let known = self.identities().find(|known| known.id == hub.id);
        BundleHub {
            id: hub.id,
            replaces: known.is_some(),
            name: known.map_or_else(
                || self.unique_name(hub.id, hub.name.clone()),
                |known| known.name.clone(),
            ),
        }
    }

    fn free_slot(&self) -> Option<Slot> {
        Slot::all().find(|slot| self.identities().all(|hub| hub.slot != *slot))
    }

    fn is_named_by_a_rule(&self, id: ProfileId) -> bool {
        self.rules.entries().any(|entry| entry.via == Some(id))
    }

    /// Whether the hub's exit answers, while something keeps it: the hub is on, or a rule names
    /// it.
    fn exit_up(&self, hub: &Identity, connection: ConnectionState) -> Option<bool> {
        match connection {
            ConnectionState::Off => self.is_named_by_a_rule(hub.id).then_some(hub.answers),
            ConnectionState::Connecting { .. } => None,
            ConnectionState::Connected { .. } | ConnectionState::Reconnecting { .. } => Some(true),
            ConnectionState::Down { .. } => Some(false),
        }
    }

    /// LAN direct on the hub, whose peers are on `lan`: nothing is known unless it is on here and
    /// the hub is connected with its overlay.
    fn lan_direct(
        &self,
        hub: &Identity,
        overlay: Overlay,
        lan: &Lan,
        carries_overlay: bool,
    ) -> HubLanDirect {
        if self.lan_direct != Some(true) || !carries_overlay {
            return HubLanDirect::default();
        }
        let offer = Some(match hub.lan_direct {
            HubPart::Offered | HubPart::Blocked => LanDirectOffer::Offered,
            HubPart::TurnedOff => LanDirectOffer::TurnedOff,
            HubPart::TooOld => LanDirectOffer::TooOld,
        });
        let peers = lan.direct(overlay);
        match hub.lan_direct {
            HubPart::Offered => HubLanDirect {
                offer,
                problem: None,
                peers,
            },
            HubPart::Blocked => HubLanDirect {
                offer,
                problem: (!peers.is_empty()).then(|| BLOCKED.sentence().to_owned()),
                peers: Vec::new(),
            },
            HubPart::TurnedOff | HubPart::TooOld => HubLanDirect {
                offer,
                ..HubLanDirect::default()
            },
        }
    }

    /// Every hub as the status shows it, the selected one first.
    pub(super) fn profiles(&self) -> Vec<ProfileStatus> {
        let status = |hub: &Identity,
                      device: &BundleSummary,
                      lan: &Lan,
                      connection: ConnectionState,
                      selected: bool| {
            let carries_overlay = matches!(
                connection,
                ConnectionState::Connected { selection, .. }
                    if !selected || selection.profile.uses_overlay()
            );
            ProfileStatus {
                id: hub.id,
                name: hub.name.clone(),
                overlay: device.overlay.network(),
                address: device.peer.address(device.overlay),
                slot: hub.slot,
                selected,
                connection,
                refused: None,
                exit_up: self.exit_up(hub, connection),
                lan_direct: self.lan_direct(hub, device.overlay, lan, carries_overlay),
            }
        };
        let selected = self
            .hub
            .iter()
            .zip(&self.device)
            .map(|(hub, device)| status(hub, device, &self.lan, self.connection, true));
        let others = self.others.iter().map(|other| ProfileStatus {
            refused: other.refused.clone(),
            ..status(
                &other.hub,
                &other.device,
                &other.lan,
                other.connection,
                false,
            )
        });
        selected.chain(others).collect()
    }

    /// The devices on every connected hub, as the real agent lists them.
    pub(super) fn devices(&self, now: Timestamp) -> DeviceList {
        let lans = std::iter::once(&self.lan).chain(self.others.iter().map(|other| &other.lan));
        let mut hubs = Vec::new();
        let mut peers = Vec::new();
        for ((hub, status), lan) in self.identities().zip(self.profiles()).zip(lans) {
            let Some(listing) = listing(hub, &status) else {
                continue;
            };
            hubs.push(ListedHub {
                id: hub.id,
                name: hub.name.clone(),
                listing,
            });
            if !matches!(listing, HubListing::Current | HubListing::LastKnown) {
                continue;
            }
            let overlay = Overlay::containing(status.address);
            let own = HostNumber::new(status.address.octets()[3]);
            for mut peer in own
                .into_iter()
                .flat_map(|own| lan.proven(hub.id, overlay, own, now))
            {
                if listing == HubListing::LastKnown {
                    peer.place.presence = None;
                }
                peers.push(peer);
            }
        }
        DeviceList {
            hubs,
            devices: device_list::merge(peers),
        }
    }

    /// The names of this device and every hub's peers, as the real agent lists them. No kept
    /// service gives a name an answer here.
    pub(super) fn peer_names(&self, support: NameSupport, now: Timestamp) -> NameList {
        let lans = std::iter::once(&self.lan).chain(self.others.iter().map(|other| &other.lan));
        let devices = self
            .device
            .iter()
            .chain(self.others.iter().map(|other| &other.device));
        let hubs: Vec<NamedHub> = self
            .profiles()
            .into_iter()
            .zip(lans)
            .zip(devices)
            .filter_map(|((status, lan), device)| {
                let selection = status.connection.selection();
                let reached = selection
                    .is_some_and(|selection| !status.selected || selection.profile.uses_overlay());
                let overlay = Overlay::containing(status.address);
                let own = HostNumber::new(status.address.octets()[3]).ok()?;
                let this = ProvenPeer {
                    place: DeviceAddress {
                        hub: status.id,
                        peer: device.peer.clone(),
                        address: status.address,
                        presence: Some(Presence::Online {
                            last_handshake: now,
                        }),
                    },
                    device: None,
                    names: lan.names_of(own),
                };
                Some(NamedHub {
                    name: status.name,
                    peers: std::iter::once(this)
                        .chain(lan.proven(status.id, overlay, own, now))
                        .map(|peer| NamedPeer { peer, reached })
                        .collect(),
                })
            })
            .collect();
        NameList {
            support,
            entries: PeerNames::new(&hubs).entries().to_vec(),
        }
    }

    /// The LAN and the peer's name that `key` gives: `nas-04` for the selected hub's, or
    /// `office/nas-04`.
    pub(super) fn place<'k>(&mut self, key: &'k str) -> Result<(&mut Lan, &'k str), NotOnLan> {
        let Some((hub, peer)) = key.split_once('/') else {
            return Ok((&mut self.lan, key));
        };
        let id = self
            .find_hub(hub)
            .map_err(|_| NotOnLan::named(format!("hub {hub}")))?;
        if self.selected_id() == Some(id) {
            return Ok((&mut self.lan, peer));
        }
        self.other(id)
            .map(|other| (&mut other.lan, peer))
            .ok_or_else(|| NotOnLan::named(format!("hub {hub}")))
    }

    /// Takes the selected hub out of the state, to keep it as one of the others.
    fn take_selected(&mut self) -> Option<Other> {
        let hub = self.hub.take()?;
        let device = self.device.take()?;
        let selection = self.selection.take()?;
        let connection = std::mem::replace(&mut self.connection, ConnectionState::Off);
        let lan = std::mem::replace(&mut self.lan, Lan::alone());
        Some(Other {
            hub,
            device,
            selection,
            connection,
            refused: None,
            lan,
        })
    }

    fn put_selected(&mut self, to: Other) {
        self.hub = Some(to.hub);
        self.device = Some(to.device);
        self.selection = Some(to.selection);
        self.lan = to.lan;
        self.services_synced_at = None;
        self.place_device();
    }

    /// Adds the bundle's hub beside the others, off.
    fn add_other(
        &mut self,
        device: BundleSummary,
        name: ProfileName,
        profile: Profile,
    ) -> Result<(), AgentError> {
        let Some(hub) = &device.hub else {
            return Err(AgentError::BundleNotRecognized);
        };
        let slot = self
            .free_slot()
            .ok_or_else(|| AgentError::ProfileConflict {
                detail: shared::ProfileConflict::NoSlot {
                    name: name.clone(),
                    count: Slot::COUNT,
                }
                .to_string(),
            })?;
        let hub = Identity {
            name: self.unique_name(hub.id, name),
            ..Identity::new(hub, slot)
        };
        self.others.push(Other {
            hub,
            lan: Lan::office(&device.peer),
            device,
            selection: Selection {
                profile,
                exit: Exit::Reality,
            },
            connection: ConnectionState::Off,
            refused: None,
        });
        Ok(())
    }

    /// Why the hub `id` cannot connect: a connected hub with its overlay, said as the real agent
    /// says it.
    fn overlap(&self, id: ProfileId) -> Option<String> {
        let profiles = self.profiles();
        let hub = profiles.iter().find(|hub| hub.id == id)?;
        let clash = profiles.iter().find(|other| {
            other.id != id
                && other.connection != ConnectionState::Off
                && other.overlay.overlaps(&hub.overlay)
        })?;
        Some(
            shared::ProfileConflict::Overlay {
                name: hub.name.clone(),
                overlay: hub.overlay,
                other: clash.name.clone(),
                other_overlay: clash.overlay,
            }
            .to_string(),
        )
    }

    /// Turns off the other hubs whose overlay the selected one is about to route, and says so in
    /// their status, as the real agent does.
    pub(super) fn yield_overlay(&mut self) {
        let Some(id) = self.selected_id() else {
            return;
        };
        let network = self.overlay().network();
        let profiles = self.profiles();
        let Some(selected) = profiles.iter().find(|hub| hub.id == id) else {
            return;
        };
        for other in &mut self.others {
            let overlay = other.device.overlay.network();
            if other.is_on() && overlay.overlaps(&network) {
                other.connection = ConnectionState::Off;
                other.refused = Some(
                    shared::ProfileConflict::Overlay {
                        name: other.hub.name.clone(),
                        overlay,
                        other: selected.name.clone(),
                        other_overlay: network,
                    }
                    .to_string(),
                );
            }
        }
    }
}

impl FakeAgent {
    /// The overlay the selected hub's addresses are in.
    pub(super) fn overlay(&self) -> Overlay {
        self.world().overlay()
    }

    /// As [`World::named_hub`].
    pub(super) fn named_hub(
        &self,
        key: Option<&str>,
    ) -> Result<Option<ProfileId>, contract::Error> {
        Ok(self.world().named_hub(key)?)
    }

    /// Starts with the design's three hubs, the selected one called home, and rules that go
    /// through office and lab.
    pub(super) fn start_with_sample_hubs(&self) {
        let sent = self
            .rename_hub(SAMPLE_FIRST, SAMPLES[0].0)
            .and_then(|_| Ok(self.set_hubs(3)?));
        debug_assert!(sent.is_ok(), "the hubs scenario starts with one hub");
        let mut world = self.world();
        for (value, name) in [
            ("intranet.example.org", "office"),
            ("203.0.113.0/24", "lab"),
        ] {
            let via = world.find_hub(name).ok();
            let rule = world
                .rules
                .list(RuleListKind::Always)
                .iter()
                .find(|rule| rule.to_string().contains(value))
                .cloned();
            if let Some(rule) = rule {
                world.rules.set_via(&rule, via);
            }
        }
        self.publish(&world);
    }

    /// Holds `count` hubs: the selected one and the first samples after it, all off but office.
    ///
    /// # Errors
    /// [`AgentError::NoProfile`] before a profile is imported.
    pub fn set_hubs(&self, count: u8) -> Result<(), AgentError> {
        let mut world = self.world();
        let selected = world.selected_id().ok_or(AgentError::NoProfile)?;
        world.others.clear();
        let samples = (0..Slot::COUNT)
            .map(sample)
            .filter(|device| device.hub.as_ref().map(|hub| hub.id) != Some(selected))
            .take(usize::from(count.saturating_sub(1)));
        for device in samples {
            let name = device
                .hub
                .as_ref()
                .map_or_else(|| default_name(device.overlay), |hub| hub.name.clone());
            let is_office = name.as_str() == SAMPLES[1].0;
            world.add_other(device, name, Profile::Lan)?;
            if is_office && let Some(office) = world.others.last_mut() {
                office.settle();
            }
        }
        self.publish(&world);
        Ok(())
    }

    /// Makes a hub's exit answer, or not. An off hub changes only what its rules get.
    ///
    /// # Errors
    /// [`AgentError::ProfileNotFound`] for a hub this device does not have.
    pub fn set_hub_answers(&self, key: &str, answers: bool) -> Result<(), AgentError> {
        let mut world = self.world();
        let id = world.find_hub(key)?;
        if let Some(other) = world.other(id) {
            other.hub.answers = answers;
            if other.is_on() {
                other.settle();
            }
        } else {
            if let Some(hub) = &mut world.hub {
                hub.answers = answers;
            }
            if world.connection != ConnectionState::Off {
                world.stop_script();
                let phase = if answers {
                    Phase::Connected
                } else {
                    Phase::Down
                };
                self.set(&mut world, phase);
            }
        }
        self.publish(&world);
        Ok(())
    }

    /// Makes a hub answer, or be connected without ever having listed its peers.
    ///
    /// # Errors
    /// [`AgentError::ProfileNotFound`] for a hub this device does not have.
    pub fn set_hub_lists(&self, key: &str, lists: bool) -> Result<(), AgentError> {
        let mut world = self.world();
        let id = world.find_hub(key)?;
        if let Some(other) = world.other(id) {
            other.hub.lists_peers = lists;
        } else if let Some(hub) = &mut world.hub {
            hub.lists_peers = lists;
        }
        Ok(())
    }

    /// Takes a peer's proof of which device it is; `office/nas-04` names one of another hub.
    ///
    /// # Errors
    /// [`NotOnLan`] for a peer the hub does not hold.
    pub fn forget_proof(&self, peer: &str) -> Result<(), NotOnLan> {
        let mut world = self.world();
        let (lan, name) = world.place(peer)?;
        lan.forget_proof(name)
    }

    /// Plays an agent that lists the devices of every hub, or one from before it.
    pub fn set_lists_devices(&self, lists: bool) {
        self.world().lists_devices = lists;
    }

    /// Says which names of peers work here; `None` plays an agent from before them.
    pub fn set_names(&self, support: Option<NameSupport>) {
        self.world().names = support;
    }

    /// Has the selected hub answer an admin's change, or say nothing.
    pub fn set_admin_answers(&self, answers: bool) {
        self.world().admin_answers = answers;
    }

    /// Makes a hub one that knows names set by hand, or one from before them.
    ///
    /// # Errors
    /// [`AgentError::ProfileNotFound`] for a hub this device does not have.
    pub fn set_hub_takes_names(&self, key: &str, takes_names: bool) -> Result<(), AgentError> {
        let mut world = self.world();
        let id = world.find_hub(key)?;
        if let Some(other) = world.other(id) {
            other.lan.set_takes_names(takes_names);
        } else {
            world.lan.set_takes_names(takes_names);
        }
        Ok(())
    }

    /// Gives a peer these names by hand, as another admin would; `office/nas-04` names one of
    /// another hub.
    ///
    /// # Errors
    /// [`NotOnLan`] for a peer the hub does not hold.
    pub fn call_peer(&self, peer: &str, names: &[PeerName]) -> Result<(), NotOnLan> {
        let mut world = self.world();
        let (lan, name) = world.place(peer)?;
        lan.call(name, names)
    }

    /// Sets what a hub does with LAN direct.
    ///
    /// # Errors
    /// [`AgentError::ProfileNotFound`] for a hub this device does not have.
    pub fn set_hub_part(&self, key: &str, part: HubPart) -> Result<(), AgentError> {
        let mut world = self.world();
        let id = world.find_hub(key)?;
        if let Some(other) = world.other(id) {
            other.hub.lan_direct = part;
        } else if let Some(hub) = &mut world.hub {
            hub.lan_direct = part;
        }
        self.publish(&world);
        Ok(())
    }

    /// Puts a peer on this device's LAN, or takes it off: on every hub that holds it, or on one as
    /// `office/nas-04`.
    ///
    /// # Errors
    /// [`NotOnLan`] for a peer no hub holds.
    pub fn set_direct(&self, peer: &str, direct: bool) -> Result<(), NotOnLan> {
        let mut world = self.world();
        if peer.contains('/') {
            let (lan, name) = world.place(peer)?;
            lan.set_direct(name, direct)?;
            self.publish(&world);
            return Ok(());
        }
        let others = world.others.iter_mut().map(|other| &mut other.lan);
        let on_another = others
            .map(|lan| lan.set_direct(peer, direct))
            .any(|set| set.is_ok());
        let on_selected = world.lan.set_direct(peer, direct);
        if !on_another {
            on_selected?;
        }
        self.publish(&world);
        Ok(())
    }

    pub(super) fn connect_hub(&self, key: &str) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let id = world.find_hub(key)?;
        if world.selected_id() == Some(id) {
            drop(world);
            return self.connect_with(None);
        }
        if let Some(detail) = world.overlap(id) {
            return Err(AgentError::ProfileConflict { detail });
        }
        self.start_other(&mut world, id);
        Ok(())
    }

    /// Starts connecting the other hub `id`, unless it is on.
    fn start_other(&self, world: &mut World, id: ProfileId) {
        let Some(other) = world.other(id) else {
            return;
        };
        other.refused = None;
        if matches!(
            other.connection,
            ConnectionState::Connected { .. } | ConnectionState::Down { .. }
        ) {
            return;
        }
        other.connection = ConnectionState::Connecting {
            selection: other.selection,
        };
        self.publish(world);
        let agent = self.clone();
        let wait = self.inner.options.timings.connect;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let mut world = agent.world();
            if let Some(other) = world.other(id)
                && matches!(other.connection, ConnectionState::Connecting { .. })
            {
                other.settle();
                agent.publish(&world);
            }
        });
    }

    pub(super) fn disconnect_hub(&self, key: &str) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let id = world.find_hub(key)?;
        let Some(other) = world.other(id) else {
            drop(world);
            return self.disconnect_now();
        };
        other.connection = ConnectionState::Off;
        other.refused = None;
        self.publish(&world);
        Ok(())
    }

    /// Selects a hub as the real agent does: the one before stays on or off beside it, and the
    /// new one starts its own tunnel if it was on.
    pub(super) fn select_hub(&self, key: &str) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let id = world.find_hub(key)?;
        let Some(position) = world.others.iter().position(|other| other.hub.id == id) else {
            return Ok(());
        };
        world.stop_script();
        let to = world.others.remove(position);
        let was_on = to.is_on();
        if let Some(previous) = world.take_selected() {
            let from = previous.hub.id;
            let is_settled = matches!(
                previous.connection,
                ConnectionState::Off | ConnectionState::Connected { .. }
            );
            world.others.insert(position, previous);
            if !is_settled {
                self.start_other(&mut world, from);
            }
        }
        world.put_selected(to);
        if was_on {
            self.start_connecting(&mut world);
        } else {
            self.set(&mut world, Phase::Off);
        }
        Ok(())
    }

    pub(super) fn rename_hub(&self, key: &str, name: &str) -> Result<ProfileName, contract::Error> {
        let mut world = self.begin()?;
        let name: ProfileName = name.parse()?;
        let id = world.find_hub(key)?;
        let given = world.unique_name(id, name);
        if let Some(other) = world.other(id) {
            other.hub.name = given.clone();
        } else if let Some(hub) = &mut world.hub {
            hub.name = given.clone();
        }
        self.publish(&world);
        Ok(given)
    }

    pub(super) fn remove_hub(&self, key: &str) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let id = world.find_hub(key)?;
        if world.selected_id() == Some(id) {
            return Err(AgentError::ProfileConflict {
                detail: "the selected profile cannot be removed; select another first".to_owned(),
            });
        }
        world.others.retain(|other| other.hub.id != id);
        self.publish(&world);
        Ok(())
    }

    /// Takes a bundle from a hub that is not the selected one: it replaces that hub in place, or
    /// is added beside the others. Returns the hub as it is here now.
    pub(super) fn import_other(
        &self,
        world: &mut World,
        device: BundleSummary,
        hub: &BundleHub,
        start: Start,
    ) -> Result<(), AgentError> {
        let Start {
            profile,
            connect,
            name,
        } = start;
        let id = hub.id;
        let given = world.unique_name(id, name.unwrap_or_else(|| hub.name.clone()));
        if let Some(other) = world.other(id) {
            other.device = device;
            other.hub.name = given;
        } else {
            world.add_other(device, given, profile)?;
        }
        self.publish(world);
        if connect {
            if let Some(detail) = world.overlap(id) {
                return Err(AgentError::ProfileConflict { detail });
            }
            self.start_other(world, id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Duration};

    use super::*;
    use crate::{Options, Scenario, Timings};

    const QUICK: Duration = Duration::from_millis(20);
    const FIRST: &[u8] = include_bytes!("../../fixtures/laptop-07.groupn");
    const OFFICE: &[u8] = include_bytes!("../../fixtures/laptop-07-office.groupn");

    fn agent(scenario: Scenario) -> FakeAgent {
        FakeAgent::new(Options {
            scenario,
            connect_fails: false,
            timings: Timings {
                connect: QUICK,
                reconnect: QUICK,
                stay_up: QUICK,
                stay_down: QUICK,
            },
            log: false,
        })
    }

    fn states(agent: &FakeAgent) -> Vec<(String, bool, bool)> {
        agent
            .status()
            .profiles
            .iter()
            .map(|hub| {
                (
                    hub.name.to_string(),
                    hub.selected,
                    hub.connection != ConnectionState::Off,
                )
            })
            .collect()
    }

    fn row(name: &str, selected: bool, on: bool) -> (String, bool, bool) {
        (name.to_owned(), selected, on)
    }

    #[tokio::test]
    async fn test_one_hub_is_listed_under_its_default_name() {
        let agent = agent(Scenario::Connected);
        assert_eq!(states(&agent), [row("hub-66", true, true)]);
        assert_eq!(agent.status().max_profiles, 8);
    }

    #[tokio::test]
    async fn test_lan_direct_follows_the_switch_the_hub_and_the_peers_presence() {
        let agent = agent(Scenario::Hubs);
        let part = |agent: &FakeAgent, hub: usize| agent.status().profiles[hub].lan_direct.clone();
        agent.set_direct("home/nas-04", true).unwrap();
        agent.set_direct("build-01", true).unwrap();
        assert!(agent.set_direct("nobody", true).is_err());
        assert_eq!(part(&agent, 0).peers, [Ipv4Addr::new(10, 66, 0, 24)]);
        assert_eq!(part(&agent, 1).peers, [Ipv4Addr::new(10, 67, 0, 15)]);
        assert_eq!(part(&agent, 2), HubLanDirect::default(), "lab is off");

        agent.set_hub_part("office", HubPart::TurnedOff).unwrap();
        assert_eq!(part(&agent, 1).offer, Some(LanDirectOffer::TurnedOff));
        assert!(part(&agent, 1).peers.is_empty());
        agent.set_hub_part("home", HubPart::Blocked).unwrap();
        assert!(part(&agent, 0).problem.is_some() && part(&agent, 0).peers.is_empty());
        agent.set_hub_part("home", HubPart::Offered).unwrap();
        agent.set_online("nas-04", false).unwrap();
        assert!(part(&agent, 0).peers.is_empty());

        agent.set_lan_direct_as(Some(false));
        assert_eq!(part(&agent, 1), HubLanDirect::default());
    }

    /// Each device as `nas-04 10.66.0.24 10.67.0.40`, online, unknown and offline in that order.
    fn devices(agent: &FakeAgent) -> Vec<String> {
        let list = agent.world().devices(Timestamp::now());
        list.devices
            .iter()
            .map(|device| {
                let addresses = device.addresses.iter().map(|place| place.address);
                addresses.fold(device.name.to_string(), |text, address| {
                    format!("{text} {address}")
                })
            })
            .collect()
    }

    fn listings(agent: &FakeAgent) -> Vec<HubListing> {
        let list = agent.world().devices(Timestamp::now());
        list.hubs.iter().map(|hub| hub.listing).collect()
    }

    #[tokio::test]
    async fn test_the_devices_of_both_hubs_are_one_list_without_this_one() {
        let agent = agent(Scenario::Hubs);
        assert_eq!(listings(&agent), [HubListing::Current; 2], "lab is off");
        assert_eq!(
            devices(&agent),
            [
                "build-01 10.67.0.15",
                "desk-01 10.66.0.22",
                "desk-01 10.67.0.22",
                "laptop-02 10.66.0.23 10.67.0.41",
                "nas-04 10.66.0.24 10.67.0.40",
                "phone-05 10.66.0.26 10.67.0.42",
                "phone-03 10.66.0.25",
            ]
        );

        agent.set_online("laptop-02", false).unwrap();
        agent.forget_proof("office/nas-04").unwrap();
        let listed = devices(&agent);
        assert!(listed.contains(&"laptop-02 10.67.0.41 10.66.0.23".to_owned()));
        assert!(listed.contains(&"nas-04 10.67.0.40".to_owned()));
        assert!(agent.forget_proof("nowhere/nas-04").is_err());
    }

    /// The forms that show for a peer: a short name as `bank`, one that leads elsewhere with its
    /// hub.
    fn shown_names(agent: &FakeAgent, peer: &str) -> Vec<String> {
        let list = agent
            .world()
            .peer_names(NameSupport::Short, Timestamp::now());
        let entries = list.entries.iter().filter(|entry| entry.active);
        entries
            .filter(|entry| entry.peer.as_str() == peer)
            .map(|entry| match entry.short {
                true => entry.name.to_string(),
                false => entry.full_name(),
            })
            .collect()
    }

    #[tokio::test]
    async fn test_names_cover_another_hubs_desk_and_a_hub_from_before_names_set_by_hand() {
        let agent = agent(Scenario::Hubs);
        assert_eq!(
            shown_names(&agent, "nas-04"),
            ["nas-04", "bank", "files", "nas-04"]
        );
        let desks = shown_names(&agent, "desk-01");
        assert_eq!(desks.len(), 11);
        assert_eq!(
            desks[9..],
            ["desk-01.office.groupn.internal", "workshop"].map(str::to_owned)
        );

        agent.set_hub_takes_names("home", false).unwrap();
        assert_eq!(shown_names(&agent, "nas-04"), ["nas-04", "nas-04"]);
        assert_eq!(shown_names(&agent, "desk-01").len(), 3);
        assert!(agent.set_hub_takes_names("nowhere", true).is_err());

        let cloud = "cloud".parse().unwrap();
        agent.call_peer("office/build-01", &[cloud]).unwrap();
        assert_eq!(shown_names(&agent, "build-01"), ["build-01", "cloud"]);
    }

    #[tokio::test]
    async fn test_each_way_a_hub_can_stand_can_be_played() {
        let agent = agent(Scenario::Hubs);
        agent.set_hub_answers("office", false).unwrap();
        assert_eq!(
            listings(&agent),
            [HubListing::Current, HubListing::LastKnown]
        );
        let unknown = agent.world().devices(Timestamp::now()).devices;
        assert!(unknown.iter().any(|device| device.presence.is_none()));

        agent.set_hub_answers("office", true).unwrap();
        agent.set_hub_lists("office", false).unwrap();
        assert_eq!(
            listings(&agent),
            [HubListing::Current, HubListing::Unanswered]
        );
        agent.disconnect_hub("office").unwrap();
        assert_eq!(listings(&agent), [HubListing::Current]);
        assert!(devices(&agent).contains(&"nas-04 10.66.0.24".to_owned()));
    }

    #[tokio::test]
    async fn test_the_hubs_scenario_shows_the_designs_three() {
        let agent = agent(Scenario::Hubs);
        assert_eq!(
            states(&agent),
            [
                row("home", true, true),
                row("office", false, true),
                row("lab", false, false),
            ]
        );
        let lab = &agent.status().profiles[2];
        assert_eq!(lab.exit_up, Some(true), "a rule keeps lab's exit");
    }

    #[tokio::test]
    async fn test_a_hub_with_a_connected_hubs_overlay_is_refused_by_name() {
        let agent = agent(Scenario::Hubs);
        assert_eq!(
            agent.connect_hub("lab"),
            Err(AgentError::ProfileConflict {
                detail: "lab's overlay 10.66.0.0/24 overlaps home's 10.66.0.0/24; disconnect home \
                         first"
                    .to_owned()
            })
        );
    }

    #[tokio::test]
    async fn test_selecting_an_off_hub_leaves_the_device_with_it_off_and_the_other_on() {
        let agent = agent(Scenario::Hubs);
        agent.select_hub("lab").unwrap();
        assert_eq!(
            states(&agent),
            [
                row("lab", true, false),
                row("office", false, true),
                row("home", false, true),
            ]
        );
        assert_eq!(agent.status().connection, ConnectionState::Off);
    }

    #[tokio::test]
    async fn test_connecting_the_selected_hub_turns_off_the_one_with_its_overlay() {
        let agent = agent(Scenario::Hubs);
        agent.select_hub("lab").unwrap();
        agent.connect_hub("lab").unwrap();
        let status = agent.status();
        assert_eq!(status.profiles[2].connection, ConnectionState::Off);
        assert!(status.profiles[2].refused.is_some());
    }

    #[tokio::test]
    async fn test_a_hub_that_stops_answering_is_down_and_an_off_one_only_loses_its_exit() {
        let agent = agent(Scenario::Hubs);
        agent.set_hub_answers("office", false).unwrap();
        agent.set_hub_answers("lab", false).unwrap();
        let profiles = agent.status().profiles;
        assert!(matches!(
            profiles[1].connection,
            ConnectionState::Down { .. }
        ));
        assert_eq!(profiles[2].connection, ConnectionState::Off);
        assert_eq!(profiles[2].exit_up, Some(false));
    }

    #[tokio::test]
    async fn test_a_disconnected_hub_connects_again() {
        let agent = agent(Scenario::Hubs);
        agent.disconnect_hub("office").unwrap();
        assert_eq!(agent.status().profiles[1].connection, ConnectionState::Off);
        let mut statuses = agent.subscribe();
        agent.connect_hub("office").unwrap();
        let up = statuses.wait_for(|status| {
            matches!(
                status.profiles[1].connection,
                ConnectionState::Connected { .. }
            )
        });
        tokio::time::timeout(Duration::from_secs(1), up)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn test_a_second_hubs_bundle_is_added_off_and_the_same_one_replaces_it() {
        let agent = agent(Scenario::Connected);
        let start = |name: Option<&str>| Start {
            profile: Profile::Lan,
            connect: false,
            name: name.map(|name| name.parse().unwrap()),
        };

        assert!(!agent.preview(OFFICE).unwrap().hub.unwrap().replaces);
        agent.import(OFFICE, start(Some("office"))).unwrap();
        assert_eq!(
            states(&agent),
            [row("hub-66", true, true), row("office", false, false)]
        );

        let again = agent.preview(OFFICE).unwrap().hub.unwrap();
        assert_eq!((again.name.as_str(), again.replaces), ("office", true));
        agent.import(FIRST, start(None)).unwrap();
        assert_eq!(states(&agent)[0], row("hub-66", true, false));
    }

    #[tokio::test]
    async fn test_a_taken_name_gets_a_number_and_the_selected_hub_stays() {
        let agent = agent(Scenario::Hubs);
        assert_eq!(
            agent.rename_hub("lab", "Office").unwrap().as_str(),
            "office-2"
        );
        assert!(agent.rename_hub("lab", "two words").is_err());
        assert!(matches!(
            agent.remove_hub("home"),
            Err(AgentError::ProfileConflict { .. })
        ));
        agent.remove_hub("office").unwrap();
        assert_eq!(states(&agent).len(), 2);
    }

    #[tokio::test]
    async fn test_a_ninth_hub_has_no_place() {
        let agent = agent(Scenario::Connected);
        agent.set_hubs(8).unwrap();
        assert_eq!(agent.status().profiles.len(), 8);
        let ninth = String::from_utf8(OFFICE.to_vec())
            .unwrap()
            .replace("\"number\": 2", "\"number\": 99");
        let start = || Start {
            profile: Profile::Lan,
            connect: false,
            name: Some("ninth".parse().unwrap()),
        };

        assert_eq!(
            agent.import(ninth.as_bytes(), start()).unwrap_err(),
            AgentError::ProfileConflict {
                detail: "ninth cannot be added: this device holds 8 profiles at most".to_owned()
            }
        );
        agent.remove_hub("office").unwrap();
        agent.import(ninth.as_bytes(), start()).unwrap();
        assert_eq!(agent.status().profiles.len(), 8);
    }
}
