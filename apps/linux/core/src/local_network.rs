//! Preferences' Local Network group (design/screens/ScreenLocalSetting.dc.html): the switch that
//! lets this device and others on one LAN reach each other without the hub, and why it is not
//! used where it is on.

use shared::{AgentStatus, ProfileStatus, direct::LanDirectOffer};

use crate::{CallFailure, hubs, names, strings};

/// A line under the switch: traffic goes on through the hub, so it is information, not a fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub body: String,
}

/// The switch as the agent last reported it, and the change on its way.
#[derive(Debug, Default)]
pub struct LocalNetwork {
    hubs: Vec<ProfileStatus>,
    /// The agent's switch; `None` before its first status and from an older agent.
    enabled: Option<bool>,
    is_old_agent: bool,
    /// The value sent and not answered yet.
    pending: Option<bool>,
    error: Option<String>,
}

impl LocalNetwork {
    /// Takes a status from the agent's stream.
    pub fn apply(&mut self, status: &AgentStatus) {
        self.hubs = hubs::in_order(&status.profiles);
        self.enabled = status.lan_direct;
        self.is_old_agent = status.lan_direct.is_none();
    }

    /// The agent is older than the switch: the group says it needs a newer service.
    pub fn is_old_agent(&self) -> bool {
        self.is_old_agent
    }

    /// The switch's value: the one on its way, else the agent's.
    pub fn is_on(&self) -> bool {
        self.pending.or(self.enabled) == Some(true)
    }

    /// Whether the switch takes a change: the agent has it, and no change is on its way.
    pub fn can_set(&self) -> bool {
        self.enabled.is_some() && self.pending.is_none()
    }

    /// Starts turning it on or off; `None` when nothing changes or a change is on its way.
    pub fn begin_set(&mut self, on: bool) -> Option<bool> {
        if !self.can_set() || self.is_on() == on {
            return None;
        }
        self.pending = Some(on);
        self.error = None;
        Some(on)
    }

