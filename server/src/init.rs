//! `groupn-server init`: sets up a new hub from the release package, without gen.py, and starts
//! it.
//!
//! Everything that can be refused is checked before anything is written: the options first
//! ([`Options`], pure), then the preconditions that only read the hub, which `--plan` runs too
//! ([`plan`]). The steps are data ([`steps`]), so the plan, the numbered lines and the failure
//! report come from one list. A fresh hub has nothing to protect, so a failed step is not rolled
//! back; init stops the units it started, and the error names the step, what exists now and what
//! to remove to run init again.

use std::{
    fmt,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    str::FromStr,
};

use diesel::{Connection, QueryDsl, RunQueryDsl, SqliteConnection};
use overlay_core::{FileMode, HUB_CONF, HUB_UNIT as HUB_UNIT_OUT, ensure_keys};
use shared::{
    DeviceKind, DomainName, HostNumber, Overlay, Peer, PeerName, PhoneApp, ServerSettings,
    Timestamp, ValidationError, api::SERVER_PORT, hub::HUB_CONFIG_PATH, method::FRAME_PORT,
};

use crate::{
    admin,
    apply::write_if_changed,
    bundle::{self, Bundle},
    db::{
        self, DbError,
        repo::{self, PeerKeys},
        schema::server_secrets,
    },
    engine::{ENGINE_MARKER, Engine},
    error::Error,
    forwarding,
    host::{COMPANION_UNIT, DirMode, HUB_UNIT, Host, HostError, UnitAction},
    hub_binary::{self, MANUAL, PACKAGED},
    link::{INTERFACE_MARKER, WgInterface},
    pool,
    render::{self, WG_CONF},
    wait::{Patience, READY_SECONDS, WaitError, wait_ready},
};

/// The lowest MTU accepted: IPv6's minimum, which WireGuard needs.
const MIN_MTU: u16 = 1280;

/// A node's WireGuard MTU over wgframe unless init is told otherwise (gen.py's `NODE_MTU`).
pub const DEFAULT_NODE_MTU: u16 = 60000;

/// A phone's WireGuard MTU unless init is told otherwise (gen.py's `APP_MTU`).
pub const DEFAULT_APP_MTU: u16 = 9000;

/// Where the package ships the companion's unit, or an administrator (or `setup`, from a
/// release tarball) put it.
pub const COMPANION_UNIT_PATHS: [&str; 2] = [
    "/usr/lib/systemd/system/groupn-server.service",
    "/etc/systemd/system/groupn-server.service",
];

/// The TCP ports the hub uses on the host for itself, which REALITY cannot take.
const RESERVED_TCP_PORTS: [u16; 2] = [FRAME_PORT, SERVER_PORT];

/// The units init enables and starts, in this order: the interface's wg-quick unit, the hub
/// server and the companion.
fn start_order(interface: &WgInterface) -> [String; 3] {
    [
        interface.quick_unit(),
        HUB_UNIT.to_owned(),
        COMPANION_UNIT.to_owned(),
    ]
}

/// The unit whose running means firewalld is enforcing.
const FIREWALLD_UNIT: &str = "firewalld.service";

/// Where ufw records whether it is enabled; its unit runs on Ubuntu even when it is not.
const UFW_CONF: &str = "/etc/ufw/ufw.conf";

/// A firewall init warns about, because TCP 443 may be closed. Init changes none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firewall {
    Firewalld,
    Ufw,
}

impl Firewall {
    fn warning(self) -> &'static str {
        match self {
            Self::Firewalld => {
                "warning: firewalld is active; TCP 443 must be open for devices to reach the hub \
                 (init changes no firewall): firewall-cmd --permanent --add-port=443/tcp && \
                 firewall-cmd --reload"
            }
            Self::Ufw => {
                "warning: ufw is enabled (ENABLED=yes in /etc/ufw/ufw.conf); TCP 443 must be \
                 open for devices to reach the hub (init changes no firewall): ufw allow 443/tcp"
            }
        }
    }
}

/// The firewalls that are on: firewalld when its unit is active, ufw when `ufw.conf` says
/// `ENABLED=yes` (the last such line counts; case and `#` comments are ignored).
fn active_firewalls(host: &impl Host) -> Vec<Firewall> {
    let mut active = Vec::new();
    if host.unit_active(FIREWALLD_UNIT).unwrap_or(false) {
        active.push(Firewall::Firewalld);
    }
    if ufw_enabled(host) {
        active.push(Firewall::Ufw);
    }
    active
}

fn ufw_enabled(host: &impl Host) -> bool {
    let Ok(Some(contents)) = host.read_file(Path::new(UFW_CONF)) else {
        return false;
    };
    String::from_utf8_lossy(&contents)
        .lines()
        .filter_map(|line| line.split('#').next()?.split_once('='))
        .rfind(|(key, _)| key.trim().eq_ignore_ascii_case("ENABLED"))
        .is_some_and(|(_, value)| value.trim().trim_matches('"').eq_ignore_ascii_case("yes"))
}

/// The directory of the WireGuard config, which only root may enter.
pub(crate) const WG_DIR: &str = "/etc/wireguard";

/// One `--peer NAME:node|app|phone:HOST`: `app` is a sing-box phone, `phone` a phone running
/// GrouPN. Releases before 0.3.6 called that `android`, which is still taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSpec {
    pub name: PeerName,
    pub kind: DeviceKind,
    pub phone_app: PhoneApp,
    pub host: HostNumber,
}

/// Why a `--peer` value was refused.
#[derive(Debug, thiserror::Error)]
pub enum PeerSpecError {
    #[error("{0:?} is not NAME:node|app|phone:HOST, such as lab-01:node:2")]
    Shape(String),
    #[error(transparent)]
    Name(ValidationError),
    #[error("the kind in {0:?} must be node, app or phone")]
    Kind(String),
    #[error("the host in {text:?}: {reason}")]
    Host { text: String, reason: String },
}

impl FromStr for PeerSpec {
    type Err = PeerSpecError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let shape = || PeerSpecError::Shape(text.to_owned());
        let mut parts = text.split(':');
        let (Some(name), Some(kind), Some(host), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(shape());
        };
        let (kind, phone_app) = match kind {
            "node" => (DeviceKind::Node, PhoneApp::SingBox),
            "app" => (DeviceKind::App, PhoneApp::SingBox),
            "phone" | "android" => (DeviceKind::App, PhoneApp::Groupn),
            _ => return Err(PeerSpecError::Kind(text.to_owned())),
        };
        let host_error = |reason: String| PeerSpecError::Host {
            text: host.to_owned(),
            reason,
        };
        let number: u8 = host
            .parse()
            .map_err(|_| host_error("not a number from 2 to 254".to_owned()))?;
        Ok(Self {
            name: name.parse().map_err(PeerSpecError::Name)?,
            kind,
            phone_app,
            host: HostNumber::new(number)
                .map_err(|error| host_error(format!("{error}; the hub itself is .1")))?,
        })
    }
}

/// What `init` is asked to set up.
#[derive(Debug, Clone)]
pub struct Options {
    /// The hub's public IPv4 address, which every device dials.
    pub address: Ipv4Addr,
    /// The real TLS site REALITY borrows.
    pub sni: DomainName,
    pub node_mtu: u16,
    pub app_mtu: u16,
    pub peers: Vec<PeerSpec>,
    /// The OpenSSH public key lines of the admin keys, as the files hold them.
    pub admin_keys: Vec<String>,
    /// The directory the bundles go into, which must not exist.
    pub bundles: PathBuf,
    /// Enables and starts the units after setting up.
    pub start: bool,
    /// The hub's own overlay network; [`Overlay::DEFAULT`] as every 0.2.x hub.
    pub overlay: Overlay,
    /// The hub's WireGuard interface; `wg0` as every 0.2.x hub.
    pub interface: WgInterface,
    /// The public TCP port devices dial; 443 unless the host has it taken.
    pub reality_port: u16,
    /// Where the hub listens instead of the public port, a loopback address behind a front
    /// such as nginx (v0.3 M1.3).
    pub hub_listen: Option<SocketAddrV4>,
}

/// What [`Options::check`] accepted.
struct Checked {
    settings: ServerSettings,
    peers: Vec<Peer>,
}

impl Options {
    /// The port the hub answers on at `127.0.0.1`.
    fn local_port(&self) -> u16 {
        self.hub_listen
            .map_or(self.reality_port, |listen| listen.port())
    }

    fn check(&self) -> Result<Checked, InitError> {
        if self.peers.is_empty() {
            return Err(InitError::NoPeer);
        }
        let public = !(self.address.is_unspecified()
            || self.address.is_loopback()
            || self.address.is_multicast()
            || self.address.is_broadcast()
            || self.overlay.contains(self.address));
        if !public {
            return Err(InitError::Address(self.address));
        }
        if self.reality_port == 0 || RESERVED_TCP_PORTS.contains(&self.reality_port) {
            return Err(InitError::Port(self.reality_port));
        }
        if let Some(listen) = self.hub_listen
            && (!listen.ip().is_loopback()
                || listen.port() == 0
                || RESERVED_TCP_PORTS.contains(&listen.port()))
        {
            return Err(InitError::Listen(listen));
        }
        for (option, mtu) in [("node-mtu", self.node_mtu), ("app-mtu", self.app_mtu)] {
            if mtu < MIN_MTU {
                return Err(InitError::Mtu { option, mtu });
            }
        }
        let peers = self.peers()?;
        self.check_admin_keys()?;
        Ok(Checked {
            settings: ServerSettings {
                server_address: self.address,
                reality_sni: self.sni.clone(),
                node_mtu: self.node_mtu,
                app_mtu: self.app_mtu,
                cdn: None,
                overlay: self.overlay,
                reality_port: self.reality_port,
                hub_listen: self.hub_listen,
            },
            peers,
        })
    }

    fn peers(&self) -> Result<Vec<Peer>, InitError> {
        let mut peers: Vec<Peer> = Vec::new();
        for spec in &self.peers {
            let refused = |reason: String| InitError::Peer {
                peer: spec.name.clone(),
                reason,
            };
            if peers.iter().any(|earlier| earlier.name() == &spec.name) {
                return Err(InitError::DuplicatePeer(spec.name.clone()));
            }
            pool::check_host_free(&peers, spec.host, None)
                .map_err(|refusal| refused(refusal.to_string()))?;
            let peer = Peer::new(spec.name.clone(), spec.kind, spec.host, Vec::new())
                .map_err(|error| refused(error.to_string()))?
                .with_phone_app(spec.phone_app);
            peers.push(peer);
        }
        Ok(peers)
    }

