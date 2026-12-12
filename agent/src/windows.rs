//! The Windows parts (M2.3) behind the agent's traits: WireGuardNT and the system checks of the
//! `backend` crate. The router takes `backend`'s `TunPlatform` as it is.

use ::backend::windows::{WindowsProbe, WireGuard};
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

    /// The keeper holds the adapter, so it outlives this process (M1.2); without a keeper it
    /// goes down.
    async fn hand_over(&self) -> Result<bool, BackendError> {
        WireGuard::hand_over(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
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

impl SystemProbe for WindowsProbe {
    async fn udp_port(&self, port: u16) -> PortHealth {
        WindowsProbe::udp_port(self, port)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[tokio::test]
    async fn test_wireguard_that_is_not_up_has_no_stats() {
        let wireguard = WireGuard::new(PathBuf::from(r"C:\none\wireguard.dll"), None);
        let stats = TunnelBackend::stats(&wireguard).await.unwrap();
        assert_eq!(stats, WireGuardStats::default());
    }
}
