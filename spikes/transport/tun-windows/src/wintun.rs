//! The Windows TUN: a wintun adapter through tun-rs, with one route into it for the bench's
//! service address and nothing else.

use std::{fmt, io, net::Ipv4Addr, path::Path, process::Command, sync::Arc, time::Duration};

use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};

use crate::stack::{PacketIo, Wake};

pub const ADAPTER_NAME: &str = "groupn-bench";
const ADAPTER_DESCRIPTION: &str = "GrouPN bench";
/// Fixed, so a run after a crash finds the same device instead of adding another.
const ADAPTER_GUID: u128 = 0x6f1c_2b9e_4a77_4d0e_9b3a_52c1_0e8d_7a41;

/// The adapter's own address, which the OS uses as the source of routed packets.
pub const OS_ADDRESS: Ipv4Addr = Ipv4Addr::new(172, 20, 0, 1);
/// The userspace stack's address on the same /30.
pub const STACK_ADDRESS: Ipv4Addr = Ipv4Addr::new(172, 20, 0, 2);
pub const PREFIX_LEN: u8 = 30;
/// The only route into the adapter. Never a default route.
pub const ROUTE: &str = "198.19.255.1/32";

/// A wintun adapter, removed by wintun when this is dropped.
pub struct Adapter {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    index: u32,
}

impl fmt::Debug for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adapter")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl Adapter {
    /// Creates the adapter with its address and no destination, so tun-rs adds no default
    /// route through it.
    ///
    /// # Errors
    ///
    /// Fails without elevation, when `wintun` cannot be loaded, or when Windows refuses the
    /// address or MTU.
    pub fn open(wintun: &Path, mtu: u16, ring_capacity: u32) -> io::Result<Self> {
        let wintun = wintun
            .to_str()
            .ok_or_else(|| io::Error::other("the wintun.dll path is not valid UTF-8"))?;
        let device = DeviceBuilder::new()
            .name(ADAPTER_NAME)
            .description(ADAPTER_DESCRIPTION)
            .device_guid(ADAPTER_GUID)
            .wintun_file(wintun.to_owned())
            .ring_capacity(ring_capacity)
            .mtu(mtu)
            .ipv4(OS_ADDRESS, PREFIX_LEN, None)
            .enable(true)
            .build_sync()?;
        let index = device.if_index()?;
        Ok(Self {
            device,
            event: Arc::new(InterruptEvent::new()?),
            index,
        })
    }

    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(EventWaker(Arc::clone(&self.event)))
    }

    pub fn io(&self) -> WintunIo<'_> {
        WintunIo {
            device: &self.device,
            event: &self.event,
        }
    }
}

// No Debug: tun-rs's device and event types do not implement it.
pub struct WintunIo<'a> {
    device: &'a SyncDevice,
    event: &'a InterruptEvent,
}

impl PacketIo for WintunIo<'_> {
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
            eprintln!("waking the stack thread: {error}");
        }
    }
}

/// Adds the bench route on the adapter, in the active store only, so a reboot drops it too.
///
/// # Errors
///
/// Returns netsh's output when it fails.
pub fn add_route(index: u32) -> io::Result<()> {
    netsh(&[
        "interface",
        "ipv4",
        "add",
        "route",
        &format!("prefix={ROUTE}"),
        &format!("interface={index}"),
        "nexthop=0.0.0.0",
        "metric=1",
        "store=active",
    ])
}

/// # Errors
///
/// Returns netsh's output when it fails.
pub fn delete_route(index: u32) -> io::Result<()> {
    netsh(&[
        "interface",
        "ipv4",
        "delete",
        "route",
        &format!("prefix={ROUTE}"),
        &format!("interface={index}"),
        "nexthop=0.0.0.0",
        "store=active",
    ])
}

fn netsh(args: &[&str]) -> io::Result<()> {
    let output = Command::new("netsh").args(args).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "netsh {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stdout).trim()
    )))
}
