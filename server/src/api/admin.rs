//! The admin routes (decision 6): a challenge for one action, the signed answer that runs it,
//! and the audit log and settings for a caller that unlocked admin.
//!
//! Every attempt on a challenge the caller holds is audited, whatever its result (Mehran,
//! 2026-12-04); a nonce the caller does not hold names no action, so only the journal has it.

use axum::{
    Json,
    extract::{
        ConnectInfo, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
};
use diesel::SqliteConnection;
use shared::{
    AdminOutcome, AuditEntry, AuditOutcome, HostNumber, LoggedEntry, Timestamp,
    api::{
        AdminChallenge, AdminChallengeRequest, AdminSettings, ApiError, AuditLog, AuditQuery,
        SignedAdminAction,
    },
};

use super::{AppError, AppState, routes::Source};
use crate::{
    actions, admin,
    db::repo,
    error::Error,
    host::{HeldReload, Host},
    settings,
};

/// How many audit entries a read returns when it names no limit.
pub const DEFAULT_AUDIT_LIMIT: u32 = 200;

/// The most audit entries one read returns.
pub const MAX_AUDIT_LIMIT: u32 = 1000;

/// Issues a challenge for an action that can run now.
pub(super) async fn challenge<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<AdminChallengeRequest>, JsonRejection>,
) -> Result<Json<AdminChallenge>, AppError> {
    let Json(request) = body?;
    let challenge = state
        .as_caller(source, move |conn, host, caller| {
            actions::check(conn, host, &request.action)?;
            admin::issue_challenge(conn, request.action, caller.peer.host(), Timestamp::now())
        })
        .await;
    if let Err(AppError::Refused(refusal)) = &challenge {
        tracing::info!("refused a challenge for {}: {refusal}", source.ip());
    }
    Ok(Json(challenge?))
}

/// Runs the action of a challenge the caller answered with an admin key's signature, and
/// audits the attempt. An engine reload the action needs comes after the answer, even when
/// the action failed after writing the config.
pub(super) async fn action<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    body: Result<Json<SignedAdminAction>, JsonRejection>,
) -> Result<Json<AdminOutcome>, AppError> {
    let Json(signed) = body?;
    let guard = state.lock_writes().await;
    let (ran, reload) = state
        .as_caller(source, move |conn, host, caller| {
            let host = HeldReload::new(host);
            let now = Timestamp::now();
            let caller = caller.peer.host();
            let attempt =
                admin::attempt_challenge(conn, caller, &signed.nonce, &signed.signature, now)
                    .inspect_err(|error| {
                        tracing::warn!(
                            "admin attempt from {caller} refused: {}",
                            error.api_error()
                        );
                    })?;
            let action = attempt.action.clone();
            let (signer, ran) = match attempt.proof {
                Ok(signer) => {
                    let ran = actions::run(conn, &host, attempt.action, now);
                    (Some(signer), ran)
                }
                Err(refusal) => (None, Err(Error::Refused(refusal))),
            };
            let outcome = match &ran {
                Ok(_) => AuditOutcome::Done,
                Err(error) => AuditOutcome::Refused {
                    reason: error.api_error(),
                },
            };
            tracing::info!("admin {action:?} from {caller}: {outcome:?}");
            let entry = AuditEntry {
                at: now,
                action,
                signer,
                outcome,
            };
            if let Err(error) = repo::append_audit(conn, Some(caller), &entry) {
                tracing::error!("cannot write the audit log: {error}");
            }
            Ok((ran, host.owed()))
        })
        .await?;
    let (ran, readdress) = match ran {
        Ok(ran) => (Ok(ran.outcome), ran.readdress),
        Err(error) => (Err(error), None),
    };
    match (readdress, reload) {
        (Some(change), _) => state.apply_later(change, guard),
        (None, Some(engine)) => state.reload_later(engine, guard),
        (None, None) => drop(guard),
    }
    let outcome = ran?;
    if matches!(outcome, AdminOutcome::PeerServicesSet { .. }) {
        state.probe_soon();
    }
    Ok(Json(outcome))
}

/// Answers the newest audit entries to a caller that unlocked admin in the last 15 minutes. One
/// that does not say it copes with newer entries gets those of them it can read, which may be
/// fewer than it asked for (Mehran, 2026-12-27).
pub(super) async fn audit<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
    query: Result<Query<AuditQuery>, QueryRejection>,
) -> Result<Json<AuditLog>, AppError> {
    let Query(query) = query.map_err(|rejection| ApiError::Invalid {
        message: rejection.body_text(),
    })?;
    let limit = match query.limit {
        None | Some(0) => DEFAULT_AUDIT_LIMIT,
        Some(limit) => limit.min(MAX_AUDIT_LIMIT),
    };
    let entries = state
        .as_caller(source, move |conn, _, caller| {
            require_unlocked(conn, caller.peer.host())?;
            Ok(repo::audit_log(conn, i64::from(limit))?
                .into_iter()
                .map(|stored| stored.entry)
                .filter(|entry| query.newer || entry.action.is_read_by_every_agent())
                .map(LoggedEntry::Known)
                .collect())
        })
        .await?;
    Ok(Json(AuditLog { entries }))
}

/// Answers the current REALITY SNI and CDN fallback to a caller that unlocked admin in the
/// last 15 minutes.
pub(super) async fn settings<H: Host + Send + 'static>(
    State(state): State<AppState<H>>,
    ConnectInfo(source): Source,
) -> Result<Json<AdminSettings>, AppError> {
    let current = state
        .as_caller(source, |conn, _, caller| {
            require_unlocked(conn, caller.peer.host())?;
            settings::current(conn)
        })
        .await?;
    Ok(Json(AdminSettings {
        reality_sni: current.reality_sni,
        cdn: current.cdn,
    }))
}

/// Refuses a caller that has not unlocked admin recently, as [`ApiError::AdminOnly`].
fn require_unlocked(conn: &mut SqliteConnection, caller: HostNumber) -> Result<(), Error> {
    if admin::unlocked(conn, caller, Timestamp::now())? {
        Ok(())
    } else {
        Err(ApiError::AdminOnly.into())
    }
}
