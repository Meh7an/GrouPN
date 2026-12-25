//! wg0 through WireGuardNT: the agent loads the official `wireguard.dll` and sets the adapter's
//! address, MTU and routes. The keeper service creates and holds the adapter (M1.2), so it can
//! outlive the agent across an upgrade; without a keeper the agent creates it itself, and it goes
//! with the process. Either way no key is on disk.
//!
//! Each connected hub has an adapter of its own, by slot (v0.3 M2.1): slot 0 keeps 0.2.x's
//! `GrouPN`, slot n is `GrouPN <n+1>`. A keeper of protocol 1 holds slot 0's only; the agent makes
//! the others itself then, and they go with it.

use std::{
    ffi::c_void,
    fmt, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use keeper::Adapter as Kept;
use libloading::os::windows::{Library, Symbol};
use router::{
    Network,
    socket2::{Domain, Protocol, Socket, Type},
};
use shared::{
    Ipv4Network, Overlay, Timestamp, WgPublicKey,
    tunnel::{LinkSpec, Slot},
};
use tokio::task::spawn_blocking;
use windows_sys::{
    Win32::{Foundation::ERROR_MORE_DATA, NetworkManagement::Ndis::NET_LUID_LH},
    core::GUID,
};

use super::{
    Keeper,
    direct::DirectLink,
    network::{self, AdapterSetup, Family},
    platform::bind_interface,
    sys::is,
};
use crate::{
    overlay::{OverlayInterface, RoutePolicy, subnet_routes},
    routes::Route,
    wg_config::{self, Config, PeerChange},
};

/// The discard port, which the nudge goes to.
const DISCARD_PORT: u16 = 9;
/// `WIREGUARD_ADAPTER_STATE_UP`.
const STATE_UP: i32 = 1;
const STATE_DOWN: i32 = 0;
/// A few peers' worth; the DLL says when it needs more.
const CONFIG_SIZE: usize = 4096;

/// Why wg0 could not be brought up or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("loading {path} failed")]
    Load {
        path: String,
        #[source]
        source: libloading::Error,
    },
    #[error("{what} failed")]
    Windows {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    /// Another adapter has this device's overlay address, such as the old app's tunnel.
    #[error("{address} is already on {adapter}")]
    AddressTaken { address: IpAddr, adapter: String },
    /// A direct link is only opened where Windows drops what is not for this device.
    #[error("forwarding or weak host receive is on, so a LAN peer could reach past this device")]
    TakesOthersPackets,
    /// The task was cancelled, or it panicked.
    #[error("the task stopped")]
    Stopped,
}

impl Error {
    pub(super) fn windows(what: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Windows { what, source }
    }
}

/// wg0's state and counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub up: bool,
    pub mtu: Option<u16>,
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// wg0 on Windows.
#[derive(Debug)]
pub struct WireGuard {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    dll: PathBuf,
    keeper: Option<Arc<Keeper>>,
    slot: Slot,
    /// The slot's adapter, as the keeper names it.
    kept: Kept,
    adapter: Mutex<Option<Adapter>>,
}

impl WireGuard {
    /// The first slot's adapter through `dll`, the official `wireguard.dll`, loaded by this path
    /// only; the adapter comes from `keeper` when there is one.
    pub fn new(dll: PathBuf, keeper: Option<Arc<Keeper>>) -> Self {
        Self::with(dll, keeper, Slot::FIRST)
    }

    /// The adapter of `slot`, through the same DLL and keeper.
    #[must_use]
    pub fn at(&self, slot: Slot) -> Self {
        Self::with(self.shared.dll.clone(), self.shared.keeper.clone(), slot)
    }

    fn with(dll: PathBuf, keeper: Option<Arc<Keeper>>, slot: Slot) -> Self {
        Self {
            shared: Arc::new(Shared {
                dll,
                keeper,
                slot,
                kept: Kept::wireguard(slot.index()).unwrap_or(Kept::WireGuard),
                adapter: Mutex::new(None),
            }),
        }
    }

    /// Opens the slot's LAN direct link as `link` says, on the adapter of its hub, which is up.
    ///
    /// # Errors
    /// Returns why the peers could not be put on the adapter; it is the hub's alone then.
    pub async fn open_direct(&self, link: &LinkSpec) -> Result<DirectLink, Error> {
        DirectLink::open(
            self.shared.dll.clone(),
            self.shared.kept,
            self.shared.slot,
            link,
        )
        .await
    }

    /// Brings the adapter up as `link` says with every route, replacing the one that is up.
    ///
    /// # Errors
    /// Returns why the adapter could not be made or set up; nothing of it is left then.
    pub async fn up(&self, link: &LinkSpec) -> Result<(), Error> {
        self.up_with(link, RoutePolicy::Full).await
    }

    /// Brings the adapter up as `link` and `routes` say, replacing the one that is up: it is
    /// removed and made again, which is also how a change of policy is made. With
    /// [`RoutePolicy::PinnedOnly`] the adapter holds the overlay address as a `/32`, so Windows
    /// adds no connected overlay route, and no route of ours is added; WireGuardNT makes none
    /// from the peer's allowed IPs. The routes of an adapter go with it, so `down` and `sweep`
    /// leave nothing of either policy.
    ///
    /// # Errors
    /// Returns why the adapter could not be made or set up; nothing of it is left then.
    pub async fn up_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), Error> {
        let link = link.clone();
        self.blocking(move |shared| shared.up(&link, routes)).await
    }

    /// The adapter's interface index and name while wg0 is up, which pinned services' sockets
    /// are bound to; `None` while it is not. Windows names the adapter as the keeper made it.
    pub fn interface(&self) -> Option<OverlayInterface> {
        let luid = self.shared.lock().as_ref()?.luid;
        match network::index_of_luid(luid) {
            Ok(index) => Some(OverlayInterface {
                index,
                name: network::alias(luid),
            }),
            Err(error) => {
                tracing::warn!(%error, "reading wg0's interface index failed");
                None
            }
        }
    }

    /// Sends the hub one datagram through wg0, to its discard port. wgframe's stream was just
    /// replaced, and the hub's WireGuard keeps sending to the old stream's endpoint until a
    /// packet from this device shows it the new one (M0.4 measured 15 s of silence without it).
    ///
    /// # Errors
    /// Returns why the adapter or the socket failed; wg0 not up is [`io::ErrorKind::NotFound`].
    pub fn nudge(&self, overlay: Overlay) -> io::Result<()> {
        let luid = self
            .shared
            .lock()
            .as_ref()
            .map(Adapter::luid)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "wg0 is not up"))?;
        send_to_discard(luid, overlay.server_address())
    }

    /// Takes wg0 down, also one an earlier run left with the keeper; nothing to take down is no
    /// error.
    ///
    /// # Errors
    /// Returns why the adapter could not be removed.
    pub async fn down(&self) -> Result<(), Error> {
        self.blocking(Shared::down).await
    }

    /// Takes over the adapter an earlier run handed over when it is set as `link` says: the hub
    /// as its first peer, this device's key and its overlay address. Returns whether it was kept.
    ///
    /// # Errors
    /// Returns why the keeper or the driver could not be asked.
    pub async fn adopt(&self, link: &LinkSpec) -> Result<bool, Error> {
        self.adopt_with(link, RoutePolicy::Full).await
    }

    /// As [`adopt`](Self::adopt), for an adapter made with `routes`: one made with the other
    /// policy is not kept, as its address has another prefix length.
    ///
    /// # Errors
    /// Returns why the keeper or the driver could not be asked.
    pub async fn adopt_with(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, Error> {
        let link = link.clone();
        self.blocking(move |shared| shared.adopt(&link, routes))
            .await
    }

    /// Leaves wg0 up with the keeper for the next run. Without a keeper it goes down. Returns
    /// whether it was left up.
    ///
    /// # Errors
    /// Returns why the keeper could not be asked, or the adapter removed.
    pub async fn hand_over(&self) -> Result<bool, Error> {
        self.blocking(Shared::hand_over).await
    }

    /// Removes a wg0 an earlier run left with the keeper that this run will not take over.
    ///
    /// # Errors
    /// Returns why the keeper could not be asked.
    pub async fn sweep(&self) -> Result<(), Error> {
        self.blocking(Shared::release).await
    }

    /// Reads wg0's state and counters.
    ///
    /// # Errors
    /// Returns why the driver could not be asked.
    pub async fn stats(&self) -> Result<Stats, Error> {
        self.blocking(|shared| match &*shared.lock() {
            Some(adapter) => adapter.stats(),
            None => Ok(Stats::default()),
        })
        .await
    }

    /// Runs `work` on the blocking pool: the driver and the keeper may take their time.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Shared) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let shared = Arc::clone(&self.shared);
        spawn_blocking(move || work(&shared))
            .await
            .map_err(|_| Error::Stopped)?
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Option<Adapter>> {
        self.adapter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The keeper, when it holds this slot's adapter: an older keeper holds the first slot's
    /// only.
    fn keeper(&self) -> Option<&Keeper> {
        self.keeper
            .as_deref()
            .filter(|keeper| keeper.holds(self.kept))
    }

    fn up(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), Error> {
        let mut adapter = self.lock();
        *adapter = None;
        self.release()?;
        let address = IpAddr::V4(link.address);
        if let Some(holder) = network::holder_of(address, None)
            .map_err(Error::windows("reading this machine's addresses"))?
        {
            return Err(Error::AddressTaken {
                address,
                adapter: network::alias(holder),
            });
        }
        let api = Arc::new(Api::load(&self.dll)?);
        let made = match self.keeper() {
            Some(keeper) => {
                let made = keeper
                    .make(self.kept)
                    .map_err(Error::windows("asking the keeper for the adapter"))?;
                Adapter::open(api, made.luid, self.kept)
            }
            None => Adapter::create(api, self.kept),
        };
        let set_up = made.and_then(|mut made| made.set_up(link, routes).map(|()| made));
        match set_up {
            Ok(made) => {
                *adapter = Some(made);
                Ok(())
            }
            Err(error) => {
                if let Err(release) = self.release() {
                    tracing::warn!(error = %release, "removing the half-made adapter failed");
                }
                Err(error)
            }
        }
    }

    fn down(&self) -> Result<(), Error> {
        if let Some(adapter) = self.lock().take() {
            // Down first: an adapter the keeper holds stays until the keeper removes it.
            if let Err(error) = adapter.set_state(STATE_DOWN) {
                tracing::warn!(%error, "setting wg0 down failed");
            }
        }
        self.release()
    }

    fn adopt(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, Error> {
        let Some(keeper) = self.keeper() else {
            return Ok(false);
        };
        let Some(luid) = keeper
            .claim(self.kept)
            .map_err(Error::windows("asking the keeper for the kept adapter"))?
        else {
            return Ok(false);
        };
        let mut adapter = Adapter::open(Arc::new(Api::load(&self.dll)?), luid, self.kept)?;
        let address = IpAddr::V4(link.address);
        let holder = network::holder_with_prefix(address, None)
            .map_err(Error::windows("reading this machine's addresses"))?;
        let made_with = holder.and_then(|(_, prefix)| RoutePolicy::from_address_prefix_len(prefix));
        let set = adapter.state()? == STATE_UP
            && holder.map(|(holder, _)| holder) == Some(luid)
            && made_with == Some(routes)
            && wg_config::set_for(link, adapter.configuration()?.as_bytes());
        if set {
            adapter.keep_only_hub(link)?;
            tracing::info!(
                adapter = %self.kept.name(),
                "kept the WireGuard adapter the last run handed over"
            );
            *self.lock() = Some(adapter);
        }
        Ok(set)
    }

    fn hand_over(&self) -> Result<bool, Error> {
        let Some(keeper) = self.keeper() else {
            self.down()?;
            return Ok(false);
        };
        // Closing this run's handle leaves the keeper's adapter up, configured.
        if self.lock().take().is_none() {
            return Ok(false);
        }
        keeper
            .keep(self.kept)
            .map_err(Error::windows("asking the keeper to keep the adapter"))
    }

    /// Has the keeper remove its adapter; without a keeper there is none outside this process.
    fn release(&self) -> Result<(), Error> {
        match self.keeper() {
            Some(keeper) => keeper
                .remove(self.kept)
                .map_err(Error::windows("asking the keeper to remove the adapter")),
            None => Ok(()),
        }
    }
}

type CreateAdapter = unsafe extern "system" fn(*const u16, *const u16, *const GUID) -> *mut c_void;
type OpenAdapter = unsafe extern "system" fn(*const u16) -> *mut c_void;
type CloseAdapter = unsafe extern "system" fn(*mut c_void);
type GetAdapterLuid = unsafe extern "system" fn(*mut c_void, *mut NET_LUID_LH);
type SetAdapterState = unsafe extern "system" fn(*mut c_void, i32) -> i32;
type GetAdapterState = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type SetConfiguration = unsafe extern "system" fn(*mut c_void, *const u8, u32) -> i32;
type GetConfiguration = unsafe extern "system" fn(*mut c_void, *mut u8, *mut u32) -> i32;

/// The DLL's functions; `wireguard.h` declares them.
pub(super) struct Api {
    // Holds the DLL in memory for the pointers below.
    _library: Library,
    create: CreateAdapter,
    open: OpenAdapter,
    close: CloseAdapter,
    luid: GetAdapterLuid,
    set_state: SetAdapterState,
    get_state: GetAdapterState,
    set_configuration: SetConfiguration,
    get_configuration: GetConfiguration,
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Api").finish_non_exhaustive()
    }
}

impl Api {
    pub(super) fn load(path: &Path) -> Result<Self, Error> {
        let failed = |source| Error::Load {
            path: path.display().to_string(),
            source,
        };
        if !path.is_absolute() {
            return Err(Error::Windows {
                what: "wireguard.dll",
                source: io::Error::new(io::ErrorKind::InvalidInput, "its path is not absolute"),
            });
        }
        // Only the DLL's own folder and System32 are searched, so nothing planted elsewhere loads.
        let flags = libloading::os::windows::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
            | libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32;
        // SAFETY: the official DLL runs nothing but its own initialization.
        let library = unsafe { Library::load_with_flags(path, flags) }.map_err(failed)?;
        // SAFETY: each name's type is the one `wireguard.h` declares, and the functions are called
        // only while `library` lives.
        unsafe {
            Ok(Self {
                create: function(&library, b"WireGuardCreateAdapter\0").map_err(failed)?,
                open: function(&library, b"WireGuardOpenAdapter\0").map_err(failed)?,
                close: function(&library, b"WireGuardCloseAdapter\0").map_err(failed)?,
                luid: function(&library, b"WireGuardGetAdapterLUID\0").map_err(failed)?,
                set_state: function(&library, b"WireGuardSetAdapterState\0").map_err(failed)?,
                get_state: function(&library, b"WireGuardGetAdapterState\0").map_err(failed)?,
                set_configuration: function(&library, b"WireGuardSetConfiguration\0")
                    .map_err(failed)?,
                get_configuration: function(&library, b"WireGuardGetConfiguration\0")
                    .map_err(failed)?,
                _library: library,
            })
        }
    }
}

/// # Safety
/// `F` must be the type of the function `name`.
unsafe fn function<F: Copy>(library: &Library, name: &[u8]) -> Result<F, libloading::Error> {
    // SAFETY: the caller promises the type.
    let symbol: Symbol<F> = unsafe { library.get(name) }?;
    Ok(*symbol)
}

/// This run's handle on the WireGuardNT adapter. Closing it removes an adapter this process
/// created; the keeper's stays.
pub(super) struct Adapter {
    api: Arc<Api>,
    handle: *mut c_void,
    luid: u64,
    /// The hub, whose counters are the link's; LAN peers may be on the adapter too.
    hub: Option<WgPublicKey>,
}

// SAFETY: the DLL's functions may be called from any thread, one at a time here.
unsafe impl Send for Adapter {}

impl fmt::Debug for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adapter")
            .field("luid", &self.luid)
            .finish_non_exhaustive()
    }
}

