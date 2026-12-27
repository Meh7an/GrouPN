//! Adding, revoking and re-addressing peers: the database first, then the hub through
//! [`apply`].
//!
//! The server makes every key (Mehran, 2026-12-04), so adding a peer makes its WireGuard
//! keypair and VLESS UUID here.

use diesel::{Connection, SqliteConnection};
use shared::{
    AddressLease, DeviceKind, HostNumber, Peer, PeerName, PhoneApp, Timestamp,
    api::{ApiError, check_manual_names},
};

use crate::{
    apply::{RouteChange, apply},
    db::{
        self,
        repo::{self, PeerKeys, StoredPeer},
    },
    error::Error,
    host::Host,
    pool,
};

/// Adds `peer` at the address and with the subnets it names, with new keys, and applies it.
///
/// # Errors
/// [`ApiError::NameTaken`], [`ApiError::AddressTaken`] or [`ApiError::Invalid`] (an
/// overlapping subnet) as [`Error::Refused`]; otherwise as [`apply`].
pub fn add_peer(
    conn: &mut SqliteConnection,
    host: &impl Host,
    peer: Peer,
    now: Timestamp,
) -> Result<StoredPeer, Error> {
    let stored = conn.transaction(|conn| {
        check_new_peer(conn, &peer)?;
        let (wg_private_key, wg_public_key) = overlay_core::wg_keypair()?;
        let keys = PeerKeys {
            vless_uuid: overlay_core::vless_uuid()?,
            wg_private_key: Some(wg_private_key),
            wg_public_key,
        };
        repo::insert_peer(conn, &peer, &keys, now)?;
        Ok::<_, Error>(StoredPeer {
            peer,
            keys,
            created_at: now,
            revoked_at: None,
        })
    })?;
    let set = [RouteChange::Set(
        stored.peer.host(),
        stored.peer.phone_app(),
    )];
    apply(conn, host, phone_routes(&stored.peer, &set))?;
    Ok(stored)
}

/// Revokes the peer for good: its private key is wiped, its name, address and subnets are
/// freed, and it leaves WireGuard and sing-box. The database is then checkpointed, so the
/// wiped key does not stay in the write-ahead log; a failed apply still checkpoints.
///
/// # Errors
/// [`ApiError::PeerNotFound`] as [`Error::Refused`]; otherwise as [`apply`], then
/// [`Error::Db`], with [`DbError::CheckpointBusy`](crate::db::DbError::CheckpointBusy) when
/// a reader kept the checkpoint from finishing.
pub fn revoke_peer(
    conn: &mut SqliteConnection,
    host: &impl Host,
    name: &PeerName,
    now: Timestamp,
) -> Result<(), Error> {
    let peer = find(conn, name)?.peer;
    if !repo::revoke_peer(conn, name, now)? {
        return Err(not_found(name));
    }
    let applied = apply(
        conn,
        host,
        phone_routes(&peer, &[RouteChange::Remove(peer.host())]),
    );
    let checkpointed = db::checkpoint(conn);
    applied?;
    Ok(checkpointed?)
}

/// Moves a peer to another free address, as an admin (`ReaddressPeer`). Moving a peer to
/// the address it has changes nothing.
///
/// # Errors
/// [`ApiError::PeerNotFound`] or [`ApiError::AddressTaken`] as [`Error::Refused`];
/// otherwise as [`apply`].
pub fn readdress_peer(
    conn: &mut SqliteConnection,
    host: &impl Host,
    name: &PeerName,
    new_host: HostNumber,
    now: Timestamp,
) -> Result<AddressLease, Error> {
    let change = commit_readdress(conn, name, new_host, now)?;
    change.apply(conn, host)?;
    Ok(change.lease)
}

/// An address change the database holds and the hub does not have yet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "the hub keeps the old address until the change is applied"]
pub struct Readdress {
    pub lease: AddressLease,
    /// The peer's old address, `None` when it asked for the address it has.
    from: Option<HostNumber>,
    kind: DeviceKind,
    app: PhoneApp,
}

