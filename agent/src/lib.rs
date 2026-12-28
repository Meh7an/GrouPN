//! The privileged agent's platform-neutral core (M2.2): the connection state machine that
//! drives the status stream, the health checks of decision 8, and the supervisor that restarts
//! the parts that stop.
//!
//! Every OS-facing part sits behind a trait in [`parts`]; M2.3-M2.5 implement them per OS, M2.7's
//! `transport` crate is the exit ([`FrameUpstream`]), and M2.8's `router` crate is the router, which
//! reaches the exit through [`VpnExit`]. wgframe runs in-process and opens its stream straight into
//! the transport.
//!
//! [`adapters`] decides which network adapter the tunnel and the direct traffic leave from (v0.2
//! M3.3), on fakes until each OS has its source.
//!
//! [`serve`] runs an agent behind the contract's `Agent` service ([`AgentService`], M3.1) on the
//! local pipe or socket, with its state saved across restarts ([`store`]) and its tunnel handed
//! from one run to the next across an upgrade ([`resume`]). The `groupn-agent`
//! binary runs it as a service on each OS. Admin calls go to the server companion through
//! [`companion`]. [`direct`] agrees with each hub on the peers a LAN direct path may be tried with
//! (v0.3 M3.1). The `peers` module lists the devices on every connected hub, and `identity` tells
//! the hubs which device this one is (v0.3 M3.5). The router answers for the peers' names, and on
//! Linux `resolved_hook` does (v0.3 M5.1). [`diagnostics`] builds the redacted report the
//! apps export.

pub mod adapters;
mod agent;
pub mod apps;
pub mod companion;
pub mod diagnostics;
pub mod direct;
mod error;
mod exit;
#[cfg(test)]
mod fake;
mod identity;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub mod iface;
#[cfg(target_os = "linux")]
mod linux;
mod logs;
#[cfg(target_os = "macos")]
mod macos;
pub mod parts;
mod peers;
pub mod pins;
mod process;
mod qr;
#[cfg(any(target_os = "linux", all(unix, test)))]
pub mod resolved_hook;
mod restart;
pub mod resume;
mod routes;
mod routing;
mod rpc;
#[cfg(feature = "sealed-state")]
pub mod seal;
mod serve;
pub mod start_wait;
pub mod store;
pub mod sync;
#[cfg(test)]
mod tests_adapters;
#[cfg(test)]
mod tests_admin;
#[cfg(test)]
mod tests_devices;
#[cfg(test)]
mod tests_ipc;
#[cfg(test)]
mod tests_profiles;
#[cfg(test)]
mod tests_sync;
pub mod update;
#[cfg(windows)]
mod windows;

pub use agent::{
    Agent, AgentHandle, Caller, HANDSHAKE_STALE_SECS, HEALTH_EVERY, PROBE_EVERY, Parts, Place,
    Resumed, SelectedHub, Settings, WHEN_DOWN,
};
pub use error::Error;
pub use exit::{FrameUpstream, relay_events};
pub use logs::{LOG_FILE_LIMIT, LOG_FILES, RotatingLog};
pub use process::{ChildError, ChildExit, ChildSpec, ProcessRunner, RunningChild, supervise_child};
pub use restart::{RestartTracker, Scoped, supervise};
pub use routes::routes;
pub use routing::{VpnExit, VpnReceiver, VpnSender, relay_network_changes, relay_router_events};
pub use rpc::{AgentService, Fault, ImportedFile};
pub use serve::{STOP_WAIT, ServeError, serve};
