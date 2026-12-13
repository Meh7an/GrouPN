//! The server-wide settings an admin changes: the site REALITY borrows and the CDN fallback.
//!
//! Both rewrite the engine's config (`sing-box.json` or `hub.json`) and reload the engine, which
//! [`apply`] does. The companion never touches the firewall
//! (Mehran, 2026-12-04), and its hardened unit cannot write `/etc/systemd/system`, so the CDN
//! fallback's unit is installed and started by a root step:
//! [`CDN_ON_STEP`](shared::api::CDN_ON_STEP).

use diesel::{Connection, SqliteConnection};
use shared::{
    CdnSettings, DomainName, ServerSettings, ServerState,
    api::{cdn_root_step, check_cdn},
};

use crate::{apply::apply, db::repo, error::Error, host::Host};

/// The `out/` path of the CDN fallback's firewall unit, which only root installs.
pub const CDN_UNIT: &str = "server/cdn-firewall.service";

/// Returns the stored settings.
///
/// # Errors
/// [`Error::NotImported`] before the import; [`Error::Db`].
pub fn current(conn: &mut SqliteConnection) -> Result<ServerSettings, Error> {
    repo::load_settings(conn)?.ok_or(Error::NotImported)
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
/// the CDN files and keys on the hub, as gen.py does. Returns the root step the hub needs
/// next, from [`cdn_root_step`].
///
/// # Errors
/// As [`check_cdn`] (as [`Error::Refused`]) and [`current`]; [`Error::Render`] if a
/// certificate cannot be made; otherwise as [`apply`].
pub fn set_cdn(
    conn: &mut SqliteConnection,
    host: &impl Host,
    cdn: Option<CdnSettings>,
) -> Result<Option<&'static str>, Error> {
    let mut settings = current(conn)?;
    check_cdn(settings.cdn.as_ref(), cdn.as_ref())?;
    let root_step = cdn_root_step(settings.cdn.is_some(), cdn.is_some());
    settings.cdn = cdn;
    conn.transaction(|conn| {
        let keys = repo::load_server_keys(conn)?.ok_or(Error::NotImported)?;
        let state = overlay_core::ensure_keys(Some(ServerState::new(keys)), &settings, &[])?;
        repo::save_server_keys(conn, &state.server)?;
        repo::save_settings(conn, &settings)?;
        Ok::<_, Error>(())
    })?;
    apply(conn, host, &[])?;
    Ok(root_step)
}

#[cfg(test)]
mod tests {
    use shared::{
        CdnPort,
        api::{ApiError, CDN_OFF_STEP, CDN_ON_STEP},
    };

    use super::*;
    use crate::{
        engine::Engine,
        host::fake::{Call, FakeHost},
        render,
        testing::{case_file, hub_engine_host, imported},
    };

    const SING_BOX: &str = "/etc/groupn/sing-box.json";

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
    fn test_set_reality_sni_on_the_hub_engine_rewrites_hub_json_and_signals_the_hub() {
        let (mut db, _) = imported("base");
        let host = hub_engine_host("base", &mut db.conn);
        set_reality_sni(&mut db.conn, &host, "www.example.org".parse().unwrap()).unwrap();
        assert!(file(&host, "/etc/groupn/hub.json").contains("\"www.example.org\""));
        assert!(!file(&host, SING_BOX).contains("www.example.org"));
        let calls = host.take_calls();
        assert!(calls.contains(&Call::ReloadHub));
        assert!(!calls.contains(&Call::ReloadSingBox));
        render::check_installed(&mut db.conn, &host).unwrap();
        assert_eq!(Engine::read(&host).unwrap(), Engine::Hub);
    }

    #[test]
    fn test_set_cdn_on_the_hub_engine_writes_its_files_before_signaling_the_hub() {
        let (mut db, _) = imported("base");
        let host = hub_engine_host("base", &mut db.conn);
        let step = set_cdn(&mut db.conn, &host, Some(cdn("cdn.example.net", 8443))).unwrap();
        assert_eq!(step, Some(CDN_ON_STEP));
        let calls = host.take_calls();
        let position = |wanted: &Call| calls.iter().position(|call| call == wanted).unwrap();
        let signal = position(&Call::ReloadHub);
        for path in [
            "/etc/groupn/cdn.crt",
            "/etc/groupn/cdn.key",
            "/etc/groupn/hub.json",
        ] {
            assert!(position(&Call::Write(path.into())) < signal, "{path}");
        }
        assert!(file(&host, "/etc/groupn/hub.json").contains("8443"));
        assert!(
            host.file("/etc/systemd/system/cdn-firewall.service")
                .is_none()
        );
        assert!(!calls.contains(&Call::ReloadSingBox));
    }

    #[test]
    fn test_set_cdn_new_domain_on_the_hub_engine_signals_the_hub_for_the_new_certificate() {
        let (mut db, _) = imported("cdn-no-edge-no-apps");
        let host = hub_engine_host("cdn-no-edge-no-apps", &mut db.conn);
        let port = current(&mut db.conn)
            .unwrap()
            .cdn
            .unwrap()
            .origin_port
            .get();
        set_cdn(&mut db.conn, &host, Some(cdn("cdn2.example.net", port))).unwrap();
        let calls = host.take_calls();
        assert!(calls.contains(&Call::Write("/etc/groupn/cdn.crt".into())));
        assert!(!calls.contains(&Call::Write("/etc/groupn/hub.json".into())));
        assert!(calls.contains(&Call::ReloadHub));
    }

    #[test]
    fn test_set_cdn_on_writes_its_files_but_not_the_unit() {
        let (mut db, host) = imported("base");
        let step = set_cdn(&mut db.conn, &host, Some(cdn("cdn.example.net", 8443))).unwrap();
        assert_eq!(step, Some(CDN_ON_STEP));
        for path in [
            "/etc/groupn/cdn.key",
            "/etc/groupn/cdn.crt",
            "/etc/groupn/cdn-firewall.sh",
        ] {
            assert!(host.file(path).is_some(), "{path}");
        }
        assert!(
            host.file("/etc/systemd/system/cdn-firewall.service")
                .is_none()
        );
        assert!(file(&host, "/etc/groupn/cdn-firewall.sh").contains("--dport 8443"));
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
        let step = set_cdn(&mut db.conn, &host, Some(cdn("cdn2.example.net", port))).unwrap();
        assert_eq!(step, None);
        let after = repo::load_server_keys(&mut db.conn)
            .unwrap()
            .unwrap()
            .cdn
            .unwrap();
        assert_eq!(after.path, before.path);
        assert_ne!(after.certificate, before.certificate);
        assert!(file(&host, "/etc/groupn/cdn.crt").contains("BEGIN CERTIFICATE"));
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
        let step = set_cdn(&mut db.conn, &host, None).unwrap();
        assert_eq!(step, Some(CDN_OFF_STEP));
        assert!(current(&mut db.conn).unwrap().cdn.is_none());
        assert!(
            repo::load_server_keys(&mut db.conn)
                .unwrap()
                .unwrap()
                .cdn
                .is_some()
        );
        assert!(host.file("/etc/groupn/cdn-firewall.sh").is_some());
        render::check_installed(&mut db.conn, &host).unwrap();
    }
}
