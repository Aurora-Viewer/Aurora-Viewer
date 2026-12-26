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

use egui::{Pos2, Rect, Vec2, vec2};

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

/// The plate held where it is: its index (in `cards`) and its lift. Under
/// the pointer a plate must not slide away from it.
pub type Pinned = Option<(usize, f32)>;

/// Whether two plates, with the gap, hide each other.
fn collide(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y + GAP - EPS && b.min.y < a.max.y + GAP - EPS
}

/// A plate on its avatar, and what hangs under it: its chat bubble moves with
/// it, so the two are kept clear of the others together.
#[derive(Clone, Copy)]
pub struct Card {
    /// The plate where it stands on its avatar, without any lift.
    pub rect: Rect,
    /// The size of the bubble under it, centred on the plate.
    pub bubble: Option<Vec2>,
}

impl Card {
    /// Everything it covers once lifted by `lift`: the plate and its bubble.
    fn covers(&self, lift: f32) -> Rect {
        let mut all = self.rect;
        if let Some(size) = self.bubble {
            let top = Pos2::new(
                self.rect.center().x - size.x * 0.5,
                self.rect.bottom() + crate::ui::chat_bubbles::GAP,
            );
            all = all.union(Rect::from_min_size(top, size));
        }
        all.translate(vec2(0.0, -lift))
    }
}

