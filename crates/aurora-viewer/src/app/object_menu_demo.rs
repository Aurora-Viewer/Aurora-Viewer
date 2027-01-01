//! AURORA_DEMO_OBJECT_MENU: the object menu entries on offline objects
//! (demo_object_menu.rs): the bell's menu, a script action and its window,
//! Return, Put on, owner particle filtering, Link and Take multiple on a kept
//! selection, the Delete key's question about a locked object, Drop of the
//! worn backpack (with AURORA_DEMO_WORN=1).
use super::*;
use crate::demo::object_menu::{self as fixture, BELL, CRATE, SPARKLES};
use crate::ui::context::CtxAction;
use crate::world::objects::ObjKey;

impl App {
    pub(super) fn object_menu_demo_steps(&mut self) {
        let Some(mode) = fixture::mode().filter(|_| self.demo) else {
            return;
        };
        let region = self.world.main_region.unwrap_or_default();
        let key = |local_id| ObjKey { region, local_id };
        let id_of = |app: &App, local| {
            app.world
                .objects
                .index_of(&key(local))
                .and_then(|i| app.world.objects.get(i))
                .map(|o| o.full_id)
        };
        let due = self.object_menu.demo_saves.extract_if(.., |(at, _)| *at <= self.frame_count);
        for (_, answer) in due.collect::<Vec<_>>() {
            self.on_app_event(answer);
        }
        match self.frame_count {
            // saved panels must not cover the objects
            580 => {
                self.panels.chat = false;
                self.panels.people = false;
                self.panels.inventory = false;
                self.panels.minimap = false;
                self.panels.settings = false;
            }
            600 => self.object_menu_fixture(),
            // a selection of both objects in the build tools (Link, Take multiple)
            650 if matches!(mode, "link" | "take-separate" | "take-separate-yes") => {
                self.build.open_build(crate::build::Tool::Edit);
                for (local, extend) in [(CRATE, false), (BELL, true)] {
                    let idx = self.world.objects.index_of(&key(local));
                    self.build.click_select(&mut self.world, &self.settings.build, idx, extend);
                }
                self.flush_build();
            }
            // the bell alone, locked, for the Delete key of the build tools
            650 if mode == "delete-key" => {
                self.build.open_build(crate::build::Tool::Edit);
                let idx = self.world.objects.index_of(&key(BELL));
                if let Some(object) = idx.and_then(|i| self.world.objects.get_mut(i)) {
                    object.update_flags &= !ui::context::flags::OBJECT_MOVE;
                }
                self.build.click_select(&mut self.world, &self.settings.build, idx, false);
                self.flush_build();
            }
            740 if mode == "delete-key" => {
                self.build.ui.object_delete = self.build.request_delete(&mut self.world);
                self.flush_build();
            }
            700 if mode != "delete-key" => {
                let now = Instant::now();
                if matches!(mode, "profile-no-mod" | "profile-other")
                    && let Some(index) = self.world.objects.index_of(&key(BELL))
                    && let Some(object) = self.world.objects.get_mut(index)
                {
                    object.update_flags &= !ui::context::flags::OBJECT_MODIFY;
                    if mode == "profile-other" {
                        object.owner_id = crate::demo::DEMO_NOVA;
                        object.update_flags &= !ui::context::flags::OBJECT_YOU_OWNER;
                    }
                }
                if matches!(mode, "take-locked" | "take-locked-yes" | "take-separate" | "take-separate-yes")
                    && let Some(index) = self.world.objects.index_of(&key(BELL))
                    && let Some(object) = self.world.objects.get_mut(index)
                {
                    object.update_flags &= !ui::context::flags::OBJECT_MOVE;
                }
                if matches!(mode, "take-other" | "take-separate" | "take-separate-yes") {
                    let local = if mode == "take-other" { BELL } else { CRATE };
                    if let Some(index) = self.world.objects.index_of(&key(local))
                        && let Some(object) = self.world.objects.get_mut(index)
                    {
                        object.owner_id = crate::demo::DEMO_NOVA;
                        object.update_flags &= !ui::context::flags::OBJECT_YOU_OWNER;
                    }
                }
                // the particle cloud above its emitter, or the bell / the backpack
                let (local, lift) = match mode {
                    "particle" | "particle-block" => (SPARKLES, 0.45),
                    "drop" => (crate::demo::worn::ROOT, 0.0),
                    _ => (BELL, 0.0),
                };
                if let Some(idx) = self.world.objects.index_of(&key(local))
                    && let Some((pos, _, _)) = Scene::object_transform(&self.world, idx, now, 0)
                    && let Some(cursor) = self.build.cam.project_px(pos + Vec3::Z * lift)
                {
                    self.cursor_pos = cursor;
                    if !mode.starts_with("customize-") {
                        self.open_context_menu();
                    }
                }
            }
            740 => {
                if mode.starts_with("customize-") || matches!(mode, "avatar-menu" | "attachment-menu") {
                    let resident = crate::demo::DEMO_NOVA;
                    let target = match mode {
                        "customize-land" => Some(ui::context::Target::Ground),
                        "customize-self" => Some(ui::context::Target::Avatar {
                            id: self.world.agent_id,
                            own: true,
                            attachment: None,
                        }),
                        "customize-avatar" | "avatar-menu" => Some(ui::context::Target::Avatar {
                            id: resident,
                            own: false,
                            attachment: None,
                        }),
                        "customize-other-attachment" | "attachment-menu" => id_of(self, BELL).map(|object| ui::context::Target::Avatar {
                            id: resident,
                            own: false,
                            attachment: Some(object),
                        }),
                        "customize-hud" => {
                            self.world
                                .objects
                                .index_of(&key(crate::demo::hud::FIRST))
                                .map(|_| ui::context::Target::Attachment {
                                    key: key(crate::demo::hud::FIRST),
                                })
                        }
                        _ => None,
                    };
                    if let Some(target) = target {
                        self.context_menu = Some(ui::context::ContextMenu {
                            pos: egui::pos2(400.0, 140.0),
                            point: self.world.agent.position,
                            target,
                            pie_path: Vec::new(),
                            pie_input_frame: None,
                        });
                    }
                }
                let bell = id_of(self, BELL);
                let action = match mode {
                    mode if mode.starts_with("customize") => self.context_menu.clone().map(|m| CtxAction::CustomizeMenu(Box::new(m))),
                    "pbr" => bell.map(CtxAction::EditPbr),
                    "profile-hud" => id_of(self, crate::demo::hud::FIRST).map(CtxAction::ObjectProfile),
                    mode if mode.starts_with("profile") => bell.map(CtxAction::ObjectProfile),
                    "region-objects" | "characters" => bell.map(|id| CtxAction::Pathfinding {
                        id,
                        characters: mode == "characters",
                    }),
                    "reset-lod" => Some(CtxAction::ResetMeshLod(self.world.agent_id)),
                    "textures" => Some(CtxAction::ShowAvatarTextures(self.world.agent_id)),
                    "scripts" | "scripts-run" => bell.map(|id| CtxAction::Scripts {
                        id,
                        action: crate::build::script_queue::QueueKind::Reset,
                    }),
                    "recompile" => {
                        self.recompile_demo();
                        None
                    }
                    "return" | "return-yes" => bell.map(CtxAction::Return),
                    "take-locked" | "take-locked-yes" | "take-other" => bell.map(CtxAction::Take),
                    "take-separate" | "take-separate-yes" => bell.map(|id| CtxAction::TakeSeparate { id, copy: false }),
                    "wear" => bell.map(|id| CtxAction::Wear { id, point: 6, add: true }),
                    "particle-block" => self.object_menu.particle_owner.map(|id| CtxAction::SetParticleBlock {
                        id,
                        owner: true,
                        blocked: !self.settings.particle_filters.blocked(id, true),
                    }),
                    "drop" => Some(CtxAction::Drop(key(crate::demo::worn::ROOT))),
                    _ => None,
                };
                if let Some(action) = action {
                    log::info!("demo object menu: {action:?}");
                    self.context_menu = None;
                    self.on_ctx_action(action);
                }
                if mode == "profile-sale" {
                    self.send(aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::SetSaleInfo {
                        handle: region,
                        local_ids: vec![BELL],
                        sale_type: 2,
                        price: 25,
                    }));
                }
                if matches!(mode, "menu-export" | "menu-load") {
                    self.context_menu = None;
                    crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
                    self.context_customization.demo_notecard(mode == "menu-load");
                }
                // the question answered yes, without touching the saved
                // "ignore" choices
                if matches!(mode, "scripts-run" | "return-yes") {
                    self.object_menu_answer_yes();
                }
            }
            820 if matches!(mode, "take-locked-yes" | "take-separate-yes") => self.object_menu_answer_yes(),
            900 => {
                let lines = self.object_menu_queue_lines();
                log::info!(
                    "demo object menu result: mode={mode}, bell={}, crate={}, particle owner={:?}, blocked={}, muted={}, live owner particles={}, queue={lines:?}",
                    if id_of(self, BELL).is_some() { "in the world" } else { "gone" },
                    if id_of(self, CRATE).is_some() { "in the world" } else { "gone" },
                    self.object_menu.particle_owner,
                    self.object_menu
                        .particle_owner
                        .is_some_and(|id| self.settings.particle_filters.blocked(id, true)),
                    self.object_menu.particle_owner.is_some_and(|id| self.world.mutes.is_muted_id(&id)),
                    self.object_menu
                        .particle_owner
                        .map_or(0, |id| self.scene.particles.owner_particle_count(id)),
                );
            }
            _ => {}
        }
    }

    /// The bell, the crate and the particles in a row across the view,
    /// 5 m ahead of the avatar where the camera looks.
    fn object_menu_fixture(&mut self) {
        if matches!(fixture::mode(), Some("particle" | "particle-block")) {
            self.settings.particle_filters.set(crate::demo::DEMO_NOVA, true, false);
            let name = self.world.social.name_of(&crate::demo::DEMO_NOVA);
            self.world.unblock(crate::demo::DEMO_NOVA, &name, 0);
        }
        let forward = self.camera.forward().with_z(0.0).normalize_or(Vec3::X);
        let side = Vec3::new(forward.y, -forward.x, 0.0);
        let center = self.world.agent.position + forward * 5.0;
        for ev in fixture::events(center, side) {
            self.world.apply(ev);
        }
        if fixture::mode() == Some("recompile") {
            for ev in fixture::recompile_events(center, side) {
                self.world.apply(ev);
            }
        }
        log::info!("demo object menu: objects around {center:?}");
    }

    /// Every object of the scenario recompiled for Mono, one after the other
    /// into the same window, as from its right-click menu, the question
    /// answered yes.
    fn recompile_demo(&mut self) {
        self.context_menu = None;
        self.demo_script_sources.extend(crate::build::demo_sim::recompile_sources());
        for local in fixture::recompiled_roots() {
            self.on_ctx_action(CtxAction::Scripts {
                id: crate::demo::action_id(local),
                action: crate::build::script_queue::QueueKind::Compile(aurora_net::scripts::CompileTarget::Mono),
            });
            self.object_menu_answer_yes();
        }
        // tall enough for all three, as an owner would drag it
        ui::widgets::size_floater(&self.egui_ctx, "script_queue", egui::vec2(540.0, 600.0));
    }
}
