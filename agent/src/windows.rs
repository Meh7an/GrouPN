//! The Windows parts (M2.3) behind the agent's traits: WireGuardNT and the system checks of the
//! `backend` crate. The router takes `backend`'s `TunPlatform` as it is.

use std::net::Ipv4Addr;

use ::backend::windows::{
    DirectLink as WindowsDirectLink, Error, TunPlatform, WindowsProbe, WireGuard,
};
use shared::{
    Overlay, PortHealth, WgPublicKey,
    direct::LinkProblem,
    tunnel::{LinkSpec, PeerSpec, Slot},
};

use crate::{
    parts::{
        BackendError, DirectLink, DirectPeerStats, OverlayInterface, OverlayPlatform, RoutePolicy,
        SystemProbe, TunnelBackend, WireGuardStats,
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

impl DirectLink for WindowsDirectLink {
    async fn set_peer(&mut self, peer: &PeerSpec) -> Result<(), BackendError> {
        WindowsDirectLink::set_peer(self, peer)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn remove_peer(&mut self, key: &WgPublicKey) -> Result<(), BackendError> {
        WindowsDirectLink::remove_peer(self, key)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn stats(&self) -> Result<Vec<DirectPeerStats>, BackendError> {
        let peers = WindowsDirectLink::stats(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))?;
        Ok(peers
            .into_iter()
            .map(|peer| DirectPeerStats {
                public_key: peer.public_key,
                received_bytes: peer.received_bytes,
                shook_hands: peer.shook_hands,
            })
            .collect())
    }

    fn probe(&self, address: Ipv4Addr) {
        WindowsDirectLink::probe(self, address);
    }

    async fn go_direct(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        WindowsDirectLink::go_direct(self, address)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn go_hub(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        WindowsDirectLink::go_hub(self, address)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn check(&mut self) -> Result<(), BackendError> {
        WindowsDirectLink::check(self).await.map_err(link_error)
    }

    async fn close(self) -> Result<(), BackendError> {
        WindowsDirectLink::close(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }
}

/// Why the direct link is not open, with what the apps say of it.
fn link_error(error: Error) -> BackendError {
    let problem = match error {
        Error::TakesOthersPackets => LinkProblem::ForwardsPackets,
        _ => LinkProblem::Other,
    };
    BackendError::new(described(&error)).with_link_problem(problem)
}

impl TunnelBackend for WireGuard {
    type Direct = WindowsDirectLink;

    async fn open_direct(&self, link: &LinkSpec) -> Result<WindowsDirectLink, BackendError> {
        WireGuard::open_direct(self, link).await.map_err(link_error)
    }

    fn at(&self, slot: Slot) -> Self {
        WireGuard::at(self, slot)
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

    fn interface(&self, _link: &LinkSpec) -> Option<OverlayInterface> {
        WireGuard::interface(self).map(|interface| OverlayInterface {
            index: interface.index,
            name: interface.name,
        })
    }

    async fn nudge(&self, overlay: Overlay) -> Result<(), BackendError> {
        WireGuard::nudge(self, overlay).map_err(|error| BackendError::new(described(&error)))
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
