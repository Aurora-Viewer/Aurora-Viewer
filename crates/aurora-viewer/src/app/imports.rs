// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventorypanel.cpp, newview/llinventorypanel.h,
//   newview/llviewerassetupload.cpp, newview/llviewerassetupload.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/vjlocalmesh.cpp
//     Copyright (C) 2022, Vaalith Jinn
//     Authors: Vaalith Jinn
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Application bridge for the importer, including local previews and the
//! entirely offline demo server.

use super::*;
use crate::imports::{Playback, Source, ui::Action};
use aurora_net::inventory::upload::{Prices, Receipt};

const SOUND_PREVIEW: u64 = u64::MAX - 10;

impl App {
    /// A file uploaded, as the upload callback of LLViewerAssetUpload says it
    /// (indra/newview/llviewerassetupload.cpp): the UploadPayment toast for
    /// what it cost, under "Show upload payments" (FSShowUploadPaymentToast,
    /// on by default), then the
    /// inventory opened on the new item (openInventoryPanelAndSetSelection),
    /// never past @showinv. The L$ spent sound is the balance's, past
    /// UISndMoneyChangeThreshold, as there: the balance is asked again after
    /// every upload.
    pub(super) fn show_uploaded(&mut self, id: uuid::Uuid, cost: i32) {
        if cost > 0 && self.settings.imports.show_payment {
            self.world.notifications.push(
                crate::world::notifications::Kind::Info,
                aurora_i18n::tr!("import-upload-payment-title"),
                aurora_i18n::tr!("import-upload-payment", cost = cost),
                crate::world::notifications::Data::None,
            );
        }
        let shown = self.panels.inventory && !ui::widgets::floater_minimized(&self.egui_ctx, "inventory");
        self.inventory_ui.show_uploaded(&self.world.inventory, id, shown);
        if !self.world.rlva.has("showinv") {
            ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
        }
    }

    /// The upload prices: the grid's, or the demo server's.
    fn import_prices(&self) -> Prices {
        let prices = if self.demo {
            self.imports.demo_prices()
        } else {
            self.world.login.as_ref().map(|l| Prices::from_login(&l.raw)).unwrap_or_default()
        };
        prices.with_fallback(self.world.upload_cost)
    }

