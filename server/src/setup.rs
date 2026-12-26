//! `groupn-server setup` (v0.3 M1.2): applies, as root on the host, a plan that `groupn hub
//! setup` made from a survey and the operator approved, from the release files staged beside it.
//!
//! Every run backs up first: the hub's files, its database, the binaries and units, the
//! forwarding file and the firewall files the plan touches go into one archive, with a manifest
//! of what did not exist and of the units' states. Any failure after that restores the backup
//! and puts back what ran before ([`rollback`]), so the host is left as it was; the operator
//! can also roll back a finished run later. Nothing a backup holds is deleted: what a run added
//! is moved into the backup's folder.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use diesel::SqliteConnection;
use overlay_core::FileMode;
use serde::{Deserialize, Serialize};
use shared::{
    Timestamp,
    setup::{
        BACKUP_ROOT, DialFacts, FirewallOpening, FreshHub, HubChange, HubFacts, Install,
        IssuedBundle, NginxFront, SETUP_FORMAT, SETUP_RECORD, SetupOutcome, SetupPlan, SetupRecord,
    },
};

use crate::{
    bundle::{self, Bundle},
    db::{self, DbError, repo},
    error::Error,
    forwarding,
    front::{self, FrontError, NGINX_UNIT, Prepared},
    host::{COMPANION_UNIT, DirMode, HUB_UNIT, Host, HostError, UnitAction, UnitState},
    init::{self, InitError, Options, PeerSpec},
    link::{DEFAULT_INTERFACE, WgInterface},
    render,
    wait::{Patience, WaitError, wait_ready},
};

/// Where a tarball install puts the binaries.
pub const TARBALL_BIN: &str = "/usr/local/bin";

/// Where the setup writes the companion's unit when the package's does not fit: a tarball
/// install's binary path, or an interface other than `wg0`.
pub const COMPANION_UNIT_OVERRIDE: &str = "/etc/systemd/system/groupn-server.service";

/// The package's unit, which the setup adapts.
const PACKAGED_UNIT: &str = include_str!("../../packaging/linux/server/groupn-server.service");

/// The binary path the package's unit runs.
const PACKAGED_BINARY: &str = "/usr/bin/groupn-server";

/// The package every install method names the same.
const PACKAGE: &str = "groupn-server";

/// The files a run's backup holds when they exist; the WireGuard configs, the firewall's files
/// and the bundle folder are added per run. The setup record is listed on its own, so that a
/// rollback takes away one this run added inside an `/etc/groupn` that was there.
const BACKED_UP: [&str; 13] = [
    "/etc/groupn",
    SETUP_RECORD,
    "/var/lib/groupn",
    "/etc/systemd/system/groupn-hub.service",
    COMPANION_UNIT_OVERRIDE,
    "/usr/lib/systemd/system/groupn-server.service",
    "/usr/bin/groupn-server",
    "/usr/bin/groupn-hub",
    "/usr/local/bin/groupn-server",
    "/usr/local/bin/groupn-hub",
    forwarding::SYSCTL_FILE,
    "/etc/wireguard/wg0.conf",
    "/etc/wireguard/groupn0.conf",
];

/// The firewall files each opening changes, backed up with the rest.
fn firewall_files(opening: &FirewallOpening) -> Vec<String> {
    match opening {
        FirewallOpening::Ufw { .. } => vec![
            "/etc/ufw/user.rules".to_owned(),
            "/etc/ufw/user6.rules".to_owned(),
        ],
        FirewallOpening::Firewalld { .. } => vec!["/etc/firewalld/zones".to_owned()],
        FirewallOpening::Iptables { file, .. } => vec![file.clone()],
    }
}

/// What a backup's folder holds besides the archive, read back by [`rollback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The paths the archive holds.
    pub existed: Vec<String>,
    /// The paths that did not exist; a rollback moves them into the backup's `added/`.
    pub absent: Vec<String>,
    /// The hub's units as they were.
    pub units: Vec<UnitRecord>,
    /// The package installed before, as its manager names it, such as `groupn-server 0.2.6-1`.
    pub package: Option<String>,
    /// What this run installed, which a rollback of a new install removes.
    pub install: Option<Install>,
    /// The live firewall rules this run inserted, as the words that delete them.
    pub live_rules: Vec<Vec<String>>,
    /// The firewall tools to reload after the files come back.
    pub reload: Vec<Vec<String>>,
    /// Whether the kernel forwarded IPv4 before the run; `None` when it could not be read.
    pub forwarding: Option<bool>,
}

/// One unit's state before the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitRecord {
    pub name: String,
    pub enabled: bool,
    pub active: bool,
}

/// Why a setup did not complete.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("the plan's format is {0}; this groupn-server reads {SETUP_FORMAT}")]
    Format(u32),
    #[error("the plan names {0}, which the release does not list")]
    UnknownFile(String),
    #[error("{file} does not match the signed SHA256SUMS: {found}")]
    Hash { file: String, found: String },
    #[error("nginx's front cannot be set up, so nothing changed: {0}")]
    Front(FrontError),
    #[error("cannot back up: {0}")]
    Backup(String),
    #[error("{step} failed: {cause}. Rolled back: {restored}")]
    RolledBack {
        step: String,
        cause: String,
        restored: String,
    },
    #[error(
        "{step} failed: {cause}. The rollback did not complete: {left}. The backup is in \
         {backup}; run `groupn-server setup --rollback {backup}` once the cause is fixed"
    )]
    NotRolledBack {
        step: String,
        cause: String,
        left: String,
        backup: String,
    },
    #[error("cannot roll back: {0}")]
    Rollback(String),
}

/// A step's failure, worded once for the operator.
#[derive(Debug)]
struct StepFailed {
    step: String,
    cause: String,
}

impl<E: fmt::Display> From<(&str, E)> for StepFailed {
    fn from((step, cause): (&str, E)) -> Self {
        Self {
            step: step.to_owned(),
            cause: cause.to_string(),
        }
    }
}

/// The host, the plan and where its files are.
pub struct Setup<'a, H> {
    pub host: &'a H,
    pub plan: &'a SetupPlan,
    /// The folder the release files were staged in, as the plan names them.
    pub stage: &'a Path,
    pub db: &'a Path,
    pub now: Timestamp,
    pub patience: Patience,
    pub say: &'a dyn Fn(&str),
}

