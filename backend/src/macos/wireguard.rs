//! The WireGuard interface on macOS: a utun the agent opens and hands to wireguard-go
//! (`WG_TUN_FD`), configured over wireguard-go's UAPI socket. The agent sets the utun's address,
//! MTU and routes itself, and keeps its own copy of the utun until `down`.
//!
//! wireguard-go stopping on its own is reported as [`Event::TunLost`], whose recovery calls `up`
//! again: a restarted wireguard-go would come back with no key. A crashed agent leaves
//! wireguard-go running with the key; [`WireGuard::sweep`] stops it by the pid file.
//!
//! An agent restarted for an upgrade leaves wireguard-go running instead
//! ([`WireGuard::hand_over`]; launchd lets it outlive the agent with `AbandonProcessGroup`), so the
//! utun keeps its address, routes and peer session, and the next run takes it over
//! ([`WireGuard::adopt`]).
//!
//! Each connected hub has a wireguard-go and utun of its own, by slot (v0.3 M2.1); slot 0 keeps
//! 0.2.x's pid and hand-over files, slot n adds `-<n>` to their names.

use std::{
    fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use router::{
    Event, Network,
    socket2::{Domain, Protocol, Socket, Type},
};
use shared::{
    Ipv4Network, Overlay, Timestamp,
    tunnel::{LinkSpec, Slot},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::{Child, Command},
    sync::{Mutex, mpsc, oneshot},
    task::{JoinHandle, spawn_blocking},
    time::{Instant, sleep, timeout},
};
use tun_rs::{DeviceBuilder, SyncDevice};

use super::{direct, platform::exists, sys};
use crate::{
    bsd_routes::Route,
    overlay::{RoutePolicy, subnet_routes},
    uapi,
};

/// Where wireguard-go puts its UAPI socket, `<utun>.sock`.
const UAPI_DIR: &str = "/var/run/wireguard";
/// The hub's discard port, which the nudge goes to.
const DISCARD_PORT: u16 = 9;
const PID_FILE: &str = "wireguard-go.pid";
/// What a hand-over leaves for the next run: wireguard-go's pid and its utun.
const HANDOVER_FILE: &str = "wireguard-go.handover";

/// `slot`'s name for the file named `first` in slot 0: `wireguard-go-2.pid` for slot 2.
fn slot_file(first: &str, slot: Slot) -> String {
    match (slot.index(), first.split_once('.')) {
        (0, _) | (_, None) => first.to_owned(),
        (index, Some((stem, extension))) => format!("{stem}-{index}.{extension}"),
    }
}
/// How often a wireguard-go taken over, which is no child of this run, is checked.
const ADOPTED_POLL: Duration = Duration::from_secs(1);
/// The descriptor number the utun has in wireguard-go.
const TUN_FD: i32 = 3;
/// How long wireguard-go may take to open its socket, and to answer on it.
const START_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);
/// wireguard-go's log starts over at the next `up` once it is this large.
const LOG_LIMIT: u64 = 8 << 20;

/// Where wireguard-go and its files are.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The wireguard-go binary.
    pub program: PathBuf,
    /// The folder of the pid file, which a reboot clears.
    pub state_dir: PathBuf,
    /// wireguard-go's output.
    pub log_file: PathBuf,
}

/// Why WireGuard could not be brought up or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("{what} failed")]
    System {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    /// Another interface has this device's overlay address, such as the WireGuard app's tunnel.
    #[error("{address} is already on {interface}")]
    AddressTaken { address: IpAddr, interface: String },
    #[error("wireguard-go refused the configuration (errno {0})")]
    Refused(i64),
}

impl Error {
    pub(super) fn system(what: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::System { what, source }
    }
}

/// The interface's state and the hub's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub up: bool,
    pub mtu: Option<u16>,
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// WireGuard on macOS through wireguard-go, run on the tokio runtime it is called on.
#[derive(Debug)]
pub struct WireGuard {
    settings: Settings,
    events: mpsc::Sender<Event>,
    slot: Slot,
    // One change at a time: `up` replaces what `down` removes.
    running: Mutex<Option<Running>>,
}

