//! OS WireGuard links with the drivers the agent uses: kernel WireGuard on Linux, wireguard-go on
//! a utun on macOS, WireGuardNT on Windows. One link carries the hub (its peer at wgframe's
//! loopback port); a second, with the same key and overlay address, listens on the LAN and holds
//! one peer per LAN device. Which link a device's /32 leaves by is a route.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
};

#[cfg(target_os = "linux")]
pub use linux::{Link, bind_probe, down, guard, peers, prepare, switch, up};
#[cfg(target_os = "macos")]
pub use macos::{Link, bind_probe, down, guard, peers, prepare, switch, up};
use shared::{Ipv4Network, WgPrivateKey, WgPublicKey};
#[cfg(windows)]
pub use windows::{Link, bind_probe, down, guard, peers, prepare, switch, up};

/// One peer of a link.
#[derive(Debug, Clone)]
pub struct PeerConfig {
    pub key: WgPublicKey,
    pub endpoint: SocketAddrV4,
    pub keepalive: u16,
    pub allowed: Vec<Ipv4Network>,
}

/// What one link needs.
#[derive(Debug)]
pub struct LinkConfig<'a> {
    pub name: &'a str,
    pub private_key: &'a WgPrivateKey,
    /// The UDP port to listen on; the OS picks one when `None`.
    pub listen_port: Option<u16>,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    pub peers: &'a [PeerConfig],
    /// Networks routed into the link from the start, beyond the address' own network.
    pub routes: &'a [Ipv4Network],
    pub mtu: u16,
}

impl LinkConfig<'_> {
    /// The routes beyond the one the address' prefix makes.
    pub fn extra_routes(&self) -> impl Iterator<Item = &Ipv4Network> {
        let own = Ipv4Network::new(mask(self.address, self.prefix_len), self.prefix_len).ok();
        self.routes
            .iter()
            .filter(move |network| Some(**network) != own)
    }
}

/// One peer's counters, read back from the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerStats {
    pub key: WgPublicKey,
    pub handshake_unix: u64,
    pub received: u64,
    pub sent: u64,
}

/// Where the OS drivers live, from the command line.
#[derive(Debug, Clone, Default)]
pub struct Drivers {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub wireguard_go: Option<PathBuf>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub dll_dir: Option<PathBuf>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub state_dir: PathBuf,
}

pub fn mask(address: Ipv4Addr, prefix_len: u8) -> Ipv4Addr {
    let bits = u32::from(address);
    let mask = u32::MAX
        .checked_shl(32 - u32::from(prefix_len))
        .unwrap_or(0);
    Ipv4Addr::from(bits & mask)
}

/// Seconds since a Unix time, or `never` for 0.
pub fn age(unix_seconds: u64) -> String {
    if unix_seconds == 0 {
        return "never".to_owned();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    format!("{}s ago", now.saturating_sub(unix_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_keeps_the_network_bits() {
        assert_eq!(
            mask(Ipv4Addr::new(10, 67, 0, 12), 24),
            Ipv4Addr::new(10, 67, 0, 0)
        );
        assert_eq!(
            mask(Ipv4Addr::new(10, 67, 0, 12), 32),
            Ipv4Addr::new(10, 67, 0, 12)
        );
    }
}
