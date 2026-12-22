//! Profiles, exit routes, the server's settings, and `ClientProfile`, all one device needs.

use std::{
    fmt,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4},
    str::FromStr,
};

use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{EncodedKind, ValidationError},
    keys::{RealityPublicKey, ShortId, VlessUuid, WgPrivateKey, WgPublicKey},
    method::REALITY_PORT,
    net::{DomainName, Host, HostNumber, Ipv4Network, Overlay},
    peer::Peer,
};

/// Whether `port` is [`REALITY_PORT`], which a 0.2.x file leaves out.
fn is_default_reality_port(port: &u16) -> bool {
    *port == REALITY_PORT
}

/// [`REALITY_PORT`], for a 0.2.x file that has no port.
const fn default_reality_port() -> u16 {
    REALITY_PORT
}

/// Whether `overlay` is [`Overlay::DEFAULT`], which a 0.2.x file leaves out.
fn is_default_overlay(overlay: &Overlay) -> bool {
    *overlay == Overlay::DEFAULT
}

/// The longest CDN WebSocket path accepted.
const MAX_CDN_PATH_LEN: usize = 256;

/// Which traffic a device sends through the VPN: gen.py's three profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// The overlay and published subnets only; the internet stays direct.
    Lan,
    /// All internet traffic through REALITY, and no overlay.
    Internet,
    /// Both: the overlay through WireGuard, the internet through REALITY.
    Full,
}

impl Profile {
    /// Every profile, in gen.py's order.
    pub const ALL: [Self; 3] = [Self::Lan, Self::Internet, Self::Full];

    /// The name gen.py uses in file names, as in `sing-box-lan.json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Internet => "internet",
            Self::Full => "full",
        }
    }

    /// Whether the profile reaches the overlay (`lan` and `full`).
    pub const fn uses_overlay(self) -> bool {
        matches!(self, Self::Lan | Self::Full)
    }

    /// Whether the profile sends the internet through the server (`internet` and `full`).
    pub const fn uses_internet(self) -> bool {
        matches!(self, Self::Internet | Self::Full)
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a device reaches the server (the apps call it the exit route).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Exit {
    /// VLESS + REALITY + Vision on TCP 443, straight to the server.
    Reality,
    /// VLESS over WebSocket and TLS through Cloudflare, once the CDN fallback is set up.
    Cdn,
}

impl Exit {
    /// gen.py's outbound tag: `reality` or `cdn`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reality => "reality",
            Self::Cdn => "cdn",
        }
    }
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The server-wide settings from gen.py's edit block (M1.3's `settings` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSettings {
    /// The server's public IPv4 address (`SERVER_IP`).
    pub server_address: Ipv4Addr,
    /// The real TLS 1.3 site REALITY borrows (`REALITY_SNI`).
    pub reality_sni: DomainName,
    /// The MTU of a node's WireGuard over wgframe (`NODE_MTU`, 60000).
    pub node_mtu: u16,
    /// The MTU of a phone's WireGuard endpoint and of routes toward phones (`APP_MTU`, 9000).
    pub app_mtu: u16,
    /// The CDN fallback, when `CDN_DOMAIN` is set.
    pub cdn: Option<CdnSettings>,
    /// The hub's overlay network (v0.3 M1.2).
    #[serde(default, skip_serializing_if = "is_default_overlay")]
    pub overlay: Overlay,
    /// The hub's public REALITY port: 443 unless it is taken on the host (v0.3 M1.2).
    #[serde(
        default = "default_reality_port",
        skip_serializing_if = "is_default_reality_port"
    )]
    pub reality_port: u16,
    /// Where the hub listens when a front such as nginx holds the public port and passes the
    /// hub's connections on (v0.3 M1.3); `None` when the hub listens on the public port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_listen: Option<SocketAddrV4>,
}

impl ServerSettings {
    /// The address the hub server binds: [`Self::hub_listen`], else every address on the
    /// public REALITY port.
    pub fn hub_bind(&self) -> SocketAddr {
        self.hub_listen.map_or_else(
            || SocketAddr::from((Ipv6Addr::UNSPECIFIED, self.reality_port)),
            SocketAddr::V4,
        )
    }

    /// The port a check on the hub itself connects to at `127.0.0.1`.
    pub fn local_port(&self) -> u16 {
        self.hub_listen
            .map_or(self.reality_port, |listen| listen.port())
    }
}

/// The CDN fallback's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdnSettings {
    /// The proxied Cloudflare name of the server (`CDN_DOMAIN`).
    pub domain: DomainName,
    /// The origin port Cloudflare connects to (`CDN_PORT`).
    pub origin_port: CdnPort,
    /// A clean Cloudflare address for clients to dial instead of `domain` (`CDN_EDGE`).
    pub edge: Option<Host>,
}

/// The CDN origin port: one of Cloudflare's HTTPS ports other than 443, which REALITY holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Integer)
)]
pub struct CdnPort(u16);

impl CdnPort {
    /// The ports Cloudflare proxies HTTPS to, without 443.
    pub const ALLOWED: [u16; 5] = [2053, 2083, 2087, 2096, 8443];