/// A wireguard-go that is up.
struct Running {
    name: String,
    /// This run's copy of the utun; `None` for a wireguard-go taken over from an earlier run.
    device: Option<SyncDevice>,
    pid: Option<u32>,
    /// What the utun was set up with, which a hand-over file keeps for the next run.
    routes: RoutePolicy,
    stop: oneshot::Sender<Stop>,
    watch: JoinHandle<()>,
}

/// How the watch of a wireguard-go ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// Stops wireguard-go.
    Terminate,
    /// Leaves it running for the next run of the agent.
    Leave,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl WireGuard {
    /// The first slot's WireGuard. `events` gets [`Event::TunLost`] when wireguard-go stops on
    /// its own.
    pub fn new(settings: Settings, events: mpsc::Sender<Event>) -> Self {
        Self {
            settings,
            events,
            slot: Slot::FIRST,
            running: Mutex::default(),
        }
    }

    /// The WireGuard of `slot`, with the same program, folders and events.
    #[must_use]
    pub fn at(&self, slot: Slot) -> Self {
        Self {
            settings: self.settings.clone(),
            events: self.events.clone(),
            slot,
            running: Mutex::default(),
        }
    }

    /// The slot this WireGuard belongs to.
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// Brings WireGuard up as `link` says with every route, replacing what is up.
    ///
    /// # Errors
    /// Returns why it could not be started or set up; nothing of it is left then.
    pub async fn up(&self, link: &LinkSpec) -> Result<(), Error> {
        self.up_with(link, RoutePolicy::Full).await
    }

    /// Brings WireGuard up as `link` and `routes` say, replacing what is up: wireguard-go
    /// and its utun are stopped and made again, which is also how a change of policy is made.
    /// With [`RoutePolicy::PinnedOnly`] the utun holds the overlay address as a `/32` pointing
    /// at itself and no `route(8)` entry is added; wireguard-go's UAPI `allowed_ip` makes no
    /// route. The routes of a utun go when it closes, so `down` and a crash's sweep (which stops
    /// wireguard-go and so closes the utun) leave nothing of either policy.
    ///
    /// # Errors
    /// Returns why it could not be started or set up; nothing of it is left then.
    pub async fn up_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), Error> {
        let mut running = self.running.lock().await;
        if let Some(old) = running.take() {
            self.stop(old).await;
        }
        let address = link.address;
        if let Some(interface) = holder_of(address)? {
            return Err(Error::AddressTaken {
                address: IpAddr::V4(address),
                interface,
            });
        }
        let device = spawn_blocking(move || open_utun(address, routes))
            .await
            .map_err(|error| Error::system("opening the utun")(io::Error::other(error)))?
            .map_err(Error::system("opening the utun"))?;
        let name = device.name().map_err(Error::system("naming the utun"))?;
        let child = self.spawn(&device)?;
        let pid = child.id();
        if let Some(pid) = pid {
            self.save_pid(pid);
        }
        let (stop, stopped) = oneshot::channel();
        let watch = tokio::spawn(watch(child, stopped, self.events.clone()));
        let started = Running {
            name,
            device: Some(device),
            pid,
            routes,
            stop,
            watch,
        };
        match set_up(&started, link).await {
            Ok(()) => {
                tracing::info!(utun = %started.name, %address, "WireGuard is up");
                *running = Some(started);
                Ok(())
            }
            Err(error) => {
                self.stop(started).await;
                Err(error)
            }
        }
    }

    /// Sends the hub one datagram through the utun, to its discard port. wgframe's stream was
    /// just replaced, and the hub's WireGuard keeps sending to the old stream's endpoint until a
    /// packet from this device shows it the new one (M0.4 measured 15 s of silence without it).
    ///
    /// # Errors
    /// Returns why the utun or the socket failed; WireGuard not up is
    /// [`io::ErrorKind::NotFound`].
    pub async fn nudge(&self, overlay: Overlay) -> io::Result<()> {
        let name = self
            .running
            .lock()
            .await
            .as_ref()
            .map(|running| running.name.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "WireGuard is not up"))?;
        let index = NonZeroU32::new(sys::interface_index(&name)?);
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.bind_device_by_index_v4(index)?;
        let hub = SocketAddr::from((overlay.server_address(), DISCARD_PORT));
        socket.send_to(&[0], &hub.into())?;
        Ok(())
    }

    /// Takes WireGuard down; nothing to take down is no error.
    ///
    /// # Errors
    /// Never; the signature matches the other platforms'.
    pub async fn down(&self) -> Result<(), Error> {
        if let Some(running) = self.running.lock().await.take() {
            self.stop(running).await;
        }
        Ok(())
    }

    /// Leaves wireguard-go running with its utun for the next run of the agent, which takes it
    /// over with [`adopt`](Self::adopt). Returns whether one was left; nothing up is no error.
    ///
    /// # Errors
    /// Returns why the hand-over file could not be written; wireguard-go is stopped then.
    pub async fn hand_over(&self) -> Result<bool, Error> {
        let Some(running) = self.running.lock().await.take() else {
            return Ok(false);
        };
        let Some(pid) = running.pid else {
            self.stop(running).await;
            return Ok(false);
        };
        let written = fs::write(
            self.handover_path(),
            handover_line(pid, &running.name, running.routes),
        );
        if let Err(error) = written {
            self.stop(running).await;
            return Err(Error::system("writing the hand-over file")(error));
        }
        let _ = running.stop.send(Stop::Leave);
        if let Err(error) = running.watch.await {
            tracing::warn!(%error, "watching wireguard-go failed");
        }
        tracing::info!(utun = %running.name, pid, "left WireGuard up for the next run");
        Ok(true)
    }

    /// Takes over the wireguard-go an earlier run handed over, when it still runs this program
    /// with `link`'s key and first peer. Returns whether it was taken over; `up` starts one
    /// otherwise. The hand-over file is used once.
    ///
    /// # Errors
    /// Returns why the hand-over file could not be read.
    pub async fn adopt(&self, link: &LinkSpec) -> Result<bool, Error> {
        self.adopt_with(link, RoutePolicy::Full).await
    }

    /// As [`adopt`](Self::adopt), for a wireguard-go set up with `routes`: one set up with the
    /// other policy (the hand-over file says which; an older file means `Full`) is stopped and
    /// not taken over.
    ///
    /// # Errors
    /// Returns why the hand-over file could not be read.
    pub async fn adopt_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, Error> {
        let mut running = self.running.lock().await;
        let path = self.handover_path();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(Error::system("reading the hand-over file")(error)),
        };
        remove_file(&path);
        let Some((pid, name, made_with)) = handed_over(&text) else {
            return Ok(false);
        };
        let ours = sys::executable(pid).is_some_and(|program| program == self.settings.program);
        let set = ours
            && made_with == routes
            && ask(&name, uapi::GET_REQUEST)
                .await
                .is_ok_and(|reply| uapi::set_for(link, &reply));
        if !set {
            tracing::info!(utun = %name, pid, "the wireguard-go handed over is gone or changed");
            // It would hold the overlay address that `up` needs.
            if ours {
                stop_pid(pid).await;
            }
            return Ok(false);
        }
        let (stop, stopped) = oneshot::channel();
        let watch = tokio::spawn(watch_adopted(pid, stopped, self.events.clone()));
        tracing::info!(utun = %name, pid, "took over the WireGuard the last run handed over");
        *running = Some(Running {
            name,
            device: None,
            pid: Some(pid),
            routes,
            stop,
            watch,
        });
        Ok(true)
    }

    /// Stops the wireguard-go a crashed run left, by its pid file, if that process is still a
    /// wireguard-go of this program.
    ///
    /// # Errors
    /// Returns why the pid file could not be read.
    pub async fn sweep(&self) -> Result<(), Error> {
        let _running = self.running.lock().await;
        let path = self.pid_path();
        let pid = match fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<u32>().ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(Error::system("reading the pid file")(error)),
        };
        if let Some(pid) = pid
            && sys::executable(pid).is_some_and(|path| path == self.settings.program)
        {
            stop_pid(pid).await;
            tracing::info!(pid, "swept the wireguard-go a crash left");
        }
        remove_file(&path);
        Ok(())
    }

    /// Reads the interface's state and the hub's counters.
    ///
    /// # Errors
    /// Returns why wireguard-go could not be asked.
    pub async fn stats(&self) -> Result<Stats, Error> {
        let running = self.running.lock().await;
        let Some(running) = running.as_ref() else {
            return Ok(Stats::default());
        };
        let mtu = running.device.as_ref().and_then(|device| device.mtu().ok());
        let reply = ask(&running.name, uapi::GET_REQUEST)
            .await
            .map_err(Error::system("asking wireguard-go"))?;
        let counters = uapi::peer_counters(&reply);
        Ok(Stats {
            up: !running.watch.is_finished(),
            mtu,
            latest_handshake: counters.latest_handshake,
            received_bytes: counters.received_bytes,
            sent_bytes: counters.sent_bytes,
        })
    }

    fn spawn(&self, device: &SyncDevice) -> Result<Child, Error> {
        let log = open_log(&self.settings.log_file).map_err(Error::system("opening the log"))?;
        let errors = log.try_clone().map_err(Error::system("opening the log"))?;
        let utun = device.as_raw_fd();
        let mut command = Command::new(&self.settings.program);
        command
            .args(["-f", "utun"])
            .env("WG_TUN_FD", TUN_FD.to_string())
            .env("LOG_LEVEL", "error")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(errors)
            // A hand-over leaves it running; a run that ends without `down` leaves it to the
            // next start's sweep, by the pid file.
            .kill_on_drop(false);
        // SAFETY: the closure calls only dup2 and fcntl, which are async-signal-safe, and
        // touches no memory of the parent.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(utun, TUN_FD) < 0 || libc::fcntl(TUN_FD, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command
            .spawn()
            .map_err(Error::system("starting wireguard-go"))
    }

    async fn stop(&self, running: Running) {
        let _ = running.stop.send(Stop::Terminate);
        if let Err(error) = running.watch.await {
            tracing::warn!(%error, "watching wireguard-go failed");
        }
        drop(running.device);
        remove_file(&self.pid_path());
        tracing::info!(utun = %running.name, "WireGuard is down");
    }

    fn pid_path(&self) -> PathBuf {
        self.settings.state_dir.join(slot_file(PID_FILE, self.slot))
    }

    fn handover_path(&self) -> PathBuf {
        self.settings
            .state_dir
            .join(slot_file(HANDOVER_FILE, self.slot))
    }

    fn save_pid(&self, pid: u32) {
        let saved = fs::create_dir_all(&self.settings.state_dir)
            .and_then(|()| fs::write(self.pid_path(), format!("{pid}\n")));
        if let Err(error) = saved {
            tracing::warn!(%error, "writing wireguard-go's pid file failed; a crash would leave it");
        }
    }
}

