//! sing-box 1.14 config objects. Fields are declared in the order gen.py inserts them, and
//! optional ones are left out when unset, so serde_json's pretty printer gives the same bytes as
//! Python's `json.dumps(indent=2)`.

use serde::{Serialize, Serializer, ser::SerializeMap};

use crate::error::Error;

/// Renders a config as gen.py writes it: two-space indents and no final newline.
pub(crate) fn to_json(config: &impl Serialize) -> Result<String, Error> {
    Ok(serde_json::to_string_pretty(config)?)
}

#[derive(Debug, Serialize)]
pub(crate) struct Log {
    pub level: &'static str,
}

pub(crate) const LOG: Log = Log { level: "warn" };

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Inbound {
    Direct(DirectInbound),
    Tun(TunInbound),
    Vless(VlessInbound),
}

#[derive(Debug, Serialize)]
pub(crate) struct DirectInbound {
    pub tag: &'static str,
    pub listen: &'static str,
    pub listen_port: u16,
    pub network: &'static str,
    pub override_address: &'static str,
    pub override_port: u16,
}

#[derive(Debug, Serialize)]
pub(crate) struct TunInbound {
    pub tag: &'static str,
    pub address: [&'static str; 2],
    pub mtu: u16,
    pub auto_route: bool,
    pub stack: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_address: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict_route: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_exclude_address: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub(crate) struct VlessInbound {
    pub tag: &'static str,
    pub listen: &'static str,
    pub listen_port: u16,
    pub users: Vec<VlessUser>,
    pub tls: InboundTls,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<WsTransport>,
}

#[derive(Debug, Serialize)]
pub(crate) struct VlessUser {
    pub name: String,
    pub uuid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub(crate) struct InboundTls {
    pub enabled: bool,
    pub server_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reality: Option<InboundReality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate_path: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_path: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub(crate) struct InboundReality {
    pub enabled: bool,
    pub handshake: Handshake,
    pub private_key: String,
    pub short_id: [String; 1],
}

#[derive(Debug, Serialize)]
pub(crate) struct Handshake {
    pub server: String,
    pub server_port: u16,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Outbound {
    Vless(Box<VlessOutbound>),
    Direct(DirectOutbound),
}

pub(crate) const DIRECT_OUTBOUND: Outbound = Outbound::Direct(DirectOutbound { tag: "direct" });

#[derive(Debug, Serialize)]
pub(crate) struct DirectOutbound {
    pub tag: &'static str,
}

#[derive(Debug, Serialize)]
pub(crate) struct VlessOutbound {
    pub tag: &'static str,
    pub server: String,
    pub server_port: u16,
    pub uuid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_resolver: Option<&'static str>,
    pub tls: OutboundTls,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<WsTransport>,
}

#[derive(Debug, Serialize)]
pub(crate) struct OutboundTls {
    pub enabled: bool,
    pub server_name: String,
    pub utls: Utls,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reality: Option<OutboundReality>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Utls {
    pub enabled: bool,
    pub fingerprint: &'static str,
}

#[derive(Debug, Serialize)]
pub(crate) struct OutboundReality {
    pub enabled: bool,
    pub public_key: String,
    pub short_id: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct WsTransport {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<WsHeaders>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WsHeaders {
    #[serde(rename = "Host")]
    pub host: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Endpoint {
    Wireguard(WireguardEndpoint),
}

#[derive(Debug, Serialize)]
pub(crate) struct WireguardEndpoint {
    pub tag: &'static str,
    pub mtu: u16,
    pub address: [String; 1],
    pub private_key: String,
    pub peers: [WireguardPeer; 1],
    pub detour: &'static str,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireguardPeer {
    pub address: &'static str,
    pub port: u16,
    pub public_key: String,
    pub allowed_ips: Vec<String>,
    pub persistent_keepalive_interval: u16,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum DnsServer {
    Https {
        tag: &'static str,
        server: &'static str,
        detour: &'static str,
    },
    Local {
        tag: &'static str,
    },
    Fakeip {
        tag: &'static str,
        inet4_range: &'static str,
    },
}

impl DnsServer {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Https { tag, .. } | Self::Local { tag } | Self::Fakeip { tag, .. } => tag,
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Dns {
    pub servers: Vec<DnsServer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<DnsRule>>,
    #[serde(rename = "final", skip_serializing_if = "Option::is_none")]
    pub final_server: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy: Option<&'static str>,
}

impl Dns {
    /// Adds a `local` server unless one is there, as gen.py does for the CDN's resolver.
    pub fn ensure_local(&mut self) {
        if !self.servers.iter().any(|server| server.tag() == LOCAL) {
            self.servers.push(DnsServer::Local { tag: LOCAL });
        }
    }
}

pub(crate) const LOCAL: &str = "local";

/// The VLESS flow both REALITY ends use.
pub(crate) const VISION_FLOW: &str = "xtls-rprx-vision";

/// The port the CDN exit dials at Cloudflare's edge.
pub(crate) const CDN_EDGE_PORT: u16 = 443;

#[derive(Debug, Serialize)]
pub(crate) struct DnsRule {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_suffix: Option<Vec<String>>,
    pub server: &'static str,
}

/// One route rule. Every key any rule uses, in the order gen.py writes them.
#[derive(Debug, Default, Serialize)]
pub(crate) struct RouteRule {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inbound: Option<[&'static str; 1]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip_version: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_suffix: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip_cidr: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip_is_private: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<[u16; 1]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<[&'static str; 1]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound: Option<&'static str>,
}

impl RouteRule {
    pub fn action(action: &'static str) -> Self {
        Self {
            action: Some(action),
            ..Self::default()
        }
    }

    pub fn hijack_dns() -> Self {
        Self {
            protocol: Some("dns"),
            ..Self::action("hijack-dns")
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ClientRoute {
    pub rules: Vec<RouteRule>,
    #[serde(rename = "final")]
    pub final_outbound: &'static str,
    pub auto_detect_interface: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_domain_resolver: Option<&'static str>,
}

/// A client profile. gen.py adds `dns` before `route` in the internet and full profiles, and
/// after it when only the CDN's local resolver needs one, so the order is chosen per profile.
#[derive(Debug)]
pub(crate) struct ClientConfig {
    pub inbounds: Vec<Inbound>,
    pub outbounds: [Outbound; 2],
    pub endpoints: Vec<Endpoint>,
    pub dns: Option<Dns>,
    pub dns_after_route: bool,
    pub route: ClientRoute,
}

impl Serialize for ClientConfig {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("log", &LOG)?;
        map.serialize_entry("inbounds", &self.inbounds)?;
        map.serialize_entry("outbounds", &self.outbounds)?;
        if !self.endpoints.is_empty() {
            map.serialize_entry("endpoints", &self.endpoints)?;
        }
        let dns = self.dns.as_ref();
        if let Some(dns) = dns.filter(|_| !self.dns_after_route) {
            map.serialize_entry("dns", dns)?;
        }
        map.serialize_entry("route", &self.route)?;
        if let Some(dns) = dns.filter(|_| self.dns_after_route) {
            map.serialize_entry("dns", dns)?;
        }
        map.end()
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ServerConfig {
    pub log: Log,
    pub inbounds: Vec<Inbound>,
    pub outbounds: [Outbound; 1],
    pub dns: Dns,
    pub route: ServerRoute,
}

#[derive(Debug, Serialize)]
pub(crate) struct ServerRoute {
    pub default_domain_resolver: DomainResolver,
    pub rules: [RouteRule; 3],
    #[serde(rename = "final")]
    pub final_outbound: &'static str,
}

#[derive(Debug, Serialize)]
pub(crate) struct DomainResolver {
    pub server: &'static str,
    pub strategy: &'static str,
}
