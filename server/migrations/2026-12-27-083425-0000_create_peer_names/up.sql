-- The names an admin gave a peer besides its own (v0.3 M5.1). A name is unique on the hub, also
-- against the peers' own names, which the companion checks. A revoked peer keeps its row in peers,
-- so the companion deletes its names here itself.
CREATE TABLE peer_names (
    id INTEGER PRIMARY KEY NOT NULL,
    peer_id INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    name TEXT NOT NULL UNIQUE
);

CREATE INDEX peer_names_peer ON peer_names (peer_id);
