//! Observe the actual UDP transport, below ICE's "request sent" counter.
//! Keep wildcard expansion and route selection in webrtc and the OS. A
//! failure is scoped to one bound socket and destination, never a device
//! name. No alternate source, direct socket or external probe is created.

use parking_lot::Mutex;
use std::{
    collections::HashMap,
    io::{self, IoSliceMut},
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use webrtc::runtime::{
    AsyncInterval, AsyncTcpListener, AsyncTcpStream, AsyncUdpSocket, JoinHandle, RecvMeta, Runtime, TokioRuntime, Transmit,
};

#[derive(Default, Debug)]
struct Counters {
    opened: AtomicU64,
    closed: AtomicU64,
    live: AtomicU64,
    peak: AtomicU64,
    sessions: AtomicU64,
    retries: AtomicU64,
    tasks: AtomicU64,
    attempted: AtomicU64,
    written: AtomicU64,
    skipped: AtomicU64,
    failed: AtomicU64,
    unreachable: AtomicU64,
    unavailable: AtomicU64,
    other: AtomicU64,
    dynamic: AtomicU64,
    close_errors: AtomicU64,
}

static TOTAL: std::sync::LazyLock<Counters> = std::sync::LazyLock::new(Counters::default);

pub(crate) struct Active(&'static AtomicU64);
impl Active {
    fn new(counter: &'static AtomicU64) -> Self {
        counter.fetch_add(1, Relaxed);
        Self(counter)
    }
    pub fn session() -> Self {
        Self::new(&TOTAL.sessions)
    }
    pub fn task() -> Self {
        Self::new(&TOTAL.tasks)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}
pub(crate) fn retry() {
    TOTAL.retries.fetch_add(1, Relaxed);
}
pub(crate) fn dynamic_port() {
    TOTAL.dynamic.fetch_add(1, Relaxed);
}
pub(crate) fn close_error() {
    TOTAL.close_errors.fetch_add(1, Relaxed);
}

/// Also expose changes during a long session. Multiple neighbours share
/// the same counters and reporting interval.
pub(crate) fn periodic_summary() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock();
    if last.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
        *last = Some(Instant::now());
        drop(last);
        summary();
    }
}

pub(crate) fn summary() {
    let t = &*TOTAL;
    log::info!(
        "voice network: UDP live={} peak={} opened={} closed={} dynamic={} sessions={} retries={} tasks={} binding attempts={} written={} failed={} deferred={} UDP errors unreachable={} unavailable={} other={} close failures={}",
        t.live.load(Relaxed),
        t.peak.load(Relaxed),
        t.opened.load(Relaxed),
        t.closed.load(Relaxed),
        t.dynamic.load(Relaxed),
        t.sessions.load(Relaxed),
        t.retries.load(Relaxed),
        t.tasks.load(Relaxed),
        t.attempted.load(Relaxed),
        t.written.load(Relaxed),
        t.failed.load(Relaxed),
        t.skipped.load(Relaxed),
        t.unreachable.load(Relaxed),
        t.unavailable.load(Relaxed),
        t.other.load(Relaxed),
        t.close_errors.load(Relaxed)
    );
}

#[derive(Debug)]
struct Block {
    first: Instant,
    until: Instant,
    failures: u32,
    deferred: u32,
}
impl Block {
    fn report(&self, now: Instant, reason: &str) {
        log::info!(
            "voice: UDP route {reason}, {} failures, {} deferred checks over {} ms",
            self.failures,
            self.deferred,
            now.saturating_duration_since(self.first).as_millis()
        );
    }
}

#[derive(Default, Debug)]
struct Routes {
    blocked: HashMap<SocketAddr, Block>,
    recovery: Option<tokio::sync::watch::Receiver<bool>>,
}
impl Routes {
    fn defer(&mut self, dst: SocketAddr, now: Instant) -> bool {
        if self
            .recovery
            .as_mut()
            .is_some_and(|rx| rx.has_changed().unwrap_or(false) && !*rx.borrow_and_update())
        {
            for (_, block) in self.blocked.drain() {
                block.report(now, "rechecking after recovery");
            }
        }
        if let Some(b) = self.blocked.get_mut(&dst)
            && now < b.until
        {
            b.deferred = b.deferred.saturating_add(1);
            return true;
        }
        false
    }
    fn failed(&mut self, dst: SocketAddr, now: Instant, kind: io::ErrorKind) {
        // Bound memory even for a peer supplying many remote candidates.
        if self.blocked.len() >= 128
            && !self.blocked.contains_key(&dst)
            && let Some(key) = self.blocked.iter().min_by_key(|(_, b)| b.until).map(|(key, _)| *key)
        {
            self.blocked.remove(&key);
        }
        let block = self.blocked.entry(dst).or_insert_with(|| {
            log::warn!(
                "voice: deferring UDP checks for one {} route ({kind:?})",
                if dst.is_ipv4() { "IPv4" } else { "IPv6" }
            );
            Block {
                first: now,
                until: now,
                failures: 0,
                deferred: 0,
            }
        });
        // Bounded recovery even if a VPN changes routes without changing IP.
        block.until = now + Duration::from_secs(1 << block.failures.min(2));
        block.failures = block.failures.saturating_add(1);
    }
    fn success(&mut self, dst: SocketAddr, now: Instant) {
        if let Some(block) = self.blocked.remove(&dst) {
            block.report(now, "writable again");
        }
    }
}

fn local_failure(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkDown | io::ErrorKind::AddrNotAvailable
    )
}