/// The interface that has `address`, if one does. A LAN direct link has its hub's utun's address
/// too and is passed over.
pub(super) fn holder_of(address: Ipv4Addr) -> Result<Option<String>, Error> {
    Ok(sys::ipv4_addresses()
        .map_err(Error::system("reading this machine's addresses"))?
        .into_iter()
        .find(|(interface, held)| *held == address && !direct::is_direct_link(interface))
        .map(|(interface, _)| interface))
}

/// A utun with the overlay address, pointing at itself as wg-quick sets it, and no routes. The
/// prefix length is the policy's: a `/32` leaves nothing for the overlay to be routed by.
fn open_utun(address: Ipv4Addr, policy: RoutePolicy) -> io::Result<SyncDevice> {
    DeviceBuilder::new()
        .ipv4(address, policy.address_prefix_len(), Some(address))
        .associate_route(false)
        .build_sync()
}

/// Waits for wireguard-go's socket, configures it, then sets the MTU (wireguard-go sets a
/// passed utun to its default at start) and the routes.
async fn set_up(running: &Running, link: &LinkSpec) -> Result<(), Error> {
    let socket = socket_path(&running.name);
    let deadline = Instant::now() + START_TIMEOUT;
    while !socket.exists() {
        if running.watch.is_finished() {
            return Err(Error::system("starting wireguard-go")(io::Error::other(
                "it stopped at once; see its log",
            )));
        }
        if Instant::now() > deadline {
            return Err(Error::system("starting wireguard-go")(
                io::ErrorKind::TimedOut.into(),
            ));
        }
        sleep(POLL).await;
    }
    let reply = ask(&running.name, &uapi::set_request(link))
        .await
        .map_err(Error::system("configuring wireguard-go"))?;
    match uapi::errno(&reply) {
        Some(0) => {}
        Some(errno) => return Err(Error::Refused(errno)),
        None => {
            return Err(Error::system("configuring wireguard-go")(io::Error::other(
                "no errno in the reply",
            )));
        }
    }
    if let Some(device) = &running.device {
        device
            .set_mtu(link.mtu)
            .map_err(Error::system("setting the MTU"))?;
    }
    for route in routes(link, &running.name, running.routes) {
        let args = route.args();
        let mut command = vec!["-n", "add"];
        command.extend(args.iter().map(String::as_str));
        match sys::run("route", &command) {
            // A phone that is direct on the LAN has its route there, and gets this one when it
            // goes back to the hub path.
            Err(error) if route.mtu.is_some() && direct::any_open() && exists(&error) => {}
            added => added.map(drop).map_err(Error::system("adding a route"))?,
        }
    }
    Ok(())
}

