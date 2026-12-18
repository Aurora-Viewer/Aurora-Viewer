// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/llvisualparam.cpp, llcharacter/llvisualparam.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Progressive shape changes: when another avatar's shape changes (a new
//! AvatarAppearance that is not its first), its visual parameters glide
//! from the old values to the new ones over 0.65 s on a "bouncy" curve
//! that overshoots a little and settles, instead of snapping. Port of
//! LLVOAvatar::processAvatarAppearance (setAnimationTarget),
//! startAppearanceAnimation, idleUpdateAppearanceAnimation, calcMorphAmount
//! and calc_bouncy_animation (indra/newview/llvoavatar.cpp,
//! APPEARANCE_MORPH_TIME) and LLVisualParam::animate
//! (indra/llcharacter/llvisualparam.cpp), originally LGPL 2.1.
//!
//! The Legacy Viewer animates every avatar but its own; Aurora only those
//! within [`RANGE`] of the agent (a farther one snaps, as its change is
//! hardly seen there): each step rebuilds the avatar's skeleton and the
//! morphed geometry of its visible system body parts, about 0.1 ms of the
//! main thread per avatar and frame during the glide (21 avatars at once
//! in AURORA_DEMO_SHAPE_MORPH: +1.5 ms on the seconds they glide, dev
//! build, worst frames unchanged).

use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

/// APPEARANCE_MORPH_TIME (llvoavatar.cpp).
pub const MORPH_SECS: f32 = 0.65;
/// Avatars farther than this from the agent (m) take a new shape at once.
pub const RANGE: f32 = 32.0;

/// calc_bouncy_animation (llvoavatar.cpp): 0 at 0 and 1 at 1; on the way
/// it first steps back a little (-12 % near 0.2), then past the target
/// (+12 % near 0.6), then settles.
pub fn bouncy(x: f32) -> f32 {
    -(x * std::f32::consts::PI * 2.5 - std::f32::consts::FRAC_PI_2).cos() * (0.4 - x * 0.1) + x * 1.3
}

fn value(a: u8, b: u8, f: f32) -> u8 {
    let a = f32::from(a);
    (a + (f32::from(b) - a) * f).round().clamp(0.0, 255.0) as u8
}

/// The parameters `t` seconds into a change from `from` to `to`, kept in
/// the parameters' range (LLVisualParam::setWeight clamps to it).
pub fn blend(from: &[u8], to: &[u8], t: f32, out: &mut Vec<u8>) {
    let f = bouncy((t / MORPH_SECS).clamp(0.0, 1.0));
    out.clear();
    out.extend(to.iter().enumerate().map(|(i, &b)| value(from.get(i).copied().unwrap_or(b), b, f)));
}

struct Tween {
    from: Vec<u8>,
    to: Vec<u8>,
    started: Instant,
    shown: Vec<u8>,
    // Empty for dense changes and for appearances too long for byte indices.
    changed: Vec<u8>,
}

impl Tween {
    fn advance(&mut self, secs: f32, next: &mut Vec<u8>) -> bool {
        if self.changed.is_empty() {
            blend(&self.from, &self.to, secs, next);
            if *next == self.shown {
                return false;
            }
            std::mem::swap(&mut self.shown, next);
            return true;
        }
        let f = bouncy((secs / MORPH_SECS).clamp(0.0, 1.0));
        let mut moved = false;
        for &channel in &self.changed {
            let i = usize::from(channel);
            let v = value(self.from[i], self.to[i], f);
            moved |= self.shown[i] != v;
            self.shown[i] = v;
        }
        moved
    }
}

/// The avatars whose shape is gliding, and a counter per avatar that moves
/// at each step (added to its appearance generation, so the scene rebuilds
/// its skeleton and morphs).
#[derive(Default)]
pub struct ShapeTweens {
    tweens: HashMap<Uuid, Tween>,
    steps: HashMap<Uuid, u64>,
}

impl ShapeTweens {
    /// A change of `avatar`'s shape from `from` (what it shows now) to `to`.
    pub fn start(&mut self, avatar: Uuid, from: Vec<u8>, to: Vec<u8>, now: Instant) {
        if from == to || from.len() != to.len() {
            self.tweens.remove(&avatar);
            return;
        }
        // Most edits move just a few sliders. Keep their indices once,
        // falling back to a linear pass when many parameters change.
        let mut changed = Vec::new();
        if from.len() <= 256 {
            for (i, (a, b)) in from.iter().zip(&to).enumerate() {
                if a != b {
                    if changed.len() >= from.len() / 2 {
                        changed.clear();
                        break;
                    }
                    changed.push(i as u8);
                }
            }
        }
        self.tweens.insert(
            avatar,
            Tween {
                changed,
                shown: from.clone(),
                from,
                to,
                started: now,
            },
        );
        *self.steps.entry(avatar).or_default() += 1;
    }