fn binding(bytes: &[u8]) -> bool {
    // STUN Binding request, RFC 8489. Never pace RTP, DTLS, responses or TURN data.
    bytes.len() >= 20 && bytes[..2] == [0, 1] && bytes[4..8] == [0x21, 0x12, 0xa4, 0x42]
}

#[derive(Debug)]
struct ObservedUdp {
    inner: Arc<dyn AsyncUdpSocket>,
    routes: Mutex<Routes>,
    // For non-Binding writes we only observe errors. Do not lock or
    // change pacing for ordinary media packets.
    write_errors: AtomicU64,
}

impl ObservedUdp {
    fn wrap(inner: Arc<dyn AsyncUdpSocket>, link: Option<tokio::sync::watch::Receiver<bool>>) -> Self {
        TOTAL.opened.fetch_add(1, Relaxed);
        let live = TOTAL.live.fetch_add(1, Relaxed) + 1;
        TOTAL.peak.fetch_max(live, Relaxed);
        Self {
            inner,
            write_errors: AtomicU64::default(),
            routes: Mutex::new(Routes {
                blocked: HashMap::new(),
                recovery: link,
            }),
        }
    }
}

impl Drop for ObservedUdp {
    fn drop(&mut self) {
        for block in self.routes.get_mut().blocked.values() {
            block.report(tokio::time::Instant::now().into_std(), "closed");
        }
        let errors = *self.write_errors.get_mut();
        if errors > 0 {
            log::info!("voice: socket closed with {errors} other write errors");
        }
        TOTAL.live.fetch_sub(1, Relaxed);
        TOTAL.closed.fetch_add(1, Relaxed);
    }
}

impl AsyncUdpSocket for ObservedUdp {
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }
    fn max_gso_segments(&self) -> usize {
        self.inner.max_gso_segments()
    }
    fn max_gro_segments(&self) -> usize {
        self.inner.max_gro_segments()
    }
    fn poll_recv(&self, cx: &mut Context<'_>, bufs: &mut [IoSliceMut<'_>], meta: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
        self.inner.poll_recv(cx, bufs, meta)
    }
    fn poll_send(&self, cx: &mut Context<'_>, tx: &Transmit<'_>) -> Poll<io::Result<usize>> {
        let dst = tx.destination;
        let check = tx.segment_size.is_none() && binding(tx.contents);
        if check {
            let mut routes = self.routes.lock();
            if routes.defer(dst, tokio::time::Instant::now().into_std()) {
                TOTAL.skipped.fetch_add(1, Relaxed);
                // Never park the driver: it also services the healthy pairs.
                return Poll::Ready(Err(io::ErrorKind::NetworkUnreachable.into()));
            }
        }
        let result = std::task::ready!(self.inner.poll_send(cx, tx));
        if check {
            TOTAL.attempted.fetch_add(1, Relaxed);
        }
        match &result {
            Ok(_) if check => {
                TOTAL.written.fetch_add(1, Relaxed);
                self.routes.lock().success(dst, tokio::time::Instant::now().into_std());
            }
            Err(err) => {
                if check {
                    TOTAL.failed.fetch_add(1, Relaxed);
                }
                let local = local_failure(err);
                if (!check || !local) && self.write_errors.fetch_add(1, Relaxed) == 0 {
                    log::warn!("voice: UDP write failed ({:?})", err.kind());
                }
                if local {
                    let counter = if err.kind() == io::ErrorKind::AddrNotAvailable {
                        &TOTAL.unavailable
                    } else {
                        &TOTAL.unreachable
                    };
                    counter.fetch_add(1, Relaxed);
                    if check {
                        self.routes.lock().failed(dst, tokio::time::Instant::now().into_std(), err.kind());
                    }
                } else {
                    TOTAL.other.fetch_add(1, Relaxed);
                }
            }
            _ => {}
        }
        Poll::Ready(result)
    }
}

