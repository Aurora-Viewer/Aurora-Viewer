//! Where a muffled world sound is heard from: the radio in the next room
//! from the open door, the billboard on a roof from the roof's edge.
//! Aurora's own, with "Muffle sounds behind walls" (Preferences › Sound):
//! the Legacy Viewer pans every sound towards where it is.
//!
//! The occlusion's job (scene/sound_occlusion.rs) finds, for a sound
//! muffled by its straight way, a clearer way around, and reports its
//! first turn from the listener and how far the sound's direction goes
//! there (0..1, by how much clearer that way is). Each frame the sound is
//! panned (or filtered for headphones) from a point at its own distance in
//! a direction between where it is and that turn; its distance gain and
//! Doppler shift stay its own. The turn and the pull glide
//! ([`GLIDE_SECS`]): a sound moves from one doorway to another, and back
//! to where it is when the straight way clears, without a jump.

use glam::Vec3;
use std::collections::HashMap;
use std::time::Instant;

/// Time constant of the glide of a sound's turn and pull (s).
pub const GLIDE_SECS: f32 = 0.25;
/// A pull below this, with no turn reported, is forgotten.
const FORGET: f32 = 1e-3;

/// Where each muffled sound is heard from, by voice.
#[derive(Default)]
pub struct Heard {
    voices: HashMap<u64, Toward>,
    last: Option<Instant>,
}

/// One sound's turn and pull: reported, and as glided so far.
struct Toward {
    target: Option<(Vec3, f32)>,
    point: Vec3,
    pull: f32,
}

impl Heard {
    /// The turn and pull of `voice` reported by the occlusion (none: heard
    /// from where it is again); `at_once`, a new sound starts there (its
    /// object played it again: it was heard from there a moment ago).
    pub fn set(&mut self, voice: u64, target: Option<(Vec3, f32)>, at_once: bool) {
        match (self.voices.get_mut(&voice), target) {
            (Some(t), target) => t.target = target,
            (None, Some((point, pull))) => {
                self.voices.insert(
                    voice,
                    Toward {
                        target: Some((point, pull)),
                        point,
                        pull: if at_once { pull } else { 0.0 },
                    },
                );
            }
            (None, None) => {}
        }
    }

    /// Every sound back to where it is (the occlusion turned off).
    pub fn clear(&mut self) {
        for t in self.voices.values_mut() {
            t.target = None;
        }
    }

    /// The share of the glide done since the last frame (once per frame).
    pub fn step(&mut self, now: Instant) -> f32 {
        let dt = self.last.map_or(0.0, |l| now.saturating_duration_since(l).as_secs_f32());
        self.last = Some(now);
        1.0 - (-dt / GLIDE_SECS).exp()
    }

    /// Where `voice`, at `pos`, is heard from by a listener at `listener`
    /// (a point at its own distance), its turn and pull glided by `k`.
    pub fn apparent(&mut self, voice: u64, listener: Vec3, pos: Vec3, k: f32) -> Vec3 {
        let Some(t) = self.voices.get_mut(&voice) else {
            return pos;
        };
        let (point, pull) = t.target.unwrap_or((t.point, 0.0));
        t.point += (point - t.point) * k;
        t.pull += (pull - t.pull) * k;
        if t.target.is_none() && t.pull < FORGET {
            self.voices.remove(&voice);
            return pos;
        }
        toward(listener, pos, t.point, t.pull)
    }

    /// Only the voices `keep` says are still playing.
    pub fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        self.voices.retain(|v, _| keep(*v));
    }
}

/// The point at the distance of `pos` from `listener`, in a direction
/// `pull` of the way from that of `pos` to that of `turn`.
fn toward(listener: Vec3, pos: Vec3, turn: Vec3, pull: f32) -> Vec3 {
    let to = pos - listener;
    let d = to.length();
    let way = (turn - listener).normalize_or_zero();
    if d < 1e-3 || way == Vec3::ZERO {
        return pos;
    }
    let real = to / d;
    let pull = pull.clamp(0.0, 1.0);
    // (opposite directions: the sound stays where it is)
    let dir = (real * (1.0 - pull) + way * pull).try_normalize().unwrap_or(real);
    listener + dir * d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_sound_is_heard_from_its_turn_as_far_as_it_pulls() {
        let (ear, radio, door) = (Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        // no pull: where it is; full: from the door, at the radio's distance
        assert_eq!(toward(ear, radio, door, 0.0), radio);
        assert!(toward(ear, radio, door, 1.0).distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-4);
        // half: in between, still 10 m away
        let half = toward(ear, radio, door, 0.5);
        assert!((half.length() - 10.0).abs() < 1e-4 && half.x > 1.0 && half.y > 1.0, "{half}");
        // a turn straight behind the sound's way: it stays put
        assert_eq!(toward(ear, radio, Vec3::new(0.0, -3.0, 0.0), 0.5), radio);
    }

    #[test]
    fn the_turn_and_the_pull_glide_and_are_forgotten() {
        let mut heard = Heard::default();
        let (ear, radio, door) = (Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        let start = Instant::now();
        // never reported: where it is
        assert_eq!(heard.apparent(1, ear, radio, 1.0), radio);
        heard.set(1, Some((door, 1.0)), false);
        heard.step(start);
        // the first frame starts where it is, then it swings to the door
        let mut angles = Vec::new();
        for i in 1..=30 {
            let k = heard.step(start + Duration::from_millis(16 * i));
            let at = heard.apparent(1, ear, radio, k);
            angles.push(at.angle_between(radio));
        }
        assert!(angles[0] < 0.2, "{angles:?}");
        assert!(angles.windows(2).all(|w| w[1] >= w[0] - 1e-5), "{angles:?}");
        assert!(*angles.last().unwrap() > 1.2, "{angles:?}");
        // the straight way clears: back to the radio, then forgotten
        heard.set(1, None, false);
        for i in 31..=240 {
            let k = heard.step(start + Duration::from_millis(16 * i));
            heard.apparent(1, ear, radio, k);
        }
        assert!(heard.voices.is_empty());
        assert_eq!(heard.apparent(1, ear, radio, 1.0), radio);
    }

    #[test]
    fn turned_off_or_ended_sounds_go_back_and_are_dropped() {
        let mut heard = Heard::default();
        heard.set(1, Some((Vec3::X, 1.0)), false);
        heard.set(2, Some((Vec3::X, 1.0)), false);
        heard.retain(|v| v == 2);
        assert_eq!(heard.voices.len(), 1);
        heard.clear();
        assert!(heard.voices.values().all(|t| t.target.is_none()));
        // a sound reported clear that was never pulled: nothing kept
        heard.set(3, None, false);
        assert!(!heard.voices.contains_key(&3));
        // a sound its object starts again: from the turn at once
        let (ear, radio, door) = (Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        heard.set(4, Some((door, 1.0)), true);
        assert!(heard.apparent(4, ear, radio, 0.0).distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-4);
    }
}
