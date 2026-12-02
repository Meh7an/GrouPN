//! Windows: a wintun adapter through tun-rs, routes through IP Helper, direct sockets bound with
//! `IP_UNICAST_IF`, split DNS through an NRPT rule in the registry. Everything added is removed
//! on drop, and what a crash left is swept at the next start.

use std::{
    fmt, fs, io,
    net::Ipv4Addr,
    num::NonZeroU32,
    os::windows::io::AsRawSocket,
    path::{Path, PathBuf},
    process::Command,
    ptr, slice,
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use socket2::Socket;
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR},
    NetworkManagement::{
        IpHelper::{
            ConvertInterfaceAliasToLuid, ConvertInterfaceIndexToLuid, ConvertInterfaceLuidToAlias,
            CreateIpForwardEntry2, DeleteIpForwardEntry2, FreeMibTable, GetIpForwardTable2,
            GetIpInterfaceEntry, InitializeIpForwardEntry, InitializeIpInterfaceEntry,
            MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW,
        },
        Ndis::NET_LUID_LH,
    },
    Networking::WinSock::{
        AF_INET, IN_ADDR, IN_ADDR_0, IP_UNICAST_IF, IPPROTO_IP, MIB_IPPROTO_NETMGMT, NlroManual,
        SOCKADDR_IN, SOCKADDR_INET, SOCKET, setsockopt,
    },
    System::{
        Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE,
            REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegSetValueExW,
        },
        Services::{
            CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, SC_HANDLE,
            SC_MANAGER_CONNECT, SERVICE_CONTROL_PARAMCHANGE, SERVICE_PAUSE_CONTINUE,
            SERVICE_STATUS,
        },
    },
};

use crate::{
    logging::log,
    stack::{PacketIo, Wake},
};

const ADAPTER_NAME: &str = "groupn-routing";
const ADAPTER_DESCRIPTION: &str = "GrouPN routing";
/// Fixed, so a run after a crash finds the same adapter instead of adding another.
const ADAPTER_GUID: u128 = 0x3c8e_5a21_7d4f_4b96_a0e3_1f6c_9b2d_8e54;
/// One NRPT rule under a fixed name, so a sweep finds it after a crash.
const NRPT_KEY: &str = concat!(
    r"SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig\",
    "{1d6b2e90-5c4f-4e1b-8a73-0b9e6f2c4d17}"
);
const NRPT_VERSION: u32 = 1;
/// `ConfigOptions` bit: send the rule's names to `GenericDNSServers`.
const NRPT_OVERRIDE_SERVERS: u32 = 0x8;
const STATE_DIR: &str = r"C:\ProgramData\groupn-routing-spike";
/// Longest interface alias (`IF_MAX_STRING_SIZE`) plus its NUL.
const ALIAS_CAPACITY: usize = 257;

/// The wintun adapter with its address and no destination: tun-rs turns a destination into a
/// default route through the adapter.
pub struct Tun {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    name: String,
}

impl fmt::Debug for Tun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tun")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Tun {
    /// Opens the adapter with `wintun`, or with `wintun.dll` from the default DLL search path.
    ///
    /// # Errors
    ///
    /// Fails without elevation, when wintun cannot be loaded, or when Windows refuses the
    /// address or MTU.
    pub fn open(
        os_address: Ipv4Addr,
        _stack_address: Ipv4Addr,
        prefix_len: u8,
        mtu: u16,
        wintun: Option<&Path>,
    ) -> io::Result<Self> {
        let mut builder = DeviceBuilder::new()
            .name(ADAPTER_NAME)
            .description(ADAPTER_DESCRIPTION)
            .device_guid(ADAPTER_GUID)
            .mtu(mtu)
            .ipv4(os_address, prefix_len, None)
            .enable(true);
        if let Some(path) = wintun {
            let path = path
                .to_str()
                .ok_or_else(|| io::Error::other("the wintun.dll path is not valid UTF-8"))?;
            builder = builder.wintun_file(path.to_owned());
        }
        let device = builder.build_sync()?;
        let mut luid = NET_LUID_LH::default();
        // SAFETY: `luid` is a valid out pointer for the call.
        check(unsafe { ConvertInterfaceIndexToLuid(device.if_index()?, &mut luid) })?;
        let name = alias(&luid)?;
        Ok(Self {
            device,
            event: Arc::new(InterruptEvent::new()?),
            name,
        })
    }

    /// The adapter's interface alias, which wintun derives from the description.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(EventWaker(Arc::clone(&self.event)))
    }

    pub fn io(&self) -> TunIo<'_> {
        TunIo {
            device: &self.device,
            event: &self.event,
        }
    }
}

