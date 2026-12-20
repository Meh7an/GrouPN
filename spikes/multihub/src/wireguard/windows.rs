//! WireGuardNT through the official `wireguard.dll`, one adapter per hub under its own name; the
//! address, MTU and routes through `netsh`. No keeper: each adapter goes with this process. The
//! configuration buffer is `backend`'s `wg_config` layout with the port and allowed IPs given.

use std::{
    ffi::{OsStr, c_void},
    net::Ipv4Addr,
    ops::Range,
    os::windows::ffi::OsStrExt,
    ptr,
    sync::Arc,
};

use anyhow::{Context, bail};
use libloading::os::windows::{Library, Symbol};
use shared::Ipv4Network;
use tokio::process::Command;

use super::{Drivers, KEEPALIVE_SECS, LinkConfig};

const INTERFACE_SIZE: usize = 80;
const PEER_SIZE: usize = 136;
const ALLOWED_IP_SIZE: usize = 24;
const INTERFACE_FLAGS: Range<usize> = 0..4;
const INTERFACE_PRIVATE_KEY: Range<usize> = 6..38;
const INTERFACE_PEERS_COUNT: Range<usize> = 72..76;
const PEER_FLAGS: Range<usize> = 0..4;
const PEER_PUBLIC_KEY: Range<usize> = 8..40;
const PEER_KEEPALIVE: Range<usize> = 72..74;
const PEER_ENDPOINT: Range<usize> = 76..104;
const PEER_SENT: Range<usize> = 104..112;
const PEER_RECEIVED: Range<usize> = 112..120;
const PEER_HANDSHAKE: Range<usize> = 120..128;
const PEER_ALLOWED_IPS_COUNT: Range<usize> = 128..132;
const HAS_PUBLIC_KEY: u32 = 1;
const HAS_PRIVATE_KEY: u32 = 2;
const HAS_KEEPALIVE: u32 = 4;
const HAS_ENDPOINT: u32 = 8;
const REPLACE_PEERS: u32 = 8;
const REPLACE_ALLOWED_IPS: u32 = 32;
const AF_INET: u16 = 2;
const STATE_UP: i32 = 1;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;
const FILETIME_TO_UNIX_SECS: u64 = 11_644_473_600;
const CONFIG_SIZE: u32 = 4096;

type Create = unsafe extern "system" fn(*const u16, *const u16, *const c_void) -> *mut c_void;
type Close = unsafe extern "system" fn(*mut c_void);
type SetConfiguration = unsafe extern "system" fn(*mut c_void, *const u8, u32) -> i32;
type GetConfiguration = unsafe extern "system" fn(*mut c_void, *mut u8, *mut u32) -> i32;
type SetState = unsafe extern "system" fn(*mut c_void, i32) -> i32;

#[derive(Debug)]
struct Api {
    create: Symbol<Create>,
    close: Symbol<Close>,
    set_configuration: Symbol<SetConfiguration>,
    get_configuration: Symbol<GetConfiguration>,
    set_state: Symbol<SetState>,
    _library: Library,
}

/// An adapter this process created; [`down`] closes it, which removes it.
#[derive(Debug)]
pub struct Link {
    api: Arc<Api>,
    handle: *mut c_void,
    name: String,
}

// SAFETY: the DLL's functions may be called from any thread.
unsafe impl Send for Link {}
// SAFETY: every call through the handle is one the DLL serializes itself.
unsafe impl Sync for Link {}

/// Creates the adapter, configures the hub as its peer at wgframe's port, sets it up, then sets
/// the address, MTU and routes.
///
/// # Errors
/// Returns the step that failed; the adapter is closed then.
pub async fn up(config: &LinkConfig<'_>, drivers: &Drivers) -> anyhow::Result<Link> {
    let dll = drivers
        .dll_dir
        .clone()
        .context("Windows needs --dll-dir")?
        .join("wireguard.dll");
    let api = Arc::new(load(&dll)?);
    let name = wide(config.name);
    // SAFETY: both strings are NUL-terminated and outlive the call; a null GUID asks for a
    // random one.
    let handle = unsafe { (api.create)(name.as_ptr(), name.as_ptr(), ptr::null()) };
    if handle.is_null() {
        bail!(
            "creating adapter {}: {}",
            config.name,
            std::io::Error::last_os_error()
        );
    }
    let link = Link {
        api,
        handle,
        name: config.name.to_owned(),
    };
    if let Err(error) = configure(&link, config).await {
        down(&link).await;
        return Err(error);
    }
    Ok(link)
}

fn load(path: &std::path::Path) -> anyhow::Result<Api> {
    // SAFETY: wireguard.dll is the official WireGuardNT library; loading it runs its DllMain,
    // which only sets up its own state.
    let library = unsafe { Library::new(path) }.with_context(|| format!("{}", path.display()))?;
    // SAFETY: each symbol has the signature `wireguard.h` declares for it.
    unsafe {
        Ok(Api {
            create: library.get(b"WireGuardCreateAdapter\0")?,
            close: library.get(b"WireGuardCloseAdapter\0")?,
            set_configuration: library.get(b"WireGuardSetConfiguration\0")?,
            get_configuration: library.get(b"WireGuardGetConfiguration\0")?,
            set_state: library.get(b"WireGuardSetAdapterState\0")?,
            _library: library,
        })
    }
}

