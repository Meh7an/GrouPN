//! The OS parts of the agent (M2.3-M2.5): WireGuard, the router's TUN with its routes and DNS, and
//! the system checks. The agent implements its traits over these.
//!
//! Windows (M2.3) is WireGuardNT through `wireguard.dll`, and wintun through tun-rs. Linux (M2.4)
//! is kernel WireGuard and routes over netlink, a tun-rs TUN, and systemd-resolved. macOS (M2.5)
//! is wireguard-go on a utun the agent opens, a tun-rs utun, `route(8)` and configd. What only
//! computes is kept outside `windows`, `linux` and `macos`, so its tests run on every OS.
//!
//! Pinned services (M3.1) need each platform to keep a socket on the WireGuard interface: the
//! agent names it with the platform's `set_overlay_interface`, and `overlay` documents how each
//! OS binds to it.

#[cfg(any(target_os = "linux", test))]
mod adapters;
#[cfg(any(windows, target_os = "macos", test))]
mod app_owners;
#[cfg(any(target_os = "linux", test))]
mod app_rules;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod batch;
#[cfg(any(target_os = "macos", test))]
mod bsd_routes;
#[cfg(any(target_os = "linux", windows, target_os = "macos", test))]
mod found;
#[cfg(any(target_os = "linux", test))]
mod kernel_routes;
#[cfg(any(windows, test))]
mod lan_peers;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(any(target_os = "macos", test))]
mod macos_adapters;
#[cfg(any(windows, test))]
mod nrpt;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod overlay;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod preferred;
#[cfg(any(target_os = "linux", test))]
mod proc_net;
#[cfg(any(target_os = "linux", test))]
mod resolved;
#[cfg(any(windows, test))]
mod routes;
#[cfg(any(windows, test))]
mod search_list;
#[cfg(any(windows, target_os = "macos", test))]
mod sockets;
#[cfg(any(target_os = "macos", test))]
mod uapi;
#[cfg(any(windows, test))]
mod wg_config;
#[cfg(windows)]
pub mod windows;
#[cfg(any(windows, test))]
mod windows_adapters;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use overlay::{OverlayInterface, RoutePolicy};
