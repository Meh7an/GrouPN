//! Linux: wg0 as a kernel WireGuard link over netlink, the router's TUN through tun-rs with routes
//! over netlink and DNS through systemd-resolved, and the system checks.

mod netlink;
mod platform;
mod probe;
mod systemd;
mod wireguard;

pub use platform::{Settings, TunDevice, TunPlatform};
pub use probe::LinuxProbe;
pub use wireguard::{Error, Stats, WireGuard};
