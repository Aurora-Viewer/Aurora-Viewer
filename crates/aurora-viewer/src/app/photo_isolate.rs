// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llhudtext.cpp, newview/llhudtext.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The photo's isolation on the app's side (issue #977): the isolation
//! opens and closes with the photo mode, and while choosing in the scene
//! the viewfinder's clicks and the pointer become choices once the
//! renderer tells what it drew under them (`Renderer::request_drawn`, the
//! pass that lets a click designate a rigged mesh): the front face there,
//! followed up to its avatar or linkset (`snapshot::isolate::root_of`).
//! The names the panel lists come from the avatars' name-values or the
//! objects' properties, asked as a hover tip asks them. The rule is
//! `snapshot::isolate`, the panel `ui::viewfinder::isolate`.

use super::App;
use crate::snapshot::isolate;
use crate::ui::viewfinder::{Isolate, IsolateRow};
use aurora_render::{DrawnMode, Renderer};
use uuid::Uuid;

/// What a point asked of the renderer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    /// A click: what it lands on is added, or removed, in the mode and list generation active when clicked.
    Toggle(isolate::Mode, u64),
    /// The pointer: what it is over is named beside it.
    Hover(u64),
    /// A click choosing the object a camera preset holds the camera by
    /// (`ui::viewfinder::presets`).
    Anchor,
}

/// Points waiting for their answer: past this, the oldest are given up.
const PENDING: usize = 6;

/// The frame `AURORA_DEMO_ISOLATE=…-back` returns to the entire scene.
const DEMO_BACK: u64 = 1500;

impl App {
    /// Every frame, before it is laid out.
    pub(super) fn photo_isolate_frame(&mut self, renderer: &mut Renderer) {
        self.photo_isolate_demo(renderer);
        // (the outfit's auto portrait isolates as the photo mode does, and
        // so does the Director, for the film)
        let open = self.panels.snapshot || self.outfit_portrait_studio() || self.panels.director;
        let agent = self.world.agent_id;
        let iso = &mut self.world.photo_isolation;
        iso.set_own(agent);
        iso.set_open(open);
        if !iso.picking && !self.snapshots.vf.preset_form.picking {
            self.snapshots.isolate_hover = None;
        }
        if !open {
            self.snapshots.isolate_point = None;
            for (ticket, _) in self.snapshots.isolate_picks.drain(..) {
                renderer.forget_drawn(ticket);
            }
            return;
        }
        // the answers of the points asked
        let mut i = 0;
        while i < self.snapshots.isolate_picks.len() {
            let (ticket, pick) = self.snapshots.isolate_picks[i];
            let Some(drawn) = renderer.take_drawn(ticket) else {
                i += 1;
                continue;
            };
            self.snapshots.isolate_picks.remove(i);
            // the face in front: a strand of hair before the head
            let root = drawn
                .blend
                .or(drawn.opaque)
                .and_then(|f| self.scene.record_object(f.record))
                .and_then(|(idx, _)| isolate::root_of(&self.world, idx))
                .map(|(_, id)| id);
            match pick {
                Pick::Hover(hover_gen) => {
                    if hover_gen != self.snapshots.isolate_hover_gen {
                        continue;
                    }
                    let blocked = self.world.photo_isolation.picking && root.is_some_and(|id| !self.world.photo_isolation.pickable(&id));
                    self.snapshots.isolate_hover = if blocked { None } else { root };
                }
                Pick::Toggle(mode, list_gen) => {
                    if mode != self.world.photo_isolation.mode || list_gen != self.snapshots.isolate_gen {
                        continue;
                    }
                    if let Some(id) = root {
                        if !self.world.photo_isolation.pickable(&id) {
                            continue;
                        }
                        let excluded = mode == isolate::Mode::Excluded;
                        let added = self.world.photo_isolation.toggle(id);
                        let verb = match (excluded, added) {
                            (true, true) => "excluded",
                            (true, false) => "restored",
                            (false, true) => "chosen",
                            (false, false) => "removed",
                        };
                        log::info!("photo isolation: {id} {verb}");
                    }
                }
                Pick::Anchor => {
                    if let Some(id) = root {
                        log::info!("camera preset: anchor object {id}");
                        let form = &mut self.snapshots.vf.preset_form;
                        form.object = Some(id);
                        form.picking = false;
                    }
                }
            }
        }
        // this frame's point (a click before the pointer's hover)
        if let Some(((x, y), pick)) = self.snapshots.isolate_point.take()
            && (!matches!(pick, Pick::Hover(_)) || !self.snapshots.isolate_picks.iter().any(|(_, p)| matches!(p, Pick::Hover(_))))
        {
            let picks = &mut self.snapshots.isolate_picks;
            if picks.len() >= PENDING {
                let (ticket, _) = picks.remove(0);
                renderer.forget_drawn(ticket);
            }
            picks.push((renderer.request_drawn(x, y, DrawnMode::Visible), pick));
        }
        self.world.photo_isolation.hover =
            if !self.director_filming() && self.world.photo_isolation.picking && self.world.photo_isolation.mode.uses_list() {
                let iso = &self.world.photo_isolation;
                self.snapshots.isolate_hover.filter(|id| iso.pickable(id))
            } else {
                None
            };
        let capturing = self.snapshots.has_job() || self.capture_360.capturing();
        if self.director_filming()
            || capturing
            || !self.world.photo_isolation.mode.uses_list()
            || (!self.snapshots.vf.isolate && !self.panels.director)
        {
            self.world.photo_isolation.list_hover = None;
        }
        // the names of the objects listed or under the pointer
        let wanted: Vec<Uuid> = self
            .world
            .photo_isolation
            .listed()
            .iter()
            .copied()
            .chain(self.snapshots.isolate_hover)
            .collect();
        for id in wanted {
            let Some(o) = self.world.objects.index_of_uuid(&id).and_then(|i| self.world.objects.get(i)) else {
                continue;
            };
            let region = o.key.region;
            if !o.is_avatar()
                && !self.interactions.props.contains_key(&id)
                && let Some(command) = self.interactions.tip_request(region, id)
            {
                self.send(command);
            }
        }
        // choices that left the scene (a teleport, an avatar gone)
        if self.frame_count.is_multiple_of(120) {
            let objects = &self.world.objects;
            self.world.photo_isolation.retain(|id| objects.index_of_uuid(id).is_some());
        }
    }

