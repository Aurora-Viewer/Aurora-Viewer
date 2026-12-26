// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llui/llfloater.cpp, llui/llfloater.h, llui/llfloaterreg.cpp,
//   llui/llfloaterreg.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, later windows of a group
//     opened at the stored size)
//   [Second Life viewer] newview/llviewerfloaterreg.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfloaterprofile.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloatergroup.cpp, newview/fsfloatergroup.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_fs_nearby_chat.xml,
//   newview/skins/default/xui/en/floater_fs_im_session.xml,
//   newview/skins/default/xui/en/floater_profile.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Port of LLFloaterReg::getLastFloaterInGroup, LLFloater::applyRectControl
//! and stackWith (Firestorm indra/llui/{llfloaterreg,llfloater}.cpp, LGPL 2.1).
//! Instance order, not keyboard focus, chooses the visible group anchor.

use egui::{Context, Id, Pos2, Rect, Vec2};

/// Firestorm registers each preview separately; inventory and live script
/// editors alone share the same `preview_script` group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    Texture,
    Material,
    Notecard,
    Script,
    Animation,
    Sound,
    Gesture,
    /// A conversation in its own window (floater_fs_im_session.xml).
    Conversation,
    /// Properties of an object's contents item: the Legacy Viewer's
    /// per-item "properties" instances stack in one group.
    TaskProperties,
    /// A group's profile (FSFloaterGroup, one instance per group), in the
    /// classic or the Aurora look: their sizes differ.
    Profile {
        classic: bool,
    },
    Inventory(i32),
    /// Detached nearby chat (floater_fs_nearby_chat.xml, save_rect). Its own
    /// rect, apart from Conversation: an IM must not overwrite it. Last, so
    /// that the saved rects of the variants above keep their keys
    /// (`saved_id` hashes the variant's position).
    Nearby,
    /// A person's profile (LLFloaterProfile, floater_profile.xml: one
    /// "profile" instance per avatar, its own group as
    /// newview/llviewerfloaterreg.cpp registers it without a group name,
    /// save_rect="true"), in the classic or the Aurora look: their sizes
    /// differ. The stacking is the same in the Second Life viewer, Firestorm
    /// and Alchemy; the later windows take the saved size as Firestorm's do
    /// (its FS:Ansariel change of LLFloater::applyRectControl,
    /// llui/llfloater.cpp; the other two open them at the XUI size): a
    /// profile the user widened opens as wide again. After Nearby for the
    /// same reason (#6658).
    Person {
        classic: bool,
    },
}

impl Group {
    pub(crate) fn inventory(kind: i32) -> Self {
        match kind {
            0 => Self::Texture,
            1 => Self::Sound,
            7 => Self::Notecard,
            10 => Self::Script,
            20 => Self::Animation,
            21 => Self::Gesture,
            57 => Self::Material,
            kind => Self::Inventory(kind),
        }
    }

    fn saves_rect(self) -> bool {
        // The corresponding Firestorm XUI files use save_rect="true".
        // Resource sizes have their own human-requested preferences.
        matches!(
            self,
            Self::Notecard
                | Self::Script
                | Self::Animation
                | Self::Sound
                | Self::Gesture
                | Self::Conversation
                | Self::Nearby
                | Self::Profile { .. }
                | Self::Person { .. }
        )
    }

    /// A window stacked on another one keeps its step down and right
    /// even when that leaves it less room than its size, getting smaller
    /// instead of being pushed back over the window below (human request,
    /// #4788: the group profiles, taller than most screens' room). Visible
    /// difference: the Legacy Viewer's adjustToFitScreen moves it back.
    /// A person's profile, as tall as a group's in the Aurora look, stacks
    /// the same way (#6658).
    fn keeps_step(self) -> bool {
        matches!(self, Self::Profile { .. } | Self::Person { .. })
    }

    fn saved_id(self) -> Id {
        Id::unique(("inventory_cascade_rect", self))
    }

    /// Persisted save_rect key; tests must not rebuild the tuple by hand.
    #[cfg(test)]
    pub(crate) fn test_saved_id(self) -> Id {
        self.saved_id()
    }
}

const OFFSET: Vec2 = Vec2::splat(32.0); // Human-requested double of Firestorm's 16 px UIFloaterOffset

