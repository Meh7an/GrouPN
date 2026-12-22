//! The plan as the operator reads it before saying yes.

use std::fmt::Write as _;

use shared::setup::{HubChange, Install, SetupPlan};

/// The plan, one step per line, in the order it runs.
pub fn plan(plan: &SetupPlan) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "plan for {} (release {}):",
        plan.host, plan.release.version
    );
    let mut steps = vec![
        "back up the hub's files, database, units and the firewall's files to \
                          /var/backups/groupn"
            .to_owned(),
    ];
    match &plan.install {
        Some(Install::Deb { file }) => steps.push(format!("install {file} with apt")),
        Some(Install::Rpm { file }) => steps.push(format!("install {file} with dnf")),
        Some(Install::Tarball {
            server,
            hub,
            dependencies,
        }) => {
            steps.push(format!(
                "install {} with {} where missing",
                dependencies.packages.join(", "),
                dependencies.manager
            ));
            steps.push(format!(
                "install groupn-server and groupn-hub from {server} and {hub} into \
                 /usr/local/bin, and the companion's unit"
            ));
        }
        None => {}
    }
    match &plan.hub {
        HubChange::Fresh(fresh) => steps.push(format!(
            "set up a new hub with groupn-server init: {} on TCP {}{}, overlay {}, interface \
             {}, REALITY target {}, {} peer(s), {} admin key(s)",
            fresh.address,
            fresh.reality_port,
            plan.front
                .as_ref()
                .map_or_else(String::new, |front| format!(
                    " (the hub on 127.0.0.1:{})",
                    front.hub_port
                )),
            fresh.overlay,
            fresh.interface,
            fresh.sni,
            fresh.peers.len(),
            fresh.admin_keys.len()
        )),
        HubChange::Keep => steps.push(
            "keep the hub: check its files against its database and start it again".to_owned(),
        ),
    }
    if plan.forwarding {
        steps.push(
            "turn IPv4 forwarding on with /etc/sysctl.d/90-groupn-forwarding.conf".to_owned(),
        );
    }
    steps.extend(
        plan.firewall
            .iter()
            .map(|opening| format!("firewall: {opening}")),
    );
    if let Some(front) = &plan.front {
        if let Some(module) = &front.module {
            steps.push(format!(
                "nginx: load the stream module ({module}) at the top of nginx.conf unless \
                 nginx loads it already"
            ));
        }
        steps.push(format!("nginx front: {front}"));
        steps.push(
            "nginx: back up nginx.conf and each site file it changes (where the symlinks \
             point), check with `nginx -t`, then reload nginx"
                .to_owned(),
        );
    }
    steps.push(
        "wait for the hub, then record the setup in /etc/groupn/setup.json; any failure rolls \
         back to the backup"
            .to_owned(),
    );
    for (index, step) in steps.iter().enumerate() {
        let _ = writeln!(text, "  {}. {step}", index + 1);
    }
    for step in &plan.operator_steps {
        let _ = writeln!(text, "  you: {step}");
    }
    for note in &plan.notes {
        let _ = writeln!(text, "  note: {note}");
    }
    text
}
