//! AURORA_DEMO_WORN: the scripted right click, "Edit", arrow drag and
//! "Inspect" on the object our demo avatar wears (demo_worn.rs).
use super::*;
use crate::ui::context::CtxAction;
use crate::world::objects::ObjKey;
use uuid::Uuid;

impl App {
    pub(super) fn demo_worn_steps(&mut self) {
        if !self.demo {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_WORN") else {
            return;
        };
        if mode == "animated" {
            if self.frame_count == 600 {
                for event in crate::demo::worn::animated_events() {
                    self.world.apply(event);
                }
                self.scene.anims.insert(
                    crate::demo::worn::POINT_ANIMATION,
                    Arc::new(crate::scene::anim::BoundAnim::bind(
                        crate::demo::worn::point_animation(),
                        &self.scene.avatar_lib.rig,
                    )),
                );
                self.world.apply(NetEvent::AvatarAnimations {
                    sources: Vec::new(),
                    avatar: self.world.agent_id,
                    anims: vec![(crate::demo::worn::POINT_ANIMATION, 1)],
                });
            }
            return;
        }
        if matches!(mode.as_str(), "temporary-detach" | "temporary-drop") {
            self.demo_temporary_detach_steps(mode == "temporary-detach");
            return;
        }
        if mode == "derender-part" {
            self.demo_worn_derender_part_steps();
            return;
        }
        if matches!(mode.as_str(), "temporary" | "temporary-outfit") {
            self.demo_temporary_steps();
            if mode == "temporary-outfit" {
                self.demo_temporary_outfit_steps();
            }
            return;
        }
        if mode == "freeze-other" {
            self.demo_worn_freeze_other_steps();
            return;
        }
        let freeze = mode == "freeze";
        let cube = matches!(mode.as_str(), "cube-move" | "cube-orbit");
        let move_arrow = matches!(mode.as_str(), "move" | "cube-move");
        let (edit, inspect) = (cube || matches!(mode.as_str(), "edit" | "move" | "freeze"), mode == "inspect");
        let detach_delete = matches!(mode.as_str(), "detach-delete" | "detach-delete-confirm");
        if mode == "detach-delete-confirm" {
            let (confirm, log) = (self.frame_count == 780, [760, 800, 900, 1200].contains(&self.frame_count));
            self.demo_detach_delete_steps("worn detach-delete", crate::demo::worn::item_id(), confirm, log);
        }
        if !(edit || inspect || detach_delete || mode == "menu") {
            return;
        }
        if freeze {
            self.demo_worn_freeze_steps();
        }
        let key = ObjKey {
            region: self.world.main_region.unwrap_or_default(),
            local_id: crate::demo::worn::ROOT,
        };
        let Some(idx) = self.world.objects.index_of(&key) else {
            return;
        };
        let now = Instant::now();
        if cube
            && (matches!(self.frame_count, 655 | 742) || (mode == "cube-orbit" && (781..=820).contains(&self.frame_count)))
            && let Some((center, _, _)) = Scene::object_transform(&self.world, idx, now, 0)
            && let Some((_, basis)) = crate::build::edit_parent(&self.world, idx, now)
            && let Some(avatar) = self.world.objects.index_of_uuid(&self.world.agent_id)
            && let Some((_, wearer, _)) = Scene::object_transform(&self.world, avatar, now, 0)
        {
            let side = (basis.inverse() * (wearer * Vec3::new(0.55, -0.22, 0.10))).signum();
            let angle = self.frame_count.saturating_sub(780) as f32 * 0.004;
            let offset = basis * (glam::Quat::from_rotation_z(angle) * (side * Vec3::new(0.115, 0.093, 0.054)));
            self.camera
                .set_view(center + offset, center, &mut self.world.agent, &self.settings.camera);
            self.camera.snap();
            self.settings.build.snap = false;
        }
        match self.frame_count {
            // right click on the root prim, where it is drawn
            700 => {
                if let Some((pos, _, _)) = Scene::object_transform(&self.world, idx, now, 0)
                    && let Some(cursor) = self.build.cam.project_px(pos)
                {
                    self.cursor_pos = cursor;
                    self.open_context_menu();
                }
            }
            740 if edit => {
                self.on_ctx_action(CtxAction::EditAttachment(key));
                self.context_menu = None;
            }
            740 if inspect => {
                if let Some(id) = self.world.objects.get(idx).map(|o| o.full_id) {
                    self.on_ctx_action(CtxAction::Inspect(id));
                }
                self.context_menu = None;
            }
            // "Detach and Delete" from the bottom icon bar: its confirmation
            740 if detach_delete => {
                self.on_ctx_action(CtxAction::DetachDelete(key));
                self.context_menu = None;
            }
            // the arrow along the attachment point's Z, 45 px from the pivot
            780 if move_arrow => {
                if let Some(b) = self.build.bounds(&self.world, now)
                    && let Some((_, frame)) = crate::build::edit_parent(&self.world, idx, now)
                {
                    let handle = b.center + frame * Vec3::Z * self.build.cam.meters_for_pixels(b.center, 45.0);
                    if let Some(cursor) = self.build.cam.project_px(handle) {
                        self.cursor_pos = cursor;
                        self.click(click_pick::Click::Build);
                    }
                }
            }
            781..=820 if move_arrow => self.cursor_pos.1 -= if cube { 0.5 } else { 2.0 },
            830 if move_arrow => {
                self.on_left_release();
                if let Some(o) = self.world.objects.get(idx) {
                    log::info!(
                        "demo worn edit: local position={:?}, attachment={}",
                        o.position,
                        o.attachment_point()
                    );
                }
            }
            _ => {}
        }
    }

