//! Whether a device is asked for the pass markers. `AURORA_GPU_MARKERS=1`
//! asks for them, `=0` never does; unset, they turn themselves on after a
//! GPU loss that Vulkan confirmed, for the rest of the session and for the
//! next starts (aurora-viewer's crash/gpu_lost_lately.rs remembers it), so
//! that a repeat loss can name its pass. That loss turns them off again,
//! for the session and the next starts: its pass is on record (kept for the
//! next reports where the session needs none, crash/gpu_pass_kept.rs), and
//! markers that made a driver lose the device must not do so for ever. The next loss
//! without them turns them on again. A session with no loss before it
//! records nothing.
//!
//! The markers need more command pools than the frame has without them
//! (some 220 MB of system memory on Mesa's RADV, 50 to 110 MB on NVIDIA's
//! Windows driver), and wgpu takes a pool refused for lack of memory as a
//! lost device. So they never turn themselves on while the PC is short of
//! memory ([`set_room_check`]). Vulkan does not confirm such a loss: it
//! never turns the markers on, and on a device where they had turned
//! themselves on it turns them off, for the session and the next starts,
//! until a later session has a loss that Vulkan confirms. Vulkan's word on
//! it takes some two seconds, and the recovery may open the next device
//! sooner: until it is in, they stay off ([`in_doubt`]).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// What the losses so far say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    /// No loss that Vulkan confirmed, or the last one was recorded.
    Idle,
    /// One, in this session or lately, on a device that did not record by
    /// itself.
    On,
    /// Off until the viewer ends: a device that recorded by itself was
    /// lost without Vulkan losing it.
    Barred,
}

static STATE: AtomicU8 = AtomicU8::new(State::Idle as u8);

/// What the crash reporter keeps for the next starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remember {
    /// Vulkan lost the device: the next starts record.
    Loss,
    /// A device that recorded by itself was lost: the next starts do not.
    Nothing,
}

impl State {
    fn load() -> Self {
        match STATE.load(Ordering::Acquire) {
            0 => Self::Idle,
            1 => Self::On,
            _ => Self::Barred,
        }
    }

    /// After a real loss: `confirmed` by Vulkan or not, on a device whose
    /// markers were on `by_itself` or not.
    fn after(self, confirmed: bool, by_itself: bool) -> (Self, Option<Remember>) {
        match (self, confirmed) {
            (Self::Barred, _) => (Self::Barred, None),
            (_, true) if by_itself => (Self::Idle, Some(Remember::Nothing)),
            (_, true) => (Self::On, Some(Remember::Loss)),
            (_, false) if by_itself => (Self::Barred, Some(Remember::Nothing)),
            (state, false) => (state, None),
        }
    }
}

/// A GPU loss of an earlier session is still recent: set once by the crash
/// reporter, before any device opens.
pub fn after_earlier_loss() {
    STATE.store(State::On as u8, Ordering::Release);
}

static ROOM: OnceLock<fn() -> bool> = OnceLock::new();

/// Whether the PC has the memory to spare for the markers, asked before
/// they turn themselves on for a device. Set once by the crash reporter,
/// before any device opens; not set (the reporter did not start), nobody
/// knows, and there is no room.
pub fn set_room_check(room: fn() -> bool) {
    let _ = ROOM.set(room);
}

/// The losses, on devices that recorded by themselves, that Vulkan has not
/// been asked about yet.
static IN_DOUBT: AtomicU32 = AtomicU32::new(0);

/// A device that recorded by itself is lost, a real loss: [`checked`]
/// follows, or never does where the reader is stuck, and the markers stay
/// off. From wgpu's loss callback: it only counts.
pub(super) fn in_doubt() {
    IN_DOUBT.fetch_add(1, Ordering::AcqRel);
}

/// A real loss was checked with Vulkan. Called on the reader thread alone,
/// after [`in_doubt`] where the device recorded by itself.
pub(super) fn checked(confirmed: bool, by_itself: bool) -> Option<Remember> {
    let (state, remember) = State::load().after(confirmed, by_itself);
    STATE.store(state as u8, Ordering::Release);
    if by_itself {
        // after the state, which the next device goes by from here on
        IN_DOUBT.fetch_sub(1, Ordering::AcqRel);
    }
    remember
}

/// Whether the next device is asked for the markers, and whether by itself.
pub(super) fn asked() -> (bool, bool) {
    asked_with(std::env::var("AURORA_GPU_MARKERS").ok().as_deref())
}

