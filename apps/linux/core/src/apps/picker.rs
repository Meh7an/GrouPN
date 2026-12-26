//! The Add an App Rule dialog (the M3.4 canvas, "App rules and the app picker"): the apps of
//! the app menu and the ones running now, with a search, Browse for a program, and the list to
//! add it to. A rule stores the program's path; a Flatpak app its exported launcher. The dialog
//! that gives an app adapters of its own starts with the same list.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use shared::{AppId, RuleListKind};

use super::{
    desktop::{self, DesktopEntry, Places},
    detail,
    running::Process,
    same_program,
};
use crate::{rules::Through, strings};

/// One app the dialog lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChoice {
    pub id: AppId,
    pub name: String,
    /// An icon theme name or path; `None` for the generic icon.
    pub icon: Option<String>,
    /// "/usr/bin/firefox", "Running · /opt/tool/tool", "Flatpak · org.mozilla.firefox".
    pub line: String,
    pub is_running: bool,
    /// Why it can't be chosen here, in a sentence; the line says it shorter.
    pub refusal: Option<String>,
}

impl AppChoice {
    /// The row as a screen reader says it.
    pub fn accessible_name(&self) -> String {
        [self.name.as_str(), &self.line].join(strings::NAME_SEPARATOR)
    }

    fn of(entry: &DesktopEntry, is_running: bool) -> Self {
        let detail = match &entry.package {
            desktop::Package::Snap(name) => strings::app_snap_choice_line(name),
            desktop::Package::Native | desktop::Package::Flatpak(_) => detail(entry),
        };
        Self {
            id: entry.rule_id.clone(),
            name: entry.name.clone(),
            icon: entry.icon.clone(),
            line: if is_running {
                strings::app_running_line(&detail)
            } else {
                detail
            },
            is_running,
            refusal: None,
        }
    }

    fn program(path: &Path, is_running: bool) -> Option<Self> {
        let text = path.to_str()?;
        Some(Self {
            id: text.parse().ok()?,
            name: path.file_name()?.to_str()?.to_owned(),
            icon: None,
            line: if is_running {
                strings::app_running_line(text)
            } else {
                text.to_owned()
            },
            is_running,
            refusal: None,
        })
    }
}

/// The dialog's list: every app of the menu, marked when it runs, then the apps running now that
/// the menu does not have. Shells and `skip` (this app) are left out, and so are the session's
/// own services, which are not in an app scope.
pub fn choices(
    entries: &[DesktopEntry],
    processes: &[Process],
    skip: &[PathBuf],
) -> Vec<AppChoice> {
    let apps: Vec<&Process> = processes
        .iter()
        .filter(|process| process.is_app())
        .collect();
    let exes: HashSet<&Path> = apps.iter().map(|process| process.exe.as_path()).collect();
    let mut claimed: HashSet<PathBuf> = HashSet::new();
    let mut seen: HashSet<&AppId> = HashSet::new();
    let mut list = Vec::new();
    for entry in entries {
        if !seen.insert(&entry.rule_id) {
            continue;
        }
        let path = Path::new(entry.rule_id.as_str());
        let resolved = fs::canonicalize(path).ok();
        if let Some(resolved) = &resolved {
            claimed.insert(resolved.clone());
        }
        claimed.insert(path.to_path_buf());
        let by_path = exes.contains(path) || resolved.as_deref().is_some_and(|r| exes.contains(r));
        let packaged = !matches!(entry.package, desktop::Package::Native);
        let by_scope = packaged && apps.iter().any(|process| process.runs(&entry.rule_id));
        list.push(AppChoice::of(entry, by_path || by_scope));
    }
    let mut others: Vec<&Path> = exes
        .into_iter()
        .filter(|exe| !claimed.contains(*exe) && !skip.iter().any(|skipped| skipped == exe))
        .collect();
    others.sort();
    list.extend(
        others
            .into_iter()
            .filter_map(|exe| AppChoice::program(exe, true)),
    );
    list.sort_by_key(|choice| choice.name.to_lowercase());
    list
}

/// The programs `/etc/shells` lists: a terminal's shell is not an app to add.
pub fn shells(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with('/'))
        .map(PathBuf::from)
        .collect()
}

