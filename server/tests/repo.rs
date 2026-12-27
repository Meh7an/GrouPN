//! The repository against a temporary database. Every key and ID is fake: one byte repeated.

use std::num::NonZeroU16;

use diesel::{
    ExpressionMethods, QueryDsl, RunQueryDsl,
    result::{DatabaseErrorKind, Error},
    sql_query,
    sqlite::SqliteConnection,
};
use server::db::{
    DbError,
    models::ChallengeRow,
    open,
    repo::{self, AnnouncedService, PeerKeys},
    schema::peers,
};
use shared::{
    AccessLevel, AdminAction, AdminKeyAlgorithm, AdminKeyRef, AuditEntry, AuditOutcome, CdnKeys,
    CdnPort, CdnSettings, DeviceKind, Host, HostNumber, KeyFingerprint, Overlay, Peer, PeerName,
    ProfileId, Protocol, Reachability, ServerSettings, ServerState, ServiceSpec, Timestamp,
    VlessUuid, WgPrivateKey, WgPublicKey,
    api::{ApiError, ListedNames, Nonce},
    device::{DeviceKey, ListedDevice},
};
use tempfile::TempDir;

const STATE_FIXTURE: &str = include_str!("../../shared/tests/fixtures/state.fake.json");
const FAKE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nZmFrZS1rZXk=\n-----END PRIVATE KEY-----\n";
const FAKE_CERT_PEM: &str =
    "-----BEGIN CERTIFICATE-----\nZmFrZS1jZXJ0\n-----END CERTIFICATE-----\n";

fn open_temp() -> (TempDir, SqliteConnection) {
    let dir = TempDir::new().unwrap();
    let conn = open(&dir.path().join("groupn.db")).unwrap();
    (dir, conn)
}

fn at(seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_764_600_000 + seconds)
}

fn host(number: u8) -> HostNumber {
    HostNumber::new(number).unwrap()
}

fn name(text: &str) -> PeerName {
    text.parse().unwrap()
}

fn peer(peer_name: &str, kind: DeviceKind, number: u8, subnets: &[&str]) -> Peer {
    let subnets = subnets
        .iter()
        .map(|subnet| subnet.parse().unwrap())
        .collect();
    Peer::new(name(peer_name), kind, host(number), subnets).unwrap()
}

fn keys(seed: u8) -> PeerKeys {
    PeerKeys {
        vless_uuid: VlessUuid::from_bytes([seed; 16]),
        wg_private_key: Some(WgPrivateKey::from_bytes([seed; 32])),
        wg_public_key: WgPublicKey::from_bytes([seed.wrapping_add(0x80); 32]),
    }
}

fn is_unique_violation(result: Result<(), DbError>) -> bool {
    matches!(
        result,
        Err(DbError::Query(Error::DatabaseError(
            DatabaseErrorKind::UniqueViolation,
            _
        )))
    )
}

fn signer(seed: u8) -> AdminKeyRef {
    AdminKeyRef {
        fingerprint: KeyFingerprint::from_digest([seed; 32]),
        algorithm: AdminKeyAlgorithm::SkEd25519,
        comment: "admin@laptop-02".to_owned(),
    }
}

#[test]
fn test_fake_state_json_when_stored_reads_back_the_same_keys() {
    let state = ServerState::from_json(STATE_FIXTURE).unwrap();
    let (_dir, mut conn) = open_temp();

    repo::save_server_keys(&mut conn, &state.server).unwrap();
    for (index, client) in state.clients().iter().enumerate() {
        let number = u8::try_from(index).unwrap() + 2;
        let device = Peer::new(
            client.name.clone(),
            DeviceKind::Node,
            host(number),
            Vec::new(),
        );
        let client_keys = PeerKeys {
            vless_uuid: client.vless_uuid.clone(),
            wg_private_key: Some(client.wg_private_key.clone()),
            wg_public_key: client.wg_public_key,
        };
        repo::insert_peer(&mut conn, &device.unwrap(), &client_keys, at(0)).unwrap();
    }

    assert_eq!(
        repo::load_server_keys(&mut conn).unwrap(),
        Some(state.server.clone())
    );
    let stored = repo::active_peers(&mut conn).unwrap();
    assert_eq!(stored.len(), state.clients().len());
    for (stored, client) in stored.iter().zip(state.clients()) {
        assert_eq!(stored.peer.name(), &client.name);
        assert_eq!(stored.keys.vless_uuid, client.vless_uuid);
        assert_eq!(
            stored.keys.wg_private_key.as_ref(),
            Some(&client.wg_private_key)
        );
        assert_eq!(stored.keys.wg_public_key, client.wg_public_key);
    }
}

