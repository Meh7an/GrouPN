//! The NRPT rules, as keys under `HKEY_LOCAL_MACHINE`.

use std::{io, net::Ipv4Addr, ptr};

use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD, REG_MULTI_SZ,
        REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
        RegCreateKeyExW, RegDeleteKeyW, RegEnumKeyExW, RegOpenKeyExW, RegSetValueExW,
    },
};

use super::{
    service,
    sys::{check, is, utf16_bytes, wide, win32_error},
};
use crate::nrpt::{self, Rule};

const POLICY: &str = r"SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig";
/// Group Policy's rules: when Windows finds any it ignores [`POLICY`].
const GROUP_POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig";
const RULE_VERSION: u32 = 1;
/// `ConfigOptions` bit: send the rule's names to `GenericDNSServers`.
const OVERRIDE_SERVERS: u32 = 0x8;
/// Longest registry key name plus its NUL.
const KEY_NAME_CAPACITY: usize = 256;

/// Writes `rules`, replacing those of ours they do not name.
///
/// # Errors
/// Returns why the registry refused; nothing is restored.
pub fn set_rules(rules: &[Rule], resolver: Ipv4Addr) -> io::Result<()> {
    for rule in rules {
        write(rule, resolver)?;
    }
    for key in ours()? {
        if !rules.iter().any(|rule| rule.key.eq_ignore_ascii_case(&key)) {
            delete(&key)?;
        }
    }
    service::refresh_dns_client()
}

/// Removes every rule of ours; `false` when there was none.
///
/// # Errors
/// Returns why a rule could not be removed.
pub fn clear_rules() -> io::Result<bool> {
    let keys = ours()?;
    for key in &keys {
        delete(key)?;
    }
    if !keys.is_empty() {
        service::refresh_dns_client()?;
    }
    Ok(!keys.is_empty())
}

/// Whether Group Policy has NRPT rules, which make Windows ignore ours.
pub fn group_policy_rules() -> bool {
    RegKey::open(GROUP_POLICY, KEY_READ)
        .and_then(|key| key.subkeys())
        .is_ok_and(|keys| !keys.is_empty())
}

/// The key names of our rules.
fn ours() -> io::Result<Vec<String>> {
    match RegKey::open(POLICY, KEY_READ) {
        Ok(key) => Ok(key
            .subkeys()?
            .into_iter()
            .filter(|name| nrpt::is_ours(name))
            .collect()),
        Err(error) if is(&error, ERROR_FILE_NOT_FOUND) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn write(rule: &Rule, resolver: Ipv4Addr) -> io::Result<()> {
    let key = RegKey::create(&format!(r"{POLICY}\{}", rule.key))?;
    key.set_dword("Version", RULE_VERSION)?;
    key.set_strings("Name", &rule.names)?;
    key.set_string("GenericDNSServers", &resolver.to_string())?;
    key.set_dword("ConfigOptions", OVERRIDE_SERVERS)
}

fn delete(key: &str) -> io::Result<()> {
    let path = wide(&format!(r"{POLICY}\{key}"));
    // SAFETY: `path` is NUL-terminated.
    match unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, path.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(win32_error(code)),
    }
}

/// An open registry key, closed on drop.
#[derive(Debug)]
struct RegKey(HKEY);

impl RegKey {
    fn create(path: &str) -> io::Result<Self> {
        let path = wide(path);
        let mut key: HKEY = ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
        check(unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            )
        })?;
        Ok(Self(key))
    }

    fn open(path: &str, access: REG_SAM_FLAGS) -> io::Result<Self> {
        let path = wide(path);
        let mut key: HKEY = ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
        check(unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, access, &mut key) })?;
        Ok(Self(key))
    }

    fn subkeys(&self) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for index in 0.. {
            let mut name = [0u16; KEY_NAME_CAPACITY];
            let mut len = KEY_NAME_CAPACITY as u32;
            // SAFETY: `name` holds `len` units; the rest may be null.
            let code = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    name.as_mut_ptr(),
                    &mut len,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            match code {
                ERROR_SUCCESS => names.push(String::from_utf16_lossy(&name[..len as usize])),
                ERROR_NO_MORE_ITEMS => break,
                code => return Err(win32_error(code)),
            }
        }
        Ok(names)
    }

    fn set(&self, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
        let name = wide(name);
        let len = u32::try_from(data.len()).map_err(io::Error::other)?;
        // SAFETY: `name` is NUL-terminated and `data` holds `len` bytes.
        check(unsafe { RegSetValueExW(self.0, name.as_ptr(), 0, kind, data.as_ptr(), len) })
    }

    fn set_dword(&self, name: &str, value: u32) -> io::Result<()> {
        self.set(name, REG_DWORD, &value.to_le_bytes())
    }

    fn set_string(&self, name: &str, value: &str) -> io::Result<()> {
        self.set(name, REG_SZ, &utf16_bytes(&wide(value)))
    }

    fn set_strings(&self, name: &str, values: &[String]) -> io::Result<()> {
        let mut units: Vec<u16> = values.iter().flat_map(|value| wide(value)).collect();
        units.push(0);
        self.set(name, REG_MULTI_SZ, &utf16_bytes(&units))
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the key is open and closed once.
        let code = unsafe { RegCloseKey(self.0) };
        if code != ERROR_SUCCESS {
            tracing::debug!(error = %win32_error(code), "closing a registry key failed");
        }
    }
}
