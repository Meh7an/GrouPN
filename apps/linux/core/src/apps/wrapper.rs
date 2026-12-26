//! The wrapper entries that make an app opened from the menu follow its rule (M3.6). For each
//! app rule whose program a desktop entry starts, the app writes a copy of that entry to the
//! user's `applications` folder under the same name, so it shadows the original for the menu,
//! the dock and file openers alike. Every Exec in the copy runs the program through
//! `groupn run --from-desktop` with the rule's list, D-Bus activation is off (it would skip
//! Exec), and `X-GrouPN-Rule` marks the file as GrouPN's. The app keeps the copies in step with
//! the rules: it writes what is missing or stale and deletes a copy whose rule is gone, and it
//! never touches a file without that key. An app that only prefers adapters of its own (v0.3
//! M4.1) gets a copy too, which names no list.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use shared::{AppId, RoutingRule, RuleListKind, RuleLists};

use super::{
    desktop::{self, DesktopEntry, MAIN_GROUP, Package, WRAPPER_KEY},
    same_program,
};

/// The key that holds the rule's list in a wrapper.
const LIST_KEY: &str = "X-GrouPN-List";
/// The key that holds the entry a wrapper copies.
const SOURCE_KEY: &str = "X-GrouPN-Source";

/// One of GrouPN's wrappers as it is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapper {
    pub path: PathBuf,
    pub text: String,
}

/// What keeping the wrappers in step needs: the files to write and the ones to delete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrapperPlan {
    pub write: Vec<(PathBuf, String)>,
    pub remove: Vec<PathBuf>,
    /// App rules whose entry lives in the user's own folder, which a wrapper cannot shadow.
    pub unwrappable: Vec<AppId>,
}

impl WrapperPlan {
    pub fn is_empty(&self) -> bool {
        self.write.is_empty() && self.remove.is_empty()
    }

    /// Writes and deletes the files.
    ///
    /// # Errors
    /// The first file that could not be written or deleted; the ones before it are done.
    pub fn apply(&self) -> io::Result<()> {
        for (path, text) in &self.write {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let staged = path.with_extension("desktop.groupn-new");
            fs::write(&staged, text)?;
            fs::rename(&staged, path)?;
        }
        for path in &self.remove {
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

/// GrouPN's wrappers in the user's folder.
pub fn read_wrappers(user_dir: &Path) -> Vec<Wrapper> {
    let Ok(read) = fs::read_dir(user_dir) else {
        return Vec::new();
    };
    let mut wrappers: Vec<Wrapper> = read
        .flatten()
        .map(|item| item.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "desktop")
        })
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            desktop::is_wrapper(&text).then_some(Wrapper { path, text })
        })
        .collect();
    wrappers.sort_by(|left, right| left.path.cmp(&right.path));
    wrappers
}

/// The writes and deletes that bring the wrappers in `user_dir` in step with the apps `held`:
/// those with a rule, and those with only adapters of their own. `groupn` is the command-line
/// tool the wrappers start.
pub fn plan(
    user_dir: &Path,
    entries: &[DesktopEntry],
    wrappers: &[Wrapper],
    held: &HeldApps,
    groupn: &Path,
) -> WrapperPlan {
    let mut plan = WrapperPlan::default();
    let mut wanted = Vec::new();
    // A Snap app leaves the group as it starts, so its wrapper would only keep it closed (always)
    // or change nothing (never).
    let wrappable = || {
        entries
            .iter()
            .filter(|entry| !matches!(entry.package, Package::Snap(_)))
    };
    for (app, list) in held.each() {
        for entry in wrappable().filter(|entry| same_program(&entry.rule_id, app)) {
            if entry.path.starts_with(user_dir) {
                plan.unwrappable.push(app.clone());
                continue;
            }
            let path = user_dir.join(&entry.id);
            // An app with a rule and adapters keeps the entry of its rule: `groupn run` finds
            // the adapters itself.
            if wanted.contains(&path) {
                continue;
            }
            let text = render(&entry.text, &entry.path, app, list, groupn);
            let current = wrappers.iter().find(|wrapper| wrapper.path == path);
            if current.is_none_or(|wrapper| wrapper.text != text) {
                plan.write.push((path.clone(), text));
            }
            wanted.push(path);
        }
    }
    plan.remove = wrappers
        .iter()
        .filter(|wrapper| !wanted.contains(&wrapper.path))
        .map(|wrapper| wrapper.path.clone())
        .collect();
    plan
}