    /// What `avatar` shows while it glides.
    pub fn shown(&self, avatar: &Uuid) -> Option<&[u8]> {
        self.tweens.get(avatar).map(|t| t.shown.as_slice())
    }

    pub fn generation(&self, avatar: &Uuid) -> u64 {
        self.steps.get(avatar).copied().unwrap_or(0)
    }

    pub fn active(&self) -> bool {
        !self.tweens.is_empty()
    }

    /// One frame: every gliding avatar moves on; the finished ones show
    /// their new shape.
    pub fn step(&mut self, now: Instant) {
        let steps = &mut self.steps;
        let mut next = Vec::new();
        self.tweens.retain(|id, t| {
            let secs = now.saturating_duration_since(t.started).as_secs_f32();
            if secs >= MORPH_SECS {
                *steps.entry(*id).or_default() += 1;
                return false;
            }
            if t.advance(secs, &mut next) {
                *steps.entry(*id).or_default() += 1;
            }
            true
        });
    }

    /// A change that lands at once: no glide left to show.
    pub fn cancel(&mut self, avatar: &Uuid) {
        self.tweens.remove(avatar);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_bouncy_curve_starts_overshoots_and_settles_as_the_legacy_one() {
        assert!(bouncy(0.0).abs() < 1e-6);
        assert!((bouncy(1.0) - 1.0).abs() < 1e-5);
        let peak = (0..=100).map(|i| bouncy(i as f32 / 100.0)).fold(0.0f32, f32::max);
        assert!(peak > 1.05 && peak < 1.2, "{peak}");
    }

    #[test]
    fn small_edits_and_replacements_advance_only_when_the_bytes_move() {
        let start = Instant::now();
        let mut tweens = ShapeTweens::default();
        for (len, count) in [(253, 3), (253, 253), (256, 1), (257, 1)] {
            let id = Uuid::from_u128((len * 1000 + count) as u128);
            let from = vec![128; len];
            let mut to = from.clone();
            for (i, b) in to.iter_mut().rev().take(count).enumerate() {
                *b = if i % 2 == 0 { 253 } else { 0 };
            }
            tweens.start(id, from.clone(), to.clone(), start);
            assert_eq!(tweens.tweens[&id].changed.is_empty(), len > 256 || count > len / 2);
            let mut previous = from.clone();
            let mut generation = tweens.generation(&id);
            for ms in [0, 3, 60, 126, 201, 321, 450, 450, 542, 649] {
                let elapsed = Duration::from_millis(ms);
                tweens.step(start + elapsed);
                let mut expected = Vec::new();
                blend(&from, &to, elapsed.as_secs_f32(), &mut expected);
                generation += u64::from(previous != expected);
                assert_eq!(tweens.generation(&id), generation);
                assert_eq!(tweens.shown(&id), Some(expected.as_slice()));
                previous = expected;
            }
            tweens.step(start + Duration::from_millis(650));
            assert_eq!(tweens.generation(&id), generation + 1);
            assert_eq!(tweens.shown(&id), None);
        }
    }

    #[test]
    fn a_change_glides_then_lands_on_the_new_shape() {
        let id = Uuid::from_u128(1);
        let t0 = Instant::now();
        let mut tw = ShapeTweens::default();
        tw.start(id, vec![0, 100, 255], vec![200, 100, 0], t0);
        assert_eq!(tw.shown(&id), Some(&[0u8, 100, 255][..]));
        let g0 = tw.generation(&id);
        tw.step(t0 + Duration::from_millis(200));
        let mid = tw.shown(&id).expect("gliding").to_vec();
        assert!(mid[0] > 0 && mid[0] < 255 && mid[1] == 100 && mid[2] < 255);
        assert!(tw.generation(&id) > g0);
        // the overshoot stays in the parameters' range
        for ms in (0..650).step_by(10) {
            tw.step(t0 + Duration::from_millis(ms));
        }
        let g1 = tw.generation(&id);
        tw.step(t0 + Duration::from_millis(700));
        assert_eq!(tw.shown(&id), None, "done: the appearance's own values");
        assert!(tw.generation(&id) > g1, "the last step is read again");
        assert!(!tw.active());
        // no change, or a different parameter count: no glide
        tw.start(id, vec![1, 2], vec![1, 2], t0);
        tw.start(id, vec![1, 2], vec![1, 2, 3], t0);
        assert!(!tw.active());
    }
}