/// A `keeps_step` window shrinks at most to this part of the group's first
/// window, then the stack starts a new column (Aurora's: the Legacy Viewer
/// piles them against the screen's edge).
const WRAP_LEAST: f32 = 0.5;

#[derive(Clone)]
struct Window {
    id: Id,
    group: Group,
    rect: Rect,
    frame: u64,
    born: u64,
    opening: bool,
    target: Pos2,
    /// The height a `keeps_step` window was made smaller to, when it was.
    asked: Option<f32>,
    /// Its rect is the one the group remembers.
    primary: bool,
    /// Placed as the group's first window, and not `primary` yet: it is once
    /// drawn without being closed (`shown`).
    first: bool,
    visible: bool,
    minimized: bool,
}

#[derive(Clone, Default)]
struct Windows(Vec<Window>);

fn registry_id() -> Id {
    Id::unique("inventory_cascade_windows")
}

/// The frame of the last "Reset window positions and sizes" of the session.
fn reset_frame_id() -> Id {
    Id::unique("inventory_cascade_reset_frame")
}

/// Whether a window opens because it was reset, and by what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reset {
    No,
    /// Its title bar's button: it opens again as the first of its group, at
    /// its default place and size, and the group remembers its rect from
    /// then on.
    Own,
    /// "Reset window positions and sizes". The windows on screen take it at
    /// their next frame: the group cascades again from its first window, at
    /// the default place and sizes. One hidden then, or not opened yet,
    /// takes it whenever it shows, perhaps much later: it opens like any new
    /// window, after the group's others and at the rect the group remembers
    /// since the reset, which stays as the user left it.
    All,
}

pub(super) struct Opening {
    pub pos: Pos2,
    pub size: Option<Vec2>,
}

