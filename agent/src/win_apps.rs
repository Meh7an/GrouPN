//! Reopening the Windows app after an upgrade (M1.2). The MSI closes the app to replace its
//! files; this run notes which signed-in sessions had it connected, hands them to the next run,
//! and that run starts the app there again, in the tray, once the installer is done.

use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    pin::Pin,
    ptr,
    task::{Context, Poll},
    thread,
    time::{Duration, Instant},
};

use agent::resume::AppSessions;
use ipc::PeerInfo;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tonic::transport::server::Connected;
use tracing::{info, warn};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
        RemoteDesktop::{ProcessIdToSessionId, WTSQueryUserToken},
        Threading::{
            CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, OpenMutexW, OpenProcess,
            PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW, STARTUPINFOW, SYNCHRONIZATION_SYNCHRONIZE,
        },
    },
};

const APP_EXE: &str = "GrouPN.exe";
/// Windows Installer holds this mutex while an installation runs; files an installer may still
/// put back must not be in use.
const INSTALLER_MUTEX: &str = r"Global\_MSIExecute";
const INSTALLER_WAIT: Duration = Duration::from_secs(10 * 60);
const INSTALLER_POLL: Duration = Duration::from_secs(1);
/// Starts the app without its window, as an upgrade should leave it.
const TRAY_OPTION: &str = "--tray";
const DESKTOP: &str = r"winsta0\default";
/// Longer than any path Windows gives a program.
const PATH_CAPACITY: usize = 32 * 1024;

/// A connection to the agent's pipe that counts as the app's in its session while it is open.
pub struct Tracked<IO> {
    io: IO,
    session: Option<u32>,
    apps: AppSessions,
}

impl<IO: Connected<ConnectInfo = PeerInfo>> Tracked<IO> {
    /// Tracks `io` when its caller is `app`.
    pub fn new(io: IO, app: &Path, apps: &AppSessions) -> Self {
        let session = app_session(io.connect_info().pid, app);
        if let Some(session) = session {
            apps.opened(session);
        }
        Self {
            io,
            session,
            apps: apps.clone(),
        }
    }
}

impl<IO> Drop for Tracked<IO> {
    fn drop(&mut self) {
        if let Some(session) = self.session {
            self.apps.closed(session, Instant::now());
        }
    }
}

impl<IO: Connected> Connected for Tracked<IO> {
    type ConnectInfo = IO::ConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.io.connect_info()
    }
}

impl<IO: AsyncRead + Unpin> AsyncRead for Tracked<IO> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<IO: AsyncWrite + Unpin> AsyncWrite for Tracked<IO> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// The app's program that the MSI installs with this agent, in `folder`, the agent's own.
///
/// Each version has its own folder so an upgrade never mixes the files of two builds: Windows
/// Installer keeps an installed file whose version is not older, and a trimmed app breaks when
/// its framework and its WinRT runtime come from different builds.
pub fn program_in(folder: &Path) -> PathBuf {
    folder
        .join("app")
        .join(env!("CARGO_PKG_VERSION"))
        .join(APP_EXE)
}

/// The session of the process `pid` when it runs `app`.
fn app_session(pid: u32, app: &Path) -> Option<u32> {
    if pid == 0 || !program_of(pid).is_some_and(|program| same_path(&program, app)) {
        return None;
    }
    let mut session = 0;
    // SAFETY: `session` is a valid out pointer.
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

fn program_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: a query-only open of a process id; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut name = vec![0u16; PATH_CAPACITY];
    let mut len = u32::try_from(name.len()).unwrap_or(u32::MAX);
    // SAFETY: `name` holds `len` units and `len` is a valid in-out pointer.
    let done = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len)
    };
    close(process);
    (done != 0).then(|| PathBuf::from(OsString::from_wide(&name[..len as usize])))
}