    fn check_admin_keys(&self) -> Result<(), InitError> {
        let mut seen = Vec::new();
        for (index, line) in self.admin_keys.iter().enumerate() {
            let number = index + 1;
            let (key, _) = admin::read_admin_key(line).map_err(|error| InitError::AdminKey {
                number,
                reason: error.to_string(),
            })?;
            if let Some(first) = seen.iter().position(|seen| *seen == key.fingerprint) {
                return Err(InitError::AdminKey {
                    number,
                    reason: format!("it is the same key as admin key {}", first + 1),
                });
            }
            seen.push(key.fingerprint);
        }
        Ok(())
    }
}

/// One thing init does to the hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Makes the database's folder if needed, creates the file and runs the migrations.
    CreateDatabase(PathBuf),
    /// Stores the hub's new keys, the settings and the peers with their new keys, in one
    /// transaction.
    Store {
        peers: usize,
    },
    /// Renders the hub engine's set from the database and writes this file of it, named by its
    /// path under `out/`, at its installed path for `interface`.
    Write {
        out: &'static str,
        interface: WgInterface,
    },
    /// Runs `groupn-hub check` on the config just written.
    CheckHubConfig,
    /// Records the hub engine in the marker the companion reads.
    WriteMarker,
    /// Records an interface other than `wg0` in its marker.
    WriteInterfaceMarker(WgInterface),
    /// Writes the forwarding `sysctl.d` file and loads it.
    Forwarding,
    /// Writes one peer's bundle into the bundle directory.
    WriteBundle {
        peer: PeerName,
        dir: PathBuf,
    },
    /// Puts the `number`th of `of` admin keys on the list; `line` is its public key.
    AddAdminKey {
        number: usize,
        of: usize,
        line: String,
    },
    DaemonReload,
    Unit(UnitAction, String),
    /// Waits for the hub and the companion to be active and for the hub's port to answer.
    WaitReady {
        port: u16,
    },
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateDatabase(db) => write!(
                f,
                "create the database {} (and its folder if missing) and run its migrations",
                db.display()
            ),
            Self::Store { peers } => write!(
                f,
                "store the hub's new keys, the settings and {peers} peer(s) with new keys, in \
                 one transaction"
            ),
            Self::Write { out, interface } => {
                let installed = render::installed_path(out, interface);
                write!(f, "write {}", installed.as_deref().unwrap_or(out))
            }
            Self::CheckHubConfig => write!(
                f,
                "run the hub binary found above with: check --config {HUB_CONFIG_PATH}"
            ),
            Self::WriteMarker => write!(f, "write {ENGINE_MARKER} as {}", Engine::Hub),
            Self::WriteInterfaceMarker(interface) => {
                write!(f, "write {INTERFACE_MARKER} as {interface}")
            }
            Self::Forwarding => write!(
                f,
                "write {} (net.ipv4.ip_forward = 1) and load it with sysctl -p",
                forwarding::SYSCTL_FILE
            ),
            Self::WriteBundle { peer, dir } => {
                write!(f, "write the bundle of {peer} into {}", dir.display())
            }
            Self::AddAdminKey { number, of, .. } => {
                write!(f, "add admin key {number} of {of} to the database")
            }
            Self::DaemonReload => f.write_str("systemctl daemon-reload"),
            Self::Unit(action, unit) => write!(f, "systemctl {} {unit}", action.verb()),
            Self::WaitReady { port } => write!(
                f,
                "wait up to {READY_SECONDS} s for {HUB_UNIT} and {COMPANION_UNIT} to be active \
                 and for 127.0.0.1:{port} to accept a connection"
            ),
        }
    }
}

/// The steps of an init, in order.
pub fn steps(db: &Path, options: &Options) -> Vec<Step> {
    let write = |out| Step::Write {
        out,
        interface: options.interface.clone(),
    };
    let mut steps = vec![
        Step::CreateDatabase(db.to_owned()),
        Step::Store {
            peers: options.peers.len(),
        },
        write(WG_CONF),
        write(HUB_CONF),
        Step::CheckHubConfig,
        write(HUB_UNIT_OUT),
        Step::WriteMarker,
    ];
    if !options.interface.is_default() {
        steps.push(Step::WriteInterfaceMarker(options.interface.clone()));
    }
    steps.push(Step::Forwarding);
    steps.extend(options.peers.iter().map(|spec| Step::WriteBundle {
        peer: spec.name.clone(),
        dir: options.bundles.clone(),
    }));
    let of = options.admin_keys.len();
    steps.extend(
        options
            .admin_keys
            .iter()
            .enumerate()
            .map(|(index, line)| Step::AddAdminKey {
                number: index + 1,
                of,
                line: line.clone(),
            }),
    );
    steps.push(Step::DaemonReload);
    if options.start {
        for unit in start_order(&options.interface) {
            steps.push(Step::Unit(UnitAction::Enable, unit.clone()));
            steps.push(Step::Unit(UnitAction::Start, unit));
        }
        steps.push(Step::WaitReady {
            port: options.local_port(),
        });
    }
    steps
}

/// What `init --plan` found and prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub lines: Vec<String>,
    /// Whether a real run would be refused now: a check failed. A read that could not be made
    /// does not count.
    pub refused: bool,
}

/// What `init --plan` prints: the checks it ran and what they found, then the numbered steps.
/// It runs the validation of the real run and every check that only reads the hub, and
/// changes nothing; it needs root only where a read does.
///
/// # Errors
/// The refusal a real run would give for an invalid option (no peer, a bad address, MTU, peer
/// or admin key); no plan is made then.
pub fn plan(db: &Path, host: &impl Host, options: &Options) -> Result<Plan, InitError> {
    options.check()?;
    let results = read_checks(db, host, options);
    let mut lines = vec![
        "init a new hub; this is the plan, nothing is changed".to_owned(),
        "checks run now, reading the hub only:".to_owned(),
        "  ok: the options are valid: at least one --peer, the address, the MTUs, the peers and \
         the admin keys"
            .to_owned(),
    ];
    let mut refused = false;
    let mut unknown = false;
    for result in &results {
        lines.push(match &result.outcome {
            Outcome::Passed => format!("  ok: {}", result.wanted),
            Outcome::Conflict(conflict) => {
                refused = true;
                format!("  FAILED: {conflict}")
            }
            Outcome::Unmet(error) => {
                refused = true;
                format!("  FAILED: {error}")
            }
            Outcome::CouldNot(reason) => {
                unknown = true;
                format!("  could not check: {}: {reason}", result.wanted)
            }
        });
    }
    if refused {
        lines.push(
            "a real init would be refused until the failed checks above are fixed".to_owned(),
        );
    }
    if unknown {
        lines.push(
            "a check that could not run is not known to hold, often because its read needs root; \
             the real init checks it again"
                .to_owned(),
        );
    }
    lines.push("steps:".to_owned());
    for (index, step) in steps(db, options).iter().enumerate() {
        lines.push(format!("  {}. {step}", index + 1));
    }
    lines.push(
        "if a step fails nothing is rolled back, since a new hub has nothing to protect; the \
         units init started are stopped and disabled, and the error names the step, what exists \
         now and what to remove to run init again"
            .to_owned(),
    );
    Ok(Plan { lines, refused })
}

/// What a bundle step wrote for one peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenBundle {
    pub peer: PeerName,
    pub kind: DeviceKind,
    pub phone_app: PhoneApp,
    /// One file for a node or a GrouPN phone; the sing-box profiles, in a folder named after
    /// it, for a sing-box phone.
    pub files: Vec<PathBuf>,
}

impl WrittenBundle {
    /// The kind as `--peer` spells it: node, app or phone.
    fn label(&self) -> &'static str {
        match (self.kind, self.phone_app) {
            (DeviceKind::Node, _) => "node",
            (DeviceKind::App, PhoneApp::SingBox) => "app",
            (DeviceKind::App, PhoneApp::Groupn) => "phone",
        }
    }
}

/// What a finished init did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Initialized {
    pub bundles: Vec<WrittenBundle>,
    pub admin_keys: Vec<shared::AdminKeyRef>,
    /// Whether the units were enabled and started.
    pub started: bool,
    /// The firewalls that are on, which init warned about.
    pub firewalls: Vec<Firewall>,
}

/// Why one step failed.
#[derive(Debug, thiserror::Error)]
pub enum StepError {
    #[error(transparent)]
    Server(#[from] Error),
    #[error(transparent)]
    Host(#[from] HostError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("cannot make the keys: {0}")]
    Keys(overlay_core::Error),
    #[error(transparent)]
    Wait(#[from] WaitError),
    #[error("groupn-hub is no longer at {PACKAGED} or {MANUAL}")]
    HubBinaryGone,
    #[error("the database is not open; an earlier step did not run")]
    NoDatabase,
}

/// What a failed init left on the hub.
#[derive(Debug, Default)]
pub struct Left {
    /// Everything init wrote, in order.
    exists: Vec<String>,
    /// What stops a second init until it is removed.
    remove: Vec<String>,
    stopped: Vec<String>,
    not_stopped: Vec<String>,
}

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.exists.is_empty() {
            f.write_str("nothing was written")?;
        } else {
            write!(f, "now exists: {}", self.exists.join(", "))?;
        }
        if !self.stopped.is_empty() {
            write!(f, "; stopped and disabled: {}", self.stopped.join(", "))?;
        }
        if !self.not_stopped.is_empty() {
            write!(
                f,
                "; could not stop ({}): stop them by hand with systemctl",
                self.not_stopped.join("; ")
            )?;
        }
        if !self.remove.is_empty() {
            write!(f, "; to run init again, remove: {}", self.remove.join(", "))?;
        }
        Ok(())
    }
}

/// Why init did not complete.
#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error(
        "at least one --peer NAME:node|app|phone:HOST is required, so that a device can join the \
         overlay: the admin API is reachable only through it, and nothing on the hub adds a \
         peer afterwards"
    )]
    NoPeer,
    #[error("--address {0} cannot be the hub's public address")]
    Address(Ipv4Addr),
    #[error(
        "--port {0} cannot be REALITY's port: it must be 1-65535 and not {FRAME_PORT} or \
         {SERVER_PORT}, which the hub uses itself"
    )]
    Port(u16),
    #[error(
        "--listen {0} cannot be the hub's own address: it must be a loopback address on a port \
         other than 0, {FRAME_PORT} and {SERVER_PORT}"
    )]
    Listen(SocketAddrV4),
    #[error("--{option} {mtu} is below {MIN_MTU}")]
    Mtu { option: &'static str, mtu: u16 },
    #[error("peer {0} is listed twice")]
    DuplicatePeer(PeerName),
    #[error("peer {peer}: {reason}")]
    Peer { peer: PeerName, reason: String },
    #[error("admin key {number}: {reason}")]
    AdminKey { number: usize, reason: String },
    #[error(
        "this is not a new hub: {}. To start over, stop the services and remove those paths (for \
         the database also its -wal and -shm files); to take over a gen.py hub, use \
         `groupn-server import` instead",
        conflict_list(.0)
    )]
    Conflicts(Vec<Conflict>),
    #[error(
        "groupn-hub is installed at neither {PACKAGED} nor {MANUAL}; install the groupn-server \
         package (the .deb or .rpm) first"
    )]
    MissingHubBinary,
    #[error(
        "{COMPANION_UNIT} is installed under neither /usr/lib/systemd/system nor \
         /etc/systemd/system; the groupn-server package ships it, so install the .deb or .rpm \
         rather than copying the binaries by hand"
    )]
    MissingCompanionUnit,
    #[error("wg does not run ({0}); install wireguard-tools")]
    NoWireguard(HostError),
    #[error("could not check that {check}: {reason}")]
    CouldNotCheck { check: String, reason: String },
    #[error("{0}")]
    Failed(Box<Failure>),
}

