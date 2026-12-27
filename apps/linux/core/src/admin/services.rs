//! Admin's Services area: every peer with how many services it announces, then one peer's list
//! with add, edit and remove. Each change sends the peer's whole list as one signed
//! SetPeerServices, one at a time, and the lists are read again after it. A node that runs the
//! app announces its own list again within a minute, so its page says so.

use shared::{
    AdminAction, DeviceKind, HostNumber, Overlay, ServiceEntry, ServiceSpec,
    api::{MAX_SERVICES, PeerList, ServiceList},
};

use crate::{CallFailure, lan::text, local::LocalServiceEditor, names, strings};

/// A peer on the Services page, with how many services it announces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServicesPeerRow {
    pub name: String,
    pub kind: DeviceKind,
    pub host: HostNumber,
    /// The hub's overlay, which the address is in.
    pub overlay: Overlay,
    pub count: usize,
}

impl ServicesPeerRow {
    pub fn kind_label(&self) -> &'static str {
        text::kind_name(self.kind)
    }

    /// "nas-04 · Node", the row's first line.
    pub fn title(&self) -> String {
        [self.name.as_str(), self.kind_label()].join(strings::LINE_SEPARATOR)
    }

    /// "10.66.0.24 · 3 services", the row's second line.
    pub fn detail(&self) -> String {
        let count = text::count(self.count, strings::SERVICES_ONE, strings::services_many);
        [self.host.address(self.overlay).to_string(), count].join(strings::LINE_SEPARATOR)
    }

    pub fn accessible_name(&self) -> String {
        strings::admin_peer_row_name(&self.name, None, self.kind_label(), &self.detail())
    }
}

/// One service of the peer whose list is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminServiceRow {
    /// Its place in the peer's list, which every change sends whole.
    pub index: usize,
    pub spec: ServiceSpec,
}

impl AdminServiceRow {
    pub fn name(&self) -> &str {
        self.spec.name.as_str()
    }

    /// "TCP 445".
    pub fn endpoint(&self) -> String {
        text::port(self.spec.protocol, self.spec.port.get())
    }

    pub fn accessible_name(&self) -> String {
        [self.name(), self.endpoint().as_str()].join(strings::NAME_SEPARATOR)
    }

    pub fn options_name(&self) -> String {
        strings::service_options(self.name())
    }
}

/// The area's state: the lists as last read, the open peer, and the dialog with its change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdminServices {
    peers: Vec<ServicesPeerRow>,
    services: Vec<ServiceEntry>,
    open: Option<String>,
    loaded: bool,
    error: Option<String>,
    /// What the last change did: "Changed the services of nas-04".
    notice: Option<String>,
    editor: Option<(LocalServiceEditor, Option<usize>)>,
}

impl AdminServices {
    pub fn rows(&self) -> &[ServicesPeerRow] {
        &self.peers
    }

    /// The peer whose services are open; `None` on the list of peers.
    pub fn open_peer(&self) -> Option<&ServicesPeerRow> {
        let name = self.open.as_deref()?;
        self.peers.iter().find(|row| row.name == name)
    }

    /// The open peer's services, in the order its list is sent.
    pub fn service_rows(&self) -> Vec<AdminServiceRow> {
        let Some(name) = self.open.as_deref() else {
            return Vec::new();
        };
        self.services
            .iter()
            .filter(|entry| entry.peer.as_str() == name)
            .enumerate()
            .map(|(index, entry)| AdminServiceRow {
                index,
                spec: entry.service.clone(),
            })
            .collect()
    }

    /// "Admin · Services of nas-04" while a peer is open.
    pub fn title(&self) -> String {
        self.open.as_deref().map_or_else(
            || strings::ADMIN_SERVICES_TITLE.to_owned(),
            strings::admin_peer_services_title,
        )
    }

