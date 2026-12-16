//! This device's services page (design/screens/ScreenServices.dc.html): each service with a
//! switch that announces it or hides it from peers, plus add, edit and remove. The agent keeps
//! the list in any state and announces it once it reaches the server, so the page works while
//! off too. Every change sends the whole list, one change at a time, and the page then shows
//! the list as the agent saved it.

use std::num::NonZeroU16;

use shared::{
    AccessLevel, LocalService, Protocol, ServiceName, ServiceSpec, TextProblem, ValidationError,
    api::MAX_SERVICES,
};

use crate::{CallFailure, lan::text, names, strings};

/// The longest service name the agent takes, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// The protocol picker's choices, in order.
pub const PROTOCOLS: [Protocol; 2] = [Protocol::Tcp, Protocol::Udp];

/// One service on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServiceRow {
    /// Its place in the saved list, which every change sends whole.
    pub index: usize,
    pub name: String,
    pub announced: bool,
    /// "UDP 27015 · Announced to peers".
    pub detail: String,
    /// The row as a screen reader says it.
    pub accessible_name: String,
    /// The announce switch's name: "Announce Game server to peers".
    pub switch_name: String,
    /// The row's menu button: "More options for Game server".
    pub options_name: String,
}

impl LocalServiceRow {
    fn new(local: &LocalService, index: usize) -> Self {
        let service = &local.service;
        let name = service.name.as_str();
        let endpoint = text::port(service.protocol, service.port.get());
        let state = if local.announced {
            strings::ANNOUNCED_TO_PEERS
        } else {
            strings::NOT_ANNOUNCED
        };
        Self {
            index,
            name: name.to_owned(),
            announced: local.announced,
            detail: [endpoint.as_str(), state].join(strings::LINE_SEPARATOR),
            accessible_name: [name, endpoint.as_str(), state].join(strings::NAME_SEPARATOR),
            switch_name: strings::announce_switch_name(name),
            options_name: strings::service_options(name),
        }
    }
}

/// The Add a Service and Edit dialogs: a name, TCP or UDP, and a port, checked as the agent
/// checks them, plus one protocol and port per device. A field says what is wrong only once it
/// was typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServiceEditor {
    editing: Option<String>,
    announced: bool,
    others: Vec<ServiceSpec>,
    name: String,
    protocol: Protocol,
    port: String,
    level: AccessLevel,
    name_typed: bool,
    port_typed: bool,
    save_error: Option<String>,
    saving: bool,
}

impl LocalServiceEditor {
    fn new(editing: Option<&LocalService>, others: Vec<ServiceSpec>) -> Self {
        Self {
            editing: editing.map(|local| local.service.name.as_str().to_owned()),
            announced: editing.is_none_or(|local| local.announced),
            others,
            name: editing.map_or_else(String::new, |local| local.service.name.as_str().to_owned()),
            protocol: editing.map_or(Protocol::Tcp, |local| local.service.protocol),
            port: editing.map_or_else(String::new, |local| local.service.port.to_string()),
            level: editing.map_or_else(AccessLevel::default, |local| local.service.level),
            name_typed: editing.is_some(),
            port_typed: editing.is_some(),
            save_error: None,
            saving: false,
        }
    }

    /// Admin's dialogs for another peer's list, which has no announce switch.
    pub fn for_spec(editing: Option<&ServiceSpec>, others: Vec<ServiceSpec>) -> Self {
        let local = editing.map(|service| LocalService {
            service: service.clone(),
            announced: true,
        });
        Self::new(local.as_ref(), others)
    }

    pub fn is_new(&self) -> bool {
        self.editing.is_none()
    }

    pub fn title(&self) -> String {
        self.editing.as_deref().map_or_else(
            || strings::ADD_SERVICE_TITLE.to_owned(),
            strings::edit_service_title,
        )
    }

    pub fn save_label(&self) -> &'static str {
        if self.is_new() {
            strings::ADD
        } else {
            strings::SAVE
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn protocol(&self) -> Protocol {
        self.protocol
    }

    pub fn port(&self) -> &str {
        &self.port
    }

    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_owned();
        self.name_typed = true;
    }

    pub fn set_protocol(&mut self, protocol: Protocol) {
        self.protocol = protocol;
    }

    pub fn set_port(&mut self, port: &str) {
        self.port = port.to_owned();
        self.port_typed = true;
    }

    /// The level peers get by default: "Access for Peers".
    pub fn level(&self) -> AccessLevel {
        self.level
    }

    pub fn set_level(&mut self, level: AccessLevel) {
        self.level = level;
    }

