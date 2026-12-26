//! What the agent holds for application rules: the cgroups, the nftables table and the `ip`
//! rules and routes, kept consistent through changes of the plan, of the physical path and of a
//! cgroup's identity, and removed again when the TUN goes or after a crash.
//!
//! Everything it does to the system goes through a [`CgroupFs`] and a [`Commands`], so the
//! sequence is tested on fakes. A real run is the lab's: see the ignored tests.

use std::{io, sync::Arc};

use router::{AppGroup, AppMarks, Marking};
use tracing::{debug, info, warn};

use super::{
    APP_CGROUPS, MARKINGS, PROFILE_CGROUPS, cgroup_name,
    cgroups::CgroupFs,
    nft,
    owners::{Group, Groups, SharedGroups},
    policy::{self, Via},
};

/// How a command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub success: bool,
    pub stderr: String,
}

/// Runs the programs `nft` and `ip`.
pub trait Commands: Send + Sync {
    /// Runs `program` with `args`, giving it `input` on its standard input, and waits for it.
    ///
    /// # Errors
    /// `NotFound` when there is no such program; otherwise why it could not run.
    fn run(&self, program: &str, args: &[String], input: Option<&str>) -> io::Result<Output>;
}

#[cfg(target_os = "linux")]
pub use sys::SysCommands;

#[cfg(unix)]
mod sys {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    use super::{Commands, Output, io};

    /// The programs of this machine.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct SysCommands;

