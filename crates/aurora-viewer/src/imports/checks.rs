// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/skins/default/xui/en/floater_model_preview.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The import window's "Checked for you" (human design, 2026-11-28): what
//! the window noticed about an item before it goes up, each with a one-press
//! fix, "Leave it", and Undo; and the "set for you" lines, which say what it
//! already decided on its own.
//!
//! These are Aurora additions: the Second Life viewer's import floaters only show
//! their settings. Every fix sets a setting the item's cards already have, to
//! a value the user could pick there, and none is applied without a press: a
//! tip suggests, it never refuses a choice.

use super::*;
use aurora_net::inventory::upload;

#[cfg(test)]
mod tests;

/// Quieter than this (about -40 dB) counts as silence at a sound's ends.
const SILENCE: f32 = 0.01;
/// Silence shorter than this at an end is left alone.
const SILENCE_WORTH_TRIMMING: f32 = 0.25;
/// A loop's first and last poses match within these.
const LOOP_ANGLE: f32 = 0.02;
const LOOP_DISTANCE: f32 = 0.005;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A static mesh with no physics shape.
    NoPhysics,
    /// A texture over 1024 × 1024 that pays the larger fee.
    LargeTexture,
    /// A material set to blend that has nothing transparent.
    BlendWithoutAlpha,
    /// Silence at the start of a sound.
    SilenceStart,
    /// Silence at the end of a sound.
    SilenceEnd,
    /// A sound longer than one sound may be, not cut into pieces.
    TooLong,
    /// An animation that ends where it starts, not set to loop.
    LooksLikeLoop,
    /// A collision shape with triangles too small, narrow or collapsed for
    /// it: the price cannot be asked until it is repaired.
    BadCollision,
    /// A rigged mesh uploaded with its joint positions while the file moves
    /// bones: whoever wears it takes the file's skeleton for them.
    JointPositions,
}

impl Kind {
    /// A check that holds the upload back cannot be left as it is.
    pub fn blocks(self) -> bool {
        matches!(self, Kind::BadCollision)
    }
}

/// A check that applies to an item now, with the number its words and its
/// fix use (seconds of silence, the volume that fits, a fee…).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    pub kind: Kind,
    pub value: f32,
}

/// What a fix changed, to put back on Undo.
#[derive(Debug, Clone, PartialEq)]
pub enum Undo {
    /// The collision source and its Exact fit before Use the Lowest.
    Physics {
        source: i32,
        decompose: bool,
    },
    /// Joint positions on, and Lock scale as it was, before Turn it off.
    Joints {
        lock_scale: bool,
    },
    SizeLimit(ImageSizeLimit),
    AlphaMode(aurora_assets::AlphaMode),
    Start(f32),
    End(Option<f32>),
    Segment(Option<f32>),
    Loop {
        looping: bool,
        loop_in: f32,
        loop_out: f32,
    },
    Decompose(bool),
}

/// An item's answers to its checks: the ones left as they are, and the ones
/// fixed, with what each fix changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tracker {
    pub skipped: Vec<Kind>,
    pub fixed: Vec<(Kind, Undo)>,
}

impl Tracker {
    pub fn answered(&self, kind: Kind) -> bool {
        self.skipped.contains(&kind) || self.fixed.iter().any(|(fixed, _)| *fixed == kind)
    }
}