// No Debug: tun-rs's device and event types do not implement it.
pub struct TunIo<'a> {
    device: &'a SyncDevice,
    event: &'a InterruptEvent,
}

impl PacketIo for TunIo<'_> {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match self.device.try_recv(buf) {
            Ok(len) => Ok(Some(len)),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.device.send(packet).map(drop)
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        match self.device.wait_readable_intr_timeout(self.event, timeout) {
            Ok(()) => Ok(()),
            // The event stays set until reset. Resetting before the stack checks its channels
            // keeps any wake that lands after this point.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => self.event.reset(),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(error) => Err(error),
        }
    }
}

// No Debug: tun-rs's event type does not implement it.
struct EventWaker(Arc<InterruptEvent>);

impl Wake for EventWaker {
    fn wake(&self) {
        if let Err(error) = self.0.trigger() {
            log!("waking the stack thread: {error}");
        }
    }
}

/// The physical path: the default route's gateway and interface.
#[derive(Debug, Clone)]
pub struct DefaultRoute {
    pub gateway: Ipv4Addr,
    pub interface: String,
    pub index: u32,
}

/// The IPv4 default route Windows prefers: the lowest route plus interface metric.
///
/// # Errors
///
/// When the route table cannot be read or holds no IPv4 default route via a gateway.
pub fn default_route() -> io::Result<DefaultRoute> {
    let mut best: Option<(u32, MIB_IPFORWARD_ROW2)> = None;
    for row in ipv4_routes()? {
        if row.DestinationPrefix.PrefixLength != 0 || ipv4(&row.NextHop).is_unspecified() {
            continue;
        }
        let metric = row
            .Metric
            .saturating_add(interface_metric(row.InterfaceLuid)?);
        if best.is_none_or(|(lowest, _)| metric < lowest) {
            best = Some((metric, row));
        }
    }
    let (_, row) = best.ok_or_else(|| io::Error::other("no IPv4 default route via a gateway"))?;
    Ok(DefaultRoute {
        gateway: ipv4(&row.NextHop),
        interface: alias(&row.InterfaceLuid)?,
        index: row.InterfaceIndex,
    })
}

