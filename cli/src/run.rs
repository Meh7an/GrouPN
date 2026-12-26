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
use shared::{
    AdapterExceptions, AppId, ProfileId, ProfileNames, RoutingRule, RuleListKind, RuleLists,
};

use super::{Client, adapters, profiles, refused};

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Sends the application's traffic through the VPN, whatever the profile says.
    #[arg(long, conflicts_with = "direct")]
    via_vpn: bool,
    /// Sends the application's traffic through this hub profile, by name or id, whichever is
    /// selected.
    #[arg(long, value_name = "PROFILE", conflicts_with = "direct")]
    via: Option<String>,
    /// Keeps the application's traffic off the VPN, whatever the profile says.
    #[arg(long)]
    direct: bool,
    /// Started by the app's menu entry: an application that cannot be placed starts outside its
    /// group, but for one on the always list, which still fails closed.
    #[arg(long, hide = true)]
    from_desktop: bool,
    /// The application and its arguments, after `--`.
    #[arg(last = true, required = true, value_name = "APP")]
    command: Vec<OsString>,
}

impl RunArgs {
    /// The list the flags choose, if one.
    fn forced(&self) -> Option<RuleListKind> {
        match (self.via_vpn || self.via.is_some(), self.direct) {
            (true, _) => Some(RuleListKind::Always),
            (_, true) => Some(RuleListKind::Never),
            _ => None,
        }
    }

    /// Whether a menu entry's application opens even when it cannot be placed. Outside its group
    /// one on the never list only loses "direct", and one with nothing but adapters of its own,
    /// whose entry has no flag, only loses those. One on the always list stays closed, as its
    /// group fails closed: by the entry's flag, or by the rule `own` where the agent told it.
    fn opens_anyway(&self, own: Option<RuleListKind>) -> bool {
        self.from_desktop && self.forced().or(own) != Some(RuleListKind::Always)
    }
}

/// Why this process was not placed.
#[derive(Debug)]
struct Unplaced {
    error: anyhow::Error,
    /// The list the application's own rule is on; `None` without one, or before the agent told it.
    own: Option<RuleListKind>,
}

impl From<anyhow::Error> for Unplaced {
    fn from(error: anyhow::Error) -> Self {
        Self { error, own: None }
    }
}

/// The group of applications to be placed in: a list, and the hub profile its rules name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Group {
    list: RuleListKind,
    via: Option<ProfileId>,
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
        Err(unplaced) => open_anyway(&args, &around, unplaced),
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

/// The agent could not be reached: a menu entry's application still opens, unless the entry says
/// that it is on the always list.
///
/// # Errors
/// `error` when the application must not open, or why it could not start.
pub fn unreachable(args: &RunArgs, error: anyhow::Error) -> Result<()> {
    open_anyway(args, &Surroundings::current(), error.into())
}

