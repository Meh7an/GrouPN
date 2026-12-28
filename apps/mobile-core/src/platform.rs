//! What the router needs from the phone: the shared TUN, every socket it keeps outside the VPN
//! (`VpnService.protect` on Android; iOS does it by itself), and the physical network as the app
//! reads it.

#[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple"))]
use std::ffi::CString;
#[cfg(target_vendor = "apple")]
use std::num::NonZeroU32;
use std::{
    fmt, io,
    net::{IpAddr, SocketAddr},
    os::fd::AsRawFd,
    sync::{Arc, PoisonError, RwLock},
};

use agent::parts::{OverlayInterface, OverlayPlatform};
#[cfg(any(target_os = "android", target_os = "linux"))]
use router::socket2::SockFilter;
use router::{
    AppGroup, DnsCapture, FlowKey, FlowOwners, NetworkConfig, PathLink, PhysicalPath, Platform,
    TunConfig,
    socket2::{Domain, Socket},
};
use shared::{
    AppId,
    direct::{LanAddress, MAX_LAN_ADDRESSES},
    tunnel::Slot,
};
use tokio::sync::watch;

use crate::{
    Host, PhysicalNetwork,
    tun::{RouterDevice, RouterDns, Tun},
};

const DNS_PORT: u16 = 53;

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

/// Keeps a socket inside the VPN. While Android replaces its interface the VPN's routes are
/// missing for a moment, and what the socket sends would leave outside; on iOS the extension's own
/// sockets leave outside always, unless they are bound to its interface.
pub struct Inside {
    tun: Arc<Tun>,
}

impl Inside {
    pub fn new(tun: Arc<Tun>) -> Self {
        Self { tun }
    }

    /// Binds `socket` to the open interface, or guards it where Android's kernel is older than 5.7
    /// and lets no app do that.
    ///
    /// # Errors
    /// Fails while no interface is open and when the socket can be neither bound nor guarded.
    pub fn keep(&self, socket: &Socket) -> io::Result<()> {
        let interface = self
            .tun
            .interface_name()
            .ok_or(io::ErrorKind::NotConnected)?;
        keep_on(socket, &interface, bind_device, guard)
    }
}

fn keep_on(
    socket: &Socket,
    interface: &str,
    bind_device: impl FnOnce(&Socket, &str) -> io::Result<()>,
    guard: impl FnOnce(&Socket, &str) -> io::Result<()>,
) -> io::Result<()> {
    match bind_device(socket, interface) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => guard(socket, interface),
        bound => bound,
    }
}

/// The physical network as the app last told it.
#[derive(Debug)]
pub struct Physical {
    resolvers: RwLock<Vec<SocketAddr>>,
    path: watch::Sender<PhysicalPath>,
    lans: watch::Sender<Vec<LanAddress>>,
}

impl Default for Physical {
    fn default() -> Self {
        Self {
            resolvers: RwLock::default(),
            path: watch::Sender::new(PhysicalPath::default()),
            lans: watch::Sender::default(),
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
        let lans = network.map(read_lans).unwrap_or_default();
        self.lans.send_if_modified(|current| {
            let changed = *current != lans;
            *current = lans;
            changed
        });
        Ok(())
    }

    /// The path the phone's own traffic takes.
    pub fn paths(&self) -> watch::Receiver<PhysicalPath> {
        self.path.subscribe()
    }

    /// The phone's addresses on its LAN; none on mobile data.
    pub fn lans(&self) -> watch::Receiver<Vec<LanAddress>> {
        self.lans.subscribe()
    }
}

/// The addresses that can be a LAN's: public ones and those of another form are left out.
fn read_lans(network: &PhysicalNetwork) -> Vec<LanAddress> {
    if !network.is_lan {
        return Vec::new();
    }
    network
        .addresses
        .iter()
        .filter_map(|text| text.parse().ok())
        .take(MAX_LAN_ADDRESSES)
        .collect()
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

/// The router's platform on a phone.
pub struct PhonePlatform {
    tun: Arc<Tun>,
    protector: Arc<Protector>,
    inside: Arc<Inside>,
    physical: Arc<Physical>,
    owners: AllowedOwners,
    /// The slot of the selected hub while its WireGuard is up.
    overlay: RwLock<Option<Slot>>,
}

impl fmt::Debug for PhonePlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhonePlatform")
            .field("physical", &self.physical)
            .finish_non_exhaustive()
    }
}