    /// The name the panel gives an avatar or a linkset, and whether it is
    /// an avatar.
    pub(super) fn photo_isolate_name(&self, id: &Uuid) -> (String, bool) {
        let object = self.world.objects.index_of_uuid(id).and_then(|i| self.world.objects.get(i));
        if object.is_some_and(|o| o.is_avatar()) {
            let name = self
                .world
                .avatar_name(id)
                .unwrap_or_else(|| aurora_i18n::tr!("photo-isolate-avatar").to_owned());
            return (name, true);
        }
        let name = self
            .interactions
            .props
            .get(id)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            // the floating text as it is shown: none under @showhovertext*,
            // the names and places hidden (LLHUDText::setString, llhudtext.cpp)
            .or_else(|| crate::ui::hud::hover_text_title(&self.world, *id))
            .unwrap_or_else(|| aurora_i18n::tr!("photo-isolate-object").to_owned());
        (name, false)
    }

    /// The panel's rows (what is chosen) and the name under the pointer
    /// (with whether it is chosen).
    pub(super) fn photo_isolate_rows(&self) -> (Vec<IsolateRow>, Option<(String, bool)>) {
        let iso = &self.world.photo_isolation;
        let rows = iso
            .listed()
            .iter()
            .map(|id| {
                let (name, avatar) = self.photo_isolate_name(id);
                IsolateRow { id: *id, name, avatar }
            })
            .collect();
        let hover = self
            .snapshots
            .isolate_hover
            .map(|id| (self.photo_isolate_name(&id).0, iso.is_chosen(&id)));
        (rows, hover)
    }

