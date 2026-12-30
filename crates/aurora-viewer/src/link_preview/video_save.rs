//! Explicit saves of supported direct media files.
use super::{Clip, configure_requests};
use crate::atomic_file::PendingNewFile;
use reqwest::{Client, Response, StatusCode, Url, header};
use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
const RETRY_DELAYS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Run,
    Pause,
    Cancel,
}

#[derive(Clone, Copy)]
pub struct Progress {
    pub written: u64,
    pub total: Option<u64>,
    pub can_pause: bool,
    pub phase: Phase,
}

#[derive(Clone, Copy)]
pub enum Phase {
    Downloading,
    Paused,
    Reconnecting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Saved,
    Cancelled,
    Exists,
    DiskFull,
    FileTooLarge,
    FileError,
    Unavailable,
    Changed,
    Offline,
    Idle,
}

impl From<io::Error> for Outcome {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::AlreadyExists => Self::Exists,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::FileTooLarge => Self::FileTooLarge,
            _ => Self::FileError,
        }
    }
}

pub(crate) fn suggested_name(source: &str) -> String {
    Url::parse(source)
        .ok()
        .and_then(|url| {
            let name = url.path_segments()?.next_back()?;
            if name.is_empty() || name.len() > 100 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
                return None;
            }
            // Reddit serves the MP4 rendition at the original GIF path.
            if super::services::reddit_gif_video_source(&url)
                && let Some(stem) = name.strip_suffix(".gif")
            {
                return Some(format!("{stem}.mp4"));
            }
            Some(name.to_owned())
        })
        .unwrap_or_else(|| "video.mp4".to_owned())
}

pub(super) fn is_video(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let mime = value.split(';').next().unwrap_or_default().trim();
            mime.eq_ignore_ascii_case("video/mp4") || mime.eq_ignore_ascii_case("video/webm")
        })
}

struct RangeSource {
    url: Url,
    etag: header::HeaderValue,
    total: u64,
}

impl RangeSource {
    fn new(response: &Response) -> Option<Self> {
        let total = response.content_length()?;
        let etag = response.headers().get(header::ETAG)?;
        let tag = etag.to_str().ok()?;
        if !tag.starts_with('"') || !tag.ends_with('"') || tag.len() < 2 {
            return None;
        }
        let advertised = response.headers().get(header::ACCEPT_RANGES)?.to_str().ok()?;
        if !advertised.eq_ignore_ascii_case("bytes") {
            return None;
        }
        Some(Self {
            url: response.url().clone(),
            etag: etag.clone(),
            total,
        })
    }

    fn matches(&self, response: &Response, written: u64) -> bool {
        response.url() == &self.url
            && response.headers().get(header::ETAG) == Some(&self.etag)
            && response.headers().get(header::CONTENT_RANGE).and_then(parse_range) == Some((written, self.total))
            && response.content_length().is_none_or(|size| size == self.total - written)
    }
}

fn parse_range(value: &header::HeaderValue) -> Option<(u64, u64)> {
    let (range, total) = value.to_str().ok()?.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, total) = (start.parse::<u64>().ok()?, end.parse::<u64>().ok()?, total.parse::<u64>().ok()?);
    (start <= end && end.checked_add(1) == Some(total)).then_some((start, total))
}

/// A save uses the same public HTTPS route as before, with no browser credentials.
pub async fn save(url: &str, path: &Path, command: watch::Receiver<Command>, report: impl FnMut(Progress)) -> Outcome {
    let Some(clip) = Clip::of(url).or_else(|| Clip::configured_file(url)) else {
        return Outcome::Unavailable;
    };
    let Some(direct) = clip.download_url() else {
        return Outcome::Unavailable;
    };
    let Ok(client) = aurora_proxy::http_client(|builder| configure_requests(true, true, builder).read_timeout(IDLE_TIMEOUT)) else {
        return Outcome::Offline;
    };
    transfer(&client, direct, path, command, report)
        .await
        .unwrap_or_else(|failure| failure)
}

