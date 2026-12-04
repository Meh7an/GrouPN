//! wg0 through WireGuardNT: the agent loads the official `wireguard.dll`, makes the adapter, and
//! sets its address, MTU and routes. The adapter goes with the process, so no key is on disk and
//! nothing outlives a crash.

use std::{
    ffi::c_void,
    fmt, io,
    net::IpAddr,
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use libloading::os::windows::{Library, Symbol};
use router::Network;
use shared::{
    ClientProfile, Ipv4Network, Timestamp,
    method::{OVERLAY_PREFIX_LEN, overlay_network},
};
use tokio::task::spawn_blocking;
use windows_sys::{
    Win32::{Foundation::ERROR_MORE_DATA, NetworkManagement::Ndis::NET_LUID_LH},
    core::GUID,
};

use super::{
    network::{self, AdapterSetup, Family},
    sys::is,
};
use crate::{
    routes::Route,
    wg_config::{self, Config},
};

/// The adapter's name and tunnel type. Never `wg0`: the old app's tunnel has that name.
const ADAPTER_NAME: &str = "GrouPN";
/// Fixed, so Windows treats each run as the same network.
const ADAPTER_GUID: GUID = GUID {
    data1: 0x5f2b_9c10,
    data2: 0x7e34,
    data3: 0x4d86,
    data4: [0xa1, 0x0b, 0x3c, 0x95, 0xd8, 0x47, 0xe2, 0x6f],
};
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
    /// The task was cancelled, or it panicked.
    #[error("the task stopped")]
    Stopped,
}

