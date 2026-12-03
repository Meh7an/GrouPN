//! DNS over HTTPS through the exit (RFC 8484), as the method's profiles do: HTTP/1.1 POSTs to
//! 1.1.1.1 on connections kept open. A busy connection answers one query at a time, so up to
//! [`MAX_CONNECTIONS`] are used at once.

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::Mutex,
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::Semaphore,
    time::timeout,
};

use crate::{exit::Exit, lock};

/// The method's resolver, and the name its certificate carries.
pub const DOH_SERVER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443);
pub const DOH_NAME: &str = "1.1.1.1";

const MAX_CONNECTIONS: usize = 4;
/// How long one query may take, a new connection included.
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 8 * 1024;
const MAX_REPLY: usize = 65_535;

/// The connections to the resolver.
pub struct Doh<E: Exit> {
    exit: E,
    idle: Mutex<Vec<BufReader<E::Tls>>>,
    slots: Semaphore,
}

impl<E: Exit> std::fmt::Debug for Doh<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Doh").finish_non_exhaustive()
    }
}

impl<E: Exit> Doh<E> {
    pub fn new(exit: E) -> Self {
        Self {
            exit,
            idle: Mutex::new(Vec::new()),
            slots: Semaphore::new(MAX_CONNECTIONS),
        }
    }

    /// Sends a query and returns the reply as it is.
    ///
    /// # Errors
    ///
    /// When the exit or the resolver fails, or on a timeout.
    pub async fn query(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        timeout(QUERY_TIMEOUT, self.exchange(query))
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }

    /// Drops the idle connections, which end with their exit.
    pub fn forget(&self) {
        lock(&self.idle).clear();
    }

    async fn exchange(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        let _slot = self.slots.acquire().await.map_err(io::Error::other)?;
        let kept = lock(&self.idle).pop();
        if let Some(mut connection) = kept {
            // The resolver may have closed it since; a new one is tried then.
            if let Ok(reply) = post(&mut connection, query).await {
                return Ok(self.keep(connection, reply));
            }
        }
        let tls = self.exit.connect_tls(DOH_SERVER, DOH_NAME).await?;
        let mut connection = BufReader::new(tls);
        let reply = post(&mut connection, query).await?;
        Ok(self.keep(connection, reply))
    }

    fn keep(&self, connection: BufReader<E::Tls>, reply: Reply) -> Vec<u8> {
        if reply.keep_open {
            lock(&self.idle).push(connection);
        }
        reply.body
    }
}

#[derive(Debug)]
struct Reply {
    body: Vec<u8>,
    keep_open: bool,
}

async fn post<S>(connection: &mut BufReader<S>, query: &[u8]) -> io::Result<Reply>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut request = format!(
        "POST /dns-query HTTP/1.1\r\nHost: {DOH_NAME}\r\nAccept: application/dns-message\r\n\
         Content-Type: application/dns-message\r\nContent-Length: {}\r\n\r\n",
        query.len()
    )
    .into_bytes();
    request.extend_from_slice(query);
    connection.write_all(&request).await?;
    connection.flush().await?;
    read_reply(connection).await
}

async fn read_reply(connection: &mut (impl AsyncRead + Unpin)) -> io::Result<Reply> {
    let head = read_head(connection).await?;
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let mut parts = status.split(' ');
    if parts.next() != Some("HTTP/1.1") || parts.next() != Some("200") {
        return Err(invalid(format!("the resolver answered {status:?}")));
    }
    let (mut len, mut chunked, mut keep_open) = (None, false, true);
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            len = value.parse::<usize>().ok();
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        } else if name.eq_ignore_ascii_case("connection") {
            keep_open = !value.eq_ignore_ascii_case("close");
        }
    }
    let body = match (chunked, len) {
        (true, _) => read_chunked(connection).await?,
        (false, Some(len)) if len <= MAX_REPLY => read_exactly(connection, len).await?,
        _ => return Err(invalid("the resolver's reply has no usable length")),
    };
    Ok(Reply { body, keep_open })
}

/// The status line and headers, without the blank line that ends them.
async fn read_head(connection: &mut (impl AsyncRead + Unpin)) -> io::Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() == MAX_HEAD {
            return Err(invalid("the resolver's headers are too long"));
        }
        head.push(connection.read_u8().await?);
    }
    head.truncate(head.len() - 4);
    String::from_utf8(head).map_err(|_| invalid("the resolver's headers are not text"))
}

async fn read_chunked(connection: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line = read_line(connection).await?;
        let size = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size, 16).map_err(invalid)?;
        if size == 0 {
            while !read_line(connection).await?.is_empty() {}
            return Ok(body);
        }
        if size > MAX_REPLY - body.len() {
            return Err(invalid("the resolver's reply is too long"));
        }
        body.extend(read_exactly(connection, size).await?);
        if !read_line(connection).await?.is_empty() {
            return Err(invalid("a chunk is longer than it says"));
        }
    }
}

async fn read_line(connection: &mut (impl AsyncRead + Unpin)) -> io::Result<String> {
    let mut line = Vec::new();
    while !line.ends_with(b"\r\n") {
        if line.len() == MAX_HEAD {
            return Err(invalid("the resolver's line is too long"));
        }
        line.push(connection.read_u8().await?);
    }
    line.truncate(line.len() - 2);
    String::from_utf8(line).map_err(invalid)
}

async fn read_exactly(
    connection: &mut (impl AsyncRead + Unpin),
    len: usize,
) -> io::Result<Vec<u8>> {
    let mut body = vec![0; len];
    connection.read_exact(&mut body).await?;
    Ok(body)
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(text: &[u8]) -> io::Result<Reply> {
        read_reply(&mut BufReader::new(text)).await
    }

    #[tokio::test]
    async fn test_read_reply_takes_a_length_and_keeps_the_connection() {
        let reply = read(b"HTTP/1.1 200 OK\r\ncontent-LENGTH: 3\r\n\r\nabcrest")
            .await
            .unwrap();

        assert_eq!(reply.body, b"abc");
        assert!(reply.keep_open);
    }

    #[tokio::test]
    async fn test_read_reply_takes_chunks_and_close() {
        let reply = read(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
              2\r\nab\r\n1;x=y\r\nc\r\n0\r\n\r\n",
        )
        .await
        .unwrap();

        assert_eq!(reply.body, b"abc");
        assert!(!reply.keep_open);
    }

    #[tokio::test]
    async fn test_read_reply_refuses_errors_and_bad_lengths() {
        for text in [
            &b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n"[..],
            b"HTTP/1.1 200 OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 65536\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nabc",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"junk",
        ] {
            assert!(read(text).await.is_err(), "{text:?}");
        }
    }
}