    /// Checks a CDN origin port.
    ///
    /// # Errors
    /// [`ValidationError::CdnPort`] for a port outside [`CdnPort::ALLOWED`].
    pub fn new(port: u16) -> Result<Self, ValidationError> {
        if Self::ALLOWED.contains(&port) {
            Ok(Self(port))
        } else {
            Err(ValidationError::CdnPort(port))
        }
    }

    /// Returns the port.
    pub const fn get(self) -> u16 {
        self.0
    }
}

impl TryFrom<u16> for CdnPort {
    type Error = ValidationError;

    fn try_from(port: u16) -> Result<Self, Self::Error> {
        Self::new(port)
    }
}

impl From<CdnPort> for u16 {
    fn from(port: CdnPort) -> Self {
        port.0
    }
}

/// The WebSocket path of the CDN inbound. gen.py makes it `/` plus 16 hex digits, once.
///
/// It starts with `/` and holds only visible ASCII without `?`, `#`, `%`, `"` or `\`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct CdnPath(String);

impl CdnPath {
    /// Returns the path.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for CdnPath {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let plain = |b: u8| b.is_ascii_graphic() && !b"?#%\"\\".contains(&b);
        let valid = text.len() > 1
            && text.len() <= MAX_CDN_PATH_LEN
            && text.starts_with('/')
            && text.bytes().all(plain);
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(ValidationError::Encoding(EncodedKind::CdnPath))
        }
    }
}

impl fmt::Display for CdnPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_via_text!(CdnPath, as_str);

/// Everything one device needs to run the method, as the agent keeps it.
///
/// Every config the device runs is rendered from it (M2.1). It holds the device's private key
/// in either enrollment model (made by the server, as gen.py does, or made on the device); the
/// bundle file that carries it comes with the enrollment decision (M2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientProfile {
    /// The device itself: name, kind, address and the subnets it publishes.
    pub peer: Peer,
    pub wg_private_key: WgPrivateKey,
    pub vless_uuid: VlessUuid,
    pub server: ServerEndpoint,
    /// The CDN exit route, when the server has it set up.
    pub cdn: Option<CdnEndpoint>,
    /// The routes into the overlay: the overlay network, then every subnet other nodes
    /// publish, in gen.py's order (its `others` list, the WireGuard `AllowedIPs`).
    pub lan_routes: Vec<Ipv4Network>,
    /// The phones on the overlay, in gen.py's order. A node caps its routes toward them at
    /// `app_mtu`.
    pub app_hosts: Vec<HostNumber>,
    pub node_mtu: u16,
    pub app_mtu: u16,
    /// The hub's overlay network; a 0.2.x bundle has none and means [`Overlay::DEFAULT`].
    #[serde(default, skip_serializing_if = "is_default_overlay")]
    pub overlay: Overlay,
}

impl ClientProfile {
    /// Returns this device's own overlay address.
    pub fn address(&self) -> Ipv4Addr {
        self.peer.address(self.overlay)
    }

    /// Returns the exit routes this device can use: REALITY, and the CDN once it is set up.
    pub fn exits(&self) -> Vec<Exit> {
        let mut exits = vec![Exit::Reality];
        if self.cdn.is_some() {
            exits.push(Exit::Cdn);
        }
        exits
    }
}

/// The server's public parameters for the REALITY exit and the WireGuard hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEndpoint {
    /// The server's public IPv4 address.
    pub address: Ipv4Addr,
    pub reality_sni: DomainName,
    pub reality_public_key: RealityPublicKey,
    pub short_id: ShortId,
    /// The hub's WireGuard public key.
    pub wg_public_key: WgPublicKey,
    /// The public REALITY port; a 0.2.x bundle has none and means 443.
    #[serde(
        default = "default_reality_port",
        skip_serializing_if = "is_default_reality_port"
    )]
    pub reality_port: u16,
}

