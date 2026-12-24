-- Whether the hub names devices on one LAN to each other, so that they can try a direct path
-- (v0.3 M3.1). On unless the operator turns it off with `groupn-server lan-direct off`.
ALTER TABLE settings
    ADD COLUMN lan_direct BOOLEAN NOT NULL DEFAULT 1 CHECK (lan_direct IN (0, 1));
