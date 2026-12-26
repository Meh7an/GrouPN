//! The user's running programs, read from `/proc`: which program each process runs and which
//! control group it is in. An app rule holds only for processes in its list's group, so a
//! process of the app outside that group was started before the rule, or around it.

use std::{
    fs,
    path::{Path, PathBuf},
};

use shared::{AppId, RuleListKind};

use super::desktop;

/// The agent's group for each list (M3.2), as `/proc/<pid>/cgroup` names it.
const ALWAYS_GROUP: &str = "/groupn-always";
const NEVER_GROUP: &str = "/groupn-never";
/// What the group of each application with adapters of its own starts with; the digest of its id
/// follows, as 16 hex digits (v0.3 M4.1).
const OWN_GROUPS: &str = "/groupn-app-";

/// One running process of this user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The program it runs, as this process's mount namespace sees it.
    pub exe: PathBuf,
    /// Its cgroup v2 path: "/user.slice/…/app-gnome-firefox-1234.scope".
    pub cgroup: String,
}

impl Process {
    /// The rule list whose group the process is in.
    pub fn list(&self) -> Option<RuleListKind> {
        // The groups of the rules that name a hub profile: "/groupn-always-0a1b2c3d4e5f6071".
        let of_profile = self
            .cgroup
            .strip_prefix(ALWAYS_GROUP)
            .is_some_and(|rest| rest.starts_with('-'));
        if self.is_within(ALWAYS_GROUP) || of_profile {
            Some(RuleListKind::Always)
        } else if self.is_within(NEVER_GROUP) {
            Some(RuleListKind::Never)
        } else {
            None
        }
    }

    /// Whether the process is in the group of `app` alone, which holds it to the adapters it
    /// prefers and to its rule.
    pub fn is_in_own_group(&self, app: &AppId) -> bool {
        self.is_within(&format!("{OWN_GROUPS}{:016x}", app.digest()))
    }