#[test]
fn test_server_keys_when_saved_again_replace_the_row_and_cdn_keys() {
    let mut server = ServerState::from_json(STATE_FIXTURE).unwrap().server;
    let (_dir, mut conn) = open_temp();
    assert_eq!(repo::load_server_keys(&mut conn).unwrap(), None);

    server.cdn = Some(CdnKeys {
        domain: "cdn.example.com".parse().unwrap(),
        private_key: FAKE_KEY_PEM.parse().unwrap(),
        certificate: FAKE_CERT_PEM.parse().unwrap(),
        path: "/fedcba9876543210".parse().unwrap(),
    });
    repo::save_server_keys(&mut conn, &server).unwrap();
    assert_eq!(
        repo::load_server_keys(&mut conn).unwrap(),
        Some(server.clone())
    );

    server.cdn = None;
    repo::save_server_keys(&mut conn, &server).unwrap();
    assert_eq!(repo::load_server_keys(&mut conn).unwrap(), Some(server));
}

#[test]
fn test_a_device_proof_goes_with_its_peer() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    assert_eq!(repo::hub_id(&mut conn).unwrap(), None);
    assert_eq!(repo::device_proofs(&mut conn).unwrap(), []);

    let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([0x44; 32]));
    let wg_public_key = keys(0x11).wg_public_key;
    let proof = DeviceKey::from_bytes([1; 32]).prove(hub, wg_public_key);
    assert!(repo::set_device_proof(&mut conn, desk.name(), Some(&proof)).unwrap());
    let listed = ListedDevice {
        host: host(2),
        wg_public_key,
        proof,
    };
    assert_eq!(repo::device_proofs(&mut conn).unwrap(), [listed]);

    repo::readdress_peer(&mut conn, desk.name(), host(9)).unwrap();
    assert_eq!(repo::device_proofs(&mut conn).unwrap()[0].host, host(9));

    repo::revoke_peer(&mut conn, desk.name(), at(1)).unwrap();
    assert_eq!(repo::device_proofs(&mut conn).unwrap(), []);
    assert!(!repo::set_device_proof(&mut conn, desk.name(), Some(&proof)).unwrap());
    let kept: Option<Vec<u8>> = peers::table
        .select(peers::device_id)
        .first(&mut conn)
        .unwrap();
    assert_eq!(
        kept, None,
        "a revoked peer's row says nothing of its device"
    );
}

#[test]
fn test_secret_columns_hold_raw_bytes() {
    let (_dir, mut conn) = open_temp();
    repo::insert_peer(
        &mut conn,
        &peer("desk-01", DeviceKind::Node, 2, &[]),
        &keys(0x11),
        at(0),
    )
    .unwrap();
    let stored: (Option<Vec<u8>>, Vec<u8>) = peers::table
        .select((peers::wg_private_key, peers::vless_uuid))
        .first(&mut conn)
        .unwrap();
    assert_eq!(stored, (Some(vec![0x11; 32]), vec![0x11; 16]));
}

#[test]
fn test_settings_round_trip_with_and_without_cdn() {
    let (_dir, mut conn) = open_temp();
    assert_eq!(repo::load_settings(&mut conn).unwrap(), None);

    let mut settings = ServerSettings {
        server_address: "203.0.113.7".parse().unwrap(),
        reality_sni: "www.microsoft.com".parse().unwrap(),
        node_mtu: 60000,
        app_mtu: 9000,
        cdn: Some(CdnSettings {
            domain: "cdn.example.com".parse().unwrap(),
            origin_port: CdnPort::new(8443).unwrap(),
            edge: Some("104.16.0.1".parse::<Host>().unwrap()),
        }),
        overlay: Overlay::DEFAULT,
        reality_port: 443,
        hub_listen: None,
    };
    repo::save_settings(&mut conn, &settings).unwrap();
    assert_eq!(
        repo::load_settings(&mut conn).unwrap(),
        Some(settings.clone())
    );
    assert_eq!(repo::load_overlay(&mut conn).unwrap(), Overlay::DEFAULT);
    assert!(repo::lan_direct(&mut conn).unwrap(), "on by default");
    assert!(repo::set_lan_direct(&mut conn, false).unwrap());

    settings.cdn = None;
    settings.overlay = "10.67.0.0/24".parse().unwrap();
    settings.reality_port = 8443;
    settings.hub_listen = Some("127.0.0.1:8444".parse().unwrap());
    repo::save_settings(&mut conn, &settings).unwrap();
    assert_eq!(
        repo::load_settings(&mut conn).unwrap(),
        Some(settings.clone())
    );
    assert_eq!(repo::load_overlay(&mut conn).unwrap(), settings.overlay);
    assert!(
        !repo::lan_direct(&mut conn).unwrap(),
        "saving the settings keeps the switch"
    );
}

