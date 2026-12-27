//! Every migration runs down and back up, and opening the database restricts its file.

use diesel::{
    Connection, QueryableByName, RunQueryDsl, sql_query, sql_types::Text, sqlite::SqliteConnection,
};
use diesel_migrations::MigrationHarness;
use server::db::{MIGRATIONS, open};
use tempfile::TempDir;

const TABLES: [&str; 9] = [
    "admin_keys",
    "admin_nonces",
    "audit_log",
    "peer_names",
    "peer_subnets",
    "peers",
    "server_secrets",
    "services",
    "settings",
];

#[derive(QueryableByName)]
struct SchemaObject {
    #[diesel(sql_type = Text)]
    object: String,
}

/// Every table, index and trigger the migrations made, each as its name and its SQL, so a
/// migration that only adds or drops a column still changes the list.
fn schema_objects(conn: &mut SqliteConnection) -> Vec<String> {
    sql_query(
        "SELECT name || ': ' || coalesce(sql, '') AS object FROM sqlite_schema \
         WHERE name NOT LIKE 'sqlite_%' AND name != '__diesel_schema_migrations' \
         ORDER BY name",
    )
    .load::<SchemaObject>(conn)
    .unwrap()
    .into_iter()
    .map(|object| object.object)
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
        let prefix = format!("{table}: ");
        assert!(
            full.iter().any(|object| object.starts_with(&prefix)),
            "{table} is missing"
        );
    }

    let applied = conn.applied_migrations().unwrap().len();
    assert!(applied > 0);
    let mut schemas = vec![full];
    for _ in 0..applied {
        conn.revert_last_migration(MIGRATIONS).unwrap();
        schemas.push(schema_objects(&mut conn));
    }
    for step in schemas.windows(2) {
        assert_ne!(step[1], step[0], "a down migration changed nothing");
    }
    assert_eq!(schemas.pop(), Some(Vec::new()));

    while let Some(expected) = schemas.pop() {
        conn.run_next_migration(MIGRATIONS).unwrap();
        assert_eq!(schema_objects(&mut conn), expected);
    }
    assert!(!conn.has_pending_migration(MIGRATIONS).unwrap());
}

#[derive(QueryableByName)]
struct LevelRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    level: String,
}

#[test]
fn test_service_level_migration_makes_existing_services_lan_and_down_keeps_them() {
    let dir = TempDir::new().unwrap();
    let mut conn =
        SqliteConnection::establish(dir.path().join("groupn.db").to_str().unwrap()).unwrap();
    // The three migrations before the one that adds services.level.
    for _ in 0..3 {
        conn.run_next_migration(MIGRATIONS).unwrap();
    }
    sql_query(
        "INSERT INTO peers (id, name, kind, host, vless_uuid, wg_public_key, created_at) \
         VALUES (1, 'desk-01', 'node', 2, zeroblob(16), zeroblob(32), 0)",
    )
    .execute(&mut conn)
    .unwrap();
    sql_query(
        "INSERT INTO services (peer_id, name, protocol, port, announced_at, probe_state) \
         VALUES (1, 'SSH', 'tcp', 22, 0, 'not_checked'), \
                (1, 'DNS', 'udp', 53, 0, 'not_checked')",
    )
    .execute(&mut conn)
    .unwrap();

    conn.run_next_migration(MIGRATIONS).unwrap();
    let levels = |conn: &mut SqliteConnection| -> Vec<(String, String)> {
        sql_query("SELECT name, level FROM services ORDER BY id")
            .load::<LevelRow>(conn)
            .unwrap()
            .into_iter()
            .map(|row| (row.name, row.level))
            .collect()
    };
    let lan = |name: &str| (name.to_owned(), "lan".to_owned());
    assert_eq!(levels(&mut conn), [lan("SSH"), lan("DNS")]);

    conn.revert_last_migration(MIGRATIONS).unwrap();
    let names: Vec<String> = sql_query("SELECT name, 'x' AS level FROM services ORDER BY id")
        .load::<LevelRow>(&mut conn)
        .unwrap()
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, ["SSH", "DNS"]);
    conn.run_next_migration(MIGRATIONS).unwrap();
    assert_eq!(levels(&mut conn), [lan("SSH"), lan("DNS")]);
}

