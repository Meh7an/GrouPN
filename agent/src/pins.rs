//! Pinned services (v0.2 M3.1): the peer services the router keeps reachable through WireGuard
//! although the profile would not route them, chosen from the access levels. The effective level
//! of a service is this device's own override if it has one, else the level its peer announced.
//!
//! A level is the lowest state it holds in: *lan* follows the profile, so it is never pinned;
//! *internet* is also pinned while connected in the internet profile; *full* is also pinned
//! while off. In the lan and full profiles the overlay is routed anyway, so nothing is pinned.

use std::num::NonZeroU16;

pub use contract::ServiceView;
use overlay_core::{Mode, ServicePin};
use shared::{
    AccessLevel, Overlay, Peer, PeerName, ProfileId, Protocol, ServiceEntry, ServiceLevelOverride,
    api::server_socket,
};

use crate::store::Directory;

/// What the agent knows of the peers and their services: the last lists the server gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    pub peers: Vec<Peer>,
    pub services: Vec<ServiceView>,
}

impl Known {
    /// The directory's services with this device's levels under the profile `selected` applied.
    pub fn new(
        directory: &Directory,
        overrides: &[ServiceLevelOverride],
        selected: Option<ProfileId>,
    ) -> Self {
        Self {
            peers: directory.peers.clone(),
            services: views(&directory.services, overrides, selected),
        }
    }
}

/// A pinned service with whose it is and the level that pins it, for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub pin: ServicePin,
    pub peer: PeerName,
    pub level: AccessLevel,
}

/// The announced services with `overrides` applied. One that names the profile `selected` comes
/// before one that names none; one that names another profile is ignored (v0.3 M2.2), as is one
/// for a service that is not in `entries`.
pub fn views(
    entries: &[ServiceEntry],
    overrides: &[ServiceLevelOverride],
    selected: Option<ProfileId>,
) -> Vec<ServiceView> {
    let level = |entry: &ServiceEntry, profile: Option<ProfileId>| {
        overrides
            .iter()
            .find(|over| {
                over.profile == profile
                    && over.peer == entry.peer
                    && over.protocol == entry.service.protocol
                    && over.port == entry.service.port
            })
            .map(|over| over.level)
    };
    entries
        .iter()
        .map(|entry| {
            let of_selected = selected.and_then(|profile| level(entry, Some(profile)));
            ServiceView {
                local_level: of_selected.or_else(|| level(entry, None)),
                local_level_for_profile: of_selected.is_some(),
                entry: entry.clone(),
            }
        })
        .collect()
}

/// Whether a service at `level` is pinned in `mode`.
fn kept_in(mode: Mode, level: AccessLevel) -> bool {
    match mode {
        Mode::Off => level == AccessLevel::Full,
        Mode::Internet => level >= AccessLevel::Internet,
        Mode::Lan | Mode::Full => false,
    }
}

/// The services pinned in `mode`, sorted by address, port and protocol, without duplicates.
///
/// A service of `own` is never pinned, nor is one whose peer is not in `peers`: the address is
/// the peer's address in the hub's `overlay`, so a revoked peer, or a service its peer no longer
/// announces, loses its pin with the next list, and a peer that moved is pinned at its new
/// address.
pub fn kept(
    mode: Mode,
    overlay: Overlay,
    own: &PeerName,
    peers: &[Peer],
    services: &[ServiceView],
) -> Vec<Kept> {
    let mut kept: Vec<Kept> = services
        .iter()
        .filter(|view| kept_in(mode, view.effective_level()))
        .filter(|view| &view.entry.peer != own)
        .filter_map(|view| {
            let peer = peers.iter().find(|peer| peer.name() == &view.entry.peer)?;
            Some(Kept {
                pin: ServicePin {
                    address: peer.address(overlay),
                    protocol: view.entry.service.protocol,
                    port: view.entry.service.port,
                },
                peer: view.entry.peer.clone(),
                level: view.effective_level(),
            })
        })
        .collect();
    kept.sort_by_key(|kept| sort_key(&kept.pin));
    kept.dedup_by_key(|kept| kept.pin);
    kept
}

/// The pins of [`kept`].
pub fn pins(
    mode: Mode,
    overlay: Overlay,
    own: &PeerName,
    peers: &[Peer],
    services: &[ServiceView],
) -> Vec<ServicePin> {
    kept(mode, overlay, own, peers, services)
        .into_iter()
        .map(|kept| kept.pin)
        .collect()
}