/// What a device needs to dial the CDN exit route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdnEndpoint {
    pub domain: DomainName,
    /// The address to dial instead of `domain`, if set.
    pub edge: Option<Host>,
    pub path: CdnPath,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{peer::DeviceKind, secret::REDACTED};

    fn sample_profile() -> ClientProfile {
        let host = |number| HostNumber::new(number).unwrap();
        let peer = Peer::new(
            "desk-01".parse().unwrap(),
            DeviceKind::Node,
            host(22),
            vec![],
        )
        .unwrap();
        ClientProfile {
            peer,
            wg_private_key: format!("{}d3c=", "d3d3".repeat(10)).parse().unwrap(),
            vless_uuid: "22222222-2222-4222-8222-222222222222".parse().unwrap(),
            server: ServerEndpoint {
                address: Ipv4Addr::new(198, 51, 100, 10),
                reality_sni: "www.example.com".parse().unwrap(),
                reality_public_key: format!("{}IiI", "IiIi".repeat(10)).parse().unwrap(),
                short_id: "0123456789abcdef".parse().unwrap(),
                wg_public_key: format!("{}REQ=", "RERE".repeat(10)).parse().unwrap(),
                reality_port: REALITY_PORT,
            },
            cdn: Some(CdnEndpoint {
                domain: "cdn.example.com".parse().unwrap(),
                edge: Some("104.16.1.1".parse().unwrap()),
                path: "/fedcba9876543210".parse().unwrap(),
            }),
            lan_routes: vec![
                "10.66.0.0/24".parse().unwrap(),
                "192.168.50.0/24".parse().unwrap(),
            ],
            app_hosts: vec![host(23)],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: Overlay::DEFAULT,
        }
    }

    #[test]
    fn test_profile_names_match_gen_py() {
        let names: Vec<_> = Profile::ALL
            .iter()
            .map(|profile| profile.as_str())
            .collect();
        assert_eq!(names, ["lan", "internet", "full"]);
        assert_eq!(
            serde_json::to_string(&Profile::Internet).unwrap(),
            "\"internet\""
        );
        assert!(Profile::Lan.uses_overlay() && !Profile::Lan.uses_internet());
        assert!(Profile::Full.uses_overlay() && Profile::Full.uses_internet());
        assert_eq!(serde_json::to_string(&Exit::Cdn).unwrap(), "\"cdn\"");
    }

    #[test]
    fn test_cdn_port_accepts_only_cloudflare_https_ports() {
        assert_eq!(CdnPort::new(8443).unwrap().get(), 8443);
        assert!(CdnPort::new(443).is_err());
        assert!(serde_json::from_str::<CdnPort>("8080").is_err());
    }

    #[test]
    fn test_cdn_path_checks_its_form() {
        assert_eq!(
            "/fedcba9876543210".parse::<CdnPath>().unwrap().as_str(),
            "/fedcba9876543210"
        );
        for text in ["", "/", "path", "/a b", "/a?b", "/a#b"] {
            assert!(text.parse::<CdnPath>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn test_server_settings_serde_round_trips() {
        let settings = ServerSettings {
            server_address: Ipv4Addr::new(198, 51, 100, 10),
            reality_sni: "www.example.com".parse().unwrap(),
            node_mtu: 60000,
            app_mtu: 9000,
            cdn: Some(CdnSettings {
                domain: "cdn.example.com".parse().unwrap(),
                origin_port: CdnPort::new(8443).unwrap(),
                edge: None,
            }),
            overlay: "10.67.0.0/24".parse().unwrap(),
            reality_port: 8443,
            hub_listen: None,
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(!json.contains("hub_listen"), "{json}");
        assert_eq!(
            serde_json::from_str::<ServerSettings>(&json).unwrap(),
            settings
        );
    }

    #[test]
    fn test_hub_binds_its_own_listen_behind_a_front_else_the_public_port() {
        let mut settings: ServerSettings = serde_json::from_str(
            r#"{"server_address":"198.51.100.10","reality_sni":"www.example.com",
                "node_mtu":60000,"app_mtu":9000,"cdn":null}"#,
        )
        .unwrap();
        assert_eq!(settings.hub_bind().to_string(), "[::]:443");
        assert_eq!(settings.local_port(), 443);
        settings.hub_listen = Some("127.0.0.1:8443".parse().unwrap());
        assert_eq!(settings.hub_bind().to_string(), "127.0.0.1:8443");
        assert_eq!(settings.local_port(), 8443);
        assert_eq!(settings.reality_port, 443);
    }

    #[test]
    fn test_client_profile_serde_round_trips() {
        let profile = sample_profile();
        let json = serde_json::to_string(&profile).unwrap();
        assert_eq!(
            serde_json::from_str::<ClientProfile>(&json).unwrap(),
            profile
        );
        assert_eq!(profile.exits(), [Exit::Reality, Exit::Cdn]);
    }

    #[test]
    fn test_client_profile_default_overlay_and_port_keep_the_0_2_form() {
        let profile = sample_profile();
        let json = serde_json::to_string(&profile).unwrap();
        assert!(
            !json.contains("overlay") && !json.contains("reality_port"),
            "{json}"
        );
        assert_eq!(profile.address(), Ipv4Addr::new(10, 66, 0, 22));

        let mut own = sample_profile();
        own.overlay = "10.67.0.0/24".parse().unwrap();
        own.server.reality_port = 8443;
        let json = serde_json::to_string(&own).unwrap();
        assert!(json.contains(r#""overlay":"10.67.0.0/24""#), "{json}");
        assert!(json.contains(r#""reality_port":8443"#), "{json}");
        assert_eq!(serde_json::from_str::<ClientProfile>(&json).unwrap(), own);
        assert_eq!(own.address(), Ipv4Addr::new(10, 67, 0, 22));
    }

    #[test]
    fn test_client_profile_debug_redacts_every_secret() {
        let profile = sample_profile();
        let debug = format!("{profile:?}");
        for secret in [
            profile.wg_private_key.expose_text(),
            profile.vless_uuid.expose_text(),
            profile.server.short_id.expose_text(),
        ] {
            assert!(!debug.contains(secret.as_str()));
        }
        assert!(debug.contains(REDACTED));
    }
}
