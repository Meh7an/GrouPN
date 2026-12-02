//! macOS: a utun through tun-rs, routes through `route(8)`, split DNS through
//! `/etc/resolver/<domain>` files (resolver(5)) or a supplemental service in configd's dynamic
//! store. Everything added is removed on drop.

use std::{
    ffi::{CString, c_char, c_uint},
    fs, io,
    net::Ipv4Addr,
    num::NonZeroU32,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use socket2::Socket;
use system_configuration::{
    core_foundation::{array::CFArray, base::TCFType, dictionary::CFDictionary, string::CFString},
    dynamic_store::{SCDynamicStore, SCDynamicStoreBuilder},
};
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};

use crate::{
    logging::log,
    stack::{PacketIo, Wake},
};

const RESOLVER_DIR: &str = "/etc/resolver";
/// Marks the files this spike wrote, so it removes only its own.
const RESOLVER_MARK: &str = "# Added by routing-spike (GrouPN M0.7)";
const DYNAMIC_KEY: &str = "State:/Network/Service/groupn-routing-spike/DNS";
/// `ENOBUFS`: the utun's queue is full, so the packet is dropped as a link would drop it.
const NO_BUFFER_SPACE: i32 = 55;

unsafe extern "C" {
    fn if_nametoindex(name: *const c_char) -> c_uint;
}

/// A utun with a point-to-point address pair and no routes but the peer's.
pub struct Tun {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    name: String,
}

