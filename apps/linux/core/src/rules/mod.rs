//! The Rules view (design/screens/ScreenRules.dc.html): both lists as one, most specific first,
//! with Always and Never tags, a filter, add, edit, move, remove, and import and export of a
//! rules file. The agent applies the rules in every state, so the view works while off and down
//! too; a line on top says what the rules do now. After each change the app reads the lists
//! again, so the view always shows them as the agent keeps them.

mod editor;
mod import;
mod row;
pub mod text;
mod through;

/// A rules file the agent hands over to save: a suggested name and the content.
pub use contract::v1::ExportedFile;
use shared::{
    AgentStatus, AppEnforcement, AppId, ConnectionState, DomainMatch, ProfileId, ProfileStatus,
    RouteState, RoutingRule, RuleListKind, RuleLists, most_specific_first,
};

use self::row::RowHub;
pub use self::{
    editor::{LISTS, MATCHES, RuleEditor},
    import::{ImportReport, RuleImportPreview, reason},
    row::{AppRowText, RowProblem, RuleRow},
    through::Through,
};
use crate::{
    CallFailure,
    apps::picker::AppPicker,
    hubs::{self, RuleHub, rule_hub},
    names, strings,
};

/// The largest rules file the app reads, as the agent takes; real ones are a few kilobytes.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

/// Which rules the view lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RuleFilter {
    #[default]
    All,
    Always,
    Never,
    Apps,
}

impl RuleFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Always, Self::Never, Self::Apps];

    /// The filter's name in the view's toggle group.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Always => "always",
            Self::Never => "never",
            Self::Apps => "apps",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.key() == key)
    }

    fn shows(self, rule: &RoutingRule, list: RuleListKind) -> bool {
        match self {
            Self::All => true,
            Self::Always => list == RuleListKind::Always,
            Self::Never => list == RuleListKind::Never,
            Self::Apps => matches!(rule, RoutingRule::App(_)),
        }
    }
}

/// The note above the rules while any app rule exists: how far this device applies them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppsNote {
    pub text: String,
    /// The rules are saved only: the note shows as a warning.
    pub is_warning: bool,
}

/// A change to the lists, for the app to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleChange {
    Add {
        list: RuleListKind,
        value: String,
        domain_match: DomainMatch,
        /// The id of the hub it goes through; `None` for the selected one.
        through: Option<String>,
    },
    Update {
        rule: RoutingRule,
        list: RuleListKind,
        value: String,
        domain_match: DomainMatch,
        /// The id of the hub it goes through now, empty for the selected one; `None` leaves it.
        through: Option<String>,
    },
    Remove(RoutingRule),
    /// A rules file, imported for real.
    Import(Vec<u8>),
}

/// The agent's answer to a change, and the lists read after a change it kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeAnswer {
    /// What an import did; `None` for the other changes.
    pub change: Result<Option<ImportReport>, CallFailure>,
    /// `None` when the change was refused, so nothing was read.
    pub lists: Option<Result<RuleLists, CallFailure>>,
}

/// How saving an exported rules file went, from the save dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    Cancelled,
    Failed,
}

/// The view's state: the lists as the agent keeps them, the change in flight, and the open
/// dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesModel {
    saved: RuleLists,
    pub filter: RuleFilter,
    state_line: String,
    bypassed: bool,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    editor: Option<RuleEditor>,
    preview: Option<RuleImportPreview>,
    picker: Option<AppPicker>,
    app_enforcement: AppEnforcement,
    not_enforceable: Vec<AppId>,
    /// The apps that prefer adapters of their own.
    with_adapters: Vec<AppId>,
    /// By slot, as every list of hubs.
    hubs: Vec<ProfileStatus>,
}

impl RulesModel {
    /// The lists as the agent keeps them.
    pub fn lists(&self) -> &RuleLists {
        &self.saved
    }

    /// The rows the filter shows, most specific first.
    pub fn rows(&self) -> Vec<RuleRow> {
        let ordered = most_specific_first(&self.saved);
        ordered
            .iter()
            .filter(|entry| self.filter.shows(entry.rule, entry.list))
            .map(|entry| {
                let overridden = ordered
                    .iter()
                    .find(|other| {
                        other.list != entry.list && text::overrides(entry.rule, other.rule)
                    })
                    .map(|other| other.rule);
                let hub = self.row_hub(entry.list, entry.via);
                RuleRow::new(entry.rule, entry.list, overridden, &hub)
            })
            .collect()
    }

    /// What a rule's row says of its hub: with one hub nothing, unless the rule names another
    /// that was removed.
    fn row_hub(&self, list: RuleListKind, via: Option<ProfileId>) -> RowHub {
        let has_several = self.hubs.len() > 1;
        match via.map(|via| rule_hub(&self.hubs, via)) {
            _ if self.hubs.is_empty() || list == RuleListKind::Never => RowHub::Unsaid,
            None if has_several => RowHub::Selected,
            Some(hub) if has_several || hub == RuleHub::Removed => RowHub::Named(hub),
            _ => RowHub::Unsaid,
        }
    }

    /// The filter's labels: "All · 5", "Always · 3", "Never · 2", "Apps · 1".
    pub fn label(&self, filter: RuleFilter) -> String {
        let always = self.saved.list(RuleListKind::Always).len();
        let never = self.saved.list(RuleListKind::Never).len();
        match filter {
            RuleFilter::All => strings::rules_filter_all(always + never),
            RuleFilter::Always => strings::rules_filter_always(always),
            RuleFilter::Never => strings::rules_filter_never(never),
            RuleFilter::Apps => strings::rules_filter_apps(self.app_count()),
        }
    }

    fn app_count(&self) -> usize {
        self.app_ids().len()
    }

    /// The note above the rules while any app rule exists; `None` without one.
    pub fn apps_note(&self) -> Option<AppsNote> {
        if self.app_count() == 0 {
            return None;
        }
        Some(match self.app_enforcement {
            AppEnforcement::Exact => AppsNote {
                text: strings::apps_note_linux(),
                is_warning: false,
            },
            AppEnforcement::BestEffort => AppsNote {
                text: strings::APPS_BEST_EFFORT.to_owned(),
                is_warning: false,
            },
            AppEnforcement::NotYet => AppsNote {
                text: strings::APPS_NOT_YET.to_owned(),
                is_warning: true,
            },
        })
    }

