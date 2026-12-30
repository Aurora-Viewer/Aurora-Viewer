//! Minimal blocking HTTP/1.1 client for internet radio.
//!
//! A dedicated client is used instead of a general-purpose one because
//! SHOUTcast v1 servers answer with a non-HTTP status line (`ICY 200 OK`),
//! which strict HTTP parsers reject. Supports http/https, redirects and
//! chunked transfer encoding; every blocking read honours a stop flag.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use url::{Host, Url};

use crate::tls::{self, CertificateIssue, IssueSlot};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Socket read timeout; bounds how long a stop request can take to be seen.
const READ_POLL: Duration = Duration::from_millis(250);
/// No audio bytes for this long means the stream is dead.
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 5;
const MAX_HEADER_BYTES: usize = 32 * 1024;
const USER_AGENT: &str = aurora_version::user_agent();

#[derive(Debug, thiserror::Error)]
pub(crate) enum HttpError {
    #[error("invalid stream URL: {0}")]
    Url(String),
    #[error("unsupported URL scheme `{0}`")]
    Scheme(String),
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("malformed HTTP response")]
    Malformed,
    #[error("HTTP status {0}")]
    Status(u16),
    #[error("too many redirects")]
    Redirects,
    #[error("radio playlist links must stay on the same HTTP(S) origin")]
    PlaylistOrigin,
    #[error("stopped")]
    Stopped,
}

/// Body + interesting headers of a successful response.
pub(crate) struct HttpResponse {
    pub url: Url,
    pub content_type: Option<String>,
    pub metaint: Option<usize>,
    pub body: Box<dyn Read + Send + Sync>,
    /// The certificate failure of an `https` station played anyway
    /// (`tls.rs`); `None` over plain HTTP and for a valid certificate.
    pub certificate: Option<CertificateIssue>,
}

/// Parsed status line + headers.
#[derive(Debug, PartialEq)]
pub(crate) struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Parses `HTTP/1.x 200 OK` or `ICY 200 OK`.
pub(crate) fn parse_status_line(line: &str) -> Option<u16> {
    let mut parts = line.split_whitespace();
    let proto = parts.next()?;
    if !(proto.starts_with("HTTP/") || proto == "ICY") {
        return None;
    }
    let code = parts.next()?;
    if code.len() != 3 {
        return None;
    }
    code.parse().ok()
}

/// Parses response header lines (status line first, without the blank line).
pub(crate) fn parse_head(lines: &[String]) -> Option<Head> {
    let (first, rest) = lines.split_first()?;
    let status = parse_status_line(first)?;
    let headers = rest
        .iter()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect();
    Some(Head { status, headers })
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

/// Retries socket read timeouts while checking the stop flag, and fails if
/// the stream stalls.
struct StopAware<R> {
    inner: R,
    stop: Arc<AtomicBool>,
    last_data: Instant,
}

impl<R: Read> Read for StopAware<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(io::Error::other("stopped"));
            }
            match self.inner.read(buf) {
                Ok(n) => {
                    self.last_data = Instant::now();
                    return Ok(n);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                    ) =>
                {
                    if self.last_data.elapsed() > STALL_TIMEOUT {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "stream stalled"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// Decoder for `Transfer-Encoding: chunked`.
pub(crate) struct ChunkedReader<R> {
    inner: R,
    remaining: usize,
    done: bool,
}

impl<R: BufRead> ChunkedReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            remaining: 0,
            done: false,
        }
    }

    fn read_line(&mut self) -> io::Result<String> {
        let mut line = Vec::new();
        let n = (&mut self.inner).take(4096).read_until(b'\n', &mut line)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(String::from_utf8_lossy(&line).trim().to_string())
    }
}

impl<R: BufRead> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut line = self.read_line()?;
            if line.is_empty() {
                // CRLF terminating the previous chunk.
                line = self.read_line()?;
            }
            let size_str = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size_str, 16).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
            if size == 0 {
                self.done = true;
                return Ok(0);
            }
            self.remaining = size;
        }
        let n = buf.len().min(self.remaining);
        let got = self.inner.read(&mut buf[..n])?;
        if got == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.remaining -= got;
        Ok(got)
    }
}

