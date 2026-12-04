use std::{error::Error, io};

/// Why a database operation failed. No variant carries a stored value.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("the database path is not valid UTF-8")]
    PathNotUtf8,
    #[error("cannot set up the database file: {0}")]
    File(#[from] io::Error),
    #[error("cannot open the database: {0}")]
    Connect(#[from] diesel::ConnectionError),
    #[error("a database query failed: {0}")]
    Query(#[from] diesel::result::Error),
    #[error("a migration failed: {0}")]
    Migration(Box<dyn Error + Send + Sync>),
    #[error("no database connection: {0}")]
    Pool(#[from] diesel::r2d2::PoolError),
    #[error("a reader kept the write-ahead log from being checkpointed")]
    CheckpointBusy,
    #[error("the {table} table holds a {column} the server cannot use")]
    Corrupt {
        table: &'static str,
        column: &'static str,
    },
}
