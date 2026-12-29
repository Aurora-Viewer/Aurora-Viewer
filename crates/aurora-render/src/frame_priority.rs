//! Priority of the threads a frame waits for: the main thread, the render
//! thread and those that help them: the pool workers in the frame's parallel
//! loops (frame_par.rs), those that end its command buffers (helpers.rs),
//! those that work out the next one's sea (water_sea.rs) and those that have
//! the driver give its memory to the pages of the textures (textures.rs) and
//! to the meshes (geometry_memory.rs). The voice's threads have it too: they
//! do little, every 10 ms.
//!
//! At normal priority they share the cores with every other program's
//! threads: while a compiler, a browser or another viewer keeps the cores
//! busy, a step of the frame loses its core for a scheduler quantum or
//! more, and a helper preempted in the middle of its chunk holds the main
//! thread with it. The worst frames of the audit of 2026-10-13 were of that
//! kind (`lists`, `r_tessellate`, `sync`, `poses` together, almost entirely
//! off the processor: a 27 ms frame); in the demo on a loaded machine,
//! seconds whose worst frame is 30 to 120 ms with every step off the
//! processor. One step above normal, these threads get a core first when
//! they have work; they sleep between frames (frame limiter, wait for the
//! packet, workers without a loop), so they take nothing from the others
//! then. The workers that make textures and meshes are behind them: level with
//! the other programs where there are only a few, below normal elsewhere
//! (scene/jobs.rs).
//!
//! The wanted priority is global; each thread applies it to itself at its
//! next turn ([`apply`]), so it can change while the viewer runs
//! (AURORA_FRAME_PRIORITY=alt compares both, second after second). A thread
//! has to run to do so, and starts at normal priority, whoever starts it: one
//! made for a single frame first waits behind all that keeps the cores busy.
//! Those that a frame waits for stay from one frame to the next.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

const NORMAL: u8 = 0;
const RAISED: u8 = 1;
/// Not applied yet on this thread.
const UNSET: u8 = u8::MAX;

static WANTED: AtomicU8 = AtomicU8::new(RAISED);

thread_local! {
    static APPLIED: Cell<u8> = const { Cell::new(UNSET) };
}

/// What the viewer asks of the main and the render thread at each of their
/// turns, on top of their priority (the viewer's sys_probe/cores.rs keeps
/// them on the cores it reserves for them); set once at start.
static FRAME_THREAD_TURN: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

pub fn set_frame_thread_turn(turn: fn()) {
    let _ = FRAME_THREAD_TURN.set(turn);
}

/// A turn of the main or the render thread (not of the pool workers that
/// help them).
pub fn frame_thread_turn() {
    if let Some(turn) = FRAME_THREAD_TURN.get() {
        turn();
    }
}

/// Raise (or not) the frame's threads, from their next turn on.
pub fn set_raised(raised: bool) {
    WANTED.store(if raised { RAISED } else { NORMAL }, Ordering::Relaxed);
}

pub fn raised() -> bool {
    WANTED.load(Ordering::Relaxed) == RAISED
}

/// Give the calling thread, one of the frame's or the voice's, the wanted priority if it
/// does not have it yet (a load and a compare when it has).
pub fn apply() {
    let wanted = WANTED.load(Ordering::Relaxed);
    if APPLIED.with(Cell::get) == wanted {
        return;
    }
    APPLIED.with(|a| a.set(wanted));
    set_thread_priority(wanted == RAISED);
}

fn set_thread_priority(raised: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL,
        };
        let priority = if raised {
            THREAD_PRIORITY_ABOVE_NORMAL
        } else {
            THREAD_PRIORITY_NORMAL
        };
        // SAFETY: `GetCurrentThread` returns the calling thread's
        // pseudo-handle, always valid for it; `SetThreadPriority` only
        // reads that handle and an integer.
        unsafe {
            SetThreadPriority(GetCurrentThread(), priority);
        }
    }
    // macOS: Quality of Service steers XNU's scheduler toward P-cores on
    // Apple Silicon and preempts Utility background jobs (scene/jobs.rs)
    // without requiring special privileges.
    #[cfg(target_os = "macos")]
    {
        // <sys/qos.h> ABI constants (stable since macOS 10.10).
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        const QOS_CLASS_DEFAULT: u32 = 0x15;
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        let qos = if raised { QOS_CLASS_USER_INTERACTIVE } else { QOS_CLASS_DEFAULT };
        // SAFETY: `pthread_set_qos_class_self_np` operates only on the
        // calling thread with a valid QoS class constant and relative priority 0.
        unsafe {
            pthread_set_qos_class_self_np(qos, 0);
        }
    }
    // Linux: no raise. A nice value below the process's needs RLIMIT_NICE
    // or CAP_SYS_NICE (neither on a stock desktop); with the default
    // autogroups it would only weigh against the viewer's own threads, not
    // against a compiler or a browser; and every process the raised main
    // thread starts (the media plugin) would inherit it. The background
    // jobs are lowered instead (scene/jobs.rs), which needs no right.
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = raised;
}

