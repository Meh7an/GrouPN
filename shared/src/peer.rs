//! Peers on the overlay: names, kinds, addresses, published subnets and presence.

use std::{fmt, net::Ipv4Addr, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::ValidationError,
    net::{HostNumber, Ipv4Network, Overlay, check_label},
    time::Timestamp,
};

/// How long after its latest WireGuard handshake a peer still counts as online (3 minutes).
pub const ONLINE_WINDOW_SECONDS: i64 = 180;

/// A peer's name, such as `royal-pc`.
///
/// It is one DNS label: 1 to 63 lowercase letters, digits and inner hyphens. It names the
/// device's bundle folder, its VLESS user and its peer in the server's `wg0.conf`, so
/// uppercase is refused rather than lowercased.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct PeerName(String);

impl PeerName {
    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for PeerName {
    type Err = ValidationError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match check_label(name) {
            Ok(()) => Ok(Self(name.to_owned())),
            Err(problem) => Err(ValidationError::PeerName {
                name: name.to_owned(),
                problem,
            }),
        }
    }
}

impl fmt::Display for PeerName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_via_text!(PeerName, as_str);

/// What kind of device a peer is (gen.py's `mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum DeviceKind {
    /// Native WireGuard plus wgframe plus sing-box. Fully reachable, and it can publish real
    /// subnets into the overlay.
    Node,
    /// A phone running the sing-box app alone. It reaches every device; routes toward it are
    /// capped at the app MTU. The apps show it as "Phone".
    App,
}

impl DeviceKind {
    /// The name gen.py uses: `node` or `app`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::App => "app",
        }
    }
}

impl fmt::Display for DeviceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The app a phone runs. A node runs none and is always [`PhoneApp::SingBox`], the default, so
/// peers from before the field existed read as they always behaved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum PhoneApp {
    /// The sing-box app, with the sing-box profiles gen.py makes.
    #[default]
    SingBox,
    /// GrouPN's Android app: a `.groupn` bundle, and routes toward it capped at
    /// [`GROUPN_PHONE_MTU`].
    Groupn,
}

impl PhoneApp {
    /// The JSON and database spelling: `sing-box` or `groupn`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Groupn => "groupn",
        }
    }

    const fn is_sing_box(&self) -> bool {
        matches!(self, Self::SingBox)
    }
}

/// The largest packet GrouPN's Android app takes over WireGuard: GotaTun reads into 4096-byte
/// buffers, less WireGuard's 32 bytes (M0.5, M4.1).
pub const GROUPN_PHONE_MTU: u16 = 4064;

/// One device on the overlay: one row of gen.py's `CLIENTS` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "UncheckedPeer")]
pub struct Peer {
    name: PeerName,
    kind: DeviceKind,
    host: HostNumber,
    subnets: Vec<Ipv4Network>,
    #[serde(default, skip_serializing_if = "PhoneApp::is_sing_box")]
    phone_app: PhoneApp,
}

impl Peer {
    /// Checks and builds a peer.
    ///
    /// # Errors
    /// [`ValidationError::SubnetsOnApp`] when a phone lists subnets;
    /// [`ValidationError::DuplicateSubnet`] for a subnet listed twice. The hub's overlay is
    /// checked with [`check_outside_overlay`].
    pub fn new(
        name: PeerName,
        kind: DeviceKind,
        host: HostNumber,
        subnets: Vec<Ipv4Network>,
    ) -> Result<Self, ValidationError> {
        check_subnets(kind, &subnets)?;
        Ok(Self {
            name,
            kind,
            host,
            subnets,
            phone_app: PhoneApp::SingBox,
        })
    }

    /// Sets the app a phone runs. A node keeps [`PhoneApp::SingBox`]: it runs no phone app.
    #[must_use]
    pub fn with_phone_app(mut self, app: PhoneApp) -> Self {
        if self.kind == DeviceKind::App {
            self.phone_app = app;
        }
        self
    }

    /// Returns the app the peer runs if it is a phone; [`PhoneApp::SingBox`] for a node.
    pub fn phone_app(&self) -> PhoneApp {
        self.phone_app
    }

    /// Whether the peer is a phone running GrouPN's Android app.
    pub fn is_groupn_phone(&self) -> bool {
        self.phone_app == PhoneApp::Groupn
    }

    /// Returns the peer's name.
    pub fn name(&self) -> &PeerName {
        &self.name
    }

    /// Returns the peer's kind.
    pub fn kind(&self) -> DeviceKind {
        self.kind
    }

    /// Returns the peer's host number.
    pub fn host(&self) -> HostNumber {
        self.host
    }

    /// Returns the peer's address in `overlay`, its identity at the server (decision 5).
    pub fn address(&self, overlay: Overlay) -> Ipv4Addr {
        self.host.address(overlay)
    }

