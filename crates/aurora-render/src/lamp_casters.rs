//! Which of the frame's lights cast traced shadows, and how much
//! (rt_shadows.rs `Lights`, shaders/rt_lights.wgsl).
//!
//! Preferences' "Lights that cast shadows" is a number: 8 with the Low ray
//! tracing quality, 16 with Medium. The others light through walls. Taken as
//! the first of the frame's list, another set at every step of the camera,
//! each lamp that joined or left them gained or lost its shadows in one
//! frame: single lamps of a room brightened and dimmed as one walked.
//!
//! Each lamp has a share of its shadow instead, which goes from 0 to 1 and
//! back over [`FADE`]. It weighs the lamp in what the tracer draws and in
//! what the shading takes of the traced share (common.wgsl `shared_light`),
//! the two together: a lamp at 0 weighs nothing in the share, so it leaves it
//! without a step, in the history the share is averaged over as well.
//!
//! A light that takes light away (`PointLight::takes_light`) casts no traced
//! shadow, and takes no lamp's place. A pixel has one share for all its lamps:
//! with such a light in it, their shadows would show in its darkness and its
//! own in their light. It has the shadow of its map, or goes through walls.
//!
//! The Second Life viewer shadows no point light. Its shadowed projectors
//! fade in and out the same way (pipeline.cpp, RenderShadowDetail).

use std::collections::HashMap;
use std::time::Instant;

use glam::Vec4;

use crate::types::PointLight;

/// The most lights of the frame's list (common.wgsl `Frame::lights`).
const MOST: usize = 64;
/// Seconds a lamp's shadow takes to come or go, as a projector's map.
const FADE: f32 = 1.0;
/// `AURORA_LAMP_FADE=0`: as before, the first lamps of the list cast and no
/// other, from one frame to the next.
fn fades() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_LAMP_FADE").map_or(true, |v| v.trim() != "0"))
}

/// The longest step of the fade (s): a frame that hung does not end it.
const LONGEST_STEP: f32 = 0.1;

#[derive(Clone, Copy)]
struct Held {
    cast: f32,
    /// Its light reached the view.
    shown: bool,
}

pub(crate) struct LampCasters {
    /// By what each lamp shines from (`PointLight::source_id`).
    held: HashMap<u32, Held>,
    before: HashMap<u32, Held>,
    casts: [f32; MOST],
    /// The frame's list may have more lamps than [`MOST`], now or soon
    /// (`FrameParams::lights_long`).
    longer: bool,
    at: Option<Instant>,
}

impl Default for LampCasters {
    fn default() -> Self {
        LampCasters {
            held: HashMap::new(),
            before: HashMap::new(),
            casts: [0.0; MOST],
            longer: false,
            at: None,
        }
    }
}

/// How many of `lamps` cast in a list that may grow past [`MOST`], of whose
/// shares they have `room`. A lamp past those has none, so one whose shadow
/// comes or goes there would do it in one frame: before the shares are all
/// taken, the last that keep a shadow ([`kept`]) are well before their end.
fn casting(lamps: usize, most: usize, room: usize) -> usize {
    if lamps > room - room / 16 {
        most.min(room - room / 4)
    } else {
        most
    }
}

/// How far past `most` a lamp that casts keeps its shadow: two lamps about as
/// near do not trade it back and forth.
fn kept(most: usize) -> usize {
    most + (most / 4).max(2)
}