/// How far each plate is lifted off its avatar, in points (negative: lowered).
///
/// `cards` are the plates on their avatars, nearest first, `None` for a plate
/// not drawn before (it has no size yet). `bounds` is the screen: a plate that
/// would leave it goes the other way, or stops at its edge. `lifts` gets one
/// value per plate, 0 where nothing is in the way.
pub fn separate(cards: &[Option<Card>], pinned: Pinned, bounds: Rect, lifts: &mut Vec<f32>) {
    lifts.clear();
    lifts.resize(cards.len(), 0.0);
    let mut placed: Vec<Rect> = Vec::with_capacity(cards.len());
    let pinned_index = pinned.map(|(i, _)| i);
    if let Some((i, lift)) = pinned
        && let Some(Some(card)) = cards.get(i)
    {
        lifts[i] = lift;
        placed.push(card.covers(lift));
    }
    for (i, card) in cards.iter().enumerate() {
        let Some(card) = *card else { continue };
        if Some(i) == pinned_index {
            continue;
        }
        let height = card.rect.height();
        let limit = height * MAX_HEIGHTS;
        // how far the plate (not its bubble, which may go lower) may rise,
        // and the whole of it go down, before it leaves the screen
        let max_up = (card.rect.top() - bounds.top()).max(0.0);
        let max_down = (bounds.bottom() - card.covers(0.0).bottom()).max(0.0);
        let mut lift = 0.0f32;
        // the way it goes is decided at the first collision, so it cannot
        // swing between up and down; it turns once, at the screen's edge
        let mut up: Option<bool> = None;
        let mut turned = false;
        for _ in 0..PASSES {
            let now = card.covers(lift);
            let Some(hit) = placed.iter().find(|p| collide(now, **p)) else {
                break;
            };
            // down only for a plate clearly lower than the one it meets: two
            // plates on one spot always go up
            let going_up = *up.get_or_insert(now.top() <= hit.top() + height * LOWER);
            if going_up {
                lift += now.bottom() - (hit.top() - GAP);
            } else {
                lift -= (hit.bottom() + GAP) - now.top();
            }
            let off_screen = if lift > 0.0 { lift > max_up } else { -lift > max_down };
            if off_screen {
                if turned {
                    lift = lift.clamp(-max_down, max_up);
                    break;
                }
                turned = true;
                up = Some(!going_up);
                lift = 0.0;
                continue;
            }
            if lift.abs() >= limit {
                lift = limit.copysign(lift);
                break;
            }
        }
        lifts[i] = lift;
        placed.push(card.covers(lift));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Vec2};

    /// A screen too big to matter.
    fn anywhere() -> Rect {
        Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))
    }

    fn card(rect: Rect) -> Card {
        Card { rect, bubble: None }
    }

    fn plate(x: f32, bottom: f32) -> Option<Card> {
        Some(card(Rect::from_min_size(
            Pos2::new(x - 50.0, bottom - 40.0),
            Vec2::new(100.0, 40.0),
        )))
    }

    fn with_bubble(card: Option<Card>, size: Vec2) -> Option<Card> {
        card.map(|c| Card { bubble: Some(size), ..c })
    }

    fn lifts_of(cards: &[Option<Card>]) -> Vec<f32> {
        let mut lifts = Vec::new();
        separate(cards, None, anywhere(), &mut lifts);
        lifts
    }

    /// No two placed cards, with their bubbles, hide each other.
    fn assert_clear(cards: &[Option<Card>], lifts: &[f32]) {
        let placed: Vec<Rect> = cards.iter().zip(lifts).filter_map(|(c, l)| c.map(|c| c.covers(*l))).collect();
        for (i, a) in placed.iter().enumerate() {
            for b in &placed[i + 1..] {
                assert!(!collide(*a, *b), "{a:?} and {b:?} overlap: {lifts:?}");
            }
        }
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
        assert_clear(&rects, &lifts);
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
        assert_clear(&rects, &lifts);
    }

    /// Nothing is lifted forever.
    #[test]
    fn a_crowd_is_limited() {
        let rects: Vec<Option<Card>> = (0..20).map(|_| plate(400.0, 300.0)).collect();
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
        separate(&rects, Some((1, 43.0)), anywhere(), &mut lifts);
        assert_eq!(lifts[1], 43.0);
        // the nearer plate stays on its avatar: the pinned one is already clear of it
        assert_eq!(lifts[0], 0.0);
        // pinned over the avatar's spot, the nearer one has to move
        separate(&rects, Some((1, 0.0)), anywhere(), &mut lifts);
        assert_eq!(lifts[1], 0.0);
        assert_eq!(lifts[0], 43.0);
    }

    /// The same input gives the same lifts: no frame-to-frame feedback.
    #[test]
    fn the_result_does_not_depend_on_history() {
        let rects = [plate(400.0, 300.0), plate(420.0, 310.0), plate(380.0, 290.0)];
        assert_eq!(lifts_of(&rects), lifts_of(&rects));
    }

    /// A chat bubble hangs under its plate and moves with it: the pair is
    /// kept clear of the others, not the plate alone.
    #[test]
    fn a_bubble_goes_with_its_plate() {
        let cards = [plate(400.0, 300.0), with_bubble(plate(400.0, 300.0), Vec2::new(80.0, 60.0))];
        let lifts = lifts_of(&cards);
        assert!(lifts[1] > 43.0, "the bubble needs room too: {lifts:?}");
        assert_clear(&cards, &lifts);
    }

    /// Lowering a plate must not drop its bubble onto a farther plate.
    #[test]
    fn a_lowered_bubble_does_not_cover_a_farther_plate() {
        let rect = |top: f32| Rect::from_min_size(Pos2::new(350.0, top), Vec2::new(100.0, 20.0));
        let cards = [
            Some(card(rect(280.0))),
            with_bubble(Some(card(rect(290.0))), Vec2::new(80.0, 60.0)),
            Some(card(rect(375.0))),
        ];
        let lifts = lifts_of(&cards);
        assert_clear(&cards, &lifts);
    }

    /// Near the top of the screen the farther plate goes down rather than
    /// out of sight.
    #[test]
    fn a_plate_does_not_rise_off_the_screen() {
        let cards = [plate(400.0, 50.0), plate(400.0, 50.0)];
        let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(1600.0, 900.0));
        let mut lifts = Vec::new();
        separate(&cards, None, screen, &mut lifts);
        assert!(lifts[1] < 0.0, "{lifts:?}");
        let covered = cards[1].expect("plate").covers(lifts[1]);
        assert!(screen.contains_rect(covered), "{covered:?}");
        assert_clear(&cards, &lifts);
    }

    /// With no room either way, the plate stops at the screen's edge.
    #[test]
    fn a_plate_stops_at_the_edge_when_nothing_fits() {
        let cards = [plate(400.0, 50.0), plate(400.0, 50.0)];
        let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(1600.0, 60.0));
        let mut lifts = Vec::new();
        separate(&cards, None, screen, &mut lifts);
        let covered = cards[1].expect("plate").covers(lifts[1]);
        assert!(screen.contains_rect(covered), "{covered:?}");
    }
}