    impl Commands for SysCommands {
        fn run(&self, program: &str, args: &[String], input: Option<&str>) -> io::Result<Output> {
            let mut command = Command::new(program);
            command
                .args(args)
                .stdin(if input.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let mut child = command.spawn()?;
            if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
                // The program may exit before it reads all of it; its status says what happened.
                let _ = stdin.write_all(input.as_bytes());
            }
            let output = child.wait_with_output()?;
            Ok(Output {
                success: output.status.success(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn words(words: &[&str]) -> Vec<String> {
            words.iter().map(|&word| word.to_owned()).collect()
        }

        #[test]
        fn test_a_program_gets_its_input_and_its_status_and_stderr_come_back() {
            let args = words(&["-c", "cat 1>&2; exit 3"]);

            let output = SysCommands.run("sh", &args, Some("hello")).unwrap();

            assert!(!output.success);
            assert_eq!(output.stderr, "hello");
        }

        #[test]
        fn test_a_program_that_succeeds_with_no_input() {
            let output = SysCommands.run("true", &[], None).unwrap();

            assert!(output.success);
        }

        #[test]
        fn test_a_program_that_does_not_exist_is_not_found() {
            let error = SysCommands
                .run("groupn-no-such-program", &[], None)
                .unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
    }
}

/// What the router's plan and the physical network need of the application rules now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    /// The groups to mark, each with the rule that stands for it.
    pub marks: AppMarks,
    /// The TUN's link name.
    pub tun: String,
    /// The physical way out for each address family.
    pub v4: Option<Via>,
    pub v6: Option<Via>,
}

impl Want {
    /// Whether any group is marked by `marking`.
    fn has(&self, marking: Marking) -> bool {
        self.marks.groups().any(|group| group.marking() == marking)
    }
}

/// What is in place for one marking.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Applied {
    /// The routes last run, to run them again only when the physical path moved.
    routes: Vec<Vec<String>>,
}

#[derive(Debug, Default)]
struct State {
    never: Option<Applied>,
    always: Option<Applied>,
    /// The mark of applications with an adapter exception and no *always* rule.
    own: Option<Applied>,
    /// The cgroup ids the loaded ruleset holds; `None` while this run has loaded none.
    loaded: Option<Vec<(AppGroup, u64)>>,
    /// What was last asked for, to load again when a cgroup is made again.
    want: Option<Want>,
    /// Whether this run made a cgroup that may still exist.
    held: bool,
    /// Whether an earlier run, which handed its TUN over, may have left rules and a table.
    inherited: bool,
}

impl State {
    fn slot(&mut self, marking: Marking) -> &mut Option<Applied> {
        match marking {
            Marking::Direct => &mut self.never,
            Marking::Tun => &mut self.always,
            Marking::TunWhileUp => &mut self.own,
        }
    }
}

/// The cgroups, table, rules and routes of the application rules.
#[derive(Debug)]
pub struct AppRouting<F, C> {
    fs: F,
    commands: C,
    state: State,
    groups: Arc<SharedGroups>,
}

impl<F: CgroupFs, C: Commands> AppRouting<F, C> {
    /// Makes the state; `groups` is where the lookups see the cgroups' ids.
    pub fn new(fs: F, commands: C, groups: Arc<SharedGroups>) -> Self {
        Self {
            fs,
            commands,
            state: State::default(),
            groups,
        }
    }

    /// Notes that the run before this one handed its TUN over and may have left rules, a table
    /// and cgroups, which the next [`apply`](Self::apply) takes over and
    /// [`clear`](Self::clear) removes whether this run set them or not.
    pub fn inherit(&mut self) {
        self.state.inherited = true;
    }

    /// Notes that the TUN is gone and will be made again: the kernel took its routes with it, so
    /// the next [`apply`](Self::apply) puts the routes into it back, the blackhole of the
    /// *always* table first. It runs no command: the table, the rules and the blackhole stay as
    /// they are, so neither group leaks and a *never* group keeps its marks while the TUN is
    /// away. Only [`clear`](Self::clear) takes those away.
    pub fn tun_lost(&mut self) {
        for applied in [&mut self.state.always, &mut self.state.own]
            .into_iter()
            .flatten()
        {
            applied.routes.clear();
        }
    }

    /// Makes the cgroups, rules, routes and table exactly what `want` says, doing only what
    /// differs from what is in place.
    ///
    /// The routes and rules come first and the table last: a mark does nothing until the table
    /// loads, and by then it has somewhere to go. A marking with no group wanted any more loses
    /// its marks first and its rules after.
    ///
    /// # Errors
    /// Why a cgroup, a command or the table failed; what was done stays, and the caller
    /// [`clear`](Self::clear)s.
    pub fn apply(&mut self, want: &Want) -> io::Result<()> {
        let groups: Vec<AppGroup> = want.marks.groups().collect();
        if groups.is_empty() && !self.state.held && !self.state.inherited {
            self.state.want = None;
            return Ok(());
        }
        let mut ids = Vec::new();
        for &group in &groups {
            ids.push((group, self.fs.ensure(&cgroup_name(group))?));
            self.state.held = true;
        }
        for marking in MARKINGS.into_iter().filter(|&marking| want.has(marking)) {
            self.set_policy(marking, want)?;
        }
        let load = if ids.is_empty() {
            self.state.loaded.is_some() || self.state.inherited
        } else {
            self.state.loaded.as_ref() != Some(&ids)
        };
        if load {
            self.load_table(&groups, &want.tun)?;
            self.state.loaded = (!ids.is_empty()).then(|| ids.clone());
        }
        for marking in MARKINGS.into_iter().filter(|&marking| !want.has(marking)) {
            self.drop_policy(marking);
        }
        self.release_cgroups_but(&groups);
        self.state.inherited = false;
        self.state.want = Some(want.clone());
        self.publish(want, &ids);
        Ok(())
    }

    /// Places the process `pid`, which must be `uid`'s, in the cgroup of `group`, making the
    /// cgroup when it is missing. When the cgroup is a new one under a table that holds the old
    /// id, the table loads again first.
    ///
    /// # Errors
    /// `PermissionDenied` when `pid` is gone or is not `uid`'s; otherwise why the OS refused.
    pub fn place(&mut self, group: AppGroup, pid: u32, uid: u32) -> io::Result<()> {
        let denied = |reason: String| io::Error::new(io::ErrorKind::PermissionDenied, reason);
        match self.fs.process_uid(pid) {
            Ok(owner) if owner == uid => {}
            Ok(_) => return Err(denied(format!("process {pid} is not user {uid}'s"))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(denied(format!("process {pid} is gone")));
            }
            Err(error) => return Err(error),
        }
        let name = cgroup_name(group);
        let id = self.fs.ensure(&name)?;
        self.state.held = true;
        if let Some(want) = self.state.want.clone()
            && want.marks.rule(group).is_some()
            && self
                .state
                .loaded
                .iter()
                .flatten()
                .all(|&(held, loaded)| held != group || loaded != id)
        {
            info!(%name, id, "the cgroup was made again; loading the table again");
            self.apply(&want)?;
        }
        self.fs.place(&name, pid)
    }

    /// Removes everything this run set and, once [`inherit`](Self::inherit) was called, what the
    /// run before left: the table, the rules, the routes and the cgroups that no process is in.
    /// A cgroup that still holds a process stays, with its id, and is tried again next time.
    /// What cannot be removed is logged; what is gone already is no error.
    pub fn clear(&mut self) {
        if !self.state.held && !self.state.inherited && self.state.loaded.is_none() {
            return;
        }
        self.teardown();
    }

    /// Removes what a run that ended without clearing left, whatever this run holds.
    pub fn sweep(&mut self) {
        self.state.inherited = true;
        self.teardown();
    }

    fn teardown(&mut self) {
        let table_held = self.state.loaded.is_some() || self.state.inherited;
        if table_held {
            self.remove_table();
        }
        for marking in MARKINGS {
            self.drop_policy(marking);
        }
        self.state.held = false;
        self.release_cgroups_but(&[]);
        self.state.loaded = None;
        self.state.want = None;
        self.state.inherited = false;
        self.groups.replace(Groups::default());
    }

    /// Makes the routes and rules of `marking`: the routes whenever they differ from the last
    /// run's, the rules once.
    fn set_policy(&mut self, marking: Marking, want: &Want) -> io::Result<()> {
        let policy = policy::commands(marking, &want.tun, want.v4.as_ref(), want.v6.as_ref());
        let first = self.state.slot(marking).is_none() || self.state.inherited;
        let moved = self
            .state
            .slot(marking)
            .as_ref()
            .is_none_or(|applied| applied.routes != policy.routes);
        if moved || first {
            for route in &policy.routes {
                self.ip(route)?;
            }
        }
        if first {
            for rule in &policy.rules {
                self.ip(rule)?;
            }
        }
        *self.state.slot(marking) = Some(Applied {
            routes: policy.routes,
        });
        Ok(())
    }

    /// Removes the rules and routes of `marking`, when any may be in place.
    fn drop_policy(&mut self, marking: Marking) {
        if self.state.slot(marking).take().is_none() && !self.state.inherited {
            return;
        }
        for command in policy::removal(marking) {
            if let Err(error) = self.run_ip(&command) {
                debug!(%error, "removing a rule or route failed");
            }
        }
    }

    /// Removes every cgroup of the agent's but those of `kept`, the ones an earlier run made for
    /// a hub's profile or for one application among them.
    fn release_cgroups_but(&mut self, kept: &[AppGroup]) {
        let kept: Vec<String> = kept.iter().map(|&group| cgroup_name(group)).collect();
        let mut names = vec![
            cgroup_name(AppGroup::Never),
            cgroup_name(AppGroup::Always(None)),
        ];
        for prefix in [PROFILE_CGROUPS, APP_CGROUPS] {
            names.extend(self.fs.starting_with(prefix));
        }
        for name in names.iter().filter(|name| !kept.contains(name)) {
            self.release_cgroup(name);
        }
    }

    /// Removes the cgroup `name` when no process is in it.
    fn release_cgroup(&mut self, name: &str) {
        match self.fs.remove(name) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
                debug!(%name, "the cgroup still holds processes");
                self.state.held = true;
            }
            Err(error) => warn!(%error, %name, "removing the cgroup failed"),
        }
    }