impl Adapter {
    fn create(api: Arc<Api>, kept: Kept) -> Result<Self, Error> {
        let name = super::sys::wide(&kept.name());
        let guid = GUID::from_u128(kept.guid());
        // SAFETY: both strings are NUL-terminated and the GUID outlives the call.
        let handle = unsafe { (api.create)(name.as_ptr(), name.as_ptr(), &guid) };
        Self::from_handle(api, handle, "making the adapter")
    }

    /// Opens the keeper's adapter `kept` by name, and checks that it is the one with `luid`.
    pub(super) fn open(api: Arc<Api>, luid: u64, kept: Kept) -> Result<Self, Error> {
        let name = super::sys::wide(&kept.name());
        // SAFETY: the name is NUL-terminated and outlives the call.
        let handle = unsafe { (api.open)(name.as_ptr()) };
        let adapter = Self::from_handle(api, handle, "opening the keeper's adapter")?;
        if adapter.luid != luid {
            return Err(Error::windows("opening the keeper's adapter")(
                io::Error::other("the adapter by that name is another one"),
            ));
        }
        Ok(adapter)
    }

    fn from_handle(api: Arc<Api>, handle: *mut c_void, what: &'static str) -> Result<Self, Error> {
        if handle.is_null() {
            return Err(Error::windows(what)(io::Error::last_os_error()));
        }
        let mut luid = NET_LUID_LH::default();
        // SAFETY: `handle` is an open adapter and `luid` a valid out pointer.
        unsafe { (api.luid)(handle, &mut luid) };
        Ok(Self {
            api,
            handle,
            // SAFETY: every bit pattern of the union is a valid `u64`.
            luid: unsafe { luid.Value },
            hub: None,
        })
    }

