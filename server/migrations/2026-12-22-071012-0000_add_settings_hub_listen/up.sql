-- Where the hub listens when a front such as nginx holds the public REALITY port and passes
-- the hub's connections on (v0.3 M1.3), as `127.0.0.1:8443`. Empty: the hub listens on the
-- public port itself, as every hub before.
ALTER TABLE settings
    ADD COLUMN hub_listen TEXT;
