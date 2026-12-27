//! The real agent on this OS: its folders, its parts as `examples/console.rs` wires them, and
//! its endpoint (M3.1, the names and paths in Locked Decisions).

use std::{io, path::PathBuf};

#[cfg(target_os = "linux")]
use agent::adapters::LinuxAdapters;
#[cfg(target_os = "macos")]
use agent::adapters::MacAdapters;
#[cfg(windows)]
use agent::adapters::WindowsAdapters;
use agent::{
    Agent, Parts, Settings as AgentSettings, VpnExit,
    diagnostics::{DiagnosticsSources, LogRing},
    parts::{OverlayPlatform, SystemClock},
    relay_events, relay_network_changes, relay_router_events,
    resume::{AppSessions, Start},
    serve,
    store::Store,
    update::{Config as UpdateConfig, Updates},
};
use anyhow::{Context, Result};
use router::Steps;
use tokio::sync::mpsc;
use transport::Client;

/// How many transport or router events wait for the agent before their sender waits.
const EVENT_QUEUE: usize = 16;

/// The saved profile, rules and services.
#[cfg(target_os = "linux")]
const STATE_DIR: &str = "/var/lib/groupn";

/// The agent's and wireguard-go's logs.
#[cfg(target_os = "macos")]
const LOG_DIR: &str = "/Library/Logs/GrouPN";

/// What an uninstall leaves for a reinstall and `purge` deletes: the data folder with the saved
/// state, the device's keys, the logs and the router's state file.
///
/// # Errors
/// When `ProgramData` is not set.
#[cfg(windows)]
pub fn kept_folders() -> Result<Vec<PathBuf>> {
    Ok(vec![windows::data_folder()?])
}

/// What an uninstall leaves for a reinstall and `purge` deletes: the saved state with the
/// device's keys. Logs go to the journal. `/run/groupn` stays: it is emptied at boot, and it
/// holds the routes a crash left for the next start to sweep.
///
/// # Errors
/// Never on Linux; the signature matches the other OSes.
#[cfg(target_os = "linux")]
pub fn kept_folders() -> Result<Vec<PathBuf>> {
    Ok(vec![PathBuf::from(STATE_DIR)])
}

/// What an uninstall leaves for a reinstall and `purge` deletes: the saved state with the
/// device's keys, and the logs. `/var/run/groupn` stays, as on Linux.
///
/// # Errors
/// When this program's folder is unknown.
#[cfg(target_os = "macos")]
pub fn kept_folders() -> Result<Vec<PathBuf>> {
    Ok(vec![
        program_folder()?.join("state"),
        PathBuf::from(LOG_DIR),
    ])
}

/// The folder of this program, where its helper binaries and DLLs sit.
#[cfg(any(windows, target_os = "macos"))]
fn program_folder() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot find this program's path")?;
    exe.parent()
        .map(std::path::Path::to_owned)
        .context("this program has no folder")
}

/// Runs the agent until `shutdown` completes, then takes the tunnel down.
///
/// # Errors
/// When a folder, the endpoint or a part cannot be set up, or the server fails.
#[cfg(windows)]
pub async fn run(shutdown: impl Future<Output = ()>, log_ring: LogRing) -> Result<()> {
    use backend::windows::{Settings, TunPlatform, WindowsProbe, WireGuard};
    use ipc::Endpoint;
    use tokio_stream::StreamExt;

    let folder = program_folder()?;
    let data = windows::data_folder()?;
    windows::lock_down(&data).with_context(|| {
        format!(
            "cannot restrict {} to SYSTEM and Administrators",
            data.display()
        )
    })?;
    let app = crate::win_apps::program_in(&folder);
    let apps = AppSessions::default();
    let endpoint = Endpoint::agent();
    let (tracked, tracked_app) = (apps.clone(), app.clone());
    let incoming = ipc::pipe::incoming(endpoint.pipe())
        .with_context(|| format!("cannot listen on {endpoint}"))?
        .map(move |io| io.map(|io| crate::win_apps::Tracked::new(io, &tracked_app, &tracked)));
    tracing::info!("listening on {endpoint}");

    let run_dir = agent::resume::RunDir::new(data.join("run"));
    let left = run_dir.take_left();
    let steps = run_dir.steps();
    steps.done("hand-over read");
    apps.ask_reopen(&left.apps);
    crate::win_apps::reopen_when_installed(app, apps.clone());
    let keeper = backend::windows::connect_keeper();
    let platform = TunPlatform::new(Settings {
        wintun: folder.join("wintun.dll"),
        state_file: data.join("routes"),
        keeper: keeper.clone(),
    })
    .context("cannot set up the router's TUN")?;
    let tunnel = WireGuard::new(folder.join("wireguard.dll"), keeper);
    // The keeper holds a WireGuard adapter for 120 s after a hand-over; one this run was not
    // handed is removed before anything starts.
    for slot in swept_slots(&left) {
        if let Err(error) = tunnel.at(slot).sweep().await {
            tracing::warn!(%error, %slot, "removing a WireGuard adapter an earlier run left failed");
        }
    }
    start(
        platform,
        tunnel,
        WindowsProbe::new(),
        Keep {
            store: Store::in_dir(&data),
            diagnostics: DiagnosticsSources {
                log_ring,
                child_logs: Vec::new(),
            },
            steps,
            start: Start {
                left,
                run_dir: Some(run_dir),
                apps,
                updates: None,
            },
        },
        incoming,
        shutdown,
    )
    .await
}

