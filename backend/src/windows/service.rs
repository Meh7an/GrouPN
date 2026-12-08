//! Services: telling the DNS client that its rules changed.

use std::{io, ptr};

use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_CONTROL_PARAMCHANGE, SERVICE_PAUSE_CONTINUE, SERVICE_STATUS,
};

use super::sys::wide;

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
