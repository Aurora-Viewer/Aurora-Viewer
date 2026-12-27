//! Publish complete files atomically; every writer owns its temporary file.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a refused rename is tried again. Windows refuses a rename onto a
/// file for as long as another program holds that file open without sharing
/// its deletion: an antivirus that scans the file just published, an indexer,
/// a backup tool. Measured with an antivirus's real-time protection on and a
/// busy disk (four copies of the writers' test below at once): the holder is
/// a kernel driver, most holds end within 10 ms, a few last up to 0.8 s. The
/// six attempts of before (31 ms) gave those up, and most callers only log a
/// refused save: it then waits for the next change of that file, or is lost
/// (a word added to the dictionary, the last change of a session). Elsewhere
/// a rename is not refused for a file in use: the short wait of before.
const RENAME_PATIENCE: Duration = Duration::from_millis(if cfg!(windows) { 2000 } else { 31 });

/// The longest pause between two attempts: 1, 2, 4, 8, 16 ms, then this.
const RENAME_PAUSE_MAX: Duration = Duration::from_millis(32);

/// A publication that waited at least this long says so in the log: the
/// thread that saves stood still for that time.
const RENAME_WAIT_LOGGED: Duration = Duration::from_millis(250);

/// How long a refused read of a published file is tried again. On Windows
/// a file is refused for an instant while another viewer's rename replaces
/// it (access denied), or while an antivirus or a backup tool holds it
/// without sharing (sharing or lock violation): as with [`RENAME_PATIENCE`],
/// most holds end within 10 ms and a few last up to 0.8 s. Elsewhere a
/// refused read does not pass by waiting.
const READ_PATIENCE: Duration = Duration::from_millis(if cfg!(windows) { 1000 } else { 0 });

/// What reading a file published by [`write`] gave.
#[derive(Debug)]
pub enum Published {
    Bytes(Vec<u8>),
    /// No such file: a first launch.
    Absent,
    /// The file is there but could not be read, even after
    /// [`READ_PATIENCE`]: it must not be taken for an absent one, nor
    /// replaced by what a session that could not read it holds.
    Refused(std::io::Error),
}

/// The file at `path`, read again while another program holds it for an
/// instant; an absent file and a refused one are never confused.
pub fn read_published(path: &Path) -> Published {
    read_within(|| std::fs::read(path), path, READ_PATIENCE)
}

/// Whether `e` only says that another program holds the file for now:
/// access denied (a rename replacing it), sharing or lock violation (Windows
/// errors 32 and 33, which have no `ErrorKind` of their own).
fn held_for_now(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || (cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)))
}

/// [`read_published`] with its reader and its patience: the last attempt is
/// the first one refused once `patience` has passed.
fn read_within(mut read: impl FnMut() -> std::io::Result<Vec<u8>>, path: &Path, patience: Duration) -> Published {
    let started = Instant::now();
    let mut pause = Duration::from_millis(1);
    let mut refused = false;
    loop {
        match read() {
            Ok(bytes) => {
                if refused {
                    log::warn!("{}: busy, read after {} ms", path.display(), started.elapsed().as_millis());
                }
                return Published::Bytes(bytes);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Published::Absent,
            Err(e) if held_for_now(&e) && started.elapsed() < patience => {
                refused = true;
                std::thread::sleep(pause);
                pause = (pause * 2).min(RENAME_PAUSE_MAX);
            }
            Err(e) => return Published::Refused(e),
        }
    }
}

/// Publish `bytes` as the file at `path` (counted as the viewer's other
/// files in the disk statistics, `disk_io`), on the disk before it replaces
/// the old file: the user's files (settings, accounts, layout…) survive a
/// hard reset of the PC. Without the flush, ext4 (Linux's default) brought
/// a file created shortly before the reset back empty or not at all: an
/// emptied `login_accounts.json` after a desktop freeze (#1809). Costs a
/// disk flush, and on Windows the wait for a file another program holds
/// ([`RENAME_PATIENCE`]): off the frame thread.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    publish_with(path, bytes, true)?;
    crate::disk_io::written(crate::disk_io::Origin::Other, bytes.len());
    Ok(())
}

/// [`write`] without counting the bytes nor the disk flush: for the disk
/// cache, which counts them under its own origin and fetches again what a
/// reset loses.
pub fn publish(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    publish_with(path, bytes, false)
}

