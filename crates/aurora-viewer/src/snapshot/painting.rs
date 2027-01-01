//! Light painting: the strokes of a light moved by hand through the photo
//! mode's frozen world, as they were drawn (AV-5525). They are kept, not only
//! their picture: the view and the photo are both drawn from them
//! (`lamps`, `sum_plan`), at any size, and a stroke can still be changed or
//! taken back afterwards. Aurora's own: none of the reference viewers has it.
//!
//! Only this viewer draws them. Nothing is rezzed, sent or saved: they last
//! until they are cleared, a teleport, another region or the logout
//! (`app::painting`).

pub mod lamps;

use super::placed_lights::{DAYLIGHT, KELVIN, REACH, Tint};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The most strokes of a painting.
pub const MAX_STROKES: usize = 64;
/// How many changes can be taken back.
const MAX_UNDO: usize = 50;
/// A stroke's points are at least this far apart (m): a hand that rests adds
/// nothing.
const STEP: f64 = 0.005;
/// The most points of one stroke: over 50 m of it.
const MAX_POINTS: usize = 10_000;
/// The trail's brightness, 1 at first.
pub const TRAIL_BRIGHTNESS: RangeInclusive<f32> = 0.0..=4.0;
/// How bright a painted light is: a studio light's (`placed_lights::BRIGHTNESS`), but not
/// below zero, as it is added to the picture.
pub const BRIGHTNESS: RangeInclusive<f32> = 0.0..=4.0;
/// The trail from edge to edge (m).
pub const WIDTH: RangeInclusive<f32> = 0.005..=0.2;
/// From the subject to the plane the light moves on (m): positive, farther.
pub const DEPTH: RangeInclusive<f32> = -2.0..=2.0;

/// What is moved through the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BrushKind {
    /// Lights all round.
    #[default]
    Orb,
    /// Points at the subject, and casts shadows.
    Torch,
}

/// The light in the hand, and what it leaves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub kind: BrushKind,
    /// Its trail shows; else it is seen only on what it lights.
    pub trail: bool,
    pub tint: Tint,
    /// Of its light: a metre of stroke at 1 gives as much as a studio bulb of
    /// brightness 1, however fast the hand moved. Less at first: a stroke
    /// passes half a metre from the skin, and goes round it more than once.
    pub brightness: f32,
    pub trail_brightness: f32,
    /// Of the trail ([`WIDTH`]).
    pub width: f32,
    pub reach: f32,
    /// [`DEPTH`].
    pub depth: f32,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            kind: BrushKind::Orb,
            trail: true,
            tint: Tint::default(),
            brightness: 0.3,
            trail_brightness: 1.0,
            width: 0.02,
            reach: 3.0,
            depth: 0.0,
        }
    }
}

impl Brush {
    /// Another kind of light: an orb is seen, a torch is not, until the
    /// switch says otherwise.
    pub fn set_kind(&mut self, kind: BrushKind) {
        if self.kind != kind {
            self.kind = kind;
            self.trail = kind == BrushKind::Orb;
        }
    }

    /// Read from a file: the values in their ranges.
    pub fn sanitize(&mut self) {
        let fresh = Brush::default();
        let within = |v: &mut f32, range: RangeInclusive<f32>, or: f32| {
            *v = if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { or };
        };
        within(&mut self.brightness, BRIGHTNESS, fresh.brightness);
        within(&mut self.trail_brightness, TRAIL_BRIGHTNESS, fresh.trail_brightness);
        within(&mut self.width, WIDTH, fresh.width);
        within(&mut self.reach, REACH, fresh.reach);
        within(&mut self.depth, DEPTH, fresh.depth);
        if let Tint::Kelvin(k) = &mut self.tint {
            within(k, KELVIN, DAYLIGHT);
        }
    }
}

/// One stroke, in global metres; in the Avatar Studio, in metres from its podium
/// (`placed_lights::Space`).
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// Which one it is, for as long as the painting lasts.
    pub id: u32,
    pub brush: Brush,
    pub hidden: bool,
    /// What a torch points at.
    pub aim: DVec3,
    /// Where the hand went, [`STEP`] apart or more. One point: a click.
    pub path: Arc<[DVec3]>,
}