    /// Takes the agent's answer to the switch.
    pub fn finish_set(&mut self, answer: Result<(), CallFailure>) {
        let pending = self.pending.take();
        match answer {
            Ok(()) => self.enabled = self.enabled.and(pending),
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    /// The dialog closed: what went wrong is not said again when it opens.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Why the last change of the switch failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The switch's text, with the pause that turning it off can cause while it is on.
    pub fn subtitle(&self) -> String {
        if self.is_on() {
            format!(
                "{} {}",
                strings::LOCAL_NETWORK_SUBTITLE,
                strings::LOCAL_NETWORK_PAUSE
            )
        } else {
            strings::LOCAL_NETWORK_SUBTITLE.to_owned()
        }
    }

    /// Why the local network is not used although it is on: what stops this device, once, then
    /// each hub that does not take part.
    pub fn notes(&self) -> Vec<Note> {
        if !self.is_on() {
            return Vec::new();
        }
        let device = self
            .hubs
            .iter()
            .find_map(|hub| hub.lan_direct.problem.clone())
            .map(|body| Note {
                title: strings::LOCAL_NETWORK_BLOCKED.to_owned(),
                body,
            });
        device
            .into_iter()
            .chain(self.hubs.iter().filter_map(hub_note))
            .collect()
    }
}

fn hub_note(hub: &ProfileStatus) -> Option<Note> {
    let name = hub.name.as_str();
    match hub.lan_direct.offer? {
        LanDirectOffer::Offered => None,
        LanDirectOffer::TurnedOff => Some(Note {
            title: strings::hub_local_network_off(name),
            body: strings::hub_local_network_off_body(name),
        }),
        LanDirectOffer::TooOld => Some(Note {
            title: strings::hub_too_old(name),
            body: strings::hub_too_old_body(name),
        }),
    }
}

#[cfg(test)]
mod tests {
    use shared::{ConnectionState, Routes, direct::LinkProblem};

    use super::*;
    use crate::{
        hubs::tests::three,
        status::tests::{FULL, SINCE, status},
    };

    fn agent(on: Option<bool>, hubs: Vec<ProfileStatus>) -> AgentStatus {
        let connected = ConnectionState::Connected {
            selection: FULL,
            since: SINCE,
        };
        AgentStatus {
            lan_direct: on,
            profiles: hubs,
            ..status(connected, Routes::default())
        }
    }

    fn model(on: Option<bool>, hubs: Vec<ProfileStatus>) -> LocalNetwork {
        let mut model = LocalNetwork::default();
        model.apply(&agent(on, hubs));
        model
    }

    fn titles(model: &LocalNetwork) -> Vec<String> {
        model.notes().into_iter().map(|note| note.title).collect()
    }

    #[test]
    fn test_nothing_is_said_before_the_first_status() {
        let model = LocalNetwork::default();

        assert!(!model.is_old_agent() && !model.can_set() && !model.is_on());
        assert!(model.notes().is_empty());
    }

    #[test]
    fn test_an_older_agent_has_no_switch() {
        let mut model = model(None, three());

        assert!(model.is_old_agent());
        assert_eq!(model.begin_set(true), None);
        assert!(model.notes().is_empty());
    }

    #[test]
    fn test_the_pause_is_named_only_while_it_is_on() {
        assert_eq!(
            model(Some(true), three()).subtitle(),
            "Devices on the same network reach each other without the hub. The traffic stays \
             encrypted. Turning this off can pause traffic between them for a few seconds."
        );
        assert_eq!(
            model(Some(false), three()).subtitle(),
            "Devices on the same network reach each other without the hub. The traffic stays \
             encrypted."
        );
    }

    #[test]
    fn test_each_hub_that_does_not_take_part_has_a_line_while_it_is_on() {
        let mut hubs = three();
        hubs[0].lan_direct.offer = Some(LanDirectOffer::TurnedOff);
        hubs[1].lan_direct.offer = Some(LanDirectOffer::TooOld);
        hubs[2].lan_direct.offer = Some(LanDirectOffer::Offered);
        let on = model(Some(true), hubs.clone());

        assert_eq!(
            on.notes(),
            [
                Note {
                    title: "home has this turned off".to_owned(),
                    body: "Its devices reach each other through home.".to_owned(),
                },
                Note {
                    title: "office needs a newer version".to_owned(),
                    body: "Until then its devices reach each other through office.".to_owned(),
                },
            ]
        );
        assert!(model(Some(false), hubs).notes().is_empty());
    }

    #[test]
    fn test_what_stops_this_device_is_said_once_for_every_hub() {
        let mut hubs = three();
        for hub in &mut hubs {
            hub.lan_direct.offer = Some(LanDirectOffer::Offered);
            hub.lan_direct.problem = Some(LinkProblem::NoNftables.sentence().to_owned());
        }

        assert_eq!(
            model(Some(true), hubs).notes(),
            [Note {
                title: "This device can't use the local network yet".to_owned(),
                body: "Install the nftables package. GrouPN tries again within 5 minutes."
                    .to_owned(),
            }]
        );
    }

    #[test]
    fn test_a_change_shows_at_once_and_goes_back_when_refused() {
        let mut hubs = three();
        hubs[0].lan_direct.offer = Some(LanDirectOffer::TurnedOff);
        let mut model = model(Some(true), hubs);

        assert_eq!(model.begin_set(true), None);
        assert_eq!(model.begin_set(false), Some(false));
        assert!(!model.is_on() && !model.can_set() && titles(&model).is_empty());
        assert_eq!(model.begin_set(true), None, "one is on its way");

        model.finish_set(Err(CallFailure::Unavailable));
        assert!(model.is_on() && model.can_set() && model.error().is_some());

        assert_eq!(model.begin_set(false), Some(false));
        assert_eq!(model.error(), None);
        model.finish_set(Ok(()));
        assert!(!model.is_on() && model.can_set());
    }
}
