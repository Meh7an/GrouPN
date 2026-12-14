-- The default access level the announcer gives a service. Services announced before this
-- column existed stay 'lan', which is how they always behaved.
ALTER TABLE services
    ADD COLUMN level TEXT NOT NULL DEFAULT 'lan' CHECK (level IN ('lan', 'internet', 'full'));