/// Normal priority for a background job, for as long as this lives: it holds
/// what other jobs wait for. On a thread below normal, each time the frame or
/// another program takes its core it keeps them all waiting until it has one
/// again.
/// Nothing changes for a thread that is not below normal.
pub(crate) struct AtNormal {
    /// The priority to go back to.
    #[cfg(windows)]
    before: Option<i32>,
}

impl AtNormal {
    pub(crate) fn new() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_NORMAL};
            // SAFETY: `GetCurrentThread` returns the calling thread's
            // pseudo-handle, always valid for it; the two others only read
            // that handle and an integer. (An error of `GetThreadPriority`
            // is above every priority: nothing is changed then.)
            let before = unsafe {
                let before = GetThreadPriority(GetCurrentThread());
                (before < THREAD_PRIORITY_NORMAL && SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL) != 0).then_some(before)
            };
            Self { before }
        }
        // Linux: a thread cannot take back the priority it gave up.
        #[cfg(not(windows))]
        Self {}
    }
}

#[cfg(windows)]
impl Drop for AtNormal {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
        if let Some(before) = self.before {
            // SAFETY: as in `new`.
            unsafe {
                SetThreadPriority(GetCurrentThread(), before);
            }
        }
    }
}

/// AURORA_FRAME_PRIORITY: `normal` keeps the frame's threads at normal
/// priority, `alt` raises them two seconds in three (comparison); anything
/// else, or nothing, raises them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriorityMode {
    Raised,
    Normal,
    Alternate,
}

impl PriorityMode {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("normal" | "0" | "off") => PriorityMode::Normal,
            Some("alt") => PriorityMode::Alternate,
            _ => PriorityMode::Raised,
        }
    }

    pub fn from_env() -> Self {
        Self::parse(std::env::var("AURORA_FRAME_PRIORITY").ok().as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_background_thread_is_at_normal_priority_only_while_others_wait_for_it() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL,
            THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL,
        };
        std::thread::spawn(|| {
            for (own, held) in [
                (THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL),
                (THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL),
                (THREAD_PRIORITY_NORMAL, THREAD_PRIORITY_NORMAL),
                (THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_ABOVE_NORMAL),
            ] {
                // SAFETY: the calling thread's own pseudo-handle, and an integer.
                let now = || unsafe { GetThreadPriority(GetCurrentThread()) };
                // SAFETY: as above.
                assert_ne!(unsafe { SetThreadPriority(GetCurrentThread(), own) }, 0);
                let raised = AtNormal::new();
                assert_eq!(now(), held);
                drop(raised);
                assert_eq!(now(), own);
            }
        })
        .join()
        .expect("thread");
    }

    #[test]
    fn the_mode_is_raised_unless_asked_otherwise() {
        assert_eq!(PriorityMode::parse(None), PriorityMode::Raised);
        assert_eq!(PriorityMode::parse(Some("above")), PriorityMode::Raised);
        assert_eq!(PriorityMode::parse(Some(" normal ")), PriorityMode::Normal);
        assert_eq!(PriorityMode::parse(Some("off")), PriorityMode::Normal);
        assert_eq!(PriorityMode::parse(Some("alt")), PriorityMode::Alternate);
    }

    #[test]
    fn a_thread_applies_the_wanted_priority_once_per_change() {
        // (in a thread of its own: the wanted priority is global, the
        // applied one per thread)
        std::thread::spawn(|| {
            set_raised(true);
            apply();
            assert_eq!(APPLIED.with(Cell::get), RAISED);
            set_raised(false);
            apply();
            assert_eq!(APPLIED.with(Cell::get), NORMAL);
            set_raised(true);
            assert!(raised());
        })
        .join()
        .expect("thread");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_qos_tracks_raised_state() {
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        const QOS_CLASS_DEFAULT: u32 = 0x15;
        unsafe extern "C" {
            fn qos_class_self() -> u32;
        }

        std::thread::spawn(|| {
            set_thread_priority(true);
            // SAFETY: `qos_class_self` queries only the calling thread's QoS class.
            assert_eq!(unsafe { qos_class_self() }, QOS_CLASS_USER_INTERACTIVE);
            set_thread_priority(false);
            // SAFETY: `qos_class_self` queries only the calling thread's QoS class.
            assert_eq!(unsafe { qos_class_self() }, QOS_CLASS_DEFAULT);
        })
        .join()
        .expect("thread");
    }
}