/// What Browse picked, as a choice: a program, or a `.desktop` file's app.
///
/// # Errors
/// The file is neither a program nor a desktop entry the menu would show.
pub fn browsed(path: &Path, places: &Places) -> Result<AppChoice, String> {
    let refused = || strings::APP_NOT_A_PROGRAM.to_owned();
    if path
        .extension()
        .is_some_and(|extension| extension == "desktop")
    {
        let text = fs::read_to_string(path).map_err(|_| refused())?;
        let id = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        return desktop::parse(id, path, text, places)
            .map(|entry| AppChoice::of(&entry, false))
            .ok_or_else(refused);
    }
    if !path.is_absolute() || !desktop::is_executable(path) {
        return Err(refused());
    }
    AppChoice::program(path, false).ok_or_else(refused)
}

/// The dialog's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPicker {
    choices: Option<Vec<AppChoice>>,
    query: String,
    chosen: Option<AppChoice>,
    list: RuleListKind,
    through: Option<Through>,
    /// Picking for adapters of an app's own: the apps that have some already. `None` for a rule.
    with_adapters: Option<Vec<AppId>>,
    /// The names the other setting, the rules or the adapters, gives its apps: `groupn run`
    /// needs one name in both.
    named: Vec<AppId>,
    tried: bool,
    browse_error: Option<String>,
    save_error: Option<String>,
    /// Browse's last pick as said aloud, with a count so the same pick twice is said twice.
    browsed: Option<(u64, String)>,
    pub(crate) saving: bool,
}

impl AppPicker {
    /// A dialog adding to `list`, finding the apps until [`Self::set_choices`]. `through` is the
    /// field for the hub, on a device with several.
    pub fn new(list: RuleListKind, through: Option<Through>) -> Self {
        Self {
            choices: None,
            query: String::new(),
            chosen: None,
            list,
            through,
            with_adapters: None,
            named: Vec::new(),
            tried: false,
            browse_error: None,
            save_error: None,
            browsed: None,
            saving: false,
        }
    }

    /// The first step of giving an app adapters of its own: the apps in `with_adapters` have some
    /// already and can't be chosen; `ruled` holds the ones with a rule, which can.
    pub fn for_adapters(with_adapters: Vec<AppId>, ruled: Vec<AppId>) -> Self {
        Self {
            with_adapters: Some(with_adapters),
            ..Self::new(RuleListKind::Always, None).named_as(ruled)
        }
    }

    /// Has an app that `named` holds under another path take the name it has there.
    pub fn named_as(self, named: Vec<AppId>) -> Self {
        Self { named, ..self }
    }

    pub fn set_choices(&mut self, choices: Vec<AppChoice>) {
        let choices = choices
            .into_iter()
            .map(|choice| self.checked(choice))
            .collect();
        self.choices = Some(choices);
    }

    /// Marks an app that can't have adapters of its own chosen here.
    fn checked(&self, choice: AppChoice) -> AppChoice {
        let Some(with_adapters) = &self.with_adapters else {
            return choice;
        };
        let (line, refusal) = if with_adapters
            .iter()
            .any(|app| same_program(app, &choice.id))
        {
            (
                strings::APP_ADAPTERS_TAKEN,
                strings::app_adapters_taken(&choice.name),
            )
        } else if desktop::snap_name(Path::new(choice.id.as_str())).is_some() {
            (
                strings::APP_ADAPTERS_SNAP,
                strings::sentence(strings::APP_ADAPTERS_SNAP),
            )
        } else {
            return choice;
        };
        AppChoice {
            line: line.to_owned(),
            refusal: Some(refusal),
            ..choice
        }
    }

    /// The apps are still being found.
    pub fn is_loading(&self) -> bool {
        self.choices.is_none()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
    }

    /// The apps that match the search, by name or path, ignoring case.
    pub fn visible(&self) -> Vec<&AppChoice> {
        let query = self.query.trim().to_lowercase();
        self.choices
            .iter()
            .flatten()
            .filter(|choice| {
                query.is_empty()
                    || choice.name.to_lowercase().contains(&query)
                    || choice.id.as_str().to_lowercase().contains(&query)
            })
            .collect()
    }

    /// The search matches nothing: the list shows why instead.
    pub fn is_no_match(&self) -> bool {
        !self.is_loading() && self.visible().is_empty()
    }

