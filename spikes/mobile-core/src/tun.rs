//! The VpnService TUN as the router's device, with the overlay's packets split off to the
//! userspace WireGuard, which writes its own packets back into the same TUN.

use std::{
    io,
    net::Ipv4Addr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{Arc, PoisonError, RwLock, Weak},
    time::Duration,
};

use gotatun::{
    packet::{Ip, Packet, PacketBufPool},
    tun::{IpRecv, IpSend, MtuWatcher},
};
use router::{Device, PacketIo, Wake};
use tokio::sync::mpsc;

/// The networks WireGuard carries: every IPv4 packet to one of them skips the router.
#[derive(Debug, Clone, Default)]
pub struct Overlay {
    networks: Vec<(u32, u32)>,
}

impl Overlay {
    /// Takes the networks as address and prefix length.
    pub fn new(networks: impl IntoIterator<Item = (Ipv4Addr, u8)>) -> Self {
        let networks = networks
            .into_iter()
            .map(|(address, prefix_len)| {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(prefix_len))
                    .unwrap_or(0);
                (u32::from(address) & mask, mask)
            })
            .collect();
        Self { networks }
    }

    fn holds(&self, packet: &[u8]) -> bool {
        if packet.len() < 20 || packet[0] >> 4 != 4 {
            return false;
        }
        let destination = u32::from_be_bytes([packet[16], packet[17], packet[18], packet[19]]);
        self.networks
            .iter()
            .any(|&(network, mask)| destination & mask == network)
    }
}

/// The TUN that is open now, for WireGuard's writes; empty while the router holds none.
#[derive(Debug, Default)]
pub struct TunSlot(RwLock<Weak<OwnedFd>>);

impl TunSlot {
    fn set(&self, fd: &Arc<OwnedFd>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(fd);
    }

    fn get(&self) -> Option<Arc<OwnedFd>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
    }
}

/// The router's device: the TUN's descriptor, owned here and closed when the router drops it.
#[derive(Debug)]
pub struct TunDevice {
    fd: Arc<OwnedFd>,
    waker: Arc<PipeWaker>,
    overlay: Overlay,
    to_wireguard: mpsc::Sender<Vec<u8>>,
}

impl TunDevice {
    /// Takes `fd` over, makes it non-blocking and offers it to WireGuard through `slot`.
    ///
    /// # Errors
    /// Returns why the descriptor or the wake pipe could not be set up.
    pub fn new(
        fd: OwnedFd,
        overlay: Overlay,
        to_wireguard: mpsc::Sender<Vec<u8>>,
        slot: &TunSlot,
    ) -> io::Result<Self> {
        set_nonblocking(fd.as_raw_fd())?;
        let fd = Arc::new(fd);
        slot.set(&fd);
        Ok(Self {
            fd,
            waker: Arc::new(PipeWaker::new()?),
            overlay,
            to_wireguard,
        })
    }
}

impl PacketIo for TunDevice {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        loop {
            let Some(len) = read_packet(self.fd.as_raw_fd(), buf)? else {
                return Ok(None);
            };
            if !self.overlay.holds(&buf[..len]) {
                return Ok(Some(len));
            }
            // A full queue drops the packet, as a congested link would; WireGuard's peers retry.
            let _ = self.to_wireguard.try_send(buf[..len].to_vec());
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        write_packet(self.fd.as_raw_fd(), packet)
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        let timeout = timeout.map_or(-1, |timeout| {
            i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX)
        });
        let mut fds = [
            libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.waker.read.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of two pollfd structs for the length given.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::Interrupted => Ok(()),
                _ => Err(error),
            };
        }
        if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the VpnService TUN was closed",
            ));
        }
        if fds[1].revents != 0 {
            self.waker.drain();
        }
        Ok(())
    }
}

impl Device for TunDevice {
    fn waker(&self) -> Arc<dyn Wake> {
        Arc::clone(&self.waker) as Arc<dyn Wake>
    }
}

