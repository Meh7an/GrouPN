//! Win32 security for the named-pipe transport: the pipe's security descriptor, the caller's
//! token, and restricted tokens that let tests act as a caller who lacks given groups.

use std::{
    ffi::OsStr,
    io, iter,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr, slice,
};

use windows_sys::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            CheckTokenMembership, CreateRestrictedToken, CreateWellKnownSid, GetTokenInformation,
            ImpersonateLoggedOnUser, PSECURITY_DESCRIPTOR, PSID, RevertToSelf, SECURITY_ATTRIBUTES,
            SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
            TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE,
            WinBuiltinAdministratorsSid, WinInteractiveSid,
        },
        Storage::FileSystem::{FILE_CREATE_PIPE_INSTANCE, FILE_GENERIC_READ, FILE_GENERIC_WRITE},
        System::{
            Pipes::{
                GetNamedPipeClientProcessId, GetNamedPipeClientSessionId,
                ImpersonateNamedPipeClient,
            },
            Threading::{GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken},
        },
    },
    core::BOOL,
};

use crate::peer::PeerInfo;

/// What INTERACTIVE may do with the pipe: read and write it, but not create instances.
///
/// `FILE_CREATE_PIPE_INSTANCE` is part of `FILE_GENERIC_WRITE`. A user who holds it can add a
/// server instance of the agent's own pipe, then answer other clients as if it were the agent.
pub const CLIENT_RIGHTS: u32 =
    (FILE_GENERIC_READ | FILE_GENERIC_WRITE) & !FILE_CREATE_PIPE_INSTANCE;

const SID_WORDS: usize = SECURITY_MAX_SID_SIZE as usize / size_of::<u32>();

/// Builds the pipe's SDDL: full control for SYSTEM, Administrators and the server's own
/// account, [`CLIENT_RIGHTS`] for INTERACTIVE, and nothing for anyone else.
///
/// The agent runs as SYSTEM, so its own ACE repeats SY. A server run by an unelevated user
/// needs it, because an unelevated token holds Administrators as deny-only, and without full
/// control the server could not create the pipe's next instance.
pub fn pipe_sddl(server_sid: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{server_sid})(A;;{CLIENT_RIGHTS:#x};;;IU)")
}

/// A security descriptor parsed from SDDL, freed with `LocalFree`.
#[derive(Debug)]
pub struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is a heap block that this value owns alone and never mutates after
// parsing, so moving it to another thread is sound.
unsafe impl Send for SecurityDescriptor {}

impl SecurityDescriptor {
    /// Parses an SDDL string.
    ///
    /// # Errors
    /// Fails when the SDDL is malformed.
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        let text = wide(sddl);
        let mut descriptor = ptr::null_mut();
        // SAFETY: `text` is NUL-terminated and outlives the call; the out pointer is valid.
        check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        })?;
        Ok(Self(descriptor))
    }

    /// Returns `SECURITY_ATTRIBUTES` that point at this descriptor; valid while `self` lives.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }

    /// The descriptor itself, valid while `self` lives.
    pub fn as_ptr(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor came from ConvertStringSecurityDescriptorToSecurityDescriptorW,
        // which allocates it with LocalAlloc.
        unsafe { LocalFree(self.0) };
    }
}

/// A group a restricted token turns deny-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restriction {
    /// The process's own user SID.
    User,
    /// BUILTIN\Administrators.
    Administrators,
    /// NT AUTHORITY\INTERACTIVE.
    Interactive,
}

/// Returns this process's user SID as a string.
///
/// # Errors
/// Fails when the process token cannot be read.
pub fn current_user_sid() -> io::Result<String> {
    token_user_sid(&process_token(TOKEN_QUERY)?)
}

/// Reports whether this process's token has INTERACTIVE enabled; a service, or a CI runner
/// started by one, does not.
///
/// # Errors
/// Fails when the membership check fails.
pub fn process_is_interactive() -> io::Result<bool> {
    is_member(None, WinInteractiveSid)
}