async fn configure(link: &Link, config: &LinkConfig<'_>) -> anyhow::Result<()> {
    let buffer = configuration(config);
    let bytes = as_bytes(&buffer);
    // SAFETY: the buffer holds `len` bytes, is 8-aligned and outlives the call.
    let done = unsafe {
        (link.api.set_configuration)(link.handle, bytes.as_ptr(), u32::try_from(bytes.len())?)
    };
    if done == 0 {
        bail!(
            "configuring {}: {}",
            link.name,
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: `handle` is an open adapter.
    if unsafe { (link.api.set_state)(link.handle, STATE_UP) } == 0 {
        bail!(
            "setting {} up: {}",
            link.name,
            std::io::Error::last_os_error()
        );
    }
    let mask = netmask(config.prefix_len);
    let address = config.address.to_string();
    let name = format!("name={}", link.name);
    netsh(&[
        "interface",
        "ipv4",
        "set",
        "address",
        &name,
        "static",
        &address,
        &mask,
    ])
    .await?;
    let mtu = format!("mtu={}", config.mtu);
    netsh(&[
        "interface",
        "ipv4",
        "set",
        "subinterface",
        &link.name,
        &mtu,
        "store=active",
    ])
    .await?;
    for network in config.extra_routes() {
        let prefix = network.to_string();
        netsh(&[
            "interface",
            "ipv4",
            "add",
            "route",
            &prefix,
            &link.name,
            "store=active",
        ])
        .await?;
    }
    Ok(())
}

/// Closes the adapter, which removes it with its address and routes.
pub async fn down(link: &Link) {
    // SAFETY: `handle` is an open adapter and is not used after this.
    unsafe { (link.api.close)(link.handle) };
}

/// The hub peer's latest handshake and counters, read back from the driver.
pub async fn stats(link: &Link) -> String {
    let mut words = vec![0u64; CONFIG_SIZE as usize / 8];
    let mut len = CONFIG_SIZE;
    // SAFETY: the buffer holds `len` bytes and outlives the call.
    let done =
        unsafe { (link.api.get_configuration)(link.handle, words.as_mut_ptr().cast(), &mut len) };
    if done == 0 {
        return "reading the configuration failed".to_owned();
    }
    let bytes = as_bytes(&words);
    let peer = &bytes[INTERFACE_SIZE..INTERFACE_SIZE + PEER_SIZE];
    let ticks = u64_at(peer, PEER_HANDSHAKE);
    let age = if ticks == 0 {
        "never".to_owned()
    } else {
        let unix = (ticks / FILETIME_TICKS_PER_SEC).saturating_sub(FILETIME_TO_UNIX_SECS);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        format!("{}s ago", now.saturating_sub(unix))
    };
    format!(
        "hs {age} rx {} tx {}",
        u64_at(peer, PEER_RECEIVED),
        u64_at(peer, PEER_SENT)
    )
}

fn configuration(config: &LinkConfig<'_>) -> Vec<u64> {
    let size = INTERFACE_SIZE + PEER_SIZE + ALLOWED_IP_SIZE * config.allowed.len();
    let mut words = vec![0u64; size.div_ceil(8)];
    // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), words.len() * 8) };
    let (interface, rest) = bytes.split_at_mut(INTERFACE_SIZE);
    let (peer, rest) = rest.split_at_mut(PEER_SIZE);
    interface[INTERFACE_FLAGS].copy_from_slice(&(HAS_PRIVATE_KEY | REPLACE_PEERS).to_le_bytes());
    interface[INTERFACE_PRIVATE_KEY].copy_from_slice(config.private_key.expose_bytes());
    interface[INTERFACE_PEERS_COUNT].copy_from_slice(&1u32.to_le_bytes());
    let flags = HAS_PUBLIC_KEY | HAS_KEEPALIVE | HAS_ENDPOINT | REPLACE_ALLOWED_IPS;
    peer[PEER_FLAGS].copy_from_slice(&flags.to_le_bytes());
    peer[PEER_PUBLIC_KEY].copy_from_slice(config.hub_key.as_bytes());
    peer[PEER_KEEPALIVE].copy_from_slice(&KEEPALIVE_SECS.to_le_bytes());
    peer[PEER_ENDPOINT][0..2].copy_from_slice(&AF_INET.to_le_bytes());
    peer[PEER_ENDPOINT][2..4].copy_from_slice(&config.frame_port.to_be_bytes());
    peer[PEER_ENDPOINT][4..8].copy_from_slice(&Ipv4Addr::LOCALHOST.octets());
    let count = u32::try_from(config.allowed.len()).unwrap_or(u32::MAX);
    peer[PEER_ALLOWED_IPS_COUNT].copy_from_slice(&count.to_le_bytes());
    let (slots, _) = rest.as_chunks_mut::<ALLOWED_IP_SIZE>();
    for (slot, network) in slots.iter_mut().zip(config.allowed) {
        write_allowed_ip(slot, network);
    }
    words
}

fn write_allowed_ip(slot: &mut [u8], network: &Ipv4Network) {
    slot[0..4].copy_from_slice(&network.network().octets());
    slot[16..18].copy_from_slice(&AF_INET.to_le_bytes());
    slot[18] = network.prefix_len();
}

fn as_bytes(words: &[u64]) -> &[u8] {
    // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), words.len() * 8) }
}

fn u64_at(bytes: &[u8], at: Range<usize>) -> u64 {
    bytes
        .get(at)
        .and_then(|slice| slice.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

fn netmask(prefix_len: u8) -> String {
    let bits = u32::MAX
        .checked_shl(32 - u32::from(prefix_len))
        .unwrap_or(0);
    Ipv4Addr::from(bits).to_string()
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain([0]).collect()
}

async fn netsh(args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new("netsh").args(args).output().await?;
    if !output.status.success() {
        bail!(
            "netsh {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stdout).trim()
        );
    }
    Ok(())
}
