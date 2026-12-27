//! `tap`: the production router on the spike's TUN, every flow direct, each new flow looked up
//! as soon as the router has read its first packet, then again a little later on a miss.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, HashMap},
    fs::File,
    io::{BufWriter, Write},
    mem,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use overlay_core::{Mode, Route, RouterPlan, TunnelState, WhenDown};
use router::{Router, TunConfig};

use crate::{
    args::Args,
    exit::NoExit,
    flow::{FlowKey, Protocol},
    lookup::{self, Lookup, Owner},
    platform::{Seen, Tapped},
};

/// The spike's TUN: off the router's 198.19.0.0/30, which royalmac's live agent holds.
const SPIKE_TUN: TunConfig = TunConfig {
    address: Ipv4Addr::new(198, 19, 200, 1),
    resolver: Ipv4Addr::new(198, 19, 200, 2),
    prefix_len: 30,
    mtu: 9000,
};
/// When each lookup of a flow runs, after the router read its first packet.
const ATTEMPTS: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(2),
    Duration::from_millis(10),
    Duration::from_millis(50),
    Duration::from_millis(250),
];
const QUEUE: usize = 65_536;

/// # Errors
/// Bad options, or the TUN, its routes or the lookup could not be set up.
pub fn run(args: &mut Args) -> Result<()> {
    let routes = args.list("routes");
    anyhow::ensure!(!routes.is_empty(), "--routes a.b.c.d/n,... is needed");
    let seconds: u64 = args.or("seconds", 60)?;
    let out: PathBuf = args.path("out")?;
    let method = args.or("lookup", lookup::methods()[0].to_owned())?;
    let stop_file = args.text("stop-file").map(PathBuf::from);
    let lookup = lookup::open(&method)?;

    let (seen_tx, seen_rx) = mpsc::sync_channel(QUEUE);
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let stop = Arc::clone(&stop);
        let out = File::create(&out).with_context(|| format!("cannot write {}", out.display()))?;
        thread::spawn(move || look_up(lookup, &seen_rx, &stop, BufWriter::new(out)))
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let inner = backend_platform().await?;
        let platform = Tapped::new(inner, SPIKE_TUN, seen_tx);
        let (events, _events_rx) = tokio::sync::mpsc::channel(8);
        let router = Router::new(platform, NoExit, events);
        router
            .apply(&plan(routes))
            .await
            .context("the router refused the plan")?;
        tracing::info!(%method, seconds, "tapping; every flow goes direct");
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline && !stop_file.as_ref().is_some_and(|file| file.exists()) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let off = RouterPlan {
            tun_routes: Vec::new(),
            ..plan(Vec::new())
        };
        router.apply(&off).await.context("closing the TUN failed")?;
        anyhow::Ok(())
    })?;
    stop.store(true, Ordering::Release);
    let summary = worker
        .join()
        .map_err(|_| anyhow::anyhow!("the lookup thread panicked"))??;
    println!("{summary}");
    Ok(())
}

/// Mode off with the exit down: nothing goes through a VPN, so every flow in `routes` goes
/// direct on the physical interface, as a *never via VPN* app's captured flow would.
fn plan(routes: Vec<String>) -> RouterPlan {
    RouterPlan {
        mode: Mode::Off,
        tunnel: TunnelState::Down,
        when_down: WhenDown::Direct,
        exit: None,
        others_up: Vec::new(),
        tun_routes: routes,
        excluded_routes: Vec::new(),
        fake_ip_range: None,
        fake_ip_domains: Vec::new(),
        pins: Vec::new(),
        app_capture: false,
        excepted: Vec::new(),
        port_capture: false,
        peer_names: false,
        entries: Vec::new(),
        unmatched: Route::Direct,
        unmatched_private: Route::Direct,
    }
}

#[cfg(target_os = "macos")]
async fn backend_platform() -> Result<backend::macos::TunPlatform> {
    let state = std::env::temp_dir().join("per-app-spike-routes");
    Ok(backend::macos::TunPlatform::new(backend::macos::Settings { state_file: state }).await?)
}

