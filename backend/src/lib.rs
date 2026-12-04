//! The OS parts of the agent (M2.3-M2.5): WireGuard, the router's TUN with its routes and DNS, and
//! the system checks. The agent implements its traits over these.
//!
//! Windows (M2.3) is WireGuardNT through `wireguard.dll`, and wintun through tun-rs. What only
//! computes is kept outside `windows`, so its tests run on every OS.

#[cfg(any(windows, test))]
mod nrpt;
#[cfg(any(windows, test))]
mod routes;
#[cfg(any(windows, test))]
mod wg_config;
#[cfg(windows)]
pub mod windows;