/// Binds `socket`'s sends to one interface (`IP_UNICAST_IF`), past the routing table's choice.
///
/// # Errors
///
/// When Windows refuses the option.
pub fn bind_to_interface(socket: &Socket, index: Option<NonZeroU32>) -> io::Result<()> {
    // IPv4 takes the index in network byte order (IPv6's option takes host order).
    let value = index.map_or(0, NonZeroU32::get).to_be();
    let socket = SOCKET::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
    let len = i32::try_from(size_of::<u32>()).map_err(io::Error::other)?;
    // SAFETY: `value` outlives the call and `len` is its size.
    let result = unsafe {
        setsockopt(
            socket,
            IPPROTO_IP,
            IP_UNICAST_IF,
            (&raw const value).cast(),
            len,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// One route in the active store, which a reboot clears.
#[derive(Debug, Clone, Copy)]
struct Route {
    network: Ipv4Addr,
    prefix_len: u8,
    luid: u64,
    /// Unspecified for an on-link route through the adapter.
    next_hop: Ipv4Addr,
}

impl Route {
    fn row(self) -> MIB_IPFORWARD_ROW2 {
        let mut row = MIB_IPFORWARD_ROW2::default();
        // SAFETY: `row` is a valid row to initialize.
        unsafe { InitializeIpForwardEntry(&mut row) };
        row.InterfaceLuid.Value = self.luid;
        row.DestinationPrefix.Prefix = sockaddr(self.network);
        row.DestinationPrefix.PrefixLength = self.prefix_len;
        row.NextHop = sockaddr(self.next_hop);
        row.SitePrefixLength = 0;
        row.Metric = 0;
        row.Protocol = MIB_IPPROTO_NETMGMT;
        row.Origin = NlroManual;
        row
    }

    fn create(self) -> io::Result<()> {
        // SAFETY: the row is fully initialized and outlives the call.
        check(unsafe { CreateIpForwardEntry2(&self.row()) })
    }

    fn delete(self) -> io::Result<()> {
        // SAFETY: the row is fully initialized and outlives the call.
        check(unsafe { DeleteIpForwardEntry2(&self.row()) })
    }

    /// The `route.exe` line that deletes it from an elevated prompt.
    fn undo(self) -> String {
        let mask = Ipv4Addr::from(
            u32::MAX
                .checked_shl(32 - u32::from(self.prefix_len))
                .unwrap_or(0),
        );
        let mut line = format!("route delete {} mask {mask}", self.network);
        if !self.next_hop.is_unspecified() {
            line.push_str(&format!(" {}", self.next_hop));
        }
        line
    }

    fn state_line(self) -> String {
        format!(
            "{}/{} {} {}",
            self.network, self.prefix_len, self.luid, self.next_hop
        )
    }

    fn parse_state_line(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let (network, prefix_len) = fields.next()?.split_once('/')?;
        Some(Self {
            network: network.parse().ok()?,
            prefix_len: prefix_len.parse().ok()?,
            luid: fields.next()?.parse().ok()?,
            next_hop: fields.next()?.parse().ok()?,
        })
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix_len)?;
        if self.next_hop.is_unspecified() {
            write!(f, " on-link (luid {})", self.luid)
        } else {
            write!(f, " via {} (luid {})", self.next_hop, self.luid)
        }
    }
}

/// Routes this spike added, deleted again on drop. Each change is also written to the state
/// file, so the next start can sweep what a crash left.
#[derive(Debug, Default)]
pub struct Routes {
    added: Vec<Route>,
}

impl Routes {
    /// # Errors
    ///
    /// When the adapter is unknown or Windows refuses the route.
    pub fn via_tun(&mut self, network: Ipv4Addr, prefix_len: u8, tun: &str) -> io::Result<()> {
        let luid = luid_of(tun)?;
        self.add(Route {
            network,
            prefix_len,
            // SAFETY: every bit pattern of the union is a valid `u64`.
            luid: unsafe { luid.Value },
            next_hop: Ipv4Addr::UNSPECIFIED,
        })
    }

    /// # Errors
    ///
    /// When no default route uses `gateway`, or Windows refuses the route.
    pub fn via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
    ) -> io::Result<()> {
        let row = ipv4_routes()?
            .into_iter()
            .find(|row| row.DestinationPrefix.PrefixLength == 0 && ipv4(&row.NextHop) == gateway)
            .ok_or_else(|| io::Error::other(format!("no default route via {gateway}")))?;
        self.add(Route {
            network,
            prefix_len,
            // SAFETY: every bit pattern of the union is a valid `u64`.
            luid: unsafe { row.InterfaceLuid.Value },
            next_hop: gateway,
        })
    }

    /// Adds nothing: Windows has no scoped routes, and `IP_UNICAST_IF` sockets keep the
    /// physical default route, which the default halves only outrank.
    ///
    /// # Errors
    ///
    /// Never; the signature matches the macOS one.
    pub fn scoped_via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
        interface: &str,
    ) -> io::Result<()> {
        log!("no scoped route needed: {network}/{prefix_len} via {gateway} ({interface}) stays");
        Ok(())
    }

    fn add(&mut self, route: Route) -> io::Result<()> {
        route.create()?;
        log!("route add {route}");
        self.added.push(route);
        self.save();
        Ok(())
    }

    fn save(&self) {
        let lines: String = self
            .added
            .iter()
            .map(|route| route.state_line() + "\n")
            .collect();
        if let Err(error) =
            fs::create_dir_all(STATE_DIR).and_then(|()| fs::write(state_path(), lines))
        {
            log!("state file {}: {error}", state_path().display());
        }
    }

    /// One elevated `cmd` line that removes every route added so far.
    pub fn undo_line(&self) -> String {
        self.added
            .iter()
            .map(|route| route.undo())
            .collect::<Vec<_>>()
            .join(" & ")
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        for route in self.added.drain(..).rev() {
            match route.delete() {
                Ok(()) => log!("route delete {route}"),
                // A route through the adapter goes with the adapter, so it may be gone already.
                Err(error) => log!("route delete {route}: {error}"),
            }
        }
        remove_state_file();
    }
}

