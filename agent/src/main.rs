//! `groupn-agent`: the privileged agent as a service (M3.1). It runs as SYSTEM on Windows and as
//! root elsewhere, and serves the contract on the local pipe or socket.

#[cfg(unix)]
mod limits;
mod purge;
mod system;
#[cfg(windows)]
mod win_apps;
#[cfg(windows)]
mod win_service;

use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{LazyLock, Mutex},
};

use agent::{RotatingLog, diagnostics::LogRing};
use tracing::{error, level_filters::LevelFilter};
use tracing_subscriber::fmt::writer::MakeWriterExt;

/// The agent's recent log lines for the diagnostics export, beside whichever log it writes.
static LOG_RING: LazyLock<LogRing> = LazyLock::new(LogRing::default);

const USAGE: &str = "\
usage: groupn-agent run [--log-file PATH] [--debug]
         runs the agent in the foreground until Ctrl+C or SIGTERM (systemd, launchd, or by
         hand), logging to stderr or to PATH (rotated at 10 MiB, 5 files)
       groupn-agent service [--debug]          (Windows) started by the service manager
       groupn-agent install | uninstall        (Windows, elevated) registers or removes the
                                               GrouPNAgent service
       groupn-agent restart                    (Windows, elevated) stops the service, waiting in
                                               short steps, and starts it (the MSI)
       groupn-agent await-ready                (Windows, elevated) waits for the running service
                                               to mark itself ready, or connected after an
                                               automatic update: up to 60 s while its start
                                               makes progress (the MSI)
       groupn-agent purge                      (elevated, service stopped) deletes the saved
                                               profile, keys and logs an uninstall keeps";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Run {
        log_file: Option<PathBuf>,
        level: LevelFilter,
    },
    #[cfg(windows)]
    Service {
        level: LevelFilter,
    },
    #[cfg(windows)]
    Install,
    #[cfg(windows)]
    Uninstall,
    #[cfg(windows)]
    Restart,
    #[cfg(windows)]
    AwaitReady,
    Purge,
    Help,
}

fn parse(args: &[String]) -> Result<Command, String> {
    let Some((command, options)) = args.split_first() else {
        return Ok(Command::Help);
    };
    let mut log_file = None;
    let mut level = LevelFilter::INFO;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--debug" => level = LevelFilter::DEBUG,
            "--log-file" if command == "run" => {
                let path = options.next().ok_or("--log-file needs a path")?;
                log_file = Some(PathBuf::from(path));
            }
            other => return Err(format!("unknown option {other:?}")),
        }
    }
    match command.as_str() {
        "run" => Ok(Command::Run { log_file, level }),
        #[cfg(windows)]
        "service" => Ok(Command::Service { level }),
        #[cfg(windows)]
        "install" => Ok(Command::Install),
        #[cfg(windows)]
        "uninstall" => Ok(Command::Uninstall),
        #[cfg(windows)]
        "restart" => Ok(Command::Restart),
        #[cfg(windows)]
        "await-ready" => Ok(Command::AwaitReady),
        "purge" => Ok(Command::Purge),
        "help" | "--help" | "-h" => Ok(Command::Help),
        other => Err(format!("unknown command {other:?}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match command {
        Command::Run { log_file, level } => run_foreground(log_file.as_deref(), level),
        #[cfg(windows)]
        Command::Service { level } => win_service::dispatch(level),
        #[cfg(windows)]
        Command::Install => win_service::install(),
        #[cfg(windows)]
        Command::Uninstall => win_service::uninstall(),
        #[cfg(windows)]
        Command::Restart => win_service::restart(),
        #[cfg(windows)]
        Command::AwaitReady => win_service::await_ready(),
        Command::Purge => purge::purge(),
        Command::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
    }
}

fn run_foreground(log_file: Option<&Path>, level: LevelFilter) -> ExitCode {
    let logging = match log_file {
        Some(path) => log_to_file(path, level),
        None => {
            log_to_stderr(level);
            Ok(())
        }
    };
    if let Err(message) = logging {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    run(stop_signal())
}

/// Runs the agent on a new runtime until `shutdown` completes; logs and reports a failure.
fn run(shutdown: impl Future<Output = ()>) -> ExitCode {
    #[cfg(unix)]
    limits::raise_open_files();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            error!("cannot start the runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(system::run(shutdown, LOG_RING.clone())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

fn log_to_stderr(level: LevelFilter) {
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr.and(LOG_RING.clone()))
        .init();
}

/// Logs into `<path>`, rotated by size; the folder is created when missing.
fn log_to_file(path: &Path, level: LevelFilter) -> Result<(), String> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Err(format!("{} is not a log file path", path.display()));
    };
    let log = RotatingLog::open(dir, &stem.to_string_lossy())
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    log_into(log, level);
    Ok(())
}

fn log_into(log: RotatingLog, level: LevelFilter) {
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        .with_writer(Mutex::new(log).and(LOG_RING.clone()))
        .init();
}

/// Completes on Ctrl+C, or on SIGTERM from systemd or launchd.
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
                return;
            }
            Err(error) => error!("cannot watch for SIGTERM: {error}"),
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        error!("cannot watch for Ctrl+C: {error}");
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn test_parse_run_with_log_file_and_debug() {
        assert_eq!(
            parse(&args(&["run", "--log-file", "/x/agent.log", "--debug"])),
            Ok(Command::Run {
                log_file: Some(PathBuf::from("/x/agent.log")),
                level: LevelFilter::DEBUG
            })
        );
        assert_eq!(
            parse(&args(&["run"])),
            Ok(Command::Run {
                log_file: None,
                level: LevelFilter::INFO
            })
        );
    }

    #[test]
    fn test_parse_unknown_or_incomplete_is_refused() {
        assert!(parse(&args(&["run", "--log-file"])).is_err());
        assert!(parse(&args(&["run", "--verbose"])).is_err());
        assert!(parse(&args(&["start"])).is_err());
        assert!(parse(&args(&["purge", "--log-file", "/x/agent.log"])).is_err());
        assert_eq!(parse(&args(&[])), Ok(Command::Help));
        assert_eq!(parse(&args(&["purge"])), Ok(Command::Purge));
    }
}