/// [`publish`] for a file that its readers refuse until it is whole: those of
/// the disk cache are sealed, and say their length. A new one is written under
/// its own name at once. A temporary name and a rename cost three times as
/// much: 9.1 ms against 3.3 for 60 KB under an antivirus, 1.8 ms of processor
/// against 0.6 on an old PC (December 2026), and an arrival has them by the
/// thousand.
pub fn publish_sealed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // (over an old one as ever: whoever reads it finds the old or the new)
    write_new(path, |file| file.write_all(bytes)).unwrap_or_else(|| publish(path, bytes))
}

/// Writes the file at `path` if there is none. None: it could not be made.
fn write_new(path: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> Option<std::io::Result<()>> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // Refused to everybody else until it is closed. (Elsewhere they find it
    // cut.)
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let mut file = options.open(path).ok()?;
    let written = write(&mut file);
    if written.is_err() {
        // (not by its name, which may be another file's the moment after)
        let _ = file.set_len(0);
    }
    Some(written)
}

/// [`write`] without counting the bytes, as long as `still` says so just
/// before the old file is replaced: false when it did not, and nothing was
/// replaced. For a file computed from what it holds.
pub fn write_if(path: &Path, bytes: &[u8], still: impl FnOnce() -> bool) -> std::io::Result<bool> {
    publish_if(path, bytes, true, still)
}

fn publish_with(path: &Path, bytes: &[u8], durable: bool) -> std::io::Result<()> {
    publish_if(path, bytes, durable, || true).map(|_| ())
}

/// [`publish`] with the file's bytes written by `write`, straight into the
/// temporary file: for a file too large to hold whole a second time (the
/// inventory cache, sealed as it is written). Nothing is published when
/// `write` fails.
pub fn publish_from(path: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    publish_from_if(path, false, write, || true).map(|_| ())
}

fn publish_if(path: &Path, bytes: &[u8], durable: bool, still: impl FnOnce() -> bool) -> std::io::Result<bool> {
    publish_from_if(path, durable, |file| file.write_all(bytes), still)
}

/// Whether `name` is one of the temporary files written here, beside the
/// file they become.
pub fn is_temporary(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with(".aurora-") && name.ends_with(".tmp"))
}

/// How the names of the temporary files of this launch begin. Its own id,
/// not the process's: the system gives that number again, and a sandbox
/// often the same one at every launch.
fn own_prefix() -> &'static str {
    static PREFIX: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| format!(".aurora-{}-", uuid::Uuid::new_v4().simple()));
    &PREFIX
}

/// The name of a new temporary file of this launch.
pub fn own_temporary() -> String {
    format!("{}{}.tmp", own_prefix(), uuid::Uuid::new_v4())
}

/// Whether `name` is a temporary file of this launch: a write of its own,
/// however long ago it began (the computer slept in the middle of it).
pub fn is_own_temporary(name: &std::ffi::OsStr) -> bool {
    is_temporary(name) && name.to_str().is_some_and(|name| name.starts_with(own_prefix()))
}

fn publish_from_if(
    path: &Path,
    durable: bool,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    still: impl FnOnce() -> bool,
) -> std::io::Result<bool> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temporary = parent.join(own_temporary());
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        write(&mut file)?;
        if durable {
            file.sync_data()?;
        }
        drop(file);
        if !still() {
            return Ok(false);
        }
        rename_retrying(&temporary, path)?;
        if durable {
            sync_dir(parent);
        }
        Ok(true)
    })();
    if !matches!(result, Ok(true)) {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// A streamed save whose final name must be new. Dropping an unfinished
/// save closes its handle and removes only the temporary file it created.
pub struct PendingNewFile {
    path: Option<PathBuf>,
    file: Option<std::fs::File>,
}

impl PendingNewFile {
    pub fn in_dir(parent: &Path) -> std::io::Result<Self> {
        let path = parent.join(own_temporary());
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        Ok(Self {
            path: Some(path),
            file: Some(file),
        })
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("save file is closed"))?
            .write_all(bytes)
    }

    pub fn publish(mut self, destination: &Path) -> std::io::Result<()> {
        {
            let file = self.file.take().ok_or_else(|| std::io::Error::other("save file is closed"))?;
            file.sync_all()?;
        }
        let temporary = self
            .path
            .as_deref()
            .ok_or_else(|| std::io::Error::other("missing temporary path"))?;
        if publish_new(temporary, destination)? {
            self.path = None;
        }
        if let Some(parent) = destination.parent() {
            sync_dir(parent);
        }
        Ok(())
    }
}

impl Drop for PendingNewFile {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(windows)]
fn publish_new(from: &Path, to: &Path) -> std::io::Result<bool> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let wide = |path: &Path| -> std::io::Result<Vec<u16>> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let name = path
            .file_name()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(parent.canonicalize()?.join(name).as_os_str().encode_wide().chain(Some(0)).collect())
    };
    let from = wide(from)?;
    let to = wide(to)?;
    // SAFETY: Both paths are terminated UTF-16 strings that live through the call.
    // No flags means no replacement and no copy to another volume.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(true)
}

