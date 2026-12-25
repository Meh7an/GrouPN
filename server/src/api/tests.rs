use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    path::PathBuf,
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode},
};
use serde_json::{Value, json};
use shared::{
    ProfileId, WgPublicKey,
    api::{ApiError, PeerList, paths},
    device::DeviceKey,
};
use tokio::net::TcpListener;
use tower::ServiceExt;

use super::{AppState, MAX_SERVICES, error::status, router, serve};
use crate::{
    db,
    engine::ENGINE_MARKER,
    host::fake::{Call, FakeHost},
    testing::{CASES, TestDb, hub_engine_host, imported, installed_host},
};

mod admin;

const WG_CONF: &str = "/etc/wireguard/wg0.conf";
const DESK: [u8; 4] = [10, 66, 0, 11];
const PHONE: [u8; 4] = [10, 66, 0, 13];

struct Api {
    _db: TestDb,
    state: AppState<FakeHost>,
    router: Router,
}

/// The API over a golden case's database, on the hub `hub` makes from the installed case.
fn api_with(case: &str, hub: impl FnOnce(FakeHost) -> FakeHost) -> Api {
    let (db, _) = imported(case);
    let pool = db::open_pool(&db.path(), 2).unwrap();
    let state = AppState::new(pool, hub(installed_host(case)), Duration::from_millis(500));
    Api {
        router: router(state.clone()),
        state,
        _db: db,
    }
}

fn api(case: &str) -> Api {
    api_with(case, |hub| hub)
}

impl Api {
    async fn call(&self, method: Method, path: &str, from: [u8; 4], body: Option<Value>) -> Reply {
        let source = SocketAddr::from((from, 41_000));
        let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .extension(ConnectInfo(source))
            .body(body)
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn get(&self, path: &str, from: [u8; 4]) -> Reply {
        self.call(Method::GET, path, from, None).await
    }
}

#[derive(Debug)]
struct Reply {
    status: StatusCode,
    body: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or_default()
    }
}

fn names(list: &Value, field: &str) -> Vec<String> {
    list[field]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            entry["peer"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

#[tokio::test]
async fn test_peers_from_a_peer_lists_everyone_with_presence() {
    let api = api("base");
    let reply = api.get(paths::PEERS, DESK).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        names(&reply.body, "peers"),
        ["desk-01", "laptop-02", "phone-03", "tablet-04"]
    );
    assert_eq!(reply.body["peers"][0]["presence"]["state"], "offline");
}

#[tokio::test]
async fn test_every_route_refuses_a_source_that_is_not_a_peer() {
    let api = api("cdn-edge-subnets");
    let not_peers = [
        [192, 168, 10, 7],
        [10, 66, 0, 1],
        [10, 66, 0, 99],
        [127, 0, 0, 1],
    ];
    for from in not_peers {
        for path in [
            paths::PEERS,
            paths::SERVICES,
            paths::FREE_ADDRESSES,
            paths::EXITS,
        ] {
            let reply = api.get(path, from).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path} from {from:?}");
            assert_eq!(reply.code(), "not_a_peer");
        }
        let reply = api
            .call(
                Method::POST,
                paths::ADDRESS,
                from,
                Some(json!({"host": 40})),
            )
            .await;
        assert_eq!(reply.code(), "not_a_peer");
        let reply = api
            .call(Method::PUT, paths::DIRECT, from, Some(on_lan(20)))
            .await;
        assert_eq!(reply.code(), "not_a_peer");
        let reply = api
            .call(
                Method::PUT,
                paths::DEVICE,
                from,
                Some(proof(1, HUB_KEY, DESK_KEY)),
            )
            .await;
        assert_eq!(reply.code(), "not_a_peer");
    }
}

/// An announcement of `192.168.1.<host>/24`, as a device sends it.
fn on_lan(host: u8) -> Value {
    json!({"addresses": [format!("192.168.1.{host}/24")], "port": 51830})
}

fn forwarding_hub(case: &str) -> Api {
    api_with(case, |hub| {
        hub.with_file("/proc/sys/net/ipv4/ip_forward", "1\n")
    })
}

