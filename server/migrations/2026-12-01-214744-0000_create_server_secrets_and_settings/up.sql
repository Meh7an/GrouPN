-- The server's keys from gen.py's state.json: one row. The CDN columns are set together, once
-- the CDN fallback was first set up, and stay when it is switched off (as gen.py keeps them).
CREATE TABLE server_secrets (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    reality_private_key BLOB NOT NULL
        CHECK (typeof(reality_private_key) = 'blob' AND length(reality_private_key) = 32),
    reality_public_key BLOB NOT NULL
        CHECK (typeof(reality_public_key) = 'blob' AND length(reality_public_key) = 32),
    short_id BLOB NOT NULL CHECK (typeof(short_id) = 'blob' AND length(short_id) = 8),
    wg_private_key BLOB NOT NULL
        CHECK (typeof(wg_private_key) = 'blob' AND length(wg_private_key) = 32),
    wg_public_key BLOB NOT NULL
        CHECK (typeof(wg_public_key) = 'blob' AND length(wg_public_key) = 32),
    cdn_domain TEXT,
    cdn_private_key TEXT,
    cdn_certificate TEXT,
    cdn_path TEXT,
    CHECK (
        (cdn_domain IS NULL) = (cdn_private_key IS NULL)
        AND (cdn_domain IS NULL) = (cdn_certificate IS NULL)
        AND (cdn_domain IS NULL) = (cdn_path IS NULL)
    )
);

-- The server-wide settings from gen.py's edit block: one row. The CDN fallback is on when
-- cdn_domain is set; cdn_edge is optional even then.
CREATE TABLE settings (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    server_address TEXT NOT NULL,
    reality_sni TEXT NOT NULL,
    node_mtu INTEGER NOT NULL CHECK (node_mtu BETWEEN 0 AND 65535),
    app_mtu INTEGER NOT NULL CHECK (app_mtu BETWEEN 0 AND 65535),
    cdn_domain TEXT,
    cdn_origin_port INTEGER CHECK (cdn_origin_port BETWEEN 1 AND 65535),
    cdn_edge TEXT,
    CHECK ((cdn_domain IS NULL) = (cdn_origin_port IS NULL)),
    CHECK (cdn_domain IS NOT NULL OR cdn_edge IS NULL)
);