/// A path that shows the hub is not new, and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub what: &'static str,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is {}", self.path, self.what)
    }
}

fn conflict_list(conflicts: &[Conflict]) -> String {
    conflicts
        .iter()
        .map(Conflict::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// The step that failed and what it left behind.
#[derive(Debug)]
pub struct Failure {
    /// The step's place in the list, counted from 1, and the list's length.
    pub number: usize,
    pub total: usize,
    pub step: Step,
    pub cause: StepError,
    pub left: Left,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "step failed ([{}/{}] {}): {}; {}",
            self.number, self.total, self.step, self.cause, self.left
        )
    }
}

/// What was made, for [`Left`].
#[derive(Debug, Default)]
struct Made {
    exists: Vec<String>,
    remove: Vec<String>,
}

impl Made {
    /// Something a second init does not overwrite.
    fn blocking(&mut self, what: impl Into<String>) {
        let what = what.into();
        self.exists.push(what.clone());
        self.remove.push(what);
    }

    /// Something a second init overwrites.
    fn overwritable(&mut self, what: impl Into<String>) {
        self.exists.push(what.into());
    }
}

/// The hub being set up and what the steps have done so far.
struct Run<'a, H> {
    host: &'a H,
    settings: ServerSettings,
    peers: Vec<Peer>,
    now: Timestamp,
    patience: Patience,
    conn: Option<SqliteConnection>,
    made: Made,
    /// The units enabled or started, which a failure stops.
    touched: Vec<String>,
    bundles: Vec<WrittenBundle>,
    admin_keys: Vec<shared::AdminKeyRef>,
}

impl<H: Host> Run<'_, H> {
    fn conn(&mut self) -> Result<&mut SqliteConnection, StepError> {
        self.conn.as_mut().ok_or(StepError::NoDatabase)
    }

    fn run(&mut self, step: &Step) -> Result<(), StepError> {
        match step {
            Step::CreateDatabase(db) => self.create_database(db),
            Step::Store { .. } => self.store(),
            Step::Write { out, interface } => self.write(out, interface),
            Step::CheckHubConfig => {
                let binary = hub_binary::resolve(self.host)?.ok_or(StepError::HubBinaryGone)?;
                Ok(self.host.check_hub_config(binary)?)
            }
            Step::WriteMarker => {
                ensure_parent(self.host, ENGINE_MARKER)?;
                Engine::Hub.write(self.host)?;
                self.made.blocking(ENGINE_MARKER);
                Ok(())
            }
            Step::WriteInterfaceMarker(interface) => {
                interface.write(self.host)?;
                self.made.blocking(INTERFACE_MARKER);
                Ok(())
            }
            Step::Forwarding => {
                forwarding::ensure(self.host)?;
                self.made.overwritable(forwarding::SYSCTL_FILE);
                Ok(())
            }
            Step::WriteBundle { peer, dir } => self.write_bundle(peer, dir),
            Step::AddAdminKey { line, .. } => {
                let now = self.now;
                let key = admin::add_admin_key(self.conn()?, line, now)?;
                self.admin_keys.push(key);
                Ok(())
            }
            Step::DaemonReload => Ok(self.host.daemon_reload()?),
            Step::Unit(action, unit) => {
                if *action != UnitAction::Disable && !self.touched.contains(unit) {
                    self.touched.push(unit.clone());
                }
                Ok(self.host.unit_action(*action, unit)?)
            }
            Step::WaitReady { port } => Ok(wait_ready(
                self.host,
                &[HUB_UNIT, COMPANION_UNIT],
                *port,
                self.patience,
            )?),
        }
    }

    fn create_database(&mut self, db: &Path) -> Result<(), StepError> {
        if let Some(folder) = db.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            self.host.ensure_dir(folder, DirMode::Private)?;
        }
        let opened = db::open(db);
        if db.exists() {
            self.made.blocking(format!(
                "{} (and its -wal and -shm files, if any)",
                db.display()
            ));
        }
        self.conn = Some(opened?);
        Ok(())
    }

    fn store(&mut self) -> Result<(), StepError> {
        let (settings, peers, now) = (self.settings.clone(), self.peers.clone(), self.now);
        let state = ensure_keys(None, &settings, &peers).map_err(StepError::Keys)?;
        self.conn()?.transaction(|conn| {
            repo::save_server_keys(conn, &state.server)?;
            repo::save_settings(conn, &settings)?;
            for peer in &peers {
                let client = state.client(peer.name()).ok_or_else(|| {
                    Error::Render(overlay_core::Error::MissingKeys(peer.name().clone()))
                })?;
                let keys = PeerKeys {
                    vless_uuid: client.vless_uuid.clone(),
                    wg_private_key: Some(client.wg_private_key.clone()),
                    wg_public_key: client.wg_public_key,
                };
                repo::insert_peer(conn, peer, &keys, now)?;
            }
            Ok::<_, Error>(())
        })?;
        Ok(())
    }

    fn write(&mut self, out: &'static str, interface: &WgInterface) -> Result<(), StepError> {
        let host = self.host;
        let deployment = render::deployment(self.conn()?)?;
        let files = render::server_files(host, &deployment, Engine::Hub)?;
        let file = files
            .iter()
            .find(|file| file.path == out)
            .ok_or(Error::NotRendered(out))?;
        let installed = render::installed_path(out, interface)
            .ok_or_else(|| Error::NotInstallable(out.to_owned()))?;
        ensure_parent(host, &installed)?;
        write_if_changed(host, interface, file)?;
        if installed == render::HUB_UNIT_PATH {
            self.made.overwritable(installed);
        } else {
            self.made.blocking(installed);
        }
        Ok(())
    }

    fn write_bundle(&mut self, peer: &PeerName, dir: &Path) -> Result<(), StepError> {
        let host = self.host;
        let bundle = bundle::export_bundle(self.conn()?, peer)?;
        host.ensure_dir(dir, DirMode::Private)?;
        if self.bundles.is_empty() {
            self.made.blocking(dir.display().to_string());
        }
        let stored = repo::find_active_peer(self.conn()?, peer)?;
        let (kind, phone_app) = stored.map_or((DeviceKind::Node, PhoneApp::SingBox), |stored| {
            (stored.peer.kind(), stored.peer.phone_app())
        });
        let files = match bundle {
            Bundle::Node {
                file_name,
                contents,
            } => {
                let path = dir.join(file_name);
                host.write_file(&path, contents.as_bytes(), FileMode::Secret)?;
                vec![path]
            }
            Bundle::Phone { files } => {
                let folder = dir.join(peer.as_str());
                host.ensure_dir(&folder, DirMode::Private)?;
                let mut written = Vec::new();
                for file in files {
                    let name = Path::new(&file.path).file_name().unwrap_or_default();
                    let path = folder.join(name);
                    host.write_file(&path, file.contents.as_bytes(), FileMode::Secret)?;
                    written.push(path);
                }
                written
            }
        };
        self.bundles.push(WrittenBundle {
            peer: peer.clone(),
            kind,
            phone_app,
            files,
        });
        Ok(())
    }

    /// Stops and disables, last first, the units this init enabled or started, then reports
    /// what is left.
    fn give_up(self, say: &dyn Fn(&str)) -> Left {
        let mut left = Left {
            exists: self.made.exists,
            remove: self.made.remove,
            ..Left::default()
        };
        if !self.touched.is_empty() {
            say("stopping the units init started");
        }
        for unit in self.touched.iter().rev() {
            let stopped = self
                .host
                .unit_action(UnitAction::Stop, unit)
                .and_then(|()| self.host.unit_action(UnitAction::Disable, unit));
            match stopped {
                Ok(()) => left.stopped.push(unit.clone()),
                Err(error) => left.not_stopped.push(format!("{unit}: {error}")),
            }
        }
        left
    }
}

/// Makes the folder of an installed file: `/etc/wireguard` for root only, the others open.
fn ensure_parent(host: &impl Host, installed: &str) -> Result<(), HostError> {
    let Some(parent) = Path::new(installed).parent() else {
        return Ok(());
    };
    let mode = if parent == Path::new(WG_DIR) {
        DirMode::Private
    } else {
        DirMode::Public
    };
    host.ensure_dir(parent, mode)
}

/// What one read of the hub found.
enum Outcome {
    Passed,
    /// A path that shows the hub is not new.
    Conflict(Conflict),
    /// Something the hub lacks.
    Unmet(InitError),
    /// The read failed, for instance for lack of permission, so nothing is known.
    CouldNot(String),
}

/// One precondition that only reads the hub, and what the read found.
struct CheckResult {
    /// What must hold, as the plan states it.
    wanted: String,
    outcome: Outcome,
}

/// Whether a command or file failed for lack of permission, which says nothing about the hub.
fn denied(error: &HostError) -> bool {
    match error {
        HostError::File { source, .. } | HostError::Spawn { source, .. } => {
            source.kind() == ErrorKind::PermissionDenied
        }
        _ => false,
    }
}

