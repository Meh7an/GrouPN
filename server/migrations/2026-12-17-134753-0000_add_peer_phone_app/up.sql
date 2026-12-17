-- The app a phone runs. Peers added before this column existed stay 'sing-box', which is how
-- every phone behaved; a node is always 'sing-box'.
ALTER TABLE peers
    ADD COLUMN phone_app TEXT NOT NULL DEFAULT 'sing-box' CHECK (phone_app IN ('sing-box', 'groupn'));
