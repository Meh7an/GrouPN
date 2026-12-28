//! The running profiles that are not the selected one (v0.3 M2.1). Each has an exit of its own
//! (REALITY). A connected one also has wgframe on its slot's port and a WireGuard link of its own,
//! which carry its overlay and published subnets. The selected profile stays the agent's own state
//! machine; these follow it in the health pass and the probes.
//!
//! An *always* rule may name one of them (v0.3 M2.2), and its traffic then leaves through that
//! profile's exit. The rule needs the exit alone, so a profile that a rule names runs without a
//! link while the user has it disconnected, and shows as off.
//!
//! A switch of the selected profile hands the links over in place, so the TCP sessions on both
//! overlays stay: the one selected next stops being an other with its link kept, the one selected
//! before becomes an other with its link kept.

use std::{collections::BTreeSet, net::Ipv4Addr};

use overlay_core::TransportConfig;
use shared::{
    ClientProfile, ConnectionState, Exit, ExitFailure, HubProfile, ProfileId, ProfileName,
    ProfileStatus, RuleListKind, Selection, Timestamp, check_overlay,
    tunnel::{LinkSpec, Slot},
};
use tokio::time::Instant;
use tracing::{info, warn};

use super::{
    Agent, Frame, PROBE_SLOW_AFTER, PROBE_SLOW_EVERY, SelectedHub, available, exit_address, mode,
};
use crate::{
    error::Error,
    parts::{Clock, RoutePolicy, Router, SystemProbe, Transport, TunnelBackend},
};

/// A running profile that is not the selected one.
#[derive(Debug)]
pub(super) struct Other<T> {
    pub(super) hub: HubProfile,
    pub(super) transport: T,
    config: TransportConfig,
    pub(super) exit_up: bool,
    /// The transport's count of failed dials when its exit was last dialed.
    dial_failures: u32,
    /// When the exit was last dialed; `None` before the first dial.
    last_dial: Option<Instant>,
    /// When the exit went down, for slowing the dials.
    down_since: Option<Instant>,
    /// When it last became connected, or went down.
    since: Timestamp,
    /// Its link; `None` while it runs for the rules that name it alone.
    link: Option<Link>,
}

/// The link of a connected profile that is not the selected one, and the stream under it.
#[derive(Debug)]
struct Link {
    /// The link as it was brought up: its subnets leave out what other links route.
    spec: LinkSpec,
    frame: Option<Frame>,
    up: bool,
    /// Whether the hub is owed a datagram once wgframe's new stream is open.
    nudge_owed: bool,
    /// Whether its stream has been open since it was last dialed, so a stream that stops
    /// opening is a reconnect, not a first connect.
    was_open: bool,
    /// wgframe's count of failed stream opens at the last health pass.
    stream_failures: u32,
}

impl Link {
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
}

