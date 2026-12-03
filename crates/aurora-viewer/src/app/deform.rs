//! The Shape Studio's Advanced Deformation in the app: the preview on our
//! avatar each frame, the save's steps and the replies that drive them, the
//! demo's offline server for them (shape_editor/deform).

use super::*;
use crate::shape_editor::deform::{
    self, conflicts, mesh,
    save::{self, Out, Plan, PlanInputs},
    session::{FeeAnswer, Session},
};

/// How often the worn attachments are checked for shared joints.
const CONFLICT_CHECK: std::time::Duration = std::time::Duration::from_secs(1);

impl App {
    /// Each frame of the Studio: open / close of the session, the preview,
    /// the wear of a saved deformer, the conflict notice, the fee answer.
    pub(super) fn deform_frame(&mut self) {
        let open = self.shape_ui.open && self.shape_ui.studio.active && self.shape_ui.draft.is_some();
        let agent = self.world.agent_id;
        // the demo keeps its record in memory: the settings folder is shared
        let path = (!agent.is_nil() && !self.demo).then(|| deform::store::Store::path(&agent));
        let session = &mut self.shape_ui.deform;
        session.ensure_store(agent, path);
        if !open {
            if session.active {
                for out in session.saver.abandon() {
                    self.deform_out(out);
                }
                self.shape_ui.deform.close();
                self.world.preview_deformation(None);
            }
            // a wear in progress finishes even after Done
            self.deform_poll();
            return;
        }
        if !self.shape_ui.deform.active {
            let shape = self.shape_ui.draft.as_ref().map(|d| d.item.id).unwrap_or_default();
            let worn = self.shape_ui.deform.worn_ours(&self.world);
            let skin = conflicts::worn_meshes(&self.world, &worn)
                .first()
                .and_then(|mesh| self.scene.meshes.meta(mesh))
                .and_then(|m| m.skin);
            let world = &self.world;
            self.shape_ui.deform.open(shape, || skin.map(|skin| Session::recover(world, &skin)));
            let exists = |item: &uuid::Uuid| self.world.inventory.items.contains_key(item);
            if self.shape_ui.deform.store.forget_missing(exists) {
                self.shape_ui.deform.write_store();
            }
        }
        if self.demo {
            self.deform_demo_step();
        }
        if let Some(answer) = self.shape_ui.deform.answer.take() {
            self.deform_answer(answer);
        }
        self.deform_poll();
        // the preview: our worn deformers give way to the edited one
        let worn = self.shape_ui.deform.worn_ours(&self.world);
        let meshes = conflicts::worn_meshes(&self.world, &worn);
        let comparing = self.shape_ui.studio.history.comparing();
        let preview = self.shape_ui.deform.preview(&self.world, &meshes, comparing);
        self.world.preview_deformation(preview);
        // shared joints with other worn attachments, now and then
        let due = self
            .shape_ui
            .deform
            .conflicts_checked
            .is_none_or(|at| at.elapsed() >= CONFLICT_CHECK);
        if due {
            self.shape_ui.deform.conflicts_checked = Some(std::time::Instant::now());
            let others = conflicts::worn_skins(&self.world, &self.scene, &meshes);
            // joints the worn body holds: the deformer moves others instead
            self.shape_ui.deform.taken = conflicts::taken_joints(&self.world.avatar_lib.rig, &others);
            let computed = if self.shape_ui.deform.enabled {
                self.shape_ui.deform.compute(&self.world)
            } else {
                None
            };
            let joints = computed.map_or_else(Vec::new, |c| {
                conflicts::shared_joints(&self.world.avatar_lib.rig, &c.resolved.joints, &others)
            });
            self.shape_ui.deform.conflicts = joints;
            let ignored = conflicts::bound_joints(&self.world, &self.scene, &meshes)
                .map_or_else(Vec::new, |bound| conflicts::ignored_sliders(&self.world.avatar_lib.rig, &bound));
            if ignored.len() != self.shape_ui.deform.ignored.len() {
                log::info!("advanced deformation: {} sliders the worn meshes do not follow", ignored.len());
            }
            self.shape_ui.deform.ignored = ignored;
            // what other worn deformers do, once each, to tune the sliders by
            let new: Vec<_> = others.iter().filter(|(id, _)| !self.shape_ui.deform.logged.contains(id)).collect();
            if !new.is_empty() {
                let lib = &self.world.avatar_lib;
                let shape = lib
                    .shape_params
                    .shape(self.world.visual_params(&self.world.agent_id).unwrap_or(&[]), &lib.rig);
                let base = deform::engine::Base {
                    local_pos: &shape.local_pos,
                    scale: &shape.scale,
                };
                for (id, skin) in new {
                    if let Some(line) = conflicts::describe(&lib.rig, &base, skin) {
                        log::info!("advanced deformation: worn mesh {id}: {line}");
                    }
                    self.shape_ui.deform.logged.push(*id);
                }
            }
        }
    }

