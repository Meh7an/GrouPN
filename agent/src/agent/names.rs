//! The peers' names as they answer now (v0.3 M5.1): made from what each hub last listed, and
//! from which of the peers a connected link carries traffic to.
//!
//! A hub that is connected reaches all its peers. The selected one in off and in the internet
//! profile reaches only the peers with a service kept there, so only those names answer.

use std::collections::BTreeMap;

use overlay_core::Mode;
use shared::{
    ConnectionState, Presence, ProfileId, ProfileStatus,
    device_list::{DeviceAddress, ProvenPeer},
    peer_names::{NamedHub, NamedPeer, PeerNames},
};
use tokio::time::Instant;
use tracing::warn;

use super::Agent;
use crate::parts::{BackendError, Clock, Router, SystemProbe, Transport, TunnelBackend};

/// How long whether a peer is online counts after its hub said so: two rounds of the sync, and
/// some more.
const PRESENCE_FOR: std::time::Duration = std::time::Duration::from_secs(150);

/// What a hub last listed, this device included.
#[derive(Debug)]
pub(super) struct Listed {
    peers: Vec<ProvenPeer>,
    /// When it did; `None` for a list from before this run.
    at: Option<Instant>,
}

impl Listed {
    pub(super) const fn saved(peers: Vec<ProvenPeer>) -> Self {
        Self { peers, at: None }
    }
}

impl<T, R, W, S, C> Agent<T, R, W, S, C>
where
    T: Transport,
    R: Router<Exit = T::RouterExit>,
    W: TunnelBackend,
    S: SystemProbe,
    C: Clock,
{
    /// Takes what the hubs in `listed` list now; the others' lists stay. The plan follows when
    /// that gives the first name an answer, or takes the last one's.
    pub(super) async fn set_peers(&mut self, listed: BTreeMap<ProfileId, Vec<ProvenPeer>>) {
        let at = Some(Instant::now());
        for (hub, peers) in listed {
            self.state.listed.insert(hub, Listed { peers, at });
        }
        let mode = self.planned_mode();
        if self.names_in(mode).is_active() != self.state.names_planned {
            self.apply_router_logged().await;
        }
    }

    /// The mode the router's plan is made for.
    pub(super) fn planned_mode(&self) -> Mode {
        self.state.switching.unwrap_or_else(|| self.current_mode())
    }

    /// The names of every hub's peers, and of this device, as they answer in `mode`.
    pub(super) fn names_in(&self, mode: Mode) -> PeerNames {
        let hubs: Vec<NamedHub> = self
            .profile_statuses()
            .into_iter()
            .map(|status| self.named_hub(status, mode))
            .collect();
        PeerNames::new(&hubs)
    }

    fn named_hub(&self, status: ProfileStatus, mode: Mode) -> NamedHub {
        let carried = if status.selected {
            matches!(mode, Mode::Lan | Mode::Full)
        } else {
            status.connection != ConnectionState::Off
        };
        let kept = if status.selected {
            self.pins(mode)
        } else {
            Vec::new()
        };
        let listed = self.state.listed.get(&status.id);
        let current = listed
            .and_then(|listed| listed.at)
            .is_some_and(|at| at.elapsed() < PRESENCE_FOR)
            && matches!(status.connection, ConnectionState::Connected { .. });
        let listed = || listed.into_iter().flat_map(|listed| &listed.peers);
        let own = self.own_place(&status).map(|mut peer| {
            if let Some(own) = listed().find(|own| own.place.address == status.address) {
                peer.names.clone_from(&own.names);
            }
            NamedPeer {
                peer,
                reached: carried,
            }
        });
        let peers = listed()
            .filter(|peer| peer.place.address != status.address)
            .map(|peer| {
                let mut peer = peer.clone();
                if !current {
                    peer.place.presence = None;
                }
                let address = peer.place.address;
                NamedPeer {
                    peer,
                    reached: carried || kept.iter().any(|pin| pin.address == address),
                }
            });
        NamedHub {
            name: status.name,
            peers: own.into_iter().chain(peers).collect(),
        }
    }

    /// This device on the hub of `status`, always online to itself.
    fn own_place(&self, status: &ProfileStatus) -> Option<ProvenPeer> {
        let selected = self.state.profile.as_ref();
        let others = self.state.others.iter().map(|hub| &hub.profile);
        let profile = selected
            .into_iter()
            .chain(others)
            .find(|profile| ProfileId::of(profile) == status.id)?;
        Some(ProvenPeer {
            place: DeviceAddress {
                hub: status.id,
                peer: profile.peer.clone(),
                address: status.address,
                presence: Some(Presence::Online {
                    last_handshake: self.parts.clock.now(),
                }),
            },
            device: None,
            names: Vec::new(),
        })
    }

    /// Gives the router and the status the names as they answer in the mode of now, when that
    /// changed.
    pub(super) fn publish_names(&self) {
        let names = if self.state.names_refused {
            PeerNames::default()
        } else {
            self.names_in(self.planned_mode())
        };
        let router = &self.parts.router;
        self.names.send_if_modified(|current| {
            let changed = *current != names;
            if changed {
                router.set_peer_names(names.clone());
                *current = names;
            }
            changed
        });
    }

    /// Notes that the names could not be answered while nothing else needed the TUN: this device
    /// goes on without them, as it did before there were any.
    pub(super) fn names_failed(&mut self, error: &BackendError) {
        if !self.state.names_refused {
            warn!(%error, "the peers' names cannot be answered now; the connection goes on without");
            self.events
                .record(format!("peers cannot be reached by name: {error}"));
        }
        self.state.names_refused = true;
    }
}
