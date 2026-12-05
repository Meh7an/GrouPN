//! The window's root: which page it shows, from the agent's status stream and the user's moves.

use shared::AgentStatus;

use crate::{first_run::FirstRun, status::StatusModel};

/// What the main window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Before the agent's first answer.
    Starting,
    /// The agent does not answer: "Can't reach the GrouPN service".
    Unreachable,
    /// No profile imported yet.
    FirstRun,
    /// The views: Status now, Peers, Services and Rules in M5.x.
    Main,
    /// The primary menu's Import Bundle: first run's page as a secondary page with Back.
    ImportBundle,
}

/// The app's state: the page, the Status view's model and the first-run page.
#[derive(Debug)]
pub struct Shell {
    pub status: StatusModel,
    pub first_run: FirstRun,
    page: Page,
}

impl Shell {
    pub fn new(status: StatusModel) -> Self {
        Self {
            status,
            first_run: FirstRun::default(),
            page: Page::Starting,
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// The view switcher and the primary menu show on the views only.
    pub fn is_switcher_visible(&self) -> bool {
        self.page == Page::Main
    }

    pub fn can_show_import(&self) -> bool {
        self.page == Page::Main
    }

    /// Takes a status from the agent's stream.
    pub fn on_status(&mut self, status: AgentStatus) {
        let has_profile = status.selection.is_some();
        self.status.apply(status);
        if !has_profile {
            if self.page != Page::FirstRun {
                self.first_run.reset();
                self.page = Page::FirstRun;
            }
        } else if self.page != Page::ImportBundle {
            self.page = Page::Main;
        }
    }

    /// The stream ended or never started; the agent is asked again later.
    pub fn on_unreachable(&mut self) {
        self.status.set_unreachable();
        self.page = Page::Unreachable;
    }

    /// Opens Import Bundle from the views.
    pub fn show_import(&mut self) {
        if self.can_show_import() {
            self.first_run.reset();
            self.page = Page::ImportBundle;
        }
    }

    /// Leaves Import Bundle (Back, Escape, or an import that went through).
    pub fn back(&mut self) {
        if self.page == Page::ImportBundle {
            self.page = Page::Main;
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::{ConnectionState, Routes};

    use super::*;
    use crate::status::tests::{FixedTime, first_run_status, status};

    fn shell() -> Shell {
        Shell::new(StatusModel::new(Box::new(FixedTime)))
    }

    fn ready() -> AgentStatus {
        status(ConnectionState::Off, Routes::default())
    }

    #[test]
    fn test_starts_on_starting_then_follows_the_profile() {
        let mut shell = shell();
        assert_eq!(shell.page(), Page::Starting);

        shell.on_status(first_run_status());
        assert_eq!(shell.page(), Page::FirstRun);
        assert!(!shell.is_switcher_visible());

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::Main);
        assert!(shell.is_switcher_visible());
    }

    #[test]
    fn test_unreachable_then_back_to_main_on_the_next_status() {
        let mut shell = shell();
        shell.on_status(ready());
        shell.on_unreachable();

        assert_eq!(shell.page(), Page::Unreachable);
        assert!(!shell.status.is_reachable());

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_import_bundle_stays_open_across_statuses_until_back() {
        let mut shell = shell();
        shell.on_status(ready());
        shell.show_import();
        assert_eq!(shell.page(), Page::ImportBundle);

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::ImportBundle);

        shell.back();
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_import_bundle_only_from_the_views() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.show_import();

        assert_eq!(shell.page(), Page::FirstRun);
    }

    #[test]
    fn test_first_run_page_resets_when_entered_but_not_on_each_status() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.first_run.begin_load("x".to_owned(), None);
        shell.on_status(first_run_status());
        assert!(shell.first_run.file_error().is_some());

        shell.on_status(ready());
        shell.on_status(first_run_status());
        assert_eq!(shell.first_run.file_error(), None);
    }
}