impl<H: Host> Setup<'_, H> {
    /// Applies the plan: checks the staged files, backs up, then installs, sets up or keeps the
    /// hub, turns forwarding on, opens the firewall and waits for the hub. A failure after the
    /// backup rolls back.
    ///
    /// # Errors
    /// A refusal before the backup changes nothing; [`SetupError::RolledBack`] says what came
    /// back after a failure, [`SetupError::NotRolledBack`] what did not.
    pub fn apply(&self) -> Result<SetupOutcome, SetupError> {
        if self.plan.format != SETUP_FORMAT {
            return Err(SetupError::Format(self.plan.format));
        }
        self.check_staged()?;
        let front = self
            .plan
            .front
            .as_ref()
            .map(|front| front::prepare(self.host, front))
            .transpose()
            .map_err(SetupError::Front)?;
        let backup = self.backup(front.as_ref())?;
        let mut done = vec![format!("backed up to {}", backup.display())];
        match self.run(&backup, front.as_ref(), &mut done) {
            Ok((hub, bundles)) => Ok(SetupOutcome {
                format: SETUP_FORMAT,
                backup: backup.display().to_string(),
                done,
                hub,
                bundles,
            }),
            Err(failed) => {
                (self.say)(&format!(
                    "{} failed: {}; rolling back",
                    failed.step, failed.cause
                ));
                match rollback(self.host, &backup, self.say) {
                    Ok(restored) => Err(SetupError::RolledBack {
                        step: failed.step,
                        cause: failed.cause,
                        restored: restored.join("; "),
                    }),
                    Err(left) => Err(SetupError::NotRolledBack {
                        step: failed.step,
                        cause: failed.cause,
                        left: left.to_string(),
                        backup: backup.display().to_string(),
                    }),
                }
            }
        }
    }

    fn say(&self, line: &str) {
        (self.say)(line);
    }

    fn staged(&self, file: &str) -> PathBuf {
        on_host(self.stage, file)
    }

    /// Checks each file the install uses against the plan's SHA-256, which the operator's
    /// machine took from the release's signed `SHA256SUMS`.
    fn check_staged(&self) -> Result<(), SetupError> {
        let Some(install) = &self.plan.install else {
            return Ok(());
        };
        for name in install.files() {
            let wanted = self
                .plan
                .release
                .files
                .iter()
                .find(|file| file.name == name)
                .ok_or_else(|| SetupError::UnknownFile(name.to_owned()))?;
            let path = self.staged(name);
            let path = path.to_string_lossy();
            let printed =
                self.host
                    .run(&["sha256sum", &path])
                    .map_err(|error| SetupError::Hash {
                        file: name.to_owned(),
                        found: error.to_string(),
                    })?;
            let found = printed.split_whitespace().next().unwrap_or_default();
            if !found.eq_ignore_ascii_case(&wanted.sha256) {
                return Err(SetupError::Hash {
                    file: name.to_owned(),
                    found: found.to_owned(),
                });
            }
        }
        self.say("the staged release files match the signed SHA256SUMS");
        Ok(())
    }

    /// The interface the hub has or gets.
    fn interface(&self) -> Result<WgInterface, StepFailed> {
        match &self.plan.hub {
            HubChange::Fresh(fresh) => fresh
                .interface
                .parse()
                .map_err(|error| StepFailed::from(("reading the plan", error))),
            HubChange::Keep => {
                WgInterface::read(self.host).map_err(|error| ("reading the hub", error).into())
            }
        }
    }

    /// Archives what exists of the hub's paths and the files nginx's front changes, and
    /// records the rest, the package and the units. A kept hub's companion is stopped first, so
    /// its database is copied whole.
    fn backup(&self, front: Option<&Prepared>) -> Result<PathBuf, SetupError> {
        let failed = |error: &dyn fmt::Display| SetupError::Backup(error.to_string());
        let interface = self
            .interface()
            .map_err(|failure| SetupError::Backup(failure.cause))?;
        let dir = on_host(Path::new(BACKUP_ROOT), &self.now.unix_seconds().to_string());
        self.host
            .ensure_dir(&dir, DirMode::Private)
            .map_err(|error| failed(&error))?;
        let units = [
            COMPANION_UNIT.to_owned(),
            HUB_UNIT.to_owned(),
            interface.quick_unit(),
        ];
        let mut records = Vec::new();
        for unit in &units {
            let active = self
                .host
                .unit_active(unit)
                .map_err(|error| failed(&error))?;
            let enabled = self
                .host
                .run(&["systemctl", "is-enabled", "--quiet", unit])
                .is_ok();
            records.push(UnitRecord {
                name: unit.clone(),
                enabled,
                active,
            });
        }
        if self.plan.hub == HubChange::Keep
            && self.host.unit_active(COMPANION_UNIT).unwrap_or(false)
        {
            self.host
                .unit_action(UnitAction::Stop, COMPANION_UNIT)
                .map_err(|error| failed(&error))?;
        }
        let mut paths: Vec<String> = BACKED_UP.iter().map(|path| (*path).to_owned()).collect();
        paths.push(interface.conf_path());
        paths.extend(self.plan.firewall.iter().flat_map(firewall_files));
        paths.extend(front.iter().flat_map(|front| front.paths()));
        paths.sort();
        paths.dedup();
        let (mut existed, mut absent) = (Vec::new(), Vec::new());
        for path in paths {
            if self
                .host
                .file_exists(Path::new(&path))
                .map_err(|error| failed(&error))?
            {
                existed.push(path);
            } else {
                absent.push(path);
            }
        }
        if !existed.is_empty() {
            let archive = on_host(&dir, "files.tar.gz");
            let archive = archive.to_string_lossy();
            let mut words = vec!["tar", "-czPf", &archive];
            words.extend(existed.iter().map(String::as_str));
            self.host.run(&words).map_err(|error| failed(&error))?;
        }
        let manifest = Manifest {
            existed,
            absent,
            units: records,
            package: self.installed_package(),
            install: None,
            live_rules: Vec::new(),
            reload: Vec::new(),
            forwarding: forwarding::enabled(self.host).ok(),
        };
        write_manifest(self.host, &dir, &manifest).map_err(|error| failed(&error))?;
        self.say(&format!("backed up the hub's files to {}", dir.display()));
        Ok(dir)
    }

    /// The package installed now, as dpkg or rpm names it.
    fn installed_package(&self) -> Option<String> {
        let queries: [&[&str]; 2] = [
            &["dpkg-query", "-W", "-f", "${Package} ${Version}", PACKAGE],
            &[
                "rpm",
                "-q",
                "--qf",
                "%{NAME} %{VERSION}-%{RELEASE}",
                PACKAGE,
            ],
        ];
        queries
            .iter()
            .find_map(|query| self.host.run(query).ok())
            .map(|found| found.trim().to_owned())
            .filter(|found| !found.is_empty())
    }

    fn run(
        &self,
        backup: &Path,
        front: Option<&Prepared>,
        done: &mut Vec<String>,
    ) -> Result<(HubFacts, Vec<IssuedBundle>), StepFailed> {
        let interface = self.interface()?;
        if let Some(install) = &self.plan.install {
            self.install(install, &interface, backup)?;
            done.push(format!("installed GrouPN {}", self.plan.release.version));
        }
        if self
            .open_wg_dir()
            .map_err(|error| ("opening WireGuard's folder to root", error))?
        {
            done.push(format!("{} set to mode 700", init::WG_DIR));
        }
        let bundles = match &self.plan.hub {
            HubChange::Fresh(fresh) => {
                let bundles = self.init(fresh, backup)?;
                done.push(format!(
                    "set up a new hub on {} ({}, port {})",
                    fresh.overlay, fresh.interface, fresh.reality_port
                ));
                bundles
            }
            HubChange::Keep => {
                self.keep(&interface)?;
                done.push("kept the hub's database, keys and overlay".to_owned());
                Vec::new()
            }
        };
        if self.plan.forwarding {
            forwarding::ensure(self.host).map_err(|error| ("turning forwarding on", error))?;
            done.push(format!("forwarding on through {}", forwarding::SYSCTL_FILE));
        }
        for opening in &self.plan.firewall {
            self.open(opening, &interface, backup)?;
            done.push(format!("firewall: {opening}"));
        }
        if let (Some(wanted), Some(prepared)) = (&self.plan.front, front) {
            self.put_front(wanted, prepared, backup)?;
            done.push(format!(
                "nginx's stream front on TCP {}; the sites moved to 127.0.0.1:{}",
                wanted.public_port, wanted.sites_port
            ));
        }
        let hub = self.facts(&interface)?;
        self.record(&hub)?;
        Ok((hub, bundles))
    }

    /// Gives root back its own rights on an `/etc/wireguard` that lacks them (a host had it at
    /// 600), and says whether it had to. The companion runs without `CAP_DAC_OVERRIDE`, so it
    /// could not enter such a folder and would refuse every change, while this setup can.
    fn open_wg_dir(&self) -> Result<bool, HostError> {
        if !self.host.file_exists(Path::new(init::WG_DIR))? {
            return Ok(false);
        }
        let mode = self.host.run(&["stat", "-L", "-c", "%a", init::WG_DIR])?;
        if u32::from_str_radix(mode.trim(), 8).is_ok_and(|mode| mode & 0o700 == 0o700) {
            return Ok(false);
        }
        self.host.run(&["chmod", "700", init::WG_DIR])?;
        self.say(&format!("set {} to mode 700", init::WG_DIR));
        Ok(true)
    }

    /// Writes [`SETUP_RECORD`] for the next survey: this run's release, the hub as it runs,
    /// and every firewall opening made so far.
    fn record(&self, hub: &HubFacts) -> Result<(), StepFailed> {
        let step = "recording the setup";
        let path = Path::new(SETUP_RECORD);
        let earlier: Option<SetupRecord> = self
            .host
            .read_file(path)
            .map_err(|error| (step, error))?
            .and_then(|text| serde_json::from_slice(&text).ok());
        let earlier_front = earlier.as_ref().and_then(|record| record.front.clone());
        let mut firewall = earlier.map(|record| record.firewall).unwrap_or_default();
        for opening in &self.plan.firewall {
            if !firewall.contains(opening) {
                firewall.push(opening.clone());
            }
        }
        let forwarding = self
            .host
            .file_exists(Path::new(forwarding::SYSCTL_FILE))
            .map_err(|error| (step, error))?;
        let record = SetupRecord {
            version: self.plan.release.version.clone(),
            interface: hub.interface.clone(),
            overlay: hub.overlay,
            reality_port: hub.dial.port,
            firewall,
            forwarding,
            front: self.plan.front.clone().or(earlier_front),
        };
        let mut text = serde_json::to_string(&record).map_err(|error| (step, error))?;
        text.push('\n');
        self.host
            .write_file(path, text.as_bytes(), FileMode::Public)
            .map_err(|error| (step, error))?;
        Ok(())
    }

    /// Installs the release, recording it first so a rollback can remove it.
    fn install(
        &self,
        install: &Install,
        interface: &WgInterface,
        backup: &Path,
    ) -> Result<(), StepFailed> {
        let step = "installing the release";
        update_manifest(self.host, backup, |manifest| {
            manifest.install = Some(install.clone());
        })
        .map_err(|error| (step, error))?;
        match install {
            Install::Deb { file } => {
                let path = self.staged(file);
                let path = path.to_string_lossy();
                let words = [
                    "apt-get",
                    "-o",
                    "DPkg::Lock::Timeout=300",
                    "install",
                    "-y",
                    "--reinstall",
                    "--allow-downgrades",
                ];
                let mut command = words.to_vec();
                command.push(&path);
                self.host.run(&command).map_err(|error| (step, error))?;
            }
            Install::Rpm { file } => {
                let path = self.staged(file);
                let same = format!("{PACKAGE} {}-", self.plan.release.version);
                let verb = if self
                    .installed_package()
                    .is_some_and(|installed| installed.starts_with(&same))
                {
                    "reinstall"
                } else {
                    "install"
                };
                self.host
                    .run(&["dnf", verb, "-y", &path.to_string_lossy()])
                    .map_err(|error| (step, error))?;
            }
            Install::Tarball {
                server,
                hub,
                dependencies,
            } => {
                let words = dependencies.manager.install_command(&dependencies.packages);
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                self.host.run(&words).map_err(|error| (step, error))?;
                for (tarball, binary) in [(server, "groupn-server"), (hub, "groupn-hub")] {
                    self.install_binary(tarball, binary)
                        .map_err(|error| (step, error))?;
                }
            }
        }
        let tarball = matches!(install, Install::Tarball { .. });
        if tarball || !interface.is_default() {
            let binary = if tarball {
                format!("{TARBALL_BIN}/groupn-server")
            } else {
                PACKAGED_BINARY.to_owned()
            };
            self.host
                .write_file(
                    Path::new(COMPANION_UNIT_OVERRIDE),
                    companion_unit(&binary, interface).as_bytes(),
                    FileMode::Public,
                )
                .map_err(|error| (step, error))?;
        }
        self.host.daemon_reload().map_err(|error| (step, error))?;
        self.say(&format!("installed GrouPN {}", self.plan.release.version));
        Ok(())
    }

    /// Unpacks one tarball beside it and installs its binary into [`TARBALL_BIN`].
    fn install_binary(&self, tarball: &str, binary: &str) -> Result<(), HostError> {
        let unpacked = on_host(self.stage, &format!("{binary}.unpacked"));
        self.host.ensure_dir(&unpacked, DirMode::Private)?;
        let unpacked = unpacked.to_string_lossy();
        let tarball = self.staged(tarball);
        self.host.run(&[
            "tar",
            "-xzf",
            &tarball.to_string_lossy(),
            "-C",
            &unpacked,
            binary,
        ])?;
        let target = format!("{TARBALL_BIN}/{binary}");
        self.host.run(&[
            "install",
            "-m",
            "0755",
            &format!("{unpacked}/{binary}"),
            &target,
        ])?;
        Ok(())
    }

    /// Runs `groupn-server init` for a new hub and reads back its device bundles.
    fn init(&self, fresh: &FreshHub, backup: &Path) -> Result<Vec<IssuedBundle>, StepFailed> {
        let step = "setting up the new hub";
        let peers = fresh
            .peers
            .iter()
            .map(|text| text.parse::<PeerSpec>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| (step, error))?;
        let interface = fresh.interface.parse().map_err(|error| (step, error))?;
        let options = Options {
            address: fresh.address,
            sni: fresh.sni.clone(),
            node_mtu: init::DEFAULT_NODE_MTU,
            app_mtu: init::DEFAULT_APP_MTU,
            peers,
            admin_keys: fresh.admin_keys.clone(),
            bundles: on_host(backup, "bundles"),
            start: true,
            overlay: fresh.overlay,
            interface,
            reality_port: fresh.reality_port,
            hub_listen: self.plan.front.as_ref().map(NginxFront::hub_listen),
        };
        let initialized = init::init(
            self.db,
            self.host,
            &options,
            self.now,
            self.patience,
            self.say,
        )
        .map_err(|error: InitError| (step, error))?;
        let mut conn = self.conn().map_err(|error| (step, error))?;
        let mut bundles = Vec::new();
        for written in &initialized.bundles {
            if let Bundle::Node {
                file_name,
                contents,
            } = bundle::export_bundle(&mut conn, &written.peer).map_err(|error| (step, error))?
            {
                bundles.push(IssuedBundle {
                    peer: written.peer.to_string(),
                    file_name,
                    contents,
                });
            }
        }
        Ok(bundles)
    }

    /// Brings a kept hub back up on the new release: the companion's and the hub's units
    /// started again, the installed files checked against the database's rendering.
    fn keep(&self, interface: &WgInterface) -> Result<(), StepFailed> {
        let step = "restarting the hub";
        let mut conn = self.conn().map_err(|error| (step, error))?;
        render::check_installed(&mut conn, self.host).map_err(|error| (step, error))?;
        for unit in [interface.quick_unit(), HUB_UNIT.to_owned()] {
            let action = if self.host.unit_active(&unit).unwrap_or(false) {
                "restart"
            } else {
                "start"
            };
            self.host
                .run(&["systemctl", action, &unit])
                .map_err(|error| (step, error))?;
        }
        self.host
            .unit_action(UnitAction::Start, COMPANION_UNIT)
            .map_err(|error| (step, error))?;
        Ok(())
    }

    /// Opens the REALITY port in one host firewall, recording what undoes the live part.
    fn open(
        &self,
        opening: &FirewallOpening,
        interface: &WgInterface,
        backup: &Path,
    ) -> Result<(), StepFailed> {
        let step = "opening the firewall";
        let fail = |error: HostError| StepFailed::from((step, error));
        match opening {
            FirewallOpening::Ufw { port } => {
                self.host
                    .run(&["ufw", "allow", &format!("{port}/tcp")])
                    .map_err(fail)?;
                self.record_reload(backup, &["ufw", "reload"])
                    .map_err(fail)?;
            }
            FirewallOpening::Firewalld { port } => {
                let rule = format!("--add-port={port}/tcp");
                self.host
                    .run(&["firewall-cmd", "--permanent", &rule])
                    .map_err(fail)?;
                self.host.run(&["firewall-cmd", "--reload"]).map_err(fail)?;
                self.record_reload(backup, &["firewall-cmd", "--reload"])
                    .map_err(fail)?;
            }
            FirewallOpening::Iptables {
                file,
                port,
                forward,
            } => {
                let port = port.to_string();
                let device = interface.name();
                let input = ["INPUT", "-p", "tcp", "--dport", &port, "-j", "ACCEPT"];
                let between = ["FORWARD", "-i", device, "-o", device, "-j", "ACCEPT"];
                let mut rules = vec![input];
                if *forward {
                    rules.push(between);
                }
                let saved = self.host.read_file(Path::new(file)).map_err(fail)?;
                let saved = String::from_utf8_lossy(&saved.unwrap_or_default()).into_owned();
                let opened = open_saved_rules(&saved, &rules);
                if opened != saved {
                    self.host
                        .write_file(Path::new(file), opened.as_bytes(), FileMode::Public)
                        .map_err(fail)?;
                }
                for rule in rules {
                    self.insert_live(rule, backup).map_err(fail)?;
                }
            }
        }
        Ok(())
    }

    /// Inserts a live iptables rule at the top of its chain unless it is there, and records
    /// the words that delete it.
    fn insert_live(&self, rule: [&str; 7], backup: &Path) -> Result<(), HostError> {
        let [chain, spec @ ..] = rule;
        let mut check = vec!["iptables", "-C", chain];
        check.extend(spec);
        if self.host.run(&check).is_ok() {
            return Ok(());
        }
        let mut insert = vec!["iptables", "-I", chain, "1"];
        insert.extend(spec);
        self.host.run(&insert)?;
        let mut delete = vec!["iptables".to_owned(), "-D".to_owned(), chain.to_owned()];
        delete.extend(spec.iter().map(|word| (*word).to_owned()));
        update_manifest(self.host, backup, |manifest| {
            manifest.live_rules.push(delete)
        })
    }

    /// Puts nginx's stream front before the hub, after recording the reload that a rollback
    /// needs once nginx's files are back.
    fn put_front(
        &self,
        wanted: &NginxFront,
        prepared: &Prepared,
        backup: &Path,
    ) -> Result<(), StepFailed> {
        let step = "putting nginx's front before the hub";
        self.record_reload(backup, &["systemctl", "reload", NGINX_UNIT])
            .map_err(|error| (step, error))?;
        front::apply(self.host, prepared, wanted, self.patience).map_err(|error| (step, error))?;
        self.say(&format!(
            "nginx's stream front takes TCP {} and sends {} to the hub",
            wanted.public_port, wanted.sni
        ));
        Ok(())
    }

    fn record_reload(&self, backup: &Path, words: &[&str]) -> Result<(), HostError> {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        update_manifest(self.host, backup, |manifest| {
            if !manifest.reload.contains(&words) {
                manifest.reload.push(words);
            }
        })
    }

    /// Waits for the hub, then reads what the final checks need.
    fn facts(&self, interface: &WgInterface) -> Result<HubFacts, StepFailed> {
        let step = "checking the hub";
        let mut conn = self.conn().map_err(|error| (step, error))?;
        let settings = repo::load_settings(&mut conn)
            .map_err(|error| (step, error))?
            .ok_or((step, Error::NotImported))?;
        wait_ready(
            self.host,
            &[HUB_UNIT, COMPANION_UNIT],
            settings.local_port(),
            self.patience,
        )
        .map_err(|error: WaitError| (step, error))?;
        let keys = repo::load_server_keys(&mut conn)
            .map_err(|error| (step, error))?
            .ok_or((step, Error::NotImported))?;
        let peer = repo::active_peers(&mut conn)
            .map_err(|error| (step, error))?
            .into_iter()
            .next()
            .ok_or((step, "the hub has no active peer to dial as"))?;
        let forwarding = forwarding::enabled(self.host).map_err(|error| (step, error))?;
        if !forwarding {
            return Err((step, "net.ipv4.ip_forward is still 0").into());
        }
        Ok(HubFacts {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            overlay: settings.overlay,
            interface: interface.name().to_owned(),
            forwarding,
            dial: DialFacts {
                address: settings.server_address,
                port: settings.reality_port,
                sni: settings.reality_sni,
                public_key: keys.reality_public_key,
                short_id: keys.short_id,
                uuid: peer.keys.vless_uuid,
            },
        })
    }

    fn conn(&self) -> Result<SqliteConnection, DbError> {
        db::open(self.db)
    }
}

