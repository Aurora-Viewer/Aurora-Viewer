//! Where a muffled world sound is heard from: the radio in the next room
//! from the open door, the billboard on a roof from the roof's edge.
//! Aurora's own, with "Muffle sounds behind walls" (Preferences › Sound):
//! Firestorm pans every sound towards where it is.
//!
//! The occlusion's job (scene/sound_occlusion.rs) finds, for a sound
//! muffled by its straight way, a clearer way around, and reports its
//! first turn from the listener and how far the sound's direction goes
//! there (0..1, by how much clearer that way is). Each frame the sound is
//! panned (or filtered for headphones) from a point at its own distance in
//! a direction between where it is and that turn; its distance gain and
//! Doppler shift stay its own. The turn and the pull glide
//! ([`GLIDE_SECS`]): a sound moves from one doorway to another, and back
//! to where it is when the straight way clears, without a jump. A sound its
//! object plays again (a chant restarted every few seconds) starts from
//! where the last one was heard ([`EMITTER_MEMORY`]), from its first
//! sample: the ear takes a direction from a sound's onset.

use glam::Vec3;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Time constant of the glide of a sound's turn and pull (s).
pub const GLIDE_SECS: f32 = 0.25;
/// A pull below this, with no turn reported, is forgotten.
const FORGET: f32 = 1e-3;
/// Where an object's sound was last heard from is remembered this long,
/// for the next sound it plays.
pub const EMITTER_MEMORY: Duration = Duration::from_secs(10);
/// A turn farther than this from its sound (m) is stale (a region crossing
/// moved the sound, not the turn): a glide from it starts at the new one,
/// and a remembered one is dropped.
const STALE: f32 = 64.0;

/// Where each muffled sound is heard from, by voice.
#[derive(Default)]
pub struct Heard {
    voices: HashMap<u64, Toward>,
    /// The last turn and pull of each emitting object, and when.
    by_emitter: HashMap<Uuid, ((Vec3, f32), Instant)>,
    last: Option<Instant>,
}

/// One sound's turn and pull: reported, and as glided so far.
struct Toward {
    target: Option<(Vec3, f32)>,
    point: Vec3,
    pull: f32,
}

impl Heard {
    /// The turn and pull of `voice`, played by `emitter`, reported by the
    /// occlusion (none: heard from where it is again).
    pub fn set(&mut self, voice: u64, emitter: Uuid, target: Option<(Vec3, f32)>, now: Instant) {
        if !emitter.is_nil() {
            match target {
                Some(t) => {
                    self.by_emitter.insert(emitter, (t, now));
                }
                None => {
                    self.by_emitter.remove(&emitter);
                }
            }
        }
        match (self.voices.get_mut(&voice), target) {
            (Some(t), Some((point, pull))) => {
                if t.point.distance(point) > STALE {
                    t.point = point;
                }
                t.target = Some((point, pull));
            }
            (Some(t), None) => t.target = None,
            (None, Some((point, pull))) => {
                self.voices.insert(
                    voice,
                    Toward {
                        target: Some((point, pull)),
                        point,
                        pull: 0.0,
                    },
                );
            }
            (None, None) => {}
        }
    }

    /// Where a new sound of `emitter`, at `pos`, starts: from where its
    /// last one was heard (within [`EMITTER_MEMORY`]). `voice` keeps it.
    pub fn start(&mut self, voice: u64, emitter: Uuid, listener: Vec3, pos: Vec3, now: Instant) -> Vec3 {
        let Some(&((point, pull), at)) = self.by_emitter.get(&emitter) else {
            return pos;
        };
        if now.saturating_duration_since(at) >= EMITTER_MEMORY || point.distance(pos) > STALE {
            return pos;
        }
        self.voices.insert(
            voice,
            Toward {
                target: Some((point, pull)),
                point,
                pull,
            },
        );
        toward(listener, pos, point, pull)
    }

    /// Forget `voice` without a sound: a tentative `start` whose play
    /// never reached the mixer leaves its voice ID (and turn) free for the
    /// next sound, which may play under the same ID.
    pub fn forget(&mut self, voice: u64) {
        self.voices.remove(&voice);
    }

    /// Every sound back to where it is (the occlusion turned off).
    pub fn clear(&mut self) {
        self.by_emitter.clear();
        for t in self.voices.values_mut() {
            t.target = None;
        }
    }

    /// No sound is heard from elsewhere.
    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    /// The share of the glide done since the last frame (once per frame).
    pub fn step(&mut self, now: Instant) -> f32 {
        self.by_emitter
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < EMITTER_MEMORY);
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
        heard.set(1, Uuid::nil(), Some((door, 1.0)), start);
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
        heard.set(1, Uuid::nil(), None, start);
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
        heard.set(1, Uuid::nil(), Some((Vec3::X, 1.0)), Instant::now());
        heard.set(2, Uuid::nil(), Some((Vec3::X, 1.0)), Instant::now());
        heard.retain(|v| v == 2);
        assert_eq!(heard.voices.len(), 1);
        heard.clear();
        assert!(heard.voices.values().all(|t| t.target.is_none()));
        // a sound reported clear that was never pulled: nothing kept
        heard.set(3, Uuid::nil(), None, Instant::now());
        assert!(!heard.voices.contains_key(&3));
    }

    #[test]
    fn a_sound_played_again_starts_from_where_the_last_was_heard() {
        let mut heard = Heard::default();
        let (ear, radio, door) = (Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        let chant = Uuid::from_u128(7);
        let now = Instant::now();
        heard.set(1, chant, Some((door, 1.0)), now);
        // the next sound of the same object: from the door, from its start
        let at = heard.start(2, chant, ear, radio, now + Duration::from_secs(2));
        assert!(at.distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-4, "{at}");
        assert!(heard.apparent(2, ear, radio, 0.0).distance(at) < 1e-4);
        // another object's: from where it is
        assert_eq!(heard.start(3, Uuid::from_u128(8), ear, radio, now), radio);
        // too long ago, or the turn left far behind (a region crossing)
        assert_eq!(heard.start(4, chant, ear, radio, now + EMITTER_MEMORY), radio);
        assert_eq!(heard.start(5, chant, ear, radio + Vec3::X * 256.0, now), radio + Vec3::X * 256.0);
        // heard from where it is again: forgotten for the next one
        heard.set(2, chant, None, now);
        assert_eq!(heard.start(6, chant, ear, radio, now), radio);
    }

    /// A tentative start whose play was rejected is forgotten: the next
    /// sound reusing that voice ID does not inherit the turn.
    #[test]
    fn a_forgotten_tentative_start_leaves_no_turn_for_the_next_sound() {
        let mut heard = Heard::default();
        let (ear, radio, door) = (Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        let chant = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let now = Instant::now();
        heard.set(1, chant, Some((door, 1.0)), now);
        heard.start(2, chant, ear, radio, now);
        heard.forget(2);
        // another emitter plays under the reused voice ID: from where it is
        assert_eq!(heard.start(2, other, ear, radio, now), radio);
        assert_eq!(heard.apparent(2, ear, radio, 1.0), radio);
        // the chant itself still starts from its turn under a fresh voice
        assert!(heard.start(3, chant, ear, radio, now).distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-4);
    }
}
