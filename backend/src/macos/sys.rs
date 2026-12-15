//! The small macOS calls the backend shares: running a system tool, the interfaces' IPv4
//! addresses, interface indexes, and a process's executable.

use std::{
    ffi::{CStr, CString},
    io,
    net::Ipv4Addr,
    path::PathBuf,
    process::Command,
};

/// Runs `program` and returns what it printed.
///
/// # Errors
/// Returns why it could not start, or what it printed when it failed.
pub fn run(program: &str, args: &[&str]) -> io::Result<String> {
    let output = Command::new(program).args(args).output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(io::Error::other(format!(
        "{program} {}: {}{}",
        args.join(" "),
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// Every interface's IPv4 addresses, as (interface, address).
///
/// # Errors
/// Returns why the system would not list them.
pub fn ipv4_addresses() -> io::Result<Vec<(String, Ipv4Addr)>> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `first` is a valid out-pointer; the list is freed below.
    if unsafe { libc::getifaddrs(&raw mut first) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found = Vec::new();
    let mut entry = first;
    while !entry.is_null() {
        // SAFETY: `entry` is a node of the list getifaddrs returned, which is still alive.
        let ifaddr = unsafe { &*entry };
        entry = ifaddr.ifa_next;
        if ifaddr.ifa_addr.is_null() || ifaddr.ifa_name.is_null() {
            continue;
        }
        // SAFETY: a non-null `ifa_addr` points at a sockaddr of at least its family's size.
        let family = unsafe { (*ifaddr.ifa_addr).sa_family };
        if i32::from(family) != libc::AF_INET {
            continue;
        }
        // SAFETY: an AF_INET address is a sockaddr_in; the name is NUL-terminated.
        let (address, name) = unsafe {
            let address = &*ifaddr.ifa_addr.cast::<libc::sockaddr_in>();
            (address.sin_addr.s_addr, CStr::from_ptr(ifaddr.ifa_name))
        };
        found.push((
            name.to_string_lossy().into_owned(),
            Ipv4Addr::from(u32::from_be(address)),
        ));
    }
    // SAFETY: `first` came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(first) };
    Ok(found)
}

/// The index of the interface `name`.
///
/// # Errors
/// Returns why the system does not know it.
pub fn interface_index(name: &str) -> io::Result<u32> {
    let name = CString::new(name).map_err(io::Error::other)?;
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    match unsafe { libc::if_nametoindex(name.as_ptr()) } {
        0 => Err(io::Error::last_os_error()),
        index => Ok(index),
    }
}

/// The name of the interface with `index`.
///
/// # Errors
/// Returns why the system does not know it.
pub fn interface_name(index: std::num::NonZeroU32) -> io::Result<String> {
    let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
    // SAFETY: `name` has room for IF_NAMESIZE bytes, as the call requires.
    let found = unsafe { libc::if_indextoname(index.get(), name.as_mut_ptr()) };
    if found.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success the call wrote a NUL-terminated name into `name`.
    Ok(unsafe { CStr::from_ptr(name.as_ptr()) }
        .to_string_lossy()
        .into_owned())
}

/// The executable process `pid` runs; `None` when there is no such process.
pub fn executable(pid: u32) -> Option<PathBuf> {
    let pid = i32::try_from(pid).ok()?;
    let mut buffer = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer` is writable for `size` bytes.
    let written = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), size) };
    let written = usize::try_from(written)
        .ok()
        .filter(|written| *written > 0)?;
    buffer.truncate(written);
    String::from_utf8(buffer).ok().map(PathBuf::from)
}

/// Sends `signal` to process `pid`.
///
/// # Errors
/// Returns why it could not be sent; ESRCH when the process is gone.
pub fn signal(pid: u32, signal: i32) -> io::Result<()> {
    let pid = i32::try_from(pid).map_err(io::Error::other)?;
    // SAFETY: kill has no memory effects.
    if unsafe { libc::kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
