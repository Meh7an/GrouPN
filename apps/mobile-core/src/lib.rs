//! The GrouPN agent inside a phone's VPN, for the Android and iOS apps through UniFFI: Android's
//! `VpnService` (M4.1) and iOS's packet tunnel extension (v0.3 M7.3).
//!
//! The agent's own state machine runs here unchanged ([`agent::Agent`]); this crate supplies the
//! phone's parts: one TUN that the router and every hub's GotaTun share ([`tun`]), the address
//! swap that lets several hubs share it ([`flows`]), the router's platform ([`platform`]), GotaTun
//! as WireGuard ([`wireguard`]), and the transport kept outside the VPN ([`transport`]).
//! The app implements [`Host`] and drives a [`Core`]; the status reaches it through a
//! [`StatusListener`], the logs through [`Host::log`].
#![cfg(unix)]

mod bundle;
mod devices;
mod direct;
mod directory;
mod engine;
mod flows;
mod logging;
mod names;
mod platform;
#[cfg(feature = "sealed")]
mod sealed;
mod status;
mod transport;
mod tun;
#[cfg(feature = "updater")]
mod updates;
mod wireguard;

use std::{
    fmt,
    fs::File,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use agent::store::{Saved, Store};
use tokio::{runtime::Runtime, task::JoinHandle};

use crate::engine::Engine;
#[cfg(feature = "sealed")]
pub use crate::sealed::{OpenError, SealedState, has_sealed_state, start_over, state_key_length};
#[cfg(feature = "updater")]
pub use crate::updates::{
    DownloadWatch, DownloadedRelease, NewestRelease, UpdateError, UpdateNetwork, download_release,
    newest_release,
};
pub use crate::{
    bundle::{BundleKind, BundlePreview, HubImport, HubPreview, preview_bundle},
    devices::{DeviceAddressRecord, DeviceListRecord, DeviceRecord, HubListState, ListedHubRecord},
    directory::{
        Level, LocalServiceRecord, PeerKind, PeerRecord, RuleList, RuleRecord, ServiceList,
        ServiceProtocol, ServiceReach, ServiceRecord,
    },
    names::{NameSupport, PeerNameList, PeerNameRecord},
    status::{
        Connection, ExitRoute, HubRecord, LanDirectOffer, Profile, ReconnectCause, RouteState,
        Routes, Selection, Status, TunnelStatus,
    },
};

uniffi::setup_scaffolding!();

/// Tokio workers: the router's stack and GotaTun keep threads of their own.
const WORKERS: usize = 2;

/// What the app does for the core.
#[uniffi::export(with_foreign)]
pub trait Host: Send + Sync {
    /// `VpnService.protect(fd)`: whether the socket now bypasses the VPN. On iOS the extension's
    /// sockets do so by themselves.
    fn protect(&self, fd: i32) -> bool;

    /// Establishes the VPN interface `request` describes and returns its descriptor, detached so
    /// the core owns and closes it; a negative value when the system refused. Each call replaces
    /// the interface before it, which the core closes once the new one is in use. One read or write
    /// of the descriptor is one packet.
    fn open_tun(&self, request: TunRequest) -> i32;

    /// Nothing wants the interface any more, and the core has closed its descriptor. Android's
    /// interface is gone with it; iOS keeps the routes until the extension takes them away.
    fn close_tun(&self);

    /// One line for the app's log.
    fn log(&self, level: LogLevel, target: String, message: String);
}

/// Receives the agent's status, once at once and then at each change. Called on a core thread,
/// so it must return quickly.
#[uniffi::export(with_foreign)]
pub trait StatusListener: Send + Sync {
    fn on_status(&self, status: Status);
}

/// The interface the core asks the app to establish. Addresses, routes and excluded routes are
/// `address/prefix`; the first address is the source of every route, so their order counts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TunRequest {
    pub addresses: Vec<String>,
    pub routes: Vec<String>,
    /// Kept on the physical network although a route covers them (`excludeRoute`, API 33).
    pub excluded_routes: Vec<String>,
    pub dns_servers: Vec<String>,
    /// The zones a bare name is looked up in (`addSearchDomain`).
    pub search_domains: Vec<String>,
    /// The only names, with their subdomains, the servers are to be asked for
    /// (`NEDNSSettings.matchDomains`); empty for every name, as always on Android, which cannot
    /// choose.
    #[uniffi(default = [])]
    pub match_domains: Vec<String>,
    pub mtu: u16,
    /// Only these packages use the VPN (`addAllowedApplication`, with the app itself); when
    /// empty, every package but `disallowed_apps` does.
    pub allowed_apps: Vec<String>,
    /// These packages keep out of the VPN (`addDisallowedApplication`); empty when
    /// `allowed_apps` is not.
    pub disallowed_apps: Vec<String>,
}