#[test]
fn test_lan_direct_before_the_settings_is_off_and_cannot_be_set() {
    let (_dir, mut conn) = open_temp();
    assert!(!repo::lan_direct(&mut conn).unwrap());
    assert!(!repo::set_lan_direct(&mut conn, true).unwrap());
}

#[test]
fn test_peer_subnets_keep_their_order() {
    let (_dir, mut conn) = open_temp();
    let node = peer(
        "desk-01",
        DeviceKind::Node,
        2,
        &["192.168.20.0/24", "10.10.0.0/16", "192.168.1.0/24"],
    );
    repo::insert_peer(&mut conn, &node, &keys(0x11), at(0)).unwrap();
    let phone = peer("phone-03", DeviceKind::App, 3, &[]);
    repo::insert_peer(&mut conn, &phone, &keys(0x22), at(1)).unwrap();

    let stored = repo::active_peers(&mut conn).unwrap();
    let peers: Vec<&Peer> = stored.iter().map(|stored| &stored.peer).collect();
    assert_eq!(peers, [&node, &phone]);
    let found = repo::find_active_peer(&mut conn, &name("desk-01")).unwrap();
    assert_eq!(found.map(|stored| stored.peer), Some(node));
}

#[test]
fn test_peer_with_an_active_name_host_or_subnet_is_refused() {
    let (_dir, mut conn) = open_temp();
    let node = peer("desk-01", DeviceKind::Node, 2, &["192.168.20.0/24"]);
    repo::insert_peer(&mut conn, &node, &keys(0x11), at(0)).unwrap();

    let same_name = peer("desk-01", DeviceKind::Node, 3, &[]);
    let same_host = peer("desk-02", DeviceKind::Node, 2, &[]);
    let same_subnet = peer("desk-03", DeviceKind::Node, 4, &["192.168.20.0/24"]);
    for (index, refused) in [same_name, same_host, same_subnet].iter().enumerate() {
        let seed = 0x20 + u8::try_from(index).unwrap();
        let result = repo::insert_peer(&mut conn, refused, &keys(seed), at(1));
        assert!(
            is_unique_violation(result),
            "{} was accepted",
            refused.name()
        );
    }
    assert_eq!(repo::active_peers(&mut conn).unwrap().len(), 1);
}

#[test]
fn test_peer_when_revoked_wipes_its_key_and_frees_its_name_host_and_subnets() {
    let (_dir, mut conn) = open_temp();
    let node = peer("desk-01", DeviceKind::Node, 2, &["192.168.20.0/24"]);
    repo::insert_peer(&mut conn, &node, &keys(0x11), at(0)).unwrap();
    let http = AnnouncedService {
        spec: ServiceSpec {
            name: "Web".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(80).unwrap(),
            level: AccessLevel::Lan,
        },
        description: None,
    };
    repo::replace_services(&mut conn, &name("desk-01"), &[http], at(1)).unwrap();

    assert!(repo::revoke_peer(&mut conn, &name("desk-01"), at(2)).unwrap());
    assert!(!repo::revoke_peer(&mut conn, &name("desk-01"), at(3)).unwrap());
    assert!(repo::active_peers(&mut conn).unwrap().is_empty());
    assert!(repo::services(&mut conn).unwrap().is_empty());
    let revoked: (Option<Vec<u8>>, Option<Timestamp>) = peers::table
        .select((peers::wg_private_key, peers::revoked_at))
        .first(&mut conn)
        .unwrap();
    assert_eq!(revoked, (None, Some(at(2))));

    repo::insert_peer(&mut conn, &node, &keys(0x33), at(4)).unwrap();
    let stored = repo::active_peers(&mut conn).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].keys, keys(0x33));
}