    pub(super) fn luid(&self) -> u64 {
        self.luid
    }

    fn set_up(&mut self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), Error> {
        self.hub = link.first_peer().map(|hub| hub.public_key);
        self.configure(&Config::for_link(link))?;
        let address = IpAddr::V4(link.address);
        self.set_mtu(link)?;
        network::add_address(self.luid, address, routes.address_prefix_len())
            .map_err(Error::windows("setting wg0's address"))?;
        self.set_state(STATE_UP)?;
        // The address' own prefix routes the overlay under `Full`; nothing is added otherwise.
        for network in subnet_routes(link, routes) {
            self.route(&network)?;
        }
        Ok(())
    }

    fn set_mtu(&self, link: &LinkSpec) -> Result<(), Error> {
        network::set_up_interface(AdapterSetup {
            luid: self.luid,
            family: Family::V4,
            mtu: Some(u32::from(link.mtu)),
        })
        .map_err(Error::windows("setting wg0's MTU"))
    }

    /// Takes off what a run that crashed left of its LAN direct link: the peers, one of which may
    /// hold an address no one watches, and their MTU.
    fn keep_only_hub(&mut self, link: &LinkSpec) -> Result<(), Error> {
        self.hub = link.first_peer().map(|hub| hub.public_key);
        let others: Vec<_> = wg_config::peers(self.configuration()?.as_bytes())
            .into_iter()
            .filter(|peer| Some(peer.public_key) != self.hub)
            .map(|peer| PeerChange::remove(peer.public_key))
            .collect();
        if !others.is_empty() {
            self.configure(&Config::change(None, &others))?;
            self.set_mtu(link)?;
        }
        Ok(())
    }

