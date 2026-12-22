//! WireGuardNT's configuration buffer (`wireguard.h`, 1.1): one interface, then each peer (on a
//! hub's link, the hub alone) followed by its allowed IPs. It is written by offset, so it needs no
//! FFI structs and its layout is tested on every OS.

use std::{net::SocketAddrV4, ops::Range};

use shared::{Ipv4Network, Timestamp, tunnel::LinkSpec};

const INTERFACE_SIZE: usize = 80;
const PEER_SIZE: usize = 136;
const ALLOWED_IP_SIZE: usize = 24;

const INTERFACE_FLAGS: Range<usize> = 0..4;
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
const REPLACE_PEERS: u32 = 8;
const HAS_PUBLIC_KEY: u32 = 1;
const HAS_KEEPALIVE: u32 = 4;
const HAS_ENDPOINT: u32 = 8;
const REPLACE_ALLOWED_IPS: u32 = 32;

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
        let size = INTERFACE_SIZE
            + link
                .peers
                .iter()
                .map(|peer| PEER_SIZE + ALLOWED_IP_SIZE * peer.allowed.len())
                .sum::<usize>();
        let mut words = vec![0u64; size.div_ceil(8)];
        let bytes = bytes_mut(&mut words);

        let (interface, mut rest) = bytes.split_at_mut(INTERFACE_SIZE);
        interface[INTERFACE_FLAGS]
            .copy_from_slice(&(HAS_PRIVATE_KEY | REPLACE_PEERS).to_le_bytes());
        interface[INTERFACE_PRIVATE_KEY].copy_from_slice(link.private_key.expose_bytes());
        let peers = u32::try_from(link.peers.len()).unwrap_or(u32::MAX);
        interface[INTERFACE_PEERS_COUNT].copy_from_slice(&peers.to_le_bytes());

        for spec in &link.peers {
            let (peer, after) = rest.split_at_mut(PEER_SIZE);
            let mut flags = HAS_PUBLIC_KEY | HAS_ENDPOINT | REPLACE_ALLOWED_IPS;
            if let Some(seconds) = spec.keepalive_secs {
                flags |= HAS_KEEPALIVE;
                peer[PEER_KEEPALIVE].copy_from_slice(&seconds.to_le_bytes());
            }
            peer[PEER_FLAGS].copy_from_slice(&flags.to_le_bytes());
            peer[PEER_PUBLIC_KEY].copy_from_slice(spec.public_key.as_bytes());
            peer[PEER_ENDPOINT].copy_from_slice(&endpoint(spec.endpoint));
            let count = u32::try_from(spec.allowed.len()).unwrap_or(u32::MAX);
            peer[PEER_ALLOWED_IPS_COUNT].copy_from_slice(&count.to_le_bytes());

            let (allowed, after) = after.split_at_mut(ALLOWED_IP_SIZE * spec.allowed.len());
            let (slots, _) = allowed.as_chunks_mut::<ALLOWED_IP_SIZE>();
            for (slot, network) in slots.iter_mut().zip(&spec.allowed) {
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

/// What wg0's configuration says about its peer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeerStats {
    /// `None` before the first handshake.
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// Reads the first peer's counters; `None` when the buffer holds no peer.
pub fn peer_stats(config: &[u8]) -> Option<PeerStats> {
    let interface = config.get(..INTERFACE_SIZE)?;
    let peer = config.get(INTERFACE_SIZE..INTERFACE_SIZE + PEER_SIZE)?;
    if u32_at(interface, INTERFACE_PEERS_COUNT)? == 0 {
        return None;
    }
    let ticks = u64_at(peer, PEER_HANDSHAKE)?;
    Some(PeerStats {
        latest_handshake: (ticks != 0).then(|| handshake(ticks)),
        received_bytes: u64_at(peer, PEER_RECEIVED)?,
        sent_bytes: u64_at(peer, PEER_SENT)?,
    })
}

/// Whether a configuration read from the driver has `link`'s key and its first peer at that
/// peer's endpoint, as [`Config::for_link`] sets them.
pub fn set_for(link: &LinkSpec, config: &[u8]) -> bool {
    let (Some(interface), Some(peer), Some(first)) = (
        config.get(..INTERFACE_SIZE),
        config.get(INTERFACE_SIZE..INTERFACE_SIZE + PEER_SIZE),
        link.first_peer(),
    ) else {
        return false;
    };
    let has_key =
        u32_at(interface, INTERFACE_FLAGS).is_some_and(|flags| flags & HAS_PRIVATE_KEY != 0);
    let key = has_key && interface[INTERFACE_PRIVATE_KEY] == link.private_key.expose_bytes()[..];
    let hub = u32_at(interface, INTERFACE_PEERS_COUNT).is_some_and(|count| count > 0)
        && peer[PEER_PUBLIC_KEY] == first.public_key.as_bytes()[..]
        && peer[PEER_ENDPOINT] == endpoint(first.endpoint);
    key && hub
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
    use std::net::Ipv4Addr;

    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId,
        VlessUuid, WgPrivateKey, WgPublicKey,
        tunnel::{PeerSpec, Slot},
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

    #[test]
    fn test_peer_stats_reads_counters_and_handshake() {
        let mut config = vec![0; INTERFACE_SIZE + PEER_SIZE];
        config[INTERFACE_PEERS_COUNT].copy_from_slice(&1u32.to_le_bytes());
        config[INTERFACE_SIZE..][PEER_SENT].copy_from_slice(&11u64.to_le_bytes());
        config[INTERFACE_SIZE..][PEER_RECEIVED].copy_from_slice(&22u64.to_le_bytes());
        // 1970-01-01 00:00:05 UTC in FILETIME.
        let ticks = (11_644_473_600u64 + 5) * FILETIME_TICKS_PER_SEC;
        config[INTERFACE_SIZE..][PEER_HANDSHAKE].copy_from_slice(&ticks.to_le_bytes());

        let stats = peer_stats(&config).unwrap();

        assert_eq!(stats.sent_bytes, 11);
        assert_eq!(stats.received_bytes, 22);
        assert_eq!(
            stats.latest_handshake,
            Some(Timestamp::from_unix_seconds(5))
        );
    }

    #[test]
    fn test_peer_stats_handles_no_handshake_no_peer_and_short_buffers() {
        let mut config = vec![0; INTERFACE_SIZE + PEER_SIZE];
        assert_eq!(peer_stats(&config), None);
        config[INTERFACE_PEERS_COUNT].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(peer_stats(&config).unwrap().latest_handshake, None);
        assert_eq!(peer_stats(&config[..INTERFACE_SIZE]), None);
        assert_eq!(peer_stats(&[]), None);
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
