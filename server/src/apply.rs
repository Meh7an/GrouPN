//! Bringing the hub in line with the database after a peer change.

use std::path::Path;

use diesel::SqliteConnection;
use overlay_core::{GeneratedFile, HUB_CONF};
use shared::{GROUPN_PHONE_MTU, HostNumber, PhoneApp};

use crate::{
    engine::Engine,
    error::Error,
    host::Host,
    link::{Link, WgInterface},
    render::{self, SING_BOX_CONF, WG_CONF},
};

/// The CDN origin's files the companion writes itself, under `/etc/groupn`. Its firewall unit
/// is not among them: only root installs that (`settings`).
const CDN_DATA: [&str; 3] = ["server/cdn.key", "server/cdn.crt", "server/cdn-firewall.sh"];

/// The files whose change makes the hub server reload: its config and the CDN origin's
/// certificate and key, which it reads again on SIGHUP.
const HUB_RELOAD_ON: [&str; 3] = [HUB_CONF, "server/cdn.crt", "server/cdn.key"];

/// The `[Interface]` keys only wg-quick reads; `wg` refuses them, so they are stripped
/// before `wg syncconf`, as `wg-quick strip` does.
const WG_QUICK_KEYS: [&str; 9] = [
    "address",
    "dns",
    "mtu",
    "table",
    "preup",
    "postup",
    "predown",
    "postdown",
    "saveconfig",
];

/// A phone route to change on the hub. `wg syncconf` does not run the PostUp that caps the
/// routes toward phones, so the companion sets and removes them itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteChange {
    /// The route toward a phone at the deployment's `app_mtu`, capped at
    /// [`GROUPN_PHONE_MTU`] for a phone running GrouPN's app, as `wg0.conf`'s PostUp caps it.
    Set(HostNumber, PhoneApp),
    Remove(HostNumber),
}

/// What [`apply`] changed on the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub wg_conf_written: bool,
    /// The engine that was told to reload its config; `None` when nothing it reads changed.
    pub reloaded: Option<Engine>,
}

/// Renders the files of the hub's engine (the marker's, read now) from the database and applies
/// them, in this order:
/// 1. `wg0.conf`, the CDN origin's key, certificate and script, and the engine's config
///    (`sing-box.json` or `hub.json`) are rewritten where they differ from the rendering;
/// 2. WireGuard gets the stripped `wg0.conf` through `wg syncconf`, every time, so a step
///    that failed before is caught up and the other tunnels stay up;
/// 3. the phone routes in `routes` are set or removed;
/// 4. the engine reloads, only when what it reads changed (sing-box: its config; the hub
///    server: its config or the CDN certificate or key), since a sing-box reload drops every
///    live REALITY connection.
///
/// The database is already committed; a failed step returns its error, and the next call
/// applies everything again.
///
/// # Errors
/// [`Error::NotImported`], [`Error::Db`], [`Error::Render`], [`Error::EngineMarker`] or
/// [`Error::Host`].
pub fn apply(
    conn: &mut SqliteConnection,
    host: &impl Host,
    routes: &[RouteChange],
) -> Result<Applied, Error> {
    let engine = Engine::read(host)?;
    let link = Link::read(conn, host)?;
    let deployment = render::deployment(conn)?;
    let files = render::server_files(host, &deployment, engine)?;
    let wg_conf = rendered(&files, WG_CONF)?;
    let engine_conf = rendered(&files, config_path(engine))?;
    let wg_conf_written = write_if_changed(host, &link.interface, wg_conf)?;
    let mut reload = false;
    let cdn_data = files
        .iter()
        .filter(|file| CDN_DATA.contains(&file.path.as_str()));
    for file in cdn_data.chain([engine_conf]) {
        if write_if_changed(host, &link.interface, file)? && reloads_on(engine, &file.path) {
            reload = true;
        }
    }
    host.wg_syncconf(&link, &strip_wg_quick(&wg_conf.contents))?;
    for route in routes {
        match *route {
            RouteChange::Set(phone, app) => {
                let app_mtu = deployment.settings().app_mtu;
                let mtu = match app {
                    PhoneApp::Groupn => app_mtu.min(GROUPN_PHONE_MTU),
                    PhoneApp::SingBox => app_mtu,
                };
                host.set_phone_route(&link, phone, mtu)?;
            }
            RouteChange::Remove(phone) => host.remove_phone_route(&link, phone)?,
        }
    }
    if reload {
        engine.reload(host)?;
    }
    Ok(Applied {
        wg_conf_written,
        reloaded: reload.then_some(engine),
    })
}

const fn config_path(engine: Engine) -> &'static str {
    match engine {
        Engine::SingBox => SING_BOX_CONF,
        Engine::Hub => HUB_CONF,
    }
}

