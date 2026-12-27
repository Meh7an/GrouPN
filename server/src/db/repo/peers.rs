use std::num::NonZeroU16;

use diesel::{
    BoolExpressionMethods, Connection, ExpressionMethods, OptionalExtension, QueryDsl, RunQueryDsl,
    SelectableHelper, SqliteConnection,
};
use shared::{
    HostNumber, Ipv4Network, Peer, PeerName, PhoneApp, Protocol, Reachability, ServiceSpec,
    Timestamp, VlessUuid, WgPrivateKey, WgPublicKey,
    api::ListedNames,
    device::{DeviceId, DeviceProof, DeviceSignature, ListedDevice},
};

use super::corrupt;
use crate::db::{
    DbError,
    models::{NewPeer, NewPeerName, NewPeerSubnet, NewService, PeerRow, PeerSubnetRow, ServiceRow},
    schema::{peer_names, peer_subnets, peers, services},
};

/// A peer's credentials as the server keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerKeys {
    pub vless_uuid: VlessUuid,
    /// `None` once the peer is revoked.
    pub wg_private_key: Option<WgPrivateKey>,
    pub wg_public_key: WgPublicKey,
}

/// A peer as stored: its overlay identity, its keys, and when it was added and revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPeer {
    pub peer: Peer,
    pub keys: PeerKeys,
    pub created_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
}

/// A service a peer announces, with the optional description the companion keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnouncedService {
    pub spec: ServiceSpec,
    pub description: Option<String>,
}

/// An announced service as stored, with its peer and the server's last probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredService {
    pub peer: PeerName,
    pub service: AnnouncedService,
    pub announced_at: Timestamp,
    pub reachability: Reachability,
}

/// Adds a peer with its subnets, in one transaction.
///
/// # Errors
/// [`DbError::Query`], including a unique violation when an active peer already has the name
/// or the host, or another peer has the keys or a subnet.
pub fn insert_peer(
    conn: &mut SqliteConnection,
    peer: &Peer,
    keys: &PeerKeys,
    at: Timestamp,
) -> Result<(), DbError> {
    conn.transaction(|conn| {
        let row = NewPeer {
            name: peer.name(),
            kind: peer.kind(),
            host: peer.host(),
            vless_uuid: &keys.vless_uuid,
            wg_private_key: keys.wg_private_key.as_ref(),
            wg_public_key: &keys.wg_public_key,
            created_at: at,
            phone_app: peer.phone_app(),
        };
        let peer_id: i32 = diesel::insert_into(peers::table)
            .values(&row)
            .returning(peers::id)
            .get_result(conn)?;
        for network in peer.subnets() {
            diesel::insert_into(peer_subnets::table)
                .values(&NewPeerSubnet { peer_id, network })
                .execute(conn)?;
        }
        Ok(())
    })
}

/// Returns every peer that is not revoked, in the order they were added.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] when a peer's subnets break `Peer`'s rules.
pub fn active_peers(conn: &mut SqliteConnection) -> Result<Vec<StoredPeer>, DbError> {
    let rows = peers::table
        .filter(peers::revoked_at.is_null())
        .order(peers::id)
        .select(PeerRow::as_select())
        .load(conn)?;
    with_subnets(conn, rows)
}

/// Returns the active peer with this name.
///
/// # Errors
/// As [`active_peers`].
pub fn find_active_peer(
    conn: &mut SqliteConnection,
    name: &PeerName,
) -> Result<Option<StoredPeer>, DbError> {
    let rows = peers::table
        .filter(peers::name.eq(name).and(peers::revoked_at.is_null()))
        .select(PeerRow::as_select())
        .load(conn)?;
    Ok(with_subnets(conn, rows)?.pop())
}