impl Readdress {
    /// Whether the peer moved; a move to the address it had changes nothing.
    pub fn moved(&self) -> bool {
        self.from.is_some()
    }

    /// Brings the hub in line with the database, as [`apply`] does.
    ///
    /// # Errors
    /// As [`apply`].
    pub fn apply(&self, conn: &mut SqliteConnection, host: &impl Host) -> Result<(), Error> {
        let Some(from) = self.from else {
            return Ok(());
        };
        let routes = match self.kind {
            DeviceKind::App => vec![
                RouteChange::Remove(from),
                RouteChange::Set(self.lease.host, self.app),
            ],
            DeviceKind::Node => Vec::new(),
        };
        apply(conn, host, &routes).map(drop)
    }
}

/// Moves a peer to another free address in the database only; the caller applies the result.
///
/// # Errors
/// [`ApiError::PeerNotFound`] or [`ApiError::AddressTaken`] as [`Error::Refused`]; otherwise
/// [`Error::Db`].
pub fn commit_readdress(
    conn: &mut SqliteConnection,
    name: &PeerName,
    new_host: HostNumber,
    now: Timestamp,
) -> Result<Readdress, Error> {
    conn.transaction(|conn| {
        let peer = find(conn, name)?.peer;
        let lease = AddressLease {
            peer: name.clone(),
            host: new_host,
            since: now,
        };
        if peer.host() == new_host {
            return Ok(Readdress {
                lease,
                from: None,
                kind: peer.kind(),
                app: peer.phone_app(),
            });
        }
        let active = repo::active_peers(conn)?;
        pool::check_host_free(
            active.iter().map(|stored| &stored.peer),
            new_host,
            Some(name),
        )?;
        repo::readdress_peer(conn, name, new_host)?;
        Ok(Readdress {
            lease,
            from: Some(peer.host()),
            kind: peer.kind(),
            app: peer.phone_app(),
        })
    })
}

/// A peer's own request to move to a free address (`AddressChangeRequest`). Nodes and GrouPN
/// phones may, since their agent rewrites their profile; a sing-box phone cannot rewrite its
/// profile, so only an admin moves it (Mehran, 2026-12-04; GrouPN phones 2026-12-18).
///
/// Only the database changes here. The hub drops replies to the old address once it applies
/// the move, so the caller answers the request first and applies afterwards (Mehran,
/// 2026-12-04).
///
/// # Errors
/// [`ApiError::AdminOnly`] for a sing-box phone; otherwise as [`commit_readdress`].
pub fn request_address(
    conn: &mut SqliteConnection,
    caller: &StoredPeer,
    new_host: HostNumber,
    now: Timestamp,
) -> Result<Readdress, Error> {
    if caller.peer.kind() == DeviceKind::App && !caller.peer.is_groupn_phone() {
        return Err(Error::Refused(ApiError::AdminOnly));
    }
    commit_readdress(conn, caller.peer.name(), new_host, now)
}

/// Checks that `peer` can join: its name, address and subnets are free.
///
/// # Errors
/// [`ApiError::NameTaken`], [`ApiError::AddressTaken`] or [`ApiError::Invalid`] (an
/// overlapping subnet) as [`Error::Refused`]; otherwise [`Error::Db`].
pub fn check_new_peer(conn: &mut SqliteConnection, peer: &Peer) -> Result<(), Error> {
    let overlay = repo::load_overlay(conn)?;
    let active = repo::active_peers(conn)?;
    let others = active.iter().map(|stored| &stored.peer);
    if others.clone().any(|other| other.name() == peer.name())
        || repo::manual_name_holder(conn, peer.name())?.is_some()
    {
        return Err(Error::Refused(ApiError::NameTaken {
            name: peer.name().clone(),
        }));
    }
    pool::check_host_free(others.clone(), peer.host(), None)?;
    pool::check_subnets_free(overlay, others, peer)?;
    Ok(())
}

