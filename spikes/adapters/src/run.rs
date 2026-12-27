//! `run`: a small agent. WireGuard comes up from a lab bundle with its routes removed, the
//! transport dials the hub from the adapter the spike chooses, wgframe carries WireGuard through
//! it, and the router follows a control file's profile and pins. Every adapter change, switch and
//! handshake is logged with its UTC time, to be read against the hub's probe.
//!
//! `run --bundle <file> --control <file> [--seconds 600] [--stop-file <file>] [--dlls <dir>]
//! [--routes strip|keep] [--nudge yes]`: `keep` leaves WireGuard's overlay routes, as the LAN
//! profile has them, for the failover runs; `nudge` sends the hub a datagram through WireGuard
//! after each new stream.
//!
//! The control file, read every 500 ms:
//!
//! ```text
//! profile internet|off
//! prefer <id|name>,<id|name>
//! pin <address> <port>
//! ```

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use overlay_core::{Mode, TransportConfig};
use router::Router;
use shared::{
    ClientProfile, Exit, Timestamp,
    bundle::BundleFile,
    method::LOCAL_FRAME_UDP_PORT,
    tunnel::{LinkSpec, Slot},
};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::{
    sync::mpsc,
    time::{interval, sleep_until, timeout},
};
use tracing::{info, warn};
use transport::{Bind, Client, DIAL_TIMEOUT, Event};

use crate::{
    adapters::{self, Adapter, OVERLAY},
    args::Args,
    bind::{Order, bind_v4},
    pin::{Pin, Pinned, Pins, lock, plan},
    vpn::{FrameUpstream, VpnExit},
};

const CONTROL_POLL: Duration = Duration::from_millis(500);
/// The discard port: the hub drops the nudge, after its WireGuard has seen it.
const DISCARD_PORT: u16 = 9;
const TICK: Duration = Duration::from_secs(1);
/// How long an adapter whose exit did not answer is passed over.
const AVOID_FOR: Duration = Duration::from_secs(10);
/// How long a liveness probe of the exit may take before its adapter counts as dead.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the WireGuard adapter may take to appear after it is made.
const ADAPTER_WAIT: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
const WIREGUARD_NAME: &str = "groupn";
#[cfg(windows)]
const WIREGUARD_NAME: &str = "GrouPN";
/// A pin's route on WireGuard: far above the router TUN's, so it serves bound sockets only.
#[cfg(windows)]
const PIN_METRIC: u32 = 9000;

#[cfg(target_os = "linux")]
type Backend = backend::linux::TunPlatform;
#[cfg(windows)]
type Backend = backend::windows::TunPlatform;
#[cfg(target_os = "linux")]
type WireGuard = backend::linux::WireGuard;
#[cfg(windows)]
type WireGuard = backend::windows::WireGuard;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Control {
    mode: Mode,
    prefer: Vec<String>,
    pins: Vec<Pin>,
}

fn read_control(path: &Path) -> Result<Control> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut control = Control {
        mode: Mode::Off,
        prefer: Vec::new(),
        pins: Vec::new(),
    };
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [] => {}
            ["profile", "internet"] => control.mode = Mode::Internet,
            ["profile", "off"] => control.mode = Mode::Off,
            ["prefer", list] => {
                control.prefer = list.split(',').map(str::to_owned).collect();
            }
            ["pin", address, port] => control.pins.push(Pin {
                address: address.parse()?,
                port: port.parse()?,
            }),
            _ => bail!("control line {line:?} is not understood"),
        }
    }
    Ok(control)
}

/// # Errors
/// Bad options, or WireGuard, the TUN or the watch could not be set up.
pub fn run(args: &Args) -> Result<()> {
    let bundle = args.path("bundle")?;
    let control = args.path("control")?;
    let seconds: u64 = args.or("seconds", 600)?;
    let stop_file = args.text("stop-file").map(PathBuf::from);
    let strip = match args.text("routes") {
        None | Some("strip") => true,
        Some("keep") => false,
        Some(other) => bail!("--routes {other:?}: strip or keep"),
    };
    let nudge = args.text("nudge") == Some("yes");
    let probe_every = Duration::from_secs(args.or("probe-secs", 0)?);
    let dlls = match args.text("dlls") {
        Some(dlls) => PathBuf::from(dlls),
        None => std::env::current_exe()?
            .parent()
            .context("the executable has no folder")?
            .to_path_buf(),
    };
    let bytes = fs::read(&bundle).with_context(|| format!("reading {}", bundle.display()))?;
    let profile = BundleFile::read(&bytes).map_err(|_| anyhow!("not a bundle"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let (mut agent, mut exit_events) =
            Agent::start(profile, control, &dlls, strip, nudge).await?;
        agent.probe_every = probe_every;
        let outcome = agent.serve(deadline, stop_file, &mut exit_events).await;
        agent.stop().await;
        outcome
    })
}

