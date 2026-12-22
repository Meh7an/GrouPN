//! The WireGuard interface a pinned service's sockets are kept on (M3.1, proven in M0.4), and the
//! parts of that binding that only compute. The agent tells each platform which interface that is
//! with its `set_overlay_interface` once WireGuard is up, and clears it when it goes.
//!
//! A pinned flow is dialled by the router on a socket bound to that interface, so it leaves with
//! this device's overlay address. How the bind works differs by OS:
//!
//! - Linux: `SO_BINDTOIFINDEX`. The kernel treats a destination with no route on the bound device
//!   as on-link there, so no route is needed (the spike's pinned flow went out that way).
//! - macOS: `IP_BOUND_IF`, on the same terms. Not measured: the spike had no macOS VM. Whether
//!   the scoped lookup finds a route to a pinned address on the utun with WireGuard's routes
//!   stripped is the open question; macOS black-holes a bound connect that finds only a scoped
//!   default, so it may need a `/32` scoped route like Windows does.
//! - Windows: `IP_UNICAST_IF`, with the index in network byte order for IPv4. A socket bound to
//!   an interface with no route there for its destination fails with `WSAENETUNREACH`, so the
//!   platform also installs each pinned address's `/32` on the WireGuard adapter at metric 9000,
//!   far below the TUN's own routes.

use std::{
    io,
    num::NonZeroU32,
    str::FromStr,
    sync::{Mutex, PoisonError},
};

use router::socket2::Domain;
use shared::{ClientProfile, Ipv4Network, Overlay};

/// What WireGuard's own interface routes: everything the profile lists, or nothing but the
/// pinned services the router sends into it.
///
/// A WireGuard peer's allowed IPs are the same in both policies (the hub's overlay network and
/// the published subnets), because the kernel or driver drops a reply whose source is not an
/// allowed IP. Allowed IPs make no OS route on any platform: Linux's `ip route` is a separate
/// netlink table from `wg set allowed-ips`, wireguard-go's UAPI adds no route when it sets
/// `allowed_ip`, and WireGuardNT leaves routes to the caller. So every route there is one this
/// crate installs, and [`RoutePolicy::PinnedOnly`] installs none.
///
/// Changing the policy of an interface that is up is a `down` and an `up` (each platform's
/// `up_with` replaces what is up), because the address' prefix length differs and that is not
/// changed in place; the WireGuard session restarts with the new interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RoutePolicy {
    /// The overlay address with its `/24`, which routes the overlay, and a route for each
    /// published subnet and each phone's MTU. What `up` has always done.
    #[default]
    Full,
    /// The overlay address as a `/32`, so no connected overlay route exists, and no other route.
    /// Only the pinned services' `/32`s reach the interface, through the router's TUN and
    /// `bind_overlay`.
    PinnedOnly,
}

impl RoutePolicy {
    /// The prefix length of the overlay address on the interface.
    pub const fn address_prefix_len(self) -> u8 {
        match self {
            Self::Full => Overlay::PREFIX_LEN,
            Self::PinnedOnly => 32,
        }
    }

    /// Whether the interface gets routes besides its own address'.
    pub const fn installs_routes(self) -> bool {
        matches!(self, Self::Full)
    }

    /// The policy an interface was set up with, from the prefix length of its overlay address;
    /// `None` for one this crate did not make.
    pub const fn from_address_prefix_len(prefix_len: u8) -> Option<Self> {
        match prefix_len {
            Overlay::PREFIX_LEN => Some(Self::Full),
            32 => Some(Self::PinnedOnly),
            _ => None,
        }
    }

    /// The word a hand-over file keeps it as.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::PinnedOnly => "pinned",
        }
    }
}

impl FromStr for RoutePolicy {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        match text {
            "full" => Ok(Self::Full),
            "pinned" => Ok(Self::PinnedOnly),
            _ => Err(()),
        }
    }
}

/// The networks WireGuard's interface routes besides the overlay, which its address' own prefix
/// covers: the profile's published subnets, none under [`RoutePolicy::PinnedOnly`].
pub(crate) fn subnet_routes(profile: &ClientProfile, policy: RoutePolicy) -> Vec<Ipv4Network> {
    if !policy.installs_routes() {
        return Vec::new();
    }
    profile
        .lan_routes
        .iter()
        .copied()
        .filter(|network| *network != profile.overlay.network())
        .collect()
}

/// The WireGuard interface, as the OS names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayInterface {
    /// The interface index, which every platform binds by.
    pub index: u32,
    /// The interface's name, for logs: `wg0`, `utun5`, `GrouPN`.
    pub name: String,
}

/// The interface the agent last set, shared between the platform's threads.
#[derive(Debug, Default)]
pub(crate) struct OverlaySlot(Mutex<Option<OverlayInterface>>);

impl OverlaySlot {
    /// Keeps `interface`; whether it differs from what was kept.
    pub fn set(&self, interface: Option<OverlayInterface>) -> bool {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *kept != interface;
        *kept = interface;
        changed
    }

    pub fn get(&self) -> Option<OverlayInterface> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The index a pinned socket of family `domain` is bound by.
    ///
    /// # Errors
    /// See [`overlay_index`].
    pub fn index_for(&self, domain: Domain) -> io::Result<NonZeroU32> {
        overlay_index(self.get().as_ref(), domain)
    }
}

