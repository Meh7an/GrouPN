//! The exits, and the streams through them.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use overlay_core::{CdnExit, RealityExit, TransportConfig};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use shared::{Exit, ExitFailure, Host, method::FRAME_PORT};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf, ReadHalf, WriteHalf},
    net::{TcpSocket, TcpStream},
    sync::mpsc,
    time::timeout,
};
use tracing::{debug, warn};

use crate::{
    error::Error,
    guard::{Kill, Killed},
    reality::{self, RealitySettings},
    target::{Target, TargetHost},
    tls::{self, TlsStream},
    vision::VisionStream,
    vless::{self, Command, Response},
    ws::{self, WebSocket},
    xudp::{self, UdpReceiver, UdpSender},
};

/// How long one dial may take, from TCP to a finished handshake.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(5);

/// Prepares each TCP socket to the exit before it connects, given the address it will dial: an
/// agent keeps the socket on one network adapter.
pub type Bind = Arc<dyn Fn(&TcpSocket, SocketAddr) -> io::Result<()> + Send + Sync>;

/// Looks up a host's addresses for [`Client::connect_web`] in the OS's place, where a socket
/// kept on one network must not use the names of another. It may block.
pub type Resolve = Arc<dyn Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync>;

/// What an exit did by itself, for the agent's health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// A dial through the exit failed.
    ExitFailed(ExitFailure),
    /// The CDN closed wgframe's stream, as Cloudflare does on its idle timeout or a deploy.
    ExitClosed,
}

/// Which way [`Client::connect_web`] leaves the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Route {
    /// Over the network the OS routes to.
    Direct,
    /// Through the connected exit.
    Exit,
}

/// The certificate authorities [`Client::connect_web`] trusts.
#[derive(Debug, Clone)]
pub struct WebRoots(Arc<RootCertStore>);

impl WebRoots {
    /// The public web's (Mozilla's list, built in).
    pub fn public() -> Self {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Self(Arc::new(roots))
    }

    /// Only the certificates in `pem`, as for a lab server.
    ///
    /// # Errors
    /// [`Error::Tls`] when `pem` holds no usable certificate.
    pub fn from_pem(pem: &str) -> Result<Self, Error> {
        let mut roots = RootCertStore::empty();
        for certificate in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            let certificate = certificate.map_err(|error| {
                Error::Tls(rustls::Error::General(format!(
                    "a lab certificate: {error}"
                )))
            })?;
            roots.add(certificate).map_err(Error::Tls)?;
        }
        if roots.is_empty() {
            return Err(Error::Tls(rustls::Error::General(
                "no certificate in the lab roots".to_owned(),
            )));
        }
        Ok(Self(Arc::new(roots)))
    }
}

/// The node's way out: one exit at a time, REALITY or the CDN.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
    /// Another bind than the client's own, for the dials of a client from
    /// [`through`](Client::through).
    detour: Option<Bind>,
}

struct Inner {
    active: Mutex<Option<Active>>,
    events: Option<mpsc::Sender<Event>>,
    cdn_roots: Arc<RootCertStore>,
    bind: Mutex<Option<Bind>>,
    resolve: Mutex<Option<Resolve>>,
    dial_failures: AtomicU32,
}

#[derive(Clone)]
struct Active {
    exit: Exit,
    config: Arc<TransportConfig>,
    kill: Arc<Kill>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("exit", &self.active().map(|active| active.exit))
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Makes a client with no exit. `events` receives what happens to the exit by itself.
    pub fn new(events: Option<mpsc::Sender<Event>>) -> Self {
        let WebRoots(roots) = WebRoots::public();
        Self::with_cdn_roots(events, Arc::unwrap_or_clone(roots))
    }

    /// As [`Client::new`], trusting only `roots` for the CDN edge and
    /// [`connect_tls`](Self::connect_tls), for tests and benches.
    pub fn with_cdn_roots(events: Option<mpsc::Sender<Event>>, roots: RootCertStore) -> Self {
        Self {
            inner: Arc::new(Inner {
                active: Mutex::new(None),
                events,
                cdn_roots: Arc::new(roots),
                bind: Mutex::new(None),
                resolve: Mutex::new(None),
                dial_failures: AtomicU32::new(0),
            }),
            detour: None,
        }
    }

