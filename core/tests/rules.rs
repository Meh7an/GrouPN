//! Goldens for what gen.py never wrote: the routing rules in every sing-box profile, the node
//! router's rule set in each state, and the transport config. The files are reviewed snapshots;
//! `OVERLAY_CORE_BLESS=1` rewrites them after an intended change.

use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

use overlay_core::{
    Deployment, Mode, RouterInput, RouterPlan, TransportConfig, TunnelState, WhenDown,
    client_files, sing_box_profile,
};
use serde::Deserialize;
use shared::{
    DomainMatch, Exit, Peer, Profile, ProfileId, RoutingRule, RuleListKind, RuleLists,
    ServerSettings, ServerState, WgPublicKey,
};

#[derive(Deserialize)]
struct Input {
    settings: ServerSettings,
    peers: Vec<Peer>,
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn deployment(case: &str) -> Deployment {
    let dir = golden_dir().join("gen-py").join(case);
    let input: Input =
        serde_json::from_str(&fs::read_to_string(dir.join("input.json")).unwrap()).unwrap();
    let state =
        ServerState::from_json(&fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    Deployment::new(input.settings, input.peers, state).unwrap()
}

fn peer<'a>(deployment: &'a Deployment, name: &str) -> &'a Peer {
    deployment
        .peers()
        .iter()
        .find(|peer| peer.name().as_str() == name)
        .unwrap()
}

/// Overlapping entries in both lists, so every most-specific-wins case shows in the output.
fn sample_lists() -> RuleLists {
    let mut lists = RuleLists::new();
    let entries = [
        (
            RuleListKind::Always,
            "example.com",
            DomainMatch::WithSubdomains,
        ),
        (RuleListKind::Always, "api.service.test", DomainMatch::Exact),
        (
            RuleListKind::Always,
            "203.0.113.0/24",
            DomainMatch::WithSubdomains,
        ),
        (
            RuleListKind::Always,
            "198.51.100.9",
            DomainMatch::WithSubdomains,
        ),
        (
            RuleListKind::Never,
            "cdn.example.com",
            DomainMatch::WithSubdomains,
        ),
        (
            RuleListKind::Never,
            "service.test",
            DomainMatch::WithSubdomains,
        ),
        (
            RuleListKind::Never,
            "203.0.113.7",
            DomainMatch::WithSubdomains,
        ),
        (
            RuleListKind::Never,
            "192.0.2.0/24",
            DomainMatch::WithSubdomains,
        ),
    ];
    for (kind, value, domain_match) in entries {
        lists
            .add(kind, RoutingRule::parse(value, domain_match).unwrap())
            .unwrap();
    }
    lists
}

/// One list only, to show the profiles when the other list is empty.
fn only(kind: RuleListKind) -> RuleLists {
    let mut lists = RuleLists::new();
    for rule in sample_lists().list(kind) {
        lists.add(kind, rule.clone()).unwrap();
    }
    lists
}

/// Compares `text` with a golden file, or writes it when blessing.
fn check(relative: &str, text: &str) {
    let path = golden_dir().join(relative);
    if std::env::var_os("OVERLAY_CORE_BLESS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        return;
    }
    let expected = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing golden {relative}; run with OVERLAY_CORE_BLESS=1"));
    assert_eq!(text, expected, "{relative}");
}

#[test]
fn test_empty_lists_leave_every_client_file_as_gen_py_wrote_it() {
    for case in ["base", "cdn-edge-subnets", "cdn-no-edge-no-apps"] {
        let deployment = deployment(case);
        let gen_py = golden_dir().join("gen-py").join(case);
        for peer in deployment.peers() {
            let profile = deployment.client_profile(peer).unwrap();
            for file in client_files(&profile, &RuleLists::new()).unwrap() {
                let expected = fs::read_to_string(gen_py.join(&file.path)).unwrap();
                assert_eq!(file.contents, expected, "{case}: {}", file.path);
            }
        }
    }
}