    /// The fee dialog answered. Only Upload pays; Draft and Without
    /// Advanced end the quote like Cancel, then keep the work locally or
    /// save the shape alone.
    fn deform_answer(&mut self, answer: FeeAnswer) {
        let name = self.shape_ui.deform.save_as.clone().flatten();
        let close_after = self.shape_ui.close_after_save;
        let outs = self.shape_ui.deform.saver.confirm(answer == FeeAnswer::Upload);
        for out in outs {
            self.deform_out(out);
        }
        let now = self.egui_ctx.input(|i| i.time);
        match answer {
            FeeAnswer::Upload | FeeAnswer::Cancel => {}
            FeeAnswer::Draft => {
                // nothing on the grid: the shape and the Advanced values
                // go to a local draft, offered again on the next opening
                let advanced = self.shape_ui.deform.draft_part();
                if let Some(draft) = self.shape_ui.draft.as_ref() {
                    let unix_now = chrono::Utc::now().timestamp();
                    let saved = self.shape_ui.studio.drafts.save(draft, advanced, unix_now).name.clone();
                    let text = aurora_i18n::tr!("shape-deform-draft-saved", name = saved);
                    self.shape_ui.deform.status = Some((text.clone(), false));
                    self.shape_ui.studio.say(text, now);
                }
            }
            FeeAnswer::WithoutAdvanced => {
                // Advanced off (its values kept), back on the Standard tab,
                // and the shape saved alone: free
                let session = &mut self.shape_ui.deform;
                session.enabled = false;
                session.advanced_tab = false;
                session.status = None;
                self.shape_ui.close_after_save = close_after;
                if self.deform_save(name.clone()) {
                    return;
                }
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

    /// The wear of a saved or reused deformer, and what follows it.
    fn deform_poll(&mut self) {
        let worn = self.world.worn_attachment_items();
        let outs = self
            .shape_ui
            .deform
            .saver
            .poll(&|item| worn.contains(item), std::time::Instant::now());
        for out in outs {
            self.deform_out(out);
        }
    }

    /// Save / Save As of the Studio. Returns true when the deformer steps
    /// take the save over (the shape is saved at their end).
    pub(super) fn deform_save(&mut self, name: Option<String>) -> bool {
        let session = &self.shape_ui.deform;
        if !session.active || !session.unlocked() {
            return false;
        }
        if session.saver.busy() {
            return true;
        }
        let worn = session.worn_ours(&self.world);
        let clean = !session.dirty();
        // nothing for the deformer to do: the regular save alone
        if clean && self.deform_current(&worn) {
            return false;
        }
        let attachments = self.world.worn_attachment_points().len();
        let attachment_limit = self.deform_attachment_limit();
        let computed = if self.shape_ui.deform.enabled {
            self.shape_ui.deform.compute(&self.world)
        } else {
            None
        };
        let session = &mut self.shape_ui.deform;
        if let Some(c) = &computed
            && let Some(error) = &c.error
        {
            session.status = Some((aurora_i18n::tr!("shape-deform-error-build", reason = error.clone()), true));
            return true;
        }
        let fingerprint = computed.as_ref().map(|c| c.fingerprint.clone()).unwrap_or_default();
        let neutral = computed.as_ref().is_none_or(|c| c.resolved.is_empty());
        // an unconfirmed earlier upload of the same deformer is reused
        if !neutral && let Some(record) = session.saver.adopt_uncertain(&self.world.inventory, &fingerprint) {
            session.store.record(record);
            session.write_store();
        }
        let exists = |item: &uuid::Uuid| self.world.inventory.items.contains_key(item);
        let plan = save::plan(&PlanInputs {
            store: &session.store,
            enabled: session.enabled,
            neutral,
            fingerprint: &fingerprint,
            worn_ours: &worn,
            exists: &exists,
            attachments,
            attachment_limit,
        });
        log::info!("advanced deformation: save plan {plan:?}");
        let job = if matches!(plan, Plan::Upload { .. }) {
            let shape_name = name.clone().unwrap_or_else(|| {
                self.shape_ui
                    .draft
                    .as_ref()
                    .and_then(|d| self.world.inventory.items.get(&d.item.id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default()
            });
            let model = computed.as_ref().and_then(|c| c.model.clone());
            let request = model.as_ref().map(|model| {
                mesh::request(
                    model,
                    self.world.inventory.root,
                    &mesh::item_name(&shape_name),
                    aurora_i18n::tr!("shape-deform-item-description"),
                )
            });
            match request {
                Some(Ok(request)) => Some(save::Job {
                    request,
                    fingerprint: fingerprint.clone(),
                    values: self.shape_ui.deform.values.clone(),
                    shape: self.shape_ui.deform.shape,
                    detach: Vec::new(),
                }),
                Some(Err(error)) => {
                    self.shape_ui.deform.status = Some((aurora_i18n::tr!("shape-deform-error-build", reason = error.to_string()), true));
                    return true;
                }
                None => None,
            }
        } else {
            None
        };
        let session = &mut self.shape_ui.deform;
        session.pending = Some((session.shape, session.values.clone(), session.enabled));
        session.save_as = Some(name);
        session.status = Some((aurora_i18n::tr!("shape-deform-saving").into(), false));
        let folder = save::existing_folder(&self.world.inventory);
        let outs = session.saver.start(plan, job, folder, std::time::Instant::now());
        for out in outs {
            self.deform_out(out);
        }
        true
    }

    /// Whether the worn deformer state already matches the saved values.
    fn deform_current(&mut self, worn: &[uuid::Uuid]) -> bool {
        let session = &mut self.shape_ui.deform;
        if !session.enabled {
            return worn.is_empty();
        }
        let Some(computed) = session.compute(&self.world) else {
            return true;
        };
        match worn {
            [] => computed.resolved.is_empty(),
            [one] => session.store.by_item(one).is_some_and(|d| d.fingerprint == computed.fingerprint),
            _ => false,
        }
    }

    fn deform_attachment_limit(&self) -> usize {
        self.world
            .login
            .as_ref()
            .map(|l| l.raw["account_level_benefits"]["attachment_limit"].as_i32())
            .filter(|n| *n > 0)
            .map_or(38, |n| n as usize)
    }

    fn deform_out(&mut self, out: Out) {
        match out {
            Out::Send(command) => self.send(command),
            Out::Wear(item) => self.apply_appearance_action(crate::world::appearance::Action::WearItem {
                item,
                replace: false,
                point: 0,
            }),
            Out::Detach(items) => {
                // only ever our own deformers
                let ours: Vec<_> = items.into_iter().filter(|i| self.shape_ui.deform.store.is_ours(i)).collect();
                if !ours.is_empty() {
                    self.apply_appearance_action(crate::world::appearance::Action::RemoveItems(ours));
                }
            }
            Out::Record(record) => {
                let session = &mut self.shape_ui.deform;
                session.status = Some((aurora_i18n::tr!("shape-deform-uploaded", cost = record.cost as i64), false));
                session.store.record(record);
                session.write_store();
            }
            Out::SaveShape => {
                let session = &mut self.shape_ui.deform;
                session.saved();
                session.status = Some((aurora_i18n::tr!("shape-deform-saved").into(), false));
                let name = session.save_as.take().flatten();
                let dirty = self.shape_ui.draft.as_ref().is_some_and(|d| d.dirty());
                if dirty || name.is_some() {
                    if let Some(command) = self.shape_ui.save(&self.world, name) {
                        if self.demo {
                            self.demo_save_wearable(command);
                        } else {
                            self.send(command);
                        }
                    }
                } else if self.shape_ui.close_after_save {
                    self.shape_ui.close(&mut self.world);
                }
            }
            Out::Failed(reason) => {
                log::warn!("advanced deformation: save stopped: {reason}");
                self.shape_ui.deform.save_as = None;
                self.shape_ui.deform.status = Some((reason, true));
                self.shape_ui.close_after_save = false;
            }
        }
    }

    /// Replies of the server for the deformer's save. True when consumed.
    pub(super) fn deform_event(&mut self, event: &NetEvent) -> bool {
        let outs = match event {
            NetEvent::InventoryEdited { request, result } => {
                let outs = self.shape_ui.deform.saver.folder_created(*request, result);
                if outs.is_some()
                    && let Ok(reply) = result
                {
                    self.world.inventory.remove(&reply.removed);
                    self.world.inventory.apply(reply.contents.clone());
                    self.world.inventory.created_folders(reply.folders.clone());
                }
                outs
            }
            NetEvent::MeshQuoted { request, result } => self.shape_ui.deform.saver.quoted(*request, result.clone()),
            NetEvent::AssetUploaded { request, result } => {
                let unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                let outs = self
                    .shape_ui
                    .deform
                    .saver
                    .uploaded(*request, result.clone(), std::time::Instant::now(), unix);
                if outs.is_some() {
                    if let Ok(receipt) = result {
                        self.world.inventory.add_items(vec![receipt.item.clone()]);
                    }
                    if !self.demo {
                        self.send(NetCommand::RequestBalance);
                    }
                }
                outs
            }
            _ => None,
        };
        let Some(outs) = outs else {
            return false;
        };
        for out in outs {
            self.deform_out(out);
        }
        true
    }

    /// The demo's server for a deformer upload: the receipt of a new item
    /// in the requested folder, and its mesh held in memory, so that wearing
    /// it shows its overrides like a downloaded one. True when handled.
    pub(super) fn deform_demo_command(&mut self, command: &NetCommand) -> bool {
        match command {
            NetCommand::UploadMesh { request, .. } if matches!(self.shape_ui.deform.saver.stage, save::Stage::Uploading { request: r } if r == *request) =>
            {
                let fails = std::env::var("AURORA_DEMO_ADVANCED_DEFORM").as_deref() == Ok("upload-fails");
                let result = if fails {
                    Err(aurora_net::inventory::upload::Error::Rejected)
                } else {
                    let asset = uuid::Uuid::new_v4();
                    let computed = self.shape_ui.deform.compute(&self.world);
                    if let Some(c) = computed
                        && let Some(model) = &c.model
                        && let Ok(bytes) = mesh::local_asset(model)
                        && let Ok(header) = aurora_assets::parse_mesh_header(&bytes)
                    {
                        let skin = c.skin.clone();
                        self.scene.meshes.insert_local(asset, std::sync::Arc::new(bytes), header, skin);
                    }
                    let folder = save::existing_folder(&self.world.inventory).0;
                    let name = mesh::item_name(&self.shape_ui.draft.as_ref().map(|d| d.item.name.clone()).unwrap_or_default());
                    Ok(aurora_net::inventory::upload::Receipt {
                        item: aurora_net::inventory::InvItem {
                            id: uuid::Uuid::new_v4(),
                            asset_id: asset,
                            parent: folder,
                            name,
                            desc: aurora_i18n::tr!("shape-deform-item-description").into(),
                            asset_type: 6,
                            inv_type: 6,
                            owner: self.world.agent_id,
                            creator: self.world.agent_id,
                            base_mask: 0x7fff_ffff,
                            owner_mask: 0x7fff_ffff,
                            next_owner_mask: aurora_net::inventory::upload::Permissions::default().next_owner,
                            ..Default::default()
                        },
                        cost: DEMO_FEE,
                    })
                };
                self.on_app_event(NetEvent::AssetUploaded { request: *request, result });
                true
            }
            NetCommand::QuoteMesh { request, .. } if matches!(self.shape_ui.deform.saver.stage, save::Stage::Quoting { request: r } if r == *request) =>
            {
                self.on_app_event(NetEvent::MeshQuoted {
                    request: *request,
                    result: Ok(aurora_net::inventory::mesh_upload::Quote {
                        token: uuid::Uuid::new_v4(),
                        cost: DEMO_FEE,
                        data: aurora_llsd::Llsd::new_map(),
                    }),
                });
                true
            }
            NetCommand::RezAttachments(items) => {
                // our deformer: a rigged mesh attachment of its asset
                let (ours, rest): (Vec<_>, Vec<_>) = items.iter().cloned().partition(|a| self.shape_ui.deform.store.is_ours(&a.item_id));
                if ours.is_empty() {
                    return false;
                }
                let objects = ours
                    .iter()
                    .filter_map(|request| {
                        let record = self.shape_ui.deform.store.by_item(&request.item_id)?;
                        let mut object = crate::demo::outfit_attachment(request);
                        let sculpt = aurora_prim::params::SculptParams {
                            texture: record.asset,
                            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
                        };
                        object.volume.sculpt = Some(sculpt);
                        object.extra.sculpt = Some(sculpt);
                        Some(object)
                    })
                    .collect();
                self.world.apply(NetEvent::ObjectUpdates {
                    handle: self.world.main_region.unwrap_or_default(),
                    objects,
                });
                if !rest.is_empty() {
                    self.send(NetCommand::RezAttachments(rest));
                }
                true
            }
            _ => false,
        }
    }
}

impl App {
    /// `AURORA_DEMO_ADVANCED_DEFORM=<mode>` with `AURORA_DEMO_SHAPE_STUDIO`: the
    /// Advanced tab of the category in a given state (docs/TESTING.md).
    fn deform_demo_step(&mut self) {
        let Ok(mode) = std::env::var("AURORA_DEMO_ADVANCED_DEFORM") else {
            return;
        };
        if let Some(result) = self.shape_ui.deform.demo_body.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.shape_ui.deform.demo_body = None;
            match result {
                Ok(asset) => {
                    self.scene
                        .meshes
                        .insert_local(deform::demo_body::ASSET, asset.data, asset.header, asset.skin);
                    log::info!("advanced deformation demo body: built");
                    if let Some(object) = deform::demo_body::object(&self.world) {
                        log::info!("advanced deformation demo body: worn");
                        self.world.apply(NetEvent::ObjectUpdates {
                            handle: self.world.main_region.unwrap_or_default(),
                            objects: vec![object],
                        });
                    }
                }
                Err(error) => log::warn!("advanced deformation demo body: {error}"),
            }
        }
        let session = &mut self.shape_ui.deform;
        let step = session.demo_step;
        if step == 0 {
            session.demo_step = 1;
            log::info!("advanced deformation demo: {mode}");
            if mode == "unlock" {
                session.unlock_prompt = true;
                return;
            }
            session.store.unlocked = true;
            session.enabled = mode != "off";
            session.advanced_tab = true;
            // a Fitted Mesh body with a Bento head for the sliders that need one
            let body: &[(&str, f32)] = match mode.as_str() {
                "mesh-body" | "classic-body" => &[],
                "fitted" => &[
                    ("body_fullness", 100.0),
                    ("belly_size", 60.0),
                    ("bust_size", 70.0),
                    ("butt_size", 60.0),
                    ("hip_padding", 40.0),
                ],
                "pregnant" => &[("belly_size", 100.0), ("belly_position", 40.0), ("bust_size", 40.0)],
                "skinny" => &[
                    ("body_fullness", -100.0),
                    ("waist_width", -60.0),
                    ("hip_padding", -50.0),
                    ("butt_size", -40.0),
                ],
                "tall" => &[("body_height", 100.0)],
                "small" => &[("body_height", -100.0)],
                "muscles" => &[
                    ("torso_muscles", 90.0),
                    ("leg_muscles", 90.0),
                    ("upper_arm_bulk", 60.0),
                    ("forearm_bulk", 40.0),
                    ("thigh_bulk", 50.0),
                    ("calf_bulk", 50.0),
                    ("body_fullness", -40.0),
                ],
                "face" => &[
                    ("face_width", 50.0),
                    ("cheek_fullness", 70.0),
                    ("eye_opening", 60.0),
                    ("brow_depth", 60.0),
                    ("nose_bridge", 70.0),
                    ("upper_lip_fullness", 80.0),
                    ("lower_lip_fullness", 80.0),
                    ("mouth_corners", 60.0),
                    ("jaw_angle", -50.0),
                ],
                // the proof of concept: shoulders, arms, legs, in one deformer
                _ => &[
                    ("shoulder_width", 70.0),
                    ("arm_length", 30.0),
                    ("leg_length", 25.0),
                    ("neck_length", 20.0),
                ],
            };
            for (id, value) in body {
                session.values.set(id, 0, *value, true);
            }
            if matches!(
                mode.as_str(),
                "mesh-body" | "classic-body" | "fitted" | "pregnant" | "skinny" | "tall" | "small" | "muscles" | "face"
            ) {
                let (tx, rx) = std::sync::mpsc::channel();
                session.demo_body = Some(rx);
                let library = self.world.avatar_lib.clone();
                // classic-body: bound to the main bones only
                let fitted = mode != "classic-body";
                self.scene.jobs.run(move || {
                    let _ = tx.send(deform::demo_body::asset(&library, fitted));
                });
            }
            match mode.as_str() {
                "asymmetric" => {
                    // the Torso category, where the arms' sides show apart
                    session.store.symmetry = false;
                    let now = self.egui_ctx.input(|i| i.time);
                    if let Some(index) = self
                        .shape_ui
                        .studio
                        .catalogue
                        .iter()
                        .position(|c| c.cat == crate::shape_editor::studio::Cat::Torso)
                    {
                        self.shape_ui.studio.pick(index, now);
                    }
                    let session = &mut self.shape_ui.deform;
                    session.values.set("arm_length", 0, 60.0, false);
                    session.values.set("arm_length", 1, -10.0, false);
                }
                "before" => session.enabled = false,
                "conflict" => self.deform_demo_foreign(),
                _ => {}
            }
            return;
        }
        // the save, a few frames later, once the preview stands
        if step < 60 {
            session.demo_step += 1;
            return;
        }
        if step == 60 && matches!(mode.as_str(), "save" | "saved" | "upload-fails" | "save-draft" | "save-without") {
            session.demo_step += 1;
            self.deform_save(None);
            return;
        }
        if self.shape_ui.deform.saver.fee().is_some() {
            self.shape_ui.deform.answer = match mode.as_str() {
                "saved" | "upload-fails" => Some(FeeAnswer::Upload),
                // the fee declined: a local draft, or the shape without it
                "save-draft" => Some(FeeAnswer::Draft),
                "save-without" => Some(FeeAnswer::WithoutAdvanced),
                _ => None,
            };
        }
    }

    /// A body deformer of someone else's on our avatar, moving the collars
    /// the other way (AURORA_DEMO_ADVANCED_DEFORM=conflict).
    fn deform_demo_foreign(&mut self) {
        let rig = self.world.avatar_lib.rig.clone();
        let mut values = deform::Values::default();
        values.set("shoulder_width", 0, -40.0, true);
        let resolved = deform::engine::resolve(
            &rig,
            &deform::engine::Base {
                local_pos: &rig.local_pos,
                scale: &rig.scale,
            },
            &values,
        );
        let Ok(model) = mesh::model(&rig, &resolved) else { return };
        let Ok(bytes) = mesh::local_asset(&model) else { return };
        let Ok(header) = aurora_assets::parse_mesh_header(&bytes) else {
            return;
        };
        let skin = mesh::read_skin(&bytes).ok().map(std::sync::Arc::new);
        let asset = uuid::Uuid::from_u128(0xF0E1_6000_0000_0000_0000_0000_0000_0001);
        self.scene.meshes.insert_local(asset, std::sync::Arc::new(bytes), header, skin);
        let request = aurora_net::AttachRequest {
            item_id: uuid::Uuid::from_u128(0xF0E1_6000_0000_0000_0000_0000_0000_0002),
            owner_id: self.world.agent_id,
            point: 2,
            add: true,
            flags: 0,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            name: "Store body deformer".into(),
            desc: String::new(),
        };
        let mut object = crate::demo::outfit_attachment(&request);
        let sculpt = aurora_prim::params::SculptParams {
            texture: asset,
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        };
        object.volume.sculpt = Some(sculpt);
        object.extra.sculpt = Some(sculpt);
        self.world.apply(NetEvent::ObjectUpdates {
            handle: self.world.main_region.unwrap_or_default(),
            objects: vec![object],
        });
    }
}

/// The demo's fee for a deformer (the grid's is asked from the server).
const DEMO_FEE: i32 = 10;