/// Runs the agent until `shutdown` completes, then takes the tunnel down, or hands it over to
/// the next run when asked.
///
/// # Errors
/// When the group, a folder, the endpoint or a part cannot be set up, or the server fails.
#[cfg(target_os = "linux")]
pub async fn run(shutdown: impl Future<Output = ()>, log_ring: LogRing) -> Result<()> {
    use backend::linux::{LinuxProbe, Settings, TunPlatform, WireGuard};

    let incoming = unix::listen().await?;
    let state = PathBuf::from(STATE_DIR);
    unix::private_folder(&state)?;
    let run = PathBuf::from("/run/groupn");
    let run_dir = agent::resume::RunDir::new(&run);
    let left = run_dir.take_left();
    let steps = run_dir.steps();
    steps.done("hand-over read");
    let (hook, peer_naming) = agent::resolved_hook::open().await;
    let platform = TunPlatform::new(Settings {
        state_file: run.join("routes"),
        peer_naming,
    })
    .await
    .context("cannot set up the router's TUN")?;
    let tunnel = WireGuard::new();
    // The WireGuard links outlive a crash, so a link left up is swept before anything starts;
    // one handed over is taken over instead.
    for slot in swept_slots(&left) {
        WireGuard::for_slot(slot)
            .sweep()
            .await
            .context("cannot remove a WireGuard link left by an earlier run")?;
    }
    // A LAN direct link is never handed over, and with no agent nothing takes its peers back to
    // the hub when the LAN goes.
    if let Err(error) = backend::linux::direct::sweep().await {
        tracing::warn!(%error, "removing a LAN direct link an earlier run left failed");
    }
    start(
        platform,
        tunnel,
        LinuxProbe::new(),
        Keep {
            hook,
            store: Store::in_dir(&state),
            diagnostics: DiagnosticsSources {
                log_ring,
                child_logs: Vec::new(),
            },
            steps,
            start: Start {
                left,
                run_dir: Some(run_dir),
                apps: AppSessions::default(),
                updates: None,
            },
        },
        incoming,
        shutdown,
    )
    .await
}

/// Runs the agent until `shutdown` completes, then takes the tunnel down.
///
/// # Errors
/// When the group, a folder, the endpoint or a part cannot be set up, or the server fails.
#[cfg(target_os = "macos")]
pub async fn run(shutdown: impl Future<Output = ()>, log_ring: LogRing) -> Result<()> {
    use backend::macos::{MacProbe, Settings, TunPlatform, WireGuard, WireGuardSettings};

    let wireguard_log = PathBuf::from(LOG_DIR).join("wireguard-go.log");
    let folder = program_folder()?;
    let incoming = unix::listen().await?;
    let state = folder.join("state");
    unix::private_folder(&state)?;
    let run = PathBuf::from("/var/run/groupn");
    let run_dir = agent::resume::RunDir::new(&run);
    let left = run_dir.take_left();
    let steps = run_dir.steps();
    steps.done("hand-over read");
    let platform = TunPlatform::new(Settings {
        state_file: run.join("routes"),
    })
    .await
    .context("cannot set up the router's TUN")?
    .with_steps(steps.clone());
    let (router_events, router_received) = mpsc::channel(EVENT_QUEUE);
    // wireguard-go's stops reach the agent as the router's `TunLost`.
    let tunnel = WireGuard::new(
        WireGuardSettings {
            program: folder.join("wireguard-go"),
            state_dir: run,
            log_file: wireguard_log.clone(),
        },
        router_events.clone(),
    );
    // A crash leaves wireguard-go running with the key, so it is swept before anything starts;
    // one handed over is taken over instead.
    for slot in swept_slots(&left) {
        tunnel
            .at(slot)
            .sweep()
            .await
            .context("cannot stop a wireguard-go left by an earlier run")?;
    }
    start_with_events(
        platform,
        tunnel,
        MacProbe::new(),
        (router_events, router_received),
        Keep {
            store: Store::in_dir(&state),
            diagnostics: DiagnosticsSources {
                log_ring,
                child_logs: vec![("wireguard-go".to_owned(), wireguard_log)],
            },
            steps,
            start: Start {
                left,
                run_dir: Some(run_dir),
                apps: AppSessions::default(),
                updates: None,
            },
        },
        incoming,
        shutdown,
    )
    .await
}