/// The routes on the utun: the overlay, the published subnets, then each phone at the app MTU,
/// as gen.py's PostUp has them. None under [`RoutePolicy::PinnedOnly`].
pub(crate) fn routes(link: &LinkSpec, utun: &str, policy: RoutePolicy) -> Vec<Route> {
    if !policy.installs_routes() {
        return Vec::new();
    }
    let networks = std::iter::once(link.overlay.network())
        .chain(subnet_routes(link, policy))
        .map(|network| Route::on_interface(network_of(&network), utun));
    let phones = link.capped.iter().map(|&address| Route {
        mtu: Some(u32::from(link.capped_mtu)),
        ..Route::on_interface(
            Network {
                address: IpAddr::V4(address),
                prefix_len: 32,
            },
            utun,
        )
    });
    networks.chain(phones).collect()
}

fn network_of(network: &Ipv4Network) -> Network {
    Network {
        address: IpAddr::V4(network.network()),
        prefix_len: network.prefix_len(),
    }
}

fn socket_path(utun: &str) -> PathBuf {
    Path::new(UAPI_DIR).join(format!("{utun}.sock"))
}

/// Sends one request on wireguard-go's socket and returns the reply.
async fn ask(utun: &str, request: &str) -> io::Result<String> {
    timeout(START_TIMEOUT, async {
        let mut stream = UnixStream::connect(socket_path(utun)).await?;
        stream.write_all(request.as_bytes()).await?;
        let mut reply = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream.read(&mut chunk).await?;
            if read == 0 {
                break;
            }
            reply.extend_from_slice(&chunk[..read]);
            if uapi::is_complete(&String::from_utf8_lossy(&reply)) {
                break;
            }
        }
        String::from_utf8(reply).map_err(io::Error::other)
    })
    .await
    .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

