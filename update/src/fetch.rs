//! HTTPS requests for the updater. GitHub sends a release file through two redirects, the last to
//! a signed URL on another host that expires, so every redirect is followed and none is kept.
//! A fetch goes straight out first; when that fails before an answer, it goes through the exit.

use std::{fs::File, io::Write as _, path::Path, time::Duration};

use http_body_util::{BodyExt, Empty};
use hyper::{
    Method, Request, StatusCode,
    body::Bytes,
    header::{ACCEPT, CONTENT_LENGTH, HOST, LOCATION, USER_AGENT},
};
use hyper_util::rt::TokioIo;
use tokio::time::timeout;
use tracing::{debug, info};
use transport::{Client, Route, WebRoots};

use crate::{release::Digest, verify::Checksum};

/// The most redirects one fetch follows.
const MAX_REDIRECTS: usize = 5;
/// How long the answer may stay silent, headers or body.
const IDLE: Duration = Duration::from_secs(30);
/// How long one whole fetch may take.
const WHOLE: Duration = Duration::from_secs(30 * 60);
/// The largest `SHA256SUMS` or signature read.
pub const SMALL_LIMIT: u64 = 64 * 1024;
/// The largest installer downloaded.
pub const FILE_LIMIT: u64 = 512 * 1024 * 1024;

/// Why a fetch failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FetchError {
    #[error("{0} is not an https:// address")]
    Url(String),
    #[error("cannot reach {host}: {reason}")]
    Unreachable { host: String, reason: String },
    #[error("{url} answered {status}")]
    Status { url: String, status: u16 },
    #[error("more than {MAX_REDIRECTS} redirects")]
    Redirects,
    #[error("the answer is larger than {0} bytes")]
    TooLarge(u64),
    #[error("the download stopped: {0}")]
    Broken(String),
    #[error("{0} does not match its checksum")]
    Checksum(String),
    #[error("the download was cancelled")]
    Cancelled,
}

impl FetchError {
    /// Whether the same fetch might work another way: no answer came at all.
    fn unanswered(&self) -> bool {
        matches!(self, Self::Unreachable { .. })
    }
}

/// Fetches over HTTPS, trusting `roots`, through `client` for the exit.
#[derive(Debug, Clone)]
pub struct Fetcher {
    client: Client,
    roots: WebRoots,
    agent: String,
    routes: &'static [Route],
}

/// Told the bytes a download has and how many there will be, when the server says; false stops
/// the download.
pub type Watch<'a> = &'a (dyn Fn(u64, Option<u64>) -> bool + Send + Sync);

/// Where a fetch puts the body.
trait Sink {
    /// The body is about to come, `total` bytes long when the server says so.
    fn expect(&mut self, _total: Option<u64>) {}

    async fn take(&mut self, bytes: &[u8]) -> Result<(), FetchError>;
}

/// Keeps only how long the body is.
struct Length(Option<u64>);

impl Sink for Length {
    fn expect(&mut self, total: Option<u64>) {
        self.0 = total;
    }

    async fn take(&mut self, _bytes: &[u8]) -> Result<(), FetchError> {
        Ok(())
    }
}

struct Memory(Vec<u8>);

impl Sink for Memory {
    async fn take(&mut self, bytes: &[u8]) -> Result<(), FetchError> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

struct Download<'a> {
    file: File,
    checksum: Checksum,
    taken: u64,
    total: Option<u64>,
    watch: Watch<'a>,
}

impl Sink for Download<'_> {
    fn expect(&mut self, total: Option<u64>) {
        self.total = total;
    }

    async fn take(&mut self, bytes: &[u8]) -> Result<(), FetchError> {
        self.checksum.update(bytes);
        self.file.write_all(bytes).map_err(writing)?;
        self.taken += bytes.len() as u64;
        if (self.watch)(self.taken, self.total) {
            Ok(())
        } else {
            Err(FetchError::Cancelled)
        }
    }
}

impl Download<'_> {
    /// Flushes the file to disk off the runtime's threads.
    async fn finish(&self) -> Result<(), FetchError> {
        let file = self.file.try_clone().map_err(writing)?;
        tokio::task::spawn_blocking(move || file.sync_all())
            .await
            .map_err(|error| FetchError::Broken(error.to_string()))?
            .map_err(writing)
    }
}

fn writing(error: std::io::Error) -> FetchError {
    FetchError::Broken(format!("writing the file: {error}"))
}

impl Fetcher {
    /// `agent` is the `User-Agent` sent, the program and its version.
    pub fn new(client: Client, roots: WebRoots, agent: impl Into<String>) -> Self {
        Self {
            client,
            roots,
            agent: agent.into(),
            routes: &[Route::Direct, Route::Exit],
        }
    }

    /// As [`Fetcher::new`], for a `client` that never has an exit.
    pub fn direct(client: Client, roots: WebRoots, agent: impl Into<String>) -> Self {
        Self {
            routes: &[Route::Direct],
            ..Self::new(client, roots, agent)
        }
    }

