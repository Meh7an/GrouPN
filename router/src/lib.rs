//! The agent's router (M2.8, decision 9): it owns the TUN while a plan needs one and sends each
//! flow through the exit or direct, by the two rule lists. Proven in M0.7's spike.
//!
//! [`Router`] applies overlay-core's `RouterPlan`. The TUN, its routes and DNS are behind
//! [`Platform`] (M2.3-M2.5), and the exit behind [`Exit`] (the agent implements it over the
//! transport).
//!
//! A flow whose plan route is `Route::Pinned` is a pinned service (M3.1): the router dials it
//! itself, on a socket the platform keeps on the WireGuard interface ([`Platform::bind_overlay`]),
//! so it leaves with this device's overlay address whatever the profile. It never uses the exit,
//! and a failed bind or dial resets the flow at once. Every other flow to a pinned address is
//! refused, so it cannot reach the physical network. Each pinned address's `/32` is in
//! [`NetworkConfig::overlay_routes`] for the platforms that need a route for the bound socket.
//!
//! A flow's application decides next (M3.2), before its name and its address: the platform's
//! [`Platform::owners`] finds the owner, once per new flow and only while the plan holds an
//! application rule. A platform whose OS table lags behind a flow's first packet (Windows) has
//! the router ask again after short waits, which only that flow sits out ([`FlowOwners::retry_at`]).
//! A flow whose owner is not found gets no application rule. While the plan
//! captures all traffic only for such rules (`RouterPlan::app_capture`), every flow no rule
//! claims goes straight back out.
//!
//! A platform that marks an application's traffic itself ([`Platform::marks_apps`], Linux) needs
//! no capture. The plan's application rules reach it as [`NetworkConfig::app_marks`], grouped by
//! where they send traffic, each group with one rule that stands for it, and an *always* rule
//! keeps the TUN open in every mode, since the marked traffic is routed into it. The platform's
//! owners then report the flows of a marked group as that rule, so the router decides them by it.
//!
//! An *always* rule may name another hub profile than the selected one (v0.3 M2.2). When that
//! profile's exit is down, or its dial fails, the rule is skipped and the flow goes where the
//! next rule it matches, or the mode, sends it.
//!
//! An application may prefer network adapters of its own (v0.3 M4.1). That decides no route: once a
//! flow to the internet has one, the router dials it, direct or to the hub, through the adapters
//! [`Router::set_app_paths`] gave for its application before the device-wide path.

mod app_paths;
mod core;
mod direct;
mod dns;
mod doh;
mod error;
mod exit;
mod exits;
#[cfg(test)]
mod fake;
mod fakeip;
mod net;
mod owner;
mod packet;
mod platform;
mod router;
mod sniff;
mod stack;
mod steps;
mod table;
#[cfg(test)]
mod tests;

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use app_paths::{AppFailure, AppPaths, Toward};
pub use error::Error;
pub use exit::{DatagramReceiver, DatagramSender, Exit};
pub use net::{Network, Target};
pub use owner::{FlowKey, FlowOwners, Lookup, NoOwners, resolve};
pub use platform::{
    AppGroup, AppMarks, Device, DnsCapture, Marking, NetworkConfig, PacketIo, PathLink, PeerNaming,
    PhysicalPath, Platform, TunConfig, Wake,
};
pub use router::{Event, Limits, MAX_TCP_FLOWS, Router, TUN};
pub use socket2;
pub use stack::flow::set_flow_buffers;
pub use steps::Steps;

/// Locks a mutex whose data stays whole even when a holder panicked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
