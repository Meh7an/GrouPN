//! The server's files under `server/`: sing-box, the WireGuard hub, the units and the CDN
//! origin's certificate and firewall.

use shared::{
    CdnKeys, CdnSettings, ClientKeys, Peer, ServerKeys, ServerSettings,
    method::{FRAME_PORT, REALITY_PORT, WG_PORT},
};

use crate::{
    error::Error,
    file::{FileMode, GeneratedFile},
    scripts,
    sing_box::{
        self, DIRECT_OUTBOUND, Dns, DnsServer, DomainResolver, Handshake, Inbound, InboundReality,
        InboundTls, LOCAL, LOG, RouteRule, ServerConfig, ServerRoute, VISION_FLOW, VlessInbound,
        VlessUser, WsTransport,
    },
    wireguard,
};

pub(crate) const CDN_CERT_PATH: &str = "/etc/groupn/cdn.crt";
pub(crate) const CDN_KEY_PATH: &str = "/etc/groupn/cdn.key";

/// Renders `server/` in gen.py's order. `cdn` holds the CDN keys when the CDN is on.
pub(crate) fn server_files(
    settings: &ServerSettings,
    keys: &ServerKeys,
    cdn: Option<(&CdnSettings, &CdnKeys)>,
    peers: &[(&Peer, &ClientKeys)],
) -> Result<Vec<GeneratedFile>, Error> {
    let mut files = Vec::new();
    let mut inbounds = vec![reality_inbound(settings, keys, peers)];
    if let Some((cdn, cdn_keys)) = cdn {
        inbounds.push(cdn_inbound(cdn, cdn_keys, peers));
        files.extend([
            GeneratedFile::new(
                "server/cdn.crt",
                cdn_keys.certificate.as_str(),
                FileMode::Public,
            ),
            GeneratedFile::new(
                "server/cdn.key",
                cdn_keys.private_key.expose_text(),
                FileMode::Secret,
            ),
            GeneratedFile::new(
                "server/cdn-firewall.sh",
                scripts::cdn_firewall(cdn.origin_port),
                FileMode::Executable,
            ),
            GeneratedFile::new(
                "server/cdn-firewall.service",
                scripts::CDN_FIREWALL_UNIT,
                FileMode::Public,
            ),
        ]);
    }

    let config = ServerConfig {
        log: LOG,
        inbounds,
        outbounds: [DIRECT_OUTBOUND],
        dns: Dns {
            servers: vec![DnsServer::Local { tag: LOCAL }],
            strategy: Some("ipv4_only"),
            ..Dns::default()
        },
        route: ServerRoute {
            default_domain_resolver: DomainResolver {
                server: LOCAL,
                strategy: "ipv4_only",
            },
            rules: [
                loopback_port_rule(FRAME_PORT, "tcp"),
                loopback_port_rule(WG_PORT, "udp"),
                RouteRule {
                    ip_cidr: Some(vec!["127.0.0.0/8".to_owned(), "::1/128".to_owned()]),
                    ..RouteRule::action("reject")
                },
            ],
            final_outbound: "direct",
        },
    };
    let wg_peers: Vec<_> = peers
        .iter()
        .map(|(peer, client)| (*peer, &client.wg_public_key))
        .collect();
    files.extend([
        GeneratedFile::new(
            "server/sing-box.json",
            sing_box::to_json(&config)?,
            FileMode::Secret,
        ),
        GeneratedFile::new(
            "server/wg0.conf",
            wireguard::server_conf(
                &keys.wg_private_key,
                settings.node_mtu,
                settings.app_mtu,
                &wg_peers,
            ),
            FileMode::Secret,
        ),
        GeneratedFile::new(
            "server/wgframe.service",
            scripts::server_wgframe_unit(),
            FileMode::Public,
        ),
        GeneratedFile::new(
            "server/sing-box.service",
            scripts::server_sing_box_unit(),
            FileMode::Public,
        ),
    ]);
    Ok(files)
}

/// Lets only the loopback wgframe and WireGuard ports through to `direct`.
fn loopback_port_rule(port: u16, network: &'static str) -> RouteRule {
    RouteRule {
        ip_cidr: Some(vec!["127.0.0.1/32".to_owned()]),
        port: Some([port]),
        network: Some([network]),
        outbound: Some("direct"),
        ..RouteRule::default()
    }
}

fn users(peers: &[(&Peer, &ClientKeys)], flow: Option<&'static str>) -> Vec<VlessUser> {
    peers
        .iter()
        .map(|(peer, client)| VlessUser {
            name: peer.name().to_string(),
            uuid: client.vless_uuid.expose_text().to_string(),
            flow,
        })
        .collect()
}

fn reality_inbound(
    settings: &ServerSettings,
    keys: &ServerKeys,
    peers: &[(&Peer, &ClientKeys)],
) -> Inbound {
    let sni = settings.reality_sni.to_string();
    Inbound::Vless(VlessInbound {
        tag: "reality-in",
        listen: "::",
        listen_port: REALITY_PORT,
        users: users(peers, Some(VISION_FLOW)),
        tls: InboundTls {
            enabled: true,
            server_name: sni.clone(),
            reality: Some(InboundReality {
                enabled: true,
                handshake: Handshake {
                    server: sni,
                    server_port: REALITY_PORT,
                },
                private_key: keys.reality_private_key.expose_text().to_string(),
                short_id: [keys.short_id.expose_text().to_string()],
            }),
            certificate_path: None,
            key_path: None,
        },
        transport: None,
    })
}

fn cdn_inbound(cdn: &CdnSettings, keys: &CdnKeys, peers: &[(&Peer, &ClientKeys)]) -> Inbound {
    Inbound::Vless(VlessInbound {
        tag: "cdn-in",
        listen: "0.0.0.0",
        listen_port: cdn.origin_port.get(),
        users: users(peers, None),
        tls: InboundTls {
            enabled: true,
            server_name: cdn.domain.to_string(),
            reality: None,
            certificate_path: Some(CDN_CERT_PATH),
            key_path: Some(CDN_KEY_PATH),
        },
        transport: Some(WsTransport {
            kind: "ws",
            path: keys.path.as_str().to_owned(),
            headers: None,
        }),
    })
}
