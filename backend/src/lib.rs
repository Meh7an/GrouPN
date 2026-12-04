//! The OS parts of the agent (M2.3-M2.5): WireGuard, the router's TUN with its routes and DNS, and
//! the system checks. The agent implements its traits over these.
//!
//! Windows (M2.3) is WireGuardNT through `wireguard.dll`, and wintun through tun-rs. Linux (M2.4)
//! is kernel WireGuard and routes over netlink, a tun-rs TUN, and systemd-resolved. What only
//! computes is kept outside `windows` and `linux`, so its tests run on every OS.

#[cfg(any(target_os = "linux", test))]
mod kernel_routes;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(any(windows, test))]
mod nrpt;
#[cfg(any(target_os = "linux", test))]
mod proc_net;
#[cfg(any(target_os = "linux", test))]
mod resolved;
#[cfg(any(windows, test))]
mod routes;
#[cfg(any(windows, test))]
mod wg_config;
#[cfg(windows)]
pub mod windows;