    /// Whether the agent says it cannot apply a rule for this app at all.
    pub fn is_not_enforceable(&self, app: &AppId) -> bool {
        self.not_enforceable.contains(app)
    }

    /// What the rules do in the current state, as the line on top says it.
    pub fn state_line(&self) -> &str {
        &self.state_line
    }

    /// The VPN is down, so always rules go direct: the line shows as a warning.
    pub fn is_bypassed(&self) -> bool {
        self.bypassed
    }

    /// Whether lists were read since the app started.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// A read or a change is in flight.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Why the last read or change failed; `None` after one that worked.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What the last import or export did, until the next change.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The first read is in flight: the view shows it is loading.
    pub fn is_first_load(&self) -> bool {
        self.busy && !self.loaded
    }

    pub fn can_edit(&self) -> bool {
        self.loaded && !self.busy
    }

    /// Both lists are empty: the view shows its empty page.
    pub fn is_empty(&self) -> bool {
        self.loaded && self.saved.is_empty()
    }

    pub fn has_rows(&self) -> bool {
        LISTS.into_iter().any(|list| {
            self.saved
                .list(list)
                .iter()
                .any(|rule| self.filter.shows(rule, list))
        })
    }

    /// The filter shows once lists were read and hold a rule.
    pub fn is_filter_shown(&self) -> bool {
        self.loaded && !self.saved.is_empty()
    }

    /// Rules exist, but none in the chosen list.
    pub fn is_filtered_empty(&self) -> bool {
        self.is_filter_shown() && !self.has_rows()
    }