    fn load_table(&mut self, groups: &[AppGroup], tun: &str) -> io::Result<()> {
        let output = match self.commands.run(
            "nft",
            &words(&["-f", "-"]),
            Some(&nft::ruleset(groups, tun)),
        ) {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "nft is not installed; application rules need nftables",
                ));
            }
            Err(error) => return Err(error),
        };
        if output.success {
            return Ok(());
        }
        Err(io::Error::other(format!("nft: {}", output.stderr.trim())))
    }

    fn remove_table(&mut self) {
        match self.load_table(&[], "") {
            Ok(()) => {}
            // Without nft there is no table to remove.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => warn!(%error, "removing the nftables table failed"),
        }
    }

    /// Runs an `ip` command that must work: a rule that exists already does, and so does any
    /// IPv6 command, since IPv6 may be switched off.
    fn ip(&self, args: &[String]) -> io::Result<()> {
        match self.run_ip(args) {
            Err(error) if args.first().is_some_and(|family| family == "-6") => {
                debug!(%error, "an IPv6 rule or route was not made");
                Ok(())
            }
            Err(error) if error.to_string().contains("File exists") => Ok(()),
            result => result,
        }
    }

    fn run_ip(&self, args: &[String]) -> io::Result<()> {
        let output = match self.commands.run("ip", args, None) {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "ip is not installed; application rules need iproute2",
                ));
            }
            Err(error) => return Err(error),
        };
        if output.success {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "ip {}: {}",
            args.join(" "),
            output.stderr.trim()
        )))
    }

    fn publish(&self, want: &Want, ids: &[(AppGroup, u64)]) {
        let marked = ids.iter().filter_map(|&(group, id)| {
            let rule = want.marks.rule(group)?.clone();
            Some((group, Group { id, rule }))
        });
        self.groups.replace(marked.collect());
    }
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|&word| word.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        net::Ipv4Addr,
        sync::{Mutex, MutexGuard, PoisonError},
    };

    use shared::{ProfileId, WgPublicKey};

    use super::*;

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[derive(Debug, Default)]
    struct FsState {
        next: u64,
        /// Each cgroup with its id and the processes in it.
        groups: BTreeMap<String, (u64, Vec<u32>)>,
        users: BTreeMap<u32, u32>,
        unsupported: bool,
    }

    /// A cgroup tree in memory, shared between the clones a test keeps.
    #[derive(Debug, Clone, Default)]
    struct FakeFs(Arc<Mutex<FsState>>);

    impl FakeFs {
        fn id(&self, name: &str) -> Option<u64> {
            lock(&self.0).groups.get(name).map(|group| group.0)
        }

        fn procs(&self, name: &str) -> Vec<u32> {
            lock(&self.0)
                .groups
                .get(name)
                .map(|group| group.1.clone())
                .unwrap_or_default()
        }

        /// What an administrator's `rmdir` and `mkdir` do: the cgroup gets a new id.
        fn recreate(&self, name: &str) {
            let mut state = lock(&self.0);
            state.groups.remove(name);
            state.next += 1;
            let id = 1000 + state.next;
            state.groups.insert(name.to_owned(), (id, Vec::new()));
        }

        fn add_user(&self, pid: u32, uid: u32) {
            lock(&self.0).users.insert(pid, uid);
        }

        fn names(&self) -> Vec<String> {
            lock(&self.0).groups.keys().cloned().collect()
        }
    }

    impl CgroupFs for FakeFs {
        fn ensure(&self, name: &str) -> io::Result<u64> {
            let mut state = lock(&self.0);
            if state.unsupported {
                return Err(io::ErrorKind::Unsupported.into());
            }
            state.next += 1;
            let fresh = 1000 + state.next;
            Ok(state
                .groups
                .entry(name.to_owned())
                .or_insert((fresh, Vec::new()))
                .0)
        }

        fn remove(&self, name: &str) -> io::Result<()> {
            let mut state = lock(&self.0);
            match state.groups.get(name) {
                Some((_, procs)) if !procs.is_empty() => Err(io::ErrorKind::ResourceBusy.into()),
                _ => {
                    state.groups.remove(name);
                    Ok(())
                }
            }
        }

        fn starting_with(&self, prefix: &str) -> Vec<String> {
            let mut names = self.names();
            names.retain(|name| name.starts_with(prefix));
            names
        }

        fn place(&self, name: &str, pid: u32) -> io::Result<()> {
            let mut state = lock(&self.0);
            let (_, procs) = state
                .groups
                .get_mut(name)
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            procs.push(pid);
            Ok(())
        }

        fn process_uid(&self, pid: u32) -> io::Result<u32> {
            lock(&self.0)
                .users
                .get(&pid)
                .copied()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }
    }

    #[derive(Debug, Default)]
    struct CommandState {
        calls: Vec<String>,
        inputs: Vec<String>,
        /// Output for a command whose line contains the text.
        failures: Vec<(String, Output)>,
        missing: Vec<String>,
    }

    #[derive(Debug, Clone, Default)]
    struct FakeCommands(Arc<Mutex<CommandState>>);

    impl FakeCommands {
        fn fail(&self, containing: &str, stderr: &str) {
            lock(&self.0).failures.push((
                containing.to_owned(),
                Output {
                    success: false,
                    stderr: stderr.to_owned(),
                },
            ));
        }

        fn lack(&self, program: &str) {
            lock(&self.0).missing.push(program.to_owned());
        }

        /// The command lines run since the last call, oldest first.
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.0).calls)
        }

        fn inputs(&self) -> Vec<String> {
            lock(&self.0).inputs.clone()
        }
    }

    impl Commands for FakeCommands {
        fn run(&self, program: &str, args: &[String], input: Option<&str>) -> io::Result<Output> {
            let mut state = lock(&self.0);
            if state.missing.iter().any(|missing| missing == program) {
                return Err(io::ErrorKind::NotFound.into());
            }
            let line = format!("{program} {}", args.join(" "));
            state.calls.push(line.clone());
            if let Some(input) = input {
                state.inputs.push(input.to_owned());
            }
            let failure = state
                .failures
                .iter()
                .find(|(text, _)| line.contains(text.as_str()))
                .map(|(_, output)| output.clone());
            Ok(failure.unwrap_or(Output {
                success: true,
                stderr: String::new(),
            }))
        }
    }

    struct Rig {
        routing: AppRouting<FakeFs, FakeCommands>,
        fs: FakeFs,
        commands: FakeCommands,
        groups: Arc<SharedGroups>,
    }

    impl Rig {
        fn new() -> Self {
            let fs = FakeFs::default();
            let commands = FakeCommands::default();
            let groups = Arc::new(SharedGroups::default());
            Self {
                routing: AppRouting::new(fs.clone(), commands.clone(), Arc::clone(&groups)),
                fs,
                commands,
                groups,
            }
        }
    }

    fn eth0() -> Via {
        Via {
            link: "eth0".to_owned(),
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1).into()),
        }
    }

    const ALWAYS: AppGroup = AppGroup::Always(None);
    const WORK: AppGroup = AppGroup::Always(Some(ProfileId::from_hub_key(
        WgPublicKey::from_bytes([7; 32]),
    )));
    const WORK_CGROUP: &str = "groupn-always-0707070707070707";

    fn marks(groups: &[AppGroup]) -> AppMarks {
        let mut marks = AppMarks::default();
        for &group in groups {
            let rule = match group {
                AppGroup::Never => "/apps/never",
                AppGroup::Always(None) => "/apps/always",
                AppGroup::Always(Some(_)) => "/apps/work",
                AppGroup::Own { .. } => "/apps/wifi",
            };
            marks.add(group, &rule.parse().unwrap());
        }
        marks
    }

    fn want(never: bool, always: bool) -> Want {
        let never = never.then_some(AppGroup::Never);
        let groups: Vec<AppGroup> = never.into_iter().chain(always.then_some(ALWAYS)).collect();
        want_groups(&groups)
    }

    fn want_groups(groups: &[AppGroup]) -> Want {
        Want {
            marks: marks(groups),
            tun: "groupn-router".to_owned(),
            v4: Some(eth0()),
            v6: None,
        }
    }

    fn position(calls: &[String], text: &str) -> usize {
        calls
            .iter()
            .position(|call| call.contains(text))
            .unwrap_or_else(|| panic!("{text} not in {calls:#?}"))
    }

    #[test]
    fn test_apply_makes_the_cgroups_then_the_policy_then_loads_one_table() {
        let mut rig = Rig::new();

        rig.routing.apply(&want(true, true)).unwrap();

        let calls = rig.commands.take();
        assert!(rig.fs.id("groupn-never").is_some() && rig.fs.id("groupn-always").is_some());
        assert_eq!(
            calls.iter().filter(|call| call.starts_with("nft")).count(),
            1
        );
        assert_eq!(calls.last().unwrap(), "nft -f -", "the table loads last");
        let route = position(
            &calls,
            "-4 route replace default dev groupn-router metric 1024 table 4753",
        );
        let rule = position(&calls, "-4 rule add fwmark 0x0067726f lookup 4753");
        assert!(
            route < rule,
            "the route is there before the rule sends anything"
        );
        assert!(position(&calls, "table 4752") < calls.len() - 1);
        let ruleset = rig.commands.inputs();
        assert_eq!(ruleset.len(), 1);
        assert_eq!(
            ruleset[0],
            nft::ruleset(&[AppGroup::Never, ALWAYS], "groupn-router")
        );
    }

    #[test]
    fn test_a_named_profiles_group_has_a_cgroup_of_its_own_and_the_always_policy_once() {
        let mut rig = Rig::new();

        rig.routing.apply(&want_groups(&[ALWAYS, WORK])).unwrap();

        assert_eq!(rig.fs.names(), ["groupn-always", WORK_CGROUP]);
        let rules = rig
            .commands
            .take()
            .iter()
            .filter(|call| call.contains("-4 rule add"))
            .count();
        assert_eq!(rules, 1);
        let groups = rig.groups.get();
        let work = groups.get(WORK).unwrap();
        assert_eq!(Some(work.id), rig.fs.id(WORK_CGROUP));
        assert_eq!(work.rule, "/apps/work".parse().unwrap());

        rig.routing.apply(&want_groups(&[WORK])).unwrap();

        assert_eq!(rig.fs.names(), [WORK_CGROUP]);
        assert_eq!(rig.commands.take(), ["nft -f -"], "the policy stays");
    }

    #[test]
    fn test_an_application_keeps_its_cgroup_through_a_change_of_its_rule() {
        let mut rig = Rig::new();
        let own = |always| AppGroup::Own { app: 0xab, always };
        const CGROUP: &str = "groupn-app-00000000000000ab";

        rig.routing.apply(&want_groups(&[own(false)])).unwrap();

        assert_eq!(rig.fs.names(), [CGROUP]);
        let id = rig.fs.id(CGROUP);
        let calls = rig.commands.take();
        let route = position(&calls, "-4 route replace default dev groupn-router");
        assert!(route < position(&calls, "-4 rule add fwmark 0x00677270"));
        assert!(calls.iter().all(|call| !call.contains("blackhole")));
        assert_eq!(rig.groups.get().get(own(false)).map(|group| group.id), id);

        rig.routing.apply(&want_groups(&[own(true)])).unwrap();

        assert_eq!(rig.fs.id(CGROUP), id, "programs in it stay in it");
        let calls = rig.commands.take();
        assert!(position(&calls, "blackhole") < position(&calls, "nft"));
        assert!(position(&calls, "nft") < position(&calls, "-4 rule del priority 4754"));

        rig.routing.clear();
        assert!(rig.fs.names().is_empty());
    }

    #[test]
    fn test_a_lost_tun_gets_an_exceptions_route_back_with_the_next_apply() {
        let mut rig = Rig::new();
        let want = want_groups(&[AppGroup::Own {
            app: 1,
            always: false,
        }]);
        rig.routing.apply(&want).unwrap();
        rig.commands.take();

        rig.routing.tun_lost();
        assert!(rig.commands.take().is_empty());
        rig.routing.apply(&want).unwrap();

        let calls = rig.commands.take();
        position(&calls, "-4 route replace default dev groupn-router");
        assert!(calls.iter().all(|call| !call.contains("rule add")));
    }

    #[test]
    fn test_clear_and_sweep_remove_a_named_profiles_cgroup_an_earlier_run_left() {
        let mut rig = Rig::new();
        rig.fs.recreate(WORK_CGROUP);

        rig.routing.sweep();

        assert!(rig.fs.names().is_empty());
        rig.routing.apply(&want_groups(&[WORK])).unwrap();
        rig.routing.clear();
        assert!(rig.fs.names().is_empty());
    }

    #[test]
    fn test_place_moves_the_process_into_a_named_profiles_cgroup() {
        let mut rig = Rig::new();
        rig.fs.add_user(500, 1000);

        rig.routing.place(WORK, 500, 1000).unwrap();

        assert_eq!(rig.fs.procs(WORK_CGROUP), [500]);
    }

    #[test]
    fn test_the_always_blackhole_is_there_before_the_tun_route_the_rule_and_the_marks() {
        let mut rig = Rig::new();

        rig.routing.apply(&want(false, true)).unwrap();

        let calls = rig.commands.take();
        for family in ["-4", "-6"] {
            let blackhole = position(
                &calls,
                &format!("{family} route replace blackhole default metric 4096 table 4753"),
            );
            let tun = position(
                &calls,
                &format!("{family} route replace default dev groupn-router metric 1024 table 4753"),
            );
            let rule = position(&calls, &format!("{family} rule add fwmark 0x0067726f"));
            assert!(blackhole < tun && tun < rule, "{family}: {calls:#?}");
            assert!(rule < position(&calls, "nft"), "the marks come last");
        }
    }

    #[test]
    fn test_a_never_only_apply_installs_no_blackhole() {
        let mut rig = Rig::new();

        rig.routing.apply(&want(true, false)).unwrap();

        assert!(
            !rig.commands
                .take()
                .iter()
                .any(|call| call.contains("blackhole"))
        );
    }

    #[test]
    fn test_the_blackhole_is_not_installed_again_while_nothing_changes() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();
        let mut moved = want(true, true);
        moved.v4 = Some(Via {
            link: "wlan0".to_owned(),
            gateway: Some(Ipv4Addr::new(10, 0, 0, 1).into()),
        });

        rig.routing.apply(&want(true, true)).unwrap();
        rig.routing.apply(&moved).unwrap();

        let calls = rig.commands.take();
        assert!(
            !calls.iter().any(|call| call.contains("4753")),
            "{calls:#?}"
        );
    }

    #[test]
    fn test_a_new_run_after_a_crash_takes_the_blackhole_over_without_removing_the_group_s_rule() {
        let mut rig = Rig::new();
        rig.routing.inherit();
        rig.commands
            .fail("rule add", "RTNETLINK answers: File exists");

        rig.routing.apply(&want(false, true)).unwrap();

        let calls = rig.commands.take();
        assert!(calls.iter().any(|call| {
            call == "ip -4 route replace blackhole default metric 4096 table 4753"
        }));
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("ip -4 rule add fwmark 0x0067726f"))
        );
        assert!(
            !calls
                .iter()
                .any(|call| call == "ip -4 rule del priority 4752"
                    || call == "ip -4 route flush table 4753"),
            "the always group is never left without its rule or routes meanwhile: {calls:#?}"
        );
    }

    /// Whether a command takes the marks, a rule or the always table's routes away.
    fn removes_protection(call: &str) -> bool {
        call.contains("rule del")
            || call.contains("route flush")
            || call.contains("route del")
            || call.contains("route delete")
            || call == "nft -f -"
    }

    #[test]
    fn test_a_lost_tun_runs_nothing_and_the_reapply_only_puts_the_always_routes_back() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();

        rig.routing.tun_lost();
        assert_eq!(
            rig.commands.take(),
            Vec::<String>::new(),
            "losing the TUN removes nothing: the blackhole, rules and table stay"
        );
        rig.routing.apply(&want(true, true)).unwrap();

        let calls = rig.commands.take();
        assert_eq!(
            calls,
            [
                "ip -4 route replace blackhole default metric 4096 table 4753",
                "ip -4 route replace default dev groupn-router metric 1024 table 4753",
                "ip -6 route replace blackhole default metric 4096 table 4753",
                "ip -6 route replace default dev groupn-router metric 1024 table 4753",
            ]
        );
        assert!(
            !calls.iter().any(|call| removes_protection(call)),
            "{calls:#?}"
        );
        let ids = (rig.fs.id("groupn-never"), rig.fs.id("groupn-always"));
        assert!(ids.0.is_some() && ids.1.is_some(), "the cgroups stay");
        assert!(
            rig.groups.get().get(ALWAYS).is_some(),
            "the owners stay known"
        );
    }

    #[test]
    fn test_a_never_group_keeps_its_marks_and_route_through_a_lost_tun() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, false)).unwrap();
        rig.commands.take();

        rig.routing.tun_lost();
        rig.routing.apply(&want(true, false)).unwrap();

        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_nothing_between_a_lost_tun_and_its_return_removes_the_blackhole_or_the_always_rule() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();

        // What the platform does for a TUN that is lost and made again: the reset, then the
        // apply of the same wanted state, as a changed physical path would also ask.
        rig.routing.tun_lost();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.routing.tun_lost();
        let mut moved = want(true, true);
        moved.v4 = Some(Via {
            link: "wlan0".to_owned(),
            gateway: Some(Ipv4Addr::new(10, 0, 0, 1).into()),
        });
        rig.routing.apply(&moved).unwrap();

        let calls = rig.commands.take();
        assert!(
            !calls.iter().any(|call| removes_protection(call)),
            "{calls:#?}"
        );
    }

    #[test]
    fn test_a_clean_clear_after_a_lost_tun_still_removes_everything() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.routing.tun_lost();
        rig.commands.take();

        rig.routing.clear();

        let calls = rig.commands.take();
        assert_eq!(calls[0], "nft -f -");
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 rule del priority 4752")
        );
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 route flush table 4753")
        );
        assert!(rig.fs.names().is_empty());
    }

    #[test]
    fn test_a_clean_clear_removes_the_marks_first_then_the_blackhole_with_the_table() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(false, true)).unwrap();
        rig.commands.take();

        rig.routing.clear();

        let calls = rig.commands.take();
        let marks = position(&calls, "nft");
        let rule = position(&calls, "ip -4 rule del priority 4752");
        let flush = position(&calls, "ip -4 route flush table 4753");
        assert!(marks < rule && rule < flush, "{calls:#?}");
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -6 route flush table 4753")
        );
    }

    #[test]
    fn test_sweep_removes_the_blackhole_a_crash_left() {
        let mut rig = Rig::new();

        rig.routing.sweep();

        let calls = rig.commands.take();
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 route flush table 4753")
        );
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -6 route flush table 4753")
        );
    }

    #[test]
    fn test_apply_publishes_each_cgroups_id_with_the_rule_standing_for_it() {
        let mut rig = Rig::new();

        rig.routing.apply(&want(true, false)).unwrap();

        let groups = rig.groups.get();
        let never = groups.get(AppGroup::Never).unwrap();
        assert_eq!(Some(never.id), rig.fs.id("groupn-never"));
        assert_eq!(never.rule, "/apps/never".parse().unwrap());
        assert!(groups.get(ALWAYS).is_none());
    }

    #[test]
    fn test_apply_again_with_the_same_want_runs_nothing() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();

        rig.routing.apply(&want(true, true)).unwrap();

        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_a_moved_physical_path_replaces_the_never_route_and_nothing_else() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();
        let mut moved = want(true, true);
        moved.v4 = Some(Via {
            link: "wlan0".to_owned(),
            gateway: Some(Ipv4Addr::new(10, 0, 0, 1).into()),
        });

        rig.routing.apply(&moved).unwrap();

        assert_eq!(
            rig.commands.take(),
            ["ip -4 route replace default via 10.0.0.1 dev wlan0 table 4752"]
        );
    }

    #[test]
    fn test_a_cgroup_made_again_loads_the_table_again_in_one_transaction() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();
        let before = rig.fs.id("groupn-never");
        rig.fs.recreate("groupn-never");

        rig.routing.apply(&want(true, true)).unwrap();

        assert_ne!(rig.fs.id("groupn-never"), before);
        assert_eq!(rig.commands.take(), ["nft -f -"]);
        let loads = rig.commands.inputs();
        assert!(loads[1].starts_with("table inet groupn_apps\ndelete table inet groupn_apps\n"));
        assert_eq!(
            rig.groups.get().get(AppGroup::Never).map(|group| group.id),
            rig.fs.id("groupn-never")
        );
    }

    #[test]
    fn test_a_list_that_is_dropped_loses_its_marks_before_its_rules() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();

        rig.routing.apply(&want(false, true)).unwrap();

        let calls = rig.commands.take();
        assert!(position(&calls, "nft") < position(&calls, "rule del priority 4750"));
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 route flush table 4752")
        );
        assert!(
            !calls.iter().any(|call| call.contains("4753")),
            "{calls:#?}"
        );
        assert_eq!(rig.fs.names(), ["groupn-always"]);
        assert!(!rig.commands.inputs()[1].contains("groupn-never"));
        assert!(rig.groups.get().get(AppGroup::Never).is_none());
    }

    #[test]
    fn test_a_dropped_list_whose_cgroup_still_holds_a_process_keeps_the_cgroup() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, false)).unwrap();
        rig.fs.add_user(500, 1000);
        rig.routing.place(AppGroup::Never, 500, 1000).unwrap();

        rig.routing.apply(&want(false, false)).unwrap();

        assert_eq!(rig.fs.names(), ["groupn-never"]);
        assert_eq!(rig.fs.procs("groupn-never"), [500]);
        let calls = rig.commands.take();
        assert!(
            calls.last().unwrap().starts_with("ip -6 route flush"),
            "{calls:#?}"
        );
    }

    #[test]
    fn test_apply_with_nothing_wanted_and_nothing_held_runs_nothing() {
        let mut rig = Rig::new();

        rig.routing.apply(&want(false, false)).unwrap();
        rig.routing.clear();

        assert_eq!(rig.commands.take(), Vec::<String>::new());
        assert!(rig.fs.names().is_empty());
    }

    #[test]
    fn test_clear_removes_the_table_the_rules_the_routes_and_the_empty_cgroups_once() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();

        rig.routing.clear();

        let calls = rig.commands.take();
        assert_eq!(calls[0], "nft -f -");
        assert_eq!(
            rig.commands.inputs().last().unwrap(),
            "table inet groupn_apps\ndelete table inet groupn_apps\n"
        );
        for expected in [
            "ip -4 rule del priority 4750",
            "ip -4 rule del priority 4751",
            "ip -4 rule del priority 4752",
            "ip -4 route flush table 4752",
            "ip -4 route flush table 4753",
            "ip -6 route flush table 4753",
        ] {
            assert!(calls.iter().any(|call| call == expected), "{expected}");
        }
        assert!(rig.fs.names().is_empty());
        assert!(rig.groups.get().is_empty());

        rig.routing.clear();
        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_clear_leaves_a_cgroup_that_holds_a_process_and_the_next_clear_tries_again() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, false)).unwrap();
        rig.fs.add_user(7, 1);
        rig.routing.place(AppGroup::Never, 7, 1).unwrap();
        rig.routing.clear();
        assert_eq!(rig.fs.names(), ["groupn-never"]);
        rig.commands.take();

        rig.fs
            .0
            .lock()
            .unwrap()
            .groups
            .get_mut("groupn-never")
            .unwrap()
            .1
            .clear();
        rig.routing.clear();

        assert!(rig.fs.names().is_empty());
    }

    #[test]
    fn test_what_an_earlier_run_left_is_removed_by_the_first_apply_that_wants_nothing() {
        let mut rig = Rig::new();
        rig.routing.inherit();

        rig.routing.apply(&want(false, false)).unwrap();

        let calls = rig.commands.take();
        assert_eq!(calls[0], "nft -f -");
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 rule del priority 4752")
        );
        rig.routing.apply(&want(false, false)).unwrap();
        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_what_an_earlier_run_left_is_taken_over_by_an_apply_that_wants_it() {
        let mut rig = Rig::new();
        rig.routing.inherit();
        rig.commands
            .fail("rule add", "RTNETLINK answers: File exists");

        rig.routing.apply(&want(false, true)).unwrap();

        let calls = rig.commands.take();
        assert!(
            calls.iter().any(|call| call == "nft -f -"),
            "reloaded atomically"
        );
        assert!(
            calls
                .iter()
                .any(|call| call == "ip -4 rule del priority 4750")
        );
        assert_eq!(
            rig.groups.get().get(ALWAYS).map(|group| group.id),
            rig.fs.id("groupn-always")
        );
    }

    #[test]
    fn test_sweep_removes_everything_even_when_this_run_holds_nothing() {
        let mut rig = Rig::new();

        rig.routing.sweep();

        let calls = rig.commands.take();
        assert_eq!(calls[0], "nft -f -");
        assert_eq!(calls.len(), 1 + 6 + 4 + 6);
    }

    #[test]
    fn test_sweep_without_nft_or_ip_is_quiet() {
        let mut rig = Rig::new();
        rig.commands.lack("nft");
        rig.commands.lack("ip");

        rig.routing.sweep();

        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_a_rule_that_exists_already_is_not_an_error_and_other_ip_failures_are() {
        let mut rig = Rig::new();
        rig.commands
            .fail("rule add", "RTNETLINK answers: File exists");
        rig.routing.apply(&want(true, false)).unwrap();

        let mut other = Rig::new();
        other
            .commands
            .fail("-4 route replace", "Cannot find device \"eth0\"");
        let error = other.routing.apply(&want(true, false)).unwrap_err();

        assert!(error.to_string().contains("Cannot find device"), "{error}");
        assert!(
            error.to_string().starts_with("ip -4 route replace"),
            "{error}"
        );
    }

    #[test]
    fn test_an_ipv6_failure_is_forgiven() {
        let mut rig = Rig::new();
        rig.commands
            .fail("ip -6", "RTNETLINK answers: Address family not supported");

        rig.routing.apply(&want(true, true)).unwrap();

        assert!(rig.commands.take().iter().any(|call| call == "nft -f -"));
    }

    #[test]
    fn test_a_table_that_nft_refuses_is_an_error_with_its_message() {
        let mut rig = Rig::new();
        rig.commands
            .fail("nft", "Error: No such file or directory\n");

        let error = rig.routing.apply(&want(true, false)).unwrap_err();

        assert_eq!(error.to_string(), "nft: Error: No such file or directory");
    }

    #[test]
    fn test_a_missing_nft_says_what_to_install() {
        let mut rig = Rig::new();
        rig.commands.lack("nft");

        let error = rig.routing.apply(&want(true, false)).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(error.to_string().contains("nftables"));
    }

    #[test]
    fn test_a_missing_ip_says_what_to_install() {
        let mut rig = Rig::new();
        rig.commands.lack("ip");

        let error = rig.routing.apply(&want(true, false)).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(error.to_string().contains("iproute2"), "{error}");
    }

    #[test]
    fn test_no_cgroup_v2_is_the_error_of_the_apply() {
        let mut rig = Rig::new();
        rig.fs.0.lock().unwrap().unsupported = true;

        let error = rig.routing.apply(&want(true, true)).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(rig.commands.take().is_empty());
    }

    #[test]
    fn test_place_refuses_a_process_of_another_user_and_makes_no_cgroup() {
        let mut rig = Rig::new();
        rig.fs.add_user(500, 1000);

        let error = rig.routing.place(AppGroup::Never, 500, 1001).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(rig.fs.names().is_empty());
        let gone = rig.routing.place(AppGroup::Never, 501, 1000).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::PermissionDenied);
        assert!(gone.to_string().contains("gone"));
    }

    #[test]
    fn test_place_moves_the_process_into_the_cgroup_of_its_list() {
        let mut rig = Rig::new();
        rig.fs.add_user(500, 1000);

        rig.routing.place(ALWAYS, 500, 1000).unwrap();

        assert_eq!(rig.fs.procs("groupn-always"), [500]);
        assert_eq!(
            rig.commands.take(),
            Vec::<String>::new(),
            "no table is wanted yet"
        );
    }

    #[test]
    fn test_place_after_the_cgroup_was_made_again_loads_the_table_first() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();
        rig.fs.recreate("groupn-always");
        rig.fs.add_user(500, 1000);

        rig.routing.place(ALWAYS, 500, 1000).unwrap();

        assert_eq!(rig.commands.take(), ["nft -f -"]);
        assert_eq!(rig.fs.procs("groupn-always"), [500]);
        assert_eq!(
            rig.groups.get().get(ALWAYS).map(|group| group.id),
            rig.fs.id("groupn-always")
        );
    }

    #[test]
    fn test_place_into_a_cgroup_the_table_already_holds_loads_nothing() {
        let mut rig = Rig::new();
        rig.routing.apply(&want(true, true)).unwrap();
        rig.commands.take();
        rig.fs.add_user(500, 1000);

        rig.routing.place(AppGroup::Never, 500, 1000).unwrap();

        assert_eq!(rig.commands.take(), Vec::<String>::new());
    }

    #[test]
    fn test_a_process_placed_while_nothing_is_marked_stays_in_its_cgroup_when_marks_come() {
        let mut rig = Rig::new();
        rig.fs.add_user(500, 1000);
        rig.routing.place(AppGroup::Never, 500, 1000).unwrap();
        let id = rig.fs.id("groupn-never");

        rig.routing.apply(&want(true, false)).unwrap();

        assert_eq!(
            rig.fs.id("groupn-never"),
            id,
            "the same cgroup, so the same id"
        );
        assert_eq!(rig.fs.procs("groupn-never"), [500]);
    }
}

