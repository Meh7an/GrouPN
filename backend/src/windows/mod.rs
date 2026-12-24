//! Windows: wg0 through WireGuardNT, the router's TUN through wintun, and the system checks. The
//! keeper service holds both adapters, so they outlive an agent that restarts for an upgrade.

mod adapters;
mod direct;
mod network;
mod platform;
mod probe;
mod registry;
mod service;
mod sys;
mod wireguard;

use std::sync::Arc;

pub use adapters::{Adapter, read_adapters};
pub use direct::DirectLink;
pub use keeper::Client as Keeper;
pub use network::Watch;
pub use platform::{Settings, TunDevice, TunPlatform, bind_interface};
pub use probe::WindowsProbe;
pub use wireguard::{Error, Stats, WireGuard};

/// Connects to the keeper service. Without one (the agent run by hand from a build) or when it
/// cannot be reached, the agent makes its adapters itself and they go with it.
pub fn connect_keeper() -> Option<Arc<Keeper>> {
    match Keeper::connect() {
        Ok(Some(keeper)) => {
            tracing::info!("the keeper holds the adapters");
            Some(Arc::new(keeper))
        }
        Ok(None) => {
            tracing::info!("no keeper is installed; the adapters go with this process");
            None
        }
        Err(error) => {
            tracing::warn!(%error, "the keeper cannot be reached; the adapters go with this process");
            None
        }
    }
}