#[test]
fn test_manual_names_are_replaced_in_order_and_go_with_a_revoked_peer() {
    let (_dir, mut conn) = open_temp();
    let nas = peer("nas-04", DeviceKind::Node, 24, &[]);
    repo::insert_peer(&mut conn, &nas, &keys(0x11), at(0)).unwrap();
    let phone = peer("phone-03", DeviceKind::App, 3, &[]);
    repo::insert_peer(&mut conn, &phone, &keys(0x22), at(0)).unwrap();
    assert!(repo::manual_names(&mut conn).unwrap().is_empty());

    let set = |conn: &mut SqliteConnection, peer: &str, names: &[&str]| {
        let names: Vec<PeerName> = names.iter().map(|text| name(text)).collect();
        repo::replace_manual_names(conn, &name(peer), &names)
    };
    assert!(set(&mut conn, "phone-03", &["pocket"]).unwrap());
    assert!(set(&mut conn, "nas-04", &["files", "bank"]).unwrap());
    assert!(set(&mut conn, "nas-04", &["photos", "bank"]).unwrap());
    assert!(!set(&mut conn, "laptop-02", &["work"]).unwrap());
    let listed = |number, names: &[&str]| ListedNames {
        host: host(number),
        names: names.iter().map(|text| name(text)).collect(),
    };
    assert_eq!(
        repo::manual_names(&mut conn).unwrap(),
        [listed(24, &["photos", "bank"]), listed(3, &["pocket"])]
    );
    assert_eq!(
        repo::manual_name_holder(&mut conn, &name("bank")).unwrap(),
        Some(name("nas-04"))
    );
    assert_eq!(
        repo::manual_name_holder(&mut conn, &name("files")).unwrap(),
        None
    );

    let taken = set(&mut conn, "phone-03", &["handy", "bank"]);
    assert!(is_unique_violation(taken.map(drop)));
    assert_eq!(
        repo::manual_names(&mut conn).unwrap()[1],
        listed(3, &["pocket"]),
        "a refused list leaves the old one"
    );

    assert!(repo::revoke_peer(&mut conn, &name("nas-04"), at(1)).unwrap());
    assert_eq!(
        repo::manual_names(&mut conn).unwrap(),
        [listed(3, &["pocket"])]
    );
    assert!(set(&mut conn, "phone-03", &["bank"]).unwrap());
}

#[test]
fn test_peer_readdress_moves_only_to_a_free_host() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    let phone = peer("phone-03", DeviceKind::App, 3, &[]);
    repo::insert_peer(&mut conn, &phone, &keys(0x22), at(0)).unwrap();

    assert!(repo::readdress_peer(&mut conn, &name("desk-01"), host(40)).unwrap());
    let taken = repo::readdress_peer(&mut conn, &name("desk-01"), host(3));
    assert!(is_unique_violation(taken.map(drop)));
    assert!(!repo::readdress_peer(&mut conn, &name("laptop-02"), host(41)).unwrap());

    let found = repo::find_active_peer(&mut conn, &name("desk-01")).unwrap();
    assert_eq!(found.map(|stored| stored.peer.host()), Some(host(40)));
}

#[test]
fn test_services_replace_and_record_probes() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    let share = AnnouncedService {
        spec: ServiceSpec {
            name: "File share".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(445).unwrap(),
            level: AccessLevel::Internet,
        },
        description: Some("Photos and backups".to_owned()),
    };
    let game = AnnouncedService {
        spec: ServiceSpec {
            name: "Game server".parse().unwrap(),
            protocol: Protocol::Udp,
            port: NonZeroU16::new(27015).unwrap(),
            level: AccessLevel::Lan,
        },
        description: None,
    };
    let desk_name = name("desk-01");
    let announced = [share.clone(), game.clone()];
    assert!(repo::replace_services(&mut conn, &desk_name, &announced, at(1)).unwrap());
    assert!(!repo::replace_services(&mut conn, &name("laptop-02"), &announced, at(1)).unwrap());

    let probed = Reachability::Reachable { checked_at: at(2) };
    let port = share.spec.port;
    assert!(repo::set_reachability(&mut conn, &desk_name, Protocol::Tcp, port, probed).unwrap());
    let unknown = NonZeroU16::new(8080).unwrap();
    assert!(
        !repo::set_reachability(&mut conn, &desk_name, Protocol::Tcp, unknown, probed).unwrap()
    );

    let stored = repo::services(&mut conn).unwrap();
    let found: Vec<_> = stored
        .iter()
        .map(|stored| (&stored.peer, &stored.service, stored.reachability))
        .collect();
    assert_eq!(
        found,
        [
            (&desk_name, &share, probed),
            (&desk_name, &game, Reachability::NotChecked),
        ]
    );

    assert!(
        repo::replace_services(&mut conn, &desk_name, std::slice::from_ref(&game), at(3)).unwrap()
    );
    let stored = repo::services(&mut conn).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].service, game);
    assert_eq!(stored[0].announced_at, at(3));
}

