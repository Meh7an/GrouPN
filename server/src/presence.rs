//! Presence of nodes and phones alike, from the hub's latest WireGuard handshakes.

use diesel::SqliteConnection;
use shared::{PeerStatus, Presence, Timestamp, WgPublicKey};

use crate::{
    db::repo::{self, StoredPeer},
    error::Error,
    host::{Host, HostError},
    link::Link,
};

const COMMAND: &str = "wg show latest-handshakes";

/// One peer's latest handshake at the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    pub public_key: WgPublicKey,
    /// `None` when the peer never completed one (`wg` prints 0).
    pub latest: Option<Timestamp>,
}

/// Reads `wg show wg0 latest-handshakes`: one `<public key>\t<unix seconds>` line per peer.
///
/// # Errors
/// [`HostError::Output`] naming the first line that is not in that form.
pub fn parse_handshakes(text: &str) -> Result<Vec<Handshake>, HostError> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            parse_line(line).ok_or(HostError::Output {
                command: COMMAND,
                line: index + 1,
            })
        })
        .collect()
}

fn parse_line(line: &str) -> Option<Handshake> {
    let (key, seconds) = line.split_once('\t')?;
    let seconds: i64 = seconds.trim().parse().ok()?;
    Some(Handshake {
        public_key: key.parse().ok()?,
        latest: (seconds > 0).then(|| Timestamp::from_unix_seconds(seconds)),
    })
}

/// Each peer with its presence as of `now`: online while its latest handshake is under
/// [`shared::ONLINE_WINDOW_SECONDS`] old. A peer `wg` does not list is offline, never seen.
pub fn presence(peers: &[StoredPeer], handshakes: &[Handshake], now: Timestamp) -> Vec<PeerStatus> {
    peers
        .iter()
        .map(|stored| {
            let latest = handshakes
                .iter()
                .find(|handshake| handshake.public_key == stored.keys.wg_public_key)
                .and_then(|handshake| handshake.latest);
            PeerStatus {
                peer: stored.peer.clone(),
                presence: Presence::from_handshake(latest, now),
            }
        })
        .collect()
}

/// Every active peer with its presence, read from the hub now.
///
/// # Errors
/// [`Error::Db`] or [`Error::Host`].
pub fn peer_statuses(
    conn: &mut SqliteConnection,
    host: &impl Host,
    now: Timestamp,
) -> Result<Vec<PeerStatus>, Error> {
    let link = Link::read(conn, host)?;
    let peers = repo::active_peers(conn)?;
    let handshakes = parse_handshakes(&host.wg_latest_handshakes(&link)?)?;
    Ok(presence(&peers, &handshakes, now))
}

#[cfg(test)]
mod tests {
    use shared::{DeviceKind, HostNumber, Peer, VlessUuid};

    use super::*;
    use crate::db::repo::PeerKeys;

    const NOW: Timestamp = Timestamp::from_unix_seconds(1_764_500_000);

    fn key(seed: u8) -> WgPublicKey {
        WgPublicKey::from_bytes([seed; 32])
    }

    fn stored(name: &str, kind: DeviceKind, number: u8, seed: u8) -> StoredPeer {
        let host = HostNumber::new(number).unwrap();
        StoredPeer {
            peer: Peer::new(name.parse().unwrap(), kind, host, Vec::new()).unwrap(),
            keys: PeerKeys {
                vless_uuid: VlessUuid::from_bytes([seed; 16]),
                wg_private_key: None,
                wg_public_key: key(seed),
            },
            created_at: Timestamp::from_unix_seconds(0),
            revoked_at: None,
        }
    }

    fn line(seed: u8, seconds: i64) -> String {
        format!("{}\t{seconds}\n", key(seed))
    }

    #[test]
    fn test_parse_handshakes_reads_keys_and_never_as_none() {
        let text = line(1, 1_764_499_900) + &line(2, 0);
        let handshakes = parse_handshakes(&text).unwrap();
        assert_eq!(
            handshakes,
            [
                Handshake {
                    public_key: key(1),
                    latest: Some(Timestamp::from_unix_seconds(1_764_499_900)),
                },
                Handshake {
                    public_key: key(2),
                    latest: None,
                },
            ]
        );
        assert_eq!(parse_handshakes("").unwrap(), []);
    }

    #[test]
    fn test_parse_handshakes_names_the_bad_line() {
        for bad in [
            "not-a-key\t5\n",
            "only-one-field\n",
            &format!("{}\tsoon\n", key(1)),
        ] {
            let text = line(1, 5) + bad;
            assert!(matches!(
                parse_handshakes(&text),
                Err(HostError::Output { line: 2, .. })
            ));
        }
    }

    #[test]
    fn test_peer_statuses_reads_the_hub_for_every_active_peer() {
        let (mut db, hub) = crate::testing::imported("base");
        let peers = repo::active_peers(&mut db.conn).unwrap();
        let phone = &peers[2].keys.wg_public_key;
        let hub = hub.with_handshakes(&format!("{phone}\t{}\n", NOW.unix_seconds() - 30));
        let statuses = peer_statuses(&mut db.conn, &hub, NOW).unwrap();
        assert_eq!(statuses.len(), 4);
        assert_eq!(statuses[2].peer.name().as_str(), "phone-03");
        assert!(matches!(statuses[2].presence, Presence::Online { .. }));
        assert!(matches!(
            statuses[0].presence,
            Presence::Offline { last_seen: None }
        ));
    }

    #[test]
    fn test_presence_covers_nodes_and_phones_by_key() {
        let peers = [
            stored("desk-01", DeviceKind::Node, 11, 1),
            stored("phone-03", DeviceKind::App, 13, 2),
            stored("lab-05", DeviceKind::Node, 20, 3),
            stored("tablet-04", DeviceKind::App, 14, 4),
        ];
        let recent = Timestamp::from_unix_seconds(NOW.unix_seconds() - 179);
        let stale = Timestamp::from_unix_seconds(NOW.unix_seconds() - 180);
        let handshakes = [
            Handshake {
                public_key: key(2),
                latest: Some(recent),
            },
            Handshake {
                public_key: key(1),
                latest: Some(stale),
            },
            Handshake {
                public_key: key(3),
                latest: None,
            },
        ];
        let presence: Vec<Presence> = presence(&peers, &handshakes, NOW)
            .into_iter()
            .map(|status| status.presence)
            .collect();
        assert_eq!(
            presence,
            [
                Presence::Offline {
                    last_seen: Some(stale)
                },
                Presence::Online {
                    last_handshake: recent
                },
                Presence::Offline { last_seen: None },
                Presence::Offline { last_seen: None },
            ]
        );
    }
}
