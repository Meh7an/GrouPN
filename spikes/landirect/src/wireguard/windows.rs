//! WireGuardNT through the official `wireguard.dll`, one adapter per link under its own name; the
//! address, MTU and routes through `netsh`. No keeper: each adapter goes with this process. The
//! configuration buffer is `backend`'s `wg_config` layout with any number of peers.

use std::{
    ffi::{OsStr, c_void},
    io,
    net::Ipv4Addr,
    ops::Range,
    os::windows::ffi::OsStrExt,
    ptr,
    sync::Arc,
};

use anyhow::{Context, bail};
use libloading::os::windows::{Library, Symbol};
use shared::{Ipv4Network, WgPublicKey};
use socket2::Socket;
use tokio::process::Command;

use super::{Drivers, LinkConfig, PeerConfig, PeerStats};

const INTERFACE_SIZE: usize = 80;
const PEER_SIZE: usize = 136;
const ALLOWED_IP_SIZE: usize = 24;
const INTERFACE_FLAGS: Range<usize> = 0..4;
const INTERFACE_LISTEN_PORT: Range<usize> = 4..6;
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
const HAS_PRIVATE_KEY: u32 = 2;
const HAS_LISTEN_PORT: u32 = 4;
const REPLACE_PEERS: u32 = 8;
const PEER_HAS_PUBLIC_KEY: u32 = 1;
const PEER_HAS_KEEPALIVE: u32 = 4;
const PEER_HAS_ENDPOINT: u32 = 8;
const PEER_REPLACE_ALLOWED_IPS: u32 = 32;
const PEER_UPDATE_ONLY: u32 = 128;
const AF_INET: u16 = 2;
const STATE_UP: i32 = 1;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;
const FILETIME_TO_UNIX_SECS: u64 = 11_644_473_600;
const CONFIG_SIZE: u32 = 8192;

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
    pub name: String,
    api: Arc<Api>,
    handle: *mut c_void,
    index: u32,
}

// SAFETY: the DLL's functions may be called from any thread.
unsafe impl Send for Link {}
// SAFETY: every call through the handle is one the DLL serializes itself.
unsafe impl Sync for Link {}

/// Nothing to keep: Windows forwards nothing unless an interface's forwarding is enabled.
#[derive(Debug)]
pub struct Guard;

/// Creates the adapter, configures its port and peers, sets it up, then sets the address, MTU
/// and routes.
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
    let mut link = Link {
        name: config.name.to_owned(),
        api,
        handle,
        index: 0,
    };
    let configured = match configure(&link, config).await {
        Ok(()) => interface_index(&link.name).await,
        Err(error) => Err(error),
    };
    match configured {
        Ok(index) => {
            link.index = index;
            Ok(link)
        }
        Err(error) => {
            down(&link).await;
            Err(error)
        }
    }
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
        route(link, "add", *network).await?;
    }
    Ok(())
}

/// Closes the adapter, which removes it with its address and routes.
pub async fn down(link: &Link) {
    // SAFETY: `handle` is an open adapter and is not used after this.
    unsafe { (link.api.close)(link.handle) };
}

/// Nothing to prepare: the LAN peers share the hub's adapter, whose subnet route covers them.
///
/// # Errors
/// Never fails; the signature matches the other OSes'.
pub async fn prepare(_direct: &Link, _hub: &Link, _network: Ipv4Network) -> anyhow::Result<()> {
    Ok(())
}

