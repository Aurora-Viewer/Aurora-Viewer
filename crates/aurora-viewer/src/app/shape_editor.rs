// The Shape Studio's camera, depth of field, input, pose and demo are ported
// from MCD Next (MCDUnreal/Source/MCDNext/MCDAppearance.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

use super::*;
use crate::shape_editor::worn_shape;

impl App {
    pub(super) fn demo_shape_drag(&mut self) {
        if self.shape_ui.demo_drag.is_some() && self.shape_ui.models.is_empty() {
            self.shape_ui.demo_drag = Some(std::time::Instant::now());
        }
        let Some(start) = self.shape_ui.demo_drag else {
            return;
        };
        let elapsed = start.elapsed().as_secs_f32();
        let dragging = (2.0..8.0).contains(&elapsed);
        if dragging
            && let Some(draft) = &mut self.shape_ui.draft
            && let Some(param) = crate::shape_editor::catalog::PARAMS
                .iter()
                .filter(|p| p.group == 1)
                .min_by(|a, b| a.order.total_cmp(&b.order))
        {
            let value = param.min + (param.max - param.min) * (0.5 + 0.45 * (elapsed * 3.0).sin());
            draft.set(param, value);
            self.shape_ui.changed(&mut self.world);
        }
        self.shape_ui.editing = dragging;
    }
    pub(super) fn update_demo_shape_mesh(&mut self) {
        let Some(result) = self.shape_ui.demo_mesh.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.shape_ui.demo_mesh = None;
        match result {
            Ok(asset) => {
                self.scene
                    .meshes
                    .insert_local(crate::shape_editor::demo::ASSET, asset.data, asset.header, asset.skin);
                let object = if std::env::var("AURORA_DEMO_SHAPE").as_deref() == Ok("layered-head") {
                    crate::shape_editor::demo::layered_object(&self.world)
                } else {
                    crate::shape_editor::demo::object(&self.world)
                };
                if let Some(mut object) = object {
                    if std::env::var("AURORA_DEMO_SHAPE").as_deref() == Ok("pbr-head") {
                        let id = uuid::Uuid::from_u128(0xA0E0_5A9E_0000_0000_0000_0000_0000_0003);
                        self.scene.materials.resolve(&id);
                        self.scene.materials.on_material(
                            id,
                            Some(aurora_assets::PbrMaterial {
                                base_color_texture: Some(crate::scene::avatar::BAKES[0].2),
                                metallic_factor: 0.0,
                                roughness_factor: 0.7,
                                ..Default::default()
                            }),
                        );
                        object.extra.render_materials = vec![(0, id)];
                        // A conflicting TE tint makes the material replacement
                        // visible: a PBR head must retain the skin's own color.
                    }
                    self.world.apply(NetEvent::ObjectUpdates {
                        handle: self.world.main_region.unwrap_or_default(),
                        objects: vec![object],
                    });
                }
            }
            Err(error) => log::warn!("shape head fixture: {error}"),
        }
    }
    pub(super) fn open_shape_editor(&mut self, item: uuid::Uuid) {
        if !self.close_physics_editor_for_shape() {
            self.appearance_ui.message = aurora_i18n::tr!("physics-other-editor").into();
            return;
        }
        if self.wearable_ui.open && !self.wearable_ui.suspend_for_shape(&self.world) {
            if self.wearable_ui.draft.as_ref().is_some_and(|d| !d.dirty() && d.pending.is_none()) {
                // Keep the published local bakes in place while shape mode
                // switches the compositor to the saved layers of the outfit.
                self.wearable_ui.close_controls(&mut self.world);
            } else if !self.close_wearable_editor() {
                return;
            }
        }
        self.shape_ui.feet = self.settings.shape_height_feet;
        let studio = self.shape_studio_style();
        // the Studio keeps its own choice of slider pictures (off by default)
        self.shape_ui.hints = if studio {
            self.settings.shape_studio_hints
        } else {
            self.settings.shape_show_hints
        };
        let was_open = self.shape_ui.open;
        if let Some(command) = self.shape_ui.open_item(&mut self.world, item) {
            self.shape_ui.studio.active = studio;
            if studio {
                // the Studio's own camera: the view to give back on Done
                if self.shape_camera.is_none() {
                    self.shape_camera = Some(self.camera.clone());
                }
                if !was_open {
                    self.shape_ui.studio.glide = Default::default();
                    self.shape_ui.studio.fov = None;
                }
                self.shape_ui.studio.background = self.settings.shape_studio_background;
                self.shape_ui.studio.pose = self.settings.shape_studio_pose;
                let now = self.egui_ctx.input(|i| i.time);
                self.shape_ui.studio.begin(&self.world.avatar_lib.shape_params, None, now);
                // the account's local drafts (the demo's stay in memory:
                // the settings folder is shared by every viewer)
                let path = (!self.demo).then(|| crate::settings::account_dir(&self.world.agent_id).join("shape_drafts.json"));
                self.shape_ui.studio.drafts = crate::shape_editor::drafts::Drafts::open(path);
                self.shape_ui.studio.draft_offer = self.shape_ui.studio.drafts.latest_for(item);
            } else {
                self.focus_shape_category();
            }
            self.panels.appearance = false;
            if self.demo {
                let data = self.demo_documents.get(&item).cloned().map(Ok).unwrap_or_else(|| {
                    crate::world::inventory::wearable::create(0, &self.world.inventory.items[&item].name, self.world.agent_id)
                });
                let asset = self.world.inventory.items[&item].asset_id;
                self.shape_ui.loaded(&mut self.world, item, asset, &data);
            } else {
                self.send(command);
            }
        }
    }