/// The physical network Android routes by now (`ConnectivityManager`'s default network).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhysicalNetwork {
    /// The interface's name, such as `wlan0`.
    pub interface: String,
    pub index: u32,
    /// Its DNS servers, as addresses.
    pub resolvers: Vec<String>,
    pub gateway: Option<String>,
    /// The phone's IPv4 addresses on it, each with its prefix length: `192.168.1.20/24`.
    pub addresses: Vec<String>,
    /// Whether it is Wi-Fi or Ethernet. Mobile data can have a private address too, but no LAN.
    pub is_lan: bool,
}

/// How much a log line matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

/// What a rules import took and what it skipped.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RulesImport {
    pub always: u32,
    pub never: u32,
    pub skipped: Vec<SkippedRule>,
    /// The packages the file sent through a hub, taken as plain *always* apps: Android's app
    /// list only decides which apps use the VPN.
    #[uniffi(default = [])]
    pub apps_without_hub: Vec<String>,
}

/// Which hubs the user left on, whether or not they run now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct HubsLeftOn {
    pub selected: bool,
    /// Any hub but the selected one.
    pub others: bool,
}

/// A line of a rules file the import skipped.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkippedRule {
    /// The line number, from 1.
    pub line: u32,
    pub text: String,
    pub reason: String,
}

/// The diagnostics report, redacted as the desktop's export is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagnosticsReport {
    pub file_name: String,
    pub text: String,
}

/// Why a call failed; `reason` is for the log and the error message.
#[derive(Debug, uniffi::Error)]
pub enum CoreError {
    /// The bundle, rules or network given are not valid.
    Invalid { reason: String },
    /// The agent refused or failed.
    Failed { reason: String },
    /// The call needs the server, which this phone cannot reach now: off, in the Internet
    /// profile, between connections, or no answer.
    Offline { reason: String },
    /// Another peer, `by`, has the address asked for.
    AddressTaken { by: String },
    /// Only an admin can make this change.
    AdminOnly,
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid { reason } | Self::Failed { reason } | Self::Offline { reason } => {
                f.write_str(reason)
            }
            Self::AddressTaken { by } => write!(f, "{by} already uses that address"),
            Self::AdminOnly => f.write_str("only an admin can make this change"),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<agent::Error> for CoreError {
    fn from(error: agent::Error) -> Self {
        Self::Failed {
            reason: error.to_string(),
        }
    }
}

impl From<std::io::Error> for CoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed {
            reason: error.to_string(),
        }
    }
}

/// The core as the app holds it: one runtime and one agent, for the life of the VpnService.
#[derive(uniffi::Object)]
pub struct Core {
    runtime: Runtime,
    engine: Engine,
    listener: Mutex<Option<JoinHandle<()>>>,
    /// The lock on the state, on systems where another process may open it, until the shutdown.
    lock: Mutex<Option<File>>,
}

impl fmt::Debug for Core {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Core").finish_non_exhaustive()
    }
}

impl Core {
    /// Starts the agent on what `store` had `saved`, with `lock` held for it.
    fn run(
        store: Store,
        saved: Saved,
        resting: bool,
        lock: Option<File>,
        host: Arc<dyn Host>,
    ) -> Result<Arc<Self>, CoreError> {
        logging::forward_to(Arc::clone(&host));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKERS)
            .thread_name("groupn-core")
            .enable_all()
            .build()?;
        let engine = runtime.block_on(Engine::run(store, saved, resting, host))?;
        Ok(Arc::new(Self {
            runtime,
            engine,
            listener: Mutex::new(None),
            lock: Mutex::new(lock),
        }))
    }

    /// Runs a change, which is done only once it is on the disk.
    fn change<T>(
        &self,
        change: impl Future<Output = Result<T, CoreError>>,
    ) -> Result<T, CoreError> {
        let value = self.runtime.block_on(change)?;
        self.engine.check_saved()?;
        Ok(value)
    }
}