    /// Why a change to a node's list may not last; `None` for a phone or the list of peers.
    pub fn node_note(&self) -> Option<String> {
        self.open_peer()
            .filter(|peer| peer.kind == DeviceKind::Node)
            .map(|peer| strings::admin_services_node_note(&peer.name))
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The open peer announces nothing.
    pub fn is_empty(&self) -> bool {
        self.loaded && self.open.is_some() && self.service_rows().is_empty()
    }

    pub fn empty_text(&self) -> String {
        self.open
            .as_deref()
            .map(strings::no_services_announced)
            .unwrap_or_default()
    }

    /// Says why Add is off when the peer's list is full.
    pub fn is_full(&self) -> bool {
        self.open.is_some() && self.service_rows().len() >= MAX_SERVICES
    }

    pub fn full_note(&self) -> String {
        strings::services_full(MAX_SERVICES)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn editor(&self) -> Option<&LocalServiceEditor> {
        self.editor.as_ref().map(|(editor, _)| editor)
    }

    pub fn editor_mut(&mut self) -> Option<&mut LocalServiceEditor> {
        self.editor.as_mut().map(|(editor, _)| editor)
    }

    /// Takes the peers and every announced service, read together, the peers in the hub's
    /// `overlay`.
    pub fn finish_load(
        &mut self,
        answer: Result<(PeerList, ServiceList), CallFailure>,
        overlay: Overlay,
    ) {
        match answer {
            Ok((peers, services)) => {
                let mut rows: Vec<ServicesPeerRow> = peers
                    .peers
                    .iter()
                    .map(|status| {
                        let peer = &status.peer;
                        ServicesPeerRow {
                            name: peer.name().to_string(),
                            kind: peer.kind(),
                            host: peer.host(),
                            overlay,
                            count: services
                                .services
                                .iter()
                                .filter(|entry| entry.peer == *peer.name())
                                .count(),
                        }
                    })
                    .collect();
                rows.sort_by_key(|row| row.host);
                self.peers = rows;
                self.services = services.services;
                self.loaded = true;
                self.error = None;
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    /// Shows the list of peers again, as the hub opens the area.
    pub(crate) fn show_list(&mut self) {
        self.open = None;
        self.notice = None;
        self.error = None;
        self.editor = None;
    }

    /// Opens one peer's services; false when it is not on the list.
    pub(crate) fn open(&mut self, name: &str) -> bool {
        if !self.peers.iter().any(|row| row.name == name) {
            return false;
        }
        self.open = Some(name.to_owned());
        self.notice = None;
        self.error = None;
        true
    }

    /// Goes back to the list of peers.
    pub(crate) fn close(&mut self) {
        self.open = None;
        self.notice = None;
        self.editor = None;
    }

    /// Opens the add dialog, or the edit dialog for the row at `index`.
    pub fn open_editor(&mut self, index: Option<usize>) {
        if self.open.is_none() || (index.is_none() && self.is_full()) {
            return;
        }
        let rows = self.service_rows();
        let index = index.filter(|&index| index < rows.len());
        let others = rows
            .iter()
            .filter(|row| Some(row.index) != index)
            .map(|row| row.spec.clone())
            .collect();
        let editing = index.map(|index| &rows[index].spec);
        self.editor = Some((LocalServiceEditor::for_spec(editing, others), index));
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
    }

    /// The dialog's service, added or in place of the row it edits, as the action to sign;
    /// `None` while a field is not valid or the dialog is saving.
    pub(crate) fn save_action(&self) -> Option<AdminAction> {
        let (editor, index) = self.editor.as_ref()?;
        if editor.is_saving() {
            return None;
        }
        let service = editor.build_spec()?;
        let mut list: Vec<ServiceSpec> = self
            .service_rows()
            .into_iter()
            .map(|row| row.spec)
            .collect();
        match *index {
            Some(index) if index < list.len() => list[index] = service,
            _ => list.push(service),
        }
        self.action(list)
    }

    /// The open peer's list without the row at `index`, as the action to sign.
    pub(crate) fn remove_action(&self, index: usize) -> Option<AdminAction> {
        let rows = self.service_rows();
        if index >= rows.len() {
            return None;
        }
        let list = rows
            .into_iter()
            .filter(|row| row.index != index)
            .map(|row| row.spec)
            .collect();
        self.action(list)
    }

    /// A change was handed to the SSH agent.
    pub(crate) fn start(&mut self) {
        self.notice = None;
        self.error = None;
        if let Some((editor, _)) = &mut self.editor {
            editor.start_saving();
        }
    }

    /// Shows why a change did not go through: on the dialog when one is open, else above the
    /// list.
    pub(crate) fn refuse(&mut self, reason: String) {
        match &mut self.editor {
            Some((editor, _)) => editor.stop_saving(Some(reason)),
            None => self.error = Some(reason),
        }
    }

    /// Ends a change: on success the dialog closes and the page says what changed.
    pub(crate) fn finish(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.editor = None;
                self.notice = self.open.as_deref().map(strings::audit_services_changed);
            }
            Err(reason) => self.refuse(reason),
        }
    }

    fn action(&self, services: Vec<ServiceSpec>) -> Option<AdminAction> {
        Some(AdminAction::SetPeerServices {
            name: self.open.as_deref()?.parse().ok()?,
            services,
        })
    }
}

#[cfg(test)]
mod tests {
    use shared::{Protocol, Reachability, api::ApiError};

    use super::{
        super::{
            AdminDone, AdminRead, AdminRequest, Section, UNLOCK_LIFETIME_SECONDS,
            tests::{Fixture, refused, sample_peers},
        },
        *,
    };

    fn entry(peer: &str, name: &str, port: u16) -> ServiceEntry {
        ServiceEntry {
            peer: peer.parse().unwrap(),
            service: ServiceSpec {
                name: name.parse().unwrap(),
                protocol: Protocol::Tcp,
                port: port.try_into().unwrap(),
                level: Default::default(),
            },
            reachability: Reachability::NotChecked,
        }
    }

    fn sample_services() -> ServiceList {
        ServiceList {
            services: vec![
                entry("nas-04", "File share", 445),
                entry("desk-01", "Remote desktop", 3389),
                entry("nas-04", "Photos web app", 8080),
                entry("desk-01", "SSH", 22),
                entry("nas-04", "Media server", 8096),
            ],
        }
    }

    /// Unlocked, on the Services area with its lists read.
    fn on_services() -> Fixture {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Services);
        assert_eq!(admin.take_reads(), vec![AdminRead::Services]);
        assert!(admin.begin_load_services());
        admin.finish_load_services(Ok((sample_peers(), sample_services())));
        fixture
    }

    fn on_services_of(peer: &str) -> Fixture {
        let mut fixture = on_services();
        fixture.admin.open_peer_services(peer);
        fixture
    }

    fn sent_services(request: &AdminRequest) -> (String, Vec<ServiceSpec>) {
        let AdminAction::SetPeerServices { name, services } = &request.action else {
            panic!("not a services change: {:?}", request.action);
        };
        (name.to_string(), services.clone())
    }

    #[test]
    fn test_the_list_shows_every_peer_with_its_service_count() {
        let fixture = on_services();
        let admin = &fixture.admin;

        assert_eq!(admin.title(), "Admin · Services");
        let rows = admin.services.rows();
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            ["desk-01", "laptop-02", "nas-04", "phone-05"],
            "by address"
        );
        let nas = &rows[2];
        assert_eq!(nas.title(), "nas-04 · Node");
        assert_eq!(nas.detail(), "10.66.0.24 · 3 services");
        assert_eq!(
            nas.accessible_name(),
            "nas-04, Node, 10.66.0.24 · 3 services"
        );
        assert_eq!(rows[3].detail(), "10.66.0.26 · 0 services");
    }

    #[test]
    fn test_editing_a_service_signs_the_peers_whole_list() {
        let mut fixture = on_services_of("nas-04");
        let admin = &mut fixture.admin;
        assert_eq!(admin.section(), Section::PeerServices);
        assert_eq!(admin.title(), "Admin · Services of nas-04");
        let rows = admin.services.service_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].accessible_name(), "Photos web app, TCP 8080");
        assert_eq!(rows[1].options_name(), "More options for Photos web app");