impl<T: Transport> Other<T> {
    /// The connection as the status shows it: off without a link, as the user left it.
    fn connection(&self) -> ConnectionState {
        let Some(link) = &self.link else {
            return ConnectionState::Off;
        };
        let selection = self.hub.selection;
        match (self.exit_up, link.up && link.stream_open()) {
            (true, true) => ConnectionState::Connected {
                selection,
                since: self.since,
            },
            (true, false) if link.was_open => ConnectionState::Reconnecting {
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

    /// Whether a stream or a flow failed to open through an exit that counts as up, which asks
    /// whether the exit still answers.
    fn exit_doubtful(&mut self) -> bool {
        let stream = self.link.as_mut().is_some_and(Link::stream_failing);
        self.exit_up && (stream || self.transport.dial_failures() != self.dial_failures)
    }

    /// Whether it runs on what `hub` says, its name, selection and connection aside: those change
    /// without a new exit.
    fn runs(&self, hub: &HubProfile) -> bool {
        self.hub.slot == hub.slot && self.hub.profile == hub.profile
    }

    /// Whether `hub` differs from what it runs on in its routes alone, which only its link needs.
    fn is_rerouted(&self, hub: &HubProfile) -> bool {
        let rerouted = ClientProfile {
            lan_routes: hub.profile.lan_routes.clone(),
            app_hosts: hub.profile.app_hosts.clone(),
            ..self.hub.profile.clone()
        };
        !self.runs(hub) && self.hub.slot == hub.slot && rerouted == hub.profile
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
    /// those connected or named by a rule are brought up, the rest taken down. A profile already
    /// up stays up when nothing it is made of changed.
    pub(super) async fn set_profiles(
        &mut self,
        hub: Option<SelectedHub>,
        others: Vec<HubProfile>,
    ) -> Result<(), Error> {
        if let Some(hub) = hub {
            self.state.hub = Some(hub);
        }
        self.state.others = others;
        self.sync_others(None).await;
        self.drop_unadopted_slots().await;
        self.apply_router_logged().await;
        Ok(())
    }

    /// Keeps the other profiles off, or brings back those marked connected. The exits that rules
    /// name run either way.
    pub(super) async fn hold_profiles(&mut self, held: bool) {
        self.state.others_held = held;
        self.sync_others(None).await;
        self.apply_router_logged().await;
    }

    /// Brings the running profiles in line with the hub profiles and the rules: a connected one
    /// runs with its link, one only a rule names runs its exit alone, and any other is stopped.
    /// `kept` is the slot of a link that is up already, as the profile's that was the selected
    /// one a moment ago. The caller applies the router's plan afterwards.
    pub(super) async fn sync_others(&mut self, kept: Option<Slot>) {
        if self.settings.resting {
            return;
        }
        let ruled = self.ruled_profiles();
        let selected = self.selected_id();
        let wanted: Vec<HubProfile> = self
            .state
            .others
            .iter()
            .filter(|hub| Some(hub.id()) != selected)
            .cloned()
            .map(|hub| HubProfile {
                connected: hub.connected && !self.state.others_held,
                ..hub
            })
            .filter(|hub| hub.connected || ruled.contains(&hub.id()))
            .collect();
        for hub in &wanted {
            let running = self.others.get(&hub.id());
            if running.is_some_and(|other| other.is_rerouted(hub)) {
                self.reroute(hub).await;
            }
        }
        let stale: Vec<ProfileId> = self
            .others
            .iter()
            .filter(|(id, running)| {
                !wanted
                    .iter()
                    .any(|hub| hub.id() == **id && running.runs(hub))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.stop_other(id, false).await;
        }
        self.state
            .refused
            .retain(|(id, _)| wanted.iter().any(|hub| hub.id() == *id));
        for hub in wanted {
            let link_up = kept == Some(hub.slot);
            self.sync_other(hub, link_up, &ruled).await;
        }
        self.publish_exits();
    }

    /// Gives a running profile the routes of `hub`: its link comes up anew with them, while its
    /// exit and its stream stay. A link that does not come up is tried again by the health pass.
    async fn reroute(&mut self, hub: &HubProfile) {
        let id = hub.id();
        let Some(other) = self.others.get_mut(&id) else {
            return;
        };
        other.hub.profile = hub.profile.clone();
        let Some(mut link) = other.link.take() else {
            return;
        };
        let taken = self.routed_subnets();
        let spec = LinkSpec::hub(&hub.profile, hub.slot).without_subnets(&taken);
        let changed = link.spec != spec;
        if changed && link.up {
            if let Err(error) = self.tunnel(hub.slot).down().await {
                warn!(profile = %hub.name, %error, "taking another profile's link down failed");
            }
            link.up = false;
        }
        link.spec = spec;
        if let Some(other) = self.others.get_mut(&id) {
            other.link = Some(link);
        }
        if changed {
            info!(profile = %hub.name, "another profile's routes changed");
            self.other_link_up(id).await;
        }
    }

    /// Runs `hub` as [`sync_others`](Self::sync_others) says. A connected one that cannot sit
    /// next to the connected profiles gets no link, and the status says why.
    async fn sync_other(&mut self, hub: HubProfile, link_up: bool, ruled: &BTreeSet<ProfileId>) {
        let id = hub.id();
        self.state.refused.retain(|(refused, _)| *refused != id);
        let has_room = self.others.contains_key(&id)
            || self.others.len() + 1 < usize::from(self.settings.max_profiles);
        let admitted = if has_room {
            self.admit(&hub)
        } else {
            Err(Error::OneProfileOnly)
        };
        let linked = match admitted {
            Ok(()) => hub.connected,
            Err(refusal) if hub.connected => {
                warn!(profile = %hub.name, %refusal, "a profile was not connected");
                self.state.refused.push((id, refusal.to_string()));
                false
            }
            Err(_) => false,
        };
        if !has_room || !(linked || ruled.contains(&id)) {
            return;
        }
        match self.others.get_mut(&id) {
            Some(running) => running.hub = hub,
            None => self.start_other(hub).await,
        }
        let has_link = self
            .others
            .get(&id)
            .is_some_and(|other| other.link.is_some());
        match (linked, has_link) {
            (true, false) => self.link_other(id, link_up).await,
            (false, true) => self.unlink_other(id).await,
            _ => {}
        }
    }

    /// The profiles that the enforced *always* rules name, the selected one among them.
    fn ruled_profiles(&self) -> BTreeSet<ProfileId> {
        self.enforced_rules()
            .entries()
            .filter(|entry| entry.list == RuleListKind::Always)
            .filter_map(|entry| entry.via)
            .collect()
    }

    /// The other profiles whose exits carry traffic, for the rules that name them.
    pub(super) fn others_up(&self) -> Vec<ProfileId> {
        self.others
            .iter()
            .filter(|(_, other)| other.exit_up)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The hub profiles among the others that have a link.
    pub(super) fn linked_hubs(&self) -> impl Iterator<Item = &HubProfile> {
        self.others
            .values()
            .filter(|other| other.link.is_some())
            .map(|other| &other.hub)
    }

    /// Makes `to` the selected profile, and `others` the rest. The links of both stay up where
    /// both are connected; the selected profile then connects as the user last left it.
    pub(super) async fn switch(
        &mut self,
        to: HubProfile,
        others: Vec<HubProfile>,
    ) -> Result<(), Error> {
        let connects = to.connected && !self.state.others_held && !self.settings.resting;
        let selection = available(&to.profile, to.selection);
        let next = mode(selection.profile);
        self.state.switching =
            (connects && self.current_mode().captures_all() && next.captures_all()).then_some(next);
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

        self.state.others = others;
        self.sync_others(link_kept.then_some(leaving_slot)).await;
        if !connects {
            return self.sync_off().await;
        }
        let connected = self.connect(Some(selection)).await;
        if self.state.switching.take().is_some() && connected.is_err() {
            self.sync_off_logged().await;
        }
        connected
    }

    /// Runs `hub` as another profile with an exit of its own, dialed at once, and no link yet.
    async fn start_other(&mut self, hub: HubProfile) {
        let id = hub.id();
        let transport = self.parts.transport.fresh();
        transport.bind_adapter(self.state.bound_adapter);
        info!(profile = %hub.name, slot = %hub.slot, "starting another profile's exit");
        self.others.insert(
            id,
            Other {
                config: TransportConfig::new(&hub.profile),
                hub,
                transport,
                exit_up: false,
                dial_failures: 0,
                last_dial: None,
                down_since: None,
                since: self.parts.clock.now(),
                link: None,
            },
        );
        self.publish_exits();
        // Its hub's address leaves the capture before it is dialed.
        self.apply_router_logged().await;
        self.dial_other(id).await;
    }

    /// Gives the running other profile `id` its wgframe and link. `link_up` says the link is up
    /// already.
    async fn link_other(&mut self, id: ProfileId, link_up: bool) {
        let taken = self.routed_subnets();
        let Some(other) = self.others.get(&id) else {
            return;
        };
        let hub = &other.hub;
        info!(profile = %hub.name, slot = %hub.slot, "connecting another profile");
        let link = Link {
            spec: LinkSpec::hub(&hub.profile, hub.slot).without_subnets(&taken),
            frame: Some(Frame::start(
                self.frame_listen(hub.slot),
                self.settings.frame_stall_timeout,
                other.transport.upstream(),
            )),
            up: link_up,
            nudge_owed: link_up,
            was_open: false,
            stream_failures: 0,
        };
        if let Some(other) = self.others.get_mut(&id) {
            other.link = Some(link);
        }
        if !link_up {
            self.other_link_up(id).await;
        }
    }

    /// Takes the link of the other profile `id` down and leaves its exit to the rules.
    async fn unlink_other(&mut self, id: ProfileId) {
        let Some(other) = self.others.get_mut(&id) else {
            return;
        };
        let (slot, name) = (other.hub.slot, other.hub.name.clone());
        let Some(link) = other.link.take() else {
            return;
        };
        self.drop_link(link, slot, &name).await;
        info!(profile = %name, "another profile went off; its exit stays for the rules");
    }

    /// Stops the wgframe of `link` and takes it down when it is up.
    async fn drop_link(&mut self, link: Link, slot: Slot, name: &ProfileName) {
        drop(link.frame);
        if link.up
            && let Err(error) = self.tunnel(slot).down().await
        {
            warn!(profile = %name, %error, "taking another profile's link down failed");
        }
    }

    /// Why `hub` cannot be connected next to the profiles that are.
    fn admit(&self, hub: &HubProfile) -> Result<(), Error> {
        let selected = self.selected_hub();
        let connected = selected
            .iter()
            .filter(|_| self.state.connection != ConnectionState::Off)
            .chain(self.linked_hubs());
        check_overlay(hub, connected).map_err(Error::from)
    }

    /// Dials the exit of the other profile `id`, and records how it went. When the exit went up
    /// or down and a rule names the profile, the router follows: the rule acts again, or is
    /// skipped.
    async fn dial_other(&mut self, id: ProfileId) {
        let Some(other) = self.others.get(&id) else {
            return;
        };
        let was_up = other.exit_up;
        let (transport, config) = (other.transport.clone(), other.config.clone());
        let outcome = transport.connect(&config, Other::<T>::EXIT).await;
        if outcome.is_ok() {
            self.steps.done("another exit connected");
        }
        self.record_dial(id, outcome);
        let is_up = self.others.get(&id).is_some_and(|other| other.exit_up);
        if is_up != was_up && self.ruled_profiles().contains(&id) {
            self.apply_router_logged().await;
        }
    }

    fn record_dial(&mut self, id: ProfileId, outcome: Result<(), ExitFailure>) {
        let now = self.parts.clock.now();
        let Some(other) = self.others.get_mut(&id) else {
            return;
        };
        other.dial_failures = other.transport.dial_failures();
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
        let Some(link) = other.link.as_ref().map(|link| link.spec.clone()) else {
            return;
        };
        let (slot, name) = (other.hub.slot, other.hub.name.clone());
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
        if up {
            self.steps.done("another link up");
        }
        if let Some(link) = self.link_mut(id) {
            link.up = up;
            link.nudge_owed = kept;
        }
    }

    fn link_mut(&mut self, id: ProfileId) -> Option<&mut Link> {
        self.others.get_mut(&id)?.link.as_mut()
    }

    /// Takes the other profile `id` down: its wgframe, its exit and, unless `keep_link`, its
    /// link. Returns whether its link was up.
    pub(super) async fn stop_other(&mut self, id: ProfileId, keep_link: bool) -> bool {
        let Some(other) = self.others.remove(&id) else {
            return false;
        };
        other.transport.disconnect().await;
        let link_up = other.link.as_ref().is_some_and(|link| link.up);
        if let Some(mut link) = other.link {
            link.up &= !keep_link;
            self.drop_link(link, other.hub.slot, &other.hub.name).await;
        }
        info!(profile = %other.hub.name, "another profile went off");
        link_up
    }

    /// The health pass of the other profiles: a link that went is brought up again, a hub owed a
    /// datagram gets it, and, when `dial`, an exit that is down is dialed again (at the probes'
    /// pace).
    pub(super) async fn others_pass(&mut self, dial: bool) {
        let ids: Vec<ProfileId> = self.others.keys().copied().collect();
        for id in ids {
            let doubtful = self.others.get_mut(&id).is_some_and(|other| {
                if let Some(link) = other.link.as_mut().filter(|link| link.stream_open()) {
                    link.was_open = true;
                }
                other.exit_doubtful()
            });
            if doubtful {
                info!("a dial through another profile's exit failed; checking the exit");
            }
            if doubtful || (dial && self.other_dial_due(id)) {
                self.dial_other(id).await;
            }
            let Some(other) = self.others.get(&id) else {
                continue;
            };
            let Some(link) = &other.link else {
                continue;
            };
            let (slot, overlay) = (other.hub.slot, other.hub.profile.overlay);
            let (link_up, open) = (link.up, link.stream_open());
            let stats = if link_up {
                self.tunnel(slot).stats().await.ok()
            } else {
                None
            };
            if !link_up || stats.is_some_and(|stats| !stats.up) {
                self.other_link_up(id).await;
                continue;
            }
            let owed = self.link_mut(id).is_some_and(|link| link.nudge_owed);
            if owed && open {
                if let Err(error) = self.tunnel(slot).nudge(overlay).await {
                    warn!(%error, "sending another profile's hub a datagram failed");
                }
                if let Some(link) = self.link_mut(id) {
                    link.nudge_owed = false;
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
            if let (Some(other), Some(listen)) = (self.others.get_mut(&id), listen)
                && let Some(link) = &mut other.link
            {
                link.frame = None;
                link.frame = Some(Frame::start(listen, stall, other.transport.upstream()));
                link.nudge_owed = link.up;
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
            let up = other.link.is_some_and(|link| link.up);
            other.transport.disconnect().await;
            if !up {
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
                    .filter_map(|other| other.link.as_ref())
                    .flat_map(|link| link.spec.subnets.clone()),
            )
            .collect()
    }

    /// Gives the router each running profile's exit: the selected profile's through the
    /// agent's own transport, the others' through theirs. With no other profile running the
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
        let lan_direct = self.lan_direct.borrow();
        let selected = self.selected_hub().map(|hub| ProfileStatus {
            id: hub.id(),
            name: hub.name.clone(),
            overlay: hub.overlay(),
            address: hub.profile.address(),
            slot: hub.slot,
            selected: true,
            connection: self.state.connection,
            refused: None,
            exit_up: self.state.exit.answers(),
            lan_direct: lan_direct.hub(hub.id()),
        });
        let others = self.state.others.iter().filter_map(|hub| {
            let id = hub.id();
            if Some(id) == self.selected_id() {
                return None;
            }
            let running = self.others.get(&id);
            let connection = running.map_or(ConnectionState::Off, Other::connection);
            Some(ProfileStatus {
                id,
                name: hub.name.clone(),
                overlay: hub.overlay(),
                address: hub.profile.address(),
                slot: hub.slot,
                selected: false,
                connection,
                refused: refused(id),
                exit_up: running
                    .filter(|other| other.last_dial.is_some())
                    .map(|other| other.exit_up),
                lan_direct: lan_direct.hub(id),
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