struct Agent {
    profile: ClientProfile,
    config: TransportConfig,
    client: Client,
    wireguard: WireGuard,
    router: Router<Pinned<Backend>, VpnExit>,
    pins: Pins,
    control_path: PathBuf,
    control: Control,
    adapters: Vec<Adapter>,
    current: Option<Adapter>,
    connected: bool,
    avoid: Vec<(String, Instant)>,
    handshake: Option<Timestamp>,
    /// How often the exit is probed on its adapter; zero for never.
    probe_every: Duration,
    last_probe: Instant,
}

impl Agent {
    async fn start(
        profile: ClientProfile,
        control_path: PathBuf,
        dlls: &Path,
        strip: bool,
        nudge: bool,
    ) -> Result<(Self, mpsc::Receiver<Event>)> {
        let control = read_control(&control_path)?;
        let wireguard = wireguard(dlls);
        wireguard
            .up(&LinkSpec::hub(&profile, Slot::FIRST))
            .await
            .context("WireGuard did not come up")?;
        if strip {
            strip_routes(&profile);
        }
        let wireguard_index = wireguard_index().await?;
        info!(index = wireguard_index, strip, "WireGuard is up");
        pin_routes(&[], &control.pins);

        let (exit_events, exit_events_rx) = mpsc::channel(16);
        let client = Client::new(Some(exit_events));
        let pins: Pins = Arc::new(Mutex::new(control.pins.clone()));
        let platform = Pinned::new(
            backend_platform(dlls).await?,
            Arc::clone(&pins),
            wireguard_index,
        );
        let (router_events, mut router_events_rx) = mpsc::channel(16);
        tokio::spawn(async move {
            while let Some(event) = router_events_rx.recv().await {
                info!(?event, "router");
            }
        });
        let router = Router::new(platform, VpnExit(client.clone()), router_events);
        let hub = Ipv4Addr::from(u32::from(OVERLAY.0) + 1);
        start_frame(&client, nudge.then_some((wireguard_index, hub))).await?;

        let mut agent = Self {
            config: TransportConfig::new(&profile),
            profile,
            client,
            wireguard,
            router,
            pins,
            control_path,
            control,
            adapters: adapters::read()?,
            current: None,
            connected: false,
            avoid: Vec::new(),
            handshake: None,
            probe_every: Duration::ZERO,
            last_probe: Instant::now(),
        };
        info!("adapters:\n{}", adapters::table(&agent.adapters));
        agent.settle("start").await;
        Ok((agent, exit_events_rx))
    }

    async fn serve(
        &mut self,
        deadline: tokio::time::Instant,
        stop_file: Option<PathBuf>,
        exit_events: &mut mpsc::Receiver<Event>,
    ) -> Result<()> {
        let (changes, mut changed) = mpsc::unbounded_channel();
        adapters::watch(changes).context("watching the adapters failed")?;
        let mut control_tick = interval(CONTROL_POLL);
        let mut tick = interval(TICK);
        loop {
            tokio::select! {
                () = sleep_until(deadline) => return Ok(()),
                _ = tokio::signal::ctrl_c() => return Ok(()),
                Some(()) = changed.recv() => {
                    let noticed = Instant::now();
                    while changed.try_recv().is_ok() {}
                    self.read_adapters(noticed)?;
                    self.settle("an adapter changed").await;
                }
                Some(event) = exit_events.recv() => self.exit_event(event).await,
                _ = control_tick.tick() => {
                    if stop_file.as_ref().is_some_and(|file| file.exists()) {
                        return Ok(());
                    }
                    self.reload_control().await;
                }
                _ = tick.tick() => {
                    self.check_handshake().await;
                    let now = Instant::now();
                    if !self.connected {
                        self.settle("retry").await;
                    } else if self.avoid.iter().any(|(_, until)| *until <= now) {
                        self.settle("an adapter's pause ended").await;
                    } else if !self.probe_every.is_zero()
                        && self.last_probe.elapsed() >= self.probe_every
                    {
                        self.probe().await;
                    }
                }
            }
        }
    }

    fn read_adapters(&mut self, noticed: Instant) -> Result<()> {
        let now = adapters::read()?;
        let lines = adapters::diff(&self.adapters, &now);
        if !lines.is_empty() {
            let read_ms = noticed.elapsed().as_secs_f64() * 1000.0;
            info!(read_ms, "adapters changed:\n{}", lines.join("\n"));
        }
        self.adapters = now;
        Ok(())
    }