/// Runs every precondition that only reads the hub. None writes anything, not even the
/// database, which is opened read-only.
fn read_checks(db: &Path, host: &impl Host, options: &Options) -> Vec<CheckResult> {
    let absent = |path: &Path, what: &'static str| {
        let outcome = match host.file_exists(path) {
            Ok(false) => Outcome::Passed,
            Ok(true) => Outcome::Conflict(Conflict {
                path: path.display().to_string(),
                what,
            }),
            Err(error) => Outcome::CouldNot(error.to_string()),
        };
        CheckResult {
            wanted: format!("{} does not exist", path.display()),
            outcome,
        }
    };
    let database = match database_holds_keys(db) {
        Ok(false) => Outcome::Passed,
        Ok(true) => Outcome::Conflict(Conflict {
            path: db.display().to_string(),
            what: "a database that holds a hub's keys",
        }),
        Err(error) => Outcome::CouldNot(error.to_string()),
    };
    let binary = match hub_binary::resolve(host) {
        Ok(Some(_)) => Outcome::Passed,
        Ok(None) => Outcome::Unmet(InitError::MissingHubBinary),
        Err(error) => Outcome::CouldNot(error.to_string()),
    };
    let wg = match host.wg_available() {
        Ok(()) => Outcome::Passed,
        Err(error) if denied(&error) => Outcome::CouldNot(error.to_string()),
        Err(error) => Outcome::Unmet(InitError::NoWireguard(error)),
    };
    vec![
        CheckResult {
            wanted: format!("{} does not exist or holds no server keys", db.display()),
            outcome: database,
        },
        absent(
            Path::new(&options.interface.conf_path()),
            "a WireGuard config",
        ),
        absent(Path::new(HUB_CONFIG_PATH), "a hub server config"),
        absent(Path::new(ENGINE_MARKER), "an engine marker"),
        absent(Path::new(INTERFACE_MARKER), "an interface marker"),
        absent(
            &options.bundles,
            "an existing bundle directory (init makes it new; or give another with --bundles)",
        ),
        CheckResult {
            wanted: format!("groupn-hub is installed at {PACKAGED} or {MANUAL}"),
            outcome: binary,
        },
        CheckResult {
            wanted: format!(
                "{COMPANION_UNIT} is installed under /usr/lib/systemd/system or \
                 /etc/systemd/system"
            ),
            outcome: companion_unit(host),
        },
        CheckResult {
            wanted: "wg runs (wireguard-tools is installed)".to_owned(),
            outcome: wg,
        },
    ]
}

fn companion_unit(host: &impl Host) -> Outcome {
    for path in COMPANION_UNIT_PATHS {
        match host.file_exists(Path::new(path)) {
            Ok(true) => return Outcome::Passed,
            Ok(false) => {}
            Err(error) => return Outcome::CouldNot(error.to_string()),
        }
    }
    Outcome::Unmet(InitError::MissingCompanionUnit)
}

