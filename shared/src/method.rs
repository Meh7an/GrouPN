//! The method's fixed values, frozen with the hub's wire format (ROADMAP.md, "The method").
//!
//! Every generated config depends on them, so changing one changes the method.

use std::net::Ipv4Addr;

use crate::net::Ipv4Network;

/// The first three octets of the overlay network `10.66.0.0/24` (gen.py's `LAN`).
pub const OVERLAY_PREFIX: [u8; 3] = [10, 66, 0];

/// The overlay network's prefix length.
pub const OVERLAY_PREFIX_LEN: u8 = 24;

/// The hub's own overlay address.
pub const SERVER_OVERLAY_ADDRESS: Ipv4Addr = overlay_address(1);

/// The hub's WireGuard port, open on the server's loopback only (gen.py's `WG_PORT`).
pub const WG_PORT: u16 = 51820;

/// The server wgframe's TCP port, on loopback (gen.py's `FRAME_PORT`).
pub const FRAME_PORT: u16 = 7001;

/// The node's local wgframe UDP port, the endpoint of its WireGuard peer (`LOCAL_FRAME_UDP`).
pub const LOCAL_FRAME_UDP_PORT: u16 = 51821;

/// The node's local sing-box TCP port that wgframe dials, the `frame-in` inbound
/// (`LOCAL_SB_TCP`).
pub const LOCAL_SING_BOX_TCP_PORT: u16 = 7000;

/// The server's public REALITY port.
pub const REALITY_PORT: u16 = 443;

/// Returns the overlay address `10.66.0.<host>`.
pub const fn overlay_address(host: u8) -> Ipv4Addr {
    let [a, b, c] = OVERLAY_PREFIX;
    Ipv4Addr::new(a, b, c, host)
}

/// Returns the overlay network, `10.66.0.0/24`.
pub fn overlay_network() -> Ipv4Network {
    Ipv4Network::from_canonical_parts(overlay_address(0), OVERLAY_PREFIX_LEN)
}

/// Whether `address` lies in the overlay network.
pub fn is_overlay_address(address: Ipv4Addr) -> bool {
    address.octets()[..3] == OVERLAY_PREFIX
}
