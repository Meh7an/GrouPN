//! `groupn-server switch`: moves the hub between its two engines, sing-box and `groupn-hub`, in
//! either direction, and puts the old one back if the new one does not come up.
//!
//! The steps are data ([`steps`]): the plan, the run and the restore all come from the same
//! list. The marker is written last on success, so an interrupted switch leaves the old marker
//! and `check` flags the drift. The old engine's binary, units and config stay installed, only
//! stopped and disabled, so the way back is the same command.

use std::{fmt, path::Path};

use diesel::SqliteConnection;
use overlay_core::GeneratedFile;
use shared::hub::HUB_CONFIG_PATH;

/// How long [`switch`] waits for the new engine.
pub use crate::wait::Patience;
use crate::{
    apply::write_if_changed,
    engine::{ENGINE_MARKER, Engine},
    error::Error,
    host::{Host, HostError, UnitAction},
    hub_binary::{self, MANUAL, PACKAGED},
    link::WgInterface,
    render::{self, WG_CONF},
    wait::{READY_SECONDS, WaitError, wait_ready},
};

/// The stage of a switch a step belongs to, which decides what a failure leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Checks and inert files; nothing is stopped.
    Preflight,
    /// The new engine's unit files are in place, nothing is stopped yet.
    Install,
    /// The old engine stops and the new one starts; the marker is written last.
    Cutover,
    /// The switch succeeded; the old engine's units are stopped and disabled.
    Retire,
}

impl Phase {
    const fn heading(self) -> &'static str {
        match self {
            Self::Preflight => "preflight, nothing is stopped",
            Self::Install => "install the new engine's units, nothing is stopped",
            Self::Cutover => "cut over, the marker is written last",
            Self::Retire => "retire the old engine, files stay for the way back",
        }
    }
}

/// One thing a switch does to the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    BinaryExists(&'static str),
    /// The hub binary is installed at one of the two paths [`hub_binary::resolve`] knows.
    HubBinaryExists,
    /// Writes the engine's config and the CDN files where they differ: they are inert until a
    /// unit starts. `wg0.conf` is not among them; the switch leaves WireGuard alone.
    WriteData(Engine),
    CheckHubConfig,
    /// Writes the engine's unit files where they differ, the CDN firewall unit included.
    WriteUnits(Engine),
    DaemonReload,
    Unit(UnitAction, &'static str),
    WaitReady(Engine),
    WriteMarker(Engine),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BinaryExists(path) => write!(f, "check that {path} exists"),
            Self::HubBinaryExists => write!(f, "check that {PACKAGED} or {MANUAL} exists"),
            Self::WriteData(engine) => {
                write!(
                    f,
                    "write the {engine} engine's config and CDN files that differ"
                )
            }
            Self::CheckHubConfig => write!(
                f,
                "run the hub binary found above with: check --config {HUB_CONFIG_PATH}"
            ),
            Self::WriteUnits(engine) => write!(
                f,
                "write the {engine} engine's unit files that differ, the CDN firewall unit \
                 included when the fallback is on"
            ),
            Self::DaemonReload => f.write_str("systemctl daemon-reload"),
            Self::Unit(action, unit) => write!(f, "systemctl {} {unit}", action.verb()),
            Self::WaitReady(engine) => write!(
                f,
                "wait up to {READY_SECONDS} s for {} to be active and for the REALITY port on \
                 127.0.0.1 to accept a connection",
                engine.unit()
            ),
            Self::WriteMarker(engine) => write!(f, "write {ENGINE_MARKER} as {engine}"),
        }
    }
}

/// A step and the stage it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned {
    pub phase: Phase,
    pub step: Step,
}

/// The steps of a switch from `from` to `to`, in order.
pub fn steps(from: Engine, to: Engine) -> Vec<Planned> {
    let mut steps = Vec::new();
    let mut add = |phase, step| steps.push(Planned { phase, step });
    for binary in to.binaries().iter().copied() {
        add(Phase::Preflight, Step::BinaryExists(binary));
    }
    if to == Engine::Hub {
        add(Phase::Preflight, Step::HubBinaryExists);
    }
    add(Phase::Preflight, Step::WriteData(to));
    if to == Engine::Hub {
        add(Phase::Preflight, Step::CheckHubConfig);
    }
    add(Phase::Install, Step::WriteUnits(to));
    add(Phase::Install, Step::DaemonReload);
    add(Phase::Cutover, Step::Unit(UnitAction::Stop, from.unit()));
    for unit in to.units().iter().copied() {
        add(Phase::Cutover, Step::Unit(UnitAction::Enable, unit));
        add(Phase::Cutover, Step::Unit(UnitAction::Start, unit));
    }
    add(Phase::Cutover, Step::WaitReady(to));
    add(Phase::Cutover, Step::WriteMarker(to));
    for unit in from.units().iter().copied() {
        if unit != from.unit() {
            add(Phase::Retire, Step::Unit(UnitAction::Stop, unit));
        }
        add(Phase::Retire, Step::Unit(UnitAction::Disable, unit));
    }
    steps
}