/// The apps a group holds, so that they must be started through `groupn run`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldApps {
    pub rules: RuleLists,
    /// The apps that prefer adapters of their own.
    pub with_adapters: Vec<AppId>,
}

impl HeldApps {
    /// The apps with a rule and its list, then those with adapters, which need no list. A rule
    /// that names a hub profile needs no more here: `groupn run --via-vpn` takes the profile from
    /// the rule.
    pub fn each(&self) -> impl Iterator<Item = (&AppId, Option<RuleListKind>)> {
        let ruled = [RuleListKind::Never, RuleListKind::Always]
            .into_iter()
            .flat_map(|list| {
                let rules = self.rules.list(list).iter();
                rules.filter_map(move |rule| match rule {
                    RoutingRule::App(app) => Some((app.id(), Some(list))),
                    _ => None,
                })
            });
        ruled.chain(self.with_adapters.iter().map(|app| (app, None)))
    }
}

/// The wrapper for an entry: the entry's text with every Exec run through `groupn run`, D-Bus
/// activation off, and GrouPN's keys at the end of the main group. `list` is the app's, if a rule
/// names it.
pub fn render(
    source: &str,
    source_path: &Path,
    app: &AppId,
    list: Option<RuleListKind>,
    groupn: &Path,
) -> String {
    let (flag, list) = match list {
        Some(RuleListKind::Always) => (" --via-vpn", Some("always")),
        Some(RuleListKind::Never) => (" --direct", Some("never")),
        None => ("", None),
    };
    let prefix = format!(
        "{} run --from-desktop{flag} --",
        exec_quote(&groupn.to_string_lossy())
    );
    let mut ours = vec![
        "DBusActivatable=false".to_owned(),
        format!("{WRAPPER_KEY}={}", escape(app.as_str())),
    ];
    ours.extend(list.map(|list| format!("{LIST_KEY}={list}")));
    ours.push(format!(
        "{SOURCE_KEY}={}",
        escape(&source_path.to_string_lossy())
    ));
    let mut out = Vec::new();
    let mut group = String::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            group = trimmed.to_owned();
        }
        let key = trimmed.split_once('=').map(|(key, _)| key.trim());
        let in_entry = group == MAIN_GROUP;
        let in_action = group.starts_with("[Desktop Action ");
        match key {
            Some("DBusActivatable") if in_entry => {}
            Some(key) if in_entry && key.starts_with("X-GrouPN-") => {}
            Some("Exec") if in_entry || in_action => {
                let (_, exec) = trimmed.split_once('=').unwrap_or_default();
                out.push(format!("Exec={prefix} {}", exec.trim()));
            }
            _ => out.push(line.to_owned()),
        }
        let group_ends = lines.peek().is_none_or(|next| next.trim().starts_with('['));
        if in_entry && group_ends {
            while out
                .last()
                .is_some_and(|last: &String| last.trim().is_empty())
            {
                out.pop();
            }
            out.extend(ours.iter().cloned());
            if lines.peek().is_some() {
                out.push(String::new());
            }
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// An Exec argument, quoted when it holds anything but plain path characters; a percent sign
/// is doubled so it is not read as a field code.
fn exec_quote(arg: &str) -> String {
    let plain = arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c));
    if plain {
        return arg.to_owned();
    }
    let mut quoted = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// A string value with its backslashes escaped.
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\")
}

#[cfg(test)]
mod tests {
    use shared::AppRule;