    /// How many bytes `url` holds, when the server says so.
    ///
    /// # Errors
    /// [`FetchError`].
    pub async fn length(&self, url: &str) -> Result<Option<u64>, FetchError> {
        let mut last = None;
        for &route in self.routes {
            let mut length = Length(None);
            match self.fetch(route, Method::HEAD, url, 0, &mut length).await {
                Ok(()) => return Ok(length.0),
                Err(error) if error.unanswered() => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| FetchError::Url(url.to_owned())))
    }

    /// The body at `url`, at most `limit` bytes.
    ///
    /// # Errors
    /// [`FetchError`].
    pub async fn bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>, FetchError> {
        let mut last = None;
        for &route in self.routes {
            let mut memory = Memory(Vec::new());
            match self
                .fetch(route, Method::GET, url, limit, &mut memory)
                .await
            {
                Ok(()) => return Ok(memory.0),
                Err(error) if error.unanswered() => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| FetchError::Url(url.to_owned())))
    }

    /// Downloads `url` into `path` and checks it against `expected`; a file that does not
    /// match is removed.
    ///
    /// # Errors
    /// [`FetchError`], [`FetchError::Checksum`] for a mismatch.
    pub async fn file(&self, url: &str, path: &Path, expected: &Digest) -> Result<(), FetchError> {
        self.file_watched(url, path, expected, &|_, _| true).await
    }

    /// As [`file`](Self::file), told to `watch` as it comes.
    ///
    /// # Errors
    /// [`FetchError`], [`FetchError::Cancelled`] once `watch` answers false.
    pub async fn file_watched(
        &self,
        url: &str,
        path: &Path,
        expected: &Digest,
        watch: Watch<'_>,
    ) -> Result<(), FetchError> {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let mut last = None;
        for &route in self.routes {
            let file = File::create(path)
                .map_err(|error| FetchError::Broken(format!("creating the file: {error}")))?;
            let mut download = Download {
                file,
                checksum: Checksum::default(),
                taken: 0,
                total: None,
                watch,
            };
            let fetched = self
                .fetch(route, Method::GET, url, FILE_LIMIT, &mut download)
                .await;
            let fetched = match fetched {
                Ok(()) => download.finish().await,
                Err(error) => Err(error),
            };
            match fetched {
                Ok(()) if download.checksum.matches(expected) => {
                    info!(file = %name, route = ?route, "downloaded and checked");
                    return Ok(());
                }
                Ok(()) => {
                    remove(path);
                    return Err(FetchError::Checksum(name));
                }
                Err(error) if error.unanswered() => {
                    remove(path);
                    last = Some(error);
                }
                Err(error) => {
                    remove(path);
                    return Err(error);
                }
            }
        }
        Err(last.unwrap_or_else(|| FetchError::Url(url.to_owned())))
    }

    async fn fetch(
        &self,
        route: Route,
        method: Method,
        url: &str,
        limit: u64,
        sink: &mut impl Sink,
    ) -> Result<(), FetchError> {
        timeout(WHOLE, self.follow(route, method, url, limit, sink))
            .await
            .unwrap_or_else(|_| Err(FetchError::Broken("it took too long".to_owned())))
    }

    async fn follow(
        &self,
        route: Route,
        method: Method,
        url: &str,
        limit: u64,
        sink: &mut impl Sink,
    ) -> Result<(), FetchError> {
        let mut url = Url::parse(url)?;
        for _ in 0..=MAX_REDIRECTS {
            match self.ask(route, &method, &url, limit, sink).await? {
                None => return Ok(()),
                Some(location) => {
                    debug!(from = %url.host, "redirected");
                    url = url.join(&location)?;
                }
            }
        }
        Err(FetchError::Redirects)
    }

    /// One request: `None` once the body is in `sink`, or where a redirect points.
    async fn ask(
        &self,
        route: Route,
        method: &Method,
        url: &Url,
        limit: u64,
        sink: &mut impl Sink,
    ) -> Result<Option<String>, FetchError> {
        let unreachable = |reason: String| FetchError::Unreachable {
            host: url.host.clone(),
            reason,
        };
        let stream = self
            .client
            .connect_web(route, &url.host, url.port, &self.roots)
            .await
            .map_err(|error| unreachable(error_chain(&error)))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|error| unreachable(error.to_string()))?;
        tokio::spawn(connection);
        let request = Request::builder()
            .method(method)
            .uri(url.path.as_str())
            .header(HOST, url.authority())
            .header(USER_AGENT, &self.agent)
            .header(ACCEPT, "*/*")
            .body(Empty::<Bytes>::new())
            .map_err(|_| FetchError::Url(url.to_string()))?;
        let response = timeout(IDLE, sender.send_request(request))
            .await
            .map_err(|_| unreachable("no answer".to_owned()))?
            .map_err(|error| unreachable(error.to_string()))?;
        let status = response.status();
        if status.is_redirection() && status != StatusCode::NOT_MODIFIED {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| FetchError::Broken("a redirect with no location".to_owned()))?;
            return Ok(Some(location.to_owned()));
        }
        if status != StatusCode::OK {
            return Err(FetchError::Status {
                url: url.to_string(),
                status: status.as_u16(),
            });
        }
        let total = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()?.parse().ok());
        sink.expect(total);
        let mut body = response.into_body();
        let mut taken = 0u64;
        loop {
            let frame = timeout(IDLE, body.frame())
                .await
                .map_err(|_| FetchError::Broken("the answer went silent".to_owned()))?;
            let Some(frame) = frame else {
                return Ok(None);
            };
            let frame = frame.map_err(|error| FetchError::Broken(error.to_string()))?;
            if let Ok(data) = frame.into_data() {
                taken += data.len() as u64;
                if taken > limit {
                    return Err(FetchError::TooLarge(limit));
                }
                sink.take(&data).await?;
            }
        }
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// An `https://` address, split for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Url {
    host: String,
    port: u16,
    /// The path and query, from the first `/`.
    path: String,
}

