// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h, llui/llfloaterreg.cpp,
//   llui/llfloaterreg.h, newview/llavataractions.cpp,
//   newview/llfloatersidepanelcontainer.cpp,
//   newview/llfloatersidepanelcontainer.h, newview/llfloaterworldmap.cpp,
//   newview/llfloaterworldmap.h, newview/llinspectavatar.cpp,
//   newview/llinspectavatar.h, newview/llinventoryfunctions.cpp,
//   newview/llinventoryfunctions.h, newview/llselectmgr.cpp,
//   newview/llselectmgr.h, newview/lltoolmgr.cpp, newview/lltoolmgr.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, newview/lltoolselect.cpp,
//   newview/lltoolselect.h, newview/llviewermenu.cpp, newview/llweb.cpp,
//   newview/llweb.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, build, edit, fartouch and
//     @share checks) and Ansariel Hiller (FS:Ansariel, no Share under
//     @showinv)
//   newview/fsfloaterplacedetails.cpp, newview/fsfloaterplacedetails.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/fsradar.cpp
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/menu_attachment_other.xml,
//   newview/skins/default/xui/en/menu_attachment_self.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Right-click menus: opening the world menu on what is under the cursor
//! (LLToolPie::handleRightClickPick), what its entries depend on, and the
//! actions chosen in any menu of the interface (ui/context.rs).
use super::*;
use crate::interaction::{self, Action};
use crate::ui::context::{CtxAction, Facts, ObjectFacts, Target};
use uuid::Uuid;

/// A web link waiting for the warning's answer (`App::url_confirm`).
pub(super) struct UrlConfirm {
    pub(super) url: String,
    /// The state of its "Do not warn me again" box.
    pub(super) dont_warn: bool,
    /// For a dangerous link, the reason.
    pub(super) danger: Option<&'static str>,
    pub(super) entry: crate::link_trust::BrowserEntryPoint,
    /// The question before the system browser opens a page's new window
    /// (`link_trust::LinkGate::AskSystemBrowser`): asked every time, so it
    /// has no "Do not warn me again" box.
    pub(super) launch: bool,
    /// The other site the link's text names (`CtxAction::OpenNamedLink`).
    pub(super) says: Option<String>,
}

impl App {
    /// "Share" on a resident (LLAvatarActions::share,
    /// indra/newview/llavataractions.cpp): the inventory is shown in front,
    /// to drag from it what to give. `conversation` opens theirs too, which
    /// takes the drop and says so ("share_alert"); a profile takes it
    /// itself. RLVa's `@share` refuses it first, and `@showinv` leaves
    /// everything closed.
    pub(super) fn share_with(&mut self, id: Uuid, conversation: bool) {
        if !self.world.rlva.allows("share", &id.to_string()) {
            self.world
                .system_notice(aurora_i18n::tr!("rlva-blocked"), crate::world::notice_topics::Topic::Warning);
            return;
        }
        if self.world.rlva.has("showinv") {
            return;
        }
        if conversation {
            self.open_conversation_to_type(id);
            // (none was opened under `@startim`)
            if self.world.social.has_session(&id) {
                self.world.conversation_hint(id, aurora_i18n::tr!("ui-chat-share-drag-here"));
            }
        }
        ui::widgets::show_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
    }

    /// Open a web link already checked (`open_web_link`) where the browser
    /// choice sends it: the system browser, the Marketplace window for a
    /// Marketplace page, else the Web browser window, shown and brought to
    /// the front like LLWeb::loadURLInternal (indra/newview/llweb.cpp).
    pub(super) fn route_web_link(&mut self, url: String, entry: crate::link_trust::BrowserEntryPoint) {
        let marketplace = self.marketplace_home();
        let marketplace_url = entry == crate::link_trust::BrowserEntryPoint::MarketplaceLink
            || marketplace.is_some_and(|home| ui::marketplace::is_marketplace_url(&url, &home));
        let system = crate::link_trust::should_use_system_browser(&url, self.settings.browser_behavior, entry);
        if system {
            self.egui_ctx.open_url(egui::OpenUrl::new_tab(url));
        } else if marketplace_url {
            self.photo_window_waits();
            self.marketplace_ui.open(Some(url));
        } else {
            self.photo_window_waits();
            self.web_browser_ui.go_to(&url);
            let window = ui::web_browser::WINDOW;
            ui::widgets::open_floater(&self.egui_ctx, window, &mut self.panels.web_browser);
            ui::widgets::bring_floater_front(&self.egui_ctx, window);
        }
    }

    /// A web link clicked anywhere: refused when it is not a web page, then
    /// checked (the link warning) and routed (`route_web_link`). `entry`
    /// None reads it from the URL: a Marketplace page or an ordinary link.
    pub(super) fn open_web_link(&mut self, url: String, requested_entry: Option<crate::link_trust::BrowserEntryPoint>) {
        self.gate_web_link(url, requested_entry, false, None);
    }

    /// A web link whose text names another site, `says`.
    fn open_named_link(&mut self, url: String, says: String) {
        self.gate_web_link(url, None, false, Some(says));
    }

    /// The question a link asks before it opens (`gate_web_link`), and its
    /// answer: over the world, and over the photo mode, where a scripted
    /// object's "Open link" is clicked too.
    pub(super) fn link_question(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if let Some(ask) = self.url_confirm.as_mut()
            && let Some(yes) =
                ui::context::external_link_confirm(ctx, p, &ask.url, &mut ask.dont_warn, ask.danger, ask.launch, ask.says.as_deref())
            && let Some(ask) = self.url_confirm.take()
        {
            let UrlConfirm {
                url,
                dont_warn,
                entry,
                launch,
                ..
            } = ask;
            if yes {
                // (the system browser's question has no such box)
                if dont_warn && !launch {
                    self.settings.warn_external_links = false;
                    self.settings.save();
                }
                self.route_web_link(url, entry);
            }
        }
    }

    /// A link a built-in browser's page opened in a new window after a press
    /// on it (`CtxAction::OpenNewWindowUrl`): LLWeb::loadURL with its target
    /// (indra/newview/llweb.cpp), "_external" in the system browser. Never in
    /// place of a warning already on screen, which may be the one of a link
    /// the resident clicked: the page's window is left unopened instead.
    pub(super) fn open_new_window_link(&mut self, url: String, external: bool) {
        if self.url_confirm.is_some() {
            log::info!("link not opened: a page's new window does not replace the link warning on screen");
            return;
        }
        let entry = external.then_some(crate::link_trust::BrowserEntryPoint::ExplicitExternal);
        self.gate_web_link(url, entry, true, None);
    }

    /// `open_web_link`, and for a page's new window (`new_window`) the
    /// question before the system browser (`link_trust::link_gate`).
    /// `says`: the other site the link's text names, asked first then.
    fn gate_web_link(
        &mut self,
        url: String,
        requested_entry: Option<crate::link_trust::BrowserEntryPoint>,
        new_window: bool,
        says: Option<String>,
    ) {
        use crate::link_trust::LinkGate;

        if let Some(scheme) = crate::link_trust::refused_scheme(&url) {
            log::warn!("link not opened: the {scheme} scheme is not a web page");
            return;
        }
        let marketplace = self.marketplace_home();
        let marketplace_url = marketplace.is_some_and(|home| ui::marketplace::is_marketplace_url(&url, &home));
        let entry = requested_entry.unwrap_or(if marketplace_url {
            crate::link_trust::BrowserEntryPoint::MarketplaceLink
        } else {
            crate::link_trust::BrowserEntryPoint::Link
        });
        let system = new_window && crate::link_trust::should_use_system_browser(&url, self.settings.browser_behavior, entry);
        // a script's page asks with the warning off too, unless the user
        // trusts its site
        let warn = self.settings.warn_external_links || crate::link_preview::leads_to_script(&url);
        let gate = crate::link_trust::link_gate(crate::link_trust::classify(&url), warn, system);
        let (danger, launch) = match gate {
            LinkGate::Open if says.is_none() => return self.route_web_link(url, entry),
            LinkGate::Open => (None, false),
            LinkGate::Warn(danger) => (danger, false),
            LinkGate::AskSystemBrowser(danger) => (danger, true),
        };
        self.url_confirm = Some(UrlConfirm {
            url,
            dont_warn: false,
            danger,
            entry,
            launch,
            says,
        });
    }

    /// Right click on the world: the menu of what is under the cursor.
    pub(super) fn open_context_menu(&mut self) {
        if self.photo_full_frame() {
            return;
        }
        self.click(click_pick::Click::Menu);
    }

