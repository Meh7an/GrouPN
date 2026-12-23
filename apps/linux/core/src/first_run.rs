//! First run's single page (design S5): choose or drop the bundle, review what the agent read
//! from it, then import. The same page serves the primary menu's Import Bundle and the Hubs
//! page's Add Hub, where the review says whether the bundle adds a hub or replaces one.

use contract::{AgentError, BundleHub, BundleSummary, Error};
use shared::{Profile, ProfileId, ProfileStatus};

use crate::{
    CallFailure,
    hubs::{self, HubState},
    names, strings,
};

/// The largest file taken as a bundle; real bundles are a few kilobytes.
pub const MAX_BUNDLE_BYTES: usize = 1024 * 1024;

/// The page a bundle file is chosen on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstRunStep {
    /// No file yet: drop or choose one.
    Choose,
    /// The agent described the file; review it, then import.
    Review,
    /// The file was refused, with the reason beside it.
    FileError,
}

/// What importing the reviewed bundle does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportKind {
    /// The device's first hub, or an agent before contract revision 25, which does not say.
    First,
    /// Another hub beside the ones here.
    Add(ProfileId),
    /// New keys and a new address for the hub `name`, which is here already.
    Replace {
        id: ProfileId,
        name: String,
        address_now: String,
    },
}

/// The hubs already here and the selected one's profile, which an import follows.
#[derive(Debug, Clone, Copy)]
pub struct HubsNow<'a> {
    pub hubs: &'a [ProfileStatus],
    /// How many hubs the device can hold; 0 when the agent does not say.
    pub max: u32,
    /// The profile in use, or the one the next connect uses.
    pub profile: Option<Profile>,
}

/// What the app sends with ImportBundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRequest {
    pub bundle: Vec<u8>,
    pub start_profile: Profile,
    pub connect: bool,
    /// The added hub's name; `None` lets the agent keep or make one.
    pub name: Option<String>,
    /// The added hub to connect once it is imported. That is a call of its own, so that a hub
    /// that cannot connect now is still added, and its row on the Hubs page says why it is off.
    pub connect_after: Option<ProfileId>,
}

/// The first-run page's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstRun {
    step: FirstRunStep,
    working: bool,
    bundle: Option<Vec<u8>>,
    file_name: String,
    device: String,
    address: String,
    start_profile: Profile,
    file_error: Option<String>,
    import_error: Option<String>,
    kind: ImportKind,
    name: String,
    selected: String,
    limit: Option<String>,
}

impl Default for FirstRun {
    fn default() -> Self {
        Self {
            step: FirstRunStep::Choose,
            working: false,
            bundle: None,
            file_name: String::new(),
            device: String::new(),
            address: String::new(),
            start_profile: Profile::Full,
            file_error: None,
            import_error: None,
            kind: ImportKind::First,
            name: String::new(),
            selected: String::new(),
            limit: None,
        }
    }
}

impl FirstRun {
    pub fn step(&self) -> FirstRunStep {
        self.step
    }

    /// Whether a preview or an import is on its way.
    pub fn is_working(&self) -> bool {
        self.working
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// The review's kind line; a bundle the agent previews is always a node's.
    pub fn kind(&self) -> &'static str {
        strings::KIND_NODE_THIS_COMPUTER
    }

    /// What importing the reviewed bundle does; [`ImportKind::First`] without one.
    pub fn import_kind(&self) -> &ImportKind {
        &self.kind
    }

    /// The page's title once a bundle is reviewed; `None` while the title is the one of the
    /// menu item that opened the page.
    pub fn title(&self) -> Option<String> {
        match &self.kind {
            ImportKind::First => None,
            ImportKind::Add(_) => Some(strings::ADD_HUB_TITLE.to_owned()),
            ImportKind::Replace { name, .. } => Some(strings::replace_hub(name)),
        }
    }

