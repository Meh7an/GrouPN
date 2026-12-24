//! WireGuardNT's configuration buffer (`wireguard.h`, 1.1): one interface, then each peer (on a
//! hub's link the hub, and the LAN peers while there are any) followed by its allowed IPs. It is
//! written by offset, so it needs no FFI structs and its layout is tested on every OS.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    ops::Range,
};

use shared::{
    Ipv4Network, Timestamp, WgPublicKey,
    tunnel::{LinkSpec, PeerSpec},
};

const INTERFACE_SIZE: usize = 80;
const PEER_SIZE: usize = 136;
const ALLOWED_IP_SIZE: usize = 24;

const INTERFACE_FLAGS: Range<usize> = 0..4;
const INTERFACE_LISTEN_PORT: Range<usize> = 4..6;
const INTERFACE_PRIVATE_KEY: Range<usize> = 6..38;
const INTERFACE_PEERS_COUNT: Range<usize> = 72..76;

const PEER_FLAGS: Range<usize> = 0..4;
const PEER_PUBLIC_KEY: Range<usize> = 8..40;
const PEER_KEEPALIVE: Range<usize> = 72..74;
const PEER_ENDPOINT: Range<usize> = 76..104;
const PEER_SENT: Range<usize> = 104..112;
const PEER_RECEIVED: Range<usize> = 112..120;
const PEER_HANDSHAKE: Range<usize> = 120..128;
const PEER_ALLOWED_IPS_COUNT: Range<usize> = 128..132;

const ALLOWED_IP_ADDRESS: Range<usize> = 0..4;
const ALLOWED_IP_FAMILY: Range<usize> = 16..18;
const ALLOWED_IP_PREFIX_LEN: usize = 18;

const HAS_PRIVATE_KEY: u32 = 2;
const HAS_LISTEN_PORT: u32 = 4;
const REPLACE_PEERS: u32 = 8;
const HAS_PUBLIC_KEY: u32 = 1;
const HAS_KEEPALIVE: u32 = 4;
const HAS_ENDPOINT: u32 = 8;
const REPLACE_ALLOWED_IPS: u32 = 32;
const REMOVE: u32 = 64;
const UPDATE_ONLY: u32 = 128;

const AF_INET: u16 = 2;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;
/// Seconds from 1601, where WireGuardNT counts from, to 1970.
const FILETIME_TO_UNIX_SECS: i64 = 11_644_473_600;

/// A configuration, aligned as the DLL needs. Holds the private key, so it is wiped when dropped
/// and has no `Debug`.
pub struct Config {
    words: Vec<u64>,
}

impl Config {
    /// The configuration of the adapter as `link` says: its key, then each peer at its endpoint
    /// with its allowed IPs.
    pub fn for_link(link: &LinkSpec) -> Self {
        let peers: Vec<_> = link.peers.iter().map(PeerChange::set).collect();
        let mut config = Self::with_peers(&peers);
        let interface = &mut bytes_mut(&mut config.words)[..INTERFACE_SIZE];
        interface[INTERFACE_FLAGS]
            .copy_from_slice(&(HAS_PRIVATE_KEY | REPLACE_PEERS).to_le_bytes());
        interface[INTERFACE_PRIVATE_KEY].copy_from_slice(link.private_key.expose_bytes());
        config
    }

    /// A change of `peers` in their order, and of the port the adapter listens on when one is
    /// given (0 has the driver choose). Every other peer stays as it is.
    pub fn change(listen_port: Option<u16>, peers: &[PeerChange]) -> Self {
        let mut config = Self::with_peers(peers);
        if let Some(port) = listen_port {
            let interface = &mut bytes_mut(&mut config.words)[..INTERFACE_SIZE];
            interface[INTERFACE_FLAGS].copy_from_slice(&HAS_LISTEN_PORT.to_le_bytes());
            interface[INTERFACE_LISTEN_PORT].copy_from_slice(&port.to_le_bytes());
        }
        config
    }

