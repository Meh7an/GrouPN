//! The admin routes: the ROADMAP's cases (no signature, a stale one, a replay, a wrong key, a
//! valid one that is audited), every action, refusals before a signature, and the audit and
//! settings reads.

use shared::{
    AccessLevel, AdminAction, AuditOutcome, HostNumber, Timestamp, api::ADMIN_SIGNATURE_NAMESPACE,
};

use super::*;
use crate::{
    admin::{self, CHALLENGE_LIFETIME_SECONDS, UNLOCK_WINDOW_SECONDS, test_keys::Ed25519Key},
    db::repo::{self, StoredAudit},
};

const SING_BOX: &str = "/etc/groupn/sing-box.json";

/// The API with one admin key on the list.
struct Admin {
    api: Api,
    key: Ed25519Key,
}

fn admin_api(case: &str) -> Admin {
    admin_with(case, |hub| hub)
}

fn admin_with(case: &str, hub: impl FnOnce(FakeHost) -> FakeHost) -> Admin {
    let api = api_with(case, hub);
    let key = Ed25519Key::new("you@laptop-07");
    admin::add_admin_key(&mut api.conn(), &key.public(), Timestamp::now()).unwrap();
    Admin { api, key }
}

impl Api {
    fn conn(&self) -> diesel::SqliteConnection {
        db::open(&self._db.path()).unwrap()
    }

    fn audit(&self) -> Vec<StoredAudit> {
        repo::audit_log(&mut self.conn(), 100).unwrap()
    }
}

impl Admin {
    async fn challenge(&self, action: Value, from: [u8; 4]) -> Reply {
        self.api
            .call(
                Method::POST,
                paths::ADMIN_CHALLENGE,
                from,
                Some(json!({ "action": action })),
            )
            .await
    }

    async fn answer(&self, body: Value, from: [u8; 4]) -> Reply {
        self.api
            .call(Method::POST, paths::ADMIN_ACTION, from, Some(body))
            .await
    }

    fn sign(&self, challenge: &Reply) -> String {
        let message = challenge.body["message"].as_str().unwrap();
        self.key
            .sign(ADMIN_SIGNATURE_NAMESPACE, message.as_bytes())
            .as_str()
            .to_owned()
    }

    /// Asks for a challenge from `DESK`, signs it with the admin key and answers it.
    async fn signed(&self, action: Value) -> Reply {
        let challenge = self.challenge(action, DESK).await;
        assert_eq!(challenge.status, StatusCode::OK, "{:?}", challenge.body);
        let signature = self.sign(&challenge);
        self.answer(
            json!({ "nonce": challenge.body["nonce"], "signature": signature }),
            DESK,
        )
        .await
    }

    async fn audit_log(&self, from: [u8; 4]) -> Reply {
        self.api.get(paths::AUDIT_LOG, from).await
    }
}

fn refused(audit: &StoredAudit) -> Option<&ApiError> {
    match &audit.entry.outcome {
        AuditOutcome::Refused { reason } => Some(reason),
        AuditOutcome::Done => None,
    }
}

fn unlock() -> Value {
    json!({"action": "unlock"})
}

fn desk() -> HostNumber {
    HostNumber::new(11).unwrap()
}

#[tokio::test]
async fn test_valid_signature_runs_the_action_and_is_audited() {
    let admin = admin_api("base");
    let reply = admin.signed(unlock()).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.body, json!({"outcome": "unlocked"}));

    let audit = admin.api.audit();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].caller, Some(desk()));
    assert_eq!(audit[0].entry.action, AdminAction::Unlock);
    assert_eq!(audit[0].entry.outcome, AuditOutcome::Done);
    let signer = audit[0].entry.signer.as_ref().unwrap();
    assert_eq!(signer.comment, "you@laptop-07");
    assert_eq!(signer.fingerprint.to_string(), admin.key.fingerprint());
}