    fn route(&self, network: &Ipv4Network) -> Result<(), Error> {
        let route = Route {
            network: Network {
                address: IpAddr::V4(network.network()),
                prefix_len: network.prefix_len(),
            },
            luid: self.luid,
            next_hop: None,
            metric: 0,
        };
        network::add_route(&route)
            .map(drop)
            .map_err(Error::windows("adding a wg0 route"))
    }

    pub(super) fn configure(&self, config: &Config) -> Result<(), Error> {
        let bytes = config.as_bytes();
        let len = u32::try_from(bytes.len()).map_err(|_| too_long())?;
        // SAFETY: the buffer holds `len` bytes, is 8-aligned and outlives the call.
        let done = unsafe { (self.api.set_configuration)(self.handle, bytes.as_ptr(), len) };
        ok(done, "configuring wg0")
    }

    fn set_state(&self, state: i32) -> Result<(), Error> {
        // SAFETY: `handle` is an open adapter.
        ok(
            unsafe { (self.api.set_state)(self.handle, state) },
            "setting wg0's state",
        )
    }

    fn state(&self) -> Result<i32, Error> {
        let mut state = STATE_DOWN;
        // SAFETY: `handle` is an open adapter and `state` a valid out pointer.
        ok(
            unsafe { (self.api.get_state)(self.handle, &mut state) },
            "reading wg0's state",
        )?;
        Ok(state)
    }

