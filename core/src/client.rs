//! One device's files: its sing-box profiles (gen.py's `client_profile`, with the routing rules
//! of decision 9 on top) and, for nodes, the WireGuard configs, units and macOS installer.

use shared::{
    ClientProfile, DeviceKind, Exit, Profile, RoutingRule, RuleListKind, RuleLists,
    method::{FRAME_PORT, LOCAL_SING_BOX_TCP_PORT, WG_PORT},
};

use crate::{
    error::Error,
    file::{FileMode, GeneratedFile},
    rules::{self, Run, cidr_text},
    scripts,
    sing_box::{
        self, CDN_EDGE_PORT, ClientConfig, ClientRoute, DIRECT_OUTBOUND, DirectInbound, Dns,
        DnsRule, DnsServer, Endpoint, Inbound, LOCAL, Outbound, OutboundReality, OutboundTls,
        RouteRule, TunInbound, Utls, VISION_FLOW, VlessOutbound, WireguardEndpoint, WireguardPeer,
        WsHeaders, WsTransport,
    },
    wireguard,
};

/// The TUN's own addresses; IPv6 is captured so it cannot bypass the VPN.
const TUN_ADDRESS: [&str; 2] = ["172.19.0.1/30", "fdfe:dcba:9876::1/126"];

/// The FakeIP range of a `lan` profile that captures *always* domains.
const SING_BOX_FAKE_IP_RANGE: &str = "198.18.0.0/15";

const DIRECT: &str = "direct";
const REMOTE: &str = "remote";
const FAKE_IP: &str = "fakeip";
const FRAME_IN: &str = "frame-in";
const LAN_ENDPOINT: &str = "lan";

/// Renders one device's bundle as gen.py writes it under `clients/<name>/`, with `lists` applied
/// to every sing-box profile. With both lists empty, the files are gen.py's.
///
/// # Errors
/// [`Error::Json`] if a profile cannot be encoded.
pub fn client_files(
    profile: &ClientProfile,
    lists: &RuleLists,
) -> Result<Vec<GeneratedFile>, Error> {
    let dir = format!("clients/{}", profile.peer.name());
    let mut files = Vec::new();
    for exit in profile.exits() {
        let suffix = match exit {
            Exit::Reality => "",
            Exit::Cdn => "-cdn",
        };
        for kind in Profile::ALL {
            files.push(GeneratedFile::new(
                format!("{dir}/sing-box-{kind}{suffix}.json"),
                sing_box_profile(profile, kind, exit, lists)?,
                FileMode::Secret,
            ));
        }
    }
    if profile.peer.kind() == DeviceKind::Node {
        let (plain, linux) = wireguard::node_confs(profile);
        files.extend([
            GeneratedFile::new(format!("{dir}/wg0.conf"), plain, FileMode::Secret),
            GeneratedFile::new(format!("{dir}/wg0-linux.conf"), linux, FileMode::Secret),
            GeneratedFile::new(
                format!("{dir}/macos/install.sh"),
                scripts::macos_install(),
                FileMode::Executable,
            ),
            GeneratedFile::new(
                format!("{dir}/wgframe.service"),
                scripts::client_wgframe_unit(),
                FileMode::Public,
            ),
            GeneratedFile::new(
                format!("{dir}/sing-box.service"),
                scripts::client_sing_box_unit(),
                FileMode::Public,
            ),
        ]);
    }
    Ok(files)
}

/// Renders one sing-box profile: `kind` over `exit`, with `lists` applied.
///
/// # Errors
/// [`Error::CdnNotSetUp`] for the CDN exit on a device without one; [`Error::Json`] if the
/// profile cannot be encoded.
pub fn sing_box_profile(
    profile: &ClientProfile,
    kind: Profile,
    exit: Exit,
    lists: &RuleLists,
) -> Result<String, Error> {
    let outbound = exit_outbound(profile, exit).ok_or(Error::CdnNotSetUp)?;
    sing_box::to_json(&client_config(profile, kind, exit, outbound, lists))
}

fn exit_outbound(profile: &ClientProfile, exit: Exit) -> Option<VlessOutbound> {
    let utls = Utls {
        enabled: true,
        fingerprint: "chrome",
    };
    let uuid = profile.vless_uuid.expose_text().to_string();
    match exit {
        Exit::Reality => {
            let server = &profile.server;
            Some(VlessOutbound {
                tag: exit.as_str(),
                server: server.address.to_string(),
                server_port: server.reality_port,
                uuid,
                flow: Some(VISION_FLOW),
                domain_resolver: None,
                tls: OutboundTls {
                    enabled: true,
                    server_name: server.reality_sni.to_string(),
                    utls,
                    reality: Some(OutboundReality {
                        enabled: true,
                        public_key: server.reality_public_key.to_text(),
                        short_id: server.short_id.expose_text().to_string(),
                    }),
                },
                transport: None,
            })
        }
        Exit::Cdn => profile.cdn.as_ref().map(|cdn| VlessOutbound {
            tag: exit.as_str(),
            server: cdn
                .edge
                .as_ref()
                .map_or_else(|| cdn.domain.to_string(), ToString::to_string),
            server_port: CDN_EDGE_PORT,
            uuid,
            flow: None,
            domain_resolver: Some(LOCAL),
            tls: OutboundTls {
                enabled: true,
                server_name: cdn.domain.to_string(),
                utls,
                reality: None,
            },
            transport: Some(WsTransport {
                kind: "ws",
                path: cdn.path.as_str().to_owned(),
                headers: Some(WsHeaders {
                    host: cdn.domain.to_string(),
                }),
            }),
        }),
    }
}

