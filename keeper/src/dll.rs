//! Creating the adapters through the official `wireguard.dll` and `wintun.dll`, which sit next
//! to the keeper. Both export the same three calls under their own prefix.

use std::{
    ffi::c_void,
    fmt, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library, Symbol,
};
use windows_sys::core::GUID;

use crate::{
    hold::{Made, Maker},
    pipe::wide,
    protocol::Adapter,
};

type CreateAdapter = unsafe extern "system" fn(*const u16, *const u16, *const GUID) -> *mut c_void;
type CloseAdapter = unsafe extern "system" fn(*mut c_void);
/// `NET_LUID` is a 64-bit union, so a `u64` stands in for it.
type GetAdapterLuid = unsafe extern "system" fn(*mut c_void, *mut u64);

/// One DLL's adapter calls.
struct Api {
    // Holds the DLL in memory for the pointers below.
    _library: Library,
    create: CreateAdapter,
    close: CloseAdapter,
    luid: GetAdapterLuid,
}

impl Api {
    fn load(path: &Path, prefix: &str) -> Result<Self, String> {
        let failed =
            |error: libloading::Error| format!("loading {} failed: {error}", path.display());
        // Only the DLL's own folder and System32 are searched, so nothing planted elsewhere loads.
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        // SAFETY: the official DLLs run nothing but their own initialization.
        let library = unsafe { Library::load_with_flags(path, flags) }.map_err(failed)?;
        // SAFETY: each name's type is the one `wireguard.h` and `wintun.h` declare, and the
        // functions are called only while `library` lives.
        unsafe {
            Ok(Self {
                create: function(&library, &format!("{prefix}CreateAdapter")).map_err(failed)?,
                close: function(&library, &format!("{prefix}CloseAdapter")).map_err(failed)?,
                luid: function(&library, &format!("{prefix}GetAdapterLUID")).map_err(failed)?,
                _library: library,
            })
        }
    }
}

/// # Safety
/// `F` must be the type of the function `name`.
unsafe fn function<F: Copy>(library: &Library, name: &str) -> Result<F, libloading::Error> {
    let name = format!("{name}\0");
    // SAFETY: the caller promises the type.
    let symbol: Symbol<F> = unsafe { library.get(name.as_bytes()) }?;
    Ok(*symbol)
}

/// Creates adapters with the DLLs in `folder`, each loaded on first use.
pub struct Dlls {
    folder: PathBuf,
    wireguard: Option<Arc<Api>>,
    wintun: Option<Arc<Api>>,
}

impl fmt::Debug for Dlls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dlls")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

impl Dlls {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            wireguard: None,
            wintun: None,
        }
    }

    fn api(&mut self, adapter: Adapter) -> Result<Arc<Api>, String> {
        let (slot, file, prefix) = match adapter {
            Adapter::WireGuard | Adapter::WireGuardSlot(_) => {
                (&mut self.wireguard, "wireguard.dll", "WireGuard")
            }
            Adapter::Router => (&mut self.wintun, "wintun.dll", "Wintun"),
        };
        if let Some(api) = slot {
            return Ok(Arc::clone(api));
        }
        let api = Arc::new(Api::load(&self.folder.join(file), prefix)?);
        *slot = Some(Arc::clone(&api));
        Ok(api)
    }
}

impl Maker for Dlls {
    type Adapter = DllAdapter;

    fn make(&mut self, adapter: Adapter) -> Result<DllAdapter, String> {
        let api = self.api(adapter)?;
        let name = wide(&adapter.name());
        let guid = GUID::from_u128(adapter.guid());
        // SAFETY: both strings are NUL-terminated and the GUID outlives the call.
        let handle = unsafe { (api.create)(name.as_ptr(), name.as_ptr(), &guid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            return Err(format!(
                "making the {} adapter failed: {error}",
                adapter.name()
            ));
        }
        let mut luid = 0;
        // SAFETY: `handle` is an open adapter and `luid` a valid out pointer.
        unsafe { (api.luid)(handle, &mut luid) };
        Ok(DllAdapter { api, handle, luid })
    }
}

/// An adapter the keeper created; closing its handle removes it.
pub struct DllAdapter {
    api: Arc<Api>,
    handle: *mut c_void,
    luid: u64,
}

// SAFETY: the DLLs' functions may be called from any thread; the keeper calls them under one
// lock.
unsafe impl Send for DllAdapter {}

impl fmt::Debug for DllAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DllAdapter")
            .field("luid", &self.luid)
            .finish_non_exhaustive()
    }
}

impl Made for DllAdapter {
    fn luid(&self) -> u64 {
        self.luid
    }
}

impl Drop for DllAdapter {
    fn drop(&mut self) {
        // SAFETY: the adapter is ours, open, and closed once.
        unsafe { (self.api.close)(self.handle) };
    }
}