/// Finishes the TLS handshake before anything is sent. The socket's read
/// timeout is [`READ_POLL`], there for the stop request: a server that takes
/// longer than that to answer the handshake is waited for, up to
/// [`CONNECT_TIMEOUT`], instead of failing on the first poll (#3152).
fn handshake(conn: &mut rustls::ClientConnection, tcp: &mut TcpStream, stop: &AtomicBool) -> Result<(), HttpError> {
    let started = Instant::now();
    while conn.is_handshaking() {
        if stop.load(Ordering::Relaxed) {
            return Err(HttpError::Stopped);
        }
        if started.elapsed() > CONNECT_TIMEOUT {
            return Err(HttpError::Connect("the secure connection was not set up in time".into()));
        }
        match conn.complete_io(tcp) {
            Ok(_) => {}
            // one poll without an answer: Windows reports TimedOut, Unix WouldBlock
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) => {}
            // a rustls error stays the cause, for `StreamError::Tls`
            Err(e) => return Err(HttpError::Io(e)),
        }
    }
    Ok(())
}

/// The connection, and for `https` the slot its certificate check fills.
fn connect(url: &Url, stop: &AtomicBool) -> Result<(Conn, Option<IssueSlot>), HttpError> {
    let https = match url.scheme() {
        "http" | "icy" => false,
        "https" => true,
        other => return Err(HttpError::Scheme(other.to_string())),
    };
    let port = url.port_or_known_default().unwrap_or(if https { 443 } else { 80 });
    let host = match url.host() {
        Some(Host::Domain(d)) => d.to_owned(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => return Err(HttpError::Url("missing host".into())),
    };
    // Direct, or through the proxy of Preferences › Network, which resolves
    // the name (aurora_proxy::connect). TLS below stays end to end.
    let mut tcp = aurora_proxy::connect::tcp_connect(&host, port, CONNECT_TIMEOUT).map_err(|e| HttpError::Connect(e.to_string()))?;
    tcp.set_read_timeout(Some(READ_POLL))?;
    tcp.set_write_timeout(Some(CONNECT_TIMEOUT))?;
    let _ = tcp.set_nodelay(true);
    if !https {
        return Ok((Conn::Plain(tcp), None));
    }
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| HttpError::Tls(e.to_string()))?;
    let (config, issue) = tls::client_config().map_err(HttpError::Tls)?;
    let mut conn = rustls::ClientConnection::new(config, name).map_err(|e| HttpError::Tls(e.to_string()))?;
    match handshake(&mut conn, &mut tcp, stop) {
        Ok(()) => Ok((Conn::Tls(Box::new(rustls::StreamOwned::new(conn, tcp))), Some(issue))),
        // A SHOUTcast or Icecast server that speaks no TLS on the port its
        // `https` address names drops the ClientHello it cannot read; other
        // viewers play such a station, so it is tried again as plain HTTP.
        Err(HttpError::Io(e)) if closed_by_station(&e) => {
            log::info!("music stream: {host}:{port} closed the TLS handshake ({e}); trying it as plain HTTP");
            plain(&tcp_host(url)?, port)
        }
        Err(e) => Err(e),
    }
}

/// The station closed or reset the connection during the handshake (an
/// alert would show a TLS server, which plain HTTP would not help).
fn closed_by_station(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
    )
}

fn tcp_host(url: &Url) -> Result<String, HttpError> {
    match url.host() {
        Some(Host::Domain(d)) => Ok(d.to_owned()),
        Some(Host::Ipv4(ip)) => Ok(ip.to_string()),
        Some(Host::Ipv6(ip)) => Ok(ip.to_string()),
        None => Err(HttpError::Url("missing host".into())),
    }
}

/// A new plain connection to the station's host and port.
fn plain(host: &str, port: u16) -> Result<(Conn, Option<IssueSlot>), HttpError> {
    let tcp = aurora_proxy::connect::tcp_connect(host, port, CONNECT_TIMEOUT).map_err(|e| HttpError::Connect(e.to_string()))?;
    tcp.set_read_timeout(Some(READ_POLL))?;
    tcp.set_write_timeout(Some(CONNECT_TIMEOUT))?;
    let _ = tcp.set_nodelay(true);
    Ok((Conn::Plain(tcp), None))
}