    fn stats(&self) -> Result<Stats, Error> {
        let state = self.state()?;
        let config = self.configuration()?;
        let peer = wg_config::peers(config.as_bytes())
            .into_iter()
            .find(|peer| Some(peer.public_key) == self.hub)
            .map(|peer| peer.stats)
            .unwrap_or_default();
        let mtu = network::interface_mtu(self.luid).map_err(Error::windows("reading wg0's MTU"))?;
        Ok(Stats {
            up: state == STATE_UP,
            mtu: u16::try_from(mtu).ok(),
            latest_handshake: peer.latest_handshake,
            received_bytes: peer.received_bytes,
            sent_bytes: peer.sent_bytes,
        })
    }

    pub(super) fn configuration(&self) -> Result<Config, Error> {
        let mut size = CONFIG_SIZE;
        loop {
            let mut config = Config::with_size(size);
            let mut len = u32::try_from(config.len()).map_err(|_| too_long())?;
            // SAFETY: the buffer holds `len` bytes, is 8-aligned and outlives the call.
            let done =
                unsafe { (self.api.get_configuration)(self.handle, config.as_mut_ptr(), &mut len) };
            if done != 0 {
                return Ok(config);
            }
            let error = io::Error::last_os_error();
            if !is(&error, ERROR_MORE_DATA) {
                return Err(Error::windows("reading wg0's configuration")(error));
            }
            // The size needed may grow between calls.
            size = (len as usize).max(size) + 1024;
        }
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed once.
        unsafe { (self.api.close)(self.handle) };
        self.handle = ptr::null_mut();
    }
}