    /// The name the added hub gets, as typed.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_owned();
    }

    /// What is wrong with the added hub's name.
    pub fn name_error(&self) -> Option<String> {
        matches!(self.kind, ImportKind::Add(_))
            .then(|| hubs::name_problem(&self.name))
            .flatten()
    }

    /// What the import changes, above or below the bundle's facts; `None` for a first hub.
    pub fn hub_note(&self) -> Option<String> {
        match &self.kind {
            ImportKind::First => None,
            ImportKind::Add(_) => Some(match hubs::name_problem(&self.name) {
                None => strings::add_hub_note(&self.selected, self.name.trim()),
                Some(_) => strings::add_hub_note(&self.selected, strings::ADD_HUB_THIS),
            }),
            ImportKind::Replace { name, .. } => Some(strings::replace_hub_note(name)),
        }
    }

    /// Why the bundle's hub cannot be added; `None` while there is room for it.
    pub fn limit_note(&self) -> Option<&str> {
        self.limit.as_deref()
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// The profile to start with; Full by default.
    pub fn start_profile(&self) -> Profile {
        self.start_profile
    }

    pub fn set_start_profile(&mut self, profile: Profile) {
        self.start_profile = profile;
    }

    /// Why the file was refused, shown at the file.
    pub fn file_error(&self) -> Option<&str> {
        self.file_error.as_deref()
    }

    /// Why an import of a reviewed file failed.
    pub fn import_error(&self) -> Option<&str> {
        self.import_error.as_deref()
    }

    pub fn can_choose(&self) -> bool {
        !self.working
    }

    pub fn can_import(&self) -> bool {
        self.step == FirstRunStep::Review
            && !self.working
            && self.bundle.is_some()
            && self.limit.is_none()
            && self.name_error().is_none()
    }

    /// Goes back to the empty page.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes a file the user picked or dropped: its name and its content (`None` when it could
    /// not be read). Returns the bytes to preview, or `None` when the file is refused here.
    pub fn begin_load(&mut self, name: String, content: Option<Vec<u8>>) -> Option<Vec<u8>> {
        if self.working {
            return None;
        }
        self.bundle = None;
        self.file_name = name;
        self.import_error = None;
        let Some(content) = content else {
            self.refuse(strings::ERROR_FILE_UNREADABLE.to_owned());
            return None;
        };
        if content.is_empty() || content.len() > MAX_BUNDLE_BYTES {
            self.refuse(strings::error_not_a_bundle());
            return None;
        }
        self.working = true;
        Some(content)
    }

    /// Takes the agent's preview of the bytes `begin_load` returned, on a device that has the
    /// hubs `now`.
    pub fn finish_load(
        &mut self,
        bundle: Vec<u8>,
        answer: Result<BundleSummary, CallFailure>,
        now: HubsNow<'_>,
    ) {
        self.working = false;
        match answer {
            Ok(summary) => {
                self.take_hub(summary.hub.as_ref(), now);
                self.device = summary.peer.name().as_str().to_owned();
                self.address = summary.peer.address(summary.overlay).to_string();
                self.file_error = None;
                self.bundle = Some(bundle);
                self.step = FirstRunStep::Review;
            }
            Err(failure) => self.refuse(load_failure(&failure)),
        }
    }

    fn take_hub(&mut self, hub: Option<&BundleHub>, now: HubsNow<'_>) {
        self.kind = ImportKind::First;
        self.limit = None;
        let Some(hub) = hub else {
            return;
        };
        let Some(selected) = now.hubs.iter().find(|hub| hub.selected) else {
            return;
        };
        self.selected = selected.name.to_string();
        if let Some(here) = now.hubs.iter().find(|here| here.id == hub.id) {
            self.kind = ImportKind::Replace {
                id: here.id,
                name: here.name.to_string(),
                address_now: here.address.to_string(),
            };
            return;
        }
        self.kind = ImportKind::Add(hub.id);
        self.name = hub.name.to_string();
        let is_full = now.max > 0 && now.hubs.len() >= now.max as usize;
        self.limit = is_full.then(|| strings::hub_limit(now.max));
    }

    /// Starts an import of the reviewed bundle; `None` while it cannot import. `connect` is the
    /// button's choice for a new hub; a replaced one is left as `now` has it, which for the
    /// selected hub takes its profile and a connect, since the agent leaves it off.
    pub fn begin_import(&mut self, connect: bool, now: HubsNow<'_>) -> Option<ImportRequest> {
        if !self.can_import() {
            return None;
        }
        let bundle = self.bundle.clone()?;
        self.import_error = None;
        self.working = true;
        let request = ImportRequest {
            bundle,
            start_profile: self.start_profile,
            connect,
            name: None,
            connect_after: None,
        };
        Some(match &self.kind {
            ImportKind::First => request,
            ImportKind::Add(id) => ImportRequest {
                connect: false,
                name: Some(self.name.trim().to_owned()),
                connect_after: connect.then_some(*id),
                ..request
            },
            ImportKind::Replace { id, .. } => ImportRequest {
                start_profile: now.profile.unwrap_or(self.start_profile),
                connect: now
                    .hubs
                    .iter()
                    .any(|hub| hub.id == *id && hub.selected && HubState::of(hub) != HubState::Off),
                ..request
            },
        })
    }

    /// Takes the import's answer. Returns true once the bundle is imported.
    pub fn finish_import(&mut self, answer: Result<BundleSummary, CallFailure>) -> bool {
        self.working = false;
        match answer {
            Ok(_) => true,
            Err(CallFailure::Refused(error)) if is_about_the_file(&error) => {
                self.refuse(names::describe_refusal(&error));
                false
            }
            Err(CallFailure::Unavailable) => {
                self.import_error = Some(strings::error_service_not_running());
                false
            }
            Err(failure) => {
                self.import_error = Some(names::describe(&failure));
                false
            }
        }
    }

    fn refuse(&mut self, reason: String) {
        self.bundle = None;
        self.kind = ImportKind::First;
        self.limit = None;
        self.file_error = Some(reason);
        self.step = FirstRunStep::FileError;
    }
}

