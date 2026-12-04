use std::{collections::HashSet, net::SocketAddr};

use axum::{
    Json,
    extract::{ConnectInfo, State, rejection::JsonRejection},
};
use shared::{
    AddressLease, PeerName, ServiceEntry, Timestamp,
    api::{
        AddressChangeRequest, ApiError, Exits, FreeAddresses, PeerList, ServiceList, SetServices,
    },
};

use super::{AppError, AppState, MAX_SERVICES};
use crate::{
    bundle,
    db::repo::{self, AnnouncedService, StoredService},
    host::Host,
    peers, pool, presence, render,
};

type Source = ConnectInfo<SocketAddr>;

pub(super) async fn peers<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<PeerList>, AppError> {
    let peers = state
        .as_caller(source, |conn, host, _| {
            presence::peer_statuses(conn, host, Timestamp::now())
        })
        .await?;
    Ok(Json(PeerList { peers }))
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
    check_services(&request)?;
    let announced: Vec<AnnouncedService> = request
        .services
        .into_iter()
        .map(|spec| AnnouncedService {
            spec,
            description: None,
        })
        .collect();
    let guard = state.lock_writes().await;
    let (caller, services) = state
        .as_caller(source, move |conn, _, caller| {
            let name = caller.peer.name().clone();
            repo::replace_services(conn, &name, &announced, Timestamp::now())?;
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

/// Refuses more than [`MAX_SERVICES`] services, or one protocol and port listed twice.
fn check_services(request: &SetServices) -> Result<(), ApiError> {
    if request.services.len() > MAX_SERVICES {
        return Err(ApiError::Invalid {
            message: format!("at most {MAX_SERVICES} services can be announced"),
        });
    }
    let mut seen = HashSet::new();
    for spec in &request.services {
        if !seen.insert((spec.protocol, spec.port)) {
            return Err(ApiError::Invalid {
                message: format!("port {} is listed twice for one protocol", spec.port),
            });
        }
    }
    Ok(())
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