/// Runs until wireguard-go stops, reporting it as a lost TUN, or until asked to stop it or leave
/// it running.
async fn watch(mut child: Child, stop: oneshot::Receiver<Stop>, events: mpsc::Sender<Event>) {
    tokio::select! {
        status = child.wait() => {
            match status {
                Ok(status) => tracing::warn!(%status, "wireguard-go stopped"),
                Err(error) => tracing::warn!(%error, "waiting for wireguard-go failed"),
            }
            let _ = events.try_send(Event::TunLost);
        }
        asked = stop => {
            if asked == Ok(Stop::Leave) {
                return;
            }
            if let Some(pid) = child.id() {
                let _ = sys::signal(pid, libc::SIGTERM);
            }
            if timeout(STOP_TIMEOUT, child.wait()).await.is_err() {
                tracing::warn!("wireguard-go did not stop; killing it");
                let _ = child.kill().await;
            }
        }
    }
}

/// As [`watch`], for a wireguard-go taken over from an earlier run, which is no child of this
/// one: it is checked by its pid.
async fn watch_adopted(pid: u32, mut stop: oneshot::Receiver<Stop>, events: mpsc::Sender<Event>) {
    loop {
        tokio::select! {
            asked = &mut stop => {
                if asked != Ok(Stop::Leave) {
                    stop_pid(pid).await;
                }
                return;
            }
            () = sleep(ADOPTED_POLL) => {
                if sys::executable(pid).is_none() {
                    tracing::warn!(pid, "wireguard-go stopped");
                    let _ = events.try_send(Event::TunLost);
                    return;
                }
            }
        }
    }
}

