//! What Windows knows about the network: routes, interfaces, addresses and DNS servers, and
//! notices when they change.

use std::{
    ffi::c_void,
    fmt, io,
    net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6},
    ptr, slice,
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    thread::{self, JoinHandle},
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_BUFFER_OVERFLOW, ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND, ERROR_OBJECT_ALREADY_EXISTS,
        ERROR_SUCCESS, HANDLE,
    },
    NetworkManagement::{
        IpHelper::{
            CancelMibChangeNotify2, ConvertInterfaceIndexToLuid, ConvertInterfaceLuidToAlias,
            ConvertInterfaceLuidToGuid, ConvertInterfaceLuidToIndex, CreateIpForwardEntry2,
            CreateUnicastIpAddressEntry, DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1,
            DNS_SETTING_DOMAIN, DeleteIpForwardEntry2, FreeMibTable, GAA_FLAG_SKIP_ANYCAST,
            GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST,
            GetAdaptersAddresses, GetIpForwardTable2, GetIpInterfaceEntry,
            GetUnicastIpAddressTable, IP_ADAPTER_ADDRESSES_LH, InitializeIpForwardEntry,
            InitializeIpInterfaceEntry, InitializeUnicastIpAddressEntry, MIB_IPFORWARD_ROW2,
            MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
            MIB_UNICASTIPADDRESS_ROW, MIB_UNICASTIPADDRESS_TABLE, NotifyIpInterfaceChange,
            NotifyRouteChange2, SetInterfaceDnsSettings, SetIpInterfaceEntry,
        },
        Ndis::NET_LUID_LH,
    },
    Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, IpDadStatePreferred, MIB_IPPROTO_NETMGMT, NlroManual,
        RouterDiscoveryDisabled, SOCKADDR_INET,
    },
};

use super::sys::{address, check, is, sockaddr, wide};
use crate::routes::{Candidate, Path, Route, physical};

/// Longest interface alias (`IF_MAX_STRING_SIZE`) plus its NUL.
const ALIAS_CAPACITY: usize = 257;
/// How often the network is read again when nothing said it changed: some DNS server changes
/// raise no notice.
const POLL: Duration = Duration::from_secs(30);
/// A change comes as several notices; they are handled once, after they settle.
const SETTLE: Duration = Duration::from_millis(300);
/// How long an adapter just made may take to get its IP interface.
const INTERFACE_WAIT: Duration = Duration::from_secs(5);
/// The metric of an interface before every other.
const PREFERRED_METRIC: u32 = 1;

/// The physical network as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub v4: Option<Path>,
    pub v6: Option<Path>,
    pub resolvers: Vec<SocketAddr>,
}

/// Reads the physical paths and their DNS servers. `never` is the router's own resolver.
///
/// # Errors
/// Returns why a table could not be read.
pub fn snapshot(never: IpAddr) -> io::Result<Snapshot> {
    let v4 = default_path(AF_INET)?;
    let v6 = default_path(AF_INET6)?;
    let resolvers = resolvers([v4.as_ref(), v6.as_ref()], never)?;
    Ok(Snapshot { v4, v6, resolvers })
}

fn default_path(family: u16) -> io::Result<Option<Path>> {
    let mut candidates = Vec::new();
    for row in routes(family)? {
        if row.DestinationPrefix.PrefixLength != 0 {
            continue;
        }
        // An interface that just went away is not a reason to give up on the others.
        let Ok(interface) = interface(row.InterfaceLuid, family) else {
            continue;
        };
        let gateway = address(&row.NextHop).filter(|hop| !hop.is_unspecified());
        candidates.push(Candidate {
            path: Path {
                // SAFETY: every bit pattern of the union is a valid `u64`.
                luid: unsafe { row.InterfaceLuid.Value },
                index: row.InterfaceIndex,
                gateway,
            },
            metric: row.Metric.saturating_add(interface.Metric),
            connected: interface.Connected,
        });
    }
    Ok(physical(candidates))
}

