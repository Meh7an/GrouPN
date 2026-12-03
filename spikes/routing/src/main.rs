//! M0.7 spike: decision 9's routing rules in the agent's own router, on its own TUN.
//!
//! `sudo routing-spike --mode off --always ifconfig.me --never ipinfo.io` opens a utun, routes
//! the *always* addresses and the FakeIP range into it, points the *always* domains' DNS at it,
//! and sends each flow through the transport's SOCKS5 door or direct. Enter stops it and
//! removes every route and resolver file it added.

mod dns;
mod fakeip;
mod logging;
mod outbound;
mod policy;
mod router;
mod rules;
mod sniff;
mod stack;
mod tunnel;
mod udp;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported;
#[cfg(windows)]
mod windows;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;
use shared::{DomainMatch, RoutingRule, RuleListKind, RuleLists};
use tokio::sync::mpsc;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use unsupported as os;
#[cfg(windows)]
use windows as os;

use crate::{
    fakeip::FakePool,
    logging::log,
    outbound::{Outbound, Target},
    policy::{Mode, Policy, WhenDown},
    router::{Dispatcher, Router},
    rules::Matcher,
    stack::Config,
    tunnel::Tunnel,
};

/// The OS side of the TUN's /30; the stack and its resolver hold [`STACK_ADDRESS`].
const OS_ADDRESS: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
const STACK_ADDRESS: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 2);
const PREFIX_LEN: u8 = 30;
const LINK_BROADCAST: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 3);
const FAKE_NETWORK: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 0);
const FAKE_PREFIX_LEN: u8 = 16;
/// The two halves of the IPv4 space: together they outrank the default route without
/// replacing it, so removing them restores it exactly.
const DEFAULT_HALVES: [(Ipv4Addr, u8); 2] = [
    (Ipv4Addr::new(0, 0, 0, 0), 1),
    (Ipv4Addr::new(128, 0, 0, 0), 1),
];
const TCP_BUFFER: usize = 256 * 1024;
const UDP_OUT_QUEUE: usize = 1024;
/// How often the stop file and the time limit are checked.
const STOP_POLL: Duration = Duration::from_millis(250);

const USAGE: &str = "usage: sudo routing-spike --mode off|lan|internet|full [options]
       (Windows: from an elevated prompt or as SYSTEM)
  --always VALUE        an *always* rule (domain with subdomains, IP or CIDR; =domain: exact)
  --never VALUE         a *never* rule, as --always
  --when-down wait|direct
                        unmatched traffic in internet/full while REALITY is down (default wait)
  --capture CIDR        internet/full: a range routed into the TUN in place of everything
  --capture-default     internet/full: route 0.0.0.0/1 and 128.0.0.0/1 into the TUN
  --socks ADDR          the transport's SOCKS5 door (default 127.0.0.1:1080)
  --upstream-dns ADDR   the resolver for names the agent does not answer (default 1.1.1.1:53)
  --probe HOST:PORT     dialed through the transport while it is down (default 1.1.1.1:443)
  --mtu N               the TUN's MTU (default 1500)
  --resolver KIND       how the *always* domains' queries reach the agent; macOS:
                        files (default), dynamic-store or off; Windows: nrpt (default), with
                        +ipconfig and +bare as options (nrpt+ipconfig+bare), or off; Linux:
                        resolvectl (default) or off
  --wintun PATH         Windows: the wintun.dll to load
  --stop-file PATH      stop and clean up once this file exists (removed at start)
  --max-secs N          stop and clean up after N seconds; 0 for no limit (default 600)";

#[derive(Debug)]
struct Args {
    mode: Mode,
    when_down: WhenDown,
    rules: RuleLists,
    capture: Vec<(Ipv4Addr, u8)>,
    capture_default: bool,
    socks: SocketAddr,
    upstream_dns: SocketAddrV4,
    probe: Target,
    mtu: u16,
    resolver: os::ResolverKind,
    wintun: Option<PathBuf>,
    stop_file: Option<PathBuf>,
    max_secs: u64,
}