/// What tells the DNS client that the NRPT changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// `SERVICE_CONTROL_PARAMCHANGE` to the Dnscache service.
    ParamChange,
    /// `ipconfig /registerdns` then `/flushdns`, as Tailscale does.
    Ipconfig,
}

impl Refresh {
    fn run(self) -> io::Result<()> {
        match self {
            Self::ParamChange => param_change("Dnscache"),
            Self::Ipconfig => {
                ipconfig("/registerdns")?;
                ipconfig("/flushdns")
            }
        }
    }
}

/// How the *always* domains' queries are pointed at the agent: `nrpt`, optionally with
/// `+ipconfig` (the refresh) and `+bare` (each name also without its leading dot), or `off`.
#[derive(Debug, Clone, Copy)]
pub enum ResolverKind {
    Nrpt { refresh: Refresh, bare: bool },
    Off,
}

impl Default for ResolverKind {
    fn default() -> Self {
        Self::Nrpt {
            refresh: Refresh::ParamChange,
            bare: false,
        }
    }
}

impl FromStr for ResolverKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value == "off" {
            return Ok(Self::Off);
        }
        let mut parts = value.split('+');
        if parts.next() != Some("nrpt") {
            return Err(format!("unknown resolver {value:?}"));
        }
        let mut refresh = Refresh::ParamChange;
        let mut bare = false;
        for part in parts {
            match part {
                "ipconfig" => refresh = Refresh::Ipconfig,
                "bare" => bare = true,
                _ => return Err(format!("unknown resolver option {part:?} in {value:?}")),
            }
        }
        Ok(Self::Nrpt { refresh, bare })
    }
}

/// The NRPT rule in place; removed on drop.
#[derive(Debug)]
pub struct ScopedDns {
    refresh: Refresh,
}

impl ScopedDns {
    /// # Errors
    ///
    /// When the registry refuses the rule or the DNS client refuses the refresh; a rule written
    /// part way is removed again.
    pub fn set(
        kind: ResolverKind,
        domains: &[String],
        nameserver: Ipv4Addr,
    ) -> io::Result<Option<Self>> {
        let ResolverKind::Nrpt { refresh, bare } = kind else {
            return Ok(None);
        };
        let names: Vec<String> = domains
            .iter()
            .flat_map(|domain| {
                let dotted = format!(".{domain}");
                if bare {
                    vec![dotted, domain.clone()]
                } else {
                    vec![dotted]
                }
            })
            .collect();
        if let Err(error) = write_nrpt_rule(&names, nameserver) {
            if let Err(cleanup) = delete_nrpt_rule() {
                log!("NRPT rule cleanup: {cleanup}");
            }
            return Err(error);
        }
        let dns = Self { refresh };
        refresh.run()?;
        log!("NRPT {} -> {nameserver} ({refresh:?})", names.join(", "));
        Ok(Some(dns))
    }

    /// One elevated `cmd` line that removes the rule.
    pub fn undo_line(&self) -> String {
        format!("reg delete \"HKLM\\{NRPT_KEY}\" /f & ipconfig /flushdns")
    }
}

impl Drop for ScopedDns {
    fn drop(&mut self) {
        match delete_nrpt_rule() {
            Ok(_) => log!("NRPT rule removed"),
            Err(error) => log!("NRPT rule removal: {error}"),
        }
        if let Err(error) = self.refresh.run() {
            log!("DNS refresh ({:?}): {error}", self.refresh);
        }
    }
}