    pub(super) fn focus_shape_category(&mut self) {
        if self.shape_ui.studio.active {
            return;
        }
        self.sync_appearance_camera();
        if !self.settings.appearance_camera_movement {
            return;
        }
        // The initial demo/login pose may not have been evaluated yet. Frame
        // the rendered skeleton once it exists, including its root height.
        if !self.world.avatar_poses.contains_key(&self.world.agent_id) {
            self.shape_ui.camera_pending = true;
            return;
        }
        let turned = self.customize_turns();
        if let Some((eye, target)) =
            crate::shape_editor::camera::view(&self.world, &self.scene, self.shape_ui.group, self.camera.fov_y, turned)
        {
            let (eye, target) = egui::AreaState::load(&self.egui_ctx, egui::Id::unique("shape_editor"))
                .map(|editor| {
                    crate::shape_editor::camera::beside_editor(
                        (eye, target),
                        self.camera.fov_y,
                        self.egui_ctx.content_rect(),
                        editor.rect(),
                    )
                })
                .unwrap_or((eye, target));
            self.camera
                .set_appearance_view(eye, target, &mut self.world.agent, &self.settings.camera);
            self.shape_ui.camera_pending = false;
        }
    }

    pub(super) fn shape_action(&mut self, action: ui::shape::Action) {
        match action {
            ui::shape::Action::Appearance(action) => self.appearance_editor_action(action),
            ui::shape::Action::Outfit => {
                ui::shape::request_close(&self.egui_ctx, &mut self.world, &mut self.shape_ui);
                // (now, or once unsaved changes are saved or discarded:
                // `shape_window`)
                self.shape_ui.then_appearance = true;
            }
            // Aurora's Avatar Studio, the shape's edits kept in the editor
            ui::shape::Action::AvatarStudio => self.panels.avatar_studio = true,
            ui::shape::Action::ShapeStudio => self.panels.avatar_studio = false,
            ui::shape::Action::Retry => {
                if let Some(item) = worn_shape(&self.world) {
                    self.open_shape_editor(item);
                }
            }
            ui::shape::Action::Save(name) => {
                if let Some(command) = self.shape_ui.save(&self.world, name) {
                    if self.demo {
                        self.demo_save_wearable(command);
                    } else {
                        self.send(command);
                    }
                }
            }
        }
    }

    pub(super) fn appearance_editor_action(&mut self, action: ui::shape::AppearanceAction) {
        match action {
            ui::shape::AppearanceAction::Camera(enabled) => self.settings.appearance_camera_movement = enabled,
            ui::shape::AppearanceAction::Pose(enabled) => self.settings.customize_animation = enabled,
        }
        self.sync_appearance_camera();
        self.settings.save();
    }

    /// Capture the return view only while automatic framing owns the camera.
    /// Turning it off keeps the displayed view, including when the editor closes.
    pub(super) fn sync_appearance_camera(&mut self) {
        // the Studio frames by itself (its camera pill), whatever the
        // Legacy editor's Camera switch says, until it has glided back
        let studio = &self.shape_ui.studio;
        if studio.active && (self.shape_ui.open || studio.returning || studio.shown) {
            return;
        }
        if !self.settings.appearance_camera_movement {
            if self.shape_camera.take().is_some() {
                self.camera.stop_appearance_view();
            }
            self.shape_ui.camera_pending = false;
            self.wearable_ui.camera_pending = false;
        } else if (self.shape_ui.open || self.wearable_ui.open) && self.shape_camera.is_none() {
            self.shape_camera = Some(self.camera.clone());
            self.shape_ui.camera_pending |= self.shape_ui.open;
            self.wearable_ui.camera_pending |= self.wearable_ui.open;
        }
    }

