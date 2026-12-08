//! Every file gen.py writes, byte for byte and mode for mode, against its own output for three
//! fake cases with GrouPN's hub paths (`tests/golden/README.md`).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use overlay_core::Deployment;
use serde::Deserialize;
use shared::{Peer, ServerSettings, ServerState};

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
