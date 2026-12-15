//! Linux: wg0 as a kernel WireGuard link over netlink, the router's TUN through tun-rs with routes
//! over netlink and DNS through systemd-resolved, the system checks, and the machine's network
//! adapters as the kernel lists them.

mod adapters;
mod netlink;
mod platform;
mod probe;
mod systemd;
mod wireguard;

pub use adapters::read_adapters;
pub use netlink::Notices;
pub use platform::{Settings, TunDevice, TunPlatform};
pub use probe::LinuxProbe;
pub use wireguard::{Error, Stats, WireGuard};

pub use crate::adapters::Found as Adapter;