#[uniffi::export]
impl Core {
    /// Starts the agent, off, with the hubs and rules saved in `state_dir` (the app's private
    /// files). Nothing connects until [`Core::connect`] and [`Core::release_hubs`].
    ///
    /// # Errors
    /// Returns why the runtime, the TUN's reader or the saved state could not be set up.
    #[uniffi::constructor]
    pub fn new(state_dir: String, host: Arc<dyn Host>) -> Result<Arc<Self>, CoreError> {
        let store = Store::in_dir(Path::new(&state_dir));
        let saved = store.load()?;
        Self::run(store, saved, false, None, host)
    }

    /// Takes a device bundle (a `.groupn` file's bytes) and the selection the next connect uses,
    /// replacing the profile before it.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for bytes that are not a bundle; otherwise the agent's refusal.
    pub fn import_bundle(&self, bundle: Vec<u8>, selection: Selection) -> Result<(), CoreError> {
        self.change(self.engine.import(&bundle, selection.into()))
    }

    /// The hub a device bundle is from: the name it has here or would get, and whether an import
    /// replaces it.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for bytes that are not a GrouPN phone's bundle.
    pub fn preview_hub(&self, bundle: Vec<u8>) -> Result<HubPreview, CoreError> {
        self.runtime.block_on(self.engine.preview_hub(&bundle))
    }

    /// Adds a device bundle's hub beside the others, or replaces the keys and address of one
    /// already here, which keeps its profile and exit. `selection` is a new hub's; `name` is what
    /// to call it, by default its present or its bundle's name.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for bytes that are not a GrouPN phone's bundle or a name that is
    /// not one DNS label; otherwise the agent's refusal, such as an overlay another hub has or
    /// one hub too many.
    pub fn import_hub(
        &self,
        bundle: Vec<u8>,
        selection: Selection,
        name: Option<String>,
    ) -> Result<HubImport, CoreError> {
        self.change(
            self.engine
                .import_hub(&bundle, selection.into(), name.as_deref()),
        )
    }

    /// Turns on the hub `id`, one that is not the selected one. While the hubs are held it is only
    /// noted, and comes on with [`Core::release_hubs`].
    ///
    /// # Errors
    /// Returns the agent's refusal, such as an overlay the phone's own network uses.
    pub fn connect_hub(&self, id: String) -> Result<(), CoreError> {
        self.change(self.engine.connect_hub(&id))
    }

    /// Turns off the hub `id`. The rules that go through it keep acting.
    ///
    /// # Errors
    /// Returns the agent's refusal.
    pub fn disconnect_hub(&self, id: String) -> Result<(), CoreError> {
        self.change(self.engine.disconnect_hub(&id))
    }

    /// Makes the hub `id` the selected one. Each hub stays on or off as it is.
    ///
    /// # Errors
    /// Returns the agent's refusal.
    pub fn select_hub(&self, id: String) -> Result<(), CoreError> {
        self.change(self.engine.select_hub(&id))
    }

    /// Names the hub `id` and returns the name it got, which a number follows when another hub
    /// has it.
    ///
    /// # Errors
    /// For a name that is not one DNS label.
    pub fn rename_hub(&self, id: String, name: String) -> Result<String, CoreError> {
        self.change(self.engine.rename_hub(&id, &name))
    }

    /// Forgets the hub `id`, one that is not the selected one. Its rules stay and wait for it.
    ///
    /// # Errors
    /// For the selected hub, or the agent's refusal.
    pub fn remove_hub(&self, id: String) -> Result<(), CoreError> {
        self.change(self.engine.remove_hub(&id))
    }

    /// Turns the hubs off for now, the selected one too `with_selected`, keeping which ones the
    /// user left on: the network has GrouPN off, or the VpnService is gone. *Always* rules and
    /// kept services may keep a narrow VPN up.
    ///
    /// # Errors
    /// Returns the agent's refusal.
    pub fn hold_hubs(&self, with_selected: bool) -> Result<(), CoreError> {
        self.runtime.block_on(self.engine.hold_hubs(with_selected))
    }

    /// Notes that the user left the selected hub on, when [`Core::connect`] has to wait for a
    /// network GrouPN runs on.
    ///
    /// # Errors
    /// Once the core was shut down, or when it could not be saved.
    pub fn leave_on(&self) -> Result<(), CoreError> {
        self.change(self.engine.leave_on())
    }

    /// Brings back the hubs the user left on, once the VpnService runs; the selected one comes
    /// on with [`Core::connect`].
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn release_hubs(&self) -> Result<(), CoreError> {
        self.runtime.block_on(self.engine.release_hubs())
    }