    /// Returns the real subnets the peer routes into the overlay, in gen.py's order.
    pub fn subnets(&self) -> &[Ipv4Network] {
        &self.subnets
    }
}

#[derive(Deserialize)]
struct UncheckedPeer {
    name: PeerName,
    kind: DeviceKind,
    host: HostNumber,
    #[serde(default)]
    subnets: Vec<Ipv4Network>,
    #[serde(default)]
    phone_app: PhoneApp,
}

impl TryFrom<UncheckedPeer> for Peer {
    type Error = ValidationError;

    fn try_from(peer: UncheckedPeer) -> Result<Self, Self::Error> {
        Ok(
            Self::new(peer.name, peer.kind, peer.host, peer.subnets)?
                .with_phone_app(peer.phone_app),
        )
    }
}

/// Checks the subnets a peer publishes: only nodes publish, and never the same one twice. The
/// hub's own overlay is checked where it is known ([`check_outside_overlay`]).
pub(crate) fn check_subnets(
    kind: DeviceKind,
    subnets: &[Ipv4Network],
) -> Result<(), ValidationError> {
    if kind == DeviceKind::App && !subnets.is_empty() {
        return Err(ValidationError::SubnetsOnApp);
    }
    for (index, subnet) in subnets.iter().enumerate() {
        if subnets[..index].contains(subnet) {
            return Err(ValidationError::DuplicateSubnet(*subnet));
        }
    }
    Ok(())
}

/// Checks that no published subnet overlaps the hub's overlay.
///
/// # Errors
/// [`ValidationError::SubnetInOverlay`] for the first subnet that does.
pub fn check_outside_overlay(
    overlay: Overlay,
    subnets: &[Ipv4Network],
) -> Result<(), ValidationError> {
    let network = overlay.network();
    match subnets.iter().find(|subnet| subnet.overlaps(&network)) {
        Some(subnet) => Err(ValidationError::SubnetInOverlay(*subnet)),
        None => Ok(()),
    }
}

/// Whether a peer is online, from its latest WireGuard handshake at the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Presence {
    /// A handshake within [`ONLINE_WINDOW_SECONDS`].
    Online { last_handshake: Timestamp },
    /// No recent handshake. `last_seen` is the latest one, if there ever was one.
    Offline { last_seen: Option<Timestamp> },
}

impl Presence {
    /// Derives presence from the latest handshake, as of `now`.
    pub fn from_handshake(latest: Option<Timestamp>, now: Timestamp) -> Self {
        match latest {
            Some(handshake) if now.seconds_since(handshake) < ONLINE_WINDOW_SECONDS => {
                Self::Online {
                    last_handshake: handshake,
                }
            }
            _ => Self::Offline { last_seen: latest },
        }
    }
}

/// A peer with its presence, as the peers list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerStatus {
    pub peer: Peer,
    pub presence: Presence,
}

/// A peer's address in the server's pool (the hub's overlay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressLease {
    pub peer: PeerName,
    pub host: HostNumber,
    /// When the peer got this address.
    pub since: Timestamp,
}