#[cfg(target_os = "linux")]
async fn backend_platform() -> Result<backend::linux::TunPlatform> {
    let state = std::env::temp_dir().join("per-app-spike-routes");
    let settings = backend::linux::Settings {
        state_file: state,
        peer_naming: router::PeerNaming::Unsupported,
    };
    Ok(backend::linux::TunPlatform::new(settings).await?)
}

#[cfg(windows)]
async fn backend_platform() -> Result<backend::windows::TunPlatform> {
    let folder = std::env::current_exe()?
        .parent()
        .context("the executable has no folder")?
        .to_path_buf();
    Ok(backend::windows::TunPlatform::new(
        backend::windows::Settings {
            wintun: folder.join("wintun.dll"),
            state_file: std::env::temp_dir().join("per-app-spike-routes"),
            keeper: None,
        },
    )?)
}

#[derive(Debug)]
struct Pending {
    seen: Seen,
    attempt: usize,
}

#[derive(Debug, Default)]
struct Class {
    flows: usize,
    /// Flows found, by the attempt that found them.
    found_at: [usize; ATTEMPTS.len()],
    /// Flows whose socket was already closed (TIME_WAIT) when found.
    closed: usize,
    lookup_micros: Vec<u128>,
    owners: BTreeMap<String, usize>,
}

fn look_up(
    mut lookup: Box<dyn Lookup>,
    seen: &Receiver<Seen>,
    stop: &AtomicBool,
    mut out: BufWriter<File>,
) -> Result<String> {
    writeln!(
        out,
        "ms,flow,class,attempt,after_us,lookup_us,scanned,pid,effective_pid,uid,cgroup,name,fds,\
         closed"
    )?;
    let start = Instant::now();
    let mut retries: BinaryHeap<Reverse<(Instant, u64)>> = BinaryHeap::new();
    let mut waiting: HashMap<u64, Pending> = HashMap::new();
    let mut next_id = 0u64;
    let mut classes: BTreeMap<&'static str, Class> = BTreeMap::new();
    let mut errors = 0usize;
    let mut batch: Vec<Pending> = Vec::new();
    let mut sockets = Vec::new();
    let mut batches: BTreeMap<usize, usize> = BTreeMap::new();
    let take_new = |seen: Seen, classes: &mut BTreeMap<&'static str, Class>| {
        classes.entry(seen.key.class()).or_default().flows += 1;
        Pending { seen, attempt: 0 }
    };
    loop {
        // Everything waiting now shares one table read per protocol.
        batch.clear();
        let now = Instant::now();
        while retries.peek().is_some_and(|Reverse((at, _))| *at <= now) {
            if let Some(Reverse((_, id))) = retries.pop()
                && let Some(pending) = waiting.remove(&id)
            {
                batch.push(pending);
            }
        }
        while let Ok(seen) = seen.try_recv() {
            batch.push(take_new(seen, &mut classes));
        }
        if batch.is_empty() {
            let due = retries.peek().map(|Reverse((at, _))| *at);
            let wait = due.map_or(Duration::from_millis(100), |at| {
                at.saturating_duration_since(now)
            });
            match seen.recv_timeout(wait) {
                Ok(seen) => batch.push(take_new(seen, &mut classes)),
                Err(RecvTimeoutError::Timeout)
                    if stop.load(Ordering::Acquire) && retries.is_empty() =>
                {
                    break;
                }
                Err(RecvTimeoutError::Disconnected) if retries.is_empty() => break,
                Err(_) => continue,
            }
        }
        *batches.entry(batch.len()).or_default() += 1;
        for protocol in [Protocol::Tcp, Protocol::Udp] {
            if !batch
                .iter()
                .any(|pending| pending.seen.key.protocol == protocol)
            {
                continue;
            }
            let began = Instant::now();
            if let Err(error) = lookup.snapshot(protocol, &mut sockets) {
                errors += 1;
                if errors.is_power_of_two() {
                    tracing::warn!(%error, errors, "a table read failed");
                }
                sockets.clear();
            }
            let lookup_micros = began.elapsed().as_micros();
            for pending in mem::take(&mut batch) {
                let key = pending.seen.key;
                if key.protocol != protocol {
                    batch.push(pending);
                    continue;
                }
                let found = lookup::find(&sockets, &key);
                let class = classes.entry(key.class()).or_default();
                class.lookup_micros.push(lookup_micros);
                let after = began.duration_since(pending.seen.at).as_micros();
                let last = pending.attempt + 1 == ATTEMPTS.len();
                if found.is_some() || last {
                    let row = Row {
                        key: &key,
                        attempt: pending.attempt,
                        after,
                        lookup_micros,
                        scanned: sockets.len(),
                    };
                    write_row(&mut out, start, &row, found.as_ref())?;
                }
                match found {
                    Some(owner) if owner.closed => class.closed += 1,
                    Some(owner) => {
                        class.found_at[pending.attempt] += 1;
                        *class.owners.entry(owner_label(&owner)).or_default() += 1;
                    }
                    None if !last => {
                        let attempt = pending.attempt + 1;
                        let at = pending.seen.at + ATTEMPTS[attempt];
                        retries.push(Reverse((at, next_id)));
                        waiting.insert(next_id, Pending { attempt, ..pending });
                        next_id += 1;
                    }
                    None => {}
                }
            }
        }
    }
    out.flush()?;
    let mut text = summary(&classes, errors);
    text.push_str(&format!(
        "flows per table read (size: reads): {batches:?}\n"
    ));
    Ok(text)
}