fn base_tun(mtu: u16) -> TunInbound {
    TunInbound {
        tag: "tun-in",
        address: TUN_ADDRESS,
        mtu,
        auto_route: true,
        stack: "mixed",
        route_address: None,
        strict_route: None,
        route_exclude_address: None,
    }
}

/// gen.py's `client_profile`:
/// - `lan`: only the overlay uses the VPN; the internet stays direct;
/// - `internet`: all internet through REALITY (never through WireGuard), and no overlay;
/// - `full`: the overlay through WireGuard and all internet through REALITY.
///
/// The rules sit after the method's own rules and before `ip_is_private`, most specific first,
/// so the first match is the most specific entry. `internet` and `full` capture everything
/// already; `lan` captures the *always* entries only when there are some.
fn client_config(
    profile: &ClientProfile,
    kind: Profile,
    exit: Exit,
    outbound: VlessOutbound,
    lists: &RuleLists,
) -> ClientConfig {
    // These files are for sing-box, which gets no per-application and no port rules from them,
    // and which knows this one hub alone.
    let lists = &lists
        .filtered(|entry| !entry.rule.is_app() && !entry.rule.is_port() && entry.via.is_none());
    let tag = exit.as_str();
    let node = profile.peer.kind() == DeviceKind::Node;
    let want_lan = kind.uses_overlay();
    let want_net = kind.uses_internet();
    let lan_routes: Vec<String> = profile.lan_routes.iter().map(ToString::to_string).collect();

    let entries = rules::most_specific_first(lists);
    let runs = rules::runs(&entries);
    let has_always = !lists.list(RuleListKind::Always).is_empty();
    let has_domains = entries.iter().any(|entry| entry.rule.is_domain());
    let never_domains = !rules::domain_names(lists, RuleListKind::Never).is_empty();
    let lan_capture = !want_net && has_always;
    let fake_ip = lan_capture && !rules::domain_names(lists, RuleListKind::Always).is_empty();
    let apply_rules = if want_net {
        !lists.is_empty()
    } else {
        has_always
    };

    let mut inbounds = Vec::new();
    let mut endpoints = Vec::new();
    let mut route_rules = Vec::new();

    if want_lan && node {
        inbounds.push(Inbound::Direct(DirectInbound {
            tag: FRAME_IN,
            listen: "127.0.0.1",
            listen_port: LOCAL_SING_BOX_TCP_PORT,
            network: "tcp",
            override_address: "127.0.0.1",
            override_port: FRAME_PORT,
        }));
        route_rules.push(RouteRule {
            inbound: Some([FRAME_IN]),
            outbound: Some(tag),
            ..RouteRule::default()
        });
    }
    if want_lan && !node {
        endpoints.push(Endpoint::Wireguard(WireguardEndpoint {
            tag: LAN_ENDPOINT,
            mtu: profile.app_mtu,
            address: [format!("{}/32", profile.address())],
            private_key: profile.wg_private_key.expose_text().to_string(),
            peers: [WireguardPeer {
                address: "127.0.0.1",
                port: WG_PORT,
                public_key: profile.server.wg_public_key.to_text(),
                allowed_ips: lan_routes.clone(),
                persistent_keepalive_interval: 25,
            }],
            detour: tag,
        }));
    }

    let mut tun = None;
    if !node && kind == Profile::Lan {
        tun = Some(TunInbound {
            route_address: Some(lan_routes.clone()),
            ..base_tun(profile.app_mtu)
        });
    } else if want_net {
        tun = Some(TunInbound {
            strict_route: Some(true),
            route_exclude_address: (node && want_lan).then(|| lan_routes.clone()),
            ..base_tun(profile.app_mtu)
        });
    }
    if want_net {
        let excluded: Vec<String> = rules::excludable_never_networks(lists)
            .into_iter()
            .map(cidr_text)
            .collect();
        if let Some(tun) = tun.as_mut().filter(|_| !excluded.is_empty()) {
            tun.route_exclude_address
                .get_or_insert_with(Vec::new)
                .extend(excluded);
        }
    }
    if lan_capture {
        let mut capture: Vec<String> = rules::networks(lists, RuleListKind::Always)
            .into_iter()
            .map(cidr_text)
            .collect();
        if fake_ip {
            capture.push(SING_BOX_FAKE_IP_RANGE.to_owned());
        }
        tun.get_or_insert_with(|| base_tun(profile.app_mtu))
            .route_address
            .get_or_insert_with(Vec::new)
            .extend(capture);
    }
    inbounds.extend(tun.map(Inbound::Tun));

    let mut dns = None;
    if want_net {
        dns = Some(Dns {
            servers: vec![DnsServer::Https {
                tag: REMOTE,
                server: "1.1.1.1",
                detour: tag,
            }],
            rules: None,
            final_server: Some(REMOTE),
            strategy: Some("ipv4_only"),
        });
        // The server has no IPv6: refusing it before the sniff makes the TUN answer with a
        // reset, so apps fall back to IPv4 at once.
        let mut prefix = vec![
            RouteRule {
                ip_version: Some(6),
                port: Some([53]),
                ..RouteRule::action("hijack-dns")
            },
            RouteRule {
                ip_version: Some(6),
                ..RouteRule::action("reject")
            },
            RouteRule::action("sniff"),
            RouteRule::hijack_dns(),
        ];
        prefix.append(&mut route_rules);
        route_rules = prefix;
    }
    if want_lan && !node {
        route_rules.push(RouteRule {
            ip_cidr: Some(lan_routes),
            outbound: Some(LAN_ENDPOINT),
            ..RouteRule::default()
        });
    }
    if apply_rules {
        if lan_capture && has_domains {
            route_rules.push(RouteRule::action("sniff"));
        }
        if fake_ip {
            route_rules.push(RouteRule::hijack_dns());
        }
        route_rules.extend(runs.iter().map(|run| entry_rule(run, tag)));
        if want_net && never_domains {
            let dns = dns.get_or_insert_with(Dns::default);
            dns.ensure_local();
            dns.rules = Some(dns_rules(&runs, REMOTE, LOCAL));
        }
        if fake_ip {
            let mut fake = Dns {
                servers: vec![DnsServer::Fakeip {
                    tag: FAKE_IP,
                    inet4_range: SING_BOX_FAKE_IP_RANGE,
                }],
                rules: Some(dns_rules(&runs, FAKE_IP, LOCAL)),
                final_server: Some(LOCAL),
                strategy: None,
            };
            fake.ensure_local();
            dns = Some(fake);
        }
    }
    if want_net {
        route_rules.push(RouteRule {
            ip_is_private: Some(true),
            outbound: Some(DIRECT),
            ..RouteRule::default()
        });
    }

    let final_outbound = if want_net || (node && kind == Profile::Lan) {
        tag
    } else {
        DIRECT
    };
    let mut route = ClientRoute {
        rules: route_rules,
        final_outbound,
        auto_detect_interface: true,
        default_domain_resolver: None,
    };
    if outbound.domain_resolver.is_some() {
        dns.get_or_insert_with(Dns::default).ensure_local();
        route.default_domain_resolver = Some(LOCAL);
    }

    ClientConfig {
        inbounds,
        outbounds: [Outbound::Vless(Box::new(outbound)), DIRECT_OUTBOUND],
        endpoints,
        dns,
        dns_after_route: !want_net,
        route,
    }
}

