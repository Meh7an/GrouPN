//! The hubs a device has joined (v0.3 M2.1). Each is a [`HubProfile`]: the hub's
//! [`ClientProfile`], the name the user knows it by, its link slot, and whether it is connected.
//! Several can be connected at once; one of them is the selected ("global") profile.

use std::{cmp::Ordering, fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    ClientProfile, Ipv4Network, Selection, ValidationError, WgPublicKey, encoding::serde_via_text,
    net::check_label, tunnel::Slot,
};

/// A hub profile's identity: the hub's WireGuard public key, so a bundle from the same hub
/// imported again updates that profile instead of adding another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileId(WgPublicKey);

impl ProfileId {
    /// The id of `profile`'s hub.
    pub const fn of(profile: &ClientProfile) -> Self {
        Self(profile.server.wg_public_key)
    }

    /// The id of the hub whose WireGuard public key is `key`.
    pub const fn from_hub_key(key: WgPublicKey) -> Self {
        Self(key)
    }

    /// The hub's WireGuard public key.
    pub const fn hub_key(&self) -> &WgPublicKey {
        &self.0
    }

    /// The id's text form: the key's base64.
    pub fn to_text(&self) -> String {
        self.0.to_text()
    }
}

impl Ord for ProfileId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.as_bytes().cmp(other.0.as_bytes())
    }
}

impl PartialOrd for ProfileId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl FromStr for ProfileId {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self)
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

serde_via_text!(ProfileId, to_text);

/// The name a hub profile is shown by: one DNS label, such as `oracle`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProfileName(String);

impl ProfileName {
    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name a profile gets when the user gives none: `hub-` and the octets of its overlay
    /// after the first, the zeros left out, so the hub on 10.66.0.0/24 is `hub-66` and one on
    /// 10.67.3.0/24 is `hub-67-3`.
    pub fn default_for(profile: &ClientProfile) -> Self {
        let [_, second, third, _] = profile.overlay.network().network().octets();
        match third {
            0 => Self(format!("hub-{second}")),
            _ => Self(format!("hub-{second}-{third}")),
        }
    }
}

impl FromStr for ProfileName {
    type Err = ValidationError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let lower = name.to_ascii_lowercase();
        match check_label(&lower) {
            Ok(()) => Ok(Self(lower)),
            Err(problem) => Err(ValidationError::ProfileName {
                name: name.to_owned(),
                problem,
            }),
        }
    }
}

impl fmt::Display for ProfileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_via_text!(ProfileName, as_str);

/// The names of the hubs a device has joined, for text that names one: a rule keeps the hub's
/// id, and people read and type its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileNames(Vec<(ProfileId, ProfileName)>);

impl ProfileNames {
    /// The id `key` names: a profile's name in any case, or its id's text.
    pub fn find(&self, key: &str) -> Option<ProfileId> {
        let lower = key.to_ascii_lowercase();
        self.0
            .iter()
            .find(|(id, name)| name.as_str() == lower || id.to_text() == key)
            .map(|(id, _)| *id)
    }

    /// The name of the profile `id`; `None` for a hub this device has not joined.
    pub fn name(&self, id: ProfileId) -> Option<&ProfileName> {
        self.0
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, name)| name)
    }

    /// What stands for the profile `id` in text: its name, or its id's text for a hub this
    /// device has not joined.
    pub fn label(&self, id: ProfileId) -> String {
        match self.name(id) {
            Some(name) => name.to_string(),
            None => id.to_text(),
        }
    }
}

impl FromIterator<(ProfileId, ProfileName)> for ProfileNames {
    fn from_iter<I: IntoIterator<Item = (ProfileId, ProfileName)>>(names: I) -> Self {
        Self(names.into_iter().collect())
    }
}

/// One hub this device has joined, as the agent keeps it. The profile holds the WireGuard
/// private key and the VLESS UUID, which `Debug` redacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubProfile {
    pub name: ProfileName,
    /// The link it uses while connected.
    pub slot: Slot,
    /// Whether the user's last word for it was Connect, so a restart connects it again.
    pub connected: bool,
    /// The profile and exit route it uses while it is the selected one; a profile that is not
    /// selected carries its overlay alone, through this exit route.
    pub selection: Selection,
    pub profile: ClientProfile,
}

impl HubProfile {
    /// The profile's identity.
    pub const fn id(&self) -> ProfileId {
        ProfileId::of(&self.profile)
    }

    /// The overlay network it routes.
    pub fn overlay(&self) -> Ipv4Network {
        self.profile.overlay.network()
    }
}

/// Why a profile cannot be connected next to the ones that are.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProfileConflict {
    #[error(
        "{name}'s overlay {overlay} overlaps {other}'s {other_overlay}; disconnect {other} first"
    )]
    Overlay {
        name: ProfileName,
        overlay: Ipv4Network,
        other: ProfileName,
        other_overlay: Ipv4Network,
    },
    #[error("{name} cannot be added: this device holds {count} profiles at most")]
    NoSlot { name: ProfileName, count: u8 },
}

