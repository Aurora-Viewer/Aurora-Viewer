// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/lltextureentry.h, newview/lltooldraganddrop.cpp,
//   newview/lltooldraganddrop.h, newview/lltoolplacer.cpp,
//   newview/lltoolplacer.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Techwolf Lupindo (FS:Techwolf Lupindo, new object
//     count)
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//     with changes by Techwolf Lupindo (FS:Techwolf Lupindo, default build
//     preferences of new objects)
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

/// How long a request the build tools stopped waiting for (15 s) keeps a
/// preview anchor from its place (`BuildTool::late_near`).
const LATE_SECONDS: u64 = 60;

/// How many requests the build tools stopped waiting for are remembered,
/// past `LATE_SECONDS` too: nothing bounds when a refused or slow request's
/// prim comes, so such a prim is never taken for an anchor's
/// (`take_late`), and an anchor placed where one could still come asks the
/// person first (`late_unsure_near`).
const LATE_KEPT: usize = 16;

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

/// How the world frame's origin (the main region's corner) changed since
/// the last frame (`follow_origin`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameMove {
    Same,
    /// A teleport or a crossing: a place kept in the old frame is that
    /// place plus this in the new one.
    Moved(Vec3),
    /// Logged out: places kept belong to a session that is over.
    Gone,
}

/// Follows the world frame's origin (`World::main_origin`) from `frame`,
/// the origin last seen, to `origin`.
pub fn follow_origin(frame: &mut Option<(u32, u32)>, origin: Option<(u32, u32)>) -> FrameMove {
    let was = std::mem::replace(frame, origin);
    match (was, origin) {
        (Some((ox, oy)), Some((nx, ny))) if (ox, oy) != (nx, ny) => FrameMove::Moved(Vec3::new(
            (i64::from(ox) - i64::from(nx)) as f32,
            (i64::from(oy) - i64::from(ny)) as f32,
            0.0,
        )),
        (Some(_), None) => FrameMove::Gone,
        _ => FrameMove::Same,
    }
}

impl BuildTool {
    /// The places of the prims asked for are in the world frame, which moves
    /// with the main region: a teleport or a crossing moves them with it, so
    /// a request asked in one region never stands on a place of another; a
    /// logout forgets what was asked, with the session.
    pub(super) fn follow_frame(&mut self, origin: Option<(u32, u32)>) {
        match follow_origin(&mut self.frame, origin) {
            FrameMove::Same => {}
            FrameMove::Moved(shift) => {
                for asked in &mut self.new_asked {
                    if let Some((_, point)) = &mut asked.placed {
                        *point += shift;
                    }
                }
                for late in &mut self.late {
                    late.point += shift;
                }
                self.land.shift(shift.truncate());
            }
            FrameMove::Gone => {
                self.new_asked.clear();
                self.late.clear();
                self.late_copies.clear();
                self.late_evicted.clear();
                self.copies_asked.clear();
                self.copies_known.clear();
                self.held_until = None;
                self.land.forget_selection();
                self.anchor_abandoned = false;
            }
        }
    }

    /// The Create tool asked the region for one more prim
    /// (LLToolPlacer::addObject, `sObjectAddMsg++`), with the place and
    /// rotation it is put at once it arrives (`exact`: the Aurora window's
    /// Center and Rotate).
    pub(super) fn expect_new_defaults(&mut self, exact: Option<(RegionHandle, Vec3, Quat)>) {
        // a Create click while a preview anchor is on its way: their replies
        // cannot be told apart (the anchor refused, this prim would take
        // its place), so the anchor is given up (`give_up_anchors`)
        self.give_up_anchors();
        self.new_asked.push_back(Asked {
            at: std::time::Instant::now(),
            pose: exact,
            anchor: false,
            placed: None,
            no_defaults: false,
            abandoned: false,
        });
    }