/// Returns the active peers that prove which device they are, in the order they were added.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] for an ID without its signature.
pub fn device_proofs(conn: &mut SqliteConnection) -> Result<Vec<ListedDevice>, DbError> {
    let rows: Vec<(
        HostNumber,
        WgPublicKey,
        Option<DeviceId>,
        Option<DeviceSignature>,
    )> = peers::table
        .filter(
            peers::revoked_at
                .is_null()
                .and(peers::device_id.is_not_null()),
        )
        .order(peers::id)
        .select((
            peers::host,
            peers::wg_public_key,
            peers::device_id,
            peers::device_signature,
        ))
        .load(conn)?;
    rows.into_iter()
        .map(|(host, wg_public_key, device, signature)| {
            let (Some(device), Some(signature)) = (device, signature) else {
                return Err(corrupt("peers", "device_signature"));
            };
            Ok(ListedDevice {
                host,
                wg_public_key,
                proof: DeviceProof { device, signature },
            })
        })
        .collect()
}

/// Keeps the proof of the active peer with this name in place of its last one, or forgets it.
/// Returns whether the peer existed.
///
/// # Errors
/// [`DbError::Query`].
pub fn set_device_proof(
    conn: &mut SqliteConnection,
    name: &PeerName,
    proof: Option<&DeviceProof>,
) -> Result<bool, DbError> {
    let changed =
        diesel::update(peers::table.filter(peers::name.eq(name).and(peers::revoked_at.is_null())))
            .set((
                peers::device_id.eq(proof.map(|proof| proof.device)),
                peers::device_signature.eq(proof.map(|proof| proof.signature)),
            ))
            .execute(conn)?;
    Ok(changed == 1)
}

/// Returns the names set by hand of every active peer that has any, by peer in the order they were
/// added.
///
/// # Errors
/// [`DbError::Query`].
pub fn manual_names(conn: &mut SqliteConnection) -> Result<Vec<ListedNames>, DbError> {
    let rows: Vec<(HostNumber, PeerName)> = peer_names::table
        .inner_join(peers::table)
        .filter(peers::revoked_at.is_null())
        .order((peers::id, peer_names::id))
        .select((peers::host, peer_names::name))
        .load(conn)?;
    let mut listed: Vec<ListedNames> = Vec::new();
    for (host, name) in rows {
        match listed.last_mut().filter(|last| last.host == host) {
            Some(last) => last.names.push(name),
            None => listed.push(ListedNames {
                host,
                names: vec![name],
            }),
        }
    }
    Ok(listed)
}

/// Returns the name of the active peer that `name` was given to by hand.
///
/// # Errors
/// [`DbError::Query`].
pub fn manual_name_holder(
    conn: &mut SqliteConnection,
    name: &PeerName,
) -> Result<Option<PeerName>, DbError> {
    Ok(peer_names::table
        .inner_join(peers::table)
        .filter(peer_names::name.eq(name).and(peers::revoked_at.is_null()))
        .select(peers::name)
        .first(conn)
        .optional()?)
}

/// Replaces the names set by hand of the active peer with this name, keeping their order. Returns
/// whether the peer existed.
///
/// # Errors
/// [`DbError::Query`], including a unique violation when another peer was given one of `names`.
pub fn replace_manual_names(
    conn: &mut SqliteConnection,
    name: &PeerName,
    names: &[PeerName],
) -> Result<bool, DbError> {
    conn.transaction(|conn| {
        let Some(peer_id) = active_peer_id(conn, name)? else {
            return Ok(false);
        };
        diesel::delete(peer_names::table.filter(peer_names::peer_id.eq(peer_id))).execute(conn)?;
        for name in names {
            diesel::insert_into(peer_names::table)
                .values(&NewPeerName { peer_id, name })
                .execute(conn)?;
        }
        Ok(true)
    })
}