/// Every check that applies to the entry now, answered or not.
pub fn detect(entry: &Entry, sound_limit: u32, prices: &Prices) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut add = |kind, value| checks.push(Check { kind, value });
    match &entry.source {
        Some(Source::Mesh(draft)) => {
            let worn = draft.inspector.avatar.valid() && draft.options.skin;
            if !worn && matches!(draft.options.physics_source, -1 | 5 | 8) && draft.physics_file.is_none() {
                add(Kind::NoPhysics, 0.0);
            }
            let moved = draft.inspector.avatar.moved();
            if worn && draft.options.joints && moved > 0 {
                add(Kind::JointPositions, moved as f32);
            }
            // the same triangles that keep Calculate price off (footer)
            if let Some(prepared) = &draft.prepared
                && prepared.degenerate_triangles > 0
            {
                add(Kind::BadCollision, prepared.degenerate_triangles as f32);
            }
        }
        Some(Source::Texture(image) | Source::Stored(image, _)) => {
            let size = import_texture::dimensions(image.width, image.height, entry.options);
            let capped = import_texture::Options {
                max_width: 1024,
                max_height: 1024,
                ..entry.options
            };
            let smaller = import_texture::dimensions(image.width, image.height, capped);
            if let (Some(large), Some(small)) = (
                prices.cost(upload::Kind::Texture, size),
                prices.cost(upload::Kind::Texture, smaller),
            ) && large > small
            {
                add(Kind::LargeTexture, (large - small) as f32);
            }
        }
        Some(Source::Material { value, images }) => {
            if value.alpha_mode == aurora_assets::AlphaMode::Blend && !material_has_alpha(value, images[0].as_ref()) {
                add(Kind::BlendWithoutAlpha, 0.0);
            }
        }
        Some(Source::Sound(sound)) => {
            let duration = sound.duration();
            let options = &entry.sound.options;
            let peaks = &entry.sound.peaks;
            if options.start == 0.0 {
                let silence = leading_silence(peaks, duration);
                // only while the end chosen keeps something after it
                if silence >= SILENCE_WORTH_TRIMMING && starts_within(options, sound, silence) {
                    add(Kind::SilenceStart, silence);
                }
            }
            if options.end.is_none() {
                let silence = trailing_silence(peaks, duration);
                if silence >= SILENCE_WORTH_TRIMMING && silence < duration - options.start {
                    add(Kind::SilenceEnd, duration - silence);
                }
            }
            if options.segment.is_none() && options.duration(sound) > sound_limit as f32 {
                add(Kind::TooLong, sound_limit as f32);
            }
        }
        Some(Source::Animation { animation, .. }) if !animation.looping && looks_like_loop(animation) => {
            add(Kind::LooksLikeLoop, animation.duration);
        }
        Some(Source::Animation { .. }) | None => {}
    }
    checks
}

/// The checks still waiting for an answer.
pub fn open(entry: &Entry, sound_limit: u32, prices: &Prices) -> Vec<Check> {
    detect(entry, sound_limit, prices)
        .into_iter()
        .filter(|check| check.kind.blocks() || !entry.checks.answered(check.kind))
        .collect()
}

/// Applies a check's fix to the entry and remembers how to undo it. The
/// actions are what the same change made in the item's cards sends.
pub fn fix(entry: &mut Entry, check: Check, limit_texture_size: bool, actions: &mut Vec<ui::Action>) {
    let id = entry.id;
    let undo = match (&mut entry.source, check.kind) {
        (Some(Source::Mesh(draft)), Kind::NoPhysics) => {
            draft.one_press_fix();
            let old = draft.options.clone();
            // the Lowest level, as the Second Life viewer's physics combo names it
            draft.options.physics_source = 0;
            draft.options.decompose = false;
            let undo = Undo::Physics {
                source: old.physics_source,
                decompose: old.decompose,
            };
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
            undo
        }
        (Some(Source::Mesh(draft)), Kind::BadCollision) => {
            // the footer's repair: convex hulls for the collision shape only,
            // the visual levels unchanged (Exact fit in the Collision card)
            draft.one_press_fix();
            let old = draft.options.clone();
            draft.options.decompose = true;
            draft.preview_physics = true;
            let undo = Undo::Decompose(old.decompose);
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
            undo
        }
        (Some(Source::Mesh(draft)), Kind::JointPositions) => {
            draft.one_press_fix();
            let old = draft.options.clone();
            draft.options.joints = false;
            draft.options.lock_scale = false;
            draft.show_overrides = false;
            let undo = Undo::Joints {
                lock_scale: old.lock_scale,
            };
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
            undo
        }
        (Some(Source::Texture(_) | Source::Stored(..)), Kind::LargeTexture) => {
            let undo = Undo::SizeLimit(entry.image_size_limit);
            entry.image_size_limit = ImageSizeLimit::Size1024;
            entry.sync_image_size(limit_texture_size);
            undo
        }
        (Some(Source::Material { value, .. }), Kind::BlendWithoutAlpha) => {
            let undo = Undo::AlphaMode(value.alpha_mode);
            value.alpha_mode = aurora_assets::AlphaMode::Opaque;
            entry.preview_generation += 1;
            undo
        }
        (Some(Source::Sound(sound)), Kind::SilenceStart) => {
            let undo = Undo::Start(entry.sound.options.start);
            if starts_within(&entry.sound.options, sound, check.value) {
                entry.sound.options.start = check.value;
            }
            actions.push(ui::Action::Play(id, false));
            undo
        }
        (Some(Source::Sound(_)), Kind::SilenceEnd) => {
            let undo = Undo::End(entry.sound.options.end);
            entry.sound.options.end = Some(check.value);
            actions.push(ui::Action::Play(id, false));
            undo
        }
        (Some(Source::Sound(sound)), Kind::TooLong) => {
            let undo = Undo::Segment(entry.sound.options.segment);
            entry.sound.options.segment = Some(check.value.min(entry.sound.options.duration(sound)).max(0.1));
            undo
        }
        (Some(Source::Animation { animation, .. }), Kind::LooksLikeLoop) => {
            let current = Arc::make_mut(animation);
            let undo = Undo::Loop {
                looping: current.looping,
                loop_in: current.loop_in,
                loop_out: current.loop_out,
            };
            current.looping = true;
            current.loop_in = 0.0;
            current.loop_out = current.duration;
            if entry.player.bound.is_some() {
                actions.push(ui::Action::Play(id, true));
            }
            undo
        }
        _ => return,
    };
    entry.checks.fixed.retain(|(kind, _)| *kind != check.kind);
    entry.checks.fixed.push((check.kind, undo));
}

