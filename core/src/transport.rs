//! The node's in-process transport config (M0.8-M0.11): the same exits gen.py writes into a
//! node's sing-box profiles, for the agent's Rust transport instead.

use std::net::Ipv4Addr;

use serde::Serialize;
use shared::{
    CdnPath, ClientProfile, DomainName, Host, RealityPublicKey, ShortId, VlessUuid,
    method::REALITY_PORT,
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

impl TransportConfig {
    /// Builds the exits from a device's profile.
    pub fn new(profile: &ClientProfile) -> Self {
        let server = &profile.server;
        Self {
            reality: RealityExit {
                server: server.address,
                server_port: REALITY_PORT,
                server_name: server.reality_sni.clone(),
                public_key: server.reality_public_key,
                short_id: server.short_id.clone(),
                uuid: profile.vless_uuid.clone(),
                flow: VISION_FLOW,
            },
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
