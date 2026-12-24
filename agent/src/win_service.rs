//! The Windows service: the service manager's entry point, and install and uninstall for the
//! steps (the MSI in `packaging/windows` does the same).

use std::{
    ffi::OsString,
    process::ExitCode,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use agent::{RotatingLog, STOP_WAIT, resume::PROGRESS_FILE, start_wait::StartWait};
use tokio::sync::watch;
use tracing::{error, info, level_filters::LevelFilter};
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::Foundation::{ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS};

use crate::system;

/// The service's name: never a WireGuard or NSSM name.
pub const SERVICE_NAME: &str = "GrouPNAgent";
const DISPLAY_NAME: &str = "GrouPN Agent";
const DESCRIPTION: &str = "Runs the GrouPN tunnel and serves the GrouPN apps on this computer.";
const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;
/// How long uninstall waits for the service to stop and go.
const GONE_WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(500);
const READY_POLL: Duration = Duration::from_millis(100);
/// Windows Installer's own stop waits in whole seconds; the restart for an upgrade does not.
const RESTART_POLL: Duration = Duration::from_millis(50);

/// The log level `service` was started with, for the service's main function.
static LEVEL: OnceLock<LevelFilter> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Hands this process to the service manager, which calls the service's main function.
pub fn dispatch(level: LevelFilter) -> ExitCode {
    let _ = LEVEL.set(level);
    match service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "cannot start as a service ({error}); `service` is for the service manager, \
                 use `run` by hand"
            );
            ExitCode::FAILURE
        }
    }
}

fn service_main(_arguments: Vec<OsString>) {
    let level = LEVEL.get().copied().unwrap_or(LevelFilter::INFO);
    let (stop, stopped) = watch::channel(false);
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(true);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(SERVICE_NAME, handler) else {
        return;
    };
    // Without a log there is nowhere to say why; the service manager records the exit code.
    let code = if start_logging(level).is_ok() {
        report(status, ServiceState::Running, Duration::ZERO, 0);
        info!("the {SERVICE_NAME} service is running");
        let shutdown = async move {
            let mut stopped = stopped;
            let _ = stopped.wait_for(|stop| *stop).await;
            report(status, ServiceState::StopPending, STOP_WAIT + POLL, 0);
        };
        u32::from(crate::run(shutdown) != ExitCode::SUCCESS)
    } else {
        1
    };
    report(status, ServiceState::Stopped, Duration::ZERO, code);
}

/// Locks the data folder down first, since the logs live inside it.
fn start_logging(level: LevelFilter) -> std::io::Result<()> {
    let data = system::windows::data_folder()?;
    system::windows::lock_down(&data)?;
    crate::log_into(RotatingLog::open(&data.join("logs"), "agent")?, level);
    Ok(())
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
    if let Err(error) = result {
        error!("cannot report {state:?} to the service manager: {error}");
    }
}

/// Registers the service for this program: started at boot, so rules apply while the app is
/// closed, and restarted by the service manager when it fails. The MSI registers the same.
pub fn install() -> ExitCode {
    match try_install() {
        Ok(()) => {
            println!("installed {SERVICE_NAME}; start it with: sc.exe start {SERVICE_NAME}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "cannot install {SERVICE_NAME}: {error}{}",
                elevation_hint(&error)
            );
            ExitCode::FAILURE
        }
    }
}

fn try_install() -> windows_service::Result<()> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let executable_path = std::env::current_exe().map_err(windows_service::Error::Winapi)?;
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: SERVICE_TYPE,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path,
        launch_arguments: vec![OsString::from("service")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    // Restart failure actions need the right to start the service, not only to configure it.
    let service =
        manager.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)?;
    service.set_description(DESCRIPTION)?;
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(5),
    };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })?;
    service.set_failure_actions_on_non_crash_failures(true)
}

/// Stops the service if it runs, then removes it.
pub fn uninstall() -> ExitCode {
    match try_uninstall() {
        Ok(true) => {
            println!("removed {SERVICE_NAME}");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("{SERVICE_NAME} is marked for removal; it goes once every handle closes");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "cannot remove {SERVICE_NAME}: {error}{}",
                elevation_hint(&error)
            );
            ExitCode::FAILURE
        }
    }
}