/// Revokes the active peer with this name: wipes its WireGuard private key and its device proof,
/// and drops its subnets, services and names set by hand, which frees its names, host and subnets.
/// Returns whether it existed.
///
/// # Errors
/// [`DbError::Query`].
pub fn revoke_peer(
    conn: &mut SqliteConnection,
    name: &PeerName,
    at: Timestamp,
) -> Result<bool, DbError> {
    conn.transaction(|conn| {
        let Some(peer_id) = active_peer_id(conn, name)? else {
            return Ok(false);
        };
        diesel::update(peers::table.find(peer_id))
            .set((
                peers::revoked_at.eq(at),
                peers::wg_private_key.eq(None::<WgPrivateKey>),
                peers::device_id.eq(None::<DeviceId>),
                peers::device_signature.eq(None::<DeviceSignature>),
            ))
            .execute(conn)?;
        diesel::delete(peer_subnets::table.filter(peer_subnets::peer_id.eq(peer_id)))
            .execute(conn)?;
        diesel::delete(services::table.filter(services::peer_id.eq(peer_id))).execute(conn)?;
        diesel::delete(peer_names::table.filter(peer_names::peer_id.eq(peer_id))).execute(conn)?;
        Ok(true)
    })
}

/// Moves the active peer with this name to another host number. Returns whether it existed.
///
/// # Errors
/// [`DbError::Query`], including a unique violation when an active peer holds the host.
pub fn readdress_peer(
    conn: &mut SqliteConnection,
    name: &PeerName,
    host: HostNumber,
) -> Result<bool, DbError> {
    let changed =
        diesel::update(peers::table.filter(peers::name.eq(name).and(peers::revoked_at.is_null())))
            .set(peers::host.eq(host))
            .execute(conn)?;
    Ok(changed == 1)
}

/// Sets which app the active phone with this name runs. Returns whether it existed.
///
/// # Errors
/// [`DbError::Query`].
pub fn set_phone_app(
    conn: &mut SqliteConnection,
    name: &PeerName,
    app: PhoneApp,
) -> Result<bool, DbError> {
    let changed =
        diesel::update(peers::table.filter(peers::name.eq(name).and(peers::revoked_at.is_null())))
            .set(peers::phone_app.eq(app))
            .execute(conn)?;
    Ok(changed == 1)
}

/// Replaces the services of the active peer with this name; each starts unprobed and keeps the
/// level its spec carries, so a service the new list leaves out is gone and one it names
/// without a level is `lan`. Returns whether the peer existed.
///
/// # Errors
/// [`DbError::Query`], including a unique violation when two services share a protocol and
/// port.
pub fn replace_services(
    conn: &mut SqliteConnection,
    name: &PeerName,
    announced: &[AnnouncedService],
    at: Timestamp,
) -> Result<bool, DbError> {
    conn.transaction(|conn| {
        let Some(peer_id) = active_peer_id(conn, name)? else {
            return Ok(false);
        };
        diesel::delete(services::table.filter(services::peer_id.eq(peer_id))).execute(conn)?;
        let (probe_state, checked_at) = probe_columns(Reachability::NotChecked);
        for service in announced {
            let row = NewService {
                peer_id,
                name: &service.spec.name,
                protocol: service.spec.protocol,
                port: i32::from(service.spec.port.get()),
                description: service.description.as_deref(),
                announced_at: at,
                probe_state,
                checked_at,
                level: service.spec.level,
            };
            diesel::insert_into(services::table)
                .values(&row)
                .execute(conn)?;
        }
        Ok(true)
    })
}

/// Returns the services of every active peer, by peer in the order they were added.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] for a port or probe state outside its type.
pub fn services(conn: &mut SqliteConnection) -> Result<Vec<StoredService>, DbError> {
    let rows: Vec<(PeerName, ServiceRow)> = services::table
        .inner_join(peers::table)
        .filter(peers::revoked_at.is_null())
        .order((peers::id, services::id))
        .select((peers::name, ServiceRow::as_select()))
        .load(conn)?;
    rows.into_iter()
        .map(|(peer, row)| stored_service(peer, row))
        .collect()
}

