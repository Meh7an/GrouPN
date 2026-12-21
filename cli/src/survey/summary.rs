//! The survey report as a short summary for the operator.

use std::fmt::Write as _;

use shared::survey::{
    FirewallKind, HUB_PORTS, Listener, OwnerEvidence, ProviderKind, SudoVerdict, SurveyReport,
    Transport, VpnKind, WebServerKind,
};

/// Writes the summary, ending with a newline.
pub fn write(report: &SurveyReport) -> String {
    let mut out = String::new();
    host(&mut out, report);
    ports(&mut out, report);
    software(&mut out, report);
    firewall(&mut out, report);
    forwarding(&mut out, report);
    reality(&mut out, report);
    if !report.notes.is_empty() {
        out.push_str("\nNotes\n");
        for note in &report.notes {
            let _ = writeln!(out, "  - {note}");
        }
    }
    out
}

fn host(out: &mut String, report: &SurveyReport) {
    let system = &report.system;
    let os = system.os_name.as_deref().unwrap_or("unknown OS");
    let arch = system.arch.as_deref().unwrap_or("unknown architecture");
    let mut place = Vec::new();
    if let Some(virt) = system
        .virtualization
        .as_deref()
        .filter(|virt| *virt != "none")
    {
        place.push(virt.to_owned());
    }
    if let Some(kind) = report.provider.kind {
        place.push(provider_name(kind).to_owned());
    }
    let init = system.init.as_deref().unwrap_or("unknown init");
    let place = if place.is_empty() {
        String::new()
    } else {
        format!(" ({})", place.join(", "))
    };
    let _ = writeln!(out, "{}: {os}, {arch}{place}, {init}", report.host);
    let mut machine = Vec::new();
    if let Some(total) = system.memory_total_mib {
        let free = system
            .memory_available_mib
            .map(|free| format!(", {free} available"))
            .unwrap_or_default();
        machine.push(format!("memory {total} MiB{free}"));
    }
    for disk in &system.disks {
        machine.push(format!(
            "disk {} {:.1} GiB, {:.1} free",
            disk.mount,
            gib(disk.size_mib),
            gib(disk.available_mib)
        ));
    }
    let clock = &system.clock;
    machine.push(match (clock.synchronized, clock.offset_seconds) {
        (_, Some(offset)) if offset.abs() > 5 => format!("clock {offset:+} s off"),
        (Some(true), _) => "clock synchronized".to_owned(),
        (Some(false), _) => "clock not synchronized".to_owned(),
        (None, _) => "clock sync unknown".to_owned(),
    });
    let _ = writeln!(out, "  {}", machine.join("; "));
    let user = system.user.as_deref().unwrap_or("?");
    let sudo = match report.sudo.verdict {
        SudoVerdict::Root => "running as root",
        SudoVerdict::Likely => "passwordless sudo likely",
        SudoVerdict::Possible => "sudo possible, may ask a password",
        SudoVerdict::Unknown => "sudo unknown, no admin group or readable rule",
        SudoVerdict::NotInstalled => "sudo not installed",
    };
    let _ = writeln!(
        out,
        "  survey account {user}: {sudo}; sudo itself was not run"
    );
}

fn gib(mib: u64) -> f64 {
    mib as f64 / 1024.0
}

fn provider_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Oracle => "Oracle Cloud",
        ProviderKind::Aws => "AWS",
        ProviderKind::Google => "Google Cloud",
        ProviderKind::Azure => "Azure",
        ProviderKind::Hetzner => "Hetzner",
        ProviderKind::DigitalOcean => "DigitalOcean",
        ProviderKind::Other => "a cloud provider",
    }
}

fn ports(out: &mut String, report: &SurveyReport) {
    out.push_str("\nPorts a hub needs\n");
    for (transport, port) in HUB_PORTS {
        let listeners = report.listeners_on(transport, port);
        let protocol = match transport {
            Transport::Tcp => "tcp",
            Transport::Udp => "udp",
        };
        let _ = writeln!(out, "  {protocol} {port:<6} {}", port_state(&listeners));
    }
}

