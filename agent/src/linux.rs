//! The Linux parts (M2.4) behind the agent's traits: kernel WireGuard and the system checks of the
//! `backend` crate. The router takes `backend`'s `TunPlatform` as it is.

use ::backend::linux::{LinuxProbe, WireGuard};
use shared::{ClientProfile, PortHealth};

use crate::{
    parts::{BackendError, SystemProbe, TunnelBackend, WireGuardStats},
    routing::described,
};

impl TunnelBackend for WireGuard {
    async fn up(&self, profile: &ClientProfile) -> Result<(), BackendError> {
        WireGuard::up(self, profile)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn down(&self) -> Result<(), BackendError> {
        WireGuard::down(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn adopt(&self, profile: &ClientProfile) -> Result<bool, BackendError> {
        WireGuard::adopt(self, profile)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    /// The kernel link outlives the process as it is.
    async fn hand_over(&self) -> Result<bool, BackendError> {
        Ok(true)
    }

    async fn stats(&self) -> Result<WireGuardStats, BackendError> {
        let stats = WireGuard::stats(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))?;
        Ok(WireGuardStats {
            up: stats.up,
            mtu: stats.mtu,
            latest_handshake: stats.latest_handshake,
            received_bytes: stats.received_bytes,
            sent_bytes: stats.sent_bytes,
        })
    }
}

impl SystemProbe for LinuxProbe {
    async fn udp_port(&self, port: u16) -> PortHealth {
        LinuxProbe::udp_port(self, port)
    }
}