/// Records the server's latest probe of one service. Returns whether the service existed.
///
/// # Errors
/// [`DbError::Query`].
pub fn set_reachability(
    conn: &mut SqliteConnection,
    name: &PeerName,
    protocol: Protocol,
    port: NonZeroU16,
    reachability: Reachability,
) -> Result<bool, DbError> {
    let Some(peer_id) = active_peer_id(conn, name)? else {
        return Ok(false);
    };
    let (probe_state, checked_at) = probe_columns(reachability);
    let changed = diesel::update(
        services::table.filter(
            services::peer_id
                .eq(peer_id)
                .and(services::protocol.eq(protocol))
                .and(services::port.eq(i32::from(port.get()))),
        ),
    )
    .set((
        services::probe_state.eq(probe_state),
        services::checked_at.eq(checked_at),
    ))
    .execute(conn)?;
    Ok(changed == 1)
}

fn active_peer_id(conn: &mut SqliteConnection, name: &PeerName) -> Result<Option<i32>, DbError> {
    Ok(peers::table
        .filter(peers::name.eq(name).and(peers::revoked_at.is_null()))
        .select(peers::id)
        .first(conn)
        .optional()?)
}

/// Loads the subnets of `rows` and builds each peer, keeping the subnets in insertion order.
fn with_subnets(
    conn: &mut SqliteConnection,
    rows: Vec<PeerRow>,
) -> Result<Vec<StoredPeer>, DbError> {
    let peer_ids: Vec<i32> = rows.iter().map(|row| row.id).collect();
    let subnets = peer_subnets::table
        .filter(peer_subnets::peer_id.eq_any(&peer_ids))
        .order(peer_subnets::id)
        .select(PeerSubnetRow::as_select())
        .load(conn)?;
    rows.into_iter()
        .map(|row| {
            let networks: Vec<Ipv4Network> = subnets
                .iter()
                .filter(|subnet| subnet.peer_id == row.id)
                .map(|subnet| subnet.network)
                .collect();
            stored_peer(row, networks)
        })
        .collect()
}

fn stored_peer(row: PeerRow, subnets: Vec<Ipv4Network>) -> Result<StoredPeer, DbError> {
    let peer = Peer::new(row.name, row.kind, row.host, subnets)
        .map_err(|_| corrupt("peer_subnets", "network"))?
        .with_phone_app(row.phone_app);
    Ok(StoredPeer {
        peer,
        keys: PeerKeys {
            vless_uuid: row.vless_uuid,
            wg_private_key: row.wg_private_key,
            wg_public_key: row.wg_public_key,
        },
        created_at: row.created_at,
        revoked_at: row.revoked_at,
    })
}

fn stored_service(peer: PeerName, row: ServiceRow) -> Result<StoredService, DbError> {
    const TABLE: &str = "services";
    let port = u16::try_from(row.port)
        .ok()
        .and_then(NonZeroU16::new)
        .ok_or_else(|| corrupt(TABLE, "port"))?;
    let reachability = match (row.probe_state.as_str(), row.checked_at) {
        ("not_checked", None) => Reachability::NotChecked,
        ("checking", None) => Reachability::Checking,
        ("reachable", Some(checked_at)) => Reachability::Reachable { checked_at },
        ("unreachable", Some(checked_at)) => Reachability::Unreachable { checked_at },
        _ => return Err(corrupt(TABLE, "probe_state")),
    };
    Ok(StoredService {
        peer,
        service: AnnouncedService {
            spec: ServiceSpec {
                name: row.name,
                protocol: row.protocol,
                port,
                level: row.level,
            },
            description: row.description,
        },
        announced_at: row.announced_at,
        reachability,
    })
}

/// The `probe_state` and `checked_at` columns for a probe result; [`stored_service`] reads
/// them back.
fn probe_columns(reachability: Reachability) -> (&'static str, Option<Timestamp>) {
    match reachability {
        Reachability::NotChecked => ("not_checked", None),
        Reachability::Checking => ("checking", None),
        Reachability::Reachable { checked_at } => ("reachable", Some(checked_at)),
        Reachability::Unreachable { checked_at } => ("unreachable", Some(checked_at)),
    }
}
