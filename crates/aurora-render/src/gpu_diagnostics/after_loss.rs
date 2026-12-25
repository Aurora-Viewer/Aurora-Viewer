//! Whether a device is asked for the pass markers. `AURORA_GPU_MARKERS=1`
//! asks for them, `=0` never does; unset, they turn themselves on after a
//! GPU loss that Vulkan confirmed, for the rest of the session and for the
//! next starts (aurora-viewer's crash/gpu_lost_lately.rs remembers it), so
//! that a repeat loss names its pass. A session with no such loss before it
//! records nothing.
//!
//! The markers need more command pools than the frame has without them, and
//! wgpu takes a pool refused for lack of memory as a lost device. Such a
//! loss is one that Vulkan does not confirm: it never turns the markers on,
//! and on a device where they had turned themselves on it turns them off
//! for good.
use std::sync::atomic::{AtomicU8, Ordering};

/// What the losses so far say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    /// No loss that Vulkan confirmed.
    Idle,
    /// One, in this session or lately.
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
    /// The recording is off for good: nor do the next starts.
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

/// A real loss was checked with Vulkan. Called on the reader thread alone.
pub(super) fn checked(confirmed: bool, by_itself: bool) -> Option<Remember> {
    let (state, remember) = State::load().after(confirmed, by_itself);
    STATE.store(state as u8, Ordering::Release);
    remember
}

/// Whether the next device is asked for the markers, and whether by itself.
pub(super) fn asked() -> (bool, bool) {
    asked_of(std::env::var("AURORA_GPU_MARKERS").ok().as_deref(), State::load())
}

fn asked_of(variable: Option<&str>, state: State) -> (bool, bool) {
    match variable.map(str::trim) {
        Some("1") => (true, false),
        Some("0") => (false, false),
        _ => (state == State::On, state == State::On),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_markers_turn_themselves_on_only_after_a_loss_vulkan_confirmed() {
        // no loss: off, as before
        assert_eq!(asked_of(None, State::Idle), (false, false));
        // out of memory, called a loss by wgpu alone: still off
        assert_eq!(State::Idle.after(false, false), (State::Idle, None));
        assert_eq!(State::Idle.after(true, false), (State::On, Some(Remember::Loss)));
        assert_eq!(asked_of(None, State::On), (true, true));
        // the rest of the session, a later loss included
        assert_eq!(State::On.after(true, true), (State::On, Some(Remember::Loss)));
    }

    #[test]
    fn a_loss_vulkan_did_not_confirm_while_recording_by_itself_ends_the_recording() {
        assert_eq!(State::On.after(false, true), (State::Barred, Some(Remember::Nothing)));
        assert_eq!(asked_of(None, State::Barred), (false, false));
        // no later loss turns it on again, nor remembers it
        assert_eq!(State::Barred.after(true, false), (State::Barred, None));
        // a device opened without them says nothing of the recording
        assert_eq!(State::On.after(false, false), (State::On, None));
    }

    #[test]
    fn the_variable_decides_over_the_losses() {
        for state in [State::Idle, State::On, State::Barred] {
            assert_eq!(asked_of(Some("1"), state), (true, false));
            assert_eq!(asked_of(Some(" 0 "), state), (false, false));
        }
        // any other value is as unset
        assert_eq!(asked_of(Some(""), State::Idle), (false, false));
        assert_eq!(asked_of(Some("yes"), State::On), (true, true));
    }
}
