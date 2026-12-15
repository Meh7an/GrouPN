//! The Windows calls: the IP Helper tables, and a process' executable.

use std::{io, ptr, slice};

use shared::Protocol;
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, NO_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::AF_INET,
    System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
};

use super::{
    processes::Processes,
    table::{parse_tcp, parse_udp},
};
use crate::{batch::Table, sockets::Socket};

/// Room for the sockets opened between asking the table's size and reading it.
const SLACK_WORDS: usize = 1024;
/// Where a path starts, and the longest path Windows gives a program.
const PATH_UNITS: [usize; 2] = [1024, 32 * 1024];

/// The IP Helper tables of the IPv4 sockets.
#[derive(Debug, Default)]
pub struct IpHelper {
    /// `u32` words, so the table's rows are aligned; kept between reads.
    buffer: Vec<u32>,
}

impl IpHelper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads one table into `buffer`, growing it until the table fits, and returns the bytes of
    /// the table.
    fn fill(&mut self, protocol: Protocol) -> io::Result<&[u8]> {
        loop {
            let mut size = u32::try_from(self.buffer.len() * size_of::<u32>()).unwrap_or(u32::MAX);
            let table = if self.buffer.is_empty() {
                ptr::null_mut()
            } else {
                self.buffer.as_mut_ptr().cast()
            };
            // SAFETY: `table` holds `size` writable bytes, or is null with a size of 0.
            let status = unsafe {
                match protocol {
                    Protocol::Tcp => GetExtendedTcpTable(
                        table,
                        &mut size,
                        0,
                        u32::from(AF_INET),
                        TCP_TABLE_OWNER_PID_ALL,
                        0,
                    ),
                    Protocol::Udp => GetExtendedUdpTable(
                        table,
                        &mut size,
                        0,
                        u32::from(AF_INET),
                        UDP_TABLE_OWNER_PID,
                        0,
                    ),
                }
            };
            match status {
                NO_ERROR => {
                    // SAFETY: the buffer is initialised `u32`s; a byte view of them is as long as
                    // they are.
                    return Ok(unsafe {
                        slice::from_raw_parts(
                            self.buffer.as_ptr().cast::<u8>(),
                            self.buffer.len() * size_of::<u32>(),
                        )
                    });
                }
                ERROR_INSUFFICIENT_BUFFER => {
                    self.buffer
                        .resize((size as usize).div_ceil(size_of::<u32>()) + SLACK_WORDS, 0);
                }
                code => return Err(io::Error::from_raw_os_error(code.cast_signed())),
            }
        }
    }
}

impl Table for IpHelper {
    type Row = Socket;

    fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>> {
        let bytes = self.fill(protocol)?;
        Ok(match protocol {
            Protocol::Tcp => parse_tcp(bytes),
            Protocol::Udp => parse_udp(bytes),
        })
    }
}

/// An open process, closed on drop.
struct Process(HANDLE);

impl Process {
    /// Opens `pid` for the two questions below; `None` for a process that is gone or that this
    /// one may not query. `PROCESS_QUERY_LIMITED_INFORMATION` is enough for a protected process
    /// too.
    fn open(pid: u32) -> Option<Self> {
        // SAFETY: plain call; a null handle is the failure.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null()).then_some(Self(handle))
    }

    /// The creation time as the 64-bit count of 100 ns Windows keeps it in.
    fn created(&self) -> Option<u64> {
        let mut created = FILETIME::default();
        let (mut exited, mut kernel, mut user) = (created, created, created);
        // SAFETY: `self.0` is open and the four times are writable.
        let done =
            unsafe { GetProcessTimes(self.0, &mut created, &mut exited, &mut kernel, &mut user) };
        (done != 0)
            .then(|| u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
    }

    /// The executable's path in the DOS form (`C:\...`).
    fn image(&self) -> Option<String> {
        for units in PATH_UNITS {
            let mut name = vec![0u16; units];
            let mut len = u32::try_from(name.len()).unwrap_or(u32::MAX);
            // SAFETY: `name` holds `len` units and `len` is a valid in-out pointer.
            let done = unsafe {
                QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len)
            };
            if done != 0 {
                return String::from_utf16(name.get(..len as usize)?).ok();
            }
            if io::Error::last_os_error().raw_os_error()
                != Some(ERROR_INSUFFICIENT_BUFFER.cast_signed())
            {
                return None;
            }
        }
        None
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Windows' own answers about processes.
#[derive(Debug, Default)]
pub struct ProcessApi;

impl Processes for ProcessApi {
    fn started(&self, pid: u32) -> Option<u64> {
        Process::open(pid)?.created()
    }

    fn image(&self, pid: u32) -> Option<(u64, String)> {
        let process = Process::open(pid)?;
        Some((process.created()?, process.image()?))
    }
}