/// The hand-over file's content: the pid, the utun and how it was set up.
fn handover_line(pid: u32, utun: &str, routes: RoutePolicy) -> String {
    format!("{pid} {utun} {}\n", routes.as_str())
}

/// The pid, utun and policy a hand-over file names; a file of an older run has no policy, which
/// is `Full`.
fn handed_over(text: &str) -> Option<(u32, String, RoutePolicy)> {
    let mut fields = text.split_whitespace();
    let (pid, name) = (fields.next()?, fields.next()?);
    let routes = match fields.next() {
        Some(word) => word.parse().ok()?,
        None => RoutePolicy::Full,
    };
    let valid = name.strip_prefix("utun")?.parse::<u32>().is_ok();
    Some((pid.parse().ok()?, valid.then(|| name.to_owned())?, routes))
}

/// Stops a process this run did not start: SIGTERM, then SIGKILL after [`STOP_TIMEOUT`].
async fn stop_pid(pid: u32) {
    if sys::signal(pid, libc::SIGTERM).is_err() {
        return;
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    while sys::executable(pid).is_some() {
        if Instant::now() > deadline {
            let _ = sys::signal(pid, libc::SIGKILL);
            return;
        }
        sleep(POLL).await;
    }
}

/// Opens the log for appending, starting it over when it has grown past [`LOG_LIMIT`].
fn open_log(path: &Path) -> io::Result<fs::File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let large = fs::metadata(path).is_ok_and(|metadata| metadata.len() > LOG_LIMIT);
    fs::OpenOptions::new()
        .create(true)
        .append(!large)
        .write(true)
        .truncate(large)
        .open(path)
}

fn remove_file(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(%error, path = %path.display(), "removing a file failed"),
    }
}

#[cfg(test)]
mod tests {
    use shared::{
        ClientProfile, DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId,
        VlessUuid, WgPrivateKey, WgPublicKey,
    };

    use super::*;

    fn link() -> LinkSpec {
        LinkSpec::hub(&profile(), Slot::FIRST)
    }

