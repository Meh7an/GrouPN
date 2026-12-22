//! The Linux parts (M2.4) behind the agent's traits: kernel WireGuard and the system checks of the
//! `backend` crate. The router takes `backend`'s `TunPlatform` as it is.

use ::backend::linux::{LinuxProbe, TunPlatform, WireGuard};
use shared::{
    Overlay, PortHealth,
    tunnel::{LinkSpec, Slot},
};

use crate::{
    iface,
    parts::{
        BackendError, OverlayInterface, OverlayPlatform, RoutePolicy, SystemProbe, TunnelBackend,
        WireGuardStats,
    },
    routing::described,
};

impl OverlayPlatform for TunPlatform {
    fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        TunPlatform::set_overlay_interface(
            self,
            interface.map(|interface| ::backend::OverlayInterface {
                index: interface.index,
                name: interface.name,
            }),
        );
    }

    fn set_adapter(&self, index: Option<u32>) {
        TunPlatform::set_adapter(self, index);
    }
}

impl TunnelBackend for WireGuard {
    fn at(&self, slot: Slot) -> Self {
        WireGuard::for_slot(slot)
    }

    async fn up(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), BackendError> {
        WireGuard::up_with(self, link, routes.into())
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn down(&self) -> Result<(), BackendError> {
        WireGuard::down(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn adopt(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, BackendError> {
        WireGuard::adopt_with(self, link, routes.into())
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

    fn interface(&self, link: &LinkSpec) -> Option<OverlayInterface> {
        iface::holding(link.address)
    }

    async fn nudge(&self, overlay: Overlay) -> Result<(), BackendError> {
        WireGuard::nudge(self, overlay)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }
}

impl SystemProbe for LinuxProbe {
    async fn udp_port(&self, port: u16) -> PortHealth {
        LinuxProbe::udp_port(self, port)
    }
}