#[test]
fn test_services_sharing_a_protocol_and_port_are_refused() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    let web = |label: &str| AnnouncedService {
        spec: ServiceSpec {
            name: label.parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(80).unwrap(),
            level: AccessLevel::Lan,
        },
        description: None,
    };
    let result = repo::replace_services(&mut conn, &name("desk-01"), &[web("A"), web("B")], at(1));
    assert!(is_unique_violation(result.map(drop)));
    assert!(repo::services(&mut conn).unwrap().is_empty());
}

fn leveled(label: &str, port: u16, level: AccessLevel) -> AnnouncedService {
    AnnouncedService {
        spec: ServiceSpec {
            name: label.parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(port).unwrap(),
            level,
        },
        description: None,
    }
}

#[test]
fn test_services_store_and_return_each_level() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    let announced = [
        leveled("SSH", 22, AccessLevel::Full),
        leveled("Web", 80, AccessLevel::Internet),
        leveled("Files", 445, AccessLevel::Lan),
    ];
    repo::replace_services(&mut conn, &name("desk-01"), &announced, at(1)).unwrap();

    let levels: Vec<AccessLevel> = repo::services(&mut conn)
        .unwrap()
        .iter()
        .map(|stored| stored.service.spec.level)
        .collect();
    assert_eq!(
        levels,
        [AccessLevel::Full, AccessLevel::Internet, AccessLevel::Lan]
    );
}

#[test]
fn test_services_replaced_keep_a_level_only_when_the_new_list_gives_it() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    let desk_name = name("desk-01");
    let first = [
        leveled("SSH", 22, AccessLevel::Full),
        leveled("Web", 80, AccessLevel::Internet),
    ];
    repo::replace_services(&mut conn, &desk_name, &first, at(1)).unwrap();

    let second = [
        leveled("SSH", 22, AccessLevel::Internet),
        leveled("Web", 80, AccessLevel::default()),
    ];
    repo::replace_services(&mut conn, &desk_name, &second, at(2)).unwrap();
    let stored: Vec<_> = repo::services(&mut conn)
        .unwrap()
        .into_iter()
        .map(|stored| (stored.service.spec.port.get(), stored.service.spec.level))
        .collect();
    assert_eq!(
        stored,
        [(22, AccessLevel::Internet), (80, AccessLevel::Lan)]
    );
}

#[test]
fn test_service_level_outside_the_three_words_is_refused_by_the_database() {
    let (_dir, mut conn) = open_temp();
    let desk = peer("desk-01", DeviceKind::Node, 2, &[]);
    repo::insert_peer(&mut conn, &desk, &keys(0x11), at(0)).unwrap();
    repo::replace_services(
        &mut conn,
        &name("desk-01"),
        &[leveled("SSH", 22, AccessLevel::Lan)],
        at(1),
    )
    .unwrap();
    let wrong = sql_query("UPDATE services SET level = 'wan'").execute(&mut conn);
    assert!(matches!(
        wrong,
        Err(Error::DatabaseError(DatabaseErrorKind::CheckViolation, _))
    ));
}

#[test]
fn test_admin_keys_insert_find_and_remove() {
    let (_dir, mut conn) = open_temp();
    let key = signer(0x44);
    repo::insert_admin_key(
        &mut conn,
        &key,
        "sk-ssh-ed25519@openssh.com AAAAfake",
        at(0),
    )
    .unwrap();
    let twice = repo::insert_admin_key(
        &mut conn,
        &key,
        "sk-ssh-ed25519@openssh.com AAAAfake",
        at(1),
    );
    assert!(is_unique_violation(twice));

    let found = repo::find_admin_key(&mut conn, key.fingerprint)
        .unwrap()
        .unwrap();
    assert_eq!(found.key, key);
    assert_eq!(found.added_at, at(0));
    assert_eq!(repo::admin_keys(&mut conn).unwrap(), [found]);

    assert!(repo::remove_admin_key(&mut conn, key.fingerprint).unwrap());
    assert!(!repo::remove_admin_key(&mut conn, key.fingerprint).unwrap());
    assert_eq!(
        repo::find_admin_key(&mut conn, key.fingerprint).unwrap(),
        None
    );
}