    pub(super) fn demo_shape_editor(&mut self) {
        if !self.demo {
            return;
        }
        let studio_mode = std::env::var("AURORA_DEMO_SHAPE_STUDIO").ok();
        let Some(mode) = std::env::var("AURORA_DEMO_SHAPE").ok().or_else(|| studio_mode.clone()) else {
            return;
        };
        if mode == "t-pose" {
            self.settings.customize_animation = true;
            for (id, done) in [
                (super::avatar_health::ANIM_CUSTOMIZE, false),
                (super::avatar_health::ANIM_CUSTOMIZE_DONE, true),
            ] {
                self.scene.anims.insert(
                    id,
                    std::sync::Arc::new(crate::scene::anim::BoundAnim::bind(
                        crate::shape_editor::demo::customize_animation(done),
                        &self.world.avatar_lib.rig,
                    )),
                );
            }
        }
        crate::world::appearance::seed_demo(&mut self.world.inventory, self.world.agent_id);
        let Some(item) = worn_shape(&self.world) else {
            return;
        };
        if let Some(info) = self.world.inventory.items.get_mut(&item) {
            info.name = aurora_i18n::tr!("shape-demo-name").into();
            if mode == "readonly" {
                info.owner_mask &= !0x4000;
            }
            if mode == "nocopy" {
                info.owner_mask &= !0x8000;
            }
        }
        self.panels.perf = false;
        self.panels.inventory = false;
        self.panels.appearance = false;
        self.panels.people = false;
        self.panels.chat = false;
        self.panels.minimap = false;
        self.open_shape_editor(item);
        self.shape_ui.group = match mode.as_str() {
            "head" | "mesh-head" | "static-head" | "mesh-drag" | "pbr-head" | "layered-head" => 1,
            "eyes" => 2,
            "ears" => 3,
            "nose" => 4,
            "mouth" => 5,
            "chin" => 6,
            "torso" => 7,
            "legs" => 8,
            _ => 0,
        };
        if mode == "save-as" {
            self.shape_ui.copy_name = Some(aurora_i18n::tr!("shape-demo-name").into());
        }
        if let Some(draft) = &mut self.shape_ui.draft {
            if mode == "male" {
                draft.edited.params.insert(80, 1.0);
            }
            if mode == "dirty" {
                draft.edited.params.insert(33, 2.0);
                self.shape_ui.close_confirmation = true;
            }
            if mode == "saving" {
                draft.pending = Some(uuid::Uuid::from_u128(91));
            }
        }
        if mode == "save-feedback" {
            self.shape_ui.message = format!(
                "{} {}",
                aurora_i18n::tr!("shape-save-unconfirmed"),
                aurora_i18n::tr!("shape-save-interrupted")
            );
        }
        self.shape_ui.changed(&mut self.world);
        // AURORA_DEMO_SHAPE_XML=<file>: the Import button's path without its dialog.
        if let Ok(path) = std::env::var("AURORA_DEMO_SHAPE_XML")
            && let Some(draft) = &self.shape_ui.draft
        {
            self.shape_ui.xml.start_file(&self.egui_ctx, draft, path.into());
        }
        // AURORA_DEMO_SHAPE_XML_EXPORT=<file>: the Export button's path without
        // its dialog, under the same permission rule (`readonly` refuses it).
        if let Ok(path) = std::env::var("AURORA_DEMO_SHAPE_XML_EXPORT")
            && let Some(draft) = &self.shape_ui.draft
        {
            let allowed = draft.can_export_xml(&self.world);
            let lad = &self.world.avatar_lib.shape_params;
            if let Err(message) = self
                .shape_ui
                .xml_export
                .start_file(&self.egui_ctx, draft, allowed, lad, path.into())
            {
                self.shape_ui.message = message;
            }
        }
        self.focus_shape_category();
        if let Some(studio_mode) = studio_mode {
            self.demo_shape_studio(&studio_mode);
        }
        if mode == "mesh-drag" {
            self.shape_ui.demo_drag = Some(std::time::Instant::now());
        }
        if matches!(
            mode.as_str(),
            "mesh-head" | "static-head" | "mesh-drag" | "pbr-head" | "layered-head"
        ) {
            let (tx, rx) = std::sync::mpsc::channel();
            self.shape_ui.demo_mesh = Some(rx);
            let library = self.world.avatar_lib.clone();
            self.scene.jobs.run(move || {
                let result = if mode == "layered-head" {
                    crate::shape_editor::demo::layered_asset(&library)
                } else {
                    crate::shape_editor::demo::asset(&library, mode != "static-head")
                };
                let _ = tx.send(result);
            });
        }
    }

    /// The Studio drives the camera's view (open, or gliding back).
    pub(super) fn shape_studio_owns_camera(&self) -> bool {
        self.shape_ui.studio.active && !self.shape_ui.studio.suspended && (self.shape_ui.open || self.shape_ui.studio.returning)
    }

    /// The Studio hides the HUDs while it is open, unless its HUDs switch
    /// shows them (`Session::huds`). Viewer-side only: the Show HUDs
    /// setting is not touched, so they come back as they were when the
    /// Studio closes. A HUD locked by RLVa stays shown, as with Show HUDs.
    pub(super) fn shape_studio_hides_huds(&self) -> bool {
        let st = &self.shape_ui.studio;
        self.shape_ui.open && st.active && !st.suspended && !st.huds && !self.world.rlva_has_locked_hud()
    }

    /// The HUDs going away for the Studio end a HUD drag, hold or media
    /// focus once, as hiding them from the menu does.
    pub(super) fn update_shape_studio_huds(&mut self) {
        let hide = self.shape_studio_hides_huds();
        if hide && !self.shape_ui.studio.huds_hidden {
            self.leave_huds();
        }
        self.shape_ui.studio.huds_hidden = hide;
    }

