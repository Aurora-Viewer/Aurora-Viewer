// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/lltextureentry.h, newview/lltooldraganddrop.cpp,
//   newview/lltooldraganddrop.h, newview/lltoolplacer.cpp,
//   newview/lltoolplacer.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The look and flags a prim made with the Create tool takes when it first
//! arrives: colour, transparency, glow, full bright, shininess, physical,
//! temporary and phantom (Preferences › Build › New objects).
//!
//! Port of FSCommon::applyDefaultBuildPreferences (indra/newview/fscommon.cpp)
//! and its call in LLViewerObjectList::processObjectUpdate
//! (llviewerobjectlist.cpp), with the count kept by LLToolPlacer::addObject
//! and cleared by LLToolDragAndDrop::dropObject, originally LGPL 2.1: one
//! ObjectImage with every face set, then one ObjectFlagUpdate, for each
//! object the Create tool asked for and that arrives created selected, ours
//! with full permissions.
//!
//! Deliberate difference: the Legacy Viewer writes a fresh texture entry on
//! every face, with its default object texture (FSDefaultObjectTexture);
//! Aurora keeps each face's texture and mapping as the region made them and
//! sets only the values above. A new prim's faces are the defaults already,
//! and no asset id is taken from a setting. The default texture and the
//! item put inside new objects (FSBuildPrefs_EmbedItem) are not ported yet.
//!
//! The next owner rights of the Objects default permissions go out before
//! the flags, in one ObjectPermissions, while the region has not taken
//! them from AgentPreferences this session, and always on OpenSim
//! (`BuildTool::default_object_perms`).

use super::{BuildSettings, BuildTool, FLAGS_CREATE_SELECTED};
use crate::ui::context::flags::{OBJECT_COPY, OBJECT_MODIFY, OBJECT_TRANSFER, OBJECT_YOU_OWNER};
use crate::world::World;
use aurora_net::RegionHandle;
use aurora_net::build::BuildCmd;
use aurora_net::build::TransformUpdate;
use aurora_prim::te::TextureFace;
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

/// TEM_FULLBRIGHT_MASK and the shininess bits of a face's bump / shiny /
/// fullbright byte (lltextureentry.h).
const TEM_FULLBRIGHT: u8 = 0x20;
const TEM_SHINY_SHIFT: u8 = 6;
const TEM_SHINY_MASK: u8 = 0xc0;

/// The rights applyDefaultBuildPreferences asks of the object
/// (own_full_perm: permYouOwner, permModify, permTransfer, permCopy).
const FULL_RIGHTS: u32 = OBJECT_YOU_OWNER | OBJECT_MODIFY | OBJECT_COPY | OBJECT_TRANSFER;

/// Whether a created prim of `prim_scale` standing at `prim_position` can
/// answer a request for a prim of `scale` placed at `point` (both in the
/// world frame): the region's reply names no request, so a prim is told
/// apart by its size and by where it stands. The region puts it on the
/// clicked point, its centre at most its own size away.
pub fn created_fits(prim_scale: Vec3, prim_position: Vec3, scale: Vec3, point: Option<Vec3>) -> bool {
    (prim_scale - scale).abs().max_element() < 0.001 && point.is_none_or(|point| prim_position.distance(point) <= scale.length() + 1.0)
}

/// How long a request the build tools stopped waiting for (15 s) is still
/// counted as able to answer late (`BuildTool::take_late`).
const LATE_SECONDS: u64 = 60;

/// A face with the new objects' look.
pub fn styled_face(face: &TextureFace, s: &BuildSettings) -> TextureFace {
    let [r, g, b, _] = s.new_prim_color;
    let channel = |v: u8| v as f32 / 255.0;
    let mut out = *face;
    // (the colour's own alpha is not used: setAlpha follows setColor)
    out.color = [channel(r), channel(g), channel(b), (100.0 - s.new_prim_transparency) / 100.0];
    out.glow = s.new_prim_glow;
    let shiny = s.new_prim_shiny.min(3) << TEM_SHINY_SHIFT;
    let fullbright = if s.new_prim_fullbright { TEM_FULLBRIGHT } else { 0 };
    out.bump_shiny_fullbright = (face.bump_shiny_fullbright & !(TEM_SHINY_MASK | TEM_FULLBRIGHT)) | shiny | fullbright;
    out
}

