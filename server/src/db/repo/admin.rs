use diesel::{
    BoolExpressionMethods, Connection, ExpressionMethods, OptionalExtension, QueryDsl, RunQueryDsl,
    SelectableHelper, SqliteConnection,
};
use shared::{
    AdminAction, AdminKeyRef, AuditEntry, AuditOutcome, HostNumber, KeyFingerprint, Timestamp,
    api::Nonce,
};

use super::corrupt;
use crate::db::{
    DbError,
    models::{AdminKeyRow, AuditRow, ChallengeRow, NewAdminKey, NewAudit},
    schema::{admin_keys, admin_nonces, audit_log},
};

/// A key allowed to sign admin actions, with its OpenSSH public key line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAdminKey {
    pub key: AdminKeyRef,
    pub public_key: String,
    pub added_at: Timestamp,
}

/// One audit log line, with the overlay host that asked (`None` when it was not a peer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAudit {
    pub caller: Option<HostNumber>,
    pub entry: AuditEntry,
}

/// Adds a key to the admin list.
///
/// # Errors
/// [`DbError::Query`], including a unique violation when the fingerprint is listed already.
pub fn insert_admin_key(
    conn: &mut SqliteConnection,
    key: &AdminKeyRef,
    public_key: &str,
    at: Timestamp,
) -> Result<(), DbError> {
    let row = NewAdminKey {
        fingerprint: key.fingerprint,
        algorithm: key.algorithm,
        public_key,
        comment: &key.comment,
        added_at: at,
    };
    diesel::insert_into(admin_keys::table)
        .values(&row)
        .execute(conn)?;
    Ok(())
}

/// Returns the admin keys in the order they were added.
///
/// # Errors
/// [`DbError::Query`].
pub fn admin_keys(conn: &mut SqliteConnection) -> Result<Vec<StoredAdminKey>, DbError> {
    Ok(admin_keys::table
        .order(admin_keys::id)
        .select(AdminKeyRow::as_select())
        .load(conn)?
        .into_iter()
        .map(stored_admin_key)
        .collect())
}

/// Returns the admin key with this fingerprint.
///
/// # Errors
/// [`DbError::Query`].
pub fn find_admin_key(
    conn: &mut SqliteConnection,
    fingerprint: KeyFingerprint,
) -> Result<Option<StoredAdminKey>, DbError> {
    Ok(admin_keys::table
        .filter(admin_keys::fingerprint.eq(fingerprint))
        .select(AdminKeyRow::as_select())
        .first(conn)
        .optional()?
        .map(stored_admin_key))
}

/// Removes a key from the admin list; the audit log keeps its copy. Returns whether it was
/// listed.
///
/// # Errors
/// [`DbError::Query`].
pub fn remove_admin_key(
    conn: &mut SqliteConnection,
    fingerprint: KeyFingerprint,
) -> Result<bool, DbError> {
    let removed = diesel::delete(admin_keys::table.filter(admin_keys::fingerprint.eq(fingerprint)))
        .execute(conn)?;
    Ok(removed == 1)
}

/// Stores a newly issued challenge, after dropping every challenge expired by its issue time.
///
/// # Errors
/// [`DbError::Query`], including a unique violation for a nonce issued already.
pub fn issue_challenge(
    conn: &mut SqliteConnection,
    challenge: &ChallengeRow,
) -> Result<(), DbError> {
    conn.transaction(|conn| {
        diesel::delete(
            admin_nonces::table.filter(admin_nonces::expires_at.le(challenge.issued_at)),
        )
        .execute(conn)?;
        diesel::insert_into(admin_nonces::table)
            .values(challenge)
            .execute(conn)?;
        Ok(())
    })
}

/// Returns the challenge with this nonce, spent or not, until a later issue prunes it.
///
/// # Errors
/// [`DbError::Query`].
pub fn find_challenge(
    conn: &mut SqliteConnection,
    nonce: Nonce,
) -> Result<Option<ChallengeRow>, DbError> {
    Ok(admin_nonces::table
        .find(nonce)
        .select(ChallengeRow::as_select())
        .first(conn)
        .optional()?)
}