    /// The prim just asked for is of `scale`, placed at `point` (world
    /// frame): what tells its reply apart (`created_fits`).
    pub(super) fn note_placed(&mut self, scale: Vec3, point: Vec3) {
        // a given-up anchor of this size within reach: either prim may
        // answer either request, so this one takes no look nor place
        // either, and neither prim gets the other's
        let ambiguous = self.new_asked.iter().any(|asked| {
            asked.abandoned
                && asked.placed.is_some_and(|(size, at)| {
                    Self::late_overlaps(
                        &Late {
                            at: asked.at,
                            scale: size,
                            point: at,
                        },
                        scale,
                        point,
                    )
                })
        });
        if let Some(last) = self.new_asked.back_mut() {
            last.placed = Some((scale, point));
            if ambiguous {
                last.no_defaults = true;
                last.pose = None;
            }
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
    /// waiting for (`late`, however long ago: `LATE_KEPT`), the oldest
    /// first: the region answers in the order asked, so it is that
    /// request's prim. Each late request answers once.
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

    /// Whether a preview anchor was given up for a copy or a rez asked while
    /// it was on its way (`expect_copies`); once.
    pub fn take_anchor_abandoned(&mut self) -> bool {
        std::mem::take(&mut self.anchor_abandoned)
    }

    /// Whether a prim of the anchor's `scale` placed at `point` could also
    /// answer a request asked before that the build tools stopped waiting
    /// for (`late`): the same size, places close enough that one prim can
    /// stand within reach of both. The anchor is then not sent there yet: a
    /// refused request leaves no prim, and nothing would tell the anchor's
    /// own prim from that request's.
    ///
    /// A request is counted late for `LATE_SECONDS` (60 s): an ObjectAdd is
    /// sent reliably, at most four times, at most 10 s apart (`MAX_RESENDS`
    /// and `reliable_timeout` of aurora-net's circuit, after
    /// `LL_DEFAULT_RELIABLE_RETRIES`), so it reaches the region within 40 s
    /// or never, and the region answers it as it is processed.
    pub fn late_near(&mut self, scale: Vec3, point: Vec3, now: std::time::Instant) -> bool {
        self.expire(now);
        let young = |at: &std::time::Instant| now.saturating_duration_since(*at).as_secs() < LATE_SECONDS;
        self.late
            .iter()
            .any(|late| Self::late_overlaps(late, scale, point) && young(&late.at))
            || self.late_copies.iter().any(young)
    }

    /// `late_near` for the requests remembered past `LATE_SECONDS`: their
    /// prim is not expected any more, but could still come. The import
    /// window places the anchor there only once the person confirms, and
    /// then forgets them (`forget_late_near`).
    pub fn late_unsure_near(&mut self, scale: Vec3, point: Vec3, now: std::time::Instant) -> bool {
        self.expire(now);
        self.late.iter().any(|late| Self::late_overlaps(late, scale, point))
            || !self.late_copies.is_empty()
            || self
                .late_evicted
                .iter()
                .any(|evicted| (*evicted - scale).abs().max_element() < 0.001)
    }

    /// The person placed the anchor where earlier requests' prims could
    /// still come (`late_unsure_near`): those requests are forgotten, so the
    /// anchor's own prim is not taken for one of theirs.
    pub fn forget_late_near(&mut self, scale: Vec3, point: Vec3) {
        self.late.retain(|late| !Self::late_overlaps(late, scale, point));
        self.late_copies.clear();
        self.late_evicted.retain(|evicted| (*evicted - scale).abs().max_element() >= 0.001);
    }

    /// A prim of the anchor's `scale` placed at `point` could stand within
    /// reach of `late`'s place: the same size, places close enough.
    fn late_overlaps(late: &Late, scale: Vec3, point: Vec3) -> bool {
        (late.scale - scale).abs().max_element() < 0.001 && late.point.distance(point) <= 2.0 * (scale.length() + 1.0)
    }

    /// The anchor's prim, as the import window takes it each frame
    /// (`App::poll_local_rez`): `imports::local::anchor_target`, a prim of an
    /// earlier late request (`take_late`) left aside.
    pub fn anchor_target(
        &mut self,
        rez: &crate::imports::local::Rez,
        claimed: &mut std::collections::HashSet<Uuid>,
        created: &[crate::imports::local::Created],
        now: std::time::Instant,
    ) -> Option<Uuid> {
        crate::imports::local::anchor_target(rez, claimed, created, |prim| self.take_late(prim.scale, prim.position, now))
    }

    /// The prims of anchors given up while their requests were on their way
    /// (`imports::local::claim`), as the import window claims them each
    /// frame (`App::poll_local_rez`): each one claimed answers its request,
    /// which is no longer on its way (`created_elsewhere`).
    pub fn claim_dropped(
        &mut self,
        dropped: &mut Vec<crate::imports::local::Unclaimed>,
        claimed: &mut std::collections::HashSet<Uuid>,
        created: &[crate::imports::local::Created],
        now: std::time::Instant,
    ) {
        for _ in 0..crate::imports::local::claim(dropped, claimed, created, now) {
            self.created_elsewhere();
        }
    }

    /// The prim just asked for is the import window's preview anchor: only
    /// its own arrival takes it (`apply_anchor_defaults`); a copy or a rez
    /// asked before it came gives it up (`expect_copies`).
    pub(super) fn mark_anchor(&mut self) {
        if let Some(last) = self.new_asked.back_mut() {
            last.anchor = true;
        }
    }

    /// `count` objects that come created-selected without the new objects'
    /// look (Ctrl+D's copies, an inventory rez dropped selected): awaited
    /// like a prim.
    ///
    /// A preview anchor still on its way is given up: the region names no
    /// request, and a prim of the copy's could be taken for the anchor's
    /// (the anchor refused, the copy of its size nearby). Its request stays
    /// awaited as a plain one that takes no look, so neither prim gets the
    /// preview nor the anchor's look, and the import window says it was not
    /// placed (`take_anchor_abandoned`).
    pub fn expect_copies(&mut self, world: &World, count: usize) {
        self.give_up_anchors();
        if self.copies_asked.is_empty() {
            self.copies_known.clear();
        }
        self.copies_known.extend(Self::created_selected(world));
        let now = std::time::Instant::now();
        self.copies_asked.extend(std::iter::repeat_n(now, count));
    }

    /// Something else that comes created-selected was asked while a
    /// preview anchor is on its way: the anchor is given up. Its request
    /// stays awaited as a plain one that takes no look, so neither prim
    /// gets the preview nor the anchor's look, and the import window says
    /// it was not placed (`take_anchor_abandoned`).
    fn give_up_anchors(&mut self) {
        if self.new_asked.iter().any(|asked| asked.anchor) {
            for asked in self.new_asked.iter_mut().filter(|asked| asked.anchor) {
                asked.anchor = false;
                asked.no_defaults = true;
                asked.abandoned = true;
            }
            self.anchor_abandoned = true;
        }
    }

    fn created_selected(world: &World) -> impl Iterator<Item = Uuid> + '_ {
        world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0)
            .map(|(_, o)| o.full_id)
    }

