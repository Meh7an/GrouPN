//! One struct per table shape: `*Row` structs are read, `New*` structs are written.
//!
//! Columns hold `shared`'s types wherever `shared` maps them (keys, names, hosts, times); the
//! rest are plain SQL values that [`super::repo`] checks when it builds `shared`'s structs.
//! `New*` structs borrow, so writing a secret makes no copy of it.

use diesel::{AsChangeset, Insertable, Queryable, Selectable, sqlite::Sqlite};
use shared::{
    AccessLevel, AdminAction, AdminKeyAlgorithm, CdnPath, CdnPort, CertificatePem, DeviceKind,
    DomainName, Host, HostNumber, Ipv4Network, KeyFingerprint, Overlay, PeerName, PhoneApp,
    Protocol, RealityPrivateKey, RealityPublicKey, ServiceName, ShortId, Timestamp,
    TlsPrivateKeyPem, VlessUuid, WgPrivateKey, WgPublicKey,
    api::{ApiError, Nonce},
};

use super::schema::{
    admin_keys, admin_nonces, audit_log, peer_names, peer_subnets, peers, server_secrets, services,
    settings,
};

/// The `id` of the one row in `server_secrets` and in `settings`.
pub const SINGLE_ROW_ID: i32 = 1;

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = server_secrets, check_for_backend(Sqlite))]
pub struct ServerSecretsRow {
    pub reality_private_key: RealityPrivateKey,
    pub reality_public_key: RealityPublicKey,
    pub short_id: ShortId,
    pub wg_private_key: WgPrivateKey,
    pub wg_public_key: WgPublicKey,
    pub cdn_domain: Option<DomainName>,
    pub cdn_private_key: Option<TlsPrivateKeyPem>,
    pub cdn_certificate: Option<CertificatePem>,
    pub cdn_path: Option<CdnPath>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = server_secrets, check_for_backend(Sqlite))]
pub struct NewServerSecrets<'a> {
    pub id: i32,
    pub reality_private_key: &'a RealityPrivateKey,
    pub reality_public_key: &'a RealityPublicKey,
    pub short_id: &'a ShortId,
    pub wg_private_key: &'a WgPrivateKey,
    pub wg_public_key: &'a WgPublicKey,
    pub cdn_domain: Option<&'a DomainName>,
    pub cdn_private_key: Option<&'a TlsPrivateKeyPem>,
    pub cdn_certificate: Option<&'a CertificatePem>,
    pub cdn_path: Option<&'a CdnPath>,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = settings, check_for_backend(Sqlite))]
pub struct SettingsRow {
    pub server_address: String,
    pub reality_sni: DomainName,
    pub node_mtu: i32,
    pub app_mtu: i32,
    pub cdn_domain: Option<DomainName>,
    pub cdn_origin_port: Option<CdnPort>,
    pub cdn_edge: Option<Host>,
    pub overlay: Overlay,
    pub reality_port: i32,
    pub hub_listen: Option<String>,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = settings, check_for_backend(Sqlite), treat_none_as_null = true)]
pub struct NewSettings<'a> {
    pub id: i32,
    pub server_address: String,
    pub reality_sni: &'a DomainName,
    pub node_mtu: i32,
    pub app_mtu: i32,
    pub cdn_domain: Option<&'a DomainName>,
    pub cdn_origin_port: Option<CdnPort>,
    pub cdn_edge: Option<&'a Host>,
    pub overlay: Overlay,
    pub reality_port: i32,
    pub hub_listen: Option<String>,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = peers, check_for_backend(Sqlite))]
pub struct PeerRow {
    pub id: i32,
    pub name: PeerName,
    pub kind: DeviceKind,
    pub host: HostNumber,
    pub vless_uuid: VlessUuid,
    pub wg_private_key: Option<WgPrivateKey>,
    pub wg_public_key: WgPublicKey,
    pub created_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub phone_app: PhoneApp,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = peers, check_for_backend(Sqlite))]
pub struct NewPeer<'a> {
    pub name: &'a PeerName,
    pub kind: DeviceKind,
    pub host: HostNumber,
    pub vless_uuid: &'a VlessUuid,
    pub wg_private_key: Option<&'a WgPrivateKey>,
    pub wg_public_key: &'a WgPublicKey,
    pub created_at: Timestamp,
    pub phone_app: PhoneApp,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = peer_subnets, check_for_backend(Sqlite))]
pub struct PeerSubnetRow {
    pub peer_id: i32,
    pub network: Ipv4Network,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = peer_subnets, check_for_backend(Sqlite))]
pub struct NewPeerSubnet<'a> {
    pub peer_id: i32,
    pub network: &'a Ipv4Network,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = peer_names, check_for_backend(Sqlite))]
pub struct NewPeerName<'a> {
    pub peer_id: i32,
    pub name: &'a PeerName,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = services, check_for_backend(Sqlite))]
pub struct ServiceRow {
    pub name: ServiceName,
    pub protocol: Protocol,
    pub port: i32,
    pub description: Option<String>,
    pub announced_at: Timestamp,
    pub probe_state: String,
    pub checked_at: Option<Timestamp>,
    pub level: AccessLevel,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = services, check_for_backend(Sqlite))]
pub struct NewService<'a> {
    pub peer_id: i32,
    pub name: &'a ServiceName,
    pub protocol: Protocol,
    pub port: i32,
    pub description: Option<&'a str>,
    pub announced_at: Timestamp,
    pub probe_state: &'static str,
    pub checked_at: Option<Timestamp>,
    pub level: AccessLevel,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = admin_keys, check_for_backend(Sqlite))]
pub struct AdminKeyRow {
    pub fingerprint: KeyFingerprint,
    pub algorithm: AdminKeyAlgorithm,
    pub public_key: String,
    pub comment: String,
    pub added_at: Timestamp,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = admin_keys, check_for_backend(Sqlite))]
pub struct NewAdminKey<'a> {
    pub fingerprint: KeyFingerprint,
    pub algorithm: AdminKeyAlgorithm,
    pub public_key: &'a str,
    pub comment: &'a str,
    pub added_at: Timestamp,
}

#[derive(Debug, Queryable, Selectable, Insertable)]
#[diesel(table_name = admin_nonces, check_for_backend(Sqlite))]
pub struct ChallengeRow {
    pub nonce: Nonce,
    pub caller: HostNumber,
    pub message: String,
    pub issued_at: Timestamp,
    pub expires_at: Timestamp,
    pub spent_at: Option<Timestamp>,
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = audit_log, check_for_backend(Sqlite))]
pub struct AuditRow {
    pub at: Timestamp,
    pub caller: Option<HostNumber>,
    pub action: AdminAction,
    pub signer_fingerprint: Option<KeyFingerprint>,
    pub signer_algorithm: Option<AdminKeyAlgorithm>,
    pub signer_comment: Option<String>,
    pub outcome: String,
    pub refusal: Option<ApiError>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = audit_log, check_for_backend(Sqlite))]
pub struct NewAudit<'a> {
    pub at: Timestamp,
    pub caller: Option<HostNumber>,
    pub action: &'a AdminAction,
    pub signer_fingerprint: Option<KeyFingerprint>,
    pub signer_algorithm: Option<AdminKeyAlgorithm>,
    pub signer_comment: Option<&'a str>,
    pub outcome: &'static str,
    pub refusal: Option<&'a ApiError>,
}