/// Gives the LAN peer `key` the `/32` (WireGuard then prefers it to the hub peer's subnet), or
/// takes it away, so the hub peer carries the address again. Other peers are left as they are.
///
/// # Errors
/// Returns why the driver refused the change.
pub async fn switch(
    direct: &Link,
    _hub: &Link,
    key: &WgPublicKey,
    network: Ipv4Network,
    _source: Ipv4Addr,
    to_direct: bool,
) -> anyhow::Result<()> {
    let allowed = if to_direct { vec![network] } else { Vec::new() };
    let size = INTERFACE_SIZE + PEER_SIZE + ALLOWED_IP_SIZE * allowed.len();
    let mut words = vec![0u64; size.div_ceil(8)];
    // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), words.len() * 8) };
    let (interface, rest) = bytes.split_at_mut(INTERFACE_SIZE);
    interface[INTERFACE_PEERS_COUNT].copy_from_slice(&1u32.to_le_bytes());
    let (peer, slots) = rest.split_at_mut(PEER_SIZE);
    let flags = PEER_HAS_PUBLIC_KEY | PEER_REPLACE_ALLOWED_IPS | PEER_UPDATE_ONLY;
    peer[PEER_FLAGS].copy_from_slice(&flags.to_le_bytes());
    peer[PEER_PUBLIC_KEY].copy_from_slice(key.as_bytes());
    let count = u32::try_from(allowed.len()).unwrap_or(u32::MAX);
    peer[PEER_ALLOWED_IPS_COUNT].copy_from_slice(&count.to_le_bytes());
    write_allowed_ips(slots, &allowed);
    let bytes = as_bytes(&words);
    // SAFETY: the buffer holds `len` bytes, is 8-aligned and outlives the call.
    let done = unsafe {
        (direct.api.set_configuration)(direct.handle, bytes.as_ptr(), u32::try_from(bytes.len())?)
    };
    if done == 0 {
        bail!(
            "updating {network} on {}: {}",
            direct.name,
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

async fn route(link: &Link, verb: &str, network: Ipv4Network) -> anyhow::Result<()> {
    let prefix = network.to_string();
    netsh(&[
        "interface",
        "ipv4",
        verb,
        "route",
        &prefix,
        &link.name,
        "store=active",
    ])
    .await
}

/// Keeps a probe socket on the direct adapter (`IP_UNICAST_IF`).
///
/// # Errors
/// Returns why Windows refused the option.
pub fn bind_probe(link: &Link, socket: &Socket) -> io::Result<()> {
    backend::windows::bind_interface(socket, false, link.index)
}

async fn interface_index(name: &str) -> anyhow::Result<u32> {
    let output = Command::new("netsh")
        .args(["interface", "ipv4", "show", "interfaces"])
        .output()
        .await?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            (words.last() == Some(&name))
                .then(|| words.first()?.parse().ok())
                .flatten()
        })
        .with_context(|| format!("no interface index for {name}"))
}

/// Every peer's counters, read back from the driver.
pub async fn peers(link: &Link) -> Vec<PeerStats> {
    let mut words = vec![0u64; CONFIG_SIZE as usize / 8];
    let mut len = CONFIG_SIZE;
    // SAFETY: the buffer holds `len` bytes and outlives the call.
    let done =
        unsafe { (link.api.get_configuration)(link.handle, words.as_mut_ptr().cast(), &mut len) };
    if done == 0 {
        return Vec::new();
    }
    let bytes = as_bytes(&words);
    let count = u32_at(bytes, INTERFACE_PEERS_COUNT);
    let mut at = INTERFACE_SIZE;
    let mut peers = Vec::new();
    for _ in 0..count {
        let Some(peer) = bytes.get(at..at + PEER_SIZE) else {
            break;
        };
        let mut key = [0u8; 32];
        key.copy_from_slice(&peer[PEER_PUBLIC_KEY]);
        let ticks = u64_at(peer, PEER_HANDSHAKE);
        let handshake_unix = if ticks == 0 {
            0
        } else {
            (ticks / FILETIME_TICKS_PER_SEC).saturating_sub(FILETIME_TO_UNIX_SECS)
        };
        peers.push(PeerStats {
            key: WgPublicKey::from_bytes(key),
            handshake_unix,
            received: u64_at(peer, PEER_RECEIVED),
            sent: u64_at(peer, PEER_SENT),
        });
        let allowed = u32_at(peer, PEER_ALLOWED_IPS_COUNT) as usize;
        at += PEER_SIZE + ALLOWED_IP_SIZE * allowed;
    }
    peers
}

/// Nothing to set up on Windows.
///
/// # Errors
/// Never fails; the signature matches Linux's.
pub async fn guard(_link: &Link) -> anyhow::Result<Guard> {
    Ok(Guard)
}

impl Guard {
    /// Nothing to remove.
    pub async fn remove(self) {}
}

fn configuration(config: &LinkConfig<'_>) -> Vec<u64> {
    let size = INTERFACE_SIZE
        + config
            .peers
            .iter()
            .map(|peer| PEER_SIZE + ALLOWED_IP_SIZE * peer.allowed.len())
            .sum::<usize>();
    let mut words = vec![0u64; size.div_ceil(8)];
    // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), words.len() * 8) };
    let (interface, mut rest) = bytes.split_at_mut(INTERFACE_SIZE);
    let mut flags = HAS_PRIVATE_KEY | REPLACE_PEERS;
    if let Some(port) = config.listen_port {
        flags |= HAS_LISTEN_PORT;
        interface[INTERFACE_LISTEN_PORT].copy_from_slice(&port.to_le_bytes());
    }
    interface[INTERFACE_FLAGS].copy_from_slice(&flags.to_le_bytes());
    interface[INTERFACE_PRIVATE_KEY].copy_from_slice(config.private_key.expose_bytes());
    let count = u32::try_from(config.peers.len()).unwrap_or(u32::MAX);
    interface[INTERFACE_PEERS_COUNT].copy_from_slice(&count.to_le_bytes());
    for peer in config.peers {
        let (slot, after) = rest.split_at_mut(PEER_SIZE + ALLOWED_IP_SIZE * peer.allowed.len());
        write_peer(slot, peer);
        rest = after;
    }
    words
}

fn write_peer(slot: &mut [u8], config: &PeerConfig) {
    let (peer, allowed) = slot.split_at_mut(PEER_SIZE);
    let flags =
        PEER_HAS_PUBLIC_KEY | PEER_HAS_KEEPALIVE | PEER_HAS_ENDPOINT | PEER_REPLACE_ALLOWED_IPS;
    peer[PEER_FLAGS].copy_from_slice(&flags.to_le_bytes());
    peer[PEER_PUBLIC_KEY].copy_from_slice(config.key.as_bytes());
    peer[PEER_KEEPALIVE].copy_from_slice(&config.keepalive.to_le_bytes());
    peer[PEER_ENDPOINT][0..2].copy_from_slice(&AF_INET.to_le_bytes());
    peer[PEER_ENDPOINT][2..4].copy_from_slice(&config.endpoint.port().to_be_bytes());
    peer[PEER_ENDPOINT][4..8].copy_from_slice(&config.endpoint.ip().octets());
    let count = u32::try_from(config.allowed.len()).unwrap_or(u32::MAX);
    peer[PEER_ALLOWED_IPS_COUNT].copy_from_slice(&count.to_le_bytes());
    write_allowed_ips(allowed, &config.allowed);
}

fn write_allowed_ips(bytes: &mut [u8], networks: &[Ipv4Network]) {
    let (slots, _) = bytes.as_chunks_mut::<ALLOWED_IP_SIZE>();
    for (slot, network) in slots.iter_mut().zip(networks) {
        slot[0..4].copy_from_slice(&network.network().octets());
        slot[16..18].copy_from_slice(&AF_INET.to_le_bytes());
        slot[18] = network.prefix_len();
    }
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

fn u32_at(bytes: &[u8], at: Range<usize>) -> u32 {
    bytes
        .get(at)
        .and_then(|slice| slice.try_into().ok())
        .map_or(0, u32::from_le_bytes)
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