/// The index to bind a pinned socket of family `domain` by.
///
/// # Errors
/// `Unsupported` for IPv6, as pins are IPv4 overlay addresses; `NetworkUnreachable` while no
/// interface is known; `InvalidInput` for the index 0, which no interface has.
pub(crate) fn overlay_index(
    interface: Option<&OverlayInterface>,
    domain: Domain,
) -> io::Result<NonZeroU32> {
    if domain != Domain::IPV4 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let interface = interface.ok_or_else(|| io::Error::from(io::ErrorKind::NetworkUnreachable))?;
    NonZeroU32::new(interface.index).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

/// The value `IP_UNICAST_IF` (IPv4) or `IPV6_UNICAST_IF` takes for the interface `index`: IPv4
/// wants network byte order, IPv6 the host's. Windows only; pure so it is tested everywhere.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn unicast_if_value(v6: bool, index: u32) -> u32 {
    if v6 { index } else { index.to_be() }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{
        DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId, VlessUuid,
        WgPrivateKey, WgPublicKey,
    };

    use super::*;

    fn profile() -> ClientProfile {
        ClientProfile {
            peer: Peer::new(
                "pc".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(5).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([7; 32]),
            vless_uuid: VlessUuid::from_bytes([1; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(203, 0, 113, 10),
                reality_sni: "example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: ShortId::from_bytes([2; 8]),
                wg_public_key: WgPublicKey::from_bytes([9; 32]),
                reality_port: 443,
            },
            cdn: None,
            lan_routes: vec![
                "10.66.0.0/24".parse().unwrap(),
                "192.168.40.0/24".parse().unwrap(),
            ],
            app_hosts: Vec::new(),
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: Overlay::DEFAULT,
        }
    }

    #[test]
    fn test_full_keeps_the_overlay_prefix_and_pinned_only_is_a_host_address() {
        assert_eq!(RoutePolicy::default(), RoutePolicy::Full);
        assert_eq!(RoutePolicy::Full.address_prefix_len(), Overlay::PREFIX_LEN);
        assert_eq!(RoutePolicy::PinnedOnly.address_prefix_len(), 32);
        assert!(RoutePolicy::Full.installs_routes());
        assert!(!RoutePolicy::PinnedOnly.installs_routes());
    }

    #[test]
    fn test_subnet_routes_are_every_subnet_but_the_overlay_and_none_when_pinned_only() {
        let profile = profile();

        let full = subnet_routes(&profile, RoutePolicy::Full);

        assert_eq!(full, ["192.168.40.0/24".parse::<Ipv4Network>().unwrap()]);
        assert!(subnet_routes(&profile, RoutePolicy::PinnedOnly).is_empty());

        let mut own = profile;
        own.overlay = "10.67.0.0/24".parse().unwrap();
        own.lan_routes[0] = own.overlay.network();
        assert_eq!(
            subnet_routes(&own, RoutePolicy::Full),
            ["192.168.40.0/24".parse::<Ipv4Network>().unwrap()]
        );
    }

    #[test]
    fn test_policy_of_an_existing_address_tells_what_a_switch_must_replace() {
        let existing = |prefix| RoutePolicy::from_address_prefix_len(prefix);
        let kept = |prefix, wanted| existing(prefix) == Some(wanted);

        assert!(kept(Overlay::PREFIX_LEN, RoutePolicy::Full));
        assert!(kept(32, RoutePolicy::PinnedOnly));
        assert!(!kept(Overlay::PREFIX_LEN, RoutePolicy::PinnedOnly));
        assert!(!kept(32, RoutePolicy::Full));
        assert_eq!(existing(16), None, "an address this crate did not make");
    }

    #[test]
    fn test_policy_round_trips_through_its_word() {
        for policy in [RoutePolicy::Full, RoutePolicy::PinnedOnly] {
            assert_eq!(policy.as_str().parse(), Ok(policy));
        }
        assert!("none".parse::<RoutePolicy>().is_err());
    }

    fn interface(index: u32) -> OverlayInterface {
        OverlayInterface {
            index,
            name: "wg0".to_owned(),
        }
    }

    #[test]
    fn test_unicast_if_value_is_network_order_for_ipv4_only() {
        assert_eq!(
            unicast_if_value(false, 0x0102_0304).to_ne_bytes(),
            [1, 2, 3, 4]
        );
        assert_eq!(unicast_if_value(true, 0x0102_0304), 0x0102_0304);
        assert_eq!(unicast_if_value(false, 0), 0);
    }

    #[test]
    fn test_overlay_index_needs_an_interface_and_an_ipv4_socket() {
        let kind = |result: io::Result<NonZeroU32>| result.unwrap_err().kind();

        assert_eq!(
            overlay_index(Some(&interface(7)), Domain::IPV4)
                .unwrap()
                .get(),
            7
        );
        assert_eq!(
            kind(overlay_index(None, Domain::IPV4)),
            io::ErrorKind::NetworkUnreachable
        );
        assert_eq!(
            kind(overlay_index(Some(&interface(7)), Domain::IPV6)),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            kind(overlay_index(Some(&interface(0)), Domain::IPV4)),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn test_slot_reports_a_change_only_when_the_interface_differs() {
        let slot = OverlaySlot::default();

        assert!(!slot.set(None));
        assert!(slot.set(Some(interface(7))));
        assert!(!slot.set(Some(interface(7))));
        assert_eq!(slot.index_for(Domain::IPV4).unwrap().get(), 7);
        assert!(slot.set(Some(interface(9))));
        assert!(slot.set(None));
        assert!(slot.index_for(Domain::IPV4).is_err());
    }
}
