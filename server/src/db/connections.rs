use std::path::Path;

use diesel::{
    RunQueryDsl,
    connection::SimpleConnection,
    r2d2::{ConnectionManager, CustomizeConnection, Pool, PooledConnection},
    sql_types::Integer,
    sqlite::SqliteConnection,
};

use super::{
    DbError,
    open::{CONNECTION_PRAGMAS, open},
};

/// The companion's connections to its database.
pub type DbPool = Pool<ConnectionManager<SqliteConnection>>;

/// One connection taken from a [`DbPool`].
pub type DbConnection = PooledConnection<ConnectionManager<SqliteConnection>>;

/// Sets [`CONNECTION_PRAGMAS`] on every connection the pool opens, as [`open`] does on its own.
#[derive(Debug)]
struct Pragmas;

impl CustomizeConnection<SqliteConnection, diesel::r2d2::Error> for Pragmas {
    fn on_acquire(&self, conn: &mut SqliteConnection) -> Result<(), diesel::r2d2::Error> {
        conn.batch_execute(CONNECTION_PRAGMAS)
            .map_err(diesel::r2d2::Error::QueryError)
    }
}

/// Opens the database at `path` as [`open`] does (owner-only file, migrations), then a pool of
/// up to `size` connections to it.
///
/// # Errors
/// As [`open`], and [`DbError::Pool`] when the pool cannot open its connections.
pub fn open_pool(path: &Path, size: u32) -> Result<DbPool, DbError> {
    drop(open(path)?);
    let url = path.to_str().ok_or(DbError::PathNotUtf8)?;
    Ok(Pool::builder()
        .max_size(size)
        .connection_customizer(Box::new(Pragmas))
        .build(ConnectionManager::new(url))?)
}

#[derive(diesel::QueryableByName)]
struct CheckpointResult {
    #[diesel(sql_type = Integer)]
    busy: i32,
}

/// Copies the write-ahead log into the database file and empties it, so a page that was just
/// wiped (a revoked key) is gone from both. It waits for readers up to the busy timeout.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::CheckpointBusy`] when a reader still held an older
/// snapshot after the busy timeout.
pub fn checkpoint(conn: &mut SqliteConnection) -> Result<(), DbError> {
    let result: CheckpointResult =
        diesel::sql_query("PRAGMA wal_checkpoint(TRUNCATE)").get_result(conn)?;
    if result.busy == 0 {
        Ok(())
    } else {
        Err(DbError::CheckpointBusy)
    }
}