fn port_state(listeners: &[&Listener]) -> String {
    let Some(first) = listeners.first() else {
        return "free".to_owned();
    };
    let addresses: Vec<String> = listeners
        .iter()
        .map(|listener| listener.address.to_string())
        .collect();
    let owner = match &first.owner {
        Some(owner) => {
            let how = match owner.evidence {
                OwnerEvidence::Seen => "seen",
                OwnerEvidence::Inferred => "inferred",
            };
            format!("{} ({how}: {})", owner.process, owner.basis)
        }
        None => match &first.user {
            Some(user) => format!("a process of {user}, not identified without root"),
            None => "an unidentified process".to_owned(),
        },
    };
    format!("taken by {owner}, on {}", addresses.join(" and "))
}

fn software(out: &mut String, report: &SurveyReport) {
    out.push('\n');
    let servers: Vec<String> = report
        .web_servers
        .iter()
        .map(|server| {
            let name = match server.kind {
                WebServerKind::Nginx => "nginx",
                WebServerKind::Caddy => "caddy",
                WebServerKind::Apache => "apache",
                WebServerKind::Haproxy => "haproxy",
                WebServerKind::Traefik => "traefik",
            };
            let sites: Vec<String> = server
                .sites
                .iter()
                .map(|site| {
                    let names = if site.names.is_empty() {
                        "-".to_owned()
                    } else {
                        site.names.join(" ")
                    };
                    format!("{names} [{}]", site.listens.join(", "))
                })
                .collect();
            let sites = if sites.is_empty() {
                String::new()
            } else {
                format!("; sites {}", sites.join("; "))
            };
            format!(
                "{name}{}{}{sites}",
                version(&server.version),
                running(server.running)
            )
        })
        .collect();
    line(out, "Web servers", &servers);
    let mut engines = Vec::new();
    for (name, engine) in [
        ("docker", &report.containers.docker),
        ("podman", &report.containers.podman),
    ] {
        let Some(engine) = engine else {
            continue;
        };
        let listed = if engine.listed {
            let names: Vec<&str> = engine
                .containers
                .iter()
                .map(|container| container.name.as_str())
                .collect();
            format!(", {} container(s) {}", names.len(), names.join(" "))
        } else {
            ", containers not listed".to_owned()
        };
        engines.push(format!(
            "{name}{}{}{listed}",
            version(&engine.version),
            running(engine.running)
        ));
    }
    line(out, "Containers", &engines);
    let stacks: Vec<String> = report
        .vpn_stacks
        .iter()
        .map(|stack| {
            let name = match stack.kind {
                VpnKind::Xray => "xray",
                VpnKind::SingBox => "sing-box",
                VpnKind::V2ray => "v2ray",
                VpnKind::Hysteria => "hysteria",
                VpnKind::WireGuard => "WireGuard",
                VpnKind::OpenVpn => "OpenVPN",
                VpnKind::XUi => "x-ui",
                VpnKind::Marzban => "Marzban",
                VpnKind::Outline => "Outline",
                VpnKind::Tailscale => "Tailscale",
                VpnKind::SoftEther => "SoftEther",
                VpnKind::Ipsec => "IPsec",
            };
            let interfaces = if stack.interfaces.is_empty() {
                String::new()
            } else {
                format!(" ({})", stack.interfaces.join(", "))
            };
            let groupn = if stack.part_of_groupn {
                ", GrouPN's own"
            } else {
                ""
            };
            format!(
                "{name}{}{}{interfaces}{groupn}",
                version(&stack.version),
                running(stack.running)
            )
        })
        .collect();
    line(out, "VPN stacks", &stacks);
    let groupn = report.groupn.as_ref().map(|install| {
        let mut parts = Vec::new();
        if let Some(server) = &install.server_version {
            parts.push(format!("groupn-server {server}"));
        }
        if let Some(hub) = &install.hub_version {
            parts.push(format!("groupn-hub {hub}"));
        }
        for unit in &install.units {
            let state = unit.active.as_deref().unwrap_or("not loaded");
            parts.push(format!("{} {state}", unit.name));
        }
        parts.join(", ")
    });
    line(out, "GrouPN", groupn.as_slice());
}

fn version(version: &Option<String>) -> String {
    version
        .as_deref()
        .map(|version| format!(" {version}"))
        .unwrap_or_default()
}