    /// Which hubs the user left on.
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn hubs_left_on(&self) -> Result<HubsLeftOn, CoreError> {
        self.runtime.block_on(self.engine.hubs_left_on())
    }

    /// Connects the selected hub with `selection`, or with the one saved.
    ///
    /// # Errors
    /// Returns the agent's refusal: no profile, an exit the profile lacks, a TUN Android
    /// refused.
    pub fn connect(&self, selection: Option<Selection>) -> Result<(), CoreError> {
        self.runtime
            .block_on(self.engine.connect(selection.map(Into::into)))
    }

    /// Disconnects the selected hub; *always* rules and kept services may keep a narrow VPN up.
    ///
    /// # Errors
    /// Returns the agent's refusal.
    pub fn disconnect(&self) -> Result<(), CoreError> {
        self.change(self.engine.disconnect())
    }

    /// Changes the profile or the exit, in place while connected.
    ///
    /// # Errors
    /// As [`Core::connect`].
    pub fn select(&self, selection: Selection) -> Result<(), CoreError> {
        self.change(self.engine.select(selection.into()))
    }

    /// The routing rules, *always* first.
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn rules(&self) -> Result<Vec<RuleRecord>, CoreError> {
        self.runtime.block_on(self.engine.rules())
    }

    /// Adds a domain (with its subdomains or not), address, range or ports (`tcp/443`) to `list`.
    /// `hub` is the id of the hub an *always* rule goes through, by default the selected one.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for a value that is no rule, a rule a list holds already, or a hub
    /// this phone does not have; otherwise the agent's refusal of the new plan.
    #[uniffi::method(default(hub = None))]
    pub fn add_rule(
        &self,
        list: RuleList,
        value: String,
        subdomains: bool,
        hub: Option<String>,
    ) -> Result<(), CoreError> {
        self.change(
            self.engine
                .add_rule(list, &value, subdomains, hub.as_deref()),
        )
    }

    /// Makes the rule `rule` names what the rest says, as [`Core::add_rule`] takes it.
    ///
    /// # Errors
    /// As [`Core::add_rule`], and when no list holds `rule`.
    pub fn update_rule(
        &self,
        rule: RuleRecord,
        list: RuleList,
        value: String,
        subdomains: bool,
        hub: Option<String>,
    ) -> Result<(), CoreError> {
        self.change(
            self.engine
                .update_rule(&rule, list, &value, subdomains, hub.as_deref()),
        )
    }

    /// Removes the rule `rule` names.
    ///
    /// # Errors
    /// When no list holds it, or the agent refuses the new plan.
    pub fn remove_rule(&self, rule: RuleRecord) -> Result<(), CoreError> {
        self.change(self.engine.remove_rule(&rule))
    }

    /// Makes `packages` the application rules, all in `list`: *never* is "all apps except
    /// these", *always* is "only these apps". The other list's applications go.
    ///
    /// # Errors
    /// For a package name that is no application id, or the agent's refusal.
    pub fn set_apps(&self, list: RuleList, packages: Vec<String>) -> Result<(), CoreError> {
        self.change(self.engine.set_apps(list, &packages))
    }

    /// Adds a rules file's rules (`groupn-rules/4`) to the lists.
    ///
    /// # Errors
    /// Returns the agent's refusal of the new plan.
    pub fn import_rules(&self, rules_file: String) -> Result<RulesImport, CoreError> {
        self.change(self.engine.import_rules(rules_file.as_bytes()))
    }

    /// The rules as a rules file, for export.
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn rules_file(&self) -> Result<String, CoreError> {
        self.runtime.block_on(self.engine.rules_file())
    }

    /// The peers as the server lists them now.
    ///
    /// # Errors
    /// [`CoreError::Offline`] unless connected in LAN or Full.
    pub fn peers(&self) -> Result<Vec<PeerRecord>, CoreError> {
        self.runtime.block_on(self.engine.peers())
    }

    /// The other devices on every connected hub, a device on several of them once. A hub that is
    /// slow or does not answer is in the list with how it stands, and holds it up for a few
    /// seconds at most; with no hub connected the list is empty.
    ///
    /// # Errors
    /// [`CoreError::Failed`] once the core was shut down.
    pub fn devices(&self) -> Result<DeviceListRecord, CoreError> {
        self.runtime.block_on(self.engine.devices())
    }