#[derive(QueryableByName)]
struct PhoneAppRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    phone_app: String,
}

#[test]
fn test_phone_app_migration_makes_existing_peers_sing_box_and_refuses_other_apps() {
    let dir = TempDir::new().unwrap();
    let mut conn =
        SqliteConnection::establish(dir.path().join("groupn.db").to_str().unwrap()).unwrap();
    // The four migrations before the one that adds peers.phone_app.
    for _ in 0..4 {
        conn.run_next_migration(MIGRATIONS).unwrap();
    }
    sql_query(
        "INSERT INTO peers (id, name, kind, host, vless_uuid, wg_public_key, created_at) \
         VALUES (1, 'desk-01', 'node', 2, zeroblob(16), zeroblob(32), 0), \
                (2, 'phone-03', 'app', 3, randomblob(16), randomblob(32), 0)",
    )
    .execute(&mut conn)
    .unwrap();

    conn.run_next_migration(MIGRATIONS).unwrap();
    let apps = |conn: &mut SqliteConnection| -> Vec<(String, String)> {
        sql_query("SELECT name, phone_app FROM peers ORDER BY id")
            .load::<PhoneAppRow>(conn)
            .unwrap()
            .into_iter()
            .map(|row| (row.name, row.phone_app))
            .collect()
    };
    let sing_box = |name: &str| (name.to_owned(), "sing-box".to_owned());
    assert_eq!(apps(&mut conn), [sing_box("desk-01"), sing_box("phone-03")]);
    assert!(
        sql_query("UPDATE peers SET phone_app = 'other' WHERE id = 2")
            .execute(&mut conn)
            .is_err()
    );
    sql_query("UPDATE peers SET phone_app = 'groupn' WHERE id = 2")
        .execute(&mut conn)
        .unwrap();

    conn.revert_last_migration(MIGRATIONS).unwrap();
    assert!(
        sql_query("SELECT phone_app FROM peers")
            .execute(&mut conn)
            .is_err()
    );
    conn.run_next_migration(MIGRATIONS).unwrap();
    assert_eq!(apps(&mut conn), [sing_box("desk-01"), sing_box("phone-03")]);
}

#[test]
fn test_peer_names_migration_keeps_the_peers_down_and_up_and_refuses_a_name_twice() {
    let dir = TempDir::new().unwrap();
    let mut conn =
        SqliteConnection::establish(dir.path().join("groupn.db").to_str().unwrap()).unwrap();
    // The nine migrations before the one that adds peer_names.
    for _ in 0..9 {
        conn.run_next_migration(MIGRATIONS).unwrap();
    }
    sql_query(
        "INSERT INTO peers (id, name, kind, host, vless_uuid, wg_public_key, created_at) \
         VALUES (1, 'desk-01', 'node', 2, zeroblob(16), zeroblob(32), 0), \
                (2, 'phone-03', 'app', 3, randomblob(16), randomblob(32), 0)",
    )
    .execute(&mut conn)
    .unwrap();
    let peers = |conn: &mut SqliteConnection| -> Vec<String> {
        sql_query("SELECT name || ' ' || host || ' ' || phone_app AS object FROM peers ORDER BY id")
            .load::<SchemaObject>(conn)
            .unwrap()
            .into_iter()
            .map(|row| row.object)
            .collect()
    };
    let before = peers(&mut conn);
    let add = |conn: &mut SqliteConnection, peer: u8, name: &str| {
        sql_query(format!(
            "INSERT INTO peer_names (peer_id, name) VALUES ({peer}, '{name}')"
        ))
        .execute(conn)
    };
    assert!(add(&mut conn, 1, "bank").is_err(), "there is no table yet");

    conn.run_next_migration(MIGRATIONS).unwrap();
    assert_eq!(peers(&mut conn), before);
    add(&mut conn, 1, "bank").unwrap();
    assert!(add(&mut conn, 2, "bank").is_err());

    conn.revert_last_migration(MIGRATIONS).unwrap();
    assert_eq!(peers(&mut conn), before);
    conn.run_next_migration(MIGRATIONS).unwrap();
    assert_eq!(peers(&mut conn), before);
    add(&mut conn, 2, "bank").unwrap();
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
