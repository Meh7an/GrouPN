//! The services registry's reachability: a TCP probe of every announced TCP service.

use std::{net::SocketAddrV4, num::NonZeroU16, thread, time::Duration};

use diesel::SqliteConnection;
use shared::{PeerName, Protocol, Reachability, Timestamp};

use crate::{db::repo, error::Error, host::Host};

/// How long a probe waits for the TCP handshake.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Probes every TCP service of every active peer at its overlay address, all at once, and
/// records each result as of `now`. UDP services cannot be probed this way and keep their
/// state. Returns how many services were probed.
///
/// # Errors
/// [`Error::Db`].
pub fn probe_services(
    conn: &mut SqliteConnection,
    host: &impl Host,
    now: Timestamp,
) -> Result<usize, Error> {
    let overlay = repo::load_overlay(conn)?;
    let peers = repo::active_peers(conn)?;
    let targets: Vec<(PeerName, NonZeroU16, SocketAddrV4)> = repo::services(conn)?
        .into_iter()
        .filter(|stored| stored.service.spec.protocol == Protocol::Tcp)
        .filter_map(|stored| {
            let address = peers
                .iter()
                .find(|peer| peer.peer.name() == &stored.peer)?
                .peer
                .address(overlay);
            let port = stored.service.spec.port;
            Some((stored.peer, port, SocketAddrV4::new(address, port.get())))
        })
        .collect();
    let results: Vec<bool> = thread::scope(|scope| {
        let probes: Vec<_> = targets
            .iter()
            .map(|(_, _, address)| scope.spawn(|| host.tcp_reachable(*address, PROBE_TIMEOUT)))
            .collect();
        probes
            .into_iter()
            .map(|probe| probe.join().unwrap_or(false))
            .collect()
    });
    for ((peer, port, _), reachable) in targets.iter().zip(&results) {
        let reachability = if *reachable {
            Reachability::Reachable { checked_at: now }
        } else {
            Reachability::Unreachable { checked_at: now }
        };
        repo::set_reachability(conn, peer, Protocol::Tcp, *port, reachability)?;
    }
    Ok(targets.len())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use shared::{AccessLevel, ServiceSpec, Timestamp};

    use super::*;
    use crate::{
        db::repo::AnnouncedService,
        testing::{NOW, imported},
    };

    fn service(name: &str, protocol: Protocol, port: u16) -> AnnouncedService {
        AnnouncedService {
            spec: ServiceSpec {
                name: name.parse().unwrap(),
                protocol,
                port: NonZeroU16::new(port).unwrap(),
                level: AccessLevel::default(),
            },
            description: None,
        }
    }

    #[test]
    fn test_probe_services_records_tcp_results_and_leaves_udp() {
        let (mut db, hub) = imported("base");
        let hub = hub.with_reachable(SocketAddrV4::new(Ipv4Addr::new(10, 66, 0, 11), 22));
        let desk: PeerName = "desk-01".parse().unwrap();
        let announced = [
            service("ssh", Protocol::Tcp, 22),
            service("web", Protocol::Tcp, 8080),
            service("dns", Protocol::Udp, 53),
        ];
        let earlier = Timestamp::from_unix_seconds(NOW.unix_seconds() - 60);
        repo::replace_services(&mut db.conn, &desk, &announced, earlier).unwrap();

        assert_eq!(probe_services(&mut db.conn, &hub, NOW).unwrap(), 2);
        let states: Vec<Reachability> = repo::services(&mut db.conn)
            .unwrap()
            .into_iter()
            .map(|stored| stored.reachability)
            .collect();
        assert_eq!(
            states,
            [
                Reachability::Reachable { checked_at: NOW },
                Reachability::Unreachable { checked_at: NOW },
                Reachability::NotChecked,
            ]
        );
    }
}
