//! The agent's transport with every dial protected, and the port check of wgframe's endpoint.

use std::{
    net::{Ipv4Addr, UdpSocket},
    os::fd::AsRawFd,
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use agent::{
    FrameUpstream,
    parts::{SystemProbe, Transport},
};
use overlay_core::TransportConfig;
use shared::{Exit, ExitFailure, PortHealth};
use tokio::net::TcpSocket;
use tracing::warn;
use transport::{Bind, Client};

use crate::{
    exit::{Dispatch, Way},
    platform::Protector,
};

/// The transport, whose dials to the hub `VpnService.protect` keeps outside the VPN.
///
/// Adapter rules would replace that bind with one per adapter; until Android has an adapter
/// source the agent never asks, and a request is refused here so `protect` always holds.
#[derive(Debug, Clone)]
pub struct ProtectedTransport {
    client: Client,
    protector: Arc<Protector>,
}

impl ProtectedTransport {
    pub fn new(client: Client, protector: Arc<Protector>) -> Self {
        let kept = Arc::clone(&protector);
        let bind: Bind = Arc::new(move |socket: &TcpSocket, _| kept.protect(socket.as_raw_fd()));
        client.set_bind(Some(bind));
        Self { client, protector }
    }
}

impl Transport for ProtectedTransport {
    type Upstream = FrameUpstream;
    type RouterExit = Dispatch;

    fn fresh(&self) -> Self {
        Self::new(self.client.fresh(), Arc::clone(&self.protector))
    }

    /// The spike's dispatcher over this transport alone; the agent asks for it only while
    /// another of its own profiles is connected, which the spike never has.
    fn router_exit(&self) -> Dispatch {
        let way = Way {
            name: "agent".to_owned(),
            client: self.client.clone(),
            flows: AtomicU64::new(0),
        };
        Dispatch::new(vec![way], Vec::new(), 0)
    }

    fn dial_failures(&self) -> u32 {
        self.client.dial_failures()
    }

    async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        Transport::connect(&self.client, config, exit).await
    }

    async fn check_exit(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        Transport::check_exit(&self.client, config, exit).await
    }

    async fn disconnect(&self) {
        Transport::disconnect(&self.client).await;
    }

    fn upstream(&self) -> FrameUpstream {
        Transport::upstream(&self.client)
    }

    fn bind_adapter(&self, index: Option<u32>) {
        if let Some(index) = index {
            warn!(
                index,
                "adapter binding is not supported on Android; dials stay protected"
            );
        }
    }

    async fn probe_adapter(
        &self,
        _config: &TransportConfig,
        _exit: Exit,
        _index: u32,
        _limit: Duration,
    ) -> bool {
        false
    }
}

/// Whether wgframe's loopback port is free. Android lists no other app's sockets, so a port
/// taken is reported as this core's own; wgframe's bind then says whether it really was.
#[derive(Debug, Clone, Copy, Default)]
pub struct AndroidProbe;

impl SystemProbe for AndroidProbe {
    async fn udp_port(&self, port: u16) -> PortHealth {
        match UdpSocket::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(_) => PortHealth::NotListening,
            Err(_) => PortHealth::Listening,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_probe_reports_a_held_port_as_listening() {
        let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = held.local_addr().unwrap().port();

        assert_eq!(AndroidProbe.udp_port(port).await, PortHealth::Listening);
        drop(held);
        assert_eq!(AndroidProbe.udp_port(port).await, PortHealth::NotListening);
    }
}