    fn with_peers(peers: &[PeerChange]) -> Self {
        let size = INTERFACE_SIZE
            + peers
                .iter()
                .map(|peer| PEER_SIZE + ALLOWED_IP_SIZE * peer.allowed.len())
                .sum::<usize>();
        let mut words = vec![0u64; size.div_ceil(8)];
        let (interface, mut rest) = bytes_mut(&mut words).split_at_mut(INTERFACE_SIZE);
        let count = u32::try_from(peers.len()).unwrap_or(u32::MAX);
        interface[INTERFACE_PEERS_COUNT].copy_from_slice(&count.to_le_bytes());

        for change in peers {
            let (peer, after) = rest.split_at_mut(PEER_SIZE);
            peer[PEER_FLAGS].copy_from_slice(&change.flags.to_le_bytes());
            peer[PEER_PUBLIC_KEY].copy_from_slice(change.public_key.as_bytes());
            peer[PEER_KEEPALIVE].copy_from_slice(&change.keepalive_secs.to_le_bytes());
            if let Some(address) = change.endpoint {
                peer[PEER_ENDPOINT].copy_from_slice(&endpoint(address));
            }
            let count = u32::try_from(change.allowed.len()).unwrap_or(u32::MAX);
            peer[PEER_ALLOWED_IPS_COUNT].copy_from_slice(&count.to_le_bytes());

            let (allowed, after) = after.split_at_mut(ALLOWED_IP_SIZE * change.allowed.len());
            let (slots, _) = allowed.as_chunks_mut::<ALLOWED_IP_SIZE>();
            for (slot, network) in slots.iter_mut().zip(&change.allowed) {
                write_allowed_ip(slot, network);
            }
            rest = after;
        }
        Self { words }
    }

    /// An empty buffer of `size` bytes, for reading a configuration into.
    pub fn with_size(size: usize) -> Self {
        Self {
            words: vec![0; size.div_ceil(8)],
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast(), self.words.len() * 8) }
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.words.as_mut_ptr().cast()
    }

    /// The buffer's size in bytes; always a whole number of `u64`.
    pub fn len(&self) -> usize {
        self.words.len() * 8
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        for word in &mut self.words {
            // SAFETY: `word` is a valid place to write; a volatile write is not optimized out.
            unsafe { std::ptr::write_volatile(word, 0) };
        }
    }
}

/// One peer as a configuration sets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerChange {
    public_key: WgPublicKey,
    flags: u32,
    endpoint: Option<SocketAddrV4>,
    keepalive_secs: u16,
    allowed: Vec<Ipv4Network>,
}

impl PeerChange {
    /// Makes the peer as `spec` says, or changes it to that and keeps its session.
    pub fn set(spec: &PeerSpec) -> Self {
        let keepalive = spec.keepalive_secs.map_or(0, |_| HAS_KEEPALIVE);
        Self {
            public_key: spec.public_key,
            flags: HAS_PUBLIC_KEY | HAS_ENDPOINT | REPLACE_ALLOWED_IPS | keepalive,
            endpoint: Some(spec.endpoint),
            keepalive_secs: spec.keepalive_secs.unwrap_or_default(),
            allowed: spec.allowed.clone(),
        }
    }

    /// Removes the peer with `public_key`; an unknown one is no error.
    pub fn remove(public_key: WgPublicKey) -> Self {
        Self {
            public_key,
            flags: HAS_PUBLIC_KEY | REMOVE,
            endpoint: None,
            keepalive_secs: 0,
            allowed: Vec::new(),
        }
    }

    /// Gives a peer the adapter has the `allowed` networks in place of those it had, and stops
    /// its keepalive. WireGuard takes them from any other peer that had the same ones.
    pub fn allow(public_key: WgPublicKey, allowed: Vec<Ipv4Network>) -> Self {
        Self {
            public_key,
            flags: HAS_PUBLIC_KEY | HAS_KEEPALIVE | REPLACE_ALLOWED_IPS | UPDATE_ONLY,
            endpoint: None,
            keepalive_secs: 0,
            allowed,
        }
    }
}

/// One peer as a configuration read from the driver has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRow {
    pub public_key: WgPublicKey,
    /// Where the peer was last heard from, or was set to be.
    pub endpoint: Option<SocketAddrV4>,
    pub stats: PeerStats,
}

/// Every peer of a configuration read from the driver, up to where the buffer ends.
pub fn peers(config: &[u8]) -> Vec<PeerRow> {
    let count = u32_at(config, INTERFACE_PEERS_COUNT).unwrap_or(0);
    let mut at = INTERFACE_SIZE;
    let mut rows = Vec::new();
    for _ in 0..count {
        let Some((row, allowed)) = config.get(at..at + PEER_SIZE).and_then(peer_row) else {
            break;
        };
        rows.push(row);
        at += PEER_SIZE + ALLOWED_IP_SIZE * allowed;
    }
    rows
}