pub(super) fn routes(family: u16) -> io::Result<Vec<MIB_IPFORWARD_ROW2>> {
    let mut table: *mut MIB_IPFORWARD_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer.
    check(unsafe { GetIpForwardTable2(family, &mut table) })?;
    // SAFETY: the table holds `NumEntries` rows starting at `Table`, and is freed once after they
    // are copied.
    Ok(unsafe {
        let count = (*table).NumEntries as usize;
        let first = (&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>();
        let rows = slice::from_raw_parts(first, count).to_vec();
        FreeMibTable(table.cast());
        rows
    })
}

pub(super) fn interface(luid: NET_LUID_LH, family: u16) -> io::Result<MIB_IPINTERFACE_ROW> {
    let mut row = MIB_IPINTERFACE_ROW::default();
    // SAFETY: `row` is a valid row to initialize.
    unsafe { InitializeIpInterfaceEntry(&mut row) };
    row.Family = family;
    row.InterfaceLuid = luid;
    // SAFETY: `row` names a family and an interface, as the call requires.
    check(unsafe { GetIpInterfaceEntry(&mut row) })?;
    Ok(row)
}

/// The DNS servers of the interfaces in `paths`, in the order Windows has them.
fn resolvers(paths: [Option<&Path>; 2], never: IpAddr) -> io::Result<Vec<SocketAddr>> {
    let wanted: Vec<u64> = paths.into_iter().flatten().map(|path| path.luid).collect();
    let mut found = Vec::new();
    if wanted.is_empty() {
        return Ok(found);
    }
    for (luid, servers) in adapter_dns()? {
        if wanted.contains(&luid) {
            for server in servers {
                if server.ip() != never && !is_placeholder(&server.ip()) && !found.contains(&server)
                {
                    found.push(server);
                }
            }
        }
    }
    Ok(found)
}

/// The site-local addresses Windows lists where no IPv6 DNS server is set.
fn is_placeholder(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_unspecified(),
        IpAddr::V6(address) => address.segments()[0] == 0xfec0 || address.is_unspecified(),
    }
}

/// Every adapter's DNS servers, by LUID.
fn adapter_dns() -> io::Result<Vec<(u64, Vec<SocketAddr>)>> {
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_FRIENDLY_NAME;
    let buffer = adapter_addresses(AF_UNSPEC, flags)?;
    // SAFETY: the buffer holds the linked list the call wrote, whose links stay inside it.
    Ok(unsafe { adapter_list(buffer.as_ptr().cast()) })
}

/// The DNS servers of the adapter with interface `index`, in the order Windows has them, without
/// `never` (the router's own resolver).
///
/// # Errors
/// Returns why the adapters could not be read.
pub fn dns_of_index(index: u32, never: IpAddr) -> io::Result<Vec<SocketAddr>> {
    let luid = luid_of_index(index)?;
    let path = Path {
        luid,
        index,
        gateway: None,
    };
    resolvers([Some(&path), None], never)
}

