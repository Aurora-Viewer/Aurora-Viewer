//! Test support for the loopback HTTP servers of the unit tests.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// How long a finished connection waits for the client to close its side.
const DRAIN: Duration = Duration::from_secs(5);

/// Ends a test server's connection once its reply is written, without
/// losing the reply.
///
/// Dropping the socket at once can reset the connection instead of closing
/// it: Windows sends a reset when unread request bytes are left behind, and
/// Windows 11 26H2 also resets loopback connections closed right after a
/// write (#1422). A reset discards the part of the reply the client has not
/// read yet, and the test fails on a reply it never saw. Here the write side
/// is shut (a clean end of the reply), then the socket is drained until the
/// client closes its side, which it does after reading the whole reply, or
/// for `DRAIN` at most. The wait runs in its own task, so the server goes on
/// to its next connection at once.
pub(crate) fn finish(mut socket: TcpStream) {
    tokio::spawn(async move {
        let _ = socket.shutdown().await;
        let mut sink = [0; 4096];
        let _ = tokio::time::timeout(DRAIN, async { while matches!(socket.read(&mut sink).await, Ok(n) if n > 0) {} }).await;
    });
}

/// What [`keep_alive_server`] counted.
#[derive(Default)]
pub(crate) struct ConnectionCounts {
    /// Connections accepted since the start.
    pub accepted: std::sync::atomic::AtomicUsize,
    /// Connections the client has not closed yet.
    pub open: std::sync::atomic::AtomicUsize,
    /// Requests being answered now.
    pub busy: std::sync::atomic::AtomicUsize,
    /// The most requests answered at once.
    pub busy_peak: std::sync::atomic::AtomicUsize,
}

/// A loopback HTTP/1.1 server that keeps its connections alive, as a
/// simulator does, answers every request `ok` after `hold`, and counts its
/// connections: the tests of the clients' connection pools (#3626). Reads
/// bodyless requests only (GET).
pub(crate) async fn keep_alive_server(hold: Duration) -> (std::net::SocketAddr, std::sync::Arc<ConnectionCounts>) {
    serve_kept_alive(move || tokio::time::sleep(hold)).await
}

/// [`keep_alive_server`] that holds each answer until the test gives it a
/// permit of `gate`: what is under way then depends on no delay.
pub(crate) async fn gated_server(gate: std::sync::Arc<tokio::sync::Semaphore>) -> (std::net::SocketAddr, std::sync::Arc<ConnectionCounts>) {
    serve_kept_alive(move || {
        let gate = gate.clone();
        async move { gate.acquire().await.expect("an open gate").forget() }
    })
    .await
}

/// The server of both, each answer sent once `ready` is.
async fn serve_kept_alive<F>(
    ready: impl Fn() -> F + Clone + Send + Sync + 'static,
) -> (std::net::SocketAddr, std::sync::Arc<ConnectionCounts>)
where
    F: Future<Output = ()> + Send,
{
    use std::sync::atomic::Ordering;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
    let addr = listener.local_addr().expect("local address");
    let counts = std::sync::Arc::new(ConnectionCounts::default());
    let shared = counts.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            shared.accepted.fetch_add(1, Ordering::SeqCst);
            shared.open.fetch_add(1, Ordering::SeqCst);
            let (counts, ready) = (shared.clone(), ready.clone());
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    match socket.read(&mut buf).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                    while let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        request.drain(..end + 4);
                        let now = counts.busy.fetch_add(1, Ordering::SeqCst) + 1;
                        counts.busy_peak.fetch_max(now, Ordering::SeqCst);
                        ready().await;
                        counts.busy.fetch_sub(1, Ordering::SeqCst);
                        if socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.is_err() {
                            break;
                        }
                    }
                }
                counts.open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    (addr, counts)
}

/// Waits, `within` at most, until `done` holds; returns whether it did.
pub(crate) async fn eventually(within: Duration, mut done: impl FnMut() -> bool) -> bool {
    let until = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < until {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    done()
}
