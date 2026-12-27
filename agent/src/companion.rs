//! The agent's client to the server companion (M3.3, M3.4): JSON over plain HTTP to the hub's
//! overlay address and port 8066 (`10.66.0.1:8066` on every 0.2.x hub), through the overlay.
//! The server knows the agent by its overlay source address, so no request names the caller.

#[cfg(unix)]
use std::{fmt, io, sync::Arc};
use std::{net::SocketAddr, time::Duration};

use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{CONTENT_TYPE, HeaderValue},
};
#[cfg(unix)]
use hyper::{client::conn::http1, header::HOST};
#[cfg(unix)]
use hyper_util::rt::TokioIo;
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use serde::{Serialize, de::DeserializeOwned};
use shared::{
    AddressLease, AdminOutcome, Overlay,
    api::{
        AddressChangeRequest, AdminChallenge, AdminChallengeRequest, AdminSettings, ApiError,
        AuditLog, ErrorBody, Exits, FreeAddresses, PeerList, ServiceList, SetServices,
        SignedAdminAction, paths, server_socket,
    },
    device::DeviceAnnouncement,
    direct::{DirectAnnouncement, DirectPeers},
};
#[cfg(unix)]
use tokio::net::TcpSocket;

/// How long one call may take, connecting included.
pub const SERVER_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest answer the agent reads; the audit log's 1000 entries fit well within it.
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// Why a call to the companion did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum CompanionError {
    /// The companion refused it; the answer carries why.
    #[error("the server refused: {0}")]
    Refused(ApiError),
    /// No answer: no route to the overlay, the companion is down, or the call timed out.
    #[error("cannot reach the server: {0}")]
    Unreachable(String),
    /// An answer the agent does not understand.
    #[error("the server's answer is not understood: {0}")]
    Malformed(String),
    /// The companion has no such call: its release is older than the agent's.
    #[error("the server does not offer this")]
    NotOffered,
}

#[cfg(unix)]
type Keep = dyn Fn(&TcpSocket) -> io::Result<()> + Send + Sync;

/// Keeps a call's socket inside the tunnel before it connects, or fails while it cannot.
#[cfg(unix)]
#[derive(Clone)]
struct Keeper(Arc<Keep>);

#[cfg(unix)]
impl fmt::Debug for Keeper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Keeper").finish()
    }
}

/// A client to the companion at one address. Clones share their connections.
#[derive(Debug, Clone)]
pub struct Companion {
    address: SocketAddr,
    /// Set for a stub: [`Companion::on`] then keeps this address.
    fixed: bool,
    /// Set by [`Companion::stubs`]: a stub of its own for each hub.
    #[cfg(test)]
    stubs: Vec<(Overlay, SocketAddr)>,
    client: Client<HttpConnector, Full<Bytes>>,
    /// Set by [`Companion::within`]: what every call's socket goes through first.
    #[cfg(unix)]
    keeper: Option<Keeper>,
}

impl Default for Companion {
    /// The companion of a hub on [`Overlay::DEFAULT`]; [`Companion::on`] moves it to the hub
    /// the profile names. In this crate's tests it is a closed port of this device: the VPN of the
    /// device they run on would take the calls to a live hub.
    fn default() -> Self {
        if cfg!(test) {
            return Self::new(SocketAddr::from(([127, 0, 0, 1], 9)));
        }
        Self {
            fixed: false,
            ..Self::new(SocketAddr::V4(server_socket(Overlay::DEFAULT)))
        }
    }
}

impl Companion {
    /// A client to the companion at `address` only; tests point it at a stub. Every call opens
    /// its own connection: one kept open would stay bound to the old overlay address after an
    /// address change, and the hub drops what it sends.
    pub fn new(address: SocketAddr) -> Self {
        Self {
            address,
            fixed: true,
            #[cfg(test)]
            stubs: Vec::new(),
            client: client(connector()),
            #[cfg(unix)]
            keeper: None,
        }
    }

    /// A client to several stubs, each the companion of the hub on its overlay.
    #[cfg(test)]
    pub(crate) fn stubs(stubs: Vec<(Overlay, SocketAddr)>) -> Self {
        Self {
            stubs,
            ..Self::default()
        }
    }