/// Splits a run's domain entries into sing-box's exact and suffix lists.
fn domain_lists(run: &Run<'_>) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let pick = |exact: bool| {
        let names: Vec<String> = run
            .rules
            .iter()
            .filter_map(|rule| match rule {
                RoutingRule::Domain(name) if exact => Some(name.to_string()),
                RoutingRule::DomainSuffix(name) if !exact => Some(name.to_string()),
                _ => None,
            })
            .collect();
        (!names.is_empty()).then_some(names)
    };
    (pick(true), pick(false))
}

fn entry_rule(run: &Run<'_>, tag: &'static str) -> RouteRule {
    let outbound = Some(match run.list {
        RuleListKind::Always => tag,
        RuleListKind::Never => DIRECT,
    });
    if run.is_domains() {
        let (domain, domain_suffix) = domain_lists(run);
        RouteRule {
            domain,
            domain_suffix,
            outbound,
            ..RouteRule::default()
        }
    } else {
        let ip_cidr = run
            .rules
            .iter()
            .filter_map(|rule| rules::network(rule))
            .map(cidr_text)
            .collect();
        RouteRule {
            ip_cidr: Some(ip_cidr),
            outbound,
            ..RouteRule::default()
        }
    }
}

/// DNS rules for the domain runs, most specific first: *always* names to `always_server`,
/// *never* names to `never_server`.
fn dns_rules(
    runs: &[Run<'_>],
    always_server: &'static str,
    never_server: &'static str,
) -> Vec<DnsRule> {
    runs.iter()
        .filter(|run| run.is_domains())
        .map(|run| {
            let (domain, domain_suffix) = domain_lists(run);
            DnsRule {
                domain,
                domain_suffix,
                server: match run.list {
                    RuleListKind::Always => always_server,
                    RuleListKind::Never => never_server,
                },
            }
        })
        .collect()
}