/// [`asked`], with the value of `AURORA_GPU_MARKERS`.
pub(super) fn asked_with(variable: Option<&str>) -> (bool, bool) {
    // before the state: `checked` writes it first
    let in_doubt = IN_DOUBT.load(Ordering::Acquire) > 0;
    asked_of(variable, State::load(), || {
        if in_doubt {
            log::info!("GPU pass markers: not turned on, Vulkan has not confirmed the last GPU loss yet");
            return false;
        }
        let room = has_room(ROOM.get());
        if !room {
            log::info!("GPU pass markers: not turned on after a GPU loss, the PC is short of memory");
        }
        room
    })
}

fn has_room(check: Option<&fn() -> bool>) -> bool {
    check.is_some_and(|room| room())
}

fn asked_of(variable: Option<&str>, state: State, room: impl FnOnce() -> bool) -> (bool, bool) {
    match variable.map(str::trim) {
        Some("1") => (true, false),
        Some("0") => (false, false),
        _ => {
            let on = state == State::On && room();
            (on, on)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_markers_turn_themselves_on_only_after_a_loss_vulkan_confirmed() {
        // no loss: off, as before
        assert_eq!(asked_of(None, State::Idle, || true), (false, false));
        // out of memory, called a loss by wgpu alone: still off
        assert_eq!(State::Idle.after(false, false), (State::Idle, None));
        assert_eq!(State::Idle.after(true, false), (State::On, Some(Remember::Loss)));
        assert_eq!(asked_of(None, State::On, || true), (true, true));
        // the rest of the session, also after a loss on a device without
        // them (the PC was short of memory when it opened)
        assert_eq!(State::On.after(true, false), (State::On, Some(Remember::Loss)));
    }

    #[test]
    fn a_loss_recorded_by_itself_ends_the_recording_until_the_next_one() {
        // loss 1, on a device without the markers: they turn on
        let (state, kept) = State::Idle.after(true, false);
        assert_eq!((state, kept), (State::On, Some(Remember::Loss)));
        assert_eq!(asked_of(None, state, || true), (true, true));
        // loss 2, on the device that records: it has its pass, and the
        // markers are off for the session and the next starts
        let (state, kept) = state.after(true, true);
        assert_eq!((state, kept), (State::Idle, Some(Remember::Nothing)));
        assert_eq!(asked_of(None, state, || unreachable!()), (false, false));
        // loss 3, on a device without them: on again
        let (state, kept) = state.after(true, false);
        assert_eq!((state, kept), (State::On, Some(Remember::Loss)));
        assert_eq!(asked_of(None, state, || true), (true, true));
        // asked for by the variable, a loss is not the markers' to answer for
        assert_eq!(asked_of(Some("1"), State::Idle, || true), (true, false));
        assert_eq!(State::On.after(true, false), (State::On, Some(Remember::Loss)));
    }

    #[test]
    fn a_pc_whose_memory_was_never_checked_has_no_room() {
        assert!(!has_room(None));
        let (short, free): (fn() -> bool, fn() -> bool) = (|| false, || true);
        assert!(!has_room(Some(&short)));
        assert!(has_room(Some(&free)));
    }

    #[test]
    fn a_loss_vulkan_did_not_confirm_while_recording_by_itself_ends_the_recording() {
        assert_eq!(State::On.after(false, true), (State::Barred, Some(Remember::Nothing)));
        assert_eq!(asked_of(None, State::Barred, || true), (false, false));
        // no later loss turns it on again, nor remembers it
        assert_eq!(State::Barred.after(true, false), (State::Barred, None));
        // a device opened without them says nothing of the recording
        assert_eq!(State::On.after(false, false), (State::On, None));
    }

    #[test]
    fn a_pc_short_of_memory_records_only_when_told_to() {
        assert_eq!(asked_of(None, State::On, || false), (false, false));
        assert_eq!(asked_of(Some("1"), State::On, || false), (true, false));
        // no loss, or forbidden: the memory is not even read
        assert_eq!(asked_of(None, State::Idle, || unreachable!()), (false, false));
        assert_eq!(asked_of(Some("0"), State::On, || unreachable!()), (false, false));
    }

    #[test]
    fn the_variable_decides_over_the_losses() {
        for state in [State::Idle, State::On, State::Barred] {
            assert_eq!(asked_of(Some("1"), state, || true), (true, false));
            assert_eq!(asked_of(Some(" 0 "), state, || true), (false, false));
        }
        // any other value is as unset
        assert_eq!(asked_of(Some(""), State::Idle, || true), (false, false));
        assert_eq!(asked_of(Some("yes"), State::On, || true), (true, true));
    }
}