/// Removes what a crashed run left: the routes in the state file and the NRPT rule. The
/// adapter is reused by its fixed GUID.
///
/// # Errors
///
/// When the state file or the registry cannot be read or changed.
pub fn sweep_leftovers() -> io::Result<()> {
    let path = state_path();
    match fs::read_to_string(&path) {
        Ok(text) => {
            for route in text.lines().filter_map(Route::parse_state_line) {
                match route.delete() {
                    Ok(()) => log!("sweep: route delete {route}"),
                    Err(error) => log!("sweep: route delete {route}: {error}"),
                }
            }
            remove_state_file();
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if delete_nrpt_rule()? {
        log!("sweep: NRPT rule removed");
        Refresh::ParamChange.run()?;
    }
    Ok(())
}

fn state_path() -> PathBuf {
    Path::new(STATE_DIR).join("routes")
}

fn remove_state_file() {
    match fs::remove_file(state_path()) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => log!("state file {}: {error}", state_path().display()),
    }
}

/// An open registry key, closed on drop.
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
        self.set(name, REG_SZ, &bytes(&wide(value)))
    }

    fn set_strings(&self, name: &str, values: &[String]) -> io::Result<()> {
        let mut units: Vec<u16> = values.iter().flat_map(|value| wide(value)).collect();
        units.push(0);
        self.set(name, REG_MULTI_SZ, &bytes(&units))
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `create` and is closed once.
        let code = unsafe { RegCloseKey(self.0) };
        if code != ERROR_SUCCESS {
            log!("closing a registry key: {}", win32_error(code));
        }
    }
}

fn write_nrpt_rule(names: &[String], nameserver: Ipv4Addr) -> io::Result<()> {
    let key = RegKey::create(NRPT_KEY)?;
    key.set_dword("Version", NRPT_VERSION)?;
    key.set_strings("Name", names)?;
    key.set_string("GenericDNSServers", &nameserver.to_string())?;
    key.set_dword("ConfigOptions", NRPT_OVERRIDE_SERVERS)
}

/// Deletes the rule; `false` when there was none.
fn delete_nrpt_rule() -> io::Result<bool> {
    let path = wide(NRPT_KEY);
    // SAFETY: `path` is NUL-terminated.
    match unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, path.as_ptr()) } {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        code => Err(win32_error(code)),
    }
}

/// A service control manager or service handle, closed on drop.
struct ServiceHandle(SC_HANDLE);

impl ServiceHandle {
    fn new(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed once.
        if unsafe { CloseServiceHandle(self.0) } == 0 {
            log!("closing a service handle: {}", io::Error::last_os_error());
        }
    }
}

fn param_change(service: &str) -> io::Result<()> {
    // SAFETY: null machine and database names mean this machine's active database.
    let manager = ServiceHandle::new(unsafe {
        OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT)
    })?;
    let name = wide(service);
    // SAFETY: `name` is NUL-terminated and `manager` is open.
    let service = ServiceHandle::new(unsafe {
        OpenServiceW(manager.0, name.as_ptr(), SERVICE_PAUSE_CONTINUE)
    })?;
    let mut status = SERVICE_STATUS::default();
    // SAFETY: `service` is open and `status` is a valid out pointer.
    if unsafe { ControlService(service.0, SERVICE_CONTROL_PARAMCHANGE, &mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn ipconfig(flag: &str) -> io::Result<()> {
    let output = Command::new("ipconfig").arg(flag).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "ipconfig {flag}: {}",
        String::from_utf8_lossy(&output.stdout).trim()
    )))
}

