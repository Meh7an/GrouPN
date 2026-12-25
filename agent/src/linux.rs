//! The Linux parts (M2.4) behind the agent's traits: kernel WireGuard and the system checks of the
//! `backend` crate. The router takes `backend`'s `TunPlatform` as it is.

use std::net::Ipv4Addr;

use ::backend::linux::{
    Error, LinuxProbe, TunPlatform, WireGuard, direct::DirectLink as KernelDirectLink,
};
use shared::{
    Overlay, PortHealth, WgPublicKey,
    direct::LinkProblem,
    tunnel::{LinkSpec, PeerSpec, Slot},
};

use crate::{
    iface,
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

impl DirectLink for KernelDirectLink {
    async fn set_peer(&mut self, peer: &PeerSpec) -> Result<(), BackendError> {
        KernelDirectLink::set_peer(self, peer)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn remove_peer(&mut self, key: &WgPublicKey) -> Result<(), BackendError> {
        KernelDirectLink::remove_peer(self, key)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn stats(&self) -> Result<Vec<DirectPeerStats>, BackendError> {
        let peers = KernelDirectLink::stats(self)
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
        KernelDirectLink::probe(self, address);
    }

    async fn go_direct(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        KernelDirectLink::go_direct(self, address)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn go_hub(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        KernelDirectLink::go_hub(self, address)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn check(&mut self) -> Result<(), BackendError> {
        KernelDirectLink::check(self).await.map_err(link_error)
    }

    async fn close(self) -> Result<(), BackendError> {
        KernelDirectLink::close(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }
}

/// Why the direct link is not open, with what the apps say of it.
fn link_error(error: Error) -> BackendError {
    let problem = match error {
        Error::NoNftables => LinkProblem::NoNftables,
        _ => LinkProblem::Other,
    };
    BackendError::new(described(&error)).with_link_problem(problem)
}

impl TunnelBackend for WireGuard {
    type Direct = KernelDirectLink;

    async fn open_direct(&self, link: &LinkSpec) -> Result<KernelDirectLink, BackendError> {
        KernelDirectLink::open(self.slot(), link)
            .await
            .map_err(link_error)
    }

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