/// Whether WireGuard, when it is up in `mode`, routes nothing but pins: in the profiles that do
/// not use the overlay, and while off.
pub fn carries_pins_alone(mode: Mode) -> bool {
    matches!(mode, Mode::Off | Mode::Internet)
}

/// The pin of the agent's own sync with the server companion at the address of the hub on
/// `overlay`: not a service, never counted or listed as one.
pub fn companion(overlay: Overlay) -> Option<ServicePin> {
    let socket = server_socket(overlay);
    Some(ServicePin {
        address: *socket.ip(),
        protocol: Protocol::Tcp,
        port: NonZeroU16::new(socket.port())?,
    })
}

/// The pins the router gets in `mode`: those of `services`, and the agent's own while WireGuard
/// is up carrying pins alone, so the sync still reaches the hub on `overlay` without an
/// interface route.
pub fn plan_pins(mode: Mode, overlay: Overlay, mut services: Vec<ServicePin>) -> Vec<ServicePin> {
    if carries_pins_alone(mode) && !services.is_empty() {
        services.extend(companion(overlay));
        services.sort_by_key(sort_key);
        services.dedup();
    }
    services
}

fn sort_key(pin: &ServicePin) -> (std::net::Ipv4Addr, NonZeroU16, &'static str) {
    (pin.address, pin.port, Protocol::as_str(pin.protocol))
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{DeviceKind, Reachability, ServiceSpec};

    use super::*;

    const LEVELS: [AccessLevel; 3] = [AccessLevel::Lan, AccessLevel::Internet, AccessLevel::Full];

    fn name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    fn peer(text: &str, host: u8) -> Peer {
        Peer::new(
            name(text),
            DeviceKind::Node,
            host.try_into().unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn entry(peer: &str, protocol: Protocol, port: u16, announced: AccessLevel) -> ServiceEntry {
        ServiceEntry {
            peer: name(peer),
            service: ServiceSpec {
                name: "Service".parse().unwrap(),
                protocol,
                port: NonZeroU16::new(port).unwrap(),
                level: announced,
            },
            reachability: Reachability::NotChecked,
        }
    }

    fn change(
        peer: &str,
        protocol: Protocol,
        port: u16,
        level: AccessLevel,
    ) -> ServiceLevelOverride {
        ServiceLevelOverride {
            peer: name(peer),
            protocol,
            port: NonZeroU16::new(port).unwrap(),
            level,
            profile: None,
        }
    }

    fn view(announced: AccessLevel, local: Option<AccessLevel>) -> ServiceView {
        ServiceView {
            entry: entry("nas-04", Protocol::Tcp, 22, announced),
            local_level: local,
            local_level_for_profile: false,
        }
    }

    fn pinned(mode: Mode, services: &[ServiceView]) -> Vec<ServicePin> {
        pins(
            mode,
            Overlay::DEFAULT,
            &name("desk-01"),
            &[peer("nas-04", 21)],
            services,
        )
    }

    #[test]
    fn test_pins_every_mode_level_and_override_combination() {
        for announced in LEVELS {
            for local in std::iter::once(None).chain(LEVELS.map(Some)) {
                let effective = local.unwrap_or(announced);
                let services = [view(announced, local)];
                let expect = |mode, wanted: bool| {
                    assert_eq!(
                        !pinned(mode, &services).is_empty(),
                        wanted,
                        "{mode:?} announced {announced} local {local:?}"
                    );
                };

                expect(Mode::Off, effective == AccessLevel::Full);
                expect(Mode::Internet, effective >= AccessLevel::Internet);
                expect(Mode::Lan, false);
                expect(Mode::Full, false);
            }
        }
    }

    #[test]
    fn test_pins_use_the_peers_address_protocol_and_port() {
        let services = [ServiceView::from(entry(
            "nas-04",
            Protocol::Udp,
            5353,
            AccessLevel::Full,
        ))];

        assert_eq!(
            pinned(Mode::Off, &services),
            [ServicePin {
                address: Ipv4Addr::new(10, 66, 0, 21),
                protocol: Protocol::Udp,
                port: NonZeroU16::new(5353).unwrap(),
            }]
        );
    }

    #[test]
    fn test_pins_cover_tcp_and_udp_on_one_port_apart() {
        let services = [
            ServiceView::from(entry("nas-04", Protocol::Udp, 53, AccessLevel::Full)),
            ServiceView::from(entry("nas-04", Protocol::Tcp, 53, AccessLevel::Full)),
        ];

        let pins = pinned(Mode::Off, &services);

        let protocols: Vec<Protocol> = pins.iter().map(|pin| pin.protocol).collect();
        assert_eq!(protocols, [Protocol::Tcp, Protocol::Udp]);
    }

    #[test]
    fn test_pins_leave_out_this_devices_own_services() {
        let services = [
            ServiceView::from(entry("desk-01", Protocol::Tcp, 22, AccessLevel::Full)),
            ServiceView::from(entry("nas-04", Protocol::Tcp, 22, AccessLevel::Full)),
        ];
        let peers = [peer("desk-01", 11), peer("nas-04", 21)];

        let own = pins(
            Mode::Off,
            Overlay::DEFAULT,
            &name("desk-01"),
            &peers,
            &services,
        );

        assert_eq!(own.len(), 1);
        assert_eq!(own[0].address, Ipv4Addr::new(10, 66, 0, 21));
    }

    #[test]
    fn test_pins_leave_out_a_peer_that_is_not_in_the_list() {
        let services = [ServiceView::from(entry(
            "ghost-09",
            Protocol::Tcp,
            22,
            AccessLevel::Full,
        ))];

        assert!(pinned(Mode::Off, &services).is_empty());
        assert!(
            pins(
                Mode::Off,
                Overlay::DEFAULT,
                &name("desk-01"),
                &[],
                &services
            )
            .is_empty()
        );
    }

    #[test]
    fn test_pins_follow_a_withdrawn_service_and_a_moved_peer() {
        let services = [ServiceView::from(entry(
            "nas-04",
            Protocol::Tcp,
            22,
            AccessLevel::Full,
        ))];
        let own = name("desk-01");

        let before = pins(
            Mode::Off,
            Overlay::DEFAULT,
            &own,
            &[peer("nas-04", 21)],
            &services,
        );
        let moved = pins(
            Mode::Off,
            Overlay::DEFAULT,
            &own,
            &[peer("nas-04", 30)],
            &services,
        );
        let withdrawn = pins(
            Mode::Off,
            Overlay::DEFAULT,
            &own,
            &[peer("nas-04", 30)],
            &[],
        );
        let revoked = pins(Mode::Off, Overlay::DEFAULT, &own, &[], &services);

        assert_eq!(before[0].address, Ipv4Addr::new(10, 66, 0, 21));
        assert_eq!(moved[0].address, Ipv4Addr::new(10, 66, 0, 30));
        assert!(withdrawn.is_empty());
        assert!(revoked.is_empty());
    }

    #[test]
    fn test_pins_and_the_companion_follow_the_hubs_own_overlay() {
        let services = [ServiceView::from(entry(
            "nas-04",
            Protocol::Tcp,
            22,
            AccessLevel::Full,
        ))];
        let overlay: Overlay = "10.67.0.0/24".parse().unwrap();
        let pinned = pins(
            Mode::Off,
            overlay,
            &name("desk-01"),
            &[peer("nas-04", 21)],
            &services,
        );
        assert_eq!(pinned[0].address, Ipv4Addr::new(10, 67, 0, 21));
        let own = companion(overlay).unwrap();
        assert_eq!(own.address, Ipv4Addr::new(10, 67, 0, 1));
        assert!(plan_pins(Mode::Off, overlay, pinned).contains(&own));
    }

    #[test]
    fn test_pins_are_sorted_and_without_duplicates() {
        let services = [
            ServiceView::from(entry("nas-04", Protocol::Tcp, 443, AccessLevel::Full)),
            ServiceView::from(entry("nas-04", Protocol::Tcp, 22, AccessLevel::Full)),
            ServiceView::from(entry("lab-02", Protocol::Tcp, 22, AccessLevel::Full)),
            ServiceView::from(entry("same-03", Protocol::Tcp, 22, AccessLevel::Full)),
        ];
        // Two peers at one address (a stale list): one pin.
        let peers = [peer("nas-04", 21), peer("lab-02", 5), peer("same-03", 21)];

        let pins = pins(
            Mode::Off,
            Overlay::DEFAULT,
            &name("desk-01"),
            &peers,
            &services,
        );

        let keys: Vec<(Ipv4Addr, u16)> = pins
            .iter()
            .map(|pin| (pin.address, pin.port.get()))
            .collect();
        assert_eq!(
            keys,
            [
                (Ipv4Addr::new(10, 66, 0, 5), 22),
                (Ipv4Addr::new(10, 66, 0, 21), 22),
                (Ipv4Addr::new(10, 66, 0, 21), 443),
            ]
        );
    }

    #[test]
    fn test_kept_names_the_peer_and_the_effective_level() {
        let services = [view(AccessLevel::Lan, Some(AccessLevel::Internet))];

        let kept = kept(
            Mode::Internet,
            Overlay::DEFAULT,
            &name("desk-01"),
            &[peer("nas-04", 21)],
            &services,
        );

        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].peer, name("nas-04"));
        assert_eq!(kept[0].level, AccessLevel::Internet);
    }

    #[test]
    fn test_views_apply_overrides_by_peer_protocol_and_port() {
        let entries = [
            entry("nas-04", Protocol::Tcp, 22, AccessLevel::Lan),
            entry("nas-04", Protocol::Udp, 22, AccessLevel::Lan),
            entry("nas-05", Protocol::Tcp, 22, AccessLevel::Lan),
        ];
        let overrides = [
            change("nas-04", Protocol::Tcp, 22, AccessLevel::Full),
            change("gone-01", Protocol::Tcp, 22, AccessLevel::Full),
        ];

        let views = views(&entries, &overrides, None);

        let locals: Vec<Option<AccessLevel>> = views.iter().map(|view| view.local_level).collect();
        assert_eq!(locals, [Some(AccessLevel::Full), None, None]);
        assert_eq!(views[0].effective_level(), AccessLevel::Full);
        assert_eq!(views[0].announced_level(), AccessLevel::Lan);
    }

    #[test]
    fn test_views_take_the_selected_profiles_override_then_the_one_for_every_profile() {
        let hub = |byte| ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([byte; 32]));
        let entries = [entry("nas-04", Protocol::Tcp, 22, AccessLevel::Lan)];
        let every = change("nas-04", Protocol::Tcp, 22, AccessLevel::Internet);
        let on_hub = ServiceLevelOverride {
            level: AccessLevel::Full,
            profile: Some(hub(1)),
            ..every.clone()
        };
        let local = |overrides: &[ServiceLevelOverride], selected| {
            views(&entries, overrides, selected)[0].local_level
        };

        let both = [every, on_hub.clone()];
        assert_eq!(local(&both, Some(hub(1))), Some(AccessLevel::Full));
        assert_eq!(local(&both, Some(hub(2))), Some(AccessLevel::Internet));
        assert_eq!(local(&both, None), Some(AccessLevel::Internet));
        let for_profile = |selected| views(&entries, &both, selected)[0].local_level_for_profile;
        assert!(for_profile(Some(hub(1))));
        assert!(!for_profile(Some(hub(2))), "the level for every profile");
        assert_eq!(local(&[on_hub], Some(hub(2))), None, "another hub's level");
    }

    #[test]
    fn test_plan_pins_add_the_companion_only_where_wireguard_carries_pins_alone() {
        let own = companion(Overlay::DEFAULT).unwrap();
        assert_eq!(
            (own.address, own.protocol, own.port.get()),
            (Ipv4Addr::new(10, 66, 0, 1), Protocol::Tcp, 8066)
        );
        let service = ServicePin {
            address: Ipv4Addr::new(10, 66, 0, 21),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
        };

        for (mode, carries) in [
            (Mode::Off, true),
            (Mode::Internet, true),
            (Mode::Lan, false),
            (Mode::Full, false),
        ] {
            let planned = plan_pins(mode, Overlay::DEFAULT, vec![service]);

            assert_eq!(planned.contains(&own), carries, "{mode:?}");
            assert!(planned.contains(&service), "{mode:?}");
            assert_eq!(carries_pins_alone(mode), carries, "{mode:?}");
        }
        for mode in Mode::ALL {
            assert!(
                plan_pins(mode, Overlay::DEFAULT, Vec::new()).is_empty(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn test_known_applies_the_overrides_to_the_directory() {
        let directory = Directory {
            peers: vec![peer("nas-04", 21)],
            services: vec![entry("nas-04", Protocol::Tcp, 22, AccessLevel::Lan)],
            services_as_of: None,
        };

        let known = Known::new(
            &directory,
            &[change("nas-04", Protocol::Tcp, 22, AccessLevel::Full)],
            None,
        );

        assert_eq!(known.peers, directory.peers);
        assert_eq!(known.services[0].effective_level(), AccessLevel::Full);
    }
}
