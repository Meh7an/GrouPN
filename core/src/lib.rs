//! The method's logic with no I/O: everything gen.py generates, byte for byte, plus the keys,
//! the CDN certificate, the routing rules (decision 9) and the node transport's config.
//!
//! [`Deployment`] renders gen.py's whole `out/` tree from the server settings, the peer list and
//! `state.json`; [`client_files`] renders one device's bundle with its routing rules on top.
//! [`Deployment::hub_files`] renders the hub's own server config, which replaces sing-box's, and
//! [`Deployment::hub_server_files`] the whole `server/` set of a hub that runs it.

mod cert;
mod client;
mod deployment;
mod error;
mod file;
mod hub;
mod keygen;
mod router;
mod rules;
mod scripts;
mod server;
mod sing_box;
mod transport;
mod wireguard;

pub use cert::{CDN_CERT_MONTHS, cdn_certificate};
pub use client::{client_files, sing_box_profile};
pub use deployment::{Deployment, OverlayRoutes, overlay_routes};
pub use error::Error;
pub use file::{FileMode, GeneratedFile};
pub use hub::{HUB_CONF, HUB_UNIT};
pub use keygen::{
    cdn_path, clamp_private_key, device_key, ensure_keys, reality_keypair, short_id, vless_uuid,
    wg_keypair, x25519_public_key,
};
pub use router::{
    Mode, PlanEntry, PlanMatch, Policy, ROUTER_FAKE_IP_RANGE, Route, RouterInput, RouterPlan,
    ServicePin, TunnelState, WhenDown, is_private,
};
pub use rules::{AppMatcher, Matcher, Verdict, active_app_rules, most_specific_first};
pub use transport::{CdnExit, RealityExit, RealityServer, TransportConfig};