    /// The Shape Studio's pose (MCD Next's UpdateLocalPose, MCDAppearance.cpp),
    /// drawn on our avatar on this viewer only, every frame while the Studio
    /// is open. AO (the default) draws our avatar's own animations; Standard,
    /// A or T draw their pose for the body being edited. Nothing is sent: the
    /// Studio asks the simulator for no customise animation (MCD Next's rule,
    /// `appearance_editing`), so the other residents keep seeing our AO. A
    /// change of pose and the way back when the Studio closes blend through
    /// the poses' own ease in and out.
    pub(super) fn update_shape_studio_pose(&mut self) {
        use super::avatar_health::{ANIM_CUSTOMIZE, ANIM_CUSTOMIZE_DONE};
        use crate::world::PlayingAnimation;
        let now = std::time::Instant::now();
        let open = self.shape_ui.open && self.shape_ui.studio.active && !self.world.agent_id.is_nil();
        let st = &mut self.shape_ui.studio;
        if open {
            st.pose_grace = Some(now + std::time::Duration::from_secs(4));
        }
        let grace = st.pose_grace.is_some_and(|until| now < until);
        if !open && !grace {
            st.pose_grace = None;
            st.pose_playing = None;
            st.pose_key = None;
            st.pose_from = None;
            if self.world.editor_pose.take().is_some() {
                log::info!("shape studio pose: off");
            }
            return;
        }
        let female = self
            .shape_ui
            .draft
            .as_ref()
            .map(|d| !crate::shape_editor::studio::is_male(&d.edited.params));
        let local = open.then(|| st.pose.local()).flatten();
        let rig = self.scene.avatar_lib.rig.clone();
        let key = local.zip(female).map(|(l, f)| l.id(f));
        let drawn = match (local, female) {
            (Some(local), Some(female)) => {
                let id = local.id(female);
                let start = match st.pose_playing {
                    Some((playing, start)) if playing == id => start,
                    _ => {
                        self.scene.anims.insert(
                            id,
                            std::sync::Arc::new(crate::scene::anim::BoundAnim::bind(local.animation(female), &rig)),
                        );
                        log::info!("shape studio pose: {local:?}, {}", if female { "female" } else { "male" });
                        st.pose_playing = Some((id, now));
                        now
                    }
                };
                vec![PlayingAnimation::from_signal(id, 0, start, None)]
            }
            // the draft is still loading: what is drawn stays a moment
            (Some(_), None) => return,
            (None, _) => {
                if st.pose_playing.take().is_some() || self.world.editor_pose.is_none() {
                    log::info!(
                        "shape studio pose: {}",
                        if open {
                            "AO, without the customise animation"
                        } else {
                            "closed, the turn back hidden"
                        }
                    );
                }
                let own = self.world.ao_pose.clone().unwrap_or_else(|| self.world.own_signals().to_vec());
                own.into_iter()
                    .filter(|a| a.id != ANIM_CUSTOMIZE_DONE && !(open && a.id == ANIM_CUSTOMIZE))
                    .collect()
            }
        };
        // A change of pose is a crossfade. The studio poses sit above the
        // AO (pose::PRIORITY) and ease in and out over 0.5 s: leaving a pose,
        // it eases out over the AO, which comes back underneath at once.
        // Towards a pose, what was drawn (the AO or another pose) stays under
        // it until it has fully eased in: dropped at once, an AO whose
        // animations have no ease out let the skeleton's rest (a T pose)
        // flash through.
        let st = &mut self.shape_ui.studio;
        if st.pose_key != Some(key) {
            if st.pose_key.is_some() && key.is_some() {
                st.pose_from = Some((std::mem::take(&mut st.pose_target), now + POSE_HOLD));
            }
            st.pose_key = Some(key);
        }
        st.pose_target = drawn.clone();
        let mut drawn = drawn;
        match &st.pose_from {
            Some((from, until)) if now < *until => {
                for a in from {
                    if !drawn.iter().any(|b| b.id == a.id) {
                        drawn.push(*a);
                    }
                }
            }
            Some(_) => st.pose_from = None,
            None => {}
        }
        self.world.editor_pose = Some(drawn);
    }

    /// The style the shape editor opens in: the Shape Studio unless
    /// Preferences › Aurora asks for the Legacy window. The demo's
    /// `AURORA_DEMO_SHAPE` scenarios were written for the Legacy window and
    /// keep it; `AURORA_DEMO_SHAPE_STUDIO` opens the Studio.
    fn shape_studio_style(&self) -> bool {
        if self.demo {
            if std::env::var_os("AURORA_DEMO_SHAPE_STUDIO").is_some() {
                return true;
            }
            if std::env::var_os("AURORA_DEMO_SHAPE").is_some() {
                return false;
            }
        }
        !self.settings.classic_shape_editor
    }