/// The strokes of the session, and the way back.
#[derive(Debug, Default)]
pub struct Painting {
    strokes: Vec<Stroke>,
    /// The strokes before the one being drawn, while it is.
    before: Option<Vec<Stroke>>,
    selected: Option<u32>,
    next_id: u32,
    undo: Vec<Vec<Stroke>>,
    redo: Vec<Vec<Stroke>>,
    /// The stroke a slider changes: one step back for the whole drag.
    editing: Option<u32>,
    revision: u64,
}

impl Painting {
    /// A stroke begins at `at`. False when there are [`MAX_STROKES`].
    pub fn begin(&mut self, brush: Brush, at: DVec3, aim: DVec3) -> bool {
        self.end();
        if self.strokes.len() >= MAX_STROKES || !at.is_finite() {
            return false;
        }
        self.editing = None;
        self.selected = None;
        self.before = Some(self.strokes.clone());
        self.next_id += 1;
        self.strokes.push(Stroke {
            id: self.next_id,
            brush,
            hidden: false,
            aim: if aim.is_finite() { aim } else { at },
            path: [at].into(),
        });
        true
    }

    /// The hand is at `at` now.
    pub fn extend(&mut self, at: DVec3) {
        if !self.drawing() || !at.is_finite() {
            return;
        }
        let Some(stroke) = self.strokes.last_mut() else {
            return;
        };
        let far = stroke.path.last().is_none_or(|last| last.distance(at) >= STEP);
        if far && stroke.path.len() < MAX_POINTS {
            stroke.path = stroke.path.iter().copied().chain([at]).collect();
        }
    }

    /// The button is let go.
    pub fn end(&mut self) {
        if let Some(before) = self.before.take() {
            self.step(before);
        }
    }

    /// The strokes were `before` a change: one step back.
    fn step(&mut self, before: Vec<Stroke>) {
        self.redo.clear();
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(before);
    }

    /// The same for a change that light already drawn does not survive.
    fn change(&mut self, before: Vec<Stroke>) {
        self.step(before);
        self.changed();
    }

    fn changed(&mut self) {
        self.revision += 1;
        if self.selected.is_some_and(|id| self.index(id).is_none()) {
            self.selected = None;
        }
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.strokes.iter().position(|s| s.id == id)
    }

    pub fn drawing(&self) -> bool {
        self.before.is_some()
    }

    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    pub fn selected(&self) -> Option<u32> {
        self.selected
    }

    pub fn select(&mut self, id: Option<u32>) {
        self.selected = id.filter(|id| self.index(*id).is_some());
        self.editing = None;
    }

    /// Stroke `id` takes `brush`. Changes of one stroke in a row are one step
    /// back, until [`Painting::edit_done`].
    pub fn edit(&mut self, id: u32, brush: Brush) {
        self.end();
        let Some(k) = self.index(id).filter(|k| self.strokes[*k].brush != brush) else {
            return;
        };
        if self.editing == Some(id) {
            self.changed();
        } else {
            self.change(self.strokes.clone());
            self.editing = Some(id);
        }
        self.strokes[k].brush = brush;
    }

    pub fn edit_done(&mut self) {
        self.editing = None;
    }

    pub fn set_hidden(&mut self, id: u32, hidden: bool) {
        self.end();
        if let Some(k) = self.index(id).filter(|k| self.strokes[*k].hidden != hidden) {
            self.editing = None;
            self.change(self.strokes.clone());
            self.strokes[k].hidden = hidden;
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.end();
        if let Some(k) = self.index(id) {
            self.editing = None;
            let before = self.strokes.clone();
            self.strokes.remove(k);
            self.change(before);
        }
    }

    pub fn clear(&mut self) {
        self.end();
        if !self.strokes.is_empty() {
            self.editing = None;
            let before = std::mem::take(&mut self.strokes);
            self.change(before);
        }
    }

    /// False when there is nothing to take back.
    pub fn undo(&mut self) -> bool {
        if self.drawing() {
            return false;
        }
        let Some(strokes) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.strokes, strokes));
        self.editing = None;
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.drawing() {
            return false;
        }
        let Some(strokes) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.strokes, strokes));
        self.editing = None;
        self.changed();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Another number with every change but a stroke that grows or is added:
    /// the light drawn so far is still right then, and more is only added to
    /// it (`sum_plan`).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Everything goes, the way back too: another place, another session.
    pub fn forget(&mut self) {
        // (the numbers go on: what was drawn of these strokes is no one
        // else's)
        *self = Painting {
            next_id: self.next_id,
            revision: self.revision + 1,
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests;