    /// Moves the exit to the adapter the spike chooses now, or dials again where it failed.
    async fn settle(&mut self, reason: &str) {
        let now = Instant::now();
        self.avoid.retain(|(_, until)| *until > now);
        let avoided: Vec<String> = self.avoid.iter().map(|(id, _)| id.clone()).collect();
        let wanted = adapters::choose(&self.adapters, &self.control.prefer, &avoided).cloned();
        let unchanged = same_path(wanted.as_ref(), self.current.as_ref());
        if unchanged && (self.connected || wanted.is_none()) {
            return;
        }
        if !unchanged
            && self.connected
            && let Some(candidate) = &wanted
            && self.current_still_usable()
            && !self.answers_on(candidate).await
        {
            info!(
                adapter = candidate.name,
                reason, "keeping the exit: the new adapter's probe failed"
            );
            self.avoid.push((candidate.id.clone(), now + AVOID_FOR));
            return;
        }
        let from = self
            .current
            .as_ref()
            .map_or_else(|| "none".to_owned(), |adapter| adapter.name.clone());
        self.current.clone_from(&wanted);
        let Some(adapter) = wanted else {
            warn!(from, reason, "no usable adapter; the exit waits");
            self.client.disconnect();
            self.connected = false;
            self.apply_router().await;
            return;
        };
        if !unchanged {
            info!(
                from,
                to = adapter.name,
                reason,
                "switching the exit's adapter"
            );
        }
        let index = adapter.index;
        let bind: Bind =
            Arc::new(move |socket, _| bind_v4(SockRef::from(socket), index, Order::Network));
        self.client.set_bind(Some(bind));
        self.client.disconnect();
        let started = Instant::now();
        let connected = self.client.connect(&self.config, Exit::Reality).await;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match connected {
            Ok(()) => {
                info!(adapter = adapter.name, ms, "the exit is connected");
                self.connected = true;
            }
            Err(error) => {
                warn!(adapter = adapter.name, ms, %error, "the exit did not answer; passing over it");
                self.connected = false;
                self.avoid.push((adapter.id.clone(), now + AVOID_FOR));
            }
        }
        self.apply_router().await;
    }

    /// Whether the adapter the exit is on is still in the table, usable and not passed over.
    fn current_still_usable(&self) -> bool {
        self.current.as_ref().is_some_and(|current| {
            !self.avoid.iter().any(|(id, _)| *id == current.id)
                && self
                    .adapters
                    .iter()
                    .any(|adapter| adapter.id == current.id && adapter.usable())
        })
    }

    /// Whether the exit answers on `adapter`, asked on a client of its own so the connected
    /// exit keeps running meanwhile.
    async fn answers_on(&self, adapter: &Adapter) -> bool {
        let client = Client::new(None);
        let index = adapter.index;
        let bind: Bind =
            Arc::new(move |socket, _| bind_v4(SockRef::from(socket), index, Order::Network));
        client.set_bind(Some(bind));
        let probe = timeout(PROBE_TIMEOUT, client.connect(&self.config, Exit::Reality)).await;
        client.disconnect();
        matches!(probe, Ok(Ok(())))
    }

    /// A dial through the exit failed: a probe on the same adapter tells a dead path from one
    /// bad flow.
    async fn exit_event(&mut self, event: Event) {
        let Event::ExitFailed(failure) = event else {
            return;
        };
        let Some(adapter) = self.current.clone() else {
            return;
        };
        if !self.connected {
            return;
        }
        warn!(
            ?failure,
            adapter = adapter.name,
            "a dial through the exit failed; probing"
        );
        let probe = timeout(
            DIAL_TIMEOUT,
            self.client.connect(&self.config, Exit::Reality),
        )
        .await;
        if matches!(probe, Ok(Ok(()))) {
            info!(
                adapter = adapter.name,
                "the exit answers on the same adapter"
            );
            return;
        }
        self.connected = false;
        self.avoid.push((adapter.id, Instant::now() + AVOID_FOR));
        self.settle("the exit stopped answering").await;
    }

    /// A handshake with the exit on the current adapter: a path that is up but carries nothing
    /// raises no adapter event, so only this finds it.
    async fn probe(&mut self) {
        self.last_probe = Instant::now();
        let Some(adapter) = self.current.clone() else {
            return;
        };
        let probe = timeout(
            PROBE_TIMEOUT,
            self.client.connect(&self.config, Exit::Reality),
        )
        .await;
        if matches!(probe, Ok(Ok(()))) {
            return;
        }
        warn!(
            adapter = adapter.name,
            "the exit's probe failed; passing over the adapter"
        );
        self.connected = false;
        self.avoid.push((adapter.id, Instant::now() + AVOID_FOR));
        self.settle("the exit's probe failed").await;
    }