#[cfg(unix)]
fn publish_new(from: &Path, to: &Path) -> std::io::Result<bool> {
    use std::os::unix::ffi::OsStrExt;

    let from_c = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let to_c = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: The C strings live through the call. The kernel refuses an
    // occupied destination, including when another writer wins the race.
    #[cfg(target_os = "linux")]
    let renamed = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } == 0;
    #[cfg(target_os = "macos")]
    let renamed = unsafe { libc::renamex_np(from_c.as_ptr(), to_c.as_ptr(), libc::RENAME_EXCL) } == 0;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let renamed = false;
    if renamed {
        return Ok(true);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let error = std::io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::ENOTSUP | libc::EINVAL)) {
            return Err(error);
        }
    }
    // On filesystems without an exclusive rename, a same-volume hard link
    // publishes the completed file. The guard removes the temporary name.
    std::fs::hard_link(from, to)?;
    Ok(false)
}

/// The rename itself on the disk: on Unix a folder's entries are flushed
/// with the folder. NTFS journals the rename, and Windows does not open a
/// folder as a file to flush it. A failure leaves at worst the old file.
#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_: &Path) {}

/// `rename`, tried again for [`RENAME_PATIENCE`] while it is only refused
/// for an access conflict; any other error is returned at once.
fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    rename_within(from, to, RENAME_PATIENCE)
}