    /// What `open_context_menu` does, run by `click`: again from the start
    /// when the depth under the cursor has come back (app/click_pick.rs).
    /// What a right click designates under the cursor: the object (an
    /// avatar's name tag counts as the avatar) and the point clicked; None
    /// while the depth is asked for (the click is run again), or on the sky.
    pub(super) fn menu_pick(&mut self) -> Option<(Option<usize>, Vec3)> {
        let (x, y) = self.cursor_pos;
        let now = Instant::now();
        // an avatar name tag opens its avatar's menu, as a click on the
        // avatar; its point is the avatar, not the air at the tag ("Zoom"
        // frames the avatar, like handle_look_at_selection)
        if let Some((idx, point, _)) = self.scene.hud_menu_pick(&self.world, (x, y), self.build.open) {
            // (a HUD does not need the depth of the world behind it)
            let ray = self.gfx.as_ref().and_then(|g| g.renderer.cursor_ray(x, y));
            self.object_menu_pick(Some(idx), ray, None, Vec::new(), false);
            return Some((Some(idx), point));
        }
        let picked = self.click_pick()?;
        let (ray, depth) = (picked.ray, picked.depth);
        let (hit, target) = self.scene.selection_pick(
            &self.world,
            ray,
            depth,
            self.build.open,
            self.settings.build.select_probes,
            self.settings.draw_distance,
        );
        // the ray its touch is read on: to a far face taken where it is
        // drawn, beside the cursor's (`Scene::surface_ray`); Sit keeps the
        // cursor's
        let mut touch_ray = None;
        // (an object's face, not an avatar's point)
        let on_face = target.filter(|&idx| self.scene.gpu.get(idx).is_some_and(|g| !g.is_avatar));
        let surface = match self.pick_name_tag(hit, ray) {
            Some((idx, p)) => Some((
                Some(idx),
                Scene::object_transform(&self.world, idx, now, 0).map_or(p, |(pos, _, _)| pos),
            )),
            // what is shown under the pixel: a rigged mesh where the GPU
            // poses it, an attachment in front of its wearer
            // (LLToolPie::handleRightMouseDown picks rigged meshes and
            // transparent faces)
            None => match self.designate(crate::scene::drawn::Gesture::Menu, &picked, hit, on_face) {
                Some(d) => Some((Some(d.idx), d.hit.point)),
                None => {
                    if on_face.is_some() {
                        touch_ray = ray.zip(hit).map(|(r, p)| Scene::surface_ray(r, p));
                    }
                    hit.map(|p| (target, p))
                }
            },
        };
        let particles: Vec<_> = picked
            .particles
            .as_deref()
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|p| ray.is_some_and(|ray| p.before_surface(ray, surface.map(|(_, point)| point))))
            .collect();
        let particle_only = surface.is_none();
        let (object, point) = surface.or_else(|| particles.first().map(|p| (None, p.point)))?;
        self.object_menu_pick(object, ray, touch_ray, particles, particle_only);
        self.object_menu.near = object
            .filter(|_| point.is_finite() && point.distance(self.world.agent.position) <= 1.5)
            .and_then(|idx| self.world.objects.get(linkset_root(&self.world, idx)))
            .map(|root| root.key);
        self.object_menu.near_take_surface = object.and_then(|idx| crate::build::TakeNearSurface::capture(&self.world, idx, point, now));
        Some((object, point))
    }

    pub(super) fn world_menu(&mut self) {
        if self.gfx.is_none() {
            return;
        }
        let Some((picked, point)) = self.menu_pick() else {
            return;
        };
        // the copies of us (the animation editor's mirror, the Fit lab's
        // mannequins) are no one: no menu on them nor
        // on what it wears
        if picked
            .and_then(|idx| ui::context::wearer(&self.world, idx).or_else(|| self.world.objects.get(idx).map(|o| o.full_id)))
            .is_some_and(|id| self.world.is_local_copy(&id))
        {
            return;
        }
        // LLToolPie::handleRightClickPick shows no menu on what @interact or
        // @fartouch keeps out of the selection, with UISndInvalidOp on an
        // avatar or an object (not on the land)
        if !picked.map_or(self.world.rlva_can_designate_land(), |idx| {
            self.world.rlva_can_designate(idx, Some(point))
        }) {
            if picked.is_some() {
                self.world.ui_sounds.push(UiSound::InvalidOp);
            }
            return;
        }
        // Ctrl+right click set to "Edit the object": the menu's Edit at once,
        // where the menu would offer it; elsewhere the menu
        if crate::build::CtrlRightClick::edits(&self.settings.build, self.shift, self.ctrl, self.alt)
            && let Some(idx) = picked
            && self.ctrl_right_click_edit(idx)
        {
            return;
        }
        if let Some(source) = picked
            .and_then(|idx| self.world.objects.get(idx))
            .filter(|object| object.is_editable_preview())
            .and_then(|object| self.blender_live.source_for_object(object.full_id))
        {
            self.blender_live.selected = Some(if self.settings.build.edit_linked {
                source
            } else {
                self.blender_live.linked_root(source)
            });
        }
        // the previous menu's selection goes, as deselectUnused would
        self.build.release_menu_selection(&self.world);
        // Shift or Ctrl alone adds to the selection or takes out of it
        // (LLToolPie::handleRightClickPick, the click's mask)
        let extend = crate::build::BuildTool::menu_extends(self.shift, self.ctrl, self.alt);
        // (the surface clicked is within 1.5 m: `ObjectMenu::near`)
        let near_root = self.object_menu.near;
        let near = |world: &World, idx: usize| {
            near_root.is_some() && world.objects.get(linkset_root(world, idx)).map(|root| root.key) == near_root
        };
        // selected and outlined while the menu is open
        // (LLToolSelect::handleObjectSelection, temp_select)
        if let Some(idx) = picked.filter(|&idx| selects_for_menu(&self.world, idx)) {
            let near = near(&self.world, idx);
            self.select_for_menu(idx, extend, near);
        }
        let me = self.world.agent_id;
        let target = match picked.and_then(|i| self.world.objects.get(i).map(|o| (i, o))) {
            Some((_, o)) if o.is_avatar() => Target::Avatar {
                id: o.full_id,
                own: o.full_id == me,
                attachment: None,
            },
            Some((idx, o)) => {
                let (key, full_id) = (o.key, o.full_id);
                match ui::context::wearer(&self.world, idx) {
                    Some(w) if w == me => Target::Attachment { key },
                    // someone's attachment: their avatar's entries and its own
                    // (menu_attachment_other.xml), selected above like any object
                    Some(w) => Target::Avatar {
                        id: w,
                        own: false,
                        attachment: Some(full_id),
                    },
                    None => {
                        let ray = self.object_menu.ray;
                        let offset =
                            super::object_actions::object_sit_offset(&self.world, &self.camera, idx, point, ray).unwrap_or(Vec3::ZERO);
                        if let Some(bounds) = self.build.bounds(&self.world, Instant::now()) {
                            self.turn_to_selection(idx, bounds.center);
                        }
                        self.interactions.pick_again(&self.world, idx);
                        Target::Object { key, full_id, offset }
                    }
                }
            }
            None => Target::Ground,
        };
        if let Target::Avatar { id, own: false, .. } = target {
            self.moderation_menu_opened(id);
        }
        self.request_particle_source_names();
        if self.clicks.scripted() || self.demo && std::env::var_os("AURORA_DEMO_ACTIONS").is_some() {
            log::info!("demo menu: {target:?}");
        }
        let ppp = self.egui_ctx.pixels_per_point().max(0.1);
        self.world.ui_sounds.push(UiSound::PieMenuAppear);
        self.context_menu = Some(ui::context::ContextMenu {
            pos: egui::pos2(self.cursor_pos.0 / ppp, self.cursor_pos.1 / ppp),
            point,
            target,
            pie_path: Vec::new(),
            pie_input_frame: None,
        });
    }

    /// Select `idx` for the menu's time. The build tools close first on an
    /// object the selection can only hold temporarily (`menu_only`).
    fn select_for_menu(&mut self, idx: usize, extend: bool, near: bool) {
        if self.build.open && crate::build::menu_selectable(&self.world, idx, near) && crate::build::BuildTool::menu_only(&self.world, idx)
        {
            self.build.close(&mut self.world, &mut self.settings.build);
        }
        self.build
            .select_for_menu_near(&mut self.world, &self.settings.build, idx, extend, near);
        self.flush_build();
    }

    /// Ctrl+right click on object `idx` set to "Edit the object": what the
    /// menu's Edit does (CtxAction::Edit, or EditAttachment for what we
    /// wear), when its menu would enable Edit (`context_facts`: selectable,
    /// within @fartouch). False for an avatar, someone else's attachment or
    /// an object Edit is greyed for: the menu opens.
    fn ctrl_right_click_edit(&mut self, idx: usize) -> bool {
        let w = &self.world;
        let Some(o) = w.objects.get(idx) else { return false };
        if o.is_avatar() {
            return false;
        }
        let (key, id) = (o.key, o.full_id);
        let root = linkset_root(w, idx);
        let wearer = ui::context::wearer(w, idx);
        let editable = crate::build::selectable_within(w, idx)
            && (w.rlva_within_fartouch(idx) || w.objects.get(root).is_some_and(|r| self.object_menu.near == Some(r.key)));
        match wearer {
            _ if !editable => false,
            Some(wearer) if wearer != w.agent_id => false,
            Some(_) => {
                self.build.release_menu_selection(&self.world);
                self.on_ctx_action(CtxAction::EditAttachment(key));
                true
            }
            None => {
                self.build.release_menu_selection(&self.world);
                self.on_ctx_action(CtxAction::Edit(id));
                true
            }
        }
    }

    /// The prims of the object another avatar wears that the open menu is
    /// about: Firestorm selects it while the menu is open
    /// (LLToolSelect::handleObjectSelection) and shows its outline. The
    /// build tools select it too (`selects_for_menu`); this outline stays
    /// for when they refuse it (RLVa, distance).
    pub(super) fn menu_outline(&self) -> Vec<usize> {
        let idx = match self.context_menu.as_ref().map(|m| &m.target) {
            Some(Target::Avatar { attachment: Some(id), .. }) => self.world.objects.index_of_uuid(id),
            _ => None,
        };
        match idx.filter(|i| self.scene.gpu.get(*i).is_some_and(|g| !g.hud)) {
            Some(idx) => crate::build::family(&self.world, linkset_root(&self.world, idx)),
            None => Vec::new(),
        }
    }

    /// What the open menu's entries depend on, this frame.
    pub(super) fn context_facts(&self) -> Facts {
        let w = &self.world;
        let mut f = Facts {
            worn_shape: crate::shape_editor::worn_shape(&self.world),
            appearance_xml_export: crate::world::appearance_xml::ready(w)
                && !self.appearance_ui.json.busy()
                && self.appearance_ui.pending.is_none(),
            me: w.agent_id,
            seated: w.agent.is_sitting(),
            flying: w.agent.flying,
            // Account options remain accessible while region support loads.
            hover_height: w.login.is_some(),
            edit_linked: self.settings.build.edit_linked,
            rlva_enabled: w.rlva.enabled(),
            property_lines: self.settings.world_overlays.property_lines,
            voice: self.settings.audio.voice_enabled,
            particle_sources: self.particle_menu_sources(),
            particle_only: self.object_menu.particle_only,
            ..Facts::default()
        };
        // the same check as the send, so a greyed entry never disagrees
        let refused = |command: NetCommand| !w.rlva_allows_command(&command, uuid::Uuid::nil());
        f.ground_sit_blocked = refused(NetCommand::OneShotControl(aurora_net::control::SIT_ON_GROUND));
        f.stand_blocked = refused(NetCommand::OneShotControl(aurora_net::control::STAND_UP));
        // what `toggle_fly` itself answers
        f.fly_blocked = !w.agent.flying && !crate::autopilot::can_takeoff(w);
        f.build_blocked = !self.build.open && !w.rlva_can_build();
        f.show_original_blocked = w.rlva.has("showinv");
        if let Some(Target::Object { key, full_id, offset }) = self.context_menu.as_ref().map(|m| &m.target) {
            f.object_sit_blocked = refused(NetCommand::RequestSit {
                handle: key.region,
                target: *full_id,
                offset: *offset,
            });
        }
        match self.context_menu.as_ref().map(|m| &m.target) {
            Some(Target::Object { key, .. } | Target::Attachment { key }) => {
                if let Some(idx) = w.objects.index_of(key) {
                    f.object = self.object_facts(idx);
                }
                if matches!(self.context_menu.as_ref().map(|m| &m.target), Some(Target::Object { .. })) {
                    f.attach_points = self.attach_choices();
                    if w.rlva.enabled() {
                        f.wear_default_blocked = !w.rlva_can_attach_object(0);
                        f.wear_blocked_points = f
                            .attach_points
                            .iter()
                            .map(|c| c.id)
                            .filter(|&point| !w.rlva_can_attach_object(point))
                            .collect();
                    }
                }
            }
            Some(Target::Avatar { id, .. }) => {
                f.avatar_travel = !self.native_anchor.blocks_walk(w.agent.seated, w.agent.ground_sit)
                    && crate::autopilot::avatar_position(w, *id).is_some();
                f.following = w.following_avatar == Some(*id);
                f.complexity = w
                    .objects
                    .index_of_uuid(id)
                    .and_then(|idx| Some((*self.scene.avatar_complexity.get(id)?, self.scene.too_complex.contains(&idx))));
                f.render = self.settings.render_exception(id);
                f.blocked = w.is_avatar_blocked(id);
                f.voice_muted = w.voice_blocked(id);
                f.voice_mute_refused = crate::world::mutes::is_linden(&w.legacy_name(id).unwrap_or_else(|| w.social.name_of(id)));
                // by the block list or by a local block (`world::partial_blocks`)
                f.particles_blocked = w.part_blocked(id, crate::world::partial_blocks::Part::Particles);
                f.sound_blocks = w.sounds_blocked_mask(id);
                f.contact_sets = w.contact_sets.set_names();
                f.im_blocked = !w.rlva_can_start_im(*id);
                f.name_hidden = !w.rlva_can_name(*id);
                f.names_hidden = w.rlva.has("shownames");
                f.pay_blocked = !crate::ui::context::can_pay_resident(w) || !w.rlva_can_name(*id);
                f.friend = w.social.friends.has(id);
                f.voice_volume = crate::ui::context::voice_volume_of(w, *id);
                f.worn = !super::inspect::worn_roots(w, id).is_empty();
                f.moderation = self.moderation_rights(*id);
                f.god = w.god_level > 0;
            }
            _ => {}
        }
        if self
            .context_menu
            .as_ref()
            .is_some_and(|m| matches!(m.target, Target::Attachment { .. } | Target::Avatar { own: true, .. }))
        {
            f.attach_points = self.attach_choices();
            f.removable_clothing = crate::world::appearance::worn_clothing(&w.inventory)
                .into_iter()
                .filter(|(id, _)| w.rlva_can_remove(*id, Uuid::nil()))
                .map(|(_, kind)| kind)
                .collect();
            f.removable_clothing.sort_unstable();
            f.removable_clothing.dedup();
            f.removable_points = w
                .worn_attachment_points()
                .into_iter()
                .filter(|(id, _)| w.rlva_can_remove(*id, Uuid::nil()))
                .map(|(_, point)| point)
                .collect();
            f.removable_points.sort_unstable();
            f.removable_points.dedup();
        }
        f
    }

    fn object_facts(&self, idx: usize) -> ObjectFacts {
        let w = &self.world;
        let Some(o) = w.objects.get(idx) else {
            return ObjectFacts::default();
        };
        let flags_of = |i: usize| w.objects.get(i).map_or(0, |o| o.update_flags);
        let parent = w
            .objects
            .parent_of(o)
            .filter(|&p| w.objects.get(p).is_some_and(|po| !po.is_avatar()));
        let root = linkset_root(w, idx);
        let family = crate::build::family(w, root);
        let family_flags: Vec<u32> = family.iter().map(|&i| flags_of(i)).collect();
        // we sit on one of its prims
        let sitting_on = w
            .objects
            .index_of_uuid(&w.agent_id)
            .and_then(|a| w.objects.get(a))
            .and_then(|a| w.objects.parent_of(a))
            .is_some_and(|seat| family.contains(&seat));
        let root_id = w.objects.get(root).map(|r| r.full_id).unwrap_or_default();
        let props = self.build.props.get(&root_id).or_else(|| self.interactions.props.get(&root_id));
        let for_sale = props.is_some_and(|p| p.sale_type != 0);
        let mut f = ObjectFacts::from_flags(
            o.update_flags,
            parent.map_or(0, flags_of),
            flags_of(root),
            &family_flags,
            sitting_on,
            for_sale,
        );
        f.open = interaction::allow_open(w, idx);
        // (handle_object_edit: the tools open on the menu's selection, and
        // drop it at once when @fartouch finds the object too far)
        f.edit = crate::build::selectable_within(w, idx)
            && (w.rlva_within_fartouch(idx) || w.objects.get(root).is_some_and(|r| self.object_menu.near == Some(r.key)));
        f.id = o.full_id;
        f.owned = w
            .objects
            .get(root)
            .is_some_and(|root| crate::ui::context::owns_rezzed(root.owner_id, w.agent_id));
        f.inventory_hidden = w.rlva.has("showinv");
        f.attachment_item = w.objects.get(root).and_then(|o| o.attachment_item_id());
        f.blocked = w.object_block_entry(&o.full_id).is_some();
        f.worn_motion = self.scene.worn_motion_info(idx).map(|(item, info)| {
            use aurora_cloth::classify::Why;
            let why = match info.why {
                Why::Empty => aurora_i18n::tr!("worn-motion-why-empty"),
                Why::Face => aurora_i18n::tr!("worn-motion-why-face"),
                Why::Fingers => aurora_i18n::tr!("worn-motion-why-fingers"),
                Why::WholeBody => aurora_i18n::tr!("worn-motion-why-body"),
                Why::LongHair => aurora_i18n::tr!("worn-motion-why-long-hair"),
                Why::ShortHang => aurora_i18n::tr!("worn-motion-why-short-hang"),
                Why::OnHead => aurora_i18n::tr!("worn-motion-why-on-head"),
                Why::Hangs => aurora_i18n::tr!("worn-motion-why-hangs"),
                Why::StandsOffLegs => aurora_i18n::tr!("worn-motion-why-stands-off-legs"),
                Why::StandsOff => aurora_i18n::tr!("worn-motion-why-stands-off"),
                Why::Clings => aurora_i18n::tr!("worn-motion-why-clings"),
            };
            (item, info.moves, why.to_string())
        });
        f.name = props.map(|p| p.name.clone()).unwrap_or_default();
        if let Some(root) = w.hud_root(idx).and_then(|i| w.objects.get(i)) {
            f.local_hud_scale = Some(w.hud_scales.scale(root.full_id));
            f.saved_hud_scale = w.hud_scales.has_profile(root.full_id);
            f.hud_move_locked = w.hud_locks.locked(root.full_id);
        }
        self.object_menu_facts(idx, &mut f);
        // enable_object_touch, enable_attachment_touch, enable_buy_object
        // and enable_pay_object (indra/newview/llviewermenu.cpp): greyed
        // out when RLVa would refuse them. Touch asks the send boundary
        // about what `menu_touch` would send, the surface the right click
        // picked included, so the entry never disagrees with the send.
        if w.rlva.enabled() {
            f.touch &= w.rlva_allows_command(&self.menu_touch_command(o.key), Uuid::nil());
            let buy = !w.rlva.has("buy");
            f.pay &= buy;
            f.buy &= buy;
        }
        // the right click selected the object (or kept the selection)
        f.save_to_contents = self.build.save_to_contents_target(w).is_some();
        f.local_preview = o.is_editable_preview();
        if f.local_preview {
            f.wear = true;
            f.detach = true;
            f.drop = true;
        }
        f
    }

    /// FSFloaterPlaceDetails::showPlaceDetails: a standalone window when
    /// FSUseStandalonePlaceDetailsFloater is on, else the profile in "Places"
    /// (LLFloaterSidePanelContainer::showPanel("places", key)).
    pub(super) fn show_place_profile(&mut self, source: crate::world::place_details::Source) {
        let now = Instant::now();
        let w = &mut self.world;
        if self.settings.standalone_place_details {
            let serial = w.place_details.open_window(source, &w.map, &mut w.landmarks, now);
            self.place_ui.raise(serial);
        } else {
            w.place_details.open_panel(source, &w.map, &mut w.landmarks, now);
            crate::ui::widgets::open_floater(&self.egui_ctx, "places", &mut self.panels.places);
            self.places_ui.show_profile();
        }
    }

    /// Show on map, from any button or link: the map tracks the place and
    /// opens, or comes to the front, expanded when it is minimized
    /// (LLFloaterReg::showInstance "world_map" → LLFloater::openFloater).
    /// Its search takes the keyboard (LLFloaterWorldMap::onOpen, on every
    /// show).
    pub(super) fn show_on_map(&mut self, x: f64, y: f64, z: f32) {
        self.world.map.show_location(x, y, z);
        self.show_world_map();
    }

    /// The world map from a button or a link (LLFloaterReg::showInstance
    /// "world_map"): opened, or brought to the front, expanded when it is
    /// minimized; its search takes the keyboard (`WorldMapUi::show`).
    pub(super) fn show_world_map(&mut self) {
        ui::widgets::show_floater(&self.egui_ctx, "worldmap", &mut self.panels.world_map);
    }

    /// About Land of the selected parcel (LLFloaterReg::showInstance
    /// "about_land"): opened, or expanded when it is minimized.
    pub(super) fn open_about_land(&mut self) {
        let id = ui::land::window_id(self.classic_land());
        ui::widgets::open_floater(&self.egui_ctx, id, &mut self.panels.about_land);
    }

    /// About Land shows the Legacy Viewer's tabs
    /// (AURORA_DEMO_LAND=…:classic shows them without saving it).
    pub(super) fn classic_land(&self) -> bool {
        self.settings.classic_about_land || (self.demo && crate::demo::land::scenario().is_some_and(|s| s.classic))
    }

    /// Region / Estate shows the Legacy Viewer's tabs
    /// (AURORA_DEMO_REGION=…:classic shows them without saving it).
    pub(super) fn classic_region(&self) -> bool {
        self.settings.classic_region_estate || self.region_ui.forced_classic()
    }

    /// The layouts About Land and Region / Estate draw, for the bars'
    /// buttons that expand them by window id.
    pub(super) fn sync_layout_mirrors(&mut self) {
        self.panels.about_land_classic = self.classic_land();
        self.panels.region_estate_classic = self.classic_region();
    }

    /// "Show in inventory" of a rezzed object the agent owns. The Legacy
    /// Viewer has it on attachments only (handle_object_show_original,
    /// menu_attachment_self.xml), its closest model: the item goes through
    /// the same Show original path (show_item_original refuses @showinv,
    /// a minimised Inventory is restored).
    fn show_rezzed_in_inventory(&mut self, id: Uuid) {
        // enable_object_show_original greys the entry; refuse it here too,
        // before the inventory selection or filters change
        if self.world.rlva.has("showinv") {
            return;
        }
        let w = &self.world;
        let Some(root) = w
            .objects
            .index_of_uuid(&id)
            .and_then(|idx| w.objects.get(linkset_root(w, idx)))
            .filter(|root| crate::ui::context::owns_rezzed(root.owner_id, w.agent_id))
        else {
            return;
        };
        let Some(props) = self
            .build
            .props
            .get(&root.full_id)
            .or_else(|| self.interactions.props.get(&root.full_id))
        else {
            return;
        };
        // ItemID and CreatorID come with full properties only; family ones
        // leave them nil, and the name alone decides
        let origin = crate::ui::inventory::rezzed_origin(&w.inventory, props.item_id, &props.name, props.creator_id);
        match origin {
            crate::ui::inventory::RezzedOrigin::Item(item) => {
                self.apply_appearance_action(crate::world::appearance::Action::ShowOriginal(item));
            }
            crate::ui::inventory::RezzedOrigin::Items(items) => {
                ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                self.inventory_ui
                    .find_similar(crate::ui::inventory::smart::SmartQuery::items(&items));
            }
            // a no-copy object rezzed out of inventory, or a renamed one:
            // say so rather than show other items as if one were it
            crate::ui::inventory::RezzedOrigin::None => {
                self.world.system_message(aurora_i18n::tr!("ui-context-show-in-inventory-none"));
            }
        }
    }

    pub(super) fn open_object_profile(&mut self, id: Uuid) {
        let Some(index) = self.world.objects.index_of_uuid(&id) else {
            return;
        };
        let root = linkset_root(&self.world, index);
        let Some(object) = self.world.objects.get(root) else { return };
        let (id, key, local) = (object.full_id, object.key, object.is_client_preview());
        if self.object_profile.object != Some(id)
            && let Some(previous) = self.object_profile.object.take()
        {
            self.release_object_profile_selection(previous);
        }
        let props = self
            .interactions
            .props
            .get(&id)
            .filter(|props| props.full)
            .or_else(|| self.build.props.get(&id))
            .cloned();
        self.object_profile.open(id, key, props);
        if !local {
            self.send(NetCommand::Build(aurora_net::build::BuildCmd::Select {
                handle: key.region,
                local_ids: vec![key.local_id],
            }));
        }
    }

    pub(super) fn release_object_profile_selection(&mut self, id: Uuid) {
        if let Some(index) = self.world.objects.index_of_uuid(&id)
            && let Some(object) = self.world.objects.get(index)
            && !object.is_client_preview()
            && !self.build.highlighted(&self.world).iter().any(|(selected, _)| *selected == index)
        {
            self.send(NetCommand::Build(aurora_net::build::BuildCmd::Deselect {
                handle: object.key.region,
                local_ids: vec![object.key.local_id],
            }));
        }
    }

    pub(super) fn object_profile_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let Some(id) = self.object_profile.object else { return };
        let facts = self
            .world
            .objects
            .index_of_uuid(&id)
            .map_or_else(Default::default, |index| self.object_facts(index));
        self.object_profile.show(ctx, p, &mut self.world, &facts);
        if self.object_profile.object.is_none() {
            self.release_object_profile_selection(id);
        }
        let (commands, requests, properties) = self.object_profile.take_output();
        if !commands.is_empty() {
            self.interactions.on_properties(&properties);
            self.build
                .on_properties(&self.world, properties, self.object_menu.take_property_ids());
        }
        for command in commands {
            self.send(command);
        }
        for request in requests {
            self.on_build_request(request);
        }
    }

    pub(super) fn on_ctx_action(&mut self, act: CtxAction) {
        match act {
            CtxAction::ObjectProfile(id) => self.open_object_profile(id),
            CtxAction::FindInInventory(id) => self.show_rezzed_in_inventory(id),
            CtxAction::SaveAs(id, format) => self.open_object_export(id, format),
            CtxAction::Pathfinding { id, characters } => {
                if let Some(index) = self.world.objects.index_of_uuid(&id)
                    && let Some(object) = self.world.objects.get(linkset_root(&self.world, index))
                {
                    let kind = if characters {
                        aurora_net::pathfinding::Kind::Characters
                    } else {
                        aurora_net::pathfinding::Kind::Objects
                    };
                    let command = self.pathfinding_ui.open(object.key.region, kind, object.full_id);
                    if self.demo {
                        self.pathfinding_ui.demo(&self.world, command);
                    } else {
                        self.send(command);
                    }
                }
            }
            CtxAction::ResetMeshLod(id) => {
                let roots = super::inspect::worn_roots(&self.world, &id);
                self.scene.reset_mesh_lods(&mut self.world, &roots, Instant::now());
            }
            CtxAction::ShowAvatarTextures(id) => self.avatar_textures.avatar = Some(id),
            CtxAction::SitAt(point) => self.sit_at(point),
            CtxAction::SitStand => self.on_ctx_action(if self.world.agent.is_sitting() {
                CtxAction::StandUp
            } else {
                CtxAction::SitGround
            }),
            CtxAction::LookAtAvatar(id) => {
                if let Some(point) = ui::context::avatar_position(&self.world, &id) {
                    let object = self
                        .world
                        .objects
                        .index_of_uuid(&id)
                        .and_then(|idx| crate::camera::pick_focus_object(&self.world, idx, Instant::now()));
                    self.camera
                        .set_script_focus(self.camera.position, point, object, &mut self.world.agent, &self.settings.camera);
                }
            }
            CtxAction::EditPbr(id) => {
                self.on_ctx_action(CtxAction::Edit(id));
                self.build.tab = 3;
                self.build.ui.tex_tab = 1;
                self.build.keep_texture_tab();
            }
            CtxAction::TakeOffClothing(kind) => {
                let items = crate::world::appearance::worn_clothing(&self.world.inventory)
                    .into_iter()
                    .filter(|(id, k)| *k == kind && self.world.rlva_can_remove(*id, Uuid::nil()))
                    .map(|(id, _)| id)
                    .collect();
                self.apply_appearance_action(crate::world::appearance::Action::RemoveItems(items));
            }
            CtxAction::DetachAt(_) | CtxAction::DetachAll => {
                let point = if let CtxAction::DetachAt(point) = act { Some(point) } else { None };
                let items = self
                    .world
                    .worn_attachment_points()
                    .into_iter()
                    .filter(|(id, p)| point.is_none_or(|point| point == *p) && self.world.rlva_can_remove(*id, Uuid::nil()))
                    .map(|(id, _)| id)
                    .collect();
                self.apply_appearance_action(crate::world::appearance::Action::RemoveItems(items));
            }
            CtxAction::CustomizeMenu(menu) => {
                self.context_menu = Some(*menu.clone());
                let facts = self.context_facts();
                self.context_customization
                    .edit(&self.egui_ctx, &menu, &facts, &mut self.settings.world_context_menus);
                self.context_menu = Some(*menu);
            }
            CtxAction::ResetHudScale(key) => self.reset_hud_scale(key, false),
            CtxAction::ForgetHudScale(key) => self.reset_hud_scale(key, true),
            CtxAction::SetHudMoveLock(key, locked) => {
                self.world.refresh_hud_scales();
                if let Some(id) = self
                    .world
                    .objects
                    .index_of(&key)
                    .and_then(|idx| self.world.hud_root(idx))
                    .and_then(|root| self.world.objects.get(root))
                    .map(|o| o.full_id)
                {
                    self.world.hud_locks.set(id, locked);
                }
            }
            CtxAction::EditAttachment(key) => {
                if let Some(idx) = self.world.objects.index_of(&key)
                    && crate::build::selectable(&self.world, idx)
                    && let Some(id) = self.world.objects.get(idx).map(|o| o.full_id)
                {
                    self.release_object_hold();
                    self.on_ctx_action(CtxAction::Edit(id));
                }
            }
            CtxAction::NewPhysics => self.new_physics(),
            CtxAction::Freeze(id) => self.ask_moderation(id, false),
            CtxAction::ModerationParcel(id) => self.moderation_menu_opened(id),
            CtxAction::Eject(id) => self.ask_moderation(id, true),
            CtxAction::EstateKick(id) => self.ask_estate(id, land_moderation::EstateAct::Kick),
            CtxAction::EstateTeleportHome(id) => self.ask_estate(id, land_moderation::EstateAct::TeleportHome),
            CtxAction::EstateBan(id) => self.ask_estate(id, land_moderation::EstateAct::Ban),
            CtxAction::GodKick(id, flags) => self.ask_god_kick(id, flags),
            CtxAction::ExportAppearanceXml => self.appearance_ui.json.export_appearance(&self.egui_ctx, &self.world),
            CtxAction::EditWorn(item) => {
                if self.world.inventory.items.get(&item).is_some_and(crate::wearable_editor::supported) {
                    self.open_wearable_editor(item);
                    return;
                }
                if Some(item) == crate::shape_editor::worn_shape(&self.world) {
                    self.open_shape_editor(item);
                    return;
                }
                if Some(item) == crate::physics_editor::worn_physics(&self.world) {
                    self.open_physics_editor(item);
                    return;
                }
                if let Some(key) = self
                    .world
                    .worn_attachment(&item)
                    .and_then(|i| self.world.objects.get(i))
                    .map(|o| o.key)
                {
                    self.on_ctx_action(CtxAction::EditAttachment(key));
                }
            }
            CtxAction::TouchWorn(item) => {
                // the root prim, when it handles touches (enable_attachment_touch)
                if let Some(o) = self.world.worn_attachment(&item).and_then(|i| self.world.objects.get(i))
                    && o.update_flags & ui::context::flags::HANDLE_TOUCH != 0
                {
                    let crate::world::objects::ObjKey { region: handle, local_id } = o.key;
                    self.send(NetCommand::Touch { handle, local_id });
                }
            }
            CtxAction::AttachmentInventory(item) => self.apply_appearance_action(crate::world::appearance::Action::ShowOriginal(item)),
            CtxAction::SetWornMotion(item, moves) => {
                self.settings.worn_motion_items.insert(item, moves);
                self.settings.save();
            }
            CtxAction::Detach(key) => {
                if let Some(source) = self
                    .world
                    .objects
                    .index_of(&key)
                    .and_then(|idx| self.world.objects.get(idx))
                    .and_then(|o| self.blender_live.source_for_object(o.full_id))
                {
                    self.blender_live.object_action = Some((source, crate::blender_live::objects::Action::Detach));
                    return;
                }
                if let Some(idx) = self.world.objects.index_of(&key)
                    && ui::context::wearer(&self.world, idx) == Some(self.world.agent_id)
                    && let Some(item) = self
                        .world
                        .objects
                        .get(linkset_root(&self.world, idx))
                        .and_then(|o| o.attachment_item_id())
                {
                    self.release_object_hold();
                    self.apply_appearance_action(crate::world::appearance::Action::Remove(item));
                }
            }
            CtxAction::DetachDelete(key) => {
                // the worn object's item, as Detach finds it; Inventory's
                // "Detach and Delete" confirmation then asks about it without
                // opening the Inventory window (refused under @showinv)
                if let Some(idx) = self.world.objects.index_of(&key)
                    && ui::context::wearer(&self.world, idx) == Some(self.world.agent_id)
                    && let Some(item) = self
                        .world
                        .objects
                        .get(linkset_root(&self.world, idx))
                        .and_then(|o| o.attachment_item_id())
                    && !self.world.rlva.has("showinv")
                {
                    // the same rules as Inventory's entry, checked before the
                    // confirmation: its window may be closed to say why not
                    let facts = ui::inventory::Facts::from_world(&self.world, self.appearance_ui.pending.is_some());
                    if let Err(reason) = self
                        .inventory_ui
                        .ask_detach_delete(&self.world.inventory, &self.settings.inventory, &facts, item)
                    {
                        self.world.system_message(reason);
                    }
                }
            }
            CtxAction::Touch(key) => self.menu_touch(key),
            CtxAction::Sit { target, offset } => {
                if let Some(idx) = self.world.objects.index_of_uuid(&target)
                    && let Some(object) = self.world.objects.get(idx)
                {
                    self.send(NetCommand::RequestSit {
                        handle: object.key.region,
                        target,
                        offset,
                    });
                }
            }
            CtxAction::Zoom(p, id) => {
                let object = id.and_then(|id| self.zoom_focus_object(&id));
                self.camera.zoom_to(p, object, &mut self.world.agent, &self.settings.camera);
            }
            CtxAction::GoToAvatar(id) => self.travel_to_avatar(id, false),
            CtxAction::FollowAvatar(id) => self.travel_to_avatar(id, true),
            CtxAction::StopFollowing => self.stop_autopilot(true),
            CtxAction::AboutLand(point) => {
                let (gx, gy) = ui::minimap::to_global(&self.world, point);
                ui::land::LandUi::select_at_global(&mut self.world, gx, gy);
                self.open_about_land();
            }
            // handle_buy_land on the parcel LLToolPie selected
            CtxAction::BuyLand(point) => {
                let (gx, gy) = ui::minimap::to_global(&self.world, point);
                ui::land::LandUi::select_at_global(&mut self.world, gx, gy);
                self.open_buy_land(buy_land::BuyLandSource::Parcel, false);
            }
            CtxAction::BuyPass(point) => {
                let (gx, gy) = ui::minimap::to_global(&self.world, point);
                self.land_ui.buy_pass_at(&mut self.world, gx, gy);
            }
            CtxAction::SetPropertyLines(on) => {
                self.settings.world_overlays.property_lines = on;
                self.settings.save();
            }
            CtxAction::DisplayName => self.display_name_ui.open(&self.egui_ctx),
            CtxAction::HoverHeight => ui::widgets::open_floater(&self.egui_ctx, ui::hover_height::WINDOW, &mut self.hover_height_ui.open),
            CtxAction::ReportAbuse(target) => self.open_report_abuse(target),
            CtxAction::CreateLandmark => self.open_create_landmark(None),
            CtxAction::SetHomeHere => {
                if let Some(cmd) = self.world.set_home_here() {
                    self.send(cmd);
                }
            }
            CtxAction::ShowPlaceOnMap { x, y, z } => {
                self.world.map.show_location(x, y, z);
                self.show_world_map();
            }
            CtxAction::OpenAppearance { tab, editing } => {
                crate::ui::widgets::open_floater(&self.egui_ctx, "appearance", &mut self.panels.appearance);
                // "Change outfit" (tab 0) opens the outfit view in use,
                // the gallery or the list, rather than always the gallery
                if tab == 0 && !editing {
                    self.appearance_ui.open_outfits();
                } else {
                    self.appearance_ui.open(tab, editing);
                }
            }
            CtxAction::StandUp => self.send(NetCommand::OneShotControl(control::STAND_UP)),
            CtxAction::SitGround => self.send(NetCommand::OneShotControl(control::SIT_ON_GROUND)),
            CtxAction::ToggleFly => self.toggle_fly(),
            CtxAction::ResetCamera => self.reset_camera_view(),
            CtxAction::Im(id) => {
                self.open_conversation_to_type(id);
            }
            CtxAction::Call(id) => {
                if self.settings.audio.voice_enabled {
                    self.world.start_call(id);
                    if let Some(c) = self.world.calls.active.as_ref() {
                        self.chat_ui.open(c.conversation());
                    }
                    self.show_conversations();
                }
            }
            CtxAction::Profile(id) => self.profile_ui.open(&mut self.world, id),
            CtxAction::RosterProfile(id) => {
                self.profile_ui.open_in(&mut self.world, crate::world::names::NameScope::Roster, id);
            }
            CtxAction::ToggleBlock(id) => self.toggle_block_resident(id),
            CtxAction::ModerateGroupText { session, agent, allow } => {
                self.send(aurora_net::NetCommand::ModerateText { session, agent, allow });
            }
            CtxAction::GroupChatEject { group, agent } => {
                self.group_chat_confirm = Some(ui::chat::moderation::Confirm::Eject { group, agent });
            }
            CtxAction::GroupChatBan { group, agent } => {
                self.group_chat_confirm = Some(ui::chat::moderation::Confirm::Ban { group, agent });
            }
            CtxAction::BanFromAllGroups { agent, ban } => {
                self.group_chat_confirm = Some(ui::chat::moderation::Confirm::BanAll { agent, ban });
            }
            // the volumes of the call's participants: applied live, saved
            // once the slider rests
            CtxAction::SetVoiceVolume(id, v) => {
                self.world.calls.set_volume(id, v);
                self.volumes_save_at = Some(Instant::now() + std::time::Duration::from_millis(500));
            }
            // LLInspectAvatar::onClickMuteVolume: only the voice flag
            CtxAction::ToggleVoiceMute(id) => {
                use crate::world::mutes::{MuteType, flag};
                let name = self.world.legacy_name(&id).unwrap_or_else(|| self.world.social.name_of(&id));
                if self.world.voice_blocked(&id) {
                    self.world.unblock(id, &name, flag::VOICE_CHAT);
                } else if let Err(e) = self.world.block_flags(id, &name, MuteType::Agent, flag::VOICE_CHAT) {
                    self.world.system_message(e);
                }
            }
            CtxAction::ModerateVoice(target, mute) => {
                use aurora_net::voice_moderation::Target;
                let target = target.map_or(Target::Everyone, Target::Resident);
                self.send(NetCommand::ModerateVoice { target, mute });
            }
            // ticked when the block list or a local block covers the part
            // (`world::partial_blocks`), and always switched
            CtxAction::ToggleOwnerParticleFilter(id) => {
                use crate::world::partial_blocks::Part;
                self.world.follow_local_blocks(&self.settings.particle_filters);
                let on = !self.world.part_blocked(&id, Part::Particles);
                self.set_partial_block(id, Part::Particles, on);
            }
            CtxAction::SetOwnerSoundBlock { owner, flag, blocked } => {
                self.set_partial_block(owner, crate::world::partial_blocks::Part::Sound(flag), blocked)
            }
            CtxAction::InviteToGroup(id) => self.group_profile_ui.invite.choose_group(vec![id]),
            CtxAction::Share(id) => self.share_with(id, true),
            CtxAction::GiveCallingCard(id) => self.world.offer_calling_card(id),
            CtxAction::ToggleBlockObject { id, name } => {
                if let Err(e) = self.world.toggle_block_object(id, &name) {
                    self.world.system_message(e);
                }
            }
            CtxAction::BlockObjectOwner { owner, group_owned } => {
                if let Err(error) = self.world.block_object_owner(owner, group_owned) {
                    self.world.system_message(error);
                }
            }
            CtxAction::Edit(id) => {
                // pie menu "Edit": select the object, build floater on Edit (handle_object_edit)
                if let Some(idx) = self.world.objects.index_of_uuid(&id) {
                    self.build.click_select(&mut self.world, &self.settings.build, Some(idx), false);
                    self.build.open_build(crate::build::Tool::Edit);
                    self.build.edit_mode = crate::build::EditMode::Move;
                    self.flush_build();
                }
            }
            CtxAction::Inspect(id) => {
                self.photo_window_waits();
                self.inspect_object(id);
            }
            CtxAction::InspectAvatar(id) => self.inspect_avatar(id),
            CtxAction::Derender { id, permanent } => self.derender(id, permanent),

            CtxAction::ScriptInfo(id) => {
                let root = self
                    .world
                    .objects
                    .index_of_uuid(&id)
                    .map(|idx| linkset_root(&self.world, idx))
                    .and_then(|idx| self.world.objects.get(idx))
                    .map_or(id, |o| o.full_id);
                self.inspect_scripts(root);
            }
            CtxAction::ObjectInfo(id) => self.inspect_object_information(id),
            CtxAction::RefreshTextures(id) => self.refresh_object_textures(id),
            CtxAction::RefreshAvatarTextures(id) => self.refresh_avatar_textures(id),
            CtxAction::Rebake => self.rebake(),
            CtxAction::ReloadAvatar(id) => self.reload_avatar(id),
            CtxAction::Take(id) | CtxAction::TakeCopy(id) => {
                let copy = matches!(act, CtxAction::TakeCopy(_));
                self.take_object(id, copy, false);
            }
            CtxAction::Delete(id) => {
                if let Some(source) = self.blender_live.source_for_object(id) {
                    self.blender_live.object_action = Some((source, crate::blender_live::objects::Action::Derez));
                    return;
                }
                // (what goes with it when it is part of a selection too:
                // LLSelectMgr::selectDelete asks about all it deletes)
                let ids = self.build.action_objects(&self.world, &self.settings.build, id);
                match crate::build::delete_asks(&self.world, &ids) {
                    Some(warning) => self.delete_confirm = Some((DeleteAsked::Menu(id), warning)),
                    None => self.on_ctx_action(CtxAction::DeleteConfirmed(id)),
                }
            }
            CtxAction::DeleteConfirmed(id) => {
                if let Some(idx) = self.world.objects.index_of_uuid(&id)
                    && self.build.select_for_action(&mut self.world, &self.settings.build, idx)
                {
                    self.build.delete(&mut self.world);
                    self.flush_build();
                }
            }
            CtxAction::PayResident(id) => self.open_pay(id, false),
            CtxAction::Pay(id) | CtxAction::Buy(id) | CtxAction::Open(id) => {
                let action = match act {
                    CtxAction::Pay(_) => Action::Pay,
                    CtxAction::Buy(_) => Action::Buy,
                    _ => Action::Open,
                };
                if let Some(idx) = self.world.objects.index_of_uuid(&id)
                    && let Some(t) = interaction::menu_target(&self.world, idx, action)
                {
                    self.activate_object_action(t, idx, Vec3::ZERO, None);
                }
            }
            CtxAction::Unlink(id) => {
                if let Some(idx) = self.world.objects.index_of_uuid(&id)
                    && self.build.select_for_action(&mut self.world, &self.settings.build, idx)
                {
                    self.build.unlink(&mut self.world);
                    self.release_action_selection();
                }
            }
            CtxAction::SaveToObjectContents => {
                self.build.save_to_contents(&mut self.world);
                self.flush_build();
            }
            CtxAction::Link(id) => self.menu_link(id),
            CtxAction::TakeSeparate { id, copy } => self.take_object(id, copy, true),
            CtxAction::Return(id) => self.ask_return(id),
            CtxAction::Wear { id, point, add } => self.wear_object(id, point, add),
            CtxAction::Scripts { id, action } => self.ask_scripts(id, action),
            CtxAction::Drop(key) => {
                if let Some(source) = self
                    .world
                    .objects
                    .index_of(&key)
                    .and_then(|idx| self.world.objects.get(idx))
                    .and_then(|o| self.blender_live.source_for_object(o.full_id))
                {
                    self.blender_live.object_action = Some((source, crate::blender_live::objects::Action::Drop));
                } else {
                    self.ask_drop(key);
                }
            }
            CtxAction::SetParticleBlock { id, owner, blocked } => {
                if self.settings.particle_filters.set(id, owner, blocked) {
                    self.settings.save();
                }
            }
            CtxAction::AttachmentFavorite(item) => self.attachment_favorite(item),
            CtxAction::EditLinkedParts(on) => {
                self.build.set_edit_linked(&mut self.world, &mut self.settings.build, on);
                self.settings.save();
                self.flush_build();
            }
            // LLToolMgr::canEdit: not under @edit and @rez together
            CtxAction::Build if !self.build.open && !self.world.rlva_can_build() => {}
            CtxAction::Build => self.build.open_by_user(crate::build::Tool::Create, &self.settings.build),
            CtxAction::EditTerrain => self.build.open_build(crate::build::Tool::Land),
            CtxAction::SetRender(id, mode) => {
                self.set_avatar_render_settings(&[id], mode);
            }
            CtxAction::ResetSkeleton { avatar, animations } => self.reset_skeleton(avatar, animations),
            CtxAction::StopAnimations => self.stop_current_animations(),
            CtxAction::StopAnimationsKeepPermissions => self.stop_animations(false),
            CtxAction::Undeform => self.undeform_avatar(),
            CtxAction::RefreshAttachments => self.refresh_attachments(),
            CtxAction::AnswerTeleport { invite, accept } => {
                for c in self.world.answer_teleport_invite(invite, accept) {
                    if matches!(c, NetCommand::AcceptLure { .. }) {
                        self.request_user_teleport(c, String::new(), false);
                    } else {
                        self.send(c);
                    }
                }
            }
            CtxAction::AnswerInventoryOffer { offer, keep } => {
                for c in self.world.answer_inventory_offer(offer, keep) {
                    self.send(c);
                }
            }
            CtxAction::OfferTeleport(id) => {
                if self.world.rlva_can_offer_teleport(id) {
                    self.contacts_ui.ask_teleport_offer(vec![id], &self.world.rlva_lure_region());
                }
            }
            CtxAction::OpenPeople(tab) => {
                crate::ui::widgets::open_floater(&self.egui_ctx, crate::ui::people::WINDOW, &mut self.panels.people);
                self.panels.people_tab = tab;
            }
            CtxAction::ZoomAvatar(id) => {
                // a drawn avatar is followed; one only known by its map
                // position is a fixed point (handle_zoom_to_object with the
                // radar entry's position), followed once drawn
                self.zoom_awaited = None;
                if let Some(avatar) = self.zoom_focus_object(&id).filter(|o| o.1.avatar) {
                    self.camera.zoom_avatar(avatar, &mut self.world.agent, &self.settings.camera);
                } else if let Some(p) = self.unloaded_avatar_point(&id) {
                    self.camera.zoom_to(p, None, &mut self.world.agent, &self.settings.camera);
                    self.zoom_awaited = Some((id, p));
                }
            }
            CtxAction::TeleportToAvatar(id) | CtxAction::ShowOnMap(id) => {
                let teleport = matches!(act, CtxAction::TeleportToAvatar(_));
                // where the radar has it: with the bridge's height, for an
                // avatar whose coarse location has none
                let radar = self.radar.get(&id).filter(|e| e.range.is_some()).map(|e| e.position);
                let located = self.world.locate_avatar_from(id, teleport, radar);
                if located && !teleport {
                    self.show_world_map();
                } else if teleport && !located {
                    // FSRadar::teleportToAvatar: TeleportToAvatarNotPossible
                    self.world.system_notice(
                        aurora_i18n::tr!("app-chat-commands-cannot-teleport-to-this-avatar-its-altitude-is-unknown"),
                        crate::world::notice_topics::Topic::Warning,
                    );
                }
            }
            CtxAction::ShowPlaceInfo(region, pos) => {
                if let Some(region) = self.grid_region(&region) {
                    self.photo_window_waits();
                    self.show_place_profile(crate::world::place_details::Source::Link { region, pos });
                }
            }
            CtxAction::ShowPlace(region, pos) => {
                let Some(region) = self.grid_region(&region) else {
                    return;
                };
                // LLWorldMapHandler::handle: trackURL, then the map opens
                // centred on the place ("center")
                self.photo_window_waits();
                self.world.map.show_region(&region, pos);
                self.show_world_map();
            }
            CtxAction::TeleportToPlace(region, pos) if self.settings.confirm_teleports => {
                self.photo_window_waits();
                self.place_confirm = Some((region, pos, false));
            }
            CtxAction::TeleportToPlace(region, pos) => {
                self.teleport_to_location(region, pos);
            }
            CtxAction::AppLink(link) => {
                if link.opens_window() {
                    self.photo_window_waits();
                }
                self.run_app_link(link);
            }
            CtxAction::PageChat { channel, text } => self.ask_page_chat(channel, &text),
            CtxAction::OpenUrl(url) => self.open_web_link(url, None),
            CtxAction::OpenNamedLink { url, says } => self.open_named_link(url, says),
            CtxAction::OpenUrlExternal(url) => self.open_web_link(url, Some(crate::link_trust::BrowserEntryPoint::ExplicitExternal)),
            CtxAction::OpenNewWindowUrl { url, external } => self.open_new_window_link(url, external),
            CtxAction::TeleportToPlaceConfirmed(region, pos) => {
                self.teleport_to_location(region, pos);
            }
            CtxAction::GrantRights { friend, rights } => {
                let cmd = NetCommand::GrantUserRights { friend, rights };
                self.world.profile_command(&cmd);
                self.send(cmd);
            }
            CtxAction::SetInvisible(on) => self.world.set_invisible(on),
            CtxAction::AddFriend(id) => self.contacts_ui.ask_friendship(id),
            CtxAction::RemoveFriend(id) => self.contacts_ui.ask_remove_friend(id),
            CtxAction::RemoveFriends(ids) => self.contacts_ui.ask_remove_friends(ids),
            CtxAction::Conference(ids) => {
                self.world.start_text_conference(ids);
                self.show_conversations();
            }
            CtxAction::ConferenceCall(ids) => {
                if self.settings.audio.voice_enabled {
                    self.world.start_conference(ids);
                    self.show_conversations();
                }
            }
            CtxAction::OfferTeleports(ids) => {
                let ids = ids.into_iter().filter(|id| self.world.rlva_can_offer_teleport(*id)).collect();
                self.contacts_ui.ask_teleport_offer(ids, &self.world.rlva_lure_region());
            }
            CtxAction::RequestTeleport(id) => self.contacts_ui.ask_teleport_request(id, self.world.status.cfg.reject_teleports),
            CtxAction::ActivateGroup(id) => {
                if self.world.rlva_can_change_group() {
                    self.send(NetCommand::ActivateGroup(id));
                }
            }
            // the menu greys Join otherwise (ui::context::GroupLinkItems):
            // checked again for a click on a menu drawn before the change
            CtxAction::JoinGroup(id) => {
                if crate::ui::context::GroupLinkItems::of(&self.world, id, false).join {
                    self.group_profile_ui.join(&self.world, id);
                }
            }
            CtxAction::RequestGroupData(id) => self.world.search.request_group(id),
            CtxAction::PinGroup(id) => self.world.groups.toggle_favorite(id),
            CtxAction::LeaveGroup(id) => {
                if self.world.rlva_can_leave_group(id) {
                    self.contacts_ui.ask_leave_group(id);
                }
            }
            CtxAction::GroupChat(id) => {
                self.world.ui_sounds.push(UiSound::StartIm);
                self.world.start_group_chat(id, true);
                self.show_conversations();
            }
            CtxAction::GroupChatBlocked(id, on) => self.world.set_group_chat_blocked(id, on),
            CtxAction::GroupInProfile(id, on) => self.world.groups.set_list_in_profile(id, on),
            CtxAction::GroupNotices(id, on) => self.world.groups.set_accept_notices(id, on),
            CtxAction::ContactSet(edit) => crate::ui::contacts::apply_set_edit(&mut self.world, edit),
            CtxAction::NewContactSet(ids) => self.contacts_ui.ask_new_set_for(ids),
            CtxAction::MarkAvatars(ids, rgb) => self.world.avatar_marks.set(&ids, rgb),
            CtxAction::MarkCustom { ids, source } => {
                self.avatar_mark_ui = Some(ui::avatar_marks::CustomMark::new(&self.world, ids, self.avatar_mark_last, source));
            }
            CtxAction::ClearMarks(ids) => self.world.avatar_marks.clear(&ids),
            CtxAction::ClearAllMarks => self.world.avatar_marks.clear_all(),
            CtxAction::ShowHistory(conversation) => {
                let (title, source) = self.world.transcript_of(conversation);
                self.open_history(conversation, title, source);
            }
        }
    }

    /// The focus object a Zoom keeps the camera on (an attachment gives its
    /// avatar), when `id` is in view.
    fn zoom_focus_object(&self, id: &uuid::Uuid) -> Option<(uuid::Uuid, crate::camera::FocusObject)> {
        let idx = self.world.objects.index_of_uuid(id)?;
        crate::camera::pick_focus_object(&self.world, idx, Instant::now())
    }

    /// Where to look for an avatar the camera cannot follow yet: its radar
    /// position (exact when drawn, else its coarse location with a known
    /// height), else its map position. The object's own position is not
    /// used first: seated on a seat not loaded yet, it is relative to it.
    fn unloaded_avatar_point(&self, id: &uuid::Uuid) -> Option<glam::Vec3> {
        match self.radar.get(id) {
            Some(e) if e.range.is_some() => Some(e.position),
            _ => ui::context::avatar_position(&self.world, id),
        }
    }

    /// The resident a zoom waits for is drawn: the camera now follows it,
    /// unless it was moved off the point meanwhile (another focus, a reset,
    /// Alt-click…).
    pub(super) fn follow_awaited_zoom(&mut self) {
        let Some((id, point)) = self.zoom_awaited else {
            return;
        };
        let still_there =
            self.camera.focus_object_id().is_none() && self.camera.focus_point().is_some_and(|f| f.distance_squared(point) < 0.01);
        if !still_there {
            self.zoom_awaited = None;
        } else if let Some(avatar) = self.zoom_focus_object(&id).filter(|o| o.1.avatar) {
            self.zoom_awaited = None;
            self.camera.zoom_avatar(avatar, &mut self.world.agent, &self.settings.camera);
        }
    }
}