/// The steps that put `from` back after a step of `phase` failed in a switch to `to`. Before
/// anything was stopped only the unit files go back; after, the new engine stops first, so the
/// two never run together, and the old one starts again and is waited for.
fn restore_steps(from: Engine, to: Engine, phase: Phase) -> Vec<Step> {
    let mut steps = Vec::new();
    if phase == Phase::Cutover {
        for unit in to.units().iter().rev().copied() {
            steps.push(Step::Unit(UnitAction::Stop, unit));
            steps.push(Step::Unit(UnitAction::Disable, unit));
        }
    }
    steps.extend([Step::WriteUnits(from), Step::DaemonReload]);
    if phase == Phase::Cutover {
        steps.extend(
            from.units()
                .iter()
                .map(|unit| Step::Unit(UnitAction::Start, unit)),
        );
        steps.push(Step::WaitReady(from));
    }
    steps
}

/// What `switch --plan` prints for the engine the marker names now: what must hold, the
/// numbered steps with their stages, and what a failure does. It changes nothing.
pub fn plan(from: Engine, to: Engine) -> Vec<String> {
    if from == to {
        return vec![format!(
            "the marker already says {to}; a switch would check that {} is active and {} is \
             not, and change nothing",
            to.unit(),
            to.other().unit()
        )];
    }
    let mut lines = vec![
        format!("switch from {from} to {to}; this is the plan, nothing is changed"),
        format!(
            "preconditions, all checked before anything is stopped: the marker says {from}; \
             the database renders; each preflight step below passes"
        ),
        "steps:".to_owned(),
    ];
    let mut shown = None;
    for (index, Planned { phase, step }) in steps(from, to).into_iter().enumerate() {
        if shown != Some(phase) {
            lines.push(format!(" {}", phase.heading()));
            shown = Some(phase);
        }
        lines.push(format!("  {}. {step}", index + 1));
    }
    lines.push(format!(
        "if a step fails before the marker is written, the {from} engine is restored and the \
         marker stays {from}; the way back is: groupn-server switch --to {from}"
    ));
    lines
}

/// What a finished switch did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switched {
    Done {
        from: Engine,
        to: Engine,
    },
    /// The engine was running already; nothing changed.
    AlreadyOn(Engine),
}

/// Why one step failed.
#[derive(Debug, thiserror::Error)]
pub enum StepError {
    #[error(transparent)]
    Server(#[from] Error),
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("{0} is not installed; install it from a release first")]
    MissingBinary(&'static str),
    #[error(
        "groupn-hub is installed at neither {PACKAGED} nor {MANUAL}; install the groupn-server \
         package or a release first"
    )]
    MissingHubBinary,
    #[error("it did not come up: {waiting_for}")]
    NotReady { waiting_for: String },
}

impl From<WaitError> for StepError {
    fn from(error: WaitError) -> Self {
        match error {
            WaitError::Host(error) => Self::Host(error),
            WaitError::NotReady { waiting_for } => Self::NotReady { waiting_for },
        }
    }
}

/// The state a failed switch left the hub in.
#[derive(Debug, PartialEq, Eq)]
pub enum Left {
    /// The failure was before anything was stopped.
    Untouched(Engine),
    /// The old engine runs again and the marker is unchanged.
    Restored(Engine),
    /// Putting the old engine back failed too, so the hub may run no engine.
    NotRestored { engine: Engine, failures: String },
    /// The new engine runs and the marker names it, but the old engine's units are not all
    /// stopped and disabled.
    Switched(Engine),
}

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Untouched(engine) => {
                write!(f, "nothing was stopped; the {engine} engine keeps running")
            }
            Self::Restored(engine) => write!(
                f,
                "the {engine} engine is running again and the marker still says {engine}"
            ),
            Self::NotRestored { engine, failures } => write!(
                f,
                "putting the {engine} engine back failed too ({failures}); the hub may run no \
                 engine: start {} by hand",
                engine.unit()
            ),
            Self::Switched(engine) => write!(
                f,
                "the {engine} engine is running and the marker says {engine}, but the old \
                 engine's units are not all stopped and disabled: finish that with systemctl"
            ),
        }
    }
}

/// Why a switch did not complete.
#[derive(Debug, thiserror::Error)]
pub enum SwitchError {
    /// Before the first step: the marker or the database could not be read.
    #[error("cannot start the switch: {0}")]
    Setup(#[from] Error),
    #[error(
        "the marker says {marker}, but {unit} is {state}; make the units and the marker agree \
         by hand before switching"
    )]
    Disagree {
        marker: Engine,
        unit: &'static str,
        state: &'static str,
    },
    #[error("step failed ({step}): {source}; {left}")]
    Failed {
        step: Step,
        source: Box<StepError>,
        left: Left,
    },
}

/// The hub and what a switch has rendered for it, to run steps against.
struct Switch<'a, H> {
    host: &'a H,
    from: Engine,
    to: Engine,
    from_files: Vec<GeneratedFile>,
    to_files: Vec<GeneratedFile>,
    interface: WgInterface,
    /// The port the hub answers on at `127.0.0.1`.
    local_port: u16,
    patience: Patience,
    say: &'a dyn Fn(&str),
}