/// A peer, and how many allowed IPs follow it.
fn peer_row(peer: &[u8]) -> Option<(PeerRow, usize)> {
    let ticks = u64_at(peer, PEER_HANDSHAKE)?;
    let row = PeerRow {
        public_key: WgPublicKey::from_bytes(peer.get(PEER_PUBLIC_KEY)?.try_into().ok()?),
        endpoint: address(peer.get(PEER_ENDPOINT)?),
        stats: PeerStats {
            latest_handshake: (ticks != 0).then(|| handshake(ticks)),
            received_bytes: u64_at(peer, PEER_RECEIVED)?,
            sent_bytes: u64_at(peer, PEER_SENT)?,
        },
    };
    let allowed = usize::try_from(u32_at(peer, PEER_ALLOWED_IPS_COUNT)?).ok()?;
    Some((row, allowed))
}

/// The port the adapter listens on.
pub fn listen_port(config: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(
        config.get(INTERFACE_LISTEN_PORT)?.try_into().ok()?,
    ))
}

/// A peer's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeerStats {
    /// `None` before the first handshake.
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// Whether a configuration read from the driver has `link`'s key and its first peer at that
/// peer's endpoint, as [`Config::for_link`] sets them. It may have LAN peers besides.
pub fn set_for(link: &LinkSpec, config: &[u8]) -> bool {
    let (Some(interface), Some(first)) = (config.get(..INTERFACE_SIZE), link.first_peer()) else {
        return false;
    };
    let has_key =
        u32_at(interface, INTERFACE_FLAGS).is_some_and(|flags| flags & HAS_PRIVATE_KEY != 0);
    let key = has_key && interface[INTERFACE_PRIVATE_KEY] == link.private_key.expose_bytes()[..];
    key && peers(config)
        .iter()
        .any(|peer| peer.public_key == first.public_key && peer.endpoint == Some(first.endpoint))
}

fn handshake(ticks: u64) -> Timestamp {
    let seconds = i64::try_from(ticks / FILETIME_TICKS_PER_SEC).unwrap_or(i64::MAX);
    Timestamp::from_unix_seconds(seconds.saturating_sub(FILETIME_TO_UNIX_SECS))
}

fn bytes_mut(words: &mut [u64]) -> &mut [u8] {
    // SAFETY: any `u64` is valid as bytes, and `u8` has no alignment.
    unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast(), words.len() * 8) }
}

/// A `SOCKADDR_IN` in a `SOCKADDR_INET`.
fn endpoint(address: SocketAddrV4) -> [u8; 28] {
    let mut sockaddr = [0; 28];
    sockaddr[0..2].copy_from_slice(&AF_INET.to_le_bytes());
    sockaddr[2..4].copy_from_slice(&address.port().to_be_bytes());
    sockaddr[4..8].copy_from_slice(&address.ip().octets());
    sockaddr
}

/// The address in a `SOCKADDR_INET`; `None` for one that is not set or not IPv4.
fn address(sockaddr: &[u8]) -> Option<SocketAddrV4> {
    let (&[family_low, family_high, port_high, port_low], rest) = sockaddr.split_first_chunk()?;
    let ip: [u8; 4] = *rest.first_chunk()?;
    (u16::from_le_bytes([family_low, family_high]) == AF_INET).then(|| {
        SocketAddrV4::new(
            Ipv4Addr::from(ip),
            u16::from_be_bytes([port_high, port_low]),
        )
    })
}

fn write_allowed_ip(slot: &mut [u8], network: &Ipv4Network) {
    slot[ALLOWED_IP_ADDRESS].copy_from_slice(&network.network().octets());
    slot[ALLOWED_IP_FAMILY].copy_from_slice(&AF_INET.to_le_bytes());
    slot[ALLOWED_IP_PREFIX_LEN] = network.prefix_len();
}