/// Checks that the active peer `name` can move to `new_host`.
///
/// # Errors
/// [`ApiError::PeerNotFound`] or [`ApiError::AddressTaken`] as [`Error::Refused`];
/// otherwise [`Error::Db`].
pub fn check_readdress(
    conn: &mut SqliteConnection,
    name: &PeerName,
    new_host: HostNumber,
) -> Result<(), Error> {
    find(conn, name)?;
    let active = repo::active_peers(conn)?;
    pool::check_host_free(
        active.iter().map(|stored| &stored.peer),
        new_host,
        Some(name),
    )?;
    Ok(())
}

/// Checks that the active peer `name` is a phone, which alone runs an app.
///
/// # Errors
/// [`ApiError::PeerNotFound`] or [`ApiError::Invalid`] (a node) as [`Error::Refused`];
/// otherwise [`Error::Db`].
pub fn check_phone_app(conn: &mut SqliteConnection, name: &PeerName) -> Result<(), Error> {
    match find(conn, name)?.peer.kind() {
        DeviceKind::App => Ok(()),
        DeviceKind::Node => Err(Error::Refused(ApiError::Invalid {
            message: format!("{name} is a node; only a phone runs the sing-box app or GrouPN"),
        })),
    }
}

/// Switches the phone `name` between the sing-box app and GrouPN's app. Its keys, address and
/// services stay, so switching back undoes it; the hub's route toward it takes the new app's
/// MTU. Setting the app it has changes nothing.
///
/// # Errors
/// As [`check_phone_app`]; otherwise as [`apply`].
pub fn set_phone_app(
    conn: &mut SqliteConnection,
    host: &impl Host,
    name: &PeerName,
    app: PhoneApp,
) -> Result<(), Error> {
    check_phone_app(conn, name)?;
    let peer = find(conn, name)?.peer;
    if peer.phone_app() == app {
        return Ok(());
    }
    if !repo::set_phone_app(conn, name, app)? {
        return Err(not_found(name));
    }
    apply(conn, host, &[RouteChange::Set(peer.host(), app)])?;
    Ok(())
}

/// Checks that the active peer `name` can have `names` besides its own: whoever has a name on this
/// hub keeps it, whether it is a peer's own or was set by hand (Mehran, 2026-12-27).
///
/// # Errors
/// [`ApiError::PeerNotFound`], [`ApiError::NameTaken`] or [`ApiError::Invalid`] (a list
/// [`check_manual_names`] refuses) as [`Error::Refused`]; otherwise [`Error::Db`].
pub fn check_names(
    conn: &mut SqliteConnection,
    name: &PeerName,
    names: &[PeerName],
) -> Result<(), Error> {
    find(conn, name)?;
    check_manual_names(names)?;
    for wanted in names {
        let holder = repo::manual_name_holder(conn, wanted)?;
        if holder.is_some_and(|holder| holder != *name)
            || repo::find_active_peer(conn, wanted)?.is_some()
        {
            return Err(Error::Refused(ApiError::NameTaken {
                name: wanted.clone(),
            }));
        }
    }
    Ok(())
}

/// Replaces the names the peer `name` has besides its own. Only the database changes: the hub's
/// files hold no such name, and the devices read them with the peers.
///
/// # Errors
/// As [`check_names`].
pub fn set_names(
    conn: &mut SqliteConnection,
    name: &PeerName,
    names: &[PeerName],
) -> Result<(), Error> {
    conn.transaction(|conn| {
        check_names(conn, name, names)?;
        if !repo::replace_manual_names(conn, name, names)? {
            return Err(not_found(name));
        }
        Ok(())
    })
}

/// Returns the active peer `name`.
///
/// # Errors
/// [`ApiError::PeerNotFound`] as [`Error::Refused`]; otherwise [`Error::Db`].
pub fn find(conn: &mut SqliteConnection, name: &PeerName) -> Result<StoredPeer, Error> {
    repo::find_active_peer(conn, name)?.ok_or_else(|| not_found(name))
}

fn not_found(name: &PeerName) -> Error {
    Error::Refused(ApiError::PeerNotFound { name: name.clone() })
}