#[tokio::test]
async fn test_direct_names_two_devices_on_one_lan_to_each_other() {
    let api = forwarding_hub("base");
    let first = api
        .call(Method::PUT, paths::DIRECT, DESK, Some(on_lan(20)))
        .await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.body, json!({"peers": [], "offered": true}));

    let second = api
        .call(Method::PUT, paths::DIRECT, PHONE, Some(on_lan(30)))
        .await;
    let named = &second.body["peers"][0];
    assert_eq!(named["name"], "desk-01");
    assert_eq!(named["host"], 11);
    assert_eq!(named["access"], "all");
    assert_eq!(named["addresses"], json!(["192.168.1.20/24"]));
    assert_eq!(named["port"], 51830);
    assert_eq!(second.body["peers"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_direct_names_nobody_while_switched_off_or_not_forwarding() {
    let off = forwarding_hub("base");
    let mut conn = db::open(&off._db.path()).unwrap();
    off.call(Method::PUT, paths::DIRECT, DESK, Some(on_lan(20)))
        .await;
    db::repo::set_lan_direct(&mut conn, false).unwrap();
    let reply = off
        .call(Method::PUT, paths::DIRECT, PHONE, Some(on_lan(30)))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, json!({"peers": [], "offered": false}));

    db::repo::set_lan_direct(&mut conn, true).unwrap();
    let reply = off
        .call(Method::PUT, paths::DIRECT, PHONE, Some(on_lan(30)))
        .await;
    assert_eq!(
        reply.body,
        json!({"peers": [], "offered": true}),
        "turning it off forgets what was announced"
    );

    let not_forwarding = api("base");
    for (from, host) in [(DESK, 20), (PHONE, 30)] {
        let reply = not_forwarding
            .call(Method::PUT, paths::DIRECT, from, Some(on_lan(host)))
            .await;
        assert_eq!(reply.body, json!({"peers": [], "offered": false}));
    }
}

#[tokio::test]
async fn test_direct_refuses_a_bad_announcement_without_repeating_the_address() {
    let api = forwarding_hub("base");
    let public = json!({"addresses": ["203.0.113.7/24"], "port": 51830});
    let too_many: Vec<String> = (1..=5).map(|n| format!("192.168.1.{n}/24")).collect();
    for body in [
        public,
        json!({"addresses": too_many, "port": 51830}),
        json!({"addresses": ["192.168.1.20/24"], "port": 53}),
    ] {
        let reply = api.call(Method::PUT, paths::DIRECT, DESK, Some(body)).await;
        assert_eq!(reply.code(), "invalid");
        let text = reply.body.to_string();
        assert!(
            !text.contains("203.0") && !text.contains("192.168"),
            "{text}"
        );
    }
}

/// The golden case's keys: each is one byte repeated.
const HUB_KEY: u8 = 0x44;
const DESK_KEY: u8 = 0x66;
const PHONE_KEY: u8 = 0xaa;

/// The proof of the device grown from `seed` for the peer with the key `peer` on the hub `hub`.
fn proof(seed: u8, hub: u8, peer: u8) -> Value {
    let key = |byte| WgPublicKey::from_bytes([byte; 32]);
    let proof =
        DeviceKey::from_bytes([seed; 32]).prove(ProfileId::from_hub_key(key(hub)), key(peer));
    json!({ "proof": proof })
}

#[tokio::test]
async fn test_a_device_proof_is_listed_until_it_is_withdrawn() {
    let api = api("base");
    let before = api.get(paths::PEERS, PHONE).await;
    assert!(
        before.body.get("devices").is_none(),
        "as an older hub answers"
    );

    let sent = proof(1, HUB_KEY, DESK_KEY);
    let reply = api
        .call(Method::PUT, paths::DEVICE, DESK, Some(sent.clone()))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, sent);

    let listed: PeerList = serde_json::from_value(api.get(paths::PEERS, PHONE).await.body).unwrap();
    let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([HUB_KEY; 32]));
    let devices: Vec<_> = listed
        .devices
        .iter()
        .map(|listed| (listed.host.get(), listed.device(hub)))
        .collect();
    assert_eq!(
        devices,
        [(11, Some(DeviceKey::from_bytes([1; 32]).id()))],
        "a reader can check it with nothing but the list and the hub's key"
    );

    let withdraw = json!({"proof": null});
    api.call(Method::PUT, paths::DEVICE, DESK, Some(withdraw))
        .await;
    let after = api.get(paths::PEERS, PHONE).await;
    assert!(after.body.get("devices").is_none());
}