    fn is_within(&self, group: &str) -> bool {
        self.cgroup
            .strip_prefix(group)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// An app the user started: in a desktop session's app scope or a GrouPN group, not a
    /// service of the session.
    pub fn is_app(&self) -> bool {
        self.list().is_some()
            || self.cgroup.starts_with(OWN_GROUPS)
            || self.cgroup.ends_with(".scope")
    }

    /// Whether the process runs the program `app` names: by path, or by the scope Flatpak or
    /// Snap put it in.
    pub fn runs(&self, app: &AppId) -> bool {
        if let Some(flatpak) = desktop::flatpak_app(app.as_str()) {
            return self.scope().contains(&format!("app-flatpak-{flatpak}-"));
        }
        if let Some(snap) = desktop::snap_name(Path::new(app.as_str())) {
            return self.scope().starts_with(&format!("snap.{snap}."));
        }
        let path = Path::new(app.as_str());
        self.exe == path || fs::canonicalize(path).is_ok_and(|resolved| self.exe == resolved)
    }

    fn scope(&self) -> &str {
        self.cgroup.rsplit('/').next().unwrap_or_default()
    }
}

/// The processes of user `uid` under `proc_root`, with the ones whose program can't be read
/// left out.
pub fn scan(proc_root: &Path, uid: u32) -> Vec<Process> {
    let Ok(read) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut processes: Vec<Process> = read
        .flatten()
        .filter_map(|item| {
            let pid: u32 = item.file_name().to_str()?.parse().ok()?;
            let dir = item.path();
            if owner(&fs::read_to_string(dir.join("status")).ok()?)? != uid {
                return None;
            }
            let cgroup = fs::read_to_string(dir.join("cgroup")).ok()?;
            Some(Process {
                pid,
                exe: fs::read_link(dir.join("exe")).ok()?,
                cgroup: unified(&cgroup)?.to_owned(),
            })
        })
        .collect();
    processes.sort_by_key(|process| process.pid);
    processes
}

/// The real user id of this process, from `<proc_root>/self/status`.
pub fn current_uid(proc_root: &Path) -> Option<u32> {
    owner(&fs::read_to_string(proc_root.join("self/status")).ok()?)
}

/// The real user id in a `/proc/<pid>/status` text.
fn owner(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The cgroup v2 line of a `/proc/<pid>/cgroup` text: `0::<path>`.
fn unified(cgroup: &str) -> Option<&str> {
    cgroup.lines().find_map(|line| line.strip_prefix("0::"))
}

/// Whether some process runs `app` where its rule on `list` does not hold it: started before the
/// rule, or not through its menu entry or `groupn run`. While the app prefers adapters of its own
/// (`has_adapters`), its rule holds in its own group too; without them that group is not marked.
pub fn runs_outside(
    processes: &[Process],
    app: &AppId,
    list: RuleListKind,
    has_adapters: bool,
) -> bool {
    processes.iter().any(|process| {
        process.list() != Some(list)
            && !(has_adapters && process.is_in_own_group(app))
            && process.runs(app)
    })
}

/// Whether some process runs `app` outside its own group, so that the adapters it prefers do not
/// hold for it.
pub fn runs_outside_own_group(processes: &[Process], app: &AppId) -> bool {
    processes
        .iter()
        .any(|process| !process.is_in_own_group(app) && process.runs(app))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::apps::desktop::tests::{folder, write};

    fn process(exe: &str, cgroup: &str) -> Process {
        Process {
            pid: 1,
            exe: PathBuf::from(exe),
            cgroup: cgroup.to_owned(),
        }
    }

    #[test]
    fn test_a_process_is_in_a_list_by_its_group() {
        assert_eq!(
            process("/x", "/groupn-always").list(),
            Some(RuleListKind::Always)
        );
        assert_eq!(
            process("/x", "/groupn-never").list(),
            Some(RuleListKind::Never)
        );
        assert_eq!(
            process("/x", "/groupn-always-0a1b2c3d4e5f6071").list(),
            Some(RuleListKind::Always)
        );
        assert_eq!(process("/x", "/groupn-alwaysx").list(), None);
        assert!(process("/x", "/user.slice/app-gnome-x-1.scope").is_app());
        assert!(!process("/x", "/user.slice/user@1000.service/app.slice/dbus.service").is_app());
    }

    #[test]
    fn test_running_outside_its_group_counts_only_the_rules_program() {
        let firefox: AppId = "/usr/bin/firefox".parse().unwrap();
        let inside = [process("/usr/bin/firefox", "/groupn-always")];
        let outside = [process(
            "/usr/bin/firefox",
            "/user.slice/user@1000.service/app.slice/app-gnome-firefox-7.scope",
        )];
        let other = [process("/usr/bin/vlc", "/user.slice/x.scope")];

        let outside_list =
            |processes: &[Process], list| runs_outside(processes, &firefox, list, false);

        assert!(!outside_list(&inside, RuleListKind::Always));
        assert!(outside_list(&outside, RuleListKind::Always));
        assert!(outside_list(&inside, RuleListKind::Never));
        assert!(!outside_list(&other, RuleListKind::Always));
    }

    #[test]
    fn test_an_app_with_its_own_adapters_belongs_in_its_own_group() {
        let firefox: AppId = "/usr/bin/firefox".parse().unwrap();
        let vlc: AppId = "/usr/bin/vlc".parse().unwrap();
        let group = |app: &AppId| format!("/groupn-app-{:016x}", app.digest());
        let own = [process("/usr/bin/firefox", &group(&firefox))];
        let of_vlc = [process("/usr/bin/firefox", &group(&vlc))];
        let in_list = [process("/usr/bin/firefox", "/groupn-always")];
        let list = RuleListKind::Always;

        assert!(!runs_outside(&own, &firefox, list, true));
        assert!(!runs_outside(&in_list, &firefox, list, true));
        assert!(runs_outside(&of_vlc, &firefox, list, true));
        assert!(
            runs_outside(&own, &firefox, list, false),
            "its adapters were cleared, so nothing marks its group"
        );
        assert!(!runs_outside_own_group(&own, &firefox));
        assert!(runs_outside_own_group(&in_list, &firefox));
        assert!(!runs_outside_own_group(&own, &vlc), "it does not run");
        assert!(own[0].is_app());
        assert_eq!(own[0].list(), None);
    }

    #[test]
    fn test_flatpak_and_snap_apps_are_found_by_their_scope() {
        let flatpak: AppId = "/var/lib/flatpak/exports/bin/org.mozilla.firefox"
            .parse()
            .unwrap();
        let snap: AppId = "/snap/bin/firefox".parse().unwrap();

        assert!(
            process(
                "/app/lib/firefox/firefox",
                "/user.slice/app-flatpak-org.mozilla.firefox-1234.scope"
            )
            .runs(&flatpak)
        );
        assert!(
            process(
                "/snap/firefox/7000/usr/lib/firefox/firefox",
                "/user.slice/snap.firefox.firefox-0b1c.scope"
            )
            .runs(&snap)
        );
        assert!(!process("/app/lib/firefox/firefox", "/groupn-always").runs(&flatpak));
    }

    #[cfg(unix)]
    #[test]
    fn test_scan_reads_the_users_processes() {
        let root = folder();
        for (pid, uid, cgroup) in [(10, 1000, "0::/a.scope\n"), (11, 0, "0::/b.scope\n")] {
            let dir = root.join(pid.to_string());
            write(
                &dir.join("status"),
                &format!("Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
            );
            write(&dir.join("cgroup"), cgroup);
            std::os::unix::fs::symlink("/usr/bin/true", dir.join("exe")).unwrap();
        }
        write(&root.join("self/status"), "Uid:\t1000\n");

        let processes = scan(&root, 1000);

        assert_eq!(
            processes,
            [Process {
                pid: 10,
                exe: PathBuf::from("/usr/bin/true"),
                cgroup: "/a.scope".to_owned(),
            }]
        );
    }
}
