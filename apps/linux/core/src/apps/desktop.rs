//! Desktop entries (the freedesktop.org Desktop Entry Specification): the apps the app menu
//! shows, read from the XDG data folders, with the program each starts. The program is what an
//! app rule names, as `groupn run` finds it: the path on `PATH`, after any `env VAR=value`. A
//! Flatpak app is named by the launcher Flatpak exports for it, so the id stays a path that
//! `groupn run` can start.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

use shared::AppId;

/// The group that holds an entry's keys.
pub const MAIN_GROUP: &str = "[Desktop Entry]";
/// The key that marks an entry as one of GrouPN's wrappers, holding its rule's id.
pub const WRAPPER_KEY: &str = "X-GrouPN-Rule";

/// How an app was installed, which says how its menu entry starts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Package {
    Native,
    /// A Flatpak app, by its application id: "org.mozilla.firefox".
    Flatpak(String),
    /// A Snap, by its command's name: "firefox".
    Snap(String),
}

/// One desktop entry the app menu shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntry {
    /// The desktop file id: "org.gnome.Nautilus.desktop", "kde-foo.desktop" for a subfolder.
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    /// An icon theme name, or an absolute path.
    pub icon: Option<String>,
    /// The program the entry starts, which a rule names.
    pub rule_id: AppId,
    pub package: Package,
    /// The whole file, which a wrapper copies.
    pub text: String,
}

/// Where desktop entries live, most important first, and what the session needs to read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// `$XDG_DATA_HOME/applications`, where wrappers are written.
    pub user_dir: PathBuf,
    /// Every `applications` folder, the user's first.
    pub dirs: Vec<PathBuf>,
    /// `XDG_CURRENT_DESKTOP`'s names, for `OnlyShowIn` and `NotShowIn`.
    pub desktops: Vec<String>,
    /// `PATH`'s folders, where a bare program name is looked for.
    pub path: Vec<PathBuf>,
}

impl Places {
    /// The places from this process's environment, with the specification's defaults.
    pub fn from_env() -> Self {
        let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let data_home = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let data_dirs = env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
        let user_dir = data_home.join("applications");
        let mut dirs = vec![user_dir.clone()];
        dirs.extend(
            data_dirs
                .split(':')
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("applications")),
        );
        // A session sets these through Flatpak's and snapd's profile scripts; an app started
        // without them (from a terminal, over SSH) still lists those apps.
        let packaged = [
            home.join(".local/share/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        ];
        for dir in packaged {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        Self {
            user_dir,
            dirs,
            desktops: env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .split(':')
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
            path: env::var_os("PATH")
                .map(|path| env::split_paths(&path).collect())
                .unwrap_or_default(),
        }
    }
}

/// Every app the menu shows, the first entry of each id winning as the specification says.
/// GrouPN's own wrappers are skipped, so the entry they shadow is found instead.
pub fn scan(places: &Places) -> Vec<DesktopEntry> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for dir in &places.dirs {
        let mut files = Vec::new();
        collect(dir, dir, &mut files);
        files.sort();
        for (id, path) in files {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if is_wrapper(&text) || seen.contains(&id) {
                continue;
            }
            seen.insert(id.clone());
            if let Some(entry) = parse(&id, &path, text, places) {
                entries.push(entry);
            }
        }
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

/// The `.desktop` files under `dir`, with their desktop file ids.
fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for item in read.flatten() {
        let path = item.path();
        if path.is_dir() {
            collect(root, &path, files);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "desktop")
        {
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let id = relative.to_string_lossy().replace('/', "-");
            files.push((id, path));
        }
    }
}

/// Whether a desktop file is one of GrouPN's wrappers.
pub fn is_wrapper(text: &str) -> bool {
    value(text, MAIN_GROUP, WRAPPER_KEY).is_some()
}

/// Reads one entry; `None` for one the menu does not show (hidden, another desktop's, not an
/// application, not installed) or whose program cannot be found.
pub fn parse(id: &str, path: &Path, text: String, places: &Places) -> Option<DesktopEntry> {
    let key = |name: &str| value(&text, MAIN_GROUP, name).map(unescape);
    if key("Type").as_deref() != Some("Application")
        || key("Hidden").as_deref() == Some("true")
        || key("NoDisplay").as_deref() == Some("true")
    {
        return None;
    }
    let shown_in = |name: &str| {
        key(name).is_some_and(|list| {
            list.split(';')
                .any(|desktop| places.desktops.iter().any(|current| current == desktop))
        })
    };
    if (key("OnlyShowIn").is_some() && !shown_in("OnlyShowIn")) || shown_in("NotShowIn") {
        return None;
    }
    if let Some(try_exec) = key("TryExec") {
        find_program(&try_exec, &places.path)?;
    }
    let args = exec_args(&key("Exec")?)?;
    let (rule_id, package) = match key("X-Flatpak") {
        Some(app) => (flatpak_launcher(path, &app), Package::Flatpak(app)),
        None => {
            let program = find_program(program_arg(&args)?, &places.path)?;
            let package = snap_name(&program).map_or(Package::Native, Package::Snap);
            (program, package)
        }
    };
    Some(DesktopEntry {
        id: id.to_owned(),
        path: path.to_path_buf(),
        name: key("Name").filter(|name| !name.is_empty())?,
        icon: key("Icon").filter(|icon| !icon.is_empty()),
        rule_id: rule_id.to_str()?.parse().ok()?,
        package,
        text,
    })
}

/// The unlocalized value of `key` in `group`, as written (escapes kept).
pub fn value<'a>(text: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let mut current = "";
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            current = line;
            continue;
        }
        if current != group {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim());
        }
    }
    None
}

