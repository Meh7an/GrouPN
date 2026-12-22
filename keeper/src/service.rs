//! The keeper service: the service manager's entry point, the pipe it serves one agent at a time,
//! and the timer that removes kept adapters nobody claimed.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::ExitCode,
    ptr,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use tracing::{error, info, warn};
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
};
use windows_sys::Win32::{
    Foundation::ERROR_PIPE_CONNECTED,
    System::{
        IO::CancelSynchronousIo,
        Pipes::{ConnectNamedPipe, DisconnectNamedPipe},
    },
};

use crate::{
    dll::Dlls,
    hold::Holds,
    pipe::{self, PipeIo, SERVICE_NAME},
    protocol::{Reply, Request},
};

const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;
/// How often kept adapters are checked against their time limit.
const EXPIRE_EVERY: Duration = Duration::from_secs(5);
const STOP_WAIT: Duration = Duration::from_secs(5);
const CANCEL_EVERY: Duration = Duration::from_millis(20);
const LINE_LIMIT: u64 = 1024;
/// The log is a few lines an upgrade; past this it starts over, the last one kept.
const LOG_LIMIT: u64 = 256 * 1024;

type Shared = Arc<Mutex<Holds<Dlls>>>;

define_windows_service!(ffi_service_main, service_main);

/// Hands this process to the service manager, which calls the service's main function.
pub fn dispatch() -> ExitCode {
    match service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot start as a service ({error}); groupn-keeper runs as {SERVICE_NAME}");
            ExitCode::FAILURE
        }
    }
}

fn service_main(_arguments: Vec<OsString>) {
    let (stop, stopped) = mpsc::channel();
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(SERVICE_NAME, handler) else {
        return;
    };
    if let Err(error) = start_logging() {
        eprintln!("cannot open the keeper's log: {error}");
    }
    let code = match run(status, &stopped) {
        Ok(()) => 0,
        Err(failure) => {
            error!("the keeper failed: {failure}");
            1
        }
    };
    report(status, ServiceState::Stopped, Duration::ZERO, code);
}

/// Serves the pipe until the service manager says stop, then removes every adapter.
fn run(status: ServiceStatusHandle, stopped: &mpsc::Receiver<()>) -> io::Result<()> {
    let folder = program_folder()?;
    let pipe = pipe::create()?;
    let holds: Shared = Arc::new(Mutex::new(Holds::new(Dlls::new(folder))));
    let stopping = Arc::new(AtomicBool::new(false));
    report(status, ServiceState::Running, Duration::ZERO, 0);
    info!("the {SERVICE_NAME} service is running");

    let server = {
        let holds = Arc::clone(&holds);
        let stopping = Arc::clone(&stopping);
        thread::spawn(move || serve(&pipe, &holds, &stopping))
    };
    loop {
        match stopped.recv_timeout(EXPIRE_EVERY) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                for adapter in lock(&holds).expire(Instant::now()) {
                    info!(
                        adapter = %adapter.name(),
                        "removed a kept adapter nobody claimed"
                    );
                }
            }
        }
    }

    report(status, ServiceState::StopPending, STOP_WAIT, 0);
    stopping.store(true, Ordering::Release);
    let deadline = Instant::now() + STOP_WAIT;
    // The server blocks in a pipe call; cancelling it may land between calls, so it repeats.
    while !server.is_finished() && Instant::now() < deadline {
        // SAFETY: the handle is the server thread's own, alive until it is joined.
        unsafe { CancelSynchronousIo(server.as_raw_handle()) };
        thread::sleep(CANCEL_EVERY);
    }
    if !server.is_finished() {
        warn!("the pipe server did not stop");
    }
    lock(&holds).clear();
    info!("stopped; the adapters are removed");
    Ok(())
}

/// Serves one agent at a time until `stopping`.
fn serve(pipe: &OwnedHandle, holds: &Shared, stopping: &AtomicBool) {
    while !stopping.load(Ordering::Acquire) {
        // SAFETY: the pipe is open; no overlapped I/O.
        let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) } != 0
            || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32);
        if stopping.load(Ordering::Acquire) {
            break;
        }
        if !connected {
            warn!(error = %io::Error::last_os_error(), "waiting for the agent failed");
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        info!("an agent connected");
        if let Err(error) = converse(pipe, holds) {
            warn!(%error, "talking to the agent failed");
        }
        lock(holds).disconnected(Instant::now());
        info!("the agent disconnected");
        // SAFETY: the pipe is open.
        unsafe { DisconnectNamedPipe(pipe.as_raw_handle()) };
    }
}

/// Answers requests until the agent closes its end.
fn converse(pipe: &OwnedHandle, holds: &Shared) -> io::Result<()> {
    let mut reader = BufReader::new(PipeIo(pipe));
    let mut writer = PipeIo(pipe);
    loop {
        let mut line = String::new();
        if (&mut reader).take(LINE_LIMIT).read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        let reply = match Request::parse(line) {
            Some(request) => {
                let reply = lock(holds).answer(request);
                info!(%request, %reply, "answered");
                reply
            }
            None => Reply::Failed(format!("unknown request {line:?}")),
        };
        writeln!(writer, "{reply}")?;
    }
}

fn lock(holds: &Shared) -> MutexGuard<'_, Holds<Dlls>> {
    holds.lock().unwrap_or_else(PoisonError::into_inner)
}

fn report(status: ServiceStatusHandle, state: ServiceState, wait_hint: Duration, code: u32) {
    let controls_accepted = if state == ServiceState::Running {
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
    } else {
        ServiceControlAccept::empty()
    };
    let exit_code = if code == 0 {
        ServiceExitCode::Win32(0)
    } else {
        ServiceExitCode::ServiceSpecific(code)
    };
    let result = status.set_service_status(ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: state,
        controls_accepted,
        exit_code,
        checkpoint: 0,
        wait_hint,
        process_id: None,
    });
    if let Err(failure) = result {
        error!("cannot report {state:?} to the service manager: {failure}");
    }
}

/// The folder of this program, where the DLLs sit.
fn program_folder() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    exe.parent()
        .map(Path::to_owned)
        .ok_or_else(|| io::Error::other("this program has no folder"))
}

/// Logs to `%ProgramData%\GrouPN\logs\keeper.log`, beside the agent's logs.
fn start_logging() -> io::Result<()> {
    let data = std::env::var_os("ProgramData")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ProgramData is not set"))?;
    let dir = PathBuf::from(data).join("GrouPN").join("logs");
    fs::create_dir_all(&dir)?;
    let path = dir.join("keeper.log");
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > LOG_LIMIT) {
        fs::rename(&path, dir.join("keeper.log.1"))?;
    }
    let file: File = OpenOptions::new().create(true).append(true).open(path)?;
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .init();
    Ok(())
}