/// Refuses `profile` when its overlay overlaps the overlay of one of `connected` (itself left
/// out), since two hubs cannot route one network.
///
/// # Errors
/// [`ProfileConflict::Overlay`] naming both profiles and their overlays.
pub fn check_overlay<'a>(
    profile: &HubProfile,
    connected: impl IntoIterator<Item = &'a HubProfile>,
) -> Result<(), ProfileConflict> {
    let overlay = profile.overlay();
    let clash = connected
        .into_iter()
        .filter(|other| other.id() != profile.id())
        .find(|other| other.overlay().overlaps(&overlay));
    match clash {
        Some(other) => Err(ProfileConflict::Overlay {
            name: profile.name.clone(),
            overlay,
            other: other.name.clone(),
            other_overlay: other.overlay(),
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;
    use crate::{
        DeviceKind, Exit, HostNumber, Overlay, Peer, Profile, ServerEndpoint, VlessUuid,
        WgPrivateKey,
    };

    fn hub(name: &str, overlay: &str, key: u8) -> HubProfile {
        let overlay = Overlay::new(overlay.parse().unwrap()).unwrap();
        HubProfile {
            name: name.parse().unwrap(),
            slot: Slot::FIRST,
            connected: true,
            selection: Selection {
                profile: Profile::Full,
                exit: Exit::Reality,
            },
            profile: ClientProfile {
                peer: Peer::new(
                    "desk-01".parse().unwrap(),
                    DeviceKind::Node,
                    HostNumber::new(22).unwrap(),
                    Vec::new(),
                )
                .unwrap(),
                wg_private_key: WgPrivateKey::from_bytes([1; 32]),
                vless_uuid: VlessUuid::from_bytes([2; 16]),
                server: ServerEndpoint {
                    address: Ipv4Addr::new(198, 51, 100, key),
                    reality_sni: "www.example.com".parse().unwrap(),
                    reality_public_key: crate::RealityPublicKey::from_bytes([3; 32]),
                    short_id: "0123456789abcdef".parse().unwrap(),
                    wg_public_key: WgPublicKey::from_bytes([key; 32]),
                    reality_port: 443,
                },
                cdn: None,
                lan_routes: vec![overlay.network()],
                app_hosts: Vec::new(),
                node_mtu: 60000,
                app_mtu: 9000,
                overlay,
            },
        }
    }

    #[test]
    fn test_id_is_the_hubs_key_and_reads_back_from_its_text() {
        let dehost = hub("dehost", "10.66.0.0/24", 4);
        let id = dehost.id();

        assert_eq!(id.hub_key(), &WgPublicKey::from_bytes([4; 32]));
        assert_eq!(id.to_text().parse::<ProfileId>().unwrap(), id);
        assert_eq!(
            serde_json::to_string(&id).unwrap(),
            format!("\"{}\"", id.to_text())
        );
    }

    #[test]
    fn test_profile_names_find_a_hub_by_name_or_id_and_label_an_unknown_one_by_id() {
        let oracle = hub("oracle", "10.67.0.0/24", 5);
        let gone = hub("gone", "10.68.0.0/24", 6).id();
        let names: ProfileNames = [(oracle.id(), oracle.name.clone())].into_iter().collect();

        assert_eq!(names.find("Oracle"), Some(oracle.id()));
        assert_eq!(names.find(&oracle.id().to_text()), Some(oracle.id()));
        assert_eq!(names.find("gone"), None);
        assert_eq!(names.label(oracle.id()), "oracle");
        assert_eq!(names.label(gone), gone.to_text());
    }

    #[test]
    fn test_default_name_is_hub_and_the_overlays_middle_octets() {
        let oracle = hub("x", "10.67.0.0/24", 5);
        let other = hub("y", "172.16.3.0/24", 6);
        assert_eq!(ProfileName::default_for(&oracle.profile).as_str(), "hub-67");
        assert_eq!(
            ProfileName::default_for(&other.profile).as_str(),
            "hub-16-3"
        );
    }

    #[test]
    fn test_name_is_one_label_kept_in_lower_case() {
        assert_eq!("Oracle".parse::<ProfileName>().unwrap().as_str(), "oracle");
        assert!("two words".parse::<ProfileName>().is_err());
        assert!("a.b".parse::<ProfileName>().is_err());
        assert!("".parse::<ProfileName>().is_err());
    }

    #[test]
    fn test_overlapping_overlay_is_refused_naming_both_profiles() {
        let dehost = hub("dehost", "10.66.0.0/24", 4);
        let old = hub("old", "10.66.0.0/24", 6);

        let refused = check_overlay(&old, [&dehost]).unwrap_err();

        assert_eq!(
            refused.to_string(),
            "old's overlay 10.66.0.0/24 overlaps dehost's 10.66.0.0/24; disconnect dehost first"
        );
    }

    #[test]
    fn test_other_overlays_and_the_profile_itself_pass() {
        let dehost = hub("dehost", "10.66.0.0/24", 4);
        let oracle = hub("oracle", "10.67.0.0/24", 5);

        assert_eq!(check_overlay(&oracle, [&dehost]), Ok(()));
        assert_eq!(check_overlay(&dehost, [&dehost, &oracle]), Ok(()));
    }
}
