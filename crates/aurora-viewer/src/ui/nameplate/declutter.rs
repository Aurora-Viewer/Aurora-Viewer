// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llhudnametag.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Keeping name plates apart: two avatars close together on screen must not
//! hide each other's names.
//!
//! Follows `LLHUDNameTag::updateAll` (indra/newview/llhudnametag.cpp,
//! originally LGPL 2.1), which treats the visible tags as screen rectangles
//! and pushes each overlapping pair apart. Firestorm does it with springs,
//! ten passes over every pair and a stop while the camera moves fast. Here
//! the plates are placed one after the other, nearest first: the nearest
//! stays on its avatar and each farther one slides up (or down, when it sits
//! below) until it clears the plates already placed. The result comes from
//! the plates' rectangles without the shift, never from the shifted ones, so
//! a plate cannot chase its own movement and the camera needs no special
//! case; `Plates` eases the plate to its place.

use egui::{Rect, vec2};

/// Space kept between two plates, in points.
const GAP: f32 = 3.0;

/// A plate moves at most this many of its own heights from its avatar: in a
/// crowd the farthest plates stay put (and overlap) instead of rising to the
/// sky.
const MAX_HEIGHTS: f32 = 3.0;

/// Tolerance of the overlap test, so that a plate placed exactly `GAP` away
/// does not count as touching.
const EPS: f32 = 0.01;

/// A plate goes down, not up, when its centre is lower than the other's by
/// this many of its heights.
const LOWER: f32 = 0.25;

/// How many times one plate may be pushed on.
const PASSES: usize = 24;

/// The plate held where it is: its index (in `rects`) and its lift. Under
/// the pointer a plate must not slide away from it.
pub type Pinned = Option<(usize, f32)>;

/// Whether two plates, with the gap, hide each other.
fn collide(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y + GAP - EPS && b.min.y < a.max.y + GAP - EPS
}