#[tokio::test]
async fn test_answer_without_a_signature_is_refused() {
    let admin = admin_api("base");
    let challenge = admin.challenge(unlock(), DESK).await;
    let missing = admin
        .answer(json!({ "nonce": challenge.body["nonce"] }), DESK)
        .await;
    assert_eq!(missing.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(missing.code(), "invalid");
    assert!(admin.api.audit().is_empty());

    let empty = "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";
    let garbage = admin
        .answer(
            json!({ "nonce": challenge.body["nonce"], "signature": empty }),
            DESK,
        )
        .await;
    assert_eq!(garbage.status, StatusCode::UNAUTHORIZED);
    assert_eq!(garbage.code(), "signature_invalid");
    let audit = admin.api.audit();
    assert_eq!(audit.len(), 1);
    assert_eq!(refused(&audit[0]), Some(&ApiError::SignatureInvalid));
    assert_eq!(audit[0].entry.signer, None);
}

#[tokio::test]
async fn test_stale_challenge_is_refused_and_audited() {
    let admin = admin_api("base");
    let issued = Timestamp::from_unix_seconds(
        Timestamp::now().unix_seconds() - CHALLENGE_LIFETIME_SECONDS - 1,
    );
    let stale =
        admin::issue_challenge(&mut admin.api.conn(), AdminAction::Unlock, desk(), issued).unwrap();
    let signature = admin
        .key
        .sign(ADMIN_SIGNATURE_NAMESPACE, stale.message.as_bytes());
    let reply = admin
        .answer(
            json!({ "nonce": stale.nonce, "signature": signature.as_str() }),
            DESK,
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "challenge_expired");
    let audit = admin.api.audit();
    assert_eq!(refused(&audit[0]), Some(&ApiError::ChallengeExpired));
    assert_eq!(audit[0].entry.signer, None);
}

#[tokio::test]
async fn test_replayed_signature_is_refused_and_audited() {
    let admin = admin_api("base");
    let challenge = admin.challenge(unlock(), DESK).await;
    let body = json!({ "nonce": challenge.body["nonce"], "signature": admin.sign(&challenge) });
    assert_eq!(
        admin.answer(body.clone(), DESK).await.status,
        StatusCode::OK
    );
    let replay = admin.answer(body, DESK).await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);
    assert_eq!(replay.code(), "challenge_used");
    let audit = admin.api.audit();
    assert_eq!(audit.len(), 2);
    assert_eq!(refused(&audit[0]), Some(&ApiError::ChallengeUsed));
    assert_eq!(audit[1].entry.outcome, AuditOutcome::Done);
}

#[tokio::test]
async fn test_wrong_key_is_refused_audited_and_spends_the_challenge() {
    let admin = admin_api("base");
    let challenge = admin.challenge(unlock(), DESK).await;
    let stranger = Ed25519Key::new("someone@desk-01");
    let message = challenge.body["message"].as_str().unwrap();
    let foreign = stranger.sign(ADMIN_SIGNATURE_NAMESPACE, message.as_bytes());
    let nonce = &challenge.body["nonce"];
    let reply = admin
        .answer(
            json!({ "nonce": nonce, "signature": foreign.as_str() }),
            DESK,
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "key_not_admin");
    assert_eq!(refused(&admin.api.audit()[0]), Some(&ApiError::KeyNotAdmin));

    let late = admin
        .answer(
            json!({ "nonce": nonce, "signature": admin.sign(&challenge) }),
            DESK,
        )
        .await;
    assert_eq!(late.code(), "challenge_used");
}

