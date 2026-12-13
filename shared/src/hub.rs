//! The hub server's config file: the companion renders it from its database, `groupn-hub` reads
//! it at start and again on SIGHUP. It holds the REALITY key, the short ids and every user's
//! UUID, so it is written root-only (0600) and never logged.

use std::{fmt, net::SocketAddr, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{CdnPath, DomainName, Host, PeerName, REDACTED, RealityPrivateKey, ShortId, VlessUuid};

/// Where the hub's config is installed.
pub const HUB_CONFIG_PATH: &str = "/etc/groupn/hub.json";

/// Everything `groupn-hub` serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubConfig {
    /// The REALITY listener, `[::]:443` on the hub.
    pub listen: SocketAddr,
    /// The name REALITY clients send, the target's own name.
    pub server_name: DomainName,
    /// The real site every connection that is not an authenticated client reaches.
    pub target: HubTarget,
    pub private_key: RealityPrivateKey,
    pub short_ids: Vec<ShortId>,
    /// How far a client's clock may be from the hub's, in seconds; none accepts any time, as
    /// the hub's sing-box config does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_time_difference_secs: Option<u64>,
    /// Where wgframe's datagrams go: the hub's WireGuard, on loopback.
    pub wireguard: SocketAddr,
    pub users: Vec<HubUser>,
    /// The CDN origin, which serves the same users; none when the CDN is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdn: Option<HubCdn>,
}

/// The CDN origin Cloudflare connects to: VLESS over a WebSocket and TLS, with no Vision.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubCdn {
    /// Where the origin listens, `0.0.0.0` and the CDN's origin port on the hub.
    pub listen: SocketAddr,
    /// The WebSocket path, a secret in effect: any other path is refused.
    pub path: CdnPath,
    /// The origin certificate's PEM file, self-signed; Cloudflare does not verify it.
    pub certificate: PathBuf,
    /// The certificate's private key PEM file, root-only. The hub reads the file; the key is
    /// never in this config.
    pub key: PathBuf,
}

impl fmt::Debug for HubCdn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubCdn")
            .field("listen", &self.listen)
            .field("path", &REDACTED)
            .field("certificate", &self.certificate)
            .field("key", &self.key)
            .finish()
    }
}

/// The REALITY target: a host and port the hub dials for every connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubTarget {
    pub host: Host,
    pub port: u16,
}

/// One VLESS user: a peer and its UUID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubUser {
    pub name: PeerName,
    pub uuid: VlessUuid,
}

impl HubConfig {
    /// Reads the file's text.
    ///
    /// # Errors
    /// When the text is not a valid config; the error names a field or position, never a value.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The file's text: pretty JSON with a final newline, so a rendering compares byte for byte.
    ///
    /// # Errors
    /// When serde_json fails, which these types never make it do.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> HubConfig {
        HubConfig {
            listen: "[::]:443".parse().unwrap(),
            server_name: "www.example.com".parse().unwrap(),
            target: HubTarget {
                host: "www.example.com".parse().unwrap(),
                port: 443,
            },
            private_key: RealityPrivateKey::from_bytes([3; 32]),
            short_ids: vec!["0123456789abcdef".parse().unwrap()],
            max_time_difference_secs: None,
            wireguard: "127.0.0.1:51820".parse().unwrap(),
            users: vec![HubUser {
                name: "desk-01".parse().unwrap(),
                uuid: "6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b".parse().unwrap(),
            }],
            cdn: None,
        }
    }

    fn cdn() -> HubCdn {
        HubCdn {
            listen: "0.0.0.0:2053".parse().unwrap(),
            path: "/fedcba9876543210".parse().unwrap(),
            certificate: "/etc/groupn/cdn.crt".into(),
            key: "/etc/groupn/cdn.key".into(),
        }
    }

    #[test]
    fn test_hub_config_round_trips_through_its_text() {
        let config = config();
        let text = config.to_json().unwrap();
        assert!(text.ends_with("}\n"));
        assert!(!text.contains("max_time_difference_secs"));
        assert!(!text.contains("cdn"));
        assert_eq!(HubConfig::from_json(&text).unwrap(), config);
        let limited = HubConfig {
            max_time_difference_secs: Some(90),
            ..config
        };
        let text = limited.to_json().unwrap();
        assert_eq!(HubConfig::from_json(&text).unwrap(), limited);
    }

    #[test]
    fn test_hub_config_round_trips_the_cdn_section() {
        let with_cdn = HubConfig {
            cdn: Some(cdn()),
            ..config()
        };
        let text = with_cdn.to_json().unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value["cdn"],
            serde_json::json!({
                "listen": "0.0.0.0:2053",
                "path": "/fedcba9876543210",
                "certificate": "/etc/groupn/cdn.crt",
                "key": "/etc/groupn/cdn.key",
            })
        );
        assert_eq!(HubConfig::from_json(&text).unwrap(), with_cdn);
        let mut bare = value;
        bare.as_object_mut().unwrap().remove("cdn");
        assert_eq!(HubConfig::from_json(&bare.to_string()).unwrap(), config());
    }

    #[test]
    fn test_hub_config_refuses_unknown_cdn_fields_and_a_bad_path() {
        let text = HubConfig {
            cdn: Some(cdn()),
            ..config()
        }
        .to_json()
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut extra = value.clone();
        extra["cdn"]["certificate_pem"] = "x".into();
        assert!(HubConfig::from_json(&extra.to_string()).is_err());
        let mut missing = value.clone();
        missing["cdn"].as_object_mut().unwrap().remove("key");
        assert!(HubConfig::from_json(&missing.to_string()).is_err());
        let mut bad = value;
        bad["cdn"]["path"] = "no-slash".into();
        assert!(HubConfig::from_json(&bad.to_string()).is_err());
    }

    #[test]
    fn test_hub_config_refuses_unknown_fields_and_bad_keys() {
        let text = config().to_json().unwrap();
        let unknown = text.replacen("{", "{\n  \"extra\": 1,", 1);
        assert!(HubConfig::from_json(&unknown).is_err());
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut bad = value.clone();
        bad["private_key"] = "short".into();
        assert!(HubConfig::from_json(&bad.to_string()).is_err());
        let mut bad = value;
        bad["users"][0]["uuid"] = "not-a-uuid".into();
        let error = HubConfig::from_json(&bad.to_string())
            .unwrap_err()
            .to_string();
        assert!(!error.contains("not-a-uuid"), "{error}");
    }

    #[test]
    fn test_hub_config_debug_hides_the_secrets() {
        let config = HubConfig {
            cdn: Some(cdn()),
            ..config()
        };
        let debug = format!("{config:?}");
        assert!(!debug.contains(config.private_key.expose_text().as_str()));
        assert!(!debug.contains(config.users[0].uuid.expose_text().as_str()));
        assert!(!debug.contains(config.short_ids[0].expose_text().as_str()));
        assert!(!debug.contains("fedcba9876543210"), "{debug}");
        assert!(debug.contains("/etc/groupn/cdn.key"), "{debug}");
    }
}