    fn profile() -> ClientProfile {
        ClientProfile {
            peer: Peer::new(
                "mac".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(200).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([7; 32]),
            vless_uuid: VlessUuid::from_bytes([1; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(203, 0, 113, 10),
                reality_sni: "example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: ShortId::from_bytes([2; 8]),
                wg_public_key: WgPublicKey::from_bytes([9; 32]),
                reality_port: 443,
            },
            cdn: None,
            lan_routes: vec![
                "10.66.0.0/24".parse().unwrap(),
                "192.168.240.0/24".parse().unwrap(),
            ],
            app_hosts: vec![HostNumber::new(30).unwrap()],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay: Overlay::DEFAULT,
        }
    }

    #[test]
    fn test_routes_are_the_overlay_subnets_then_phones_at_their_mtu() {
        let lines: Vec<String> = routes(&link(), "utun7", RoutePolicy::Full)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            lines,
            [
                "-net 10.66.0.0/24 -interface utun7",
                "-net 192.168.240.0/24 -interface utun7",
                "-host 10.66.0.30 -interface utun7 -mtu 9000",
            ]
        );
    }

    #[test]
    fn test_pinned_only_utun_has_no_routes() {
        assert!(routes(&link(), "utun7", RoutePolicy::PinnedOnly).is_empty());
    }

    #[test]
    fn test_slots_past_the_first_name_their_files_apart() {
        assert_eq!(slot_file(PID_FILE, Slot::FIRST), "wireguard-go.pid");
        assert_eq!(
            slot_file(HANDOVER_FILE, Slot::new(2).unwrap()),
            "wireguard-go-2.handover"
        );
    }

    #[test]
    fn test_socket_path_is_named_after_the_utun() {
        assert_eq!(
            socket_path("utun7"),
            PathBuf::from("/var/run/wireguard/utun7.sock")
        );
    }

    #[test]
    fn test_handed_over_reads_a_pid_and_a_utun() {
        let full = Some((812, "utun6".to_owned(), RoutePolicy::Full));
        assert_eq!(handed_over("812 utun6\n"), full);
        assert_eq!(handed_over("812 en0\n"), None);
        assert_eq!(handed_over("812 utun\n"), None);
        assert_eq!(handed_over("x utun6\n"), None);
        assert_eq!(handed_over(""), None);
    }

    #[test]
    fn test_handover_file_keeps_the_route_policy() {
        for policy in [RoutePolicy::Full, RoutePolicy::PinnedOnly] {
            let line = handover_line(812, "utun6", policy);
            assert_eq!(handed_over(&line), Some((812, "utun6".to_owned(), policy)));
        }
        assert_eq!(handed_over("812 utun6 everything\n"), None);
    }

    #[tokio::test]
    async fn test_adopt_without_a_hand_over_takes_nothing_and_hand_over_without_up_is_no_error() {
        let dir = std::env::temp_dir().join(format!("groupn-wg-adopt-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (events, _received) = mpsc::channel(1);
        let wireguard = WireGuard::new(
            Settings {
                program: PathBuf::from("/nonexistent/wireguard-go"),
                state_dir: dir.clone(),
                log_file: dir.join("wireguard-go.log"),
            },
            events,
        );
        assert!(!wireguard.adopt(&link()).await.unwrap());
        assert!(!wireguard.hand_over().await.unwrap());
        assert!(!dir.join(HANDOVER_FILE).exists());

        fs::write(
            dir.join(HANDOVER_FILE),
            format!("{} utun99\n", std::process::id()),
        )
        .unwrap();
        assert!(!wireguard.adopt(&link()).await.unwrap(), "not this program");
        assert!(!dir.join(HANDOVER_FILE).exists(), "used once");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn test_sweep_without_a_pid_file_does_nothing() {
        let dir = std::env::temp_dir().join(format!("groupn-wg-sweep-{}", std::process::id()));
        let (events, _received) = mpsc::channel(1);
        let wireguard = WireGuard::new(
            Settings {
                program: PathBuf::from("/nonexistent/wireguard-go"),
                state_dir: dir.clone(),
                log_file: dir.join("wireguard-go.log"),
            },
            events,
        );
        wireguard.sweep().await.unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(PID_FILE), format!("{}\n", std::process::id())).unwrap();
        wireguard.sweep().await.unwrap();
        assert!(!dir.join(PID_FILE).exists(), "the pid file is removed");
        fs::remove_dir(&dir).unwrap();
    }
}