/// `GetAdaptersAddresses` for `family` with `flags`: a buffer that starts with the first
/// `IP_ADAPTER_ADDRESSES_LH` of the list, its links inside the buffer.
///
/// # Errors
/// Returns why Windows refused.
pub(super) fn adapter_addresses(family: u16, flags: u32) -> io::Result<Vec<u64>> {
    let mut size = 16 * 1024u32;
    loop {
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer holds `size` bytes and is aligned for the list.
        let code = unsafe {
            GetAdaptersAddresses(
                u32::from(family),
                flags,
                ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match code {
            ERROR_SUCCESS => return Ok(buffer),
            ERROR_BUFFER_OVERFLOW => {}
            _ => check(code)?,
        }
    }
}

/// # Safety
/// `adapter` must point to a list as `GetAdaptersAddresses` writes it.
unsafe fn adapter_list(mut adapter: *const IP_ADAPTER_ADDRESSES_LH) -> Vec<(u64, Vec<SocketAddr>)> {
    let mut list = Vec::new();
    while !adapter.is_null() {
        // SAFETY: the caller promises a valid list.
        unsafe {
            let mut servers = Vec::new();
            let mut server = (*adapter).FirstDnsServerAddress;
            while !server.is_null() {
                if let Some(address) = resolver(&(*server).Address, (*adapter).Ipv6IfIndex) {
                    servers.push(address);
                }
                server = (*server).Next;
            }
            list.push(((*adapter).Luid.Value, servers));
            adapter = (*adapter).Next;
        }
    }
    list
}

/// # Safety
/// `address` must be a socket address as Windows writes it.
unsafe fn resolver(
    raw: &windows_sys::Win32::Networking::WinSock::SOCKET_ADDRESS,
    scope: u32,
) -> Option<SocketAddr> {
    const PORT: u16 = 53;
    // SAFETY: the caller's promise.
    match unsafe { socket_ip(raw) }? {
        IpAddr::V4(ip) => Some(SocketAddr::from((ip, PORT))),
        IpAddr::V6(ip) => {
            let scope = if is_link_local(&ip) { scope } else { 0 };
            Some(SocketAddr::V6(SocketAddrV6::new(ip, PORT, 0, scope)))
        }
    }
}

/// The IP address of a socket address as Windows writes it in its adapter lists.
///
/// # Safety
/// `raw` must be a socket address as Windows writes it.
pub(super) unsafe fn socket_ip(
    raw: &windows_sys::Win32::Networking::WinSock::SOCKET_ADDRESS,
) -> Option<IpAddr> {
    let len = usize::try_from(raw.iSockaddrLength).ok()?;
    let mut inet = SOCKADDR_INET::default();
    if raw.lpSockaddr.is_null() || len > size_of_val(&inet) {
        return None;
    }
    // SAFETY: the caller promises `len` readable bytes, and `inet` has room for them. An address
    // shorter than its family needs reads as zeros, never past the end.
    unsafe {
        ptr::copy_nonoverlapping(
            raw.lpSockaddr.cast::<u8>(),
            (&raw mut inet).cast::<u8>(),
            len,
        );
    }
    address(&inet)
}

fn is_link_local(address: &Ipv6Addr) -> bool {
    address.segments()[0] & 0xffc0 == 0xfe80
}

/// Adds `route`; `false` when the same route was there already, so it is not ours to remove.
///
/// # Errors
/// Returns why Windows refused.
pub fn add_route(route: &Route) -> io::Result<bool> {
    // SAFETY: the row is fully initialized and outlives the call.
    match unsafe { CreateIpForwardEntry2(&row(route)) } {
        ERROR_SUCCESS => Ok(true),
        ERROR_OBJECT_ALREADY_EXISTS => Ok(false),
        code => Err(super::sys::win32_error(code)),
    }
}

/// Removes `route`; one that is gone already is no error.
///
/// # Errors
/// Returns why Windows refused.
pub fn remove_route(route: &Route) -> io::Result<()> {
    // SAFETY: the row is fully initialized and outlives the call.
    match unsafe { DeleteIpForwardEntry2(&row(route)) } {
        ERROR_SUCCESS | ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(super::sys::win32_error(code)),
    }
}

fn row(route: &Route) -> MIB_IPFORWARD_ROW2 {
    let family_any = match route.network.address {
        IpAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let mut row = MIB_IPFORWARD_ROW2::default();
    // SAFETY: `row` is a valid row to initialize.
    unsafe { InitializeIpForwardEntry(&mut row) };
    row.InterfaceLuid.Value = route.luid;
    row.DestinationPrefix.Prefix = sockaddr(route.network.address);
    row.DestinationPrefix.PrefixLength = route.network.prefix_len;
    row.NextHop = sockaddr(route.next_hop.unwrap_or(family_any));
    row.SitePrefixLength = 0;
    row.Metric = route.metric;
    row.Protocol = MIB_IPPROTO_NETMGMT;
    row.Origin = NlroManual;
    row
}

/// The interface's LUID from its index.
///
/// # Errors
/// Returns why Windows does not know the index.
pub fn luid_of_index(index: u32) -> io::Result<u64> {
    let mut luid = NET_LUID_LH::default();
    // SAFETY: `luid` is a valid out pointer for the call.
    check(unsafe { ConvertInterfaceIndexToLuid(index, &mut luid) })?;
    // SAFETY: every bit pattern of the union is a valid `u64`.
    Ok(unsafe { luid.Value })
}

/// The interface's name as the user sees it.
pub fn alias(luid: u64) -> String {
    let luid = NET_LUID_LH { Value: luid };
    let mut name = [0u16; ALIAS_CAPACITY];
    // SAFETY: `name` holds `ALIAS_CAPACITY` units.
    let code = unsafe { ConvertInterfaceLuidToAlias(&luid, name.as_mut_ptr(), name.len()) };
    if code != ERROR_SUCCESS {
        return "an adapter".to_owned();
    }
    let len = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    String::from_utf16_lossy(&name[..len])
}

/// How an adapter of ours is set up.
#[derive(Debug, Clone, Copy)]
pub struct AdapterSetup {
    pub luid: u64,
    pub family: Family,
    /// `None` keeps the interface's.
    pub mtu: Option<u32>,
}

/// An IP family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    fn raw(self) -> u16 {
        match self {
            Self::V4 => AF_INET,
            Self::V6 => AF_INET6,
        }
    }
}

/// Sets the interface's MTU and turns off what a tunnel has no use for: router discovery and
/// duplicate address detection.
///
/// # Errors
/// Returns why Windows refused, or that the interface never appeared.
pub fn set_up_interface(setup: AdapterSetup) -> io::Result<()> {
    let luid = NET_LUID_LH { Value: setup.luid };
    let mut row = wait_for_interface(luid, setup.family.raw())?;
    row.RouterDiscoveryBehavior = RouterDiscoveryDisabled;
    row.DadTransmits = 0;
    // Windows fills this in with a value it refuses for IPv4.
    if setup.family == Family::V4 {
        row.SitePrefixLength = 0;
    }
    if let Some(mtu) = setup.mtu {
        row.NlMtu = mtu;
    }
    // SAFETY: `row` was filled in by Windows and changed in valid fields only.
    check(unsafe { SetIpInterfaceEntry(&mut row) })
}

/// Makes `suffix` the interface's own DNS suffix, and the interface the one Windows prefers, so
/// that a bare name is tried with this suffix and no other network's; `None` takes both back.
/// Windows picks the suffix by the interface's metric (measured on Windows 11), which moves no
/// traffic: the routes into the TUN are more specific than any default route.
///
/// # Errors
/// Returns why Windows refused.
pub fn prefer_suffix(luid: u64, suffix: Option<&str>) -> io::Result<()> {
    let luid = NET_LUID_LH { Value: luid };
    let mut guid = windows_sys::core::GUID::default();
    // SAFETY: `luid` and `guid` are valid for the call.
    check(unsafe { ConvertInterfaceLuidToGuid(&luid, &mut guid) })?;
    let mut domain = wide(suffix.unwrap_or_default());
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: u64::from(DNS_SETTING_DOMAIN),
        Domain: domain.as_mut_ptr(),
        ..Default::default()
    };
    // SAFETY: `settings` and the NUL-terminated `domain` it points to outlive the call, which
    // reads only the fields its flags name.
    check(unsafe { SetInterfaceDnsSettings(guid, &settings) })?;
    let mut row = interface(luid, AF_INET)?;
    row.SitePrefixLength = 0;
    row.UseAutomaticMetric = suffix.is_none();
    if suffix.is_some() {
        row.Metric = PREFERRED_METRIC;
    }
    // SAFETY: `row` was filled in by Windows and changed in valid fields only.
    check(unsafe { SetIpInterfaceEntry(&mut row) })
}

