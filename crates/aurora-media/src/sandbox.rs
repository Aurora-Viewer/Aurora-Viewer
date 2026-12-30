//! Linux: a web page only runs inside Chromium's sandbox, and within a
//! memory limit.
//!
//! The browser of the Second Life viewer and of Firestorm runs without the
//! sandbox on Linux: Dullahan
//! (`dullahan_impl.cpp`, up to 1.50) switches it off unless `chrome-sandbox`,
//! next to SLPlugin, belongs to root and has the setuid bit, which no
//! archive unpacked by the user can bring. Chromium itself has not needed
//! that file since it uses user namespaces, nor does the Dullahan of Aurora's
//! own pack (`packaging/media-plugins`). So here:
//!
//! 1. [`ready`], before the start: do user namespaces work, with the rights
//!    inside them? Ubuntu since 23.10 lets a program create one and refuses
//!    the rights. If not, and without the root-owned file, no browser starts.
//! 2. [`Watch`], after the start: the first page is asked only once a helper
//!    of the browser was seen behind the sandbox (`MediaPlugin::idle`): its
//!    storage service, up before any page, from the same zygote as the page
//!    processes. A browser that runs without it is ended before it has
//!    loaded anything, whatever folder the plugins came from.
//! 3. [`Watch`], as long as the browser runs: every page process is looked
//!    at, also those of later pages and frames. One outside the sandbox ends
//!    the browser.
//! 4. [`Watch`] and [`limit_memory`]: one page cannot take the computer's
//!    memory. The watch ends a page when one of its processes reaches
//!    [`PROCESS_LIMIT`], or all of them together [`PAGE_LIMIT`], and the
//!    resident is told. For a page faster than the watch, the kernel refuses
//!    each process more than [`KERNEL_LIMIT`].

use std::ffi::CStr;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const MIB: u64 = 1024 * 1024;
/// The data a page process may hold. Under 1 GB an ordinary page no longer
/// loads after a greedy one.
const PROCESS_LIMIT: u64 = 2048 * MIB;
/// The memory all the processes of one page's browser may hold together.
const PAGE_LIMIT: u64 = 3072 * MIB;
/// `RLIMIT_DATA` of every process of the browser. Chromium already fails an
/// allocation at about 70 % of it, so it stays well above [`PROCESS_LIMIT`]:
/// the watch comes first.
const KERNEL_LIMIT: u64 = 4096 * MIB;
/// How often the watch looks: often until the sandbox was seen, then as
/// often as a page that fills the memory (under 1 GB a second) needs.
const LOOK_FIRST: Duration = Duration::from_millis(100);
const LOOK: Duration = Duration::from_millis(500);
/// A browser not seen behind its sandbox after this long is ended.
const SANDBOX_TIMEOUT: Duration = Duration::from_secs(60);
/// A page process sets its system call filter as it starts, before it has read
/// anything of the page. One without it for this long never will.
const FILTER_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether a browser started from `plugin_dir` will have its sandbox.
pub(crate) fn ready(plugin_dir: &Path) -> bool {
    // the file itself: a link does not count
    let helper = plugin_dir.join("chrome-sandbox").symlink_metadata();
    helper.is_ok_and(|m| m.is_file() && is_setuid_root(&m)) || namespaces_work()
}

/// What Dullahan asks of `chrome-sandbox`.
fn is_setuid_root(m: &std::fs::Metadata) -> bool {
    m.uid() == 0 && m.gid() == 0 && m.mode() & libc::S_ISUID != 0
}

/// Whether Chromium can build its sandbox from user namespaces here, asked
/// once per run.
fn namespaces_work() -> bool {
    static WORK: OnceLock<bool> = OnceLock::new();
    *WORK.get_or_init(|| {
        // SAFETY: geteuid has no precondition.
        let root = unsafe { libc::geteuid() } == 0;
        // Chromium refuses to run as root with its sandbox
        let work = !root && try_namespaces();
        if !work {
            log::warn!("media: this system does not let Chromium start its sandbox: no web page will be shown");
        }
        work
    })
}