    /// The same client with `bind` run on its dials' sockets in place of the bind that is set: an
    /// application may prefer another network adapter to the exit. Its streams end with the
    /// exit's connection as any other's do. A dial that fails there says nothing of the exit
    /// itself, so it is neither counted nor reported.
    #[must_use]
    pub fn through(&self, bind: Bind) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            detour: Some(bind),
        }
    }

    /// Runs `bind` on every later dial's socket before it connects; `None` leaves the route to
    /// the OS. Connections already open keep their adapter.
    pub fn set_bind(&self, bind: Option<Bind>) {
        *self
            .inner
            .bind
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = bind;
    }

    /// Runs `resolve` for every later [`connect_web`](Self::connect_web) that goes straight out;
    /// `None` leaves names to the OS.
    pub fn set_resolve(&self, resolve: Option<Resolve>) {
        *self
            .inner
            .resolve
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = resolve;
    }

    /// Makes a client of its own that trusts the same CDN roots and holds no exit, no bind and no
    /// event channel, so that an exit can be tried another way (over another network adapter)
    /// without touching this client's connection.
    pub fn fresh(&self) -> Self {
        Self {
            inner: Arc::new(Inner {
                active: Mutex::new(None),
                events: None,
                cdn_roots: Arc::clone(&self.inner.cdn_roots),
                bind: Mutex::new(None),
                resolve: Mutex::new(None),
                dial_failures: AtomicU32::new(0),
            }),
            detour: None,
        }
    }

    /// How many dials through the exit have failed since the client was made: what a client with
    /// no event channel tells its exit's health by.
    pub fn dial_failures(&self) -> u32 {
        self.inner.dial_failures.load(Ordering::Relaxed)
    }

    /// Connects `exit`, replacing any other, once its handshake has gone through.
    ///
    /// # Errors
    /// Returns why the exit did not answer; a failed probe of the same exit keeps it connected.
    pub async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), Error> {
        let same = self
            .active()
            .is_some_and(|active| active.exit == exit && *active.config == *config);
        if !same {
            self.disconnect();
        }
        let config = Arc::new(config.clone());
        let opened = timeout(DIAL_TIMEOUT, self.open(exit, &config)).await;
        match opened.unwrap_or(Err(Error::Timeout)) {
            Ok(_) => {}
            Err(error) => {
                debug!(%error, exit = exit.as_str(), "the exit did not answer");
                return Err(error);
            }
        }
        let mut active = self.active_lock();
        if active.as_ref().is_none_or(|active| active.exit != exit) {
            *active = Some(Active {
                exit,
                config,
                kill: Arc::default(),
            });
        }
        Ok(())
    }

    /// Whether `exit` answers a handshake within [`DIAL_TIMEOUT`], asked on a connection of its
    /// own made through this client's bind, so the exit that is connected and its flows are not
    /// touched.
    ///
    /// # Errors
    /// Returns why the exit did not answer.
    pub async fn check(&self, config: &TransportConfig, exit: Exit) -> Result<(), Error> {
        let check = self.fresh();
        check.set_bind(self.bind());
        let answered = check.connect(config, exit).await;
        check.disconnect();
        answered
    }

    /// Drops the exit's connections; dials fail until the next connect.
    pub fn disconnect(&self) {
        if let Some(active) = self.active_lock().take() {
            active.kill.kill();
        }
    }

    /// Opens the stream wgframe frames through: TCP to the server's wgframe port.
    ///
    /// # Errors
    /// Returns why the dial failed, after reporting it.
    pub async fn open_frame(&self) -> Result<Stream, Error> {
        let target = Target::from(SocketAddr::from((Ipv4Addr::LOCALHOST, FRAME_PORT)));
        self.dial(&target, Command::Tcp, true).await
    }

    /// Opens a TCP stream to `target`.
    ///
    /// # Errors
    /// Returns why the dial failed, after reporting it.
    pub async fn connect_tcp(&self, target: &Target) -> Result<Stream, Error> {
        self.dial(target, Command::Tcp, false).await
    }

    /// Opens a UDP association to `target`.
    ///
    /// # Errors
    /// Returns why the dial failed, after reporting it.
    pub async fn connect_udp(
        &self,
        target: Target,
    ) -> Result<(UdpSender<WriteHalf<Stream>>, UdpReceiver<ReadHalf<Stream>>), Error> {
        let stream = self.dial(&target, Command::Mux, false).await?;
        let (reader, writer) = tokio::io::split(stream);
        Ok(xudp::association(reader, writer, target))
    }

    /// Opens TLS to `target` through the exit, checking its certificate for `name` against the
    /// public roots. Only the target sees the hello, so it is rustls' own. A handshake the target
    /// fails is not the exit's failure and is not reported.
    ///
    /// # Errors
    /// Returns why the dial, after reporting it, or the handshake failed.
    pub async fn connect_tls(&self, target: &Target, name: &str) -> Result<SecureStream, Error> {
        let roots = Arc::clone(&self.inner.cdn_roots);
        let connection = tls::plain_connection(name, roots).map_err(Error::Tls)?;
        let stream = self.connect_tcp(target).await?;
        let handshake = TlsStream::handshake(stream, connection, false);
        timeout(DIAL_TIMEOUT, handshake)
            .await
            .unwrap_or(Err(Error::Timeout))
            .map(|tls| SecureStream(Box::new(tls)))
    }

    /// Opens TLS to `host` on `port` for the agent's own HTTPS fetches, the certificate checked
    /// against `roots`: straight over TCP the way the OS routes it (through any bind set with
    /// [`set_bind`](Self::set_bind)), or through the exit, which must be connected.
    ///
    /// # Errors
    /// Returns why the dial or the handshake failed; a name that resolves to nothing is
    /// [`Error::Connect`].
    pub async fn connect_web(
        &self,
        route: Route,
        host: &str,
        port: u16,
        roots: &WebRoots,
    ) -> Result<SecureStream, Error> {
        let connection = tls::web_connection(host, Arc::clone(&roots.0)).map_err(Error::Tls)?;
        match route {
            Route::Exit => {
                let target = Target {
                    host: TargetHost::Domain(host.to_owned()),
                    port,
                };
                let stream = self.connect_tcp(&target).await?;
                let handshake = TlsStream::handshake(stream, connection, false);
                timeout(DIAL_TIMEOUT, handshake)
                    .await
                    .unwrap_or(Err(Error::Timeout))
                    .map(|tls| SecureStream(Box::new(tls)))
            }
            Route::Direct => {
                let dial = async {
                    let stream = self.dial_direct(host, port).await?;
                    TlsStream::handshake(stream, connection, false).await
                };
                timeout(DIAL_TIMEOUT, dial)
                    .await
                    .unwrap_or(Err(Error::Timeout))
                    .map(|tls| SecureStream(Box::new(tls)))
            }
        }
    }

    async fn addresses(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let resolve = self
            .inner
            .resolve
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(resolve) = resolve else {
            return Ok(tokio::net::lookup_host((host, port)).await?.collect());
        };
        let host = host.to_owned();
        let found = tokio::task::spawn_blocking(move || resolve(&host))
            .await
            .map_err(io::Error::other)??;
        Ok(found
            .into_iter()
            .map(|address| SocketAddr::new(address, port))
            .collect())
    }

    async fn dial_direct(&self, host: &str, port: u16) -> Result<TcpStream, Error> {
        let addresses = self.addresses(host, port).await.map_err(Error::Connect)?;
        let bind = self
            .inner
            .bind
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut last = io::Error::new(io::ErrorKind::NotFound, format!("{host} has no address"));
        for address in addresses {
            let socket = match address {
                SocketAddr::V4(_) => TcpSocket::new_v4(),
                SocketAddr::V6(_) => TcpSocket::new_v6(),
            }
            .map_err(Error::Connect)?;
            if let Some(bind) = &bind {
                bind(&socket, address).map_err(Error::Connect)?;
            }
            match socket.connect(address).await {
                Ok(stream) => return Ok(stream),
                Err(error) => last = error,
            }
        }
        Err(Error::Connect(last))
    }

    async fn dial(&self, target: &Target, command: Command, frame: bool) -> Result<Stream, Error> {
        let Some(active) = self.active() else {
            return Err(Error::NotConnected);
        };
        let request = request(&active, command, target);
        let dialed = match request {
            Ok(request) => {
                let open = self.start(&active, &request);
                timeout(DIAL_TIMEOUT, open)
                    .await
                    .unwrap_or(Err(Error::Timeout))
            }
            Err(error) => Err(error),
        };
        match dialed {
            Ok(carrier) if !active.kill.is_killed() => Ok(Stream::new(
                carrier,
                &active.kill,
                frame
                    .then(|| self.inner.events.clone())
                    .flatten()
                    .filter(|_| active.exit == Exit::Cdn),
            )),
            Ok(_) => Err(Error::NotConnected),
            Err(error) if self.detour.is_some() => {
                debug!(%error, exit = active.exit.as_str(), "a dial by another adapter failed");
                Err(error)
            }
            Err(error) => {
                warn!(%error, exit = active.exit.as_str(), "a dial failed");
                self.inner.dial_failures.fetch_add(1, Ordering::Relaxed);
                if let Some(events) = &self.inner.events {
                    let _ = events.try_send(Event::ExitFailed(error.failure()));
                }
                Err(error)
            }
        }
    }

    /// Opens the exit and sends the VLESS request on it.
    async fn start(&self, active: &Active, request: &[u8]) -> Result<Carrier, Error> {
        let mut carrier = self.open(active.exit, &active.config).await?;
        carrier.send(request).await?;
        Ok(carrier)
    }

    /// Runs the exit's handshakes without a request.
    async fn open(&self, exit: Exit, config: &TransportConfig) -> Result<Carrier, Error> {
        let bind = self.bind();
        match exit {
            Exit::Reality => Ok(Carrier::Reality(Box::new(
                open_reality(&config.reality, bind.as_ref()).await?,
            ))),
            Exit::Cdn => match &config.cdn {
                Some(cdn) => {
                    let roots = Arc::clone(&self.inner.cdn_roots);
                    let opened = open_cdn(cdn, roots, bind.as_ref()).await?;
                    Ok(Carrier::Cdn(Box::new(opened)))
                }
                None => Err(Error::NotConnected),
            },
        }
    }

    fn active_lock(&self) -> MutexGuard<'_, Option<Active>> {
        self.inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn active(&self) -> Option<Active> {
        self.active_lock().clone()
    }

    fn bind(&self) -> Option<Bind> {
        if self.detour.is_some() {
            return self.detour.clone();
        }
        self.inner
            .bind
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The VLESS request `active`'s exit expects for `target`.
fn request(active: &Active, command: Command, target: &Target) -> Result<Vec<u8>, Error> {
    let (uuid, flow) = match (active.exit, &active.config.cdn) {
        (Exit::Reality, _) => {
            let reality = &active.config.reality;
            (reality.uuid.expose_bytes(), Some(reality.flow))
        }
        (Exit::Cdn, Some(cdn)) => (cdn.uuid.expose_bytes(), None),
        (Exit::Cdn, None) => return Err(Error::NotConnected),
    };
    // A Mux request names no target: XUDP's frames carry one per datagram.
    let target = (command == Command::Tcp).then_some(target);
    vless::request(uuid, flow, command, target)
}

/// TCP to the server, then the REALITY handshake.
async fn open_reality(
    exit: &RealityExit,
    bind: Option<&Bind>,
) -> Result<VisionStream<TcpStream>, Error> {
    let address = SocketAddr::from((exit.server, exit.server_port));
    let tcp = connect(address, bind).await?;
    let settings = RealitySettings {
        server_key: *exit.public_key.as_bytes(),
        short_id: *exit.short_id.expose_bytes(),
        server_name: exit.server_name.as_str().to_owned(),
    };
    let connection = reality::connection(&settings).map_err(Error::Tls)?;
    let tls = TlsStream::handshake(tcp, connection, true).await?;
    // The stream is padded Vision once a request has gone out; the UUID tells its frames apart.
    Ok(VisionStream::new(tls, *exit.uuid.expose_bytes()))
}

/// TCP to the edge, TLS with Chrome's `wss://` hello, then the WebSocket Upgrade.
async fn open_cdn(
    exit: &CdnExit,
    roots: Arc<RootCertStore>,
    bind: Option<&Bind>,
) -> Result<WebSocket<TlsStream<TcpStream>>, Error> {
    let tcp = match &exit.server {
        Host::Ip(address) => connect(SocketAddr::from((*address, exit.server_port)), bind).await?,
        Host::Domain(domain) => connect_domain(domain.as_str(), exit.server_port, bind).await?,
    };
    let name = exit.server_name.as_str();
    let connection = tls::cdn_connection(name, roots).map_err(Error::Tls)?;
    let tls = TlsStream::handshake(tcp, connection, false).await?;
    ws::connect(tls, exit.host.as_str(), exit.path.as_str()).await
}

async fn connect(address: SocketAddr, bind: Option<&Bind>) -> Result<TcpStream, Error> {
    let socket = if address.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    }
    .map_err(Error::Connect)?;
    if let Some(bind) = bind {
        bind(&socket, address).map_err(Error::Connect)?;
    }
    let tcp = socket.connect(address).await.map_err(Error::Connect)?;
    tcp.set_nodelay(true).map_err(Error::Connect)?;
    Ok(tcp)
}

