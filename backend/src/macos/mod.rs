//! macOS (M2.5): WireGuard through wireguard-go on a utun the agent opens, the router's utun with
//! its routes and split DNS, and the read-only system checks.

mod adapters;
pub mod direct;
mod dns;
mod notices;
mod owners;
mod platform;
mod probe;
mod sys;
mod wireguard;

pub use adapters::{Adapter, read_adapters};
pub use direct::is_direct_link;
pub use notices::listen as route_notices;
pub use platform::{Settings, TunDevice, TunPlatform};
pub use probe::MacProbe;
pub use wireguard::{Error, Settings as WireGuardSettings, Stats, WireGuard};