impl Args {
    fn parse() -> anyhow::Result<Self> {
        let mut args = std::env::args().skip(1);
        let mut mode = None;
        let mut parsed = Self {
            mode: Mode::Off,
            when_down: WhenDown::Wait,
            rules: RuleLists::new(),
            capture: Vec::new(),
            capture_default: false,
            socks: SocketAddr::from((Ipv4Addr::LOCALHOST, 1080)),
            upstream_dns: SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 53),
            probe: Target::Address(SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443)),
            mtu: 1500,
            resolver: os::ResolverKind::default(),
            wintun: None,
            stop_file: None,
            max_secs: 600,
        };
        while let Some(flag) = args.next() {
            let mut value = || args.next().with_context(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--mode" => mode = Some(value()?.parse().map_err(anyhow::Error::msg)?),
                "--when-down" => parsed.when_down = value()?.parse().map_err(anyhow::Error::msg)?,
                "--always" => parsed.add_rule(RuleListKind::Always, &value()?)?,
                "--never" => parsed.add_rule(RuleListKind::Never, &value()?)?,
                "--capture" => {
                    let network: shared::Ipv4Network = value()?.parse()?;
                    parsed
                        .capture
                        .push((network.network(), network.prefix_len()));
                }
                "--capture-default" => parsed.capture_default = true,
                "--socks" => parsed.socks = value()?.parse()?,
                "--upstream-dns" => parsed.upstream_dns = value()?.parse()?,
                "--probe" => parsed.probe = parse_target(&value()?)?,
                "--mtu" => parsed.mtu = value()?.parse()?,
                "--resolver" => parsed.resolver = value()?.parse().map_err(anyhow::Error::msg)?,
                "--wintun" => parsed.wintun = Some(value()?.into()),
                "--stop-file" => parsed.stop_file = Some(value()?.into()),
                "--max-secs" => parsed.max_secs = value()?.parse()?,
                _ => bail!("unknown flag {flag:?}\n{USAGE}"),
            }
        }
        parsed.mode = mode.with_context(|| format!("--mode is required\n{USAGE}"))?;
        if !parsed.mode.captures_all() && (parsed.capture_default || !parsed.capture.is_empty()) {
            bail!("--capture and --capture-default apply to internet and full only");
        }
        Ok(parsed)
    }

    fn add_rule(&mut self, kind: RuleListKind, value: &str) -> anyhow::Result<()> {
        let (value, domain_match) = match value.strip_prefix('=') {
            Some(exact) => (exact, DomainMatch::Exact),
            None => (value, DomainMatch::WithSubdomains),
        };
        let rule = RoutingRule::parse(value, domain_match)?;
        self.rules.add(kind, rule)?;
        Ok(())
    }
}