/// Sends the overlay `address` one datagram through the adapter with `luid`, to its discard port.
pub(super) fn send_to_discard(luid: u64, address: Ipv4Addr) -> io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    bind_interface(&socket, false, network::index_of_luid(luid)?)?;
    let to = SocketAddr::from((address, DISCARD_PORT));
    socket.send_to(&[0], &to.into())?;
    Ok(())
}

fn too_long() -> Error {
    Error::windows("wg0's configuration")(io::Error::from(io::ErrorKind::InvalidInput))
}

/// Turns a Win32 `BOOL` into an error.
fn ok(done: i32, what: &'static str) -> Result<(), Error> {
    if done == 0 {
        Err(Error::windows(what)(io::Error::last_os_error()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_needs_an_absolute_path() {
        assert!(Api::load(Path::new("wireguard.dll")).is_err());
    }

    #[test]
    fn test_load_reports_a_missing_dll() {
        let missing = std::env::temp_dir().join("groupn-no-such-wireguard.dll");
        let error = Api::load(&missing).unwrap_err();
        assert!(matches!(error, Error::Load { .. }), "{error}");
    }

    #[test]
    fn test_down_and_stats_are_harmless_while_nothing_is_up() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let wireguard = WireGuard::new(PathBuf::from(r"C:\none\wireguard.dll"), None);
            wireguard.down().await.unwrap();
            assert_eq!(wireguard.stats().await.unwrap(), Stats::default());
        });
    }

    #[test]
    fn test_interface_is_none_while_nothing_is_up() {
        let wireguard = WireGuard::new(PathBuf::from(r"C:\none\wireguard.dll"), None);
        assert_eq!(wireguard.interface(), None);
    }

    #[test]
    fn test_without_a_keeper_nothing_is_handed_over_or_swept() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let wireguard = WireGuard::new(PathBuf::from(r"C:\none\wireguard.dll"), None);
            assert!(!wireguard.hand_over().await.unwrap());
            wireguard.sweep().await.unwrap();
        });
    }
}
