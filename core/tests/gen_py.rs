//! Every file gen.py writes, byte for byte and mode for mode, against its own output for three
//! fake cases with GrouPN's hub paths (`tests/golden/README.md`).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use overlay_core::Deployment;
use serde::Deserialize;
use shared::{Peer, ServerSettings, ServerState, hub::HubConfig};

const CASES: [&str; 3] = ["base", "cdn-edge-subnets", "cdn-no-edge-no-apps"];

/// gen.py's edit block for one case, in the shared types.
#[derive(Deserialize)]
struct Input {
    settings: ServerSettings,
    peers: Vec<Peer>,
}

fn case_dir(case: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/gen-py")
        .join(case)
}

fn deployment(dir: &Path) -> Deployment {
    let input: Input =
        serde_json::from_str(&fs::read_to_string(dir.join("input.json")).unwrap()).unwrap();
    let state =
        ServerState::from_json(&fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    Deployment::new(input.settings, input.peers, state).unwrap()
}

/// gen.py's files for a case, from the `MODES` list the harness wrote: path to contents and
/// mode.
fn expected(dir: &Path) -> BTreeMap<String, (String, u32)> {
    fs::read_to_string(dir.join("MODES"))
        .unwrap()
        .lines()
        .map(|line| {
            let (mode, path) = line.split_once(' ').unwrap();
            let contents = fs::read_to_string(dir.join(path)).unwrap();
            (
                path.to_owned(),
                (contents, u32::from_str_radix(mode, 8).unwrap()),
            )
        })
        .collect()
}

#[test]
fn test_deployment_files_equal_gen_py_output() {
    for case in CASES {
        let dir = case_dir(case);
        let expected = expected(&dir);
        let rendered: BTreeMap<String, (String, u32)> = deployment(&dir)
            .files()
            .unwrap()
            .into_iter()
            .map(|file| (file.path, (file.contents, file.mode.unix_mode())))
            .collect();

        assert_eq!(
            rendered.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>(),
            "{case}: file list"
        );
        for (path, (contents, mode)) in &expected {
            let (got_contents, got_mode) = &rendered[path];
            assert_eq!(got_contents, contents, "{case}: {path}");
            assert_eq!(got_mode, mode, "{case}: mode of {path}");
        }
    }
}

/// The hub server serves what sing-box serves: the same key, short id, server name, target and
/// users, in the same order, on the same port.
#[test]
fn test_hub_config_carries_sing_box_inbound_for_every_case() {
    for case in CASES {
        let dir = case_dir(case);
        let sing_box: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("server/sing-box.json")).unwrap())
                .unwrap();
        let inbound = &sing_box["inbounds"][0];
        let reality = &inbound["tls"]["reality"];
        let files = deployment(&dir).hub_files().unwrap();
        let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            [overlay_core::HUB_CONF, overlay_core::HUB_UNIT],
            "{case}"
        );
        assert_eq!(files[0].mode.unix_mode(), 0o600, "{case}");
        let hub = HubConfig::from_json(&files[0].contents).unwrap();
        assert_eq!(
            hub.to_json().unwrap(),
            files[0].contents,
            "{case}: round trip"
        );
        assert_eq!(hub.listen.port(), inbound["listen_port"], "{case}");
        assert!(hub.listen.ip().is_unspecified(), "{case}");
        assert_eq!(
            hub.server_name.as_str(),
            inbound["tls"]["server_name"],
            "{case}"
        );
        assert_eq!(
            hub.target.host.to_string(),
            reality["handshake"]["server"],
            "{case}"
        );
        assert_eq!(
            hub.target.port, reality["handshake"]["server_port"],
            "{case}"
        );
        assert_eq!(
            hub.private_key.expose_text().as_str(),
            reality["private_key"],
            "{case}"
        );
        let short_ids: Vec<String> = hub
            .short_ids
            .iter()
            .map(|id| id.expose_text().to_string())
            .collect();
        assert_eq!(serde_json::json!(short_ids), reality["short_id"], "{case}");
        let users: Vec<(String, String)> = hub
            .users
            .iter()
            .map(|user| (user.name.to_string(), user.uuid.expose_text().to_string()))
            .collect();
        let expected: Vec<(String, String)> = inbound["users"]
            .as_array()
            .unwrap()
            .iter()
            .map(|user| {
                (
                    user["name"].as_str().unwrap().to_owned(),
                    user["uuid"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(users, expected, "{case}");
        assert_eq!(hub.max_time_difference_secs, None, "{case}");
        assert_eq!(hub.wireguard, "127.0.0.1:51820".parse().unwrap(), "{case}");
    }
}

#[test]
fn test_state_json_is_written_back_unchanged() {
    for case in CASES {
        let text = fs::read_to_string(case_dir(case).join("state.json")).unwrap();

        assert_eq!(
            *ServerState::from_json(&text).unwrap().to_json().unwrap(),
            text,
            "{case}"
        );
    }
}