fn parse_target(value: &str) -> anyhow::Result<Target> {
    if let Ok(address) = value.parse() {
        return Ok(Target::Address(address));
    }
    let (host, port) = value
        .rsplit_once(':')
        .with_context(|| format!("{value:?} is not HOST:PORT"))?;
    Ok(Target::Name(host.to_owned(), port.parse()?))
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(clippy::default_constructed_unit_structs, clippy::drop_non_drop)
)]
fn main() -> anyhow::Result<()> {
    let args = Args::parse()?;
    logging::start();
    if let Some(path) = &args.stop_file
        && path.exists()
    {
        std::fs::remove_file(path)
            .with_context(|| format!("removing the old stop file {}", path.display()))?;
    }
    os::sweep_leftovers().context("sweeping what an earlier run left")?;
    let matcher = Matcher::new(&args.rules);
    let physical = os::default_route().context("reading the default route")?;
    log!(
        "mode {:?}, when down {:?}; physical path {} via {}",
        args.mode,
        args.when_down,
        physical.interface,
        physical.gateway
    );

    let tun = os::Tun::open(
        OS_ADDRESS,
        STACK_ADDRESS,
        PREFIX_LEN,
        args.mtu,
        args.wintun.as_deref(),
    )
    .context("opening the TUN")?;
    log!(
        "tun {} {OS_ADDRESS} -> {STACK_ADDRESS}, mtu {}",
        tun.name(),
        args.mtu
    );
    let mut routes = os::Routes::default();
    let resolvers = setup(&args, &matcher, &tun, &physical, &mut routes);
    let resolvers = match resolvers {
        Ok(resolvers) => resolvers,
        Err(error) => {
            drop(routes);
            return Err(error);
        }
    };
    let undo = [
        routes.undo_line(),
        resolvers
            .as_ref()
            .map(os::ScopedDns::undo_line)
            .unwrap_or_default(),
    ]
    .into_iter()
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>();
    if cfg!(windows) {
        log!("undo after a crash (elevated cmd): {}", undo.join(" & "));
    } else {
        log!("undo after a crash: sudo sh -c '{}'", undo.join("; "));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (udp_tx, udp_rx) = mpsc::channel(UDP_OUT_QUEUE);
    let outbound = Outbound {
        interface: NonZeroU32::new(physical.index),
        socks: args.socks,
        upstream_dns: args.upstream_dns,
    };
    let tunnel = Arc::new(Tunnel::new());
    runtime.spawn(Arc::clone(&tunnel).watch(outbound.clone(), args.probe.clone()));
    let router = Arc::new(Router {
        matcher,
        policy: Policy {
            mode: args.mode,
            when_down: args.when_down,
        },
        pool: Mutex::new(FakePool::new(FAKE_NETWORK, FAKE_PREFIX_LEN)),
        tunnel,
        outbound,
        dns_address: STACK_ADDRESS,
        link_broadcast: LINK_BROADCAST,
        runtime: runtime.handle().clone(),
        udp_out: udp_tx,
        waker: tun.waker(),
        sessions: Mutex::new(HashMap::new()),
    });
    let dispatcher = Dispatcher(router);
    let config = Config {
        mtu: usize::from(args.mtu),
        address: STACK_ADDRESS,
        prefix_len: PREFIX_LEN,
        tcp_buffer: TCP_BUFFER,
    };
    let stop = AtomicBool::new(false);
    let waker = tun.waker();
    let stats = std::thread::scope(|scope| {
        let stack = scope.spawn(|| {
            stack::run(
                &mut tun.io(),
                tun.waker(),
                &config,
                &dispatcher,
                udp_rx,
                &stop,
            )
        });
        let limit = (args.max_secs > 0).then(|| Duration::from_secs(args.max_secs));
        log!(
            "running; stops on Enter, the stop file or after {} s",
            args.max_secs
        );
        let reason = wait_for_stop(args.stop_file.as_deref(), limit);
        log!("stopping: {reason}");
        stop.store(true, Ordering::Release);
        waker.wake();
        stack.join()
    });
    match stats {
        Ok(Ok(stats)) => log!("stopped: {stats:?}"),
        Ok(Err(error)) => log!("the stack stopped: {error}"),
        Err(_) => log!("the stack thread panicked"),
    }
    drop(resolvers);
    drop(routes);
    drop(tun);
    runtime.shutdown_background();
    Ok(())
}

/// Blocks until a line on stdin, `stop_file` appears, or `limit` passes, and says which. End of
/// input is not a request: a detached run has no console.
fn wait_for_stop(stop_file: Option<&Path>, limit: Option<Duration>) -> &'static str {
    let (enter_tx, enter_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if matches!(std::io::stdin().read_line(&mut line), Ok(read) if read > 0) {
            // The receiver only goes away once the run is already stopping.
            let _ = enter_tx.send(());
        }
    });
    let deadline = limit.map(|limit| Instant::now() + limit);
    loop {
        match enter_rx.recv_timeout(STOP_POLL) {
            Ok(()) => return "Enter",
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(STOP_POLL),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stop_file.is_some_and(Path::exists) {
            return "the stop file";
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return "the time limit";
        }
    }
}

/// Routes and resolver files for the mode; what was added stays in `routes` either way, so a
/// failure part way still cleans up.
fn setup(
    args: &Args,
    matcher: &Matcher,
    tun: &os::Tun,
    physical: &os::DefaultRoute,
    routes: &mut os::Routes,
) -> anyhow::Result<Option<os::ScopedDns>> {
    routes.via_tun(FAKE_NETWORK, FAKE_PREFIX_LEN, tun.name())?;
    for (network, prefix_len) in matcher.networks(RuleListKind::Always) {
        routes.via_tun(network, prefix_len, tun.name())?;
    }
    if args.mode.captures_all() {
        // The primary default route is unscoped, so once the TUN holds the default halves a
        // socket bound to the physical interface finds no route and gets ENETUNREACH.
        let any = Ipv4Addr::UNSPECIFIED;
        routes.scoped_via_gateway(any, 0, physical.gateway, &physical.interface)?;
        let halves = if args.capture_default {
            &DEFAULT_HALVES[..]
        } else {
            &[]
        };
        for &(network, prefix_len) in args.capture.iter().chain(halves) {
            routes.via_tun(network, prefix_len, tun.name())?;
        }
        for (network, prefix_len) in matcher.networks(RuleListKind::Never) {
            routes.via_gateway(network, prefix_len, physical.gateway)?;
        }
    }
    let domains = matcher.domains(RuleListKind::Always);
    if domains.is_empty() {
        return Ok(None);
    }
    Ok(os::ScopedDns::set(args.resolver, &domains, STACK_ADDRESS)?)
}
