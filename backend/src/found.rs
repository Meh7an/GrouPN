//! One network adapter as an OS reader hands it to the agent's adapter table (v0.2 M3.3), the
//! same on every OS.

use std::net::Ipv4Addr;

use shared::{AdapterId, AdapterKind};

/// One adapter, as the agent's table takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub index: u32,
    pub name: String,
    pub id: AdapterId,
    pub kind: AdapterKind,
    pub up: bool,
    pub ipv4: Vec<Ipv4Addr>,
    /// The gateway of the link's default route; the unspecified address for a default route
    /// straight onto the link, which a bound socket follows all the same.
    pub gateway: Option<Ipv4Addr>,
    pub metric: Option<u32>,
}