/// Windows paths compare without case.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Starts `app` in the sessions the last run asked for, once no installer runs, on a thread of
/// its own.
pub fn reopen_when_installed(app: PathBuf, apps: AppSessions) {
    if apps.to_reopen().is_empty() {
        return;
    }
    thread::spawn(move || {
        wait_for_installer();
        for session in apps.to_reopen() {
            match start_app(session, &app) {
                Ok(()) => {
                    info!(session, "reopened the app after the upgrade");
                    apps.reopened(session);
                }
                Err(error) => warn!(%error, session, "reopening the app failed"),
            }
        }
    });
}

fn wait_for_installer() {
    let name = wide(INSTALLER_MUTEX);
    let deadline = Instant::now() + INSTALLER_WAIT;
    while Instant::now() < deadline {
        // SAFETY: `name` is NUL-terminated; the handle is closed at once.
        let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
        if mutex.is_null() {
            return;
        }
        close(mutex);
        thread::sleep(INSTALLER_POLL);
    }
    warn!("an installer still runs; reopening the app anyway");
}

/// Starts `app` in the tray as the user signed in to `session`.
fn start_app(session: u32, app: &Path) -> io::Result<()> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `token` is a valid out pointer; this process runs as SYSTEM.
    if unsafe { WTSQueryUserToken(session, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let started = start_as(token, app);
    close(token);
    started
}

fn start_as(token: HANDLE, app: &Path) -> io::Result<()> {
    let mut environment = ptr::null_mut();
    // SAFETY: `token` is the user's primary token and `environment` a valid out pointer.
    if unsafe { CreateEnvironmentBlock(&mut environment, token, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let program = app.to_string_lossy();
    let folder = app
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned())
        .unwrap_or_default();
    let program_wide = wide(&program);
    let folder_wide = wide(&folder);
    let mut command = wide(&format!("\"{program}\" {TRAY_OPTION}"));
    let mut desktop = wide(DESKTOP);
    let startup = STARTUPINFOW {
        cb: u32::try_from(size_of::<STARTUPINFOW>()).unwrap_or(u32::MAX),
        lpDesktop: desktop.as_mut_ptr(),
        ..STARTUPINFOW::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: every string is NUL-terminated and outlives the call, the command line is
    // writable as the call needs, and `process` is a valid out pointer.
    let done = unsafe {
        CreateProcessAsUserW(
            token,
            program_wide.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_UNICODE_ENVIRONMENT,
            environment,
            folder_wide.as_ptr(),
            &startup,
            &mut process,
        )
    };
    let result = if done == 0 {
        Err(io::Error::last_os_error())
    } else {
        close(process.hThread);
        close(process.hProcess);
        Ok(())
    };
    // SAFETY: the block came from CreateEnvironmentBlock and is freed once.
    unsafe { DestroyEnvironmentBlock(environment) };
    result
}

fn close(handle: HANDLE) {
    // SAFETY: the handle is open and closed once.
    unsafe { CloseHandle(handle) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paths_compare_without_case() {
        assert!(same_path(
            Path::new(r"C:\Program Files\GrouPN\app\GrouPN.exe"),
            Path::new(r"c:\program files\groupn\APP\groupn.exe"),
        ));
        assert!(!same_path(
            Path::new(r"C:\Program Files\GrouPN\app\GrouPN.exe"),
            Path::new(r"C:\Temp\GrouPN.exe"),
        ));
    }

    #[test]
    fn test_program_in_versioned_folder_beside_the_agent() {
        let folder = Path::new(r"C:\Program Files\GrouPN");
        let expected = format!(
            r"C:\Program Files\GrouPN\app\{}\GrouPN.exe",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(program_in(folder), Path::new(&expected));
    }

    #[test]
    fn test_this_process_is_not_the_app() {
        let app = Path::new(r"C:\Program Files\GrouPN\app\GrouPN.exe");
        assert_eq!(app_session(std::process::id(), app), None);
        assert_eq!(app_session(0, app), None);
    }
}
