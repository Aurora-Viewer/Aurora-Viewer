//! The download against a small HTTP server of the test (loopback), with
//! files and hashes of its own: never the network.

use super::*;
use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How the server answers.
#[derive(Clone, Copy, Default)]
struct Behaviour {
    /// It honours `Range: bytes=<n>-` with a 206.
    ranges: bool,
    /// Every request gets this status, with no body.
    status: Option<u16>,
    /// The body stops after so many bytes until the gate opens.
    pause_after: Option<usize>,
    /// `/model.gguf` answers 302 to this address.
    redirect: Option<&'static str>,
}

struct Server {
    base: String,
    addr: SocketAddr,
    /// Each request's `Range` header.
    seen: Arc<Mutex<Vec<Option<String>>>>,
    stop: Arc<AtomicBool>,
    gate: Option<crossbeam_channel::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn start(body: Vec<u8>, behaviour: Behaviour) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback");
        let addr = listener.local_addr().expect("address");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (gate, opened) = crossbeam_channel::unbounded::<()>();
        let body = Arc::new(body);
        let (record, flag) = (seen.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for socket in listener.incoming() {
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(socket) = socket else { continue };
                let (body, record, opened) = (body.clone(), record.clone(), opened.clone());
                std::thread::spawn(move || answer(socket, &body, behaviour, &record, &opened));
            }
        });
        Server {
            base: format!("http://{addr}"),
            addr,
            seen,
            stop,
            gate: Some(gate),
            thread: Some(thread),
        }
    }

    fn url(&self) -> String {
        format!("{}/model.gguf", self.base)
    }

    fn ranges_asked(&self) -> Vec<Option<String>> {
        self.seen.lock().expect("requests").clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // a paused body ends, and the accept loop wakes to see the flag
        self.gate.take();
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn answer(
    mut socket: TcpStream,
    body: &[u8],
    behaviour: Behaviour,
    record: &Mutex<Vec<Option<String>>>,
    opened: &crossbeam_channel::Receiver<()>,
) {
    let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
    let mut range = None;
    let mut path = String::new();
    {
        let mut reader = BufReader::new(&socket);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        line.split_whitespace().nth(1).unwrap_or_default().clone_into(&mut path);
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) if line == "\r\n" => break,
                Ok(_) => {
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("range")
                    {
                        range = Some(value.trim().to_owned());
                    }
                }
            }
        }
    }
    record.lock().expect("requests").push(range.clone());
    let from = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse::<usize>().ok());
    let (head, sent) = match (behaviour.status, from) {
        _ if behaviour.redirect.is_some() && path == "/model.gguf" => (
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\n",
                behaviour.redirect.unwrap_or_default()
            ),
            &body[..0],
        ),
        (Some(status), _) => (format!("HTTP/1.1 {status} Test\r\nContent-Length: 0\r\n"), &body[..0]),
        (None, Some(from)) if behaviour.ranges && from < body.len() => (
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\n",
                body.len() - 1,
                body.len(),
                body.len() - from
            ),
            &body[from..],
        ),
        _ => (format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n", body.len()), body),
    };
    if socket.write_all(format!("{head}Connection: close\r\n\r\n").as_bytes()).is_err() {
        return;
    }
    let first = behaviour.pause_after.map_or(sent.len(), |n| n.min(sent.len()));
    if socket.write_all(&sent[..first]).is_err() || socket.flush().is_err() {
        return;
    }
    if first < sent.len() {
        // until the test lets it go, or ends
        let _ = opened.recv_timeout(Duration::from_secs(20));
        let _ = socket.write_all(&sent[first..]);
    }
}

/// A folder of the test, removed after it.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        Temp(std::env::temp_dir().join(format!("aurora-translate-download-{}", uuid::Uuid::new_v4())))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model_bytes() -> Vec<u8> {
    (0..300_000u32).map(|i| (i.wrapping_mul(7) % 251) as u8).collect()
}

