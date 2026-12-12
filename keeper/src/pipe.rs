//! The keeper's pipe: its name, the server's end, and line I/O on a pipe handle.

use std::{
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile},
    System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    },
};

/// The keeper's pipe. Only SYSTEM may open it.
pub const PIPE_NAME: &str = r"\\.\pipe\GrouPN.keeper";
/// The keeper's service: never a WireGuard or NSSM name.
pub const SERVICE_NAME: &str = "GrouPNKeeper";
/// SYSTEM only, nothing inherited.
const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)";
const BUFFER_SIZE: u32 = 4096;

/// Creates the keeper's end of the pipe: one instance, local callers only. It fails when
/// another process created the pipe first, so nobody can sit on the name before the keeper.
///
/// # Errors
/// Returns why the pipe could not be created.
pub fn create() -> io::Result<OwnedHandle> {
    let descriptor = Descriptor::system_only()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(io::Error::other)?,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let name = wide(PIPE_NAME);
    // SAFETY: `name` is NUL-terminated and `attributes` points at a live descriptor; both
    // outlive the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER_SIZE,
            BUFFER_SIZE,
            0,
            &attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and ours alone.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// A security descriptor parsed from SDDL, freed with `LocalFree`.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn system_only() -> io::Result<Self> {
        let text = wide(PIPE_SDDL);
        let mut descriptor = ptr::null_mut();
        // SAFETY: `text` is NUL-terminated and outlives the call; the out pointer is valid.
        let done = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor came from the conversion above and is freed once.
        unsafe { LocalFree(self.0) };
    }
}

/// Reads and writes a pipe handle it does not own. A closed far end reads as the end of input.
pub struct PipeIo<'a>(pub &'a OwnedHandle);

impl Read for PipeIo<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let mut read = 0;
        // SAFETY: `buf` holds at least `len` bytes and `read` is a valid out pointer.
        let done = unsafe {
            ReadFile(
                self.0.as_raw_handle(),
                buf.as_mut_ptr(),
                len,
                &mut read,
                ptr::null_mut(),
            )
        };
        if done != 0 {
            return Ok(read as usize);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
            Ok(0)
        } else {
            Err(error)
        }
    }
}

impl Write for PipeIo<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let mut written = 0;
        // SAFETY: `buf` holds at least `len` bytes and `written` is a valid out pointer.
        let done = unsafe {
            WriteFile(
                self.0.as_raw_handle(),
                buf.as_ptr(),
                len,
                &mut written,
                ptr::null_mut(),
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A NUL-terminated UTF-16 copy of `text`.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