/// The package's companion unit, running `binary` and waiting for `interface`'s wg-quick.
pub fn companion_unit(binary: &str, interface: &WgInterface) -> String {
    PACKAGED_UNIT
        .replace(PACKAGED_BINARY, binary)
        .replace(
            &format!("@{DEFAULT_INTERFACE}.service"),
            &format!("@{}.service", interface.name()),
        )
        .replace(
            &format!("puts on {DEFAULT_INTERFACE}."),
            &format!("puts on {}.", interface.name()),
        )
}

/// Inserts each rule (`CHAIN` and its spec) before its chain's first catch-all, a `-A CHAIN -j
/// REJECT` or `-j DROP` with no match, in a saved iptables file; a rule already there, or a
/// chain without a catch-all, is left.
pub fn open_saved_rules(saved: &str, rules: &[[&str; 7]]) -> String {
    let mut lines: Vec<String> = saved.lines().map(str::to_owned).collect();
    for [chain, spec @ ..] in rules {
        let line = format!("-A {chain} {}", spec.join(" "));
        if lines.iter().any(|existing| existing.trim() == line) {
            continue;
        }
        let catch_all = |existing: &String| {
            let words: Vec<&str> = existing.split_whitespace().collect();
            words.len() >= 4
                && words[..2] == ["-A", chain]
                && words[2] == "-j"
                && matches!(words[3], "REJECT" | "DROP")
        };
        if let Some(index) = lines.iter().position(catch_all) {
            lines.insert(index, line);
        }
    }
    let mut text = lines.join("\n");
    if saved.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// `name` inside `dir` on the hub, joined with `/` whatever this binary was built for.
fn on_host(dir: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!("{}/{name}", dir.display()))
}