fn request_target(url: &Url) -> String {
    let mut t = url.path().to_string();
    if t.is_empty() {
        t.push('/');
    }
    if let Some(q) = url.query() {
        t.push('?');
        t.push_str(q);
    }
    t
}

fn host_header(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    }
}

/// Reads the status line and headers, at most [`MAX_HEADER_BYTES`] in all:
/// each line read stops at what is left of that budget, so a line that
/// never ends is refused instead of being kept whole in memory.
fn read_head<R: BufRead>(r: &mut R) -> Result<Head, HttpError> {
    let mut lines = Vec::new();
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        // one byte over the budget tells a full budget from a longer line
        let left = (MAX_HEADER_BYTES - total) as u64 + 1;
        let n = (&mut *r).take(left).read_until(b'\n', &mut line)?;
        if n == 0 {
            return Err(HttpError::Malformed);
        }
        total += n;
        if total > MAX_HEADER_BYTES {
            return Err(HttpError::Malformed);
        }
        let text = String::from_utf8_lossy(&line).trim_end().to_string();
        if text.is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(text);
    }
    parse_head(&lines).ok_or(HttpError::Malformed)
}

/// Opens `url` for streaming, following redirects. Sends `Icy-MetaData: 1`.
pub(crate) fn open(url: &str, stop: &Arc<AtomicBool>) -> Result<HttpResponse, HttpError> {
    open_with_origin(url, stop, None)
}

