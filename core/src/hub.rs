//! The hub's own server files (v0.2 Phase 2): `hub.json` for `groupn-hub` and its systemd unit,
//! rendered from the same settings, keys and peers as `sing-box.json`. They are not part of
//! gen.py's tree.

use std::net::{Ipv4Addr, SocketAddr};

use shared::{
    CdnKeys, CdnSettings, ClientKeys, Host, Peer, ServerKeys, ServerSettings,
    hub::{HUB_CONFIG_PATH, HubCdn, HubConfig, HubTarget, HubUser},
    method::{REALITY_PORT, WG_PORT},
};

use crate::{
    error::Error,
    file::{FileMode, GeneratedFile},
    scripts,
    server::{self, CDN_CERT_PATH, CDN_KEY_PATH},
};

/// The `out/` path of the CDN fallback's firewall unit, the same under both engines.
const CDN_FIREWALL_UNIT: &str = "server/cdn-firewall.service";

/// The `out/` path of the hub server's config.
pub const HUB_CONF: &str = "server/hub.json";

/// The `out/` path of the hub server's unit.
pub const HUB_UNIT: &str = "server/groupn-hub.service";

/// The hub server's config: REALITY on `[::]` and the settings' REALITY port (443 as sing-box
/// listened, unless 443 is taken on the host), or on the hub's own local address behind a front
/// such as nginx, the target (port 443) and server name
/// from `REALITY_SNI`, the server's key and short id, and one user per active peer. With the CDN
/// on, the origin listens as sing-box's `cdn-in` does: `0.0.0.0` on the origin port, with the
/// secret path and the installed certificate and key, for the same users.
pub(crate) fn hub_config(
    settings: &ServerSettings,
    keys: &ServerKeys,
    cdn: Option<(&CdnSettings, &CdnKeys)>,
    peers: &[(&Peer, &ClientKeys)],
) -> HubConfig {
    HubConfig {
        listen: settings.hub_bind(),
        server_name: settings.reality_sni.clone(),
        target: HubTarget {
            host: Host::Domain(settings.reality_sni.clone()),
            port: REALITY_PORT,
        },
        private_key: keys.reality_private_key.clone(),
        short_ids: vec![keys.short_id.clone()],
        max_time_difference_secs: None,
        wireguard: SocketAddr::from((Ipv4Addr::LOCALHOST, WG_PORT)),
        users: peers
            .iter()
            .map(|(peer, client)| HubUser {
                name: peer.name().clone(),
                uuid: client.vless_uuid.clone(),
            })
            .collect(),
        cdn: cdn.map(|(cdn, cdn_keys)| HubCdn {
            listen: SocketAddr::from((Ipv4Addr::UNSPECIFIED, cdn.origin_port.get())),
            path: cdn_keys.path.clone(),
            certificate: CDN_CERT_PATH.into(),
            key: CDN_KEY_PATH.into(),
        }),
    }
}

/// The unit, in the shape of gen.py's others, running the binary at `binary` (an absolute path),
/// with a reload that rereads `hub.json` without dropping live connections.
pub(crate) fn hub_unit(binary: &str) -> String {
    format!(
        "[Unit]\nDescription=GrouPN hub (REALITY server)\nAfter=network-online.target\n\
         Wants=network-online.target\n\n[Service]\n\
         ExecStart={binary} run --config {HUB_CONFIG_PATH}\n\
         ExecReload=/bin/kill -HUP $MAINPID\nRestart=always\nRestartSec=2\nLimitNOFILE=65535\n\n\
         [Install]\nWantedBy=multi-user.target\n"
    )
}

/// Renders `server/hub.json` (0600) and `server/groupn-hub.service`, which runs `binary`.
pub(crate) fn hub_files(
    settings: &ServerSettings,
    keys: &ServerKeys,
    cdn: Option<(&CdnSettings, &CdnKeys)>,
    peers: &[(&Peer, &ClientKeys)],
    binary: &str,
) -> Result<Vec<GeneratedFile>, Error> {
    let config = hub_config(settings, keys, cdn, peers).to_json()?;
    Ok(vec![
        GeneratedFile::new(HUB_CONF, config, FileMode::Secret),
        GeneratedFile::new(HUB_UNIT, hub_unit(binary), FileMode::Public),
    ])
}

/// The files of gen.py's `server/` the hub server keeps: the WireGuard config and the CDN
/// origin's certificate, key, firewall script and firewall unit.
const KEPT_FROM_GEN_PY: [&str; 5] = [
    "server/wg0.conf",
    "server/cdn.crt",
    "server/cdn.key",
    "server/cdn-firewall.sh",
    "server/cdn-firewall.service",
];

/// Renders the whole `server/` set of a hub that runs `groupn-hub` in sing-box's place: gen.py's
/// files it keeps, with the firewall unit ordered before `groupn-hub.service`, then `hub.json`
/// and its unit. It has no `sing-box.json`, `sing-box.service` or `wgframe.service`, since the
/// hub server carries the WireGuard frames itself. The unit runs `binary`.
pub(crate) fn hub_server_files(
    settings: &ServerSettings,
    keys: &ServerKeys,
    cdn: Option<(&CdnSettings, &CdnKeys)>,
    peers: &[(&Peer, &ClientKeys)],
    binary: &str,
) -> Result<Vec<GeneratedFile>, Error> {
    let mut files: Vec<GeneratedFile> = server::server_files(settings, keys, cdn, peers)?
        .into_iter()
        .filter(|file| KEPT_FROM_GEN_PY.contains(&file.path.as_str()))
        .map(|file| {
            if file.path == CDN_FIREWALL_UNIT {
                GeneratedFile::new(file.path, scripts::hub_cdn_firewall_unit(), file.mode)
            } else {
                file
            }
        })
        .collect();
    files.extend(hub_files(settings, keys, cdn, peers, binary)?);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hub_firewall_unit_is_gen_py_ordered_before_the_hub() {
        let unit = scripts::hub_cdn_firewall_unit();
        assert!(unit.contains("Before=groupn-hub.service\n"));
        assert!(!unit.contains("sing-box"));
        assert_eq!(
            unit.replace("groupn-hub", "sing-box"),
            scripts::CDN_FIREWALL_UNIT
        );
    }

    #[test]
    fn test_hub_unit_runs_the_config_and_reloads_on_hangup() {
        let unit = hub_unit("/usr/local/bin/groupn-hub");
        assert!(
            unit.contains(
                "ExecStart=/usr/local/bin/groupn-hub run --config /etc/groupn/hub.json\n"
            )
        );
        assert!(unit.contains("ExecReload=/bin/kill -HUP $MAINPID\n"));
        assert!(unit.ends_with("WantedBy=multi-user.target\n"));
    }

    #[test]
    fn test_hub_unit_runs_the_binary_it_is_given_and_changes_nothing_else() {
        let local = hub_unit("/usr/local/bin/groupn-hub");
        let packaged = hub_unit("/usr/bin/groupn-hub");
        assert!(packaged.contains("ExecStart=/usr/bin/groupn-hub run --config "));
        assert!(!packaged.contains("/usr/local"));
        assert_eq!(
            packaged.replace("/usr/bin/groupn-hub", "/usr/local/bin/groupn-hub"),
            local
        );
    }
}
