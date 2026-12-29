use std::{cell::RefCell, collections::VecDeque};

use smoltcp::{
    phy::{self, Checksum, ChecksumCapabilities, DeviceCapabilities, Medium},
    time::Instant,
};

/// One packet in a buffer of `mtu` bytes, of which the first `len` are used.
#[derive(Debug)]
pub struct Packet {
    buf: Vec<u8>,
    len: usize,
}

impl Packet {
    pub fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// smoltcp's side of the TUN. The stack thread moves packets between the real device and
/// these queues, so smoltcp never blocks on I/O. Buffers are recycled because an allocation
/// per packet cost M0.2's datapath up to half its throughput.
#[derive(Debug)]
pub struct QueueDevice {
    mtu: usize,
    rx: VecDeque<Packet>,
    tx: RefCell<VecDeque<Packet>>,
    spare: Spare,
}

/// Buffers kept for reuse; beyond `most` a burst's extra ones are freed.
#[derive(Debug)]
struct Spare {
    buffers: RefCell<Vec<Vec<u8>>>,
    most: usize,
}

impl Spare {
    fn take(&self, mtu: usize) -> Vec<u8> {
        let spare = self.buffers.borrow_mut().pop();
        spare.unwrap_or_else(|| vec![0; mtu])
    }

    fn give(&self, buf: Vec<u8>) {
        let mut buffers = self.buffers.borrow_mut();
        if buffers.len() < self.most {
            buffers.push(buf);
        }
    }
}

impl QueueDevice {
    pub fn new(mtu: usize, most_spare: usize) -> Self {
        Self {
            mtu,
            rx: VecDeque::new(),
            tx: RefCell::new(VecDeque::new()),
            spare: Spare {
                buffers: RefCell::new(Vec::new()),
                most: most_spare,
            },
        }
    }

    /// A buffer that holds one packet of up to `mtu` bytes.
    pub fn buffer(&self) -> Vec<u8> {
        self.spare.take(self.mtu)
    }

    pub fn recycle(&self, buf: Vec<u8>) {
        self.spare.give(buf);
    }

    /// Queues a packet that arrived from the TUN for smoltcp's next poll.
    pub fn push_rx(&mut self, buf: Vec<u8>, len: usize) {
        self.rx.push_back(Packet { buf, len });
    }

    /// The next packet smoltcp emitted, to be written to the TUN and then recycled.
    pub fn pop_tx(&mut self) -> Option<Packet> {
        self.tx.get_mut().pop_front()
    }

    pub fn recycle_packet(&self, packet: Packet) {
        self.recycle(packet.buf);
    }

    fn tx_token(&self) -> TxToken<'_> {
        TxToken {
            mtu: self.mtu,
            tx: &self.tx,
            spare: &self.spare,
        }
    }
}

impl phy::Device for QueueDevice {
    type RxToken<'a> = RxToken<'a>;
    type TxToken<'a> = TxToken<'a>;

    fn receive(&mut self, _timestamp: Instant) -> Option<(RxToken<'_>, TxToken<'_>)> {
        let packet = self.rx.pop_front()?;
        let rx = RxToken {
            packet,
            spare: &self.spare,
        };
        Some((rx, self.tx_token()))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<TxToken<'_>> {
        Some(self.tx_token())
    }

    fn capabilities(&self) -> DeviceCapabilities {
        // The TUN is an in-memory link that cannot corrupt a packet, so checksums are written
        // for the OS but not verified on arrival.
        let mut checksum = ChecksumCapabilities::default();
        checksum.ipv4 = Checksum::Tx;
        checksum.tcp = Checksum::Tx;
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps.checksum = checksum;
        caps
    }
}

#[derive(Debug)]
pub struct RxToken<'a> {
    packet: Packet,
    spare: &'a Spare,
}

impl phy::RxToken for RxToken<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        let result = f(self.packet.bytes());
        self.spare.give(self.packet.buf);
        result
    }
}

#[derive(Debug)]
pub struct TxToken<'a> {
    mtu: usize,
    tx: &'a RefCell<VecDeque<Packet>>,
    spare: &'a Spare,
}

impl phy::TxToken for TxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = self.spare.take(self.mtu);
        if buf.len() < len {
            buf.resize(len, 0);
        }
        let result = f(&mut buf[..len]);
        self.tx.borrow_mut().push_back(Packet { buf, len });
        result
    }
}