fn reloads_on(engine: Engine, path: &str) -> bool {
    match engine {
        Engine::SingBox => path == SING_BOX_CONF,
        Engine::Hub => HUB_RELOAD_ON.contains(&path),
    }
}

fn rendered<'a>(
    files: &'a [GeneratedFile],
    path: &'static str,
) -> Result<&'a GeneratedFile, Error> {
    files
        .iter()
        .find(|file| file.path == path)
        .ok_or(Error::NotRendered(path))
}

/// Writes `file` at its installed path unless the hub has it already; returns whether it wrote.
pub(crate) fn write_if_changed(
    host: &impl Host,
    interface: &WgInterface,
    file: &GeneratedFile,
) -> Result<bool, Error> {
    let installed = render::installed_path(&file.path, interface)
        .ok_or_else(|| Error::NotInstallable(file.path.clone()))?;
    let path = Path::new(&installed);
    if host.read_file(path)?.as_deref() == Some(file.contents.as_bytes()) {
        return Ok(false);
    }
    host.write_file(path, file.contents.as_bytes(), file.mode)?;
    Ok(true)
}

/// Removes the wg-quick-only lines from the `[Interface]` section of a `wg0.conf`, leaving
/// what `wg syncconf` reads: the private key, the port and the peers.
pub fn strip_wg_quick(conf: &str) -> String {
    let mut in_interface = false;
    let mut stripped = String::with_capacity(conf.len());
    for line in conf.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            in_interface = trimmed
                .get(..11)
                .is_some_and(|head| head.eq_ignore_ascii_case("[interface]"));
        } else if in_interface && is_wg_quick_key(trimmed) {
            continue;
        }
        stripped.push_str(line);
        stripped.push('\n');
    }
    stripped
}