    /// "No app matches "torrent"", or "No Apps Found" when there is no app to search.
    pub fn no_match_title(&self) -> String {
        let query = self.query.trim();
        if query.is_empty() {
            strings::APPS_NONE_FOUND.to_owned()
        } else {
            strings::app_no_match(query)
        }
    }

    pub fn chosen(&self) -> Option<&AppChoice> {
        self.chosen.as_ref()
    }

    /// Picks the listed app with `id`.
    pub fn choose(&mut self, id: &AppId) {
        let found = self
            .choices
            .iter()
            .flatten()
            .find(|choice| choice.id == *id && choice.refusal.is_none());
        if let Some(choice) = found {
            self.chosen = Some(choice.clone());
            self.browse_error = None;
        }
    }

    /// Takes what Browse picked: it becomes the choice, or the error says why not.
    pub fn take_browsed(&mut self, picked: Result<AppChoice, String>) {
        let picked = picked.and_then(|choice| {
            let choice = self.checked(choice);
            match choice.refusal {
                Some(refusal) => Err(refusal),
                None => Ok(choice),
            }
        });
        match picked {
            Ok(choice) => {
                let serial = self.browsed.as_ref().map_or(0, |(serial, _)| serial + 1);
                self.browsed = Some((serial, strings::app_chosen(&choice.name)));
                self.chosen = Some(choice);
                self.browse_error = None;
            }
            Err(why) => self.browse_error = Some(why),
        }
    }

    /// Browse's last pick as a screen reader hears it, "Firefox chosen", with a count that
    /// changes on each pick.
    pub fn browse_pick(&self) -> Option<(u64, &str)> {
        self.browsed
            .as_ref()
            .map(|(serial, text)| (*serial, text.as_str()))
    }

    pub fn list(&self) -> RuleListKind {
        self.list
    }

    pub fn set_list(&mut self, list: RuleListKind) {
        self.list = list;
    }

    /// The Through field; `None` with one hub, and for a never rule, which goes direct.
    pub fn through(&self) -> Option<&Through> {
        self.through
            .as_ref()
            .filter(|_| self.list == RuleListKind::Always)
    }

    pub fn set_through(&mut self, index: usize) {
        if let Some(through) = &mut self.through {
            through.choose(index);
        }
    }