    /// What is wrong with the name; shown once it was typed in.
    pub fn name_error(&self) -> Option<String> {
        self.name_problem().filter(|_| self.name_typed)
    }

    /// What is wrong with the port; shown once it was typed in or holds a number.
    pub fn port_error(&self) -> Option<String> {
        self.port_problem()
            .filter(|_| self.port_typed || self.port_number().is_some())
    }

    /// Why the agent refused the last save; `None` before one.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_valid(&self) -> bool {
        self.build().is_some()
    }

    pub fn can_save(&self) -> bool {
        self.is_valid() && !self.saving
    }

    /// The service as it would be saved; `None` while a field is not valid.
    pub fn build(&self) -> Option<LocalService> {
        if self.port_problem().is_some() {
            return None;
        }
        Some(LocalService {
            service: ServiceSpec {
                name: self.name.trim().parse().ok()?,
                protocol: self.protocol,
                port: self.port_number()?,
                level: self.level,
            },
            announced: self.announced,
        })
    }

    /// The service alone, for admin's lists.
    pub fn build_spec(&self) -> Option<ServiceSpec> {
        self.build().map(|local| local.service)
    }

    pub(crate) fn start_saving(&mut self) {
        self.saving = true;
        self.save_error = None;
    }

    pub(crate) fn stop_saving(&mut self, error: Option<String>) {
        self.saving = false;
        self.save_error = error;
    }

    fn port_number(&self) -> Option<NonZeroU16> {
        let text = self.port.trim();
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }

    /// The agent's rules for a service name, after the edges are trimmed.
    fn name_problem(&self) -> Option<String> {
        let Err(ValidationError::ServiceName(problem)) = self.name.trim().parse::<ServiceName>()
        else {
            return None;
        };
        Some(match problem {
            TextProblem::Empty | TextProblem::EdgeWhitespace => {
                strings::SERVICE_NAME_EMPTY.to_owned()
            }
            TextProblem::TooLong => strings::service_name_too_long(MAX_NAME_CHARS),
            TextProblem::ControlCharacter => strings::SERVICE_NAME_CONTROL.to_owned(),
        })
    }

    fn port_problem(&self) -> Option<String> {
        let Some(port) = self.port_number() else {
            return Some(strings::SERVICE_PORT_INVALID.to_owned());
        };
        self.others
            .iter()
            .any(|other| other.protocol == self.protocol && other.port == port)
            .then(|| strings::service_duplicate(&text::port(self.protocol, port.get())))
    }
}

/// The page's state: the list as the agent saved it, and the change in flight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalServices {
    saved: Vec<LocalService>,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    rows_shown: u64,
    editor: Option<(LocalServiceEditor, Option<usize>)>,
}

impl LocalServices {
    pub fn rows(&self) -> Vec<LocalServiceRow> {
        self.saved
            .iter()
            .enumerate()
            .map(|(index, local)| LocalServiceRow::new(local, index))
            .collect()
    }

    /// Whether a list was read since the app started.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// A read or a save is in flight.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Why the last read or save failed; `None` after one that worked.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Counts the lists shown. A switch the user moved keeps showing its own state until it is
    /// drawn again, so the app redraws the rows when this changes.
    pub fn rows_shown(&self) -> u64 {
        self.rows_shown
    }

    /// The Services view's link subtitle: "1 announced", or loading before the first read.
    pub fn link_subtitle(&self) -> String {
        if self.loaded {
            let announced = self.saved.iter().filter(|local| local.announced).count();
            strings::local_services_announced(announced)
        } else {
            strings::LOCAL_SERVICES_LOADING.to_owned()
        }
    }

    /// The first read is in flight: the page shows it is loading.
    pub fn is_first_load(&self) -> bool {
        self.busy && !self.loaded
    }

    pub fn can_edit(&self) -> bool {
        self.loaded && !self.busy
    }

    pub fn can_add(&self) -> bool {
        self.can_edit() && self.saved.len() < MAX_SERVICES
    }

    pub fn is_empty(&self) -> bool {
        self.loaded && self.saved.is_empty()
    }

    /// No read worked yet: the page shows the error with Try Again.
    pub fn is_load_failed(&self) -> bool {
        !self.loaded && self.error.is_some()
    }

    /// Says why the add button is off when the list is full.
    pub fn is_full(&self) -> bool {
        self.loaded && self.saved.len() >= MAX_SERVICES
    }

    pub fn full_note(&self) -> String {
        strings::services_full(MAX_SERVICES)
    }

    /// Starts a read of the list: false while a change is in flight.
    pub fn begin_load(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        true
    }

