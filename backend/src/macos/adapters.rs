//! The adapters as macOS lists them, for the agent's adapter rules (v0.2 M3.3): every interface
//! from `getifaddrs`, its type from SystemConfiguration, and the active services' IPv4 state from
//! configd's dynamic store, put together by `crate::macos_adapters`. Each read opens a dynamic
//! store session of its own, on the calling thread, since a session is not `Send`.

use std::{
    collections::BTreeMap,
    ffi::CStr,
    io,
    mem::offset_of,
    net::{IpAddr, Ipv4Addr},
};

use system_configuration::{
    dynamic_store::{SCDynamicStore, SCDynamicStoreBuilder},
    network_configuration::get_interfaces,
};

use super::dns::{dictionary, string, strings};
pub use crate::found::Found as Adapter;
use crate::macos_adapters::{LinkRecord, ServiceRecord, assemble};

const SESSION: &str = "groupn-agent-adapters";
const SETUP_IPV4: &str = "Setup:/Network/Global/IPv4";
const SERVICE_STATE: &str = "State:/Network/Service/[^/]+/IPv4";
const DNS_PORT: u16 = 53;

/// Every interface macOS lists now, with its active service's way out.
///
/// # Errors
/// Returns why the interfaces could not be listed or configd refused a session.
pub fn read_adapters() -> io::Result<Vec<Adapter>> {
    let mut links = links()?;
    let types = interface_types();
    for link in &mut links {
        link.sc_type = types.get(&link.name).cloned();
    }
    let store = session()?;
    Ok(assemble(links, &services(&store)))
}

/// The DNS servers of the active service on `interface`, as configd has them; empty when the
/// interface has no active service or it has none.
///
/// # Errors
/// Returns why configd refused a session.
pub fn dns_of_interface(interface: &str) -> io::Result<Vec<std::net::SocketAddr>> {
    let store = session()?;
    let Some(service) = service_ids(&store)
        .into_iter()
        .find(|(_, state)| state.interface == interface)
        .map(|(id, _)| id)
    else {
        return Ok(Vec::new());
    };
    let addresses = dictionary(&store, &format!("State:/Network/Service/{service}/DNS"))
        .and_then(|dns| strings(&dns, "ServerAddresses"))
        .unwrap_or_default();
    Ok(addresses
        .iter()
        .filter_map(|text| text.split('%').next()?.parse::<IpAddr>().ok())
        .map(|address| std::net::SocketAddr::new(address, DNS_PORT))
        .collect())
}

fn session() -> io::Result<SCDynamicStore> {
    SCDynamicStoreBuilder::new(SESSION)
        .build()
        .ok_or_else(|| io::Error::other("configd refused a dynamic store session"))
}

/// The active services' IPv4 state with their place in the service order.
fn services(store: &SCDynamicStore) -> Vec<ServiceRecord> {
    let order = dictionary(store, SETUP_IPV4)
        .and_then(|setup| strings(&setup, "ServiceOrder"))
        .unwrap_or_default();
    service_ids(store)
        .into_iter()
        .map(|(id, mut state)| {
            state.order = order
                .iter()
                .position(|ordered| *ordered == id)
                .and_then(|at| u32::try_from(at).ok());
            state
        })
        .collect()
}

/// Every active service's id and IPv4 state, its order not filled in.
fn service_ids(store: &SCDynamicStore) -> Vec<(String, ServiceRecord)> {
    let Some(keys) = store.get_keys(SERVICE_STATE) else {
        return Vec::new();
    };
    keys.iter()
        .filter_map(|key| {
            let key = key.to_string();
            let id = key.split('/').nth(3)?.to_owned();
            let state = dictionary(store, &key)?;
            let record = ServiceRecord {
                interface: string(&state, "InterfaceName")?,
                router: string(&state, "Router").and_then(|text| text.parse::<Ipv4Addr>().ok()),
                order: None,
            };
            Some((id, record))
        })
        .collect()
}

/// SystemConfiguration's type of each interface it knows, by BSD name.
fn interface_types() -> BTreeMap<String, String> {
    get_interfaces()
        .iter()
        .filter_map(|interface| {
            let name = interface.bsd_name()?.to_string();
            let kind = interface.interface_type_string()?.to_string();
            Some((name, kind))
        })
        .collect()
}

