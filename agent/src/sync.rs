//! Keeping this device current with the server companion (M3.4). While the agent is connected
//! through its own tunnel, a round every [`SYNC_EVERY`] reads the exits, the peers and the
//! services: the profile follows the exits and the routes they imply, and this device's
//! services are announced again whenever the server's copy differs. A failed round is retried
//! sooner, backing off from [`RETRY_FIRST`] to [`RETRY_MAX`]. This is the selected hub's; of the
//! other connected hubs the routes are kept current.

use std::time::Duration;

use shared::{
    AgentStatus, ClientProfile, ConnectionState, LocalService, Peer, PeerName, PeerStatus,
    ProfileId, ServiceSpec,
    api::{Exits, ServiceList},
};
use tracing::{info, warn};

use crate::{companion::CompanionError, rpc::AgentService};

/// How often a round runs while it succeeds.
pub const SYNC_EVERY: Duration = Duration::from_secs(60);
/// The wait after the first failed round; it doubles after each further one.
pub const RETRY_FIRST: Duration = Duration::from_secs(5);
/// The longest wait between failed rounds.
pub const RETRY_MAX: Duration = Duration::from_secs(300);

/// The wait before the next round.
#[derive(Debug, Default)]
struct Backoff {
    failures: u32,
}

impl Backoff {
    fn after(&mut self, succeeded: bool) -> Duration {
        if succeeded {
            self.failures = 0;
            return SYNC_EVERY;
        }
        let doublings = self.failures.min(16);
        self.failures = self.failures.saturating_add(1);
        RETRY_FIRST
            .saturating_mul(2_u32.saturating_pow(doublings))
            .min(RETRY_MAX)
    }
}

/// Whether the agent reaches the companion through its own tunnel now: connected, in a profile
/// that carries the overlay.
pub(crate) fn on_overlay(connection: ConnectionState) -> bool {
    matches!(
        connection,
        ConnectionState::Connected { selection, .. } if selection.profile.uses_overlay()
    )
}

/// Whether the sync can reach the server now: on the overlay, or with services kept, which
/// keep WireGuard up while off or in the internet profile with no route of its own. The router
/// then also pins the companion's address and port (`pins::plan_pins`), and that pin exists
/// exactly while some service is kept, so the two conditions are one.
pub(crate) fn reaches_server(status: &AgentStatus) -> bool {
    on_overlay(status.connection) || status.services_kept > 0
}

/// Runs rounds while the agent reaches the server, until the agent stops. A round runs at once
/// on reaching it and whenever `service` is woken. Keeping services while off is also what
/// lets a peer's withdrawal of one reach this device.
pub(crate) async fn run(service: AgentService) {
    let mut status = service.status();
    let mut backoff = Backoff::default();
    let mut failing: Option<String> = None;
    loop {
        if status.wait_for(reaches_server).await.is_err() {
            return;
        }
        let outcome = service.sync_round().await;
        report(&mut failing, &outcome);
        let wait = backoff.after(outcome.is_ok());
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = service.woken() => {}
            left = status.wait_for(|status| !reaches_server(status)) => {
                if left.is_err() {
                    return;
                }
                backoff = Backoff::default();
            }
        }
    }
}

/// Keeps the routes of the connected hubs that are not the selected one current, until the agent
/// stops: at once on reaching one, then every [`SYNC_EVERY`]. The selected hub's come with
/// [`run`]'s rounds.
pub(crate) async fn run_others(service: AgentService) {
    let mut status = service.status();
    loop {
        let reached = others_reached(&status.borrow_and_update());
        if !reached.is_empty() {
            service.refresh_others().await;
        }
        let changed = status.wait_for(|status| others_reached(status) != reached);
        tokio::select! {
            changed = changed => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(SYNC_EVERY), if !reached.is_empty() => {}
        }
    }
}

/// The hubs that are not the selected one and can be reached now.
fn others_reached(status: &AgentStatus) -> Vec<ProfileId> {
    status
        .profiles
        .iter()
        .filter(|hub| !hub.selected)
        .filter(|hub| matches!(hub.connection, ConnectionState::Connected { .. }))
        .map(|hub| hub.id)
        .collect()
}

/// Logs a round's failure when it differs from the previous one, and the recovery.
fn report(failing: &mut Option<String>, outcome: &Result<(), CompanionError>) {
    match outcome {
        Ok(()) => {
            if failing.take().is_some() {
                info!("the server answers again");
            }
        }
        Err(error) => {
            let text = error.to_string();
            if failing.as_ref() != Some(&text) {
                match error {
                    CompanionError::Refused(shared::api::ApiError::NotAPeer) => warn!(
                        "the server does not know this device's address: it was re-addressed \
                         or revoked there; import a new bundle"
                    ),
                    _ => warn!(%error, "keeping current with the server failed"),
                }
                *failing = Some(text);
            }
        }
    }
}

/// `profile` with the server's exits and the routes its peer list implies. The device's own
/// entry is kept: a move of its own goes through the address change, and an admin's move needs
/// a new bundle.
pub(crate) fn refreshed(
    profile: &ClientProfile,
    exits: Option<&Exits>,
    peers: Option<&[PeerStatus]>,
) -> ClientProfile {
    let mut refreshed = profile.clone();
    if let Some(exits) = exits {
        refreshed.server = exits.reality.clone();
        refreshed.cdn = exits.cdn.clone();
    }
    if let Some(peers) = peers {
        let peers: Vec<Peer> = peers.iter().map(|status| status.peer.clone()).collect();
        refreshed = routed(&refreshed, &peers);
    }
    refreshed
}

