-- Which device a peer proves to be, so that a device that knows it from another hub too can tell
-- (v0.3 M3.5): the public half of the device's own key, and its signature over this hub's and the
-- peer's WireGuard keys. Both empty until the device announces them.
ALTER TABLE peers
    ADD COLUMN device_id BLOB
        CHECK (device_id IS NULL OR (typeof(device_id) = 'blob' AND length(device_id) = 32));
ALTER TABLE peers
    ADD COLUMN device_signature BLOB
        CHECK ((device_signature IS NULL) = (device_id IS NULL)
            AND (device_signature IS NULL
                OR (typeof(device_signature) = 'blob' AND length(device_signature) = 64)));