/// The lab: the real cgroups, nftables and `ip`, in a Linux VM as root. Run with
/// `sudo -E cargo test -p backend -- --ignored lab_`.
#[cfg(all(test, target_os = "linux"))]
mod lab {
    use std::{path::Path, process::Command};

    use super::*;
    use crate::app_rules::{SysCgroups, SysCommands};

    fn output(program: &str, args: &[&str]) -> (bool, String) {
        let output = Command::new(program).args(args).output().unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    fn want() -> Want {
        Want {
            marks: [
                (AppGroup::Never, &"/apps/never".parse().unwrap()),
                (AppGroup::Always(None), &"/apps/always".parse().unwrap()),
            ]
            .into_iter()
            .collect(),
            // The loopback link stands in for the TUN, which these checks do not need.
            tun: "lo".to_owned(),
            v4: None,
            v6: None,
        }
    }

    #[test]
    #[ignore = "changes the real nftables, rules and cgroups; run as root in a Linux VM"]
    fn lab_apply_makes_the_table_rules_and_cgroups_and_clear_removes_them() {
        let mut routing = AppRouting::new(
            SysCgroups::new(),
            SysCommands,
            Arc::new(SharedGroups::default()),
        );

        routing.apply(&want()).unwrap();

        let (listed, table) = output("nft", &["list", "table", "inet", "groupn_apps"]);
        assert!(listed && table.contains("groupn-never") && table.contains("groupn-always"));
        assert!(table.contains("masquerade"), "{table}");
        let (_, rules) = output("ip", &["-4", "rule", "show"]);
        assert!(
            rules.contains("lookup 4753") && rules.contains("lookup 4752"),
            "{rules}"
        );
        assert!(Path::new("/sys/fs/cgroup/groupn-never").is_dir());
        let (_, always) = output("ip", &["-4", "route", "show", "table", "4753"]);
        assert!(
            always.contains("blackhole default") && always.contains("dev lo"),
            "{always}"
        );

        routing.apply(&want()).unwrap();
        routing.clear();

        assert!(!output("nft", &["list", "table", "inet", "groupn_apps"]).0);
        let (_, rules) = output("ip", &["-4", "rule", "show"]);
        assert!(
            !rules.contains("lookup 4753") && !rules.contains("lookup 4752"),
            "{rules}"
        );
        assert!(!Path::new("/sys/fs/cgroup/groupn-never").exists());
        assert!(!Path::new("/sys/fs/cgroup/groupn-always").exists());
    }

    #[test]
    #[ignore = "changes the real nftables, rules and cgroups; run as root in a Linux VM"]
    fn lab_a_cgroup_made_again_gets_its_new_id_loaded() {
        let mut routing = AppRouting::new(
            SysCgroups::new(),
            SysCommands,
            Arc::new(SharedGroups::default()),
        );
        routing.apply(&want()).unwrap();
        std::fs::remove_dir("/sys/fs/cgroup/groupn-never").unwrap();

        routing.apply(&want()).unwrap();

        let (_, table) = output("nft", &["list", "table", "inet", "groupn_apps"]);
        assert!(table.contains("groupn-never"), "{table}");
        routing.clear();
    }
}
