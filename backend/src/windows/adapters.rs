//! The adapters as Windows lists them, for the agent's adapter rules (v0.2 M3.3): each IPv4
//! adapter from `GetAdaptersAddresses` and the IPv4 route table's defaults, put together by
//! `crate::windows_adapters`.

use std::{
    ffi::CStr,
    io,
    net::{IpAddr, Ipv4Addr},
    slice,
};

use windows_sys::{
    Win32::{
        NetworkManagement::{
            IpHelper::{
                GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                IP_ADAPTER_ADDRESSES_LH,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::AF_INET,
    },
    core::{PCSTR, PCWSTR},
};

use super::{network, sys::address};
pub use crate::found::Found as Adapter;
use crate::windows_adapters::{AdapterRecord, DefaultRecord, assemble};

/// Every IPv4 adapter Windows lists now, with its default route.
///
/// # Errors
/// Returns why a list could not be read.
pub fn read_adapters() -> io::Result<Vec<Adapter>> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let buffer = network::adapter_addresses(AF_INET, flags)?;
    // SAFETY: the buffer holds the linked list the call wrote, whose links stay inside it.
    let adapters = unsafe { records(buffer.as_ptr().cast()) };
    Ok(assemble(adapters, &defaults()?))
}

fn defaults() -> io::Result<Vec<DefaultRecord>> {
    let mut found = Vec::new();
    for row in network::routes(AF_INET)? {
        if row.DestinationPrefix.PrefixLength != 0 {
            continue;
        }
        // An interface that just went away is not a reason to give up on the others. Windows
        // keeps a disconnected adapter's default route; its interface's `Connected`, which the
        // interface notice reports, says the route goes nowhere, sooner than `OperStatus` does.
        let Ok(interface) = network::interface(row.InterfaceLuid, AF_INET) else {
            continue;
        };
        if !interface.Connected {
            continue;
        }
        let gateway = match address(&row.NextHop) {
            Some(IpAddr::V4(hop)) if !hop.is_unspecified() => Some(hop),
            _ => None,
        };
        found.push(DefaultRecord {
            index: row.InterfaceIndex,
            gateway,
            metric: row.Metric.saturating_add(interface.Metric),
        });
    }
    Ok(found)
}

/// # Safety
/// `adapter` must point to a list as `GetAdaptersAddresses` writes it.
unsafe fn records(mut adapter: *const IP_ADAPTER_ADDRESSES_LH) -> Vec<AdapterRecord> {
    let mut list = Vec::new();
    while !adapter.is_null() {
        // SAFETY: the caller promises a valid list, whose strings and addresses are valid too.
        unsafe {
            let entry = &*adapter;
            let mut ipv4: Vec<(Ipv4Addr, u8)> = Vec::new();
            let mut unicast = entry.FirstUnicastAddress;
            while !unicast.is_null() {
                if let Some(IpAddr::V4(ip)) = network::socket_ip(&(*unicast).Address) {
                    ipv4.push((ip, (*unicast).OnLinkPrefixLength));
                }
                unicast = (*unicast).Next;
            }
            list.push(AdapterRecord {
                index: entry.Anonymous1.Anonymous.IfIndex,
                guid: narrow(entry.AdapterName),
                alias: wide(entry.FriendlyName),
                description: wide(entry.Description),
                if_type: entry.IfType,
                up: entry.OperStatus == IfOperStatusUp,
                ipv4,
            });
            adapter = entry.Next;
        }
    }
    list
}

/// # Safety
/// `text` must be null or a NUL-terminated string.
unsafe fn narrow(text: PCSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(text.cast()) }
        .to_string_lossy()
        .into_owned()
}

/// # Safety
/// `text` must be null or a NUL-terminated UTF-16 string.
pub(super) unsafe fn wide(text: PCWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise: the units up to the NUL are readable.
    unsafe {
        let len = (0..).take_while(|&at| *text.add(at) != 0).count();
        String::from_utf16_lossy(slice::from_raw_parts(text, len))
    }
}
