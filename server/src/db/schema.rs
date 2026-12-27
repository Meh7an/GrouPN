// @generated automatically by Diesel CLI.

diesel::table! {
    admin_keys (id) {
        id -> Integer,
        fingerprint -> Binary,
        algorithm -> Text,
        public_key -> Text,
        comment -> Text,
        added_at -> BigInt,
    }
}

diesel::table! {
    admin_nonces (nonce) {
        nonce -> Binary,
        caller -> Integer,
        message -> Text,
        issued_at -> BigInt,
        expires_at -> BigInt,
        spent_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    audit_log (id) {
        id -> Integer,
        at -> BigInt,
        caller -> Nullable<Integer>,
        action -> Text,
        signer_fingerprint -> Nullable<Binary>,
        signer_algorithm -> Nullable<Text>,
        signer_comment -> Nullable<Text>,
        outcome -> Text,
        refusal -> Nullable<Text>,
    }
}

diesel::table! {
    peer_names (id) {
        id -> Integer,
        peer_id -> Integer,
        name -> Text,
    }
}

diesel::table! {
    peer_subnets (id) {
        id -> Integer,
        peer_id -> Integer,
        network -> Text,
    }
}

diesel::table! {
    peers (id) {
        id -> Integer,
        name -> Text,
        kind -> Text,
        host -> Integer,
        vless_uuid -> Binary,
        wg_private_key -> Nullable<Binary>,
        wg_public_key -> Binary,
        created_at -> BigInt,
        revoked_at -> Nullable<BigInt>,
        phone_app -> Text,
        device_id -> Nullable<Binary>,
        device_signature -> Nullable<Binary>,
    }
}

diesel::table! {
    server_secrets (id) {
        id -> Integer,
        reality_private_key -> Binary,
        reality_public_key -> Binary,
        short_id -> Binary,
        wg_private_key -> Binary,
        wg_public_key -> Binary,
        cdn_domain -> Nullable<Text>,
        cdn_private_key -> Nullable<Text>,
        cdn_certificate -> Nullable<Text>,
        cdn_path -> Nullable<Text>,
    }
}

diesel::table! {
    services (id) {
        id -> Integer,
        peer_id -> Integer,
        name -> Text,
        protocol -> Text,
        port -> Integer,
        description -> Nullable<Text>,
        announced_at -> BigInt,
        probe_state -> Text,
        checked_at -> Nullable<BigInt>,
        level -> Text,
    }
}

diesel::table! {
    settings (id) {
        id -> Integer,
        server_address -> Text,
        reality_sni -> Text,
        node_mtu -> Integer,
        app_mtu -> Integer,
        cdn_domain -> Nullable<Text>,
        cdn_origin_port -> Nullable<Integer>,
        cdn_edge -> Nullable<Text>,
        overlay -> Text,
        reality_port -> Integer,
        hub_listen -> Nullable<Text>,
        lan_direct -> Bool,
    }
}

diesel::joinable!(peer_names -> peers (peer_id));
diesel::joinable!(peer_subnets -> peers (peer_id));
diesel::joinable!(services -> peers (peer_id));

diesel::allow_tables_to_appear_in_same_query!(
    admin_keys,
    admin_nonces,
    audit_log,
    peer_names,
    peer_subnets,
    peers,
    server_secrets,
    services,
    settings,
);
