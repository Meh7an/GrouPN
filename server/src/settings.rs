//! The server-wide settings an admin changes: the site REALITY borrows and the CDN fallback.
//!
//! Both rewrite `sing-box.json` and reload sing-box. The companion never touches the firewall
//! (Mehran, 2026-12-04), and its hardened unit cannot write `/etc/systemd/system`, so the CDN
//! fallback's unit is installed and started by a root step:
//! [`CDN_ON_STEP`](shared::api::CDN_ON_STEP).

use diesel::{Connection, SqliteConnection};
use shared::{CdnSettings, DomainName, ServerSettings, ServerState, api::ApiError};

use crate::{
    apply::{apply, write_if_changed},
    db::repo,
    error::Error,
    host::Host,
    render,
};

/// The `out/` path of the CDN fallback's firewall unit, which only root installs.
pub const CDN_UNIT: &str = "server/cdn-firewall.service";

/// The CDN files the companion writes itself, under `/etc/stealth-lan`.
const CDN_FILES: [&str; 3] = ["server/cdn.key", "server/cdn.crt", "server/cdn-firewall.sh"];

/// Returns the stored settings.
///
/// # Errors
/// [`Error::NotImported`] before the import; [`Error::Db`].
pub fn current(conn: &mut SqliteConnection) -> Result<ServerSettings, Error> {
    repo::load_settings(conn)?.ok_or(Error::NotImported)
}

/// Refuses moving a running CDN fallback to another port: the firewall script would lose the
/// old port's rules, so it is turned off and on again instead.
///
/// # Errors
/// [`ApiError::Invalid`].
pub fn check_cdn(current: &ServerSettings, cdn: Option<&CdnSettings>) -> Result<(), ApiError> {
    match (&current.cdn, cdn) {
        (Some(old), Some(new)) if old.origin_port != new.origin_port => Err(ApiError::Invalid {
            message: format!(
                "turn the CDN fallback off before moving it from port {} to {}",
                old.origin_port.get(),
                new.origin_port.get()
            ),
        }),
        _ => Ok(()),
    }
}

/// Changes the site REALITY borrows and applies it. Every client's profile changes with it.
///
/// # Errors
/// As [`current`], then as [`apply`].
pub fn set_reality_sni(
    conn: &mut SqliteConnection,
    host: &impl Host,
    sni: DomainName,
) -> Result<(), Error> {
    let mut settings = current(conn)?;
    settings.reality_sni = sni;
    repo::save_settings(conn, &settings)?;
    apply(conn, host, &[])?;
    Ok(())
}

/// Sets up, changes or removes the CDN fallback, with a new key and certificate when its
/// domain changes (the path is kept, as gen.py does), and applies it. Turning it off leaves
/// the CDN files and keys on the hub, as gen.py does.
///
/// # Errors
/// As [`check_cdn`] (as [`Error::Refused`]) and [`current`]; [`Error::Render`] if a
/// certificate cannot be made; otherwise as [`apply`].
pub fn set_cdn(
    conn: &mut SqliteConnection,
    host: &impl Host,
    cdn: Option<CdnSettings>,
) -> Result<(), Error> {
    let mut settings = current(conn)?;
    check_cdn(&settings, cdn.as_ref())?;
    settings.cdn = cdn;
    conn.transaction(|conn| {
        let keys = repo::load_server_keys(conn)?.ok_or(Error::NotImported)?;
        let state = overlay_core::ensure_keys(Some(ServerState::new(keys)), &settings, &[])?;
        repo::save_server_keys(conn, &state.server)?;
        repo::save_settings(conn, &settings)?;
        Ok::<_, Error>(())
    })?;
    write_cdn_files(conn, host)?;
    apply(conn, host, &[])?;
    Ok(())
}