    async fn reload_control(&mut self) {
        let control = match read_control(&self.control_path) {
            Ok(control) => control,
            Err(error) => {
                warn!(%error, "the control file is unreadable; keeping the last one");
                return;
            }
        };
        if control == self.control {
            return;
        }
        let preference_moved = control.prefer != self.control.prefer;
        info!(
            mode = ?control.mode,
            prefer = ?control.prefer,
            pins = ?control.pins,
            "the control file changed"
        );
        pin_routes(&self.control.pins, &control.pins);
        lock(&self.pins).clone_from(&control.pins);
        self.control = control;
        let started = Instant::now();
        self.apply_router().await;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        info!(ms, "the router took the new plan");
        if preference_moved {
            self.settle("the preference changed").await;
        }
    }

    async fn apply_router(&self) {
        let pins = lock(&self.pins).clone();
        let plan = plan(
            self.control.mode,
            &pins,
            self.config.reality.server,
            self.connected,
        );
        if let Err(error) = self.router.apply(&plan).await {
            warn!(%error, "the router refused the plan");
        }
    }

    async fn check_handshake(&mut self) {
        let Ok(stats) = self.wireguard.stats().await else {
            return;
        };
        if stats.latest_handshake != self.handshake {
            self.handshake = stats.latest_handshake;
            let at = stats.latest_handshake.map(Timestamp::unix_seconds);
            info!(at, "WireGuard handshake");
        }
    }

    async fn stop(&mut self) {
        info!("stopping");
        let off = plan(Mode::Off, &[], self.config.reality.server, false);
        if let Err(error) = self.router.apply(&off).await {
            warn!(%error, "closing the TUN failed");
        }
        self.client.disconnect();
        if let Err(error) = self.wireguard.down().await {
            warn!(%error, "taking WireGuard down failed");
        }
        info!(peer = %self.profile.address(), "stopped");
    }
}

/// Whether two choices are the same path: the same adapter with the same address and gateway.
fn same_path(a: Option<&Adapter>, b: Option<&Adapter>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.id == b.id && a.index == b.index && a.ipv4 == b.ipv4 && a.gateway == b.gateway
        }
        (None, None) => true,
        _ => false,
    }
}

/// One datagram through WireGuard to the hub's discard port, so the hub's WireGuard learns the
/// new stream's endpoint at once instead of at this device's next packet.
fn nudge(wireguard: u32, hub: Ipv4Addr) -> std::io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    bind_v4(SockRef::from(&socket), wireguard, Order::Network)?;
    socket.send_to(&[0], &SocketAddr::from((hub, DISCARD_PORT)).into())?;
    Ok(())
}

/// wgframe's client on WireGuard's endpoint, through the transport, its stream logged; with
/// `nudge`, the hub is sent a datagram through WireGuard each time a new stream opens.
async fn start_frame(client: &Client, nudge_to: Option<(u32, Ipv4Addr)>) -> Result<()> {
    let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, LOCAL_FRAME_UDP_PORT));
    let config = wgframe::ClientConfig::new(listen, FrameUpstream(client.clone()));
    let frame = wgframe::Client::bind(config)
        .await
        .context("wgframe could not bind WireGuard's endpoint")?;
    let mut status = frame.status();
    tokio::spawn(async move {
        let Err(error) = frame.run().await;
        warn!(%error, "wgframe stopped");
    });
    tokio::spawn(async move {
        let mut opened = 0;
        while status.changed().await.is_ok() {
            let now = *status.borrow_and_update();
            info!(
                open = now.open,
                opened = now.opened,
                stalls = now.stalls,
                failures = now.failures,
                "wgframe stream"
            );
            if now.open
                && now.opened > opened
                && let Some((wireguard, hub)) = nudge_to
            {
                opened = now.opened;
                match nudge(wireguard, hub) {
                    Ok(()) => info!(%hub, "nudged the hub through the new stream"),
                    Err(error) => warn!(%error, "the nudge failed"),
                }
            }
        }
    });
    Ok(())
}

async fn wireguard_index() -> Result<u32> {
    let deadline = Instant::now() + ADAPTER_WAIT;
    loop {
        let found = adapters::read()?
            .into_iter()
            .find(|adapter| adapter.name == WIREGUARD_NAME);
        match found {
            Some(adapter) => return Ok(adapter.index),
            None if Instant::now() < deadline => tokio::time::sleep(TICK / 10).await,
            None => bail!("no {WIREGUARD_NAME} adapter after {ADAPTER_WAIT:?}"),
        }
    }
}

