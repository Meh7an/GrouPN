//! One OS WireGuard link per hub, with the link's name and wgframe's port as parameters, which
//! `backend` hard-codes (`groupn`, 51821). Each OS keeps the driver the agent uses: kernel
//! WireGuard on Linux, wireguard-go on a utun on macOS, WireGuardNT on Windows.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::{net::Ipv4Addr, path::PathBuf};

#[cfg(target_os = "linux")]
pub use linux::{Link, down, stats, up};
#[cfg(target_os = "macos")]
pub use macos::{Link, down, stats, up};
use shared::{Ipv4Network, WgPrivateKey, WgPublicKey};
#[cfg(windows)]
pub use windows::{Link, down, stats, up};

/// Seconds between keepalives, as the agent sets them.
pub const KEEPALIVE_SECS: u16 = 25;

/// What one hub's link needs.
#[derive(Debug)]
pub struct LinkConfig<'a> {
    pub name: &'a str,
    pub private_key: &'a WgPrivateKey,
    pub hub_key: &'a WgPublicKey,
    pub frame_port: u16,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    /// The hub peer's allowed IPs; every one but the address' own network gets a route.
    pub allowed: &'a [Ipv4Network],
    pub mtu: u16,
}

impl LinkConfig<'_> {
    /// The networks the link routes beyond the one its address' prefix makes.
    pub fn extra_routes(&self) -> impl Iterator<Item = &Ipv4Network> {
        let own = Ipv4Network::new(mask(self.address, self.prefix_len), self.prefix_len).ok();
        self.allowed
            .iter()
            .filter(move |network| Some(**network) != own)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_keeps_the_network_bits() {
        assert_eq!(
            mask(Ipv4Addr::new(10, 67, 0, 12), 24),
            Ipv4Addr::new(10, 67, 0, 0)
        );
        assert_eq!(mask(Ipv4Addr::new(10, 67, 0, 12), 0), Ipv4Addr::UNSPECIFIED);
        assert_eq!(
            mask(Ipv4Addr::new(10, 67, 0, 12), 32),
            Ipv4Addr::new(10, 67, 0, 12)
        );
    }
}