impl<H: Host> Switch<'_, H> {
    fn run(&self, step: Step) -> Result<(), StepError> {
        match step {
            Step::BinaryExists(path) => {
                if self.host.file_exists(Path::new(path))? {
                    Ok(())
                } else {
                    Err(StepError::MissingBinary(path))
                }
            }
            Step::WriteData(engine) => {
                self.write(engine, |file| !is_unit(file) && file.path != WG_CONF)
            }
            Step::HubBinaryExists => hub_binary::resolve(self.host)?
                .map(drop)
                .ok_or(StepError::MissingHubBinary),
            Step::CheckHubConfig => {
                let binary = hub_binary::resolve(self.host)?.ok_or(StepError::MissingHubBinary)?;
                Ok(self.host.check_hub_config(binary)?)
            }
            Step::WriteUnits(engine) => self.write(engine, is_unit),
            Step::DaemonReload => Ok(self.host.daemon_reload()?),
            Step::Unit(action, unit) => Ok(self.host.unit_action(action, unit)?),
            Step::WaitReady(engine) => Ok(wait_ready(
                self.host,
                engine.units(),
                self.local_port,
                self.patience,
            )?),
            Step::WriteMarker(engine) => Ok(engine.write(self.host)?),
        }
    }

    fn write(&self, engine: Engine, wanted: fn(&GeneratedFile) -> bool) -> Result<(), StepError> {
        let files = if engine == self.to {
            &self.to_files
        } else {
            &self.from_files
        };
        for file in files.iter().filter(|file| wanted(file)) {
            if write_if_changed(self.host, &self.interface, file)? {
                let installed = render::installed_path(&file.path, &self.interface)
                    .unwrap_or_else(|| file.path.clone());
                (self.say)(&format!("  wrote {installed}"));
            }
        }
        Ok(())
    }

    /// Runs every restore step, whatever one of them does, and reports what is left.
    fn restore(&self, phase: Phase) -> Left {
        (self.say)(&format!("restoring the {} engine", self.from));
        let mut failures = Vec::new();
        for step in restore_steps(self.from, self.to, phase) {
            (self.say)(&format!("  {step}"));
            if let Err(error) = self.run(step) {
                (self.say)(&format!("  failed: {error}"));
                failures.push(format!("{step}: {error}"));
            }
        }
        if failures.is_empty() {
            Left::Restored(self.from)
        } else {
            Left::NotRestored {
                engine: self.from,
                failures: failures.join("; "),
            }
        }
    }
}

fn is_unit(file: &GeneratedFile) -> bool {
    file.path.ends_with(".service")
}

/// Moves the hub to `to`, printing each step through `say` as it starts. The database is
/// rendered now, so peers added or revoked since the other engine last ran are in the files.
///
/// Switching to the engine the marker names changes nothing, once its main unit is active and
/// the other's is not.
///
/// # Errors
/// [`SwitchError::Setup`] for an unreadable marker or database, [`SwitchError::Disagree`] for
/// a marker the units contradict, and [`SwitchError::Failed`] for a step that failed, saying
/// what state the hub was left in.
pub fn switch(
    conn: &mut SqliteConnection,
    host: &impl Host,
    to: Engine,
    patience: Patience,
    say: &dyn Fn(&str),
) -> Result<Switched, SwitchError> {
    let from = Engine::read(host)?;
    if from == to {
        return already_on(host, to, say);
    }
    let deployment = render::deployment(conn)?;
    let run = Switch {
        host,
        from,
        to,
        from_files: render::server_files(host, &deployment, from)?,
        to_files: render::server_files(host, &deployment, to)?,
        interface: WgInterface::read(host)?,
        local_port: deployment.settings().local_port(),
        patience,
        say,
    };
    let steps = steps(from, to);
    let total = steps.len();
    for (index, Planned { phase, step }) in steps.into_iter().enumerate() {
        say(&format!("[{}/{total}] {step}", index + 1));
        if let Err(source) = run.run(step) {
            let left = match phase {
                Phase::Preflight => Left::Untouched(from),
                Phase::Install | Phase::Cutover => run.restore(phase),
                Phase::Retire => Left::Switched(to),
            };
            return Err(SwitchError::Failed {
                step,
                source: Box::new(source),
                left,
            });
        }
    }
    say(&format!(
        "the hub runs the {to} engine; the way back is: groupn-server switch --to {from}"
    ));
    Ok(Switched::Done { from, to })
}