/// Removes WireGuard's routes into the overlay, so only the pinned flows the router binds to it
/// reach WireGuard. A route already gone is fine.
fn strip_routes(profile: &ClientProfile) {
    for network in &profile.lan_routes {
        let network = network.to_string();
        let status = route_delete(&network);
        info!(network, ?status, "removed WireGuard's route");
    }
}

#[cfg(target_os = "linux")]
fn route_delete(network: &str) -> std::io::Result<std::process::ExitStatus> {
    Command::new("ip")
        .args(["route", "del", network, "dev", WIREGUARD_NAME])
        .status()
}

#[cfg(windows)]
fn route_delete(network: &str) -> std::io::Result<std::process::ExitStatus> {
    powershell(&format!(
        "Remove-NetRoute -InterfaceAlias '{WIREGUARD_NAME}' -DestinationPrefix '{network}' \
         -Confirm:$false -ErrorAction SilentlyContinue"
    ))
}

#[cfg(windows)]
fn powershell(command: &str) -> std::io::Result<std::process::ExitStatus> {
    Command::new("powershell")
        .args(["-NoProfile", "-Command", command])
        .status()
}

/// Linux sends a socket bound to WireGuard out of it with no route at all.
#[cfg(target_os = "linux")]
fn pin_routes(_before: &[Pin], _after: &[Pin]) {}

/// Windows sends an `IP_UNICAST_IF` socket out an interface only where a route there covers
/// the destination (else WSAENETUNREACH): each pinned address gets a /32 on WireGuard at a metric
/// the router's /32 beats, so unbound traffic still enters the TUN.
#[cfg(windows)]
fn pin_routes(before: &[Pin], after: &[Pin]) {
    let held = |pins: &[Pin], address| pins.iter().any(|pin| pin.address == address);
    let mut done: Vec<Ipv4Addr> = Vec::new();
    for pin in before.iter().chain(after) {
        let address = pin.address;
        if done.contains(&address) || held(before, address) == held(after, address) {
            continue;
        }
        done.push(address);
        let command = if held(after, address) {
            format!(
                "New-NetRoute -DestinationPrefix '{address}/32' -InterfaceAlias \
                 '{WIREGUARD_NAME}' -RouteMetric {PIN_METRIC} -PolicyStore ActiveStore | Out-Null"
            )
        } else {
            format!(
                "Remove-NetRoute -DestinationPrefix '{address}/32' -InterfaceAlias \
                 '{WIREGUARD_NAME}' -Confirm:$false -ErrorAction SilentlyContinue"
            )
        };
        let status = powershell(&command);
        info!(%address, added = held(after, address), ?status, "WireGuard's pin route");
    }
}

#[cfg(target_os = "linux")]
fn wireguard(_dlls: &Path) -> WireGuard {
    WireGuard::new()
}

#[cfg(windows)]
fn wireguard(dlls: &Path) -> WireGuard {
    WireGuard::new(dlls.join("wireguard.dll"), None)
}

#[cfg(target_os = "linux")]
async fn backend_platform(_dlls: &Path) -> Result<Backend> {
    let state = std::env::temp_dir().join("adapter-spike-routes");
    let settings = backend::linux::Settings {
        state_file: state,
        peer_naming: router::PeerNaming::Unsupported,
    };
    Ok(Backend::new(settings).await?)
}

#[cfg(windows)]
async fn backend_platform(dlls: &Path) -> Result<Backend> {
    Ok(Backend::new(backend::windows::Settings {
        wintun: dlls.join("wintun.dll"),
        state_file: std::env::temp_dir().join("adapter-spike-routes"),
        keeper: None,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_control_takes_profile_preference_and_pins() {
        let path = std::env::temp_dir().join("adapter-spike-control-test");
        fs::write(
            &path,
            "profile internet\nprefer eth1,eth0\npin 10.66.0.1 7070\n\n",
        )
        .unwrap();

        let control = read_control(&path).unwrap();

        assert_eq!(control.mode, Mode::Internet);
        assert_eq!(control.prefer, vec!["eth1".to_owned(), "eth0".to_owned()]);
        assert_eq!(
            control.pins,
            vec![Pin {
                address: Ipv4Addr::new(10, 66, 0, 1),
                port: 7070
            }]
        );
        fs::write(&path, "profile full\n").unwrap();
        assert!(
            read_control(&path).is_err(),
            "only internet and off are spiked"
        );
        fs::remove_file(&path).unwrap();
    }
}
