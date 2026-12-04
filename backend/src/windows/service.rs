//! Services: asking for one's state, and telling the DNS client that its rules changed.

use std::{io, ptr};

use windows_sys::Win32::{
    Foundation::ERROR_SERVICE_DOES_NOT_EXIST,
    System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
        SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_PARAMCHANGE, SERVICE_PAUSE_CONTINUE,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STOPPED,
    },
};

use super::sys::{is, wide};

/// A service manager or service handle, closed on drop.
struct Handle(SC_HANDLE);

impl Handle {
    fn new(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed once.
        if unsafe { CloseServiceHandle(self.0) } == 0 {
            let error = io::Error::last_os_error();
            tracing::debug!(%error, "closing a service handle failed");
        }
    }
}

fn open(name: &str, access: u32) -> io::Result<Handle> {
    // SAFETY: null machine and database names mean this machine's active database.
    let manager =
        Handle::new(unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) })?;
    let name = wide(name);
    // SAFETY: `name` is NUL-terminated and `manager` is open.
    Handle::new(unsafe { OpenServiceW(manager.0, name.as_ptr(), access) })
}

/// Makes the DNS client read its rules again.
///
/// # Errors
/// Returns why the service refused.
pub fn refresh_dns_client() -> io::Result<()> {
    let service = open("Dnscache", SERVICE_PAUSE_CONTINUE)?;
    let mut status = SERVICE_STATUS::default();
    // SAFETY: `service` is open and `status` is a valid out pointer.
    if unsafe { ControlService(service.0, SERVICE_CONTROL_PARAMCHANGE, &mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// How a service stands; `None` when it is not installed.
///
/// # Errors
/// Returns why the service manager refused.
pub fn state(name: &str) -> io::Result<Option<&'static str>> {
    let service = match open(name, SERVICE_QUERY_STATUS) {
        Ok(service) => service,
        Err(error) if is(&error, ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut status = SERVICE_STATUS::default();
    // SAFETY: `service` is open and `status` is a valid out pointer.
    if unsafe { QueryServiceStatus(service.0, &mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(match status.dwCurrentState {
        SERVICE_RUNNING => "running",
        SERVICE_STOPPED => "stopped",
        _ => "changing",
    }))
}