/// Delegate all runtime operations to the same Tokio runtime as before.
#[derive(Debug)]
pub(crate) struct VoiceRuntime(pub Option<tokio::sync::watch::Receiver<bool>>);
type Job<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
impl Runtime for VoiceRuntime {
    fn spawn(&self, future: Job<'static, ()>) -> Box<dyn JoinHandle> {
        let guard = Active::task();
        TokioRuntime.spawn(Box::pin(async move {
            let _guard = guard;
            future.await
        }))
    }
    fn wrap_udp_socket(&self, socket: std::net::UdpSocket) -> io::Result<Arc<dyn AsyncUdpSocket>> {
        let inner = TokioRuntime.wrap_udp_socket(socket)?;
        Ok(Arc::new(ObservedUdp::wrap(inner, self.0.clone())))
    }
    fn wrap_tcp_listener(&self, l: std::net::TcpListener) -> io::Result<Arc<dyn AsyncTcpListener>> {
        TokioRuntime.wrap_tcp_listener(l)
    }
    fn connect_tcp(&self, a: SocketAddr) -> Job<'_, io::Result<Arc<dyn AsyncTcpStream>>> {
        TokioRuntime.connect_tcp(a)
    }
    fn resolve_host<'a>(&'a self, h: &'a str) -> Job<'a, io::Result<Vec<SocketAddr>>> {
        TokioRuntime.resolve_host(h)
    }
    fn now(&self) -> Instant {
        TokioRuntime.now()
    }
    fn sleep(&self, d: Duration) -> Job<'static, ()> {
        TokioRuntime.sleep(d)
    }
    fn interval(&self, p: Duration) -> Box<dyn AsyncInterval> {
        TokioRuntime.interval(p)
    }
    fn block_on(&self, f: Pin<Box<dyn Future<Output = ()> + '_>>) {
        TokioRuntime.block_on(f)
    }
    fn yield_now(&self) -> Job<'static, ()> {
        TokioRuntime.yield_now()
    }
    fn name(&self) -> &'static str {
        TokioRuntime.name()
    }
}

