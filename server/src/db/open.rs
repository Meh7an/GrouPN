use std::{fs::OpenOptions, path::Path};

use diesel::{Connection, connection::SimpleConnection, sqlite::SqliteConnection};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

use super::DbError;

/// Every migration in `server/migrations`, built into the binary.
pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");

/// Set on every connection: SQLite leaves foreign keys off unless asked, per connection, and
/// `secure_delete` zeroes freed pages, so a wiped key does not linger in the file.
pub(super) const CONNECTION_PRAGMAS: &str = "
    PRAGMA foreign_keys = ON;
    PRAGMA secure_delete = ON;
    PRAGMA journal_mode = WAL;
    PRAGMA busy_timeout = 5000;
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