/// The IPv4 interface's MTU.
///
/// # Errors
/// Returns why Windows could not say.
pub fn interface_mtu(luid: u64) -> io::Result<u32> {
    let row = interface(NET_LUID_LH { Value: luid }, AF_INET)?;
    Ok(row.NlMtu)
}

/// Whether the IPv4 interface takes packets for more than its own addresses, to pass them on or
/// for another adapter of this machine.
///
/// # Errors
/// Returns why Windows could not say.
pub fn takes_others_packets(luid: u64) -> io::Result<bool> {
    let row = interface(NET_LUID_LH { Value: luid }, AF_INET)?;
    Ok(row.ForwardingEnabled || row.WeakHostReceive)
}

fn wait_for_interface(luid: NET_LUID_LH, family: u16) -> io::Result<MIB_IPINTERFACE_ROW> {
    let started = std::time::Instant::now();
    loop {
        match interface(luid, family) {
            Ok(row) => return Ok(row),
            Err(error)
                if (is(&error, ERROR_FILE_NOT_FOUND) || is(&error, ERROR_NOT_FOUND))
                    && started.elapsed() < INTERFACE_WAIT =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Puts `address` on the interface, usable at once.
///
/// # Errors
/// Returns why Windows refused.
pub fn add_address(luid: u64, ip: IpAddr, prefix_len: u8) -> io::Result<()> {
    let mut row = MIB_UNICASTIPADDRESS_ROW::default();
    // SAFETY: `row` is a valid row to initialize.
    unsafe { InitializeUnicastIpAddressEntry(&mut row) };
    row.Address = sockaddr(ip);
    row.InterfaceLuid.Value = luid;
    row.OnLinkPrefixLength = prefix_len;
    row.DadState = IpDadStatePreferred;
    // SAFETY: the row is fully initialized and outlives the call.
    match unsafe { CreateUnicastIpAddressEntry(&row) } {
        ERROR_SUCCESS | ERROR_OBJECT_ALREADY_EXISTS => Ok(()),
        code => Err(super::sys::win32_error(code)),
    }
}

/// The interface other than `ours` that has `ip`.
///
/// # Errors
/// Returns why the addresses could not be read.
pub fn holder_of(ip: IpAddr, ours: Option<u64>) -> io::Result<Option<u64>> {
    Ok(holder_with_prefix(ip, ours)?.map(|(luid, _)| luid))
}

/// As [`holder_of`], with the prefix length the address has on that interface.
///
/// # Errors
/// Returns why the addresses could not be read.
pub fn holder_with_prefix(ip: IpAddr, ours: Option<u64>) -> io::Result<Option<(u64, u8)>> {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer.
    check(unsafe { GetUnicastIpAddressTable(AF_INET, &mut table) })?;
    // SAFETY: the table holds `NumEntries` rows starting at `Table`, and is freed once after they
    // are read.
    unsafe {
        let count = (*table).NumEntries as usize;
        let first = (&raw const (*table).Table).cast::<MIB_UNICASTIPADDRESS_ROW>();
        let holder = slice::from_raw_parts(first, count)
            .iter()
            .find(|row| address(&row.Address) == Some(ip) && Some(row.InterfaceLuid.Value) != ours)
            .map(|row| (row.InterfaceLuid.Value, row.OnLinkPrefixLength));
        FreeMibTable(table.cast());
        Ok(holder)
    }
}

/// The interface's index from its LUID.
///
/// # Errors
/// Returns why Windows does not know the LUID.
pub fn index_of_luid(luid: u64) -> io::Result<u32> {
    let luid = NET_LUID_LH { Value: luid };
    let mut index = 0;
    // SAFETY: `luid` and `index` are valid for the call.
    check(unsafe { ConvertInterfaceLuidToIndex(&luid, &mut index) })?;
    Ok(index)
}

/// Notices of network changes, until it is dropped.
pub struct Watch {
    notices: [HANDLE; 2],
    /// What the callbacks write to, owned by the notices until they are cancelled.
    context: *const SyncSender<()>,
    /// Holds the thread's end of the channel open; the thread ends when it goes.
    changes: Option<SyncSender<()>>,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: `context` is only read, through a `SyncSender`, which is `Sync`.
unsafe impl Send for Watch {}
// SAFETY: as above.
unsafe impl Sync for Watch {}

impl fmt::Debug for Watch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Watch").finish_non_exhaustive()
    }
}

impl Watch {
    /// Calls `on_change` on its own thread after each settled change, and at every [`POLL`].
    ///
    /// # Errors
    /// Returns why the thread could not start. A notice Windows refuses is logged: polling goes
    /// on.
    pub fn start(on_change: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (changes, received) = sync_channel(1);
        let thread = thread::Builder::new()
            .name("network-watch".to_owned())
            .spawn(move || watch(&received, on_change))?;
        let context: *const SyncSender<()> = Box::into_raw(Box::new(changes.clone()));
        let mut watch = Self {
            notices: [ptr::null_mut(); 2],
            context,
            changes: Some(changes),
            thread: Some(thread),
        };
        // SAFETY: `context` lives until the notices are cancelled, in `drop`.
        let codes = unsafe {
            [
                NotifyRouteChange2(
                    AF_UNSPEC,
                    Some(route_changed),
                    context.cast::<c_void>(),
                    false,
                    &mut watch.notices[0],
                ),
                NotifyIpInterfaceChange(
                    AF_UNSPEC,
                    Some(interface_changed),
                    context.cast::<c_void>(),
                    false,
                    &mut watch.notices[1],
                ),
            ]
        };
        for code in codes {
            if let Err(error) = check(code) {
                tracing::warn!(%error, "Windows refused a network notice");
            }
        }
        Ok(watch)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for notice in self.notices {
            if notice.is_null() {
                continue;
            }
            // SAFETY: the notice is ours; the call waits for callbacks that are running.
            let code = unsafe { CancelMibChangeNotify2(notice) };
            if let Err(error) = check(code) {
                tracing::warn!(%error, "cancelling a network notice failed");
            }
        }
        self.changes = None;
        // SAFETY: no callback runs any more, and the box was made by `Watch::start`.
        drop(unsafe { Box::from_raw(self.context.cast_mut()) });
        if let Some(thread) = self.thread.take() {
            // A panic in the watcher has ended it already.
            let _ = thread.join();
        }
    }
}

fn watch(changes: &Receiver<()>, on_change: impl Fn()) {
    loop {
        match changes.recv_timeout(POLL) {
            Ok(()) => {
                thread::sleep(SETTLE);
                while changes.try_recv().is_ok() {}
                on_change();
            }
            Err(RecvTimeoutError::Timeout) => on_change(),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

unsafe extern "system" fn route_changed(
    context: *const c_void,
    _row: *const MIB_IPFORWARD_ROW2,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: the context is the sender `Watch::start` leaked, alive until the notice is
    // cancelled.
    unsafe { notify(context) };
}

unsafe extern "system" fn interface_changed(
    context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: as in `route_changed`.
    unsafe { notify(context) };
}

/// # Safety
/// `context` must be the sender of a live [`Watch`].
unsafe fn notify(context: *const c_void) {
    // SAFETY: the caller promises a live sender.
    let sender = unsafe { &*context.cast::<SyncSender<()>>() };
    // A full channel already has a notice waiting.
    let _ = sender.try_send(());
}
