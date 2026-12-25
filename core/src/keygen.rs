//! Keys and IDs as `sing-box generate` makes them (sing-box 1.14.4 with wgctrl): clamped x25519
//! keypairs for WireGuard and REALITY, UUID v4, an 8-byte short_id, and the CDN path.

use shared::{
    CdnKeys, CdnPath, ClientKeys, Peer, PeerName, RealityPrivateKey, RealityPublicKey, ServerKeys,
    ServerSettings, ServerState, ShortId, VlessUuid, WgPrivateKey, WgPublicKey, device::DeviceKey,
};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::{cert, error::Error};

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(Error::Random)?;
    Ok(bytes)
}

/// Clamps a private key the way wgctrl's `GeneratePrivateKey` and `wg genkey` do.
pub fn clamp_private_key(mut key: [u8; 32]) -> [u8; 32] {
    key[0] &= 248;
    key[31] &= 127;
    key[31] |= 64;
    key
}

/// Derives the x25519 public key of a private key.
pub fn x25519_public_key(private_key: &[u8; 32]) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(*private_key)).to_bytes()
}

fn x25519_keypair() -> Result<([u8; 32], [u8; 32]), Error> {
    let private_key = clamp_private_key(random()?);
    let public_key = x25519_public_key(&private_key);
    Ok((private_key, public_key))
}

/// A new WireGuard keypair (`sing-box generate wg-keypair`).
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn wg_keypair() -> Result<(WgPrivateKey, WgPublicKey), Error> {
    let (private_key, public_key) = x25519_keypair()?;
    Ok((
        WgPrivateKey::from_bytes(private_key),
        WgPublicKey::from_bytes(public_key),
    ))
}

/// A new key for this device to prove itself with on its hubs. Unlike a WireGuard key, no hub
/// ever makes or sees it.
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn device_key() -> Result<DeviceKey, Error> {
    Ok(DeviceKey::from_bytes(random()?))
}

/// A new REALITY keypair (`sing-box generate reality-keypair`).
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn reality_keypair() -> Result<(RealityPrivateKey, RealityPublicKey), Error> {
    let (private_key, public_key) = x25519_keypair()?;
    Ok((
        RealityPrivateKey::from_bytes(private_key),
        RealityPublicKey::from_bytes(public_key),
    ))
}

/// A new random UUID, version 4 (`sing-box generate uuid`).
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn vless_uuid() -> Result<VlessUuid, Error> {
    let mut bytes: [u8; 16] = random()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(VlessUuid::from_bytes(bytes))
}

/// A new REALITY short_id (`sing-box generate rand --hex 8`).
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn short_id() -> Result<ShortId, Error> {
    Ok(ShortId::from_bytes(random()?))
}

/// A new CDN WebSocket path: `/` and 16 hex digits, as gen.py makes it.
///
/// # Errors
/// [`Error::Random`] if the system random source fails.
pub fn cdn_path() -> Result<CdnPath, Error> {
    let bytes: [u8; 8] = random()?;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("/{hex}").parse()?)
}

fn client_keys(name: PeerName) -> Result<ClientKeys, Error> {
    let (wg_private_key, wg_public_key) = wg_keypair()?;
    Ok(ClientKeys {
        name,
        vless_uuid: vless_uuid()?,
        wg_private_key,
        wg_public_key,
    })
}

fn server_keys() -> Result<ServerKeys, Error> {
    let (reality_private_key, reality_public_key) = reality_keypair()?;
    let short_id = short_id()?;
    let (wg_private_key, wg_public_key) = wg_keypair()?;
    Ok(ServerKeys {
        reality_private_key,
        reality_public_key,
        short_id,
        wg_private_key,
        wg_public_key,
        cdn: None,
    })
}