/// Called only by opted-in floaters. A remembered per-item egui position
/// must not override a new instance's group placement. Existing instances
/// keep their position, including when raised/restored or the UI is hidden.
/// `least` is the floater's least size, under which it is not made smaller.
///
/// On the frame a window takes a `reset`, Nearby must not keep a leftover
/// AreaState place (the upgrade fallback below is only for a cold start
/// before Nearby has a save_rect).
pub(super) fn prepare(ctx: &Context, id: Id, group: Group, default: Rect, work: Rect, least: Vec2, reset: Reset) -> Option<Opening> {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    // Read before data_mut: AreaState lives in Memory, not data. Nearby's
    // cold-start fallback needs it when no save_rect is stored yet.
    let area = egui::AreaState::load(ctx, id).filter(|s| s.pivot_pos.is_some());
    // The siblings that have yet to take a reset of their own: about to
    // leave where they are. (Only for a window to be placed; read apart,
    // the layout is in the same data.)
    let mut leaving = ctx.data_mut(|data| {
        let windows = &data.get_temp_mut_or_default::<Windows>(registry_id()).0;
        if windows.iter().any(|w| w.id == id) {
            return Vec::new();
        }
        let siblings = windows.iter().filter(|w| w.group == group).map(|w| w.id).collect();
        // placed anew, at a size no panel added to
        super::panel_room::forget(data, id, false);
        siblings
    });
    leaving.retain(|&sibling| crate::ui::layout::reset_pending(ctx, sibling));
    ctx.data_mut(|data| {
        // `fresh`: it takes its own default, not the rect its group
        // remembers.
        let fresh = match reset {
            Reset::No => false,
            Reset::Own => true,
            // (no frame: the reset is an earlier session's)
            Reset::All => data.get_temp::<u64>(reset_frame_id()).is_some_and(|pressed| frame <= pressed + 1),
        };
        let saved = (group.saves_rect() && !fresh)
            .then(|| data.get_persisted::<Rect>(group.saved_id()))
            .flatten();
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        windows.0.retain(|w| w.frame.saturating_add(1) >= frame);
        if let Some(w) = windows.0.iter_mut().find(|w| w.id == id) {
            // egui first measures a new window. Fit its actual outer size on
            // the following frame too, without repositioning older windows.
            return (w.opening && frame <= w.born + 1).then(|| Opening {
                pos: super::fit_in(work, w.target, w.rect.size()),
                size: None,
            });
        }
        // A window reset alone is not placed after the siblings its reset
        // leaves where they are (a profile reset beside another one opened a
        // step past it, #6658), one opened at this very frame included. No
        // window is placed after a sibling not reset yet.
        let steps_from = |w: &Window| w.group == group && w.visible && !w.minimized && reset != Reset::Own && !leaving.contains(&w.id);
        let anchor = windows.0.iter().rev().find(|w| steps_from(w));
        let first = anchor.is_none();
        let anchor = anchor.cloned();
        // Nearby only: egui keeps pivot_pos across sessions but drops size.
        // Until Nearby has a save_rect, keep that place so a cold start does
        // not shove the window to the work-area centre and then store that
        // as save_rect. Other groups must still cascade from the group's
        // place when the same id reopens (egui still has its AreaState).
        // Never on a reset frame: forget_saved cleared the rect and the
        // window must return to default.min.
        if reset == Reset::No
            && matches!(group, Group::Nearby)
            && first
            && saved.is_none()
            && let Some(area) = area
        {
            let size = area.size.unwrap_or(default.size()).min(work.size());
            let pos = super::fit_in(work, area.left_top_pos(), size);
            windows.0.push(Window {
                id,
                group,
                rect: Rect::from_min_size(pos, size),
                frame,
                born: frame,
                opening: false,
                target: pos,
                asked: None,
                primary: false,
                first: true,
                visible: true,
                minimized: false,
            });
            return None;
        }
        let mut size = saved.map_or(default.size(), |r| r.size()).min(work.size());
        // a window still opening is anchored where the cascade put it, not
        // where its first draw was shown: a window taller than its room is
        // pushed up on that draw, and a copy opens its windows a frame apart,
        // so each next one would step from that higher rect and land on the
        // one before (#4964 review)
        let mut target = anchor.as_ref().map_or_else(
            || saved.map_or(default.min, |r| r.min),
            |w| {
                let min = if w.opening {
                    super::fit_in(work, w.target, w.rect.size())
                } else {
                    w.rect.min
                };
                min + OFFSET
            },
        );
        // a step down that would leave less than half the group's first
        // window, or less than a window of the group can really take, starts
        // a new column, back at that window's top; at the screen's right edge
        // the windows stop moving right and keep their width, stepping down
        // only (human request, #4788: past ~13 group profiles the shrunk
        // windows ended up anywhere, then piled at one spot), and the next
        // column starts back at the left edge instead of on the spots of the
        // first one (#4964 review: their title bars were all covered)
        if anchor.is_some()
            && group.keeps_step()
            && let Some(top) = windows.0.iter().find(|w| steps_from(w))
        {
            let right = work.max.x - size.x;
            if work.max.y - target.y < column_floor(&windows.0, group, &leaving, top.rect.height(), least.y) {
                target.y = top.rect.min.y;
                if target.x > right {
                    target.x = work.min.x;
                }
            }
            target.x = target.x.min(right).max(work.min.x);
        }
        let room = (work.max - target).max(Vec2::ZERO);
        let shrunk = !first && group.keeps_step() && (size.x > room.x || size.y > room.y);
        if shrunk {
            size = size.min(room);
        }
        let pos = super::fit_in(work, target, size);
        windows.0.push(Window {
            id,
            group,
            rect: Rect::from_min_size(pos, size),
            frame,
            born: frame,
            opening: true,
            target,
            asked: shrunk.then_some(size.y),
            primary: false,
            first,
            visible: true,
            minimized: false,
        });
        Some(Opening {
            pos,
            size: (saved.is_some() || shrunk).then_some(size),
        })
    })
}

/// The least room a stacked `keeps_step` window needs below its step: half
/// the group's first window, the floater's least height, and the height a
/// window made smaller really took when its content kept it taller (it was
/// then put back inside, over the one before it, and every later one would
/// land at that same spot). A window of `leaving` is about to go: its height
/// says nothing of the next one's room.
fn column_floor(windows: &[Window], group: Group, leaving: &[Id], first: f32, least: f32) -> f32 {
    windows
        .iter()
        .filter(|w| w.group == group && w.visible && !w.minimized && !leaving.contains(&w.id))
        .filter_map(|w| w.asked.filter(|&asked| w.rect.height() > asked + 1.0).map(|_| w.rect.height()))
        .fold((first * WRAP_LEAST).max(least), f32::max)
}

