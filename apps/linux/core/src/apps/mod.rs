//! Apps on this device for app rules: the desktop entries the menu shows ([`desktop`]), the
//! wrappers that make a menu launch follow its rule ([`wrapper`]), the running programs
//! ([`running`]) and the Add an App Rule dialog ([`picker`]). On Linux a rule names the program
//! an app runs, and holds for the processes started in its list's group: by the wrapper, or by
//! `groupn run` (M3.2).

pub mod desktop;
pub mod picker;
pub mod running;
pub mod wrapper;

use std::{fs, path::Path};

use shared::{AppId, RuleListKind};

use self::{
    desktop::{DesktopEntry, Package, Places},
    running::Process,
    wrapper::HeldApps,
};
use crate::strings;

/// What the app last read of this device's apps: the menu's entries and the running programs,
/// with how keeping the wrappers in step went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppCatalog {
    pub entries: Vec<DesktopEntry>,
    pub processes: Vec<Process>,
    /// The held apps whose entry the user's own folder holds, so no wrapper can shadow it.
    pub unwrappable: Vec<AppId>,
    /// Why the wrappers could not be written; `None` after a sync that worked.
    pub wrapper_error: Option<String>,
}

impl AppCatalog {
    /// How the row for a rule naming `id` shows the app. An app whose entry no wrapper can
    /// shadow follows its rule only through `groupn run`, as one without an entry does.
    pub fn look(&self, id: &AppId) -> AppLook {
        let mut look = look(id, &self.entries);
        if self.unwrappable.contains(id) {
            look.has_entry = false;
        }
        look
    }

    /// Whether a process of the app runs where its rule on `list` does not hold it;
    /// `has_adapters` says that the app prefers adapters of its own.
    pub fn runs_outside(&self, id: &AppId, list: RuleListKind, has_adapters: bool) -> bool {
        running::runs_outside(&self.processes, id, list, has_adapters)
    }

    /// Whether a process of the app runs where the adapters it prefers do not hold it.
    pub fn runs_outside_own_group(&self, id: &AppId) -> bool {
        running::runs_outside_own_group(&self.processes, id)
    }
}

/// Reads the menu's apps and this user's running programs, and with `held` brings the wrappers
/// in step with the apps it names. Blocking: the app runs it off the main loop.
pub fn read_catalog(places: &Places, proc_root: &Path, held: Option<&HeldApps>) -> AppCatalog {
    let processes = running::current_uid(proc_root)
        .map(|uid| running::scan(proc_root, uid))
        .unwrap_or_default();
    let mut catalog = AppCatalog {
        entries: desktop::scan(places),
        processes,
        ..AppCatalog::default()
    };
    let Some(held) = held else {
        return catalog;
    };
    let wrappers = wrapper::read_wrappers(&places.user_dir);
    let Some(groupn) = desktop::find_program("groupn", &places.path) else {
        let needs_one = catalog.entries.iter().any(|entry| {
            held.each()
                .any(|(app, _)| same_program(app, &entry.rule_id))
        });
        if needs_one {
            catalog.wrapper_error = Some(strings::APPS_WRAPPER_FAILED.to_owned());
        }
        return catalog;
    };
    let plan = wrapper::plan(&places.user_dir, &catalog.entries, &wrappers, held, &groupn);
    catalog.unwrappable.clone_from(&plan.unwrappable);
    if plan.apply().is_err() {
        catalog.wrapper_error = Some(strings::APPS_WRAPPER_FAILED.to_owned());
    }
    catalog
}

/// Whether two ids name the same program: the same path, or one is a link the other resolves
/// to, as `groupn run` matches a rule by the path it found or the one that path points to. Two
/// links to one shared binary are different programs: every Snap command is a link to
/// `/usr/bin/snap`.
pub fn same_program(left: &AppId, right: &AppId) -> bool {
    let resolves_to = |link: &AppId, target: &AppId| {
        fs::canonicalize(link.as_str()).is_ok_and(|resolved| resolved == Path::new(target.as_str()))
    };
    left == right || resolves_to(left, right) || resolves_to(right, left)
}

/// How an app rule's row shows its app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppLook {
    /// The menu's name for it, else the program's file name.
    pub name: String,
    /// An icon theme name or path; `None` for the generic icon.
    pub icon: Option<String>,
    /// "/usr/bin/firefox", "Flatpak · org.mozilla.firefox", or "not found on this device".
    pub detail: String,
    /// The menu has an entry that starts it, so the wrapper covers it.
    pub has_entry: bool,
    pub is_missing: bool,
    /// A Snap app: snapd moves it out of GrouPN's group as it starts, so no rule holds it.
    pub is_snap: bool,
}

impl AppLook {
    /// For a program with no menu entry: the command that starts it in its rule's group.
    pub fn start_command(&self, id: &AppId) -> Option<String> {
        (!self.has_entry && !self.is_missing && !self.is_snap).then(|| run_command(id))
    }
}

/// How the row for a rule naming `id` shows the app.
pub fn look(id: &AppId, entries: &[DesktopEntry]) -> AppLook {
    let path = Path::new(id.as_str());
    let is_snap = desktop::snap_name(path).is_some();
    if let Some(entry) = entries
        .iter()
        .find(|entry| same_program(&entry.rule_id, id))
    {
        return AppLook {
            name: entry.name.clone(),
            icon: entry.icon.clone(),
            detail: detail(entry),
            has_entry: true,
            is_missing: false,
            is_snap,
        };
    }
    let is_missing = !path.is_absolute() || !path.exists();
    AppLook {
        is_snap,
        name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(id.as_str())
            .to_owned(),
        icon: None,
        detail: if is_missing {
            strings::APP_NOT_FOUND.to_owned()
        } else {
            id.as_str().to_owned()
        },
        has_entry: false,
        is_missing,
    }
}