    /// The same client, whose every call hands its socket to `keep` before it connects, and fails
    /// when `keep` does. The companion is known by its overlay address alone, so where the routes
    /// can be missing for a moment (Android replaces its interface to change it) a call left to
    /// the routes could reach another host that has the address, and take its answer for the
    /// hub's.
    #[cfg(unix)]
    #[must_use]
    pub fn within(
        mut self,
        keep: impl Fn(&TcpSocket) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.keeper = Some(Keeper(Arc::new(keep)));
        self
    }

    /// The same client, at the companion of the hub on `overlay`; a stub stays where it is.
    #[must_use]
    pub fn on(&self, overlay: Overlay) -> Self {
        let mut moved = self.clone();
        if !self.fixed {
            moved.address = SocketAddr::V4(server_socket(overlay));
        }
        #[cfg(test)]
        if let Some((_, address)) = self.stubs.iter().find(|(hub, _)| *hub == overlay) {
            moved.address = *address;
        }
        moved
    }

    /// Asks for a challenge to sign for one admin action.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn admin_challenge(
        &self,
        request: &AdminChallengeRequest,
    ) -> Result<AdminChallenge, CompanionError> {
        self.call(Method::POST, paths::ADMIN_CHALLENGE, Some(request))
            .await
    }

    /// Answers a challenge with its signature; the companion runs the action.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn run_admin_action(
        &self,
        signed: &SignedAdminAction,
    ) -> Result<AdminOutcome, CompanionError> {
        self.call(Method::POST, paths::ADMIN_ACTION, Some(signed))
            .await
    }

    /// Reads the newest `limit` audit entries, or the companion's default number, those this build
    /// does not know included ([`AuditQuery::newer`](shared::api::AuditQuery::newer)).
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn audit_log(&self, limit: Option<u32>) -> Result<AuditLog, CompanionError> {
        let mut path = format!("{}?newer=true", paths::AUDIT_LOG);
        if let Some(limit) = limit {
            path.push_str(&format!("&limit={limit}"));
        }
        self.get(&path).await
    }

    /// Reads the REALITY SNI and CDN fallback as the server has them now.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn admin_settings(&self) -> Result<AdminSettings, CompanionError> {
        self.get(paths::ADMIN_SETTINGS).await
    }

    /// Lists every peer with its presence.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn peers(&self) -> Result<PeerList, CompanionError> {
        self.get(paths::PEERS).await
    }

    /// Lists every announced service with its reachability.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn services(&self) -> Result<ServiceList, CompanionError> {
        self.get(paths::SERVICES).await
    }

    /// Replaces the services this device announces; answers them as the server keeps them.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn set_services(&self, request: &SetServices) -> Result<ServiceList, CompanionError> {
        self.call(Method::PUT, paths::SERVICES, Some(request)).await
    }

    /// Replaces the LAN addresses this device announces; answers the peers it may try directly.
    ///
    /// # Errors
    /// [`CompanionError`]; [`CompanionError::NotOffered`] from a hub before v0.3 M3.1.
    pub async fn announce_direct(
        &self,
        announcement: &DirectAnnouncement,
    ) -> Result<DirectPeers, CompanionError> {
        self.call(Method::PUT, paths::DIRECT, Some(announcement))
            .await
    }

    /// Gives the hub this device's proof of which device it is, or withdraws it; answers what the
    /// hub keeps.
    ///
    /// # Errors
    /// [`CompanionError`]; [`CompanionError::NotOffered`] from a hub before v0.3 M3.5.
    pub async fn announce_device(
        &self,
        announcement: &DeviceAnnouncement,
    ) -> Result<DeviceAnnouncement, CompanionError> {
        self.call(Method::PUT, paths::DEVICE, Some(announcement))
            .await
    }

    /// Lists the host numbers still free in the pool.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn free_addresses(&self) -> Result<FreeAddresses, CompanionError> {
        self.get(paths::FREE_ADDRESSES).await
    }

    /// Moves this device to `request.host`. The server answers before the hub moves.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn request_address(
        &self,
        request: &AddressChangeRequest,
    ) -> Result<AddressLease, CompanionError> {
        self.call(Method::POST, paths::ADDRESS, Some(request)).await
    }

    /// Reads the exit routes as the server has them now.
    ///
    /// # Errors
    /// [`CompanionError`].
    pub async fn exits(&self) -> Result<Exits, CompanionError> {
        self.get(paths::EXITS).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, CompanionError> {
        self.call::<(), _>(Method::GET, path, None).await
    }

    async fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, CompanionError> {
        let uri = format!("http://{}{path}", self.address);
        let mut request = Request::builder().method(method).uri(uri);
        let bytes = match body {
            Some(body) => {
                request =
                    request.header(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                serde_json::to_vec(body)
                    .map_err(|error| CompanionError::Malformed(error.to_string()))?
            }
            None => Vec::new(),
        };
        let request = request
            .body(Full::new(Bytes::from(bytes)))
            .map_err(|error| CompanionError::Malformed(error.to_string()))?;
        let (status, answer) = tokio::time::timeout(SERVER_TIMEOUT, self.send(request))
            .await
            .map_err(|_| {
                CompanionError::Unreachable(format!("no answer within {SERVER_TIMEOUT:?}"))
            })??;
        if status.is_success() {
            return serde_json::from_slice(&answer)
                .map_err(|error| CompanionError::Malformed(error.to_string()));
        }
        match serde_json::from_slice::<ErrorBody>(&answer) {
            Ok(body) => Err(CompanionError::Refused(body.error)),
            Err(_) if status == StatusCode::NOT_FOUND => Err(CompanionError::NotOffered),
            Err(_) => Err(CompanionError::Malformed(format!("status {status}"))),
        }
    }

    async fn send(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<(StatusCode, Bytes), CompanionError> {
        #[cfg(unix)]
        let response = match &self.keeper {
            Some(keeper) => send_kept(self.address, keeper, request).await?,
            None => self.send_routed(request).await?,
        };
        #[cfg(not(unix))]
        let response = self.send_routed(request).await?;
        let status = response.status();
        let answer = Limited::new(response.into_body(), MAX_ANSWER_BYTES)
            .collect()
            .await
            .map_err(|error| CompanionError::Unreachable(error.to_string()))?
            .to_bytes();
        Ok((status, answer))
    }

    async fn send_routed(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<Response<Incoming>, CompanionError> {
        self.client
            .request(request)
            .await
            .map_err(|error| CompanionError::Unreachable(error.to_string()))
    }
}

/// Sends `request` on a connection of its own, whose socket `keeper` took before it connected.
#[cfg(unix)]
async fn send_kept(
    address: SocketAddr,
    Keeper(keep): &Keeper,
    mut request: Request<Full<Bytes>>,
) -> Result<Response<Incoming>, CompanionError> {
    let socket = match address {
        SocketAddr::V4(_) => TcpSocket::new_v4(),
        SocketAddr::V6(_) => TcpSocket::new_v6(),
    }
    .map_err(unreachable)?;
    keep(&socket).map_err(unreachable)?;
    let stream = socket.connect(address).await.map_err(unreachable)?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(unreachable)?;
    tokio::spawn(connection);

    let host = HeaderValue::from_str(&address.to_string()).map_err(unreachable)?;
    request.headers_mut().insert(HOST, host);
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str())
        .parse()
        .map_err(unreachable)?;
    *request.uri_mut() = path;
    sender.send_request(request).await.map_err(unreachable)
}

#[cfg(unix)]
fn unreachable(error: impl fmt::Display) -> CompanionError {
    CompanionError::Unreachable(error.to_string())
}

fn connector() -> HttpConnector {
    let mut connector = HttpConnector::new();
    connector.set_connect_timeout(Some(SERVER_TIMEOUT));
    connector
}

fn client(connector: HttpConnector) -> Client<HttpConnector, Full<Bytes>> {
    Client::builder(TokioExecutor::new())
        .pool_max_idle_per_host(0)
        .build(connector)
}

#[cfg(test)]
pub(crate) mod stub {
    //! A companion stand-in on loopback: it answers each request with the next canned reply and
    //! records what it was sent.

    use std::{
        net::SocketAddr,
        sync::{Arc, Mutex},
    };

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    /// One request as the stub read it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Seen {
        pub(crate) line: String,
        pub(crate) body: String,
    }

    pub(crate) struct Stub {
        pub(crate) address: SocketAddr,
        pub(crate) seen: Arc<Mutex<Vec<Seen>>>,
    }

    /// Serves `replies` in order, as `(status line, JSON body)`, one per connection.
    pub(crate) async fn serve(replies: Vec<(&'static str, String)>) -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        tokio::spawn(async move {
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = read_request(&mut stream).await;
                recorded.lock().unwrap().push(request);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
            }
        });
        Stub { address, seen }
    }

    async fn read_request(stream: &mut tokio::net::TcpStream) -> Seen {
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let read = stream.read(&mut chunk).await.unwrap();
            bytes.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if body.len() >= length || read == 0 {
                    return Seen {
                        line: head.lines().next().unwrap_or_default().to_owned(),
                        body: body.to_owned(),
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use shared::AdminAction;

    use super::*;

    #[tokio::test]
    async fn test_challenge_posts_the_action_and_reads_the_answer() {
        let nonce = "0f".repeat(32);
        let answer = json!({"nonce": nonce, "action": {"action": "unlock"},
            "issued_at": 1_764_800_000, "expires_at": 1_764_800_060, "message": "text\n"});
        let stub = stub::serve(vec![("200 OK", answer.to_string())]).await;
        let companion = Companion::new(stub.address);
        let challenge = companion
            .admin_challenge(&AdminChallengeRequest {
                action: AdminAction::Unlock,
            })
            .await
            .unwrap();
        assert_eq!(challenge.message, "text\n");
        let seen = stub.seen.lock().unwrap()[0].clone();
        assert_eq!(seen.line, "POST /v1/admin/challenge HTTP/1.1");
        assert_eq!(seen.body, r#"{"action":{"action":"unlock"}}"#);
    }

    #[tokio::test]
    async fn test_refusal_comes_back_typed() {
        let body = json!({"error": {"code": "admin_only"}}).to_string();
        let stub = stub::serve(vec![("403 Forbidden", body)]).await;
        let result = Companion::new(stub.address).audit_log(Some(5)).await;
        assert!(matches!(
            result,
            Err(CompanionError::Refused(ApiError::AdminOnly))
        ));
        assert_eq!(
            stub.seen.lock().unwrap()[0].line,
            "GET /v1/admin/audit?newer=true&limit=5 HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn test_answer_that_is_not_json_is_malformed() {
        let stub = stub::serve(vec![("502 Bad Gateway", "oops".to_owned())]).await;
        let result = Companion::new(stub.address).audit_log(None).await;
        assert!(matches!(result, Err(CompanionError::Malformed(_))));
    }

    #[tokio::test]
    async fn test_a_call_the_companion_does_not_have_is_not_offered() {
        let stub = stub::serve(vec![("404 Not Found", String::new())]).await;
        let announcement = DirectAnnouncement {
            addresses: Vec::new(),
            port: shared::tunnel::Slot::FIRST.direct_port(),
        };
        let result = Companion::new(stub.address)
            .announce_direct(&announcement)
            .await;
        assert!(matches!(result, Err(CompanionError::NotOffered)));
        assert_eq!(stub.seen.lock().unwrap()[0].line, "PUT /v1/direct HTTP/1.1");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_a_call_that_cannot_be_kept_inside_fails_and_sends_nothing() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let body = json!({"error": {"code": "admin_only"}}).to_string();
        let stub = stub::serve(vec![("403 Forbidden", body)]).await;
        let open = Arc::new(AtomicBool::new(false));
        let kept = Arc::clone(&open);
        let companion = Companion::new(stub.address).within(move |_| {
            kept.load(Ordering::Relaxed)
                .then_some(())
                .ok_or_else(|| io::ErrorKind::NotConnected.into())
        });

        let refused = companion.audit_log(Some(5)).await;
        assert!(matches!(refused, Err(CompanionError::Unreachable(_))));
        assert!(stub.seen.lock().unwrap().is_empty(), "nothing was sent");

        open.store(true, Ordering::Relaxed);
        let answered = companion.audit_log(Some(5)).await;
        assert!(matches!(
            answered,
            Err(CompanionError::Refused(ApiError::AdminOnly))
        ));
        assert_eq!(
            stub.seen.lock().unwrap()[0].line,
            "GET /v1/admin/audit?newer=true&limit=5 HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn test_closed_port_is_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let result = Companion::new(address).audit_log(None).await;
        assert!(matches!(result, Err(CompanionError::Unreachable(_))));
    }
}
