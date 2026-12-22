//! The database rendered as gen.py's `out/server/` tree, or as the hub server's own, and its
//! check against the files installed on the hub.

use std::path::Path;

use diesel::SqliteConnection;
use overlay_core::{Deployment, GeneratedFile, HUB_CONF, HUB_UNIT};
use shared::{ClientKeys, Peer, ServerState, hub::HUB_CONFIG_PATH};

use crate::{
    db::{DbError, repo},
    engine::Engine,
    error::Error,
    host::Host,
    hub_binary,
    link::WgInterface,
};

/// Where the hub server's unit is installed.
pub const HUB_UNIT_PATH: &str = "/etc/systemd/system/groupn-hub.service";

/// Where gen.py's README installs each file of `out/server/` on the hub but `wg0.conf`, which
/// goes where the hub's interface wants it ([`WgInterface::conf_path`]), and where the hub
/// server's two files go.
const INSTALLED: [(&str, &str); 9] = [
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
    (HUB_CONF, HUB_CONFIG_PATH),
    (HUB_UNIT, HUB_UNIT_PATH),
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

/// Renders the files the hub runs under `engine`. With sing-box that is gen.py's `out/server/`,
/// byte for byte; with the hub server it is [`Deployment::hub_server_files`], whose unit runs
/// the binary [`hub_binary::for_rendering`] finds on `host`.
///
/// # Errors
/// [`Error::Render`], or [`Error::Host`] when the hub binary's place cannot be looked up.
pub fn server_files(
    host: &impl Host,
    deployment: &Deployment,
    engine: Engine,
) -> Result<Vec<GeneratedFile>, Error> {
    match engine {
        Engine::SingBox => Ok(deployment
            .files()?
            .into_iter()
            .filter(|file| file.path.starts_with("server/"))
            .collect()),
        Engine::Hub => Ok(deployment.hub_server_files(hub_binary::for_rendering(host)?)?),
    }
}

/// Renders only the hub server's config and unit, each with the path it is installed at.
///
/// # Errors
/// As [`server_files`].
pub fn hub_files(
    host: &impl Host,
    deployment: &Deployment,
) -> Result<Vec<(GeneratedFile, &'static str)>, Error> {
    deployment
        .hub_files(hub_binary::for_rendering(host)?)?
        .into_iter()
        .map(|file| {
            fixed_path(&file.path)
                .ok_or_else(|| Error::NotInstallable(file.path.clone()))
                .map(|installed| (file, installed))
        })
        .collect()
}

/// Returns where a file of `out/server/` is installed on the hub, `wg0.conf` at `interface`'s
/// config path.
pub fn installed_path(out_path: &str, interface: &WgInterface) -> Option<String> {
    if out_path == WG_CONF {
        Some(interface.conf_path())
    } else {
        fixed_path(out_path).map(str::to_owned)
    }
}

/// Returns where a file of `out/server/` other than `wg0.conf` is installed on the hub.
fn fixed_path(out_path: &str) -> Option<&'static str> {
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
    interface: &WgInterface,
    files: &[GeneratedFile],
) -> Result<Vec<Mismatch>, Error> {
    let mut mismatches = Vec::new();
    for file in files {
        let Some(installed) = installed_path(&file.path, interface) else {
            mismatches.push(Mismatch {
                path: file.path.clone(),
                drift: Drift::NotInstalled,
            });
            continue;
        };
        let drift = match host.read_file(Path::new(&installed))? {
            None => Some(Drift::Missing),
            Some(contents) if contents != file.contents.as_bytes() => Some(Drift::Differs),
            Some(_) => None,
        };
        if let Some(drift) = drift {
            mismatches.push(Mismatch {
                path: installed,
                drift,
            });
        }
    }
    Ok(mismatches)
}

