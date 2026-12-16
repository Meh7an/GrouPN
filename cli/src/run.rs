//! `groupn run`: starts an application in the agent's group for one rule list (Linux, M3.2).
//!
//! The agent can only move a process into a cgroup, and the CLI runs as the user. So the CLI asks
//! the agent to place the CLI's own process (the agent takes the pid from the connection's
//! credentials, so a caller can place itself and nothing else) and then replaces itself with the
//! application. The process keeps the group through the exec and into every child, for as long
//! as it lives.

use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use clap::Args;
use contract::{PlaceRefusal, v1};
use shared::{AppId, RoutingRule, RuleListKind, RuleLists};

use super::{Client, refused};

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Sends the application's traffic through the VPN, whatever the profile says.
    #[arg(long, conflicts_with = "direct")]
    via_vpn: bool,
    /// Keeps the application's traffic off the VPN, whatever the profile says.
    #[arg(long)]
    direct: bool,
    /// Started by the app's menu entry: with --direct the application starts even when it
    /// cannot be placed, outside the group; anything else still fails closed.
    #[arg(long, hide = true)]
    from_desktop: bool,
    /// The application and its arguments, after `--`.
    #[arg(last = true, required = true, value_name = "APP")]
    command: Vec<OsString>,
}

impl RunArgs {
    /// The list the flags choose, if one.
    fn forced(&self) -> Option<RuleListKind> {
        match (self.via_vpn, self.direct) {
            (true, _) => Some(RuleListKind::Always),
            (_, true) => Some(RuleListKind::Never),
            _ => None,
        }
    }

    /// A menu entry's never-list app: it opens even when it cannot be placed, since outside the
    /// group it only loses "direct". An always-list app stays closed, as its group fails closed.
    fn opens_anyway(&self) -> bool {
        self.from_desktop && self.forced() == Some(RuleListKind::Never)
    }
}

/// What to start once the agent has placed this process.
#[derive(Debug, PartialEq, Eq)]
struct Launch {
    /// The program as found, which a symlink may point elsewhere.
    program: PathBuf,
    /// The name the user typed, which the program sees as its own.
    name: OsString,
    args: Vec<OsString>,
}

/// Starts the application in the group of its list; returns only when it could not.
///
/// # Errors
/// Why the application was not found, no list suits it, the agent refused to place this
/// process, or the exec failed.
pub async fn run(client: &mut Client, args: RunArgs) -> Result<()> {
    let around = Surroundings::current();
    if args.from_desktop {
        wait_for_launcher_unit();
    }
    match place(client, &args, &around).await {
        Ok(launch) => Err(exec(&launch)),
        Err(error) => open_anyway(&args, &around, error),
    }
}

/// How long a menu entry's start waits for its launcher to move it into the launcher's unit.
const LAUNCHER_WAIT: Duration = Duration::from_millis(500);
const LAUNCHER_POLL: Duration = Duration::from_millis(10);

/// GNOME Shell moves an app it has just started into its own systemd scope, through the system
/// manager, which would also move it out of the group the agent put it in. So a menu entry's
/// start waits for that move before asking to be placed, and the agent's move comes last. A
/// launcher that starts the app as a unit of its own (Plasma) has done so already; one that
/// makes none costs at most [`LAUNCHER_WAIT`]. Nothing else runs yet, so it simply sleeps.
fn wait_for_launcher_unit() {
    let start = Instant::now();
    while start.elapsed() < LAUNCHER_WAIT {
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        if in_launcher_unit(&cgroup) {
            return;
        }
        std::thread::sleep(LAUNCHER_POLL);
    }
}

/// Whether a `/proc/<pid>/cgroup` text puts the process in a unit a desktop launcher made for
/// an app: GNOME Shell's `app-gnome-<id>-<pid>.scope`, Plasma's `app-<id>@<n>.service`.
fn in_launcher_unit(cgroup: &str) -> bool {
    cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .and_then(|path| path.rsplit('/').next())
        .is_some_and(|unit| {
            unit.starts_with("app-") && (unit.ends_with(".scope") || unit.ends_with(".service"))
        })
}

