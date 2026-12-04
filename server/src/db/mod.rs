//! The companion's SQLite database: Diesel migrations, the generated schema, row models and
//! the repository.
//!
//! [`open`] creates the file readable by its owner only (like `state.json`), turns on foreign
//! keys and runs the embedded migrations. [`repo`] reads and writes it in `shared`'s types.
//! The running companion shares it through [`open_pool`].

mod connections;
mod error;
pub mod models;
mod open;
pub mod repo;
pub mod schema;

pub use connections::{DbConnection, DbPool, checkpoint, open_pool};
pub use error::DbError;
pub use open::{MIGRATIONS, open};