/// Discovered playlist links cannot acquire access to another site, including
/// through a redirect. Ordinary stream redirects retain their existing policy.
pub(crate) fn open_with_origin(url: &str, stop: &Arc<AtomicBool>, origin: Option<&Url>) -> Result<HttpResponse, HttpError> {
    let mut url = Url::parse(url.trim()).map_err(|e| HttpError::Url(e.to_string()))?;
    // A redirect given by a station whose certificate failed leads where
    // that server chose: its issue follows the chain.
    let mut certificate = None;
    for _ in 0..=MAX_REDIRECTS {
        if stop.load(Ordering::Relaxed) {
            return Err(HttpError::Stopped);
        }
        if origin.is_some_and(|base| {
            !matches!(url.scheme(), "http" | "https")
                || url.origin() != base.origin()
                || !url.username().is_empty()
                || url.password().is_some()
        }) {
            return Err(HttpError::PlaylistOrigin);
        }
        let (mut conn, issue) = connect(&url, stop)?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nIcy-MetaData: 1\r\nConnection: close\r\n\r\n",
            request_target(&url),
            host_header(&url),
            USER_AGENT
        );
        conn.write_all(req.as_bytes())?;
        conn.flush()?;
        let mut reader = BufReader::with_capacity(
            16 * 1024,
            StopAware {
                inner: conn,
                stop: stop.clone(),
                last_data: Instant::now(),
            },
        );
        let head = read_head(&mut reader)?;
        // the handshake is over once a reply came back
        certificate = issue.and_then(|slot| *slot.lock()).or(certificate);
        match head.status {
            200..=299 => {
                let content_type = head
                    .header("content-type")
                    .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
                let metaint = head.header("icy-metaint").and_then(|v| v.parse::<usize>().ok()).filter(|&n| n > 0);
                let chunked = head
                    .header("transfer-encoding")
                    .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
                let body: Box<dyn Read + Send + Sync> = if chunked {
                    Box::new(ChunkedReader::new(reader))
                } else {
                    Box::new(reader)
                };
                return Ok(HttpResponse {
                    url,
                    content_type,
                    metaint,
                    body,
                    certificate,
                });
            }
            301 | 302 | 303 | 307 | 308 => {
                let loc = head.header("location").ok_or(HttpError::Malformed)?;
                url = url.join(loc).map_err(|e| HttpError::Url(e.to_string()))?;
                log::debug!("stream redirected to {url}");
            }
            other => return Err(HttpError::Status(other)),
        }
    }
    Err(HttpError::Redirects)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A local `https` station with a self-signed certificate: it waits
    /// `delay` before it answers the handshake, then serves five bytes.
    fn self_signed_station(delay: Duration) -> (String, std::thread::JoinHandle<()>) {
        let rcgen::CertifiedKey { cert, signing_key } = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
            )
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/stream", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            sock.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            std::thread::sleep(delay);
            let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), sock);
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && tls.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\n\r\nAUDIO");
            let _ = tls.flush();
            // Windows resets a loopback connection closed right after the
            // reply (#1422): wait for the client to hang up first.
            let mut rest = [0u8; 64];
            while tls.read(&mut rest).is_ok_and(|n| n > 0) {}
        });
        (url, server)
    }

    #[test]
    fn https_plays_a_self_signed_station_and_says_so() {
        let (url, server) = self_signed_station(Duration::ZERO);
        let stop = Arc::new(AtomicBool::new(false));
        let response = open(&url, &stop).expect("a self-signed station plays");
        assert_eq!(response.certificate, Some(CertificateIssue::Untrusted));
        assert_eq!(response.content_type.as_deref(), Some("audio/mpeg"));
        let mut body = [0u8; 5];
        let mut reader = response.body;
        reader.read_exact(&mut body).unwrap();
        assert_eq!(&body, b"AUDIO");
        drop(reader);
        server.join().unwrap();
    }

    /// A station whose `https` address names a port that speaks no TLS (a
    /// SHOUTcast server's): it drops the ClientHello, then plays as plain
    /// HTTP on a second connection.
    #[test]
    fn https_address_of_a_plain_station_plays_as_plain_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            // the TLS attempt: read a little of the ClientHello, hang up
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut hello = [0u8; 16];
            let _ = sock.read(&mut hello);
            drop(sock);
            // the plain attempt: an ICY reply
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && sock.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            assert!(head.starts_with(b"GET / HTTP/1.1"));
            let _ = sock.write_all(b"ICY 200 OK\r\nContent-Type: audio/mpeg\r\n\r\nAUDIO");
            let _ = sock.flush();
            // Windows resets a loopback connection closed right after the
            // reply (#1422): wait for the client to hang up first.
            let mut rest = [0u8; 64];
            while sock.read(&mut rest).is_ok_and(|n| n > 0) {}
        });
        let stop = Arc::new(AtomicBool::new(false));
        let response = open(&url, &stop).expect("the plain station plays");
        assert_eq!(response.certificate, None);
        assert_eq!(response.content_type.as_deref(), Some("audio/mpeg"));
        let mut body = [0u8; 5];
        let mut reader = response.body;
        reader.read_exact(&mut body).unwrap();
        assert_eq!(&body, b"AUDIO");
        drop(reader);
        server.join().unwrap();
    }

    /// A station whose handshake reply takes longer than one read poll still
    /// plays: far servers and loaded ones answer after more than 250 ms
    /// (#3152).
    #[test]
    fn https_waits_for_a_station_slow_to_answer_the_handshake() {
        let (url, server) = self_signed_station(READ_POLL * 3);
        let stop = Arc::new(AtomicBool::new(false));
        let response = open(&url, &stop).expect("a slow handshake is waited for");
        assert_eq!(response.certificate, Some(CertificateIssue::Untrusted));
        let mut body = [0u8; 5];
        let mut reader = response.body;
        reader.read_exact(&mut body).unwrap();
        assert_eq!(&body, b"AUDIO");
        drop(reader);
        server.join().unwrap();
    }

    /// The wait for the handshake stays within reach of a stop request.
    #[test]
    fn a_stop_ends_the_wait_for_a_handshake_that_gets_no_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/stream", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(CONNECT_TIMEOUT)).unwrap();
            // takes the hello and never answers, until the client hangs up
            let mut rest = [0u8; 1024];
            while sock.read(&mut rest).is_ok_and(|n| n > 0) {}
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopper = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(READ_POLL * 2);
                stop.store(true, Ordering::Relaxed);
            })
        };
        let started = Instant::now();
        assert!(matches!(open(&url, &stop), Err(HttpError::Stopped)));
        assert!(started.elapsed() < CONNECT_TIMEOUT / 2, "{:?}", started.elapsed());
        stopper.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn status_lines() {
        assert_eq!(parse_status_line("ICY 200 OK"), Some(200));
        assert_eq!(parse_status_line("HTTP/1.0 200 OK"), Some(200));
        assert_eq!(parse_status_line("HTTP/1.1 302 Found"), Some(302));
        assert_eq!(parse_status_line("HTTP/1.1 404"), Some(404));
        assert_eq!(parse_status_line("FOO 200 OK"), None);
        assert_eq!(parse_status_line("HTTP/1.1 2000 OK"), None);
        assert_eq!(parse_status_line(""), None);
    }

    #[test]
    fn heads() {
        let lines: Vec<String> = [
            "ICY 200 OK",
            "icy-name: Test Radio",
            "Content-Type: audio/mpeg",
            "icy-metaint:16000",
            "garbage line",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let head = parse_head(&lines).unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(head.header("content-type"), Some("audio/mpeg"));
        assert_eq!(head.header("ICY-METAINT"), Some("16000"));
        assert_eq!(head.header("icy-name"), Some("Test Radio"));
        assert_eq!(head.headers.len(), 3);
    }

    #[test]
    fn read_head_from_bytes() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: audio/ogg\r\n\r\nBODY";
        let mut r = BufReader::new(&raw[..]);
        let head = read_head(&mut r).unwrap();
        assert_eq!(head.status, 200);
        let mut body = String::new();
        r.read_to_string(&mut body).unwrap();
        assert_eq!(body, "BODY");
    }

    /// Endless bytes without a line end, counting what was read.
    struct Endless {
        byte: u8,
        read: usize,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(self.byte);
            self.read += buf.len();
            Ok(buf.len())
        }
    }

    #[test]
    fn read_head_stops_a_line_that_never_ends() {
        let mut r = BufReader::with_capacity(1024, Endless { byte: b'a', read: 0 });
        assert!(matches!(read_head(&mut r), Err(HttpError::Malformed)));
        assert!(r.get_ref().read <= MAX_HEADER_BYTES + 1024, "{}", r.get_ref().read);

        // the same once the status line is in
        let mut raw = b"ICY 200 OK\r\nicy-name: ".to_vec();
        raw.extend(std::iter::repeat_n(b'x', MAX_HEADER_BYTES));
        let mut r = BufReader::new(&raw[..]);
        assert!(matches!(read_head(&mut r), Err(HttpError::Malformed)));
    }

    #[test]
    fn read_head_budget_counts_every_line() {
        let line = format!("x-pad: {}\r\n", "y".repeat(100));
        let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
        for _ in 0..MAX_HEADER_BYTES / line.len() + 1 {
            raw.extend(line.as_bytes());
        }
        raw.extend(b"\r\n");
        let mut r = BufReader::new(&raw[..]);
        assert!(matches!(read_head(&mut r), Err(HttpError::Malformed)));

        // a large head under the budget still reads
        let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
        for _ in 0..(MAX_HEADER_BYTES - 64) / line.len() {
            raw.extend(line.as_bytes());
        }
        raw.extend(b"\r\nBODY");
        let mut r = BufReader::new(&raw[..]);
        let head = read_head(&mut r).unwrap();
        assert_eq!(head.status, 200);
        let mut body = String::new();
        r.read_to_string(&mut body).unwrap();
        assert_eq!(body, "BODY");
    }

    #[test]
    fn chunked_decoding() {
        let raw = b"5\r\nhello\r\n7;ext=1\r\n, world\r\n0\r\n\r\n";
        let mut r = ChunkedReader::new(BufReader::new(&raw[..]));
        let mut out = String::new();
        r.read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello, world");

        let bad = b"zz\r\nhello\r\n";
        let mut r = ChunkedReader::new(BufReader::new(&bad[..]));
        let mut out = Vec::new();
        assert!(r.read_to_end(&mut out).is_err());
    }

    #[test]
    fn request_parts() {
        let u = Url::parse("http://radio.example:8000/stream?x=1").unwrap();
        assert_eq!(request_target(&u), "/stream?x=1");
        assert_eq!(host_header(&u), "radio.example:8000");
        let u = Url::parse("https://radio.example").unwrap();
        assert_eq!(request_target(&u), "/");
        assert_eq!(host_header(&u), "radio.example");
    }

    #[test]
    fn rejects_unknown_scheme() {
        let stop = Arc::new(AtomicBool::new(false));
        assert!(matches!(open("ftp://example/x", &stop), Err(HttpError::Scheme(_))));
        assert!(matches!(open("not a url", &stop), Err(HttpError::Url(_))));
    }
}
