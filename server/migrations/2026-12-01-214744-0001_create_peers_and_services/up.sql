-- A revoked peer keeps its row for history, without its private key. Its name and host number
-- are free again, so they are unique among active peers only.
CREATE TABLE peers (
    id INTEGER PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('node', 'app')),
    host INTEGER NOT NULL CHECK (host BETWEEN 2 AND 254),
    vless_uuid BLOB NOT NULL CHECK (typeof(vless_uuid) = 'blob' AND length(vless_uuid) = 16),
    wg_private_key BLOB
        CHECK (wg_private_key IS NULL
            OR (typeof(wg_private_key) = 'blob' AND length(wg_private_key) = 32)),
    wg_public_key BLOB NOT NULL
        CHECK (typeof(wg_public_key) = 'blob' AND length(wg_public_key) = 32),
    created_at BIGINT NOT NULL,
    revoked_at BIGINT,
    CHECK (revoked_at IS NULL OR wg_private_key IS NULL)
);

CREATE UNIQUE INDEX peers_active_name ON peers (name) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX peers_active_host ON peers (host) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX peers_vless_uuid ON peers (vless_uuid);
CREATE UNIQUE INDEX peers_wg_public_key ON peers (wg_public_key);

-- The real subnets a node publishes, in gen.py's order (by id).
CREATE TABLE peer_subnets (
    id INTEGER PRIMARY KEY NOT NULL,
    peer_id INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    network TEXT NOT NULL UNIQUE
);

CREATE INDEX peer_subnets_peer ON peer_subnets (peer_id);

-- probe_state is the server's last TCP probe; checked_at is set once a probe has ended.
CREATE TABLE services (
    id INTEGER PRIMARY KEY NOT NULL,
    peer_id INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    protocol TEXT NOT NULL CHECK (protocol IN ('tcp', 'udp')),
    port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    description TEXT,
    announced_at BIGINT NOT NULL,
    probe_state TEXT NOT NULL
        CHECK (probe_state IN ('not_checked', 'checking', 'reachable', 'unreachable')),
    checked_at BIGINT,
    CHECK ((probe_state IN ('reachable', 'unreachable')) = (checked_at IS NOT NULL)),
    UNIQUE (peer_id, protocol, port)
);