fn u32_at(bytes: &[u8], at: Range<usize>) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: Range<usize>) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId,
        VlessUuid, WgPrivateKey, tunnel::Slot,
    };

    use super::*;

    fn link() -> LinkSpec {
        LinkSpec::hub(&profile(), Slot::FIRST)
    }

    fn profile() -> ClientProfile {
        ClientProfile {
            peer: Peer::new(
                "pc".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(5).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([7; 32]),
            vless_uuid: VlessUuid::from_bytes([1; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(203, 0, 113, 10),
                reality_sni: "example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: ShortId::from_bytes([2; 8]),
                wg_public_key: WgPublicKey::from_bytes([9; 32]),
                reality_port: 443,
            },
            cdn: None,
            lan_routes: vec![
                "10.66.0.0/24".parse().unwrap(),
                "192.168.40.0/24".parse().unwrap(),
            ],
            app_hosts: Vec::new(),
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: shared::Overlay::DEFAULT,
        }
    }

    #[test]
    fn test_for_link_has_one_peer_and_its_allowed_ips() {
        let config = Config::for_link(&link());
        let bytes = config.as_bytes();

        assert_eq!(
            bytes.len(),
            INTERFACE_SIZE + PEER_SIZE + 2 * ALLOWED_IP_SIZE
        );
        assert_eq!(u32_at(bytes, INTERFACE_FLAGS), Some(2 | 8));
        assert_eq!(u32_at(bytes, INTERFACE_PEERS_COUNT), Some(1));
        assert_eq!(bytes[INTERFACE_PRIVATE_KEY], [7; 32]);
        let peer = &bytes[INTERFACE_SIZE..];
        assert_eq!(u32_at(peer, PEER_FLAGS), Some(1 | 4 | 8 | 32));
        assert_eq!(peer[PEER_PUBLIC_KEY], [9; 32]);
        assert_eq!(peer[PEER_KEEPALIVE], [25, 0]);
        assert_eq!(peer[PEER_ENDPOINT][4..8], [127, 0, 0, 1]);
        assert_eq!(u32_at(peer, PEER_ALLOWED_IPS_COUNT), Some(2));
        let second = &peer[PEER_SIZE + ALLOWED_IP_SIZE..];
        assert_eq!(second[ALLOWED_IP_ADDRESS], [192, 168, 40, 0]);
        assert_eq!(second[ALLOWED_IP_PREFIX_LEN], 24);
    }

    #[test]
    fn test_for_link_puts_each_peers_allowed_ips_after_it() {
        let mut link = LinkSpec::hub(&profile(), Slot::new(1).unwrap());
        link.peers.push(PeerSpec {
            public_key: WgPublicKey::from_bytes([5; 32]),
            endpoint: SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 9), 51830),
            allowed: vec!["10.66.0.9/32".parse().unwrap()],
            keepalive_secs: None,
        });
        let config = Config::for_link(&link);
        let bytes = config.as_bytes();

        assert_eq!(u32_at(bytes, INTERFACE_PEERS_COUNT), Some(2));
        let hub = &bytes[INTERFACE_SIZE..];
        assert_eq!(hub[PEER_ENDPOINT][2..4], 51822u16.to_be_bytes());
        let lan = &hub[PEER_SIZE + 2 * ALLOWED_IP_SIZE..];
        assert_eq!(lan[PEER_PUBLIC_KEY], [5; 32]);
        assert_eq!(u32_at(lan, PEER_FLAGS), Some(1 | 8 | 32));
        assert_eq!(u32_at(lan, PEER_ALLOWED_IPS_COUNT), Some(1));
        assert_eq!(lan[PEER_SIZE..][ALLOWED_IP_ADDRESS], [10, 66, 0, 9]);
        assert_eq!(lan[PEER_SIZE..][ALLOWED_IP_PREFIX_LEN], 32);
        assert_eq!(
            bytes.len(),
            INTERFACE_SIZE + 2 * PEER_SIZE + 3 * ALLOWED_IP_SIZE
        );
    }

    #[test]
    fn test_set_for_knows_its_own_link_only() {
        let link = link();
        let config = Config::for_link(&link);
        assert!(set_for(&link, config.as_bytes()));

        let mut other = link.clone();
        other.private_key = WgPrivateKey::from_bytes([8; 32]);
        assert!(!set_for(&other, config.as_bytes()));
        let mut other = link.clone();
        other.peers[0].public_key = WgPublicKey::from_bytes([4; 32]);
        assert!(!set_for(&other, config.as_bytes()));
        let other = LinkSpec::hub(&profile(), Slot::new(1).unwrap());
        assert!(!set_for(&other, config.as_bytes()));

        let mut without_key = config.as_bytes().to_vec();
        without_key[INTERFACE_FLAGS].copy_from_slice(&REPLACE_PEERS.to_le_bytes());
        assert!(!set_for(&link, &without_key));
        let mut moved = config.as_bytes().to_vec();
        moved[INTERFACE_SIZE..][PEER_ENDPOINT][2..4].copy_from_slice(&1u16.to_be_bytes());
        assert!(!set_for(&link, &moved));
        assert!(!set_for(&link, &config.as_bytes()[..INTERFACE_SIZE]));
    }

    #[test]
    fn test_with_size_is_aligned_and_at_least_as_long() {
        let mut config = Config::with_size(81);
        assert_eq!(config.len(), 88);
        assert!(config.as_mut_ptr().cast::<u64>().is_aligned());
    }

    /// wireguard.h's offsets are the Windows ABI's: the structs rebuilt with `repr(C, align(8))`.
    #[test]
    fn test_offsets_match_the_header_structs() {
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Addr {
            _bytes: [u32; 4],
        }
        #[repr(C, align(8))]
        struct AllowedIp {
            address: Addr,
            family: u16,
            cidr: u8,
            flags: u32,
        }
        #[repr(C, align(8))]
        struct PeerRow {
            flags: u32,
            reserved: u32,
            public_key: [u8; 32],
            preshared_key: [u8; 32],
            keepalive: u16,
            endpoint: [u32; 7],
            sent: u64,
            received: u64,
            handshake: u64,
            allowed_ips: u32,
        }
        #[repr(C, align(8))]
        struct Interface {
            flags: u32,
            listen_port: u16,
            private_key: [u8; 32],
            public_key: [u8; 32],
            peers: u32,
        }
        use std::mem::{offset_of, size_of};

        assert_eq!(size_of::<Interface>(), INTERFACE_SIZE);
        assert_eq!(size_of::<PeerRow>(), PEER_SIZE);
        assert_eq!(size_of::<AllowedIp>(), ALLOWED_IP_SIZE);
        assert_eq!(
            offset_of!(Interface, private_key),
            INTERFACE_PRIVATE_KEY.start
        );
        assert_eq!(offset_of!(Interface, listen_port), 4);
        assert_eq!(offset_of!(Interface, public_key), 38);
        assert_eq!(offset_of!(Interface, peers), INTERFACE_PEERS_COUNT.start);
        assert_eq!(offset_of!(PeerRow, flags), PEER_FLAGS.start);
        assert_eq!(offset_of!(PeerRow, reserved), 4);
        assert_eq!(offset_of!(PeerRow, public_key), PEER_PUBLIC_KEY.start);
        assert_eq!(offset_of!(PeerRow, preshared_key), 40);
        assert_eq!(offset_of!(PeerRow, keepalive), PEER_KEEPALIVE.start);
        assert_eq!(offset_of!(PeerRow, endpoint), PEER_ENDPOINT.start);
        assert_eq!(offset_of!(PeerRow, sent), PEER_SENT.start);
        assert_eq!(offset_of!(PeerRow, received), PEER_RECEIVED.start);
        assert_eq!(offset_of!(PeerRow, handshake), PEER_HANDSHAKE.start);
        assert_eq!(
            offset_of!(PeerRow, allowed_ips),
            PEER_ALLOWED_IPS_COUNT.start
        );
        assert_eq!(offset_of!(AllowedIp, family), ALLOWED_IP_FAMILY.start);
        assert_eq!(offset_of!(AllowedIp, cidr), ALLOWED_IP_PREFIX_LEN);
        assert_eq!(offset_of!(AllowedIp, flags), 20);
        let _ = size_of::<Addr>();
    }

    fn lan_peer() -> PeerSpec {
        PeerSpec::direct(
            WgPublicKey::from_bytes([5; 32]),
            SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 9), 51830),
            Ipv4Addr::new(10, 66, 0, 9),
        )
    }

    #[test]
    fn test_a_change_sets_the_port_and_leaves_other_peers_and_the_key_alone() {
        let config = Config::change(Some(51830), &[PeerChange::set(&lan_peer())]);
        let bytes = config.as_bytes();

        assert_eq!(u32_at(bytes, INTERFACE_FLAGS), Some(4));
        assert_eq!(listen_port(bytes), Some(51830));
        assert_eq!(bytes[INTERFACE_PRIVATE_KEY], [0; 32]);
        assert_eq!(u32_at(bytes, INTERFACE_PEERS_COUNT), Some(1));
        assert_eq!(
            u32_at(&bytes[INTERFACE_SIZE..], PEER_FLAGS),
            Some(1 | 8 | 32)
        );

        let without_port = Config::change(None, &[]);
        assert_eq!(u32_at(without_port.as_bytes(), INTERFACE_FLAGS), Some(0));
        assert_eq!(without_port.len(), INTERFACE_SIZE);
    }

    #[test]
    fn test_removing_a_peer_and_moving_an_address_touch_nothing_else_of_it() {
        let key = WgPublicKey::from_bytes([5; 32]);
        let changes = [
            PeerChange::remove(key),
            PeerChange::allow(key, lan_peer().allowed),
            PeerChange::allow(key, Vec::new()),
        ];
        let config = Config::change(None, &changes);
        let removed = &config.as_bytes()[INTERFACE_SIZE..];
        assert_eq!(u32_at(removed, PEER_FLAGS), Some(1 | 64));

        let given = &removed[PEER_SIZE..];
        assert_eq!(u32_at(given, PEER_FLAGS), Some(1 | 4 | 32 | 128));
        assert_eq!(given[PEER_ENDPOINT], [0; 28]);
        assert_eq!(u32_at(given, PEER_ALLOWED_IPS_COUNT), Some(1));
        assert_eq!(given[PEER_SIZE..][ALLOWED_IP_ADDRESS], [10, 66, 0, 9]);

        let taken = &given[PEER_SIZE + ALLOWED_IP_SIZE..];
        assert_eq!(u32_at(taken, PEER_FLAGS), Some(1 | 4 | 32 | 128));
        assert_eq!(u32_at(taken, PEER_ALLOWED_IPS_COUNT), Some(0));
    }

    #[test]
    fn test_peers_reads_each_peers_key_endpoint_counters_and_handshake() {
        let mut link = link();
        link.peers.push(lan_peer());
        let mut config = Config::for_link(&link).as_bytes().to_vec();
        let lan = INTERFACE_SIZE + PEER_SIZE + 2 * ALLOWED_IP_SIZE;
        config[lan..][PEER_SENT].copy_from_slice(&11u64.to_le_bytes());
        config[lan..][PEER_RECEIVED].copy_from_slice(&22u64.to_le_bytes());
        // 1970-01-01 00:00:05 UTC in FILETIME.
        let ticks = (11_644_473_600u64 + 5) * FILETIME_TICKS_PER_SEC;
        config[lan..][PEER_HANDSHAKE].copy_from_slice(&ticks.to_le_bytes());

        let rows = peers(&config);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].public_key, link.peers[0].public_key);
        assert_eq!(rows[0].stats, PeerStats::default());
        assert_eq!(
            rows[1],
            PeerRow {
                public_key: lan_peer().public_key,
                endpoint: Some(lan_peer().endpoint),
                stats: PeerStats {
                    latest_handshake: Some(Timestamp::from_unix_seconds(5)),
                    received_bytes: 22,
                    sent_bytes: 11,
                },
            }
        );
    }

    #[test]
    fn test_peers_handles_no_peer_no_endpoint_and_short_buffers() {
        let mut config = vec![0; INTERFACE_SIZE + PEER_SIZE];
        assert!(peers(&config).is_empty());
        config[INTERFACE_PEERS_COUNT].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(peers(&config)[0].endpoint, None);
        assert!(peers(&config[..INTERFACE_SIZE]).is_empty());
        assert!(peers(&[]).is_empty());
        assert_eq!(listen_port(&[]), None);
    }

    #[test]
    fn test_set_for_finds_the_hub_beside_lan_peers() {
        let hub = link();
        let mut both = hub.clone();
        both.peers.insert(0, lan_peer());
        assert!(set_for(&hub, Config::for_link(&both).as_bytes()));
        both.peers.pop();
        assert!(!set_for(&hub, Config::for_link(&both).as_bytes()));
    }

    #[test]
    fn test_endpoint_is_a_sockaddr_in() {
        let bytes = endpoint(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 51821));
        assert_eq!(bytes[..8], [2, 0, 0xca, 0x6d, 127, 0, 0, 1]);
        assert_eq!(bytes[8..], [0; 20]);
    }

    #[test]
    fn test_allowed_ip_holds_the_network() {
        let network: Ipv4Network = "192.168.40.0/24".parse().unwrap();
        let mut slot = [0; ALLOWED_IP_SIZE];
        write_allowed_ip(&mut slot, &network);
        assert_eq!(slot[..4], [192, 168, 40, 0]);
        assert_eq!(slot[16..19], [2, 0, 24]);
        assert!(slot[19..].iter().all(|byte| *byte == 0));
    }
}
