//! Windows: wg0 through WireGuardNT, the router's TUN through wintun, and the system checks.

mod network;
mod platform;
mod probe;
mod registry;
mod service;
mod sys;
mod wireguard;

pub use platform::{Settings, TunDevice, TunPlatform};
pub use probe::WindowsProbe;
pub use wireguard::{Error, Stats, WireGuard};
