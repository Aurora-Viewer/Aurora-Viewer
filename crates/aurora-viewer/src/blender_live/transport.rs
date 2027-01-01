use super::*;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The add-on's connections in this run, every LiveMesh server included
/// (`Shared::session`).
static CONNECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The add-on's greeting, followed by the session's secret (`token.rs`).
const MAGIC: &[u8; 8] = b"AURBLD2\n";
/// The greeting of add-ons that send no secret: refused, with a reply that
/// makes them say "Incompatible Aurora protocol" instead of retrying silently.
const OLD_MAGIC: &[u8; 8] = b"AURBLD1\n";

pub(super) fn start(
    port: u16,
    secret: String,
    supported: HashSet<String>,
    rest_axes: std::collections::HashMap<String, [f32; 16]>,
    ctx: egui::Context,
    pool: Option<Arc<aurora_render::StagingPool>>,
) -> io::Result<(Arc<Shared>, JoinHandle<()>)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    start_listener(listener, secret, supported, rest_axes, ctx, pool)
}

/// The thread returned shares `pool`, and through it the GPU device: the
/// viewer waits for it at exit ([`Live::close_for_exit`]).
pub(super) fn start_listener(
    listener: TcpListener,
    secret: String,
    supported: HashSet<String>,
    rest_axes: std::collections::HashMap<String, [f32; 16]>,
    ctx: egui::Context,
    pool: Option<Arc<aurora_render::StagingPool>>,
) -> io::Result<(Arc<Shared>, JoinHandle<()>)> {
    listener.set_nonblocking(true)?;
    let shared = Arc::new(Shared {
        staging: Mutex::new(staging::Staging::new(pool)),
        ..Default::default()
    });
    let worker = shared.clone();
    let thread = std::thread::Builder::new().name("blender-live".into()).spawn(move || {
        let mut failed = None;
        while !worker.stop.load(Ordering::Acquire) {
            let accepted = listener.accept();
            if accepted.as_ref().is_ok() || accepted.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock) {
                recovered(&mut failed, &mut worker.status.lock().error, &ctx);
            }
            match accepted {
                Ok((mut stream, _)) => {
                    // (served only once the handle that ends it is kept:
                    // without it, `Shared::close` could not end at once a
                    // read that waits for the add-on)
                    let served = stream.try_clone().and_then(|other| {
                        *worker.stream.lock() = Some(other);
                        serve(&mut stream, &secret, &worker, &supported, &rest_axes, &ctx)
                    });
                    if let Err(error) = served
                        && !worker.stop.load(Ordering::Acquire)
                        && !matches!(
                            error.kind(),
                            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                        )
                    {
                        worker.status.lock().error = Some(error.to_string());
                    }
                    // (its other handle would keep the connection open)
                    worker.stream.lock().take();
                    worker.staging.lock().clear_images();
                    worker.status.lock().connected = false;
                    worker.status.lock().shape_capable = false;
                    worker.status.lock().shape_apply_capable = false;
                    worker.status.lock().import_capable = false;
                    worker.import_request.lock().take();
                    worker.import_expected.lock().take();
                    worker.shape.lock().take();
                    worker.shape_ack.lock().take();
                    worker.shape_cancel.lock().take();
                    ctx.request_repaint();
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(30)),
                Err(e) => {
                    // a connection reset before it was accepted, or no free
                    // socket for a moment: the next one may work
                    not_listening(&mut failed, &mut worker.status.lock().error, e.to_string());
                    ctx.request_repaint();
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    })?;
    Ok((shared, thread))
}

/// The listener's own error, shown until it listens again, and the error of
/// the last connection it took the place of.
struct Failed {
    error: String,
    before: Option<String>,
}

/// The listener could not take a connection.
fn not_listening(failed: &mut Option<Failed>, shown: &mut Option<String>, error: String) {
    let before = match failed.take() {
        Some(earlier) if shown.as_ref() == Some(&earlier.error) => earlier.before,
        _ => shown.take(),
    };
    *shown = Some(error.clone());
    *failed = Some(Failed { error, before });
}

/// The listener listens again: its error goes, unless another one took its
/// place, and the last connection's is shown again.
fn recovered(failed: &mut Option<Failed>, shown: &mut Option<String>, ctx: &egui::Context) {
    if let Some(Failed { error, before }) = failed.take()
        && shown.as_ref() == Some(&error)
    {
        *shown = before;
        ctx.request_repaint();
    }
}

fn read(stream: &mut TcpStream, mut target: &mut [u8], shared: &Shared, idle: Duration) -> io::Result<()> {
    let mut last = Instant::now();
    while !target.is_empty() {
        if shared.stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match stream.read(target) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                target = &mut target[n..];
                last = Instant::now();
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) && last.elapsed() < idle => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// How long a reply waits for an add-on that reads nothing of it. (So long in
/// the tests that only the stop can end one there, however slow the computer.)
const REPLY_IDLE: Duration = Duration::from_secs(if cfg!(test) { 600 } else { 2 });

/// Writes one line, in pieces, and gives up at once when the server stops.
/// `Shared::close` cannot free a write that waits on Windows: a write under
/// way there ends at its time limit, whatever its socket was told meanwhile.
fn send(stream: &mut TcpStream, line: &impl std::fmt::Display, shared: &Shared) -> io::Result<()> {
    let text = format!("{line}\n");
    stream.set_nonblocking(true)?;
    let sent = send_pieces(stream, text.as_bytes(), shared);
    stream.set_nonblocking(false)?;
    sent
}

fn send_pieces(stream: &mut TcpStream, mut bytes: &[u8], shared: &Shared) -> io::Result<()> {
    let mut last = Instant::now();
    while !bytes.is_empty() {
        if shared.stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        // (Windows takes a write of any size whole, and keeps it)
        match stream.write(&bytes[..bytes.len().min(64 << 10)]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                bytes = &bytes[n..];
                last = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && last.elapsed() < REPLY_IDLE => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Err(io::ErrorKind::TimedOut.into()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn serve(
    stream: &mut TcpStream,
    secret: &str,
    shared: &Shared,
    supported: &HashSet<String>,
    rest_axes: &std::collections::HashMap<String, [f32; 16]>,
    ctx: &egui::Context,
) -> io::Result<()> {
    // On macOS and Windows an accepted socket inherits the listener's
    // non-blocking mode, under which the timeout below does nothing.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_millis(150)))?;
    stream.set_nodelay(true)?;
    let mut magic = [0; 8];
    read(stream, &mut magic, shared, Duration::from_secs(3))?;
    if &magic == OLD_MAGIC {
        let _ = send(stream, &serde_json::json!({ "protocol": protocol::VERSION + 1 }), shared);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            aurora_i18n::tr!("livemesh-addon-outdated").to_string(),
        ));
    }
    if &magic != MAGIC {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut received = [0; token::LEN];
    read(stream, &mut received, shared, Duration::from_secs(3))?;
    if !token::matches(&received, secret) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            aurora_i18n::tr!("livemesh-token-refused").to_string(),
        ));
    }
    let mut joints: Vec<_> = supported.iter().collect();
    joints.sort();
    let hello = serde_json::json!({ "protocol": protocol::VERSION, "joints": joints, "rest_axes": rest_axes, "max_bytes": protocol::MAX_BYTES, "max_decoded_bytes": protocol::MAX_DECODED_BYTES, "features": ["pbr-materials", "source-ids", "shape-transfer", "shape-apply", "import-lods", "static-meshes", "object-links", "compressed-snapshots", "packed-geometry", "object-warnings", "compressed-lods", "lod-inputs", "import-revision"] });
    send(stream, &hello, shared)?;
    {
        let mut status = shared.status.lock();
        // counted for the whole run, not per server: a server started again
        // must not name a connection the last one already named
        shared
            .session
            .store(CONNECTIONS.fetch_add(1, Ordering::AcqRel) + 1, Ordering::Release);
        status.connected = true;
        status.import_revision = false;
        status.program = None;
        status.shape_capable = false;
        status.shape_apply_capable = false;
        status.import_capable = false;
        status.error = None;
    }
    ctx.request_repaint();
    let mut previous = None;
    while !shared.stop.load(Ordering::Acquire) {
        let mut len = [0; 4];
        // A zero-length heartbeat lets a quiet Blender retain the connection.
        read(stream, &mut len, shared, Duration::from_secs(10))?;
        let len = u32::from_le_bytes(len) as usize;
        if len == 0 {
            reply(stream, shared, serde_json::json!({"ok": true}))?;
            continue;
        }
        if len > protocol::MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; len];
        read(stream, &mut bytes, shared, Duration::from_secs(5))?;
        if bytes.starts_with(b"LODS") {
            let expected = *shared.import_expected.lock();
            // The import that waits gets its result, unless another took
            // its place meanwhile.
            let finish = |expected: super::import::Request, result: Result<super::import::Bundle, String>| {
                let mut pending = shared.import_expected.lock();
                if *pending == Some(expected) {
                    pending.take();
                    let session = shared.session.load(Ordering::Acquire);
                    let result = result.map(|bundle| super::import::Bundle { session, ..bundle });
                    *shared.import_result.lock() = Some((expected.id, result));
                }
            };
            // "compressed-lods": the prepared LODs may come deflated, as
            // snapshots do; four LOD levels of JSON outgrow MAX_BYTES first.
            // Inflated only while an import waits: with none pending, a
            // frame is dropped without spending up to MAX_DECODED_BYTES on
            // it. One for an abandoned request that comes while another
            // import waits is inflated, then dropped on its id.
            let mut answer = serde_json::json!({"ok": true});
            if let Some(expected) = expected {
                match protocol::lods_body(&bytes[4..]) {
                    // (truncated, or over MAX_DECODED_BYTES once inflated):
                    // the import fails with the cause instead of waiting out
                    // its time, and the plug-in is told, as for a snapshot
                    Err(error) => {
                        answer = serde_json::json!({"ok": false, "error": error});
                        finish(expected, Err(error));
                    }
                    Ok(body) if serde_json::from_slice::<super::import::Request>(&body).is_ok_and(|request| request == expected) => {
                        finish(expected, super::import::decode(&body, expected, supported));
                    }
                    Ok(_) => {}
                }
            }
            reply(stream, shared, answer)?;
            ctx.request_repaint();
            continue;
        }
        if len <= 4096 && control(&bytes, shared) {
            reply(stream, shared, serde_json::json!({"ok": true}))?;
            ctx.request_repaint();
            continue;
        }
        let result = receive(&bytes, shared, supported, previous);
        let reply = match result {
            Ok(revision) => {
                previous = Some(revision);
                let mut status = shared.status.lock();
                status.received += 1;
                status.error = None;
                serde_json::json!({ "ok": true, "revision": revision })
            }
            Err(error) => {
                let retry = error == protocol::STAGING_BUSY;
                let error = if retry {
                    aurora_i18n::tr!("blender-live-material-busy").to_owned()
                } else {
                    error
                };
                shared.status.lock().error = Some(error.clone());
                serde_json::json!({ "ok": false, "error": error, "retry": retry })
            }
        };
        self::reply(stream, shared, reply)?;
        ctx.request_repaint();
    }
    Ok(())
}

/// Prepares a snapshot, its images staged on the GPU, and leaves it to the
/// main thread: its revision. The sender is asked to send it again while the
/// GPU device is being replaced, or when it was lost during the preparation
/// (the images would belong to a pool nothing copies from any more).
fn receive(bytes: &[u8], shared: &Shared, supported: &HashSet<String>, previous: Option<u64>) -> Result<u64, String> {
    let busy = || protocol::STAGING_BUSY.to_owned();
    let turn = shared.staging.lock().begin().ok_or_else(busy)?;
    let mut prepared = protocol::prepare_staged(bytes, supported, turn.pool.as_deref(), &turn.images)?;
    prepared.session = shared.session.load(Ordering::Acquire);
    let revision = prepared.revision;
    if previous.is_some_and(|old| revision <= old) {
        return Err(aurora_i18n::tr!("blender-live-invalid-revision").into());
    }
    let mut staging = shared.staging.lock();
    if !staging.finish(&turn, &prepared) {
        return Err(busy());
    }
    *shared.latest.lock() = Some(prepared);
    Ok(revision)
}

fn control(bytes: &[u8], shared: &Shared) -> bool {
    #[derive(serde::Deserialize)]
    struct Control {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        features: Vec<String>,
        // read apart, so a value we cannot use never drops the features
        // (one that is not JSON at all, or nested past serde_json's limit,
        // fails the whole control, as any malformed control does)
        #[serde(default)]
        client: serde_json::Value,
        id: Option<uuid::Uuid>,
        error: Option<String>,
    }
    let Ok(control) = serde_json::from_slice::<Control>(bytes) else {
        return false;
    };
    match control.kind.as_str() {
        "features" => {
            let mut status = shared.status.lock();
            status.shape_capable = control.features.iter().any(|f| f == "shape-transfer");
            status.shape_apply_capable = status.shape_capable && control.features.iter().any(|f| f == "shape-apply");
            status.import_capable = control.features.iter().any(|f| f == "import-lods");
            status.import_revision = control.features.iter().any(|f| f == "import-revision");
            status.program = super::Program::parse(&control.client);
        }
        "shape-result" => {
            if let Some(id) = control.id {
                *shared.shape_ack.lock() = Some((id, control.error.map(|message| message.chars().take(512).collect())));
            }
        }
        _ => return false,
    }
    true
}

fn reply(stream: &mut TcpStream, shared: &Shared, mut reply: serde_json::Value) -> io::Result<()> {
    let status = shared.status.lock();
    let capable = status.shape_capable;
    let apply_capable = status.shape_apply_capable;
    let import_capable = status.import_capable;
    drop(status);
    if import_capable && let Some(request) = shared.import_request.lock().take() {
        reply["prepare_import"] = serde_json::json!(request);
    }
    let shape = if capable {
        let mut queued = shared.shape.lock();
        if queued.as_ref().is_some_and(|shape| shape.data["action"] == "apply") && !apply_capable {
            None
        } else {
            queued.take()
        }
    } else {
        None
    };
    if let Some(shape) = shape {
        reply["shape"] = (*shape.data).clone();
        reply["shape"]["id"] = serde_json::json!(shape.id);
    }
    if capable && let Some(id) = shared.shape_cancel.lock().take() {
        reply["shape_cancel"] = serde_json::json!(id);
    }
    send(stream, &reply, shared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    /// A LiveMesh server started again never names a connection the last
    /// one named: levels are bound to the connection they came over.
    #[test]
    fn a_server_started_again_names_new_connections() {
        let session = |shared: &Shared| {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                let session = shared.session.load(Ordering::Acquire);
                if session != 0 || Instant::now() > until {
                    return session;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let secret = token::generate();
        let (first, port) = server(&secret);
        first_line(port, &[MAGIC.as_slice(), secret.as_bytes()].concat());
        let named = session(&first);
        first.stop.store(true, Ordering::Release);
        let (second, port) = server(&secret);
        first_line(port, &[MAGIC.as_slice(), secret.as_bytes()].concat());
        let again = session(&second);
        second.stop.store(true, Ordering::Release);
        assert!(named != 0 && again > named, "{named} then {again}");
    }

    #[test]
    fn blender_live_features_name_the_program_and_ignore_a_bad_one() {
        let shared = Shared::default();
        let features = |client: &str| format!(r#"{{"type":"features","features":["shape-transfer"]{client}}}"#);
        assert!(control(
            features(r#","client":{"app":"blender","version":"4.5.2"}"#).as_bytes(),
            &shared
        ));
        let program = shared.status.lock().program.clone();
        assert_eq!(
            program,
            Some(super::super::Program {
                app: super::super::App::Blender,
                version: "4.5".into()
            })
        );
        assert!(control(
            features(r#","client":{"app":"maya","version":"2025"}"#).as_bytes(),
            &shared
        ));
        assert_eq!(
            shared.status.lock().program.as_ref().map(|p| (p.app, p.version.as_str())),
            Some((super::super::App::Maya, "2025"))
        );
        // the digits as numbers: leading zeros go
        assert!(control(
            features(r#","client":{"app":"blender","version":"0004.0005.1"}"#).as_bytes(),
            &shared
        ));
        assert_eq!(shared.status.lock().program.as_ref().map(|p| p.version.clone()), Some("4.5".into()));
        // an unknown program, a version that is not numbers, or a value of
        // the wrong kind name nothing, and the features still count
        for bad in [
            r#","client":{"app":"houdini","version":"20.5"}"#,
            r#","client":{"app":"blender","version":"4.5 <b>beta</b>"}"#,
            r#","client":{"app":"blender","version":"4..5"}"#,
            r#","client":{"app":"blender","version":4.5}"#,
            r#","client":"blender""#,
            "",
        ] {
            assert!(control(features(bad).as_bytes(), &shared), "{bad}");
            let status = shared.status.lock();
            assert!(status.program.is_none(), "{bad}");
            assert!(status.shape_capable, "{bad}");
        }
    }

    fn server(secret: &str) -> (Arc<Shared>, u16) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let supported = ["mPelvis".to_owned()].into_iter().collect();
        let (shared, _) = start_listener(
            listener,
            secret.to_owned(),
            supported,
            Default::default(),
            egui::Context::default(),
            None,
        )
        .expect("start");
        (shared, port)
    }

    /// The viewer's first line after `greeting`; empty when it closes without one.
    fn first_line(port: u16, greeting: &[u8]) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
        stream.write_all(greeting).expect("greeting");
        let mut line = String::new();
        // A reset counts as a close: the viewer may drop unread bytes.
        let _ = io::BufReader::new(stream).read_line(&mut line);
        line
    }

    /// All the viewer sends after `greeting` until it closes the connection.
    /// The worker records its error before it drops the stream, so once this
    /// returns the status holds it (reading only the reply raced with it).
    fn refused(port: u16, greeting: &[u8]) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
        stream.write_all(greeting).expect("greeting");
        let mut reply = Vec::new();
        // A reset counts as a close: the viewer may drop unread bytes.
        let _ = stream.read_to_end(&mut reply);
        String::from_utf8_lossy(&reply).into_owned()
    }

    #[test]
    fn only_an_add_on_with_the_session_secret_is_greeted() {
        let secret = token::generate();
        let (shared, port) = server(&secret);

        let hello = first_line(port, &[MAGIC.as_slice(), secret.as_bytes()].concat());
        assert!(hello.contains("\"joints\":[\"mPelvis\"]"), "{hello}");

        let other = token::generate();
        assert_eq!(refused(port, &[MAGIC.as_slice(), other.as_bytes()].concat()), "");
        assert_eq!(
            shared.status.lock().error.as_deref(),
            Some(aurora_i18n::tr!("livemesh-token-refused").as_ref())
        );

        assert_eq!(refused(port, b"GET / HTTP/1.1\r\n\r\n"), "");

        let old = refused(port, OLD_MAGIC);
        let reply: serde_json::Value = serde_json::from_str(&old).expect("JSON reply");
        assert_eq!(
            reply["protocol"],
            protocol::VERSION + 1,
            "an old add-on reads an incompatible protocol"
        );
        assert!(reply.get("joints").is_none());
        assert_eq!(
            shared.status.lock().error.as_deref(),
            Some(aurora_i18n::tr!("livemesh-addon-outdated").as_ref())
        );

        let hello = first_line(port, &[MAGIC.as_slice(), secret.as_bytes()].concat());
        assert!(hello.contains("\"joints\""), "the secret still works after refusals: {hello}");
        shared.stop.store(true, Ordering::Release);
    }

    /// The listener's error goes once it listens again; the last
    /// connection's, which it had taken the place of, comes back.
    #[test]
    fn the_listeners_error_gives_way_to_the_connections() {
        let ctx = egui::Context::default();
        let (mut failed, mut shown) = (None, Some("refused key".to_owned()));
        recovered(&mut failed, &mut shown, &ctx);
        assert_eq!(shown.as_deref(), Some("refused key"));
        for error in ["reset", "reset", "no free socket"] {
            not_listening(&mut failed, &mut shown, error.to_owned());
            assert_eq!(shown.as_deref(), Some(error));
        }
        recovered(&mut failed, &mut shown, &ctx);
        assert_eq!(shown.as_deref(), Some("refused key"));
        // (nothing to bring back)
        shown = None;
        not_listening(&mut failed, &mut shown, "reset".to_owned());
        recovered(&mut failed, &mut shown, &ctx);
        assert_eq!(shown, None);
        // another error took its place
        not_listening(&mut failed, &mut shown, "reset".to_owned());
        shown = Some("bad snapshot".to_owned());
        recovered(&mut failed, &mut shown, &ctx);
        assert_eq!(shown.as_deref(), Some("bad snapshot"));
    }
}