/// What the check writes, made before its child process starts.
type Writes = [(&'static CStr, String); 3];

/// The steps Chromium takes (`Credentials::CanCreateProcessInNewUserNS`,
/// then the zygote's own namespaces and `chroot`), in a child process that
/// ends at once. The child borrows the viewer's memory, as `posix_spawn`'s
/// does: a fork would copy the page tables of a viewer of several GB, a slow
/// frame (67 ms at 4 GB). It shares the viewer's open files too: with a copy
/// of its own it would close them all as it ends, and closing the file of an
/// AMD card waits for the frames the card still draws.
fn try_namespaces() -> bool {
    // SAFETY: getuid and getgid have no precondition.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut writes: Writes = [
        (c"/proc/self/setgroups", "deny".to_owned()),
        (c"/proc/self/uid_map", format!("{uid} {uid} 1")),
        (c"/proc/self/gid_map", format!("{gid} {gid} 1")),
    ];
    let mut stack = vec![0u128; 4096];
    let mut status = 0;
    // SAFETY: with CLONE_VFORK this thread waits until the child has ended,
    // so `stack` and `writes` outlive it; the child runs on `stack` (it grows
    // down from its end, 16-byte aligned) and calls only async-signal-safe
    // functions; no signal handler runs in it, all being blocked meanwhile.
    // In the table of open files it shares with the running threads
    // (CLONE_FILES) it closes only what it opened there itself.
    unsafe {
        let mut all: libc::sigset_t = std::mem::zeroed();
        let mut before: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
        let child = libc::clone(
            take_steps,
            stack.as_mut_ptr_range().end.cast(),
            libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_FILES | libc::SIGCHLD,
            (&raw mut writes).cast(),
        );
        libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
        if child < 0 {
            return false;
        }
        while libc::waitpid(child, &mut status, 0) == -1 {
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return false;
            }
        }
    }
    libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
}

/// The child of [`try_namespaces`]: its exit status is 0 when every step
/// was allowed.
extern "C" fn take_steps(writes: *mut libc::c_void) -> libc::c_int {
    // SAFETY: `writes` is the caller's `Writes`, alive while it waits; the
    // calls take nothing but its strings and constants.
    unsafe {
        let mut ok = libc::unshare(libc::CLONE_NEWUSER) == 0;
        for (path, text) in &*writes.cast::<Writes>() {
            if !ok {
                break;
            }
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            ok = fd >= 0 && libc::write(fd, text.as_ptr().cast(), text.len()) == text.len() as isize;
            if fd >= 0 {
                libc::close(fd);
            }
        }
        ok = ok && libc::unshare(libc::CLONE_NEWPID | libc::CLONE_NEWNET) == 0 && libc::chroot(c"/proc/self/fdinfo".as_ptr()) == 0;
        libc::c_int::from(!ok)
    }
}

/// Hold the process `pid`, and every process it will start, to
/// [`KERNEL_LIMIT`]. SLPlugin loads CEF only when asked to, over the
/// connection it has yet to open: no process of the browser is there yet.
pub(crate) fn limit_memory(pid: u32) {
    let limit = libc::rlimit {
        rlim_cur: KERNEL_LIMIT,
        rlim_max: KERNEL_LIMIT,
    };
    // SAFETY: `limit` lives through the call; the old limit is not asked.
    if unsafe { libc::prlimit(pid as libc::pid_t, libc::RLIMIT_DATA, &limit, std::ptr::null_mut()) } != 0 {
        log::warn!("media: no memory limit on the browser: {}", std::io::Error::last_os_error());
    }
}

/// End every process of the browser started as `pid`, which leads their
/// process group (`PluginProcess::launch`) and was not waited for yet.
pub(crate) fn kill_group(pid: u32) {
    if let Ok(group @ 2..) = libc::pid_t::try_from(pid) {
        // SAFETY: kill has no precondition; the group is the plugin's own.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
}

/// What the watch has seen of a page's browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Seen {
    /// Its helpers are not all there yet.
    Starting,
    /// A helper runs behind the sandbox.
    Sandboxed,
    /// The browser runs without its sandbox.
    Open,
    /// The page takes too much memory.
    Greedy,
    /// The plugins switched the sandbox off, as those older than Aurora's
    /// pack 4 do.
    SwitchedOff,
}