/// The link slots whose links an earlier run may have left without handing them over: every slot
/// but the ones `left` names.
fn swept_slots(left: &agent::resume::Left) -> Vec<shared::tunnel::Slot> {
    let handed = left.left_slots();
    shared::tunnel::Slot::all()
        .filter(|slot| !handed.contains(slot))
        .collect()
}

#[cfg(not(target_os = "macos"))]
async fn start<P, W, S, I, IO>(
    platform: P,
    tunnel: W,
    probe: S,
    keep: Keep,
    incoming: I,
    shutdown: impl Future<Output = ()>,
) -> Result<()>
where
    P: OverlayPlatform,
    W: agent::parts::TunnelBackend,
    S: agent::parts::SystemProbe,
    I: tokio_stream::Stream<Item = io::Result<IO>>,
    IO: tokio::io::AsyncRead
        + tokio::io::AsyncWrite
        + tonic::transport::server::Connected<ConnectInfo = ipc::PeerInfo>
        + Send
        + Unpin
        + 'static,
{
    let events = mpsc::channel(EVENT_QUEUE);
    start_with_events(platform, tunnel, probe, events, keep, incoming, shutdown).await
}

/// Where the agent keeps its state, the logs its diagnostics export reads, where its start is
/// reported, and what the run before handed over.
struct Keep {
    /// Where systemd-resolved asks for the peers' names, when it does.
    #[cfg(target_os = "linux")]
    hook: Option<agent::resolved_hook::Hook>,
    store: Store,
    diagnostics: DiagnosticsSources,
    steps: Steps,
    start: Start,
}

/// Builds the transport, the router and the agent over this OS's parts, then serves.
async fn start_with_events<P, W, S, I, IO>(
    platform: P,
    tunnel: W,
    probe: S,
    (router_events, router_received): (mpsc::Sender<router::Event>, mpsc::Receiver<router::Event>),
    keep: Keep,
    incoming: I,
    shutdown: impl Future<Output = ()>,
) -> Result<()>
where
    P: OverlayPlatform,
    W: agent::parts::TunnelBackend,
    S: agent::parts::SystemProbe,
    I: tokio_stream::Stream<Item = io::Result<IO>>,
    IO: tokio::io::AsyncRead
        + tokio::io::AsyncWrite
        + tonic::transport::server::Connected<ConnectInfo = ipc::PeerInfo>
        + Send
        + Unpin
        + 'static,
{
    let (transport_events, transport_received) = mpsc::channel(EVENT_QUEUE);
    let client = Client::new(Some(transport_events));
    let updater_client = client.clone();
    let router = router::Router::new(platform, VpnExit::new(client.clone()), router_events);
    let network_changes = router.physical_changes();
    keep.steps.done("parts set up");
    let (agent, handle) = Agent::new(
        Parts {
            transport: client,
            router,
            tunnel,
            probe,
            clock: SystemClock,
        },
        AgentSettings::default(),
    );
    let agent = agent.with_steps(keep.steps);
    #[cfg(target_os = "linux")]
    let (agent, _adapter_watch) = match LinuxAdapters::start(handle.signals()).await {
        Ok((source, watch)) => (agent.with_adapter_source(source), Some(watch)),
        Err(error) => {
            tracing::warn!(%error, "the adapters cannot be read; adapter rules are only stored");
            (
                agent.with_adapter_enforcement(shared::AdapterEnforcement::NotYet),
                None,
            )
        }
    };
    #[cfg(target_os = "macos")]
    let (agent, _adapter_watch) = match MacAdapters::start(handle.signals()).await {
        Ok((source, watch)) => (agent.with_adapter_source(source), Some(watch)),
        Err(error) => {
            tracing::warn!(%error, "the adapters cannot be read; adapter rules are only stored");
            (
                agent.with_adapter_enforcement(shared::AdapterEnforcement::NotYet),
                None,
            )
        }
    };
    #[cfg(windows)]
    let (agent, _adapter_watch) = match WindowsAdapters::start(handle.signals()) {
        Ok((source, watch)) => (agent.with_adapter_source(source), Some(watch)),
        Err(error) => {
            tracing::warn!(%error, "the adapters cannot be read; adapter rules are only stored");
            (
                agent.with_adapter_enforcement(shared::AdapterEnforcement::NotYet),
                None,
            )
        }
    };
    #[cfg(target_os = "linux")]
    if let Some(hook) = keep.hook {
        tokio::spawn(hook.serve(handle.peer_names()));
    }
    tokio::spawn(relay_events(transport_received, handle.signals()));
    tokio::spawn(relay_router_events(router_received, handle.signals()));
    tokio::spawn(relay_network_changes(network_changes, handle.signals()));
    let mut start = keep.start;
    start.updates = keep.store.path().parent().map(|state_dir| {
        Updates::new(UpdateConfig {
            state_dir: state_dir.to_owned(),
            run_dir: start.run_dir.clone(),
            client: updater_client,
            status: handle.status(),
            events: handle.events().clone(),
        })
    });
    serve(
        agent,
        handle,
        keep.store,
        keep.diagnostics,
        start,
        incoming,
        shutdown,
    )
    .await?;
    Ok(())
}