impl std::fmt::Debug for Tun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tun")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Tun {
    /// `_wintun` is Windows' driver DLL; macOS has its utun built in.
    ///
    /// # Errors
    ///
    /// Fails without root, or when macOS refuses the address or MTU.
    pub fn open(
        os_address: Ipv4Addr,
        stack_address: Ipv4Addr,
        prefix_len: u8,
        mtu: u16,
        _wintun: Option<&Path>,
    ) -> io::Result<Self> {
        let device = DeviceBuilder::new()
            .ipv4(os_address, prefix_len, Some(stack_address))
            .mtu(mtu)
            .associate_route(false)
            .build_sync()?;
        device.set_nonblocking(true)?;
        let name = device.name()?;
        Ok(Self {
            device,
            event: Arc::new(InterruptEvent::new()?),
            name,
        })
    }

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
        match self.device.recv(buf) {
            Ok(len) => Ok(Some(len)),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        match self.device.send(packet) {
            Ok(_) => Ok(()),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.raw_os_error() == Some(NO_BUFFER_SPACE) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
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

/// # Errors
///
/// When `route -n get default` fails or names no IPv4 gateway and interface.
pub fn default_route() -> io::Result<DefaultRoute> {
    let output = Command::new("route")
        .args(["-n", "get", "default"])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(key).map(str::trim))
            .map(str::to_owned)
    };
    let gateway = field("gateway:")
        .and_then(|gateway| gateway.parse().ok())
        .ok_or_else(|| io::Error::other("the default route has no IPv4 gateway"))?;
    let interface = field("interface:")
        .ok_or_else(|| io::Error::other("the default route names no interface"))?;
    let name = CString::new(interface.clone()).map_err(io::Error::other)?;
    // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
    let index = unsafe { if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(DefaultRoute {
        gateway,
        interface,
        index,
    })
}

/// Binds `socket` to one interface (`IP_BOUND_IF`), past the routing table.
///
/// # Errors
///
/// When the kernel refuses the option.
pub fn bind_to_interface(socket: &Socket, index: Option<NonZeroU32>) -> io::Result<()> {
    socket.bind_device_by_index_v4(index)
}

#[derive(Debug)]
enum Via {
    Tun(String),
    Gateway(Ipv4Addr),
    /// A gateway route that only sockets bound to `interface` see.
    Scoped {
        gateway: Ipv4Addr,
        interface: String,
    },
}

/// Routes this spike added, deleted again on drop.
#[derive(Debug, Default)]
pub struct Routes {
    added: Vec<(Ipv4Addr, u8, Via)>,
}

impl Routes {
    /// # Errors
    ///
    /// `route`'s output when it refuses.
    pub fn via_tun(&mut self, network: Ipv4Addr, prefix_len: u8, tun: &str) -> io::Result<()> {
        self.add(network, prefix_len, Via::Tun(tun.to_owned()))
    }

    /// # Errors
    ///
    /// `route`'s output when it refuses.
    pub fn via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
    ) -> io::Result<()> {
        self.add(network, prefix_len, Via::Gateway(gateway))
    }

    /// # Errors
    ///
    /// `route`'s output when it refuses.
    pub fn scoped_via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
        interface: &str,
    ) -> io::Result<()> {
        let via = Via::Scoped {
            gateway,
            interface: interface.to_owned(),
        };
        self.add(network, prefix_len, via)
    }

    fn add(&mut self, network: Ipv4Addr, prefix_len: u8, via: Via) -> io::Result<()> {
        route("add", network, prefix_len, &via)?;
        log!("route add {}", describe(network, prefix_len, &via));
        self.added.push((network, prefix_len, via));
        Ok(())
    }

    /// One shell line that removes every route added so far.
    pub fn undo_line(&self) -> String {
        self.added
            .iter()
            .map(|(network, prefix_len, via)| {
                format!(
                    "route -n delete {}",
                    args(*network, *prefix_len, via).join(" ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        for (network, prefix_len, via) in self.added.drain(..).rev() {
            match route("delete", network, prefix_len, &via) {
                Ok(()) => log!("route delete {}", describe(network, prefix_len, &via)),
                // A route through the utun goes with the utun, so it may be gone already.
                Err(error) => log!(
                    "route delete {}: {error}",
                    describe(network, prefix_len, &via)
                ),
            }
        }
    }
}

fn args(network: Ipv4Addr, prefix_len: u8, via: &Via) -> Vec<String> {
    let mut args = Vec::new();
    if let Via::Scoped { interface, .. } = via {
        args.extend(["-ifscope".to_owned(), interface.clone()]);
    }
    match prefix_len {
        0 => args.push("default".to_owned()),
        32 => args.extend(["-host".to_owned(), network.to_string()]),
        _ => args.extend(["-net".to_owned(), format!("{network}/{prefix_len}")]),
    }
    match via {
        Via::Tun(name) => args.extend(["-interface".to_owned(), name.clone()]),
        Via::Gateway(gateway) | Via::Scoped { gateway, .. } => args.push(gateway.to_string()),
    }
    args
}

fn describe(network: Ipv4Addr, prefix_len: u8, via: &Via) -> String {
    args(network, prefix_len, via).join(" ")
}

fn route(action: &str, network: Ipv4Addr, prefix_len: u8, via: &Via) -> io::Result<()> {
    let output = Command::new("route")
        .args(["-n", action])
        .args(args(network, prefix_len, via))
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "route {action}: {}{}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// How the *always* domains' queries are pointed at the agent.
#[derive(Debug, Clone, Copy, Default)]
pub enum ResolverKind {
    #[default]
    Files,
    DynamicStore,
    Off,
}

impl std::str::FromStr for ResolverKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "files" => Ok(Self::Files),
            "dynamic-store" => Ok(Self::DynamicStore),
            "off" => Ok(Self::Off),
            _ => Err(format!("unknown resolver {value:?}")),
        }
    }
}

/// The scoped resolvers in place; removed on drop.
#[derive(Debug)]
pub enum ScopedDns {
    Files(ResolverFiles),
    DynamicStore(DynamicResolver),
}

impl ScopedDns {
    /// # Errors
    ///
    /// When the resolver files or the dynamic store key cannot be written.
    pub fn set(
        kind: ResolverKind,
        domains: &[String],
        nameserver: Ipv4Addr,
    ) -> io::Result<Option<Self>> {
        Ok(match kind {
            ResolverKind::Files => Some(Self::Files(ResolverFiles::write(domains, nameserver)?)),
            ResolverKind::DynamicStore => Some(Self::DynamicStore(DynamicResolver::set(
                domains, nameserver,
            )?)),
            ResolverKind::Off => None,
        })
    }

    pub fn undo_line(&self) -> String {
        match self {
            Self::Files(files) => files.undo_line(),
            Self::DynamicStore(store) => store.undo_line(),
        }
    }
}

/// Sweeps nothing: what a crash leaves on macOS (gateway routes, resolver files) is removed by
/// the printed undo line.
///
/// # Errors
///
/// Never.
pub fn sweep_leftovers() -> io::Result<()> {
    Ok(())
}

