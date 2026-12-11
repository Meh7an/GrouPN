//! Windows: adapters from `GetAdaptersAddresses`, default routes from `GetIpForwardTable2`, and
//! the IP Helper's interface, address and route notices as the change signal.

use std::{ffi::c_void, io, net::Ipv4Addr, ptr, slice};

use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, HANDLE, WIN32_ERROR},
    NetworkManagement::{
        IpHelper::{
            FreeMibTable, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
            GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
            GetIpForwardTable2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_PROP_VIRTUAL,
            IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_ROW2,
            MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
            MIB_UNICASTIPADDRESS_ROW, NotifyIpInterfaceChange, NotifyRouteChange2,
            NotifyUnicastIpAddressChange,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{AF_INET, SOCKADDR, SOCKADDR_IN},
};

use super::{Adapter, Kind};

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.cast_signed()))
    }
}

/// Every IPv4 adapter.
///
/// # Errors
/// Returns why a table could not be read.
pub fn read() -> io::Result<Vec<Adapter>> {
    let defaults = default_routes()?;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 32 * 1024u32;
    loop {
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer holds `size` bytes and is aligned for the list.
        let code = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                flags,
                ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match code {
            // SAFETY: the call filled the buffer with a list whose links stay inside it.
            ERROR_SUCCESS => return Ok(unsafe { adapters(buffer.as_ptr().cast(), &defaults) }),
            ERROR_BUFFER_OVERFLOW => {}
            _ => check(code)?,
        }
    }
}

/// # Safety
/// `adapter` must point to a list as `GetAdaptersAddresses` writes it.
unsafe fn adapters(
    mut adapter: *const IP_ADAPTER_ADDRESSES_LH,
    defaults: &[MIB_IPFORWARD_ROW2],
) -> Vec<Adapter> {
    let mut found = Vec::new();
    while !adapter.is_null() {
        // SAFETY: the caller promises a valid list; its strings and address lists live in it.
        unsafe {
            let entry = &*adapter;
            let index = entry.Anonymous1.Anonymous.IfIndex;
            let route = defaults
                .iter()
                .filter(|row| row.InterfaceIndex == index)
                .min_by_key(|row| row.Metric);
            let mut ipv4 = Vec::new();
            let mut unicast = entry.FirstUnicastAddress;
            while !unicast.is_null() {
                ipv4.extend(ipv4_of((*unicast).Address.lpSockaddr));
                unicast = (*unicast).Next;
            }
            found.push(Adapter {
                index,
                name: wide_text(entry.FriendlyName),
                id: std::ffi::CStr::from_ptr(entry.AdapterName.cast())
                    .to_string_lossy()
                    .into_owned(),
                kind: match entry.IfType {
                    IF_TYPE_ETHERNET_CSMACD => Kind::Wired,
                    IF_TYPE_IEEE80211 => Kind::Wireless,
                    IF_TYPE_SOFTWARE_LOOPBACK => Kind::Loopback,
                    // Wintun, WireGuardNT and Tailscale all report the proprietary virtual type.
                    IF_TYPE_TUNNEL | IF_TYPE_PROP_VIRTUAL => Kind::Tunnel,
                    _ => Kind::Virtual,
                },
                up: entry.OperStatus == IfOperStatusUp,
                ipv4,
                gateway: route.and_then(ipv4_of_inet),
                metric: route.map(|row| row.Metric.saturating_add(entry.Ipv4Metric)),
            });
            adapter = entry.Next;
        }
    }
    found.sort_by_key(|adapter| adapter.index);
    found
}

/// # Safety
/// `address` must be null or point to a socket address.
unsafe fn ipv4_of(address: *const SOCKADDR) -> Option<Ipv4Addr> {
    // SAFETY: the caller promises a valid address; its family says its layout.
    unsafe {
        if address.is_null() || (*address).sa_family != AF_INET {
            return None;
        }
        let inet = &*address.cast::<SOCKADDR_IN>();
        Some(Ipv4Addr::from(inet.sin_addr.S_un.S_addr.to_ne_bytes()))
    }
}

fn ipv4_of_inet(row: &MIB_IPFORWARD_ROW2) -> Option<Ipv4Addr> {
    // SAFETY: the family comes first in every variant of the union, and an IPv4 table holds
    // IPv4 addresses.
    let address = unsafe { Ipv4Addr::from(row.NextHop.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()) };
    (!address.is_unspecified()).then_some(address)
}

/// # Safety
/// `text` must be null or a NUL-terminated UTF-16 string.
unsafe fn wide_text(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises a NUL-terminated string.
    unsafe {
        let length = (0..).take_while(|&at| *text.add(at) != 0).count();
        String::from_utf16_lossy(slice::from_raw_parts(text, length))
    }
}

fn default_routes() -> io::Result<Vec<MIB_IPFORWARD_ROW2>> {
    let mut table: *mut MIB_IPFORWARD_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer.
    check(unsafe { GetIpForwardTable2(AF_INET, &mut table) })?;
    // SAFETY: the table holds `NumEntries` rows starting at `Table`, and is freed once after
    // they are copied.
    let rows = unsafe {
        let count = (*table).NumEntries as usize;
        let first = (&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>();
        let rows = slice::from_raw_parts(first, count).to_vec();
        FreeMibTable(table.cast());
        rows
    };
    Ok(rows
        .into_iter()
        .filter(|row| row.DestinationPrefix.PrefixLength == 0)
        .collect())
}

/// Sends on `changes` after every interface, unicast address or route notice. The notices last
/// as long as the process, so their context is leaked on purpose.
///
/// # Errors
/// Returns why Windows refused a notice.
pub fn watch(changes: UnboundedSender<()>) -> io::Result<()> {
    let context: *const c_void = Box::into_raw(Box::new(changes)).cast();
    let mut handles: [HANDLE; 3] = [ptr::null_mut(); 3];
    // SAFETY: `context` stays alive for the whole process, as every callback needs it to.
    unsafe {
        check(NotifyIpInterfaceChange(
            AF_INET,
            Some(interface_changed),
            context,
            false,
            &mut handles[0],
        ))?;
        check(NotifyUnicastIpAddressChange(
            AF_INET,
            Some(address_changed),
            context,
            false,
            &mut handles[1],
        ))?;
        check(NotifyRouteChange2(
            AF_INET,
            Some(route_changed),
            context,
            false,
            &mut handles[2],
        ))?;
    }
    Ok(())
}

/// # Safety
/// `context` must be the sender `watch` leaked.
unsafe fn wake(context: *const c_void) {
    // SAFETY: the caller promises the leaked sender, which is never freed.
    let changes = unsafe { &*context.cast::<UnboundedSender<()>>() };
    let _ = changes.send(());
}

unsafe extern "system" fn interface_changed(
    context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: Windows passes back the context `watch` gave it.
    unsafe { wake(context) };
}

unsafe extern "system" fn address_changed(
    context: *const c_void,
    _row: *const MIB_UNICASTIPADDRESS_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: as in `interface_changed`.
    unsafe { wake(context) };
}

unsafe extern "system" fn route_changed(
    context: *const c_void,
    _row: *const MIB_IPFORWARD_ROW2,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: as in `interface_changed`.
    unsafe { wake(context) };
}