/// The agent could not be reached: only a menu entry's never-list app still opens.
///
/// # Errors
/// `error` when the application must not open, or why it could not start.
pub fn unreachable(args: &RunArgs, error: anyhow::Error) -> Result<()> {
    open_anyway(args, &Surroundings::current(), error)
}

/// Starts the application outside any group when [`RunArgs::opens_anyway`] allows it, saying
/// why on stderr (the journal, for a menu entry); otherwise returns `error`.
fn open_anyway(args: &RunArgs, around: &Surroundings, error: anyhow::Error) -> Result<()> {
    if !args.opens_anyway() {
        return Err(error);
    }
    eprintln!("groupn: starting it outside its group: {error:#}");
    let (name, rest) = args
        .command
        .split_first()
        .context("name the application after `--`")?;
    let launch = Launch {
        program: find_program(name, around)?,
        name: name.clone(),
        args: rest.to_vec(),
    };
    Err(exec(&launch))
}

/// Where a bare program name is looked for.
#[derive(Debug)]
struct Surroundings {
    path: Option<OsString>,
    cwd: PathBuf,
}

impl Surroundings {
    fn current() -> Self {
        Self {
            path: env::var_os("PATH"),
            cwd: env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
        }
    }
}

/// Finds the application, chooses its list and has the agent place this process in it.
async fn place(client: &mut Client, args: &RunArgs, around: &Surroundings) -> Result<Launch> {
    let (name, rest) = args
        .command
        .split_first()
        .context("name the application after `--`")?;
    let program = find_program(name, around)?;
    let names = rule_names(&program)?;
    let rules = listed_rules(client).await?;
    let list = choose(&rules, &names, args.forced())?;
    let answer = client
        .place_caller(v1::PlaceCallerRequest {
            list: v1::RuleList::from(list).into(),
        })
        .await?
        .into_inner();
    match answer.result {
        Some(v1::place_caller_response::Result::Placed(_)) => Ok(Launch {
            program,
            name: name.clone(),
            args: rest.to_vec(),
        }),
        Some(v1::place_caller_response::Result::Refused(refusal)) => {
            let reason = PlaceRefusal::try_from(refusal.reason())
                .context("the agent refused for a reason this build cannot read")?;
            bail!("{}", refusal_text(reason, list, &names[0]))
        }
        Some(v1::place_caller_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The list as the commands name it.
const fn word(list: RuleListKind) -> &'static str {
    match list {
        RuleListKind::Always => "always",
        RuleListKind::Never => "never",
    }
}

fn refusal_text(reason: PlaceRefusal, list: RuleListKind, app: &AppId) -> String {
    match reason {
        PlaceRefusal::NoRule => {
            let list = word(list);
            format!(
                "no {list} application rule exists, so nothing marks the traffic of its group; \
                 add one first, as in `groupn rules add {list} app:{app}`"
            )
        }
        other => other.to_string(),
    }
}

/// The rules the agent keeps, to match the application against.
async fn listed_rules(client: &mut Client) -> Result<RuleLists> {
    let answer = client.list_rules(v1::ListRulesRequest {}).await?;
    match answer.into_inner().result {
        Some(v1::list_rules_response::Result::Rules(rules)) => {
            RuleLists::try_from(rules).context("the agent sent rules this build cannot read")
        }
        Some(v1::list_rules_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// Where `name` is: a path as given when it has a slash, else the first match on `PATH`.
fn find_program(name: &OsStr, around: &Surroundings) -> Result<PathBuf> {
    let text = name.to_string_lossy();
    if text.contains('/') {
        let path = around.cwd.join(name);
        return if is_executable(&path) {
            Ok(path)
        } else {
            bail!("{text} is not an executable file")
        };
    }
    let dirs = around.path.as_deref().unwrap_or_default();
    for dir in env::split_paths(dirs) {
        // An empty entry of PATH is the current directory.
        let dir = if dir.as_os_str().is_empty() {
            around.cwd.clone()
        } else {
            around.cwd.join(dir)
        };
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Ok(candidate);
        }
    }
    bail!("{text} is not on PATH")
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The names a rule may give the application: its canonical path, which a symlink such as
/// `/usr/bin/firefox` resolves to, and the path it was found at.
fn rule_names(program: &Path) -> Result<Vec<AppId>> {
    let canonical = program
        .canonicalize()
        .with_context(|| format!("cannot resolve {}", program.display()))?;
    let mut names = Vec::new();
    for path in [canonical, program.to_path_buf()] {
        let text = path.to_str().with_context(|| {
            format!(
                "{} is not valid UTF-8, so no rule can name it",
                path.display()
            )
        })?;
        let id: AppId = text
            .parse()
            .with_context(|| format!("{text} cannot be named by a rule"))?;
        if !names.contains(&id) {
            names.push(id);
        }
    }
    Ok(names)
}

/// The list to place the application in: the one the flags choose, else the one that holds its
/// rule. A flag that contradicts the application's own rule is refused, so the rules stay the
/// one place that says where an application goes.
fn choose(
    rules: &RuleLists,
    names: &[AppId],
    forced: Option<RuleListKind>,
) -> Result<RuleListKind> {
    // The name the rule gives the application, which `rules update` must be told.
    let holder = |kind| {
        rules.list(kind).iter().find_map(|rule| match rule {
            RoutingRule::App(app) if app.profile().is_none() && names.contains(app.id()) => {
                Some(app.id())
            }
            _ => None,
        })
    };
    let app = &names[0];
    // A rule in both lists is decided by *never*, as the router does.
    let own = holder(RuleListKind::Never)
        .map(|id| (RuleListKind::Never, id))
        .or_else(|| holder(RuleListKind::Always).map(|id| (RuleListKind::Always, id)));
    match (forced, own) {
        (Some(wanted), Some((own, rule))) if wanted != own => bail!(
            "app:{rule} is on the {} list, which this contradicts; change the rule first, \
             as in `groupn rules update app:{rule} --list {}`",
            word(own),
            word(wanted)
        ),
        (Some(list), _) | (None, Some((list, _))) => Ok(list),
        (None, None) => bail!(
            "no application rule names {app}; add one, as in `groupn rules add always app:{app}`, \
             or say where it goes with --via-vpn or --direct"
        ),
    }
}

/// Replaces this process with the application. Returns only the error that stopped it.
#[cfg(unix)]
fn exec(launch: &Launch) -> anyhow::Error {
    use std::os::unix::process::CommandExt;

    let error = std::process::Command::new(&launch.program)
        .arg0(&launch.name)
        .args(&launch.args)
        .exec();
    anyhow::anyhow!("cannot start {}: {error}", launch.program.display())
}

#[cfg(not(unix))]
fn exec(_launch: &Launch) -> anyhow::Error {
    anyhow::anyhow!("groupn run is only available on Linux")
}

#[cfg(test)]
mod tests {
    use shared::DomainMatch;

    use super::*;

    fn rules(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, entries) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for entry in entries {
                let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
                lists.add(kind, rule).unwrap();
            }
        }
        lists
    }

    fn names(paths: &[&str]) -> Vec<AppId> {
        paths.iter().map(|path| path.parse().unwrap()).collect()
    }

    #[test]
    fn test_without_a_flag_the_applications_own_rule_chooses_the_list() {
        let lists = rules(&["app:/usr/bin/firefox"], &["app:/usr/bin/curl"]);

        assert_eq!(
            choose(&lists, &names(&["/usr/bin/firefox"]), None).unwrap(),
            RuleListKind::Always
        );
        assert_eq!(
            choose(&lists, &names(&["/usr/bin/curl"]), None).unwrap(),
            RuleListKind::Never
        );
    }

    #[test]
    fn test_a_rule_may_name_the_symlink_or_what_it_points_to() {
        let lists = rules(&["app:/usr/bin/firefox"], &[]);
        let found = names(&["/usr/lib/firefox/firefox", "/usr/bin/firefox"]);

        assert_eq!(choose(&lists, &found, None).unwrap(), RuleListKind::Always);
    }

    #[test]
    fn test_without_a_flag_or_a_rule_the_choice_is_refused_with_what_to_do() {
        let lists = rules(&["app:/usr/bin/firefox"], &[]);

        let error = choose(&lists, &names(&["/usr/bin/vlc"]), None).unwrap_err();

        let text = error.to_string();
        assert!(
            text.contains("no application rule names /usr/bin/vlc"),
            "{text}"
        );
        assert!(
            text.contains("groupn rules add always app:/usr/bin/vlc"),
            "{text}"
        );
        assert!(text.contains("--via-vpn or --direct"), "{text}");
    }

    #[test]
    fn test_a_flag_without_a_rule_for_the_application_chooses_its_list() {
        let lists = rules(&[], &["app:/usr/bin/curl"]);

        assert_eq!(
            choose(
                &lists,
                &names(&["/usr/bin/vlc"]),
                Some(RuleListKind::Always)
            )
            .unwrap(),
            RuleListKind::Always
        );
        assert_eq!(
            choose(
                &lists,
                &names(&["/usr/bin/curl"]),
                Some(RuleListKind::Never)
            )
            .unwrap(),
            RuleListKind::Never
        );
    }

    #[test]
    fn test_a_flag_that_contradicts_the_applications_rule_is_refused() {
        let lists = rules(&[], &["app:/usr/bin/curl"]);

        let error = choose(
            &lists,
            &names(&["/usr/bin/curl"]),
            Some(RuleListKind::Always),
        )
        .unwrap_err();

        let text = error.to_string();
        assert!(
            text.contains("app:/usr/bin/curl is on the never list"),
            "{text}"
        );
        assert!(text.contains("--list always"), "{text}");
    }

    #[test]
    fn test_a_refusal_names_the_rule_as_stored_not_the_symlinks_target() {
        let lists = rules(&["app:/usr/bin/python3"], &[]);
        let found = names(&["/usr/bin/python3.15", "/usr/bin/python3"]);

        let error = choose(&lists, &found, Some(RuleListKind::Never)).unwrap_err();

        let text = error.to_string();
        assert!(
            text.contains("app:/usr/bin/python3 is on the always list"),
            "{text}"
        );
        assert!(
            text.contains("rules update app:/usr/bin/python3 --list never"),
            "{text}"
        );
    }

    #[test]
    fn test_a_rule_for_another_profile_does_not_name_the_application() {
        let mut lists = RuleLists::new();
        let scoped = RoutingRule::App(shared::AppRule::new(
            "/usr/bin/curl".parse().unwrap(),
            Some("work".to_owned()),
        ));
        lists.add(RuleListKind::Never, scoped).unwrap();

        assert!(choose(&lists, &names(&["/usr/bin/curl"]), None).is_err());
    }

    #[test]
    fn test_a_domain_rule_is_not_an_application_rule() {
        let lists = rules(&["curl.example"], &[]);

        assert!(choose(&lists, &names(&["curl.example"]), None).is_err());
    }

    #[test]
    fn test_the_flags_choose_a_list_and_none_means_the_rule_does() {
        let args = |via_vpn, direct| RunArgs {
            via_vpn,
            direct,
            from_desktop: false,
            command: Vec::new(),
        };

        assert_eq!(args(true, false).forced(), Some(RuleListKind::Always));
        assert_eq!(args(false, true).forced(), Some(RuleListKind::Never));
        assert_eq!(args(false, false).forced(), None);
    }

    #[test]
    fn test_a_launchers_app_unit_is_told_from_its_own_unit() {
        let unit = |path: &str| in_launcher_unit(&format!("0::{path}\n"));

        assert!(unit(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-org.gnome.TextEditor-4886.scope"
        ));
        assert!(unit(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.gnome.Calculator@fd32.service"
        ));
        assert!(!unit(
            "/user.slice/user-1000.slice/user@1000.service/session.slice/org.gnome.Shell@wayland.service"
        ));
        assert!(!unit("/user.slice/user-1000.slice/session-3.scope"));
        assert!(!unit("/groupn-always"));
        assert!(!in_launcher_unit(""));
    }

    #[test]
    fn test_only_a_menu_entrys_never_app_opens_when_it_cannot_be_placed() {
        let args = |via_vpn, direct, from_desktop| RunArgs {
            via_vpn,
            direct,
            from_desktop,
            command: vec![OsString::from("/no/such/program")],
        };

        assert!(args(false, true, true).opens_anyway());
        assert!(!args(true, false, true).opens_anyway());
        assert!(!args(false, false, true).opens_anyway());
        assert!(!args(false, true, false).opens_anyway());

        let refused = unreachable(&args(true, false, true), anyhow::anyhow!("agent away"));
        assert_eq!(refused.unwrap_err().to_string(), "agent away");
        let missing = unreachable(&args(false, true, true), anyhow::anyhow!("agent away"));
        assert!(
            missing
                .unwrap_err()
                .to_string()
                .contains("not an executable")
        );
    }

    #[test]
    fn test_a_no_rule_refusal_says_how_to_add_one() {
        let app: AppId = "/usr/bin/curl".parse().unwrap();

        let text = refusal_text(PlaceRefusal::NoRule, RuleListKind::Never, &app);

        assert!(text.contains("no never application rule exists"), "{text}");
        assert!(
            text.contains("`groupn rules add never app:/usr/bin/curl`"),
            "{text}"
        );
        assert_eq!(
            refusal_text(PlaceRefusal::NotSupported, RuleListKind::Never, &app),
            PlaceRefusal::NotSupported.to_string()
        );
    }

    #[cfg(unix)]
    mod files {
        use std::{
            fs,
            os::unix::fs::{PermissionsExt, symlink},
            sync::atomic::{AtomicU32, Ordering},
        };

        use super::*;

        fn folder() -> PathBuf {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = env::temp_dir().join(format!(
                "groupn-run-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            dir.canonicalize().unwrap()
        }

        fn program(dir: &Path, name: &str, mode: u32) -> PathBuf {
            let path = dir.join(name);
            fs::write(&path, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        }

        fn around(path: &str, cwd: &Path) -> Surroundings {
            Surroundings {
                path: Some(OsString::from(path)),
                cwd: cwd.to_path_buf(),
            }
        }

        #[test]
        fn test_a_bare_name_is_the_first_executable_on_path() {
            let first = folder();
            let second = folder();
            program(&first, "app", 0o644);
            let wanted = program(&second, "app", 0o755);
            let path = env::join_paths([&first, &second]).unwrap();

            let found = find_program(OsStr::new("app"), &around(path.to_str().unwrap(), &first));

            assert_eq!(found.unwrap(), wanted, "a file that cannot run is skipped");
        }

        #[test]
        fn test_a_name_with_a_slash_is_taken_from_the_current_folder_and_never_from_path() {
            let dir = folder();
            let wanted = program(&dir, "tool", 0o755);

            let relative = find_program(OsStr::new("./tool"), &around("", &dir));
            let absolute = find_program(wanted.as_os_str(), &around("", Path::new("/")));
            let absent = find_program(OsStr::new("./missing"), &around("", &dir));

            assert_eq!(relative.unwrap(), dir.join("./tool"));
            assert_eq!(absolute.unwrap(), wanted);
            assert!(
                absent
                    .unwrap_err()
                    .to_string()
                    .contains("not an executable")
            );
        }

        #[test]
        fn test_a_name_that_is_nowhere_on_path_is_refused() {
            let dir = folder();

            let error = find_program(
                OsStr::new("nothing-here"),
                &around(dir.to_str().unwrap(), &dir),
            )
            .unwrap_err();

            assert_eq!(error.to_string(), "nothing-here is not on PATH");
        }

        #[test]
        fn test_an_empty_path_entry_is_the_current_folder() {
            let dir = folder();
            let wanted = program(&dir, "here", 0o755);

            let found = find_program(OsStr::new("here"), &around("", &dir));

            assert_eq!(found.unwrap(), wanted);
        }

        #[test]
        fn test_a_symlink_has_two_names_its_target_first() {
            let dir = folder();
            let target = program(&dir, "real", 0o755);
            let link = dir.join("alias");
            symlink(&target, &link).unwrap();

            let found = rule_names(&link).unwrap();

            assert_eq!(
                found,
                names(&[target.to_str().unwrap(), link.to_str().unwrap()])
            );
        }
    }
}
