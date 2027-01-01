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
//! In the photo mode our worn HUDs, drawn over the scene, answer first
//! (`Scene::hud_seen_pick`): a click there chooses the HUD and presses
//! nothing of it.
//! The names the panel lists come from the avatars' name-values or the
//! objects' properties, asked as a hover tip asks them. The rule is
//! `snapshot::isolate`, the panel `ui::viewfinder::isolate`.

use super::App;
use crate::snapshot::isolate;
use crate::ui::viewfinder::{Isolate, IsolateRow, RowKind};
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

/// Which HUDs a photo shows, and how, as its shutter found them: every part
/// of it is drawn with these, whatever changes in the panel meanwhile (an 8K
/// photo in parts takes seconds).
#[derive(Debug, Clone)]
pub(super) struct HudChoice {
    /// They show at all (`App::huds_shown`).
    pub shown: bool,
    /// Those kept (`World::kept_huds`).
    pub kept: Option<Vec<Uuid>>,
    /// They fill the photo's frame (`World::hud_fill`).
    pub fill: bool,
    /// The view in which its first part drew them (`World::hud_fill_view`).
    pub view: Option<aurora_render::HudView>,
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
        // this frame's point (a click before the pointer's hover): a HUD
        // there answers at once, over what the scene has under it
        let point = self.snapshots.isolate_point.take();
        let hud = point.and_then(|(at, pick)| Some((self.photo_hud_at(at).filter(|_| !matches!(pick, Pick::Anchor))?, pick)));
        if let Some((id, pick)) = hud {
            self.snapshots.isolate_picks.retain(|(ticket, pick)| {
                let stale = matches!(pick, Pick::Hover(_));
                if stale {
                    renderer.forget_drawn(*ticket);
                }
                !stale
            });
            match pick {
                Pick::Hover(hover_gen) => {
                    if hover_gen == self.snapshots.isolate_hover_gen {
                        self.snapshots.isolate_hover = Some(id);
                    }
                }
                Pick::Toggle(mode, toggle_gen) => {
                    if mode == self.world.photo_isolation.mode && toggle_gen == self.snapshots.isolate_gen {
                        let added = self.world.photo_isolation.toggle_hud(id);
                        log::info!("photo isolation: HUD {id} {}", if added { "chosen" } else { "removed" });
                    }
                }
                Pick::Anchor => {}
            }
        } else if let Some(((x, y), pick)) = point
            && (!matches!(pick, Pick::Hover(_)) || !self.snapshots.isolate_picks.iter().any(|(_, p)| matches!(p, Pick::Hover(_))))
        {
            let picks = &mut self.snapshots.isolate_picks;
            if picks.len() >= PENDING {
                let (ticket, _) = picks.remove(0);
                renderer.forget_drawn(ticket);
            }
            picks.push((renderer.request_drawn(x, y, DrawnMode::Visible), pick));
        }
        let capturing = self.snapshots.has_job() || self.capture_360.capturing();
        self.world.photo_isolation.hover = if !self.director_filming()
            && !capturing
            && self.world.photo_isolation.picking
            && self.world.photo_isolation.mode.uses_list()
        {
            let iso = &self.world.photo_isolation;
            self.snapshots.isolate_hover.filter(|id| iso.pickable(id))
        } else {
            None
        };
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
            .chain(self.world.photo_isolation.huds())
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

    /// HUDs can be chosen for the photo now, and show for it: in the photo
    /// mode, but not in a 360° picture nor an outfit's, which leave
    /// them out, nor in the local studio, which leaves the choices aside.
    pub(super) fn photo_picks_huds(&self) -> bool {
        self.panels.snapshot
            && self.world.photo_isolation.picking
            && self.world.photo_isolation.mode == isolate::Mode::Chosen
            && !self.snapshots.ui.pano
            && !self.outfit_photo_mode()
            && !self.world.avatar_studio
    }

    /// The HUDs chosen are the only ones shown, on screen and in the photo,
    /// whatever the HUDs switch says.
    pub(super) fn photo_isolates_huds(&self) -> bool {
        self.panels.snapshot && isolate::huds_isolated(&self.world) && !self.snapshots.ui.pano && !self.outfit_photo_mode()
    }

