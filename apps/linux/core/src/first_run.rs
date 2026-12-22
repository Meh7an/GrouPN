//! First run's single page (design S5): choose or drop the bundle, review what the agent read
//! from it, then import. The same page serves the primary menu's Import Bundle.

use contract::{AgentError, BundleSummary, Error};
use shared::Profile;

use crate::{CallFailure, names, strings};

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

/// What the app sends with ImportBundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRequest {
    pub bundle: Vec<u8>,
    pub start_profile: Profile,
    pub connect: bool,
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
        self.step == FirstRunStep::Review && !self.working && self.bundle.is_some()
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

    /// Takes the agent's preview of the bytes `begin_load` returned.
    pub fn finish_load(&mut self, bundle: Vec<u8>, answer: Result<BundleSummary, CallFailure>) {
        self.working = false;
        match answer {
            Ok(summary) => {
                self.device = summary.peer.name().as_str().to_owned();
                self.address = summary.peer.address(summary.overlay).to_string();
                self.file_error = None;
                self.bundle = Some(bundle);
                self.step = FirstRunStep::Review;
            }
            Err(failure) => self.refuse(load_failure(&failure)),
        }
    }

    /// Starts an import of the reviewed bundle; `None` while it cannot import.
    pub fn begin_import(&mut self, connect: bool) -> Option<ImportRequest> {
        if !self.can_import() {
            return None;
        }
        let bundle = self.bundle.clone()?;
        self.import_error = None;
        self.working = true;
        Some(ImportRequest {
            bundle,
            start_profile: self.start_profile,
            connect,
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

    fn summary() -> BundleSummary {
        let name: PeerName = "laptop-07".parse().unwrap();
        let host = HostNumber::new(21).unwrap();
        BundleSummary {
            peer: Peer::new(name, DeviceKind::Node, host, Vec::new()).unwrap(),
            exits: vec![shared::Exit::Reality],
            overlay: shared::Overlay::DEFAULT,
        }
    }

    fn reviewed() -> FirstRun {
        let mut page = FirstRun::default();
        let bytes = page
            .begin_load("laptop-07.groupn".to_owned(), Some(b"{}".to_vec()))
            .unwrap();
        page.finish_load(bytes, Ok(summary()));
        page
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
        page.finish_load(bytes, Err(CallFailure::Refused(phone)));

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
        page.finish_load(bytes, Err(CallFailure::Unavailable));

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
        let request = page.begin_import(true).unwrap();

        assert_eq!(request.bundle, b"{}".to_vec());
        assert_eq!(request.start_profile, Profile::Lan);
        assert!(request.connect);
        assert!(page.is_working());
        assert_eq!(page.begin_import(true), None);
        assert!(page.finish_import(Ok(summary())));
    }

    #[test]
    fn test_import_error_not_about_the_file_stays_on_review() {
        let mut page = reviewed();
        page.begin_import(false).unwrap();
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
