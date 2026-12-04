//! Bringing the hub in line with the database after a peer change.

use std::path::Path;

use diesel::SqliteConnection;
use overlay_core::GeneratedFile;
use shared::HostNumber;

use crate::{
    error::Error,
    host::Host,
    render::{self, SING_BOX_CONF, WG_CONF},
};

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
    Set(HostNumber),
    Remove(HostNumber),
}

/// What [`apply`] changed on the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub wg_conf_written: bool,
    pub sing_box_reloaded: bool,
}

/// Renders the server files from the database and applies them, in this order:
/// 1. `wg0.conf` and `sing-box.json` are rewritten where they differ from the rendering;
/// 2. WireGuard gets the stripped `wg0.conf` through `wg syncconf`, every time, so a step
///    that failed before is caught up and the other tunnels stay up;
/// 3. the phone routes in `routes` are set or removed;
/// 4. sing-box reloads, only when its config changed, since a reload drops every live
///    REALITY connection.
///
/// The database is already committed; a failed step returns its error, and the next call
/// applies everything again.
///
/// # Errors
/// [`Error::NotImported`], [`Error::Db`], [`Error::Render`] or [`Error::Host`].
pub fn apply(
    conn: &mut SqliteConnection,
    host: &impl Host,
    routes: &[RouteChange],
) -> Result<Applied, Error> {
    let deployment = render::deployment(conn)?;
    let files = render::server_files(&deployment)?;
    let wg_conf = rendered(&files, WG_CONF)?;
    let sing_box = rendered(&files, SING_BOX_CONF)?;
    let wg_conf_written = write_if_changed(host, wg_conf)?;
    let sing_box_written = write_if_changed(host, sing_box)?;
    host.wg_syncconf(&strip_wg_quick(&wg_conf.contents))?;
    for route in routes {
        match *route {
            RouteChange::Set(phone) => {
                host.set_phone_route(phone, deployment.settings().app_mtu)?
            }
            RouteChange::Remove(phone) => host.remove_phone_route(phone)?,
        }
    }
    if sing_box_written {
        host.reload_sing_box()?;
    }
    Ok(Applied {
        wg_conf_written,
        sing_box_reloaded: sing_box_written,
    })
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
pub(crate) fn write_if_changed(host: &impl Host, file: &GeneratedFile) -> Result<bool, Error> {
    let installed = render::installed_path(&file.path)
        .ok_or_else(|| Error::NotInstallable(file.path.clone()))?;
    let path = Path::new(installed);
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
    use crate::testing::case_file;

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
