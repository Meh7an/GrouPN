//! The connected profiles that are not the selected one (v0.3 M2.1). Each has an exit of its own
//! (REALITY), wgframe on its slot's port and a WireGuard link of its own, and carries its overlay
//! and published subnets alone: no internet, no rules, no pins until M2.2. The selected profile
//! stays the agent's own state machine; these follow it in the health pass and the probes.
//!
//! A switch of the selected profile hands the links over in place, so the TCP sessions on both
//! overlays stay: the one selected next stops being an other with its link kept, the one selected
//! before becomes an other with its link kept.

use std::net::Ipv4Addr;

use overlay_core::TransportConfig;
use shared::{
    ConnectionState, Exit, HubProfile, ProfileId, ProfileStatus, Selection, Timestamp,
    check_overlay,
    tunnel::{LinkSpec, Slot},
};
use tokio::time::Instant;
use tracing::{info, warn};

use super::{
    Agent, Frame, PROBE_SLOW_AFTER, PROBE_SLOW_EVERY, SelectedHub, available, exit_address,
};
use crate::{
    error::Error,
    parts::{Clock, RoutePolicy, Router, SystemProbe, Transport, TunnelBackend},
};

/// A connected profile that is not the selected one.
#[derive(Debug)]
pub(super) struct Other<T> {
    pub(super) hub: HubProfile,
    pub(super) transport: T,
    config: TransportConfig,
    /// The link as it was brought up: its subnets leave out what other links route.
    link: LinkSpec,
    exit_up: bool,
    /// When the exit was last dialed; `None` before the first dial.
    last_dial: Option<Instant>,
    /// When the exit went down, for slowing the dials.
    down_since: Option<Instant>,
    /// When it last became connected, or went down.
    since: Timestamp,
    frame: Option<Frame>,
    link_up: bool,
    /// Whether the hub is owed a datagram once wgframe's new stream is open.
    nudge_owed: bool,
    /// Whether its stream has been open since it was last dialed, so a stream that stops
    /// opening is a reconnect, not a first connect.
    was_open: bool,
    /// wgframe's count of failed stream opens at the last health pass.
    stream_failures: u32,
}

impl<T: Transport> Other<T> {
    fn connection(&self) -> ConnectionState {
        let selection = self.hub.selection;
        let open = self.stream_open();
        match (self.exit_up, self.link_up && open) {
            (true, true) => ConnectionState::Connected {
                selection,
                since: self.since,
            },
            (true, false) if self.was_open => ConnectionState::Reconnecting {
                selection,
                since: self.since,
                cause: Some(shared::ReconnectCause::Stream),
            },
            (false, _) if self.last_dial.is_some() => ConnectionState::Down {
                selection,
                since: self.since,
            },
            _ => ConnectionState::Connecting { selection },
        }
    }

    fn stream_open(&self) -> bool {
        self.frame
            .as_ref()
            .is_some_and(|frame| frame.status.borrow().open)
    }

    /// Whether wgframe failed to open a stream since the last pass, which asks whether the exit
    /// still answers.
    fn stream_failing(&mut self) -> bool {
        let failures = self
            .frame
            .as_ref()
            .map_or(0, |frame| frame.status.borrow().failures);
        let failing = failures > self.stream_failures && !self.stream_open();
        self.stream_failures = failures;
        failing
    }

    /// The exit the other profiles dial: REALITY, which needs no name looked up first.
    const EXIT: Exit = Exit::Reality;
}