#[tokio::test]
async fn test_challenge_of_another_peer_is_unknown_and_not_audited() {
    let admin = admin_api("base");
    let challenge = admin.challenge(unlock(), DESK).await;
    let body = json!({ "nonce": challenge.body["nonce"], "signature": admin.sign(&challenge) });
    let other = admin.answer(body.clone(), [10, 66, 0, 12]).await;
    assert_eq!(other.status, StatusCode::UNAUTHORIZED);
    assert_eq!(other.code(), "challenge_unknown");
    assert!(admin.api.audit().is_empty());
    assert_eq!(admin.answer(body, DESK).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_admin_routes_refuse_a_source_that_is_not_a_peer() {
    let admin = admin_api("base");
    let from = [10, 66, 0, 99];
    assert_eq!(admin.challenge(unlock(), from).await.code(), "not_a_peer");
    assert_eq!(admin.audit_log(from).await.code(), "not_a_peer");
    let settings = admin.api.get(paths::ADMIN_SETTINGS, from).await;
    assert_eq!(settings.code(), "not_a_peer");
}

#[tokio::test]
async fn test_doomed_action_is_refused_before_a_signature() {
    let admin = admin_api("base");
    let taken = json!({"action": "add_peer",
        "peer": {"name": "laptop-02", "kind": "node", "host": 40, "subnets": []}});
    let reply = admin.challenge(taken, DESK).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "name_taken");

    let missing = json!({"action": "revoke_peer", "name": "nobody-09"});
    assert_eq!(
        admin.challenge(missing, DESK).await.code(),
        "peer_not_found"
    );

    let address = json!({"action": "readdress_peer", "name": "laptop-02", "host": 13});
    assert_eq!(admin.challenge(address, DESK).await.code(), "address_taken");
    assert!(admin.api.audit().is_empty());
}

#[tokio::test]
async fn test_action_refused_after_its_signature_is_audited_with_the_signer() {
    let admin = admin_api("base");
    let add = json!({"action": "add_peer",
        "peer": {"name": "phone-05", "kind": "app", "host": 40, "subnets": []}});
    let first = admin.challenge(add.clone(), DESK).await;
    let second = admin.challenge(add, DESK).await;
    for (challenge, expected) in [(first, StatusCode::OK), (second, StatusCode::CONFLICT)] {
        let body = json!({ "nonce": challenge.body["nonce"], "signature": admin.sign(&challenge) });
        assert_eq!(admin.answer(body, DESK).await.status, expected);
    }
    let audit = admin.api.audit();
    assert_eq!(
        refused(&audit[0]),
        Some(&ApiError::NameTaken {
            name: "phone-05".parse().unwrap()
        })
    );
    assert!(audit[0].entry.signer.is_some());
}

#[tokio::test]
async fn test_add_and_revoke_a_phone_change_the_hub() {
    let admin = admin_api("base");
    let add = admin
        .signed(json!({"action": "add_peer",
            "peer": {"name": "phone-05", "kind": "app", "host": 40, "subnets": []}}))
        .await;
    assert_eq!(add.status, StatusCode::OK, "{:?}", add.body);
    assert_eq!(add.body["outcome"], "peer_added");
    let wg_conf = admin.api.state.host().file(WG_CONF).unwrap();
    assert!(wg_conf.contains("AllowedIPs = 10.66.0.40/32\n"));
    let calls = admin.api.state.host().take_calls();
    assert!(calls.contains(&Call::SetRoute(HostNumber::new(40).unwrap(), 9000)));
    assert!(!calls.contains(&Call::ReloadSingBox));
    admin.api.state.finish_writes().await;
    assert_eq!(admin.api.state.host().take_calls(), [Call::ReloadSingBox]);

    let revoke = admin
        .signed(json!({"action": "revoke_peer", "name": "phone-05"}))
        .await;
    assert_eq!(
        revoke.body,
        json!({"outcome": "peer_revoked", "name": "phone-05"})
    );
    let wg_conf = admin.api.state.host().file(WG_CONF).unwrap();
    assert!(!wg_conf.contains("10.66.0.40/32"));
    let calls = admin.api.state.host().take_calls();
    assert!(calls.contains(&Call::RemoveRoute(HostNumber::new(40).unwrap())));
    assert!(!calls.contains(&Call::ReloadSingBox));
    admin.api.state.finish_writes().await;
    assert_eq!(admin.api.state.host().take_calls(), [Call::ReloadSingBox]);
}

#[tokio::test]
async fn test_readdress_answers_before_the_hub_moves() {
    let admin = admin_api("base");
    let reply = admin
        .signed(json!({"action": "readdress_peer", "name": "laptop-02", "host": 41}))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.body["outcome"], "peer_readdressed");
    assert_eq!(reply.body["lease"]["host"], 41);
    let before = admin.api.state.host().file(WG_CONF).unwrap();
    assert!(!before.contains("10.66.0.41/32"));
    admin.api.state.finish_writes().await;
    let after = admin.api.state.host().file(WG_CONF).unwrap();
    assert!(after.contains("AllowedIPs = 10.66.0.41/32\n"));
}