#[tokio::test]
async fn test_a_proof_for_another_peer_or_hub_is_refused_and_changes_nothing() {
    let api = api("base");
    let own = proof(2, HUB_KEY, PHONE_KEY);
    api.call(Method::PUT, paths::DEVICE, PHONE, Some(own.clone()))
        .await;

    let copied = proof(1, HUB_KEY, DESK_KEY);
    let elsewhere = proof(1, 0x45, PHONE_KEY);
    let mut posing = own.clone();
    posing["proof"]["device"] = copied["proof"]["device"].clone();
    for forged in [copied, elsewhere, posing] {
        let reply = api
            .call(Method::PUT, paths::DEVICE, PHONE, Some(forged))
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.code(), "invalid");
    }

    let listed = api.get(paths::PEERS, DESK).await;
    assert_eq!(listed.body["devices"][0]["proof"], own["proof"]);
}

#[tokio::test]
async fn test_announce_replaces_the_callers_services_and_empty_withdraws() {
    let api = api_with("base", |hub| {
        hub.with_reachable(SocketAddrV4::new(Ipv4Addr::new(10, 66, 0, 11), 22))
    });
    let services = json!({"services": [
        {"name": "ssh", "protocol": "tcp", "port": 22},
        {"name": "dns", "protocol": "udp", "port": 53},
    ]});
    let reply = api
        .call(Method::PUT, paths::SERVICES, DESK, Some(services))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["services"].as_array().unwrap().len(), 2);
    let phone = json!({"services": [{"name": "web", "protocol": "tcp", "port": 80}]});
    api.call(Method::PUT, paths::SERVICES, PHONE, Some(phone))
        .await;

    assert_eq!(api.state.probe_once().await.unwrap(), 2);
    let listed = api.get(paths::SERVICES, PHONE).await;
    let states: Vec<(&str, &str)> = listed.body["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["service"]["name"].as_str().unwrap(),
                entry["reachability"]["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("ssh", "reachable"),
            ("dns", "not_checked"),
            ("web", "unreachable")
        ]
    );

    let withdrawn = api
        .call(
            Method::PUT,
            paths::SERVICES,
            DESK,
            Some(json!({"services": []})),
        )
        .await;
    assert_eq!(withdrawn.body["services"], json!([]));
    let left = api.get(paths::SERVICES, DESK).await;
    assert_eq!(left.body["services"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_announce_stores_each_level_and_an_older_announcer_means_lan() {
    let api = api("base");
    let services = json!({"services": [
        {"name": "ssh", "protocol": "tcp", "port": 22, "level": "full"},
        {"name": "web", "protocol": "tcp", "port": 80, "level": "internet"},
        {"name": "dns", "protocol": "udp", "port": 53},
    ]});
    let reply = api
        .call(Method::PUT, paths::SERVICES, DESK, Some(services))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let levels = |reply: &Reply| -> Vec<String> {
        reply.body["services"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["service"]["level"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(levels(&reply), ["full", "internet", "lan"]);
    let listed = api.get(paths::SERVICES, PHONE).await;
    assert_eq!(levels(&listed), ["full", "internet", "lan"]);

    let older = json!({"services": [{"name": "ssh", "protocol": "tcp", "port": 22}]});
    let reply = api
        .call(Method::PUT, paths::SERVICES, DESK, Some(older))
        .await;
    assert_eq!(levels(&reply), ["lan"]);
}

#[tokio::test]
async fn test_announce_refuses_an_unknown_level() {
    let api = api("base");
    let body = json!({"services": [{"name": "a", "protocol": "tcp", "port": 22, "level": "wan"}]});
    let reply = api
        .call(Method::PUT, paths::SERVICES, DESK, Some(body))
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "invalid");
    let left = api.get(paths::SERVICES, DESK).await;
    assert_eq!(left.body["services"], json!([]));
}

#[tokio::test]
async fn test_announce_refuses_a_repeated_port_too_many_and_bad_json() {
    let api = api("base");
    let repeated = json!({"services": [
        {"name": "a", "protocol": "tcp", "port": 22},
        {"name": "b", "protocol": "tcp", "port": 22},
    ]});
    let too_many: Vec<Value> = (1..=MAX_SERVICES + 1)
        .map(|port| json!({"name": "s", "protocol": "tcp", "port": port}))
        .collect();
    for body in [
        repeated,
        json!({ "services": too_many }),
        json!({"services": [{"name": "a", "protocol": "tcp", "port": 0}]}),
        json!({"service": []}),
    ] {
        let reply = api
            .call(Method::PUT, paths::SERVICES, DESK, Some(body))
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.code(), "invalid");
    }
    let left = api.get(paths::SERVICES, DESK).await;
    assert_eq!(left.body["services"], json!([]));
}

#[tokio::test]
async fn test_free_addresses_leave_out_every_peer() {
    let api = api("base");
    let reply = api.get(paths::FREE_ADDRESSES, DESK).await;
    let hosts: Vec<u64> = reply.body["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host.as_u64().unwrap())
        .collect();
    assert_eq!(hosts.len(), 253 - 4);
    assert_eq!(hosts[..3], [2, 3, 4]);
    assert!(!hosts.iter().any(|host| [11, 12, 13, 16].contains(host)));
}

#[tokio::test]
async fn test_address_change_answers_before_the_hub_moves_the_node() {
    let api = api("base");
    let reply = api
        .call(
            Method::POST,
            paths::ADDRESS,
            DESK,
            Some(json!({"host": 40})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["peer"], "desk-01");
    assert_eq!(reply.body["host"], 40);
    assert_eq!(api.state.host().take_calls(), []);

    api.state.finish_writes().await;
    let calls = api.state.host().take_calls();
    assert_eq!(calls.first(), Some(&Call::Write(PathBuf::from(WG_CONF))));
    assert!(matches!(calls.last(), Some(Call::SyncConf(_))));
    let wg_conf = api.state.host().file(WG_CONF).unwrap();
    assert!(wg_conf.contains("AllowedIPs = 10.66.0.40/32\n"));

    let old = api.get(paths::PEERS, DESK).await;
    assert_eq!(old.code(), "not_a_peer");
    let new = api.get(paths::PEERS, [10, 66, 0, 40]).await;
    assert_eq!(new.status, StatusCode::OK);
    api.state.check_installed().await.unwrap();
}

#[tokio::test]
async fn test_address_change_refuses_phones_and_taken_hosts() {
    let api = api("base");
    let phone = api
        .call(
            Method::POST,
            paths::ADDRESS,
            PHONE,
            Some(json!({"host": 40})),
        )
        .await;
    assert_eq!(phone.status, StatusCode::FORBIDDEN);
    assert_eq!(phone.code(), "admin_only");
    let taken = api
        .call(
            Method::POST,
            paths::ADDRESS,
            DESK,
            Some(json!({"host": 12})),
        )
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert_eq!(
        taken.body["error"],
        json!({"code": "address_taken", "host": 12, "by": "laptop-02"})
    );
    let same = api
        .call(
            Method::POST,
            paths::ADDRESS,
            DESK,
            Some(json!({"host": 11})),
        )
        .await;
    assert_eq!(same.status, StatusCode::OK);
    api.state.finish_writes().await;
    assert_eq!(api.state.host().take_calls(), []);
}

#[tokio::test]
async fn test_drift_refuses_address_changes_and_keeps_reads() {
    let api = api_with("base", |hub| hub.with_file(WG_CONF, "[Interface]\n"));
    let reply = api
        .call(
            Method::POST,
            paths::ADDRESS,
            DESK,
            Some(json!({"host": 40})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(reply.code(), "internal");
    assert_eq!(api.get(paths::PEERS, DESK).await.status, StatusCode::OK);
    assert_eq!(api.state.host().take_calls(), []);
    assert_eq!(api.state.host().file(WG_CONF).unwrap(), "[Interface]\n");
    assert!(api.state.check_installed().await.is_err());
}

/// The API over a golden case's database, on a hub that runs the hub server, with `edit` applied
/// to its files.
fn hub_engine_api(case: &'static str, edit: impl FnOnce(FakeHost) -> FakeHost) -> Api {
    api_with(case, |_| {
        let (mut db, _) = imported(case);
        edit(hub_engine_host(case, &mut db.conn))
    })
}

#[tokio::test]
async fn test_startup_check_follows_the_engine() {
    for case in CASES {
        api(case).state.check_installed().await.unwrap();
        hub_engine_api(case, |hub| hub)
            .state
            .check_installed()
            .await
            .unwrap();
    }
    let stale = hub_engine_api("base", |hub| hub.with_file("/etc/groupn/hub.json", "{}"));
    assert!(stale.state.check_installed().await.is_err());
    let sing_box_files_only = api_with("base", |hub| hub.with_file(ENGINE_MARKER, "hub\n"));
    assert!(sing_box_files_only.state.check_installed().await.is_err());
    let bad_marker = api_with("base", |hub| hub.with_file(ENGINE_MARKER, "both\n"));
    assert!(bad_marker.state.check_installed().await.is_err());
}

#[tokio::test]
async fn test_exits_follow_the_server_settings() {
    let reality_only = api("base").get(paths::EXITS, DESK).await;
    assert_eq!(reality_only.status, StatusCode::OK);
    assert_eq!(reality_only.body["reality"]["address"], "203.0.113.10");
    assert_eq!(reality_only.body["cdn"], Value::Null);

    let with_cdn = api("cdn-edge-subnets").get(paths::EXITS, DESK).await;
    assert_eq!(with_cdn.body["cdn"]["domain"], "cdn.example.com");
    assert_eq!(with_cdn.body["cdn"]["edge"], "198.51.100.7");
}

#[tokio::test]
async fn test_serve_over_tcp_refuses_loopback_and_stops() {
    let api = api("base");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, api.state.clone(), async {
        stopped.await.ok();
    }));

    let response = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n",
            paths::PEERS
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    })
    .await
    .unwrap();
    assert!(
        response.starts_with("HTTP/1.1 403 Forbidden\r\n"),
        "{response}"
    );
    assert!(response.ends_with(r#"{"error":{"code":"not_a_peer"}}"#));

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

#[test]
fn test_status_of_every_refusal() {
    let peer = "desk-01".parse::<shared::PeerName>().unwrap();
    let host = shared::HostNumber::new(12).unwrap();
    let cases = [
        (ApiError::NotAPeer, StatusCode::FORBIDDEN),
        (ApiError::AdminOnly, StatusCode::FORBIDDEN),
        (
            ApiError::PeerNotFound { name: peer.clone() },
            StatusCode::NOT_FOUND,
        ),
        (
            ApiError::NameTaken { name: peer.clone() },
            StatusCode::CONFLICT,
        ),
        (
            ApiError::AddressTaken { host, by: peer },
            StatusCode::CONFLICT,
        ),
        (ApiError::PoolFull, StatusCode::CONFLICT),
        (
            ApiError::Invalid {
                message: String::new(),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (ApiError::ChallengeUnknown, StatusCode::UNAUTHORIZED),
        (ApiError::ChallengeUsed, StatusCode::UNAUTHORIZED),
        (ApiError::ChallengeExpired, StatusCode::UNAUTHORIZED),
        (ApiError::SignatureInvalid, StatusCode::UNAUTHORIZED),
        (ApiError::KeyNotAdmin, StatusCode::UNAUTHORIZED),
        (ApiError::Internal, StatusCode::INTERNAL_SERVER_ERROR),
    ];
    for (error, expected) in cases {
        assert_eq!(status(&error), expected, "{error:?}");
    }
}
