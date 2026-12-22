//! Pinned services: an overlay address and port reached through WireGuard while the profile is
//! Internet or off. WireGuard stays up with no routes; the pinned `/32` goes into the router's
//! TUN, matches an entry ahead of the profile, and its flow is sent out on a socket bound to the
//! WireGuard adapter, so it leaves with this device's overlay address.
//!
//! In this spike every direct flow is a pinned one, so the platform binds every direct socket to
//! WireGuard, and the TUN drops packets to any other overlay address or port. The router itself
//! would need a route class of its own for this.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use overlay_core::{
    Mode, PlanEntry, PlanMatch, Route, RouterInput, RouterPlan, TunnelState, WhenDown,
};
use router::{Device, NetworkConfig, PacketIo, PhysicalPath, Platform, TunConfig, Wake};
use shared::{ProfileId, RoutingRule, RuleListKind, RuleLists, WgPublicKey};
use socket2::{Domain, SockRef, Socket};
use tokio::sync::watch;

use crate::{
    adapters::{OVERLAY, inside},
    bind::{Order, bind_v4},
};

const TCP: u8 = 6;
const UDP: u8 = 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub address: Ipv4Addr,
    pub port: u16,
}

pub type Pins = Arc<Mutex<Vec<Pin>>>;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The router's plan for `mode` as the agent makes it with no rules, then one entry per pinned
/// address ahead of every other, its `/32` in the TUN's routes.
pub fn plan(mode: Mode, pins: &[Pin], server: Ipv4Addr, tunnel_up: bool) -> RouterPlan {
    let lists = RuleLists::new();
    let mut plan = RouterPlan::new(RouterInput {
        lists: &lists,
        mode,
        tunnel: if tunnel_up {
            TunnelState::Up
        } else {
            TunnelState::Down
        },
        when_down: WhenDown::Wait,
        exit: Some(ProfileId::from_hub_key(WgPublicKey::from_bytes([0; 32]))),
        others_up: &[],
        hub_addresses: &[server],
        pins: &[],
        apps_capture_all: false,
    });
    let mut addresses: Vec<Ipv4Addr> = pins.iter().map(|pin| pin.address).collect();
    addresses.dedup();
    for address in addresses.into_iter().rev() {
        plan.tun_routes.push(format!("{address}/32"));
        plan.entries.insert(
            0,
            PlanEntry {
                matches: PlanMatch::List {
                    rule: RoutingRule::Ip(address),
                    list: RuleListKind::Never,
                    via: None,
                },
                route: Route::Direct,
            },
        );
    }
    plan
}

/// The backend's platform, with every direct socket bound to WireGuard and nothing swept (a
/// crash's leftovers are the installed agent's business).
#[derive(Debug)]
pub struct Pinned<P> {
    inner: P,
    pins: Pins,
    wireguard: u32,
}

impl<P> Pinned<P> {
    pub fn new(inner: P, pins: Pins, wireguard: u32) -> Self {
        Self {
            inner,
            pins,
            wireguard,
        }
    }
}

impl<P: Platform> Platform for Pinned<P> {
    type Device = PinnedDevice<P::Device>;

    async fn open(&self, tun: &TunConfig) -> io::Result<Self::Device> {
        Ok(PinnedDevice {
            inner: self.inner.open(tun).await?,
            pins: Arc::clone(&self.pins),
            dropped: 0,
        })
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        self.inner.configure(wanted).await
    }

    async fn clear(&self) -> io::Result<()> {
        self.inner.clear().await
    }

    async fn sweep(&self) -> io::Result<()> {
        Ok(())
    }

    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        if domain != Domain::IPV4 {
            return Err(io::ErrorKind::NetworkUnreachable.into());
        }
        bind_v4(SockRef::from(socket), self.wireguard, Order::Network)
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.inner.resolvers()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.inner.physical()
    }
}

pub struct PinnedDevice<D> {
    inner: D,
    pins: Pins,
    dropped: u64,
}

impl<D: PacketIo> PacketIo for PinnedDevice<D> {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        loop {
            let Some(len) = self.inner.try_recv(buf)? else {
                return Ok(None);
            };
            let pins = lock(&self.pins);
            if destination(&buf[..len]).is_none_or(|(to, port)| admits(&pins, to, port)) {
                return Ok(Some(len));
            }
            self.dropped += 1;
            if self.dropped.is_power_of_two() {
                tracing::info!(
                    dropped = self.dropped,
                    "dropped packets to unpinned overlay ports"
                );
            }
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.inner.send(packet)
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.inner.wait(timeout)
    }
}