impl Error {
    fn windows(what: &'static str) -> impl FnOnce(io::Error) -> Self {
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

/// wg0 on Windows. Dropping it removes the adapter.
#[derive(Debug)]
pub struct WireGuard {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    dll: PathBuf,
    adapter: Mutex<Option<Adapter>>,
}

impl WireGuard {
    /// wg0 through `dll`, the official `wireguard.dll`, loaded by this path only.
    pub fn new(dll: PathBuf) -> Self {
        Self {
            shared: Arc::new(Shared {
                dll,
                adapter: Mutex::new(None),
            }),
        }
    }

    /// Brings wg0 up for `profile`, replacing the one that is up.
    ///
    /// # Errors
    /// Returns why the adapter could not be made or set up; nothing of it is left then.
    pub async fn up(&self, profile: &ClientProfile) -> Result<(), Error> {
        let shared = Arc::clone(&self.shared);
        let profile = profile.clone();
        spawn_blocking(move || shared.up(&profile))
            .await
            .map_err(|_| Error::Stopped)?
    }

    /// Takes wg0 down; nothing to take down is no error.
    ///
    /// # Errors
    /// Returns why the adapter could not be removed.
    pub async fn down(&self) -> Result<(), Error> {
        let shared = Arc::clone(&self.shared);
        spawn_blocking(move || {
            *shared.lock() = None;
        })
        .await
        .map_err(|_| Error::Stopped)
    }

    /// Reads wg0's state and counters.
    ///
    /// # Errors
    /// Returns why the driver could not be asked.
    pub async fn stats(&self) -> Result<Stats, Error> {
        let shared = Arc::clone(&self.shared);
        spawn_blocking(move || match &*shared.lock() {
            Some(adapter) => adapter.stats(),
            None => Ok(Stats::default()),
        })
        .await
        .map_err(|_| Error::Stopped)?
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Option<Adapter>> {
        self.adapter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn up(&self, profile: &ClientProfile) -> Result<(), Error> {
        let mut adapter = self.lock();
        *adapter = None;
        let address = IpAddr::V4(profile.peer.address());
        if let Some(holder) = network::holder_of(address, None)
            .map_err(Error::windows("reading this machine's addresses"))?
        {
            return Err(Error::AddressTaken {
                address,
                adapter: network::alias(holder),
            });
        }
        let api = Arc::new(Api::load(&self.dll)?);
        let made = Adapter::create(api)?;
        made.set_up(profile)?;
        *adapter = Some(made);
        Ok(())
    }
}

type CreateAdapter = unsafe extern "system" fn(*const u16, *const u16, *const GUID) -> *mut c_void;
type CloseAdapter = unsafe extern "system" fn(*mut c_void);
type GetAdapterLuid = unsafe extern "system" fn(*mut c_void, *mut NET_LUID_LH);
type SetAdapterState = unsafe extern "system" fn(*mut c_void, i32) -> i32;
type GetAdapterState = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type SetConfiguration = unsafe extern "system" fn(*mut c_void, *const u8, u32) -> i32;
type GetConfiguration = unsafe extern "system" fn(*mut c_void, *mut u8, *mut u32) -> i32;

/// The DLL's functions; `wireguard.h` declares them.
struct Api {
    // Holds the DLL in memory for the pointers below.
    _library: Library,
    create: CreateAdapter,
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
    fn load(path: &Path) -> Result<Self, Error> {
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

/// A WireGuardNT adapter, removed when dropped.
struct Adapter {
    api: Arc<Api>,
    handle: *mut c_void,
    luid: u64,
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
    fn create(api: Arc<Api>) -> Result<Self, Error> {
        let name = super::sys::wide(ADAPTER_NAME);
        // SAFETY: both strings are NUL-terminated and the GUID outlives the call.
        let handle = unsafe { (api.create)(name.as_ptr(), name.as_ptr(), &ADAPTER_GUID) };
        if handle.is_null() {
            return Err(Error::windows("making the adapter")(
                io::Error::last_os_error(),
            ));
        }
        let mut luid = NET_LUID_LH::default();
        // SAFETY: `handle` is an open adapter and `luid` a valid out pointer.
        unsafe { (api.luid)(handle, &mut luid) };
        Ok(Self {
            api,
            handle,
            // SAFETY: every bit pattern of the union is a valid `u64`.
            luid: unsafe { luid.Value },
        })
    }

    fn set_up(&self, profile: &ClientProfile) -> Result<(), Error> {
        self.configure(&Config::for_profile(profile))?;
        let address = IpAddr::V4(profile.peer.address());
        network::set_up_interface(AdapterSetup {
            luid: self.luid,
            family: Family::V4,
            mtu: Some(u32::from(profile.node_mtu)),
        })
        .map_err(Error::windows("setting wg0's MTU"))?;
        network::add_address(self.luid, address, OVERLAY_PREFIX_LEN)
            .map_err(Error::windows("setting wg0's address"))?;
        self.set_state(STATE_UP)?;
        for network in &profile.lan_routes {
            // The address' own prefix routes the overlay.
            if *network != overlay_network() {
                self.route(network)?;
            }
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
        };
        network::add_route(&route)
            .map(drop)
            .map_err(Error::windows("adding a wg0 route"))
    }

    fn configure(&self, config: &Config) -> Result<(), Error> {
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

    fn stats(&self) -> Result<Stats, Error> {
        let mut state = STATE_DOWN;
        // SAFETY: `handle` is an open adapter and `state` a valid out pointer.
        ok(
            unsafe { (self.api.get_state)(self.handle, &mut state) },
            "reading wg0's state",
        )?;
        let config = self.configuration()?;
        let peer = wg_config::peer_stats(config.as_bytes()).unwrap_or_default();
        let mtu = network::interface_mtu(self.luid).map_err(Error::windows("reading wg0's MTU"))?;
        Ok(Stats {
            up: state == STATE_UP,
            mtu: u16::try_from(mtu).ok(),
            latest_handshake: peer.latest_handshake,
            received_bytes: peer.received_bytes,
            sent_bytes: peer.sent_bytes,
        })
    }

    fn configuration(&self) -> Result<Config, Error> {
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
        // SAFETY: the adapter is ours, open, and closed once; closing removes it.
        unsafe {
            (self.api.set_state)(self.handle, STATE_DOWN);
            (self.api.close)(self.handle);
        }
        self.handle = ptr::null_mut();
    }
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
            let wireguard = WireGuard::new(PathBuf::from(r"C:\none\wireguard.dll"));
            wireguard.down().await.unwrap();
            assert_eq!(wireguard.stats().await.unwrap(), Stats::default());
        });
    }
}