impl BuildTool {
    /// The Create tool asked the region for one more prim
    /// (LLToolPlacer::addObject, `sObjectAddMsg++`), with the place and
    /// rotation it is put at once it arrives (`exact`: the Aurora window's
    /// Center and Rotate).
    pub(super) fn expect_new_defaults(&mut self, exact: Option<(RegionHandle, Vec3, Quat)>) {
        self.new_asked.push_back(Asked {
            at: std::time::Instant::now(),
            pose: exact,
            anchor: false,
            placed: None,
        });
    }

    /// The prim just asked for is of `scale`, placed at `point` (world
    /// frame): what tells its reply apart (`created_fits`).
    pub(super) fn note_placed(&mut self, scale: Vec3, point: Vec3) {
        if let Some(last) = self.new_asked.back_mut() {
            last.placed = Some((scale, point));
        }
    }

    /// Whether a newly arrived prim `idx` is an awaited preview anchor's: of
    /// its size and place. An anchor is sent only when nothing else is on
    /// its way (`creating`), so it is older than any copy, rez or prim asked
    /// since, and the region answers in order: the prim is the anchor's,
    /// never a copy's or a rez's reply, and the import window takes it.
    pub(super) fn awaited_anchor(&self, world: &World, idx: usize) -> bool {
        let Some(o) = world.objects.get(idx) else { return false };
        let position = world.region_offset(o.key.region).unwrap_or_default() + o.position;
        self.new_asked.iter().any(|asked| {
            asked.anchor
                && asked
                    .placed
                    .is_some_and(|(scale, point)| created_fits(o.scale, position, scale, Some(point)))
        })
    }

    /// A created prim of `scale` at `position` (world frame) answers a
    /// request asked before the anchor's that the build tools stopped
    /// waiting for (`late`), the oldest first: the region answers in the
    /// order asked, so it is that request's prim. Each late request answers
    /// once.
    pub fn take_late(&mut self, scale: Vec3, position: Vec3, now: std::time::Instant) -> bool {
        self.expire(now);
        let Some(at) = self
            .late
            .iter()
            .position(|late| created_fits(scale, position, late.scale, Some(late.point)))
        else {
            return false;
        };
        self.late.remove(at);
        true
    }

    /// The prim just asked for is the import window's preview anchor: only
    /// its own arrival takes it (`apply_anchor_defaults`), and an inventory
    /// rez does not forget it.
    pub(super) fn mark_anchor(&mut self) {
        if let Some(last) = self.new_asked.back_mut() {
            last.anchor = true;
        }
    }

    /// `count` objects that come created-selected without the new objects'
    /// look (Ctrl+D's copies, an inventory rez dropped selected): awaited
    /// like a prim.
    pub fn expect_copies(&mut self, world: &World, count: usize) {
        if self.copies_asked.is_empty() {
            self.copies_known.clear();
        }
        self.copies_known.extend(Self::created_selected(world));
        let now = std::time::Instant::now();
        self.copies_asked.extend(std::iter::repeat_n(now, count));
    }