fn manifest_path(backup: &Path) -> PathBuf {
    on_host(backup, "manifest.json")
}

fn write_manifest(host: &impl Host, backup: &Path, manifest: &Manifest) -> Result<(), HostError> {
    let text = serde_json::to_string_pretty(manifest).map_err(|error| HostError::Run {
        command: "writing the backup's manifest".to_owned(),
        detail: error.to_string(),
    })?;
    host.write_file(&manifest_path(backup), text.as_bytes(), FileMode::Secret)
}

fn read_manifest(host: &impl Host, backup: &Path) -> Result<Manifest, String> {
    let path = manifest_path(backup);
    let text = host
        .read_file(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{} does not exist", path.display()))?;
    serde_json::from_slice(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn update_manifest(
    host: &impl Host,
    backup: &Path,
    change: impl FnOnce(&mut Manifest),
) -> Result<(), HostError> {
    let mut manifest = read_manifest(host, backup).map_err(|detail| HostError::Run {
        command: "reading the backup's manifest".to_owned(),
        detail,
    })?;
    change(&mut manifest);
    write_manifest(host, backup, &manifest)
}

/// What a rollback could not put back, one sentence each.
#[derive(Debug)]
pub struct Left(Vec<String>);

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("; "))
    }
}

/// Puts the host back as a backup recorded it: the hub's units stopped, the live firewall
/// rules taken out, a new install removed, what the run added moved into the backup's
/// `added/`, the archive restored, and the units enabled and started as they were. Every step
/// runs whatever the others do.
///
/// # Errors
/// [`Left`], naming each step that failed; the rest ran.
pub fn rollback(host: &impl Host, backup: &Path, say: &dyn Fn(&str)) -> Result<Vec<String>, Left> {
    let manifest = read_manifest(host, backup).map_err(|reason| Left(vec![reason]))?;
    let mut restored = Vec::new();
    let mut left = Vec::new();
    let mut attempt = |what: String, result: Result<(), HostError>| match result {
        Ok(()) => {
            say(&format!("  {what}"));
            restored.push(what);
        }
        Err(error) => {
            say(&format!("  could not: {what}: {error}"));
            left.push(format!("{what}: {error}"));
        }
    };
    for unit in &manifest.units {
        if host.unit_active(&unit.name).unwrap_or(false) {
            attempt(
                format!("stopped {}", unit.name),
                host.unit_action(UnitAction::Stop, &unit.name),
            );
        }
        let enabled_now = host
            .run(&["systemctl", "is-enabled", "--quiet", &unit.name])
            .is_ok();
        if enabled_now && !unit.enabled {
            attempt(
                format!("disabled {}", unit.name),
                host.unit_action(UnitAction::Disable, &unit.name),
            );
        }
    }
    for rule in &manifest.live_rules {
        let words: Vec<&str> = rule.iter().map(String::as_str).collect();
        attempt(
            format!("removed the live rule `{}`", rule.join(" ")),
            host.run(&words).map(drop),
        );
    }
    if manifest.package.is_none() {
        let remove: Option<&[&str]> = match manifest.install {
            Some(Install::Deb { .. }) => Some(&[
                "apt-get",
                "-o",
                "DPkg::Lock::Timeout=300",
                "remove",
                "-y",
                PACKAGE,
            ]),
            Some(Install::Rpm { .. }) => Some(&["dnf", "remove", "-y", PACKAGE]),
            _ => None,
        };
        if let Some(remove) = remove {
            attempt(
                format!("removed the {PACKAGE} package this run installed"),
                host.run(remove).map(drop),
            );
        }
    }
    let added = on_host(backup, "added");
    for path in &manifest.absent {
        if host.file_exists(Path::new(path)).unwrap_or(false) {
            let target = on_host(&added, path.trim_start_matches('/'));
            let moved = target
                .parent()
                .map_or(Ok(()), |parent| host.ensure_dir(parent, DirMode::Private))
                .and_then(|()| host.run(&["mv", path, &target.to_string_lossy()]).map(drop));
            attempt(
                format!("moved {path}, which the run added, to {}", target.display()),
                moved,
            );
        }
    }
    if !manifest.existed.is_empty() {
        let archive = on_host(backup, "files.tar.gz");
        attempt(
            format!("restored {}", manifest.existed.join(", ")),
            host.run(&["tar", "-xzPpf", &archive.to_string_lossy()])
                .map(drop),
        );
        if let Some(package) = &manifest.package {
            say(&format!(
                "  the package manager may still list the new version; the files are those of \
                 {package}"
            ));
        }
    }
    if manifest.forwarding == Some(false) && forwarding::enabled(host).unwrap_or(false) {
        attempt(
            "turned IPv4 forwarding off again, as it was".to_owned(),
            host.run(&["sysctl", "-w", "net.ipv4.ip_forward=0"])
                .map(drop),
        );
    }
    attempt(
        "ran systemctl daemon-reload".to_owned(),
        host.daemon_reload(),
    );
    for reload in &manifest.reload {
        let words: Vec<&str> = reload.iter().map(String::as_str).collect();
        attempt(
            format!("ran {}", reload.join(" ")),
            host.run(&words).map(drop),
        );
    }
    for unit in &manifest.units {
        if unit.enabled {
            attempt(
                format!("enabled {}", unit.name),
                host.unit_action(UnitAction::Enable, &unit.name),
            );
        }
        if unit.active {
            let started = host
                .unit_action(UnitAction::Start, &unit.name)
                .and_then(|()| match host.unit_state(&unit.name)? {
                    UnitState::Failed => Err(HostError::Run {
                        command: format!("systemctl start {}", unit.name),
                        detail: "the unit failed".to_owned(),
                    }),
                    _ => Ok(()),
                });
            attempt(format!("started {}", unit.name), started);
        }
    }
    if left.is_empty() {
        Ok(restored)
    } else {
        Err(Left(left))
    }
}