/// The window was drawn at `rect`. The group remembers its first window's
/// rect: a window placed as the first takes that over here, from a sibling
/// that was first and is minimized, hidden (a profile under RLVa) or left
/// where it is by a reset. Not while it is `closing`: one reset and closed at
/// once leaves the group's rect alone, and takes it at the next frame if it
/// is still open then (a profile that asks about its unsaved changes).
pub(super) fn shown(ctx: &Context, id: Id, rect: Rect, minimized: bool, closing: bool) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        let saved = {
            let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
            if !closing && let Some(group) = windows.0.iter().find(|w| w.id == id && w.first).map(|w| w.group) {
                for w in windows.0.iter_mut().filter(|w| w.group == group) {
                    w.primary = w.id == id;
                    w.first = false;
                }
            }
            let Some(w) = windows.0.iter_mut().find(|w| w.id == id) else {
                return;
            };
            w.frame = frame;
            w.rect = rect;
            w.visible = true;
            w.minimized = minimized;
            if frame > w.born {
                w.opening = false;
            }
            (w.primary && !minimized && w.group.saves_rect()).then_some((w.group.saved_id(), rect))
        };
        if let Some((key, rect)) = saved {
            let rect = super::panel_room::own_rect(data, id, rect);
            data.insert_persisted(key, rect);
        }
    });
}

pub(super) fn hidden(ctx: &Context, id: Id) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        if let Some(w) = windows.0.iter_mut().find(|w| w.id == id) {
            w.visible = false;
            w.frame = frame;
        }
    });
}

/// No window is drawn at this frame, nor any `hidden` said of it: every one
/// open at the last frame keeps its place, as `known` tells it, or they would
/// all be placed again once the interface is back. What each is to its group
/// (`visible`, `minimized`) stays as well: they come back together. A window
/// closed earlier is not kept.
pub(super) fn hold_all(ctx: &Context) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        windows.0.retain(|w| w.frame.saturating_add(1) >= frame);
        for w in &mut windows.0 {
            w.frame = frame;
        }
    });
}

/// The window is closed. One that never took its place as the group's first
/// (`shown`) leaves the registry: it is placed anew, however soon it opens.
pub(super) fn closed(ctx: &Context, id: Id) {
    hidden(ctx, id);
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        windows.0.retain(|w| w.id != id || !w.first);
    });
}

pub(super) fn minimized(ctx: &Context, id: Id, minimized: bool) {
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        if let Some(w) = windows.0.iter_mut().find(|w| w.id == id) {
            w.minimized = minimized;
        }
    });
}

/// The window still has its place in its group: it was on screen, or held
/// off it, at the last frame. One closed since is placed again when it next
/// shows.
pub(super) fn known(ctx: &Context, id: Id) -> bool {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        windows.0.iter().any(|w| w.id == id && w.frame.saturating_add(1) >= frame)
    })
}

/// The window leaves the registry: it is placed again when it next shows.
pub(super) fn forget(ctx: &Context, id: Id) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Windows>(registry_id()).0.retain(|w| w.id != id));
}

/// "Reset window positions and sizes": the groups that remember where
/// their first window stood (`Group::saves_rect`) forget it, and the frame
/// is kept for the windows that take the reset later (`Reset::All`).
pub(super) fn forget_saved(ctx: &Context) {
    use Group::*;
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        data.insert_temp(reset_frame_id(), frame);
        let profiles = [
            Profile { classic: false },
            Profile { classic: true },
            Person { classic: false },
            Person { classic: true },
        ];
        for group in [Notecard, Script, Animation, Sound, Gesture, Conversation, Nearby]
            .into_iter()
            .chain(profiles)
        {
            debug_assert!(group.saves_rect());
            data.remove::<Rect>(group.saved_id());
        }
    });
}

pub(super) fn placed(ctx: &Context, id: Id) {
    ctx.data_mut(|data| {
        let windows = data.get_temp_mut_or_default::<Windows>(registry_id());
        if let Some(w) = windows.0.iter_mut().find(|w| w.id == id) {
            w.opening = false;
        }
    });
}