impl PhonePlatform {
    pub fn new(
        tun: Arc<Tun>,
        protector: Arc<Protector>,
        inside: Arc<Inside>,
        physical: Arc<Physical>,
    ) -> Self {
        Self {
            tun,
            protector,
            inside,
            physical,
            owners: AllowedOwners::default(),
            overlay: RwLock::default(),
        }
    }
}

impl Platform for PhonePlatform {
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
        let dns = match &wanted.dns {
            _ if wanted.peer_names => RouterDns::Searched,
            DnsCapture::None => RouterDns::Unused,
            DnsCapture::Names(_) | DnsCapture::All => RouterDns::Asked,
        };
        self.tun.set_names(match &wanted.dns {
            DnsCapture::None => Some(Vec::new()),
            DnsCapture::Names(names) => Some(names.clone()),
            DnsCapture::All => None,
        });
        self.tun.set_router_network(
            wanted.tun_routes.clone(),
            wanted.excluded_routes.clone(),
            dns,
        )
    }

    async fn clear(&self) -> io::Result<()> {
        self.tun
            .set_router_network(Vec::new(), Vec::new(), RouterDns::Unused)
    }

    async fn sweep(&self) -> io::Result<()> {
        Ok(())
    }

    fn bind(&self, socket: &Socket, _domain: Domain) -> io::Result<()> {
        self.protector.protect(socket.as_raw_fd())
    }

    /// A socket left unprotected and given the overlay address enters the VPN, and the reader
    /// sends its overlay packets to WireGuard. [`Inside`] keeps it there.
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
        self.inside.keep(socket)?;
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

    fn has_room(&self) -> bool {
        has_memory_for_a_flow()
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.physical
            .resolvers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.physical.paths()
    }
}

impl OverlayPlatform for PhonePlatform {
    /// Takes the selected hub's slot, which its interface has for an index; [`Tun`] knows the
    /// address of each.
    fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        *self.overlay.write().unwrap_or_else(PoisonError::into_inner) = interface
            .and_then(|interface| u8::try_from(interface.index).ok())
            .and_then(|index| Slot::new(index).ok());
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn bind_device(socket: &Socket, interface: &str) -> io::Result<()> {
    socket.bind_device(Some(interface.as_bytes()))
}

#[cfg(target_vendor = "apple")]
fn bind_device(socket: &Socket, interface: &str) -> io::Result<()> {
    let name = CString::new(interface)?;
    // SAFETY: `name` ends with a zero and lives across the call.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    let index = NonZeroU32::new(index).ok_or_else(io::Error::last_os_error)?;
    socket.bind_device_by_index_v4(Some(index))
}

#[cfg(not(any(target_os = "android", target_os = "linux", target_vendor = "apple")))]
fn bind_device(_socket: &Socket, _interface: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// iOS ends a VPN extension at 50 MiB, with no word to it (measured on iOS 27.2.1). What is left
/// of that has to hold what the open flows still take, so new ones wait below this.
#[cfg(target_os = "ios")]
const MEMORY_KEPT: usize = 10 * 1024 * 1024;

#[cfg(target_os = "ios")]
fn has_memory_for_a_flow() -> bool {
    unsafe extern "C" {
        /// `<os/proc.h>`: what this process may still take, 0 where iOS sets no limit.
        safe fn os_proc_available_memory() -> usize;
    }
    let left = os_proc_available_memory();
    left == 0 || left >= MEMORY_KEPT
}

#[cfg(not(target_os = "ios"))]
fn has_memory_for_a_flow() -> bool {
    true
}

/// Makes `socket` hear only `interface`, and send only where no gateway is in between, as on the
/// VPN's own routes. No stranger's answer is taken then, and a TCP connection opens through the
/// VPN or not at all. What it sends can still leave while the VPN's routes are missing, where the
/// network outside needs no gateway either, as mobile data often does not.
///
/// `Network.bindSocket` is no way to do this: Android sends what is bound to a VPN network
/// through the network below while the VPN has no route for it.
///
/// # Errors
/// Fails when the interface is gone, and for TCP on a kernel with the fix for CVE-2026-53236,
/// which takes this filter from administrators only. Kernels that let an app bind to the
/// interface never come here, so that leaves an older one that was given the fix.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn guard(socket: &Socket, interface: &str) -> io::Result<()> {
    let name = CString::new(interface)?;
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(io::Error::last_os_error());
    }
    socket.attach_filter(&only_from(index))?;

