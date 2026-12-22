//! The method's fixed values, frozen with the hub's wire format (ROADMAP.md, "The method").
//!
//! Every generated config depends on them, so changing one changes the method. A hub's overlay
//! network is its own since v0.3 ([`crate::Overlay`]).

/// The hub's WireGuard port, open on the server's loopback only (gen.py's `WG_PORT`).
pub const WG_PORT: u16 = 51820;

/// The server wgframe's TCP port, on loopback (gen.py's `FRAME_PORT`).
pub const FRAME_PORT: u16 = 7001;

/// The node's local wgframe UDP port, the endpoint of its WireGuard peer (`LOCAL_FRAME_UDP`).
pub const LOCAL_FRAME_UDP_PORT: u16 = 51821;

/// The node's local sing-box TCP port that wgframe dials, the `frame-in` inbound
/// (`LOCAL_SB_TCP`).
pub const LOCAL_SING_BOX_TCP_PORT: u16 = 7000;

/// The public REALITY port of every 0.2.x hub, and of a v0.3 hub unless 443 is taken on its
/// host (v0.3 M1.2).
pub const REALITY_PORT: u16 = 443;
