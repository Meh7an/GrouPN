//! The node's in-process transport config (M0.8-M0.11): the same exits gen.py writes into a
//! node's sing-box profiles, for the agent's Rust transport instead.

use std::net::Ipv4Addr;

use serde::Serialize;
use shared::{
    CdnPath, ClientProfile, DomainName, Host, RealityPublicKey, ServerEndpoint, ShortId, VlessUuid,
};

use crate::sing_box::{CDN_EDGE_PORT, VISION_FLOW};

/// Every exit a node can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransportConfig {
    pub reality: RealityExit,
    /// The CDN exit, once the server has it set up.
    pub cdn: Option<CdnExit>,
}

/// VLESS + REALITY + Vision straight to the server, with Chrome's ClientHello (M0.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RealityExit {
    pub server: Ipv4Addr,
    pub server_port: u16,
    /// The real site REALITY borrows, sent as the SNI.
    pub server_name: DomainName,
    pub public_key: RealityPublicKey,
    pub short_id: ShortId,
    pub uuid: VlessUuid,
    pub flow: &'static str,
}

/// VLESS over a WebSocket and TLS through Cloudflare, with Chrome's `wss://` hello (M0.11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CdnExit {
    /// The clean edge address when set, else the CDN domain.
    pub server: Host,
    pub server_port: u16,
    pub server_name: DomainName,
    pub path: CdnPath,
    /// The WebSocket request's Host header.
    pub host: DomainName,
    pub uuid: VlessUuid,
}

/// Where a REALITY exit dials and what it proves, without the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealityServer {
    pub address: Ipv4Addr,
    pub port: u16,
    pub server_name: DomainName,
    pub public_key: RealityPublicKey,
    pub short_id: ShortId,
}

impl RealityExit {
    /// The exit to `server` as the user `uuid`, with Vision.
    pub fn new(server: RealityServer, uuid: VlessUuid) -> Self {
        Self {
            server: server.address,
            server_port: server.port,
            server_name: server.server_name,
            public_key: server.public_key,
            short_id: server.short_id,
            uuid,
            flow: VISION_FLOW,
        }
    }
}

impl From<&ServerEndpoint> for RealityServer {
    fn from(endpoint: &ServerEndpoint) -> Self {
        Self {
            address: endpoint.address,
            port: endpoint.reality_port,
            server_name: endpoint.reality_sni.clone(),
            public_key: endpoint.reality_public_key,
            short_id: endpoint.short_id.clone(),
        }
    }
}

impl TransportConfig {
    /// Builds the exits from a device's profile.
    pub fn new(profile: &ClientProfile) -> Self {
        Self {
            reality: RealityExit::new(
                RealityServer::from(&profile.server),
                profile.vless_uuid.clone(),
            ),
            cdn: profile.cdn.as_ref().map(|cdn| CdnExit {
                server: cdn
                    .edge
                    .clone()
                    .unwrap_or_else(|| Host::Domain(cdn.domain.clone())),
                server_port: CDN_EDGE_PORT,
                server_name: cdn.domain.clone(),
                path: cdn.path.clone(),
                host: cdn.domain.clone(),
                uuid: profile.vless_uuid.clone(),
            }),
        }
    }
}