/// Puts back what a fix changed, and lets the check ask again.
pub fn undo(entry: &mut Entry, kind: Kind, limit_texture_size: bool, actions: &mut Vec<ui::Action>) {
    let id = entry.id;
    entry.checks.skipped.retain(|skipped| *skipped != kind);
    let Some(index) = entry.checks.fixed.iter().position(|(fixed, _)| *fixed == kind) else {
        return;
    };
    let (_, undo) = entry.checks.fixed.remove(index);
    match (&mut entry.source, undo) {
        (Some(Source::Mesh(draft)), Undo::Physics { source, decompose }) => {
            draft.one_press_undo();
            let old = draft.options.clone();
            draft.options.physics_source = source;
            draft.options.decompose = decompose;
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
        }
        (Some(Source::Mesh(draft)), Undo::Decompose(decompose)) => {
            draft.one_press_undo();
            let old = draft.options.clone();
            draft.options.decompose = decompose;
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
        }
        (Some(Source::Mesh(draft)), Undo::Joints { lock_scale }) => {
            draft.one_press_undo();
            let old = draft.options.clone();
            draft.options.joints = true;
            draft.options.lock_scale = lock_scale;
            if draft.preview_weights {
                draft.show_overrides = true;
            }
            if draft.finish_edit(&old, false) {
                entry.invalidate_preview();
            }
        }
        (Some(Source::Texture(_) | Source::Stored(..)), Undo::SizeLimit(limit)) => {
            entry.image_size_limit = limit;
            entry.sync_image_size(limit_texture_size);
        }
        (Some(Source::Material { value, .. }), Undo::AlphaMode(mode)) => {
            value.alpha_mode = mode;
            entry.preview_generation += 1;
        }
        (Some(Source::Sound(_)), Undo::Start(start)) => {
            entry.sound.options.start = start;
            actions.push(ui::Action::Play(id, false));
        }
        (Some(Source::Sound(_)), Undo::End(end)) => {
            entry.sound.options.end = end;
            actions.push(ui::Action::Play(id, false));
        }
        (Some(Source::Sound(_)), Undo::Segment(segment)) => entry.sound.options.segment = segment,
        (
            Some(Source::Animation { animation, .. }),
            Undo::Loop {
                looping,
                loop_in,
                loop_out,
            },
        ) => {
            let current = Arc::make_mut(animation);
            current.looping = looping;
            current.loop_in = loop_in;
            current.loop_out = loop_out;
            if entry.player.bound.is_some() {
                actions.push(ui::Action::Play(id, true));
            }
        }
        _ => {}
    }
}

/// A fix the user took back by hand in the cards stops showing as done: its
/// check asks again.
pub fn forget_reverted(entry: &mut Entry, detected: &[Check]) {
    entry
        .checks
        .fixed
        .retain(|(kind, _)| !detected.iter().any(|check| check.kind == *kind));
}