#[test]
fn test_sing_box_profiles_with_rules_match_goldens() {
    let deployment = deployment("cdn-edge-subnets");
    let samples = [
        ("both", sample_lists()),
        ("always", only(RuleListKind::Always)),
        ("never", only(RuleListKind::Never)),
    ];
    for name in ["desk-01", "phone-03"] {
        let profile = deployment.client_profile(peer(&deployment, name)).unwrap();
        for (lists_name, lists) in &samples {
            for exit in [Exit::Reality, Exit::Cdn] {
                for kind in Profile::ALL {
                    let text = sing_box_profile(&profile, kind, exit, lists).unwrap();
                    check(
                        &format!("rules/sing-box/{lists_name}/{name}/{kind}-{exit}.json"),
                        &text,
                    );
                }
            }
        }
    }
}

#[test]
fn test_application_port_and_profile_rules_do_not_change_the_sing_box_profiles() {
    let deployment = deployment("cdn-edge-subnets");
    let profile = deployment
        .client_profile(peer(&deployment, "desk-01"))
        .unwrap();
    let mut with_apps = sample_lists();
    for (kind, value) in [
        (RuleListKind::Always, "app:/usr/bin/firefox"),
        (RuleListKind::Never, "app:com.apple.Safari"),
        (RuleListKind::Always, "tcp/443"),
        (RuleListKind::Always, "elsewhere.example"),
    ] {
        let rule = RoutingRule::parse(value, DomainMatch::Exact).unwrap();
        with_apps.add(kind, rule).unwrap();
    }
    let elsewhere = RoutingRule::parse("elsewhere.example", DomainMatch::Exact).unwrap();
    let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([7; 32]));
    assert!(with_apps.set_via(&elsewhere, Some(hub)));

    for kind in Profile::ALL {
        let plain = sing_box_profile(&profile, kind, Exit::Reality, &sample_lists()).unwrap();
        let apps = sing_box_profile(&profile, kind, Exit::Reality, &with_apps).unwrap();
        assert_eq!(apps, plain, "{kind}");
    }
}

#[test]
fn test_router_plans_match_goldens() {
    let lists = sample_lists();
    let cases = [
        (Mode::Off, TunnelState::Up, WhenDown::Wait),
        (Mode::Off, TunnelState::Down, WhenDown::Wait),
        (Mode::Lan, TunnelState::Up, WhenDown::Wait),
        (Mode::Lan, TunnelState::Down, WhenDown::Wait),
        (Mode::Internet, TunnelState::Up, WhenDown::Wait),
        (Mode::Internet, TunnelState::Down, WhenDown::Wait),
        (Mode::Internet, TunnelState::Down, WhenDown::Direct),
        (Mode::Full, TunnelState::Up, WhenDown::Wait),
        (Mode::Full, TunnelState::Down, WhenDown::Wait),
        (Mode::Full, TunnelState::Down, WhenDown::Direct),
    ];
    for (mode, tunnel, when_down) in cases {
        let plan = RouterPlan::new(RouterInput {
            lists: &lists,
            mode,
            tunnel,
            when_down,
            exit: Some(ProfileId::from_hub_key(WgPublicKey::from_bytes([4; 32]))),
            others_up: &[],
            hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
            pins: &[],
            apps_capture_all: false,
        });
        let tunnel_name = match (tunnel, mode.captures_all(), when_down) {
            (TunnelState::Up, _, _) => "up",
            (TunnelState::Down, false, _) => "down",
            (TunnelState::Down, true, WhenDown::Wait) => "down-wait",
            (TunnelState::Down, true, WhenDown::Direct) => "down-direct",
        };
        let text = serde_json::to_string_pretty(&plan).unwrap() + "\n";
        check(
            &format!("rules/router/{}-{tunnel_name}.json", mode.as_str()),
            &text,
        );
    }
}

#[test]
fn test_transport_configs_match_goldens() {
    for (case, name) in [
        ("base", "desk-01"),
        ("cdn-edge-subnets", "office-router"),
        ("cdn-no-edge-no-apps", "nas-07"),
    ] {
        let deployment = deployment(case);
        let profile = deployment.client_profile(peer(&deployment, name)).unwrap();
        let text = serde_json::to_string_pretty(&TransportConfig::new(&profile)).unwrap() + "\n";
        check(&format!("rules/transport/{case}.json"), &text);
    }
}
