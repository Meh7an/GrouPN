//! The database rendered as gen.py's `out/server/` tree, and its check against the files
//! installed on the hub.

use std::path::Path;

use diesel::SqliteConnection;
use overlay_core::{Deployment, GeneratedFile, HUB_CONF, HUB_UNIT};
use shared::{ClientKeys, Peer, ServerState, hub::HUB_CONFIG_PATH};

use crate::{
    db::{DbError, repo},
    error::Error,
    host::Host,
};

/// Where gen.py's README installs each file of `out/server/` on the hub.
const INSTALLED: [(&str, &str); 8] = [
    ("server/wg0.conf", "/etc/wireguard/wg0.conf"),
    ("server/sing-box.json", "/etc/groupn/sing-box.json"),
    (
        "server/wgframe.service",
        "/etc/systemd/system/wgframe.service",
    ),
    (
        "server/sing-box.service",
        "/etc/systemd/system/sing-box.service",
    ),
    ("server/cdn.key", "/etc/groupn/cdn.key"),
    ("server/cdn.crt", "/etc/groupn/cdn.crt"),
    ("server/cdn-firewall.sh", "/etc/groupn/cdn-firewall.sh"),
    (
        "server/cdn-firewall.service",
        "/etc/systemd/system/cdn-firewall.service",
    ),
];

/// The `out/` path of the server's WireGuard config.
pub const WG_CONF: &str = "server/wg0.conf";

/// The `out/` path of the server's sing-box config.
pub const SING_BOX_CONF: &str = "server/sing-box.json";

/// Builds gen.py's view of the overlay from the database: the settings, the active peers in
/// the order they were added (gen.py's `CLIENTS` order) and their keys.
///
/// # Errors
/// [`Error::NotImported`] before the import; [`Error::Db`], with [`DbError::Corrupt`] for an
/// active peer without its private key; [`Error::Render`] if the peers break gen.py's rules.
pub fn deployment(conn: &mut SqliteConnection) -> Result<Deployment, Error> {
    let keys = repo::load_server_keys(conn)?.ok_or(Error::NotImported)?;
    let settings = repo::load_settings(conn)?.ok_or(Error::NotImported)?;
    let mut state = ServerState::new(keys);
    let mut peers: Vec<Peer> = Vec::new();
    for stored in repo::active_peers(conn)? {
        let wg_private_key = stored.keys.wg_private_key.ok_or(DbError::Corrupt {
            table: "peers",
            column: "wg_private_key",
        })?;
        state
            .add_client(ClientKeys {
                name: stored.peer.name().clone(),
                vless_uuid: stored.keys.vless_uuid,
                wg_private_key,
                wg_public_key: stored.keys.wg_public_key,
            })
            .map_err(overlay_core::Error::from)?;
        peers.push(stored.peer);
    }
    Ok(Deployment::new(settings, peers, state)?)
}

/// Renders `out/server/`, the files the hub runs.
///
/// # Errors
/// [`Error::Render`].
pub fn server_files(deployment: &Deployment) -> Result<Vec<GeneratedFile>, Error> {
    Ok(deployment
        .files()?
        .into_iter()
        .filter(|file| file.path.starts_with("server/"))
        .collect())
}

/// Where the hub server's own files go once it replaces sing-box. They are not in [`INSTALLED`]
/// yet, so [`check_installed`] keeps comparing the files the hub runs today.
const HUB_INSTALLED: [(&str, &str); 2] = [
    (HUB_CONF, HUB_CONFIG_PATH),
    (HUB_UNIT, "/etc/systemd/system/groupn-hub.service"),
];

/// Renders the hub server's files, each with the path it is installed at.
///
/// # Errors
/// [`Error::Render`].
pub fn hub_files(deployment: &Deployment) -> Result<Vec<(GeneratedFile, &'static str)>, Error> {
    deployment
        .hub_files()?
        .into_iter()
        .map(|file| {
            HUB_INSTALLED
                .iter()
                .find(|(rendered, _)| *rendered == file.path)
                .map(|(_, installed)| *installed)
                .ok_or_else(|| Error::NotInstallable(file.path.clone()))
                .map(|installed| (file, installed))
        })
        .collect()
}