fn running(running: bool) -> &'static str {
    if running { ", running" } else { ", stopped" }
}

fn line(out: &mut String, label: &str, items: &[String]) {
    let text = if items.is_empty() {
        "none".to_owned()
    } else {
        items.join("; ")
    };
    let _ = writeln!(out, "{label:<12} {text}");
}

fn firewall(out: &mut String, report: &SurveyReport) {
    let mut items: Vec<String> = report
        .firewall
        .tools
        .iter()
        .map(|tool| {
            let name = match tool.kind {
                FirewallKind::Nftables => "nftables",
                FirewallKind::Iptables => "iptables",
                FirewallKind::Ufw => "ufw",
                FirewallKind::Firewalld => "firewalld",
            };
            let state = match tool.active {
                Some(true) => "on",
                Some(false) => "off",
                None => "state unknown",
            };
            format!("{name} {state}")
        })
        .collect();
    if let Some(rules) = &report.firewall.saved_rules {
        let mut saved = format!("{}:", rules.file);
        match &rules.input_catch_all {
            Some(rule) => {
                let open: Vec<String> = rules
                    .input_open_tcp
                    .iter()
                    .map(|port| format!("tcp {port}"))
                    .chain(
                        rules
                            .input_open_udp
                            .iter()
                            .map(|port| format!("udp {port}")),
                    )
                    .collect();
                let _ = write!(saved, " INPUT ends in `{rule}`, open before it: {}", {
                    if open.is_empty() {
                        "nothing".to_owned()
                    } else {
                        open.join(", ")
                    }
                });
            }
            None => saved.push_str(" INPUT has no catch-all"),
        }
        if let Some(rule) = &rules.forward_catch_all {
            let _ = write!(
                saved,
                "; FORWARD ends in `{rule}` (blocks device-to-device)"
            );
        }
        items.push(saved);
    }
    line(out, "Firewall", &items);
}

fn forwarding(out: &mut String, report: &SurveyReport) {
    let forwarding = &report.forwarding;
    let mut items = vec![match forwarding.ipv4 {
        Some(true) => "net.ipv4.ip_forward = 1".to_owned(),
        Some(false) => "net.ipv4.ip_forward = 0 (a hub needs 1)".to_owned(),
        None => "net.ipv4.ip_forward unknown".to_owned(),
    }];
    if !forwarding.persisted.is_empty() {
        items.push(format!("set in {}", forwarding.persisted.join(", ")));
    }
    let apparmor = &forwarding.apparmor;
    if apparmor.enabled == Some(true) {
        let profile = if apparmor.wg_quick_profiles.is_empty() {
            "no wg-quick profile"
        } else {
            "wg-quick profile present"
        };
        let denials = match &apparmor.log_source {
            Some(_) if apparmor.ip_forward_denials.is_empty() => {
                "no ip_forward denial in this boot".to_owned()
            }
            Some(source) => format!(
                "{} ip_forward denial(s) in this boot ({source})",
                apparmor.ip_forward_denials.len()
            ),
            None => "kernel log unreadable".to_owned(),
        };
        items.push(format!("AppArmor on, {profile}, {denials}"));
    }
    line(out, "Forwarding", &items);
}

fn reality(out: &mut String, report: &SurveyReport) {
    let probe = &report.reality;
    let mut items = Vec::new();
    match probe.tls13 {
        Some(true) => items.push("TLS 1.3".to_owned()),
        Some(false) => items.push("no TLS 1.3".to_owned()),
        None => {}
    }
    if probe.http2 == Some(true) {
        items.push("h2".to_owned());
    }
    match probe.certificate_valid {
        Some(true) => items.push("certificate valid".to_owned()),
        Some(false) => items.push("certificate not valid".to_owned()),
        None => {}
    }
    if let Some(handshake) = probe.handshake_ms {
        items.push(format!("handshake {handshake} ms"));
    }
    if let Some(error) = &probe.error {
        items.push(error.clone());
    }
    let _ = writeln!(
        out,
        "{:<12} {}: {}",
        "REALITY",
        probe.target,
        items.join(", ")
    );
}
