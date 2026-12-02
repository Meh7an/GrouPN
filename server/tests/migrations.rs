//! Every migration runs down and back up, and opening the database restricts its file.

use diesel::{QueryableByName, RunQueryDsl, sql_query, sql_types::Text, sqlite::SqliteConnection};
use diesel_migrations::MigrationHarness;
use server::db::{MIGRATIONS, open};
use tempfile::TempDir;

const TABLES: [&str; 8] = [
    "admin_keys",
    "admin_nonces",
    "audit_log",
    "peer_subnets",
    "peers",
    "server_secrets",
    "services",
    "settings",
];

#[derive(QueryableByName)]
struct SchemaObject {
    #[diesel(sql_type = Text)]
    name: String,
}

/// The names of every table, index and trigger the migrations made.
fn schema_objects(conn: &mut SqliteConnection) -> Vec<String> {
    sql_query(
        "SELECT name FROM sqlite_schema \
         WHERE name NOT LIKE 'sqlite_%' AND name != '__diesel_schema_migrations' \
         ORDER BY name",
    )
    .load::<SchemaObject>(conn)
    .unwrap()
    .into_iter()
    .map(|object| object.name)
    .collect()
}

fn open_temp() -> (TempDir, SqliteConnection) {
    let dir = TempDir::new().unwrap();
    let conn = open(&dir.path().join("groupn.db")).unwrap();
    (dir, conn)
}

#[test]
fn test_migrations_when_reverted_and_rerun_one_by_one_restore_each_schema() {
    let (_dir, mut conn) = open_temp();
    let full = schema_objects(&mut conn);
    for table in TABLES {
        assert!(full.iter().any(|name| name == table), "{table} is missing");
    }

    let applied = conn.applied_migrations().unwrap().len();
    assert!(applied > 0);
    let mut schemas = vec![full];
    for _ in 0..applied {
        conn.revert_last_migration(MIGRATIONS).unwrap();
        schemas.push(schema_objects(&mut conn));
    }
    for step in schemas.windows(2) {
        assert!(
            step[1].len() < step[0].len(),
            "a down migration removed nothing"
        );
    }
    assert_eq!(schemas.pop(), Some(Vec::new()));

    while let Some(expected) = schemas.pop() {
        conn.run_next_migration(MIGRATIONS).unwrap();
        assert_eq!(schema_objects(&mut conn), expected);
    }
    assert!(!conn.has_pending_migration(MIGRATIONS).unwrap());
}

#[test]
fn test_open_when_run_twice_keeps_the_schema() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("groupn.db");
    let first = schema_objects(&mut open(&path).unwrap());
    let second = schema_objects(&mut open(&path).unwrap());
    assert_eq!(first, second);
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn test_open_when_creating_makes_the_file_owner_only() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("groupn.db");
    let _conn = open(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
}

#[cfg(unix)]
#[test]
fn test_open_when_file_is_readable_by_others_tightens_it() {
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("groupn.db");
    std::fs::write(&path, b"").unwrap();
    std::fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    let _conn = open(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
}