struct Watched {
    /// SLPlugin: the leader of the browser's process group.
    pid: u32,
    since: Instant,
    seen: AtomicU8,
}

/// The browsers watched, and whether the thread that looks at them runs.
struct Watches {
    pages: Vec<Arc<Watched>>,
    running: bool,
}

static WATCHES: Mutex<Watches> = Mutex::new(Watches {
    pages: Vec::new(),
    running: false,
});

/// Watches one page's browser while it lives, on a thread all pages share,
/// which ends with the last of them.
pub(crate) struct Watch(Arc<Watched>);

impl Watch {
    pub(crate) fn start(pid: u32) -> Watch {
        let page = Arc::new(Watched {
            pid,
            since: Instant::now(),
            seen: AtomicU8::new(Seen::Starting as u8),
        });
        let mut all = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
        if !all.running {
            match std::thread::Builder::new().name("aurora-media-watch".into()).spawn(watch) {
                Ok(_) => all.running = true,
                Err(e) => {
                    // nobody would look: as good as not sandboxed
                    log::warn!("media: no thread to watch the browser: {e}");
                    page.seen.store(Seen::Open as u8, Ordering::Relaxed);
                }
            }
        }
        all.pages.push(page.clone());
        Watch(page)
    }

    pub(crate) fn seen(&self) -> Seen {
        match self.0.seen.load(Ordering::Relaxed) {
            1 => Seen::Sandboxed,
            2 => Seen::Open,
            3 => Seen::Greedy,
            4 => Seen::SwitchedOff,
            _ => Seen::Starting,
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        WATCHES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pages
            .retain(|w| !Arc::ptr_eq(w, &self.0));
    }
}

fn watch() {
    // the page processes without their filter, and since when
    let mut bare: Vec<(u32, Instant)> = Vec::new();
    loop {
        let pages = {
            let mut all = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
            if all.pages.is_empty() {
                all.running = false;
                return;
            }
            all.pages.clone()
        };
        let groups = process_groups();
        let bare_before = std::mem::take(&mut bare);
        let mut starting = false;
        for page in &pages {
            let before = page.seen.load(Ordering::Relaxed);
            if before > Seen::Sandboxed as u8 {
                continue;
            }
            let helpers: Vec<Helper> = groups
                .iter()
                .filter(|&&(_, group)| group == page.pid)
                .filter_map(|&(pid, _)| Helper::read(pid))
                .collect();
            let mut seen = judge(&helpers, before == Seen::Sandboxed as u8);
            let late = without_filter(&helpers, &bare_before, &mut bare, Instant::now());
            if late || seen == Seen::Starting && page.since.elapsed() > SANDBOX_TIMEOUT {
                seen = Seen::Open;
            }
            starting |= seen == Seen::Starting;
            page.seen.store(seen as u8, Ordering::Relaxed);
        }
        std::thread::sleep(if starting { LOOK_FIRST } else { LOOK });
    }
}

/// Every process of the system with its process group.
fn process_groups() -> Vec<(u32, u32)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| Some((pid, group_in(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)?)))
        .collect()
}

/// `pid (comm) state ppid pgrp …` (proc_pid_stat(5)): the name may hold
/// spaces and parentheses.
fn group_in(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_ascii_whitespace().nth(2)?.parse().ok()
}

/// A process of the browser, as `/proc` describes it to any program of the
/// same user, sandboxed or not.
#[derive(Debug, Default, Clone, PartialEq)]
struct Helper {
    pid: u32,
    /// Chromium's `--type=renderer`: runs pages.
    page: bool,
    /// Started with `--no-sandbox`.
    no_sandbox: bool,
    /// How many process namespaces deep (`NSpid`).
    depth: usize,
    /// Its system calls go through a filter (`Seccomp: 2`).
    filtered: bool,
    /// What `RLIMIT_DATA` counts (`VmData`).
    data: u64,
    /// The memory it holds of its own or shares with the others, in use or
    /// swapped out.
    held: u64,
}