/// [`rename_retrying`] with its patience: the last attempt is the first one
/// refused once `patience` has passed.
fn rename_within(from: &Path, to: &Path, patience: Duration) -> std::io::Result<()> {
    let started = Instant::now();
    let mut pause = Duration::from_millis(1);
    let mut refused = false;
    loop {
        let result = std::fs::rename(from, to);
        let waited = started.elapsed();
        match result {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && waited < patience => {
                refused = true;
                std::thread::sleep(pause);
                pause = (pause * 2).min(RENAME_PAUSE_MAX);
            }
            other => {
                if refused && waited >= RENAME_WAIT_LOGGED {
                    let outcome = if other.is_ok() { "published" } else { "not published" };
                    log::info!(
                        "{}: {outcome} after {} ms, another program held the file",
                        to.display(),
                        waited.as_millis()
                    );
                }
                return other;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Published, read_within};
    use std::io::{Error, ErrorKind};
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn a_file_held_for_an_instant_is_read_and_a_missing_one_is_absent() {
        let mut calls = 0;
        let read = || {
            calls += 1;
            if calls < 3 {
                Err(Error::from(ErrorKind::PermissionDenied))
            } else {
                Ok(b"saved".to_vec())
            }
        };
        assert!(matches!(read_within(read, Path::new("x"), Duration::from_secs(5)), Published::Bytes(b) if b == b"saved"));
        assert_eq!(calls, 3);
        let mut calls = 0;
        let missing = || {
            calls += 1;
            Err(Error::from(ErrorKind::NotFound))
        };
        assert!(matches!(
            read_within(missing, Path::new("x"), Duration::from_secs(5)),
            Published::Absent
        ));
        assert_eq!(calls, 1, "an absent file is not waited for");
    }

    #[test]
    fn a_file_held_too_long_or_unreadable_is_refused_not_absent() {
        let held = || Err(Error::from(ErrorKind::PermissionDenied));
        assert!(matches!(read_within(held, Path::new("x"), Duration::ZERO), Published::Refused(_)));
        let mut calls = 0;
        let broken = || {
            calls += 1;
            Err(Error::from(ErrorKind::InvalidData))
        };
        assert!(matches!(
            read_within(broken, Path::new("x"), Duration::from_secs(5)),
            Published::Refused(_)
        ));
        assert_eq!(calls, 1, "only a file held by another program is waited for");
    }

    #[test]
    fn write_if_replaces_nothing_when_told_not_to() {
        let dir = std::env::temp_dir().join(format!("aurora-write-if-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file");
        std::fs::write(&path, "old").unwrap();
        assert!(!super::write_if(&path, b"new", || false).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(super::write_if(&path, b"new", || true).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// A reader is never shown a partial file. On Windows, opening the file
    /// in the instant another writer's rename replaces it is refused (access
    /// denied) rather than giving old or new bytes: the reader tries again,
    /// as a cache lookup would on its next request.
    fn read_whole(path: &std::path::Path) -> Vec<u8> {
        let mut attempt = 0;
        loop {
            match std::fs::read(path) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 50 => {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                other => return other.expect("read"),
            }
        }
    }

    #[test]
    fn concurrent_writers_publish_whole_files() {
        let root = std::env::temp_dir().join(format!("aurora-atomic-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("directory");
        let target = root.join("asset");
        super::write(&target, &[0; 4096]).expect("initial file");
        std::thread::scope(|scope| {
            for value in 1..8u8 {
                let target = &target;
                scope.spawn(move || {
                    for _ in 0..10 {
                        super::write(target, &[value; 4096]).expect("publish");
                    }
                });
            }
            for _ in 0..80 {
                let bytes = read_whole(&target);
                assert_eq!(bytes.len(), 4096);
                assert!(bytes.iter().all(|v| *v == bytes[0]));
            }
        });
        assert_eq!(std::fs::read_dir(&root).expect("entries").count(), 1);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_write_that_fails_half_way_leaves_the_old_file() {
        use std::io::Write;
        let dir = folder("failed");
        let path = dir.join("file");
        std::fs::write(&path, "old").unwrap();
        let failed = super::publish_from(&path, |file| {
            file.write_all(b"half")?;
            Err(ErrorKind::StorageFull.into())
        });
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_sealed_file_is_written_and_an_old_one_replaced() {
        let dir = folder("sealed");
        let path = dir.join("asset");
        for bytes in ["first", "second"] {
            super::publish_sealed(&path, bytes.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        }
        let nowhere = super::publish_sealed(&dir.join("no folder").join("asset"), b"x");
        assert_eq!(nowhere.unwrap_err().kind(), ErrorKind::NotFound);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_sealed_file_that_could_not_be_finished_is_empty() {
        use std::io::Write;
        let dir = folder("unfinished");
        let path = dir.join("asset");
        let written = super::write_new(&path, |file| {
            file.write_all(b"half")?;
            assert!(super::write_new(&path, |_| Ok(())).is_none(), "one at a time");
            if cfg!(windows) {
                assert!(std::fs::read(&path).is_err() && std::fs::remove_file(&path).is_err());
            }
            Err(ErrorKind::StorageFull.into())
        });
        assert_eq!(written.unwrap().unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        // the next one takes its place
        super::publish_sealed(&path, b"whole").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"whole");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writers_of_the_same_new_sealed_file_leave_a_whole_one() {
        const LEN: usize = 200_000;
        let dir = folder("same");
        for round in 0..20 {
            let path = dir.join(format!("{round}"));
            std::thread::scope(|scope| {
                for value in 1..5u8 {
                    let path = &path;
                    scope.spawn(move || {
                        // (the one that makes the file may be stopped for longer than a
                        // rename waits)
                        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
                        while let Err(e) = super::publish_sealed(path, &[value; LEN]) {
                            assert!(std::time::Instant::now() < until, "publish: {e}");
                        }
                    });
                }
                for _ in 0..200 {
                    // (refused or not there yet: a miss)
                    let Ok(bytes) = std::fs::read(&path) else { continue };
                    assert!(cfg!(not(windows)) || bytes.len() == LEN);
                    assert!(bytes.iter().all(|v| *v == bytes[0]));
                }
            });
            assert_eq!(std::fs::read(&path).unwrap().len(), LEN);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 20);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A handle on `path` that does not share its deletion, as an antivirus
    /// or a backup tool holds the file it reads: Windows refuses a rename
    /// onto the file until the handle is closed.
    #[cfg(windows)]
    fn hold(path: &std::path::Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .expect("holder")
    }

    /// Held for 150 ms, longer than the 31 ms the six attempts of before
    /// lasted: the publication waits for the file instead of losing the save.
    #[cfg(windows)]
    #[test]
    fn a_held_file_is_published_once_released() {
        let dir = std::env::temp_dir().join(format!("aurora-held-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file");
        std::fs::write(&path, "old").unwrap();
        let holder = hold(&path);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                drop(holder);
            });
            super::write(&path, b"new").expect("published once released");
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Past the patience the refusal is returned as it is: the old file is
    /// whole, and the temporary one is still there for `publish_if` to remove.
    #[cfg(windows)]
    #[test]
    fn a_rename_refused_past_the_patience_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("aurora-refused-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, temporary) = (dir.join("file"), dir.join("temporary"));
        std::fs::write(&path, "old").unwrap();
        std::fs::write(&temporary, "new").unwrap();
        let holder = hold(&path);
        let refused = super::rename_within(&temporary, &path, std::time::Duration::ZERO).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&temporary).unwrap(), "new");
        drop(holder);
        super::rename_within(&temporary, &path, std::time::Duration::ZERO).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
