//! The agent's side of the keeper's pipe. The connection lives as long as the agent: the keeper
//! removes what it made for the agent when it closes, unless the agent asked to keep it.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::io::AsRawHandle,
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use windows_service::{
    service::{ServiceAccess, ServiceState},
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, ERROR_SERVICE_DOES_NOT_EXIST},
    System::Pipes::GetNamedPipeServerProcessId,
};

use crate::{
    pipe::{PIPE_NAME, SERVICE_NAME},
    protocol::{Adapter, OLDEST_VERSION, Reply, Request, VERSION},
};

/// How long a start waits for the keeper, which starts with the agent at boot.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(100);
/// Longer than any request line: a few words and a number.
const LINE_LIMIT: u64 = 1024;

/// An adapter the keeper made or handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    /// Whether the keeper created it for this request, rather than holding it already.
    pub fresh: bool,
    pub luid: u64,
}

/// A connection to the keeper.
#[derive(Debug)]
pub struct Client {
    connection: Mutex<Connection>,
    /// The protocol version agreed at `hello`.
    version: u32,
}

#[derive(Debug)]
struct Connection {
    reader: BufReader<File>,
    writer: File,
}

impl Client {
    /// Connects to the keeper service, waiting for it to start. `None` when no keeper is
    /// installed, as when the agent runs by hand from a build.
    ///
    /// # Errors
    /// Returns why the installed keeper could not be reached, or that the pipe's server is not
    /// the keeper.
    pub fn connect() -> io::Result<Option<Self>> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .map_err(service_error)?;
        let service = match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
            Ok(service) => service,
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(service_error(error)),
        };
        let deadline = Instant::now() + CONNECT_WAIT;
        loop {
            let status = service.query_status().map_err(service_error)?;
            let attempt = match status.process_id {
                Some(pid) if status.current_state == ServiceState::Running => open(pid),
                _ => Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    format!("{SERVICE_NAME} is {:?}", status.current_state),
                )),
            };
            match attempt {
                Ok(connection) => {
                    let mut client = Self {
                        connection: Mutex::new(connection),
                        version: VERSION,
                    };
                    client.version = client.hello()?;
                    return Ok(Some(client));
                }
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    return Err(error);
                }
                Err(_) => thread::sleep(RETRY),
            }
        }
    }

    /// Agrees on a protocol version: this agent's, or an older keeper's that it still speaks.
    fn hello(&self) -> io::Result<u32> {
        match self.ask(Request::Hello { version: VERSION })? {
            Reply::Hello { version } if (OLDEST_VERSION..=VERSION).contains(&version) => {
                Ok(version)
            }
            Reply::Hello { version } => Err(io::Error::other(format!(
                "the keeper speaks version {version}, this agent {OLDEST_VERSION} to {VERSION}"
            ))),
            other => Err(unexpected(&other)),
        }
    }

    /// Whether the keeper holds `adapter`: an older keeper holds the first WireGuard slot and
    /// the router only, and the agent makes the other slots' adapters itself.
    pub fn holds(&self, adapter: Adapter) -> bool {
        adapter.since_version() <= self.version
    }

    /// Creates `adapter`, or hands over the one the keeper holds.
    ///
    /// # Errors
    /// Returns why the keeper could not make it, or could not be asked.
    pub fn make(&self, adapter: Adapter) -> io::Result<Made> {
        match self.ask(Request::Make(adapter))? {
            Reply::Made { fresh, luid } => Ok(Made { fresh, luid }),
            other => Err(unexpected(&other)),
        }
    }

    /// Takes over the `adapter` an earlier agent left; returns its LUID, `None` when none was
    /// left.
    ///
    /// # Errors
    /// Returns why the keeper could not be asked.
    pub fn claim(&self, adapter: Adapter) -> io::Result<Option<u64>> {
        match self.ask(Request::Claim(adapter))? {
            Reply::Claimed(luid) => Ok(luid),
            other => Err(unexpected(&other)),
        }
    }

    /// Asks the keeper to keep `adapter` for the next agent once this one is gone; returns
    /// whether it held it.
    ///
    /// # Errors
    /// Returns why the keeper could not be asked.
    pub fn keep(&self, adapter: Adapter) -> io::Result<bool> {
        match self.ask(Request::Keep(adapter))? {
            Reply::Kept(kept) => Ok(kept),
            other => Err(unexpected(&other)),
        }
    }

    /// Removes `adapter`; one that is not there is no error.
    ///
    /// # Errors
    /// Returns why the keeper could not be asked.
    pub fn remove(&self, adapter: Adapter) -> io::Result<()> {
        match self.ask(Request::Remove(adapter))? {
            Reply::Removed => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    fn ask(&self, request: Request) -> io::Result<Reply> {
        let mut connection = self.lock();
        writeln!(connection.writer, "{request}")?;
        let mut line = String::new();
        (&mut connection.reader)
            .take(LINE_LIMIT)
            .read_line(&mut line)?;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the keeper closed the pipe",
            ));
        }
        match Reply::parse(line) {
            Some(Reply::Failed(why)) => Err(io::Error::other(why)),
            Some(reply) => Ok(reply),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the keeper answered {line:?}"),
            )),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Opens the pipe and checks that the process at its other end is the keeper service's.
fn open(keeper_pid: u32) -> io::Result<Connection> {
    let file = match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, error));
        }
        Err(error) => return Err(error),
    };
    let mut server = 0;
    // SAFETY: the handle is an open pipe and `server` a valid out pointer.
    if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut server) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if server != keeper_pid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{PIPE_NAME} is served by pid {server}, not by {SERVICE_NAME}"),
        ));
    }
    Ok(Connection {
        writer: file.try_clone()?,
        reader: BufReader::new(file),
    })
}

fn unexpected(reply: &Reply) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the keeper answered {reply}"),
    )
}

fn service_error(error: windows_service::Error) -> io::Error {
    match error {
        windows_service::Error::Winapi(error) => error,
        other => io::Error::other(other),
    }
}