/// Undoes a string value's escapes: `\s`, `\n`, `\t`, `\r` and `\\`.
pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Splits an Exec value into its arguments: spaces separate them, double quotes hold one with
/// `\"`, `` \` ``, `\$` and `\\` escaped, and field codes such as `%u` are dropped. `None` for a
/// quote left open.
pub fn exec_args(exec: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut chars = exec.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else {
            break;
        };
        let mut arg = String::new();
        if first == '"' {
            chars.next();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => arg.push(chars.next()?),
                    c => arg.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                arg.push(c);
            }
        }
        if let Some(arg) = expand_field_codes(&arg) {
            args.push(arg);
        }
    }
    Some(args)
}

/// `%%` is a percent sign; a field code alone is dropped, and inside an argument removed.
fn expand_field_codes(arg: &str) -> Option<String> {
    if arg.len() == 2 && arg.starts_with('%') && arg != "%%" {
        return None;
    }
    let mut out = String::with_capacity(arg.len());
    let mut chars = arg.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
        } else if chars.next() == Some('%') {
            out.push('%');
        }
    }
    Some(out)
}

/// The program among the Exec arguments: the first, or the one `env` starts after its
/// `VAR=value` settings and options.
pub fn program_arg(args: &[String]) -> Option<&str> {
    let first = args.first()?;
    if Path::new(first)
        .file_name()
        .is_some_and(|name| name == "env")
    {
        return args[1..]
            .iter()
            .find(|arg| !arg.contains('=') && !arg.starts_with('-'))
            .map(String::as_str);
    }
    Some(first)
}