/// WireGuard's inbound side: the packets the device split off.
#[derive(Debug)]
pub struct OverlayRx {
    pub packets: mpsc::Receiver<Vec<u8>>,
    pub mtu: u16,
}

impl IpRecv for OverlayRx {
    async fn recv<'a>(
        &'a mut self,
        _pool: &mut PacketBufPool,
    ) -> io::Result<impl Iterator<Item = Packet<Ip>> + Send + 'a> {
        loop {
            let bytes = self.packets.recv().await.ok_or_else(|| {
                io::Error::new(io::ErrorKind::UnexpectedEof, "the overlay queue closed")
            })?;
            if let Ok(packet) = Packet::<[u8]>::copy_from(bytes.as_slice()).try_into_ip() {
                return Ok(std::iter::once(packet));
            }
        }
    }

    fn mtu(&self) -> MtuWatcher {
        MtuWatcher::new(self.mtu)
    }
}

/// WireGuard's outbound side: its decrypted packets, written to the TUN that is open now.
#[derive(Debug)]
pub struct TunWriter(pub Arc<TunSlot>);

impl IpSend for TunWriter {
    async fn send(&mut self, packet: Packet<Ip>) -> io::Result<()> {
        // A packet with no TUN open, or one the TUN refuses, is dropped: WireGuard must keep
        // running across a TUN that comes and goes.
        if let Some(fd) = self.0.get() {
            let _ = write_packet(fd.as_raw_fd(), &packet.into_bytes());
        }
        Ok(())
    }
}

#[derive(Debug)]
struct PipeWaker {
    read: OwnedFd,
    write: OwnedFd,
}

impl PipeWaker {
    fn new() -> io::Result<Self> {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors pipe2 writes.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pipe2 succeeded, so both descriptors are open and owned by nobody else.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        Ok(Self { read, write })
    }

    fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: `buf` is valid for its length; the pipe is non-blocking.
        while unsafe { libc::read(self.read.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {
        }
    }
}

impl Wake for PipeWaker {
    fn wake(&self) {
        // A full pipe already holds a wake, so a failed write loses nothing.
        // SAFETY: one byte from a valid buffer; the pipe is non-blocking.
        let _ = unsafe { libc::write(self.write.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor the caller owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn read_packet(fd: RawFd, buf: &mut [u8]) -> io::Result<Option<usize>> {
    loop {
        // SAFETY: `buf` is valid for writes of its length.
        let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if read > 0 {
            return Ok(Some(read.unsigned_abs()));
        }
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the VpnService TUN ended",
            ));
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(None),
            _ => return Err(error),
        }
    }
}

fn write_packet(fd: RawFd, packet: &[u8]) -> io::Result<()> {
    loop {
        // SAFETY: `packet` is valid for reads of its length.
        let written = unsafe { libc::write(fd, packet.as_ptr().cast(), packet.len()) };
        if written >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            // The TUN's queue is full: drop the packet rather than end the stack.
            io::ErrorKind::WouldBlock => return Ok(()),
            _ => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet_to(destination: [u8; 4]) -> Vec<u8> {
        let mut packet = vec![0u8; 20];
        packet[0] = 0x45;
        packet[16..20].copy_from_slice(&destination);
        packet
    }

    #[test]
    fn test_overlay_holds_only_its_networks() {
        let overlay = Overlay::new([(Ipv4Addr::new(10, 66, 0, 0), 24)]);
        assert!(overlay.holds(&packet_to([10, 66, 0, 1])));
        assert!(!overlay.holds(&packet_to([10, 66, 1, 1])));
        assert!(!overlay.holds(&packet_to([1, 1, 1, 1])));
    }

    #[test]
    fn test_overlay_ignores_short_and_ipv6_packets() {
        let overlay = Overlay::new([(Ipv4Addr::UNSPECIFIED, 0)]);
        assert!(!overlay.holds(&[0x45; 10]));
        let mut ipv6 = packet_to([10, 66, 0, 1]);
        ipv6[0] = 0x60;
        assert!(!overlay.holds(&ipv6));
        assert!(overlay.holds(&packet_to([8, 8, 8, 8])));
    }
}
