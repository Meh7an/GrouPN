//! The one-time import of gen.py's state (decision 7): `state.json` for the keys, and a
//! hand-written file for what gen.py keeps in its edit block (Mehran, 2026-12-04).
//!
//! The import stores everything, renders `out/server/` from the database, and keeps the
//! result only if every rendered file equals the one installed on the hub.

use diesel::{Connection, SqliteConnection};
use serde::Deserialize;
use shared::{Overlay, Peer, PeerName, ServerSettings, ServerState, StateError, Timestamp};

use crate::{
    db::{
        DbError,
        repo::{self, PeerKeys},
    },
    engine::Engine,
    error::Error,
    host::Host,
    link::WgInterface,
    pool,
    render::{self, Mismatch},
};

/// gen.py's edit block in the shared types: the settings and the `CLIENTS` list, in order.
/// The golden cases' `input.json` files have this shape.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportInput {
    pub settings: ServerSettings,
    pub peers: Vec<Peer>,
}

/// What the import stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// The peers, in `CLIENTS` order.
    pub peers: Vec<PeerName>,
    /// Names `state.json` keeps keys for but `CLIENTS` no longer lists. gen.py never renders
    /// them, so they are not imported.
    pub orphans: Vec<PeerName>,
}

/// Why the import stored nothing. No variant carries a key.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("the import file is not valid: {0}")]
    Input(serde_json::Error),
    #[error(transparent)]
    State(#[from] StateError),
    #[error("the database holds server keys already; the import runs once")]
    AlreadyImported,
    #[error("state.json has no keys for {0}")]
    MissingKeys(PeerName),
    #[error("peer {peer}: {reason}")]
    Peer { peer: PeerName, reason: String },
    #[error("the rendered server files differ from the installed ones: {0:?}")]
    Drift(Vec<Mismatch>),
    #[error(transparent)]
    Server(#[from] Error),
}

impl From<DbError> for ImportError {
    fn from(error: DbError) -> Self {
        Self::Server(Error::Db(error))
    }
}

impl From<diesel::result::Error> for ImportError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Server(Error::from(error))
    }
}

/// Imports `state.json` and the edit block into an empty database, in one transaction that is
/// rolled back unless the server files rendered from the database equal the installed ones.
///
/// # Errors
/// [`ImportError`]; on any error the database is unchanged.
pub fn import(
    conn: &mut SqliteConnection,
    host: &impl Host,
    input_json: &str,
    state_json: &str,
    now: Timestamp,
) -> Result<ImportReport, ImportError> {
    let input: ImportInput = serde_json::from_str(input_json).map_err(ImportError::Input)?;
    let state = ServerState::from_json(state_json)?;
    check_peers(input.settings.overlay, &input.peers)?;
    let orphans = state
        .clients()
        .iter()
        .map(|client| &client.name)
        .filter(|name| !input.peers.iter().any(|peer| peer.name() == *name))
        .cloned()
        .collect();
    conn.transaction(|conn| {
        if repo::load_server_keys(conn)?.is_some() {
            return Err(ImportError::AlreadyImported);
        }
        repo::save_server_keys(conn, &state.server)?;
        repo::save_settings(conn, &input.settings)?;
        for peer in &input.peers {
            let client = state
                .client(peer.name())
                .ok_or_else(|| ImportError::MissingKeys(peer.name().clone()))?;
            let keys = PeerKeys {
                vless_uuid: client.vless_uuid.clone(),
                wg_private_key: Some(client.wg_private_key.clone()),
                wg_public_key: client.wg_public_key,
            };
            repo::insert_peer(conn, peer, &keys, now)?;
        }
        let deployment = render::deployment(conn)?;
        let engine = Engine::read(host)?;
        let files = render::server_files(host, &deployment, engine)?;
        let interface = WgInterface::read(host)?;
        let drift = render::compare_installed(host, &interface, &files)?;
        if !drift.is_empty() {
            return Err(ImportError::Drift(drift));
        }
        Ok(ImportReport {
            peers: input.peers.iter().map(|peer| peer.name().clone()).collect(),
            orphans,
        })
    })
}