    /// "Add Firefox", or "Add Rule" before a choice.
    pub fn add_label(&self) -> String {
        self.chosen.as_ref().map_or_else(
            || strings::ADD_RULE.to_owned(),
            |choice| strings::add_app(&choice.name),
        )
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// Why the dialog can't add yet, or the agent's refusal.
    pub fn error(&self) -> Option<&str> {
        if let Some(error) = self.save_error.as_deref().or(self.browse_error.as_deref()) {
            return Some(error);
        }
        self.is_none_chosen().then_some(strings::APP_NONE_CHOSEN)
    }

    /// The error is that Add was pressed with nothing chosen, which the search field shows too;
    /// Browse's and the agent's errors are not about the search.
    pub fn is_none_chosen(&self) -> bool {
        self.tried
            && self.chosen.is_none()
            && self.save_error.is_none()
            && self.browse_error.is_none()
    }

    /// The rule to add, as the agent parses it; `None` with nothing chosen, which shows the
    /// error, or while a save is on its way.
    pub(crate) fn begin(&mut self) -> Option<(RuleListKind, String)> {
        if self.saving {
            return None;
        }
        self.tried = true;
        let chosen = self.chosen.as_ref()?;
        let app = self.named_alike(&chosen.id);
        Some((self.list, format!("{}{app}", shared::APP_RULE_PREFIX)))
    }

    /// The app to give adapters of its own, and its name; `None` with nothing chosen, which
    /// shows the error.
    pub(crate) fn begin_adapters(&mut self) -> Option<(AppId, String)> {
        self.tried = true;
        let chosen = self.chosen.as_ref()?;
        Some((self.named_alike(&chosen.id).clone(), chosen.name.clone()))
    }

    /// The name the other setting has for the program `app`, else `app` itself.
    fn named_alike<'a>(&'a self, app: &'a AppId) -> &'a AppId {
        self.named
            .iter()
            .find(|named| same_program(named, app))
            .unwrap_or(app)
    }

    pub(crate) fn start_saving(&mut self) {
        self.saving = true;
        self.save_error = None;
    }

    pub(crate) fn fail(&mut self, why: Option<String>) {
        self.saving = false;
        self.save_error = why;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::desktop::Package;

    fn entry(name: &str, program: &str, package: Package) -> DesktopEntry {
        DesktopEntry {
            id: format!("{name}.desktop"),
            path: PathBuf::from(format!("/usr/share/applications/{name}.desktop")),
            name: name.to_owned(),
            icon: Some(name.to_lowercase()),
            rule_id: program.parse().unwrap(),
            package,
            text: String::new(),
        }
    }

    fn process(exe: &str, cgroup: &str) -> Process {
        Process {
            pid: 1,
            exe: PathBuf::from(exe),
            cgroup: cgroup.to_owned(),
        }
    }

    fn sample() -> Vec<AppChoice> {
        let entries = [
            entry("Firefox", "/usr/bin/firefox", Package::Native),
            entry(
                "Discord",
                "/var/lib/flatpak/exports/bin/com.discordapp.Discord",
                Package::Flatpak("com.discordapp.Discord".to_owned()),
            ),
        ];
        let processes = [
            process("/usr/bin/firefox", "/user.slice/app-gnome-firefox-1.scope"),
            process("/opt/tool/tool", "/user.slice/app-gnome-tool-2.scope"),
            process("/usr/bin/bash", "/user.slice/vte-spawn-3.scope"),
            process(
                "/usr/libexec/daemon",
                "/user.slice/app.slice/daemon.service",
            ),
            process(
                "/opt/groupn/groupn-linux",
                "/user.slice/app-gnome-groupn-4.scope",
            ),
        ];
        let skip = [
            PathBuf::from("/usr/bin/bash"),
            PathBuf::from("/opt/groupn/groupn-linux"),
        ];
        choices(&entries, &processes, &skip)
    }

    #[test]
    fn test_choices_list_menu_apps_then_running_programs_by_name() {
        let list = sample();

        let lines: Vec<(&str, &str)> = list
            .iter()
            .map(|choice| (choice.name.as_str(), choice.line.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Discord", "Flatpak · com.discordapp.Discord"),
                ("Firefox", "Running · /usr/bin/firefox"),
                ("tool", "Running · /opt/tool/tool"),
            ]
        );
        assert_eq!(
            list[1].accessible_name(),
            "Firefox, Running · /usr/bin/firefox"
        );
    }

    #[test]
    fn test_shells_come_from_etc_shells() {
        assert_eq!(
            shells("# comment\n/bin/sh\n/usr/bin/bash\n\n"),
            [PathBuf::from("/bin/sh"), PathBuf::from("/usr/bin/bash")]
        );
    }

    #[test]
    fn test_search_filters_by_name_or_path_and_says_when_nothing_matches() {
        let mut picker = AppPicker::new(RuleListKind::Always, None);
        assert!(picker.is_loading());
        picker.set_choices(sample());

        picker.set_query("FIRE");
        assert_eq!(picker.visible().len(), 1);
        picker.set_query("/opt");
        assert_eq!(picker.visible()[0].name, "tool");
        picker.set_query(" torrent ");
        assert!(picker.is_no_match());
        assert_eq!(picker.no_match_title(), "No app matches \"torrent\"");
    }

    #[test]
    fn test_no_match_with_no_apps_to_search_says_none_were_found() {
        let mut picker = AppPicker::new(RuleListKind::Always, None);
        picker.set_choices(Vec::new());

        assert!(picker.is_no_match());
        assert_eq!(picker.no_match_title(), strings::APPS_NONE_FOUND);
    }

    #[test]
    fn test_none_chosen_marks_the_search_but_browse_and_save_errors_do_not() {
        let mut picker = AppPicker::new(RuleListKind::Always, None);
        picker.set_choices(sample());
        assert_eq!(picker.begin(), None);
        assert!(picker.is_none_chosen());

        picker.take_browsed(Err(strings::APP_NOT_A_PROGRAM.to_owned()));
        assert!(!picker.is_none_chosen());

        picker.choose(&"/usr/bin/firefox".parse().unwrap());
        picker.begin().unwrap();
        picker.start_saving();
        picker.fail(Some("refused".to_owned()));
        assert_eq!(picker.error(), Some("refused"));
        assert!(!picker.is_none_chosen());
    }

    #[test]
    fn test_adding_needs_a_choice_and_names_it() {
        let mut picker = AppPicker::new(RuleListKind::Never, None);
        picker.set_choices(sample());

        assert_eq!(picker.add_label(), "Add Rule");
        assert_eq!(picker.begin(), None);
        assert_eq!(picker.error(), Some(strings::APP_NONE_CHOSEN));

        picker.choose(&"/usr/bin/firefox".parse().unwrap());
        assert_eq!(picker.add_label(), "Add Firefox");
        assert_eq!(picker.error(), None);
        assert_eq!(
            picker.begin(),
            Some((RuleListKind::Never, "app:/usr/bin/firefox".to_owned()))
        );
    }

    #[test]
    fn test_an_app_with_its_own_adapters_or_from_snap_cannot_get_adapters() {
        let firefox: AppId = "/usr/bin/firefox".parse().unwrap();
        let mut picker = AppPicker::for_adapters(vec![firefox.clone()], Vec::new());
        let mut choices = sample();
        choices.push(AppChoice::program(Path::new("/snap/bin/code"), false).unwrap());
        picker.set_choices(choices);

        let lines: Vec<(&str, &str)> = picker
            .visible()
            .into_iter()
            .filter(|choice| choice.refusal.is_some())
            .map(|choice| (choice.name.as_str(), choice.line.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Firefox", "Has its own adapters already"),
                ("code", "Snap apps can't have adapters of their own yet"),
            ]
        );
        picker.choose(&firefox);
        assert_eq!(picker.chosen(), None);
        picker.take_browsed(Ok(
            AppChoice::program(Path::new("/usr/bin/firefox"), false).unwrap()
        ));
        assert_eq!(
            picker.error(),
            Some("firefox has its own adapters already.")
        );
        picker.choose(&"/opt/tool/tool".parse().unwrap());
        assert_eq!(
            picker.begin_adapters(),
            Some(("/opt/tool/tool".parse().unwrap(), "tool".to_owned()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_an_app_takes_the_name_its_rule_or_its_adapters_give_it() {
        use crate::apps::desktop::tests::{folder, program};

        let root = folder();
        let real = program(&root, "lib/firefox");
        let link = root.join("firefox");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let named: AppId = real.to_str().unwrap().parse().unwrap();

        let mut rule = AppPicker::new(RuleListKind::Never, None).named_as(vec![named.clone()]);
        rule.take_browsed(Ok(AppChoice::program(&link, false).unwrap()));
        let mut adapters = AppPicker::for_adapters(Vec::new(), vec![named.clone()]);
        adapters.take_browsed(Ok(AppChoice::program(&link, false).unwrap()));

        assert_eq!(
            rule.begin(),
            Some((RuleListKind::Never, format!("app:{named}")))
        );
        assert_eq!(adapters.begin_adapters().unwrap().0, named);
    }

    #[test]
    fn test_browse_takes_a_program_or_says_why_not() {
        let mut picker = AppPicker::new(RuleListKind::Always, None);
        let places = Places {
            user_dir: PathBuf::from("/nowhere"),
            dirs: Vec::new(),
            desktops: Vec::new(),
            path: Vec::new(),
        };

        picker.take_browsed(browsed(Path::new("/no/such/file"), &places));
        assert_eq!(picker.error(), Some(strings::APP_NOT_A_PROGRAM));
        assert_eq!(picker.browse_pick(), None);

        #[cfg(unix)]
        {
            picker.take_browsed(browsed(Path::new("/bin/sh"), &places));
            assert_eq!(picker.chosen().unwrap().id.as_str(), "/bin/sh");
            assert_eq!(picker.error(), None);
        }
    }

    #[test]
    fn test_each_browse_pick_is_said_with_a_new_count() {
        let mut picker = AppPicker::new(RuleListKind::Always, None);
        let tool = AppChoice::program(Path::new("/opt/tool/tool"), false).unwrap();

        picker.take_browsed(Ok(tool.clone()));
        let first = picker.browse_pick().map(|(serial, _)| serial);
        picker.take_browsed(Ok(tool));

        assert_eq!(
            picker.browse_pick().map(|(_, text)| text),
            Some("tool chosen")
        );
        assert_ne!(picker.browse_pick().map(|(serial, _)| serial), first);
    }
}