/// `/etc/resolver/<domain>` files sending those domains' queries to the agent, removed on drop.
#[derive(Debug, Default)]
pub struct ResolverFiles {
    written: Vec<PathBuf>,
    made_dir: bool,
}

impl ResolverFiles {
    /// Writes one file per domain. A file this spike did not write is left alone and skipped.
    ///
    /// # Errors
    ///
    /// When the folder or a file cannot be written.
    pub fn write(domains: &[String], nameserver: Ipv4Addr) -> io::Result<Self> {
        let dir = Path::new(RESOLVER_DIR);
        let mut files = Self {
            written: Vec::new(),
            made_dir: false,
        };
        if !dir.exists() {
            fs::create_dir(dir)?;
            files.made_dir = true;
        }
        for domain in domains {
            let path = dir.join(domain);
            if path.exists() && !is_ours(&path) {
                log!(
                    "resolver {}: exists and is not ours, skipped",
                    path.display()
                );
                continue;
            }
            fs::write(&path, format!("{RESOLVER_MARK}\nnameserver {nameserver}\n"))?;
            log!("resolver {} -> {nameserver}", path.display());
            files.written.push(path);
        }
        Ok(files)
    }

    /// One shell line that removes the files and, if this spike made it, the folder.
    pub fn undo_line(&self) -> String {
        let mut line = self
            .written
            .iter()
            .map(|path| format!("rm -f {}", path.display()))
            .collect::<Vec<_>>()
            .join("; ");
        if self.made_dir {
            line.push_str(&format!("; rmdir {RESOLVER_DIR}"));
        }
        line
    }
}

impl Drop for ResolverFiles {
    fn drop(&mut self) {
        for path in self.written.drain(..) {
            match fs::remove_file(&path) {
                Ok(()) => log!("resolver {} removed", path.display()),
                Err(error) => log!("resolver {}: {error}", path.display()),
            }
        }
        if self.made_dir
            && let Err(error) = fs::remove_dir(RESOLVER_DIR)
        {
            log!("{RESOLVER_DIR}: {error}");
        }
    }
}

/// The same split DNS as [`ResolverFiles`], as a supplemental DNS service in configd's dynamic
/// store. It is a session key, so configd also removes it when this process dies.
pub struct DynamicResolver {
    store: SCDynamicStore,
}

impl std::fmt::Debug for DynamicResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicResolver").finish_non_exhaustive()
    }
}

impl DynamicResolver {
    /// # Errors
    ///
    /// When configd refuses the session or the key.
    pub fn set(domains: &[String], nameserver: Ipv4Addr) -> io::Result<Self> {
        let store = SCDynamicStoreBuilder::new("routing-spike")
            .session_keys(true)
            .build()
            .ok_or_else(|| io::Error::other("configd refused a dynamic store session"))?;
        let servers = CFArray::from_CFTypes(&[CFString::new(&nameserver.to_string())]);
        let names: Vec<CFString> = domains.iter().map(|name| CFString::new(name)).collect();
        let service = CFDictionary::from_CFType_pairs(&[
            (
                CFString::from_static_string("ServerAddresses"),
                servers.as_CFType(),
            ),
            (
                CFString::from_static_string("SupplementalMatchDomains"),
                CFArray::from_CFTypes(&names).as_CFType(),
            ),
        ]);
        if !store.set(DYNAMIC_KEY, service.to_untyped()) {
            return Err(io::Error::other(format!("configd refused {DYNAMIC_KEY}")));
        }
        log!(
            "dynamic store {DYNAMIC_KEY}: {} -> {nameserver}",
            domains.join(", ")
        );
        Ok(Self { store })
    }

    /// One shell line that removes the key.
    pub fn undo_line(&self) -> String {
        format!("printf \"remove {DYNAMIC_KEY}\\n\" | scutil")
    }
}

impl Drop for DynamicResolver {
    fn drop(&mut self) {
        if self.store.remove(DYNAMIC_KEY) {
            log!("dynamic store {DYNAMIC_KEY} removed");
        } else {
            log!("dynamic store {DYNAMIC_KEY}: configd refused the removal");
        }
    }
}

fn is_ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.starts_with(RESOLVER_MARK))
}