async fn connect_domain(domain: &str, port: u16, bind: Option<&Bind>) -> Result<TcpStream, Error> {
    let addresses = tokio::net::lookup_host((domain, port))
        .await
        .map_err(Error::Connect)?;
    let mut last = None;
    for address in addresses {
        match connect(address, bind).await {
            Ok(tcp) => return Ok(tcp),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| Error::Connect(io::ErrorKind::NotFound.into())))
}

/// One exit's connection, after its handshakes.
enum Carrier {
    Reality(Box<VisionStream<TcpStream>>),
    Cdn(Box<WebSocket<TlsStream<TcpStream>>>),
}

impl Carrier {
    /// Sends a VLESS request: plain on REALITY (Vision pads what follows), a frame on the CDN.
    async fn send(&mut self, request: &[u8]) -> Result<(), Error> {
        match self {
            Self::Reality(stream) => stream.write_plain(request).await.map_err(Error::Io),
            Self::Cdn(socket) => {
                socket.write_all(request).await.map_err(Error::Io)?;
                socket.flush().await.map_err(Error::Io)
            }
        }
    }
}

/// A stream through the exit, ended when the exit is replaced or disconnected.
pub struct Stream {
    carrier: StreamCarrier,
    read_kill: Killed,
    write_kill: Killed,
    closed: Option<mpsc::Sender<Event>>,
}

