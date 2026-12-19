//! The terminating mode of the normalising NAT: every client connection redirected here is
//! accepted, and a new connection of the proxy's own carries its bytes on, so nothing of the
//! client's TCP (sequence numbers, options, TTL, segmentation) reaches the DPI behind it.

use std::{
    io, mem,
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    os::fd::AsRawFd,
    thread,
};

use anyhow::{Context, Result};

/// Accepts on `listen` forever, one pair of copying threads per connection.
pub fn run(listen: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(listen).with_context(|| format!("bind {listen}"))?;
    eprintln!("proxy: listening on {listen}");
    for client in listener.incoming() {
        let client = match client {
            Ok(client) => client,
            Err(error) => {
                eprintln!("proxy: accept failed: {error}");
                continue;
            }
        };
        thread::spawn(move || {
            if let Err(error) = carry(client) {
                eprintln!("proxy: {error:#}");
            }
        });
    }
    Ok(())
}

fn carry(client: TcpStream) -> Result<()> {
    let peer = client.peer_addr()?;
    let destination = original_destination(&client).context("SO_ORIGINAL_DST")?;
    let server = TcpStream::connect(destination).with_context(|| format!("dial {destination}"))?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    eprintln!("proxy: {peer} -> {destination}");
    let (client_read, server_write) = (client.try_clone()?, server.try_clone()?);
    let upload = thread::spawn(move || pump(client_read, server_write));
    pump(server, client);
    let _ = upload.join();
    Ok(())
}

/// Copies until end of stream, then passes the end on as a FIN.
fn pump(mut from: TcpStream, mut to: TcpStream) {
    let _ = io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

/// Where the client meant to go, from netfilter's NAT table.
fn original_destination(stream: &TcpStream) -> io::Result<SocketAddr> {
    // SAFETY: getsockopt writes at most `len` bytes into `address`, a plain C struct for which
    // all-zero bytes are a valid value.
    let mut address: libc::sockaddr_in = unsafe { mem::zeroed() };
    let mut len = mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_IP,
            libc::SO_ORIGINAL_DST,
            (&raw mut address).cast(),
            &mut len,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let ip = Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr));
    Ok(SocketAddr::V4(SocketAddrV4::new(
        ip,
        u16::from_be(address.sin_port),
    )))
}