    pub fn finish_load(&mut self, answer: Result<Vec<LocalService>, CallFailure>) {
        self.busy = false;
        self.rows_shown += 1;
        match answer {
            Ok(services) => {
                self.saved = services;
                self.loaded = true;
                self.error = None;
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    /// A row's switch moved: returns the list to save, or `None` when nothing changes.
    pub fn begin_set_announced(
        &mut self,
        index: usize,
        announced: bool,
    ) -> Option<Vec<LocalService>> {
        let current = self.saved.get(index)?;
        if current.announced == announced {
            return None;
        }
        let mut list = self.saved.clone();
        list[index].announced = announced;
        self.begin_save(list)
    }

    /// Returns the list without the row at `index`, to save.
    pub fn begin_remove(&mut self, index: usize) -> Option<Vec<LocalService>> {
        if index >= self.saved.len() {
            return None;
        }
        let mut list = self.saved.clone();
        list.remove(index);
        self.begin_save(list)
    }

    /// Opens the add dialog, or the edit dialog for the row at `index`.
    pub fn open_editor(&mut self, index: Option<usize>) {
        let index = index.filter(|&index| index < self.saved.len());
        let others = self
            .saved
            .iter()
            .enumerate()
            .filter(|&(other, _)| Some(other) != index)
            .map(|(_, local)| local.service.clone())
            .collect();
        let editing = index.map(|index| &self.saved[index]);
        self.editor = Some((LocalServiceEditor::new(editing, others), index));
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
    }

    pub fn editor(&self) -> Option<&LocalServiceEditor> {
        self.editor.as_ref().map(|(editor, _)| editor)
    }

    pub fn editor_mut(&mut self) -> Option<&mut LocalServiceEditor> {
        self.editor.as_mut().map(|(editor, _)| editor)
    }

    /// Saves the dialog's service, added or in place of the row it edits: returns the list to
    /// send, or `None` while a field is not valid or another change is in flight.
    pub fn begin_save_editor(&mut self) -> Option<Vec<LocalService>> {
        let (service, index) = match &self.editor {
            Some((editor, index)) if !editor.saving => (editor.build()?, *index),
            Some(_) | None => return None,
        };
        let mut list = self.saved.clone();
        match index {
            Some(index) if index < list.len() => list[index] = service,
            _ => list.push(service),
        }
        let list = self.begin_save(list)?;
        if let Some((editor, _)) = &mut self.editor {
            editor.saving = true;
            editor.save_error = None;
        }
        Some(list)
    }

    /// Takes the agent's answer to a save. Returns true when it saved; a dialog then closes,
    /// and on a refusal it stays open with the reason.
    pub fn finish_save(&mut self, answer: Result<Vec<LocalService>, CallFailure>) -> bool {
        self.busy = false;
        self.rows_shown += 1;
        let saved = match answer {
            Ok(services) => {
                self.saved = services;
                true
            }
            Err(failure) => {
                self.error = Some(names::describe(&failure));
                false
            }
        };
        let error = self.error.clone();
        if let Some((editor, _)) = &mut self.editor
            && editor.saving
        {
            editor.saving = false;
            if saved {
                self.editor = None;
            } else {
                editor.save_error = error;
            }
        }
        saved
    }

    fn begin_save(&mut self, list: Vec<LocalService>) -> Option<Vec<LocalService>> {
        if !self.can_edit() {
            self.rows_shown += 1;
            return None;
        }
        self.busy = true;
        self.error = None;
        Some(list)
    }
}

#[cfg(test)]
mod tests {
    use contract::{AgentError, Error};
    use fake_agent::lan::sample_local;
    use shared::api::ApiError;

    use super::*;

    fn loaded() -> LocalServices {
        let mut model = LocalServices::default();
        assert!(model.begin_load());
        model.finish_load(Ok(sample_local()));
        model
    }

    fn service(name: &str, protocol: Protocol, port: u16, announced: bool) -> LocalService {
        LocalService {
            service: ServiceSpec {
                name: name.parse().unwrap(),
                protocol,
                port: NonZeroU16::new(port).unwrap(),
                level: Default::default(),
            },
            announced,
        }
    }

    /// Saves what `begin` returned, as the agent would.
    fn save(model: &mut LocalServices, sent: Option<Vec<LocalService>>) -> Vec<LocalService> {
        let sent = sent.unwrap();
        assert!(model.finish_save(Ok(sent.clone())));
        sent
    }

    #[test]
    fn test_the_page_shows_each_service_with_the_designs_line() {
        let mut model = LocalServices::default();
        assert_eq!(model.link_subtitle(), "Loading…");
        assert!(!model.can_edit());

        model.begin_load();
        assert!(model.is_first_load());
        model.finish_load(Ok(sample_local()));

        let rows = model.rows();
        assert_eq!(model.link_subtitle(), "1 announced");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Game server");
        assert_eq!(rows[0].detail, "UDP 27015 · Announced to peers");
        assert_eq!(rows[1].detail, "TCP 631 · Not announced");
        assert_eq!(rows[0].switch_name, "Announce Game server to peers");
        assert_eq!(rows[0].options_name, "More options for Game server");
        assert_eq!(
            rows[1].accessible_name,
            "Printer settings page, TCP 631, Not announced"
        );
        assert!(model.can_edit());
        assert!(!model.is_empty());
    }

    #[test]
    fn test_an_empty_list_shows_the_empty_text() {
        let mut model = LocalServices::default();
        model.begin_load();
        model.finish_load(Ok(Vec::new()));

        assert!(model.is_empty());
        assert_eq!(model.link_subtitle(), "0 announced");
    }

    #[test]
    fn test_a_failed_first_read_offers_try_again() {
        let mut model = LocalServices::default();
        model.begin_load();
        model.finish_load(Err(CallFailure::Unavailable));

        assert!(model.is_load_failed());
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert!(!model.can_edit());

        model.begin_load();
        model.finish_load(Ok(sample_local()));
        assert!(!model.is_load_failed());
        assert_eq!(model.error(), None);
    }

    #[test]
    fn test_a_switch_sends_the_whole_list_with_that_service_changed() {
        let mut model = loaded();

        let sent = model.begin_set_announced(1, true);
        let sent = save(&mut model, sent);

        assert_eq!(sent.len(), 2);
        assert!(sent[0].announced);
        assert!(sent[1].announced);
        assert_eq!(model.link_subtitle(), "2 announced");
        assert_eq!(model.rows()[1].detail, "TCP 631 · Announced to peers");
    }

    #[test]
    fn test_a_switch_set_to_its_own_value_sends_nothing() {
        let mut model = loaded();

        assert_eq!(model.begin_set_announced(0, true), None);
        assert!(!model.is_busy());
    }

    #[test]
    fn test_a_refused_switch_goes_back_and_says_why() {
        let mut model = loaded();
        let shown = model.rows_shown();

        model.begin_set_announced(1, true).unwrap();
        let failure = CallFailure::Refused(Error::Agent(AgentError::AgentFailure));
        assert!(!model.finish_save(Err(failure)));

        assert_eq!(
            model.error(),
            Some("The GrouPN service ran into a problem. Try again.")
        );
        assert!(!model.rows()[1].announced);
        // The rows are drawn again after the refusal, so a moved switch goes back.
        assert_eq!(model.rows_shown(), shown + 1);
        assert!(model.can_edit());
    }

    #[test]
    fn test_remove_sends_the_list_without_that_service() {
        let mut model = loaded();

        let sent = model.begin_remove(0);
        let sent = save(&mut model, sent);

        let names: Vec<&str> = sent
            .iter()
            .map(|local| local.service.name.as_str())
            .collect();
        assert_eq!(names, ["Printer settings page"]);
        assert_eq!(model.rows().len(), 1);
        assert_eq!(model.link_subtitle(), "0 announced");
    }

    #[test]
    fn test_one_change_at_a_time() {
        let mut model = loaded();

        model.begin_set_announced(1, true).unwrap();
        assert!(!model.can_edit());
        let shown = model.rows_shown();
        assert_eq!(model.begin_set_announced(0, false), None);
        // The dropped switch is drawn again from the saved list.
        assert_eq!(model.rows_shown(), shown + 1);
        assert!(!model.begin_load());

        model.finish_save(Ok(sample_local()));
        assert!(model.can_edit());
    }

    #[test]
    fn test_a_new_service_is_announced_and_added_at_the_end() {
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();
        assert_eq!(editor.title(), "Add a Service");
        assert_eq!(editor.save_label(), "Add");
        assert!(!editor.can_save());

        editor.set_name("  File share ");
        editor.set_port("445");
        assert!(editor.can_save());

        let sent = model.begin_save_editor();
        assert!(model.editor().unwrap().is_saving());
        let sent = save(&mut model, sent);

        let added = &sent[2];
        assert_eq!(added.service.name.as_str(), "File share");
        assert_eq!(added.service.protocol, Protocol::Tcp);
        assert_eq!(added.service.port.get(), 445);
        assert!(added.announced);
        assert_eq!(model.rows().len(), 3);
        assert_eq!(model.editor(), None);
    }

    #[test]
    fn test_editing_keeps_the_announce_switch_and_the_place() {
        let mut model = loaded();
        model.open_editor(Some(1));
        let editor = model.editor_mut().unwrap();
        assert_eq!(editor.title(), "Edit Printer settings page");
        assert_eq!(editor.save_label(), "Save");
        assert_eq!(editor.port(), "631");
        assert!(editor.can_save());

        editor.set_name("Printer");
        editor.set_protocol(Protocol::Udp);
        let sent = model.begin_save_editor();
        let sent = save(&mut model, sent);

        assert_eq!(sent[0].service.name.as_str(), "Game server");
        assert_eq!(sent[1].service.name.as_str(), "Printer");
        assert_eq!(sent[1].service.protocol, Protocol::Udp);
        assert!(!sent[1].announced);
    }

    #[test]
    fn test_the_editor_checks_fields_as_the_agent_does() {
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();
        assert_eq!(editor.name_error(), None);
        assert_eq!(editor.port_error(), None);

        editor.set_name("   ");
        assert_eq!(editor.name_error().as_deref(), Some("Enter a name."));
        editor.set_name(&"x".repeat(MAX_NAME_CHARS + 1));
        assert_eq!(
            editor.name_error().as_deref(),
            Some("Use at most 64 characters.")
        );
        editor.set_name("Tab\there");
        assert_eq!(
            editor.name_error().as_deref(),
            Some("The name can't hold tabs or line breaks.")
        );
        editor.set_name("Game");
        assert_eq!(editor.name_error(), None);

        for port in ["0", "65536", "80a", "-1"] {
            editor.set_port(port);
            assert_eq!(
                editor.port_error().as_deref(),
                Some("Enter a port from 1 to 65535."),
                "{port}"
            );
            assert!(!editor.can_save(), "{port}");
        }

        editor.set_port("27015");
        assert_eq!(editor.port_error(), None);
        editor.set_protocol(Protocol::Udp);
        assert_eq!(
            editor.port_error().as_deref(),
            Some("UDP 27015 is already on this list.")
        );
        assert!(!editor.can_save());
        assert_eq!(model.begin_save_editor(), None);
        assert!(!model.is_busy());
    }

    #[test]
    fn test_a_service_edited_in_place_does_not_clash_with_itself() {
        let mut model = loaded();
        model.open_editor(Some(0));
        let editor = model.editor_mut().unwrap();

        editor.set_name("Game server (new)");

        assert_eq!(editor.port_error(), None);
        assert!(editor.can_save());
    }

    #[test]
    fn test_a_refused_save_keeps_the_dialog_open_with_the_reason() {
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();
        editor.set_name("File share");
        editor.set_port("445");

        model.begin_save_editor().unwrap();
        let refusal = CallFailure::Refused(Error::Server(ApiError::Invalid {
            message: "port 445 is listed twice".to_owned(),
        }));
        assert!(!model.finish_save(Err(refusal)));

        let editor = model.editor().unwrap();
        assert_eq!(
            editor.save_error(),
            Some("The server refused this: port 445 is listed twice")
        );
        assert!(!editor.is_saving());
        assert_eq!(model.rows().len(), 2);
    }

    #[test]
    fn test_a_full_list_turns_add_off() {
        let full = (1..=u16::try_from(MAX_SERVICES).unwrap())
            .map(|port| service(&format!("Service {port}"), Protocol::Tcp, port, false))
            .collect();
        let mut model = LocalServices::default();
        model.begin_load();
        model.finish_load(Ok(full));

        assert!(model.is_full());
        assert!(!model.can_add());
        assert!(model.can_edit());
        assert_eq!(
            model.full_note(),
            "A device can announce at most 64 services."
        );
    }

    #[test]
    fn test_the_editor_keeps_a_services_level_and_sets_a_new_one() {
        let mut kept = service("SSH", Protocol::Tcp, 22, true);
        kept.service.level = AccessLevel::Full;
        let mut editing = LocalServiceEditor::new(Some(&kept), Vec::new());
        assert_eq!(editing.level(), AccessLevel::Full);
        assert_eq!(editing.build().unwrap().service.level, AccessLevel::Full);

        let mut adding = LocalServiceEditor::new(None, Vec::new());
        assert_eq!(adding.level(), AccessLevel::Lan);
        adding.set_name("Web");
        adding.set_port("8080");
        adding.set_level(AccessLevel::Internet);
        assert_eq!(adding.build().unwrap().service.level, AccessLevel::Internet);
        editing.set_level(AccessLevel::Lan);
        assert_eq!(editing.build().unwrap().service.level, AccessLevel::Lan);
    }
}