async fn transfer(
    client: &Client,
    direct: &str,
    path: &Path,
    mut command: watch::Receiver<Command>,
    mut report: impl FnMut(Progress),
) -> Result<Outcome, Outcome> {
    if path.try_exists()? {
        return Err(Outcome::Exists);
    }
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut progress = Progress {
        written: 0,
        total: None,
        can_pause: false,
        phase: Phase::Downloading,
    };
    let mut file = None;
    let mut range: Option<RangeSource> = None;
    let mut retries = 0;
    loop {
        match *command.borrow_and_update() {
            Command::Cancel => return Err(Outcome::Cancelled),
            Command::Pause => progress.phase = Phase::Paused,
            Command::Run => progress.phase = Phase::Downloading,
        }
        report(progress);
        if matches!(progress.phase, Phase::Paused) {
            command.changed().await.map_err(|_| Outcome::Cancelled)?;
            continue;
        }
        let resume = range.as_ref().filter(|_| progress.written > 0);
        let request_url = resume.map_or(direct, |source| source.url.as_str());
        let mut request = client.get(request_url).header(header::ACCEPT_ENCODING, "identity");
        if let Some(source) = resume {
            request = request
                .header(header::RANGE, format!("bytes={}-", progress.written))
                .header(header::IF_RANGE, source.etag.clone());
        }
        let result = tokio::select! {
            biased;
            change = command.changed() => {
                change.map_err(|_| Outcome::Cancelled)?;
                continue;
            }
            response = request.send() => response,
        };
        let mut response = match result {
            Ok(response) => response,
            Err(error) => {
                if progress.written > 0 && resume.is_none() {
                    return Err(network_error(&error));
                }
                reconnect(&mut retries, progress, &mut command, &mut report, network_error(&error)).await?;
                continue;
            }
        };
        if response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|value| value != "identity")
        {
            return Err(Outcome::Unavailable);
        }
        if let Some(source) = resume {
            if response.status() != StatusCode::PARTIAL_CONTENT || !is_video(&response) || !source.matches(&response, progress.written) {
                return Err(Outcome::Changed);
            }
        } else {
            if response.status() != StatusCode::OK || !is_video(&response) || response.content_length() == Some(0) {
                return Err(Outcome::Unavailable);
            }
            range = RangeSource::new(&response);
            progress.total = response.content_length();
            progress.can_pause = range.is_some();
            if let Some(total) = progress.total
                && free_bytes(directory).is_some_and(|free| total > free)
            {
                return Err(Outcome::DiskFull);
            }
        }
        let destination = match &mut file {
            Some(file) => file,
            None => file.insert(PendingNewFile::in_dir(directory)?),
        };
        report(progress);
        let mut reported = Instant::now();
        let interrupted = loop {
            let next = tokio::select! {
                biased;
                change = command.changed() => {
                    change.map_err(|_| Outcome::Cancelled)?;
                    // Once all advertised bytes are written, let the response finish.
                    // Pausing here would resume at EOF and request an invalid range.
                    if progress.total == Some(progress.written) && *command.borrow_and_update() != Command::Cancel {
                        continue;
                    }
                    break None;
                }
                next = response.chunk() => next,
            };
            match next {
                Ok(Some(chunk)) => {
                    let next = progress.written + chunk.len() as u64;
                    if progress.total.is_some_and(|total| next > total) {
                        return Err(Outcome::Changed);
                    }
                    destination.write_all(&chunk)?;
                    progress.written = next;
                    progress.can_pause = range.is_some() && progress.total != Some(next);
                    retries = 0;
                    if reported.elapsed() >= Duration::from_millis(200) {
                        report(progress);
                        reported = Instant::now();
                    }
                }
                Ok(None) if progress.written > 0 && progress.total.is_none_or(|total| total == progress.written) => {
                    if *command.borrow() == Command::Cancel {
                        return Err(Outcome::Cancelled);
                    }
                    file.take().ok_or(Outcome::FileError)?.publish(path)?;
                    return Ok(Outcome::Saved);
                }
                Ok(None) => break Some(Outcome::Offline),
                Err(error) => break Some(network_error(&error)),
            }
        };
        if let Some(error) = interrupted {
            if progress.written > 0 && (range.is_none() || progress.total == Some(progress.written)) {
                return Err(error);
            }
            reconnect(&mut retries, progress, &mut command, &mut report, error).await?;
        }
    }
}

fn network_error(error: &reqwest::Error) -> Outcome {
    if error.is_timeout() && !error.is_connect() {
        Outcome::Idle
    } else {
        Outcome::Offline
    }
}

async fn reconnect(
    retries: &mut usize,
    mut progress: Progress,
    command: &mut watch::Receiver<Command>,
    report: &mut impl FnMut(Progress),
    error: Outcome,
) -> Result<(), Outcome> {
    if error == Outcome::Idle {
        return Err(error);
    }
    let delay = *RETRY_DELAYS.get(*retries).ok_or(error)?;
    *retries += 1;
    progress.phase = Phase::Reconnecting;
    report(progress);
    tokio::select! {
        biased;
        change = command.changed() => change.map_err(|_| Outcome::Cancelled)?,
        _ = tokio::time::sleep(delay) => {},
    }
    Ok(())
}