/// Returns where a file of `out/server/` is installed on the hub.
pub fn installed_path(out_path: &str) -> Option<&'static str> {
    INSTALLED
        .iter()
        .find(|(rendered, _)| *rendered == out_path)
        .map(|(_, installed)| *installed)
}

/// How an installed file differs from its rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drift {
    Missing,
    Differs,
    /// gen.py writes a file the README never installs.
    NotInstalled,
}

/// One installed file that is not what the database renders. It names the file only, never
/// its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub path: String,
    pub drift: Drift,
}

/// Compares each rendered file with the one installed on the hub, byte for byte. Installed
/// files the rendering lacks (such as the CDN files after the CDN was switched off, which
/// gen.py leaves) are not checked. Modes are not compared.
///
/// # Errors
/// [`Error::Host`] when an installed file cannot be read.
pub fn compare_installed(
    host: &impl Host,
    files: &[GeneratedFile],
) -> Result<Vec<Mismatch>, Error> {
    let mut mismatches = Vec::new();
    for file in files {
        let Some(installed) = installed_path(&file.path) else {
            mismatches.push(Mismatch {
                path: file.path.clone(),
                drift: Drift::NotInstalled,
            });
            continue;
        };
        let drift = match host.read_file(Path::new(installed))? {
            None => Some(Drift::Missing),
            Some(contents) if contents != file.contents.as_bytes() => Some(Drift::Differs),
            Some(_) => None,
        };
        if let Some(drift) = drift {
            mismatches.push(Mismatch {
                path: installed.to_owned(),
                drift,
            });
        }
    }
    Ok(mismatches)
}

/// Renders the database and compares it with the installed files.
///
/// # Errors
/// [`Error::Drift`] naming each file that differs; otherwise as [`deployment`],
/// [`server_files`] and [`compare_installed`].
pub fn check_installed(conn: &mut SqliteConnection, host: &impl Host) -> Result<(), Error> {
    let mismatches = compare_installed(host, &server_files(&deployment(conn)?)?)?;
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(Error::Drift(mismatches))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{CASES, imported, server_paths};

    #[test]
    fn test_render_from_database_equals_installed_for_every_case() {
        for case in CASES {
            let (mut db, host) = imported(case);
            let files = server_files(&deployment(&mut db.conn).unwrap()).unwrap();
            let mut paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
            paths.sort_unstable();
            let mut expected = server_paths(case);
            expected.sort_unstable();
            assert_eq!(paths, expected, "{case}: file list");
            assert_eq!(compare_installed(&host, &files).unwrap(), [], "{case}");
        }
    }

    #[test]
    fn test_hub_files_render_from_the_database_with_their_installed_paths() {
        for case in CASES {
            let (mut db, host) = imported(case);
            let deployment = deployment(&mut db.conn).unwrap();
            let files = hub_files(&deployment).unwrap();
            let installed: Vec<&str> = files.iter().map(|(_, path)| *path).collect();
            assert_eq!(
                installed,
                [
                    "/etc/groupn/hub.json",
                    "/etc/systemd/system/groupn-hub.service"
                ],
                "{case}"
            );
            assert_eq!(files[0].0.mode, overlay_core::FileMode::Secret, "{case}");
            assert!(
                installed
                    .iter()
                    .all(|path| !INSTALLED.iter().any(|(_, i)| i == path))
            );
            assert!(check_installed(&mut db.conn, &host).is_ok(), "{case}");
        }
    }

    #[test]
    fn test_render_before_import_is_not_imported() {
        let mut db = crate::testing::test_db();
        assert!(matches!(deployment(&mut db.conn), Err(Error::NotImported)));
    }

    #[test]
    fn test_compare_installed_names_missing_and_changed_files() {
        let (mut db, _) = imported("base");
        let files = server_files(&deployment(&mut db.conn).unwrap()).unwrap();
        let host = crate::host::fake::FakeHost::default()
            .with_file("/etc/wireguard/wg0.conf", "[Interface]\n");
        let mismatches = compare_installed(&host, &files).unwrap();
        assert_eq!(mismatches.len(), files.len());
        for mismatch in mismatches {
            let expected = if mismatch.path == "/etc/wireguard/wg0.conf" {
                Drift::Differs
            } else {
                Drift::Missing
            };
            assert_eq!(mismatch.drift, expected, "{}", mismatch.path);
        }
    }
}