#[cfg(windows)]
pub mod windows {
    use std::{
        io,
        path::{Path, PathBuf},
        ptr,
    };

    use ipc::win_security::{SecurityDescriptor, check, wide};
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        Security::{
            Authorization::{SE_FILE_OBJECT, SetNamedSecurityInfoW},
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
            OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };

    /// The agent's folder: owned by Administrators, full control for SYSTEM and Administrators
    /// only, inherited by everything inside, nothing inherited from ProgramData.
    const DATA_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

    /// `%ProgramData%\GrouPN`, which holds the state file, the router's state and the logs.
    ///
    /// # Errors
    /// When `ProgramData` is not set.
    pub fn data_folder() -> io::Result<PathBuf> {
        let data = std::env::var_os("ProgramData")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ProgramData is not set"))?;
        Ok(PathBuf::from(data).join("GrouPN"))
    }

    /// Creates `dir` if missing and gives it [`DATA_SDDL`], also over a folder a user created
    /// first (anyone may create folders in ProgramData). The new DACL reaches the files inside.
    ///
    /// # Errors
    /// When the folder cannot be created or its security set.
    pub fn lock_down(dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let descriptor = SecurityDescriptor::from_sddl(DATA_SDDL)?;
        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl = ptr::null_mut();
        let mut owner = ptr::null_mut();
        // SAFETY: the descriptor lives across the calls; the out pointers are valid and end up
        // pointing into it.
        unsafe {
            check(GetSecurityDescriptorDacl(
                descriptor.as_ptr(),
                &mut present,
                &mut dacl,
                &mut defaulted,
            ))?;
            check(GetSecurityDescriptorOwner(
                descriptor.as_ptr(),
                &mut owner,
                &mut defaulted,
            ))?;
        }
        let path = dir.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a path that is not text")
        })?;
        let path = wide(path);
        // SAFETY: `path` is NUL-terminated; `owner` and `dacl` point into the live descriptor.
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                ptr::null_mut(),
                dacl,
                ptr::null(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix {
    use std::{
        fs, io,
        os::unix::fs::{PermissionsExt, chown},
        path::Path,
        time::Duration,
    };

    use anyhow::{Context, Result};
    use ipc::{AGENT_GROUP, Endpoint, uds};
    use tracing::{info, warn};

    /// How long to wait for the group at boot, when the directory may not answer yet (M0.4).
    const GROUP_WAIT: Duration = Duration::from_secs(30);
    const GROUP_RETRY: Duration = Duration::from_secs(2);

    /// Finds the agent's group, waiting a little at boot, and listens on the socket.
    pub async fn listen() -> Result<uds::Incoming> {
        let gid = group().await?;
        let endpoint = Endpoint::agent();
        let incoming = uds::incoming(endpoint.socket(), gid)
            .with_context(|| format!("cannot listen on {endpoint}"))?;
        info!("listening on {endpoint}, group {AGENT_GROUP} ({gid})");
        Ok(incoming)
    }

    async fn group() -> Result<u32> {
        let deadline = tokio::time::Instant::now() + GROUP_WAIT;
        loop {
            match uds::resolve_group(AGENT_GROUP) {
                Ok(gid) => return Ok(gid),
                Err(error) if tokio::time::Instant::now() < deadline => {
                    warn!("cannot find group {AGENT_GROUP} yet: {error}");
                    tokio::time::sleep(GROUP_RETRY).await;
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("the group {AGENT_GROUP} is missing; create it as the steps say")
                    });
                }
            }
        }
    }

    /// Creates `dir` if missing and makes it root's alone (0700), also over a folder that
    /// existed with another owner or mode.
    pub fn private_folder(dir: &Path) -> Result<()> {
        let fix = || -> io::Result<()> {
            fs::create_dir_all(dir)?;
            chown(dir, Some(0), Some(0))?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        };
        fix().with_context(|| format!("cannot make {} root's alone", dir.display()))
    }
}
