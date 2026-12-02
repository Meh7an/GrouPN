CREATE TABLE admin_keys (
    id INTEGER PRIMARY KEY NOT NULL,
    fingerprint BLOB NOT NULL UNIQUE
        CHECK (typeof(fingerprint) = 'blob' AND length(fingerprint) = 32),
    algorithm TEXT NOT NULL
        CHECK (algorithm IN ('ssh-ed25519', 'sk-ssh-ed25519@openssh.com')),
    public_key TEXT NOT NULL,
    comment TEXT NOT NULL,
    added_at BIGINT NOT NULL
);

-- An issued challenge. The server verifies a signature against its own copy of the message,
-- never against bytes the client sends. A nonce is spent by its first attempt.
CREATE TABLE admin_nonces (
    nonce BLOB PRIMARY KEY NOT NULL CHECK (typeof(nonce) = 'blob' AND length(nonce) = 32),
    caller INTEGER NOT NULL CHECK (caller BETWEEN 2 AND 254),
    message TEXT NOT NULL,
    issued_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    spent_at BIGINT,
    CHECK (expires_at > issued_at)
);

-- The signer is copied rather than referenced, so removing an admin key keeps its history.
-- caller is NULL when the request did not come from a peer's own overlay address.
CREATE TABLE audit_log (
    id INTEGER PRIMARY KEY NOT NULL,
    at BIGINT NOT NULL,
    caller INTEGER CHECK (caller BETWEEN 2 AND 254),
    action TEXT NOT NULL CHECK (json_valid(action)),
    signer_fingerprint BLOB
        CHECK (signer_fingerprint IS NULL
            OR (typeof(signer_fingerprint) = 'blob' AND length(signer_fingerprint) = 32)),
    signer_algorithm TEXT
        CHECK (signer_algorithm IN ('ssh-ed25519', 'sk-ssh-ed25519@openssh.com')),
    signer_comment TEXT,
    outcome TEXT NOT NULL CHECK (outcome IN ('done', 'refused')),
    refusal TEXT CHECK (json_valid(refusal)),
    CHECK (
        (signer_fingerprint IS NULL) = (signer_algorithm IS NULL)
        AND (signer_fingerprint IS NULL) = (signer_comment IS NULL)
    ),
    CHECK ((outcome = 'refused') = (refusal IS NOT NULL))
);

CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;