    /// The build tools are closed, so `pick_up_created` does not run: the
    /// prims, copies and rezzes awaited are answered here as they arrive,
    /// in the same order as there, while a copy or a rez is awaited: an
    /// anchor's prim, then a Create prim, which takes the new objects' look
    /// (Firestorm gives it whatever the tool,
    /// LLViewerObjectList::processObjectUpdate), then a copy or a rez;
    /// nothing is selected.
    pub(super) fn settle_copies(&mut self, world: &mut World, s: &BuildSettings) {
        if self.copies_asked.is_empty() {
            return;
        }
        let new: Vec<(usize, Uuid)> = world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0 && !self.copies_known.contains(&o.full_id))
            .map(|(i, o)| (i, o.full_id))
            .collect();
        for (i, id) in new {
            self.copies_known.insert(id);
            if !self.awaited_anchor(world, i) && !self.apply_new_defaults(world, i, s, false) {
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
    /// answer late (`take_late`): the last `LATE_KEPT`.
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
        // a copy or a rez the build tools stopped waiting for can still
        // come: its size and place are not known, so it holds back a
        // preview anchor anywhere (`late_near`, `late_unsure_near`)
        let late_copies: Vec<_> = self.copies_asked.iter().filter(|at| !young(at)).copied().collect();
        self.late_copies.extend(late_copies);
        while self.late_copies.len() > LATE_KEPT {
            self.late_copies.pop_front();
        }
        self.copies_asked.retain(young);
        // past the limit the oldest goes, its size kept: an anchor of that
        // size asks first anywhere, since its place is no longer known.
        // Every distinct size is kept (sizes within 1 mm of each other are
        // not one size: a size between two stored ones could match only
        // the dropped one)
        while self.late.len() > LATE_KEPT {
            if let Some(evicted) = self.late.pop_front()
                && !self.late_evicted.contains(&evicted.scale)
            {
                self.late_evicted.push(evicted.scale);
            }
        }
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

    /// An object rezzed from inventory: what the Create tool asked for takes
    /// no new objects' look any more (LLToolDragAndDrop::dropObject, "prevent
    /// default build parms from being applied due to lost packet"). Aurora
    /// still awaits those prims (stricter than Firestorm, which forgets
    /// them): one may still come, and must not be taken for an anchor's or
    /// a copy's. The import window's anchors are kept as they are.
    pub fn forget_new_defaults(&mut self) {
        for asked in self.new_asked.iter_mut().filter(|asked| !asked.anchor) {
            asked.no_defaults = true;
        }
    }

    /// Gives a newly arrived object `idx` the new objects' look and flags,
    /// when the Create tool (`anchor`: the import window's anchor) asked for
    /// one and the object is ours with full permissions. Whether the object
    /// answered such a request (its look given, or called off by a rez).
    pub(super) fn apply_new_defaults(&mut self, world: &mut World, idx: usize, s: &BuildSettings, anchor: bool) -> bool {
        self.expire(std::time::Instant::now());
        // the request this prim can answer: one of its size, placed where it
        // stands (a refused Create request's look and place never go to a
        // copy made elsewhere), the oldest first
        let Some(o) = world.objects.get(idx) else { return false };
        let position = world.region_offset(o.key.region).unwrap_or_default() + o.position;
        let placed_here = self.new_asked.iter().position(|asked| {
            asked.anchor == anchor
                && asked
                    .placed
                    .is_none_or(|(scale, point)| created_fits(o.scale, position, scale, Some(point)))
        });
        // the region may put a Create prim away from the clicked point (its
        // own raycast skips phantom prims and stops on physics shapes): with
        // no copy, rez or anchor on its way, a created prim of a requested
        // size can only answer that request, wherever it stands, as
        // Firestorm's count gives every created prim the look
        // (LLViewerObjectList::processObjectUpdate, sObjectAddMsg)
        let alone = !anchor && self.copies_asked.is_empty() && !self.new_asked.iter().any(|asked| asked.anchor);
        let sized = || {
            self.new_asked
                .iter()
                .position(|asked| !asked.anchor && asked.placed.is_none_or(|(scale, _)| created_fits(o.scale, position, scale, None)))
        };
        let Some(at) = placed_here.or_else(|| if alone { sized() } else { None }) else {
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
        // its look was called off by an inventory rez: answered, untouched
        if asked.no_defaults {
            return true;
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
    /// An inventory rez called its look off (`forget_new_defaults`): its
    /// prim is still awaited, and takes nothing.
    pub(super) no_defaults: bool,
    /// A preview anchor given up while on its way (`give_up_anchors`): a
    /// Create placed where its prim could stand takes no look nor place
    /// (`note_placed`), since the two replies cannot be told apart.
    pub(super) abandoned: bool,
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