    /// The names this phone and its hubs' peers are reached by, as they answer now. It asks no
    /// hub.
    ///
    /// # Errors
    /// [`CoreError::Failed`] once the core was shut down.
    pub fn peer_names(&self) -> Result<PeerNameList, CoreError> {
        self.engine.peer_names()
    }

    /// The peers' services with this phone's levels: read now while connected in LAN or Full,
    /// otherwise the list saved at the last sync.
    ///
    /// # Errors
    /// When the server is reachable in principle but does not answer.
    pub fn services(&self) -> Result<ServiceList, CoreError> {
        self.runtime.block_on(self.engine.services())
    }

    /// Sets this phone's level for one peer's service; `None` follows the peer's own. It is for
    /// every hub, or for the hub whose id `hub` is alone.
    ///
    /// # Errors
    /// For a service the saved list does not hold, or the agent's refusal.
    #[uniffi::method(default(hub = None))]
    pub fn set_service_level(
        &self,
        peer: String,
        protocol: ServiceProtocol,
        port: u16,
        level: Option<Level>,
        hub: Option<String>,
    ) -> Result<(), CoreError> {
        self.change(
            self.engine
                .set_service_level(&peer, protocol, port, level, hub),
        )
    }

    /// The services this phone offers.
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn local_services(&self) -> Result<Vec<LocalServiceRecord>, CoreError> {
        self.runtime.block_on(self.engine.local_services())
    }

    /// Replaces the services this phone offers; they are announced now when the server can be
    /// reached, otherwise at the next sync.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for a name or port the server would refuse.
    pub fn set_local_services(
        &self,
        services: Vec<LocalServiceRecord>,
    ) -> Result<Vec<LocalServiceRecord>, CoreError> {
        self.change(self.engine.set_local_services(services))
    }

    /// The host numbers the server has free.
    ///
    /// # Errors
    /// [`CoreError::Offline`] unless connected in LAN or Full.
    pub fn free_addresses(&self) -> Result<Vec<u32>, CoreError> {
        self.runtime.block_on(self.engine.free_addresses())
    }

    /// Moves this phone to the overlay's host `host` (2 to 254) and returns the new address.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for a host out of range, [`CoreError::AddressTaken`],
    /// [`CoreError::AdminOnly`] where the server lets only an admin move phones, or
    /// [`CoreError::Offline`].
    pub fn request_address(&self, host: u32) -> Result<String, CoreError> {
        self.change(self.engine.request_address(host))
    }

    /// The diagnostics report, with `client` describing the app.
    ///
    /// # Errors
    /// Only once the core was shut down.
    pub fn diagnostics(&self, client: String) -> Result<DiagnosticsReport, CoreError> {
        self.runtime.block_on(self.engine.diagnostics(&client))
    }

    /// Tells the core which physical network Android routes by now, or that there is none.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for a resolver or gateway that is not an address.
    pub fn set_network(&self, network: Option<PhysicalNetwork>) -> Result<(), CoreError> {
        self.engine.set_network(network.as_ref())
    }

    /// Turns LAN direct on or off for this phone and saves it. Off, every peer that is direct
    /// goes back to its hub at once.
    ///
    /// # Errors
    /// Once the core was shut down, or when it could not be saved.
    pub fn set_lan_direct(&self, on: bool) -> Result<(), CoreError> {
        self.change(self.engine.set_lan_direct(on))
    }

    /// Tells the core whether the screen is on: a minute after it went off the phone's traffic to
    /// the devices on its LAN goes through the hub, until the screen is on again.
    pub fn set_screen_on(&self, on: bool) {
        self.engine.set_screen_on(on);
    }

    /// The status now.
    pub fn status(&self) -> Status {
        self.engine.status()
    }

    /// Sends the status to `listener` now and at each change, replacing the listener before it;
    /// `None` stops sending.
    pub fn set_status_listener(&self, listener: Option<Arc<dyn StatusListener>>) {
        let task = listener.map(|listener| self.runtime.spawn(self.engine.watch(listener)));
        let previous = std::mem::replace(
            &mut *self.listener.lock().unwrap_or_else(PoisonError::into_inner),
            task,
        );
        if let Some(previous) = previous {
            previous.abort();
        }
    }

    /// Disconnects and stops the agent, for the VpnService's end; the core is unusable after.
    pub fn shutdown(&self) {
        self.set_status_listener(None);
        self.runtime.block_on(self.engine.shutdown());
        drop(
            self.lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}