/// Reports whether this process runs as an elevated administrator.
///
/// # Errors
/// Fails when the membership check fails.
pub fn process_is_admin() -> io::Result<bool> {
    is_member(None, WinBuiltinAdministratorsSid)
}

/// Returns a copy of this process's token with the given groups turned deny-only, for tests
/// that act as a caller who lacks them.
///
/// # Errors
/// Fails when the token cannot be read or restricted.
pub fn restricted_token(restrictions: &[Restriction]) -> io::Result<OwnedHandle> {
    let token = process_token(TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY)?;
    let user = token_information(&token, TokenUser)?;
    let mut well_known = Vec::new();
    let mut disabled = Vec::new();
    for restriction in restrictions {
        match restriction {
            Restriction::User => disabled.push(SID_AND_ATTRIBUTES {
                Sid: user_of(&user).User.Sid,
                Attributes: 0,
            }),
            Restriction::Administrators => {
                well_known.push(WellKnownSid::new(WinBuiltinAdministratorsSid)?);
            }
            Restriction::Interactive => well_known.push(WellKnownSid::new(WinInteractiveSid)?),
        }
    }
    disabled.extend(well_known.iter().map(|sid| SID_AND_ATTRIBUTES {
        Sid: sid.as_psid(),
        Attributes: 0,
    }));
    let count = u32::try_from(disabled.len()).map_err(io::Error::other)?;
    let mut restricted = ptr::null_mut();
    // SAFETY: `disabled` holds `count` entries whose SIDs live in `user` and `well_known`,
    // both alive across the call; no privileges or restricting SIDs are passed.
    check(unsafe {
        CreateRestrictedToken(
            token.as_raw_handle(),
            0,
            count,
            disabled.as_ptr(),
            0,
            ptr::null(),
            0,
            ptr::null(),
            &mut restricted,
        )
    })?;
    // SAFETY: CreateRestrictedToken succeeded, so `restricted` is open and owned by nobody else.
    Ok(unsafe { OwnedHandle::from_raw_handle(restricted) })
}

/// Runs `f` on this thread while it impersonates `token`, then reverts.
///
/// # Errors
/// Fails when the impersonation cannot start.
pub fn with_token<T>(token: &OwnedHandle, f: impl FnOnce() -> T) -> io::Result<T> {
    // SAFETY: `token` is a live token handle.
    check(unsafe { ImpersonateLoggedOnUser(token.as_raw_handle()) })?;
    let result = f();
    revert_to_self();
    Ok(result)
}

/// Identifies the client connected to a server pipe instance: its process, its logon session
/// and its token, which the server reads by impersonating the client for a moment.
///
/// # Errors
/// Fails when the client cannot be identified, for example when it opened the pipe with
/// anonymous impersonation.
pub(crate) fn identify_client(pipe: HANDLE) -> io::Result<PeerInfo> {
    let mut pid = 0;
    // SAFETY: `pipe` is a connected server pipe handle; the out pointer is valid.
    check(unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) })?;
    let mut session = 0;
    // SAFETY: as above.
    check(unsafe { GetNamedPipeClientSessionId(pipe, &mut session) })?;
    let token = client_token(pipe)?;
    Ok(PeerInfo {
        user: token_user_sid(&token)?,
        pid,
        admin: is_member(Some(&token), WinBuiltinAdministratorsSid)?,
        detail: format!("session {session}"),
    })
}

/// Encodes `text` as a NUL-terminated UTF-16 string for the Win32 calls.
pub fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(iter::once(0))
        .collect()
}