impl Helper {
    fn read(pid: u32) -> Option<Helper> {
        let command = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        Some(Helper::parse(pid, &command, &status))
    }

    fn parse(pid: u32, command: &[u8], status: &str) -> Helper {
        // a helper forked by Chromium's zygote writes its command line anew,
        // with spaces
        let has = |switch: &[u8]| command.split(|b| *b == 0 || *b == b' ').any(|arg| arg == switch);
        let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')).unwrap_or("");
        let kib = |name: &str| {
            field(name)
                .split_ascii_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        Helper {
            pid,
            page: has(b"--type=renderer"),
            no_sandbox: has(b"--no-sandbox"),
            depth: field("NSpid").split_ascii_whitespace().count(),
            filtered: field("Seccomp").trim() == "2",
            data: kib("VmData"),
            held: kib("RssAnon") + kib("RssShmem") + kib("VmSwap"),
        }
    }
}

/// What the browser's processes say. `sandboxed`: one was seen behind the
/// sandbox before.
fn judge(helpers: &[Helper], sandboxed: bool) -> Seen {
    // SLPlugin itself is never behind it: the shallowest. Without it the
    // browser is ending.
    let outside = helpers.iter().filter(|h| !h.page).map(|h| h.depth).min().unwrap_or(0);
    let behind = |h: &Helper| h.filtered && h.depth > outside;
    if helpers.iter().any(|h| h.no_sandbox) {
        Seen::SwitchedOff
    } else if helpers.iter().any(|h| h.page && h.depth <= outside) {
        Seen::Open
    } else if helpers.iter().any(|h| h.page && h.data >= PROCESS_LIMIT) || helpers.iter().map(|h| h.held).sum::<u64>() >= PAGE_LIMIT {
        Seen::Greedy
    } else if sandboxed || helpers.iter().any(behind) {
        Seen::Sandboxed
    } else {
        Seen::Starting
    }
}

/// Whether a page process has gone without its filter for
/// [`FILTER_TIMEOUT`]. Those without it now are added to `bare`, each with
/// the time it has in `before`.
fn without_filter(helpers: &[Helper], before: &[(u32, Instant)], bare: &mut Vec<(u32, Instant)>, now: Instant) -> bool {
    let mut late = false;
    for h in helpers.iter().filter(|h| h.page && !h.filtered) {
        let since = before.iter().find(|(pid, _)| *pid == h.pid).map_or(now, |(_, since)| *since);
        late |= now.saturating_duration_since(since) > FILTER_TIMEOUT;
        bare.push((h.pid, since));
    }
    late
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    const RENDERER: &[u8] = b"/pack/dullahan_host --type=renderer --lang=en\0";

    fn status(nspid: &str, seccomp: u8, data_kib: u64, held_kib: u64) -> String {
        format!(
            "Name:\tdullahan_host\nPid:\t412\nNSpid:\t{nspid}\nVmData:\t{data_kib} kB\nRssAnon:\t{held_kib} kB\nRssFile:\t900000 kB\nRssShmem:\t0 kB\nVmSwap:\t0 kB\nSeccomp:\t{seccomp}\n"
        )
    }

    fn plugin() -> Helper {
        Helper::parse(400, b"/pack/SLPlugin\x0040000\0", &status("400", 0, 200_000, 90_000))
    }

    #[test]
    fn a_page_is_asked_only_once_a_helper_is_behind_the_sandbox() {
        assert_eq!(judge(&[], false), Seen::Starting);
        assert_eq!(judge(&[plugin()], false), Seen::Starting);
        // Chromium's zygote has namespaces of its own but no filter
        let zygote = Helper::parse(410, b"/pack/dullahan_host\0--type=zygote\0", &status("410\t1", 0, 9_000, 9_000));
        assert_eq!(judge(&[plugin(), zygote.clone()], false), Seen::Starting);
        // the network service has a filter, or nothing, outside of them
        const NETWORK: &[u8] = b"/pack/dullahan_host --type=utility --utility-sub-type=network.mojom.NetworkService";
        let network = Helper::parse(414, NETWORK, &status("414", 2, 90_000, 40_000));
        assert_eq!(judge(&[plugin(), zygote.clone(), network.clone()], false), Seen::Starting);
        // the storage service, its filter not up yet, then up
        const STORAGE: &[u8] = b"/pack/dullahan_host --type=utility --utility-sub-type=storage.mojom.StorageService";
        let early = Helper::parse(412, STORAGE, &status("412\t3", 0, 90_000, 40_000));
        assert_eq!(judge(&[plugin(), zygote.clone(), network.clone(), early], false), Seen::Starting);
        let storage = Helper::parse(412, STORAGE, &status("412\t3", 2, 90_000, 40_000));
        assert_eq!(judge(&[plugin(), zygote, network, storage], false), Seen::Sandboxed);
        // seen once, it stays so
        assert_eq!(judge(&[plugin()], true), Seen::Sandboxed);
    }

    #[test]
    fn a_browser_without_its_sandbox_is_seen_from_its_first_helper() {
        for command in [
            &b"/pack/dullahan_host\0--type=zygote\0--no-sandbox\0"[..],
            b"/pack/dullahan_host --type=renderer --no-sandbox --lang=en\0",
        ] {
            let helper = Helper::parse(410, command, &status("410", 0, 9_000, 9_000));
            assert_eq!(judge(&[plugin(), helper.clone()], false), Seen::SwitchedOff);
            assert_eq!(judge(&[plugin(), helper], true), Seen::SwitchedOff);
        }
        // --no-zygote-sandbox is another switch, always there
        let zygote = Helper::parse(
            410,
            b"/pack/dullahan_host\0--type=zygote\0--no-zygote-sandbox\0",
            &status("410", 0, 9_000, 9_000),
        );
        assert_eq!(judge(&[plugin(), zygote], false), Seen::Starting);
    }

    #[test]
    fn a_greedy_page_is_ended_alone_or_with_its_frames() {
        let page = |data_mib: u64, held_mib: u64| Helper::parse(412, RENDERER, &status("412\t3", 2, data_mib * 1024, held_mib * 1024));
        assert_eq!(judge(&[plugin(), page(2000, 1700)], true), Seen::Sandboxed);
        assert_eq!(judge(&[plugin(), page(2050, 1700)], true), Seen::Greedy);
        // its processes together: frames of several sites, or shared memory
        assert_eq!(judge(&[plugin(), page(1000, 900), page(1000, 900)], true), Seen::Sandboxed);
        assert_eq!(judge(&[plugin(), page(1500, 1500), page(1500, 1500)], true), Seen::Greedy);
        // what another process than a page reserves is not the page's
        let main = Helper::parse(400, b"/pack/SLPlugin\x0040000\0", &status("400", 0, 2_900_000, 90_000));
        assert_eq!(judge(&[main, page(300, 200)], true), Seen::Sandboxed);
    }

    #[test]
    fn a_group_is_read_past_any_process_name() {
        assert_eq!(group_in("412 (dullahan_host) S 400 398 398 0 -1"), Some(398));
        assert_eq!(group_in("412 (a) b) (c) R 400 7 398 0 -1"), Some(7));
        assert_eq!(group_in("412"), None);
        let own = std::process::id();
        // SAFETY: getpgrp has no precondition.
        let group = unsafe { libc::getpgrp() } as u32;
        assert!(process_groups().contains(&(own, group)));
        assert!(Helper::read(own).is_some_and(|h| h.depth >= 1 && h.held > 0 && !h.page));
    }

    #[test]
    fn every_page_process_is_looked_at_not_only_the_first() {
        let page = |nspid: &str, filter: u8| Helper::parse(431, RENDERER, &status(nspid, filter, 300_000, 200_000));
        assert_eq!(judge(&[plugin(), page("431\t7", 2)], true), Seen::Sandboxed);
        // a later one outside the namespaces
        assert_eq!(judge(&[plugin(), page("431", 2)], true), Seen::Open);
        // one without its filter: as it starts, then for too long
        let (start, helpers) = (Instant::now(), [plugin(), page("431\t7", 0)]);
        let (mut first, mut then) = (Vec::new(), Vec::new());
        assert!(!without_filter(&helpers, &[], &mut first, start));
        assert_eq!(first, [(431, start)]);
        assert!(!without_filter(&helpers, &first, &mut then, start + FILTER_TIMEOUT));
        assert_eq!(then, first, "since it was first seen");
        assert!(without_filter(&helpers, &then, &mut Vec::new(), start + FILTER_TIMEOUT + LOOK));
        let mut none = Vec::new();
        assert!(!without_filter(
            &[plugin(), page("431\t7", 2)],
            &then,
            &mut none,
            start + FILTER_TIMEOUT + LOOK
        ));
        assert!(none.is_empty(), "its filter came");
    }

    #[test]
    fn a_page_process_left_by_an_ended_plugin_says_nothing() {
        let page = Helper::parse(431, RENDERER, &status("431\t7", 2, 300_000, 200_000));
        assert_eq!(judge(&[page], true), Seen::Sandboxed);
    }

    #[test]
    fn only_a_root_owned_file_stands_for_the_namespaces() {
        let dir = std::env::temp_dir().join(format!("aurora-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("chrome-sandbox");
        std::fs::write(&helper, b"as unpacked").unwrap();
        assert!(!is_setuid_root(&helper.metadata().unwrap()));
        assert_eq!(ready(&dir), namespaces_work(), "a file of ours does not count");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A connection whose other end is closed is over at once, unless the
    /// check's process holds a copy of that end. In a test process of its
    /// own: a program another test starts holds copies for a moment too.
    #[test]
    fn the_check_takes_no_copy_of_the_open_files() {
        const ALONE: &str = "AURORA_TEST_SANDBOX_FILES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "sandbox::tests::the_check_takes_no_copy_of_the_open_files",
                    "--exact",
                    "--nocapture",
                ])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let out = String::from_utf8_lossy(&run.stdout);
            assert!(
                run.status.success() && out.contains("1 passed"),
                "{out}\n{}",
                String::from_utf8_lossy(&run.stderr)
            );
            return;
        }
        let (mut tried, mut held) = (0, 0);
        std::thread::scope(|scope| {
            let checks = scope.spawn(|| {
                for _ in 0..200 {
                    try_namespaces();
                }
            });
            while !checks.is_finished() {
                let (mut reader, writer) = UnixStream::pair().unwrap();
                reader.set_nonblocking(true).unwrap();
                drop(writer);
                tried += 1;
                held += u32::from(reader.read(&mut [0]).is_err());
            }
        });
        assert_eq!(held, 0, "of {tried}");
    }

    #[test]
    fn a_process_started_by_the_viewer_gets_the_limit() {
        let mut child = std::process::Command::new("sleep").arg("20").spawn().expect("sleep");
        limit_memory(child.id());
        let limits = std::fs::read_to_string(format!("/proc/{}/limits", child.id())).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let line = limits.lines().find(|l| l.starts_with("Max data size")).unwrap();
        let set: Vec<&str> = line.split_ascii_whitespace().skip(3).take(2).collect();
        assert_eq!(set, [KERNEL_LIMIT.to_string(), KERNEL_LIMIT.to_string()]);
    }

    #[test]
    fn a_group_is_ended_whole() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & wait"])
            .process_group(0)
            .spawn()
            .expect("sh");
        let members = |group: u32| process_groups().iter().filter(|&&(_, g)| g == group).count();
        let deadline = Instant::now() + Duration::from_secs(5);
        while members(child.id()) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(members(child.id()), 2);
        kill_group(child.id());
        let _ = child.wait();
        while members(child.id()) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(members(child.id()), 0);
    }
}
