//! Test fixtures: a database in a temporary folder, and the golden gen.py cases of
//! `core/tests/golden/gen-py/` laid out on a fake hub at their installed paths. Every key in
//! them is fake.

use std::{
    fs,
    path::{Path, PathBuf},
};

use diesel::SqliteConnection;
use shared::Timestamp;
use tempfile::TempDir;

use crate::{
    db,
    engine::{ENGINE_MARKER, Engine},
    host::fake::FakeHost,
    import,
    link::WgInterface,
    render,
};

pub(crate) const CASES: [&str; 3] = ["base", "cdn-edge-subnets", "cdn-no-edge-no-apps"];

pub(crate) const NOW: Timestamp = Timestamp::from_unix_seconds(1_764_800_000);

pub(crate) struct TestDb {
    dir: TempDir,
    pub(crate) conn: SqliteConnection,
}

impl TestDb {
    pub(crate) fn path(&self) -> PathBuf {
        self.dir.path().join(DB_FILE)
    }
}

const DB_FILE: &str = "groupn.db";

pub(crate) fn test_db() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::open(&dir.path().join(DB_FILE)).unwrap();
    TestDb { dir, conn }
}

fn case_dir(case: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/golden/gen-py")
        .join(case)
}

pub(crate) fn case_file(case: &str, path: &str) -> String {
    fs::read_to_string(case_dir(case).join(path)).unwrap()
}

/// The paths of `out/server/` gen.py wrote for a case, from its `MODES` list.
pub(crate) fn server_paths(case: &str) -> Vec<String> {
    case_file(case, "MODES")
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(_, path)| path.to_owned())
        .filter(|path| path.starts_with("server/"))
        .collect()
}

/// A hub with gen.py's `out/server/` installed as its README installs it.
pub(crate) fn installed_host(case: &str) -> FakeHost {
    server_paths(case)
        .iter()
        .fold(FakeHost::default(), |host, path| {
            let installed = render::installed_path(path, &WgInterface::default()).unwrap();
            host.with_file(&installed, &case_file(case, path))
        })
}

/// A hub that has switched to the hub server: gen.py's files still installed as the switch
/// leaves them, the hub engine's rendering of `conn` on top, and the marker.
pub(crate) fn hub_engine_host(case: &str, conn: &mut SqliteConnection) -> FakeHost {
    let deployment = render::deployment(conn).unwrap();
    let files = render::server_files(&FakeHost::default(), &deployment, Engine::Hub).unwrap();
    files
        .iter()
        .fold(installed_host(case), |host, file| {
            let installed = render::installed_path(&file.path, &WgInterface::default()).unwrap();
            host.with_file(&installed, &file.contents)
        })
        .with_file(ENGINE_MARKER, Engine::Hub.marker())
}

/// A database imported from a golden case, and its hub.
pub(crate) fn imported(case: &str) -> (TestDb, FakeHost) {
    let mut db = test_db();
    let host = installed_host(case);
    import::import(
        &mut db.conn,
        &host,
        &case_file(case, "input.json"),
        &case_file(case, "state.json"),
        NOW,
    )
    .unwrap();
    (db, host)
}