    use super::*;
    use crate::apps::desktop::{Package, tests::folder};

    const FIREFOX: &str = "[Desktop Entry]\nType=Application\nName=Firefox\n\
                           DBusActivatable=true\nExec=firefox %u\nActions=new;\n\n\
                           [Desktop Action new]\nName=New Window\nExec=firefox --new-window %u\n";

    fn entry(root: &Path, id: &str, program: &str) -> DesktopEntry {
        DesktopEntry {
            id: id.to_owned(),
            path: root.join("system/applications").join(id),
            name: "Firefox".to_owned(),
            icon: None,
            rule_id: program.parse().unwrap(),
            package: Package::Native,
            text: FIREFOX.to_owned(),
        }
    }

    fn rules(always: &[&str], never: &[&str]) -> HeldApps {
        let mut held = HeldApps::default();
        for (list, ids) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for id in ids {
                let rule = RoutingRule::App(AppRule::new(id.parse().unwrap()));
                held.rules.add(list, rule).unwrap();
            }
        }
        held
    }

    fn preferring(held: HeldApps, app: &str) -> HeldApps {
        HeldApps {
            with_adapters: vec![app.parse().unwrap()],
            ..held
        }
    }

    #[test]
    fn test_render_runs_every_exec_through_groupn_and_marks_the_copy() {
        let app: AppId = "/usr/bin/firefox".parse().unwrap();

        let text = render(
            FIREFOX,
            Path::new("/usr/share/applications/firefox.desktop"),
            &app,
            Some(RuleListKind::Always),
            Path::new("/usr/bin/groupn"),
        );

        assert_eq!(
            text,
            "[Desktop Entry]\nType=Application\nName=Firefox\n\
             Exec=/usr/bin/groupn run --from-desktop --via-vpn -- firefox %u\nActions=new;\n\
             DBusActivatable=false\nX-GrouPN-Rule=/usr/bin/firefox\nX-GrouPN-List=always\n\
             X-GrouPN-Source=/usr/share/applications/firefox.desktop\n\n\
             [Desktop Action new]\nName=New Window\n\
             Exec=/usr/bin/groupn run --from-desktop --via-vpn -- firefox --new-window %u\n"
        );
        assert!(desktop::is_wrapper(&text));
    }

    #[test]
    fn test_a_tool_path_with_spaces_is_quoted_for_exec() {
        assert_eq!(exec_quote("/usr/bin/groupn"), "/usr/bin/groupn");
        assert_eq!(
            exec_quote("/opt/Grou PN/100%/groupn"),
            "\"/opt/Grou PN/100%%/groupn\""
        );
        let args = desktop::exec_args(&desktop::unescape(&exec_quote("/a b/$x"))).unwrap();
        assert_eq!(args, ["/a b/$x"]);
    }

    #[test]
    fn test_a_snap_app_gets_no_wrapper() {
        let root = folder();
        let user = root.join("home/applications");
        let mut snap = entry(&root, "firefox_firefox.desktop", "/snap/bin/firefox");
        snap.package = Package::Snap("firefox".to_owned());

        let plan = plan(
            &user,
            &[snap],
            &[],
            &rules(&["/snap/bin/firefox"], &[]),
            Path::new("/usr/bin/groupn"),
        );

        assert!(plan.is_empty());
    }

    #[test]
    fn test_plan_writes_missing_wrappers_and_removes_ones_without_a_rule() {
        let root = folder();
        let user = root.join("home/applications");
        let groupn = Path::new("/usr/bin/groupn");
        let entries = [
            entry(&root, "firefox.desktop", "/usr/bin/firefox"),
            entry(&root, "vlc.desktop", "/usr/bin/vlc"),
        ];
        let stale = Wrapper {
            path: user.join("old.desktop"),
            text: "x".to_owned(),
        };

        let plan = plan(
            &user,
            &entries,
            std::slice::from_ref(&stale),
            &rules(&[], &["/usr/bin/firefox"]),
            groupn,
        );

        assert_eq!(plan.write.len(), 1);
        assert_eq!(plan.write[0].0, user.join("firefox.desktop"));
        assert!(plan.write[0].1.contains("--direct -- firefox %u"));
        assert_eq!(plan.remove, [stale.path]);
    }

    #[test]
    fn test_plan_leaves_a_current_wrapper_alone_and_rewrites_a_moved_rule() {
        let root = folder();
        let user = root.join("home/applications");
        let groupn = Path::new("/usr/bin/groupn");
        let entries = [entry(&root, "firefox.desktop", "/usr/bin/firefox")];
        let first = plan(
            &user,
            &entries,
            &[],
            &rules(&["/usr/bin/firefox"], &[]),
            groupn,
        );
        let (path, text) = first.write[0].clone();
        let current = [Wrapper { path, text }];

        let same = plan(
            &user,
            &entries,
            &current,
            &rules(&["/usr/bin/firefox"], &[]),
            groupn,
        );
        let moved = plan(
            &user,
            &entries,
            &current,
            &rules(&[], &["/usr/bin/firefox"]),
            groupn,
        );

        assert!(same.is_empty());
        assert_eq!(moved.write.len(), 1);
        assert!(moved.remove.is_empty());
    }

    #[test]
    fn test_an_app_with_only_its_own_adapters_gets_an_entry_that_names_no_list() {
        let root = folder();
        let user = root.join("home/applications");
        let groupn = Path::new("/usr/bin/groupn");
        let entries = [entry(&root, "firefox.desktop", "/usr/bin/firefox")];
        let written = |held: HeldApps| {
            let plan = plan(&user, &entries, &[], &held, groupn);
            assert_eq!(plan.write.len(), 1);
            plan.write[0].1.clone()
        };
        let always = rules(&["/usr/bin/firefox"], &[]);

        let only_adapters = written(preferring(HeldApps::default(), "/usr/bin/firefox"));
        let ruled = written(always.clone());
        let both = written(preferring(always, "/usr/bin/firefox"));

        assert!(
            only_adapters.contains("Exec=/usr/bin/groupn run --from-desktop -- firefox %u\n"),
            "{only_adapters}"
        );
        assert!(!only_adapters.contains(LIST_KEY));
        assert!(desktop::is_wrapper(&only_adapters));
        assert_eq!(both, ruled);
    }

    #[test]
    fn test_an_entry_in_the_users_own_folder_cannot_be_shadowed() {
        let root = folder();
        let user = root.join("home/applications");
        let mut mine = entry(&root, "tool.desktop", "/opt/tool");
        mine.path = user.join("tool.desktop");

        let plan = plan(
            &user,
            &[mine],
            &[],
            &rules(&["/opt/tool"], &[]),
            Path::new("/usr/bin/groupn"),
        );

        assert!(plan.is_empty());
        assert_eq!(plan.unwrappable[0].as_str(), "/opt/tool");
    }

    #[test]
    fn test_apply_writes_and_deletes_and_reading_finds_only_wrappers() {
        let root = folder();
        let user = root.join("applications");
        let theirs = user.join("theirs.desktop");
        desktop::tests::write(&theirs, "[Desktop Entry]\nName=Theirs\n");
        let ours = user.join("ours.desktop");
        let wrapper = format!("[Desktop Entry]\nName=Ours\n{WRAPPER_KEY}=/usr/bin/x\n");
        let gone = user.join("gone.desktop");
        desktop::tests::write(&gone, &wrapper);

        let plan = WrapperPlan {
            write: vec![(ours.clone(), wrapper.clone())],
            remove: vec![gone.clone()],
            unwrappable: Vec::new(),
        };
        plan.apply().unwrap();

        assert_eq!(
            read_wrappers(&user),
            [Wrapper {
                path: ours,
                text: wrapper
            }]
        );
        assert!(theirs.exists() && !gone.exists());
    }
}