    fn created_selected(world: &World) -> impl Iterator<Item = Uuid> + '_ {
        world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0)
            .map(|(_, o)| o.full_id)
    }

    /// The build tools are closed, so `pick_up_created` does not run: the
    /// copies and rezzes awaited are answered here as they arrive.
    pub(super) fn settle_copies(&mut self, world: &World) {
        if self.copies_asked.is_empty() {
            return;
        }
        let new: Vec<(Uuid, bool)> = world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0 && !self.copies_known.contains(&o.full_id))
            .map(|(i, o)| (o.full_id, self.awaited_anchor(world, i)))
            .collect();
        for (id, anchor) in new {
            self.copies_known.insert(id);
            // an anchor's prim answers no copy (`awaited_anchor`)
            if !anchor {
                self.copies_asked.pop_front();
            }
        }
    }

    /// The import window took a created prim for an anchor's: when a copy
    /// or a rez was on its way too, the prim may have been that one, and
    /// the anchor's own prim may still come: the hold lasts until its wait
    /// ends.
    fn hold_if_unsure(&mut self, asked: std::time::Instant) {
        if !self.copies_asked.is_empty() {
            let until = asked + std::time::Duration::from_secs(15);
            self.held_until = Some(self.held_until.map_or(until, |held| held.max(until)));
        }
    }

    /// Forgets what was asked more than 15 s ago (the build tools' wait for
    /// a created prim: the region refused it), its place and rotation with
    /// it.
    /// A prim asked with its size and place is still counted as able to
    /// answer late for `LATE_SECONDS` (`take_late`).
    fn expire(&mut self, now: std::time::Instant) {
        let young = |at: &std::time::Instant| now.saturating_duration_since(*at).as_secs() < 15;
        let late = self.new_asked.iter().filter(|asked| !young(&asked.at)).filter_map(|asked| {
            asked.placed.map(|(scale, point)| Late {
                at: asked.at,
                scale,
                point,
            })
        });
        self.late.extend(late.collect::<Vec<_>>());
        self.new_asked.retain(|asked| young(&asked.at));
        self.copies_asked.retain(young);
        self.late
            .retain(|late| now.saturating_duration_since(late.at).as_secs() < LATE_SECONDS);
    }

    /// Whether something asked of the region that comes created-selected (a
    /// prim, a copy, a rez) has not come back yet. The region's answer names
    /// no request, so the import window's preview anchor waits until none
    /// is on its way: its prim is then the next one created.
    pub fn creating(&mut self, now: std::time::Instant) -> bool {
        self.expire(now);
        if self.held_until.is_some_and(|until| now >= until) {
            self.held_until = None;
        }
        !self.new_asked.is_empty() || !self.copies_asked.is_empty() || self.held_until.is_some()
    }

    /// The import window's preview anchor (`place_anchor`) arrived: it takes
    /// the new objects' look and flags as a Create tool prim does. Firestorm
    /// applies them outside the build tools too
    /// (LLViewerObjectList::processUpdateCore, FSCommon::sObjectAddMsg).
    /// (`place` asked for them already: the build tools are closed, so
    /// `pick_up_created` does not run.)
    pub fn apply_anchor_defaults(&mut self, world: &mut World, idx: usize, s: &BuildSettings) {
        self.apply_new_defaults(world, idx, s, true);
    }

    /// A preview anchor's prim came back to something else than the import
    /// window's placement (a given-up anchor's): it is no longer awaited,
    /// and takes no look.
    pub fn created_elsewhere(&mut self) {
        if let Some(at) = self.new_asked.iter().position(|asked| asked.anchor)
            && let Some(asked) = self.new_asked.remove(at)
        {
            self.hold_if_unsure(asked.at);
        }
    }

    /// An object rezzed from inventory: nothing the Create tool asked for is
    /// still to come (LLToolDragAndDrop::dropObject, "prevent default build
    /// parms from being applied due to lost packet"). The import window's
    /// anchors are still awaited: their prims must not be taken for another
    /// placement.
    pub fn forget_new_defaults(&mut self) {
        self.new_asked.retain(|asked| asked.anchor);
    }

    /// Gives a newly arrived object `idx` the new objects' look and flags,
    /// when the Create tool (`anchor`: the import window's anchor) asked for
    /// one and the object is ours with full permissions. Whether it did.
    pub(super) fn apply_new_defaults(&mut self, world: &mut World, idx: usize, s: &BuildSettings, anchor: bool) -> bool {
        self.expire(std::time::Instant::now());
        let Some(at) = self.new_asked.iter().position(|asked| asked.anchor == anchor) else {
            return false;
        };
        let Some(o) = world.objects.get_mut(idx) else { return false };
        if o.update_flags & FLAGS_CREATE_SELECTED == 0 || o.update_flags & FULL_RIGHTS != FULL_RIGHTS {
            return false;
        }
        let Some(asked) = self.new_asked.remove(at) else { return false };
        if anchor {
            self.hold_if_unsure(asked.at);
        }
        let (handle, local_id) = (o.key.region, o.key.local_id);
        // the place Center or Rotate chose, in the region it was asked of
        if let Some((region, position, rotation)) = asked.pose
            && region == handle
            && position.is_finite()
            && rotation.is_finite()
        {
            o.position = position;
            o.rotation = rotation;
            self.send(BuildCmd::Transform {
                handle,
                updates: vec![TransformUpdate {
                    local_id,
                    position: Some(position),
                    rotation: Some(rotation),
                    scale: None,
                    linked: true,
                    uniform: false,
                }],
            });
        }
        let Some(o) = world.objects.get_mut(idx) else { return true };
        if let Some(te) = o.te.as_deref() {
            let mut styled = te.clone();
            for face in styled.faces.iter_mut() {
                *face = styled_face(face, s);
            }
            o.te = Some(Arc::new(styled));
            o.material_dirty = true;
            o.render.needs_records = true;
            self.send_te(world, idx);
        }
        if let Some(rights) = self.default_object_perms {
            self.send(BuildCmd::SetNewObjectNextOwner {
                handle,
                local_id,
                modify: rights.modify,
                copy: rights.copy,
                // ObjectsNextOwnerTransfer: the window keeps it on without Copy
                transfer: rights.transfer || !rights.copy,
            });
        }
        self.send(BuildCmd::SetFlags {
            handle,
            local_id,
            physics: s.new_prim_physical,
            temporary: s.new_prim_temporary,
            phantom: s.new_prim_phantom,
        });
        true
    }
}