    /// The shape editor's window of the frame, in its style, and what
    /// follows it: the hint images, the actions, the camera.
    pub(super) fn shape_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, projector: &ui::hud::Projector) {
        self.update_demo_shape_mesh();
        self.shape_ui.update(&mut self.world, &self.scene, ctx);
        let shape_preferences = (self.shape_ui.hints, self.shape_ui.feet);
        let shape_group = self.shape_ui.group;
        let was_open = self.shape_ui.open;
        let studio = self.shape_ui.studio.active;
        let (shape_actions, visible) = if studio {
            let now = std::time::Instant::now();
            let joints: std::collections::HashMap<&'static str, glam::Vec3> = ui::shape_studio::JOINTS
                .iter()
                .filter_map(|name| {
                    self.scene
                        .joint_world(&self.world, &self.world.agent_id, name, now)
                        .map(|w| (*name, w))
                })
                .collect();
            let frame = ui::shape_studio::Frame {
                projector,
                joints: &joints,
                eye: self.camera.position,
                focus: self.camera.target,
                suspended: self.shape_ui.studio.suspended,
                unix_now: chrono::Utc::now().timestamp(),
            };
            ui::shape_studio::show(ctx, p, &mut self.world, &mut self.shape_ui, &frame)
        } else {
            ui::shape::show(ctx, p, &mut self.world, &mut self.shape_ui, (&self.settings).into())
        };
        self.demo_shape_drag();
        // (after the window: its drag holds while the camera frames)
        self.demo_shape_studio_drag(ctx);
        if shape_preferences != (self.shape_ui.hints, self.shape_ui.feet) {
            if studio {
                self.settings.shape_studio_hints = self.shape_ui.hints;
            } else {
                self.settings.shape_show_hints = self.shape_ui.hints;
            }
            self.settings.shape_height_feet = self.shape_ui.feet;
            self.settings.save();
        }
        if std::mem::take(&mut self.shape_ui.studio.background_changed) {
            self.settings.shape_studio_background = self.shape_ui.studio.background;
            self.settings.save();
        }
        if std::mem::take(&mut self.shape_ui.studio.pose_changed) {
            self.settings.shape_studio_pose = self.shape_ui.studio.pose;
            self.settings.save();
        }
        self.shape_ui.request_hints(&self.world, &self.scene.jobs, ctx, &visible);
        for action in shape_actions {
            self.shape_action(action);
        }
        if self.shape_ui.then_appearance && !self.shape_ui.open {
            self.shape_ui.then_appearance = false;
            self.panels.appearance = true;
        }
        if studio {
            // (closed in this pass, or since the last one: a save's answer
            // closes the Studio outside its window)
            let shown = std::mem::replace(&mut self.shape_ui.studio.shown, self.shape_ui.open);
            if (was_open || shown) && !self.shape_ui.open {
                // Done: the camera glides back before the normal one returns
                self.shape_ui.studio.returning = self.shape_ui.studio.glide.valid;
            }
            self.shape_studio_camera(ctx);
        } else if self.shape_ui.open && self.shape_camera.is_some() && (self.shape_ui.group != shape_group || self.shape_ui.camera_pending)
        {
            self.focus_shape_category();
        }
        if !self.shape_ui.open
            && !self.wearable_ui.open
            && !self.shape_ui.studio.returning
            && let Some(camera) = self.shape_camera.take()
        {
            self.camera = camera;
            self.shape_ui.studio.glide = Default::default();
            self.shape_ui.studio.fov = None;
        }
        if !self.shape_ui.open && !self.shape_ui.studio.returning && self.shape_ui.studio.fade <= 0.0 {
            self.shape_ui.studio.active = false;
        }
    }

    /// The Studio's camera (MCD `AdjustCamera`): each category framed by its
    /// region, the avatar in the middle of the free area, gliding there
    /// without overshoot, with a longer lens; the pill's choice, the orbit
    /// and the zoom on top. Done glides back to the normal camera, then
    /// gives it back. The view goes through the camera's track override,
    /// so the camera underneath (the one given back) is left as it was.
    fn shape_studio_camera(&mut self, ctx: &egui::Context) {
        use crate::shape_editor::studio;
        let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
        let open = self.shape_ui.open;
        self.shape_ui.studio.suspended = self.avatar_studio.active || self.panels.avatar_studio;
        let s = &mut self.shape_ui.studio;
        if s.suspended {
            // Aurora's Avatar Studio has the view (its own camera)
            s.fade = 0.0;
            return;
        }
        // the look fades in over about 0.4 s, out faster
        s.fade = if open && !s.returning {
            (s.fade + dt / 0.4).min(1.0)
        } else {
            (s.fade - dt / 0.25).max(0.0)
        };
        let want_bg = if s.background { 1.0 } else { 0.0 };
        s.background_fade += (want_bg - s.background_fade) * (dt / 0.35).min(1.0);
        let screen = ctx.content_rect();
        let aspect = screen.width() / screen.height().max(1.0);
        if open && !s.returning {
            let target = s.camera_target();
            let frame = target.frame();
            let now = std::time::Instant::now();
            let id = self.world.agent_id;
            let joint = |name: &str| self.scene.joint_world(&self.world, &id, name, now);
            let joint_mid = joint("mHead")
                .zip(joint("mFootLeft"))
                .map(|(h, f)| (h + glam::Vec3::Z * 0.12 + f) * 0.5);
            let point = match frame.joint {
                None => joint_mid,
                Some(j) => joint(j).map(|w| w + glam::Vec3::Z * frame.up),
            };
            let height = self.shape_ui.draft.as_ref().map_or(1.8, |d| {
                ui::shape_studio::stature_cached(&mut self.shape_ui.studio.stature, &self.world, &d.edited.params)
            });
            let turned = self.customize_turns();
            let s = &mut self.shape_ui.studio;
            let Some(point) = point else {
                return;
            };
            // the wheel zooms out at least to the whole body, from every
            // category; the point looked at moves to the body's middle on
            // the way
            let full_height = height * 1.3;
            let own_height = if frame.frame_height > 0.0 {
                frame.frame_height
            } else {
                full_height
            };
            s.zoom_max = (full_height * 1.1 / own_height).max(2.2);
            s.zoom = s.zoom.clamp(studio::ZOOM_MIN, s.zoom_max);
            let base_height = own_height * s.zoom;
            let point = match joint_mid {
                Some(m) if full_height > own_height && s.zoom > 1.0 => {
                    let t = ((base_height - own_height) / (full_height - own_height)).clamp(0.0, 1.0);
                    point.lerp(m, t)
                }
                _ => point,
            };
            let yaw = crate::shape_editor::camera::facing(&self.world, now, turned);
            let lens = target.lens_deg();
            let lens_fov_y = |deg: f32| 2.0 * ((deg.to_radians() * 0.5).tan() / aspect.max(0.1)).atan();
            // the avatar in the middle of what the panel leaves free, and
            // the views that fill the picture clear of the bars
            let free = ui::shape_studio::free_area(ctx);
            let shift = studio::screen_shift(screen.width(), free.left() - screen.left(), screen.right() - free.right());
            let band = ui::shape_studio::clear_band(ctx);
            let tall = screen.height().max(1.0);
            let (fit, rise) = studio::clear_of_bars(
                base_height,
                (band.top() - screen.top()) / tall,
                (screen.bottom() - band.bottom()) / tall,
            );
            let base_height = base_height * fit;
            let aim = point - glam::Vec3::Z * (rise * base_height);
            // walls (a house): a few times a second the line from the avatar
            // to the wanted eye is checked against the scene; blocked, the
            // camera turns to a free side, else comes closer than the wall
            // with a wider lens (MCD `AdjustCamera`)
            let now_s = ctx.input(|i| i.time);
            if now_s - s.wall_check_at > 0.25 {
                s.wall_check_at = now_s;
                let mut f0 = frame;
                f0.frame_height = base_height;
                let (vfov0, hfov0) = (lens_fov_y(lens), lens.to_radians());
                let orbit = s.orbit_deg;
                // (the eye as the view will have it, moved aside for the panel)
                let eye_at = |extra: f32| studio::frame_camera(&f0, aim, yaw, height, vfov0, hfov0, shift, orbit + extra).0;
                let block = |eye: glam::Vec3| {
                    let dir = (eye - point).normalize_or_zero();
                    self.scene.segment_block(&self.world, point + dir * 0.3, eye, now)
                };
                let zero_free = block(eye_at(0.0)).is_none();
                s.free_since = if zero_free { s.free_since.or(Some(now_s)) } else { None };
                let mut found = false;
                if zero_free && (s.auto_orbit_goal == 0.0 || s.free_since.is_some_and(|t| now_s - t > 1.5)) {
                    s.auto_orbit_goal = 0.0;
                    s.dist_scale_goal = 1.0;
                    found = true;
                }
                if !found && s.auto_orbit_goal != 0.0 && block(eye_at(s.auto_orbit_goal)).is_none() {
                    s.dist_scale_goal = 1.0;
                    found = true;
                }
                for extra in studio::FREE_SIDES {
                    if found {
                        break;
                    }
                    if block(eye_at(extra)).is_none() {
                        s.auto_orbit_goal = extra;
                        s.dist_scale_goal = 1.0;
                        found = true;
                    }
                }
                if !found {
                    let e0 = eye_at(0.0);
                    let full = e0.distance(point).max(0.1);
                    let wall = block(e0).unwrap_or(full);
                    s.auto_orbit_goal = 0.0;
                    // in front of the wall
                    s.dist_scale_goal = ((wall + 0.3 - 0.25) / full).clamp(0.2, 1.0);
                }
            }
            s.auto_orbit += (s.auto_orbit_goal - s.auto_orbit) * (dt / 0.35).min(1.0);
            s.dist_scale += (s.dist_scale_goal - s.dist_scale) * (dt / 0.25).min(1.0);
            let wide = studio::widened_fov(lens, s.dist_scale);
            let mut f = frame;
            f.frame_height = base_height * studio::tightening(lens, s.dist_scale);
            let vfov = lens_fov_y(wide);
            let hfov = wide.to_radians();
            let (eye, focus) = studio::frame_camera(&f, aim, yaw, height, vfov, hfov, shift, s.orbit_deg + s.auto_orbit);
            // while a slider is dragged the view holds still: the body
            // changes in a calm picture, the camera follows once it is let
            // go (measured: re-framed every frame, it moved up to 3 cm a
            // frame during a drag, `AURORA_DEMO_SHAPE_STUDIO=drag`)
            let (eye, focus) = if s.drag.is_some() && !s.demo_hold && s.glide.valid {
                *s.held_view.get_or_insert((eye, focus))
            } else {
                s.held_view = None;
                (eye, focus)
            };
            if !s.glide.valid {
                s.glide.reset(self.camera.position, self.camera.target);
                s.fov = Some(self.camera.fov_y);
            }
            s.glide.step(eye, focus, dt, 0.38);
            let fov = s.fov.unwrap_or(vfov);
            let fov = fov + (vfov - fov) * (dt / 0.3).min(1.0);
            s.fov = Some(fov);
            s.focus_distance = s.glide.eye.distance(point);
            let pose = crate::camera::track::Pose::from_view(s.glide.eye, s.glide.focus - s.glide.eye, glam::Vec3::Z, fov);
            self.camera.set_track_view(Some(pose));
        } else if s.returning {
            let Some(back) = &self.shape_camera else {
                s.returning = false;
                self.camera.set_track_view(None);
                return;
            };
            let (eye, focus, want) = (back.position, back.target, back.fov_y);
            s.glide.step(eye, focus, dt, 0.3);
            let fov = s.fov.unwrap_or(want);
            let fov = fov + (want - fov) * (dt / 0.3).min(1.0);
            s.fov = Some(fov);
            if s.glide.arrived(eye, focus) && (fov - want).abs() < 0.003 {
                s.returning = false;
                s.glide = Default::default();
                self.camera.set_track_view(None);
            } else {
                let pose = crate::camera::track::Pose::from_view(s.glide.eye, s.glide.focus - s.glide.eye, glam::Vec3::Z, fov);
                self.camera.set_track_view(Some(pose));
            }
        }
    }

    /// The Studio's depth of field: the world blurred behind the avatar, a
    /// zone of half a metre around it sharp, fading with the Studio and its
    /// Background switch (MCD `UpdateDepthOfField`).
    pub(super) fn shape_studio_lens(&self, view: crate::dof::View) -> Option<aurora_render::DepthOfField> {
        use crate::shape_editor::studio;
        let s = &self.shape_ui.studio;
        let weight = s.fade * s.background_fade;
        if !s.active || s.suspended || weight <= 0.01 {
            return None;
        }
        let settings = crate::dof::Settings {
            enabled: true,
            f_number: studio::blur_f_number(weight),
            ..self.settings.dof.clone()
        };
        let near = (s.focus_distance - studio::SHARP_DEPTH * 0.5).max(0.3);
        let mut lens = crate::dof::lens(&settings, near, view, false);
        lens.focus_far = s.focus_distance + studio::SHARP_DEPTH * 0.5;
        Some(lens)
    }

    /// The Studio has the world's pointer: open and its view on screen (not
    /// Avatar Studio's, not the photo viewfinder's).
    fn shape_studio_takes_pointer(&self) -> bool {
        let st = &self.shape_ui.studio;
        self.shape_ui.open && st.active && !st.suspended && !self.viewfinder_on()
    }

    /// A HUD under the pointer keeps it, as in Avatar Studio (`studio_mouse`):
    /// one shown by the HUDs switch, or locked by RLVa. None while the Studio
    /// hides them, they are then not listed for picking.
    fn shape_studio_over_hud(&self) -> bool {
        self.scene.hud_click_pick(&self.world, self.cursor_pos).is_some()
            || (self.hud_drag_requested() && self.scene.hud_move_pick(&self.world, self.cursor_pos).is_some())
    }

    /// A press in the 3D view while the Studio is open turns the camera
    /// around the avatar (MCD `WorldInput`); it clicks nothing in the world,
    /// except a shown HUD, and with the Build tools open it is theirs.
    pub(super) fn shape_studio_mouse(&mut self, button: winit::event::MouseButton, pressed: bool, over_ui: bool) -> bool {
        if button != winit::event::MouseButton::Left {
            return false;
        }
        // (the release is ours if the press was, whatever opened since)
        if !pressed {
            return std::mem::take(&mut self.shape_ui.studio.turning);
        }
        if over_ui || self.build.open || !self.shape_studio_takes_pointer() || self.shape_studio_over_hud() {
            return false;
        }
        self.shape_ui.studio.turning = true;
        true
    }

    /// The mouse moved while turning: a point is 0.35° around the avatar.
    pub(super) fn shape_studio_drag(&mut self, dx: f32) -> bool {
        let s = &mut self.shape_ui.studio;
        if !(self.shape_ui.open && s.active && s.turning) {
            return false;
        }
        s.orbit_deg += dx * 0.35;
        true
    }

    /// The wheel over the 3D view zooms the Studio's framing.
    pub(super) fn shape_studio_scroll(&mut self, steps: f32) -> bool {
        // (a HUD selected in Build zooms the HUD view, wherever the pointer is)
        if steps == 0.0
            || !self.shape_studio_takes_pointer()
            || (self.build.open && self.build.hud_selected(&self.world))
            || self.shape_studio_over_hud()
        {
            return false;
        }
        let s = &mut self.shape_ui.studio;
        s.zoom = (s.zoom * 0.9f32.powf(steps)).clamp(crate::shape_editor::studio::ZOOM_MIN, s.zoom_max);
        true
    }

    /// `AURORA_DEMO_SHAPE_STUDIO=<mode>`'s views, as MCD Next's appearance
    /// demo shows them: a category with edits, the pin and the glow held.
    fn demo_shape_studio(&mut self, mode: &str) {
        use crate::shape_editor::studio::{self, CamTarget, Cat};
        let now = self.egui_ctx.input(|i| i.time);
        if self.shape_ui.studio.catalogue.is_empty() {
            self.shape_ui.studio.catalogue = studio::catalogue(&self.world.avatar_lib.shape_params);
        }
        let index = |cat| self.shape_ui.studio.catalogue.iter().position(|c| c.cat == cat).unwrap_or(0);
        let edits: (Cat, &[(i32, i32)], i32) = match mode {
            "nose" | "compare" => (Cat::Nose, &[(2, 88), (517, 30)], 2),
            "torso" => (Cat::Torso, &[(105, 95), (157, 80)], 105),
            "hips" => (Cat::Legs, &[(795, 95), (37, 85)], 795),
            "head" => (Cat::Head, &[(682, 70)], 682),
            "zoom-out" => (Cat::Head, &[], 0),
            "legs" => (Cat::Legs, &[(692, 80)], 692),
            _ => (Cat::Body, &[], 0),
        };
        let head = index(Cat::Head);
        let (cat, values, pin) = edits;
        let i = index(cat);
        self.shape_ui.studio.pick(i, now);
        if let Some((d, h)) = self.shape_ui.studio_parts() {
            for (id, v) in values {
                if let Some(param) = crate::shape_editor::catalog::PARAMS.iter().find(|p| p.id == *id) {
                    studio::set(d, param, *v);
                }
            }
            h.commit(d);
        }
        let s = &mut self.shape_ui.studio;
        if pin != 0 {
            s.demo_hold = true;
            s.hover = Some(pin);
            s.drag = Some(pin);
            if let Some(region) = s.slider(pin).map(|(_, sl)| sl.region) {
                s.light(region, now);
            }
        }
        match mode {
            "compare" => {
                s.demo_compare = true;
                s.hover = None;
                s.drag = None;
            }
            "search" => s.query = "lips".into(),
            "face" => s.manual = Some(CamTarget::Face),
            "plain" => s.background = false,
            // the pose buttons (this run only: the setting is left as it is)
            "pose-a" => s.pose = crate::shape_editor::pose::Pose::A,
            "pose-t" => s.pose = crate::shape_editor::pose::Pose::T,
            "pose-standard" => s.pose = crate::shape_editor::pose::Pose::Standard,
            "turn" => s.orbit_deg = 120.0,
            // the turn slider a quarter to the left: the avatar faces its
            // left (set, not added: the demo's mode may be applied again)
            "turn-left" => s.set_turn_angle(90.0),
            // turned by hand on Body, locked, then Head picked: the camera
            // stays on the whole body, turned
            "locked" => {
                s.orbit_deg = 60.0;
                s.set_locked(true);
                s.pick(head, now);
            }
            // Head, zoomed out by the wheel as far as it goes: the whole body
            "zoom-out" => {
                s.zoom = f32::MAX;
            }
            // the HUDs switch on: the worn HUDs (`AURORA_DEMO_HUDS=1`) drawn
            "huds" => {
                s.huds = true;
            }
            // a draft of this shape from earlier, offered to continue
            "draft" => {
                if let Some(draft) = self.shape_ui.draft.as_ref() {
                    let mut saved = crate::shape_editor::Draft {
                        item: draft.item.clone(),
                        original: draft.original.clone(),
                        edited: draft.original.clone(),
                        pending: None,
                    };
                    if let Some(p) = crate::shape_editor::catalog::PARAMS.iter().find(|p| p.id == 2) {
                        studio::set(&mut saved, p, 95);
                    }
                    s.drafts.save(&saved, chrono::Utc::now().timestamp() - 3600);
                    s.draft_offer = Some(0);
                }
            }
            // two drafts, one renamed, and the Drafts menu open: rename and
            // delete on each row, the date greyed at its end
            "drafts-menu" => {
                if let Some(draft) = self.shape_ui.draft.as_ref() {
                    let mut saved = crate::shape_editor::Draft {
                        item: draft.item.clone(),
                        original: draft.original.clone(),
                        edited: draft.original.clone(),
                        pending: None,
                    };
                    let unix_now = chrono::Utc::now().timestamp();
                    if let Some(p) = crate::shape_editor::catalog::PARAMS.iter().find(|p| p.id == 2) {
                        studio::set(&mut saved, p, 95);
                    }
                    s.drafts.save(&saved, unix_now - 86_400);
                    s.drafts.save(&saved, unix_now - 3600);
                    s.drafts.rename(0, "Beach look");
                    s.demo_drafts_menu = true;
                }
            }
            "drag" | "drag-old" => {
                s.demo_drag = Some(Default::default());
                // the former behaviour, to measure against
                self.scene.keep_morphs_while_building = mode == "drag";
            }
            _ => {}
        }
        self.shape_ui.changed(&mut self.world);
        log::info!("shape studio demo: {mode}, category {}", cat.label());
    }

    /// `AURORA_DEMO_SHAPE_STUDIO=drag|drag-old`: from 2 s to 8 s Body Fat and
    /// Height are swept as a hand drags them (a new value every frame,
    /// through the sliders' own path), then released as one undo step.
    /// Each second the log says how many frames changed the shape, how many
    /// avatar parts were drawn unmorphed while their morph was built (the
    /// flash) or kept their former morph, the camera's largest step and the
    /// longest frame.
    fn demo_shape_studio_drag(&mut self, ctx: &egui::Context) {
        use crate::shape_editor::{catalog::PARAMS, studio};
        let Some(mut d) = self.shape_ui.studio.demo_drag.take() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if d.start == 0.0 {
            d.start = now;
            d.last_log = now;
            d.fallbacks = self.scene.morph_fallbacks;
        }
        let t = (now - d.start) as f32;
        let dragging = (2.0..8.0).contains(&t);
        if dragging && let Some((draft, _)) = self.shape_ui.studio_parts() {
            let wave = |phase: f32| (50.0 + 45.0 * (t * 3.0 + phase).sin()).round() as i32;
            let mut moved = false;
            for (id, phase) in [(637, 0.0), (33, 1.3)] {
                if let Some(param) = PARAMS.iter().find(|p| p.id == id)
                    && studio::value(draft, param) != wave(phase)
                {
                    studio::set(draft, param, wave(phase));
                    moved = true;
                }
            }
            if moved {
                d.changes += 1;
                self.shape_ui.changed(&mut self.world);
            }
            self.shape_ui.studio.drag = Some(637);
        } else if t >= 8.0 && !d.done {
            d.done = true;
            self.shape_ui.studio.drag = None;
            if let Some((draft, history)) = self.shape_ui.studio_parts() {
                history.commit(draft);
            }
        }
        d.frames += 1;
        d.frame_max = d.frame_max.max(ctx.input(|i| i.unstable_dt));
        let eye = self.shape_ui.studio.glide.eye;
        if let Some(last) = d.last_eye {
            d.eye_step = d.eye_step.max(last.distance(eye));
        }
        d.last_eye = Some(eye);
        if now - d.last_log >= 1.0 {
            let (unmorphed, kept) = self.scene.morph_fallbacks;
            log::info!(
                "shape studio drag: t={t:.0}s dragging={dragging} frames={} shape changes={} parts drawn unmorphed={} parts kept={} camera max step={:.1} cm longest frame={:.1} ms",
                d.frames,
                d.changes,
                unmorphed - d.fallbacks.0,
                kept - d.fallbacks.1,
                d.eye_step * 100.0,
                d.frame_max * 1000.0
            );
            d = next_second(d, now, self.scene.morph_fallbacks);
        }
        if t < 12.0 {
            self.shape_ui.studio.demo_drag = Some(d);
        }
    }
}

/// A new second of the drag demo's measures.
fn next_second(d: crate::shape_editor::studio::DemoDrag, now: f64, fallbacks: (u64, u64)) -> crate::shape_editor::studio::DemoDrag {
    crate::shape_editor::studio::DemoDrag {
        start: d.start,
        last_log: now,
        fallbacks,
        last_eye: d.last_eye,
        done: d.done,
        ..Default::default()
    }
}

/// How long the pose drawn before a change stays under the new one while it
/// eases in (the poses ease in and out over 0.5 s).
const POSE_HOLD: std::time::Duration = std::time::Duration::from_millis(600);
