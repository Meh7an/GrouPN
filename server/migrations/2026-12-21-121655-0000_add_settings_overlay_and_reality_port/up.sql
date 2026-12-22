-- A hub's own overlay network and public REALITY port (v0.3 M1.2). Every hub set up before
-- these columns existed is 10.66.0.0/24 on 443, which the defaults keep.
ALTER TABLE settings
    ADD COLUMN overlay TEXT NOT NULL DEFAULT '10.66.0.0/24';
ALTER TABLE settings
    ADD COLUMN reality_port INTEGER NOT NULL DEFAULT 443 CHECK (reality_port BETWEEN 1 AND 65535);
