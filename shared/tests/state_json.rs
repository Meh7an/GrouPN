//! `ServerState` against a fake `state.json` in gen.py's exact format.

use shared::{ClientKeys, REDACTED, ServerState};

/// A gen.py `state.json` with three clients and no CDN keys, with no final newline, as gen.py
/// writes it. Every value is fake: each key is one byte repeated (0x11 to 0xaa), so the public
/// keys do not belong to the private keys.
const FIXTURE: &str = include_str!("fixtures/state.fake.json");

/// The four CDN keys, as gen.py appends them to the `server` object.
const CDN_KEYS: &str = concat!(
    ",\n",
    r#"    "cdn_domain": "cdn.example.com","#,
    "\n",
    r#"    "cdn_key": "-----BEGIN PRIVATE KEY-----\nZmFrZS1rZXk=\n-----END PRIVATE KEY-----\n","#,
    "\n",
    r#"    "cdn_cert": "-----BEGIN CERTIFICATE-----\nZmFrZS1jZXJ0\n-----END CERTIFICATE-----\n","#,
    "\n",
    r#"    "cdn_path": "/fedcba9876543210""#,
);

/// Inserts `keys` at the end of the fixture's `server` object.
fn fixture_with_server_keys(keys: &str) -> String {
    let end_of_server = "\n  },\n  \"clients\"";
    FIXTURE.replacen(end_of_server, &format!("{keys}{end_of_server}"), 1)
}

fn error_text(json: &str) -> String {
    ServerState::from_json(json).unwrap_err().to_string()
}

#[test]
fn test_fixture_parses_into_server_state() {
    let state = ServerState::from_json(FIXTURE).unwrap();
    let server = &state.server;
    assert_eq!(server.reality_private_key.expose_bytes(), &[0x11; 32]);
    assert_eq!(server.reality_public_key.as_bytes(), &[0x22; 32]);
    assert_eq!(*server.short_id.expose_text(), "a1b2c3d4e5f60718");
    assert_eq!(server.wg_private_key.expose_bytes(), &[0x33; 32]);
    assert_eq!(server.wg_public_key.as_bytes(), &[0x44; 32]);
    assert!(server.cdn.is_none());

    let names: Vec<&str> = state
        .clients()
        .iter()
        .map(|client| client.name.as_str())
        .collect();
    assert_eq!(names, ["laptop-02", "desk-01", "phone-03"]);
    let expected = [
        (
            "laptop-02",
            0x55,
            0x66,
            "11111111-1111-4111-8111-111111111111",
        ),
        (
            "desk-01",
            0x77,
            0x88,
            "22222222-2222-4222-8222-222222222222",
        ),
        (
            "phone-03",
            0x99,
            0xaa,
            "33333333-3333-4333-8333-333333333333",
        ),
    ];
    for (name, private, public, uuid) in expected {
        let client = state.client(&name.parse().unwrap()).unwrap();
        assert_eq!(
            client.wg_private_key.expose_bytes(),
            &[private; 32],
            "{name}"
        );
        assert_eq!(client.wg_public_key.as_bytes(), &[public; 32], "{name}");
        assert_eq!(*client.vless_uuid.expose_text(), uuid, "{name}");
    }
}

#[test]
fn test_fixture_writes_back_byte_for_byte() {
    let state = ServerState::from_json(FIXTURE).unwrap();
    assert_eq!(*state.to_json().unwrap(), FIXTURE);
}

#[test]
fn test_cdn_keys_parse_and_write_back_in_place() {
    let json = fixture_with_server_keys(CDN_KEYS);
    let state = ServerState::from_json(&json).unwrap();
    let cdn = state.server.cdn.as_ref().unwrap();
    assert_eq!(cdn.domain.as_str(), "cdn.example.com");
    assert_eq!(cdn.path.as_str(), "/fedcba9876543210");
    assert!(
        cdn.certificate
            .as_str()
            .starts_with("-----BEGIN CERTIFICATE-----\n")
    );
    assert_eq!(*state.to_json().unwrap(), json);
}

