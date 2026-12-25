use std::net::Ipv4Addr;

use diesel::{
    ExpressionMethods, OptionalExtension, QueryDsl, RunQueryDsl, SelectableHelper, SqliteConnection,
};
use shared::{CdnKeys, CdnSettings, Overlay, ProfileId, ServerKeys, ServerSettings, WgPublicKey};

use super::corrupt;
use crate::db::{
    DbError,
    models::{NewServerSecrets, NewSettings, SINGLE_ROW_ID, ServerSecretsRow, SettingsRow},
    schema::{server_secrets, settings},
};

/// Stores the server's keys, replacing any stored before.
///
/// # Errors
/// [`DbError::Query`].
pub fn save_server_keys(conn: &mut SqliteConnection, keys: &ServerKeys) -> Result<(), DbError> {
    let cdn = keys.cdn.as_ref();
    let row = NewServerSecrets {
        id: SINGLE_ROW_ID,
        reality_private_key: &keys.reality_private_key,
        reality_public_key: &keys.reality_public_key,
        short_id: &keys.short_id,
        wg_private_key: &keys.wg_private_key,
        wg_public_key: &keys.wg_public_key,
        cdn_domain: cdn.map(|cdn| &cdn.domain),
        cdn_private_key: cdn.map(|cdn| &cdn.private_key),
        cdn_certificate: cdn.map(|cdn| &cdn.certificate),
        cdn_path: cdn.map(|cdn| &cdn.path),
    };
    diesel::replace_into(server_secrets::table)
        .values(&row)
        .execute(conn)?;
    Ok(())
}

/// Returns the server's keys, or `None` before they are stored.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] for a partial set of CDN keys.
pub fn load_server_keys(conn: &mut SqliteConnection) -> Result<Option<ServerKeys>, DbError> {
    server_secrets::table
        .select(ServerSecretsRow::as_select())
        .first(conn)
        .optional()?
        .map(server_keys_from_row)
        .transpose()
}

/// Returns the ID devices know this hub by, its WireGuard public key, or `None` before the keys
/// are stored.
///
/// # Errors
/// [`DbError::Query`].
pub fn hub_id(conn: &mut SqliteConnection) -> Result<Option<ProfileId>, DbError> {
    Ok(server_secrets::table
        .select(server_secrets::wg_public_key)
        .first::<WgPublicKey>(conn)
        .optional()?
        .map(ProfileId::from_hub_key))
}

fn server_keys_from_row(row: ServerSecretsRow) -> Result<ServerKeys, DbError> {
    let cdn = match (
        row.cdn_domain,
        row.cdn_private_key,
        row.cdn_certificate,
        row.cdn_path,
    ) {
        (Some(domain), Some(private_key), Some(certificate), Some(path)) => Some(CdnKeys {
            domain,
            private_key,
            certificate,
            path,
        }),
        (None, None, None, None) => None,
        _ => return Err(corrupt("server_secrets", "cdn_domain")),
    };
    Ok(ServerKeys {
        reality_private_key: row.reality_private_key,
        reality_public_key: row.reality_public_key,
        short_id: row.short_id,
        wg_private_key: row.wg_private_key,
        wg_public_key: row.wg_public_key,
        cdn,
    })
}

/// Stores the server-wide settings, replacing any stored before; [`lan_direct`] keeps its value.
///
/// # Errors
/// [`DbError::Query`].
pub fn save_settings(
    conn: &mut SqliteConnection,
    server_settings: &ServerSettings,
) -> Result<(), DbError> {
    let cdn = server_settings.cdn.as_ref();
    let row = NewSettings {
        id: SINGLE_ROW_ID,
        server_address: server_settings.server_address.to_string(),
        reality_sni: &server_settings.reality_sni,
        node_mtu: i32::from(server_settings.node_mtu),
        app_mtu: i32::from(server_settings.app_mtu),
        cdn_domain: cdn.map(|cdn| &cdn.domain),
        cdn_origin_port: cdn.map(|cdn| cdn.origin_port),
        cdn_edge: cdn.and_then(|cdn| cdn.edge.as_ref()),
        overlay: server_settings.overlay,
        reality_port: i32::from(server_settings.reality_port),
        hub_listen: server_settings.hub_listen.map(|listen| listen.to_string()),
    };
    diesel::insert_into(settings::table)
        .values(&row)
        .on_conflict(settings::id)
        .do_update()
        .set(&row)
        .execute(conn)?;
    Ok(())
}

/// Whether the hub names devices on one LAN to each other; `false` before the settings are
/// stored.
///
/// # Errors
/// [`DbError::Query`].
pub fn lan_direct(conn: &mut SqliteConnection) -> Result<bool, DbError> {
    Ok(settings::table
        .select(settings::lan_direct)
        .first(conn)
        .optional()?
        .unwrap_or(false))
}

/// Turns [`lan_direct`] on or off. Returns whether the settings were stored to change.
///
/// # Errors
/// [`DbError::Query`].
pub fn set_lan_direct(conn: &mut SqliteConnection, on: bool) -> Result<bool, DbError> {
    let changed = diesel::update(settings::table.find(SINGLE_ROW_ID))
        .set(settings::lan_direct.eq(on))
        .execute(conn)?;
    Ok(changed == 1)
}

/// Returns the server-wide settings, or `None` before they are stored.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] for a value outside its type.
pub fn load_settings(conn: &mut SqliteConnection) -> Result<Option<ServerSettings>, DbError> {
    settings::table
        .select(SettingsRow::as_select())
        .first(conn)
        .optional()?
        .map(settings_from_row)
        .transpose()
}

/// Returns the hub's overlay: the settings' own, or [`Overlay::DEFAULT`] before they are stored.
///
/// # Errors
/// As [`load_settings`].
pub fn load_overlay(conn: &mut SqliteConnection) -> Result<Overlay, DbError> {
    Ok(load_settings(conn)?.map_or(Overlay::DEFAULT, |settings| settings.overlay))
}

fn settings_from_row(row: SettingsRow) -> Result<ServerSettings, DbError> {
    const TABLE: &str = "settings";
    let server_address: Ipv4Addr = row
        .server_address
        .parse()
        .map_err(|_| corrupt(TABLE, "server_address"))?;
    let node_mtu = u16::try_from(row.node_mtu).map_err(|_| corrupt(TABLE, "node_mtu"))?;
    let app_mtu = u16::try_from(row.app_mtu).map_err(|_| corrupt(TABLE, "app_mtu"))?;
    let reality_port =
        u16::try_from(row.reality_port).map_err(|_| corrupt(TABLE, "reality_port"))?;
    let hub_listen = row
        .hub_listen
        .map(|text| text.parse().map_err(|_| corrupt(TABLE, "hub_listen")))
        .transpose()?;
    let cdn = match (row.cdn_domain, row.cdn_origin_port, row.cdn_edge) {
        (Some(domain), Some(origin_port), edge) => Some(CdnSettings {
            domain,
            origin_port,
            edge,
        }),
        (None, None, None) => None,
        _ => return Err(corrupt(TABLE, "cdn_domain")),
    };
    Ok(ServerSettings {
        server_address,
        reality_sni: row.reality_sni,
        node_mtu,
        app_mtu,
        cdn,
        overlay: row.overlay,
        reality_port,
        hub_listen,
    })
}