/// A prim asked of the region, awaited (`BuildTool::new_asked`).
pub(super) struct Asked {
    pub(super) at: std::time::Instant,
    pub(super) pose: Option<(RegionHandle, Vec3, Quat)>,
    pub(super) anchor: bool,
    /// Its size and where it was placed, in the world frame
    /// (`note_placed`).
    pub(super) placed: Option<(Vec3, Vec3)>,
}

/// A prim asked with its size and place that the build tools stopped
/// waiting for: it may still come (`BuildTool::take_late`).
pub(super) struct Late {
    pub(super) at: std::time::Instant,
    pub(super) scale: Vec3,
    pub(super) point: Vec3,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_takes_the_look_and_keeps_the_rest() {
        let s = BuildSettings {
            new_prim_color: [255, 0, 51, 7],
            new_prim_transparency: 25.0,
            new_prim_glow: 0.4,
            new_prim_fullbright: true,
            new_prim_shiny: 2,
            ..BuildSettings::default()
        };
        let face = TextureFace {
            scale_s: 2.0,
            // a bump of 5, no shine, no full bright
            bump_shiny_fullbright: 5,
            ..TextureFace::default()
        };
        let out = styled_face(&face, &s);
        assert_eq!(out.color, [1.0, 0.0, 0.2, 0.75]);
        assert_eq!(out.glow, 0.4);
        assert_eq!(out.bump_shiny_fullbright, 5 | TEM_FULLBRIGHT | (2 << TEM_SHINY_SHIFT));
        assert_eq!(out.scale_s, 2.0);
        assert_eq!(out.texture, face.texture);
    }

    #[test]
    fn the_defaults_leave_a_new_prim_as_the_region_made_it() {
        let s = BuildSettings::default();
        let face = TextureFace {
            bump_shiny_fullbright: TEM_FULLBRIGHT | (3 << TEM_SHINY_SHIFT),
            ..TextureFace::default()
        };
        let out = styled_face(&face, &s);
        assert_eq!(out.color, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(out.glow, 0.0);
        assert_eq!(out.bump_shiny_fullbright, 0);
    }
}
