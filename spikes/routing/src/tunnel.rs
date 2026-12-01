//! Whether REALITY is up, as the router sees it: a failed dial marks it down at once, and a
//! probe through the transport every [`PROBE_EVERY`] marks it up again.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::sync::Notify;

use crate::{
    logging::log,
    outbound::{Outbound, Target},
};

pub const PROBE_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Tunnel {
    up: AtomicBool,
    went_down: Notify,
}

impl Tunnel {
    pub fn new() -> Self {
        Self {
            up: AtomicBool::new(true),
            went_down: Notify::new(),
        }
    }

    pub fn is_up(&self) -> bool {
        self.up.load(Ordering::Acquire)
    }

    pub fn mark_down(&self, reason: &str) {
        if self.up.swap(false, Ordering::AcqRel) {
            log!("tunnel down: {reason}");
            self.went_down.notify_one();
        }
    }

    fn mark_up(&self) {
        if !self.up.swap(true, Ordering::AcqRel) {
            log!("tunnel up: probe went through");
        }
    }

    /// Probes while the tunnel is down, until the probe goes through. Runs for the agent's life.
    pub async fn watch(self: Arc<Self>, outbound: Outbound, probe: Target) {
        loop {
            if self.is_up() {
                self.went_down.notified().await;
                continue;
            }
            tokio::time::sleep(PROBE_EVERY).await;
            match outbound.vpn_tcp(&probe).await {
                Ok(_) => self.mark_up(),
                Err(error) => log!("probe {probe}: {error}"),
            }
        }
    }
}