#[tokio::test]
async fn test_export_bundle_answers_the_profile() {
    let admin = admin_api("base");
    let reply = admin
        .signed(json!({"action": "export_bundle", "name": "phone-03"}))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.body["outcome"], "bundle_exported");
    assert_eq!(reply.body["profile"]["peer"]["name"], "phone-03");
    assert_eq!(admin.api.state.host().take_calls(), []);
}

#[tokio::test]
async fn test_set_peer_services_replaces_the_peers_services() {
    let admin = admin_api("base");
    let reply = admin
        .signed(json!({"action": "set_peer_services", "name": "laptop-02",
            "services": [{"name": "SSH", "protocol": "tcp", "port": 22}]}))
        .await;
    assert_eq!(
        reply.body,
        json!({"outcome": "peer_services_set", "name": "laptop-02"})
    );
    let services = admin.api.get(paths::SERVICES, DESK).await;
    assert_eq!(services.body["services"][0]["peer"], "laptop-02");
    assert_eq!(services.body["services"][0]["service"]["port"], 22);
    assert_eq!(services.body["services"][0]["service"]["level"], "lan");
}

#[tokio::test]
async fn test_set_peer_services_stores_a_level_per_service_and_audits_it() {
    let admin = admin_api("base");
    let action = json!({"action": "set_peer_services", "name": "laptop-02", "services": [
        {"name": "SSH", "protocol": "tcp", "port": 22, "level": "full"},
        {"name": "Web", "protocol": "tcp", "port": 80, "level": "internet"},
        {"name": "Files", "protocol": "tcp", "port": 445},
    ]});
    let reply = admin.signed(action.clone()).await;
    assert_eq!(reply.body["outcome"], "peer_services_set");
    let services = admin.api.get(paths::SERVICES, DESK).await;
    let levels: Vec<&str> = services.body["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["service"]["level"].as_str().unwrap())
        .collect();
    assert_eq!(levels, ["full", "internet", "lan"]);

    let audit = admin.api.audit();
    let AdminAction::SetPeerServices { services, .. } = &audit[0].entry.action else {
        panic!("the audit entry is not the services change");
    };
    let recorded: Vec<AccessLevel> = services.iter().map(|spec| spec.level).collect();
    assert_eq!(
        recorded,
        [AccessLevel::Full, AccessLevel::Internet, AccessLevel::Lan]
    );

    let replaced = json!({"action": "set_peer_services", "name": "laptop-02", "services": [
        {"name": "SSH", "protocol": "tcp", "port": 22},
    ]});
    admin.signed(replaced).await;
    let services = admin.api.get(paths::SERVICES, DESK).await;
    assert_eq!(services.body["services"].as_array().unwrap().len(), 1);
    assert_eq!(services.body["services"][0]["service"]["level"], "lan");
}

#[tokio::test]
async fn test_set_peer_services_with_an_unknown_level_is_refused() {
    let admin = admin_api("base");
    let reply = admin
        .challenge(
            json!({"action": "set_peer_services", "name": "laptop-02", "services": [
                {"name": "SSH", "protocol": "tcp", "port": 22, "level": "wan"},
            ]}),
            DESK,
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "invalid");
}

#[tokio::test]
async fn test_set_reality_sni_reloads_sing_box_after_the_answer() {
    let admin = admin_api("base");
    let reply = admin
        .signed(json!({"action": "set_reality_sni", "sni": "www.example.org"}))
        .await;
    assert_eq!(reply.body, json!({"outcome": "settings_changed"}));
    let sing_box = admin.api.state.host().file(SING_BOX).unwrap();
    assert!(sing_box.contains("\"www.example.org\""));
    assert!(
        !admin
            .api
            .state
            .host()
            .take_calls()
            .contains(&Call::ReloadSingBox)
    );
    admin.api.state.finish_writes().await;
    assert_eq!(admin.api.state.host().take_calls(), [Call::ReloadSingBox]);
    let exits = admin.api.get(paths::EXITS, DESK).await;
    assert_eq!(exits.body["reality"]["reality_sni"], "www.example.org");
}

#[tokio::test]
async fn test_set_reality_sni_signals_the_hub_server_after_the_answer() {
    let admin = admin_with("base", |_| {
        let (mut db, _) = imported("base");
        hub_engine_host("base", &mut db.conn)
    });
    let reply = admin
        .signed(json!({"action": "set_reality_sni", "sni": "www.example.org"}))
        .await;
    assert_eq!(reply.body, json!({"outcome": "settings_changed"}));
    let host = admin.api.state.host();
    assert!(
        host.file("/etc/groupn/hub.json")
            .unwrap()
            .contains("\"www.example.org\"")
    );
    let calls = host.take_calls();
    assert!(!calls.contains(&Call::ReloadHub));
    assert!(!calls.contains(&Call::ReloadSingBox));
    admin.api.state.finish_writes().await;
    assert_eq!(admin.api.state.host().take_calls(), [Call::ReloadHub]);
}

#[tokio::test]
async fn test_drift_refuses_a_hub_change_before_its_signature() {
    let admin = admin_with("base", |hub| hub.with_file(WG_CONF, "[Interface]\n"));
    let revoke = json!({"action": "revoke_peer", "name": "laptop-02"});
    assert_eq!(admin.challenge(revoke, DESK).await.code(), "internal");
    assert_eq!(admin.challenge(unlock(), DESK).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_audit_log_needs_a_recent_unlock_by_a_listed_key() {
    let admin = admin_api("base");
    let before = admin.audit_log(DESK).await;
    assert_eq!(before.status, StatusCode::FORBIDDEN);
    assert_eq!(before.code(), "admin_only");

    admin.signed(unlock()).await;
    let after = admin.audit_log(DESK).await;
    assert_eq!(after.status, StatusCode::OK, "{:?}", after.body);
    assert_eq!(
        after.body["entries"][0]["action"],
        json!({"action": "unlock"})
    );
    assert_eq!(after.body["entries"][0]["outcome"]["result"], "done");
    assert_eq!(admin.audit_log([10, 66, 0, 12]).await.code(), "admin_only");

    let fingerprint = admin.key.fingerprint().parse().unwrap();
    assert!(repo::remove_admin_key(&mut admin.api.conn(), fingerprint).unwrap());
    assert_eq!(admin.audit_log(DESK).await.code(), "admin_only");
}

fn set_names(peer: &str, names: &[&str]) -> Value {
    json!({"action": "set_peer_names", "name": peer, "names": names})
}

#[tokio::test]
async fn test_names_set_by_hand_are_listed_with_the_peers_and_leave_the_hub_alone() {
    let admin = admin_api("base");
    let before = admin.api.get(paths::PEERS, PHONE).await;
    assert_eq!(before.body["names"], json!([]), "this hub takes names");

    let reply = admin
        .signed(set_names("laptop-02", &["bank", "files"]))
        .await;
    assert_eq!(
        reply.body,
        json!({"outcome": "peer_names_set", "name": "laptop-02"})
    );
    assert!(admin.api.state.host().take_calls().is_empty());
    let laptop = repo::find_active_peer(&mut admin.api.conn(), &"laptop-02".parse().unwrap())
        .unwrap()
        .unwrap();
    let listed = admin.api.get(paths::PEERS, PHONE).await;
    assert_eq!(
        listed.body["names"],
        json!([{"host": laptop.peer.host().get(), "names": ["bank", "files"]}])
    );

    admin.signed(set_names("laptop-02", &[])).await;
    let after = admin.api.get(paths::PEERS, PHONE).await;
    assert_eq!(after.body["names"], json!([]));
}

#[tokio::test]
async fn test_a_name_stays_with_whoever_has_it_until_it_is_freed() {
    let admin = admin_api("base");
    admin.signed(set_names("laptop-02", &["bank"])).await;

    let add = json!({"action": "add_peer",
        "peer": {"name": "bank", "kind": "node", "host": 40, "subnets": []}});
    for taken in [
        add.clone(),
        set_names("phone-03", &["bank"]),
        set_names("phone-03", &["laptop-02"]),
        set_names("laptop-02", &["laptop-02"]),
    ] {
        let reply = admin.challenge(taken.clone(), DESK).await;
        assert_eq!(reply.code(), "name_taken", "{taken}");
    }
    for refused in [
        set_names("phone-03", &["wpad"]),
        set_names("phone-03", &["handy", "handy"]),
        set_names(
            "phone-03",
            &["a", "b", "c", "d", "e", "f", "g", "h", "too-many"],
        ),
        set_names("phone-03", &["Bank"]),
    ] {
        let reply = admin.challenge(refused.clone(), DESK).await;
        assert_eq!(reply.code(), "invalid", "{refused}");
    }
    let nobody = admin.challenge(set_names("nobody-09", &[]), DESK).await;
    assert_eq!(nobody.code(), "peer_not_found");

    let kept = admin
        .signed(set_names("laptop-02", &["files", "bank"]))
        .await;
    assert_eq!(kept.status, StatusCode::OK, "its own names do not clash");
    admin
        .signed(json!({"action": "revoke_peer", "name": "laptop-02"}))
        .await;
    assert_eq!(admin.signed(add).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_audit_log_leaves_out_what_an_older_agent_cannot_read() {
    let admin = admin_api("base");
    admin.signed(unlock()).await;
    admin.signed(set_names("laptop-02", &["bank"])).await;

    let older = admin.audit_log(DESK).await;
    let entries = older.body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["action"], unlock());

    let path = format!("{}?limit=5&newer=true", paths::AUDIT_LOG);
    let newer = admin.api.get(&path, DESK).await;
    assert_eq!(newer.status, StatusCode::OK, "{:?}", newer.body);
    let entries = newer.body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["action"], set_names("laptop-02", &["bank"]));
    assert_eq!(admin.api.audit().len(), 2, "the hub keeps every entry");

    let later = format!("{}?limit=5&added_later=1", paths::AUDIT_LOG);
    let reply = admin.api.get(&later, DESK).await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "a query field a hub does not know is ignored, as `newer` is by older hubs"
    );
}

#[tokio::test]
async fn test_settings_need_a_recent_unlock_and_show_the_cdn() {
    let admin = admin_api("cdn-edge-subnets");
    let before = admin.api.get(paths::ADMIN_SETTINGS, DESK).await;
    assert_eq!(before.status, StatusCode::FORBIDDEN);
    assert_eq!(before.code(), "admin_only");

    admin.signed(unlock()).await;
    let after = admin.api.get(paths::ADMIN_SETTINGS, DESK).await;
    assert_eq!(after.status, StatusCode::OK, "{:?}", after.body);
    assert_eq!(
        after.body,
        json!({
            "reality_sni": "www.example.com",
            "cdn": {"domain": "cdn.example.com", "origin_port": 2053, "edge": "198.51.100.7"},
        })
    );
}

#[tokio::test]
async fn test_settings_follow_a_change() {
    let admin = admin_api("base");
    admin.signed(unlock()).await;
    let before = admin.api.get(paths::ADMIN_SETTINGS, DESK).await;
    assert_eq!(
        before.body,
        json!({"reality_sni": "www.example.com", "cdn": null})
    );
    admin
        .signed(json!({"action": "set_reality_sni", "sni": "www.example.org"}))
        .await;
    let after = admin.api.get(paths::ADMIN_SETTINGS, DESK).await;
    assert_eq!(after.body["reality_sni"], "www.example.org");
    let other = admin.api.get(paths::ADMIN_SETTINGS, [10, 66, 0, 12]).await;
    assert_eq!(other.code(), "admin_only");
}

#[tokio::test]
async fn test_audit_log_limit_and_window() {
    let admin = admin_api("base");
    for _ in 0..3 {
        admin.signed(unlock()).await;
    }
    let limited = admin
        .api
        .get(&format!("{}?limit=2", paths::AUDIT_LOG), DESK)
        .await;
    assert_eq!(limited.body["entries"].as_array().unwrap().len(), 2);

    let now = Timestamp::now();
    let mut conn = admin.api.conn();
    assert!(admin::unlocked(&mut conn, desk(), now).unwrap());
    let later = Timestamp::from_unix_seconds(now.unix_seconds() + UNLOCK_WINDOW_SECONDS + 5);
    assert!(!admin::unlocked(&mut conn, desk(), later).unwrap());
}