    /// AURORA_DEMO_ISOLATE=<own|pick>[-panel][-opaque][-back], with the
    /// photo mode open (AURORA_DEMO_SNAPSHOT): at frame 640 `own` shows our
    /// avatar alone on an empty background (`-opaque` keeping the sky and
    /// the ground); `pick` chooses in the scene instead, the pointer at the
    /// middle of the window, 70 % down (our avatar in the viewfinder) from
    /// frame 640 and a click there at 650, then stops choosing at 680;
    /// `panel` opens the panel; `back` returns to the entire scene at frame
    /// [`DEMO_BACK`], once the memory pressure has had time to lower what
    /// the isolation left out (issue #1374).
    fn photo_isolate_demo(&mut self, renderer: &Renderer) {
        if !self.demo || !(640..=DEMO_BACK).contains(&self.frame_count) {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_ISOLATE") else {
            return;
        };
        let words: Vec<&str> = mode.split('-').collect();
        let frame = self.frame_count;
        if frame == DEMO_BACK && words.contains(&"back") {
            self.world.photo_isolation.set_mode(isolate::Mode::Off);
            log::info!("isolation demo: back to the entire scene");
            return;
        }
        if frame > 680 {
            return;
        }
        let (w, h) = renderer.size();
        let at = (w as f32 / 2.0, h as f32 * 0.7);
        let iso = &mut self.world.photo_isolation;
        if frame == 640 {
            self.snapshots.vf.isolate = words.contains(&"panel");
            iso.set_transparent(!words.contains(&"opaque"));
            if words[0] == "pick" {
                iso.set_mode(isolate::Mode::Chosen);
                iso.set_picking(true);
            } else {
                iso.set_mode(isolate::Mode::Own);
                log::info!("isolation demo: our avatar alone");
            }
        }
        if words[0] == "pick" {
            if frame == 650 {
                self.snapshots.isolate_point = Some((at, Pick::Toggle(iso.mode, self.snapshots.isolate_gen)));
            } else if frame < 670 {
                self.snapshots.isolate_point = Some((at, Pick::Hover(self.snapshots.isolate_hover_gen)));
            } else if frame == 680 && !words.contains(&"keep") {
                iso.set_picking(false);
                log::info!("isolation demo: choosing stopped, {} chosen", iso.chosen().len());
            }
        }
    }

    /// What the viewfinder's panel asks (`ppp`: pixels per point).
    pub(super) fn photo_isolate_out(&mut self, o: Isolate, ppp: f32) {
        let filming = self.director_filming();
        let iso = &mut self.world.photo_isolation;
        match o {
            Isolate::Mode(mode) => {
                iso.set_mode(mode);
                // nothing listed yet: straight to choosing
                iso.set_picking(mode.uses_list() && iso.listed().is_empty());
            }
            Isolate::Picking(on) => iso.set_picking(on),
            Isolate::Remove(id) => {
                if iso.list_hover == Some(id) {
                    iso.list_hover = None;
                }
                iso.remove(&id);
            }
            Isolate::Clear => {
                iso.clear();
                iso.list_hover = None;
                self.snapshots.isolate_gen = self.snapshots.isolate_gen.wrapping_add(1);
                if matches!(self.snapshots.isolate_point, Some((_, Pick::Toggle(_, _)))) {
                    self.snapshots.isolate_point = None;
                }
                if iso.mode == isolate::Mode::Chosen && !iso.picking {
                    iso.set_picking(true);
                }
            }
            Isolate::Transparent(on) => iso.set_transparent(on),
            Isolate::HideOwn(on) => iso.set_hide_own(on),
            Isolate::Click(at) => {
                self.snapshots.isolate_point = Some(((at.x * ppp, at.y * ppp), Pick::Toggle(iso.mode, self.snapshots.isolate_gen)));
            }
            Isolate::Hover(at) => {
                if self.snapshots.isolate_point.is_none() {
                    self.snapshots.isolate_point = Some(((at.x * ppp, at.y * ppp), Pick::Hover(self.snapshots.isolate_hover_gen)));
                }
            }
            Isolate::HoverNone => {
                self.snapshots.isolate_hover_gen = self.snapshots.isolate_hover_gen.wrapping_add(1);
                if matches!(self.snapshots.isolate_point, Some((_, Pick::Hover(_)))) {
                    self.snapshots.isolate_point = None;
                }
                self.snapshots.isolate_hover = None;
                iso.hover = None;
            }
            Isolate::ListHover(id) => {
                let capturing = self.snapshots.has_job() || self.capture_360.capturing();
                iso.list_hover = if !filming && !capturing && iso.open && iso.mode.uses_list() {
                    id.filter(|id| iso.listed().contains(id))
                } else {
                    None
                };
            }
        }
    }
}