#[test]
fn test_incomplete_cdn_keys_are_refused_without_echoing_values() {
    let without_cert_and_path = CDN_KEYS.split(",\n    \"cdn_cert\"").next().unwrap();
    let error = error_text(&fixture_with_server_keys(without_cert_and_path));
    assert!(error.contains("cdn_cert is missing"), "{error}");
    assert!(!error.contains("ZmFrZS1rZXk"), "{error}");
}

#[test]
fn test_unknown_keys_are_refused() {
    let in_server = fixture_with_server_keys(",\n    \"wg_port\": 51820");
    assert!(error_text(&in_server).contains("unknown field `wg_port`"));

    let at_top = FIXTURE.replacen("{\n", "{\n  \"version\": 2,\n", 1);
    assert!(error_text(&at_top).contains("unknown field `version`"));

    let in_client = FIXTURE.replacen(
        "\"uuid\": \"11111111",
        "\"kind\": \"node\",\n      \"uuid\": \"11111111",
        1,
    );
    assert!(error_text(&in_client).contains("unknown field `kind`"));
}

#[test]
fn test_client_listed_twice_is_refused() {
    let twice = FIXTURE.replacen("\"phone-03\"", "\"desk-01\"", 1);
    assert!(error_text(&twice).contains("client desk-01 appears twice"));
}

#[test]
fn test_bad_key_is_refused_without_echoing_it() {
    // 'N' sets the padding bits that a canonical encoding leaves clear.
    let bad = "MzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzN=";
    let json = FIXTURE.replacen("MzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzM=", bad, 1);
    let error = error_text(&json);
    assert!(
        error.contains("not a valid WireGuard private key"),
        "{error}"
    );
    assert!(!error.contains(bad), "{error}");
}

#[test]
fn test_debug_redacts_every_secret() {
    let json = fixture_with_server_keys(CDN_KEYS);
    let state = ServerState::from_json(&json).unwrap();
    let debug = format!("{state:?}");
    let server = &state.server;
    let mut secrets = vec![
        server.reality_private_key.expose_text().to_string(),
        server.short_id.expose_text().to_string(),
        server.wg_private_key.expose_text().to_string(),
        server
            .cdn
            .as_ref()
            .unwrap()
            .private_key
            .expose_text()
            .to_owned(),
    ];
    for client in state.clients() {
        secrets.push(client.wg_private_key.expose_text().to_string());
        secrets.push(client.vless_uuid.expose_text().to_string());
    }
    for secret in &secrets {
        assert!(!debug.contains(secret.as_str()), "Debug shows {secret}");
    }
    assert!(debug.contains(REDACTED));
    assert!(debug.contains("laptop-02"));
}

#[test]
fn test_add_client_appends_and_refuses_a_taken_name() {
    let mut state = ServerState::from_json(FIXTURE).unwrap();
    let copy_of = |name: &str| {
        let source = state.client(&"desk-01".parse().unwrap()).unwrap();
        ClientKeys {
            name: name.parse().unwrap(),
            ..source.clone()
        }
    };
    let taken = copy_of("desk-01");
    let new = copy_of("nas-04");
    assert!(state.add_client(taken).is_err());
    state.add_client(new).unwrap();
    assert_eq!(state.clients().last().unwrap().name.as_str(), "nas-04");
    let json = state.to_json().unwrap();
    assert!(json.ends_with("\n    }\n  }\n}"));
    assert!(json.find("\"phone-03\"").unwrap() < json.find("\"nas-04\"").unwrap());
}

#[test]
fn test_empty_clients_write_as_gen_py_does() {
    let state = ServerState::from_json(FIXTURE).unwrap();
    let empty = ServerState::new(state.server.clone());
    let json = empty.to_json().unwrap();
    assert!(json.ends_with("\n  },\n  \"clients\": {}\n}"), "{}", *json);
    assert_eq!(ServerState::from_json(&json).unwrap(), empty);
}