fn load_failure(failure: &CallFailure) -> String {
    match failure {
        CallFailure::Unavailable => strings::error_service_not_running(),
        CallFailure::Refused(error) => names::describe_refusal(error),
        CallFailure::Fault => strings::error_agent_failure(),
    }
}

fn is_about_the_file(error: &Error) -> bool {
    matches!(
        error,
        Error::Agent(AgentError::BundleForPhone { .. } | AgentError::BundleNotRecognized)
    )
}

#[cfg(test)]
mod tests {
    use shared::{DeviceKind, HostNumber, Peer, PeerName};

    use super::*;
    use crate::hubs::tests::{id, three};

    fn summary() -> BundleSummary {
        let name: PeerName = "laptop-07".parse().unwrap();
        let host = HostNumber::new(21).unwrap();
        BundleSummary {
            peer: Peer::new(name, DeviceKind::Node, host, Vec::new()).unwrap(),
            exits: vec![shared::Exit::Reality],
            overlay: shared::Overlay::DEFAULT,
            hub: None,
        }
    }

    const NO_HUBS: HubsNow<'static> = HubsNow {
        hubs: &[],
        max: 8,
        profile: None,
    };

    fn reviewed() -> FirstRun {
        reviewed_with(None, NO_HUBS)
    }

    /// A reviewed bundle of the hub in `slot`, by its default name.
    fn reviewed_with(hub: Option<(u8, &str)>, now: HubsNow<'_>) -> FirstRun {
        let mut page = FirstRun::default();
        let bytes = page
            .begin_load("laptop-07.groupn".to_owned(), Some(b"{}".to_vec()))
            .unwrap();
        let hub = hub.map(|(slot, name)| BundleHub {
            id: id(slot),
            name: name.parse().unwrap(),
            replaces: now.hubs.iter().any(|hub| hub.id == id(slot)),
        });
        let summary = BundleSummary { hub, ..summary() };
        page.finish_load(bytes, Ok(summary), now);
        page
    }

    fn now(hubs: &[ProfileStatus]) -> HubsNow<'_> {
        HubsNow {
            hubs,
            max: 8,
            profile: Some(Profile::Internet),
        }
    }

    #[test]
    fn test_first_hub_keeps_the_page_as_it_was() {
        let page = reviewed_with(Some((0, "hub-66")), NO_HUBS);

        assert_eq!(page.import_kind(), &ImportKind::First);
        assert_eq!(page.title(), None);
        assert_eq!(page.hub_note(), None);
    }

    #[test]
    fn test_another_hub_is_added_under_its_name_then_connected() {
        let hubs = three();
        let mut page = reviewed_with(Some((5, "hub-71")), now(&hubs));
        assert_eq!(page.title().as_deref(), Some("Add Hub"));
        assert_eq!(page.name(), "hub-71");
        assert_eq!(
            page.hub_note().as_deref(),
            Some(
                "home stays your selected hub. hub-71 carries only its own LAN until you select \
                 it or a rule uses it."
            )
        );

        page.set_name("Berlin office");
        assert!(!page.can_import());
        assert_eq!(
            page.name_error().as_deref(),
            Some("A name can't contain spaces. Try berlin-office.")
        );
        page.set_name("berlin");
        let request = page.begin_import(true, now(&hubs)).unwrap();

        assert_eq!(request.name.as_deref(), Some("berlin"));
        assert!(!request.connect, "the connect is a call of its own");
        assert_eq!(request.connect_after, Some(id(5)));
    }

    #[test]
    fn test_add_only_leaves_the_hub_off() {
        let hubs = three();
        let mut page = reviewed_with(Some((5, "hub-71")), now(&hubs));
        let request = page.begin_import(false, now(&hubs)).unwrap();

        assert!(!request.connect);
        assert_eq!(request.connect_after, None);
    }

    #[test]
    fn test_replacing_a_hub_names_it_and_leaves_it_as_it_was() {
        let hubs = three();
        let mut page = reviewed_with(Some((1, "office")), now(&hubs));
        assert_eq!(page.title().as_deref(), Some("Replace office"));
        assert_eq!(
            page.import_kind(),
            &ImportKind::Replace {
                id: id(1),
                name: "office".to_owned(),
                address_now: "10.67.0.21".to_owned(),
            }
        );
        assert!(page.hub_note().unwrap().contains("already has office"));

        let request = page.begin_import(true, now(&hubs)).unwrap();
        assert_eq!(request.name, None, "a name would rename it");
        assert!(!request.connect, "the agent keeps it as it is");
    }

    #[test]
    fn test_replacing_the_selected_hub_keeps_its_profile_and_connection() {
        let mut hubs = three();
        let mut page = reviewed_with(Some((0, "home")), now(&hubs));
        let up = page.clone().begin_import(false, now(&hubs)).unwrap();
        hubs[0].connection = shared::ConnectionState::Off;
        let off = page.begin_import(true, now(&hubs)).unwrap();

        assert!(up.connect);
        assert_eq!(up.start_profile, Profile::Internet);
        assert!(!off.connect);
    }

    #[test]
    fn test_a_full_device_replaces_but_does_not_add() {
        let hubs = three();
        let full = HubsNow {
            max: 3,
            ..now(&hubs)
        };
        let add = reviewed_with(Some((5, "hub-71")), full);
        let replace = reviewed_with(Some((1, "office")), full);

        assert!(!add.can_import());
        assert!(add.limit_note().unwrap().contains("3 hubs at most"));
        assert!(replace.can_import());
        assert_eq!(replace.limit_note(), None);
    }

    #[test]
    fn test_load_then_review_shows_device_and_address() {
        let page = reviewed();

        assert_eq!(page.step(), FirstRunStep::Review);
        assert_eq!(page.device(), "laptop-07");
        assert_eq!(page.address(), "10.66.0.21");
        assert_eq!(page.kind(), "Node, this computer");
        assert!(page.can_import());
    }

    #[test]
    fn test_load_refuses_unreadable_empty_and_huge_files_without_a_call() {
        let mut page = FirstRun::default();

        assert_eq!(page.begin_load("a".to_owned(), None), None);
        assert_eq!(
            page.file_error(),
            Some("This file can't be read. Choose another copy of the bundle.")
        );
        assert_eq!(page.begin_load("b".to_owned(), Some(Vec::new())), None);
        assert_eq!(page.step(), FirstRunStep::FileError);
        let huge = vec![b'x'; MAX_BUNDLE_BYTES + 1];
        assert_eq!(page.begin_load("c".to_owned(), Some(huge)), None);
        assert!(!page.is_working());
    }

    #[test]
    fn test_phone_bundle_is_refused_at_the_file() {
        let mut page = FirstRun::default();
        let bytes = page
            .begin_load("phone-03.groupn".to_owned(), Some(b"{}".to_vec()))
            .unwrap();
        let phone = Error::Agent(AgentError::BundleForPhone {
            name: "phone-03".parse().unwrap(),
        });
        page.finish_load(bytes, Err(CallFailure::Refused(phone)), NO_HUBS);

        assert_eq!(page.step(), FirstRunStep::FileError);
        assert!(page.file_error().unwrap().contains("Import it on phone-03"));
        assert!(!page.can_import());
    }

    #[test]
    fn test_preview_without_service_says_it_is_not_running() {
        let mut page = FirstRun::default();
        let bytes = page
            .begin_load("x".to_owned(), Some(b"{}".to_vec()))
            .unwrap();
        page.finish_load(bytes, Err(CallFailure::Unavailable), NO_HUBS);

        assert!(
            page.file_error()
                .unwrap()
                .contains("isn't running on this device")
        );
    }

    #[test]
    fn test_import_sends_the_reviewed_bundle_with_the_start_profile() {
        let mut page = reviewed();
        page.set_start_profile(Profile::Lan);
        let request = page.begin_import(true, NO_HUBS).unwrap();

        assert_eq!(request.bundle, b"{}".to_vec());
        assert_eq!(request.start_profile, Profile::Lan);
        assert!(request.connect);
        assert!(page.is_working());
        assert_eq!(page.begin_import(true, NO_HUBS), None);
        assert!(page.finish_import(Ok(summary())));
    }

    #[test]
    fn test_import_error_not_about_the_file_stays_on_review() {
        let mut page = reviewed();
        page.begin_import(false, NO_HUBS).unwrap();
        let busy = Error::Agent(AgentError::Busy);

        assert!(!page.finish_import(Err(CallFailure::Refused(busy))));
        assert_eq!(page.step(), FirstRunStep::Review);
        assert_eq!(
            page.import_error(),
            Some("GrouPN is busy with another change. Try again in a moment.")
        );
        assert!(page.can_import());
    }

    #[test]
    fn test_reset_forgets_the_file_and_the_profile() {
        let mut page = reviewed();
        page.set_start_profile(Profile::Internet);
        page.reset();

        assert_eq!(page, FirstRun::default());
        assert_eq!(page.start_profile(), Profile::Full);
    }
}
