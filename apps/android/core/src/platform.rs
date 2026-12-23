//! What the router needs from Android: the shared TUN, `VpnService.protect` for every socket it
//! keeps outside the VPN, and the physical network as the app reads it.

use std::{
    fmt, io,
    net::{IpAddr, SocketAddr},
    os::fd::AsRawFd,
    sync::{Arc, PoisonError, RwLock},
};

use agent::parts::{OverlayInterface, OverlayPlatform};
use router::{
    AppGroup, DnsCapture, FlowKey, FlowOwners, NetworkConfig, PathLink, PhysicalPath, Platform,
    TunConfig,
    socket2::{Domain, Socket, Type},
};
use shared::{AppId, tunnel::Slot};
use tokio::sync::watch;

use crate::{
    Host, PhysicalNetwork,
    tun::{RouterDevice, Tun},
};

const DNS_PORT: u16 = 53;
/// An interface every phone has, to ask the kernel about binding.
const LOOPBACK: &str = "lo";

/// Keeps sockets out of the VPN through `VpnService.protect`.
pub struct Protector(Arc<dyn Host>);

impl fmt::Debug for Protector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Protector").finish_non_exhaustive()
    }
}

impl Protector {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self(host)
    }

    /// Asks Android to send `fd`'s traffic outside the VPN.
    ///
    /// # Errors
    /// Fails when the VpnService refuses, so the caller never sends into a loop.
    pub fn protect(&self, fd: i32) -> io::Result<()> {
        if self.0.protect(fd) {
            Ok(())
        } else {
            Err(io::Error::other("VpnService refused to protect the socket"))
        }
    }
}

/// The physical network as the app last told it.
#[derive(Debug)]
pub struct Physical {
    resolvers: RwLock<Vec<SocketAddr>>,
    path: watch::Sender<PhysicalPath>,
}

impl Default for Physical {
    fn default() -> Self {
        Self {
            resolvers: RwLock::default(),
            path: watch::Sender::new(PhysicalPath::default()),
        }
    }
}

impl Physical {
    /// Takes the network Android routes by now, or none.
    ///
    /// # Errors
    /// Returns the resolver or gateway that is not an address; nothing changes then.
    pub fn set(&self, network: Option<&PhysicalNetwork>) -> Result<(), String> {
        let (resolvers, path) = match network {
            None => (Vec::new(), PhysicalPath::default()),
            Some(network) => read_network(network)?,
        };
        *self
            .resolvers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resolvers;
        self.path.send_if_modified(|current| {
            let changed = *current != path;
            *current = path;
            changed
        });
        Ok(())
    }
}

fn read_network(network: &PhysicalNetwork) -> Result<(Vec<SocketAddr>, PhysicalPath), String> {
    let resolvers = network
        .resolvers
        .iter()
        .map(|text| parse_address(text).map(|address| SocketAddr::new(address, DNS_PORT)))
        .collect::<Result<Vec<_>, _>>()?;
    let gateway = network.gateway.as_deref().map(parse_address).transpose()?;
    let link = PathLink {
        name: network.interface.clone(),
        index: network.index,
        gateway,
    };
    let path = match gateway {
        Some(IpAddr::V6(_)) => PhysicalPath {
            v4: None,
            v6: Some(link),
        },
        _ => PhysicalPath {
            v4: Some(link),
            v6: None,
        },
    };
    Ok((resolvers, path))
}

fn parse_address(text: &str) -> Result<IpAddr, String> {
    text.parse()
        .map_err(|_| format!("{text:?} is not an IP address"))
}

/// The owners of the flows that reach the router. VpnService keeps applications out of the VPN
/// itself (`tun::AppLists`), so while an *always* list is the allowed one every flow the router
/// sees is one of its applications, and is decided as the list's rule.
#[derive(Debug, Default)]
struct AllowedOwners(RwLock<Option<AppId>>);

impl FlowOwners for AllowedOwners {
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
        let owner = self
            .0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        vec![owner; flows.len()]
    }
}

/// The router's platform on Android.
pub struct AndroidPlatform {
    tun: Arc<Tun>,
    protector: Arc<Protector>,
    physical: Arc<Physical>,
    owners: AllowedOwners,
    /// The slot of the selected hub while its WireGuard is up.
    overlay: RwLock<Option<Slot>>,
}

impl fmt::Debug for AndroidPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AndroidPlatform")
            .field("physical", &self.physical)
            .finish_non_exhaustive()
    }
}

impl AndroidPlatform {
    pub fn new(tun: Arc<Tun>, protector: Arc<Protector>, physical: Arc<Physical>) -> Self {
        Self {
            tun,
            protector,
            physical,
            owners: AllowedOwners::default(),
            overlay: RwLock::default(),
        }
    }
}