/// Whether a right click on `idx` selects it for its menu: any object but
/// an avatar, ours or someone else's attachment included
/// (LLToolPie::handleRightClickPick calls
/// LLToolSelect::handleObjectSelection before it looks at what it picked).
/// The Build window then shows someone's attachment, read-only
/// (`build::worn_by_other`).
fn selects_for_menu(world: &World, idx: usize) -> bool {
    world.objects.get(idx).is_some_and(|o| !o.is_avatar())
}

/// The root prim of object `idx`'s linkset (not the avatar it is worn by).
pub(super) fn linkset_root(world: &World, idx: usize) -> usize {
    let mut i = idx;
    for _ in 0..64 {
        let Some(o) = world.objects.get(i) else { break };
        // An avatar's script statistics concern the avatar, including while
        // seated. Its seat is a transform parent, not its script-info root.
        if o.is_avatar() {
            break;
        }
        match world.objects.parent_of(o) {
            Some(p) if world.objects.get(p).is_some_and(|po| !po.is_avatar()) => i = p,
            _ => break,
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with our avatar, someone else's, an attachment on each and
    /// a prim on the ground: (ours, theirs, our attachment, their
    /// attachment, prim).
    fn menu_world() -> (World, [usize; 5]) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut me = crate::demo::action_avatar(false);
        me.local_id = 99201;
        me.full_id = crate::demo::action_id(99201);
        world.agent_id = me.full_id;
        let mut other = me.clone();
        other.local_id = 99202;
        other.full_id = crate::demo::action_id(99202);
        let mut prim = me.clone();
        prim.local_id = 99203;
        prim.full_id = crate::demo::action_id(99203);
        prim.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut mine = prim.clone();
        mine.local_id = 99204;
        mine.full_id = crate::demo::action_id(99204);
        mine.parent_id = me.local_id;
        let mut theirs = prim.clone();
        theirs.local_id = 99205;
        theirs.full_id = crate::demo::action_id(99205);
        theirs.parent_id = other.local_id;
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![me, other, prim, mine, theirs],
        });
        let index = |local| world.objects.index_of_uuid(&crate::demo::action_id(local)).expect("fixture object");
        let indices = [99201, 99202, 99204, 99205, 99203].map(index);
        (world, indices)
    }

    #[test]
    fn right_click_selects_any_object_but_an_avatar() {
        let (world, [me, other, mine, theirs, prim]) = menu_world();
        assert!(!selects_for_menu(&world, me), "our avatar");
        assert!(!selects_for_menu(&world, other), "someone's avatar");
        assert!(selects_for_menu(&world, mine), "our attachment");
        assert!(selects_for_menu(&world, prim), "a prim of the world");
        // LLToolPie::handleRightClickPick selects someone's attachment too:
        // the Build window shows it, read-only (`worn_by_other`)
        assert!(selects_for_menu(&world, theirs), "someone's attachment");
    }

    #[test]
    fn script_information_of_a_seated_avatar_does_not_inspect_its_seat() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut avatar = crate::demo::action_avatar(false);
        avatar.local_id = 99101;
        avatar.full_id = crate::demo::action_id(99101);
        avatar.parent_id = 99100;
        let mut seat = avatar.clone();
        seat.local_id = 99100;
        seat.full_id = crate::demo::action_id(99100);
        seat.parent_id = 0;
        seat.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut attachment = seat.clone();
        attachment.local_id = 99102;
        attachment.full_id = crate::demo::action_id(99102);
        attachment.parent_id = 99101;
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![seat, avatar, attachment],
        });
        for local in [99100, 99101, 99102] {
            let index = world.objects.index_of_uuid(&crate::demo::action_id(local)).expect("fixture object");
            assert_eq!(linkset_root(&world, index), index, "local {local}");
        }
    }
}