fn already_on(
    host: &impl Host,
    engine: Engine,
    say: &dyn Fn(&str),
) -> Result<Switched, SwitchError> {
    for (unit, should_be_active) in [(engine.unit(), true), (engine.other().unit(), false)] {
        if host.unit_active(unit).map_err(Error::from)? != should_be_active {
            return Err(SwitchError::Disagree {
                marker: engine,
                unit,
                state: if should_be_active {
                    "not active"
                } else {
                    "active"
                },
            });
        }
    }
    say(&format!(
        "already on the {engine} engine: the marker says {engine}, {} is active and {} is not; \
         nothing to do",
        engine.unit(),
        engine.other().unit()
    ));
    Ok(Switched::AlreadyOn(engine))
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        net::{Ipv4Addr, SocketAddrV4},
        time::Duration,
    };

    use shared::{DeviceKind, HostNumber, Peer, method::REALITY_PORT};

    use super::*;
    use crate::{
        engine::{SING_BOX_BINARY, WGFRAME_BINARY},
        host::{
            HUB_UNIT, SING_BOX_UNIT, UnitState, WGFRAME_UNIT,
            fake::{Call, FakeHost},
        },
        peers,
        testing::{CASES, NOW, TestDb, case_file, hub_engine_host, imported, test_db},
    };

    /// Where the golden units run the hub binary from.
    const HUB_BINARY: &str = MANUAL;
    const PATIENCE: Patience = Patience {
        tries: 3,
        interval: Duration::ZERO,
    };
    const HUB_JSON: &str = "/etc/groupn/hub.json";
    const SING_BOX_JSON: &str = "/etc/groupn/sing-box.json";
    const HUB_SERVICE: &str = "/etc/systemd/system/groupn-hub.service";
    const FIREWALL: &str = "/etc/systemd/system/cdn-firewall.service";

    fn port() -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, REALITY_PORT)
    }

    fn write(path: &str) -> Call {
        Call::Write(path.into())
    }

    fn unit(action: UnitAction, unit: &str) -> Call {
        Call::unit(action, unit)
    }

    fn check_hub(binary: &str) -> Call {
        Call::CheckHubConfig(binary.to_owned())
    }

    fn has_cdn(case: &str) -> bool {
        case != "base"
    }

    /// Both engines' binaries installed.
    fn installed(host: FakeHost) -> FakeHost {
        host.with_file(HUB_BINARY, "")
            .with_file(SING_BOX_BINARY, "")
            .with_file(WGFRAME_BINARY, "")
    }

    /// A hub running sing-box and wgframe as gen.py installs them, with no marker.
    fn sing_box_engine(case: &str) -> (TestDb, FakeHost) {
        let (db, host) = imported(case);
        let host = installed(host)
            .with_active_unit(SING_BOX_UNIT)
            .with_active_unit(WGFRAME_UNIT)
            .with_listener(port(), SING_BOX_UNIT)
            .with_listener(port(), HUB_UNIT);
        (db, host)
    }

    /// A hub that switched to the hub server, with gen.py's files and the old units left.
    fn hub_engine(case: &str) -> (TestDb, FakeHost) {
        let (mut db, _) = imported(case);
        let host = installed(hub_engine_host(case, &mut db.conn))
            .with_active_unit(HUB_UNIT)
            .with_listener(port(), SING_BOX_UNIT)
            .with_listener(port(), HUB_UNIT);
        (db, host)
    }

    fn run(
        db: &mut TestDb,
        host: &FakeHost,
        to: Engine,
    ) -> (Result<Switched, SwitchError>, Vec<String>) {
        run_for(db, host, to, PATIENCE)
    }

    fn run_for(
        db: &mut TestDb,
        host: &FakeHost,
        to: Engine,
        patience: Patience,
    ) -> (Result<Switched, SwitchError>, Vec<String>) {
        let lines = RefCell::new(Vec::new());
        let result = switch(&mut db.conn, host, to, patience, &|line| {
            lines.borrow_mut().push(line.to_owned());
        });
        (result, lines.into_inner())
    }

    fn failed(result: Result<Switched, SwitchError>) -> (Step, StepError, Left) {
        match result {
            Err(SwitchError::Failed { step, source, left }) => (step, *source, left),
            other => panic!("expected a failed step, got {other:?}"),
        }
    }

    fn add_lab_peer(db: &mut TestDb, host: &FakeHost) {
        let peer = Peer::new(
            "lab-09".parse().unwrap(),
            DeviceKind::Node,
            HostNumber::new(30).unwrap(),
            Vec::new(),
        )
        .unwrap();
        peers::add_peer(&mut db.conn, host, peer, NOW).unwrap();
        host.take_calls();
    }

    #[test]
    fn test_switch_to_hub_runs_the_steps_in_order_and_writes_the_marker_last() {
        for case in CASES {
            let (mut db, host) = sing_box_engine(case);
            let (result, lines) = run(&mut db, &host, Engine::Hub);
            assert_eq!(
                result.unwrap(),
                Switched::Done {
                    from: Engine::SingBox,
                    to: Engine::Hub
                },
                "{case}"
            );
            let mut expected = vec![write(HUB_JSON), check_hub(HUB_BINARY)];
            if has_cdn(case) {
                expected.push(write(FIREWALL));
            }
            expected.extend([
                write(HUB_SERVICE),
                Call::DaemonReload,
                unit(UnitAction::Stop, SING_BOX_UNIT),
                unit(UnitAction::Enable, HUB_UNIT),
                unit(UnitAction::Start, HUB_UNIT),
                write(ENGINE_MARKER),
                unit(UnitAction::Stop, WGFRAME_UNIT),
                unit(UnitAction::Disable, WGFRAME_UNIT),
                unit(UnitAction::Disable, SING_BOX_UNIT),
            ]);
            assert_eq!(host.take_calls(), expected, "{case}");

            assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"), "{case}");
            assert!(host.is_active(HUB_UNIT), "{case}");
            assert!(!host.is_active(SING_BOX_UNIT), "{case}");
            assert!(!host.is_active(WGFRAME_UNIT), "{case}");
            for kept in [SING_BOX_JSON, "/etc/systemd/system/sing-box.service"] {
                assert!(host.file(kept).is_some(), "{case}: {kept}");
            }
            render::check_installed(&mut db.conn, &host).unwrap();

            assert_eq!(lines.len(), 13 + 1 + expected_writes(&expected), "{case}");
            assert_eq!(
                lines[0],
                "[1/13] check that /usr/bin/groupn-hub or /usr/local/bin/groupn-hub exists",
                "{case}"
            );
            assert!(
                lines.contains(&"[13/13] systemctl disable sing-box.service".to_owned()),
                "{case}"
            );
            assert!(
                lines.contains(&"  wrote /etc/groupn/hub.json".to_owned()),
                "{case}"
            );
            assert!(
                lines.last().unwrap().contains("switch --to sing-box"),
                "{case}"
            );
        }
    }

    /// The files the switch wrote, other than the marker, which it prints no line for.
    fn expected_writes(calls: &[Call]) -> usize {
        calls
            .iter()
            .filter(|call| matches!(call, Call::Write(path) if path != Path::new(ENGINE_MARKER)))
            .count()
    }

    #[test]
    fn test_switch_to_hub_with_the_cdn_on_orders_the_firewall_before_the_hub() {
        let (mut db, host) = sing_box_engine("cdn-edge-subnets");
        run(&mut db, &host, Engine::Hub).0.unwrap();
        let unit = host.file(FIREWALL).unwrap();
        assert!(unit.contains("Before=groupn-hub.service\n"));
        assert!(!unit.contains("sing-box"));
    }

    #[test]
    fn test_switch_to_hub_with_the_cdn_off_installs_no_firewall_unit() {
        let (mut db, host) = sing_box_engine("base");
        run(&mut db, &host, Engine::Hub).0.unwrap();
        assert!(host.file(FIREWALL).is_none());
    }

    #[test]
    fn test_switch_to_hub_refuses_a_missing_binary_before_changing_anything() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.without_file(HUB_BINARY);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let (step, source, left) = failed(result);
        assert_eq!(step, Step::HubBinaryExists);
        assert!(matches!(source, StepError::MissingHubBinary));
        let message = source.to_string();
        assert!(
            message.contains("/usr/bin/groupn-hub")
                && message.contains("/usr/local/bin/groupn-hub"),
            "{message}"
        );
        assert_eq!(left, Left::Untouched(Engine::SingBox));
        assert_eq!(host.take_calls(), []);
        assert_eq!(host.file(ENGINE_MARKER), None);
        assert!(host.is_active(SING_BOX_UNIT));
    }

    #[test]
    fn test_switch_to_hub_runs_and_renders_the_binary_that_is_installed() {
        for (binary, unit_binary) in [(PACKAGED, PACKAGED), (MANUAL, MANUAL)] {
            let (mut db, host) = sing_box_engine("base");
            let host = host.without_file(MANUAL).with_file(binary, "");
            run(&mut db, &host, Engine::Hub).0.unwrap();
            assert!(host.take_calls().contains(&check_hub(binary)), "{binary}");
            let installed = host.file(HUB_SERVICE).unwrap();
            assert!(
                installed.contains(&format!("ExecStart={unit_binary} run --config ")),
                "{binary}"
            );
            render::check_installed(&mut db.conn, &host).unwrap();
        }
    }

    #[test]
    fn test_switch_to_hub_with_both_binaries_prefers_the_packaged_one() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.with_file(PACKAGED, "");
        run(&mut db, &host, Engine::Hub).0.unwrap();
        assert!(host.take_calls().contains(&check_hub(PACKAGED)));
        assert!(
            host.file(HUB_SERVICE)
                .unwrap()
                .contains("ExecStart=/usr/bin/groupn-hub run")
        );
    }

    #[test]
    fn test_switch_to_hub_with_both_binaries_keeps_the_path_the_installed_unit_names() {
        let (mut db, host) = hub_engine("base");
        let host = host.with_file(PACKAGED, "");
        assert!(
            host.file(HUB_SERVICE)
                .unwrap()
                .contains("ExecStart=/usr/local/bin/groupn-hub")
        );
        run(&mut db, &host, Engine::SingBox).0.unwrap();
        host.take_calls();
        run(&mut db, &host, Engine::Hub).0.unwrap();
        let calls = host.take_calls();
        assert!(calls.contains(&check_hub(MANUAL)));
        assert!(!calls.contains(&write(HUB_SERVICE)));
        assert!(
            host.file(HUB_SERVICE)
                .unwrap()
                .contains("ExecStart=/usr/local/bin/groupn-hub")
        );
        render::check_installed(&mut db.conn, &host).unwrap();
    }

    #[test]
    fn test_switch_to_hub_refuses_a_config_that_fails_the_check_before_stopping_anything() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.failing_hub_check("parsing hub.json: unknown field");
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(message.contains("unknown field"), "{message}");
        assert!(message.contains("nothing was stopped"), "{message}");
        let (step, _, left) = failed(result);
        assert_eq!(step, Step::CheckHubConfig);
        assert_eq!(left, Left::Untouched(Engine::SingBox));
        assert_eq!(host.take_calls(), [write(HUB_JSON), check_hub(HUB_BINARY)]);
        assert_eq!(host.file(ENGINE_MARKER), None);
        assert_eq!(host.file(HUB_SERVICE), None);
        assert!(host.is_active(SING_BOX_UNIT) && host.is_active(WGFRAME_UNIT));
    }

    #[test]
    fn test_switch_with_an_unreadable_marker_or_database_changes_nothing() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.with_file(ENGINE_MARKER, "both\n");
        let (result, lines) = run(&mut db, &host, Engine::Hub);
        assert!(matches!(
            result,
            Err(SwitchError::Setup(Error::EngineMarker { .. }))
        ));
        assert_eq!((host.take_calls(), lines), (vec![], vec![]));

        let mut empty = test_db();
        let host = installed(FakeHost::default());
        let (result, _) = run(&mut empty, &host, Engine::Hub);
        assert!(matches!(
            result,
            Err(SwitchError::Setup(Error::NotImported))
        ));
        assert_eq!(host.take_calls(), []);
    }

    #[test]
    fn test_switch_to_hub_that_will_not_start_restores_sing_box_and_the_marker() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.failing_unit(UnitAction::Start, HUB_UNIT);
        let (result, lines) = run(&mut db, &host, Engine::Hub);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(
            message.contains("systemctl start groupn-hub.service"),
            "{message}"
        );
        assert!(message.contains("running again"), "{message}");
        let (step, _, left) = failed(result);
        assert_eq!(step, Step::Unit(UnitAction::Start, HUB_UNIT));
        assert_eq!(left, Left::Restored(Engine::SingBox));
        assert_eq!(
            host.take_calls(),
            [
                write(HUB_JSON),
                check_hub(HUB_BINARY),
                write(HUB_SERVICE),
                Call::DaemonReload,
                unit(UnitAction::Stop, SING_BOX_UNIT),
                unit(UnitAction::Enable, HUB_UNIT),
                unit(UnitAction::Stop, HUB_UNIT),
                unit(UnitAction::Disable, HUB_UNIT),
                Call::DaemonReload,
                unit(UnitAction::Start, WGFRAME_UNIT),
                unit(UnitAction::Start, SING_BOX_UNIT),
            ]
        );
        assert_eq!(host.file(ENGINE_MARKER), None);
        assert!(host.is_active(SING_BOX_UNIT) && host.is_active(WGFRAME_UNIT));
        assert!(!host.is_active(HUB_UNIT));
        assert!(lines.contains(&"restoring the sing-box engine".to_owned()));
    }

    #[test]
    fn test_switch_to_hub_that_fails_restores_the_gen_py_firewall_unit() {
        let (mut db, host) = sing_box_engine("cdn-edge-subnets");
        let host = host.failing_unit(UnitAction::Start, HUB_UNIT);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        assert_eq!(failed(result).2, Left::Restored(Engine::SingBox));
        let calls = host.take_calls();
        assert_eq!(
            calls
                .iter()
                .filter(|call| **call == write(FIREWALL))
                .count(),
            2
        );
        assert_eq!(
            host.file(FIREWALL).unwrap(),
            case_file("cdn-edge-subnets", "server/cdn-firewall.service")
        );
        render::check_installed(&mut db.conn, &host).unwrap();
    }

    #[test]
    fn test_switch_to_hub_whose_port_never_answers_restores_sing_box() {
        let (mut db, host) = imported("base");
        let host = installed(host)
            .with_active_unit(SING_BOX_UNIT)
            .with_active_unit(WGFRAME_UNIT)
            .with_listener(port(), SING_BOX_UNIT);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(message.contains("127.0.0.1:443"), "{message}");
        let (step, source, left) = failed(result);
        assert_eq!(step, Step::WaitReady(Engine::Hub));
        assert!(matches!(source, StepError::NotReady { .. }));
        assert_eq!(left, Left::Restored(Engine::SingBox));
        assert_eq!(host.file(ENGINE_MARKER), None);
        assert!(host.is_active(SING_BOX_UNIT) && !host.is_active(HUB_UNIT));
    }

    #[test]
    fn test_switch_to_hub_whose_unit_never_becomes_active_restores_sing_box() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.inert_unit(HUB_UNIT);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(
            message.contains("groupn-hub.service is not active"),
            "{message}"
        );
        assert_eq!(failed(result).2, Left::Restored(Engine::SingBox));
        assert_eq!(host.state_reads(HUB_UNIT), 3);
        assert_eq!(host.file(ENGINE_MARKER), None);
        assert!(host.is_active(SING_BOX_UNIT));
    }

    #[test]
    fn test_switch_to_hub_whose_unit_crashes_after_start_restores_at_once() {
        let patient = Patience::ready();
        let patient = Patience {
            interval: Duration::ZERO,
            ..patient
        };
        assert!(patient.tries > 3);
        for state in [UnitState::Failed, UnitState::Activating] {
            let (mut db, host) = sing_box_engine("base");
            let host = host.with_unit_states(HUB_UNIT, &[state]);
            let (result, _) = run_for(&mut db, &host, Engine::Hub, patient);
            let message = result.as_ref().unwrap_err().to_string();
            assert!(
                message.contains(&format!("groupn-hub.service is {state}")),
                "{message}"
            );
            let (step, source, left) = failed(result);
            assert_eq!(step, Step::WaitReady(Engine::Hub));
            assert!(matches!(source, StepError::NotReady { .. }));
            assert_eq!(left, Left::Restored(Engine::SingBox), "{state}");
            assert_eq!(host.state_reads(HUB_UNIT), 1, "{state}");
            assert_eq!(host.file(ENGINE_MARKER), None);
            assert!(host.is_active(SING_BOX_UNIT) && host.is_active(WGFRAME_UNIT));
        }
    }

    #[test]
    fn test_switch_back_whose_unit_crashes_after_start_restores_the_hub_at_once() {
        let (mut db, host) = hub_engine("base");
        let host = host.with_unit_states(SING_BOX_UNIT, &[UnitState::Failed]);
        let (result, _) = run(&mut db, &host, Engine::SingBox);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(message.contains("sing-box.service is failed"), "{message}");
        assert_eq!(failed(result).2, Left::Restored(Engine::Hub));
        assert_eq!(host.state_reads(SING_BOX_UNIT), 1);
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
    }

    #[test]
    fn test_switch_to_hub_polls_an_inactive_unit_until_it_is_active() {
        let patient = Patience {
            tries: 20,
            interval: Duration::ZERO,
        };
        let (mut db, host) = sing_box_engine("base");
        let host = host.with_unit_states(
            HUB_UNIT,
            &[UnitState::Inactive, UnitState::Inactive, UnitState::Active],
        );
        let (result, _) = run_for(&mut db, &host, Engine::Hub, patient);
        assert_eq!(
            result.unwrap(),
            Switched::Done {
                from: Engine::SingBox,
                to: Engine::Hub
            }
        );
        assert_eq!(host.state_reads(HUB_UNIT), 3);
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
    }

    #[test]
    fn test_switch_that_cannot_restore_says_the_hub_may_run_no_engine() {
        let (mut db, host) = sing_box_engine("base");
        let host = host
            .failing_unit(UnitAction::Start, HUB_UNIT)
            .failing_unit(UnitAction::Start, SING_BOX_UNIT);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let message = result.as_ref().unwrap_err().to_string();
        assert!(
            message.contains("start sing-box.service by hand"),
            "{message}"
        );
        assert!(matches!(failed(result).2, Left::NotRestored { .. }));
        assert_eq!(host.file(ENGINE_MARKER), None);
    }

    #[test]
    fn test_switch_to_hub_that_cannot_retire_the_old_units_keeps_the_new_engine() {
        let (mut db, host) = sing_box_engine("base");
        let host = host.failing_unit(UnitAction::Disable, SING_BOX_UNIT);
        let (result, _) = run(&mut db, &host, Engine::Hub);
        let (step, _, left) = failed(result);
        assert_eq!(step, Step::Unit(UnitAction::Disable, SING_BOX_UNIT));
        assert_eq!(left, Left::Switched(Engine::Hub));
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
        assert!(host.is_active(HUB_UNIT) && !host.is_active(SING_BOX_UNIT));
    }

    #[test]
    fn test_switch_back_renders_the_peers_added_during_the_hub_period() {
        for case in ["base", "cdn-edge-subnets"] {
            let (mut db, host) = hub_engine(case);
            add_lab_peer(&mut db, &host);
            assert!(!host.file(SING_BOX_JSON).unwrap().contains("lab-09"));
            assert!(host.file(HUB_JSON).unwrap().contains("lab-09"));

            let (result, _) = run(&mut db, &host, Engine::SingBox);
            assert_eq!(
                result.unwrap(),
                Switched::Done {
                    from: Engine::Hub,
                    to: Engine::SingBox
                },
                "{case}"
            );
            let mut expected = vec![write(SING_BOX_JSON)];
            if has_cdn(case) {
                expected.push(write(FIREWALL));
            }
            expected.extend([
                Call::DaemonReload,
                unit(UnitAction::Stop, HUB_UNIT),
                unit(UnitAction::Enable, WGFRAME_UNIT),
                unit(UnitAction::Start, WGFRAME_UNIT),
                unit(UnitAction::Enable, SING_BOX_UNIT),
                unit(UnitAction::Start, SING_BOX_UNIT),
                write(ENGINE_MARKER),
                unit(UnitAction::Disable, HUB_UNIT),
            ]);
            assert_eq!(host.take_calls(), expected, "{case}");

            assert!(
                host.file(SING_BOX_JSON).unwrap().contains("lab-09"),
                "{case}"
            );
            assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("sing-box\n"));
            assert!(host.is_active(SING_BOX_UNIT) && host.is_active(WGFRAME_UNIT));
            assert!(!host.is_active(HUB_UNIT));
            render::check_installed(&mut db.conn, &host).unwrap();
            if has_cdn(case) {
                assert_eq!(
                    host.file(FIREWALL).unwrap(),
                    case_file(case, "server/cdn-firewall.service")
                );
            }
        }
    }

    #[test]
    fn test_switch_back_that_fails_restores_the_hub_server_and_its_firewall_unit() {
        let (mut db, host) = hub_engine("cdn-edge-subnets");
        let host = host.failing_unit(UnitAction::Start, SING_BOX_UNIT);
        let (result, _) = run(&mut db, &host, Engine::SingBox);
        assert_eq!(failed(result).2, Left::Restored(Engine::Hub));
        assert_eq!(
            host.take_calls(),
            [
                write(FIREWALL),
                Call::DaemonReload,
                unit(UnitAction::Stop, HUB_UNIT),
                unit(UnitAction::Enable, WGFRAME_UNIT),
                unit(UnitAction::Start, WGFRAME_UNIT),
                unit(UnitAction::Enable, SING_BOX_UNIT),
                unit(UnitAction::Stop, SING_BOX_UNIT),
                unit(UnitAction::Disable, SING_BOX_UNIT),
                unit(UnitAction::Stop, WGFRAME_UNIT),
                unit(UnitAction::Disable, WGFRAME_UNIT),
                write(FIREWALL),
                Call::DaemonReload,
                unit(UnitAction::Start, HUB_UNIT),
            ]
        );
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
        assert!(
            host.file(FIREWALL)
                .unwrap()
                .contains("Before=groupn-hub.service")
        );
        assert!(host.is_active(HUB_UNIT) && !host.is_active(SING_BOX_UNIT));
        assert!(!host.is_active(WGFRAME_UNIT));
        render::check_installed(&mut db.conn, &host).unwrap();
    }

    #[test]
    fn test_switch_to_the_running_engine_changes_nothing_and_says_so() {
        let (mut db, host) = hub_engine("base");
        let (result, lines) = run(&mut db, &host, Engine::Hub);
        assert_eq!(result.unwrap(), Switched::AlreadyOn(Engine::Hub));
        assert_eq!(host.take_calls(), []);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("already on the hub engine"),
            "{}",
            lines[0]
        );

        let (mut db, host) = sing_box_engine("base");
        let (result, _) = run(&mut db, &host, Engine::SingBox);
        assert_eq!(result.unwrap(), Switched::AlreadyOn(Engine::SingBox));
        assert_eq!(host.take_calls(), []);
    }

    #[test]
    fn test_switch_to_the_marked_engine_with_contradicting_units_reports_it() {
        let (mut db, _) = imported("base");
        let stopped = installed(hub_engine_host("base", &mut db.conn));
        let (result, _) = run(&mut db, &stopped, Engine::Hub);
        assert!(matches!(
            result,
            Err(SwitchError::Disagree {
                marker: Engine::Hub,
                unit: HUB_UNIT,
                state: "not active"
            })
        ));

        let both = stopped
            .with_active_unit(HUB_UNIT)
            .with_active_unit(SING_BOX_UNIT);
        let (result, _) = run(&mut db, &both, Engine::Hub);
        assert!(matches!(
            result,
            Err(SwitchError::Disagree {
                unit: SING_BOX_UNIT,
                state: "active",
                ..
            })
        ));
        assert_eq!(both.take_calls(), []);
    }

    #[test]
    fn test_plan_lists_the_numbered_steps_and_changes_nothing() {
        let to_hub = plan(Engine::SingBox, Engine::Hub);
        assert!(to_hub[0].starts_with("switch from sing-box to hub"));
        for line in [
            "  1. check that /usr/bin/groupn-hub or /usr/local/bin/groupn-hub exists",
            "  3. run the hub binary found above with: check --config /etc/groupn/hub.json",
            "  6. systemctl stop sing-box.service",
            "  10. write /etc/groupn/engine as hub",
            "  13. systemctl disable sing-box.service",
        ] {
            assert!(to_hub.iter().any(|l| l == line), "{line}");
        }
        assert!(to_hub.last().unwrap().contains("marker stays sing-box"));
        assert_eq!(steps(Engine::SingBox, Engine::Hub).len(), 13);

        let to_sing_box = plan(Engine::Hub, Engine::SingBox);
        assert!(
            to_sing_box
                .iter()
                .any(|l| l == "  1. check that /usr/local/bin/wgframe exists")
        );
        assert!(
            to_sing_box
                .iter()
                .any(|l| l.contains("write /etc/groupn/engine as sing-box"))
        );
        assert!(!to_sing_box.iter().any(|l| l.contains("groupn-hub check")));
        assert_eq!(steps(Engine::Hub, Engine::SingBox).len(), 13);

        assert_eq!(plan(Engine::Hub, Engine::Hub).len(), 1);
    }

    #[test]
    fn test_marker_is_the_last_step_before_retiring_the_old_engine() {
        for (from, to) in [
            (Engine::SingBox, Engine::Hub),
            (Engine::Hub, Engine::SingBox),
        ] {
            let planned = steps(from, to);
            let marker = planned
                .iter()
                .position(|planned| planned.step == Step::WriteMarker(to))
                .unwrap();
            assert!(planned[..marker].iter().all(|p| p.phase != Phase::Retire));
            assert!(
                planned[marker + 1..]
                    .iter()
                    .all(|p| p.phase == Phase::Retire)
            );
            assert!(
                planned[..marker]
                    .iter()
                    .all(|p| !matches!(p.step, Step::WriteMarker(_)))
            );
        }
    }
}
