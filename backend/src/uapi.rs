//! wireguard-go's configuration protocol (WireGuard's cross-platform UAPI): the `set` request for
//! a link, and the hub's counters from a `get` reply.

use std::fmt::Write;

use shared::{Timestamp, tunnel::LinkSpec};

/// The request that gives the device its key and its peers, the hub at its slot's wgframe port
/// on a hub's link. It holds the private key, so the caller drops it as soon as it is sent.
pub fn set_request(link: &LinkSpec) -> String {
    let mut request = String::from("set=1\n");
    line(
        &mut request,
        "private_key",
        hex(link.private_key.expose_bytes()),
    );
    line(&mut request, "replace_peers", "true");
    for peer in &link.peers {
        line(&mut request, "public_key", hex(peer.public_key.as_bytes()));
        line(&mut request, "endpoint", peer.endpoint);
        if let Some(seconds) = peer.keepalive_secs {
            line(&mut request, "persistent_keepalive_interval", seconds);
        }
        line(&mut request, "replace_allowed_ips", "true");
        for network in &peer.allowed {
            line(&mut request, "allowed_ip", network);
        }
    }
    request.push('\n');
    request
}

/// The request for the device's state.
pub const GET_REQUEST: &str = "get=1\n\n";

fn line(request: &mut String, key: &str, value: impl std::fmt::Display) {
    // Writing into a String cannot fail.
    let _ = writeln!(request, "{key}={value}");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// A reply ends with its first empty line.
pub fn is_complete(reply: &str) -> bool {
    reply == "\n" || reply.ends_with("\n\n")
}

/// The `errno` a reply ends with; `None` when it has none.
pub fn errno(reply: &str) -> Option<i64> {
    reply
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("errno="))
        .and_then(|value| value.parse().ok())
}

/// Whether a `get` reply shows `link`'s key and its first peer at that peer's endpoint, as
/// [`set_request`] sets them.
pub fn set_for(link: &LinkSpec, reply: &str) -> bool {
    let Some(first) = link.first_peer() else {
        return false;
    };
    let key = format!("private_key={}", hex(link.private_key.expose_bytes()));
    let hub = format!("public_key={}", hex(first.public_key.as_bytes()));
    let endpoint = format!("endpoint={}", first.endpoint);
    let mut lines = reply.lines();
    let has_key = reply.lines().any(|line| line == key);
    let peer_at_frame = lines.by_ref().any(|line| line == hub)
        && lines
            .take_while(|line| !line.starts_with("public_key="))
            .any(|line| line == endpoint);
    has_key && peer_at_frame
}

/// The first peer's counters from a `get` reply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeerCounters {
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// Reads the first peer's counters; the lines of a second peer, if any, are ignored.
pub fn peer_counters(reply: &str) -> PeerCounters {
    let mut counters = PeerCounters::default();
    let mut peers = 0;
    for (key, value) in reply.lines().filter_map(|line| line.split_once('=')) {
        if key == "public_key" {
            peers += 1;
        }
        if peers != 1 {
            continue;
        }
        match key {
            "last_handshake_time_sec" => {
                counters.latest_handshake = value
                    .parse()
                    .ok()
                    .filter(|seconds| *seconds != 0)
                    .map(Timestamp::from_unix_seconds);
            }
            "rx_bytes" => counters.received_bytes = value.parse().unwrap_or(0),
            "tx_bytes" => counters.sent_bytes = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    counters
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId,
        VlessUuid, WgPrivateKey, WgPublicKey, tunnel::Slot,
    };

    use super::*;

    fn link() -> LinkSpec {
        LinkSpec::hub(&profile(), Slot::FIRST)
    }

    fn profile() -> ClientProfile {
        ClientProfile {
            peer: Peer::new(
                "mac".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(5).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([0xab; 32]),
            vless_uuid: VlessUuid::from_bytes([1; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(203, 0, 113, 10),
                reality_sni: "example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: ShortId::from_bytes([2; 8]),
                wg_public_key: WgPublicKey::from_bytes([0x09; 32]),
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
    fn test_set_request_has_the_hub_at_wgframes_port() {
        let request = set_request(&link());
        let expected = format!(
            "set=1\nprivate_key={}\nreplace_peers=true\npublic_key={}\n\
             endpoint=127.0.0.1:51821\npersistent_keepalive_interval=25\n\
             replace_allowed_ips=true\nallowed_ip=10.66.0.0/24\nallowed_ip=192.168.40.0/24\n\n",
            "ab".repeat(32),
            "09".repeat(32),
        );
        assert_eq!(request, expected);
        assert!(is_complete(&request));
    }

    #[test]
    fn test_errno_is_read_from_the_end() {
        assert_eq!(errno("errno=0\n\n"), Some(0));
        assert_eq!(errno("private_key=ab\nerrno=-22\n\n"), Some(-22));
        assert_eq!(errno("listen_port=1\n"), None);
        assert!(!is_complete("errno=0\n"));
        assert!(is_complete(GET_REQUEST));
    }

    #[test]
    fn test_peer_counters_come_from_the_first_peer() {
        let reply = "private_key=ab\nlisten_port=50000\npublic_key=09\n\
                     endpoint=127.0.0.1:51821\nlast_handshake_time_sec=1796390000\n\
                     last_handshake_time_nsec=5\nrx_bytes=148\ntx_bytes=2960\n\
                     public_key=0a\nrx_bytes=7\nerrno=0\n\n";
        assert_eq!(
            peer_counters(reply),
            PeerCounters {
                latest_handshake: Some(Timestamp::from_unix_seconds(1_796_390_000)),
                received_bytes: 148,
                sent_bytes: 2960,
            }
        );
    }

    #[test]
    fn test_set_for_needs_the_key_and_the_hub_at_wgframes_port() {
        let key = "ab".repeat(32);
        let hub = "09".repeat(32);
        let reply = format!(
            "private_key={key}\nlisten_port=50000\npublic_key={hub}\n\
             endpoint=127.0.0.1:51821\nrx_bytes=148\nerrno=0\n\n"
        );
        assert!(set_for(&link(), &reply));

        let elsewhere = reply.replace("51821", "51999");
        assert!(!set_for(&link(), &elsewhere));
        let other_key = reply.replace(&key, &"cd".repeat(32));
        assert!(!set_for(&link(), &other_key));
        let other_peer = format!(
            "private_key={key}\npublic_key={hub}\npublic_key=0a\n\
             endpoint=127.0.0.1:51821\nerrno=0\n\n"
        );
        assert!(!set_for(&link(), &other_peer));
        let second_slot = LinkSpec::hub(&profile(), Slot::new(1).unwrap());
        assert!(!set_for(&second_slot, &reply));
        assert!(set_for(&second_slot, &reply.replace("51821", "51822")));
    }

    #[test]
    fn test_peer_counters_without_a_handshake_have_none() {
        let reply = "public_key=09\nlast_handshake_time_sec=0\nrx_bytes=0\ntx_bytes=148\n\n";
        let counters = peer_counters(reply);
        assert_eq!(counters.latest_handshake, None);
        assert_eq!(counters.sent_bytes, 148);
    }
}