fn is_wg_quick_key(line: &str) -> bool {
    line.split_once('=').is_some_and(|(key, _)| {
        let key = key.trim().to_ascii_lowercase();
        WG_QUICK_KEYS.contains(&key.as_str())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::ENGINE_MARKER,
        host::fake::{Call, FakeHost},
        testing::{TestDb, case_file, hub_engine_host, imported},
    };

    const HUB_JSON: &str = "/etc/groupn/hub.json";
    const SING_BOX_JSON: &str = "/etc/groupn/sing-box.json";
    const WG_CONF_PATH: &str = "/etc/wireguard/wg0.conf";
    const CDN_CRT: &str = "/etc/groupn/cdn.crt";
    const CDN_KEY: &str = "/etc/groupn/cdn.key";
    const CDN_SCRIPT: &str = "/etc/groupn/cdn-firewall.sh";

    fn sync(case: &str) -> Call {
        Call::SyncConf(strip_wg_quick(&case_file(case, "server/wg0.conf")))
    }

    fn write(path: &str) -> Call {
        Call::Write(path.into())
    }

    /// A database and the hub that runs the hub server on its rendering.
    fn hub_engine(case: &str) -> (TestDb, FakeHost) {
        let (mut db, _) = imported(case);
        let host = hub_engine_host(case, &mut db.conn);
        (db, host)
    }

    #[test]
    fn test_apply_in_sync_only_syncs_wireguard_on_either_engine() {
        for case in ["base", "cdn-edge-subnets"] {
            let (mut db, sing_box) = imported(case);
            let applied = apply(&mut db.conn, &sing_box, &[]).unwrap();
            assert_eq!(
                applied,
                Applied {
                    wg_conf_written: false,
                    reloaded: None
                }
            );
            assert_eq!(sing_box.take_calls(), [sync(case)], "{case}");

            let (mut db, hub) = hub_engine(case);
            let applied = apply(&mut db.conn, &hub, &[]).unwrap();
            assert_eq!(applied.reloaded, None, "{case}");
            assert_eq!(hub.take_calls(), [sync(case)], "{case}");
        }
    }

    #[test]
    fn test_apply_on_the_hub_engine_signals_the_hub_when_its_config_changed() {
        let (mut db, hub) = hub_engine("base");
        let hub = hub.with_file(HUB_JSON, "{}");
        let applied = apply(&mut db.conn, &hub, &[]).unwrap();
        assert_eq!(applied.reloaded, Some(Engine::Hub));
        assert!(!applied.wg_conf_written);
        assert_eq!(
            hub.take_calls(),
            [write(HUB_JSON), sync("base"), Call::ReloadHub]
        );
        assert_ne!(hub.file(HUB_JSON).as_deref(), Some("{}"));
        assert_eq!(
            hub.file(SING_BOX_JSON),
            Some(case_file("base", "server/sing-box.json"))
        );
    }

    #[test]
    fn test_apply_on_the_hub_engine_signals_the_hub_for_a_new_cdn_certificate_or_key() {
        for stale in [CDN_CRT, CDN_KEY] {
            let (mut db, hub) = hub_engine("cdn-no-edge-no-apps");
            let hub = hub.with_file(stale, "old");
            let applied = apply(&mut db.conn, &hub, &[]).unwrap();
            assert_eq!(applied.reloaded, Some(Engine::Hub), "{stale}");
            assert_eq!(
                hub.take_calls(),
                [write(stale), sync("cdn-no-edge-no-apps"), Call::ReloadHub],
                "{stale}"
            );
        }
    }

    #[test]
    fn test_apply_on_the_hub_engine_leaves_the_hub_alone_for_wg_conf_and_script() {
        let (mut db, hub) = hub_engine("cdn-no-edge-no-apps");
        let hub = hub
            .with_file(WG_CONF_PATH, "[Interface]\n")
            .with_file(CDN_SCRIPT, "#!/bin/sh\n");
        let applied = apply(&mut db.conn, &hub, &[]).unwrap();
        assert!(applied.wg_conf_written);
        assert_eq!(applied.reloaded, None);
        assert_eq!(
            hub.take_calls(),
            [
                write(WG_CONF_PATH),
                write(CDN_SCRIPT),
                sync("cdn-no-edge-no-apps")
            ]
        );
    }

    #[test]
    fn test_apply_on_the_sing_box_engine_reloads_sing_box_only_for_its_config() {
        let (mut db, hub) = imported("cdn-no-edge-no-apps");
        let hub = hub.with_file(SING_BOX_JSON, "{}").with_file(CDN_CRT, "old");
        let applied = apply(&mut db.conn, &hub, &[]).unwrap();
        assert_eq!(applied.reloaded, Some(Engine::SingBox));
        assert_eq!(
            hub.take_calls(),
            [
                write(CDN_CRT),
                write(SING_BOX_JSON),
                sync("cdn-no-edge-no-apps"),
                Call::ReloadSingBox
            ]
        );

        let hub = hub.with_file(CDN_KEY, "old");
        let applied = apply(&mut db.conn, &hub, &[]).unwrap();
        assert_eq!(applied.reloaded, None);
        assert_eq!(
            hub.take_calls(),
            [write(CDN_KEY), sync("cdn-no-edge-no-apps")]
        );
    }

    #[test]
    fn test_apply_with_a_marker_that_names_no_engine_changes_nothing() {
        let (mut db, hub) = imported("base");
        let hub = hub.with_file(ENGINE_MARKER, "both\n");
        assert!(matches!(
            apply(&mut db.conn, &hub, &[]),
            Err(Error::EngineMarker { .. })
        ));
        assert_eq!(hub.take_calls(), []);
    }

    #[test]
    fn test_strip_wg_quick_keeps_only_what_wg_reads() {
        let stripped = strip_wg_quick(&case_file("cdn-edge-subnets", "server/wg0.conf"));
        for gone in ["Address", "MTU", "PostUp", "PostDown"] {
            assert!(
                !stripped.lines().any(|line| line.starts_with(gone)),
                "{gone}"
            );
        }
        let kept: Vec<&str> = stripped
            .lines()
            .filter(|line| !line.starts_with("PrivateKey") && !line.starts_with("PublicKey"))
            .collect();
        assert_eq!(
            kept,
            [
                "[Interface]",
                "ListenPort = 51820",
                "# WG and wgframe ports are loopback-only; only REALITY :443 is public",
                "",
                "[Peer]  # office-router (node)",
                "AllowedIPs = 10.66.0.2/32, 192.168.10.0/24",
                "",
                "[Peer]  # desk-01 (node)",
                "AllowedIPs = 10.66.0.11/32",
                "",
                "[Peer]  # lab-05 (node)",
                "AllowedIPs = 10.66.0.20/32, 192.168.20.0/24, 172.16.5.0/24",
                "",
                "[Peer]  # phone-03 (app)",
                "AllowedIPs = 10.66.0.13/32",
            ]
        );
        assert_eq!(
            stripped
                .lines()
                .filter(|l| l.starts_with("PrivateKey"))
                .count(),
            1
        );
    }

    #[test]
    fn test_strip_wg_quick_matches_keys_in_any_case_and_only_in_interface() {
        let conf = "[interface]\nmtu=1420\nListenPort = 1\n[Peer]\nAddress = kept\n";
        assert_eq!(
            strip_wg_quick(conf),
            "[interface]\nListenPort = 1\n[Peer]\nAddress = kept\n"
        );
    }
}