/// Renders the database for the engine the hub's marker names and compares it with the
/// installed files.
///
/// # Errors
/// [`Error::Drift`] naming each file that differs; [`Error::EngineMarker`] for a marker that
/// names no engine; otherwise as [`deployment`], [`server_files`] and [`compare_installed`].
pub fn check_installed(conn: &mut SqliteConnection, host: &impl Host) -> Result<(), Error> {
    let engine = Engine::read(host)?;
    let interface = WgInterface::read(host)?;
    let files = server_files(host, &deployment(conn)?, engine)?;
    let mismatches = compare_installed(host, &interface, &files)?;
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(Error::Drift(mismatches))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::ENGINE_MARKER,
        host::fake::FakeHost,
        testing::{CASES, case_file, hub_engine_host, imported, server_paths},
    };

    const FIREWALL_UNIT: &str = "server/cdn-firewall.service";

    fn sorted(mut paths: Vec<String>) -> Vec<String> {
        paths.sort_unstable();
        paths
    }

    fn paths(files: &[GeneratedFile]) -> Vec<String> {
        sorted(files.iter().map(|file| file.path.clone()).collect())
    }

    #[test]
    fn test_render_from_database_equals_installed_for_every_case() {
        for case in CASES {
            let (mut db, host) = imported(case);
            let deployment = deployment(&mut db.conn).unwrap();
            let files = server_files(&host, &deployment, Engine::SingBox).unwrap();
            assert_eq!(
                paths(&files),
                sorted(server_paths(case)),
                "{case}: file list"
            );
            for file in &files {
                assert_eq!(file.contents, case_file(case, &file.path), "{case}");
            }
            assert_eq!(
                compare_installed(&host, &WgInterface::default(), &files).unwrap(),
                [],
                "{case}"
            );
        }
    }

    #[test]
    fn test_hub_engine_renders_its_own_set_for_every_case() {
        for case in CASES {
            let (mut db, host) = imported(case);
            let deployment = deployment(&mut db.conn).unwrap();
            let sing_box = server_files(&host, &deployment, Engine::SingBox).unwrap();
            let files = server_files(&host, &deployment, Engine::Hub).unwrap();
            let has_cdn = sing_box.iter().any(|file| file.path == FIREWALL_UNIT);
            let mut expected = vec![
                "server/wg0.conf",
                "server/hub.json",
                "server/groupn-hub.service",
            ];
            if has_cdn {
                expected.extend([
                    "server/cdn.crt",
                    "server/cdn.key",
                    "server/cdn-firewall.sh",
                    FIREWALL_UNIT,
                ]);
            }
            assert_eq!(
                paths(&files),
                sorted(expected.into_iter().map(str::to_owned).collect()),
                "{case}"
            );
            for file in &files {
                assert!(
                    installed_path(&file.path, &WgInterface::default()).is_some(),
                    "{case}: {}",
                    file.path
                );
            }
            let wg_conf = files.iter().find(|file| file.path == WG_CONF).unwrap();
            assert_eq!(wg_conf.contents, case_file(case, WG_CONF), "{case}");
        }
    }

    #[test]
    fn test_firewall_unit_is_ordered_before_the_hub_only_on_the_hub_engine() {
        let mut installs_a_unit = 0;
        for case in CASES {
            let (mut db, host) = imported(case);
            let deployment = deployment(&mut db.conn).unwrap();
            let unit = |engine| {
                server_files(&host, &deployment, engine)
                    .unwrap()
                    .into_iter()
                    .find(|file| file.path == FIREWALL_UNIT)
            };
            let (Some(sing_box), Some(hub)) = (unit(Engine::SingBox), unit(Engine::Hub)) else {
                assert!(unit(Engine::SingBox).is_none(), "{case}");
                assert!(
                    unit(Engine::Hub).is_none(),
                    "{case}: no unit with the CDN off"
                );
                continue;
            };
            installs_a_unit += 1;
            assert_eq!(sing_box.contents, case_file(case, FIREWALL_UNIT), "{case}");
            assert!(
                sing_box.contents.contains("Before=sing-box.service\n"),
                "{case}"
            );
            assert!(
                hub.contents.contains("Before=groupn-hub.service\n"),
                "{case}"
            );
            assert!(!hub.contents.contains("sing-box"), "{case}");
            assert_eq!(hub.mode, sing_box.mode, "{case}");
        }
        assert_eq!(installs_a_unit, 2, "the golden cases with the CDN on");
    }

    #[test]
    fn test_check_installed_follows_the_marker() {
        for case in CASES {
            let (mut db, sing_box_hub) = imported(case);
            assert!(
                check_installed(&mut db.conn, &sing_box_hub).is_ok(),
                "{case}"
            );

            let marked = sing_box_hub.with_file(ENGINE_MARKER, "sing-box\n");
            assert!(check_installed(&mut db.conn, &marked).is_ok(), "{case}");

            let hub = hub_engine_host(case, &mut db.conn);
            assert!(check_installed(&mut db.conn, &hub).is_ok(), "{case}");
        }
    }

    #[test]
    fn test_check_installed_on_the_hub_engine_flags_a_stale_config_and_firewall_unit() {
        let case = "cdn-edge-subnets";
        let (mut db, _) = imported(case);
        let gen_py_unit = case_file(case, FIREWALL_UNIT);
        let hub = hub_engine_host(case, &mut db.conn)
            .with_file("/etc/groupn/hub.json", "{}")
            .with_file("/etc/systemd/system/cdn-firewall.service", &gen_py_unit);
        let Err(Error::Drift(mismatches)) = check_installed(&mut db.conn, &hub) else {
            panic!("expected drift");
        };
        let found: Vec<(&str, Drift)> = mismatches
            .iter()
            .map(|mismatch| (mismatch.path.as_str(), mismatch.drift))
            .collect();
        assert_eq!(
            found,
            [
                ("/etc/systemd/system/cdn-firewall.service", Drift::Differs),
                ("/etc/groupn/hub.json", Drift::Differs),
            ]
        );
    }

    #[test]
    fn test_check_installed_on_the_hub_engine_misses_files_a_sing_box_hub_has() {
        let (mut db, host) = imported("base");
        let marked = host.with_file(ENGINE_MARKER, "hub\n");
        let Err(Error::Drift(mismatches)) = check_installed(&mut db.conn, &marked) else {
            panic!("expected drift");
        };
        let missing: Vec<&str> = mismatches
            .iter()
            .filter(|mismatch| mismatch.drift == Drift::Missing)
            .map(|mismatch| mismatch.path.as_str())
            .collect();
        assert_eq!(
            missing,
            [
                "/etc/groupn/hub.json",
                "/etc/systemd/system/groupn-hub.service"
            ]
        );
        assert_eq!(mismatches.len(), 2);
    }

    #[test]
    fn test_check_installed_refuses_a_marker_that_names_no_engine() {
        let (mut db, host) = imported("base");
        let marked = host.with_file(ENGINE_MARKER, "both\n");
        assert!(matches!(
            check_installed(&mut db.conn, &marked),
            Err(Error::EngineMarker { .. })
        ));
    }

    #[test]
    fn test_hub_files_render_from_the_database_with_their_installed_paths() {
        for case in CASES {
            let (mut db, host) = imported(case);
            let deployment = deployment(&mut db.conn).unwrap();
            let files = hub_files(&host, &deployment).unwrap();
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
            assert!(check_installed(&mut db.conn, &host).is_ok(), "{case}");
        }
    }

    #[test]
    fn test_hub_unit_runs_the_binary_found_on_the_host() {
        let (mut db, host) = imported("base");
        let deployment = deployment(&mut db.conn).unwrap();
        let exec_start = |host: &FakeHost| {
            let files = server_files(host, &deployment, Engine::Hub).unwrap();
            let unit = files.iter().find(|file| file.path == HUB_UNIT).unwrap();
            unit.contents
                .lines()
                .find(|line| line.starts_with("ExecStart="))
                .map(str::to_owned)
                .unwrap()
        };
        let config = "run --config /etc/groupn/hub.json";
        assert_eq!(
            exec_start(&host),
            format!("ExecStart=/usr/local/bin/groupn-hub {config}")
        );
        let packaged = FakeHost::default().with_file(hub_binary::PACKAGED, "");
        assert_eq!(
            exec_start(&packaged),
            format!("ExecStart=/usr/bin/groupn-hub {config}")
        );
    }

    #[test]
    fn test_check_installed_follows_the_binary_the_installed_unit_names() {
        let case = "base";
        let (mut db, _) = imported(case);
        let both = hub_engine_host(case, &mut db.conn)
            .with_file(hub_binary::PACKAGED, "")
            .with_file(hub_binary::MANUAL, "");
        assert!(check_installed(&mut db.conn, &both).is_ok());

        let unit = both.file(HUB_UNIT_PATH).unwrap();
        let packaged_unit = unit.replace(hub_binary::MANUAL, hub_binary::PACKAGED);
        let packaged = both.with_file(HUB_UNIT_PATH, &packaged_unit);
        assert!(check_installed(&mut db.conn, &packaged).is_ok());

        let changed = packaged.with_file(HUB_UNIT_PATH, &unit.replace("run", "serve"));
        let Err(Error::Drift(mismatches)) = check_installed(&mut db.conn, &changed) else {
            panic!("expected drift");
        };
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, HUB_UNIT_PATH);
    }

    #[test]
    fn test_render_before_import_is_not_imported() {
        let mut db = crate::testing::test_db();
        assert!(matches!(deployment(&mut db.conn), Err(Error::NotImported)));
    }

    #[test]
    fn test_compare_installed_names_missing_and_changed_files() {
        let (mut db, _) = imported("base");
        let host = FakeHost::default().with_file("/etc/wireguard/wg0.conf", "[Interface]\n");
        let deployment = deployment(&mut db.conn).unwrap();
        let files = server_files(&host, &deployment, Engine::SingBox).unwrap();
        let mismatches = compare_installed(&host, &WgInterface::default(), &files).unwrap();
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

    #[test]
    fn test_check_installed_reads_the_wg_conf_of_the_marked_interface() {
        let case = "base";
        let (mut db, _) = imported(case);
        let wg0 = hub_engine_host(case, &mut db.conn);
        let conf = wg0.file("/etc/wireguard/wg0.conf").unwrap();
        let own = wg0
            .with_file(crate::link::INTERFACE_MARKER, "groupn0\n")
            .with_file("/etc/wireguard/groupn0.conf", &conf);
        assert!(check_installed(&mut db.conn, &own).is_ok());

        let elsewhere = own.with_file("/etc/wireguard/groupn0.conf", "[Interface]\n");
        let Err(Error::Drift(mismatches)) = check_installed(&mut db.conn, &elsewhere) else {
            panic!("expected drift");
        };
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "/etc/wireguard/groupn0.conf");
    }
}