/// Lists a host's backups, newest first.
///
/// # Errors
/// [`HostError`] when the backup folder cannot be listed.
pub fn backups(host: &impl Host) -> Result<Vec<String>, HostError> {
    let listed = host.run(&["ls", "-1", BACKUP_ROOT])?;
    let mut stamps: Vec<i64> = listed
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    stamps.sort_unstable_by(|a, b| b.cmp(a));
    Ok(stamps
        .into_iter()
        .map(|stamp| format!("{BACKUP_ROOT}/{stamp}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        net::{Ipv4Addr, SocketAddrV4},
        time::Duration,
    };

    use shared::{
        hub::HUB_CONFIG_PATH as HUB_JSON,
        setup::{Dependencies, PackageManager, Release, ReleaseFile},
    };

    use super::*;
    use crate::{
        admin::test_keys::Ed25519Key,
        front::{HTTP_CONF, STREAM_CONF, fake as nginx},
        host::fake::{Call, FakeHost},
        hub_binary::PACKAGED,
        testing::NOW,
    };

    const DEB: &str = "groupn-server_0.2.7-1_amd64.deb";
    const HASH: &str = "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f";
    const STAGE: &str = "/tmp/groupn-stage";
    const PATIENCE: Patience = Patience {
        tries: 3,
        interval: Duration::ZERO,
    };

    fn fresh_plan(port: u16) -> SetupPlan {
        SetupPlan {
            format: SETUP_FORMAT,
            host: "lab".to_owned(),
            release: Release {
                version: "0.2.7".to_owned(),
                files: vec![ReleaseFile {
                    name: DEB.to_owned(),
                    sha256: HASH.to_owned(),
                }],
            },
            install: Some(Install::Deb {
                file: DEB.to_owned(),
            }),
            hub: HubChange::Fresh(Box::new(FreshHub {
                address: Ipv4Addr::new(203, 0, 113, 10),
                sni: "www.microsoft.com".parse().unwrap(),
                overlay: "10.67.0.0/24".parse().unwrap(),
                interface: "groupn0".to_owned(),
                reality_port: port,
                peers: vec!["lab-01:node:2".to_owned()],
                admin_keys: vec![Ed25519Key::new("admin@laptop").public()],
            })),
            forwarding: false,
            firewall: vec![FirewallOpening::Ufw { port }],
            front: None,
            operator_steps: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// A host the staged .deb installs on: the package's binaries and unit appear once
    /// apt-get runs, the hub answers on `port` and the kernel forwards.
    fn host(port: u16) -> FakeHost {
        FakeHost::default()
            .failing_run("systemctl is-enabled")
            .with_run_output("sha256sum", &format!("{HASH}  {STAGE}/{DEB}\n"))
            .with_file(PACKAGED, "")
            .with_file("/usr/lib/systemd/system/groupn-server.service", "")
            .with_file("/proc/sys/net/ipv4/ip_forward", "1\n")
            .with_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), HUB_UNIT)
    }

    fn apply(host: &FakeHost, plan: &SetupPlan) -> (Result<SetupOutcome, SetupError>, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("server.db");
        let lines = RefCell::new(Vec::new());
        let result = Setup {
            host,
            plan,
            stage: Path::new(STAGE),
            db: &db,
            now: NOW,
            patience: PATIENCE,
            say: &|line| lines.borrow_mut().push(line.to_owned()),
        }
        .apply();
        (result, lines.into_inner())
    }

    fn backup_dir() -> String {
        format!("{BACKUP_ROOT}/{}", NOW.unix_seconds())
    }

    #[test]
    fn test_fresh_setup_installs_inits_opens_and_reports_the_dial() {
        let plan = fresh_plan(8443);
        let host = host(8443);
        let (result, _) = apply(&host, &plan);
        let outcome = result.unwrap();

        let runs = host.runs();
        assert!(runs[0].starts_with("sha256sum"), "{runs:?}");
        let installed = runs
            .iter()
            .position(|run| {
                run == &format!(
                    "apt-get -o DPkg::Lock::Timeout=300 install -y --reinstall \
                     --allow-downgrades {STAGE}/{DEB}"
                )
            })
            .unwrap();
        let opened = runs
            .iter()
            .position(|run| run == "ufw allow 8443/tcp")
            .unwrap();
        assert!(installed < opened);
        let archived = runs
            .iter()
            .find(|run| run.starts_with("tar -czPf"))
            .unwrap();
        assert!(
            archived
                .ends_with(" /usr/bin/groupn-hub /usr/lib/systemd/system/groupn-server.service")
        );

        let unit = host.file(COMPANION_UNIT_OVERRIDE).unwrap();
        assert!(unit.contains("Wants=wg-quick@groupn0.service\n"), "{unit}");
        assert!(
            unit.contains("ExecStart=/usr/bin/groupn-server serve\n"),
            "{unit}"
        );
        assert_eq!(
            host.file(INTERFACE_MARKER_PATH).as_deref(),
            Some("groupn0\n")
        );
        assert!(host.is_active("wg-quick@groupn0.service"));

        assert_eq!(outcome.backup, backup_dir());
        assert_eq!(outcome.hub.overlay.to_string(), "10.67.0.0/24");
        assert_eq!(outcome.hub.interface, "groupn0");
        assert_eq!(outcome.hub.dial.port, 8443);
        assert!(outcome.hub.forwarding);
        assert_eq!(outcome.bundles.len(), 1);
        assert_eq!(outcome.bundles[0].file_name, "lab-01.groupn");
        assert!(outcome.bundles[0].contents.contains("groupn-bundle/2"));

        let record: SetupRecord = serde_json::from_str(&host.file(SETUP_RECORD).unwrap()).unwrap();
        assert_eq!(record.version, "0.2.7");
        assert_eq!(record.reality_port, 8443);
        assert_eq!(record.firewall, plan.firewall);
        assert!(record.forwarding);

        let manifest = read_manifest(&host, Path::new(&backup_dir())).unwrap();
        assert!(
            manifest
                .units
                .iter()
                .all(|unit| !unit.enabled && !unit.active)
        );
        assert!(manifest.absent.contains(&"/etc/groupn".to_owned()));
        assert_eq!(manifest.package, None);
        assert_eq!(
            manifest.reload,
            [vec!["ufw".to_owned(), "reload".to_owned()]]
        );
    }

    #[test]
    fn test_a_wireguard_folder_root_cannot_enter_is_opened_before_the_companion_starts() {
        let host = host(8443)
            .with_dir(init::WG_DIR)
            .with_run_output("stat", "600\n");
        let (result, lines) = apply(&host, &fresh_plan(8443));

        let opened = "/etc/wireguard set to mode 700".to_owned();
        assert!(result.unwrap().done.contains(&opened));
        assert!(lines.contains(&"set /etc/wireguard to mode 700".to_owned()));
        let calls = host.take_calls();
        let position = |wanted: &Call| calls.iter().position(|call| call == wanted).unwrap();
        assert!(
            position(&Call::Run("chmod 700 /etc/wireguard".to_owned()))
                < position(&Call::unit(UnitAction::Start, COMPANION_UNIT))
        );
    }

    #[test]
    fn test_a_wireguard_folder_root_can_enter_keeps_its_mode() {
        for mode in ["700\n", "755\n", "2750\n"] {
            let host = host(8443)
                .with_dir(init::WG_DIR)
                .with_run_output("stat", mode);
            let (result, _) = apply(&host, &fresh_plan(8443));
            result.unwrap();
            let runs = host.runs();
            assert!(!runs.iter().any(|run| run.starts_with("chmod")), "{runs:?}");
        }
    }

    #[test]
    fn test_a_staged_file_that_does_not_match_changes_nothing() {
        let plan = fresh_plan(443);
        let host =
            FakeHost::default().with_run_output("sha256sum", &format!("{}  x\n", "1".repeat(64)));
        let (result, _) = apply(&host, &plan);
        assert!(matches!(result, Err(SetupError::Hash { .. })));
        assert_eq!(host.runs(), [format!("sha256sum {STAGE}/{DEB}")]);
        assert!(
            host.take_calls()
                .iter()
                .all(|call| matches!(call, Call::Run(_)))
        );
    }

    #[test]
    fn test_a_failure_mid_apply_rolls_back_what_the_run_did() {
        let plan = fresh_plan(8443);
        let host = host(8443).failing_run("ufw allow");
        let (result, lines) = apply(&host, &plan);
        let error = result.unwrap_err();
        assert!(matches!(error, SetupError::RolledBack { .. }), "{error}");
        let message = error.to_string();
        assert!(
            message.starts_with("opening the firewall failed"),
            "{message}"
        );
        assert!(lines.iter().any(|line| line.ends_with("rolling back")));

        let runs = host.runs();
        let remove = "apt-get -o DPkg::Lock::Timeout=300 remove -y groupn-server";
        assert!(runs.contains(&remove.to_owned()), "{runs:?}");
        let moved: Vec<&String> = runs
            .iter()
            .filter(|run| run.starts_with("mv /etc/groupn "))
            .collect();
        assert_eq!(moved.len(), 1, "{runs:?}");
        assert!(moved[0].ends_with(&format!("{}/added/etc/groupn", backup_dir())));
        assert!(!host.is_active(HUB_UNIT));
        assert!(!host.is_active(COMPANION_UNIT));
        assert!(!host.is_active("wg-quick@groupn0.service"));
    }

    #[test]
    fn test_rollback_restores_the_archive_and_restarts_what_ran() {
        let backup = Path::new("/var/backups/groupn/1");
        let manifest = Manifest {
            existed: vec!["/etc/groupn".to_owned()],
            absent: vec![forwarding::SYSCTL_FILE.to_owned()],
            units: vec![UnitRecord {
                name: HUB_UNIT.to_owned(),
                enabled: true,
                active: true,
            }],
            package: Some("groupn-server 0.2.6-1".to_owned()),
            install: Some(Install::Deb {
                file: DEB.to_owned(),
            }),
            live_rules: vec![vec![
                "iptables".to_owned(),
                "-D".to_owned(),
                "INPUT".to_owned(),
            ]],
            reload: Vec::new(),
            forwarding: Some(true),
        };
        let host = FakeHost::default().with_file(forwarding::SYSCTL_FILE, "x");
        write_manifest(&host, backup, &manifest).unwrap();
        let restored = rollback(&host, backup, &|_| {}).unwrap();
        let runs = host.runs();
        assert_eq!(
            runs,
            [
                format!("systemctl is-enabled --quiet {HUB_UNIT}"),
                "iptables -D INPUT".to_owned(),
                format!(
                    "mv {} /var/backups/groupn/1/added{}",
                    forwarding::SYSCTL_FILE,
                    forwarding::SYSCTL_FILE
                ),
                "tar -xzPpf /var/backups/groupn/1/files.tar.gz".to_owned(),
            ]
        );
        assert!(host.is_active(HUB_UNIT));
        assert!(restored.iter().any(|line| line == "restored /etc/groupn"));
        assert!(!runs.iter().any(|run| run.contains("remove")));
    }

    #[test]
    fn test_rollback_disables_what_the_run_enabled() {
        let backup = Path::new("/var/backups/groupn/2");
        let manifest = Manifest {
            existed: Vec::new(),
            absent: Vec::new(),
            units: vec![
                UnitRecord {
                    name: "wg-quick@wg0.service".to_owned(),
                    enabled: false,
                    active: false,
                },
                UnitRecord {
                    name: HUB_UNIT.to_owned(),
                    enabled: true,
                    active: false,
                },
            ],
            package: None,
            install: None,
            live_rules: Vec::new(),
            reload: Vec::new(),
            forwarding: Some(false),
        };
        let host = FakeHost::default()
            .with_active_unit("wg-quick@wg0.service")
            .with_file("/proc/sys/net/ipv4/ip_forward", "1\n");
        write_manifest(&host, backup, &manifest).unwrap();
        rollback(&host, backup, &|_| {}).unwrap();
        assert!(
            host.runs()
                .contains(&"sysctl -w net.ipv4.ip_forward=0".to_owned())
        );
        let calls = host.take_calls();
        assert!(calls.contains(&Call::unit(UnitAction::Stop, "wg-quick@wg0.service")));
        assert!(calls.contains(&Call::unit(UnitAction::Disable, "wg-quick@wg0.service")));
        assert!(!calls.contains(&Call::unit(UnitAction::Disable, HUB_UNIT)));
        assert!(calls.contains(&Call::unit(UnitAction::Enable, HUB_UNIT)));
    }

    #[test]
    fn test_saved_iptables_rules_open_before_the_catch_alls_once() {
        let saved = "*filter\n:INPUT ACCEPT [0:0]\n-A INPUT -p tcp --dport 22 -j ACCEPT\n\
                     -A INPUT -j REJECT --reject-with icmp-host-prohibited\n\
                     -A FORWARD -j REJECT --reject-with icmp-host-prohibited\nCOMMIT\n";
        let rules = [
            ["INPUT", "-p", "tcp", "--dport", "443", "-j", "ACCEPT"],
            ["FORWARD", "-i", "wg0", "-o", "wg0", "-j", "ACCEPT"],
        ];
        let opened = open_saved_rules(saved, &rules);
        let lines: Vec<&str> = opened.lines().collect();
        assert_eq!(lines[3], "-A INPUT -p tcp --dport 443 -j ACCEPT");
        assert_eq!(
            lines[4],
            "-A INPUT -j REJECT --reject-with icmp-host-prohibited"
        );
        assert_eq!(lines[5], "-A FORWARD -i wg0 -o wg0 -j ACCEPT");
        assert!(opened.ends_with("COMMIT\n"));
        assert_eq!(open_saved_rules(&opened, &rules), opened);
        let no_catch_all = "*filter\nCOMMIT\n";
        assert_eq!(open_saved_rules(no_catch_all, &rules), no_catch_all);
    }

    #[test]
    fn test_companion_unit_follows_the_binary_and_the_interface() {
        let wg0 = companion_unit(PACKAGED_BINARY, &WgInterface::default());
        assert_eq!(wg0, PACKAGED_UNIT);
        let own = companion_unit("/usr/local/bin/groupn-server", &"groupn0".parse().unwrap());
        assert!(own.contains("ExecStart=/usr/local/bin/groupn-server serve\n"));
        assert!(own.contains("After=wg-quick@groupn0.service\n"));
        assert!(own.contains("Wants=wg-quick@groupn0.service\n"));
        assert!(!own.contains("wg0"), "{own}");
    }

    #[test]
    fn test_tarball_install_brings_dependencies_and_binaries_into_usr_local() {
        let mut plan = fresh_plan(443);
        plan.release.files = ["server.tar.gz", "hub.tar.gz"]
            .into_iter()
            .map(|name| ReleaseFile {
                name: name.to_owned(),
                sha256: HASH.to_owned(),
            })
            .collect();
        plan.install = Some(Install::Tarball {
            server: "server.tar.gz".to_owned(),
            hub: "hub.tar.gz".to_owned(),
            dependencies: Dependencies {
                manager: PackageManager::Pacman,
                packages: vec!["wireguard-tools".to_owned()],
            },
        });
        plan.firewall.clear();
        let host = host(443);
        apply(&host, &plan).0.unwrap();
        let runs = host.runs();
        assert!(runs.contains(&"pacman -S --needed --noconfirm wireguard-tools".to_owned()));
        assert!(runs.contains(&format!(
            "install -m 0755 {STAGE}/groupn-hub.unpacked/groupn-hub /usr/local/bin/groupn-hub"
        )));
        let unit = host.file(COMPANION_UNIT_OVERRIDE).unwrap();
        assert!(unit.contains("ExecStart=/usr/local/bin/groupn-server serve\n"));
    }

    fn front_plan() -> SetupPlan {
        let mut plan = fresh_plan(443);
        plan.firewall.clear();
        plan.front = Some(nginx::front());
        plan
    }

    #[test]
    fn test_a_hub_behind_nginx_listens_locally_and_the_front_goes_on_last() {
        let plan = front_plan();
        let host = nginx::with_nginx(host(8443), &nginx::dump());
        let outcome = apply(&host, &plan).0.unwrap();

        let hub_json = host.file(HUB_JSON).unwrap();
        assert!(
            hub_json.contains("\"listen\": \"127.0.0.1:8443\""),
            "{hub_json}"
        );
        assert_eq!(outcome.hub.dial.port, 443);
        assert!(
            host.file(nginx::SITE_TARGET)
                .unwrap()
                .contains("listen 127.0.0.1:4443 ssl proxy_protocol;")
        );
        assert!(host.file(STREAM_CONF).unwrap().contains("ssl_preread on;"));
        assert!(
            host.file(HTTP_CONF)
                .unwrap()
                .contains("real_ip_header proxy_protocol;")
        );
        assert!(
            outcome
                .done
                .iter()
                .any(|line| line.starts_with("nginx's stream front"))
        );

        let runs = host.runs();
        let archived = runs
            .iter()
            .find(|run| run.starts_with("tar -czPf"))
            .unwrap();
        assert!(archived.contains(" /etc/nginx/nginx.conf "), "{archived}");
        assert!(archived.contains(nginx::SITE_TARGET), "{archived}");
        let reloaded = runs
            .iter()
            .position(|run| run == "systemctl reload nginx.service")
            .unwrap();
        let tested = runs.iter().position(|run| run == "nginx -t").unwrap();
        assert!(tested < reloaded);

        let record: SetupRecord = serde_json::from_str(&host.file(SETUP_RECORD).unwrap()).unwrap();
        assert_eq!(record.front, plan.front);
        assert_eq!(record.reality_port, 443);
        let manifest = read_manifest(&host, Path::new(&backup_dir())).unwrap();
        assert!(manifest.absent.contains(&STREAM_CONF.to_owned()));
        assert!(
            manifest.reload.contains(
                &["systemctl", "reload", "nginx.service"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
    }

    #[test]
    fn test_a_front_nginx_refuses_changes_nothing() {
        let plan = front_plan();
        let stream = nginx::dump().replace("types {", "stream {\n}\ntypes {");
        let host = nginx::with_nginx(host(8443), &stream);
        let error = apply(&host, &plan).0.unwrap_err();
        assert!(
            matches!(error, SetupError::Front(FrontError::Stream(_))),
            "{error}"
        );
        assert!(!host.runs().iter().any(|run| run.starts_with("tar")));
        assert!(host.file(SETUP_RECORD).is_none());
    }

    #[test]
    fn test_a_failed_nginx_test_rolls_the_front_and_the_hub_back() {
        let plan = front_plan();
        let host = nginx::with_nginx(host(8443), &nginx::dump()).failing_run("nginx -t");
        let error = apply(&host, &plan).0.unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("putting nginx's front before the hub failed"),
            "{error}"
        );
        let runs = host.runs();
        let restored = runs
            .iter()
            .position(|run| run.starts_with("tar -xzPpf"))
            .unwrap();
        let reloaded = runs
            .iter()
            .position(|run| run == "systemctl reload nginx.service")
            .unwrap();
        assert!(restored < reloaded, "{runs:?}");
        assert!(
            runs.iter()
                .any(|run| run.starts_with(&format!("mv {STREAM_CONF} "))),
            "{runs:?}"
        );
        assert!(!host.is_active(HUB_UNIT));
    }

    const INTERFACE_MARKER_PATH: &str = crate::link::INTERFACE_MARKER;
}