    /// AURORA_DEMO_WORN=derender-part (#3384): Edit on the backpack, "Edit
    /// linked parts", its child prim selected and right-clicked, then
    /// "Derender": only that prim goes; "Clear temporary" brings it back.
    fn demo_worn_derender_part_steps(&mut self) {
        let region = self.world.main_region.unwrap_or_default();
        let root = ObjKey {
            region,
            local_id: crate::demo::worn::ROOT,
        };
        let child = ObjKey {
            region,
            local_id: crate::demo::worn::CHILD,
        };
        let log_state = |app: &Self, step: &str| {
            log::info!(
                "demo worn derender-part: {step}: root present={} child present={}",
                app.world.objects.index_of(&root).is_some(),
                app.world.objects.index_of(&child).is_some()
            );
        };
        match self.frame_count {
            700 => self.on_ctx_action(CtxAction::EditAttachment(root)),
            720 => {
                self.build.set_edit_linked(&mut self.world, &mut self.settings.build, true);
                if let Some(idx) = self.world.objects.index_of(&child) {
                    self.build.click_select(&mut self.world, &self.settings.build, Some(idx), false);
                    self.flush_build();
                }
            }
            // the right click on the child prim, where it is drawn
            740 => {
                if let Some(idx) = self.world.objects.index_of(&child)
                    && let Some((pos, _, _)) = Scene::object_transform(&self.world, idx, Instant::now(), 0)
                    && let Some(cursor) = self.build.cam.project_px(pos)
                {
                    self.cursor_pos = cursor;
                    self.open_context_menu();
                }
            }
            780 => {
                let id = self
                    .world
                    .objects
                    .index_of(&child)
                    .and_then(|i| self.world.objects.get(i))
                    .map(|o| o.full_id);
                self.context_menu = None;
                if let Some(id) = id {
                    self.on_ctx_action(CtxAction::Derender { id, permanent: false });
                }
                log_state(self, "derendered");
            }
            900 => {
                self.world.clear_temporary_derenders();
                self.send_derender_requests();
            }
            960 => log_state(self, "cleared"),
            _ => {}
        }
    }