/// What the window set on its own, in a few words each.
pub fn chips(entry: &Entry) -> Vec<String> {
    let mut chips = Vec::new();
    match &entry.source {
        Some(Source::Mesh(draft)) => {
            if entry.from_live {
                chips.push(aurora_i18n::tr!("import-set-from-blender").to_owned());
            }
            if draft.inspector.avatar.valid() && draft.options.skin {
                chips.push(aurora_i18n::tr!("import-set-rigged").to_owned());
            }
            let files = draft.lods[..3]
                .iter()
                .filter(|lod| lod.source == mesh::LodSource::File && lod.file.is_some())
                .count();
            // a LiveMesh row's levels come from Blender: "From Blender" says it
            if files > 0 && !entry.from_live {
                chips.push(aurora_i18n::tr!("import-set-level-files", count = files));
            }
        }
        Some(Source::Texture(image) | Source::Stored(image, _)) => {
            let (width, height) = import_texture::dimensions(image.width, image.height, entry.options);
            if (width, height) != (image.width, image.height) {
                chips.push(aurora_i18n::tr!("import-set-resized", width = width, height = height));
            }
            if entry.empty_alpha && entry.options.strip_alpha {
                chips.push(aurora_i18n::tr!("import-set-alpha-removed").to_owned());
            }
            if width * height <= 128 * 128 && entry.options.lossless_small {
                chips.push(aurora_i18n::tr!("import-set-lossless").to_owned());
            }
        }
        Some(Source::Material { images, .. }) => {
            // made from loose map images rather than a glTF file
            let loose = entry
                .path
                .extension()
                .is_some_and(|extension| !["gltf", "glb"].iter().any(|gltf| extension.eq_ignore_ascii_case(gltf)));
            if loose {
                chips.push(aurora_i18n::tr!("import-set-maps-by-name").to_owned());
            }
            let new = images.iter().flatten().filter(|image| image.asset.is_none()).count();
            if new > 0 {
                chips.push(aurora_i18n::tr!("import-set-textures-first", count = new));
            }
        }
        Some(Source::Sound(sound)) => {
            if sound.source_channels > 1 {
                chips.push(aurora_i18n::tr!("import-set-mono").to_owned());
            }
        }
        Some(Source::Animation { bvh: Some(_), .. }) => chips.push(aurora_i18n::tr!("import-set-from-bvh").to_owned()),
        Some(Source::Animation { .. }) | None => {}
    }
    chips
}

/// Whether a material shows anything through: a base colour factor under
/// one, or a base colour map whose alpha channel hides something.
fn material_has_alpha(material: &PbrMaterial, base: Option<&LocalImage>) -> bool {
    material.base_color_factor[3] < 1.0
        || base.is_some_and(|image| matches!(image.pixels.components, 2 | 4) && !image.empty_alpha)
        // a map from inventory: its pixels are not here to look at
        || (base.is_none() && material.base_color_texture.is_some())
}

/// Seconds of silence at the start, from the sound's peaks (one per equal
/// slice of its length).
/// Whether the part kept still holds samples once it starts at `start`.
fn starts_within(options: &crate::imports::sound::Options, sound: &Sound, start: f32) -> bool {
    crate::imports::sound::Options { start, ..*options }.duration(sound) > 0.0
}

pub fn leading_silence(peaks: &[f32], duration: f32) -> f32 {
    if peaks.is_empty() {
        return 0.0;
    }
    let quiet = peaks.iter().take_while(|peak| **peak < SILENCE).count();
    // all silent: nothing to keep, nothing to suggest
    if quiet == peaks.len() {
        return 0.0;
    }
    quiet as f32 * duration / peaks.len() as f32
}

/// Seconds of silence at the end.
pub fn trailing_silence(peaks: &[f32], duration: f32) -> f32 {
    if peaks.is_empty() {
        return 0.0;
    }
    let quiet = peaks.iter().rev().take_while(|peak| **peak < SILENCE).count();
    if quiet == peaks.len() {
        return 0.0;
    }
    quiet as f32 * duration / peaks.len() as f32
}

/// Whether an animation ends in the pose it starts with: every joint that
/// moves has its last key on its first, and at least one joint moves.
pub fn looks_like_loop(animation: &Animation) -> bool {
    let mut moving = false;
    for joint in &animation.joints {
        if let (Some(first), Some(last)) = (joint.rot_keys.first(), joint.rot_keys.last())
            && joint.rot_keys.len() > 1
        {
            if first.rotation.angle_between(last.rotation) > LOOP_ANGLE {
                return false;
            }
            moving |= joint
                .rot_keys
                .iter()
                .any(|key| key.rotation.angle_between(first.rotation) > LOOP_ANGLE);
        }
        if let (Some(first), Some(last)) = (joint.pos_keys.first(), joint.pos_keys.last())
            && joint.pos_keys.len() > 1
        {
            if first.position.distance(last.position) > LOOP_DISTANCE {
                return false;
            }
            moving |= joint
                .pos_keys
                .iter()
                .any(|key| key.position.distance(first.position) > LOOP_DISTANCE);
        }
    }
    moving
}