/// Every interface's flags, link address and IPv4 addresses from `getifaddrs`.
fn links() -> io::Result<Vec<LinkRecord>> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `first` is a valid out-pointer; the list is freed below.
    if unsafe { libc::getifaddrs(&raw mut first) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found: BTreeMap<String, LinkRecord> = BTreeMap::new();
    let mut entry = first;
    while !entry.is_null() {
        // SAFETY: `entry` is a node of the list getifaddrs returned, which is still alive.
        let ifaddr = unsafe { &*entry };
        entry = ifaddr.ifa_next;
        if ifaddr.ifa_name.is_null() {
            continue;
        }
        // SAFETY: the name is NUL-terminated.
        let name = unsafe { CStr::from_ptr(ifaddr.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let flags = ifaddr.ifa_flags;
        let link = found.entry(name.clone()).or_insert_with(|| LinkRecord {
            index: 0,
            name,
            mac: None,
            loopback: flags & libc::IFF_LOOPBACK as u32 != 0,
            up: flags & libc::IFF_UP as u32 != 0 && flags & libc::IFF_RUNNING as u32 != 0,
            ipv4: Vec::new(),
            sc_type: None,
        });
        if ifaddr.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: a non-null `ifa_addr` points at a sockaddr of at least its family's size.
        let family = i32::from(unsafe { (*ifaddr.ifa_addr).sa_family });
        if family == libc::AF_INET {
            // SAFETY: an AF_INET address is a sockaddr_in.
            let address = unsafe { &*ifaddr.ifa_addr.cast::<libc::sockaddr_in>() };
            // SAFETY: the netmask is null or a sockaddr of `sa_len` readable bytes.
            let prefix_len = unsafe { prefix_len(ifaddr.ifa_netmask) };
            link.ipv4.push((
                Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)),
                prefix_len,
            ));
        } else if family == libc::AF_LINK {
            // SAFETY: an AF_LINK address is a sockaddr_dl of `sdl_len` bytes.
            let (index, mac) = unsafe { link_address(ifaddr.ifa_addr.cast()) };
            link.index = index;
            link.mac = mac;
        }
    }
    // SAFETY: `first` came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(first) };
    Ok(found.into_values().filter(|link| link.index != 0).collect())
}

/// The prefix length of an IPv4 netmask; 32 without one. macOS may leave the mask's trailing zero
/// bytes out of `sa_len`, so only the bytes inside it are read.
///
/// # Safety
/// `mask` must be null or point at a `sockaddr` whose `sa_len` bytes are readable.
unsafe fn prefix_len(mask: *const libc::sockaddr) -> u8 {
    const START: usize = offset_of!(libc::sockaddr_in, sin_addr);
    if mask.is_null() {
        return 32;
    }
    // SAFETY: the caller's promise: `sa_len` is the first byte of every sockaddr.
    let len = usize::from(unsafe { *mask.cast::<u8>() });
    let mut octets = [0_u8; 4];
    for (at, octet) in octets.iter_mut().enumerate() {
        if START + at < len {
            // SAFETY: the byte lies inside the `sa_len` the caller promises readable.
            *octet = unsafe { *mask.cast::<u8>().add(START + at) };
        }
    }
    u32::from_be_bytes(octets).leading_ones() as u8
}

/// The interface index and the six-byte hardware address, when it has one.
///
/// # Safety
/// `address` must point at a `sockaddr_dl` whose `sdl_len` bytes are readable.
unsafe fn link_address(address: *const libc::sockaddr_dl) -> (u32, Option<[u8; 6]>) {
    // SAFETY: the caller's promise.
    let dl = unsafe { &*address };
    let start = offset_of!(libc::sockaddr_dl, sdl_data) + usize::from(dl.sdl_nlen);
    let mac = (dl.sdl_alen == 6 && start + 6 <= usize::from(dl.sdl_len)).then(|| {
        let mut mac = [0_u8; 6];
        // SAFETY: the six bytes lie inside the `sdl_len` the caller promises readable.
        unsafe {
            std::ptr::copy_nonoverlapping(
                address.cast::<u8>().add(start),
                mac.as_mut_ptr(),
                mac.len(),
            );
        }
        mac
    });
    (u32::from(dl.sdl_index), mac)
}

#[cfg(test)]
mod tests {
    use shared::AdapterKind;

    use super::*;

    #[test]
    fn test_this_machines_adapters_are_read_with_the_loopback_among_them() {
        let adapters = read_adapters().unwrap();

        let lo = adapters
            .iter()
            .find(|adapter| adapter.name == "lo0")
            .expect("lo0 is listed");
        assert_eq!(lo.kind, AdapterKind::Loopback);
        assert!(adapters.iter().all(|adapter| adapter.index > 0));
    }

    #[test]
    fn test_a_netmask_is_read_within_its_length_only() {
        let mask = |bytes: [u8; 16]| {
            // SAFETY: 16 readable bytes, and every length used here is at most that.
            unsafe { prefix_len(bytes.as_ptr().cast()) }
        };
        let full = [16, 2, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let short = [6, 2, 0, 0, 255, 255, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9];

        assert_eq!(mask(full), 24);
        assert_eq!(mask(short), 16);
        // SAFETY: null is allowed.
        assert_eq!(unsafe { prefix_len(std::ptr::null()) }, 32);
    }

    #[test]
    fn test_the_primary_services_interface_has_a_way_out() {
        let store = session().unwrap();
        let Some(primary) = dictionary(&store, "State:/Network/Global/IPv4")
            .and_then(|global| string(&global, "PrimaryInterface"))
        else {
            // A machine with no network: nothing to check.
            return;
        };
        let adapters = read_adapters().unwrap();

        let carrier = adapters
            .iter()
            .find(|adapter| adapter.name == primary)
            .expect("the primary interface is listed");
        assert!(carrier.gateway.is_some(), "{carrier:?}");
        assert!(carrier.up, "{carrier:?}");
    }
}
