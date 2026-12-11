//! `getifaddrs`: every interface's flags, IPv4 addresses and link-layer address.

use std::{collections::BTreeMap, ffi::CStr, io, net::Ipv4Addr, ptr};

#[derive(Debug, Default)]
pub struct Interface {
    pub index: u32,
    pub flags: u32,
    pub ipv4: Vec<Ipv4Addr>,
    pub mac: Option<[u8; 6]>,
}

impl Interface {
    pub fn up(&self) -> bool {
        let wanted = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        self.flags & wanted == wanted
    }

    #[cfg(target_os = "macos")]
    pub fn has(&self, flag: libc::c_int) -> bool {
        self.flags & flag as u32 != 0
    }

    /// The MAC as text, or the name when the interface has none (a TUN, the loopback).
    pub fn id(&self, name: &str) -> String {
        match self.mac {
            Some(mac) => mac
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(":"),
            None => format!("name:{name}"),
        }
    }
}

/// Every interface by name.
pub fn interfaces() -> io::Result<BTreeMap<String, Interface>> {
    let mut first: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: `first` is a valid out pointer.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found: BTreeMap<String, Interface> = BTreeMap::new();
    let mut entry = first;
    while !entry.is_null() {
        // SAFETY: `getifaddrs` made a list whose entries and names stay valid until it is freed.
        let (name, flags, address) = unsafe {
            let entry_ref = &*entry;
            entry = entry_ref.ifa_next;
            (
                CStr::from_ptr(entry_ref.ifa_name)
                    .to_string_lossy()
                    .into_owned(),
                entry_ref.ifa_flags,
                entry_ref.ifa_addr,
            )
        };
        let interface = found.entry(name).or_default();
        interface.flags = flags;
        if address.is_null() {
            continue;
        }
        // SAFETY: a non-null address starts with its family, and the family says its layout.
        unsafe {
            match i32::from((*address).sa_family) {
                libc::AF_INET => {
                    let inet = &*address.cast::<libc::sockaddr_in>();
                    interface
                        .ipv4
                        .push(Ipv4Addr::from(u32::from_be(inet.sin_addr.s_addr)));
                }
                family => {
                    if let Some(mac) = link_address(family, address) {
                        interface.mac = Some(mac);
                    }
                }
            }
        }
    }
    // SAFETY: the list came from `getifaddrs` and is freed once.
    unsafe { libc::freeifaddrs(first) };
    for (name, interface) in &mut found {
        let name = std::ffi::CString::new(name.as_str()).map_err(io::Error::other)?;
        // SAFETY: `name` is a NUL-terminated string.
        interface.index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        interface.mac = interface
            .mac
            .filter(|mac| mac.iter().any(|&byte| byte != 0));
    }
    Ok(found)
}

/// # Safety
/// `address` must point to a socket address of `family`.
#[cfg(target_os = "linux")]
unsafe fn link_address(family: i32, address: *const libc::sockaddr) -> Option<[u8; 6]> {
    if family != libc::AF_PACKET {
        return None;
    }
    // SAFETY: the caller promises an `AF_PACKET` address.
    let link = unsafe { &*address.cast::<libc::sockaddr_ll>() };
    (link.sll_halen == 6).then(|| {
        let mut mac = [0; 6];
        mac.copy_from_slice(&link.sll_addr[..6]);
        mac
    })
}

/// # Safety
/// `address` must point to a socket address of `family`.
#[cfg(target_os = "macos")]
unsafe fn link_address(family: i32, address: *const libc::sockaddr) -> Option<[u8; 6]> {
    if family != libc::AF_LINK {
        return None;
    }
    // SAFETY: the caller promises an `AF_LINK` address; its data runs past the struct's array
    // for long names, up to `sdl_len`, so it is read through a pointer.
    unsafe {
        let link = &*address.cast::<libc::sockaddr_dl>();
        let name_len = usize::from(link.sdl_nlen);
        let header = std::mem::offset_of!(libc::sockaddr_dl, sdl_data);
        if link.sdl_alen != 6 || header + name_len + 6 > usize::from(link.sdl_len) {
            return None;
        }
        let data = (&raw const link.sdl_data).cast::<u8>().add(name_len);
        let mut mac = [0; 6];
        mac.copy_from_slice(std::slice::from_raw_parts(data, 6));
        Some(mac)
    }
}

/// A thread that sends on `changes` whenever `socket` has a message; the message itself is not
/// read further, since the table is read again anyway.
pub fn wake_on(socket: libc::c_int, changes: tokio::sync::mpsc::UnboundedSender<()>) {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        loop {
            // SAFETY: the buffer is valid for its length.
            let read = unsafe { libc::recv(socket, buffer.as_mut_ptr().cast(), buffer.len(), 0) };
            if read < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                tracing::warn!(error = %io::Error::last_os_error(), "the change socket failed");
                return;
            }
            if changes.send(()).is_err() {
                return;
            }
        }
    });
}