/// Checks the `CLIENTS` list as the companion will keep it: distinct names and hosts, and no
/// two peers publishing overlapping subnets.
fn check_peers(overlay: Overlay, peers: &[Peer]) -> Result<(), ImportError> {
    for (index, peer) in peers.iter().enumerate() {
        let earlier = &peers[..index];
        let refused = |reason: String| ImportError::Peer {
            peer: peer.name().clone(),
            reason,
        };
        if earlier.iter().any(|other| other.name() == peer.name()) {
            return Err(refused("listed twice".to_owned()));
        }
        pool::check_host_free(earlier, peer.host(), None)
            .and_then(|()| pool::check_subnets_free(overlay, earlier, peer))
            .map_err(|refusal| refused(refusal.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::Drift,
        testing::{NOW, case_file, installed_host, test_db},
    };

    fn run(case: &str, input: &str) -> (crate::testing::TestDb, Result<ImportReport, ImportError>) {
        let mut db = test_db();
        let host = installed_host(case);
        let result = import(
            &mut db.conn,
            &host,
            input,
            &case_file(case, "state.json"),
            NOW,
        );
        (db, result)
    }

    fn names(text: &[&str]) -> Vec<PeerName> {
        text.iter().map(|name| name.parse().unwrap()).collect()
    }

    fn assert_nothing_stored(db: &mut crate::testing::TestDb) {
        assert!(repo::load_server_keys(&mut db.conn).unwrap().is_none());
        assert!(repo::load_settings(&mut db.conn).unwrap().is_none());
        assert!(repo::active_peers(&mut db.conn).unwrap().is_empty());
    }

    #[test]
    fn test_import_stores_peers_in_clients_order_with_their_keys() {
        let (mut db, result) = run("base", &case_file("base", "input.json"));
        let report = result.unwrap();
        assert_eq!(
            report.peers,
            names(&["desk-01", "laptop-02", "phone-03", "tablet-04"])
        );
        assert!(report.orphans.is_empty());
        let state = ServerState::from_json(&case_file("base", "state.json")).unwrap();
        let stored = repo::active_peers(&mut db.conn).unwrap();
        for (peer, client) in stored.iter().zip(state.clients()) {
            assert_eq!(peer.peer.name(), &client.name);
            assert_eq!(peer.keys.wg_public_key, client.wg_public_key);
            assert_eq!(
                peer.keys.wg_private_key.as_ref(),
                Some(&client.wg_private_key)
            );
            assert_eq!(peer.keys.vless_uuid, client.vless_uuid);
            assert_eq!(peer.created_at, NOW);
        }
        assert_eq!(
            repo::load_server_keys(&mut db.conn).unwrap(),
            Some(state.server)
        );
    }

    #[test]
    fn test_import_reports_orphans_and_skips_them() {
        let case = "cdn-no-edge-no-apps";
        let (mut db, result) = run(case, &case_file(case, "input.json"));
        let report = result.unwrap();
        assert_eq!(report.orphans, names(&["old-08"]));
        assert_eq!(repo::active_peers(&mut db.conn).unwrap().len(), 2);
    }

    #[test]
    fn test_import_runs_once() {
        let (mut db, result) = run("base", &case_file("base", "input.json"));
        result.unwrap();
        let again = import(
            &mut db.conn,
            &installed_host("base"),
            &case_file("base", "input.json"),
            &case_file("base", "state.json"),
            NOW,
        );
        assert!(matches!(again, Err(ImportError::AlreadyImported)));
    }

    #[test]
    fn test_import_when_installed_differs_stores_nothing() {
        let mut db = test_db();
        let host = installed_host("base").with_file("/etc/groupn/sing-box.json", "{}");
        let result = import(
            &mut db.conn,
            &host,
            &case_file("base", "input.json"),
            &case_file("base", "state.json"),
            NOW,
        );
        let Err(ImportError::Drift(drift)) = result else {
            panic!("expected drift, got {result:?}");
        };
        assert_eq!(
            drift,
            [Mismatch {
                path: "/etc/groupn/sing-box.json".to_owned(),
                drift: Drift::Differs,
            }]
        );
        assert_nothing_stored(&mut db);
    }

    #[test]
    fn test_import_wrong_edit_block_is_caught_by_the_render_check() {
        let input = case_file("base", "input.json").replace("\"host\": 12", "\"host\": 22");
        let (mut db, result) = run("base", &input);
        assert!(matches!(result, Err(ImportError::Drift(_))));
        assert_nothing_stored(&mut db);
    }

    #[test]
    fn test_import_peer_without_keys_stores_nothing() {
        let input = case_file("base", "input.json").replace(
            "{\"name\": \"tablet-04\", \"kind\": \"app\", \"host\": 16}",
            "{\"name\": \"tablet-04\", \"kind\": \"app\", \"host\": 16},\n    \
             {\"name\": \"extra-09\", \"kind\": \"node\", \"host\": 20}",
        );
        let (mut db, result) = run("base", &input);
        assert!(
            matches!(result, Err(ImportError::MissingKeys(name)) if name.as_str() == "extra-09")
        );
        assert_nothing_stored(&mut db);
    }

    #[test]
    fn test_import_refuses_a_bad_edit_block_before_storing() {
        let base = case_file("base", "input.json");
        let twice = base.replace("\"host\": 12", "\"host\": 11");
        let (_, result) = run("base", &twice);
        assert!(matches!(result, Err(ImportError::Peer { .. })));

        let unknown = base.replacen('{', "{\"extra\": 1,", 1);
        let (_, result) = run("base", &unknown);
        assert!(matches!(result, Err(ImportError::Input(_))));

        let case = "cdn-edge-subnets";
        let overlap =
            case_file(case, "input.json").replace("\"192.168.20.0/24\"", "\"192.168.10.128/25\"");
        let (_, result) = run(case, &overlap);
        assert!(matches!(result, Err(ImportError::Peer { .. })));
    }
}