/// Starts the application outside any group when [`RunArgs::opens_anyway`] allows it, saying
/// why on stderr (the journal, for a menu entry); otherwise returns the error.
fn open_anyway(args: &RunArgs, around: &Surroundings, unplaced: Unplaced) -> Result<()> {
    let Unplaced { error, own } = unplaced;
    if !args.opens_anyway(own) {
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

/// Finds the application and its rule, and has the agent place this process by them.
async fn place(
    client: &mut Client,
    args: &RunArgs,
    around: &Surroundings,
) -> Result<Launch, Unplaced> {
    let (name, rest) = args
        .command
        .split_first()
        .context("name the application after `--`")?;
    let program = find_program(name, around)?;
    let names = rule_names(&program)?;
    let rules = listed_rules(client).await?;
    let launch = Launch {
        program,
        name: name.clone(),
        args: rest.to_vec(),
    };
    match place_by(client, args, &names, &rules).await {
        Ok(()) => Ok(launch),
        Err(error) => Err(Unplaced {
            error,
            own: own_rule(&rules, &names).map(|(group, _)| group.list),
        }),
    }
}

/// Chooses the group of the application called `names` and has the agent place this process in it.
async fn place_by(
    client: &mut Client,
    args: &RunArgs,
    names: &[AppId],
    rules: &RuleLists,
) -> Result<()> {
    let profiles = if args.via.is_some() || rules.entries().any(|entry| entry.via.is_some()) {
        profiles::names(client).await?
    } else {
        ProfileNames::default()
    };
    let via = args
        .via
        .as_deref()
        .map(|key| {
            profiles.find(key).with_context(|| {
                format!("no profile is called {key}; `groupn profiles` shows them")
            })
        })
        .transpose()?;
    let preferring = adapters::exceptions(client).await?;
    if let Some(app) = excepted(&preferring, rules, names, args.forced())? {
        if args.forced().is_some() {
            choose(rules, names, args.forced(), via, &profiles)?;
        }
        let request = v1::PlaceCallerRequest {
            app: Some(app.to_string()),
            ..v1::PlaceCallerRequest::default()
        };
        match ask(client, request).await? {
            None => return Ok(()),
            // The exception does not act on this device, but the application's rule may.
            Some(PlaceRefusal::NoRule) if own_rule(rules, names).is_some() => {}
            Some(PlaceRefusal::NoRule) => {
                bail!("the adapters {app} prefers are not enforced on this device")
            }
            Some(other) => bail!("{other}"),
        }
    }
    let group = choose(rules, names, args.forced(), via, &profiles)?;
    // A rule for a profile this device no longer has does not act, so it must not keep the
    // application's menu entry from opening either.
    if args.from_desktop && group.via.is_some_and(|id| profiles.name(id).is_none()) {
        eprintln!("groupn: starting it outside its group: its rule's profile is not on the device");
        return Ok(());
    }
    let request = v1::PlaceCallerRequest {
        list: v1::RuleList::from(group.list).into(),
        profile: group.via.map(|profile| profile.to_text()),
        app: None,
    };
    match ask(client, request).await? {
        None => Ok(()),
        Some(reason) => bail!("{}", refusal_text(reason, group, &names[0], &profiles)),
    }
}

/// Has the agent place this process; returns why it did not, if it did not.
async fn ask(client: &mut Client, request: v1::PlaceCallerRequest) -> Result<Option<PlaceRefusal>> {
    match client.place_caller(request).await?.into_inner().result {
        Some(v1::place_caller_response::Result::Placed(_)) => Ok(None),
        Some(v1::place_caller_response::Result::Refused(refusal)) => {
            PlaceRefusal::try_from(refusal.reason())
                .map(Some)
                .context("the agent refused for a reason this build cannot read")
        }
        Some(v1::place_caller_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The application's name in its adapter exception, when it is to be placed by that. A flag for an
/// application with no rule of its own names a list's group, which holds no exception, so the flag
/// wins there.
///
/// # Errors
/// The application's rule and its exception give it two names, which the agent would take for two
/// applications.
fn excepted(
    exceptions: &AdapterExceptions,
    rules: &RuleLists,
    names: &[AppId],
    forced: Option<RuleListKind>,
) -> Result<Option<AppId>> {
    let Some(app) = names.iter().find(|name| exceptions.get(name).is_some()) else {
        return Ok(None);
    };
    match own_rule(rules, names) {
        Some((_, rule)) if rule != app => bail!(
            "its rule names it app:{rule} and its preferred adapters app:{app}; use one name for \
             both, as in `groupn adapters app clear app:{app}` and `groupn adapters app set \
             app:{rule} ADAPTER`"
        ),
        None if forced.is_some() => {
            eprintln!(
                "groupn: with this flag its preferred adapters do not act: add a rule for it"
            );
            Ok(None)
        }
        _ => Ok(Some(app.clone())),
    }
}

/// The list as the commands name it.
const fn word(list: RuleListKind) -> &'static str {
    match list {
        RuleListKind::Always => "always",
        RuleListKind::Never => "never",
    }
}

fn refusal_text(
    reason: PlaceRefusal,
    group: Group,
    app: &AppId,
    profiles: &ProfileNames,
) -> String {
    match reason {
        PlaceRefusal::NoRule => {
            let list = word(group.list);
            let (whose, flag) = match group.via {
                Some(profile) => {
                    let name = profiles.label(profile);
                    (format!(" via {name}"), format!(" --via {name}"))
                }
                None => Default::default(),
            };
            format!(
                "no {list} application rule{whose} exists, so nothing marks the traffic of its \
                 group; add one first, as in `groupn rules add {list} app:{app}{flag}`"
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

/// The application's own rule: its group, and the name the rule gives the application, which
/// `rules update` must be told. A rule in both lists is decided by *never*, as the router does.
fn own_rule<'a>(rules: &'a RuleLists, names: &[AppId]) -> Option<(Group, &'a AppId)> {
    let holder = |kind| {
        rules
            .entries()
            .filter(|entry| entry.list == kind)
            .find_map(|entry| match entry.rule {
                RoutingRule::App(app) if names.contains(app.id()) => Some((
                    Group {
                        list: kind,
                        via: entry.via,
                    },
                    app.id(),
                )),
                _ => None,
            })
    };
    holder(RuleListKind::Never).or_else(|| holder(RuleListKind::Always))
}

/// The group to place the application in: the one the flags choose, else the one of its rule. A
/// flag that contradicts the application's own rule is refused, so the rules stay the one place
/// that says where an application goes; `--via-vpn` names no profile, so it takes the rule's.
fn choose(
    rules: &RuleLists,
    names: &[AppId],
    forced: Option<RuleListKind>,
    via: Option<ProfileId>,
    profiles: &ProfileNames,
) -> Result<Group> {
    let app = &names[0];
    match (forced, own_rule(rules, names)) {
        (Some(wanted), Some((own, rule))) if wanted != own.list => bail!(
            "app:{rule} is on the {} list, which this contradicts; change the rule first, \
             as in `groupn rules update app:{rule} --list {}`",
            word(own.list),
            word(wanted)
        ),
        (Some(_), Some((own, rule))) if via.is_some_and(|wanted| own.via != Some(wanted)) => {
            let goes = own.via.map_or_else(
                || "whichever profile is selected".to_owned(),
                |profile| profiles.label(profile),
            );
            let wanted = via.map(|profile| profiles.label(profile));
            bail!(
                "app:{rule} goes through {goes}, which this contradicts; change the rule first, \
                 as in `groupn rules update app:{rule} --via {}`",
                wanted.unwrap_or_default()
            )
        }
        (_, Some((own, _))) => Ok(own),
        (Some(list), None) => Ok(Group { list, via }),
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

    /// The list chosen where neither a flag nor the device names a hub profile.
    fn choose(
        rules: &RuleLists,
        names: &[AppId],
        forced: Option<RuleListKind>,
    ) -> Result<RuleListKind> {
        super::choose(rules, names, forced, None, &ProfileNames::default()).map(|group| group.list)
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
    fn test_an_application_with_an_exception_is_placed_by_it_unless_only_a_flag_names_a_list() {
        let mut exceptions = AdapterExceptions::new();
        let app: AppId = "/usr/bin/firefox".parse().unwrap();
        let wifi = ["wlan0".parse().unwrap()];
        exceptions.set(shared::AdapterException::new(app.clone(), wifi).unwrap());
        let found = names(&["/usr/lib/firefox/firefox", "/usr/bin/firefox"]);
        let with = |lists: &RuleLists, forced| excepted(&exceptions, lists, &found, forced);
        let always = Some(RuleListKind::Always);

        assert_eq!(with(&rules(&[], &[]), None).unwrap(), Some(app.clone()));
        assert_eq!(with(&rules(&[], &[]), always).unwrap(), None);
        let ruled = rules(&["app:/usr/bin/firefox"], &[]);
        assert_eq!(with(&ruled, always).unwrap(), Some(app));
        let other = names(&["/usr/bin/vlc"]);
        assert_eq!(excepted(&exceptions, &ruled, &other, None).unwrap(), None);
        let two_names = with(&rules(&["app:/usr/lib/firefox/firefox"], &[]), None);
        assert!(two_names.unwrap_err().to_string().contains("use one name"));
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
    fn test_the_profile_of_the_applications_rule_is_part_of_its_group() {
        let hub = |byte| ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([byte; 32]));
        let (oracle, dehost) = (hub(7), hub(8));
        let profiles = ProfileNames::from_iter([
            (oracle, "oracle".parse().unwrap()),
            (dehost, "dehost".parse().unwrap()),
        ]);
        let mut lists = rules(&["app:/usr/bin/discord", "app:/usr/bin/curl"], &[]);
        let discord = RoutingRule::parse("app:/usr/bin/discord", DomainMatch::Exact).unwrap();
        lists.set_via(&discord, Some(oracle));
        let choose = |app, via: Option<ProfileId>| {
            let forced = Some(RuleListKind::Always);
            super::choose(&lists, &names(&[app]), forced, via, &profiles)
        };
        let through = |via| Group {
            list: RuleListKind::Always,
            via,
        };

        for via in [None, Some(oracle)] {
            let group = choose("/usr/bin/discord", via).unwrap();
            assert_eq!(group, through(Some(oracle)), "{via:?}");
        }
        assert_eq!(choose("/usr/bin/curl", None).unwrap(), through(None));
        assert_eq!(
            choose("/usr/bin/vlc", Some(oracle)).unwrap(),
            through(Some(oracle)),
            "an application no rule names"
        );

        let other = choose("/usr/bin/discord", Some(dehost)).unwrap_err();
        assert!(
            other
                .to_string()
                .contains("app:/usr/bin/discord goes through oracle, which this contradicts"),
            "{other}"
        );
        let unset = choose("/usr/bin/curl", Some(oracle)).unwrap_err();
        assert!(
            unset
                .to_string()
                .contains("rules update app:/usr/bin/curl --via oracle"),
            "{unset}"
        );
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
            via: None,
            direct,
            from_desktop: false,
            command: Vec::new(),
        };
        let via = RunArgs {
            via: Some("oracle".to_owned()),
            ..args(false, false)
        };

        assert_eq!(via.forced(), Some(RuleListKind::Always));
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
    fn test_a_menu_entrys_app_opens_when_it_cannot_be_placed_unless_it_is_always() {
        let args = |via_vpn, direct, from_desktop| RunArgs {
            via_vpn,
            via: None,
            direct,
            from_desktop,
            command: vec![OsString::from("/no/such/program")],
        };

        let (always, never) = (Some(RuleListKind::Always), Some(RuleListKind::Never));

        assert!(args(false, true, true).opens_anyway(None));
        assert!(!args(true, false, true).opens_anyway(None));
        assert!(!args(false, true, false).opens_anyway(None));

        let only_adapters = args(false, false, true);
        assert!(only_adapters.opens_anyway(None));
        assert!(only_adapters.opens_anyway(never));
        assert!(
            !only_adapters.opens_anyway(always),
            "its rule came after the entry was written"
        );
        assert!(!args(false, false, false).opens_anyway(None));

        let refused = unreachable(&args(true, false, true), anyhow::anyhow!("agent away"));
        assert_eq!(refused.unwrap_err().to_string(), "agent away");
        for direct in [true, false] {
            let missing = unreachable(&args(false, direct, true), anyhow::anyhow!("agent away"));
            let error = missing.unwrap_err().to_string();
            assert!(error.contains("not an executable"), "{error}");
        }
    }

    #[test]
    fn test_a_no_rule_refusal_says_how_to_add_one() {
        let app: AppId = "/usr/bin/curl".parse().unwrap();
        let oracle = ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([7; 32]));
        let profiles = ProfileNames::from_iter([(oracle, "oracle".parse().unwrap())]);
        let never = Group {
            list: RuleListKind::Never,
            via: None,
        };
        let through = Group {
            list: RuleListKind::Always,
            via: Some(oracle),
        };

        let text = refusal_text(PlaceRefusal::NoRule, through, &app, &profiles);
        assert!(
            text.contains("no always application rule via oracle exists"),
            "{text}"
        );
        assert!(
            text.contains("`groupn rules add always app:/usr/bin/curl --via oracle`"),
            "{text}"
        );
        let text = refusal_text(PlaceRefusal::NoRule, never, &app, &profiles);

        assert!(text.contains("no never application rule exists"), "{text}");
        assert!(
            text.contains("`groupn rules add never app:/usr/bin/curl`"),
            "{text}"
        );
        assert_eq!(
            refusal_text(PlaceRefusal::NotSupported, never, &app, &profiles),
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
