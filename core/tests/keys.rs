//! The CDN certificate against sing-box's `tls-keypair` template, and `ensure_keys` with the CDN.

use std::time::{Duration, SystemTime};

use overlay_core::{cdn_certificate, ensure_keys};
use rsa::{
    PrivateKey, PublicKey,
    pkcs1v15::{Signature, VerifyingKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    signature::Verifier,
    traits::PublicKeyParts,
};
use sha2::Sha256;
use shared::{DomainName, Peer, ServerSettings};
use x509_cert::{
    Certificate,
    der::{Decode, DecodePem, Encode, oid::ObjectIdentifier},
    ext::pkix::{BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectAltName},
};

const SHA256_WITH_RSA: &str = "1.2.840.113549.1.1.11";
const KEY_USAGE: &str = "2.5.29.15";
const EXTENDED_KEY_USAGE: &str = "2.5.29.37";
const BASIC_CONSTRAINTS: &str = "2.5.29.19";
const SUBJECT_ALT_NAME: &str = "2.5.29.17";
const SERVER_AUTH: &str = "1.3.6.1.5.5.7.3.1";

fn oid(text: &str) -> ObjectIdentifier {
    ObjectIdentifier::new_unwrap(text)
}

fn settings(cdn_domain: Option<&str>) -> ServerSettings {
    let cdn = cdn_domain.map_or_else(
        || "null".to_owned(),
        |domain| format!(r#"{{"domain":"{domain}","origin_port":8443,"edge":null}}"#),
    );
    serde_json::from_str(&format!(
        r#"{{"server_address":"203.0.113.10","reality_sni":"www.example.com",
            "node_mtu":60000,"app_mtu":9000,"cdn":{cdn}}}"#
    ))
    .unwrap()
}

#[test]
fn test_cdn_certificate_follows_sing_box_template() {
    let domain: DomainName = "cdn.example.com".parse().unwrap();
    let before = SystemTime::now();
    let (key_pem, certificate_pem) = cdn_certificate(&domain).unwrap();

    assert!(
        key_pem
            .expose_text()
            .starts_with("-----BEGIN PRIVATE KEY-----\n")
    );
    assert!(
        key_pem
            .expose_text()
            .ends_with("-----END PRIVATE KEY-----\n")
    );
    let key = PrivateKey::from_pkcs8_pem(key_pem.expose_text()).unwrap();
    assert_eq!(key.size() * 8, 2048);

    let certificate = Certificate::from_pem(certificate_pem.as_str()).unwrap();
    let tbs = certificate.tbs_certificate();
    assert_eq!(tbs.subject().to_string(), "CN=cdn.example.com");
    assert_eq!(tbs.issuer(), tbs.subject());
    assert_eq!(certificate.signature_algorithm().oid, oid(SHA256_WITH_RSA));

    let not_before = tbs.validity().not_before.to_system_time();
    let not_after = tbs.validity().not_after.to_system_time();
    let backdate = before.duration_since(not_before).unwrap();
    assert!(backdate >= Duration::from_secs(3599) && backdate <= Duration::from_secs(3660));
    let days = not_after.duration_since(before).unwrap().as_secs() / 86_400;
    assert!((3650..=3654).contains(&days), "{days} days");

    let extensions = tbs.extensions().unwrap();
    let find = |id: &str| {
        extensions
            .iter()
            .find(|ext| ext.extn_id == oid(id))
            .unwrap()
    };
    let key_usage = KeyUsage::from_der(find(KEY_USAGE).extn_value.as_bytes()).unwrap();
    assert_eq!(
        key_usage.0,
        KeyUsages::DigitalSignature | KeyUsages::KeyEncipherment
    );
    let server_auth =
        ExtendedKeyUsage::from_der(find(EXTENDED_KEY_USAGE).extn_value.as_bytes()).unwrap();
    assert_eq!(server_auth.0, [oid(SERVER_AUTH)]);
    let constraints =
        BasicConstraints::from_der(find(BASIC_CONSTRAINTS).extn_value.as_bytes()).unwrap();
    assert!(!constraints.ca);
    let names = SubjectAltName::from_der(find(SUBJECT_ALT_NAME).extn_value.as_bytes()).unwrap();
    assert_eq!(names.0.len(), 1);
    assert_eq!(extensions.len(), 4);

    let public_key =
        PublicKey::from_public_key_der(&tbs.subject_public_key_info().to_der().unwrap()).unwrap();
    assert_eq!(public_key, key.to_public_key());
    let signature = Signature::try_from(certificate.signature().raw_bytes()).unwrap();
    VerifyingKey::<Sha256>::new(public_key)
        .verify(&tbs.to_der().unwrap(), &signature)
        .unwrap();
}

#[test]
fn test_ensure_keys_makes_cdn_keys_once_and_renews_them_for_a_new_domain() {
    let peers: Vec<Peer> =
        serde_json::from_str(r#"[{"name":"desk-01","kind":"node","host":11}]"#).unwrap();

    let first = ensure_keys(None, &settings(Some("cdn.example.com")), &peers).unwrap();
    let cdn = first.server.cdn.clone().unwrap();
    assert_eq!(cdn.domain.as_str(), "cdn.example.com");

    let again = ensure_keys(
        Some(first.clone()),
        &settings(Some("cdn.example.com")),
        &peers,
    )
    .unwrap();
    assert_eq!(again.server, first.server);

    let off = ensure_keys(Some(first.clone()), &settings(None), &peers).unwrap();
    assert_eq!(off.server.cdn, Some(cdn.clone()));

    let moved = ensure_keys(Some(first), &settings(Some("edge.example.net")), &peers).unwrap();
    let renewed = moved.server.cdn.unwrap();
    assert_eq!(renewed.domain.as_str(), "edge.example.net");
    assert_eq!(renewed.path, cdn.path);
    assert_ne!(renewed.certificate, cdn.certificate);
}