    /// A temporary attachment's linked script starts a dance, then removes
    /// the attachment without sending an animation stop of its own.
    /// AURORA_DEMO_WORN=temporary: at frame 600 an experience attaches a
    /// temporary object to the left hand, and Appearance opens on Worn, its
    /// "Temporary attachments" section named by AttachmentResources.
    fn demo_temporary_steps(&mut self) {
        if self.frame_count != 600 {
            return;
        }
        let Some(handle) = self.world.main_region else {
            return;
        };
        self.world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: crate::demo::worn::temporary(),
        });
        self.panels.appearance = true;
        self.appearance_ui.open(2, false);
        log::info!("demo temporary attachments: {:?}", self.world.temp_attachments());
    }

    /// Exercise #1663 through the ordinary appearance/AIS/simulator path:
    /// add and remove an inventory attachment, then remove and add clothing,
    /// while the experience's temporary object remains on the avatar.
    fn demo_temporary_outfit_steps(&mut self) {
        use crate::world::appearance::{self, Action};
        let attachment = Uuid::from_u128(723);
        let clothing = Uuid::from_u128(715);
        let action = match self.frame_count {
            720 => Some(Action::Add(attachment)),
            900 => Some(Action::Remove(attachment)),
            1080 => Some(Action::Remove(clothing)),
            1260 => Some(Action::Add(clothing)),
            _ => None,
        };
        if let Some(action) = action {
            self.apply_appearance_action(action);
        }
        if matches!(self.frame_count, 840 | 1020 | 1200 | 1380) {
            log::info!(
                "demo temporary outfit: frame={} temporary={} attachment={} clothing={} pending={} message={:?}",
                self.frame_count,
                self.world.temp_attachments().len(),
                self.world.worn_attachment_items().contains(&attachment),
                appearance::worn_clothing(&self.world.inventory)
                    .iter()
                    .any(|(id, _)| *id == clothing),
                self.appearance_ui.pending.is_some(),
                self.appearance_ui.message
            );
        }
    }

    fn demo_temporary_detach_steps(&mut self, killed: bool) {
        let agent = self.world.agent_id;
        let anim = crate::demo::CROWD_DANCE_ANIM;
        let Some(handle) = self.world.main_region else {
            return;
        };
        match self.frame_count {
            600 => {
                let mut root = crate::demo::worn::root();
                root.name_values = format!("AttachItemID STRING RW SV {}", uuid::Uuid::nil());
                self.world.apply(NetEvent::ObjectUpdates {
                    handle,
                    objects: vec![root],
                });
                let child = ObjKey {
                    region: handle,
                    local_id: crate::demo::worn::CHILD,
                };
                let Some(source) = self
                    .world
                    .objects
                    .index_of(&child)
                    .and_then(|i| self.world.objects.get(i))
                    .map(|o| o.full_id)
                else {
                    return;
                };
                let rig = self.scene.avatar_lib.rig.clone();
                self.scene.anims.insert(
                    anim,
                    Arc::new(crate::scene::anim::BoundAnim::bind(crate::demo::crowd_dance_animation(), &rig)),
                );
                self.world.apply(NetEvent::AvatarAnimations {
                    avatar: agent,
                    anims: vec![(anim, 1)],
                    sources: vec![source],
                });
            }
            900 => {
                let detach = if killed {
                    NetEvent::ObjectsKilled {
                        handle,
                        local_ids: vec![crate::demo::worn::ROOT],
                    }
                } else {
                    let mut root = crate::demo::worn::root();
                    root.parent_id = 0;
                    root.name_values = format!("AttachItemID STRING RW SV {}", uuid::Uuid::nil());
                    NetEvent::ObjectUpdates {
                        handle,
                        objects: vec![root],
                    }
                };
                self.world.apply(detach);
            }
            750 | 1050 => log::info!(
                "demo temporary detach: frame {} killed={killed} dancing={}",
                self.frame_count,
                self.world.animations_of(&agent).iter().any(|a| a.id == anim)
            ),
            _ => {}
        }
    }

    /// AURORA_DEMO_WORN=freeze: our avatar dances, the worn object is
    /// right-clicked (700) and edited (740), and the build window closes at
    /// 1100: the dance stands still in between (anim_pause.rs).
    fn demo_worn_freeze_steps(&mut self) {
        let agent = self.world.agent_id;
        match self.frame_count {
            600 => {
                let rig = self.scene.avatar_lib.rig.clone();
                self.scene.anims.insert(
                    crate::demo::CROWD_DANCE_ANIM,
                    Arc::new(crate::scene::anim::BoundAnim::bind(crate::demo::crowd_dance_animation(), &rig)),
                );
                self.world.apply(NetEvent::AvatarAnimations {
                    sources: Vec::new(),
                    avatar: agent,
                    anims: vec![(crate::demo::CROWD_DANCE_ANIM, 1)],
                });
            }
            1100 => self.build.close(&mut self.world, &mut self.settings.build),
            _ => {}
        }
        if matches!(self.frame_count, 690 | 720 | 900 | 1099 | 1130 | 1200) {
            log::info!(
                "demo worn freeze: frame {} paused={} selection={} head={:.3?}",
                self.frame_count,
                self.scene.paused_skeletons.contains(&agent),
                self.build.selection.len(),
                self.scene.head_world(&self.world, &agent, Instant::now())
            );
        }
    }

    /// AURORA_DEMO_WORN=freeze-other: the resident nearest to us (drawn in
    /// full: a silhouette shows no attachment, so add AURORA_DEMO_CROWD)
    /// dances with the backpack on (600), the menu of that backpack opens
    /// (700) and closes at 1000: that resident stands still in between, on
    /// our screen only (anim_pause::menu_paused_skeletons).
    fn demo_worn_freeze_other_steps(&mut self) {
        let agent = self.world.agent_id;
        let me = self
            .world
            .objects
            .index_of_uuid(&agent)
            .and_then(|i| self.world.objects.get(i))
            .map_or(Vec3::ZERO, |o| o.position);
        let backpack = self
            .world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::OTHER_ROOT)
            .map(|(i, o)| (i, o.full_id));
        // once dressed, the resident wearing it, whoever walks nearer since
        let worn_by = backpack
            .and_then(|(i, _)| ui::context::wearer(&self.world, i))
            .and_then(|id| self.world.objects.index_of_uuid(&id));
        let wearer = match worn_by {
            Some(i) => self.world.objects.get(i).map(|o| (o.key.local_id, o.full_id)),
            None => self
                .world
                .objects
                .iter()
                .filter(|(i, o)| o.is_avatar() && o.full_id != agent && !self.scene.too_complex.contains(i))
                .min_by(|(_, a), (_, b)| a.position.distance(me).total_cmp(&b.position.distance(me)))
                .map(|(_, o)| (o.key.local_id, o.full_id)),
        };
        let Some((local_id, wearer)) = wearer else {
            return;
        };
        let backpack = backpack.map(|(_, id)| id);
        match self.frame_count {
            600 => {
                self.world.apply(crate::demo::worn::worn_by(local_id, wearer));
                let rig = self.scene.avatar_lib.rig.clone();
                self.scene.anims.insert(
                    crate::demo::CROWD_DANCE_ANIM,
                    Arc::new(crate::scene::anim::BoundAnim::bind(crate::demo::crowd_dance_animation(), &rig)),
                );
                self.world.apply(NetEvent::AvatarAnimations {
                    sources: Vec::new(),
                    avatar: wearer,
                    anims: vec![(crate::demo::CROWD_DANCE_ANIM, 1)],
                });
            }
            // the menu a right click on their backpack opens (world_menu):
            // a scripted click would depend on where the camera finds them.
            // The target is set again on every frame up to 999 that finds the
            // menu closed: on some Linux desktops the scripted menu does not
            // stay open (it closes on every frame there, also with the base's
            // AURORA_DEMO_WORN=freeze), and the pause reads the target alone
            700..1000 if self.context_menu.is_none() => {
                if self.frame_count == 701 {
                    log::info!(
                        "demo worn freeze-other: frame {} menu closed by the UI, its target set on every frame to 999",
                        self.frame_count
                    );
                }
                if let Some(attachment) = backpack {
                    self.context_menu = Some(ui::context::ContextMenu {
                        pos: egui::pos2(400.0, 300.0),
                        point: Vec3::ZERO,
                        target: ui::context::Target::Avatar {
                            id: wearer,
                            own: false,
                            attachment: Some(attachment),
                        },
                        pie_path: Vec::new(),
                        pie_input_frame: None,
                    });
                }
            }
            1000 => {
                self.context_menu = None;
                self.build.release_menu_selection(&self.world);
            }
            _ => {}
        }
        if matches!(self.frame_count, 690 | 720 | 900 | 999 | 1030 | 1100) {
            let target = self.context_menu.as_ref().map(|m| format!("{:?}", m.target));
            log::info!(
                "demo worn freeze-other: frame {} paused={} ours_paused={} menu={target:?} head={:.3?}",
                self.frame_count,
                self.scene.paused_skeletons.contains(&wearer),
                self.scene.paused_skeletons.contains(&agent),
                self.scene.head_world(&self.world, &wearer, Instant::now())
            );
        }
    }
}