impl Platform for AndroidPlatform {
    type Device = RouterDevice;

    async fn open(&self, tun: &TunConfig) -> io::Result<RouterDevice> {
        Ok(self.tun.attach_router(*tun))
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        *self
            .owners
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            wanted.app_marks.rule(AppGroup::Always(None)).cloned();
        self.tun.set_router_network(
            wanted.tun_routes.clone(),
            wanted.excluded_routes.clone(),
            wanted.dns != DnsCapture::None,
        )
    }

    async fn clear(&self) -> io::Result<()> {
        self.tun.set_router_network(Vec::new(), Vec::new(), false)
    }

    async fn sweep(&self) -> io::Result<()> {
        Ok(())
    }

    fn bind(&self, socket: &Socket, _domain: Domain) -> io::Result<()> {
        self.protector.protect(socket.as_raw_fd())
    }

    /// A socket left unprotected and given the overlay address enters the VPN, and the reader
    /// sends its overlay packets to WireGuard. It is bound to the interface too, since the VPN's
    /// routes are missing while Android replaces it, and the packets would leave outside.
    fn bind_overlay(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        if domain != Domain::IPV4 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let address = self
            .overlay
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .and_then(|slot| self.tun.overlay_address(slot))
            .ok_or(io::ErrorKind::Unsupported)?;
        let interface = self
            .tun
            .interface_name()
            .ok_or(io::ErrorKind::NotConnected)?;
        bind_device(socket, &interface)?;
        socket.bind(&SocketAddr::from((address, 0)).into())
    }

    fn owners(&self) -> &dyn FlowOwners {
        &self.owners
    }

    /// VpnService takes or leaves applications by package, so an *always* application rule
    /// keeps the router up in every mode, as Linux's marks do.
    fn marks_apps(&self) -> bool {
        true
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.physical
            .resolvers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.physical.path.subscribe()
    }
}

impl OverlayPlatform for AndroidPlatform {
    /// Takes the selected hub's slot, which its interface has for an index; [`Tun`] knows the
    /// address of each.
    fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        *self.overlay.write().unwrap_or_else(PoisonError::into_inner) = interface
            .and_then(|interface| u8::try_from(interface.index).ok())
            .and_then(|index| Slot::new(index).ok());
    }
}

/// Whether the kernel refuses to keep an app's socket on an interface, as every one before 5.7
/// does. Hub calls and kept services then fail, connected or not.
pub fn refuses_binding() -> bool {
    Socket::new(Domain::IPV4, Type::DGRAM, None)
        .and_then(|socket| bind_device(&socket, LOOPBACK))
        .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn bind_device(socket: &Socket, interface: &str) -> io::Result<()> {
    socket.bind_device(Some(interface.as_bytes()))
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn bind_device(_socket: &Socket, _interface: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn wifi() -> PhysicalNetwork {
        PhysicalNetwork {
            interface: "wlan0".to_owned(),
            index: 30,
            resolvers: vec!["192.168.1.1".to_owned(), "2001:db8::53".to_owned()],
            gateway: Some("192.168.1.1".to_owned()),
        }
    }

    #[test]
    fn test_physical_network_gives_resolvers_on_port_53_and_a_v4_path() {
        let physical = Physical::default();
        let path = physical.path.subscribe();

        physical.set(Some(&wifi())).unwrap();

        let resolvers = physical.resolvers.read().unwrap().clone();
        assert_eq!(
            resolvers,
            [
                SocketAddr::from((Ipv4Addr::new(192, 168, 1, 1), 53)),
                "[2001:db8::53]:53".parse().unwrap(),
            ]
        );
        let link = path.borrow().v4.clone().unwrap();
        assert_eq!((link.name.as_str(), link.index), ("wlan0", 30));
        assert!(path.has_changed().unwrap());
    }

    #[test]
    fn test_physical_network_that_is_not_an_address_changes_nothing() {
        let physical = Physical::default();
        let mut network = wifi();
        network.resolvers.push("router.lan".to_owned());

        assert!(physical.set(Some(&network)).is_err());
        assert!(physical.resolvers.read().unwrap().is_empty());
    }

    #[test]
    fn test_a_kernel_that_binds_is_not_said_to_refuse() {
        assert!(!refuses_binding());
    }

    #[test]
    fn test_the_same_network_again_is_no_change() {
        let physical = Physical::default();
        physical.set(Some(&wifi())).unwrap();
        let mut path = physical.path.subscribe();
        path.borrow_and_update();

        physical.set(Some(&wifi())).unwrap();

        assert!(!path.has_changed().unwrap());
    }
}