impl<T, R, W, S, C> Agent<T, R, W, S, C>
where
    T: Transport,
    R: Router<Exit = T::RouterExit>,
    W: TunnelBackend,
    S: SystemProbe,
    C: Clock,
{
    /// The link of `slot`, made on first use.
    pub(super) fn tunnel(&mut self, slot: Slot) -> &W {
        let factory = &self.parts.tunnel;
        self.tunnels.entry(slot).or_insert_with(|| factory.at(slot))
    }

    /// Takes the selected profile's name and slot, and the other profiles as they are now:
    /// those connected are brought up, the rest taken down. A profile already up stays up when
    /// nothing it is made of changed.
    pub(super) async fn set_profiles(
        &mut self,
        hub: Option<SelectedHub>,
        others: Vec<HubProfile>,
    ) -> Result<(), Error> {
        if let Some(hub) = hub {
            self.state.hub = Some(hub);
        }
        let wanted: Vec<HubProfile> = others
            .iter()
            .filter(|other| other.connected && Some(other.id()) != self.selected_id())
            .cloned()
            .collect();
        self.state.others = others;
        let stale: Vec<ProfileId> = self
            .others
            .iter()
            .filter(|(id, running)| {
                !wanted
                    .iter()
                    .any(|hub| hub.id() == **id && *hub == running.hub)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.stop_other(id, false).await;
        }
        for hub in wanted {
            if !self.others.contains_key(&hub.id()) {
                self.start_other(hub, false).await;
            }
        }
        self.drop_unadopted_slots().await;
        self.publish_exits();
        self.apply_router_logged().await;
        Ok(())
    }

    /// Makes `to` the selected profile, and `others` the rest. The links of both stay up where
    /// both are connected; the selected profile then connects as the user last left it.
    pub(super) async fn switch(
        &mut self,
        to: HubProfile,
        others: Vec<HubProfile>,
    ) -> Result<(), Error> {
        let incoming = self.stop_other(to.id(), true).await;
        let leaving_slot = self.selected_slot();
        let leaving = self.state.connection != ConnectionState::Off;
        let link_kept =
            leaving && self.state.wireguard_up && self.state.wireguard_routes == RoutePolicy::Full;
        self.frame = None;
        self.state.nudge_owed = false;
        if link_kept {
            self.state.wireguard_up = false;
        } else {
            self.wireguard_down("taking WireGuard down for the profile switch failed")
                .await;
        }
        self.release_exit().await;
        self.state.connection = ConnectionState::Off;
        self.state.reconnect = None;
        self.state.edge = None;
        self.state.known = Default::default();

        let selection = available(&to.profile, to.selection);
        self.state.transport_config = Some(TransportConfig::new(&to.profile));
        self.adapters.set_overlay(to.profile.overlay);
        self.state.hub = Some(SelectedHub {
            name: to.name.clone(),
            slot: to.slot,
        });
        self.state.profile = Some(to.profile.clone());
        self.state.selection = Some(selection);
        if incoming {
            self.state.wireguard_up = true;
            self.state.wireguard_routes = RoutePolicy::Full;
            self.state.overlay_since = Some(self.parts.clock.now());
            self.state.nudge_owed = true;
        }
        info!(profile = %to.name, "the selected profile changed");
        self.events.record(format!("selected profile: {}", to.name));

        self.state.others = others.clone();
        for hub in others {
            let id = hub.id();
            if hub.connected && id != to.id() && !self.others.contains_key(&id) {
                let kept = link_kept && hub.slot == leaving_slot;
                self.start_other(hub, kept).await;
            }
        }
        self.publish_exits();
        if to.connected {
            self.connect(Some(selection)).await
        } else {
            self.sync_off().await
        }
    }

    /// Brings `hub` up as another profile: its own exit, wgframe and link. `link_up` says its
    /// link is up already, as when it was the selected profile a moment ago. A profile that
    /// cannot sit next to the connected ones is not brought up, and the status says why.
    async fn start_other(&mut self, hub: HubProfile, link_up: bool) {
        let id = hub.id();
        self.state.refused.retain(|(refused, _)| *refused != id);
        if let Err(refusal) = self.admit(&hub) {
            warn!(profile = %hub.name, %refusal, "a profile was not connected");
            self.state.refused.push((id, refusal.to_string()));
            return;
        }
        let transport = self.parts.transport.fresh();
        transport.bind_adapter(self.state.bound_adapter);
        let taken = self.routed_subnets();
        let link = LinkSpec::hub(&hub.profile, hub.slot).without_subnets(&taken);
        let config = TransportConfig::new(&hub.profile);
        let now = self.parts.clock.now();
        let frame = Frame::start(
            self.frame_listen(hub.slot),
            self.settings.frame_stall_timeout,
            transport.upstream(),
        );
        info!(profile = %hub.name, slot = %hub.slot, "connecting another profile");
        self.others.insert(
            id,
            Other {
                hub,
                transport,
                config,
                link,
                exit_up: false,
                last_dial: None,
                down_since: None,
                since: now,
                frame: Some(frame),
                link_up,
                nudge_owed: link_up,
                was_open: false,
                stream_failures: 0,
            },
        );
        // Its hub's address leaves the capture before it is dialed.
        self.apply_router_logged().await;
        self.dial_other(id).await;
        if !link_up {
            self.other_link_up(id).await;
        }
        self.publish_exits();
    }

    /// Why `hub` cannot be connected next to the profiles that are.
    fn admit(&self, hub: &HubProfile) -> Result<(), Error> {
        if self.others.len() + 1 >= usize::from(self.settings.max_profiles) {
            return Err(Error::OneProfileOnly);
        }
        let selected = self.selected_hub();
        let connected = selected
            .iter()
            .filter(|_| self.state.connection != ConnectionState::Off)
            .chain(self.others.values().map(|other| &other.hub));
        check_overlay(hub, connected).map_err(Error::from)
    }

    /// Dials the exit of the other profile `id`, and records how it went.
    async fn dial_other(&mut self, id: ProfileId) {
        let Some(other) = self.others.get(&id) else {
            return;
        };
        let (transport, config) = (other.transport.clone(), other.config.clone());
        let outcome = transport.connect(&config, Other::<T>::EXIT).await;
        let now = self.parts.clock.now();
        let Some(other) = self.others.get_mut(&id) else {
            return;
        };
        other.last_dial = Some(Instant::now());
        match outcome {
            Ok(()) => {
                if !other.exit_up {
                    info!(profile = %other.hub.name, "another profile's exit is up");
                    other.since = now;
                }
                other.exit_up = true;
                other.down_since = None;
            }
            Err(failure) => {
                if other.exit_up || other.down_since.is_none() {
                    warn!(profile = %other.hub.name, ?failure, "another profile's exit is down");
                    other.since = now;
                }
                other.exit_up = false;
                other.down_since.get_or_insert_with(Instant::now);
            }
        }
    }

    /// Brings the link of the other profile `id` up, taking over one an earlier run left.
    async fn other_link_up(&mut self, id: ProfileId) {
        let Some(other) = self.others.get(&id) else {
            return;
        };
        let (slot, link, name) = (other.hub.slot, other.link.clone(), other.hub.name.clone());
        let adopt = self.state.adopt_slots.contains(&slot);
        self.state.adopt_slots.retain(|left| *left != slot);
        let tunnel = self.tunnel(slot);
        let kept = adopt
            && tunnel
                .adopt(&link, RoutePolicy::Full)
                .await
                .inspect_err(|error| warn!(%error, "taking over another profile's link failed"))
                .unwrap_or(false);
        let up = kept || {
            match self.tunnel(slot).up(&link, RoutePolicy::Full).await {
                Ok(()) => true,
                Err(error) => {
                    warn!(profile = %name, %error, "another profile's link did not come up");
                    false
                }
            }
        };
        if let Some(other) = self.others.get_mut(&id) {
            other.link_up = up;
            other.nudge_owed = kept;
        }
    }

    /// Takes the other profile `id` down: its wgframe, its exit and, unless `keep_link`, its
    /// link. Returns whether its link was up.
    pub(super) async fn stop_other(&mut self, id: ProfileId, keep_link: bool) -> bool {
        let Some(other) = self.others.remove(&id) else {
            return false;
        };
        drop(other.frame);
        other.transport.disconnect().await;
        if other.link_up
            && !keep_link
            && let Err(error) = self.tunnel(other.hub.slot).down().await
        {
            warn!(profile = %other.hub.name, %error, "taking another profile's link down failed");
        }
        info!(profile = %other.hub.name, "another profile went off");
        other.link_up
    }

    /// The health pass of the other profiles: a link that went is brought up again, a hub owed a
    /// datagram gets it, and, when `dial`, an exit that is down is dialed again (at the probes'
    /// pace).
    pub(super) async fn others_pass(&mut self, dial: bool) {
        let ids: Vec<ProfileId> = self.others.keys().copied().collect();
        for id in ids {
            let failing = self.others.get_mut(&id).is_some_and(|other| {
                if other.stream_open() {
                    other.was_open = true;
                }
                other.stream_failing() && other.exit_up
            });
            if failing {
                info!("another profile's stream does not open; checking its exit");
            }
            if failing || (dial && self.other_dial_due(id)) {
                self.dial_other(id).await;
            }
            let Some(other) = self.others.get(&id) else {
                continue;
            };
            let (slot, overlay, link_up) =
                (other.hub.slot, other.hub.profile.overlay, other.link_up);
            let open = other.stream_open();
            let stats = if link_up {
                self.tunnel(slot).stats().await.ok()
            } else {
                None
            };
            if !link_up || stats.is_some_and(|stats| !stats.up) {
                self.other_link_up(id).await;
                continue;
            }
            let owed = self.others.get(&id).is_some_and(|other| other.nudge_owed);
            if owed && open {
                if let Err(error) = self.tunnel(slot).nudge(overlay).await {
                    warn!(%error, "sending another profile's hub a datagram failed");
                }
                if let Some(other) = self.others.get_mut(&id) {
                    other.nudge_owed = false;
                }
            }
        }
    }

    /// Whether the other profile `id`'s exit is down and due a dial: every probe at first, every
    /// [`PROBE_SLOW_EVERY`] once it has been down for [`PROBE_SLOW_AFTER`].
    fn other_dial_due(&self, id: ProfileId) -> bool {
        let Some(other) = self.others.get(&id) else {
            return false;
        };
        if other.exit_up {
            return false;
        }
        let now = Instant::now();
        let slow = other
            .down_since
            .is_some_and(|since| now.duration_since(since) >= PROBE_SLOW_AFTER);
        !slow
            || other
                .last_dial
                .is_none_or(|at| now.duration_since(at) >= PROBE_SLOW_EVERY)
    }

    /// Whether an other profile's exit is down, so the probes keep ticking.
    pub(super) fn others_probing(&self) -> bool {
        self.others.values().any(|other| !other.exit_up)
    }

    /// After a network change or a wake: every other profile dials its exit again and replaces
    /// its stream.
    pub(super) async fn others_follow_path(&mut self) {
        let ids: Vec<ProfileId> = self.others.keys().copied().collect();
        for id in ids {
            self.dial_other(id).await;
            let listen = self
                .others
                .get(&id)
                .map(|other| self.frame_listen(other.hub.slot));
            let stall = self.settings.frame_stall_timeout;
            if let (Some(other), Some(listen)) = (self.others.get_mut(&id), listen) {
                other.frame = None;
                other.frame = Some(Frame::start(listen, stall, other.transport.upstream()));
                other.nudge_owed = other.link_up;
            }
        }
    }

    /// Keeps every other profile's dials on the adapter with interface `index`, or leaves them to
    /// the OS for `None`.
    pub(super) fn others_bind(&self, index: Option<u32>) {
        for other in self.others.values() {
            other.transport.bind_adapter(index);
        }
    }

    /// Leaves each other profile's link for the next run; returns the slots left up.
    pub(super) async fn others_hand_over(&mut self) -> Vec<Slot> {
        let others = std::mem::take(&mut self.others);
        let mut left = Vec::new();
        for (_, other) in others {
            drop(other.frame);
            other.transport.disconnect().await;
            if !other.link_up {
                continue;
            }
            let slot = other.hub.slot;
            match self.tunnel(slot).hand_over().await {
                Ok(true) => left.push(slot),
                Ok(false) => {}
                Err(error) => warn!(%error, "leaving another profile's link failed"),
            }
        }
        left
    }

    /// Takes every other profile down, links included.
    pub(super) async fn others_down(&mut self) {
        let ids: Vec<ProfileId> = self.others.keys().copied().collect();
        for id in ids {
            self.stop_other(id, false).await;
        }
    }

    /// Takes down the links an earlier run left in slots no profile took over: they would hold
    /// an overlay address with no stream behind it.
    pub(super) async fn drop_unadopted_slots(&mut self) {
        let left = std::mem::take(&mut self.state.adopt_slots);
        let selected = self.selected_slot();
        for slot in left {
            if slot == selected {
                continue;
            }
            if let Err(error) = self.tunnel(slot).down().await {
                warn!(%error, %slot, "removing a link the last run left failed");
            }
        }
    }

    /// The addresses of the other profiles' hubs, which the capture leaves out.
    pub(super) fn other_hub_addresses(&self) -> Vec<Ipv4Addr> {
        self.others
            .values()
            .map(|other| exit_address(&other.hub.profile, Other::<T>::EXIT, None))
            .collect()
    }

    /// The subnets the links that are up route besides their overlays: the selected profile's
    /// first, then the other profiles'.
    fn routed_subnets(&self) -> Vec<shared::Ipv4Network> {
        let selected = self
            .state
            .profile
            .as_ref()
            .filter(|_| self.state.wireguard_up)
            .map(|profile| LinkSpec::hub(profile, self.selected_slot()).subnets)
            .unwrap_or_default();
        selected
            .into_iter()
            .chain(
                self.others
                    .values()
                    .flat_map(|other| other.link.subnets.clone()),
            )
            .collect()
    }

    /// Gives the router each connected profile's exit: the selected profile's through the
    /// agent's own transport, the others' through theirs. With no other profile connected the
    /// router keeps the exit it was made with, which is the agent's own transport, so a device
    /// of one hub drives it as before.
    pub(super) fn publish_exits(&mut self) {
        let Some(selected) = self.selected_id() else {
            return;
        };
        if self.others.is_empty() {
            if std::mem::take(&mut self.state.exits_published) {
                self.parts.router.set_exits(Vec::new());
            }
            return;
        }
        self.state.exits_published = true;
        let exits = std::iter::once((selected, self.parts.transport.router_exit()))
            .chain(
                self.others
                    .iter()
                    .map(|(id, other)| (*id, other.transport.router_exit())),
            )
            .collect();
        self.parts.router.set_exits(exits);
    }

    /// Every hub profile as the status shows it, the selected one first.
    pub(super) fn profile_statuses(&self) -> Vec<ProfileStatus> {
        let refused = |id: ProfileId| {
            self.state
                .refused
                .iter()
                .find(|(refused, _)| *refused == id)
                .map(|(_, why)| why.clone())
        };
        let selected = self.selected_hub().map(|hub| ProfileStatus {
            id: hub.id(),
            name: hub.name.clone(),
            overlay: hub.overlay(),
            address: hub.profile.address(),
            slot: hub.slot,
            selected: true,
            connection: self.state.connection,
            refused: None,
        });
        let others = self.state.others.iter().filter_map(|hub| {
            let id = hub.id();
            if Some(id) == self.selected_id() {
                return None;
            }
            let connection = self
                .others
                .get(&id)
                .map_or(ConnectionState::Off, Other::connection);
            Some(ProfileStatus {
                id,
                name: hub.name.clone(),
                overlay: hub.overlay(),
                address: hub.profile.address(),
                slot: hub.slot,
                selected: false,
                connection,
                refused: refused(id),
            })
        });
        selected.into_iter().chain(others).collect()
    }

    /// The selected profile as a hub profile; `None` without one.
    pub(super) fn selected_hub(&self) -> Option<HubProfile> {
        let profile = self.state.profile.clone()?;
        let hub = self
            .state
            .hub
            .clone()
            .unwrap_or_else(|| SelectedHub::default_for(&profile));
        Some(HubProfile {
            name: hub.name,
            slot: hub.slot,
            connected: self.state.connection != ConnectionState::Off,
            selection: self.state.selection.unwrap_or(Selection {
                profile: shared::Profile::Lan,
                exit: Exit::Reality,
            }),
            profile,
        })
    }

    /// The selected profile's id; `None` without one.
    pub(super) fn selected_id(&self) -> Option<ProfileId> {
        self.state.profile.as_ref().map(ProfileId::of)
    }

    /// The selected profile's link slot: the first one until a profile says otherwise.
    pub(super) fn selected_slot(&self) -> Slot {
        self.state.hub.as_ref().map_or(Slot::FIRST, |hub| hub.slot)
    }
}
