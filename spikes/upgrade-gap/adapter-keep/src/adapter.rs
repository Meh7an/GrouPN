use std::{
    ffi::c_void,
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use windows_sys::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        NetworkManagement::Ndis::NET_LUID_LH,
        System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW},
    },
    core::GUID,
};

type Handle = *mut c_void;
type CreateAdapter = unsafe extern "system" fn(*const u16, *const u16, *const GUID) -> Handle;
type OpenAdapter = unsafe extern "system" fn(*const u16) -> Handle;
type CloseAdapter = unsafe extern "system" fn(Handle);
type GetAdapterLuid = unsafe extern "system" fn(Handle, *mut NET_LUID_LH);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Create,
    Open,
}

#[derive(Debug)]
struct Options<'a> {
    prefix: &'static str,
    dll: &'a Path,
    action: Action,
    name: &'a str,
    hold: Duration,
    close: bool,
}

impl<'a> Options<'a> {
    fn parse(args: &'a [String]) -> Result<Self, String> {
        let [kind, dll, action, name, rest @ ..] = args else {
            return Err("missing arguments".to_owned());
        };
        let prefix = match kind.as_str() {
            "wintun" => "Wintun",
            "wireguard" => "WireGuard",
            other => return Err(format!("unknown kind {other}")),
        };
        let action = match action.as_str() {
            "create" => Action::Create,
            "open" => Action::Open,
            other => return Err(format!("unknown action {other}")),
        };
        let mut options = Self {
            prefix,
            dll: Path::new(dll),
            action,
            name,
            hold: Duration::ZERO,
            close: false,
        };
        let mut rest = rest.iter();
        while let Some(flag) = rest.next() {
            match flag.as_str() {
                "--close" => options.close = true,
                "--hold-secs" => {
                    let secs = rest.next().ok_or("--hold-secs needs a value")?;
                    options.hold = Duration::from_secs(secs.parse().map_err(|_| "bad seconds")?);
                }
                other => return Err(format!("unknown flag {other}")),
            }
        }
        Ok(options)
    }
}

/// The loaded DLL, freed on drop.
struct Library(HMODULE);

impl Library {
    fn load(path: &Path) -> io::Result<Self> {
        let wide = wide(path.as_os_str());
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let module = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_WITH_ALTERED_SEARCH_PATH,
            )
        };
        if module.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(module))
    }

    /// # Safety
    /// `T` must be the function pointer type the export really has.
    unsafe fn get<T: Copy>(&self, name: &str) -> io::Result<T> {
        let mut symbol = name.as_bytes().to_vec();
        symbol.push(0);
        // SAFETY: `symbol` is NUL-terminated and the module is loaded.
        let address = unsafe { GetProcAddress(self.0, symbol.as_ptr()) }
            .ok_or_else(|| io::Error::other(format!("{name} is not exported")))?;
        // SAFETY: the caller names the export's real type; both are pointer-sized.
        Ok(unsafe { std::mem::transmute_copy(&address) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the module was loaded by `load` and is freed once.
        unsafe { FreeLibrary(self.0) };
    }
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

fn stamp(text: &str) {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    println!(
        "{}.{:03} {text}",
        since_epoch.as_secs(),
        since_epoch.subsec_millis()
    );
}

pub fn run(args: &[String]) -> Result<(), String> {
    let options = Options::parse(args)?;
    let library =
        Library::load(options.dll).map_err(|error| format!("loading the DLL: {error}"))?;
    let name = wide(std::ffi::OsStr::new(options.name));
    let prefix = options.prefix;
    // SAFETY: the types match wintun.h and wireguard.h, which share this shape.
    let (create, open, close, luid_of) = unsafe {
        (
            library.get::<CreateAdapter>(&format!("{prefix}CreateAdapter")),
            library.get::<OpenAdapter>(&format!("{prefix}OpenAdapter")),
            library.get::<CloseAdapter>(&format!("{prefix}CloseAdapter")),
            library.get::<GetAdapterLuid>(&format!("{prefix}GetAdapterLUID")),
        )
    };
    let (create, open, close, luid_of) = (
        create.map_err(|error| error.to_string())?,
        open.map_err(|error| error.to_string())?,
        close.map_err(|error| error.to_string())?,
        luid_of.map_err(|error| error.to_string())?,
    );

    let started = Instant::now();
    // SAFETY: `name` is NUL-terminated; a null GUID asks the driver for a random one.
    let handle = unsafe {
        match options.action {
            Action::Create => create(name.as_ptr(), name.as_ptr(), std::ptr::null()),
            Action::Open => open(name.as_ptr()),
        }
    };
    let took = started.elapsed();
    if handle.is_null() {
        let error = io::Error::last_os_error();
        stamp(&format!(
            "{:?} {} failed after {took:?}: {error}",
            options.action, options.name
        ));
        return Err(error.to_string());
    }
    let mut luid = NET_LUID_LH { Value: 0 };
    // SAFETY: `handle` is a live adapter handle and `luid` is writable.
    unsafe { luid_of(handle, &mut luid) };
    // SAFETY: reading the union's plain 64-bit view.
    let value = unsafe { luid.Value };
    stamp(&format!(
        "{:?} {} took {took:?}, luid {value:#x}",
        options.action, options.name
    ));

    if !options.hold.is_zero() {
        stamp(&format!("holding for {:?}", options.hold));
        thread::sleep(options.hold);
    }
    if options.close {
        // SAFETY: `handle` is live and closed once.
        unsafe { close(handle) };
        stamp("closed the handle");
    } else {
        stamp("exiting without closing the handle");
        std::process::exit(0);
    }
    Ok(())
}
