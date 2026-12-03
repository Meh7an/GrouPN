use super::{STREAM_LIMIT, Sniff, host_name};

const METHODS: [&[u8]; 9] = [
    b"GET ",
    b"POST ",
    b"HEAD ",
    b"PUT ",
    b"DELETE ",
    b"OPTIONS ",
    b"PATCH ",
    b"CONNECT ",
    b"TRACE ",
];

/// The Host header of an HTTP/1 request.
pub fn host(data: &[u8]) -> Sniff {
    let starts_request = METHODS.iter().any(|method| {
        let len = method.len().min(data.len());
        data[..len] == method[..len]
    });
    if !starts_request {
        return Sniff::None;
    }
    if !METHODS.iter().any(|method| data.starts_with(method)) {
        return Sniff::More;
    }
    let mut lines = data.split(|&byte| byte == b'\n').skip(1).peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none() {
            // Not ended by a newline yet, so it may still grow.
            break;
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            return Sniff::None;
        }
        let Some(colon) = line.iter().position(|&byte| byte == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"host") {
            return host_name(strip_port(line[colon + 1..].trim_ascii()));
        }
    }
    if data.len() >= STREAM_LIMIT {
        Sniff::None
    } else {
        Sniff::More
    }
}

fn strip_port(value: &[u8]) -> &[u8] {
    match value.iter().rposition(|&byte| byte == b':') {
        Some(colon) if value[colon + 1..].iter().all(u8::is_ascii_digit) => &value[..colon],
        _ => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &[u8] =
        b"GET /ip HTTP/1.1\r\nUser-Agent: curl/8.7.1\r\nHOST: ifconfig.me:80\r\n\
        Accept: */*\r\n\r\n";

    #[test]
    fn test_host_full_request_finds_name_without_port() {
        assert_eq!(host(REQUEST), Sniff::Found("ifconfig.me".to_owned()));
    }

    #[test]
    fn test_host_prefixes_ask_for_more_until_host_line_ends() {
        let end = REQUEST.windows(4).position(|w| w == b"\r\nAc").unwrap() + 2;

        for len in 0..end {
            assert_eq!(host(&REQUEST[..len]), Sniff::More, "prefix of {len} bytes");
        }
        assert_eq!(
            host(&REQUEST[..end]),
            Sniff::Found("ifconfig.me".to_owned())
        );
    }

    #[test]
    fn test_host_missing_gives_none() {
        assert_eq!(host(b"GET / HTTP/1.0\r\nAccept: */*\r\n\r\n"), Sniff::None);
        assert_eq!(host(b"HELLO\r\n"), Sniff::None);
    }
}