/// Whether the database at `db` holds a hub's keys. It is opened read-only and never created,
/// migrated or tightened; a file without the table holds none.
///
/// A WAL-mode database that nothing has open has no `-wal` file, and reading it as `immutable`
/// leaves no `-wal` or `-shm` file behind. One that has a `-wal` file is read normally, so what
/// is still in the log is seen.
fn database_holds_keys(db: &Path) -> Result<bool, DbError> {
    if !db.try_exists()? {
        return Ok(false);
    }
    let path = db.to_str().ok_or(DbError::PathNotUtf8)?;
    let mode = if Path::new(&format!("{path}-wal")).try_exists()? {
        "mode=ro"
    } else {
        "immutable=1"
    };
    let escaped = path
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let mut conn = SqliteConnection::establish(&format!("file:{escaped}?{mode}"))?;
    match server_secrets::table.count().get_result::<i64>(&mut conn) {
        Ok(count) => Ok(count > 0),
        Err(diesel::result::Error::DatabaseError(_, info))
            if info.message().contains("no such table") =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

/// Turns the results into a refusal: every conflict at once, else a read that failed, else
/// the first thing the hub lacks.
fn refusal(results: Vec<CheckResult>) -> Option<InitError> {
    let mut conflicts = Vec::new();
    let mut could_not = None;
    let mut unmet = None;
    for CheckResult { wanted, outcome } in results {
        match outcome {
            Outcome::Passed => {}
            Outcome::Conflict(conflict) => conflicts.push(conflict),
            Outcome::Unmet(error) => {
                unmet.get_or_insert(error);
            }
            Outcome::CouldNot(reason) => {
                could_not.get_or_insert(InitError::CouldNotCheck {
                    check: wanted,
                    reason,
                });
            }
        }
    }
    if !conflicts.is_empty() {
        return Some(InitError::Conflicts(conflicts));
    }
    could_not.or(unmet)
}

/// Checks the options and that the hub is new and ready, before anything is written.
fn preflight(db: &Path, host: &impl Host, options: &Options) -> Result<Checked, InitError> {
    let checked = options.check()?;
    match refusal(read_checks(db, host, options)) {
        Some(error) => Err(error),
        None => Ok(checked),
    }
}

/// Sets up a new hub, printing each step through `say` as it starts.
///
/// Nothing is written unless every precondition holds: valid options, a database without a
/// hub's keys, none of `wg0.conf`, `hub.json` and the engine marker, a bundle directory that
/// does not exist yet, the hub binary, the companion's unit and `wg`.
///
/// # Errors
/// A refusal ([`InitError::NoPeer`] and the others before [`InitError::Failed`]) writes
/// nothing. [`InitError::Failed`] names the step, what exists now and what to remove to run
/// init again; the units init started are stopped first.
pub fn init(
    db: &Path,
    host: &impl Host,
    options: &Options,
    now: Timestamp,
    patience: Patience,
    say: &dyn Fn(&str),
) -> Result<Initialized, InitError> {
    let checked = preflight(db, host, options)?;
    let steps = steps(db, options);
    let total = steps.len();
    let mut run = Run {
        host,
        settings: checked.settings,
        peers: checked.peers,
        now,
        patience,
        conn: None,
        made: Made::default(),
        touched: Vec::new(),
        bundles: Vec::new(),
        admin_keys: Vec::new(),
    };
    for (index, step) in steps.into_iter().enumerate() {
        say(&format!("[{}/{total}] {step}", index + 1));
        if let Err(cause) = run.run(&step) {
            let left = run.give_up(say);
            return Err(InitError::Failed(Box::new(Failure {
                number: index + 1,
                total,
                step,
                cause,
                left,
            })));
        }
    }
    let done = Initialized {
        bundles: run.bundles,
        admin_keys: run.admin_keys,
        started: options.start,
        firewalls: active_firewalls(host),
    };
    for line in summary(options, &done) {
        say(&line);
    }
    Ok(done)
}

/// What a finished init tells the administrator: where the bundles are, what to do with them,
/// and the warnings. It holds no key.
fn summary(options: &Options, done: &Initialized) -> Vec<String> {
    let mut lines = Vec::new();
    let units = start_order(&options.interface);
    lines.push(if done.started {
        format!(
            "the hub is set up and running: {} are enabled and started",
            units.join(", ")
        )
    } else {
        format!(
            "the hub is set up, but nothing was started; to start it: systemctl enable --now {}",
            units.join(" ")
        )
    });
    lines.push(format!(
        "bundles are in {} (readable by root only); each file holds its device's private keys, \
         so carry it over a safe route and delete the copies afterwards",
        options.bundles.display()
    ));
    for bundle in &done.bundles {
        let files: Vec<_> = bundle
            .files
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        lines.push(format!(
            "  {} ({}): {}",
            bundle.peer,
            bundle.label(),
            files.join(", ")
        ));
    }
    if done.bundles.iter().any(|b| b.label() == "node") {
        lines.push(
            "for a node: copy its bundle file to the device, then run there: groupn import FILE, \
             then groupn connect (or in one go: groupn import FILE --connect)"
                .to_owned(),
        );
    }
    if done.bundles.iter().any(|b| b.label() == "app") {
        lines.push(
            "for an app (a phone): import the sing-box-*.json profiles in its folder into the \
             sing-box app"
                .to_owned(),
        );
    }
    if done.bundles.iter().any(|b| b.label() == "phone") {
        lines.push(
            "for a phone with GrouPN: open its .groupn file in the GrouPN app, or show its code \
             with groupn admin bundle NAME --qr from a connected computer and scan it"
                .to_owned(),
        );
    }
    for key in &done.admin_keys {
        lines.push(format!(
            "admin key added: {} {}",
            key.fingerprint, key.comment
        ));
    }
    if done.admin_keys.is_empty() {
        lines.push(
            "no admin key is on the list yet; before using admin actions from a node, add one \
             on this hub: groupn-server admin-key add FILE"
                .to_owned(),
        );
    }
    lines.extend(
        done.firewalls
            .iter()
            .map(|firewall| firewall.warning().to_owned()),
    );
    lines
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, fs, net::SocketAddrV4, time::Duration};

    use shared::{bundle::BundleFile, method::REALITY_PORT};
    use tempfile::TempDir;

    use super::*;
    use crate::{
        admin::test_keys::Ed25519Key,
        host::{
            UnitState,
            fake::{Call, FakeHost},
        },
        render::{HUB_UNIT_PATH, check_installed},
        testing::NOW,
    };

    const HUB_JSON: &str = "/etc/groupn/hub.json";
    const WG_CONF_PATH: &str = "/etc/wireguard/wg0.conf";
    const WG_QUICK_UNIT: &str = "wg-quick@wg0.service";
    const COMPANION_UNIT_FILE: &str = "/usr/lib/systemd/system/groupn-server.service";
    const START_ORDER: [&str; 3] = [WG_QUICK_UNIT, HUB_UNIT, COMPANION_UNIT];
    const PATIENCE: Patience = Patience {
        tries: 3,
        interval: Duration::ZERO,
    };

    struct Lab {
        dir: TempDir,
        db: PathBuf,
        admin: Ed25519Key,
        options: Options,
    }

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("server.db");
            let admin = Ed25519Key::new("admin@laptop");
            let options = Options {
                address: Ipv4Addr::new(203, 0, 113, 10),
                sni: "www.microsoft.com".parse().unwrap(),
                node_mtu: 60000,
                app_mtu: 9000,
                peers: vec![spec("lab-01:node:2"), spec("phone-03:app:3")],
                admin_keys: vec![admin.public()],
                bundles: dir.path().join("groupn-bundles"),
                start: true,
                overlay: Overlay::DEFAULT,
                interface: WgInterface::default(),
                reality_port: REALITY_PORT,
                hub_listen: None,
            };
            Self {
                dir,
                db,
                admin,
                options,
            }
        }

        fn bundles(&self) -> String {
            self.options.bundles.display().to_string()
        }

        fn bundle_path(&self, name: &str) -> String {
            self.options.bundles.join(name).display().to_string()
        }

        fn run(&self, host: &FakeHost) -> (Result<Initialized, InitError>, Vec<String>) {
            let lines = RefCell::new(Vec::new());
            let result = init(&self.db, host, &self.options, NOW, PATIENCE, &|line| {
                lines.borrow_mut().push(line.to_owned());
            });
            (result, lines.into_inner())
        }

        fn conn(&self) -> SqliteConnection {
            db::open(&self.db).unwrap()
        }
    }

    fn spec(text: &str) -> PeerSpec {
        text.parse().unwrap()
    }

    fn port() -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, REALITY_PORT)
    }

    /// A new hub with the package installed: both binaries' places, the companion's unit and
    /// a hub server that answers once it starts.
    fn new_hub() -> FakeHost {
        FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(COMPANION_UNIT_FILE, "")
            .with_listener(port(), HUB_UNIT)
    }

    fn write(path: &str) -> Call {
        Call::Write(path.into())
    }

    fn dir(path: &str) -> Call {
        Call::EnsureDir(path.into())
    }

    fn unit(action: UnitAction, unit: &str) -> Call {
        Call::unit(action, unit)
    }

    fn check_hub(binary: &str) -> Call {
        Call::CheckHubConfig(binary.to_owned())
    }

    /// From the daemon reload to the last start, as a successful init makes them.
    fn start_calls() -> Vec<Call> {
        let mut calls = vec![Call::DaemonReload];
        for unit_name in START_ORDER {
            calls.push(unit(UnitAction::Enable, unit_name));
            calls.push(unit(UnitAction::Start, unit_name));
        }
        calls
    }

    fn refused(result: Result<Initialized, InitError>) -> InitError {
        result.expect_err("init should have been refused")
    }

    fn failed(error: InitError) -> (usize, Step, StepError, String) {
        let message = error.to_string();
        match error {
            InitError::Failed(failure) => (failure.number, failure.step, failure.cause, message),
            other => panic!("expected a failed step, got {other:?}"),
        }
    }

    fn assert_untouched(lab: &Lab, host: &FakeHost) {
        assert_eq!(host.take_calls(), []);
        assert!(!lab.db.exists());
        assert!(!lab.dir.path().join("groupn-bundles").exists());
    }

    #[test]
    fn test_init_installs_exactly_the_hub_engine_set_and_passes_check() {
        let lab = Lab::new();
        let host = new_hub();
        let (result, _) = lab.run(&host);
        let done = result.unwrap();
        assert!(done.started);

        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
        assert_eq!(host.mode(ENGINE_MARKER), Some(FileMode::Public));
        for (path, mode) in [
            (WG_CONF_PATH, FileMode::Secret),
            (HUB_JSON, FileMode::Secret),
            (HUB_UNIT_PATH, FileMode::Public),
        ] {
            assert!(host.file(path).is_some(), "{path}");
            assert_eq!(host.mode(path), Some(mode), "{path}");
        }
        assert_eq!(host.dir_mode("/etc/wireguard"), Some(DirMode::Private));
        assert_eq!(host.dir_mode("/etc/groupn"), Some(DirMode::Public));
        for absent in [
            "/etc/groupn/sing-box.json",
            "/etc/systemd/system/sing-box.service",
            "/etc/systemd/system/wgframe.service",
            "/etc/systemd/system/cdn-firewall.service",
            "/etc/groupn/cdn.key",
        ] {
            assert!(host.file(absent).is_none(), "{absent}");
        }
        assert!(
            host.file(HUB_UNIT_PATH)
                .unwrap()
                .contains("ExecStart=/usr/bin/groupn-hub run --config /etc/groupn/hub.json\n")
        );
        assert_eq!(Engine::read(&host).unwrap(), Engine::Hub);
        check_installed(&mut lab.conn(), &host).unwrap();
        for unit in START_ORDER {
            assert!(host.is_active(unit), "{unit}");
        }
    }

    #[test]
    fn test_init_with_its_own_overlay_interface_and_port_uses_them_everywhere() {
        let mut lab = Lab::new();
        lab.options.overlay = "10.67.0.0/24".parse().unwrap();
        lab.options.interface = "groupn0".parse().unwrap();
        lab.options.reality_port = 8443;
        let host = FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(COMPANION_UNIT_FILE, "")
            .with_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8443), HUB_UNIT);
        let (result, lines) = lab.run(&host);
        result.unwrap();

        assert_eq!(host.file(INTERFACE_MARKER).as_deref(), Some("groupn0\n"));
        assert!(host.file(WG_CONF_PATH).is_none());
        let conf = host.file("/etc/wireguard/groupn0.conf").unwrap();
        assert!(conf.contains("Address = 10.67.0.1/24\n"), "{conf}");
        assert!(conf.contains("AllowedIPs = 10.67.0.2/32\n"), "{conf}");
        let hub_json = host.file(HUB_JSON).unwrap();
        assert!(hub_json.contains("\"listen\": \"[::]:8443\""), "{hub_json}");
        assert!(host.is_active("wg-quick@groupn0.service"));
        assert!(!host.is_active(WG_QUICK_UNIT));
        check_installed(&mut lab.conn(), &host).unwrap();
        assert!(lines.iter().any(|line| line.contains("127.0.0.1:8443")));

        let bundle = host.file(&lab.bundle_path("lab-01.groupn")).unwrap();
        assert!(
            bundle.contains("\"format\": \"groupn-bundle/2\""),
            "{bundle}"
        );
        let profile = BundleFile::read(bundle.as_bytes()).unwrap();
        assert_eq!(profile.overlay, lab.options.overlay);
        assert_eq!(profile.server.reality_port, 8443);
        assert_eq!(profile.address(), Ipv4Addr::new(10, 67, 0, 2));
    }

    #[test]
    fn test_init_behind_a_front_listens_locally_and_bundles_the_public_port() {
        let mut lab = Lab::new();
        lab.options.overlay = "10.67.0.0/24".parse().unwrap();
        lab.options.hub_listen = Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8443));
        let host = FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(COMPANION_UNIT_FILE, "")
            .with_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8443), HUB_UNIT);
        let (result, lines) = lab.run(&host);
        result.unwrap();

        let hub_json = host.file(HUB_JSON).unwrap();
        assert!(
            hub_json.contains("\"listen\": \"127.0.0.1:8443\""),
            "{hub_json}"
        );
        assert!(lines.iter().any(|line| line.contains("127.0.0.1:8443")));
        check_installed(&mut lab.conn(), &host).unwrap();
        let bundle = host.file(&lab.bundle_path("lab-01.groupn")).unwrap();
        let profile = BundleFile::read(bundle.as_bytes()).unwrap();
        assert_eq!(profile.server.reality_port, 443);
    }

    #[test]
    fn test_init_refuses_a_hub_listen_that_is_not_loopback_or_is_reserved() {
        for listen in [
            "0.0.0.0:8443",
            "203.0.113.10:8443",
            "127.0.0.1:0",
            "127.0.0.1:7001",
        ] {
            let mut lab = Lab::new();
            let listen: SocketAddrV4 = listen.parse().unwrap();
            lab.options.hub_listen = Some(listen);
            let host = new_hub();
            assert!(
                matches!(refused(lab.run(&host).0), InitError::Listen(refused) if refused == listen),
                "{listen}"
            );
            assert_untouched(&lab, &host);
        }
    }

    #[test]
    fn test_init_refuses_a_reality_port_the_hub_uses_itself() {
        for port in [0, 7001, 8066] {
            let mut lab = Lab::new();
            lab.options.reality_port = port;
            let host = new_hub();
            assert!(
                matches!(refused(lab.run(&host).0), InitError::Port(refused) if refused == port),
                "{port}"
            );
            assert_untouched(&lab, &host);
        }
    }

    #[test]
    fn test_init_runs_its_host_actions_in_order() {
        let lab = Lab::new();
        let host = new_hub();
        let done = lab.run(&host).0.unwrap();
        let mut expected = vec![
            dir(&lab.dir.path().display().to_string()),
            dir("/etc/wireguard"),
            write(WG_CONF_PATH),
            dir("/etc/groupn"),
            write(HUB_JSON),
            check_hub(PACKAGED),
            dir("/etc/systemd/system"),
            write(HUB_UNIT_PATH),
            write(ENGINE_MARKER),
            write(forwarding::SYSCTL_FILE),
            Call::LoadSysctl(forwarding::SYSCTL_FILE.into()),
            dir(&lab.bundles()),
            write(&lab.bundle_path("lab-01.groupn")),
            dir(&lab.bundle_path("phone-03")),
        ];
        expected.extend(
            done.bundles[1]
                .files
                .iter()
                .map(|file| Call::Write(file.clone())),
        );
        expected.extend(start_calls());
        assert_eq!(host.take_calls(), expected);
    }

    #[test]
    fn test_init_with_no_start_sets_up_but_starts_nothing() {
        let mut lab = Lab::new();
        lab.options.start = false;
        let host = new_hub();
        let (result, lines) = lab.run(&host);
        assert!(!result.unwrap().started);
        let calls = host.take_calls();
        assert_eq!(calls.last(), Some(&Call::DaemonReload));
        assert!(calls.iter().all(|call| !matches!(call, Call::Unit(..))));
        assert!(START_ORDER.iter().all(|unit| !host.is_active(unit)));
        assert_eq!(host.file(ENGINE_MARKER).as_deref(), Some("hub\n"));
        check_installed(&mut lab.conn(), &host).unwrap();

        let numbered: Vec<_> = lines.iter().filter(|line| line.starts_with('[')).collect();
        assert_eq!(numbered.len(), 12);
        assert!(numbered[11].starts_with("[12/12] systemctl daemon-reload"));
        assert!(lines.iter().any(|line| line.contains(
            "nothing was started; to start it: systemctl enable --now wg-quick@wg0.service \
             groupn-hub.service groupn-server.service"
        )));
    }

    #[test]
    fn test_plan_lists_the_checks_it_ran_and_the_numbered_steps_and_changes_nothing() {
        let lab = Lab::new();
        let host = new_hub();
        let plan = plan(&lab.db, &host, &lab.options).unwrap();
        assert!(!plan.refused);
        let lines = plan.lines;
        assert!(lines[0].starts_with("init a new hub; this is the plan"));
        assert_eq!(lines[1], "checks run now, reading the hub only:");
        let db = lab.db.display();
        for line in [
            "  ok: the options are valid: at least one --peer, the address, the MTUs, the peers \
             and the admin keys"
                .to_owned(),
            format!("  ok: {db} does not exist or holds no server keys"),
            "  ok: /etc/wireguard/wg0.conf does not exist".to_owned(),
            "  ok: /etc/groupn/hub.json does not exist".to_owned(),
            "  ok: /etc/groupn/engine does not exist".to_owned(),
            "  ok: /etc/groupn/interface does not exist".to_owned(),
            format!("  ok: {} does not exist", lab.bundles()),
            "  ok: groupn-hub is installed at /usr/bin/groupn-hub or /usr/local/bin/groupn-hub"
                .to_owned(),
            "  ok: groupn-server.service is installed under /usr/lib/systemd/system or \
             /etc/systemd/system"
                .to_owned(),
            "  ok: wg runs (wireguard-tools is installed)".to_owned(),
            "steps:".to_owned(),
            "  3. write /etc/wireguard/wg0.conf".to_owned(),
            "  5. run the hub binary found above with: check --config /etc/groupn/hub.json"
                .to_owned(),
            "  7. write /etc/groupn/engine as hub".to_owned(),
            "  8. write /etc/sysctl.d/90-groupn-forwarding.conf (net.ipv4.ip_forward = 1) and \
             load it with sysctl -p"
                .to_owned(),
            format!("  9. write the bundle of lab-01 into {}", lab.bundles()),
            "  11. add admin key 1 of 1 to the database".to_owned(),
            "  12. systemctl daemon-reload".to_owned(),
            "  13. systemctl enable wg-quick@wg0.service".to_owned(),
            "  19. wait up to 10 s for groupn-hub.service and groupn-server.service to be \
             active and for 127.0.0.1:443 to accept a connection"
                .to_owned(),
        ] {
            assert!(lines.contains(&line), "{line}");
        }
        assert_eq!(steps(&lab.db, &lab.options).len(), 19);
        assert!(
            lines
                .last()
                .unwrap()
                .contains("what to remove to run init again")
        );
        assert!(!lines.iter().any(|line| line.contains("refused")));
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_plan_refuses_an_invalid_option_as_a_real_run_does_and_prints_no_plan() {
        let good = Lab::new().options;
        let mut cases = Vec::new();
        for edit in [
            (|options: &mut Options| options.peers.clear()) as fn(&mut Options),
            |options| options.address = Ipv4Addr::LOCALHOST,
            |options| options.node_mtu = 1000,
            |options| options.app_mtu = 1279,
            |options| options.peers = vec![spec("a-1:node:2"), spec("a-1:app:3")],
            |options| options.peers = vec![spec("a-1:node:2"), spec("b-2:node:2")],
            |options| options.admin_keys = vec!["ssh-rsa not-a-key".to_owned()],
            |options| options.admin_keys = vec![options.admin_keys[0].clone(); 2],
        ] {
            let mut lab = Lab::new();
            lab.options = good.clone();
            edit(&mut lab.options);
            let host = new_hub();
            let from_plan = plan(&lab.db, &host, &lab.options).unwrap_err();
            let from_run = refused(lab.run(&host).0);
            assert_eq!(from_plan.to_string(), from_run.to_string());
            assert_untouched(&lab, &host);
            cases.push(from_plan.to_string());
        }
        assert_eq!(cases.len(), 8);
        assert!(cases[0].starts_with("at least one --peer"));
    }

    #[test]
    fn test_plan_reports_every_failed_check_with_the_plan_and_changes_nothing() {
        let lab = Lab::new();
        let host = new_hub()
            .without_file(PACKAGED)
            .without_wg()
            .with_file(WG_CONF_PATH, "x")
            .with_file(ENGINE_MARKER, "hub\n")
            .with_dir(&lab.bundles());
        let plan = plan(&lab.db, &host, &lab.options).unwrap();
        assert!(plan.refused);
        let lines = &plan.lines;
        for failed in [
            "  FAILED: /etc/wireguard/wg0.conf is a WireGuard config".to_owned(),
            "  FAILED: /etc/groupn/engine is an engine marker".to_owned(),
            format!(
                "  FAILED: {} is an existing bundle directory (init makes it new; or give \
                 another with --bundles)",
                lab.bundles()
            ),
            InitError::MissingHubBinary.to_string(),
        ] {
            assert!(lines.iter().any(|line| line.ends_with(&failed)), "{failed}");
        }
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("  FAILED: wg does not run"))
        );
        assert!(lines.contains(&"  ok: /etc/groupn/hub.json does not exist".to_owned()));
        assert!(lines.contains(
            &"a real init would be refused until the failed checks above are fixed".to_owned()
        ));
        assert!(lines.contains(&"steps:".to_owned()));
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("  FAILED"))
                .count(),
            5
        );
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_plan_says_could_not_check_for_a_read_that_is_denied_and_does_not_refuse() {
        let lab = Lab::new();
        let host = new_hub().with_unreadable(ENGINE_MARKER);
        let plan = plan(&lab.db, &host, &lab.options).unwrap();
        assert!(!plan.refused);
        let line = plan
            .lines
            .iter()
            .find(|line| line.starts_with("  could not check: /etc/groupn/engine does not exist: "))
            .unwrap();
        assert!(line.contains("permission denied"), "{line}");
        assert!(
            plan.lines
                .iter()
                .any(|line| line.starts_with("a check that could not run"))
        );
        assert!(plan.lines.iter().all(|line| !line.starts_with("  FAILED")));
        assert_untouched(&lab, &host);

        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::CouldNotCheck { .. }), "{error}");
    }

    #[test]
    fn test_plan_cannot_read_a_database_that_is_no_file_and_says_so() {
        let lab = Lab::new();
        fs::create_dir(&lab.db).unwrap();
        let plan = plan(&lab.db, &new_hub(), &lab.options).unwrap();
        assert!(!plan.refused);
        assert!(
            plan.lines
                .iter()
                .any(|line| line.starts_with("  could not check: "))
        );
    }

    #[test]
    fn test_plan_sees_the_keys_of_a_database_another_process_has_open() {
        let lab = Lab::new();
        lab.run(&new_hub()).0.unwrap();
        let open = lab.conn();
        assert!(Path::new(&format!("{}-wal", lab.db.display())).exists());
        assert!(database_holds_keys(&lab.db).unwrap());
        drop(open);
    }

    #[test]
    fn test_plan_reads_the_database_without_changing_it() {
        let lab = Lab::new();
        lab.run(&new_hub()).0.unwrap();
        let before = fs::read(&lab.db).unwrap();
        let plan = plan(&lab.db, &new_hub(), &lab.options).unwrap();
        assert!(plan.refused);
        assert!(plan.lines.iter().any(|line| {
            line.starts_with("  FAILED: ")
                && line.ends_with("is a database that holds a hub's keys")
        }));
        assert_eq!(fs::read(&lab.db).unwrap(), before);
        for suffix in ["-wal", "-shm"] {
            assert!(!Path::new(&format!("{}{suffix}", lab.db.display())).exists());
        }

        let keyless = Lab::new();
        drop(db::open(&keyless.db).unwrap());
        let before = fs::read(&keyless.db).unwrap();
        assert!(
            !self::plan(&keyless.db, &new_hub(), &keyless.options)
                .unwrap()
                .refused
        );
        assert_eq!(fs::read(&keyless.db).unwrap(), before);

        let empty = Lab::new();
        fs::write(&empty.db, "").unwrap();
        assert!(
            !self::plan(&empty.db, &new_hub(), &empty.options)
                .unwrap()
                .refused
        );
        assert_eq!(fs::read(&empty.db).unwrap(), b"");
    }

    #[test]
    fn test_init_prints_each_step_then_where_the_bundles_are_without_a_key() {
        let lab = Lab::new();
        let host = new_hub();
        let (result, lines) = lab.run(&host);
        let done = result.unwrap();
        let numbered: Vec<_> = lines.iter().filter(|line| line.starts_with('[')).collect();
        assert_eq!(numbered.len(), 19);
        for (index, line) in numbered.iter().enumerate() {
            assert!(line.starts_with(&format!("[{}/19] ", index + 1)), "{line}");
        }
        assert!(numbered[0].contains("create the database"));
        let after = &lines[19..];
        assert!(after[0].starts_with("the hub is set up and running: wg-quick@wg0.service"));
        let bundles = lab.bundles();
        assert!(
            after
                .iter()
                .any(|line| line.starts_with(&format!("bundles are in {bundles} ")))
        );
        assert!(after.contains(&format!(
            "  lab-01 (node): {}",
            lab.bundle_path("lab-01.groupn")
        )));
        assert!(
            after
                .iter()
                .any(|line| line.starts_with("  phone-03 (app): "))
        );
        assert!(after.iter().any(|line| line.contains("groupn import FILE")));
        assert!(
            after
                .iter()
                .any(|line| line.contains("groupn import FILE --connect"))
        );
        assert!(after.iter().any(|line| line.contains("sing-box-*.json")));
        assert!(
            after
                .iter()
                .any(|line| line.starts_with("admin key added: SHA256:")
                    && line.ends_with(" admin@laptop"))
        );
        assert!(after.iter().all(|line| !line.starts_with("warning")));
        assert_eq!(done.admin_keys.len(), 1);

        let mut conn = lab.conn();
        let keys = repo::load_server_keys(&mut conn).unwrap().unwrap();
        let mut secrets = vec![
            keys.reality_private_key.expose_text().to_string(),
            keys.wg_private_key.expose_text().to_string(),
        ];
        for stored in repo::active_peers(&mut conn).unwrap() {
            secrets.push(stored.keys.vless_uuid.expose_text().to_string());
            secrets.push(
                stored
                    .keys
                    .wg_private_key
                    .unwrap()
                    .expose_text()
                    .to_string(),
            );
        }
        for line in &lines {
            for secret in &secrets {
                assert!(!line.contains(secret.as_str()), "{line}");
            }
        }
    }

    #[test]
    fn test_init_stores_the_settings_the_peers_and_the_admin_keys() {
        let lab = Lab::new();
        lab.run(&new_hub()).0.unwrap();
        let mut conn = lab.conn();
        let settings = repo::load_settings(&mut conn).unwrap().unwrap();
        assert_eq!(settings.server_address, Ipv4Addr::new(203, 0, 113, 10));
        assert_eq!(settings.reality_sni.to_string(), "www.microsoft.com");
        assert_eq!((settings.node_mtu, settings.app_mtu), (60000, 9000));
        assert!(settings.cdn.is_none());

        let peers = repo::active_peers(&mut conn).unwrap();
        let listed: Vec<_> = peers
            .iter()
            .map(|stored| {
                (
                    stored.peer.name().as_str(),
                    stored.peer.kind(),
                    stored.peer.host(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("lab-01", DeviceKind::Node, HostNumber::new(2).unwrap()),
                ("phone-03", DeviceKind::App, HostNumber::new(3).unwrap()),
            ]
        );
        assert!(peers.iter().all(|stored| stored.created_at == NOW));

        let keys = repo::admin_keys(&mut conn).unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key.fingerprint.to_string(), lab.admin.fingerprint());
        assert_eq!(keys[0].key.comment, "admin@laptop");
    }

    #[test]
    fn test_bundles_are_private_and_parse_back_to_the_peers_profiles() {
        let lab = Lab::new();
        let host = new_hub();
        let done = lab.run(&host).0.unwrap();
        let mut conn = lab.conn();

        let node = lab.bundle_path("lab-01.groupn");
        let name: PeerName = "lab-01".parse().unwrap();
        let profile = BundleFile::read(host.file(&node).unwrap().as_bytes()).unwrap();
        assert_eq!(profile, bundle::client_profile(&mut conn, &name).unwrap());
        assert_eq!(host.mode(&node), Some(FileMode::Secret));
        assert_eq!(host.dir_mode(&lab.bundles()), Some(DirMode::Private));

        let phone = &done.bundles[1];
        assert_eq!(phone.kind, DeviceKind::App);
        let folder = lab.bundle_path("phone-03");
        assert_eq!(host.dir_mode(&folder), Some(DirMode::Private));
        assert!(!phone.files.is_empty());
        for file in &phone.files {
            assert_eq!(file.parent(), Some(Path::new(&folder)));
            let name = file.file_name().unwrap().to_string_lossy();
            assert!(
                name.starts_with("sing-box-") && name.ends_with(".json"),
                "{name}"
            );
            let path = file.display().to_string();
            assert_eq!(host.mode(&path), Some(FileMode::Secret), "{path}");
            serde_json::from_str::<serde_json::Value>(&host.file(&path).unwrap()).unwrap();
        }
    }

    #[test]
    fn test_init_with_only_the_manual_binary_runs_and_renders_it() {
        let lab = Lab::new();
        let host = new_hub().without_file(PACKAGED).with_file(MANUAL, "");
        lab.run(&host).0.unwrap();
        assert!(host.take_calls().contains(&check_hub(MANUAL)));
        let unit = host.file(HUB_UNIT_PATH).unwrap();
        assert!(unit.contains("ExecStart=/usr/local/bin/groupn-hub run --config "));
        check_installed(&mut lab.conn(), &host).unwrap();
    }

    #[test]
    fn test_init_accepts_the_companion_unit_under_etc() {
        let lab = Lab::new();
        let host = new_hub()
            .without_file(COMPANION_UNIT_FILE)
            .with_file("/etc/systemd/system/groupn-server.service", "");
        lab.run(&host).0.unwrap();
    }

    #[test]
    fn test_init_with_only_an_admin_key_is_refused_for_lack_of_a_peer() {
        let mut lab = Lab::new();
        lab.options.peers.clear();
        assert_eq!(lab.options.admin_keys.len(), 1);
        let host = new_hub();
        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::NoPeer));
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_without_an_admin_key_says_how_to_add_one() {
        let mut lab = Lab::new();
        lab.options.admin_keys.clear();
        let (result, lines) = lab.run(&new_hub());
        assert!(result.unwrap().admin_keys.is_empty());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("groupn-server admin-key add FILE"))
        );
    }

    #[test]
    fn test_init_warns_about_each_firewall_that_is_on_and_changes_none() {
        let lab = Lab::new();
        let host = new_hub()
            .with_active_unit(FIREWALLD_UNIT)
            .with_file(UFW_CONF, "# comment\nENABLED=yes\nLOGLEVEL=low\n");
        let (result, lines) = lab.run(&host);
        assert_eq!(
            result.unwrap().firewalls,
            [Firewall::Firewalld, Firewall::Ufw]
        );
        let warnings: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with("warning"))
            .collect();
        assert_eq!(warnings.len(), 2);
        assert_eq!(
            warnings[0],
            "warning: firewalld is active; TCP 443 must be open for devices to reach the hub \
             (init changes no firewall): firewall-cmd --permanent --add-port=443/tcp && \
             firewall-cmd --reload"
        );
        assert_eq!(
            warnings[1],
            "warning: ufw is enabled (ENABLED=yes in /etc/ufw/ufw.conf); TCP 443 must be open \
             for devices to reach the hub (init changes no firewall): ufw allow 443/tcp"
        );
        for call in host.take_calls() {
            if let Call::Unit(_, touched) = call {
                assert!(START_ORDER.contains(&touched.as_str()), "{touched}");
            }
        }
    }

    fn warnings_on(host: &FakeHost) -> (Vec<Firewall>, usize) {
        let (result, lines) = Lab::new().run(host);
        let warned = lines
            .iter()
            .filter(|line| line.starts_with("warning"))
            .count();
        (result.unwrap().firewalls, warned)
    }

    #[test]
    fn test_ufw_counts_as_on_only_when_its_conf_says_enabled_yes() {
        for conf in [
            "ENABLED=yes\n",
            "ENABLED=YES\n",
            "  enabled = Yes  # on\n",
            "# ENABLED=no\nENABLED=yes\n",
            "ENABLED=no\nENABLED=yes\n",
            "ENABLED=\"yes\"\n",
        ] {
            let host = new_hub().with_file(UFW_CONF, conf);
            assert_eq!(warnings_on(&host), (vec![Firewall::Ufw], 1), "{conf:?}");
        }
        for conf in [
            "ENABLED=no\n",
            "# ENABLED=yes\n",
            "ENABLED=yes\nENABLED=no\n",
            "ENABLED=yesterday\n",
            "LOGLEVEL=low\n",
            "",
        ] {
            let host = new_hub().with_file(UFW_CONF, conf);
            assert_eq!(warnings_on(&host), (vec![], 0), "{conf:?}");
        }
    }

    #[test]
    fn test_an_active_ufw_unit_alone_does_not_warn() {
        let enabled_no = new_hub()
            .with_active_unit("ufw.service")
            .with_file(UFW_CONF, "ENABLED=no\n");
        assert_eq!(warnings_on(&enabled_no), (vec![], 0));

        let no_conf = new_hub().with_active_unit("ufw.service");
        assert_eq!(warnings_on(&no_conf), (vec![], 0));
    }

    #[test]
    fn test_firewalld_warns_when_its_unit_is_active_and_not_otherwise() {
        let on = new_hub().with_active_unit(FIREWALLD_UNIT);
        assert_eq!(warnings_on(&on), (vec![Firewall::Firewalld], 1));
        assert_eq!(warnings_on(&new_hub()), (vec![], 0));
    }

    #[test]
    fn test_init_refuses_without_a_peer_and_says_a_device_must_be_able_to_join() {
        let mut lab = Lab::new();
        lab.options.peers.clear();
        lab.options.admin_keys.clear();
        let host = new_hub();
        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::NoPeer));
        let message = error.to_string();
        assert!(message.starts_with("at least one --peer"), "{message}");
        assert!(message.contains("a device can join"), "{message}");
        assert!(!message.contains("--admin-key"), "{message}");
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_refuses_an_address_that_cannot_be_the_hubs() {
        for address in [
            "0.0.0.0",
            "127.0.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "10.66.0.7",
        ] {
            let mut lab = Lab::new();
            lab.options.address = address.parse().unwrap();
            let host = new_hub();
            let error = refused(lab.run(&host).0);
            assert!(matches!(error, InitError::Address(_)), "{address}");
            assert!(error.to_string().contains(address), "{address}");
            assert_untouched(&lab, &host);
        }
    }

    #[test]
    fn test_init_refuses_an_mtu_below_the_minimum() {
        for (node, app, option) in [(1000, 9000, "node-mtu"), (60000, 1279, "app-mtu")] {
            let mut lab = Lab::new();
            lab.options.node_mtu = node;
            lab.options.app_mtu = app;
            let host = new_hub();
            let error = refused(lab.run(&host).0);
            assert!(
                error.to_string().starts_with(&format!("--{option} ")),
                "{error}"
            );
            assert_untouched(&lab, &host);
        }
    }

    #[test]
    fn test_a_groupn_phones_bundle_is_one_file_listed_as_phone() {
        let mut lab = Lab::new();
        lab.options.peers = vec![spec("phone-04:phone:4")];
        let host = new_hub();
        let (done, lines) = lab.run(&host);
        let done = done.unwrap();

        let phone = &done.bundles[0];
        assert_eq!(
            (phone.kind, phone.phone_app),
            (DeviceKind::App, PhoneApp::Groupn)
        );
        let file = lab.bundle_path("phone-04.groupn");
        assert_eq!(phone.files, [PathBuf::from(&file)]);
        assert!(lines.contains(&format!("  phone-04 (phone): {file}")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("groupn admin bundle NAME --qr"))
        );
        assert!(!lines.iter().any(|line| line.contains("groupn import FILE")));
        assert!(!lines.iter().any(|line| line.contains("sing-box-*.json")));
    }

    #[test]
    fn test_init_refuses_duplicate_peer_names_and_hosts() {
        let mut lab = Lab::new();
        lab.options.peers = vec![spec("lab-01:node:2"), spec("lab-01:app:3")];
        let host = new_hub();
        let error = refused(lab.run(&host).0);
        assert!(matches!(&error, InitError::DuplicatePeer(name) if name.as_str() == "lab-01"));
        assert_untouched(&lab, &host);

        lab.options.peers = vec![spec("lab-01:node:2"), spec("lab-02:node:2")];
        let error = refused(lab.run(&host).0);
        assert!(matches!(&error, InitError::Peer { peer, .. } if peer.as_str() == "lab-02"));
        assert!(
            error.to_string().contains("host 2 is used by lab-01"),
            "{error}"
        );
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_refuses_a_bad_or_repeated_admin_key() {
        let mut lab = Lab::new();
        let good = lab.options.admin_keys[0].clone();
        lab.options.admin_keys = vec![good.clone(), "ssh-rsa not-a-key".to_owned()];
        let host = new_hub();
        let error = refused(lab.run(&host).0);
        assert!(
            matches!(error, InitError::AdminKey { number: 2, .. }),
            "{error}"
        );
        assert_untouched(&lab, &host);

        lab.options.admin_keys = vec![good.clone(), good];
        let error = refused(lab.run(&host).0);
        assert!(
            error.to_string().contains("same key as admin key 1"),
            "{error}"
        );
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_peer_spec_reads_name_kind_and_host() {
        let parsed = spec("royal-pc:node:12");
        assert_eq!(parsed.name.as_str(), "royal-pc");
        assert_eq!(parsed.kind, DeviceKind::Node);
        assert_eq!(parsed.host.get(), 12);
        assert_eq!(spec("phone-03:app:254").kind, DeviceKind::App);
        assert_eq!(spec("phone-03:app:254").phone_app, PhoneApp::SingBox);
        let phone = spec("phone-04:phone:4");
        assert_eq!(
            (phone.kind, phone.phone_app),
            (DeviceKind::App, PhoneApp::Groupn)
        );
        assert_eq!(spec("phone-04:android:4"), phone, "as before 0.3.6");
        for bad in [
            "",
            "lab-01",
            "lab-01:node",
            "lab-01:node:2:x",
            "lab-01:iphone:2",
            "Lab-01:node:2",
            "lab-01:node:x",
            "lab-01:node:256",
            "lab-01:node:0",
            "lab-01:node:255",
        ] {
            assert!(bad.parse::<PeerSpec>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_peer_spec_refuses_host_one_as_the_hubs() {
        let error = "lab-01:node:1".parse::<PeerSpec>().unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("outside 2-254") && message.contains("the hub itself is .1"),
            "{message}"
        );
    }

    #[test]
    fn test_init_refuses_a_hub_that_has_been_set_up() {
        let lab = Lab::new();
        lab.run(&new_hub()).0.unwrap();
        let again = new_hub();
        let error = refused(lab.run(&again).0);
        let InitError::Conflicts(conflicts) = &error else {
            panic!("expected conflicts, got {error:?}");
        };
        assert_eq!(
            conflicts,
            &[Conflict {
                path: lab.db.display().to_string(),
                what: "a database that holds a hub's keys",
            }]
        );
        assert_eq!(again.take_calls(), []);
    }

    #[test]
    fn test_init_refuses_one_existing_path_and_names_it_and_what_it_is() {
        let cases = [
            (WG_CONF_PATH, "a WireGuard config"),
            (HUB_JSON, "a hub server config"),
            (ENGINE_MARKER, "an engine marker"),
        ];
        for (path, what) in cases {
            let lab = Lab::new();
            let host = new_hub().with_file(path, "x");
            let error = refused(lab.run(&host).0);
            assert_eq!(
                error.to_string(),
                format!(
                    "this is not a new hub: {path} is {what}. To start over, stop the services \
                     and remove those paths (for the database also its -wal and -shm files); to \
                     take over a gen.py hub, use `groupn-server import` instead"
                )
            );
            assert_untouched(&lab, &host);
        }
        let lab = Lab::new();
        let host = new_hub().with_dir(&lab.bundles());
        let error = refused(lab.run(&host).0);
        let message = error.to_string();
        assert!(
            message.starts_with(&format!(
                "this is not a new hub: {} is an existing bundle directory (init makes it new; \
                 or give another with --bundles).",
                lab.bundles()
            )),
            "{message}"
        );
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_refuses_all_its_conflicts_at_once_in_one_message() {
        let lab = Lab::new();
        lab.run(&new_hub()).0.unwrap();
        let host = new_hub()
            .with_file(WG_CONF_PATH, "x")
            .with_file(HUB_JSON, "x")
            .with_file(ENGINE_MARKER, "hub\n")
            .with_dir(&lab.bundles());
        let error = refused(lab.run(&host).0);
        let InitError::Conflicts(conflicts) = &error else {
            panic!("expected conflicts, got {error:?}");
        };
        let paths: Vec<_> = conflicts
            .iter()
            .map(|conflict| conflict.path.clone())
            .collect();
        assert_eq!(
            paths,
            [
                lab.db.display().to_string(),
                WG_CONF_PATH.to_owned(),
                HUB_JSON.to_owned(),
                ENGINE_MARKER.to_owned(),
                lab.bundles(),
            ]
        );
        let message = error.to_string();
        for conflict in conflicts {
            assert!(message.contains(&conflict.to_string()), "{message}");
        }
        assert_eq!(message.matches("To start over").count(), 1, "{message}");
        assert!(
            message.ends_with("use `groupn-server import` instead"),
            "{message}"
        );
        assert_eq!(host.take_calls(), []);
    }

    #[test]
    fn test_init_finds_no_conflict_on_a_new_hub() {
        let lab = Lab::new();
        let host = new_hub();
        assert!(refusal(read_checks(&lab.db, &host, &lab.options)).is_none());
        assert!(preflight(&lab.db, &host, &lab.options).is_ok());
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_reports_a_conflict_before_a_missing_prerequisite() {
        let lab = Lab::new();
        let host = new_hub()
            .without_file(PACKAGED)
            .with_file(WG_CONF_PATH, "x");
        assert!(matches!(
            refused(lab.run(&host).0),
            InitError::Conflicts(conflicts) if conflicts.len() == 1
        ));
    }

    #[test]
    fn test_init_refuses_a_hub_without_the_package_and_says_what_is_missing() {
        let lab = Lab::new();
        let host = new_hub().without_file(PACKAGED);
        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::MissingHubBinary));
        let message = error.to_string();
        assert!(
            message.contains(PACKAGED) && message.contains(MANUAL),
            "{message}"
        );
        assert_untouched(&lab, &host);

        let host = new_hub().without_file(COMPANION_UNIT_FILE);
        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::MissingCompanionUnit));
        let message = error.to_string();
        assert!(
            message.contains("/usr/lib/systemd/system") && message.contains(".deb"),
            "{message}"
        );
        assert_untouched(&lab, &host);

        let host = new_hub().without_wg();
        let error = refused(lab.run(&host).0);
        assert!(matches!(error, InitError::NoWireguard(_)));
        assert!(error.to_string().contains("wireguard-tools"));
        assert_untouched(&lab, &host);
    }

    #[test]
    fn test_init_whose_hub_check_fails_names_the_step_and_what_to_remove() {
        let lab = Lab::new();
        let host = new_hub().failing_hub_check("parsing hub.json: unknown field");
        let (result, lines) = lab.run(&host);
        let error = refused(result);
        let InitError::Failed(failure) = &error else {
            panic!("expected a failed step, got {error:?}");
        };
        let removable = failure.left.remove.clone();
        let (number, step, _, message) = failed(error);
        assert_eq!((number, step), (5, Step::CheckHubConfig));
        assert!(message.contains("[5/19] run the hub binary"), "{message}");
        assert!(message.contains("unknown field"), "{message}");
        assert!(message.contains("now exists: "), "{message}");
        let db = lab.db.display().to_string();
        assert_eq!(removable.len(), 3);
        for what in [db.as_str(), WG_CONF_PATH, HUB_JSON] {
            assert!(message.contains(what), "{what}: {message}");
        }
        assert!(!message.contains(ENGINE_MARKER), "{message}");
        assert!(!message.contains("stopped and disabled"), "{message}");
        assert!(lines.iter().all(|line| !line.contains("stopping")));
        assert!(
            host.take_calls()
                .iter()
                .all(|call| !matches!(call, Call::Unit(..)))
        );
        assert!(host.file(HUB_UNIT_PATH).is_none() && host.file(ENGINE_MARKER).is_none());
    }

    #[test]
    fn test_init_that_cannot_start_the_hub_stops_what_it_started() {
        let lab = Lab::new();
        let host = new_hub().failing_unit(UnitAction::Start, HUB_UNIT);
        let (result, lines) = lab.run(&host);
        let (number, step, _, message) = failed(refused(result));
        assert_eq!(
            (number, step),
            (16, Step::Unit(UnitAction::Start, HUB_UNIT.to_owned()))
        );
        assert!(
            message.contains("[16/19] systemctl start groupn-hub.service"),
            "{message}"
        );
        assert!(
            message.contains("stopped and disabled: groupn-hub.service, wg-quick@wg0.service"),
            "{message}"
        );
        assert!(lines.contains(&"stopping the units init started".to_owned()));

        let calls = host.take_calls();
        let after_reload = calls
            .iter()
            .position(|call| *call == Call::DaemonReload)
            .unwrap();
        assert_eq!(
            calls[after_reload..],
            [
                Call::DaemonReload,
                unit(UnitAction::Enable, WG_QUICK_UNIT),
                unit(UnitAction::Start, WG_QUICK_UNIT),
                unit(UnitAction::Enable, HUB_UNIT),
                unit(UnitAction::Stop, HUB_UNIT),
                unit(UnitAction::Disable, HUB_UNIT),
                unit(UnitAction::Stop, WG_QUICK_UNIT),
                unit(UnitAction::Disable, WG_QUICK_UNIT),
            ]
        );
        assert!(START_ORDER.iter().all(|unit| !host.is_active(unit)));
    }

    #[test]
    fn test_init_whose_hub_never_answers_stops_every_unit_it_started() {
        let lab = Lab::new();
        let host = new_hub().inert_unit(HUB_UNIT);
        let (result, _) = lab.run(&host);
        let (number, step, _, message) = failed(refused(result));
        assert_eq!((number, step), (19, Step::WaitReady { port: 443 }));
        assert!(
            message.contains("groupn-hub.service is not active"),
            "{message}"
        );
        assert_eq!(host.state_reads(HUB_UNIT), 3);
        let calls = host.take_calls();
        assert_eq!(
            calls[calls.len() - 6..],
            [
                unit(UnitAction::Stop, COMPANION_UNIT),
                unit(UnitAction::Disable, COMPANION_UNIT),
                unit(UnitAction::Stop, HUB_UNIT),
                unit(UnitAction::Disable, HUB_UNIT),
                unit(UnitAction::Stop, WG_QUICK_UNIT),
                unit(UnitAction::Disable, WG_QUICK_UNIT),
            ]
        );
        assert!(START_ORDER.iter().all(|unit| !host.is_active(unit)));
    }

    #[test]
    fn test_init_whose_hub_crashes_after_start_fails_at_once() {
        let lab = Lab::new();
        let patient = Patience {
            tries: 20,
            interval: Duration::ZERO,
        };
        let host = new_hub().with_unit_states(HUB_UNIT, &[UnitState::Failed]);
        let result = init(&lab.db, &host, &lab.options, NOW, patient, &|_| {});
        let (_, step, _, message) = failed(refused(result));
        assert_eq!(step, Step::WaitReady { port: 443 });
        assert!(
            message.contains("groupn-hub.service is failed"),
            "{message}"
        );
        assert_eq!(host.state_reads(HUB_UNIT), 1);
    }

    #[test]
    fn test_init_can_run_again_once_what_a_failure_names_is_removed() {
        let lab = Lab::new();
        let host = new_hub().failing_unit(UnitAction::Start, HUB_UNIT);
        let error = refused(lab.run(&host).0);
        let InitError::Failed(failure) = &error else {
            panic!("expected a failed step, got {error:?}");
        };
        let named = failure.left.remove.clone();
        assert_eq!(named.len(), 5, "{named:?}");
        let message = error.to_string();
        for what in &named {
            assert!(message.contains(what.as_str()), "{what}");
        }

        let InitError::Conflicts(conflicts) = refused(lab.run(&host).0) else {
            panic!("expected conflicts");
        };
        assert_eq!(conflicts.len(), named.len());
        for conflict in &conflicts {
            assert!(
                named.iter().any(|what| what.starts_with(&conflict.path)),
                "{conflict}"
            );
        }

        let mut host = host;
        for what in named {
            host = if what.starts_with(&lab.db.display().to_string()) {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = fs::remove_file(format!("{}{suffix}", lab.db.display()));
                }
                host
            } else if what == lab.bundles() {
                host.without_dir(&what)
            } else {
                host.without_file(&what)
            };
        }
        let host = host.without_dir(&lab.bundle_path("phone-03"));
        preflight(&lab.db, &host, &lab.options).unwrap();

        let leftover_unit = host.file(HUB_UNIT_PATH).unwrap();
        let fresh = new_hub().with_file(HUB_UNIT_PATH, &leftover_unit);
        let done = lab.run(&fresh).0.unwrap();
        assert!(done.started);
        check_installed(&mut lab.conn(), &fresh).unwrap();
    }
}
