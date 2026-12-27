use std::{net::SocketAddr, time::Instant};

use axum::{
    Json,
    extract::{ConnectInfo, State, rejection::JsonRejection},
};
use shared::{
    AddressLease, PeerName, ServiceEntry, Timestamp,
    api::{
        AddressChangeRequest, ApiError, Exits, FreeAddresses, PeerList, ServiceList, SetServices,
    },
    device::DeviceAnnouncement,
    direct::{DirectAnnouncement, DirectPeers},
};

use super::{AppError, AppState};
use crate::{
    actions, bundle,
    db::repo::{self, StoredService},
    error::Error,
    forwarding,
    host::Host,
    peers, pool, presence, render,
};

pub(super) type Source = ConnectInfo<SocketAddr>;

pub(super) async fn peers<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<PeerList>, AppError> {
    let list = state
        .as_caller(source, |conn, host, _| {
            Ok(PeerList {
                peers: presence::peer_statuses(conn, host, Timestamp::now())?,
                devices: repo::device_proofs(conn)?,
                names: Some(repo::manual_names(conn)?),
            })
        })
        .await?;
    Ok(Json(list))
}

/// Keeps the caller's proof of which device it is, or forgets it. One that does not hold for the
/// caller's own key on this hub is refused, though every device that reads it checks it too.
pub(super) async fn announce_device<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<DeviceAnnouncement>, JsonRejection>,
) -> Result<Json<DeviceAnnouncement>, AppError> {
    let Json(announcement) = body?;
    let _guard = state.lock_writes().await;
    state
        .as_caller(source, move |conn, _, caller| {
            if let Some(proof) = &announcement.proof {
                let hub = repo::hub_id(conn)?;
                if !hub.is_some_and(|hub| proof.holds(hub, caller.keys.wg_public_key)) {
                    return Err(Error::Refused(ApiError::Invalid {
                        message: "the proof is not for this device's key on this hub".to_owned(),
                    }));
                }
            }
            repo::set_device_proof(conn, caller.peer.name(), announcement.proof.as_ref())?;
            Ok(())
        })
        .await?;
    Ok(Json(announcement))
}

pub(super) async fn services<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<ServiceList>, AppError> {
    let services = state
        .as_caller(source, |conn, _, _| Ok(repo::services(conn)?))
        .await?;
    Ok(Json(service_list(services, None)))
}

/// Replaces the caller's services and answers them; the probe loop checks them right after.
pub(super) async fn set_services<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<SetServices>, JsonRejection>,
) -> Result<Json<ServiceList>, AppError> {
    let Json(request) = body?;
    actions::check_services(&request.services)?;
    let guard = state.lock_writes().await;
    let (caller, services) = state
        .as_caller(source, move |conn, _, caller| {
            let name = caller.peer.name().clone();
            actions::replace_services(conn, &name, request.services, Timestamp::now())?;
            Ok((name, repo::services(conn)?))
        })
        .await?;
    drop(guard);
    state.probe_soon();
    Ok(Json(service_list(services, Some(&caller))))
}

pub(super) async fn free_addresses<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<FreeAddresses>, AppError> {
    let hosts = state
        .as_caller(source, |conn, _, _| {
            let active = repo::active_peers(conn)?;
            Ok(pool::free_hosts(active.iter().map(|stored| &stored.peer)))
        })
        .await?;
    Ok(Json(FreeAddresses { hosts }))
}

/// Moves the calling node: the database first, then the answer, then the hub (Mehran,
/// 2026-12-04). Nothing changes while the installed files differ from the database.
pub(super) async fn request_address<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<AddressChangeRequest>, JsonRejection>,
) -> Result<Json<AddressLease>, AppError> {
    let Json(request) = body?;
    let guard = state.lock_writes().await;
    let change = state
        .as_caller(source, move |conn, host, caller| {
            render::check_installed(conn, host)?;
            peers::request_address(conn, caller, request.host, Timestamp::now())
        })
        .await?;
    let lease = change.lease.clone();
    if change.moved() {
        tracing::info!("{} asked for host {}", lease.peer, lease.host);
        state.apply_later(change, guard);
    }
    Ok(Json(lease))
}

pub(super) async fn exits<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<Exits>, AppError> {
    let exits = state
        .as_caller(source, |conn, _, caller| {
            let profile = bundle::client_profile(conn, caller.peer.name())?;
            Ok(Exits {
                reality: profile.server.clone(),
                cdn: profile.cdn.clone(),
            })
        })
        .await?;
    Ok(Json(exits))
}

/// Takes where the caller can be reached on its LANs, and answers the peers it may try there.
/// There are none while the hub's switch is off, or while its kernel forwards nothing between
/// devices: a direct path may carry only what the hub would.
pub(super) async fn announce_direct<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<DirectAnnouncement>, JsonRejection>,
) -> Result<Json<DirectPeers>, AppError> {
    let Json(announcement) = body?;
    announcement.check()?;
    let shared = state.clone();
    let answer = state
        .as_caller(source, move |conn, host, caller| {
            let offered = repo::lan_direct(conn)? && forwarding::enabled(host)?;
            let active = repo::active_peers(conn)?;
            let mut announcements = shared.announcements();
            let peers = if offered {
                let now = Instant::now();
                announcements.announce(caller.keys.wg_public_key, announcement, now);
                announcements.peers_of(caller, &active, now)
            } else {
                announcements.clear();
                Vec::new()
            };
            Ok(DirectPeers { peers, offered })
        })
        .await?;
    Ok(Json(answer))
}

/// The stored services as the API shows them, of one peer only when `peer` is given.
fn service_list(services: Vec<StoredService>, peer: Option<&PeerName>) -> ServiceList {
    let services = services
        .into_iter()
        .filter(|stored| peer.is_none_or(|name| &stored.peer == name))
        .map(|stored| ServiceEntry {
            peer: stored.peer,
            service: stored.service.spec,
            reachability: stored.reachability,
        })
        .collect();
    ServiceList { services }
}