/// How far each plate is lifted off its avatar, in points (negative: lowered).
///
/// `rects` are the plates' rectangles on their avatars, nearest first, `None`
/// for a plate not drawn before (it has no size yet). `lifts` gets one value
/// per plate, 0 where nothing is in the way.
pub fn separate(rects: &[Option<Rect>], pinned: Pinned, lifts: &mut Vec<f32>) {
    lifts.clear();
    lifts.resize(rects.len(), 0.0);
    let mut placed: Vec<Rect> = Vec::with_capacity(rects.len());
    let pinned_index = pinned.map(|(i, _)| i);
    if let Some((i, lift)) = pinned
        && let Some(Some(rect)) = rects.get(i)
    {
        lifts[i] = lift;
        placed.push(rect.translate(vec2(0.0, -lift)));
    }
    for (i, rect) in rects.iter().enumerate() {
        let Some(natural) = *rect else { continue };
        if Some(i) == pinned_index {
            continue;
        }
        let limit = natural.height() * MAX_HEIGHTS;
        let mut lift = 0.0f32;
        // the way it goes is decided at the first collision, so it cannot
        // swing between up and down
        let mut up: Option<bool> = None;
        for _ in 0..PASSES {
            let rect = natural.translate(vec2(0.0, -lift));
            let Some(hit) = placed.iter().find(|p| collide(rect, **p)) else {
                break;
            };
            // down only for a plate clearly lower than the one it meets: two
            // plates on one spot always go up
            let up = *up.get_or_insert(rect.center().y <= hit.center().y + rect.height() * LOWER);
            if up {
                lift += rect.bottom() - (hit.top() - GAP);
            } else {
                lift -= (hit.bottom() + GAP) - rect.top();
            }
            if lift.abs() >= limit {
                lift = limit.copysign(lift);
                break;
            }
        }
        lifts[i] = lift;
        placed.push(natural.translate(vec2(0.0, -lift)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Vec2};

    fn plate(x: f32, bottom: f32) -> Option<Rect> {
        Some(Rect::from_min_size(Pos2::new(x - 50.0, bottom - 40.0), Vec2::new(100.0, 40.0)))
    }

    fn lifts_of(rects: &[Option<Rect>]) -> Vec<f32> {
        let mut lifts = Vec::new();
        separate(rects, None, &mut lifts);
        lifts
    }

    /// No overlap: nobody moves.
    #[test]
    fn plates_that_do_not_overlap_stay() {
        assert_eq!(
            lifts_of(&[plate(100.0, 300.0), plate(400.0, 300.0), plate(100.0, 200.0)]),
            [0.0, 0.0, 0.0]
        );
    }

    /// The nearest plate stays on its avatar, the farther one rises above it.
    #[test]
    fn the_farther_plate_rises_over_the_nearer() {
        let rects = [plate(400.0, 300.0), plate(400.0, 300.0)];
        let lifts = lifts_of(&rects);
        assert_eq!(lifts[0], 0.0);
        assert_eq!(lifts[1], 40.0 + GAP);
        let first = rects[0].expect("plate");
        let second = rects[1].expect("plate").translate(vec2(0.0, -lifts[1]));
        assert!(!collide(first, second));
    }

    /// Three on one spot stack up, none on another.
    #[test]
    fn three_plates_on_one_spot_stack() {
        let rects = [plate(400.0, 300.0), plate(400.0, 300.0), plate(400.0, 300.0)];
        let lifts = lifts_of(&rects);
        assert_eq!(lifts[0], 0.0);
        assert_eq!(lifts[1], 43.0);
        assert_eq!(lifts[2], 86.0);
    }

    /// A partial overlap is enough, and the plates side by side are not.
    #[test]
    fn a_partial_overlap_moves_the_farther_one() {
        assert_eq!(lifts_of(&[plate(400.0, 300.0), plate(440.0, 300.0)])[1], 43.0);
        // 100 wide each, 100 apart: they only touch
        assert_eq!(lifts_of(&[plate(400.0, 300.0), plate(500.0, 300.0)]), [0.0, 0.0]);
    }

    /// A farther plate that stands lower than the nearer one goes down, not
    /// up through it.
    #[test]
    fn a_lower_plate_goes_down() {
        let rects = [plate(400.0, 300.0), plate(400.0, 320.0)];
        let lifts = lifts_of(&rects);
        assert!(lifts[1] < 0.0, "{lifts:?}");
        let moved = rects[1].expect("plate").translate(vec2(0.0, -lifts[1]));
        assert!(!collide(rects[0].expect("plate"), moved));
    }

    /// Nothing is lifted forever.
    #[test]
    fn a_crowd_is_limited() {
        let rects: Vec<Option<Rect>> = (0..20).map(|_| plate(400.0, 300.0)).collect();
        let lifts = lifts_of(&rects);
        assert!(lifts.iter().all(|l| l.abs() <= 40.0 * MAX_HEIGHTS + 0.01), "{lifts:?}");
    }

    /// A plate with no size yet is skipped, and does not hold the others.
    #[test]
    fn a_plate_not_drawn_yet_is_left_alone() {
        assert_eq!(lifts_of(&[None, plate(400.0, 300.0), plate(400.0, 300.0)]), [0.0, 0.0, 43.0]);
    }

    /// The pinned plate (under the pointer) keeps its lift, the others go
    /// around it, whatever their distance.
    #[test]
    fn a_pinned_plate_keeps_its_place() {
        let rects = [plate(400.0, 300.0), plate(400.0, 300.0)];
        let mut lifts = Vec::new();
        separate(&rects, Some((1, 43.0)), &mut lifts);
        assert_eq!(lifts[1], 43.0);
        // the nearer plate stays on its avatar: the pinned one is already clear of it
        assert_eq!(lifts[0], 0.0);
        // pinned over the avatar's spot, the nearer one has to move
        separate(&rects, Some((1, 0.0)), &mut lifts);
        assert_eq!(lifts[1], 0.0);
        assert_eq!(lifts[0], 43.0);
    }

    /// The same input gives the same lifts: no frame-to-frame feedback.
    #[test]
    fn the_result_does_not_depend_on_history() {
        let rects = [plate(400.0, 300.0), plate(420.0, 310.0), plate(380.0, 290.0)];
        assert_eq!(lifts_of(&rects), lifts_of(&rects));
    }
}