    /// What shows in place of the rows the filter hides: Apps is not a list.
    pub fn filtered_empty_text(&self) -> &'static str {
        match self.filter {
            RuleFilter::Apps => strings::RULES_APPS_EMPTY,
            RuleFilter::All | RuleFilter::Always | RuleFilter::Never => {
                strings::RULES_FILTERED_EMPTY
            }
        }
    }

    /// No read worked yet: the view shows the error with Try Again.
    pub fn is_load_failed(&self) -> bool {
        !self.loaded && self.error.is_some()
    }

    /// Follows the agent's status: the line on top. Returns true when the agent's rule counts
    /// differ from the lists shown, such as after a change from the command line, so the app
    /// reads them again.
    pub fn apply(&mut self, status: &AgentStatus) -> bool {
        self.app_enforcement = status.app_rules.enforcement;
        self.not_enforceable
            .clone_from(&status.app_rules.not_enforceable);
        self.with_adapters = status
            .adapter_exceptions
            .iter()
            .map(|exception| exception.app.clone())
            .collect();
        self.hubs = hubs::in_order(&status.profiles);
        let selected = self.hubs.iter().find(|hub| hub.selected);
        let down = matches!(status.connection, ConnectionState::Down { .. });
        self.bypassed = down || status.routes.always == Some(RouteState::Bypassed);
        self.state_line = match &status.connection {
            _ if self.bypassed => strings::RULES_LINE_DOWN.to_owned(),
            ConnectionState::Connected { selection, .. } => {
                let profile = names::profile(selection.profile);
                match selected.filter(|_| self.hubs.len() > 1) {
                    Some(hub) => strings::rules_line_connected_to(hub.name.as_str(), profile),
                    None => strings::rules_line_connected(profile),
                }
            }
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => {
                strings::RULES_LINE_CONNECTING.to_owned()
            }
            ConnectionState::Off | ConnectionState::Down { .. } => {
                strings::RULES_LINE_OFF.to_owned()
            }
        };
        self.loaded && !self.busy && status.rules != self.saved.counts()
    }

    /// The agent went away: its dialogs close.
    pub fn set_unreachable(&mut self) {
        self.editor = None;
        self.preview = None;
        self.picker = None;
    }

    /// Opens the Add an App Rule dialog, adding to the list the filter shows.
    pub fn open_picker(&mut self) {
        let picker = AppPicker::new(self.start_list(), Through::new(&self.hubs, None));
        self.picker = Some(picker.named_as(self.with_adapters.clone()));
    }

    /// The apps the rules name.
    pub fn app_ids(&self) -> Vec<AppId> {
        LISTS
            .into_iter()
            .flat_map(|list| self.saved.list(list))
            .filter_map(|rule| match rule {
                RoutingRule::App(app) => Some(app.id().clone()),
                _ => None,
            })
            .collect()
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    pub fn picker(&self) -> Option<&AppPicker> {
        self.picker.as_ref()
    }

    pub fn picker_mut(&mut self) -> Option<&mut AppPicker> {
        self.picker.as_mut()
    }

    /// Adds the dialog's app: returns the change to send, or `None` with nothing chosen (the
    /// dialog says so) or while another change is in flight.
    pub fn begin_add_app(&mut self) -> Option<RuleChange> {
        let picker = self.picker.as_mut()?;
        let (list, value) = picker.begin()?;
        let through = picker.through().and_then(Through::value);
        let change = self.begin_change(RuleChange::Add {
            list,
            value,
            domain_match: DomainMatch::WithSubdomains,
            through,
        })?;
        if let Some(picker) = &mut self.picker {
            picker.start_saving();
        }
        Some(change)
    }

    /// Starts a read of the lists: false while a change is in flight.
    pub fn begin_load(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.error = None;
        true
    }

    pub fn finish_load(&mut self, answer: Result<RuleLists, CallFailure>) {
        self.busy = false;
        self.take_lists(answer);
    }

    /// Opens the Add Rule dialog, or the Edit dialog for `rule`.
    pub fn open_editor(&mut self, rule: Option<&RoutingRule>) {
        let row = rule.and_then(|rule| {
            let list = self.saved.find(rule)?;
            Some(RuleRow::new(rule, list, None, &RowHub::Unsaid))
        });
        if rule.is_some() && row.is_none() {
            return;
        }
        let others = most_specific_first(&self.saved)
            .into_iter()
            .filter(|other| Some(other.rule) != rule)
            .map(|other| (other.rule.clone(), other.list))
            .collect();
        let via = rule.and_then(|rule| self.saved.via(rule));
        self.editor = Some(RuleEditor::new(
            row.as_ref(),
            self.start_list(),
            others,
            Through::new(&self.hubs, via),
        ));
    }

    /// The list a new rule goes to: the one the filter shows, else Always.
    fn start_list(&self) -> RuleListKind {
        match self.filter {
            RuleFilter::Never => RuleListKind::Never,
            RuleFilter::All | RuleFilter::Always | RuleFilter::Apps => RuleListKind::Always,
        }
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
    }

    pub fn editor(&self) -> Option<&RuleEditor> {
        self.editor.as_ref()
    }

    pub fn editor_mut(&mut self) -> Option<&mut RuleEditor> {
        self.editor.as_mut()
    }

    /// Adds the dialog's rule, or puts it in place of the one it edits: returns the change to
    /// send, or `None` while the value is not valid or another change is in flight.
    pub fn begin_save_editor(&mut self) -> Option<RuleChange> {
        let editor = self.editor.as_ref().filter(|editor| !editor.saving)?;
        let value = editor.build()?;
        let (list, domain_match) = (editor.list(), editor.domain_match());
        let through = editor.through().and_then(Through::value);
        let change = match editor.editing() {
            Some(rule) => RuleChange::Update {
                rule: rule.clone(),
                list,
                value,
                domain_match,
                through,
            },
            None => RuleChange::Add {
                list,
                value,
                domain_match,
                through,
            },
        };
        let change = self.begin_change(change)?;
        if let Some(editor) = &mut self.editor {
            editor.saving = true;
            editor.save_error = None;
        }
        Some(change)
    }

    /// Moves a rule to the end of the other list.
    pub fn begin_move(&mut self, rule: &RoutingRule) -> Option<RuleChange> {
        let list = self.saved.find(rule)?;
        self.begin_change(RuleChange::Update {
            rule: rule.clone(),
            list: text::other(list),
            value: rule.to_string(),
            domain_match: text::domain_match(rule),
            through: None,
        })
    }

    /// Removes a rule at once; it asks nothing, as the design draws it.
    pub fn begin_remove(&mut self, rule: &RoutingRule) -> Option<RuleChange> {
        self.saved.find(rule)?;
        self.begin_change(RuleChange::Remove(rule.clone()))
    }

    /// Takes the agent's answer to a change. Returns true when it kept the change: the dialog
    /// that sent it closes. On a refusal the dialog stays open with the reason.
    pub fn finish_change(&mut self, answer: ChangeAnswer) -> bool {
        self.busy = false;
        let kept = match answer.change {
            Ok(imported) => {
                if let Some(imported) = imported {
                    self.notice = Some(imported.notice());
                }
                true
            }
            Err(failure) => {
                self.error = Some(names::describe(&failure));
                false
            }
        };
        if self.editor.as_ref().is_some_and(|editor| editor.saving) {
            if kept {
                self.editor = None;
            } else if let Some(editor) = &mut self.editor {
                editor.saving = false;
                editor.save_error = self.error.clone();
            }
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.importing)
        {
            self.preview = None;
        }
        if self.picker.as_ref().is_some_and(AppPicker::is_saving) {
            if kept {
                self.picker = None;
            } else if let Some(picker) = &mut self.picker {
                picker.fail(self.error.clone());
            }
        }
        if let Some(lists) = answer.lists {
            self.take_lists(lists);
        }
        kept
    }

    /// Checks a picked rules file before the agent sees it. Returns the content for the dry
    /// run, or `None` when the file can't be a rules file, which sets the error. `content` is
    /// `None` when the file could not be read.
    pub fn begin_preview(&mut self, content: Option<Vec<u8>>) -> Option<Vec<u8>> {
        if !self.can_edit() {
            return None;
        }
        self.notice = None;
        let refused = match &content {
            None => Some(strings::ERROR_RULES_FILE_UNREADABLE),
            Some(bytes) if bytes.is_empty() => Some(strings::ERROR_RULES_FILE_EMPTY),
            Some(bytes) if bytes.len() > MAX_FILE_BYTES => {
                Some(strings::ERROR_RULES_FILE_TOO_LARGE)
            }
            Some(_) => None,
        };
        if let Some(refused) = refused {
            self.error = Some(refused.to_owned());
            return None;
        }
        self.busy = true;
        self.error = None;
        content
    }

    /// Takes the agent's dry run of `content`: the preview opens, or the error says why not.
    pub fn finish_preview(
        &mut self,
        file_name: &str,
        content: Vec<u8>,
        answer: Result<ImportReport, CallFailure>,
    ) {
        self.busy = false;
        match answer {
            Ok(report) => {
                self.preview = Some(RuleImportPreview::new(file_name, content, &report));
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    pub fn preview(&self) -> Option<&RuleImportPreview> {
        self.preview.as_ref()
    }

    pub fn close_preview(&mut self) {
        self.preview = None;
    }

    /// Imports the previewed file: returns the change to send, or `None` when it adds nothing
    /// or another change is in flight.
    pub fn begin_import(&mut self) -> Option<RuleChange> {
        let content = self
            .preview
            .as_ref()
            .filter(|preview| preview.can_import())?
            .content
            .clone();
        let change = self.begin_change(RuleChange::Import(content))?;
        if let Some(preview) = &mut self.preview {
            preview.importing = true;
        }
        Some(change)
    }

    /// Starts an export: false while another change is in flight.
    pub fn begin_export(&mut self) -> bool {
        if !self.can_edit() {
            return false;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        true
    }

    /// Takes the agent's rules file: returns it for the save dialog, which keeps the view busy
    /// until [`Self::finish_save`].
    pub fn finish_export(
        &mut self,
        answer: Result<ExportedFile, CallFailure>,
    ) -> Option<ExportedFile> {
        match answer {
            Ok(file) => Some(file),
            Err(failure) => {
                self.busy = false;
                self.error = Some(names::describe(&failure));
                None
            }
        }
    }

    pub fn finish_save(&mut self, outcome: SaveOutcome) {
        self.busy = false;
        match outcome {
            SaveOutcome::Saved => self.notice = Some(strings::RULES_EXPORTED.to_owned()),
            SaveOutcome::Failed => self.error = Some(strings::ERROR_RULES_NOT_SAVED.to_owned()),
            SaveOutcome::Cancelled => {}
        }
    }

    fn begin_change(&mut self, change: RuleChange) -> Option<RuleChange> {
        if !self.can_edit() {
            return None;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        Some(change)
    }

    fn take_lists(&mut self, answer: Result<RuleLists, CallFailure>) {
        match answer {
            Ok(lists) => {
                self.saved = lists;
                self.loaded = true;
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::{Routes, RuleCounts, RuleImport};

    use super::*;
    use crate::{
        hubs::tests::{DOWN, UP, id, rules_via, three},
        status::tests::{FULL, SINCE, status},
    };

    /// The report on a file without adapters.
    fn of_rules(rules: RuleImport) -> ImportReport {
        ImportReport {
            rules,
            adapters: 0,
            apps: 0,
        }
    }

    fn parse(value: &str) -> RoutingRule {
        RoutingRule::parse(value, DomainMatch::WithSubdomains).unwrap()
    }

    fn sample() -> RuleLists {
        fake_agent::Scenario::Rules.rules()
    }

    fn lists(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (list, values) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for value in values {
                lists.add(list, parse(value)).unwrap();
            }
        }
        lists
    }

    fn loaded_with(lists: RuleLists) -> RulesModel {
        let mut model = RulesModel::default();
        assert!(model.begin_load());
        model.finish_load(Ok(lists));
        model
    }

    fn loaded() -> RulesModel {
        loaded_with(sample())
    }

    fn row<'a>(rows: &'a [RuleRow], value: &str) -> &'a RuleRow {
        rows.iter().find(|row| row.value == value).unwrap()
    }

    /// What the agent does with a change, on `lists`, with the lists read after it.
    fn agent(lists: &mut RuleLists, change: RuleChange) -> ChangeAnswer {
        let set_through = |lists: &mut RuleLists, rule: &RoutingRule, through: Option<String>| {
            if let Some(hub) = through {
                lists.set_via(rule, hub.parse().ok());
            }
        };
        let result = match change {
            RuleChange::Add {
                list,
                value,
                domain_match,
                through,
            } => {
                let rule = RoutingRule::parse(&value, domain_match).unwrap();
                lists.add(list, rule.clone()).unwrap();
                set_through(lists, &rule, through);
                None
            }
            RuleChange::Update {
                rule,
                list,
                value,
                domain_match,
                through,
            } => {
                let new = RoutingRule::parse(&value, domain_match).unwrap();
                lists.replace(&rule, list, new.clone()).unwrap().unwrap();
                set_through(lists, &new, through);
                None
            }
            RuleChange::Remove(rule) => {
                lists.remove(&rule).unwrap();
                None
            }
            RuleChange::Import(content) => Some(of_rules(lists.import(&content))),
        };
        ChangeAnswer {
            change: Ok(result),
            lists: Some(Ok(lists.clone())),
        }
    }

    /// A model that read `lists` on a device with `hubs`, connected in Full.
    fn with_hubs(lists: RuleLists, hubs: Vec<ProfileStatus>) -> RulesModel {
        let mut model = loaded_with(lists);
        let mut status = status(UP, Routes::default());
        status.profiles = hubs;
        model.apply(&status);
        model
    }

    #[test]
    fn test_rows_say_which_hub_a_rule_goes_through() {
        let mut lists = rules_via(&[
            ("example.org", None),
            ("intranet.example.org", Some(1)),
            ("203.0.113.0/24", Some(2)),
            ("tcp/8443", Some(5)),
        ]);
        lists
            .add(RuleListKind::Never, parse("ads.example"))
            .unwrap();
        let mut hubs = three();
        hubs[1].connection = DOWN;
        let model = with_hubs(lists, hubs);
        let rows = model.rows();

        assert_eq!(
            row(&rows, "example.org").detail,
            "And subdomains · selected hub"
        );
        assert_eq!(row(&rows, "example.org").problem, None);
        let skipped = row(&rows, "intranet.example.org");
        assert!(skipped.detail.ends_with(" · through office"));
        let problem = skipped.problem.as_ref().unwrap();
        assert_eq!(problem.text, "Skipped: office can't be reached");
        assert!(problem.is_warning);
        assert!(skipped.accessible_name.ends_with(&problem.text));
        let off = row(&rows, "203.0.113.0/24").problem.as_ref().unwrap();
        assert_eq!(off.text, "lab is off, still used for this rule");
        assert!(!off.is_warning);
        let gone = row(&rows, "tcp/8443");
        assert_eq!(gone.detail, "Ports");
        assert!(gone.is_inactive);
        assert_eq!(
            gone.problem.as_ref().unwrap().text,
            "Inactive: its hub was removed"
        );
        assert_eq!(row(&rows, "ads.example").through, None);
        assert_eq!(
            model.state_line(),
            "Connected to home in Full. Always rules use home unless they name another hub."
        );
    }

    #[test]
    fn test_one_hub_shows_no_hub_but_a_removed_one() {
        let lists = rules_via(&[
            ("example.org", None),
            ("example.net", Some(0)),
            ("example.com", Some(1)),
        ]);
        let model = with_hubs(lists, vec![three().remove(0)]);
        let rows = model.rows();

        assert_eq!(row(&rows, "example.org").detail, "And subdomains");
        assert_eq!(row(&rows, "example.net").detail, "And subdomains");
        assert!(row(&rows, "example.com").is_inactive);
    }

    #[test]
    fn test_editor_sends_the_hub_only_when_it_changed() {
        let mut model = with_hubs(rules_via(&[("example.org", Some(1))]), three());
        let rule = parse("example.org");
        model.open_editor(Some(&rule));
        assert_eq!(model.editor().unwrap().through().unwrap().chosen(), 2);

        model.editor_mut().unwrap().set_through(0);
        let RuleChange::Update { through, .. } = model.begin_save_editor().unwrap() else {
            panic!("not an update");
        };
        assert_eq!(through.as_deref(), Some(""));

        let mut model = with_hubs(RuleLists::new(), three());
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();
        editor.set_value("tcp/443");
        assert!(!editor.is_match_shown());
        assert!(editor.is_ports_note_shown());
        editor.set_through(2);
        editor.set_list(RuleListKind::Never);
        assert_eq!(editor.through(), None, "a never rule goes direct");
        editor.set_list(RuleListKind::Always);
        let RuleChange::Add { through, .. } = model.begin_save_editor().unwrap() else {
            panic!("not an add");
        };
        assert_eq!(through, Some(id(1).to_text()));
    }

    fn refused(error: contract::Error) -> ChangeAnswer {
        ChangeAnswer {
            change: Err(CallFailure::Refused(error)),
            lists: None,
        }
    }

    fn off(always: u32, never: u32) -> AgentStatus {
        let mut off = status(ConnectionState::Off, Routes::default());
        off.rules = RuleCounts { always, never };
        off
    }

    fn connected(always: u32, never: u32) -> AgentStatus {
        let mut connected = off(always, never);
        connected.connection = ConnectionState::Connected {
            selection: FULL,
            since: SINCE,
        };
        connected
    }

    #[test]
    fn test_lists_show_as_one_most_specific_first_with_the_designs_lines() {
        let model = loaded();
        let rows = model.rows();

        let values: Vec<&str> = rows.iter().map(|row| row.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "intranet.example.org",
                "media.example.com",
                "example.com",
                "198.51.100.7",
                "203.0.113.0/24",
            ]
        );
        assert_eq!(rows[1].tag, "Never");
        assert_eq!(rows[1].tag_name, "Never via VPN");
        assert_eq!(rows[1].detail, "And subdomains · overrides example.com");
        assert_eq!(rows[0].detail, "This domain only");
        assert_eq!(rows[2].detail, "And subdomains");
        assert_eq!(rows[3].detail, "One address");
        assert_eq!(rows[4].detail, "Address range");
        assert_eq!(
            rows[1].accessible_name,
            "Never via VPN, media.example.com, And subdomains · overrides example.com"
        );
        assert_eq!(rows[1].move_label, "Move to Always via VPN");
        assert_eq!(rows[2].remove_label, "Remove example.com");
        assert_eq!(rows[2].options_name, "More options for example.com");
        assert!(rows[3].is_address() && !rows[2].is_address());
        assert_eq!(model.label(RuleFilter::All), "All · 5");
        assert_eq!(model.label(RuleFilter::Always), "Always · 3");
        assert_eq!(model.label(RuleFilter::Never), "Never · 2");
        assert!(model.has_rows());
        assert!(!model.is_empty());
    }

    #[test]
    fn test_an_address_inside_a_range_of_the_other_list_overrides_it() {
        let model = loaded_with(lists(&["10.20.0.0/16"], &["10.20.30.0/24", "10.99.0.1"]));
        let rows = model.rows();

        assert_eq!(rows[0].value, "10.99.0.1");
        assert_eq!(rows[0].detail, "One address");
        assert_eq!(rows[1].detail, "Address range · overrides 10.20.0.0/16");
        assert_eq!(rows[2].detail, "Address range");
    }

    #[test]
    fn test_overrides_needs_the_narrower_rule_inside_the_broader() {
        let exact = RoutingRule::parse("example.com", DomainMatch::Exact).unwrap();

        assert!(text::overrides(&exact, &parse("example.com")));
        assert!(text::overrides(
            &parse("a.example.com"),
            &parse("example.com")
        ));
        assert!(!text::overrides(
            &parse("aexample.com"),
            &parse("example.com")
        ));
        assert!(!text::overrides(&parse("example.com"), &exact));
        assert!(!text::overrides(
            &parse("example.com"),
            &parse("a.example.com")
        ));
        assert!(!text::overrides(&parse("10.0.0.1"), &parse("10.1.0.0/16")));
    }

    #[test]
    fn test_the_filter_shows_one_list_and_says_when_it_is_empty() {
        let mut model = loaded_with(lists(&["example.com"], &[]));

        model.filter = RuleFilter::Never;

        assert!(model.rows().is_empty());
        assert!(!model.has_rows());
        assert!(model.is_filtered_empty());
        assert!(!model.is_empty());
        assert_eq!(model.filtered_empty_text(), strings::RULES_FILTERED_EMPTY);

        model.filter = RuleFilter::Apps;

        assert!(model.is_filtered_empty());
        assert_eq!(model.filtered_empty_text(), strings::RULES_APPS_EMPTY);

        model.filter = RuleFilter::Always;

        assert_eq!(model.rows()[0].value, "example.com");
        assert!(!model.is_filtered_empty());
    }

    #[test]
    fn test_filters_have_stable_keys() {
        for filter in RuleFilter::ALL {
            assert_eq!(RuleFilter::from_key(filter.key()), Some(filter));
        }
        assert_eq!(RuleFilter::from_key("sometimes"), None);
    }

    #[test]
    fn test_no_rules_show_the_empty_page() {
        let model = loaded_with(RuleLists::new());

        assert!(model.is_empty());
        assert!(!model.has_rows());
        assert!(!model.is_filtered_empty());
        assert!(!model.is_filter_shown());
    }

    #[test]
    fn test_a_failed_first_read_shows_the_error_with_try_again() {
        let mut model = RulesModel::default();
        assert!(model.begin_load());
        assert!(model.is_first_load());
        model.finish_load(Err(CallFailure::Unavailable));

        assert!(model.is_load_failed());
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert!(!model.can_edit());

        assert!(model.begin_load());
        assert_eq!(model.error(), None);
        model.finish_load(Ok(sample()));

        assert!(!model.is_load_failed());
        assert!(model.can_edit());
    }

    #[test]
    fn test_the_line_on_top_says_what_the_rules_do_in_each_state() {
        let mut down = off(3, 0);
        down.connection = ConnectionState::Down {
            selection: FULL,
            since: SINCE,
        };
        let mut connecting = off(3, 0);
        connecting.connection = ConnectionState::Connecting { selection: FULL };
        let mut bypassed = connected(3, 0);
        bypassed.routes.always = Some(RouteState::Bypassed);
        let cases = [
            (
                off(3, 2),
                "Off. Always rules still use the VPN. Never rules take effect when you connect.",
                false,
            ),
            (
                connected(3, 2),
                "Connected in Full. Always rules use the VPN; never rules go direct.",
                false,
            ),
            (
                down,
                "VPN down. Always rules go direct until the tunnel is back.",
                true,
            ),
            (
                bypassed,
                "VPN down. Always rules go direct until the tunnel is back.",
                true,
            ),
            (
                connecting,
                "Connecting. Always rules keep using the VPN; never rules take effect once \
                 connected.",
                false,
            ),
        ];

        for (status, line, is_bypassed) in cases {
            let mut model = RulesModel::default();
            assert!(!model.apply(&status));
            assert_eq!(model.state_line(), line);
            assert_eq!(model.is_bypassed(), is_bypassed);
        }
    }

    #[test]
    fn test_a_rule_count_change_from_elsewhere_reads_the_lists_again() {
        let mut model = loaded();

        assert!(!model.apply(&connected(3, 2)));
        assert!(model.apply(&connected(3, 3)));

        assert!(model.begin_load());
        assert!(!model.apply(&connected(3, 3)));
    }

    #[test]
    fn test_adding_a_rule_sends_it_and_shows_the_lists_again() {
        let mut agent_lists = sample();
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor().unwrap();
        assert_eq!(editor.title(), "Add Rule");
        assert_eq!(editor.save_label(), "Add");
        assert!(!editor.can_save());
        assert_eq!(editor.value_error(), None);

        let editor = model.editor_mut().unwrap();
        editor.set_value(" Docs.Example.NET ");
        editor.set_domain_match(DomainMatch::Exact);
        editor.set_list(RuleListKind::Never);
        assert!(editor.can_save());

        let change = model.begin_save_editor().unwrap();
        assert_eq!(
            change,
            RuleChange::Add {
                list: RuleListKind::Never,
                value: "Docs.Example.NET".to_owned(),
                domain_match: DomainMatch::Exact,
                through: None,
            }
        );
        assert!(model.editor().unwrap().is_saving());
        assert_eq!(model.begin_save_editor(), None);

        assert!(model.finish_change(agent(&mut agent_lists, change)));
        assert_eq!(model.editor(), None);
        let rows = model.rows();
        assert_eq!(rows[1].value, "docs.example.net");
        assert_eq!(rows[1].detail, "This domain only");
        assert_eq!(model.label(RuleFilter::Never), "Never · 3");
    }

    #[test]
    fn test_the_form_refuses_what_the_agent_refuses() {
        let address =
            " isn't a valid address. Use four numbers from 0 to 255, such as 203.0.113.7.";
        let range =
            " isn't a valid range. Use an address and a prefix length, such as 203.0.113.0/24.";
        let domain = " isn't a valid domain. Each part between dots needs 1 to 63 letters, \
                      digits or hyphens, with no hyphen at either end.";
        let cases = [
            ("300.1.1.1", format!("300.1.1.1{address}")),
            ("203.0.113.07", format!("203.0.113.07{address}")),
            (
                "203.0.113.7/24",
                "203.0.113.7/24 doesn't start its range. Use 203.0.113.0/24.".to_owned(),
            ),
            (
                "0.0.0.0/0",
                "A range of every address (/0) can't be a rule.".to_owned(),
            ),
            (
                "10.1.2.3/0",
                "A range of every address (/0) can't be a rule.".to_owned(),
            ),
            ("10.0.0.0/33", format!("10.0.0.0/33{range}")),
            ("10.0.0.0/024", format!("10.0.0.0/024{range}")),
            (
                "https://example.com/",
                format!("https://example.com/{range}"),
            ),
            ("-bad.example", format!("-bad.example{domain}")),
            (
                "example.123",
                "example.123 isn't a valid domain: its last part is all digits.".to_owned(),
            ),
            (
                "bücher.example",
                "bücher.example has letters outside ASCII. Use the name's xn-- form.".to_owned(),
            ),
            ("tcp/0", strings::rule_ports_invalid("tcp/0")),
            (
                "   ",
                "Enter a domain, an address, a range or ports.".to_owned(),
            ),
        ];

        for (value, error) in cases {
            let mut model = RulesModel::default();
            model.open_editor(None);
            let editor = model.editor_mut().unwrap();
            editor.set_value(value);

            assert_eq!(
                editor.value_error().as_deref(),
                Some(error.as_str()),
                "{value}"
            );
            assert!(!editor.can_save());
        }
    }

    #[test]
    fn test_the_form_reads_values_as_the_agent_stores_them() {
        for (value, stored) in [
            ("203.0.113.7/32", "203.0.113.7"),
            ("example.com.", "example.com"),
            ("10.1.0.0/16", "10.1.0.0/16"),
        ] {
            let rule = text::parse(value, DomainMatch::WithSubdomains).unwrap();
            assert_eq!(rule.to_string(), stored);
        }
    }

    #[test]
    fn test_a_rule_in_the_other_list_is_refused_with_the_designs_words() {
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();

        editor.set_list(RuleListKind::Never);
        editor.set_value("example.com");

        assert_eq!(
            editor.value_error().as_deref(),
            Some(
                "example.com is already in Always via VPN. A rule can be in one list only: edit \
                 it there, or remove it first."
            )
        );
        assert!(!editor.can_save());

        editor.set_list(RuleListKind::Always);
        assert_eq!(
            editor.value_error().as_deref(),
            Some("example.com is already in Always via VPN.")
        );

        editor.set_domain_match(DomainMatch::Exact);
        assert_eq!(editor.value_error(), None);
    }

    #[test]
    fn test_the_match_choice_hides_for_addresses() {
        let mut model = loaded();
        model.open_editor(None);
        let editor = model.editor_mut().unwrap();

        editor.set_value("198.51.100.0/24");
        assert!(!editor.is_match_shown());

        editor.set_value("example.org");
        assert!(editor.is_match_shown());
    }

    #[test]
    fn test_a_new_rule_starts_in_the_list_the_filter_shows() {
        let mut model = loaded();
        model.filter = RuleFilter::Never;

        model.open_editor(None);

        assert_eq!(model.editor().unwrap().list(), RuleListKind::Never);
    }

    #[test]
    fn test_editing_a_rule_keeps_its_value_and_replaces_it() {
        let mut agent_lists = sample();
        let mut model = loaded();
        let rule = row(&model.rows(), "intranet.example.org").rule.clone();
        model.open_editor(Some(&rule));
        let editor = model.editor_mut().unwrap();
        assert_eq!(editor.title(), "Edit intranet.example.org");
        assert_eq!(editor.save_label(), "Save");
        assert_eq!(editor.domain_match(), DomainMatch::Exact);
        assert!(editor.can_save());

        editor.set_value("wiki.example.org");
        let change = model.begin_save_editor().unwrap();

        assert_eq!(
            change,
            RuleChange::Update {
                rule,
                list: RuleListKind::Always,
                value: "wiki.example.org".to_owned(),
                domain_match: DomainMatch::Exact,
                through: None,
            }
        );
        assert!(model.finish_change(agent(&mut agent_lists, change)));
        assert!(
            model
                .rows()
                .iter()
                .any(|row| row.value == "wiki.example.org")
        );
    }

    #[test]
    fn test_a_refused_save_keeps_the_dialog_open_with_the_reason() {
        let mut model = loaded();
        model.open_editor(None);
        model.editor_mut().unwrap().set_value("new.example");
        model.begin_save_editor().unwrap();

        let kept = model.finish_change(refused(contract::Error::Rule(
            shared::RuleError::AlreadyInList {
                rule: parse("new.example"),
                list: RuleListKind::Never,
            },
        )));

        assert!(!kept);
        let editor = model.editor().unwrap();
        assert_eq!(
            editor.save_error(),
            Some(
                "new.example is already in Never via VPN. A rule can be in one list only: edit \
                 it there, or remove it first."
            )
        );
        assert!(!editor.is_saving());
        assert!(model.can_edit());
    }

    #[test]
    fn test_move_and_remove_change_the_rule_at_once() {
        let mut agent_lists = sample();
        let mut model = loaded();

        let moved = parse("198.51.100.7");
        let change = model.begin_move(&moved).unwrap();
        assert_eq!(
            change,
            RuleChange::Update {
                rule: moved,
                list: RuleListKind::Always,
                value: "198.51.100.7".to_owned(),
                domain_match: DomainMatch::WithSubdomains,
                through: None,
            }
        );
        assert_eq!(model.begin_remove(&parse("example.com")), None);
        model.finish_change(agent(&mut agent_lists, change));

        let change = model.begin_remove(&parse("example.com")).unwrap();
        assert_eq!(change, RuleChange::Remove(parse("example.com")));
        model.finish_change(agent(&mut agent_lists, change));

        assert_eq!(model.label(RuleFilter::Always), "Always · 3");
        assert_eq!(model.label(RuleFilter::Never), "Never · 1");
        assert!(!model.rows().iter().any(|row| row.value == "example.com"));
        assert_eq!(model.begin_remove(&parse("example.com")), None);
    }

    #[test]
    fn test_import_previews_with_a_dry_run_then_imports_the_same_file() {
        let file = b"[always]\nexample.com\n[never]\n300.1.1.1\n".to_vec();
        let mut model = loaded();
        let content = model.begin_preview(Some(file.clone())).unwrap();
        assert_eq!(content, file);
        assert!(!model.can_edit());
        let report = RuleImport {
            added: RuleCounts {
                always: 6,
                never: 3,
            },
            skipped: vec![
                shared::SkippedLine {
                    line: 2,
                    text: "example.com".to_owned(),
                    reason: shared::SkipReason::AlreadyIn(RuleListKind::Always),
                },
                shared::SkippedLine {
                    line: 7,
                    text: "300.1.1.1".to_owned(),
                    reason: shared::SkipReason::Invalid(shared::ValidationError::Address {
                        input: "300.1.1.1".to_owned(),
                    }),
                },
                shared::SkippedLine {
                    line: 9,
                    text: "[sometimes]".to_owned(),
                    reason: shared::SkipReason::Invalid(shared::ValidationError::RuleListHeader {
                        input: "[sometimes]".to_owned(),
                    }),
                },
            ],
        };

        let report = of_rules(report);
        model.finish_preview("rules.txt", content, Ok(report.clone()));

        let preview = model.preview().unwrap();
        assert_eq!(preview.title, "Import rules from rules.txt?");
        assert_eq!(
            preview.summary,
            "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
        );
        assert_eq!(
            preview.skipped_summary.as_deref(),
            Some("3 lines are skipped.")
        );
        assert_eq!(
            preview.skipped_lines,
            [
                "Line 2: example.com, already in Always via VPN",
                "Line 7: 300.1.1.1, not a valid address",
                "Line 9: [sometimes], not [always] or [never]",
            ]
        );
        assert_eq!(preview.import_label, "Import 9 Rules");
        assert!(preview.can_import());

        let change = model.begin_import().unwrap();
        assert_eq!(change, RuleChange::Import(file));
        assert!(model.preview().unwrap().is_importing());
        assert_eq!(model.begin_import(), None);

        let kept = model.finish_change(ChangeAnswer {
            change: Ok(Some(report)),
            lists: Some(Ok(sample())),
        });

        assert!(kept);
        assert_eq!(model.preview(), None);
        assert_eq!(model.notice(), Some("Added 9 rules."));
    }

    #[test]
    fn test_a_file_with_nothing_new_cannot_be_imported() {
        let mut model = loaded();
        let content = model.begin_preview(Some(b"[always]\n".to_vec())).unwrap();

        model.finish_preview(
            "rules.txt",
            content,
            Ok(of_rules(RuleImport {
                added: RuleCounts::default(),
                skipped: Vec::new(),
            })),
        );

        let preview = model.preview().unwrap();
        assert_eq!(preview.summary, "There are no new rules in this file.");
        assert!(!preview.can_import());
        assert!(!preview.has_skipped());
        assert_eq!(model.begin_import(), None);
    }

    #[test]
    fn test_one_new_rule_reads_in_the_singular() {
        let mut agent_lists = sample();
        let mut model = loaded();
        let content = model
            .begin_preview(Some(b"[never]\nx.example\n".to_vec()))
            .unwrap();
        let report = of_rules(agent_lists.clone().import(&content));

        model.finish_preview("mine.txt", content, Ok(report));

        let preview = model.preview().unwrap();
        assert_eq!(
            preview.summary,
            "1 new rule will be added to Never via VPN."
        );
        assert_eq!(preview.import_label, "Import 1 Rule");

        let change = model.begin_import().unwrap();
        model.finish_change(agent(&mut agent_lists, change));
        assert_eq!(model.notice(), Some("Added 1 rule."));
    }

    #[test]
    fn test_a_file_that_cannot_be_a_rules_file_is_refused_before_the_agent() {
        let cases = [
            (
                None,
                "This file can't be read. Choose another copy of the rules file.",
            ),
            (Some(Vec::new()), "This file is empty."),
            (
                Some(vec![b'#'; MAX_FILE_BYTES + 1]),
                "This file is too large to be a rules file.",
            ),
        ];

        for (content, error) in cases {
            let mut model = loaded();

            assert_eq!(model.begin_preview(content), None);

            assert_eq!(model.error(), Some(error));
            assert!(model.can_edit());
        }
    }

    #[test]
    fn test_a_refused_dry_run_says_why_and_opens_nothing() {
        let mut model = loaded();
        let content = model.begin_preview(Some(b"x".to_vec())).unwrap();

        model.finish_preview("rules.txt", content, Err(CallFailure::Unavailable));

        assert_eq!(model.preview(), None);
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert!(model.can_edit());
    }

    #[test]
    fn test_export_saves_the_agents_file_and_says_so() {
        let mut model = loaded();
        assert!(model.begin_export());
        assert!(!model.begin_export());
        let file = ExportedFile {
            name: shared::RULES_FILE_NAME.to_owned(),
            content: b"[always]\n".to_vec(),
        };

        let to_save = model.finish_export(Ok(file.clone()));

        assert_eq!(to_save, Some(file));
        assert!(model.is_busy());
        model.finish_save(SaveOutcome::Saved);
        assert_eq!(model.notice(), Some("Rules exported."));
        assert!(model.can_edit());
    }

    #[test]
    fn test_export_works_while_both_lists_are_empty() {
        let mut model = loaded_with(RuleLists::new());

        assert!(model.begin_export());
    }

    #[test]
    fn test_a_failed_export_says_so_and_a_cancelled_one_says_nothing() {
        let mut model = loaded();
        model.begin_export();
        model.finish_save(SaveOutcome::Failed);

        assert_eq!(
            model.error(),
            Some("The rules file couldn't be saved. Pick another place.")
        );

        model.begin_export();
        model.finish_save(SaveOutcome::Cancelled);

        assert_eq!(model.error(), None);
        assert_eq!(model.notice(), None);

        model.begin_export();
        assert_eq!(model.finish_export(Err(CallFailure::Fault)), None);
        assert!(model.can_edit());
        assert_eq!(
            model.error(),
            Some("The GrouPN service ran into a problem. Try again.")
        );
    }

    #[test]
    fn test_unreachable_closes_the_dialogs() {
        let mut model = loaded();
        model.open_editor(None);
        let content = model
            .begin_preview(Some(b"[always]\nx.example\n".to_vec()))
            .unwrap();
        model.finish_preview(
            "rules.txt",
            content,
            Ok(of_rules(RuleImport {
                added: RuleCounts {
                    always: 1,
                    never: 0,
                },
                skipped: Vec::new(),
            })),
        );

        model.set_unreachable();

        assert_eq!(model.editor(), None);
        assert_eq!(model.preview(), None);
    }

    #[test]
    fn test_the_apps_filter_lists_app_rules_and_counts_them() {
        let mut model = loaded_with(lists(&["app:/usr/bin/firefox", "example.com"], &[]));

        model.filter = RuleFilter::Apps;

        assert_eq!(model.label(RuleFilter::Apps), "Apps · 1");
        let rows = model.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].app().unwrap().as_str(), "/usr/bin/firefox");
        assert_eq!(RuleFilter::from_key("apps"), Some(RuleFilter::Apps));
    }

    #[test]
    fn test_the_apps_note_follows_the_agents_enforcement() {
        let mut model = loaded_with(lists(&["example.com"], &[]));
        let mut status = off(1, 0);
        status.app_rules.enforcement = AppEnforcement::Exact;
        model.apply(&status);
        assert_eq!(model.apps_note(), None);

        let mut model = loaded_with(lists(&["app:/usr/bin/firefox"], &[]));
        model.apply(&status);
        let note = model.apps_note().unwrap();
        assert!(
            note.text
                .starts_with("An app follows its rule when it is opened")
        );
        assert!(!note.is_warning);

        status.app_rules.enforcement = AppEnforcement::NotYet;
        model.apply(&status);
        assert!(model.apps_note().unwrap().is_warning);
    }

    #[test]
    fn test_an_app_from_the_picker_is_added_and_the_dialog_closes() {
        let saved = lists(&[], &[]);
        let mut model = loaded_with(saved.clone());
        model.filter = RuleFilter::Never;
        model.open_picker();
        let picker = model.picker_mut().unwrap();
        assert_eq!(picker.list(), RuleListKind::Never);
        picker.set_choices(Vec::new());
        assert_eq!(model.begin_add_app(), None, "nothing chosen yet");
        assert_eq!(
            model.picker().unwrap().error(),
            Some(strings::APP_NONE_CHOSEN)
        );

        #[cfg(unix)]
        {
            let mut saved = saved;
            let picker = model.picker_mut().unwrap();
            picker.take_browsed(crate::apps::picker::browsed(
                std::path::Path::new("/bin/sh"),
                &crate::apps::desktop::Places::from_env(),
            ));
            let change = model.begin_add_app().unwrap();
            assert!(model.picker().unwrap().is_saving());

            assert!(model.finish_change(agent(&mut saved, change)));

            assert_eq!(model.picker(), None);
            assert_eq!(model.label(RuleFilter::Apps), "Apps · 1");
        }
    }

    #[test]
    fn test_an_app_rows_text_names_the_app_and_what_to_do() {
        let model = loaded_with(lists(&["app:/opt/tool/tool"], &[]));
        let rows = model.rows();
        let look = crate::apps::AppLook {
            name: "tool".to_owned(),
            icon: None,
            detail: "/opt/tool/tool".to_owned(),
            has_entry: false,
            is_missing: false,
            is_snap: false,
        };

        let prefers = Some("Prefers Wi-Fi".to_owned());
        let preferring = rows[0].app_text(&look, false, false, prefers);
        assert_eq!(preferring.prefers.as_deref(), Some("Prefers Wi-Fi"));
        assert!(
            preferring
                .accessible_name
                .starts_with("Always via VPN, tool, App · /opt/tool/tool, Prefers Wi-Fi, ")
        );
        let text = rows[0].app_text(&look, false, false, None);
        let running = rows[0].app_text(&look, true, false, None);
        let snap = rows[0].app_text(
            &crate::apps::AppLook {
                is_snap: true,
                ..look.clone()
            },
            true,
            false,
            None,
        );
        assert!(text.can_have_adapters && !snap.can_have_adapters);
        assert_eq!(snap.note.as_deref(), Some(strings::APP_SNAP_NOT_HELD));
        assert_eq!(snap.start_command, None);

        assert_eq!(text.title, "tool");
        assert_eq!(text.line, "App · /opt/tool/tool");
        assert_eq!(
            text.note.as_deref(),
            Some("Start it with groupn run -- /opt/tool/tool")
        );
        assert_eq!(
            text.start_command.as_deref(),
            Some("groupn run -- /opt/tool/tool")
        );
        assert_eq!(
            text.accessible_name,
            "Always via VPN, tool, App · /opt/tool/tool, Start it with groupn run -- \
             /opt/tool/tool"
        );
        assert_eq!(text.remove_label, "Remove tool");
        assert_eq!(running.note.as_deref(), Some(strings::APP_RUNNING_NOW));
    }
}