    pub(super) fn show_imports(&mut self, ctx: &egui::Context, palette: &Palette) {
        if self.demo && !self.imports.demo_started {
            // keep a scenario's own balance (AURORA_DEMO_ACTIONS sets one)
            self.world.balance.get_or_insert(1000);
            self.imports.demo_started = true;
            self.imports.load_preferences = self.settings.imports.clone();
            crate::imports::demo::start(&mut self.imports, &self.scene.jobs, ctx);
            if self.imports.demo_mode.starts_with("folders") {
                self.settings.imports.use_default_folders = false;
                self.settings.imports.folder_layout = Some(self.imports.folders.layout);
                self.settings.imports.batch_folder = self.world.inventory.root;
            }
            if matches!(
                self.imports.demo_mode.as_str(),
                "loose-folder" | "loose-folder-preview" | "sound-folder"
            ) {
                self.settings.imports.use_default_folders = false;
                self.settings.imports.folder_layout = Some(crate::imports::folders::Layout::Flat);
                self.settings.imports.batch_folder = self.world.inventory.root;
                self.imports.set_loose_folder(Some("Release"));
                if self.imports.demo_mode == "loose-folder-preview" {
                    self.imports.tab = crate::imports::ui::Tab::Folder;
                }
            }
            if self.imports.demo_mode.starts_with("mesh") {
                // Offline previews use the existing synthetic idle; normal
                // operation loads the standard asset through AnimStreamer.
                let rig = &self.scene.avatar_lib.rig;
                self.scene.anims.insert(
                    crate::own_motion::ANIM_STAND,
                    std::sync::Arc::new(crate::scene::anim::BoundAnim::bind(crate::demo::idle_animation(), rig)),
                );
            }
            if self.imports.demo_mode == "bulk-mesh-denied" {
                self.imports.mesh_permission_account = self.world.agent_id;
            }
        }
        self.imports
            .sync_destinations(&self.settings.imports, &self.world, &self.settings.inventory);
        if !self.imports.persistence.started() {
            let persistence_path = if self.demo && !self.imports.demo_mode.is_empty() {
                std::env::var_os("AURORA_DEMO_IMPORT_REGISTRY").map(std::path::PathBuf::from)
            } else {
                Some(crate::imports::Imports::registry_path())
            };
            if let Some(path) = persistence_path {
                self.imports.start_local_registry(
                    path,
                    crate::imports::persistence::profile(self.world.agent_id, &self.settings.login_uri()),
                    &self.scene.jobs,
                    ctx,
                );
            } else {
                self.imports.persistence.disable();
            }
        }
        self.imports.poll_local_registry();
        self.sync_local_picker_bindings();
        self.imports.sync_attachment_targets(&self.world);
        let expired = self.imports.expire_local_appearances(&mut self.world.objects);
        self.build
            .forget_expired_local_picker_appearances(&expired, &self.imports.local_appearance_targets);
        self.imports.sound_limit = if self.settings.grid == crate::settings::GridChoice::Custom {
            60
        } else {
            30
        };
        for entry in &mut self.imports.entries {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                if !self.imports.confirm
                    && !matches!(entry.status, crate::imports::Status::Uploading)
                    && draft.quoted_at.is_some_and(|at| at.elapsed().as_secs() >= 300)
                {
                    draft.invalidate_quote();
                }
                self.imports.discarded_quotes.append(&mut draft.discarded_quotes);
            }
        }
        let discarded: Vec<_> = std::mem::take(&mut self.imports.discarded_quotes);
        for token in discarded {
            self.send(NetCommand::DiscardMeshQuote(token));
        }
        let commands = self.imports.poll(ctx, &self.scene.jobs, &self.world, &self.settings.inventory);
        let prices = self.import_prices();
        self.imports
            .advance_quick(ctx, &self.world, &self.settings.inventory, &self.settings.imports, &prices);
        self.save_import_animation_models();
        for command in commands {
            self.send(command);
        }
        if self.demo && self.frame_count == 500 && matches!(self.imports.demo_mode.as_str(), "sound-confirm" | "material-confirm") {
            self.imports.confirm = true;
        }
        if self.demo && self.imports.demo_mode == "folders-lods" && !self.imports.entries.is_empty() {
            let key = egui::Id::unique("import_demo_lod_family_shown");
            if !ctx.data(|data| data.get_temp::<bool>(key)).unwrap_or(false) {
                self.imports.active = self
                    .imports
                    .entries
                    .iter()
                    .find(|entry| matches!(entry.source, Some(Source::Mesh(_))))
                    .map(|entry| entry.id);
                self.imports.tab = crate::imports::ui::Tab::Batch;
                ctx.data_mut(|data| data.insert_temp(key, true));
            }
        }
        for (id, rights) in self.imports.advance_confirmed(&self.world, &self.settings.inventory) {
            self.imports
                .quote_mesh(id, ctx, &self.scene.jobs, &self.world, &self.settings.inventory, rights);
        }
        if self.demo
            && matches!(self.imports.demo_mode.as_str(), "bulk-upload" | "folders-upload")
            && !self.imports.demo_upload_started
            && self.imports.pending_files.is_none()
            && !self.imports.entries.is_empty()
            && self.imports.folder_plan_valid(&self.world)
        {
            let missing_quotes: Vec<_> = self
                .imports
                .entries
                .iter()
                .filter_map(|entry| {
                    if let Some(Source::Mesh(draft)) = &entry.source
                        && draft.quote.is_none()
                        && draft.pending.is_none()
                        && matches!(entry.status, crate::imports::Status::Ready)
                    {
                        Some(entry.id)
                    } else {
                        None
                    }
                })
                .collect();
            for id in missing_quotes {
                self.imports.quote_mesh(
                    id,
                    ctx,
                    &self.scene.jobs,
                    &self.world,
                    &self.settings.inventory,
                    self.settings.imports.permissions_for(aurora_net::inventory::upload::Kind::Mesh),
                );
            }
            let prices = self.imports.demo_prices();
            if self.imports.total(&prices).is_some() {
                self.imports.demo_upload_started = true;
                self.imports
                    .start_confirmed(&self.world, &self.settings.inventory, &self.settings.imports, &prices);
            }
        }
        let local_demo = self.demo
            && self.imports.demo_mode.starts_with("local-")
            && ["-applied", "-removed", "-rez", "-restored"]
                .iter()
                .any(|suffix| self.imports.demo_mode.ends_with(suffix));
        if local_demo && self.imports.demo_mode.ends_with("-removed") && self.frame_count == 400 {
            self.clear_local_mesh_targets(&[crate::demo::action_id(970)]);
            self.imports
                .clear_appearance_targets(&mut self.world.objects, &[crate::demo::action_id(970)], None);
        }
        self.poll_local_rez(ctx);
        // `try`: the mesh row put on a demo object through Try it on's own
        // path (its twin), as the band's "On my selection" does
        if self.demo
            && self.imports.demo_mode == "try"
            && !self.imports.demo_local_applied
            && let Some(id) = self.imports.active
            && self
                .imports
                .entries
                .iter()
                .any(|entry| entry.id == id && entry.source.is_some() && matches!(entry.status, crate::imports::Status::Ready))
            && let Some(index) = self.world.objects.index_of_uuid(&crate::demo::action_id(970))
            && let Some(key) = self.world.objects.get(index).map(|object| object.key)
        {
            self.build.selection = vec![key];
            if let Some(twin) = self.imports.ensure_twin(id) {
                self.put_local_on_selection(twin, false, ctx);
            }
            self.imports.demo_local_applied = true;
        }
        // `try-anchor`: nothing selected, the dock's Preview
        if self.demo
            && self.imports.demo_mode == "try-anchor"
            && !self.imports.demo_local_applied
            && let Some(id) = self.imports.active
            && self
                .imports
                .entries
                .iter()
                .any(|entry| entry.id == id && entry.source.is_some() && matches!(entry.status, crate::imports::Status::Ready))
        {
            self.build.selection.clear();
            if let Some(twin) = self.imports.ensure_twin(id) {
                self.create_preview_anchor(twin, ctx);
            }
            self.imports.demo_local_applied = true;
        }
        // then the pointer on the ground ahead of the avatar and to its
        // right (the hologram shows the mesh there), and a click at frame 400
        if self.demo && self.imports.demo_mode == "try-anchor" && self.frame_count <= 400 && self.anchor_armed() {
            let agent = &self.world.agent;
            let forward = {
                let f = agent.forward();
                glam::Vec3::new(f.x, f.y, 0.0).try_normalize().unwrap_or(glam::Vec3::X)
            };
            let mut point = agent.position + forward * 3.0 + forward.cross(glam::Vec3::Z) * 1.5;
            point.z = self.world.ground_height(point).unwrap_or(point.z - 0.8);
            if let Some(at) = self.build.cam.project_px(point) {
                self.cursor_pos = at;
                if self.frame_count == 400 {
                    self.place_preview_anchor();
                }
            }
        }
        if self.demo && self.imports.demo_mode.starts_with("try") && self.frame_count.is_multiple_of(120) {
            let row = self.imports.active.unwrap_or_default();
            log::info!(
                "demo try: twin={} shown_on={} published={} build_open={}",
                self.imports.shown_by(row).is_some_and(|twin| twin != row),
                self.imports.shown_on(row),
                self.imports
                    .shown_by(row)
                    .and_then(|twin| self.imports.entries.iter().find(|entry| entry.id == twin))
                    .is_some_and(|entry| entry.local_published),
                self.build.open
            );
        }
        if local_demo
            && self.imports.demo_mode != "local-restored"
            && !self.imports.demo_local_applied
            && let Some(id) = self.imports.active
            && let Some(index) = self.world.objects.index_of_uuid(&crate::demo::action_id(970))
            && let Some(object) = self.world.objects.get(index)
        {
            let target = object.full_id;
            let key = object.key;
            self.build.selection = vec![key];
            if let Some(entry) = self.imports.entries.iter_mut().find(|entry| entry.id == id) {
                entry.local_use_scale = true;
            }
            if self.imports.demo_mode.ends_with("-rez") {
                self.build.open_build(crate::build::Tool::Create);
                self.imports.local_rez = Some(crate::imports::local::Rez {
                    entry: id,
                    known: Default::default(),
                    anchor: None,
                    scale: None,
                    point: None,
                });
                if let Some(object) = self.world.objects.get_mut(index) {
                    object.owner_id = self.world.agent_id;
                    object.update_flags |= crate::build::FLAGS_CREATE_SELECTED;
                }
            } else {
                self.imports.target_local(id, target, &[], true);
                self.publish_local_import(id, ctx);
            }
            self.imports.demo_local_applied = true;
        }
        if local_demo
            && self.frame_count.is_multiple_of(120)
            && let Some(entry) = self
                .imports
                .active
                .and_then(|id| self.imports.entries.iter().find(|entry| entry.id == id))
            && let Some(index) = self.world.objects.index_of_uuid(&crate::demo::action_id(970))
            && let Some(object) = self.world.objects.get(index)
        {
            let mesh = self
                .imports
                .local_targets
                .get(&object.full_id)
                .and_then(|target| target.mesh(entry))
                .map(|mesh| mesh.0);
            let matches_mesh = |key| matches!(key, Some(crate::scene::GeomKey::Mesh { id, .. }) if Some(id) == mesh);
            let gpu = self.scene.gpu.get(index);
            let texture = gpu.is_some_and(|gpu| gpu.faces.iter().any(|face| face.tex_id == entry.id));
            let material = gpu.is_some_and(|gpu| gpu.material_ids.contains(&entry.id));
            log::info!(
                "demo local preview: published={} pending={} mesh={} texture={} material={} overlay={} server_prim={} server_texture={} server_material={} rez_pending={}",
                entry.local_published,
                entry.local_pending,
                gpu.is_some_and(|gpu| matches_mesh(gpu.geom)),
                texture,
                material,
                object.render.local_volume.is_some() || !object.render.local_appearance.is_empty(),
                !object.volume.is_mesh(),
                object
                    .te
                    .as_ref()
                    .is_some_and(|te| te.faces.iter().any(|face| face.texture == entry.id)),
                object.extra.render_materials.iter().any(|(_, asset)| *asset == entry.id),
                self.imports.local_rez.is_some()
            );
        }
        self.imports.watch_local(&self.scene.jobs, ctx);
        if self.demo
            && self.imports.demo_mode == "folders-upload"
            && self.imports.demo_upload_started
            && !self.imports.busy()
            && self.imports.entries.is_empty()
            && self.frame_count.is_multiple_of(120)
        {
            let inventory = &self.world.inventory;
            let root = inventory
                .folders
                .values()
                .find(|f| f.info.parent == inventory.root && f.info.name == "Creator Pack")
                .map(|f| f.info.id);
            let items: Vec<_> = inventory
                .items
                .values()
                .filter(|item| root.is_some_and(|root| crate::world::inventory::actions::under(inventory, item.parent, root)))
                .collect();
            let matched = items
                .iter()
                .filter(|item| {
                    inventory.folders.get(&item.parent).is_some_and(|folder| {
                        matches!(
                            (item.name.as_str(), folder.info.name.as_str()),
                            ("Fabric", "Coat" | "Hat") | ("Coat", "Coat") | ("Idle", "Animations") | ("Bell", "Sounds")
                        )
                    })
                })
                .count();
            log::info!(
                "demo folder upload: items={} matched={} spent={}",
                items.len(),
                matched,
                self.imports.spent
            );
        }
        for Playback::Audio { entry, clip, duration } in self.imports.playback.drain(..) {
            let Some(editor) = self
                .imports
                .entries
                .iter_mut()
                .find(|candidate| candidate.id == entry && candidate.sound.preparing)
                .map(|entry| &mut entry.sound)
            else {
                continue;
            };
            if let Some(engine) = &self.audio_engine {
                let looped = editor.looping;
                let played = editor.start(clip, duration);
                engine.play_world(SOUND_PREVIEW, aurora_audio::Channel::Ui, &played, looped, (1.0, 1.0));
                self.imports.sound_playing = Some(entry);
            } else {
                editor.stop();
            }
        }
        // Seed the scripted preview before tracking user preference changes.
        if self.demo && self.imports.demo_mode == "animation-own" && !self.imports.demo_animation_positioned {
            self.settings.imports.preview_on_avatar = true;
        }
        let before = self.settings.imports.clone();
        let active_before: std::collections::HashSet<_> = self.imports.active_ids().collect();
        if self.imports.open {
            let animations: Vec<_> = self
                .imports
                .entries
                .iter()
                .filter(|entry| {
                    active_before.contains(&entry.id) && matches!(entry.source, Some(Source::Animation { .. })) && !entry.player.started
                })
                .map(|entry| entry.id)
                .collect();
            for id in animations {
                self.imports.play(id, &self.scene.jobs, ctx, self.scene.avatar_lib.rig.clone());
            }
            // what our AO plays now, for the previews' AO base pose
            let ao: Vec<uuid::Uuid> = self
                .world
                .animations_of(&self.world.agent_id)
                .iter()
                .filter(|a| self.ao_runtime.plays(&a.id))
                .map(|a| a.id)
                .collect();
            for entry in &mut self.imports.entries {
                if active_before.contains(&entry.id)
                    && let Some(Source::Mesh(draft)) = &entry.source
                    && entry
                        .mesh_player
                        .tick(draft, &self.scene.avatar_lib.rig, &mut self.scene.anims, std::time::Instant::now())
                {
                    ctx.request_repaint();
                }
                if active_before.contains(&entry.id) && matches!(entry.source, Some(Source::Animation { .. })) {
                    if self.demo
                        && self.imports.demo_mode == "animation-own"
                        && !self.imports.demo_animation_positioned
                        && entry.player.bound.is_some()
                    {
                        entry.player.seek(0.75);
                        entry.player.playing = false;
                        self.imports.demo_animation_positioned = true;
                    }
                    if entry.player.ao != ao {
                        entry.player.ao.clone_from(&ao);
                        // (the pose built from the old AO goes)
                        entry.player.pose = None;
                    }
                    entry.player.tick(
                        entry.id,
                        &self.scene.avatar_lib.rig,
                        &mut self.scene.anims,
                        entry.animation_model.current.as_ref().map(|model| &model.base),
                    );
                    if entry.player.playing {
                        ctx.request_repaint();
                    }
                }
            }
        }
        // Try it on: the twins follow their rows, and leave with them
        for orphan in self.imports.sync_twins() {
            self.remove_import_entry(orphan);
        }
        if self.imports.open {
            self.imports.try_context = self.try_context();
        }
        // a close by the window's button or Ctrl+U comes outside this frame
        let was_open = self.imports.shown_last_frame;
        self.import_own_stage(ctx);
        let mut actions = crate::imports::ui::show(
            ctx,
            palette,
            &mut self.imports,
            &mut self.settings.imports,
            &self.world,
            &self.settings.inventory,
        );
        // The texture picker's Local tab manages the importer's local previews.
        for request in std::mem::take(&mut self.world.local_asset_requests) {
            match request {
                crate::world::LocalAssetRequest::Add { materials } => {
                    self.imports
                        .choose_local_files(&self.scene.jobs, ctx, self.settings.imports.texture(), materials)
                }
                crate::world::LocalAssetRequest::Remove(id) => actions.push(Action::Remove(id)),
                crate::world::LocalAssetRequest::Upload(id) => {
                    self.imports
                        .upload_local(id, &self.scene.jobs, ctx, self.settings.imports.texture())
                }
            }
        }
        if self.settings.imports != before {
            self.settings.save();
        }
        let active_after: std::collections::HashSet<_> = self.imports.active_ids().collect();
        self.imports.shown_last_frame = self.imports.open;
        if was_open && !self.imports.open {
            self.imports.window_closed();
            if let Some(request) = self.imports.play_request.take() {
                self.world.preview_animation(request, false);
            }
            self.stop_import_sound();
            for entry in &mut self.imports.entries {
                entry.player.playing = false;
            }
        } else {
            let stop_sound = self
                .imports
                .sound_playing
                .is_some_and(|id| active_before.contains(&id) && !active_after.contains(&id));
            if stop_sound {
                if let Some(engine) = &self.audio_engine {
                    engine.stop_world(SOUND_PREVIEW);
                }
                self.imports.sound_playing = None;
            }
            let stop_preview = self.imports.play_request.filter(|request| {
                self.imports.entries.iter().any(|entry| {
                    active_before.contains(&entry.id) && !active_after.contains(&entry.id) && entry.player.request == Some(*request)
                })
            });
            if let Some(request) = stop_preview {
                self.imports.play_request = None;
                self.world.preview_animation(request, false);
            }
            for entry in &mut self.imports.entries {
                if active_before.contains(&entry.id) && !active_after.contains(&entry.id) {
                    entry.player.playing = false;
                    entry.sound.stop();
                }
            }
        }
        for action in actions {
            match action {
                Action::Files => self.imports.choose_files(&self.scene.jobs, ctx, self.settings.imports.texture()),
                Action::Choose(choice) => self
                    .imports
                    .choose_type_files(&self.scene.jobs, ctx, self.settings.imports.texture(), choice),
                Action::Folder => self.imports.choose_folder(&self.scene.jobs, ctx, self.settings.imports.texture()),
                Action::Zoom(id, slot) => {
                    self.imports.preview_zoom = Some((id, slot));
                    ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("import_large_preview")));
                }
                Action::LargeMap(id, slot) => self.imports.request_large_map(id, slot, &self.scene.jobs, ctx),
                Action::Start | Action::StartFor(_) => {
                    let choice = if let Action::StartFor(choice) = action {
                        choice
                    } else {
                        self.imports.choice
                    };
                    let prices = self.import_prices();
                    self.imports.with_choice(choice, |imports| {
                        imports.start_confirmed(&self.world, &self.settings.inventory, &self.settings.imports, &prices);
                    });
                }
                Action::Cancel => self.imports.cancel_remaining(),
                Action::Quick(answer) => {
                    let prices = self.import_prices();
                    self.imports.answer_quick(
                        answer,
                        ctx,
                        &self.scene.jobs,
                        &self.world,
                        &self.settings.inventory,
                        &self.settings.imports,
                        &prices,
                    );
                }
                Action::Preview(id) => {
                    if self
                        .imports
                        .entries
                        .iter()
                        .find(|e| e.id == id)
                        .is_some_and(|e| e.texture_target != 0)
                    {
                        self.imports.request_model(id, &self.scene.jobs, ctx, self.scene.avatar_lib.clone());
                    } else {
                        self.imports.request_preview(id, &self.scene.jobs, ctx);
                    }
                }
                Action::Play(id, start) => {
                    self.stop_import_sound();
                    if let Some(previous) = self.imports.play_request.take() {
                        self.world.preview_animation(previous, false);
                    }
                    if start {
                        self.imports.play(id, &self.scene.jobs, ctx, self.scene.avatar_lib.rig.clone());
                    }
                }
                Action::SeekSound(id, position) => {
                    if self.imports.sound_playing == Some(id)
                        && let Some(engine) = &self.audio_engine
                    {
                        let clip = self
                            .imports
                            .entries
                            .iter_mut()
                            .find(|entry| entry.id == id)
                            .and_then(|entry| Some((entry.sound.seek(position)?, entry.sound.looping)));
                        if let Some((clip, looped)) = clip {
                            engine.play_world(SOUND_PREVIEW, aurora_audio::Channel::Ui, &clip, looped, (1.0, 1.0));
                        } else {
                            engine.stop_world(SOUND_PREVIEW);
                            self.imports.sound_playing = None;
                        }
                    }
                }
                Action::AnimationModel(id) => {
                    let own = self.settings.imports.animation_own_avatar;
                    if self
                        .imports
                        .animation_model_file(id, own, &self.scene.jobs, ctx, self.scene.avatar_lib.clone())
                    {
                        self.settings.imports.animation_own_avatar = false;
                    }
                }
                Action::DefaultAnimationModel(id) => {
                    self.imports.reset_animation_models(id);
                }
                Action::SelectAnimationModel(id, saved) => {
                    self.imports
                        .select_animation_model(id, saved, &self.scene.jobs, ctx, self.scene.avatar_lib.clone());
                }
                Action::RemoveAnimationModel(saved) => {
                    self.imports.remove_animation_model(saved, &self.scene.jobs);
                }
                Action::SoundGain(id) => {
                    if self.imports.sound_playing == Some(id)
                        || self.imports.entries.iter().any(|entry| entry.id == id && entry.sound.preparing)
                    {
                        self.stop_import_sound();
                        self.imports.play(id, &self.scene.jobs, ctx, self.scene.avatar_lib.rig.clone());
                    }
                }
                Action::Reload(id) => {
                    if self
                        .imports
                        .entries
                        .iter()
                        .any(|entry| entry.id == id && matches!(entry.source, Some(Source::Sound(_))))
                    {
                        self.imports.play_request = None;
                        self.stop_import_sound();
                    }
                    self.imports.reload(id, &self.scene.jobs, ctx);
                }
                Action::RestoreDraft(id) => self.imports.restore_draft(id),
                Action::ResetMesh(id) => {
                    if let Some(entry) = self.imports.entries.iter_mut().find(|e| e.id == id) {
                        entry.view = Default::default();
                    }
                    self.imports.reload(id, &self.scene.jobs, ctx);
                }
                Action::Quote(id) => self.imports.with_choice(crate::imports::Choice::Mesh, |imports| {
                    imports.quote_mesh(
                        id,
                        ctx,
                        &self.scene.jobs,
                        &self.world,
                        &self.settings.inventory,
                        self.settings.imports.permissions_for(aurora_net::inventory::upload::Kind::Mesh),
                    )
                }),
                Action::MeshFile(id, level) => self.imports.mesh_file(id, level, &self.scene.jobs, ctx),
                Action::PhysicsPreset(id, save) => {
                    if save {
                        if let Some(Source::Mesh(draft)) = self.imports.entries.iter().find(|e| e.id == id).and_then(|e| e.source.as_ref())
                            && let Some(path) = &draft.physics_path
                        {
                            self.settings.imports.mesh_physics_preset = path.to_string_lossy().into_owned();
                            self.settings.save();
                        }
                    } else {
                        // nothing saved, or the file is gone: nothing to
                        // load, as Firestorm's user preset (no error line)
                        let path = std::path::PathBuf::from(&self.settings.imports.mesh_physics_preset);
                        if path.is_file() {
                            self.imports.mesh_file_path(id, path, &self.scene.jobs, ctx);
                        }
                    }
                }
                Action::Open(id) => self.inventory_ui.show_original(&self.world.inventory, id),
                // Try it on (human design, 2026-12-04): a row of the queue
                // is shown through its twin, a local preview of its own
                Action::TryOn(row) | Action::PutOnSelection(row) => {
                    let worn = matches!(action, Action::TryOn(_));
                    if let Some(id) = self.imports.ensure_twin(row) {
                        self.put_local_on_selection(id, worn, ctx);
                    }
                }
                Action::CreateAnchor(row) => {
                    if let Some(id) = self.imports.ensure_twin(row) {
                        self.create_preview_anchor(id, ctx);
                    }
                }
                Action::TakeOff(row) => {
                    if let Some(id) = self.imports.shown_by(row) {
                        if self.imports.local_rez.as_ref().is_some_and(|rez| rez.entry == id) {
                            self.drop_local_rez();
                        }
                        self.take_local_off(id);
                    }
                }
                Action::CancelAnchor(row) => {
                    if let Some(id) = self.imports.shown_by(row)
                        && self.imports.local_rez.as_ref().is_some_and(|rez| rez.entry == id)
                    {
                        self.drop_local_rez();
                    }
                }
                Action::StageLocal(id) => {
                    self.imports
                        .stage_local_entry(id, &self.world, &self.settings.inventory, &self.settings.imports);
                }
                Action::AskLive(source) => self.imports.want_live(source),
                Action::MapFile(id, slot) => self.imports.map_file(id, slot, &self.scene.jobs, ctx),
                Action::Resume => {
                    let choice = self.imports.choice;
                    for entry in &mut self.imports.entries {
                        if choice.accepts(entry) && matches!(entry.status, crate::imports::Status::Cancelled) {
                            entry.status = crate::imports::Status::Ready;
                        }
                    }
                }
                Action::Remove(id) => {
                    // a row's twin (Try it on) goes with it, unless it was a
                    // local preview of its own before Add to the upload: that
                    // one stays, as Clear queue keeps the local previews
                    let twin = if self.imports.unstage(id) {
                        None
                    } else {
                        self.imports.entries.iter().find(|e| e.twin_of == Some(id)).map(|e| e.id)
                    };
                    self.remove_import_entry(id);
                    if let Some(twin) = twin {
                        self.remove_import_entry(twin);
                    }
                }
                Action::MapInventory(id, slot) => {
                    self.imports.open_map_picker(id, slot);
                }
                Action::MapDrop(id, slot, target) => {
                    let god = self.world.god_level > 0;
                    if let Some(resource) = target.receive(ctx, palette, &self.world.inventory, |item| {
                        crate::ui::texture_library::map_source(&self.world.inventory, item, god)
                    }) {
                        self.imports.drop_map(id, slot, resource.asset);
                    }
                }
            }
        }
        self.save_import_animation_models();
        self.update_import_avatar_preview();
        self.imports.show_map_picker(ctx, palette, &mut self.world, &self.ui_images);
        let mut maps: Vec<_> = self.imports.map_picker.wanted_images.drain().collect();
        for entry in self.imports.entries.iter().filter(|entry| self.imports.entry_visible(entry.id)) {
            if let Some(Source::Material { value, images }) = &entry.source {
                maps.extend(
                    crate::imports::maps::ids(value)
                        .into_iter()
                        .enumerate()
                        .filter_map(|(slot, id)| if images[slot].is_none() { id } else { None }),
                );
            }
        }
        if let Some(gfx) = &mut self.gfx {
            for asset in maps {
                self.scene.textures.want_ui_image(&mut gfx.renderer, asset, &self.scene.jobs);
                self.scene.textures.want_sculpt(&asset);
                if let Some(pixels) = self.scene.textures.sculpt_map(&asset) {
                    let god = self.world.god_level > 0;
                    let name = crate::world::inventory::actions::asset_label(&self.world.inventory, asset, god)
                        .unwrap_or_else(|| aurora_i18n::tr!("resource-preview-map-protected").into());
                    self.imports.request_remote_map(asset, name, pixels, &self.scene.jobs, ctx);
                }
            }
        }
        let missing: Vec<_> = self
            .imports
            .entries
            .iter()
            .filter(|e| {
                (self.imports.entry_visible(e.id) || e.local)
                    && e.preview.is_none()
                    && (!e.preview_pending || e.preview_job_generation != e.preview_generation)
                    && e.preview_error.is_none()
                    && (e.texture_target == 0 || e.local)
                    && matches!(e.source, Some(Source::Texture(_)))
            })
            .map(|e| e.id)
            .collect();
        for id in missing {
            self.imports.request_preview(id, &self.scene.jobs, ctx);
        }
        let models: Vec<_> = self
            .imports
            .entries
            .iter()
            .filter(|e| {
                self.imports.entry_visible(e.id)
                    && (e.model.is_none() || e.model_generation != Some(e.preview_generation))
                    && (!e.preview_pending || e.preview_job_generation != e.preview_generation)
                    && e.preview_error.is_none()
                    && (matches!(e.source, Some(Source::Material { .. } | Source::Mesh(_) | Source::Animation { .. }))
                        || (e.texture_target != 0 && matches!(e.source, Some(Source::Texture(_)))))
            })
            .map(|e| e.id)
            .collect();
        for id in models {
            self.imports.request_model(id, &self.scene.jobs, ctx, self.scene.avatar_lib.clone());
        }
        let locals: Vec<_> = self
            .imports
            .entries
            .iter()
            .filter(|e| {
                // Local images/materials must be selectable before their
                // first application. Mesh resources still load on demand.
                (e.local_published
                    || e.local_restore_active
                    || (e.local && matches!(e.source, Some(Source::Texture(_) | Source::Material { .. }))))
                    && e.source.is_some()
                    && !e.local_pending
                    && (!e.local_published || e.local_generation != e.preview_generation)
                    && e.local_failed_generation != Some(e.preview_generation)
            })
            .map(|e| e.id)
            .collect();
        for id in locals {
            self.publish_local_import(id, ctx);
        }
        for entry in self.imports.entries.iter().filter(|e| e.local_published) {
            if let Some(image) = &entry.preview {
                self.ui_images.insert(entry.id, image.clone());
            }
        }
        if let Some(id) = self.imports.sound_playing
            && let Some(entry) = self.imports.entries.iter_mut().find(|entry| entry.id == id)
            && entry.sound.position().is_none()
            && entry.sound.seek_drag.is_none()
        {
            entry.sound.stop();
            self.imports.sound_playing = None;
        }
        self.imports.save_local_registry(false);
        self.show_local_appearance_status(ctx, palette);
        if self.avatar_studio.active && self.avatar_studio.animation_editor && !self.imports.open {
            self.ik_editor.resume_after_upload(&self.world);
        }
    }

    fn stop_import_sound(&mut self) {
        for entry in &mut self.imports.entries {
            entry.sound.stop();
        }
        self.imports.sound_playing = None;
        if let Some(engine) = &self.audio_engine {
            engine.stop_world(SOUND_PREVIEW);
        }
    }

    fn show_local_appearance_status(&mut self, ctx: &egui::Context, palette: &Palette) {
        use crate::imports::ui::local_status::{self, Action};
        let status = self.imports.appearance_status(&self.world.objects);
        match local_status::show(ctx, palette, &mut self.imports.local_status, &status) {
            Some(Action::Library) => {
                self.imports.open(crate::imports::Choice::Local);
                ui::widgets::open_floater(ctx, crate::imports::ui::WINDOW, &mut self.imports.open);
            }
            Some(Action::Remove) => {
                self.sync_local_picker_bindings();
                self.build.forget_local_picker_appearances();
                self.imports.clear_all_appearance_targets(&mut self.world.objects);
                self.imports.local_status.reveal = None;
            }
            None => {}
        }
    }

    pub(super) fn local_appearance_demo_input(&mut self, raw: &mut egui::RawInput) {
        let Ok(mode) = std::env::var("AURORA_DEMO_LOCAL_APPEARANCES") else {
            return;
        };
        if mode == "deleted"
            && self.frame_count == 700
            && let Some(index) = self.world.objects.index_of_uuid(&crate::demo::action_id(970))
            && let Some(object) = self.world.objects.get(index)
        {
            let event = aurora_net::NetEvent::ObjectsKilled {
                handle: object.key.region,
                local_ids: vec![object.key.local_id],
            };
            self.world.apply(event);
        }
        if self.frame_count == 600 {
            self.imports.open = false;
            self.panels.people = false;
            self.panels.inventory = false;
            self.panels.perf = false;
            if let Some(index) = self.world.objects.index_of_uuid(&crate::demo::action_id(970))
                && let Some(focus) = crate::camera::pick_focus_object(&self.world, index, Instant::now())
            {
                self.camera
                    .zoom_to(focus.1.position, Some(focus), &mut self.world.agent, &self.settings.camera);
            }
        }
        let (key, start) = match self.frame_count {
            650..=651 if !matches!(mode.as_str(), "1" | "reveal" | "deleted") => ("local_appearance_warning_rect", 650),
            680..=681 if matches!(mode.as_str(), "reveal" | "deleted") => ("local_appearance_reveal_rect", 680),
            850..=851 if mode == "reveal" => ("local_appearance_reveal_rect", 850),
            680..=681 if matches!(mode.as_str(), "confirm" | "remove" | "cancel") => ("local_appearance_remove_rect", 680),
            710..=711 if mode == "remove" => ("local_appearance_confirm_rect", 710),
            710..=711 if mode == "cancel" => ("local_appearance_cancel_rect", 710),
            _ => return,
        };
        if let Some(rect) = self.egui_ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(key))) {
            let pos = rect.center();
            raw.events.extend([
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: self.frame_count == start,
                    modifiers: Default::default(),
                },
            ]);
        }
    }

    fn update_import_avatar_preview(&mut self) {
        let desired = self
            .imports
            .entries
            .iter()
            .find(|e| {
                self.imports.entry_visible(e.id)
                    && self.settings.imports.preview_in_world(self.imports.demo_started)
                    && e.player.request.is_some()
                    && e.player.request == self.imports.play_request
            })
            .and_then(|e| e.player.bound.as_ref().map(|bound| (e.id, bound.clone(), e.player.clock())));
        if self.imports.own_avatar_preview != desired.as_ref().map(|(id, _, _)| *id) {
            if let Some(id) = self.imports.own_avatar_preview.take() {
                self.world.preview_animation(id, false);
                // (the import stage's copy may still play it)
                if self.imports.own_stage_bound != Some(id)
                    && let Some(bound) = self.scene.anims.remove_local(&id)
                {
                    self.scene.jobs.discard(bound);
                }
            }
            if let Some((id, bound, _)) = &desired {
                self.scene.anims.insert(*id, bound.clone());
                self.world.preview_animation(*id, true);
                self.imports.own_avatar_preview = Some(*id);
            }
        }
        if let Some((id, bound, _)) = &desired
            && self.imports.own_avatar_preview == Some(*id)
            && !self.scene.anims.get(id).is_some_and(|current| Arc::ptr_eq(&current, bound))
        {
            self.scene.anims.insert(*id, bound.clone());
        }
        if let Some((id, _, (start, sample))) = desired {
            self.world.set_animation_preview_clock(id, start, sample);
        }
    }

    fn save_import_animation_models(&mut self) {
        if self.imports.take_own_model_back() {
            self.settings.imports.animation_own_avatar = true;
        }
        if std::mem::take(&mut self.imports.animation_models_dirty) {
            self.settings
                .imports
                .animation_models
                .clone_from(&self.imports.load_preferences.animation_models);
            self.settings.imports.animation_model_last = self.imports.load_preferences.animation_model_last;
            self.settings.save();
        }
    }

    /// The placement given up; an anchor already sent is remembered until
    /// its prim answers, so that prim never completes a later placement.
    fn drop_local_rez(&mut self) {
        if let Some(rez) = self.imports.local_rez.take()
            && let (Some(crate::imports::local::Anchor::Sent(at)), Some(scale)) = (rez.anchor, rez.scale)
        {
            self.imports.anchors_dropped.push(crate::imports::local::Unclaimed {
                at,
                scale,
                point: rez.point.unwrap_or(glam::Vec3::NAN),
                known: rez.known,
            });
        }
    }

    fn poll_local_rez(&mut self, ctx: &egui::Context) {
        if !self.imports.anchors_dropped.is_empty() {
            let created = self.created_prims();
            let answered = crate::imports::local::claim(
                &mut self.imports.anchors_dropped,
                &mut self.imports.anchors_claimed,
                &created,
                std::time::Instant::now(),
            );
            // their requests are answered: no longer on their way
            for _ in 0..answered {
                self.build.created_elsewhere();
            }
        }
        let Some(pending) = self.imports.local_rez.as_ref() else { return };
        if self.imports.entries.iter().all(|e| e.id != pending.entry) {
            self.drop_local_rez();
            return;
        }
        if pending.anchor == Some(crate::imports::local::Anchor::Armed) {
            // waiting for the click; Escape in the world puts the pointer
            // back, and so does opening the build tools (their own tool takes
            // the clicks then)
            if self.build.open || (ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.memory(|m| m.focused().is_none())) {
                self.imports.local_rez = None;
            }
            return;
        }
        let target = if pending.anchor.is_some() {
            // the anchor the window created: the tools are closed, so it is
            // not selected; FLAGS_CREATE_SELECTED is addressed to the creating
            // client only (LLViewerObjectList::processObjectUpdate)
            let created = self.created_prims();
            let now = std::time::Instant::now();
            let build = &mut self.build;
            crate::imports::local::anchor_target(pending, &mut self.imports.anchors_claimed, &created, |prim| {
                build.take_late(prim.scale, prim.position, now)
            })
        } else {
            self.build
                .selection
                .iter()
                .filter_map(|key| self.world.objects.index_of(key))
                .filter_map(|index| self.world.objects.get(index))
                .find(|object| {
                    object.pcode == aurora_prim::params::LL_PCODE_VOLUME
                        && object.owner_id == self.world.agent_id
                        && object.parent_id == 0
                        && object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0
                        && !pending.known.contains(&object.full_id)
                        && !self.imports.anchors_claimed.contains(&object.full_id)
                })
                .map(|object| object.full_id)
        };
        let Some(target) = target else {
            match pending.anchor {
                // no prim after 15 s (the region refused it: no rights to
                // build here, or the parcel is full), as the build tools
                // stop waiting for a created prim
                Some(crate::imports::local::Anchor::Sent(at)) if at.elapsed().as_secs() >= 15 => {
                    self.imports.local_rez = None;
                    self.imports.message = aurora_i18n::tr!("import-try-anchor-failed").into();
                }
                Some(_) => {}
                None if !self.build.open || self.build.tool != crate::build::Tool::Create => {
                    self.imports.local_rez = None;
                    self.imports.message.clear();
                }
                None => {}
            }
            return;
        };
        let pending = self.imports.local_rez.take().expect("pending rez");
        if pending.anchor.is_some()
            && let Some(index) = self.world.objects.index_of_uuid(&target)
        {
            let at = self.world.objects.get(index).map(|object| object.position);
            log::info!("import: preview anchor {target} created at {at:?}");
            self.build.apply_anchor_defaults(&mut self.world, index, &self.settings.build);
        }
        self.imports.target_local(pending.entry, target, &[], true);
        if self
            .imports
            .entries
            .iter()
            .find(|e| e.id == pending.entry)
            .is_some_and(|e| !e.local_published || e.local_generation != e.preview_generation)
        {
            self.publish_local_import(pending.entry, ctx);
        } else {
            self.apply_local_mesh_targets();
            self.imports.apply_appearance_targets(&mut self.world.objects);
        }
        self.imports.message.clear();
    }
    fn apply_local_mesh_targets(&mut self) {
        let mut invalid = Vec::new();
        for (id, target) in &self.imports.local_targets {
            let Some(entry) = self.imports.entries.iter().find(|e| e.id == target.entry) else {
                continue;
            };
            let Some((asset, fit)) = target.mesh(entry) else {
                if !entry.local_mesh_ids.is_empty() {
                    invalid.push(*id);
                }
                continue;
            };
            let scale = if target.use_scale && !target.scene {
                if let Some(Source::Mesh(draft)) = &entry.source {
                    draft
                        .scene
                        .instances
                        .iter()
                        .find(|i| i.model == target.model)
                        .map(|i| i.transform.to_scale_rotation_translation().0 * draft.options.scale)
                } else {
                    None
                }
            } else {
                None
            };
            let materials = crate::imports::local::face_looks(entry, (!target.scene).then_some(target.model));
            let Some(idx) = self.world.objects.index_of_uuid(id) else {
                continue;
            };
            if self.world.objects.get(idx).is_some_and(|object| {
                object
                    .render
                    .local_volume
                    .as_deref()
                    .and_then(|v| v.sculpt)
                    .is_some_and(|s| s.texture == asset)
                    && object.render.local_scale == scale
                    && object.render.local_fit == fit
                    && object.render.local_mesh_materials == materials
            }) {
                continue;
            }
            let Some(object) = self.world.objects.get_mut(idx) else { continue };
            let mut volume = object.volume;
            volume.sculpt = Some(aurora_prim::params::SculptParams {
                texture: asset,
                sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
            });
            object.render.local_volume = Some(Box::new(volume));
            object.render.local_scale = scale;
            object.render.local_fit = fit;
            object.render.local_mesh_materials = materials;
            object.material_dirty = true;
            object.shape_dirty = true;
            object.render.needs_records = true;
            // counted again from the local mesh (face stepping, texturing)
            self.build.forget_face_count(id);
        }
        self.clear_local_mesh_targets(&invalid);
    }
    /// What the build selection offers Try it on: the same objects and
    /// faces `put_local_on_selection` would use.
    fn try_context(&self) -> crate::imports::try_on::Context {
        let volume = |index: usize| {
            self.world
                .objects
                .get(index)
                .is_some_and(|object| object.pcode == aurora_prim::params::LL_PCODE_VOLUME)
        };
        let objects: Vec<usize> = self
            .build
            .selection
            .iter()
            .filter_map(|key| self.world.objects.index_of(key))
            .filter(|&index| volume(index))
            .collect();
        let faces = self.build.sel_prims(&self.world).into_iter().any(|index| {
            volume(index)
                && self
                    .world
                    .objects
                    .get(index)
                    .is_some_and(|object| self.build.faces.get(&object.key).is_none_or(|faces| !faces.is_empty()))
        });
        crate::imports::try_on::Context {
            worn: objects.iter().any(|&index| crate::interaction::own_attachment(&self.world, index)),
            object: !objects.is_empty(),
            faces,
        }
    }

    /// Shows a local preview on the selection, as LLLocalMeshObject /
    /// LLLocalBitmap do on the selected object or faces (Firestorm's local
    /// mesh targets the selected objects, textures and materials the
    /// selected faces). `worn`: only the prims we wear (Try it on).
    fn put_local_on_selection(&mut self, id: uuid::Uuid, worn: bool, ctx: &egui::Context) {
        let mesh = self
            .imports
            .entries
            .iter()
            .any(|entry| entry.id == id && matches!(entry.source, Some(Source::Mesh(_))));
        let selected: Vec<usize> = if mesh {
            self.build
                .selection
                .iter()
                .filter_map(|key| self.world.objects.index_of(key))
                .collect()
        } else {
            self.build.sel_prims(&self.world)
        };
        let targets: Vec<_> = selected
            .into_iter()
            .filter(|&index| !worn || crate::interaction::own_attachment(&self.world, index))
            .filter_map(|index| self.world.objects.get(index))
            .filter(|object| object.pcode == aurora_prim::params::LL_PCODE_VOLUME)
            // an empty list is the whole object, a prim kept selected
            // with no face takes nothing
            .filter(|object| self.build.faces.get(&object.key).is_none_or(|faces| !faces.is_empty()))
            .map(|object| (object.full_id, self.build.faces.get(&object.key).cloned().unwrap_or_default()))
            .collect();
        if targets.is_empty() {
            self.imports.message = if worn {
                aurora_i18n::tr!("import-try-worn-needed")
            } else {
                aurora_i18n::tr!("import-local-mesh-selection")
            }
            .into();
            return;
        }
        let use_scale = self
            .imports
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .is_some_and(|entry| entry.local_use_scale);
        for (target, faces) in targets {
            self.imports.target_local(id, target, &faces, use_scale);
        }
        self.apply_local_mesh_targets();
        self.imports.apply_appearance_targets(&mut self.world.objects);
        if self
            .imports
            .entries
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| e.local_published && e.local_generation == e.preview_generation)
        {
            return;
        }
        self.publish_local_import(id, ctx);
    }

    /// The root prims flagged created-selected for us, with their place in
    /// the world frame.
    fn created_prims(&self) -> Vec<crate::imports::local::Created> {
        self.world
            .objects
            .iter()
            .map(|(_, object)| object)
            .filter(|object| {
                object.pcode == aurora_prim::params::LL_PCODE_VOLUME
                    && object.parent_id == 0
                    && object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0
            })
            .map(|object| crate::imports::local::Created {
                id: object.full_id,
                local_id: object.key.local_id,
                scale: object.scale,
                position: self.world.region_offset(object.key.region).unwrap_or_default() + object.position,
            })
            .collect()
    }

    /// The prims flagged created-selected for us now: a new one is ours.
    fn created_known(&self) -> std::collections::HashSet<uuid::Uuid> {
        self.world
            .objects
            .iter()
            .filter(|(_, object)| object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0)
            .map(|(_, object)| object.full_id)
            .collect()
    }

    /// "Preview" (human design, 2026-12-04): the pointer is
    /// made ready to place a plain cube, as the Create tool's is, without the
    /// build tools and their shapes; the cube the next world click places
    /// takes this local mesh. Escape, or Remove Preview, puts the pointer back.
    fn create_preview_anchor(&mut self, id: uuid::Uuid, ctx: &egui::Context) -> bool {
        if !self.imports.entries.iter().any(|entry| entry.id == id && entry.source.is_some()) {
            return false;
        }
        // the local mesh made now, while the pointer looks for its place:
        // the hologram shows it, and the click finds it ready
        if self
            .imports
            .entries
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| !e.local_published || e.local_generation != e.preview_generation)
        {
            self.publish_local_import(id, ctx);
        }
        self.drop_local_rez();
        self.imports.local_rez = Some(crate::imports::local::Rez {
            entry: id,
            known: self.created_known(),
            anchor: Some(crate::imports::local::Anchor::Armed),
            scale: None,
            point: None,
        });
        self.imports.message.clear();
        true
    }

    /// The local mesh an armed preview anchor will carry: what the
    /// placement hologram draws in place of the cube.
    pub(super) fn anchor_mesh(&self) -> Option<uuid::Uuid> {
        if !self.anchor_armed() {
            return None;
        }
        let rez = self.imports.local_rez.as_ref()?;
        let entry = self.imports.entries.iter().find(|entry| entry.id == rez.entry)?;
        let target = crate::imports::local::Target {
            entry: entry.id,
            model: entry.local_model,
            use_scale: entry.local_use_scale,
            scene: entry.local_scene,
        };
        target.mesh(entry).map(|(asset, _)| asset)
    }

    /// The size of the mesh an armed preview anchor will carry, as it is
    /// uploaded (the model's size times the window's scale; the whole
    /// scene's for a scene preview): the anchor's cube takes it, so the
    /// mesh, which fills its prim, keeps its proportions (human report,
    /// 2026-12-04: a cube stretched it).
    pub(super) fn anchor_size(&self) -> Option<glam::Vec3> {
        let rez = self.imports.local_rez.as_ref()?;
        rez.anchor?;
        let entry = self.imports.entries.iter().find(|entry| entry.id == rez.entry)?;
        if entry.local_scene {
            return entry.local_scene_size;
        }
        let Some(Source::Mesh(draft)) = &entry.source else { return None };
        draft
            .scene
            .instances
            .iter()
            .find(|i| i.model == entry.local_model)
            .map(|i| i.transform.to_scale_rotation_translation().0.abs() * draft.options.scale)
    }

    /// Whether the next world click places a preview anchor.
    pub(super) fn anchor_armed(&self) -> bool {
        self.imports
            .local_rez
            .as_ref()
            .is_some_and(|rez| rez.anchor == Some(crate::imports::local::Anchor::Armed))
    }

    /// The armed preview anchor's click: the Create tool's surface under the
    /// pointer (`creation_surface`, as the build tools' click), a plain cube
    /// placed on it. A click on nothing (the sky) leaves the pointer ready.
    pub(super) fn place_preview_anchor(&mut self) {
        let (x, y) = self.cursor_pos;
        let ray = self.build.cam.ray(x, y);
        let mut candidates = std::mem::take(&mut self.scene.creation_preview.candidates);
        let surface = self
            .scene
            .creation_surface(&self.world, ray, self.settings.draw_distance, &mut candidates);
        self.scene.creation_preview.candidates = candidates;
        let size = self.anchor_size();
        let settings = crate::build::BuildTool::anchor_settings(&self.settings.build, size);
        // the size the ObjectAdd carries (BuildTool::place)
        let scale = self.world.prim_limits().clamp3(glam::Vec3::from_array(settings.new_prim_size));
        self.build.creation_hit =
            surface.map(|(point, target)| crate::build::place::creation_hit(&self.world, &self.scene, &settings, ray, point, target));
        let Some((point, target)) = surface else { return };
        // a prim created just before, not back yet, could be taken for the
        // anchor (the region names no request): the click waits for it
        let waiting = aurora_i18n::tr!("import-try-anchor-wait");
        if self.build.creating(std::time::Instant::now()) {
            self.imports.message = waiting.into();
            return;
        }
        if self.imports.message == waiting {
            self.imports.message.clear();
        }
        log::info!("import: preview anchor placed at {point:?}");
        if self
            .build
            .place_anchor(&mut self.world, &self.settings.build, size, Some(point), target, self.cursor_pos)
        {
            self.flush_build();
            let known = self.created_known();
            if let Some(rez) = self.imports.local_rez.as_mut() {
                rez.sent(std::time::Instant::now(), scale, point, known);
            }
        }
    }
    /// Takes a local preview off everything it is shown on.
    fn take_local_off(&mut self, id: uuid::Uuid) {
        let targets: Vec<_> = self
            .imports
            .local_targets
            .iter()
            .filter(|(_, target)| target.entry == id)
            .map(|(id, _)| *id)
            .collect();
        self.clear_local_mesh_targets(&targets);
        let targets: Vec<_> = self
            .imports
            .local_appearance_targets
            .iter()
            .filter(|(_, appearance)| appearance.contains(id))
            .map(|((id, _), _)| *id)
            .collect();
        self.imports.clear_appearance_targets(&mut self.world.objects, &targets, Some(id));
    }

    /// Takes an entry out of the imports: its sound stopped, what it shows
    /// in the world taken off, its local assets and jobs dropped.
    fn remove_import_entry(&mut self, id: uuid::Uuid) {
        if self
            .imports
            .entries
            .iter()
            .any(|entry| entry.id == id && matches!(entry.source, Some(Source::Sound(_))))
        {
            self.imports.play_request = None;
            self.stop_import_sound();
        }
        self.take_local_off(id);
        self.build.forget_local_picker_asset(id);
        self.texture_library.forget_local_asset(id);
        if let Some(index) = self.imports.entries.iter().position(|e| e.id == id) {
            let mut entry = self.imports.entries.remove(index);
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.invalidate();
                self.imports.discarded_quotes.append(&mut draft.discarded_quotes);
            }
            if let Some((_, false)) = self.world.local_assets.remove(&id) {
                self.wearable_ui.preview.forget_local_texture(id);
            }
            self.ui_images.remove(&id);
            if entry.local_published {
                self.scene.materials.remove_local(&id);
            }
            for asset in &entry.local_mesh_ids {
                self.scene.meshes.remove_local(asset);
            }
            for look in entry.local_mesh_materials.iter().flatten().flatten() {
                self.scene.materials.remove_local(look);
            }
            for (asset, slot) in &entry.local_slots {
                if !self.imports.entries.iter().any(|entry| entry.local_slots.contains_key(asset)) {
                    self.imports.retired_local_slots.push((*asset, *slot));
                }
            }
            self.scene.jobs.discard(entry);
            if self.imports.active == Some(id) {
                self.imports.reconcile_active();
            }
        }
    }

    fn clear_local_mesh_targets(&mut self, ids: &[uuid::Uuid]) {
        for id in ids {
            self.imports.local_targets.remove(id);
            if let Some(idx) = self.world.objects.index_of_uuid(id)
                && let Some(object) = self.world.objects.get_mut(idx)
            {
                object.render.local_volume = None;
                object.render.local_scale = None;
                object.render.local_fit = None;
                object.render.local_mesh_materials = None;
                object.material_dirty = true;
                object.shape_dirty = true;
                object.render.needs_records = true;
            }
            self.build.forget_face_count(id);
        }
    }
    pub(super) fn apply_local_imports(&mut self, renderer: &mut aurora_render::Renderer) {
        self.sync_local_picker_bindings();
        for (asset, slot) in self.imports.retired_local_slots.drain(..) {
            self.scene.textures.unregister_local(&asset);
            renderer.free_texture(slot);
        }
        self.imports
            .install_local_meshes(&mut self.scene.meshes, &mut self.scene.materials, &self.scene.jobs);
        if self.imports.local_uploads.is_empty() {
            self.apply_local_mesh_targets();
            self.imports.apply_appearance_targets(&mut self.world.objects);
            return;
        }
        let mut pending = Vec::new();
        let previous_slots: std::collections::HashMap<_, _> = self
            .imports
            .entries
            .iter()
            .flat_map(|e| e.local_slots.iter().map(|(id, slot)| (*id, *slot)))
            .collect();
        let mut shared_slots = previous_slots.clone();
        let pool = renderer.staging_pool();
        // kept chains written this frame (local::MAIN_THREAD_BYTES)
        let mut written = 0u64;
        let mut stale = Vec::new();
        for mut prepared in self.imports.local_uploads.drain(..) {
            if prepared.textures.iter().any(|t| !t.texels.ready()) {
                pending.push(prepared);
                continue;
            }
            let Some(entry) = self.imports.entries.iter_mut().find(|e| e.id == prepared.entry) else {
                self.scene.jobs.discard(prepared);
                continue;
            };
            if entry.preview_generation != prepared.generation {
                entry.local_pending = false;
                self.scene.jobs.discard(prepared);
                continue;
            }
            // staged before a GPU recovery, in the lost device's pool: the
            // entry is prepared again on the new one (after this loop)
            if prepared.textures.iter().any(|t| t.texels.stale(&pool)) {
                entry.local_pending = false;
                stale.push(entry.id);
                self.scene.jobs.discard(prepared);
                continue;
            }
            let mut later = Vec::new();
            for texture in std::mem::take(&mut prepared.textures) {
                let bytes = texture.texels.main_thread_bytes();
                if !crate::imports::local::writes_this_frame(written, bytes) {
                    later.push(texture);
                    continue;
                }
                written += bytes;
                let slot = shared_slots
                    .get(&texture.id)
                    .copied()
                    .or_else(|| renderer.textures.create_placeholder());
                if let Some(slot) = slot
                    && texture.texels.upload(renderer, slot)
                {
                    entry.local_slots.insert(texture.id, slot);
                    shared_slots.insert(texture.id, slot);
                    if let Some(image) = prepared.images.get(&texture.id) {
                        self.scene.textures.set_local_pixels(texture.id, image.clone());
                    }
                    self.scene
                        .textures
                        .register_local_image(texture.id, slot, texture.alpha, texture.has_alpha);
                } else {
                    if !shared_slots.contains_key(&texture.id)
                        && let Some(slot) = slot
                    {
                        renderer.free_texture(slot);
                    }
                    prepared.refused = true;
                }
                prepared.installed.push(texture.id);
                // a kept chain is up to 22 MB: freed off the frame
                self.scene.jobs.discard(texture.texels);
            }
            if !later.is_empty() {
                // the rest at the next frames; the entry stays pending
                prepared.textures = later;
                pending.push(prepared);
                continue;
            }
            if !prepared.refused {
                let retained: std::collections::HashSet<_> = prepared.installed.iter().copied().collect();
                entry.local_slots.retain(|id, _| retained.contains(id));
                let material = prepared.material.is_some();
                if let Some(value) = prepared.material {
                    self.scene.materials.insert(entry.id, value);
                }
                if prepared.meshes.is_empty() {
                    self.world.local_assets.insert(entry.id, (entry.name.clone(), material));
                } else {
                    entry.local_scene_size = prepared.scene_size;
                    entry.install_mesh_materials(prepared.mesh_materials, &mut self.scene.materials);
                    for id in entry.local_mesh_ids.drain(..) {
                        self.scene.meshes.remove_local(&id);
                    }
                    for mesh in prepared.meshes {
                        entry.local_mesh_ids.push(mesh.id);
                        self.scene.meshes.insert_local(mesh.id, mesh.data, mesh.header, mesh.skin);
                    }
                }
                entry.local_published = true;
                entry.local_generation = prepared.generation;
                self.egui_ctx.request_repaint();
            } else {
                entry.local_failed_generation = Some(prepared.generation);
                self.imports.message = aurora_i18n::tr!("import-local-gpu-refused").into();
            }
            entry.local_pending = false;
        }
        let ctx = self.egui_ctx.clone();
        for id in stale {
            self.publish_local_import(id, &ctx);
        }
        self.world.local_asset_order = self
            .imports
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.local)
            .map(|(order, entry)| (entry.id, order))
            .collect();
        self.imports.local_uploads = pending;
        if !self.imports.local_uploads.is_empty() {
            self.egui_ctx.request_repaint_after(Duration::from_millis(33));
        }
        let referenced: std::collections::HashSet<_> = self.imports.entries.iter().flat_map(|e| e.local_slots.keys().copied()).collect();
        for (asset, slot) in previous_slots {
            if !referenced.contains(&asset) {
                self.scene.textures.unregister_local(&asset);
                renderer.free_texture(slot);
            }
        }
        self.apply_local_mesh_targets();
        self.imports.apply_appearance_targets(&mut self.world.objects);
    }

    /// After a GPU recovery (gpu_recovery.rs): the textures of the imports
    /// shown in-world were the lost renderer's slots, and the uploads under
    /// way were staged in its pool. Those slots are forgotten, never freed
    /// (the new renderer has its own under the same numbers), and every
    /// import shown is published again on the new one.
    pub(super) fn republish_local_imports(&mut self) {
        for prepared in std::mem::take(&mut self.imports.local_uploads) {
            self.scene.jobs.discard(prepared);
        }
        self.imports.retired_local_slots.clear();
        let shown: Vec<uuid::Uuid> = self
            .imports
            .entries
            .iter_mut()
            .filter(|e| e.local_published || e.local_pending)
            .map(|e| {
                e.local_slots.clear();
                e.local_published = false;
                e.local_pending = false;
                e.id
            })
            .collect();
        let ctx = self.egui_ctx.clone();
        for id in shown {
            self.publish_local_import(id, &ctx);
        }
    }

    /// A slot whose write video memory refused (lost_textures.rs) that
    /// holds a local import's texture: the import is prepared and written
    /// again, its texture showing what the slot kept meanwhile. False for
    /// a slot of no import.
    pub(super) fn local_texture_lost(&mut self, slot: u32) -> bool {
        let Some(id) = self
            .imports
            .entries
            .iter()
            .find(|entry| entry.local_slots.values().any(|held| *held == slot))
            .map(|entry| entry.id)
        else {
            return false;
        };
        // (one already under way writes it anyway: publish_local waits for it)
        log::info!("local import {id}: video memory lost the write of slot {slot}, prepared again");
        let ctx = self.egui_ctx.clone();
        self.publish_local_import(id, &ctx);
        true
    }

    fn publish_local_import(&mut self, id: uuid::Uuid, ctx: &egui::Context) {
        // a mesh stages its faces' textures too (Include textures); without
        // a pool it shows their colours only (`local::prepare`)
        self.imports
            .publish_local(id, &self.scene.jobs, ctx, self.scene.textures.staging.clone());
    }

    pub(super) fn sync_local_picker_bindings(&mut self) {
        self.imports.sync_local_duplicate_bindings(&mut self.world.objects);
        self.imports
            .sync_local_appearance_changes(self.build.local_appearance_changes.drain(..));
    }

    pub(super) fn demo_asset_upload(&mut self, request: uuid::Uuid, upload: aurora_net::inventory::upload::Request) {
        // `bulk-failed`: the first upload gets no usable answer, as after an HTTP 500
        let fails = self.imports.demo_mode == "bulk-failed" && !std::mem::replace(&mut self.imports.demo_upload_failed, true);
        let body = if fails {
            Err(aurora_net::inventory::upload::Error::Unknown)
        } else {
            upload.body()
        };
        let result = body.map(|_| {
            let item = aurora_net::inventory::InvItem {
                id: uuid::Uuid::new_v4(),
                asset_id: uuid::Uuid::new_v4(),
                parent: upload.folder,
                name: upload.name,
                desc: upload.description,
                asset_type: upload.kind.asset_type(),
                inv_type: match upload.kind {
                    aurora_net::inventory::upload::Kind::Texture => 0,
                    aurora_net::inventory::upload::Kind::Sound => 1,
                    aurora_net::inventory::upload::Kind::Animation => 19,
                    aurora_net::inventory::upload::Kind::Material => 26,
                    aurora_net::inventory::upload::Kind::Mesh => 6,
                    aurora_net::inventory::upload::Kind::Snapshot => 15,
                },
                owner: self.world.agent_id,
                creator: self.world.agent_id,
                base_mask: 0x7fffffff,
                owner_mask: 0x7fffffff,
                next_owner_mask: upload.permissions.next_owner,
                group_mask: upload.permissions.group,
                everyone_mask: upload.permissions.everyone,
                ..Default::default()
            };
            Receipt {
                item,
                cost: upload.expected_cost,
            }
        });
        if let Ok(receipt) = &result
            && let Some(balance) = &mut self.world.balance
        {
            *balance -= receipt.cost;
        }
        self.on_app_event(NetEvent::AssetUploaded { request, result });
    }
}