        admin.open_service_editor(Some(1));
        let editor = admin.services.editor_mut().unwrap();
        assert_eq!(editor.name(), "Photos web app");
        editor.set_port("8081");
        let request = admin.begin_save_service().unwrap();
        assert!(admin.services.editor().unwrap().is_saving());
        assert_eq!(admin.begin_save_service(), None, "one change at a time");

        let (name, services) = sent_services(&request);
        assert_eq!(name, "nas-04");
        let ports: Vec<u16> = services.iter().map(|spec| spec.port.get()).collect();
        assert_eq!(ports, [445, 8081, 8096]);
        admin.finish_services_change(&Ok(AdminDone::Done));
        assert_eq!(admin.services.editor(), None, "the dialog closes");
        assert_eq!(
            admin.services.notice(),
            Some("Changed the services of nas-04")
        );
        assert_eq!(admin.take_reads(), vec![AdminRead::Services]);
    }

    #[test]
    fn test_add_and_remove_send_the_list_with_and_without_the_service() {
        let mut fixture = on_services_of("desk-01");
        let admin = &mut fixture.admin;

        admin.open_service_editor(None);
        let editor = admin.services.editor_mut().unwrap();
        editor.set_name("Web");
        editor.set_port("22");
        assert!(!editor.is_valid(), "TCP 22 is on desk-01's list already");
        assert!(editor.port_error().unwrap().contains("TCP 22"));
        editor.set_port("8080");
        let request = admin.begin_save_service().unwrap();
        assert_eq!(sent_services(&request).1.len(), 3);
        admin.finish_services_change(&Ok(AdminDone::Done));

        let request = admin.begin_remove_service(0).unwrap();
        let (_, left) = sent_services(&request);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name.as_str(), "SSH");
    }

    #[test]
    fn test_a_refusal_keeps_the_dialog_open_with_the_reason() {
        let mut fixture = on_services_of("nas-04");
        let admin = &mut fixture.admin;
        admin.open_service_editor(Some(0));
        admin.services.editor_mut().unwrap().set_name("Files");
        admin.begin_save_service().unwrap();

        admin.finish_services_change(&refused(ApiError::PeerNotFound {
            name: "nas-04".parse().unwrap(),
        }));

        let editor = admin.services.editor().unwrap();
        assert_eq!(
            editor.save_error(),
            Some("nas-04 is no longer on the server's peers list.")
        );
        assert!(!editor.is_saving());
        assert_eq!(admin.services.notice(), None);
        assert!(admin.can_change());
    }

    #[test]
    fn test_a_nodes_list_says_its_own_app_may_replace_it() {
        let mut fixture = on_services_of("desk-01");
        let admin = &mut fixture.admin;
        assert!(
            admin
                .services
                .node_note()
                .unwrap()
                .starts_with("If desk-01 runs GrouPN")
        );

        assert!(admin.back());
        assert_eq!(admin.section(), Section::Services);
        admin.open_peer_services("phone-05");
        assert_eq!(
            admin.services.node_note(),
            None,
            "a phone runs no app that announces"
        );
        assert!(admin.services.is_empty());
        assert_eq!(
            admin.services.empty_text(),
            "phone-05 announces no services."
        );

        assert!(admin.back());
        assert!(admin.back());
        assert_eq!(admin.section(), Section::Hub);
    }

    #[test]
    fn test_a_change_after_the_unlock_expired_sends_nothing() {
        let mut fixture = on_services_of("nas-04");
        fixture.clock.advance(UNLOCK_LIFETIME_SECONDS);
        let admin = &mut fixture.admin;
        admin.open_service_editor(Some(0));
        admin.services.editor_mut().unwrap().set_name("Files");

        assert_eq!(admin.begin_save_service(), None);

        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(admin.services.editor(), None, "locking closes the dialog");
        assert!(admin.can_change());
    }
}