impl Url {
    fn parse(text: &str) -> Result<Self, FetchError> {
        let bad = || FetchError::Url(text.to_owned());
        let rest = text.strip_prefix("https://").ok_or_else(bad)?;
        let (authority, path) = match rest.find(['/', '?']) {
            Some(at) => rest.split_at(at),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().map_err(|_| bad())?),
            None => (authority, 443),
        };
        if host.is_empty() || authority.contains('@') {
            return Err(bad());
        }
        let path = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        Ok(Self {
            host: host.to_owned(),
            port,
            path,
        })
    }

    /// Where a `Location` points from here: an absolute address, or a path on this host.
    fn join(&self, location: &str) -> Result<Self, FetchError> {
        if location.starts_with('/') && !location.starts_with("//") {
            return Ok(Self {
                path: location.to_owned(),
                ..self.clone()
            });
        }
        Self::parse(location)
    }

    fn authority(&self) -> String {
        if self.port == 443 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

impl std::fmt::Display for Url {
    /// The address without its query, which may hold a signed token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.path.split('?').next().unwrap_or_default();
        write!(f, "https://{}{path}", self.authority())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_watched_download_counts_its_bytes_and_stops_when_told() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("groupn-watched-{}", std::process::id()));
        let seen = std::sync::Mutex::new(Vec::new());
        let watch = |taken, total| {
            seen.lock().unwrap().push((taken, total));
            taken < 5
        };
        let mut download = Download {
            file: File::create(&path).unwrap(),
            checksum: Checksum::default(),
            taken: 0,
            total: None,
            watch: &watch,
        };
        download.expect(Some(8));
        assert_eq!(runtime.block_on(download.take(b"abc")), Ok(()));
        let stopped = runtime.block_on(download.take(b"def"));
        assert_eq!(stopped, Err(FetchError::Cancelled));
        assert_eq!(*seen.lock().unwrap(), [(3, Some(8)), (6, Some(8))]);
        drop(download);
        remove(&path);
    }

    #[test]
    fn test_url_splits_host_port_and_path() {
        let url =
            Url::parse("https://github.com/Meh7an/GrouPN/releases/latest/download/SHA256SUMS")
                .unwrap();
        assert_eq!(url.host, "github.com");
        assert_eq!(url.port, 443);
        assert_eq!(
            url.path,
            "/Meh7an/GrouPN/releases/latest/download/SHA256SUMS"
        );

        let lab = Url::parse("https://10.211.55.2:8443").unwrap();
        assert_eq!(
            (lab.host.as_str(), lab.port, lab.path.as_str()),
            ("10.211.55.2", 8443, "/")
        );
        assert_eq!(lab.authority(), "10.211.55.2:8443");
    }

    #[test]
    fn test_url_refuses_other_schemes_and_userinfo() {
        for text in [
            "http://github.com/x",
            "github.com/x",
            "https://user@github.com/x",
            "https://:443/x",
            "https://host:port/x",
        ] {
            assert!(Url::parse(text).is_err(), "{text:?} was taken");
        }
    }

    #[test]
    fn test_redirects_follow_absolute_and_host_relative_locations() {
        let from = Url::parse("https://github.com/a/releases/latest/download/SHA256SUMS").unwrap();
        let path = from.join("/a/releases/download/v0.2.0/SHA256SUMS").unwrap();
        assert_eq!(path.host, "github.com");
        assert_eq!(path.path, "/a/releases/download/v0.2.0/SHA256SUMS");
        let other = from
            .join("https://release-assets.githubusercontent.com/x/1?sig=secret")
            .unwrap();
        assert_eq!(other.host, "release-assets.githubusercontent.com");
        assert_eq!(other.path, "/x/1?sig=secret");
        assert_eq!(
            other.to_string(),
            "https://release-assets.githubusercontent.com/x/1"
        );
        assert!(from.join("http://example.com/x").is_err());
        assert!(from.join("//example.com/x").is_err());
    }
}