/// Only phones have a capped route on the hub.
fn phone_routes<'a>(peer: &Peer, routes: &'a [RouteChange]) -> &'a [RouteChange] {
    match peer.kind() {
        DeviceKind::App => routes,
        DeviceKind::Node => &[],
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{
        apply::strip_wg_quick,
        host::fake::{Call, FakeHost},
        testing::{NOW, imported},
    };

    const WG_CONF: &str = "/etc/wireguard/wg0.conf";
    const SING_BOX: &str = "/etc/groupn/sing-box.json";

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    fn peer(text: &str, kind: DeviceKind, number: u8, subnets: &[&str]) -> Peer {
        let subnets = subnets
            .iter()
            .map(|subnet| subnet.parse().unwrap())
            .collect();
        Peer::new(name(text), kind, host(number), subnets).unwrap()
    }

    fn written_syncconf(hub: &FakeHost) -> Call {
        Call::SyncConf(strip_wg_quick(&hub.file(WG_CONF).unwrap()))
    }

    fn refusal(result: Result<impl std::fmt::Debug, Error>) -> ApiError {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn test_add_node_makes_keys_and_applies_without_a_route() {
        let (mut db, hub) = imported("base");
        let added = add_peer(
            &mut db.conn,
            &hub,
            peer("lab-05", DeviceKind::Node, 20, &[]),
            NOW,
        )
        .unwrap();
        let private = added.keys.wg_private_key.as_ref().unwrap();
        assert_eq!(
            overlay_core::x25519_public_key(private.expose_bytes()),
            *added.keys.wg_public_key.as_bytes()
        );
        let wg_conf = hub.file(WG_CONF).unwrap();
        assert!(wg_conf.contains("[Peer]  # lab-05 (node)\n"));
        assert!(wg_conf.contains("AllowedIPs = 10.66.0.20/32\n"));
        assert!(hub.file(SING_BOX).unwrap().contains("\"name\": \"lab-05\""));
        assert_eq!(hub.mode(WG_CONF), Some(overlay_core::FileMode::Secret));
        assert_eq!(
            hub.take_calls(),
            [
                Call::Write(PathBuf::from(WG_CONF)),
                Call::Write(PathBuf::from(SING_BOX)),
                written_syncconf(&hub),
                Call::ReloadSingBox,
            ]
        );
        assert_eq!(repo::active_peers(&mut db.conn).unwrap().len(), 5);
    }

    #[test]
    fn test_add_phone_sets_its_route_before_the_reload() {
        let (mut db, hub) = imported("base");
        add_peer(
            &mut db.conn,
            &hub,
            peer("phone-09", DeviceKind::App, 21, &[]),
            NOW,
        )
        .unwrap();
        assert!(
            hub.file(WG_CONF)
                .unwrap()
                .contains("ip route replace 10.66.0.21/32 dev %i mtu 9000")
        );
        assert_eq!(
            hub.take_calls()[2..],
            [
                written_syncconf(&hub),
                Call::SetRoute(host(21), 9000),
                Call::ReloadSingBox,
            ]
        );
    }

    #[test]
    fn test_add_groupn_phone_caps_its_live_route_as_wg_conf_does() {
        let (mut db, hub) = imported("base");
        let phone = peer("phone-09", DeviceKind::App, 21, &[]).with_phone_app(PhoneApp::Groupn);
        add_peer(&mut db.conn, &hub, phone, NOW).unwrap();
        assert!(
            hub.file(WG_CONF)
                .unwrap()
                .contains("ip route replace 10.66.0.21/32 dev %i mtu 4064")
        );
        assert!(hub.take_calls().contains(&Call::SetRoute(host(21), 4064)));
    }

    #[test]
    fn test_add_refuses_taken_name_address_and_overlapping_subnet() {
        let (mut db, hub) = imported("cdn-edge-subnets");
        let taken_name = add_peer(
            &mut db.conn,
            &hub,
            peer("desk-01", DeviceKind::Node, 30, &[]),
            NOW,
        );
        assert_eq!(
            refusal(taken_name),
            ApiError::NameTaken {
                name: name("desk-01")
            }
        );
        let taken_host = add_peer(
            &mut db.conn,
            &hub,
            peer("lab-09", DeviceKind::Node, 11, &[]),
            NOW,
        );
        assert_eq!(
            refusal(taken_host),
            ApiError::AddressTaken {
                host: host(11),
                by: name("desk-01"),
            }
        );
        let overlap = peer("lab-09", DeviceKind::Node, 30, &["192.168.20.64/26"]);
        assert!(matches!(
            refusal(add_peer(&mut db.conn, &hub, overlap, NOW)),
            ApiError::Invalid { .. }
        ));
        assert_eq!(hub.take_calls(), []);
        assert_eq!(repo::active_peers(&mut db.conn).unwrap().len(), 4);
    }

    #[test]
    fn test_revoke_phone_removes_it_and_its_route_and_frees_its_host() {
        let (mut db, hub) = imported("base");
        revoke_peer(&mut db.conn, &hub, &name("phone-03"), NOW).unwrap();
        let wg_conf = hub.file(WG_CONF).unwrap();
        assert!(!wg_conf.contains("phone-03"));
        assert!(!wg_conf.contains("10.66.0.13/32"));
        assert!(!hub.file(SING_BOX).unwrap().contains("phone-03"));
        assert_eq!(
            hub.take_calls()[2..],
            [
                written_syncconf(&hub),
                Call::RemoveRoute(host(13)),
                Call::ReloadSingBox,
            ]
        );
        add_peer(
            &mut db.conn,
            &hub,
            peer("phone-03", DeviceKind::App, 13, &[]),
            NOW,
        )
        .unwrap();
    }

    #[test]
    fn test_revoke_unknown_peer_is_not_found() {
        let (mut db, hub) = imported("base");
        let result = revoke_peer(&mut db.conn, &hub, &name("nobody"), NOW);
        assert_eq!(
            refusal(result),
            ApiError::PeerNotFound {
                name: name("nobody")
            }
        );
        assert_eq!(hub.take_calls(), []);
    }

    #[test]
    fn test_readdress_node_changes_wireguard_only() {
        let (mut db, hub) = imported("base");
        let lease = readdress_peer(&mut db.conn, &hub, &name("desk-01"), host(20), NOW).unwrap();
        assert_eq!(
            lease,
            AddressLease {
                peer: name("desk-01"),
                host: host(20),
                since: NOW,
            }
        );
        assert!(
            hub.file(WG_CONF)
                .unwrap()
                .contains("AllowedIPs = 10.66.0.20/32\n")
        );
        assert_eq!(
            hub.take_calls(),
            [Call::Write(PathBuf::from(WG_CONF)), written_syncconf(&hub)]
        );
    }

    #[test]
    fn test_readdress_phone_moves_its_route() {
        let (mut db, hub) = imported("base");
        readdress_peer(&mut db.conn, &hub, &name("phone-03"), host(21), NOW).unwrap();
        assert_eq!(
            hub.take_calls()[2..],
            [Call::RemoveRoute(host(13)), Call::SetRoute(host(21), 9000)]
        );
    }

    #[test]
    fn test_readdress_to_taken_or_same_host() {
        let (mut db, hub) = imported("base");
        let taken = readdress_peer(&mut db.conn, &hub, &name("desk-01"), host(12), NOW);
        assert_eq!(
            refusal(taken),
            ApiError::AddressTaken {
                host: host(12),
                by: name("laptop-02"),
            }
        );
        readdress_peer(&mut db.conn, &hub, &name("desk-01"), host(11), NOW).unwrap();
        assert_eq!(hub.take_calls(), []);
    }

    #[test]
    fn test_request_address_groupn_phone_may_and_moves_its_capped_route() {
        let (mut db, hub) = imported("base");
        let phone = peer("phone-09", DeviceKind::App, 21, &[]).with_phone_app(PhoneApp::Groupn);
        let stored = add_peer(&mut db.conn, &hub, phone, NOW).unwrap();
        hub.take_calls();
        let change = request_address(&mut db.conn, &stored, host(31), NOW).unwrap();
        assert!(change.moved());
        change.apply(&mut db.conn, &hub).unwrap();
        let calls = hub.take_calls();
        assert!(calls.contains(&Call::RemoveRoute(host(21))));
        assert!(calls.contains(&Call::SetRoute(host(31), 4064)));
    }

    #[test]
    fn test_set_phone_app_keeps_keys_and_moves_the_route_cap_both_ways() {
        let (mut db, hub) = imported("base");
        let before = find(&mut db.conn, &name("phone-03")).unwrap();
        set_phone_app(&mut db.conn, &hub, &name("phone-03"), PhoneApp::Groupn).unwrap();
        let after = find(&mut db.conn, &name("phone-03")).unwrap();
        assert_eq!(after.peer.phone_app(), PhoneApp::Groupn);
        assert_eq!(after.keys, before.keys);
        assert_eq!(after.peer.host(), before.peer.host());
        assert!(
            hub.file(WG_CONF)
                .unwrap()
                .contains("ip route replace 10.66.0.13/32 dev %i mtu 4064")
        );
        assert!(hub.take_calls().contains(&Call::SetRoute(host(13), 4064)));

        set_phone_app(&mut db.conn, &hub, &name("phone-03"), PhoneApp::Groupn).unwrap();
        assert_eq!(hub.take_calls(), []);

        set_phone_app(&mut db.conn, &hub, &name("phone-03"), PhoneApp::SingBox).unwrap();
        assert!(hub.take_calls().contains(&Call::SetRoute(host(13), 9000)));
    }

    #[test]
    fn test_set_phone_app_refuses_a_node_and_an_unknown_peer() {
        let (mut db, hub) = imported("base");
        let node = set_phone_app(&mut db.conn, &hub, &name("desk-01"), PhoneApp::Groupn);
        assert!(matches!(refusal(node), ApiError::Invalid { .. }));
        let unknown = set_phone_app(&mut db.conn, &hub, &name("phone-77"), PhoneApp::Groupn);
        assert_eq!(
            refusal(unknown),
            ApiError::PeerNotFound {
                name: name("phone-77")
            }
        );
        assert_eq!(hub.take_calls(), []);
    }

    #[test]
    fn test_request_address_node_may_sing_box_phone_is_admin_only() {
        let (mut db, hub) = imported("base");
        let phone = repo::find_active_peer(&mut db.conn, &name("phone-03"))
            .unwrap()
            .unwrap();
        let result = request_address(&mut db.conn, &phone, host(30), NOW);
        assert_eq!(refusal(result), ApiError::AdminOnly);
        let node = repo::find_active_peer(&mut db.conn, &name("laptop-02"))
            .unwrap()
            .unwrap();
        let change = request_address(&mut db.conn, &node, host(30), NOW).unwrap();
        assert_eq!(change.lease.host, host(30));
        assert!(change.moved());
        assert_eq!(hub.take_calls(), []);
        change.apply(&mut db.conn, &hub).unwrap();
        assert_eq!(
            hub.take_calls(),
            [Call::Write(PathBuf::from(WG_CONF)), written_syncconf(&hub)]
        );
    }

    #[test]
    fn test_failed_syncconf_keeps_the_database_and_the_next_change_applies_it() {
        let (mut db, _) = imported("base");
        let failing = crate::testing::installed_host("base").failing_syncconf();
        let result = add_peer(
            &mut db.conn,
            &failing,
            peer("lab-05", DeviceKind::Node, 20, &[]),
            NOW,
        );
        assert!(matches!(result, Err(Error::Host(_))));
        assert!(
            repo::find_active_peer(&mut db.conn, &name("lab-05"))
                .unwrap()
                .is_some()
        );

        let hub = crate::testing::installed_host("base");
        revoke_peer(&mut db.conn, &hub, &name("laptop-02"), NOW).unwrap();
        let wg_conf = hub.file(WG_CONF).unwrap();
        assert!(wg_conf.contains("lab-05") && !wg_conf.contains("laptop-02"));
    }
}
