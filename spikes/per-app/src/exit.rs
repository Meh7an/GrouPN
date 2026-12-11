//! An exit that is never up: every flow of the spike's plan goes direct.

use std::{io, net::SocketAddrV4};

use router::{DatagramReceiver, DatagramSender, Exit, Target};
use tokio::io::DuplexStream;

#[derive(Debug, Clone, Copy)]
pub struct NoExit;

#[derive(Debug)]
pub struct NoDatagrams;

fn down() -> io::Error {
    io::Error::from(io::ErrorKind::NotConnected)
}

impl Exit for NoExit {
    type Stream = DuplexStream;
    type Tls = DuplexStream;
    type Sender = NoDatagrams;
    type Receiver = NoDatagrams;

    const MAX_DATAGRAM: usize = 1500;

    async fn connect_tcp(&self, _target: &Target) -> io::Result<DuplexStream> {
        Err(down())
    }

    async fn connect_tls(&self, _target: SocketAddrV4, _name: &str) -> io::Result<DuplexStream> {
        Err(down())
    }

    async fn connect_udp(&self, _target: &Target) -> io::Result<(NoDatagrams, NoDatagrams)> {
        Err(down())
    }
}

impl DatagramSender for NoDatagrams {
    async fn send(&mut self, _payload: &[u8]) -> io::Result<()> {
        Err(down())
    }
}

impl DatagramReceiver for NoDatagrams {
    async fn recv(&mut self, _out: &mut [u8]) -> io::Result<Option<usize>> {
        Err(down())
    }
}