#[cfg(windows)]
fn free_bytes(directory: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let directory: Vec<u16> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0;
    // The path is NUL-terminated and the output is a valid writable pointer.
    let success = unsafe { GetDiskFreeSpaceExW(directory.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (success != 0).then_some(free)
}

#[cfg(unix)]
fn free_bytes(directory: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let directory = std::ffi::CString::new(directory.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // Both pointers are valid for the call; a successful call initializes info.
    if unsafe { libc::statvfs(directory.as_ptr(), info.as_mut_ptr()) } == 0 {
        let info = unsafe { info.assume_init() };
        #[allow(clippy::unnecessary_cast)]
        Some((info.f_bavail as u64).saturating_mul(info.f_frsize as u64))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_reddit_gif_renditions_use_the_mp4_extension() {
        assert_eq!(
            suggested_name("https://cf.preview.redd.it/example123.gif?format=mp4&s=public"),
            "example123.mp4"
        );
        assert_eq!(
            suggested_name("https://preview.redd.it/example123.gif?format=webp"),
            "example123.gif"
        );
        assert_eq!(suggested_name("https://example.com/example123.gif?format=mp4"), "example123.gif");
        assert_eq!(suggested_name("https://example.com/movie.webm?token=public"), "movie.webm");
    }

    #[test]
    fn saving_video_publishes_only_complete_files_and_never_overwrites() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(check_video_download_publication());
    }

    async fn check_video_download_publication() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

        for (body, expected, compete, late_pause) in [
            ("video", Some("video"), false, false),
            ("vid", None, false, false),
            ("video", Some("other"), true, false),
            ("video", Some("video"), false, true),
        ] {
            let directory = std::env::temp_dir().join(format!("aurora-video-save-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join("video.mp4");
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let (finish, held) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut reader = tokio::io::BufReader::new(&mut stream);
                let mut line = String::new();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let range_headers = if late_pause {
                    "Accept-Ranges: bytes\r\nETag: \"fixture\"\r\n"
                } else {
                    ""
                };
                let headers =
                    format!("HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 5\r\n{range_headers}Connection: close\r\n\r\n");
                stream.write_all(headers.as_bytes()).await.unwrap();
                held.await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            });
            let destination = path.clone();
            let (control, command) = watch::channel(Command::Run);
            let save = tokio::spawn(async move {
                transfer(&Client::new(), &format!("http://{address}"), &destination, command, |progress| {
                    if late_pause && progress.written == 5 {
                        assert!(!progress.can_pause);
                        control.send(Command::Pause).unwrap();
                    }
                })
                .await
            });
            tokio::time::timeout(Duration::from_secs(5), async {
                while directory.read_dir().unwrap().next().is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the download should start before the body is complete");
            assert!(!path.exists(), "a partial download must not occupy the final filename");
            if compete {
                std::fs::write(&path, "other").unwrap();
            }
            if late_pause {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            finish.send(()).unwrap();
            server.await.unwrap();
            let result = tokio::time::timeout(Duration::from_secs(5), save).await.unwrap().unwrap();
            if compete {
                assert_eq!(result, Err(Outcome::Exists));
            } else if expected.is_some() {
                assert_eq!(result, Ok(Outcome::Saved));
            } else {
                assert!(result.is_err());
            }
            assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), expected);
            assert_eq!(directory.read_dir().unwrap().count(), usize::from(expected.is_some()));
            if expected.is_some() {
                std::fs::remove_file(&path).unwrap();
            }
            std::fs::remove_dir(&directory).unwrap();
        }
    }

    #[test]
    fn partial_downloads_resume_only_at_a_verified_offset() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            for action in ["pause", "disconnect", "changed", "cancel"] {
                let directory = std::env::temp_dir().join(format!("aurora-resume-test-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir(&directory).unwrap();
                let path = directory.join("video.mp4");
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let (sender, command) = watch::channel(Command::Run);
                let (state, mut progress) = watch::channel(None);
                let server = tokio::spawn(async move {
                    use tokio::io::AsyncWriteExt;
                    let (mut first, request) = accept_request(&listener).await;
                    assert!(!request.contains("range: bytes="));
                    first
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 6\r\nAccept-Ranges: bytes\r\nETag: \"fixture\"\r\nConnection: close\r\n\r\n")
                        .await
                        .unwrap();
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    first.write_all(b"abc").await.unwrap();
                    if matches!(action, "disconnect" | "changed") {
                        first.shutdown().await.unwrap();
                    }
                    if action != "cancel" {
                        let (mut second, request) = accept_request(&listener).await;
                        assert!(request.contains("range: bytes=3-"), "{request}");
                        assert!(request.contains("if-range: \"fixture\""), "{request}");
                        let tag = if action == "changed" { "different" } else { "fixture" };
                        second
                            .write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nETag: \"{tag}\"\r\nConnection: close\r\n\r\ndef").as_bytes())
                            .await
                            .unwrap();
                    }
                });
                let client = Client::builder().read_timeout(Duration::from_secs(5)).build().unwrap();
                let destination = path.clone();
                let download = tokio::spawn(async move {
                    transfer(&client, &url, &destination, command, |value| { state.send_replace(Some(value)); }).await
                });
                tokio::time::timeout(Duration::from_secs(8), async {
                    if matches!(action, "pause" | "cancel") {
                        progress.wait_for(|value| value.is_some_and(|progress| progress.written == 3)).await.unwrap();
                        assert!(!path.exists());
                        if action == "pause" {
                            sender.send(Command::Pause).unwrap();
                            progress.wait_for(|value| value.is_some_and(|progress| matches!(progress.phase, Phase::Paused))).await.unwrap();
                            sender.send(Command::Run).unwrap();
                        } else {
                            sender.send(Command::Cancel).unwrap();
                        }
                    }
                    let result = download.await.unwrap();
                    match action {
                        "changed" => assert_eq!(result, Err(Outcome::Changed)),
                        "cancel" => assert_eq!(result, Err(Outcome::Cancelled)),
                        _ => assert_eq!(result, Ok(Outcome::Saved)),
                    }
                    if result.is_ok() {
                        assert_eq!(std::fs::read(&path).unwrap(), b"abcdef");
                        std::fs::remove_file(&path).unwrap();
                    }
                    server.await.unwrap();
                }).await.expect("download completes without leaving a partial file");
                std::fs::remove_dir(directory).unwrap();
            }
        });
    }

    async fn accept_request(listener: &tokio::net::TcpListener) -> (tokio::net::TcpStream, String) {
        use tokio::io::AsyncBufReadExt;
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = tokio::io::BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                return (reader.into_inner(), request.to_ascii_lowercase());
            }
            request.push_str(&line);
        }
    }

    #[test]
    fn large_video_metadata_blocks_preview_without_fetching_the_body() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            use crate::link_preview::{ClipInfo, ClipSource, Content, MAX_VIDEO_PREVIEW_BYTES, check_video_preview_size};
            use tokio::io::AsyncWriteExt;
            for size in [MAX_VIDEO_PREVIEW_BYTES, MAX_VIDEO_PREVIEW_BYTES + 1] {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}/fixture.mp4", listener.local_addr().unwrap());
                let server = tokio::spawn(async move {
                    let (mut socket, request) = accept_request(&listener).await;
                    assert!(request.starts_with("head "), "{request}");
                    socket
                        .write_all(
                            format!("HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n")
                                .as_bytes(),
                        )
                        .await
                        .unwrap();
                });
                let clip = Clip(ClipSource::File(url));
                let content = Content::Clip(ClipInfo {
                    clip,
                    title: String::new(),
                    channel: String::new(),
                    thumbnail: None,
                    aspect: None,
                });
                let checked = check_video_preview_size(&Client::new(), content).await;
                if size > MAX_VIDEO_PREVIEW_BYTES {
                    assert!(matches!(checked, Content::OversizedVideo { clip, size: actual }
                        if actual == size && clip.download_url().is_some()));
                } else {
                    assert!(matches!(checked, Content::Clip(_)));
                }
                server.await.unwrap();
            }
        });
    }

    #[test]
    fn disk_full_and_file_size_errors_are_distinct() {
        assert_eq!(Outcome::from(io::Error::from(ErrorKind::StorageFull)), Outcome::DiskFull);
        assert_eq!(Outcome::from(io::Error::from(ErrorKind::QuotaExceeded)), Outcome::DiskFull);
        assert_eq!(Outcome::from(io::Error::from(ErrorKind::FileTooLarge)), Outcome::FileTooLarge);
    }

    #[test]
    fn read_deadline_resets_on_each_chunk() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            use tokio::io::AsyncWriteExt;
            let directory = std::env::temp_dir().join(format!("aurora-idle-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let client = Client::builder().read_timeout(Duration::from_millis(700)).build().unwrap();
            for stall in [false, true] {
                let path = directory.join("video.mp4");
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let server = tokio::spawn(async move {
                    let (mut socket, _) = accept_request(&listener).await;
                    socket
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 4\r\nConnection: close\r\n\r\na")
                        .await
                        .unwrap();
                    for byte in b"bcd" {
                        tokio::time::sleep(if stall {
                            Duration::from_secs(2)
                        } else {
                            Duration::from_millis(300)
                        })
                        .await;
                        if socket.write_all(&[*byte]).await.is_err() {
                            break;
                        }
                    }
                });
                let (_sender, command) = watch::channel(Command::Run);
                let result = transfer(&client, &url, &path, command, |_| {}).await;
                if stall {
                    assert_eq!(result, Err(Outcome::Idle));
                    assert!(!path.exists());
                    server.abort();
                } else {
                    assert_eq!(result, Ok(Outcome::Saved));
                    assert_eq!(std::fs::read(&path).unwrap(), b"abcd");
                    std::fs::remove_file(path).unwrap();
                    server.await.unwrap();
                }
            }
            std::fs::remove_dir(directory).unwrap();
        });
    }
}