fn try_uninstall() -> windows_service::Result<bool> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE;
    let service = manager.open_service(SERVICE_NAME, access)?;
    if service.query_status()?.current_state != ServiceState::Stopped {
        service.stop()?;
        let deadline = std::time::Instant::now() + GONE_WAIT;
        while service.query_status()?.current_state != ServiceState::Stopped
            && std::time::Instant::now() < deadline
        {
            thread::sleep(POLL);
        }
    }
    service.delete()?;
    drop(service);
    let deadline = std::time::Instant::now() + GONE_WAIT;
    while std::time::Instant::now() < deadline {
        match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) =>
            {
                return Ok(true);
            }
            _ => thread::sleep(POLL),
        }
    }
    Ok(false)
}

/// Stops the service, waiting in short steps, and starts it again. The MSI runs the new
/// program's copy of this right after copying the files (M1.2): the old agent kept the tunnel
/// until then, and hands it over as it stops.
pub fn restart() -> ExitCode {
    match try_restart() {
        Ok(stopped) => {
            println!(
                "{SERVICE_NAME} stopped in {} ms and started",
                stopped.as_millis()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("cannot restart {SERVICE_NAME}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn try_restart() -> Result<Duration, String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|error| error.to_string())?;
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::START;
    let service = manager
        .open_service(SERVICE_NAME, access)
        .map_err(|error| error.to_string())?;
    let began = std::time::Instant::now();
    if service
        .query_status()
        .map_err(|error| error.to_string())?
        .current_state
        != ServiceState::Stopped
    {
        // A service already stopping refuses the request; the wait below covers it.
        let _ = service.stop();
        let deadline = began + STOP_WAIT + GONE_WAIT;
        while service
            .query_status()
            .map_err(|error| error.to_string())?
            .current_state
            != ServiceState::Stopped
        {
            if std::time::Instant::now() >= deadline {
                return Err(format!(
                    "it did not stop within {:?}",
                    STOP_WAIT + GONE_WAIT
                ));
            }
            thread::sleep(RESTART_POLL);
        }
    }
    let stopped = began.elapsed();
    service
        .start(&[] as &[&str])
        .map_err(|error| error.to_string())?;
    Ok(stopped)
}

/// Waits for the running service to mark itself ready: its `ready` file holds the service's own
/// pid. It waits as [`StartWait`] says. The MSI runs this after starting the new agent and rolls
/// back when it fails.
pub fn await_ready() -> ExitCode {
    match wait_ready() {
        Ok(pid) => {
            println!("{SERVICE_NAME} (pid {pid}) is ready");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{SERVICE_NAME} is not ready: {error}");
            ExitCode::FAILURE
        }
    }
}

fn wait_ready() -> Result<u32, String> {
    let run = agent::resume::RunDir::new(
        system::windows::data_folder()
            .map_err(|error| error.to_string())?
            .join("run"),
    );
    // An automatic update of a connected device waits for the hub, not only the start.
    let awaited = run.take_awaited_mark();
    let ready = run.file(awaited);
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|error| error.to_string())?;
    let service = manager
        .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)
        .map_err(|error| error.to_string())?;
    let progress = run.file(PROGRESS_FILE);
    let began = Instant::now();
    let mut wait = StartWait::new(began);
    loop {
        let status = service.query_status().map_err(|error| error.to_string())?;
        let marked = std::fs::read_to_string(&ready)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok());
        let (state, pid) = (status.current_state, status.process_id);
        if let (ServiceState::Running, Some(pid)) = (state, pid)
            && marked == Some(pid)
        {
            return Ok(pid);
        }
        let progress = std::fs::read_to_string(&progress).ok();
        if let Err(why) = wait.look(Instant::now(), pid, progress) {
            let waited = began.elapsed().as_secs();
            return Err(format!(
                "{why} ({state:?}, no {awaited} mark after {waited} s)"
            ));
        }
        thread::sleep(READY_POLL);
    }
}

fn elevation_hint(error: &windows_service::Error) -> &'static str {
    match error {
        windows_service::Error::Winapi(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            " (run it from an elevated terminal)"
        }
        windows_service::Error::Winapi(error)
            if error.raw_os_error() == Some(ERROR_SERVICE_EXISTS as i32) =>
        {
            " (it is installed already; uninstall first to reinstall)"
        }
        _ => "",
    }
}