#[cfg(test)]
pub(crate) fn assert_idle() {
    eprintln!(
        "opened={} closed={} peak={} tasks={} sessions={} failed_close={}",
        TOTAL.opened.load(Relaxed),
        TOTAL.closed.load(Relaxed),
        TOTAL.peak.load(Relaxed),
        TOTAL.tasks.load(Relaxed),
        TOTAL.sessions.load(Relaxed),
        TOTAL.close_errors.load(Relaxed)
    );
    assert_eq!(TOTAL.live.load(Relaxed), 0);
    assert_eq!(TOTAL.tasks.load(Relaxed), 0);
    assert_eq!(TOTAL.sessions.load(Relaxed), 0);
    assert_eq!(TOTAL.close_errors.load(Relaxed), 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Debug)]
    struct Mock {
        fail: std::sync::atomic::AtomicBool,
        unavailable: bool,
        sends: AtomicU64,
    }
    impl AsyncUdpSocket for Mock {
        fn local_addr(&self) -> io::Result<SocketAddr> {
            Ok("127.0.0.1:60000".parse().unwrap())
        }
        fn poll_recv(&self, _: &mut Context<'_>, _: &mut [IoSliceMut<'_>], _: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
            Poll::Pending
        }
        fn poll_send(&self, _: &mut Context<'_>, tx: &Transmit<'_>) -> Poll<io::Result<usize>> {
            self.sends.fetch_add(1, Relaxed);
            if self.fail.load(Relaxed) && tx.destination.port() == 3478 {
                #[cfg(windows)]
                let error = io::Error::from_raw_os_error(if self.unavailable { 10049 } else { 10051 });
                #[cfg(not(windows))]
                let error = io::Error::from(if self.unavailable {
                    io::ErrorKind::AddrNotAvailable
                } else {
                    io::ErrorKind::NetworkUnreachable
                });
                Poll::Ready(Err(error))
            } else {
                Poll::Ready(Ok(tx.contents.len()))
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn routing_errors_and_silent_stun_are_distinct() {
        let mut check = [0u8; 20];
        check[1] = 1;
        check[4..8].copy_from_slice(&[0x21, 0x12, 0xa4, 0x42]);
        let dst = "127.0.0.1:3478".parse().unwrap();
        let other = "[::1]:3479".parse().unwrap();
        for unavailable in [false, true] {
            let (link, rx) = tokio::sync::watch::channel(false);
            let mock = Arc::new(Mock {
                fail: true.into(),
                unavailable,
                sends: 0.into(),
            });
            // Control: the unwrapped runtime attempts every write.
            for _ in 0..150 {
                assert!(mock.send_to(&check, dst).await.is_err());
            }
            assert_eq!(mock.sends.swap(0, Relaxed), 150);
            let socket = ObservedUdp::wrap(mock.clone(), Some(rx));
            for _ in 0..150 {
                assert!(socket.send_to(&check, dst).await.is_err());
                // Silent server: the OS accepts every write. Even the check
                // at 29.8 s must reach it.
                assert!(socket.send_to(&check, other).await.is_ok());
                tokio::time::advance(Duration::from_millis(200)).await;
            }
            assert_eq!(mock.sends.load(Relaxed) - 150, 9);
            {
                let routes = socket.routes.lock();
                assert_eq!(routes.blocked[&dst].deferred, 141);
                assert_eq!(routes.blocked[&dst].failures, 9);
                assert!(routes.blocked[&dst].until > tokio::time::Instant::now().into_std());
            }
            assert!(socket.send_to(&[0x80; 20], dst).await.is_err());
            assert_eq!(mock.sends.load(Relaxed), 160);
            mock.fail.store(false, Relaxed);
            // A newly bound interface has its own cooldown state.
            let fresh = ObservedUdp::wrap(mock.clone(), None);
            assert!(fresh.send_to(&check, dst).await.is_ok());
            link.send_replace(true);
            link.send_replace(false);
            assert!(socket.send_to(&check, dst).await.is_ok());
        }
    }

    /// Run separately because the log facade only allows one global logger.
    #[test]
    #[ignore = "isolated process measurement, installs a test logger"]
    fn route_log_volume() {
        struct Count;
        static START: AtomicU64 = AtomicU64::new(0);
        static END: AtomicU64 = AtomicU64::new(0);
        impl log::Log for Count {
            fn enabled(&self, _: &log::Metadata<'_>) -> bool {
                true
            }
            fn log(&self, record: &log::Record<'_>) {
                let line = record.args().to_string();
                assert!(!line.contains("127.0.0.1") && !line.contains("3478"));
                if line.contains("deferring UDP checks") {
                    START.fetch_add(1, Relaxed);
                }
                if line.contains("9 failures, 141 deferred checks") {
                    END.fetch_add(1, Relaxed);
                }
            }
            fn flush(&self) {}
        }
        log::set_logger(&Count).unwrap();
        log::set_max_level(log::LevelFilter::Info);
        routing_errors_and_silent_stun_are_distinct();
        eprintln!("two routes, first errors={}, summaries={}", START.load(Relaxed), END.load(Relaxed));
        assert_eq!(START.load(Relaxed), 2);
        assert_eq!(END.load(Relaxed), 2);
    }

    #[tokio::test]
    async fn repeated_socket_lifetimes_release_the_bound_port() {
        for _ in 0..2000 {
            // proxy-guard: local lifecycle check only, never sends.
            let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            let addr = udp.local_addr().unwrap();
            let socket = VoiceRuntime(None).wrap_udp_socket(udp).unwrap();
            drop(socket);
            // proxy-guard: rebind the same loopback port without sending.
            drop(std::net::UdpSocket::bind(addr).unwrap());
        }
    }
}