    /// The HUDs are the photo's for now: chosen, or being chosen.
    pub(super) fn photo_frames_huds(&self) -> bool {
        self.photo_isolates_huds() || self.photo_picks_huds()
    }

    /// The HUDs as a photo starting now shows them.
    pub(super) fn hud_choice(&self) -> HudChoice {
        HudChoice {
            shown: self.huds_shown_live(),
            kept: self.huds_kept_live(),
            fill: self.huds_fill_live(),
            view: None,
        }
    }

    /// The HUDs that stay on screen while the others are hidden
    /// (`World::kept_huds`), or in the part of a photo this frame draws.
    pub(super) fn huds_kept(&self) -> Option<Vec<Uuid>> {
        self.snapshots
            .part_huds()
            .map_or_else(|| self.huds_kept_live(), |huds| huds.kept.clone())
    }

    /// The HUDs shown fill the photo's frame (`World::hud_fill`).
    pub(super) fn huds_fill(&self) -> bool {
        self.snapshots.part_huds().map_or_else(|| self.huds_fill_live(), |huds| huds.fill)
    }

    fn huds_fill_live(&self) -> bool {
        self.photo_isolates_huds() && isolate::huds_fill_frame(&self.world)
    }

    /// One that RLVa locks is no exception to the photo's choice, as it is
    /// none to its HUDs switch (`huds_shown`).
    fn huds_kept_live(&self) -> Option<Vec<Uuid>> {
        if self.photo_picks_huds() {
            None
        } else if self.photo_isolates_huds() {
            Some(self.world.photo_isolation.huds().to_vec())
        } else {
            (!self.huds_wanted()).then(|| self.world.rlva_locked_huds())
        }
    }

    /// The HUD seen at a point of the window (pixels) while choosing, by
    /// the id of its root.
    fn photo_hud_at(&self, at: (f32, f32)) -> Option<Uuid> {
        if !self.photo_picks_huds() {
            return None;
        }
        let root = self.world.hud_root(self.scene.hud_seen_pick(&self.world, at)?)?;
        self.world.objects.get(root).map(|o| o.full_id)
    }

    /// The name the panel gives an avatar, a linkset or a HUD, and which of
    /// them it is.
    pub(super) fn photo_isolate_name(&self, id: &Uuid) -> (String, RowKind) {
        let index = self.world.objects.index_of_uuid(id);
        let object = index.and_then(|i| self.world.objects.get(i));
        if object.is_some_and(|o| o.is_avatar()) {
            let name = self
                .world
                .avatar_name(id)
                .unwrap_or_else(|| aurora_i18n::tr!("photo-isolate-avatar").to_owned());
            return (name, RowKind::Avatar);
        }
        let (kind, unnamed) = if index.is_some_and(|i| self.world.hud_root(i).is_some()) {
            (RowKind::Hud, aurora_i18n::tr!("photo-isolate-hud"))
        } else {
            (RowKind::Object, aurora_i18n::tr!("photo-isolate-object"))
        };
        let name = self
            .interactions
            .props
            .get(id)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            // the floating text as it is shown: none under @showhovertext*,
            // the names and places hidden (LLHUDText::setString, llhudtext.cpp)
            .or_else(|| crate::ui::hud::hover_text_title(&self.world, *id))
            .unwrap_or_else(|| unnamed.to_owned());
        (name, kind)
    }

    /// The panel's rows (what is chosen; the HUDs in the photo mode only,
    /// the Director films without them) and the name under the pointer
    /// (with whether it is chosen).
    pub(super) fn photo_isolate_rows(&self) -> (Vec<IsolateRow>, Option<(String, bool)>) {
        let iso = &self.world.photo_isolation;
        let huds = if self.panels.snapshot && iso.mode == isolate::Mode::Chosen {
            iso.huds()
        } else {
            &[]
        };
        let rows = iso
            .listed()
            .iter()
            .chain(huds)
            .map(|id| {
                let (name, kind) = self.photo_isolate_name(id);
                IsolateRow { id: *id, name, kind }
            })
            .collect();
        let hover = self
            .snapshots
            .isolate_hover
            .map(|id| (self.photo_isolate_name(&id).0, iso.is_chosen(&id)));
        (rows, hover)
    }