    let on: libc::c_int = 1;
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_DONTROUTE,
            (&raw const on).cast(),
            size_of_val(&on) as libc::socklen_t,
        )
    };
    if set < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn guard(_socket: &Socket, _interface: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The classic BPF program that takes what arrived on interface `index` and drops the rest.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn only_from(index: u32) -> [SockFilter; 4] {
    /// `BPF_LD | BPF_W | BPF_ABS`
    const LOAD: u16 = 0x20;
    /// `BPF_JMP | BPF_JEQ | BPF_K`
    const JUMP_UNLESS_EQUAL: u16 = 0x15;
    /// `BPF_RET | BPF_K`
    const RETURN: u16 = 0x06;
    /// `SKF_AD_OFF + SKF_AD_IFINDEX`: where the kernel shows the arriving interface.
    const ARRIVED_ON: u32 = (-0x1000_i32 + 8).cast_unsigned();

    [
        SockFilter::new(LOAD, 0, 0, ARRIVED_ON),
        SockFilter::new(JUMP_UNLESS_EQUAL, 0, 1, index),
        SockFilter::new(RETURN, 0, 0, u32::MAX),
        SockFilter::new(RETURN, 0, 0, 0),
    ]
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    #[cfg(any(target_os = "android", target_os = "linux"))]
    use router::socket2::SockRef;
    use router::socket2::Type;

    use super::*;

    fn wifi() -> PhysicalNetwork {
        PhysicalNetwork {
            interface: "wlan0".to_owned(),
            index: 30,
            resolvers: vec!["192.168.1.1".to_owned(), "2001:db8::53".to_owned()],
            gateway: Some("192.168.1.1".to_owned()),
            addresses: vec!["192.168.1.20/24".to_owned()],
            is_lan: true,
        }
    }

    #[test]
    fn test_lans_are_the_private_addresses_of_wifi_and_none_on_mobile_data() {
        let physical = Physical::default();
        let lans = physical.lans();
        let mut network = wifi();
        network.addresses.push("203.0.113.7/24".to_owned());

        physical.set(Some(&network)).unwrap();
        assert_eq!(*lans.borrow(), ["192.168.1.20/24".parse().unwrap()]);

        network.is_lan = false;
        physical.set(Some(&network)).unwrap();
        assert!(lans.borrow().is_empty());

        physical.set(Some(&wifi())).unwrap();
        physical.set(None).unwrap();
        assert!(lans.borrow().is_empty());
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
    fn test_a_socket_is_guarded_only_where_the_kernel_refuses_to_bind_it() {
        let keep = |device: io::Result<()>, guard: io::Result<()>| {
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, None).unwrap();
            let mut guarded = false;
            let kept = keep_on(
                &socket,
                "tun1",
                |_, _| device,
                |_, _| {
                    guarded = true;
                    guard
                },
            );
            (kept.is_ok(), guarded)
        };
        let refused = || Err(io::ErrorKind::PermissionDenied.into());

        assert_eq!(keep(Ok(()), Ok(())), (true, false));
        assert_eq!(
            keep(Err(io::ErrorKind::NotFound.into()), Ok(())),
            (false, false),
            "an interface that is gone is an error, not a reason to guard"
        );
        assert_eq!(keep(refused(), Ok(())), (true, true));
        assert_eq!(keep(refused(), refused()), (false, true));
    }

    #[cfg(any(target_os = "android", target_os = "linux"))]
    #[test]
    fn test_a_guarded_socket_takes_an_answer_only_from_its_interface() {
        use std::{net::UdpSocket, time::Duration};

        // Over UDP, where every kernel takes the filter from an app.
        let stranger = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let open = || UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let hears_stranger = |socket: &UdpSocket| {
            socket
                .set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            stranger
                .send_to(b"answer", socket.local_addr().unwrap())
                .unwrap();
            socket.recv(&mut [0; 16]).map_err(|error| error.kind())
        };
        let loopback = unsafe { libc::if_nametoindex(c"lo".as_ptr()) };

        let elsewhere = open();
        SockRef::from(&elsewhere)
            .attach_filter(&only_from(loopback + 1000))
            .unwrap();
        assert_eq!(hears_stranger(&elsewhere), Err(io::ErrorKind::WouldBlock));

        let guarded = open();
        guard(&SockRef::from(&guarded), "lo").unwrap();
        assert_eq!(hears_stranger(&guarded), Ok(6));
        guarded
            .send_to(b"request", stranger.local_addr().unwrap())
            .unwrap();
        assert_eq!(stranger.recv(&mut [0; 16]).unwrap(), 7);

        assert!(guard(&SockRef::from(&guarded), "groupn-none0").is_err());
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