/// A carrier with its VLESS response header taken off.
enum StreamCarrier {
    Reality(Box<VisionStream<TcpStream>>),
    Cdn(Box<Response<WebSocket<TlsStream<TcpStream>>>>),
}

impl Stream {
    fn new(carrier: Carrier, kill: &Arc<Kill>, closed: Option<mpsc::Sender<Event>>) -> Self {
        let carrier = match carrier {
            Carrier::Reality(stream) => StreamCarrier::Reality(stream),
            Carrier::Cdn(socket) => StreamCarrier::Cdn(Box::new(Response::new(*socket))),
        };
        Self {
            carrier,
            read_kill: Kill::wait(kill),
            write_kill: Kill::wait(kill),
            closed,
        }
    }

    fn poll_killed(killed: &mut Killed, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match killed.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into())),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if let Poll::Ready(Err(error)) = Self::poll_killed(&mut this.read_kill, cx) {
            return Poll::Ready(Err(error));
        }
        let before = buf.filled().len();
        let polled = match &mut this.carrier {
            StreamCarrier::Reality(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
            StreamCarrier::Cdn(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
        };
        if let Poll::Ready(Ok(())) = &polled
            && buf.filled().len() == before
            && buf.remaining() != 0
            && let Some(events) = this.closed.take()
        {
            let _ = events.try_send(Event::ExitClosed);
        }
        polled
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if let Poll::Ready(Err(error)) = Self::poll_killed(&mut this.write_kill, cx) {
            return Poll::Ready(Err(error));
        }
        match &mut this.carrier {
            StreamCarrier::Reality(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
            StreamCarrier::Cdn(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().carrier {
            StreamCarrier::Reality(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
            StreamCarrier::Cdn(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // A stream we close is not one the CDN closed.
        this.closed = None;
        match &mut this.carrier {
            StreamCarrier::Reality(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
            StreamCarrier::Cdn(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

/// TLS to a target, inside a stream through the exit or straight over TCP.
pub struct SecureStream(pub(crate) Box<dyn SecureIo>);

/// What a [`SecureStream`] carries.
pub(crate) trait SecureIo: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> SecureIo for T {}

impl AsyncRead for SecureStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(self.0.as_mut()).poll_read(cx, buf)
    }
}

impl AsyncWrite for SecureStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.0.as_mut()).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.0.as_mut()).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.0.as_mut()).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use overlay_core::{reality_keypair, short_id, vless_uuid};
    use tokio::{io::AsyncReadExt, net::TcpListener};

    use super::*;

    const DIALS: usize = 64;
    const GIVE_UP: Duration = Duration::from_millis(100);
    const CLOSE_WAIT: Duration = Duration::from_secs(5);

    /// How a fake exit answers a REALITY dial.
    #[derive(Debug, Clone, Copy)]
    enum Answer {
        /// Takes the connection and never says a word: the dial times out.
        Silence,
        /// Answers the hello with what is no TLS record: the handshake fails.
        Garbage,
        /// Closes with the hello unread, so the kernel resets: "Connection reset by peer".
        Reset,
    }

    /// A fake exit; its port, and the connections it keeps open for the test to watch.
    async fn fake_exit(answer: Answer) -> (u16, mpsc::UnboundedReceiver<TcpStream>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (kept, keeping) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut first = [0; 1];
                if stream.read_exact(&mut first).await.is_err() {
                    continue;
                }
                match answer {
                    Answer::Silence => {}
                    Answer::Garbage => {
                        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
                    }
                    Answer::Reset => continue,
                }
                let _ = kept.send(stream);
            }
        });
        (port, keeping)
    }

    fn exit_at(port: u16) -> RealityExit {
        let (_, public_key) = reality_keypair().unwrap();
        RealityExit {
            server: Ipv4Addr::LOCALHOST,
            server_port: port,
            server_name: "www.microsoft.com".parse().unwrap(),
            public_key,
            short_id: short_id().unwrap(),
            uuid: vless_uuid().unwrap(),
            flow: "xtls-rprx-vision",
        }
    }

    #[cfg(unix)]
    fn open_descriptors() -> usize {
        std::fs::read_dir("/dev/fd").unwrap().count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_failed_dials_close_their_sockets() {
        #[cfg(unix)]
        let before = open_descriptors();
        for answer in [Answer::Silence, Answer::Garbage, Answer::Reset] {
            let (port, mut kept) = fake_exit(answer).await;
            let exit = exit_at(port);
            for _ in 0..DIALS {
                let dialed = timeout(GIVE_UP, open_reality(&exit, None)).await;
                assert!(
                    !matches!(dialed, Ok(Ok(_))),
                    "{answer:?} let a dial through"
                );
            }
            kept.close();
            while let Some(mut server_side) = kept.recv().await {
                let mut rest = Vec::new();
                let read = timeout(CLOSE_WAIT, server_side.read_to_end(&mut rest)).await;
                assert!(
                    read.is_ok(),
                    "a dial the exit answered with {answer:?} stayed open"
                );
            }
        }
        #[cfg(unix)]
        {
            let after = open_descriptors();
            assert!(
                after < before + DIALS / 4,
                "{} descriptors stayed open after {} failed dials",
                after.saturating_sub(before),
                3 * DIALS
            );
        }
    }

    #[tokio::test]
    async fn test_bind_runs_on_the_dialled_socket_before_it_connects() {
        let (port, mut kept) = fake_exit(Answer::Garbage).await;
        let exit = exit_at(port);
        let seen = Arc::new(Mutex::new(None));
        let record = Arc::clone(&seen);
        let bind: Bind = Arc::new(move |socket, address| {
            socket.bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
            *record.lock().unwrap() = Some((address, socket.local_addr()?));
            Ok(())
        });

        let dialed = timeout(CLOSE_WAIT, open_reality(&exit, Some(&bind))).await;

        assert!(!matches!(dialed, Ok(Ok(_))), "the garbage answer passed");
        let (address, local) = seen.lock().unwrap().expect("bind ran");
        assert_eq!(address, SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        let server_side = timeout(CLOSE_WAIT, kept.recv())
            .await
            .expect("the exit saw the dial in time")
            .expect("the exit saw the dial");
        assert_eq!(server_side.peer_addr().unwrap(), local);
    }

    #[tokio::test]
    async fn test_a_direct_dial_uses_the_addresses_of_the_resolver_set() {
        let (port, mut kept) = fake_exit(Answer::Garbage).await;
        let client = Client::new(None);
        client.set_resolve(Some(Arc::new(|host| match host {
            "releases.invalid" => Ok(vec![Ipv4Addr::LOCALHOST.into()]),
            _ => Err(io::ErrorKind::NotFound.into()),
        })));

        let mut stream = client.dial_direct("releases.invalid", port).await.unwrap();
        stream.write_all(b"x").await.unwrap();
        assert!(kept.recv().await.is_some(), "the server saw no dial");
        let unknown = client.dial_direct("other.invalid", port).await;
        assert!(matches!(unknown, Err(Error::Connect(_))));
    }

    #[tokio::test]
    async fn test_a_fresh_client_holds_neither_the_exit_nor_the_bind_of_the_one_it_came_from() {
        let (events, _received) = mpsc::channel(1);
        let client = Client::new(Some(events));
        client.set_bind(Some(Arc::new(|_, _| Ok(()))));

        let fresh = client.fresh();

        assert!(fresh.bind().is_none());
        assert!(fresh.active().is_none());
        assert!(fresh.inner.events.is_none());
        assert!(Arc::ptr_eq(&fresh.inner.cdn_roots, &client.inner.cdn_roots));
        assert!(client.bind().is_some(), "the original keeps its bind");
    }

    #[tokio::test]
    async fn test_a_failed_dial_is_counted_through_a_connected_exit_only() {
        let (port, _kept) = fake_exit(Answer::Garbage).await;
        let client = Client::new(None);
        let target = Target::from(SocketAddr::from((Ipv4Addr::LOCALHOST, 443)));

        assert!(client.connect_tcp(&target).await.is_err());
        assert_eq!(client.dial_failures(), 0, "no exit was there to fail");

        let config = TransportConfig {
            reality: exit_at(port),
            cdn: None,
        };
        *client.active_lock() = Some(Active {
            exit: Exit::Reality,
            config: Arc::new(config),
            kill: Arc::default(),
        });
        for failures in 1..=2 {
            assert!(client.connect_tcp(&target).await.is_err());
            assert_eq!(client.dial_failures(), failures);
        }
        assert_eq!(client.fresh().dial_failures(), 0);
    }

    #[tokio::test]
    async fn test_a_dial_by_another_adapter_uses_its_bind_and_blames_no_exit() {
        let (port, _kept) = fake_exit(Answer::Garbage).await;
        let (events, mut reported) = mpsc::channel(4);
        let client = Client::new(Some(events));
        client.set_bind(Some(Arc::new(|_, _| panic!("the client's own bind ran"))));
        *client.active_lock() = Some(Active {
            exit: Exit::Reality,
            config: Arc::new(TransportConfig {
                reality: exit_at(port),
                cdn: None,
            }),
            kill: Arc::default(),
        });
        let target = Target::from(SocketAddr::from((Ipv4Addr::LOCALHOST, 443)));
        let ran = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&ran);

        let detour = client.through(Arc::new(move |_, _| {
            counted.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }));

        assert!(detour.connect_tcp(&target).await.is_err());
        assert_eq!(ran.load(Ordering::Relaxed), 1);
        assert_eq!(client.dial_failures(), 0);
        assert!(reported.try_recv().is_err());
        client.disconnect();
        assert!(matches!(
            detour.connect_tcp(&target).await,
            Err(Error::NotConnected)
        ));
    }

    #[tokio::test]
    async fn test_a_failing_bind_fails_the_dial_before_connecting() {
        let (port, mut kept) = fake_exit(Answer::Garbage).await;
        let exit = exit_at(port);
        let bind: Bind = Arc::new(|_, _| Err(io::ErrorKind::AddrNotAvailable.into()));

        let dialed = open_reality(&exit, Some(&bind)).await;

        let kind = match &dialed {
            Err(Error::Connect(error)) => Some(error.kind()),
            _ => None,
        };
        assert_eq!(kind, Some(io::ErrorKind::AddrNotAvailable));
        kept.close();
        assert!(kept.recv().await.is_none(), "the exit saw a connection");
    }
}