fn expected(body: &[u8]) -> Expected {
    Expected {
        file: "model.gguf".into(),
        size: body.len() as u64,
        sha256: Sha256::digest(body).as_slice().try_into().expect("32 bytes"),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime")
}

fn run(server: &Server, expected: &Expected, dir: &Path) -> Result<PathBuf, Failure> {
    let client = client().expect("client");
    runtime().block_on(fetch(&client, &server.url(), expected, dir, &Cancel::default(), |_| {}))
}

#[test]
fn a_model_downloads_whole_and_checked() {
    let body = model_bytes();
    let server = Server::start(body.clone(), Behaviour::default());
    let dir = Temp::new();
    let told = Arc::new(Mutex::new(Vec::new()));
    let seen = told.clone();
    let client = client().expect("client");
    let path = runtime()
        .block_on(fetch(
            &client,
            &server.url(),
            &expected(&body),
            &dir.0,
            &Cancel::default(),
            move |p| seen.lock().expect("progress").push(p),
        ))
        .expect("downloaded");
    assert_eq!(path, dir.0.join("model.gguf"));
    assert_eq!(std::fs::read(&path).expect("the model"), body);
    assert!(!dir.0.join("model.gguf.part").exists(), "the part took the final name");
    let told = told.lock().expect("progress");
    assert_eq!(
        told.last().map(|p| (p.received, p.total)),
        Some((body.len() as u64, body.len() as u64))
    );
    assert_eq!(server.ranges_asked(), [None]);
    // there already: not asked again
    assert_eq!(run(&server, &expected(&body), &dir.0), Ok(path));
    assert_eq!(server.ranges_asked().len(), 1);
}

#[test]
fn a_part_resumes_with_a_range_request() {
    let body = model_bytes();
    let server = Server::start(
        body.clone(),
        Behaviour {
            ranges: true,
            ..Behaviour::default()
        },
    );
    let dir = Temp::new();
    std::fs::create_dir_all(&dir.0).expect("fixture");
    std::fs::write(dir.0.join("model.gguf.part"), &body[..120_000]).expect("fixture");
    let path = run(&server, &expected(&body), &dir.0).expect("downloaded");
    assert_eq!(std::fs::read(path).expect("the model"), body);
    assert_eq!(server.ranges_asked(), [Some("bytes=120000-".to_owned())]);
}

#[test]
fn a_server_without_ranges_starts_again_from_nothing() {
    let body = model_bytes();
    let server = Server::start(body.clone(), Behaviour::default());
    let dir = Temp::new();
    std::fs::create_dir_all(&dir.0).expect("fixture");
    // a part that is not even the start of the file: the whole file replaces it
    std::fs::write(dir.0.join("model.gguf.part"), vec![0xAA; 50_000]).expect("fixture");
    let path = run(&server, &expected(&body), &dir.0).expect("downloaded");
    assert_eq!(std::fs::read(path).expect("the model"), body);
    assert_eq!(server.ranges_asked(), [Some("bytes=50000-".to_owned())]);
}

#[test]
fn a_whole_part_is_checked_without_the_network() {
    let body = model_bytes();
    let server = Server::start(body.clone(), Behaviour::default());
    let dir = Temp::new();
    std::fs::create_dir_all(&dir.0).expect("fixture");
    std::fs::write(dir.0.join("model.gguf.part"), &body).expect("fixture");
    let path = run(&server, &expected(&body), &dir.0).expect("checked");
    assert_eq!(std::fs::read(path).expect("the model"), body);
    assert!(server.ranges_asked().is_empty());
}

#[test]
fn a_wrong_file_is_deleted_and_said() {
    let body = model_bytes();
    let mut other = body.clone();
    other[1234] ^= 1;
    let server = Server::start(other, Behaviour::default());
    let dir = Temp::new();
    assert_eq!(run(&server, &expected(&body), &dir.0), Err(Failure::Integrity));
    assert!(!dir.0.join("model.gguf").exists());
    assert!(!dir.0.join("model.gguf.part").exists(), "nothing of it is kept");
    // nor a file of another size
    let short = Server::start(body[..1000].to_vec(), Behaviour::default());
    assert_eq!(run(&short, &expected(&body), &dir.0), Err(Failure::Integrity));
    assert!(!dir.0.join("model.gguf.part").exists());
}

#[test]
fn an_http_error_says_its_status_and_keeps_nothing() {
    let body = model_bytes();
    let server = Server::start(
        body.clone(),
        Behaviour {
            status: Some(404),
            ..Behaviour::default()
        },
    );
    let dir = Temp::new();
    assert_eq!(run(&server, &expected(&body), &dir.0), Err(Failure::Http(404)));
    assert!(!dir.0.join("model.gguf").exists() && !dir.0.join("model.gguf.part").exists());
}

#[test]
fn a_redirection_is_followed_to_this_pc_or_https_only() {
    let body = model_bytes();
    let moved = Server::start(
        body.clone(),
        Behaviour {
            redirect: Some("/moved/model.gguf"),
            ..Behaviour::default()
        },
    );
    let dir = Temp::new();
    let path = run(&moved, &expected(&body), &dir.0).expect("followed");
    assert_eq!(std::fs::read(path).expect("the model"), body);
    assert_eq!(moved.ranges_asked().len(), 2, "the redirection, then the file");
    // plain HTTP elsewhere is not followed (nothing is asked of it)
    let away = Server::start(
        body.clone(),
        Behaviour {
            redirect: Some("http://192.0.2.1/model.gguf"),
            ..Behaviour::default()
        },
    );
    let other = Temp::new();
    assert_eq!(run(&away, &expected(&body), &other.0), Err(Failure::Http(302)));
}

#[test]
fn a_cancelled_download_keeps_its_part_for_the_next() {
    let body = model_bytes();
    let server = Server::start(
        body.clone(),
        Behaviour {
            ranges: true,
            pause_after: Some(100_000),
            ..Behaviour::default()
        },
    );
    let dir = Temp::new();
    let rt = runtime();
    let cancel = Cancel::default();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (client, url, want, folder, stop) = (
        client().expect("client"),
        server.url(),
        expected(&body),
        dir.0.clone(),
        cancel.clone(),
    );
    let task = rt.spawn(async move {
        fetch(&client, &url, &want, &folder, &stop, move |p| {
            let _ = tx.send(p.received);
        })
        .await
    });
    // the server holds the rest of the body: cancel once most of its first
    // part came (the progress is told every percent)
    loop {
        let received = rx.recv_timeout(Duration::from_secs(20)).expect("progress");
        if received >= 90_000 {
            break;
        }
    }
    cancel.cancel();
    assert_eq!(rt.block_on(task).expect("the task"), Err(Failure::Cancelled));
    assert!(!dir.0.join("model.gguf").exists());
    let kept = std::fs::read(dir.0.join("model.gguf.part")).expect("the part");
    assert!((90_000..=100_000).contains(&kept.len()), "{}", kept.len());
    assert_eq!(kept, body[..kept.len()]);
    // the next download takes the rest only
    drop(server);
    let again = Server::start(
        body.clone(),
        Behaviour {
            ranges: true,
            ..Behaviour::default()
        },
    );
    let path = run(&again, &expected(&body), &dir.0).expect("resumed");
    assert_eq!(std::fs::read(path).expect("the model"), body);
    assert_eq!(again.ranges_asked(), [Some(format!("bytes={}-", kept.len()))]);
}

#[test]
fn a_model_another_viewer_downloads_is_left_to_it() {
    let body = model_bytes();
    let server = Server::start(body.clone(), Behaviour::default());
    let dir = Temp::new();
    std::fs::create_dir_all(&dir.0).expect("fixture");
    let held = lock(&dir.0, "model.gguf").expect("the other viewer's lock");
    assert_eq!(run(&server, &expected(&body), &dir.0), Err(Failure::Busy));
    assert!(server.ranges_asked().is_empty());
    drop(held);
    assert!(run(&server, &expected(&body), &dir.0).is_ok());
    assert!(dir.0.join("model.gguf.lock").exists(), "the lock file stays");
}

#[test]
fn the_test_server_is_one_of_this_pc() {
    assert_eq!(test_base("http://127.0.0.1:8765/"), Some("http://127.0.0.1:8765".to_owned()));
    assert_eq!(
        test_base(" http://localhost:9000/models "),
        Some("http://localhost:9000/models".to_owned())
    );
    assert_eq!(test_base("http://[::1]:80"), Some("http://[::1]:80".to_owned()));
    assert_eq!(test_base("https://127.0.0.1"), Some("https://127.0.0.1".to_owned()));
    for refused in [
        "https://huggingface.co/x",
        "http://192.168.1.10:8000",
        "http://localhost.example.org",
        "ftp://127.0.0.1",
        "http://127.0.0.1/?file=x",
        "C:/models",
        "",
    ] {
        assert_eq!(test_base(refused), None, "{refused}");
    }
    let model = catalog::recommended();
    assert_eq!(url(model, None), model.url);
    assert_eq!(
        url(model, Some("http://127.0.0.1:8765")),
        format!("http://127.0.0.1:8765/{}", model.file)
    );
}

/// With a test server, the licence text comes from it too, never from
/// Hugging Face.
#[test]
fn the_licence_comes_from_the_test_server_too() {
    let model = catalog::recommended();
    assert_eq!(license_url(model, None), model.license_url);
    let server = Server::start(b"Apache License".to_vec(), Behaviour::default());
    let url = license_url(model, Some(&server.base));
    assert_eq!(url, format!("{}/LICENSE.txt", server.base));
    let client = client().expect("client");
    assert_eq!(runtime().block_on(fetch_text(&client, &url)), Ok("Apache License".to_owned()));
}

#[test]
fn a_content_range_gives_its_start_and_total() {
    assert_eq!(content_range("bytes 100-299/300"), Some((100, 300)));
    assert_eq!(content_range("bytes */300"), None);
    assert_eq!(content_range("items 0-1/2"), None);
}

#[test]
fn the_downloader_runs_one_at_a_time_and_forgets_a_cancelled_one() {
    let body = model_bytes();
    let server = Server::start(
        body,
        Behaviour {
            pause_after: Some(10_000),
            ..Behaviour::default()
        },
    );
    let dir = Temp::new();
    let rt = runtime();
    let mut d = Downloader::default();
    let model = catalog::recommended();
    assert!(d.start(model, &dir.0, Some(&server.base), rt.handle()));
    assert!(d.running());
    let second = catalog::MODELS.get(1).unwrap_or(&catalog::MODELS[0]);
    assert!(!d.start(second, &dir.0, Some(&server.base), rt.handle()), "one at a time");
    d.cancel();
    assert!(matches!(
        d.state(),
        State::Failed {
            failure: Failure::Cancelled,
            ..
        }
    ));
    // whatever the cancelled task still sends is dropped
    std::thread::sleep(Duration::from_millis(100));
    assert!(d.poll().is_none());
    d.clear();
    assert_eq!(d.state(), State::Idle);
    // the catalogue's models are not there
    assert_eq!(d.present(&dir.0), vec![false; catalog::MODELS.len()]);
}