/// Adds every missing key, as gen.py does on each run: the server's keys when there is no
/// state, keys for each new peer in order, and a new CDN key and certificate when the CDN
/// domain changed. Existing keys are never replaced, and the CDN path is made only once.
///
/// # Errors
/// [`Error::Random`], [`Error::Certificate`] or [`Error::State`] if a key cannot be made or
/// added.
pub fn ensure_keys(
    state: Option<ServerState>,
    settings: &ServerSettings,
    peers: &[Peer],
) -> Result<ServerState, Error> {
    let mut state = match state {
        Some(state) => state,
        None => ServerState::new(server_keys()?),
    };
    for peer in peers {
        if state.client(peer.name()).is_none() {
            state.add_client(client_keys(peer.name().clone())?)?;
        }
    }
    if let Some(cdn) = &settings.cdn {
        let current = state.server.cdn.as_ref();
        if current.is_none_or(|keys| keys.domain != cdn.domain) {
            let path = match current {
                Some(keys) => keys.path.clone(),
                None => cdn_path()?,
            };
            let (private_key, certificate) = cert::cdn_certificate(&cdn.domain)?;
            state.server.cdn = Some(CdnKeys {
                domain: cdn.domain.clone(),
                private_key,
                certificate,
                path,
            });
        }
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7748 section 6.1: Alice's private key and public key.
    const RFC7748_PRIVATE: &str =
        "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
    const RFC7748_PUBLIC: &str = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";

    fn from_hex(text: &str) -> [u8; 32] {
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
        }
        bytes
    }

    #[test]
    fn test_x25519_public_key_matches_rfc7748_vector() {
        assert_eq!(
            x25519_public_key(&from_hex(RFC7748_PRIVATE)),
            from_hex(RFC7748_PUBLIC)
        );
    }

    #[test]
    fn test_clamp_private_key_sets_wgctrl_bits() {
        let clamped = clamp_private_key([0xff; 32]);

        assert_eq!(clamped[0], 0xf8);
        assert_eq!(clamped[31], 0x7f);
        assert_eq!(clamp_private_key([0; 32])[31], 0x40);
        assert_eq!(&clamped[1..31], &[0xff; 30]);
    }

    #[test]
    fn test_wg_keypair_public_key_derives_from_private_key() {
        let (private_key, public_key) = wg_keypair().unwrap();
        let bytes = private_key.expose_bytes();

        assert_eq!(*bytes, clamp_private_key(*bytes));
        assert_eq!(public_key.as_bytes(), &x25519_public_key(bytes));
    }

    #[test]
    fn test_wg_keypair_round_trips_through_its_text() {
        let (private_key, public_key) = wg_keypair().unwrap();
        let text = private_key.expose_text();

        assert_eq!(text.len(), 44);
        assert!(text.ends_with('='));
        assert_eq!(text.parse::<WgPrivateKey>().unwrap(), private_key);
        assert_eq!(
            public_key.to_text().parse::<WgPublicKey>().unwrap(),
            public_key
        );
    }

    #[test]
    fn test_reality_keypair_round_trips_through_sing_box_encoding() {
        let (private_key, public_key) = reality_keypair().unwrap();
        let text = private_key.expose_text();

        assert_eq!(text.len(), 43);
        assert!(!text.contains(['=', '+', '/']));
        assert_eq!(text.parse::<RealityPrivateKey>().unwrap(), private_key);
        assert_eq!(
            public_key.as_bytes(),
            &x25519_public_key(private_key.expose_bytes())
        );
        assert_eq!(
            public_key.to_text().parse::<RealityPublicKey>().unwrap(),
            public_key
        );
    }

    #[test]
    fn test_vless_uuid_is_version_4_lowercase() {
        let uuid = vless_uuid().unwrap();
        let text = uuid.expose_text();

        assert_eq!(text.len(), 36);
        assert_eq!(&text[14..15], "4");
        assert!(matches!(&text[19..20], "8" | "9" | "a" | "b"));
        assert_eq!(*text, text.to_ascii_lowercase());
        assert_eq!(text.parse::<VlessUuid>().unwrap(), uuid);
    }

    #[test]
    fn test_short_id_and_cdn_path_are_16_hex_digits() {
        let short_id = short_id().unwrap();
        let path = cdn_path().unwrap();

        assert_eq!(short_id.expose_text().len(), 16);
        assert_eq!(path.as_str().len(), 17);
        assert!(
            path.as_str()[1..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    #[test]
    fn test_ensure_keys_keeps_existing_keys_and_adds_new_peers() {
        let settings: ServerSettings = serde_json::from_str(
            r#"{"server_address":"203.0.113.10","reality_sni":"www.example.com",
                "node_mtu":60000,"app_mtu":9000,"cdn":null}"#,
        )
        .unwrap();
        let peer = |text: &str| serde_json::from_str::<Peer>(text).unwrap();
        let first = [peer(r#"{"name":"desk-01","kind":"node","host":11}"#)];
        let state = ensure_keys(None, &settings, &first).unwrap();

        let both = [
            first[0].clone(),
            peer(r#"{"name":"phone-03","kind":"app","host":13}"#),
        ];
        let grown = ensure_keys(Some(state.clone()), &settings, &both).unwrap();

        assert_eq!(grown.server, state.server);
        assert_eq!(grown.clients()[0], state.clients()[0]);
        assert_eq!(grown.clients()[1].name.as_str(), "phone-03");
        assert!(grown.server.cdn.is_none());
    }
}