/// An entry's second line: its program, or the package it comes from.
pub fn detail(entry: &DesktopEntry) -> String {
    match &entry.package {
        Package::Native => entry.rule_id.as_str().to_owned(),
        Package::Flatpak(app) => strings::app_packaged_line(strings::APP_FLATPAK, app),
        Package::Snap(name) => strings::app_packaged_line(strings::APP_SNAP, name),
    }
}

/// "groupn run -- /opt/tool", quoted for a shell when the path needs it.
pub fn run_command(id: &AppId) -> String {
    let path = id.as_str();
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c));
    if plain {
        format!("groupn run -- {path}")
    } else {
        format!("groupn run -- '{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(program: &str, package: Package) -> DesktopEntry {
        DesktopEntry {
            id: "a.desktop".to_owned(),
            path: PathBuf::from("/usr/share/applications/a.desktop"),
            name: "Firefox".to_owned(),
            icon: Some("firefox".to_owned()),
            rule_id: program.parse().unwrap(),
            package,
            text: String::new(),
        }
    }

    #[test]
    fn test_a_rule_with_an_entry_shows_the_entrys_name_and_icon() {
        let id: AppId = "/snap/bin/firefox".parse().unwrap();

        let look = look(
            &id,
            &[entry(
                "/snap/bin/firefox",
                Package::Snap("firefox".to_owned()),
            )],
        );

        assert_eq!(look.name, "Firefox");
        assert_eq!(look.icon.as_deref(), Some("firefox"));
        assert_eq!(look.detail, "Snap · firefox");
        assert!(look.is_snap);
        assert_eq!(look.start_command(&id), None);
    }

    #[test]
    fn test_a_rule_without_an_entry_names_the_file_and_how_to_start_it() {
        let missing: AppId = "/no/such/steam".parse().unwrap();
        let windows: AppId = r"C:\Games\steam.exe".parse().unwrap();

        let gone = look(&missing, &[]);

        assert_eq!(gone.name, "steam");
        assert_eq!(gone.detail, "not found on this device");
        assert_eq!(gone.start_command(&missing), None);
        assert!(look(&windows, &[]).is_missing);
        #[cfg(unix)]
        {
            let sh: AppId = "/bin/sh".parse().unwrap();
            let here = look(&sh, &[]);
            assert_eq!(here.detail, "/bin/sh");
            assert_eq!(
                here.start_command(&sh).as_deref(),
                Some("groupn run -- /bin/sh")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_reading_the_catalog_keeps_the_wrappers_in_step_with_the_rules() {
        use shared::{AppRule, RoutingRule};

        use crate::apps::desktop::tests::{folder, places, program, write};

        let root = folder();
        let places = places(&root);
        let firefox = program(&root, "bin/firefox");
        write(
            &root.join("system/applications/firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n",
        );
        let mut held = HeldApps::default();
        let app: AppId = firefox.to_str().unwrap().parse().unwrap();
        let rule = RoutingRule::App(AppRule::new(app.clone()));
        held.rules.add(RuleListKind::Always, rule.clone()).unwrap();
        let wrapper = places.user_dir.join("firefox.desktop");

        let missing_tool = read_catalog(&places, &root.join("proc"), Some(&held));
        assert_eq!(
            missing_tool.wrapper_error.as_deref(),
            Some(strings::APPS_WRAPPER_FAILED)
        );
        assert!(!wrapper.exists());

        let groupn = program(&root, "bin/groupn");
        let catalog = read_catalog(&places, &root.join("proc"), Some(&held));
        assert_eq!(catalog.wrapper_error, None);
        assert_eq!(catalog.entries.len(), 1);
        let text = fs::read_to_string(&wrapper).unwrap();
        assert!(text.contains(&format!(
            "Exec={} run --from-desktop --via-vpn -- firefox %u",
            groupn.display()
        )));
        assert_eq!(catalog.look(&app).name, "Firefox");

        held.rules.remove(&rule).unwrap();
        held.with_adapters.push(app);
        read_catalog(&places, &root.join("proc"), Some(&held));
        let text = fs::read_to_string(&wrapper).unwrap();
        assert!(text.contains(" run --from-desktop -- firefox %u"), "{text}");

        held.with_adapters.clear();
        read_catalog(&places, &root.join("proc"), Some(&held));
        assert!(!wrapper.exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_a_link_matches_its_target_but_not_another_link_to_it() {
        use std::os::unix::fs::symlink;

        use crate::apps::desktop::tests::{folder, program};

        let root = folder();
        let snap = program(&root, "usr/bin/snap");
        let firefox = root.join("snap/bin/firefox");
        let store = root.join("snap/bin/snap-store");
        fs::create_dir_all(firefox.parent().unwrap()).unwrap();
        symlink(&snap, &firefox).unwrap();
        symlink(&snap, &store).unwrap();
        let id = |path: &Path| -> AppId { path.to_str().unwrap().parse().unwrap() };

        assert!(same_program(&id(&firefox), &id(&firefox)));
        assert!(same_program(&id(&firefox), &id(&snap)));
        assert!(same_program(&id(&snap), &id(&firefox)));
        assert!(!same_program(&id(&firefox), &id(&store)));
    }

    #[test]
    fn test_run_command_quotes_a_path_for_the_shell() {
        let id: AppId = "/opt/it's here/tool".parse().unwrap();

        assert_eq!(run_command(&id), r"groupn run -- '/opt/it'\''s here/tool'");
    }
}
