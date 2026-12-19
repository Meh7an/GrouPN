use std::{fs::OpenOptions, path::Path};

use diesel::{Connection, connection::SimpleConnection, sqlite::SqliteConnection};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

use super::DbError;

/// Every migration in `server/migrations`, built into the binary.
pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");

/// Set on every connection: SQLite leaves foreign keys off unless asked, per connection, and
/// `secure_delete` zeroes freed pages, so a wiped key does not linger in the file. The busy
/// timeout comes first: connections opened together race to rebuild the WAL index, and a
/// pragma run before it fails at once with "database is locked" instead of waiting.
pub(super) const CONNECTION_PRAGMAS: &str = "
    PRAGMA busy_timeout = 5000;
    PRAGMA foreign_keys = ON;
    PRAGMA secure_delete = ON;
    PRAGMA journal_mode = WAL;
";

/// Opens the database at `path`, creating it readable and writable by its owner only, and
/// brings its schema up to date.
///
/// An existing file is tightened to 0600 too. SQLite gives its `-wal` and `-shm` files the
/// main file's mode.
///
/// # Errors
/// [`DbError::File`] when the file cannot be created or restricted, [`DbError::Connect`],
/// [`DbError::Query`] for the pragmas, and [`DbError::Migration`].
pub fn open(path: &Path) -> Result<SqliteConnection, DbError> {
    create_owner_only(path)?;
    let url = path.to_str().ok_or(DbError::PathNotUtf8)?;
    let mut connection = SqliteConnection::establish(url)?;
    connection.batch_execute(CONNECTION_PRAGMAS)?;
    connection
        .run_pending_migrations(MIGRATIONS)
        .map_err(DbError::Migration)?;
    Ok(connection)
}

#[cfg(unix)]
fn create_owner_only(path: &Path) -> Result<(), DbError> {
    use std::{
        fs::Permissions,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };

    const OWNER_ONLY: u32 = 0o600;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(OWNER_ONLY)
        .open(path)?;
    file.set_permissions(Permissions::from_mode(OWNER_ONLY))?;
    Ok(())
}

/// The companion runs on Linux only; elsewhere the file is just created, for the tests.
#[cfg(not(unix))]
fn create_owner_only(path: &Path) -> Result<(), DbError> {
    OpenOptions::new().create(true).append(true).open(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Barrier},
        thread,
    };

    use diesel::{Connection, connection::SimpleConnection, sqlite::SqliteConnection};
    use tempfile::TempDir;

    use super::{CONNECTION_PRAGMAS, open};

    const CONNECTIONS: usize = 8;
    const ROUNDS: usize = 20;

    #[test]
    fn test_connection_pragmas_on_simultaneous_first_connections_wait_for_the_lock() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("groupn.db");
        drop(open(&path).unwrap());
        let url = path.to_str().unwrap().to_owned();

        for round in 0..ROUNDS {
            let barrier = Arc::new(Barrier::new(CONNECTIONS));
            let handles: Vec<_> = (0..CONNECTIONS)
                .map(|_| {
                    let barrier = Arc::clone(&barrier);
                    let url = url.clone();
                    thread::spawn(move || {
                        let mut conn = SqliteConnection::establish(&url).unwrap();
                        barrier.wait();
                        conn.batch_execute(CONNECTION_PRAGMAS)
                    })
                })
                .collect();
            for handle in handles {
                let result = handle.join().unwrap();
                assert!(result.is_ok(), "round {round}: {result:?}");
            }
        }
    }
}