fn ipv4_routes() -> io::Result<Vec<MIB_IPFORWARD_ROW2>> {
    let mut table: *mut MIB_IPFORWARD_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer; on success Windows owns the table until
    // `FreeMibTable`.
    check(unsafe { GetIpForwardTable2(AF_INET, &mut table) })?;
    // SAFETY: the table holds `NumEntries` rows starting at `Table`, and is freed once after
    // they are copied.
    let rows = unsafe {
        let count = (*table).NumEntries as usize;
        let first = (&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>();
        let rows = slice::from_raw_parts(first, count).to_vec();
        FreeMibTable(table.cast());
        rows
    };
    Ok(rows)
}

fn interface_metric(luid: NET_LUID_LH) -> io::Result<u32> {
    let mut row = MIB_IPINTERFACE_ROW::default();
    // SAFETY: `row` is a valid row to initialize.
    unsafe { InitializeIpInterfaceEntry(&mut row) };
    row.Family = AF_INET;
    row.InterfaceLuid = luid;
    // SAFETY: `row` names a family and an interface, as the call requires.
    check(unsafe { GetIpInterfaceEntry(&mut row) })?;
    Ok(row.Metric)
}

fn alias(luid: &NET_LUID_LH) -> io::Result<String> {
    let mut buf = [0u16; ALIAS_CAPACITY];
    // SAFETY: `buf` holds `ALIAS_CAPACITY` units.
    check(unsafe { ConvertInterfaceLuidToAlias(luid, buf.as_mut_ptr(), buf.len()) })?;
    let len = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
    Ok(String::from_utf16_lossy(&buf[..len]))
}

fn luid_of(alias: &str) -> io::Result<NET_LUID_LH> {
    let name = wide(alias);
    let mut luid = NET_LUID_LH::default();
    // SAFETY: `name` is NUL-terminated and `luid` is a valid out pointer.
    check(unsafe { ConvertInterfaceAliasToLuid(name.as_ptr(), &mut luid) })?;
    Ok(luid)
}

fn sockaddr(address: Ipv4Addr) -> SOCKADDR_INET {
    SOCKADDR_INET {
        Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(address.octets()),
                },
            },
            sin_zero: [0; 8],
        },
    }
}

fn ipv4(address: &SOCKADDR_INET) -> Ipv4Addr {
    // SAFETY: every IPv4 row this module reads or writes holds a `SOCKADDR_IN`, and any bit
    // pattern is a valid `u32`.
    let raw = unsafe { address.Ipv4.sin_addr.S_un.S_addr };
    Ipv4Addr::from(raw.to_ne_bytes())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(win32_error(code))
    }
}

fn win32_error(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(code.cast_signed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolver_kind_options_parse() {
        assert!(matches!(
            "nrpt".parse(),
            Ok(ResolverKind::Nrpt {
                refresh: Refresh::ParamChange,
                bare: false
            })
        ));
        assert!(matches!(
            "nrpt+ipconfig+bare".parse(),
            Ok(ResolverKind::Nrpt {
                refresh: Refresh::Ipconfig,
                bare: true
            })
        ));
        assert!(matches!("off".parse(), Ok(ResolverKind::Off)));
        assert!("nrpt+fast".parse::<ResolverKind>().is_err());
        assert!("files".parse::<ResolverKind>().is_err());
    }

    #[test]
    fn test_route_state_line_round_trips() {
        let route = Route {
            network: Ipv4Addr::new(198, 18, 0, 0),
            prefix_len: 16,
            luid: 1_970_324_836_974_592,
            next_hop: Ipv4Addr::UNSPECIFIED,
        };
        let parsed = Route::parse_state_line(&route.state_line());
        assert!(parsed.is_some_and(|parsed| parsed.state_line() == route.state_line()));
    }

    #[test]
    fn test_route_undo_names_mask_and_gateway() {
        let route = Route {
            network: Ipv4Addr::new(1, 1, 1, 1),
            prefix_len: 32,
            luid: 1,
            next_hop: Ipv4Addr::new(10, 153, 2, 1),
        };
        assert_eq!(
            route.undo(),
            "route delete 1.1.1.1 mask 255.255.255.255 10.153.2.1"
        );
        let on_link = Route {
            prefix_len: 0,
            next_hop: Ipv4Addr::UNSPECIFIED,
            ..route
        };
        assert_eq!(on_link.undo(), "route delete 1.1.1.1 mask 0.0.0.0");
    }

    #[test]
    fn test_sockaddr_keeps_octet_order() {
        let address = Ipv4Addr::new(198, 19, 0, 2);
        assert_eq!(ipv4(&sockaddr(address)), address);
    }
}