impl AddressLease {
    /// Returns the leased address in `overlay`.
    pub fn address(&self, overlay: Overlay) -> Ipv4Addr {
        self.host.address(overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LabelProblem;

    fn name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    #[test]
    fn test_peer_name_current_names_are_accepted() {
        for text in [
            "royal-pc",
            "royalmac",
            "royalphone",
            "aksoy-pc",
            "aksoy-device",
            "aksoyphone",
        ] {
            assert_eq!(name(text).as_str(), text);
        }
    }

    #[test]
    fn test_peer_name_uppercase_is_refused_not_lowercased() {
        assert!(matches!(
            "Royal-PC".parse::<PeerName>(),
            Err(ValidationError::PeerName {
                problem: LabelProblem::Uppercase,
                ..
            })
        ));
        assert!("royal_pc".parse::<PeerName>().is_err());
        assert!("royal-".parse::<PeerName>().is_err());
        assert!("".parse::<PeerName>().is_err());
        assert!("a".repeat(64).parse::<PeerName>().is_err());
    }

    #[test]
    fn test_peer_serde_round_trips() {
        let subnet: Ipv4Network = "192.168.50.0/24".parse().unwrap();
        let peer = Peer::new(name("nas-04"), DeviceKind::Node, host(24), vec![subnet]).unwrap();
        let json = serde_json::to_string(&peer).unwrap();
        assert_eq!(
            json,
            r#"{"name":"nas-04","kind":"node","host":24,"subnets":["192.168.50.0/24"]}"#
        );
        assert_eq!(serde_json::from_str::<Peer>(&json).unwrap(), peer);
    }

    #[test]
    fn test_peer_phone_app_is_written_only_for_a_groupn_phone() {
        let phone = Peer::new(name("phone-03"), DeviceKind::App, host(23), Vec::new()).unwrap();
        let sing_box = serde_json::to_string(&phone).unwrap();
        assert_eq!(
            sing_box,
            r#"{"name":"phone-03","kind":"app","host":23,"subnets":[]}"#
        );
        assert_eq!(
            serde_json::from_str::<Peer>(&sing_box).unwrap().phone_app(),
            PhoneApp::SingBox
        );

        let groupn = phone.with_phone_app(PhoneApp::Groupn);
        let json = serde_json::to_string(&groupn).unwrap();
        assert_eq!(
            json,
            r#"{"name":"phone-03","kind":"app","host":23,"subnets":[],"phone_app":"groupn"}"#
        );
        assert_eq!(serde_json::from_str::<Peer>(&json).unwrap(), groupn);
        assert!(groupn.is_groupn_phone());

        let node = r#"{"name":"nas-04","kind":"node","host":24,"phone_app":"groupn"}"#;
        assert_eq!(
            serde_json::from_str::<Peer>(node).unwrap().phone_app(),
            PhoneApp::SingBox
        );
    }

    #[test]
    fn test_peer_phone_with_subnets_is_refused() {
        let subnet: Ipv4Network = "192.168.50.0/24".parse().unwrap();
        assert!(matches!(
            Peer::new(name("phone-03"), DeviceKind::App, host(23), vec![subnet]),
            Err(ValidationError::SubnetsOnApp)
        ));
        let json = r#"{"name":"phone-03","kind":"app","host":23,"subnets":["192.168.50.0/24"]}"#;
        assert!(serde_json::from_str::<Peer>(json).is_err());
    }

    #[test]
    fn test_peer_subnet_in_overlay_or_twice_is_refused() {
        let inside: Ipv4Network = "10.66.0.128/25".parse().unwrap();
        let wide: Ipv4Network = "10.0.0.0/8".parse().unwrap();
        let lan: Ipv4Network = "192.168.10.0/24".parse().unwrap();
        for subnets in [vec![inside], vec![lan, wide]] {
            assert!(matches!(
                check_outside_overlay(Overlay::DEFAULT, &subnets),
                Err(ValidationError::SubnetInOverlay(_))
            ));
        }
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        assert_eq!(check_outside_overlay(own, &[inside, lan]), Ok(()));
        assert!(matches!(
            Peer::new(name("desk-01"), DeviceKind::Node, host(22), vec![lan, lan]),
            Err(ValidationError::DuplicateSubnet(_))
        ));
    }

    #[test]
    fn test_peer_without_subnets_field_deserializes() {
        let peer: Peer =
            serde_json::from_str(r#"{"name":"phone-03","kind":"app","host":23}"#).unwrap();
        assert!(peer.subnets().is_empty());
        assert_eq!(peer.address(Overlay::DEFAULT), Ipv4Addr::new(10, 66, 0, 23));
    }

    #[test]
    fn test_presence_online_window_is_three_minutes() {
        let now = Timestamp::from_unix_seconds(10_000);
        let recent = Timestamp::from_unix_seconds(10_000 - 179);
        let stale = Timestamp::from_unix_seconds(10_000 - 180);
        assert_eq!(
            Presence::from_handshake(Some(recent), now),
            Presence::Online {
                last_handshake: recent
            }
        );
        assert_eq!(
            Presence::from_handshake(Some(stale), now),
            Presence::Offline {
                last_seen: Some(stale)
            }
        );
        assert_eq!(
            Presence::from_handshake(None, now),
            Presence::Offline { last_seen: None }
        );
    }

    #[test]
    fn test_presence_serde_is_tagged() {
        let presence = Presence::Online {
            last_handshake: Timestamp::from_unix_seconds(5),
        };
        let json = serde_json::to_string(&presence).unwrap();
        assert_eq!(json, r#"{"state":"online","last_handshake":5}"#);
        assert_eq!(serde_json::from_str::<Presence>(&json).unwrap(), presence);
    }

    #[test]
    fn test_address_lease_serde_round_trips() {
        let lease = AddressLease {
            peer: name("desk-01"),
            host: host(22),
            since: Timestamp::from_unix_seconds(1_764_320_000),
        };
        let json = serde_json::to_string(&lease).unwrap();
        assert_eq!(serde_json::from_str::<AddressLease>(&json).unwrap(), lease);
        assert_eq!(
            lease.address(Overlay::DEFAULT),
            Ipv4Addr::new(10, 66, 0, 22)
        );
    }
}
