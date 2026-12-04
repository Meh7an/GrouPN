//! Signed admin actions (decision 6): their preconditions, checked when the challenge is issued
//! so a doomed action never asks for a signature, and again when it runs; then the change.

use std::collections::HashSet;

use diesel::SqliteConnection;
use shared::{AdminAction, AdminOutcome, PeerName, ServiceSpec, Timestamp, api::ApiError};

use crate::{
    api::MAX_SERVICES,
    bundle,
    db::repo::{self, AnnouncedService},
    error::Error,
    host::Host,
    peers::{self, Readdress},
    render, settings,
};

/// What a run action did, and an address change the hub still has to apply.
#[derive(Debug)]
pub struct Ran {
    pub outcome: AdminOutcome,
    /// Applied after the answer, as a node's own request is: the admin may be moving the very
    /// device it calls from.
    pub readdress: Option<Readdress>,
}

/// Checks that `action` can run now, without changing anything.
///
/// # Errors
/// The refusal the run would meet, as [`Error::Refused`]; [`Error::Drift`] for an action that
/// changes the hub's files while they differ from the database; otherwise [`Error::Db`] or
/// [`Error::Host`].
pub fn check(
    conn: &mut SqliteConnection,
    host: &impl Host,
    action: &AdminAction,
) -> Result<(), Error> {
    if changes_hub(action) {
        render::check_installed(conn, host)?;
    }
    match action {
        AdminAction::Unlock | AdminAction::SetRealitySni { .. } => {}
        AdminAction::AddPeer { peer } => peers::check_new_peer(conn, peer)?,
        AdminAction::RevokePeer { name } | AdminAction::ExportBundle { name } => {
            peers::find(conn, name)?;
        }
        AdminAction::ReaddressPeer { name, host } => peers::check_readdress(conn, name, *host)?,
        AdminAction::SetPeerServices { name, services } => {
            peers::find(conn, name)?;
            check_services(services)?;
        }
        AdminAction::SetCdn { cdn } => {
            settings::check_cdn(&settings::current(conn)?, cdn.as_ref())?;
        }
    }
    Ok(())
}

/// Runs an action whose signature was accepted.
///
/// # Errors
/// As [`check`], then the error of the change itself. A change to the hub that fails after the
/// database was committed leaves drift, which refuses the next one until it is fixed.
pub fn run(
    conn: &mut SqliteConnection,
    host: &impl Host,
    action: AdminAction,
    now: Timestamp,
) -> Result<Ran, Error> {
    check(conn, host, &action)?;
    let done = |outcome| Ran {
        outcome,
        readdress: None,
    };
    Ok(match action {
        AdminAction::Unlock => done(AdminOutcome::Unlocked),
        AdminAction::AddPeer { peer } => {
            let stored = peers::add_peer(conn, host, peer, now)?;
            done(AdminOutcome::PeerAdded { peer: stored.peer })
        }
        AdminAction::RevokePeer { name } => {
            peers::revoke_peer(conn, host, &name, now)?;
            done(AdminOutcome::PeerRevoked { name })
        }
        AdminAction::ReaddressPeer {
            name,
            host: new_host,
        } => {
            let change = peers::commit_readdress(conn, &name, new_host, now)?;
            Ran {
                outcome: AdminOutcome::PeerReaddressed {
                    lease: change.lease.clone(),
                },
                readdress: change.moved().then_some(change),
            }
        }
        AdminAction::ExportBundle { name } => done(AdminOutcome::BundleExported {
            profile: Box::new(bundle::client_profile(conn, &name)?),
        }),
        AdminAction::SetPeerServices { name, services } => {
            replace_services(conn, &name, services, now)?;
            done(AdminOutcome::PeerServicesSet { name })
        }
        AdminAction::SetRealitySni { sni } => {
            settings::set_reality_sni(conn, host, sni)?;
            done(AdminOutcome::SettingsChanged)
        }
        AdminAction::SetCdn { cdn } => {
            settings::set_cdn(conn, host, cdn)?;
            done(AdminOutcome::SettingsChanged)
        }
    })
}

/// Refuses more than [`MAX_SERVICES`] services, or one protocol and port listed twice.
///
/// # Errors
/// [`ApiError::Invalid`].
pub fn check_services(services: &[ServiceSpec]) -> Result<(), ApiError> {
    if services.len() > MAX_SERVICES {
        return Err(ApiError::Invalid {
            message: format!("at most {MAX_SERVICES} services can be announced"),
        });
    }
    let mut seen = HashSet::new();
    for spec in services {
        if !seen.insert((spec.protocol, spec.port)) {
            return Err(ApiError::Invalid {
                message: format!("port {} is listed twice for one protocol", spec.port),
            });
        }
    }
    Ok(())
}

/// Replaces the services `name` announces, as the peer itself does.
///
/// # Errors
/// [`Error::Db`].
pub fn replace_services(
    conn: &mut SqliteConnection,
    name: &PeerName,
    services: Vec<ServiceSpec>,
    now: Timestamp,
) -> Result<(), Error> {
    let announced: Vec<AnnouncedService> = services
        .into_iter()
        .map(|spec| AnnouncedService {
            spec,
            description: None,
        })
        .collect();
    repo::replace_services(conn, name, &announced, now)?;
    Ok(())
}

/// Whether `action` rewrites the hub's files, so the drift check runs before it.
fn changes_hub(action: &AdminAction) -> bool {
    matches!(
        action,
        AdminAction::AddPeer { .. }
            | AdminAction::RevokePeer { .. }
            | AdminAction::ReaddressPeer { .. }
            | AdminAction::SetRealitySni { .. }
            | AdminAction::SetCdn { .. }
    )
}