/// Where `name` is, as a shell finds it: a path as given when absolute, else the first
/// executable file of that name in `path`.
pub fn find_program(name: &str, path: &[PathBuf]) -> Option<PathBuf> {
    if name.contains('/') {
        let program = PathBuf::from(name);
        return (program.is_absolute() && is_executable(&program)).then_some(program);
    }
    path.iter()
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The launcher Flatpak exports beside the entry: `…/exports/bin/<app>` for an entry in
/// `…/exports/share/applications`, else the system installation's.
fn flatpak_launcher(entry: &Path, app: &str) -> PathBuf {
    let exports = entry
        .parent()
        .filter(|dir| dir.ends_with("exports/share/applications"))
        .and_then(Path::parent)
        .and_then(Path::parent);
    exports
        .map_or_else(
            || PathBuf::from("/var/lib/flatpak/exports"),
            Path::to_path_buf,
        )
        .join("bin")
        .join(app)
}

/// The Snap a program belongs to: `/snap/bin/firefox` is the Snap command "firefox".
pub fn snap_name(program: &Path) -> Option<String> {
    program
        .strip_prefix("/snap/bin")
        .ok()
        .and_then(|rest| rest.to_str())
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        .map(str::to_owned)
}

/// The Flatpak app a launcher path names: `…/exports/bin/org.mozilla.firefox`.
pub fn flatpak_app(id: &str) -> Option<&str> {
    let (dir, app) = id.rsplit_once('/')?;
    (dir.ends_with("flatpak/exports/bin") && !app.is_empty()).then_some(app)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    pub(crate) fn folder() -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = env::temp_dir().join(format!(
            "groupn-desktop-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[cfg(unix)]
    pub(crate) fn program(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    pub(crate) fn places(root: &Path) -> Places {
        Places {
            user_dir: root.join("home/applications"),
            dirs: vec![
                root.join("home/applications"),
                root.join("system/applications"),
            ],
            desktops: vec!["GNOME".to_owned()],
            path: vec![root.join("bin")],
        }
    }

    pub(crate) fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn test_exec_splits_quotes_and_drops_field_codes() {
        let args = exec_args(r#"env A=1 "/opt/My App/run" --name "say \"hi\"" 100%% %U"#).unwrap();

        assert_eq!(
            args,
            [
                "env",
                "A=1",
                "/opt/My App/run",
                "--name",
                "say \"hi\"",
                "100%"
            ]
        );
        assert_eq!(program_arg(&args), Some("/opt/My App/run"));
        assert_eq!(exec_args("\"open"), None);
    }

    #[test]
    fn test_values_come_from_the_main_group_unlocalized() {
        let text = "[Desktop Entry]\nName[de]=Feuerfuchs\nName = Firefox\n\
                    [Desktop Action new]\nName=New Window\n";

        assert_eq!(value(text, MAIN_GROUP, "Name"), Some("Firefox"));
        assert_eq!(value(text, MAIN_GROUP, "Exec"), None);
        assert_eq!(unescape(r"a\sb\\c\;"), r"a b\c\;");
    }

    #[test]
    fn test_snap_and_flatpak_names() {
        assert_eq!(
            snap_name(Path::new("/snap/bin/firefox")).as_deref(),
            Some("firefox")
        );
        assert_eq!(snap_name(Path::new("/usr/bin/firefox")), None);
        assert_eq!(
            flatpak_app("/var/lib/flatpak/exports/bin/org.mozilla.firefox"),
            Some("org.mozilla.firefox")
        );
        assert_eq!(flatpak_app("/usr/bin/firefox"), None);
        assert_eq!(
            flatpak_launcher(
                Path::new("/home/u/.local/share/flatpak/exports/share/applications/a.b.desktop"),
                "a.b"
            ),
            PathBuf::from("/home/u/.local/share/flatpak/exports/bin/a.b")
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_scan_lists_shown_apps_by_their_program_and_skips_wrappers() {
        let root = folder();
        let places = places(&root);
        let firefox = program(&root, "bin/firefox");
        let system = root.join("system/applications");
        write(
            &system.join("firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nIcon=firefox\n\
             Exec=env MOZ_X=1 firefox %u\n",
        );
        write(
            &system.join("hidden.desktop"),
            "[Desktop Entry]\nType=Application\nName=Hidden\nNoDisplay=true\nExec=firefox\n",
        );
        write(
            &system.join("kde/only.desktop"),
            "[Desktop Entry]\nType=Application\nName=KDE Only\nOnlyShowIn=KDE;\nExec=firefox\n",
        );
        write(
            &system.join("missing.desktop"),
            "[Desktop Entry]\nType=Application\nName=Missing\nExec=nothing-here\n",
        );
        write(
            &system.join("org.example.App.desktop"),
            "[Desktop Entry]\nType=Application\nName=App\nX-Flatpak=org.example.App\n\
             Exec=/usr/bin/flatpak run org.example.App\n",
        );
        write(
            &places.user_dir.join("firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=groupn run -- firefox\n\
             X-GrouPN-Rule=/x\n",
        );

        let entries = scan(&places);

        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["App", "Firefox"]);
        let firefox_entry = &entries[1];
        assert_eq!(firefox_entry.rule_id.as_str(), firefox.to_str().unwrap());
        assert_eq!(firefox_entry.path, system.join("firefox.desktop"));
        assert_eq!(firefox_entry.icon.as_deref(), Some("firefox"));
        assert_eq!(firefox_entry.package, Package::Native);
        assert_eq!(
            entries[0].package,
            Package::Flatpak("org.example.App".to_owned())
        );
        assert_eq!(
            entries[0].rule_id.as_str(),
            "/var/lib/flatpak/exports/bin/org.example.App"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_the_users_own_entry_wins_over_the_systems() {
        let root = folder();
        let places = places(&root);
        program(&root, "bin/editor");
        write(
            &root.join("system/applications/editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=System Editor\nExec=editor\n",
        );
        write(
            &places.user_dir.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=My Editor\nExec=editor\n",
        );

        let entries = scan(&places);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "My Editor");
    }
}