impl LampCasters {
    /// The shares of the frame's `lamps`, in their order (the lamps in view
    /// first, then the nearest), of which `most` cast; `planes` are the
    /// view's (`gpu_cull::view_planes`), `longer` whether there may be more
    /// than [`MOST`] of them in the next frames.
    pub fn update(&mut self, lamps: &[PointLight], longer: bool, most: usize, planes: &[Vec4; 6], now: Instant) {
        let dt = self.at.map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32());
        self.at = Some(now);
        self.longer = longer;
        if fades() {
            self.step(lamps, most, planes, dt.min(LONGEST_STEP));
        } else {
            self.still(lamps, most);
        }
    }

    fn step(&mut self, lamps: &[PointLight], most: usize, planes: &[Vec4; 6], dt: f32) {
        std::mem::swap(&mut self.held, &mut self.before);
        self.held.clear();
        self.casts = [0.0; MOST];
        // (the lamps before this one, but those that take light away)
        let mut before = 0;
        let taking = lamps.iter().take(MOST).filter(|lamp| lamp.takes_light()).count();
        let most = if self.longer {
            casting(lamps.len() - taking, most, MOST - taking)
        } else {
            most
        };
        for (i, lamp) in lamps.iter().take(MOST).enumerate() {
            let was = self.before.get(&lamp.source_id).copied().filter(|_| lamp.source_id != 0);
            let takes = lamp.takes_light();
            let casts = !takes && (before < most || before < kept(most) && was.is_some_and(|w| w.cast > 0.0));
            before += usize::from(!takes);
            let goal = f32::from(u8::from(casts));
            let cast = match was {
                // (at once: it was at zero on its way there, and gave nothing)
                _ if takes => 0.0,
                // a lamp no one saw has nothing to fade from
                Some(w) if w.shown => w.cast + (goal - w.cast).clamp(-dt / FADE, dt / FADE),
                _ => goal,
            };
            self.casts[i] = cast;
            if lamp.source_id != 0 {
                let shown = planes.iter().all(|p| p.truncate().dot(lamp.position) + p.w >= -lamp.radius);
                self.held.insert(lamp.source_id, Held { cast, shown });
            }
        }
    }

    /// The shares of a still: its first `most` lamps cast, whole. The view's
    /// own are kept for its next frame.
    pub fn still(&mut self, lamps: &[PointLight], most: usize) {
        self.casts = [0.0; MOST];
        let giving = self.casts.iter_mut().zip(lamps).filter(|(_, lamp)| !lamp.takes_light());
        giving.take(most).for_each(|(cast, _)| *cast = 1.0);
    }

    /// No lamp is traced.
    pub fn clear(&mut self) {
        self.held.clear();
        self.casts = [0.0; MOST];
        self.at = None;
    }

    /// The share of its shadow that light `i` of the frame casts.
    pub fn cast(&self, i: usize) -> f32 {
        self.casts.get(i).copied().unwrap_or(0.0)
    }

    /// The frame's lights up to the last that casts.
    pub fn listed(&self) -> usize {
        self.casts.iter().rposition(|&c| c > 0.0).map_or(0, |i| i + 1)
    }

    /// The lights that cast, a bit each: the first 32, then the others.
    pub fn set(&self) -> [u32; 2] {
        let mut set = [0; 2];
        for (i, _) in self.casts.iter().enumerate().filter(|(_, c)| **c > 0.0) {
            set[i / 32] |= 1 << (i % 32);
        }
        set
    }

    /// As the shaders read them (common.wgsl `Frame::light_casts`).
    pub fn uniform(&self) -> [[f32; 4]; MOST / 4] {
        std::array::from_fn(|k| std::array::from_fn(|j| self.casts[k * 4 + j]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    /// Everything with a positive x is in view.
    const PLANES: [Vec4; 6] = [Vec4::X, Vec4::W, Vec4::W, Vec4::W, Vec4::W, Vec4::W];

    fn lamp(id: u32) -> PointLight {
        lamp_at(id, 10.0)
    }

    fn lamp_at(id: u32, x: f32) -> PointLight {
        PointLight {
            position: Vec3::new(x, 0.0, 0.0),
            radius: 1.0,
            color: Vec3::ONE,
            falloff: 0.5,
            projector: None,
            source_radius: 0.0,
            source_id: id,
        }
    }

    fn list(ids: &[u32]) -> Vec<PointLight> {
        ids.iter().map(|&id| lamp(id)).collect()
    }

    #[test]
    fn the_first_lamps_cast_at_once() {
        let mut c = LampCasters::default();
        c.step(&list(&[1, 2, 3, 4, 5, 6]), 2, &PLANES, 0.0);
        assert_eq!(c.casts[..6], [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!((c.listed(), c.set()), (2, [0b11, 0]));
    }

    #[test]
    fn a_lamp_in_view_gains_and_loses_its_shadow_over_the_fade() {
        let mut c = LampCasters::default();
        c.step(&list(&[1, 2, 3, 4, 5, 6]), 2, &PLANES, 0.0);
        // 1 goes to the end of the list, past what keeps a caster; 3 joins
        let next = list(&[2, 3, 4, 5, 6, 1]);
        c.step(&next, 2, &PLANES, 0.25);
        assert_eq!((c.cast(0), c.cast(1), c.cast(5)), (1.0, 0.25, 0.75));
        assert_eq!((c.listed(), c.set()), (6, [0b10_0011, 0]));
        for _ in 0..3 {
            c.step(&next, 2, &PLANES, 0.25);
        }
        assert_eq!((c.cast(1), c.cast(5), c.listed()), (1.0, 0.0, 2));
    }

    #[test]
    fn no_lamp_steps_while_the_order_keeps_changing() {
        let mut c = LampCasters::default();
        let mut last: HashMap<u32, f32> = HashMap::new();
        for frame in 0..400u32 {
            let ids: Vec<u32> = (0..20).map(|k| (k + frame / 7) % 20 + 1).collect();
            c.step(&list(&ids), 4, &PLANES, 0.016);
            for (i, id) in ids.iter().enumerate() {
                let was = last.insert(*id, c.cast(i)).unwrap_or(c.cast(i));
                assert!(
                    (c.cast(i) - was).abs() <= 0.0161,
                    "frame {frame}, lamp {id}: {was} to {}",
                    c.cast(i)
                );
            }
        }
    }

    /// Preferences' Ray tracing lamps "High" has as many cast as have a share:
    /// a lamp that is walked away from, or up to, past the last of those.
    #[test]
    fn no_lamp_steps_at_the_end_of_the_shares() {
        for away in [true, false] {
            let mut c = LampCasters {
                longer: true,
                ..Default::default()
            };
            let mut last: HashMap<u32, f32> = HashMap::new();
            for frame in 0..2000u32 {
                // (100 lamps, one place on every 0.4 s: three of them take longer
                // than the fade)
                let first = if away { 1000 - frame / 25 } else { 1000 + frame / 25 };
                let ids: Vec<u32> = (first..first + 100).collect();
                c.step(&list(&ids), MOST, &PLANES, 0.016);
                for (i, id) in ids.iter().enumerate() {
                    let was = last.insert(*id, c.cast(i)).unwrap_or(c.cast(i));
                    assert!(
                        (c.cast(i) - was).abs() <= 0.0161,
                        "away {away}, frame {frame}, lamp {id} at {i}: {was} to {}",
                        c.cast(i)
                    );
                }
                assert_eq!((c.cast(0), c.cast(MOST - 1)), (1.0, 0.0));
            }
        }
        // (never more lamps than shares: every one casts)
        let mut c = LampCasters::default();
        c.step(&list(&(1..=64).collect::<Vec<_>>()), MOST, &PLANES, 0.0);
        assert_eq!((c.listed(), c.set()), (64, [u32::MAX; 2]));
    }

    /// Nor at the frame a list grows past the shares, or is back within them,
    /// a nearer lamp in it or one less; lights that take light away have some
    /// of the shares and cast none of the shadows.
    #[test]
    fn no_lamp_steps_as_the_list_grows_past_the_shares() {
        for taking in [0, 1, 5, 8] {
            let mut c = LampCasters {
                longer: true,
                ..Default::default()
            };
            let mut last: HashMap<u32, f32> = HashMap::new();
            for frame in 0..2400u32 {
                // (50 lamps, one more every 0.4 s until there are 98, then one
                // less: the nearest)
                let more = (frame / 25).min(96 - frame / 25) as i32;
                let nearer = (1000 - more)..1050;
                let ids: Vec<i32> = (1..=taking).map(|id| -id).chain(nearer).collect();
                c.step(&mixed(&ids), MOST, &PLANES, 0.016);
                for (i, id) in ids.iter().enumerate() {
                    let was = last.insert(id.unsigned_abs(), c.cast(i)).unwrap_or(c.cast(i));
                    assert!(
                        (c.cast(i) - was).abs() <= 0.0161,
                        "{taking} taking, frame {frame}, lamp {id} at {i} of {}: {was} to {}",
                        ids.len(),
                        c.cast(i)
                    );
                }
            }
        }
        // (all of them while there is room)
        let mut c = LampCasters {
            longer: true,
            ..Default::default()
        };
        c.step(&list(&(1..=60).collect::<Vec<_>>()), MOST, &PLANES, 0.0);
        assert_eq!(c.listed(), 60);
        assert_eq!(c.casts[..60], [1.0; 60]);
    }

    #[test]
    fn two_lamps_about_as_near_do_not_trade_their_shadow() {
        let mut c = LampCasters::default();
        c.step(&list(&[1, 2, 3]), 2, &PLANES, 0.0);
        for k in 0..40 {
            let ids = if k % 2 == 0 { [1, 3, 2] } else { [1, 2, 3] };
            c.step(&list(&ids), 2, &PLANES, 0.1);
        }
        assert_eq!(c.casts[..3], [1.0; 3]);
    }

    #[test]
    fn a_lamp_that_was_out_of_view_is_whole_at_once() {
        let mut c = LampCasters::default();
        let behind = [lamp(1), lamp(2), lamp(3), lamp(4), lamp_at(5, -10.0)];
        c.step(&behind, 1, &PLANES, 0.0);
        assert_eq!(c.cast(4), 0.0);
        // the view turns to it: its light comes with its shadow
        c.step(&[lamp(5), lamp(1), lamp(2), lamp(3), lamp(4)], 1, &PLANES, 0.016);
        assert_eq!(c.cast(0), 1.0);
    }

    /// `ids`, those below 0 lights that take light away.
    fn mixed(ids: &[i32]) -> Vec<PointLight> {
        let color = |id: i32| Vec3::splat(id.signum() as f32);
        ids.iter()
            .map(|&id| PointLight {
                color: color(id),
                ..lamp(id.unsigned_abs())
            })
            .collect()
    }

    /// Its shadow is no part of the one share that a pixel's lamps have
    /// (rt_lights.wgsl), and the lamps after it keep theirs.
    #[test]
    fn a_light_below_zero_casts_no_traced_shadow_and_takes_no_place() {
        let lamps = mixed(&[-1, -2, 3, 4, 5]);
        let mut c = LampCasters::default();
        c.step(&lamps, 2, &PLANES, 0.0);
        assert_eq!(c.casts[..5], [0.0, 0.0, 1.0, 1.0, 0.0]);
        assert_eq!((c.listed(), c.set()), (4, [0b1100, 0]));
        c.still(&lamps, 2);
        assert_eq!(c.casts[..5], [0.0, 0.0, 1.0, 1.0, 0.0]);
        assert_eq!(c.casts[5..], [0.0; MOST - 5]);
    }

    /// A light that a film takes through zero: nothing of its shadow is left
    /// in the share once it is below, and it comes back with it by degrees.
    #[test]
    fn a_lamp_that_goes_below_zero_leaves_the_share_at_once() {
        let mut c = LampCasters::default();
        c.step(&mixed(&[1]), 2, &PLANES, 0.0);
        assert_eq!(c.cast(0), 1.0);
        c.step(&mixed(&[-1]), 2, &PLANES, 0.016);
        assert_eq!(c.cast(0), 0.0);
        c.step(&mixed(&[1]), 2, &PLANES, 0.25);
        assert_eq!(c.cast(0), 0.25);
    }

    #[test]
    fn a_still_takes_its_lamps_whole_and_leaves_the_view_its_own() {
        let mut c = LampCasters::default();
        c.step(&list(&[1, 2, 3, 4, 5]), 1, &PLANES, 0.0);
        let next = list(&[5, 2, 3, 4, 1]);
        c.step(&next, 1, &PLANES, 0.25);
        c.still(&next, 1);
        assert_eq!((c.cast(0), c.listed()), (1.0, 1));
        c.step(&next, 1, &PLANES, 0.25);
        assert_eq!((c.cast(0), c.cast(4)), (0.5, 0.5));
    }

    #[test]
    fn the_uniform_and_the_set_hold_the_last_lamp() {
        let mut c = LampCasters::default();
        c.still(&list(&[1; 64]), 64);
        assert_eq!((c.listed(), c.set()), (64, [u32::MAX; 2]));
        assert_eq!(c.uniform()[15][3], 1.0);
        assert_eq!(c.cast(64), 0.0);
        c.clear();
        assert_eq!((c.listed(), c.set()), (0, [0; 2]));
    }
}