/// Marks a challenge spent. Returns `true` only for the first call on an unspent challenge,
/// so a nonce is used at most once even when two attempts race.
///
/// # Errors
/// [`DbError::Query`].
pub fn spend_challenge(
    conn: &mut SqliteConnection,
    nonce: Nonce,
    at: Timestamp,
) -> Result<bool, DbError> {
    let spent = diesel::update(
        admin_nonces::table.filter(
            admin_nonces::nonce
                .eq(nonce)
                .and(admin_nonces::spent_at.is_null()),
        ),
    )
    .set(admin_nonces::spent_at.eq(at))
    .execute(conn)?;
    Ok(spent == 1)
}

/// Appends one line to the audit log, which refuses updates and deletes.
///
/// # Errors
/// [`DbError::Query`].
pub fn append_audit(
    conn: &mut SqliteConnection,
    caller: Option<HostNumber>,
    entry: &AuditEntry,
) -> Result<(), DbError> {
    let signer = entry.signer.as_ref();
    let (outcome, refusal) = match &entry.outcome {
        AuditOutcome::Done => ("done", None),
        AuditOutcome::Refused { reason } => ("refused", Some(reason)),
    };
    let row = NewAudit {
        at: entry.at,
        caller,
        action: &entry.action,
        signer_fingerprint: signer.map(|signer| signer.fingerprint),
        signer_algorithm: signer.map(|signer| signer.algorithm),
        signer_comment: signer.map(|signer| signer.comment.as_str()),
        outcome,
        refusal,
    };
    diesel::insert_into(audit_log::table)
        .values(&row)
        .execute(conn)?;
    Ok(())
}

/// Returns the newest `limit` audit log lines, newest first.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] for a partial signer or an unknown outcome.
pub fn audit_log(conn: &mut SqliteConnection, limit: i64) -> Result<Vec<StoredAudit>, DbError> {
    audit_log::table
        .order(audit_log::id.desc())
        .limit(limit)
        .select(AuditRow::as_select())
        .load(conn)?
        .into_iter()
        .map(stored_audit)
        .collect()
}

/// Returns the successful `Unlock`s `caller` made at or after `since`, newest first.
///
/// # Errors
/// [`DbError::Query`], or [`DbError::Corrupt`] as [`audit_log`].
pub fn unlocks_since(
    conn: &mut SqliteConnection,
    caller: HostNumber,
    since: Timestamp,
) -> Result<Vec<StoredAudit>, DbError> {
    audit_log::table
        .filter(audit_log::caller.eq(caller))
        .filter(audit_log::at.ge(since))
        .filter(audit_log::outcome.eq("done"))
        .filter(audit_log::action.eq(AdminAction::Unlock))
        .order(audit_log::id.desc())
        .select(AuditRow::as_select())
        .load(conn)?
        .into_iter()
        .map(stored_audit)
        .collect()
}

fn stored_admin_key(row: AdminKeyRow) -> StoredAdminKey {
    StoredAdminKey {
        key: AdminKeyRef {
            fingerprint: row.fingerprint,
            algorithm: row.algorithm,
            comment: row.comment,
        },
        public_key: row.public_key,
        added_at: row.added_at,
    }
}

fn stored_audit(row: AuditRow) -> Result<StoredAudit, DbError> {
    const TABLE: &str = "audit_log";
    let signer = match (
        row.signer_fingerprint,
        row.signer_algorithm,
        row.signer_comment,
    ) {
        (Some(fingerprint), Some(algorithm), Some(comment)) => Some(AdminKeyRef {
            fingerprint,
            algorithm,
            comment,
        }),
        (None, None, None) => None,
        _ => return Err(corrupt(TABLE, "signer_fingerprint")),
    };
    let outcome = match (row.outcome.as_str(), row.refusal) {
        ("done", None) => AuditOutcome::Done,
        ("refused", Some(reason)) => AuditOutcome::Refused { reason },
        _ => return Err(corrupt(TABLE, "outcome")),
    };
    Ok(StoredAudit {
        caller: row.caller,
        entry: AuditEntry {
            at: row.at,
            action: row.action,
            signer,
            outcome,
        },
    })
}