    /// AURORA_DEMO_ISOLATE=<own|pick|hud>[-panel][-opaque][-keep][-back]
    /// [-place][-avatar][-square], with the
    /// photo mode open (AURORA_DEMO_SNAPSHOT): at frame 640 `own` shows our
    /// avatar alone on an empty background (`-opaque` keeping the sky and
    /// the ground); `pick` chooses in the scene instead, the pointer at the
    /// middle of the window, 70 % down (our avatar in the viewfinder) from
    /// frame 640 and a click there at 650, then stops choosing at 680;
    /// `hud` (with AURORA_DEMO_HUDS) does the same over the HUD worn at the
    /// centre, on its card, which then fills the frame (`-place`: stays
    /// where it sits); `-avatar` adds our avatar to it, `-square` gives the
    /// photo a square frame;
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
        let picks = matches!(words[0], "pick" | "hud");
        let at = if words[0] == "hud" {
            // where the HUD of the point Center 2 is drawn, or with
            // AURORA_DEMO_HUDS=faces the see-through panel
            let ids = [crate::demo::hud::object(31, false).full_id, crate::demo::hud::see_through()];
            let root = ids.iter().find_map(|id| self.world.objects.index_of_uuid(id));
            let place = root.and_then(|root| {
                let view = self.scene.lists.hud_view?;
                let [l, t, r, b] = self.scene.hud_rect(&self.world, root, view)?;
                Some(((l + r) / 2.0, (t + b) / 2.0))
            });
            place.unwrap_or_default()
        } else {
            (w as f32 / 2.0, h as f32 * 0.7)
        };
        let agent = self.world.agent_id;
        if frame == 640 && words.contains(&"square") {
            self.settings.snapshot.aspect = crate::snapshot::Aspect::R1x1;
        }
        let iso = &mut self.world.photo_isolation;
        if frame == 640 {
            self.snapshots.vf.isolate = words.contains(&"panel");
            iso.set_transparent(!words.contains(&"opaque"));
            iso.fill_huds = !words.contains(&"place");
            if words.contains(&"avatar") {
                iso.toggle(agent);
            }
            if picks {
                iso.set_mode(isolate::Mode::Chosen);
                iso.set_picking(true);
            } else {
                iso.set_mode(isolate::Mode::Own);
                log::info!("isolation demo: our avatar alone");
            }
        }
        if picks {
            if frame == 650 {
                self.snapshots.isolate_point = Some((at, Pick::Toggle(iso.mode, self.snapshots.isolate_gen)));
            } else if frame < 670 {
                self.snapshots.isolate_point = Some((at, Pick::Hover(self.snapshots.isolate_hover_gen)));
            } else if frame == 680 && !words.contains(&"keep") {
                iso.set_picking(false);
                log::info!("isolation demo: choosing stopped, {} chosen", iso.chosen().len() + iso.huds().len());
            }
        }
    }

    /// What the viewfinder's panel asks (`ppp`: pixels per point).
    pub(super) fn photo_isolate_out(&mut self, o: Isolate, ppp: f32) {
        let capturing_photo = self.snapshots.capturing_photo() || self.capture_360.capturing();
        let busy = self.director_filming() || capturing_photo;
        let suppress_hover = self.director_filming() || self.snapshots.has_job() || self.capture_360.capturing();
        // (the HUDs are the photo mode's: the Director shows none of them)
        let photo = self.panels.snapshot;
        let iso = &mut self.world.photo_isolation;
        match o {
            Isolate::Mode(mode) => {
                iso.set_mode(mode);
                // nothing listed yet: straight to choosing
                let nothing = iso.listed().is_empty() && !(photo && iso.huds_alone());
                iso.set_picking(!busy && mode.uses_list() && nothing);
            }
            Isolate::FillFrame(on) => iso.fill_huds = on,
            Isolate::Picking(on) => iso.set_picking(on && !busy),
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
                if !busy && iso.mode == isolate::Mode::Chosen && !iso.picking {
                    iso.set_picking(true);
                }
            }
            Isolate::Transparent(on) => iso.set_transparent(on),
            Isolate::HideOwn(on) => {
                if !capturing_photo {
                    iso.set_hide_own(on);
                }
            }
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
                iso.list_hover = if !suppress_hover && iso.open && iso.mode.uses_list() {
                    id.filter(|id| iso.listed().contains(id))
                } else {
                    None
                };
            }
        }
    }
}
