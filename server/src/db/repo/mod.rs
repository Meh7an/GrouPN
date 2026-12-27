//! Reads and writes the database in `shared`'s types.
//!
//! Every function takes the connection, so the caller picks the transaction and, from M3.2,
//! the pool. A value that the schema's CHECKs should have kept out reads as
//! [`DbError::Corrupt`].

mod admin;
mod peers;
mod server;

pub use admin::{
    StoredAdminKey, StoredAudit, admin_keys, append_audit, audit_log, find_admin_key,
    find_challenge, insert_admin_key, issue_challenge, remove_admin_key, spend_challenge,
    unlocks_since,
};
pub use peers::{
    AnnouncedService, PeerKeys, StoredPeer, StoredService, active_peers, device_proofs,
    find_active_peer, insert_peer, manual_name_holder, manual_names, readdress_peer,
    replace_manual_names, replace_services, revoke_peer, services, set_device_proof, set_phone_app,
    set_reachability,
};
pub use server::{
    hub_id, lan_direct, load_overlay, load_server_keys, load_settings, save_server_keys,
    save_settings, set_lan_direct,
};

use super::DbError;

fn corrupt(table: &'static str, column: &'static str) -> DbError {
    DbError::Corrupt { table, column }
}
