//! An audio system in trouble, for the demo and the tests.
//!
//! Windows' audio service can leave a request unanswered for more than a
//! minute, and nobody can have it do so on demand. [`simulate_trouble`] makes
//! `devices.rs`, where every request to the audio system starts, play it.

use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::devices::Direction;

/// What the audio system is made to do ([`simulate_trouble`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTrouble {
    /// It leaves every request unanswered.
    NoAnswer,
    /// It has no microphone.
    NoMicrophone,
    /// It has no output.
    NoOutput,
}

/// The trouble being played, and when it ends.
static PLAYED: Mutex<Option<(AudioTrouble, Instant)>> = Mutex::new(None);

/// Plays `trouble` for `lasting` from now on, for the whole process, in
/// place of the one before; then the audio system is the real one again.
pub fn simulate_trouble(trouble: AudioTrouble, lasting: Duration) {
    *PLAYED.lock() = Some((trouble, Instant::now() + lasting));
}

fn played() -> Option<AudioTrouble> {
    let played = *PLAYED.lock();
    played.filter(|(_, end)| Instant::now() < *end).map(|(trouble, _)| trouble)
}

/// Holds a request about the devices of `dir` while the audio system is
/// played not answering; false when it is played without any of them.
pub(crate) fn answers(dir: Direction) -> bool {
    while played() == Some(AudioTrouble::NoAnswer) {
        std::thread::sleep(Duration::from_millis(20));
    }
    match played() {
        Some(AudioTrouble::NoMicrophone) => dir != Direction::Input,
        Some(AudioTrouble::NoOutput) => dir != Direction::Output,
        _ => true,
    }
}
