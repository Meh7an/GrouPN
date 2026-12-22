//! Waiting for units that were just started: each must be active and, with them, the hub's
//! local port must accept a connection. [`switch`](crate::switch) and
//! [`init`](crate::init) start the same engine and wait the same way; the setup waits so for
//! nginx's front too.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    thread,
    time::Duration,
};

use crate::host::{Host, HostError, UnitState};

/// How long a started engine has to come up.
pub(crate) const READY_SECONDS: u64 = 10;

/// How often a starting engine is looked at.
const POLL_MILLIS: u64 = 500;

/// How long one connection attempt to the engine's port waits.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);

/// How long to wait for a started engine: `tries` looks, `interval` apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    pub tries: u64,
    pub interval: Duration,
}

impl Patience {
    /// 10 s, looking twice a second.
    pub const fn ready() -> Self {
        Self {
            tries: READY_SECONDS * 1000 / POLL_MILLIS,
            interval: Duration::from_millis(POLL_MILLIS),
        }
    }
}

/// Why the units are not ready.
#[derive(Debug, thiserror::Error)]
pub enum WaitError {
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("it did not come up: {waiting_for}")]
    NotReady { waiting_for: String },
}

/// Why an engine is not ready yet.
enum Pending {
    /// Worth polling again.
    Waiting(String),
    /// A unit crashed or is restarting; polling again only prolongs the outage.
    Crashed(String),
}

/// Waits until every unit in `units` is active and `127.0.0.1:<port>` accepts a
/// connection. A unit that was started and is `failed` or `activating` crashed or waits to
/// restart, so waiting longer cannot help and the wait ends at once; a unit that is `inactive`
/// may not have registered yet.
///
/// # Errors
/// [`WaitError::NotReady`] naming what was still missing at the end; [`WaitError::Host`].
pub fn wait_ready(
    host: &impl Host,
    units: &[&str],
    port: u16,
    patience: Patience,
) -> Result<(), WaitError> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let mut waiting_for = String::new();
    for attempt in 0..patience.tries.max(1) {
        if attempt > 0 {
            thread::sleep(patience.interval);
        }
        match not_ready(host, units, address)? {
            None => return Ok(()),
            Some(Pending::Waiting(reason)) => waiting_for = reason,
            Some(Pending::Crashed(waiting_for)) => {
                return Err(WaitError::NotReady { waiting_for });
            }
        }
    }
    Err(WaitError::NotReady { waiting_for })
}

/// What the units still lack.
fn not_ready(
    host: &impl Host,
    units: &[&str],
    address: SocketAddrV4,
) -> Result<Option<Pending>, HostError> {
    let mut waiting = None;
    for unit in units {
        match host.unit_state(unit)? {
            UnitState::Active => {}
            state @ (UnitState::Failed | UnitState::Activating) => {
                return Ok(Some(Pending::Crashed(format!("{unit} is {state}"))));
            }
            UnitState::Inactive => {
                waiting.get_or_insert_with(|| format!("{unit} is not active"));
            }
            UnitState::Other => {
                waiting.get_or_insert_with(|| format!("{unit} is {}", UnitState::Other));
            }
        }
    }
    if let Some(reason) = waiting {
        return Ok(Some(Pending::Waiting(reason)));
    }
    if host.tcp_reachable(address, CONNECT_TIMEOUT) {
        Ok(None)
    } else {
        Ok(Some(Pending::Waiting(format!(
            "{address} does not accept connections"
        ))))
    }
}