#[test]
fn test_challenge_is_spent_once_and_pruned_after_it_expires() {
    let (_dir, mut conn) = open_temp();
    let challenge = |seed: u8, issued: i64| ChallengeRow {
        nonce: Nonce::from_bytes([seed; 32]),
        caller: host(12),
        message: format!("GrouPN admin challenge v1\nnonce: fake-{seed}\n"),
        issued_at: at(issued),
        expires_at: at(issued + 60),
        spent_at: None,
    };
    let first = challenge(0x55, 0);
    repo::issue_challenge(&mut conn, &first).unwrap();

    assert!(repo::spend_challenge(&mut conn, first.nonce, at(5)).unwrap());
    assert!(!repo::spend_challenge(&mut conn, first.nonce, at(6)).unwrap());
    let found = repo::find_challenge(&mut conn, first.nonce)
        .unwrap()
        .unwrap();
    assert_eq!(found.message, first.message);
    assert_eq!(found.spent_at, Some(at(5)));

    repo::issue_challenge(&mut conn, &challenge(0x66, 59)).unwrap();
    assert!(
        repo::find_challenge(&mut conn, first.nonce)
            .unwrap()
            .is_some()
    );
    repo::issue_challenge(&mut conn, &challenge(0x77, 60)).unwrap();
    assert!(
        repo::find_challenge(&mut conn, first.nonce)
            .unwrap()
            .is_none()
    );
}

#[test]
fn test_audit_log_reads_newest_first_and_refuses_changes() {
    let (_dir, mut conn) = open_temp();
    let unlocked = AuditEntry {
        at: at(0),
        action: AdminAction::Unlock,
        signer: Some(signer(0x44)),
        outcome: AuditOutcome::Done,
    };
    let refused = AuditEntry {
        at: at(1),
        action: AdminAction::RevokePeer {
            name: name("laptop-02"),
        },
        signer: None,
        outcome: AuditOutcome::Refused {
            reason: ApiError::PeerNotFound {
                name: name("laptop-02"),
            },
        },
    };
    repo::append_audit(&mut conn, Some(host(12)), &unlocked).unwrap();
    repo::append_audit(&mut conn, None, &refused).unwrap();

    let log = repo::audit_log(&mut conn, 10).unwrap();
    let lines: Vec<_> = log.iter().map(|line| (line.caller, &line.entry)).collect();
    assert_eq!(lines, [(None, &refused), (Some(host(12)), &unlocked)]);
    assert_eq!(repo::audit_log(&mut conn, 1).unwrap().len(), 1);

    let update = sql_query("UPDATE audit_log SET outcome = 'done'").execute(&mut conn);
    let delete = sql_query("DELETE FROM audit_log").execute(&mut conn);
    for result in [update, delete] {
        let message = result.unwrap_err().to_string();
        assert!(message.contains("append-only"), "{message}");
    }
    assert_eq!(repo::audit_log(&mut conn, 10).unwrap().len(), 2);
}

#[test]
fn test_peer_kind_column_reads_back_as_written() {
    let (_dir, mut conn) = open_temp();
    let phone = peer("phone-03", DeviceKind::App, 3, &[]);
    repo::insert_peer(&mut conn, &phone, &keys(0x22), at(0)).unwrap();
    let kind: String = peers::table
        .select(peers::kind)
        .filter(peers::host.eq(3))
        .first(&mut conn)
        .unwrap();
    assert_eq!(kind, "app");
}

#[test]
fn test_checkpoint_reader_on_old_snapshot_is_busy_until_it_ends() {
    let (dir, mut writer) = open_temp();
    let mut reader = open(&dir.path().join("groupn.db")).unwrap();
    sql_query("PRAGMA busy_timeout = 0")
        .execute(&mut writer)
        .unwrap();
    sql_query("BEGIN").execute(&mut reader).unwrap();
    peers::table.count().get_result::<i64>(&mut reader).unwrap();
    let phone = peer("phone-03", DeviceKind::App, 3, &[]);
    repo::insert_peer(&mut writer, &phone, &keys(0x22), at(0)).unwrap();

    assert!(matches!(
        server::db::checkpoint(&mut writer),
        Err(DbError::CheckpointBusy)
    ));
    sql_query("COMMIT").execute(&mut reader).unwrap();
    server::db::checkpoint(&mut writer).unwrap();
}