/// Writes the rendered CDN files under `/etc/stealth-lan` that differ, before sing-box
/// reloads with a config that names them.
fn write_cdn_files(conn: &mut SqliteConnection, host: &impl Host) -> Result<(), Error> {
    let files = render::server_files(&render::deployment(conn)?)?;
    for file in files
        .iter()
        .filter(|file| CDN_FILES.contains(&file.path.as_str()))
    {
        write_if_changed(host, file)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use shared::CdnPort;

    use super::*;
    use crate::{
        host::fake::{Call, FakeHost},
        testing::{case_file, imported},
    };

    const SING_BOX: &str = "/etc/stealth-lan/sing-box.json";

    fn cdn(domain: &str, port: u16) -> CdnSettings {
        CdnSettings {
            domain: domain.parse().unwrap(),
            origin_port: CdnPort::new(port).unwrap(),
            edge: None,
        }
    }

    fn file(host: &FakeHost, path: &str) -> String {
        host.file(path).unwrap()
    }

    #[test]
    fn test_set_reality_sni_rewrites_sing_box_and_reloads() {
        let (mut db, host) = imported("base");
        set_reality_sni(&mut db.conn, &host, "www.example.org".parse().unwrap()).unwrap();
        assert!(file(&host, SING_BOX).contains("\"www.example.org\""));
        assert!(host.take_calls().contains(&Call::ReloadSingBox));
        assert_eq!(
            current(&mut db.conn).unwrap().reality_sni.as_str(),
            "www.example.org"
        );
    }

    #[test]
    fn test_set_cdn_on_writes_its_files_but_not_the_unit() {
        let (mut db, host) = imported("base");
        set_cdn(&mut db.conn, &host, Some(cdn("cdn.example.net", 8443))).unwrap();
        for path in [
            "/etc/stealth-lan/cdn.key",
            "/etc/stealth-lan/cdn.crt",
            "/etc/stealth-lan/cdn-firewall.sh",
        ] {
            assert!(host.file(path).is_some(), "{path}");
        }
        assert!(
            host.file("/etc/systemd/system/cdn-firewall.service")
                .is_none()
        );
        assert!(file(&host, "/etc/stealth-lan/cdn-firewall.sh").contains("--dport 8443"));
        assert!(file(&host, SING_BOX).contains("8443"));
        let keys = repo::load_server_keys(&mut db.conn).unwrap().unwrap();
        assert_eq!(keys.cdn.unwrap().domain.as_str(), "cdn.example.net");
        assert!(matches!(
            render::check_installed(&mut db.conn, &host),
            Err(Error::Drift(_))
        ));
    }

    #[test]
    fn test_set_cdn_new_domain_makes_a_new_certificate_and_keeps_the_path() {
        let (mut db, host) = imported("cdn-no-edge-no-apps");
        let before = repo::load_server_keys(&mut db.conn)
            .unwrap()
            .unwrap()
            .cdn
            .unwrap();
        let port = current(&mut db.conn)
            .unwrap()
            .cdn
            .unwrap()
            .origin_port
            .get();
        set_cdn(&mut db.conn, &host, Some(cdn("cdn2.example.net", port))).unwrap();
        let after = repo::load_server_keys(&mut db.conn)
            .unwrap()
            .unwrap()
            .cdn
            .unwrap();
        assert_eq!(after.path, before.path);
        assert_ne!(after.certificate, before.certificate);
        assert!(file(&host, "/etc/stealth-lan/cdn.crt").contains("BEGIN CERTIFICATE"));
    }

    #[test]
    fn test_set_cdn_refuses_a_port_change_while_on() {
        let (mut db, host) = imported("cdn-no-edge-no-apps");
        let installed = case_file("cdn-no-edge-no-apps", "server/sing-box.json");
        let result = set_cdn(&mut db.conn, &host, Some(cdn("cdn.example.com", 2096)));
        assert!(matches!(
            result,
            Err(Error::Refused(ApiError::Invalid { .. }))
        ));
        assert_eq!(file(&host, SING_BOX), installed);
    }

    #[test]
    fn test_set_cdn_off_keeps_the_files_and_the_keys() {
        let (mut db, host) = imported("cdn-no-edge-no-apps");
        set_cdn(&mut db.conn, &host, None).unwrap();
        assert!(current(&mut db.conn).unwrap().cdn.is_none());
        assert!(
            repo::load_server_keys(&mut db.conn)
                .unwrap()
                .unwrap()
                .cdn
                .is_some()
        );
        assert!(host.file("/etc/stealth-lan/cdn-firewall.sh").is_some());
        render::check_installed(&mut db.conn, &host).unwrap();
    }
}