/// `profile` with the routes its hub's `peers` imply.
pub(crate) fn routed(profile: &ClientProfile, peers: &[Peer]) -> ClientProfile {
    let routes = overlay_core::overlay_routes(profile.overlay, &profile.peer, peers);
    ClientProfile {
        lan_routes: routes.lan_routes,
        app_hosts: routes.app_hosts,
        ..profile.clone()
    }
}

/// The services of `local` that peers may see.
pub(crate) fn announced(local: &[LocalService]) -> Vec<ServiceSpec> {
    local
        .iter()
        .filter(|local| local.announced)
        .map(|local| local.service.clone())
        .collect()
}

/// Whether the server lists exactly `wanted` for `me`, in any order.
pub(crate) fn listed(wanted: &[ServiceSpec], server: &ServiceList, me: &PeerName) -> bool {
    let mine: Vec<&ServiceSpec> = server
        .services
        .iter()
        .filter(|entry| &entry.peer == me)
        .map(|entry| &entry.service)
        .collect();
    mine.len() == wanted.len() && wanted.iter().all(|spec| mine.contains(&spec))
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use shared::{
        CdnEndpoint, DeviceKind, Presence, Protocol, Reachability, ServiceEntry, Timestamp,
    };

    use super::*;
    use crate::fake::sample_profile;

    fn status(name: &str, kind: DeviceKind, host: u8, subnets: &[&str]) -> PeerStatus {
        PeerStatus {
            peer: Peer::new(
                name.parse().unwrap(),
                kind,
                host.try_into().unwrap(),
                subnets
                    .iter()
                    .map(|subnet| subnet.parse().unwrap())
                    .collect(),
            )
            .unwrap(),
            presence: Presence::Offline { last_seen: None },
        }
    }

    fn spec(name: &str, port: u16) -> ServiceSpec {
        ServiceSpec {
            name: name.parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(port).unwrap(),
            level: Default::default(),
        }
    }

    fn status_with(connection: ConnectionState, services_kept: u32) -> AgentStatus {
        AgentStatus {
            connection,
            selection: None,
            exits: Vec::new(),
            routes: Default::default(),
            rules: Default::default(),
            services_kept,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 0,
            lan_direct: None,
        }
    }

    #[test]
    fn test_the_server_is_reached_on_the_overlay_or_with_services_kept() {
        let selection = |profile| shared::Selection {
            profile,
            exit: shared::Exit::Reality,
        };
        let since = Timestamp::from_unix_seconds(1);
        let connected = |profile| ConnectionState::Connected {
            selection: selection(profile),
            since,
        };

        assert!(reaches_server(&status_with(
            connected(shared::Profile::Lan),
            0
        )));
        assert!(!reaches_server(&status_with(
            connected(shared::Profile::Internet),
            0
        )));
        assert!(reaches_server(&status_with(
            connected(shared::Profile::Internet),
            2
        )));
        assert!(!reaches_server(&status_with(ConnectionState::Off, 0)));
        assert!(reaches_server(&status_with(ConnectionState::Off, 1)));
    }

    #[test]
    fn test_backoff_doubles_to_its_cap_and_resets() {
        let mut backoff = Backoff::default();
        let waits: Vec<u64> = (0..8).map(|_| backoff.after(false).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300]);
        assert_eq!(backoff.after(true), SYNC_EVERY);
        assert_eq!(backoff.after(false), RETRY_FIRST);
    }

    #[test]
    fn test_refreshed_takes_exits_and_routes_but_keeps_its_own_entry() {
        let profile = sample_profile();
        let me = status(profile.peer.name().as_str(), DeviceKind::Node, 99, &[]);
        let peers = [
            status("desk-01", DeviceKind::Node, 21, &["192.168.50.0/24"]),
            me,
            status("phone-01", DeviceKind::App, 30, &[]),
        ];
        let exits = Exits {
            reality: profile.server.clone(),
            cdn: Some(CdnEndpoint {
                domain: "edge.example.net".parse().unwrap(),
                edge: None,
                path: "/0123456789abcdef".parse().unwrap(),
            }),
        };
        assert_ne!(profile.cdn, exits.cdn);
        let refreshed = refreshed(&profile, Some(&exits), Some(&peers));
        assert_eq!(refreshed.peer, profile.peer);
        assert_eq!(refreshed.cdn, exits.cdn);
        let routes: Vec<String> = refreshed
            .lan_routes
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(routes, ["10.66.0.0/24", "192.168.50.0/24"]);
        assert_eq!(refreshed.app_hosts, [30.try_into().unwrap()]);
    }

    #[test]
    fn test_listed_compares_only_this_peers_services_in_any_order() {
        let me: PeerName = "desk-02".parse().unwrap();
        let entry = |peer: &str, service: ServiceSpec| ServiceEntry {
            peer: peer.parse().unwrap(),
            service,
            reachability: Reachability::Reachable {
                checked_at: Timestamp::from_unix_seconds(1_764_800_000),
            },
        };
        let server = ServiceList {
            services: vec![
                entry("desk-02", spec("Files", 445)),
                entry("desk-01", spec("Web", 80)),
                entry("desk-02", spec("Web", 8080)),
            ],
        };
        assert!(listed(
            &[spec("Web", 8080), spec("Files", 445)],
            &server,
            &me
        ));
        assert!(!listed(&[spec("Files", 445)], &server, &me));
        assert!(!listed(&[], &server, &me));
        let local = [
            LocalService {
                service: spec("Files", 445),
                announced: true,
            },
            LocalService {
                service: spec("Web", 8080),
                announced: false,
            },
        ];
        assert_eq!(announced(&local), [spec("Files", 445)]);
    }
}
