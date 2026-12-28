//! Finding WireGuard's interface by the overlay address it holds, on the OSes where the agent
//! has no other way to ask which utun or link that is.

use std::{ffi::CStr, net::Ipv4Addr};

#[cfg(target_os = "linux")]
use ::backend::linux::is_direct_link;
#[cfg(target_os = "macos")]
use ::backend::macos::is_direct_link;

use crate::parts::OverlayInterface;

/// On an iPhone the direct links have no interface of their own.
#[cfg(target_os = "ios")]
fn is_direct_link(_name: &str) -> bool {
    false
}

/// The interface that holds `address`, as its name and index; `None` when no interface has it.
/// A LAN direct link holds its hub link's address too and is passed over.
pub fn holding(address: Ipv4Addr) -> Option<OverlayInterface> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: on success `list` is the head of a list that getifaddrs allocated and that stays
    // valid until freeifaddrs.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return None;
    }
    let mut found = None;
    let mut cursor = list;
    while !cursor.is_null() {
        // SAFETY: `cursor` is a node of the list above, not yet freed.
        let entry = unsafe { &*cursor };
        if has_address(entry, address)
            && let Some(interface) = named(entry)
            && !is_direct_link(&interface.name)
        {
            found = Some(interface);
            break;
        }
        cursor = entry.ifa_next;
    }
    // SAFETY: `list` came from getifaddrs and nothing borrowed from it is used any more.
    unsafe { libc::freeifaddrs(list) };
    found
}

fn has_address(entry: &libc::ifaddrs, address: Ipv4Addr) -> bool {
    if entry.ifa_addr.is_null() {
        return false;
    }
    // SAFETY: a non-null `ifa_addr` points to a socket address whose family field is readable.
    let family = unsafe { (*entry.ifa_addr).sa_family };
    if i32::from(family) != libc::AF_INET {
        return false;
    }
    // SAFETY: the family says this is a `sockaddr_in`.
    let held = unsafe {
        (*entry.ifa_addr.cast::<libc::sockaddr_in>())
            .sin_addr
            .s_addr
    };
    Ipv4Addr::from(u32::from_be(held)) == address
}

fn named(entry: &libc::ifaddrs) -> Option<OverlayInterface> {
    // SAFETY: `ifa_name` is a NUL-terminated name owned by the list.
    let name = unsafe { CStr::from_ptr(entry.ifa_name) };
    // SAFETY: `name` is a valid C string.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    (index != 0).then(|| OverlayInterface {
        index,
        name: name.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_holding_finds_loopback_by_its_address() {
        let interface = holding(Ipv4Addr::LOCALHOST).expect("loopback holds 127.0.0.1");

        assert_ne!(interface.index, 0);
        assert!(interface.name.starts_with("lo"), "{}", interface.name);
    }

    #[test]
    fn test_holding_an_address_no_interface_has_is_none() {
        assert_eq!(holding(Ipv4Addr::new(192, 0, 2, 77)), None);
    }
}