#[derive(Debug)]
struct Row<'a> {
    key: &'a FlowKey,
    attempt: usize,
    after: u128,
    lookup_micros: u128,
    scanned: usize,
}

fn write_row(
    out: &mut BufWriter<File>,
    start: Instant,
    row: &Row<'_>,
    owner: Option<&Owner>,
) -> Result<()> {
    let text = |value: Option<String>| value.unwrap_or_default();
    let owner = owner.cloned().unwrap_or_default();
    writeln!(
        out,
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        start.elapsed().as_millis(),
        row.key,
        row.key.class(),
        row.attempt,
        row.after,
        row.lookup_micros,
        row.scanned,
        text(owner.pid.map(|pid| pid.to_string())),
        text(owner.effective_pid.map(|pid| pid.to_string())),
        text(owner.uid.map(|uid| uid.to_string())),
        text(owner.cgroup.map(|id| id.to_string())),
        text(owner.name.map(|name| name.replace(',', " "))),
        text(lookup::descriptors().map(|count| count.to_string())),
        u8::from(owner.closed),
    )?;
    Ok(())
}

fn owner_label(owner: &Owner) -> String {
    let pid = owner
        .pid
        .map_or_else(|| "?".to_owned(), |pid| pid.to_string());
    let mut label = match &owner.name {
        Some(name) => format!("{name}[{pid}]"),
        None => format!("pid {pid}"),
    };
    if let Some(effective) = owner.effective_pid.filter(|&e| Some(e) != owner.pid) {
        label.push_str(&format!(" for {effective}"));
    }
    if let Some(cgroup) = owner.cgroup {
        label.push_str(&format!(" cgroup {cgroup}"));
    }
    label
}

fn summary(classes: &BTreeMap<&'static str, Class>, errors: usize) -> String {
    let mut text = format!("lookup errors: {errors}\n");
    for (name, class) in classes {
        let found: usize = class.found_at.iter().sum();
        let missed = class.flows.saturating_sub(found);
        let mut micros = class.lookup_micros.clone();
        micros.sort_unstable();
        let at = |part: usize| micros.get(micros.len() * part / 100).copied().unwrap_or(0);
        text.push_str(&format!(
            "{name}: {} flows, found at attempt {:?} (after 0/2/10/50/250 ms), missed {missed} \
             ({:.1}%, {} of them closed before the lookup); lookup median {} us, p99 {} us\n",
            class.flows,
            class.found_at,
            if class.flows == 0 {
                0.0
            } else {
                missed as f64 * 100.0 / class.flows as f64
            },
            class.closed,
            at(50),
            at(99),
        ));
        let mut owners: Vec<_> = class.owners.iter().collect();
        owners.sort_by(|a, b| b.1.cmp(a.1));
        for (owner, count) in owners.into_iter().take(8) {
            text.push_str(&format!("    {count:>6}  {owner}\n"));
        }
    }
    text
}