impl<D: Device> Device for PinnedDevice<D> {
    fn waker(&self) -> Arc<dyn Wake> {
        self.inner.waker()
    }
}

/// Whether a packet to `to` may enter the router: an overlay address only when pinned with this
/// port, anything else as the profile has it.
fn admits(pins: &[Pin], to: Ipv4Addr, port: Option<u16>) -> bool {
    !inside(to, OVERLAY) || port.is_some_and(|port| pins.contains(&Pin { address: to, port }))
}

/// The destination of an IPv4 packet, with its port when it is the first fragment of TCP or UDP.
fn destination(packet: &[u8]) -> Option<(Ipv4Addr, Option<u16>)> {
    let first = *packet.first()?;
    if first >> 4 != 4 {
        return None;
    }
    let header = usize::from(first & 0x0f) * 4;
    let to: [u8; 4] = packet.get(16..20)?.try_into().ok()?;
    let protocol = *packet.get(9)?;
    let offset = u16::from_be_bytes([*packet.get(6)? & 0x1f, *packet.get(7)?]);
    let port = (matches!(protocol, TCP | UDP) && offset == 0)
        .then(|| packet.get(header + 2..header + 4))
        .flatten()
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]));
    Some((Ipv4Addr::from(to), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICE: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 1);
    const HUB: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 9);

    fn packet(protocol: u8, to: Ipv4Addr, port: u16, offset: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 28];
        packet[0] = 0x45;
        packet[6..8].copy_from_slice(&offset.to_be_bytes());
        packet[9] = protocol;
        packet[16..20].copy_from_slice(&to.octets());
        packet[22..24].copy_from_slice(&port.to_be_bytes());
        packet
    }

    #[test]
    fn test_destination_reads_the_port_of_tcp_and_udp_first_fragments_only() {
        assert_eq!(
            destination(&packet(TCP, SERVICE, 7070, 0)),
            Some((SERVICE, Some(7070)))
        );
        assert_eq!(
            destination(&packet(UDP, SERVICE, 53, 0)),
            Some((SERVICE, Some(53)))
        );
        assert_eq!(
            destination(&packet(TCP, SERVICE, 7070, 3)),
            Some((SERVICE, None))
        );
        assert_eq!(
            destination(&packet(1, SERVICE, 0, 0)),
            Some((SERVICE, None))
        );
        assert_eq!(destination(&[0x60; 40]), None);
        assert_eq!(destination(&[0x45; 12]), None);
    }

    #[test]
    fn test_admits_only_pinned_ports_of_the_overlay() {
        let pins = [Pin {
            address: SERVICE,
            port: 7070,
        }];

        assert!(admits(&pins, SERVICE, Some(7070)));
        assert!(!admits(&pins, SERVICE, Some(22)));
        assert!(!admits(&pins, SERVICE, None));
        assert!(!admits(&pins, Ipv4Addr::new(10, 66, 0, 9), Some(7070)));
        assert!(admits(&pins, Ipv4Addr::new(1, 1, 1, 1), Some(443)));
    }

    #[test]
    fn test_plan_puts_the_pin_first_in_both_profiles() {
        let pins = [Pin {
            address: SERVICE,
            port: 7070,
        }];
        for mode in [Mode::Internet, Mode::Off] {
            let plan = plan(mode, &pins, HUB, true);

            assert_eq!(
                plan.entries[0].list_entry().map(|entry| entry.rule),
                Some(&RoutingRule::Ip(SERVICE))
            );
            assert_eq!(plan.entries[0].route, Route::Direct);
            assert!(plan.tun_routes.contains(&"10.66.0.1/32".to_owned()));
        }
        let off = plan(Mode::Off, &pins, HUB, true);
        assert_eq!(off.tun_routes, vec!["10.66.0.1/32".to_owned()]);
        let internet = plan(Mode::Internet, &pins, HUB, true);
        assert!(
            internet
                .excluded_routes
                .contains(&"192.0.2.9/32".to_owned())
        );
    }

    #[test]
    fn test_plan_with_no_pins_while_off_opens_no_tun() {
        assert!(plan(Mode::Off, &[], HUB, true).tun_routes.is_empty());
    }
}