fn client_token(pipe: HANDLE) -> io::Result<OwnedHandle> {
    // SAFETY: `pipe` is a connected server pipe handle.
    check(unsafe { ImpersonateNamedPipeClient(pipe) })?;
    let mut token = ptr::null_mut();
    // OpenAsSelf: the server's own token opens the thread token, because a client that allows
    // only identification gives a token that cannot open objects itself.
    // SAFETY: GetCurrentThread returns a pseudo-handle that needs no closing.
    let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
    let error = io::Error::last_os_error();
    revert_to_self();
    if opened == 0 {
        return Err(error);
    }
    // SAFETY: OpenThreadToken succeeded, so `token` is open and owned by nobody else.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

fn revert_to_self() {
    // SAFETY: takes no arguments; ends this thread's impersonation.
    if unsafe { RevertToSelf() } == 0 {
        // Carrying on would leave this thread running as someone else.
        std::process::abort();
    }
}

fn process_token(access: u32) -> io::Result<OwnedHandle> {
    let mut token = ptr::null_mut();
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing; the out pointer
    // is valid.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token) })?;
    // SAFETY: OpenProcessToken succeeded, so `token` is open and owned by nobody else.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

fn is_member(token: Option<&OwnedHandle>, kind: WELL_KNOWN_SID_TYPE) -> io::Result<bool> {
    let sid = WellKnownSid::new(kind)?;
    let handle = token.map_or(ptr::null_mut(), AsRawHandle::as_raw_handle);
    let mut member = 0;
    // SAFETY: a null handle means the thread's own token; `sid` is a valid SID.
    check(unsafe { CheckTokenMembership(handle, sid.as_psid(), &mut member) })?;
    Ok(member != 0)
}

fn token_user_sid(token: &OwnedHandle) -> io::Result<String> {
    let info = token_information(token, TokenUser)?;
    sid_string(user_of(&info).User.Sid)
}

fn user_of(info: &[u64]) -> &TOKEN_USER {
    // SAFETY: `info` was filled by GetTokenInformation(TokenUser): a TOKEN_USER followed by the
    // SID it points to, in a buffer aligned for its pointer.
    unsafe { &*info.as_ptr().cast::<TOKEN_USER>() }
}

/// Reads a variable-size token information block into a buffer aligned for its pointers.
fn token_information(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut needed = 0;
    // SAFETY: a size query with no buffer; only `needed` is written.
    let sized = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if sized == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return Err(error);
        }
    }
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(size_of::<u64>())];
    let length = u32::try_from(buffer.len() * size_of::<u64>()).map_err(io::Error::other)?;
    // SAFETY: the buffer holds `length` writable bytes.
    check(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            length,
            &mut needed,
        )
    })?;
    Ok(buffer)
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = ptr::null_mut();
    // SAFETY: `sid` points at a valid SID; the out pointer is valid.
    check(unsafe { ConvertSidToStringSidW(sid, &mut text) })?;
    // SAFETY: ConvertSidToStringSidW returned a NUL-terminated string.
    let length = (0..)
        .take_while(|&index| unsafe { *text.add(index) } != 0)
        .count();
    // SAFETY: `text` holds `length` UTF-16 units before its NUL.
    let result = String::from_utf16_lossy(unsafe { slice::from_raw_parts(text, length) });
    // SAFETY: the string was allocated with LocalAlloc and is not used after this.
    unsafe { LocalFree(text.cast()) };
    Ok(result)
}

/// A well-known SID such as INTERACTIVE, in a buffer aligned for `SID`.
struct WellKnownSid([u32; SID_WORDS]);

impl WellKnownSid {
    fn new(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Self> {
        let mut sid = Self([0; SID_WORDS]);
        let mut size = SECURITY_MAX_SID_SIZE;
        let buffer = sid.0.as_mut_ptr().cast();
        // SAFETY: the buffer holds SECURITY_MAX_SID_SIZE bytes, which fits every well-known SID.
        check(unsafe { CreateWellKnownSid(kind, ptr::null_mut(), buffer, &mut size) })?;
        Ok(sid)
    }

    fn as_psid(&self) -> PSID {
        // The Win32 calls that take it only read the SID.
        self.0.as_ptr().cast_mut().cast()
    }
}

/// Turns a Win32 `BOOL` result into an `io::Result` with the thread's last error.
///
/// # Errors
/// The last OS error when `result` is 0.
pub fn check(result: BOOL) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
