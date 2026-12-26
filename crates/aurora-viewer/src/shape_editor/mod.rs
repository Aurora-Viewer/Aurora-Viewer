// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llinventory/llinventory.cpp, llinventory/llpermissions.cpp,
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llpaneleditwearable.cpp, newview/llpaneleditwearable.h,
//   newview/llwearablelist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/panel_edit_wearable.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Editing the worn shape without replacing authoritative server state.
//! LLPanelEditWearable / LLAgentWearables (Firestorm, originally LGPL 2.1).

pub mod camera;
pub mod catalog;
pub mod demo;
pub(crate) mod material;
mod preview;
#[cfg(test)]
pub(crate) mod tests;
pub mod xml_export;
pub mod xml_import;
use crate::{
    scene::{Scene, jobs::Jobs},
    world::World,
};
use aurora_assets::wearable::Wearable;
use aurora_net::{NetCommand, inventory::InvItem};
use aurora_render::preview::Model;
use rayon::prelude::*;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

pub struct Draft {
    pub item: InvItem,
    pub original: Wearable,
    pub edited: Wearable,
    pub pending: Option<Uuid>,
}
impl Draft {
    pub fn dirty(&self) -> bool {
        self.original.params != self.edited.params || self.original.textures != self.edited.textures
    }
    pub fn can_modify(&self, world: &World) -> bool {
        world
            .inventory
            .items
            .get(&self.item.id)
            .is_some_and(|i| crate::world::inventory::actions::agent_mask(i, world.agent_id) & 0x4000 != 0)
    }
    /// Export XML: `actions::appearance_xml_export_allowed`.
    pub fn can_export_xml(&self, world: &World) -> bool {
        world
            .inventory
            .items
            .get(&self.item.id)
            .is_some_and(|i| crate::world::inventory::actions::appearance_xml_export_allowed(i, world.agent_id))
    }
    pub fn can_copy(&self, world: &World) -> bool {
        world
            .inventory
            .items
            .get(&self.item.id)
            .is_some_and(|i| crate::world::inventory::actions::agent_mask(i, world.agent_id) & 0x8000 != 0)
    }
    pub fn value(&self, param: &catalog::Param) -> f32 {
        self.edited
            .params
            .get(&param.id)
            .copied()
            .unwrap_or(param.default)
            .clamp(param.min, param.max)
    }
    pub fn set(&mut self, param: &catalog::Param, value: f32) {
        if value.is_finite() {
            self.edited.params.insert(param.id, value.clamp(param.min, param.max));
        }
    }
}
/// The bytes an inventory item's name keeps: DB_INV_ITEM_NAME_STR_LEN
/// (LLInventoryObject::correctInventoryName), the `max_length_bytes` of the
/// editor's name (panel_edit_wearable.xml's `description`).
pub const NAME_BYTES: usize = 63;

/// Whether the editor's name may rename the edited item. Firestorm's editor
/// asks for the modify right (LLPermissions::allowModifyBy, read here by
/// `Draft::can_modify`); Aurora also asks for the inventory's own Rename
/// rule (`actions::renameable`, after LLItemBridge::isItemRenameable,
/// indra/newview/llinventorybridge.cpp), so the editor is no side route
/// around it. Stricter than Firestorm: a Library item, or one still in
/// Received Items, keeps its name whatever its rights.
pub fn can_rename(world: &World, draft: &Draft) -> bool {
    draft.can_modify(world) && crate::world::inventory::actions::renameable(&world.inventory, draft.item.id)
}

/// The item's name now: the inventory's, which a rename there changes
/// while the editor is open; the loaded item's when it is gone.
pub fn current_name<'a>(world: &'a World, draft: &'a Draft) -> &'a str {
    world
        .inventory
        .items
        .get(&draft.item.id)
        .map_or(&draft.item.name, |item| &item.name)
}

/// The name Save gives the item, from the name typed in the editor.
/// LLAgentWearables::saveWearable renames when the new name is not empty
/// and not the current one (`name_changed`), and the item update corrects
/// it (LLInventoryObject::correctInventoryName, indra/llinventory/
/// llinventory.cpp): trimmed, within [`NAME_BYTES`] bytes. `Ok(None)` keeps
/// the name. A character the inventory's Rename refuses (Aurora's rule for
/// inventory names, `Policy::PrintableNoPipe`, where Firestorm's field takes
/// any ASCII and turns `|` into a space) is refused; one the name already
/// had may stay.
pub fn new_name(current: &str, typed: &str) -> Result<Option<String>, String> {
    crate::text_validation::require_edit(crate::text_validation::Policy::PrintableNoPipe, current, typed)?;
    if typed.trim().is_empty() {
        return Ok(None);
    }
    let mut name = crate::world::inventory::actions::clean_name(typed)?;
    name.truncate(name.floor_char_boundary(NAME_BYTES));
    let name = name.trim_end();
    Ok((name != current).then(|| name.to_owned()))
}

/// Changes Save would keep (LLPanelEditWearable::isDirty): the draft's
/// values, or a typed name (`typed`) that would rename the item. The shape
/// and layer editors have the name to edit; the physics editor keeps
/// `Draft::dirty`.
pub fn unsaved(world: &World, draft: &Draft, typed: Option<&str>) -> bool {
    draft.dirty() || typed.is_some_and(|typed| !matches!(new_name(current_name(world, draft), typed), Ok(None)))
}

type Hint = (i32, bool, Arc<Model>);

pub struct State {
    pub open: bool,
    pub group: usize,
    pub camera_pending: bool,
    pub(crate) category_wheel: f32,
    pub(crate) category_wheel_frame: Option<u64>,
    pub filter: String,
    pub hints: bool,
    pub feet: bool,
    pub draft: Option<Draft>,
    pub loading: Option<(Uuid, Uuid)>,
    pub message: String,
    /// The name typed in the title (LLPanelEditWearable's `description`
    /// editor); `None` shows the shape's own name.
    pub name: Option<String>,
    /// The title's field, while it is open.
    pub name_edit: crate::ui::widgets::TitleEdit,
    pub copy_name: Option<String>,
    pub close_confirmation: bool,
    pub close_after_save: bool,
    /// The save asked for by a close is done and closed the window: the
    /// window's code, which did not close it itself, sees it once.
    pub closed_by_save: bool,
    pub models: HashMap<(i32, bool), Arc<Model>>,
    /// Live avatar edits continue during dragging; comparison images wait
    /// until the control is released and edits have settled.
    pub editing: bool,
    edited_at: Option<Instant>,
    hint_keys: HashMap<i32, u64>,
    worker_generation: Arc<AtomicU64>,
    pub(crate) demo_mesh: Option<mpsc::Receiver<Result<demo::MeshAsset, String>>>,
    pub(crate) demo_drag: Option<Instant>,
    snapshot: Option<Arc<preview::Snapshot>>,
    snapshot_key: u64,
    snapshot_ready_key: Option<u64>,
    snapshot_pending: Option<u64>,
    snapshot_tx: mpsc::Sender<(u64, preview::Snapshot)>,
    snapshot_rx: mpsc::Receiver<(u64, preview::Snapshot)>,
    checked: Instant,
    /// The parts of the last snapshot asked for, and how many times each
    /// made it be built again since `rebuilds_since` (logged).
    snapshot_parts: Option<[u64; 3]>,
    rebuilds: [u32; 3],
    rebuilds_since: Instant,
    /// The left-out parts of the last capture, and how often they moved.
    ignored_parts: Option<[u64; 2]>,
    ignored: [u32; 2],
    generation: u64,
    model_pending: Option<(u64, u64)>,
    model_tx: mpsc::Sender<(u64, u64, Vec<Hint>)>,
    model_rx: mpsc::Receiver<(u64, u64, Vec<Hint>)>,
    model_requested: Instant,
    /// Import of an appearance XML into the draft.
    pub xml: xml_import::Import,
    /// Export of the draft to an appearance XML.
    pub xml_export: xml_export::Export,
}
impl Default for State {
    fn default() -> Self {
        let (snapshot_tx, snapshot_rx) = mpsc::channel();
        let (model_tx, model_rx) = mpsc::channel();
        Self {
            open: false,
            group: 0,
            camera_pending: false,
            category_wheel: 0.0,
            category_wheel_frame: None,
            filter: String::new(),
            hints: true,
            feet: false,
            draft: None,
            loading: None,
            message: String::new(),
            name: None,
            name_edit: crate::ui::widgets::TitleEdit::default(),
            copy_name: None,
            close_confirmation: false,
            close_after_save: false,
            closed_by_save: false,
            models: HashMap::new(),
            editing: false,
            edited_at: None,
            hint_keys: HashMap::new(),
            worker_generation: Arc::new(AtomicU64::new(1)),
            demo_mesh: None,
            demo_drag: None,
            snapshot: None,
            snapshot_key: 0,
            snapshot_ready_key: None,
            snapshot_pending: None,
            snapshot_tx,
            snapshot_rx,
            checked: Instant::now() - Duration::from_secs(1),
            snapshot_parts: None,
            rebuilds: [0; 3],
            rebuilds_since: Instant::now(),
            ignored_parts: None,
            ignored: [0; 2],
            generation: 1,
            model_pending: None,
            model_tx,
            model_rx,
            model_requested: Instant::now() - Duration::from_secs(1),
            xml: xml_import::Import::default(),
            xml_export: xml_export::Export::default(),
        }
    }
}

pub fn worn_shape(world: &World) -> Option<Uuid> {
    crate::world::appearance::cof(&world.inventory)
        .into_iter()
        .flat_map(|cof| crate::world::appearance::folder_links(&world.inventory, cof))
        .filter(|l| !l.folder)
        .map(|l| l.target)
        .find(|id| {
            world
                .inventory
                .items
                .get(id)
                .is_some_and(|it| it.asset_type == 13 && it.flags & 0xff == 0)
        })
}

impl State {
    /// The rename Save would send: the name typed in the title, through
    /// [`new_name`]; `Ok(None)` when it is the shape's name (or nothing).
    pub fn renamed(&self, world: &World) -> Result<Option<String>, String> {
        match (&self.draft, &self.name) {
            (Some(draft), Some(typed)) => new_name(current_name(world, draft), typed),
            _ => Ok(None),
        }
    }

    /// [`unsaved`] for this editor's draft and typed name.
    pub fn unsaved(&self, world: &World) -> bool {
        self.draft.as_ref().is_some_and(|draft| unsaved(world, draft, self.name.as_deref()))
    }

    pub fn open_item(&mut self, world: &mut World, item: Uuid) -> Option<NetCommand> {
        if self.draft.as_ref().is_some_and(|d| d.pending.is_some()) || self.unsaved(world) {
            self.open = true;
            return None;
        }
        self.open = true;
        self.message.clear();
        self.camera_pending = true;
        self.draft = None;
        self.models.clear();
        self.hint_keys.clear();
        self.snapshot = None;
        self.snapshot_ready_key = None;
        self.snapshot_parts = None;
        self.group = 0;
        self.filter.clear();
        self.name = None;
        self.name_edit.end();
        self.copy_name = None;
        self.close_confirmation = false;
        world.preview_shape(None);
        let Some(it) = world
            .inventory
            .items
            .get(&item)
            .filter(|it| Some(it.id) == worn_shape(world))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("shape-no-shape").into();
            return None;
        };
        self.loading = Some((it.id, it.asset_id));
        Some(NetCommand::PreviewInventoryItem(it))
    }

    pub fn loaded(&mut self, world: &mut World, item: Uuid, asset: Uuid, result: &Result<Vec<u8>, String>) -> bool {
        if self.loading != Some((item, asset)) {
            return false;
        }
        self.loading = None;
        let Some(info) = world
            .inventory
            .items
            .get(&item)
            .filter(|i| i.asset_id == asset && Some(item) == worn_shape(world))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("shape-changed").into();
            return true;
        };
        match result
            .as_ref()
            .map_err(|e| e.clone())
            .and_then(|bytes| Wearable::parse(bytes).map_err(|_| aurora_i18n::tr!("shape-error").into()))
        {
            Ok(mut original) if original.kind == 0 => {
                for param in catalog::PARAMS {
                    original.params.entry(param.id).or_insert(param.default);
                }
                original.params.entry(80).or_insert(0.0);
                self.draft = Some(Draft {
                    item: info,
                    edited: original.clone(),
                    original,
                    pending: None,
                });
                self.changed(world);
            }
            Ok(_) => self.message = aurora_i18n::tr!("shape-error").into(),
            Err(reason) => self.message = reason,
        }
        true
    }

    pub fn changed(&mut self, world: &mut World) {
        self.generation = self.generation.wrapping_add(1);
        self.worker_generation.store(self.generation, Ordering::Relaxed);
        self.edited_at = Some(Instant::now());
        if let Some(draft) = &self.draft {
            let values = world
                .avatar_lib
                .shape_params
                .edit_values(world.server_visual_params(), &draft.edited.params);
            world.preview_shape(Some(values));
        }
    }

    pub fn close(&mut self, world: &mut World) {
        self.generation = self.generation.wrapping_add(1);
        self.worker_generation.store(self.generation, Ordering::Relaxed);
        self.open = false;
        self.loading = None;
        self.draft = None;
        self.models.clear();
        self.hint_keys.clear();
        self.snapshot = None;
        self.snapshot_ready_key = None;
        self.snapshot_parts = None;
        self.close_confirmation = false;
        self.name = None;
        self.name_edit.end();
        self.copy_name = None;
        self.close_after_save = false;
        world.preview_shape(None);
    }

    pub fn save(&mut self, world: &World, copy_name: Option<String>) -> Option<NetCommand> {
        // Save renames the shape in place (LLPanelEditWearable::saveChanges
        // passes its name to saveWearable); Save As copies it under the name
        // asked for and leaves the original's (saveWearableAs).
        let rename = if copy_name.is_some() { Ok(None) } else { self.renamed(world) };
        let unsaved = self.unsaved(world);
        let draft = self.draft.as_mut()?;
        if draft.pending.is_some() {
            return None;
        }
        let valid = if copy_name.is_some() {
            draft.can_copy(world) && (draft.can_modify(world) || !unsaved)
        } else {
            draft.can_modify(world)
        };
        let current = world.inventory.items.get(&draft.item.id)?;
        if !valid || current.asset_id != draft.item.asset_id || Some(current.id) != worn_shape(world) {
            self.message = aurora_i18n::tr!("shape-save-denied").into();
            return None;
        }
        let rename = match rename {
            Ok(Some(_)) if !can_rename(world, draft) => {
                self.message = aurora_i18n::tr!("shape-save-denied").into();
                return None;
            }
            Ok(rename) => rename,
            Err(reason) => {
                self.message = reason;
                return None;
            }
        };
        // The asset takes the name the item has before this save, not the typed
        // one: saveWearable copies the worn wearable without a new name
        // (LLWearableList::createCopy, indra/newview/llwearablelist.cpp) and
        // gives the typed name to the item only. The next save follows it.
        let name = copy_name.as_deref().unwrap_or(&current.name);
        let data = match draft.edited.encode(name) {
            Ok(data) => data,
            Err(_) => {
                self.message = aurora_i18n::tr!("shape-error").into();
                return None;
            }
        };
        let request = Uuid::new_v4();
        draft.pending = Some(request);
        self.message.clear();
        Some(NetCommand::SaveWearable {
            request,
            item: Box::new(current.clone()),
            data,
            copy_name,
            rename,
        })
    }

    pub fn saved(&mut self, world: &mut World, request: Uuid, result: Result<InvItem, String>) -> Option<Uuid> {
        let draft = self.draft.as_mut().filter(|d| d.pending == Some(request))?;
        draft.pending = None;
        match result {
            Ok(item) => {
                let copied = item.id != draft.item.id;
                let id = item.id;
                draft.item = item.clone();
                draft.original = draft.edited.clone();
                world.inventory.add_items(vec![item]);
                self.message = aurora_i18n::tr!("shape-saved").into();
                // the title shows the name the grid read back
                self.name = None;
                self.name_edit.end();
                self.copy_name = None;
                self.closed_by_save = self.close_after_save;
                // A copied shape is worn through the regular confirmed COF path.
                if copied {
                    self.close(world);
                    return Some(id);
                }
                if self.close_after_save {
                    self.close(world);
                }
            }
            Err(reason) => {
                self.message = reason;
                self.close_after_save = false;
            }
        }
        None
    }

    pub fn update(&mut self, world: &mut World, scene: &Scene, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        if let Some(draft) = &self.draft
            && draft.pending.is_none()
            && (Some(draft.item.id) != worn_shape(world)
                || world
                    .inventory
                    .items
                    .get(&draft.item.id)
                    .is_none_or(|i| i.asset_id != draft.item.asset_id))
        {
            self.close(world);
            self.message = aurora_i18n::tr!("shape-changed").into();
            self.open = true;
            return;
        }
        while let Ok((key, snapshot)) = self.snapshot_rx.try_recv() {
            self.snapshot_pending = None;
            if key == self.snapshot_key {
                let old = self.snapshot.replace(Arc::new(snapshot));
                scene.jobs.discard(old);
                self.snapshot_ready_key = Some(key);
            } else {
                scene.jobs.discard(snapshot);
            }
        }
        while let Ok((generation, key, models)) = self.model_rx.try_recv() {
            self.model_pending = None;
            if generation == self.generation && Some(key) == self.snapshot_ready_key {
                if let Some(draft) = &self.draft {
                    for (id, _, _) in &models {
                        self.hint_keys
                            .insert(*id, hint_key(key, world.server_visual_params(), &draft.edited.params, *id));
                    }
                }
                let old: Vec<_> = models
                    .into_iter()
                    .filter_map(|(id, max, model)| self.models.insert((id, max), model))
                    .collect();
                scene.jobs.discard(old);
            } else {
                scene.jobs.discard(models);
            }
        }
        if self.hints && self.draft.is_some() && self.checked.elapsed() > Duration::from_millis(300) {
            self.checked = Instant::now();
            let input = preview::Input::capture(world, scene);
            self.snapshot_key = input.key;
            if let Some(parts) = self.ignored_parts {
                for (count, (a, b)) in self.ignored.iter_mut().zip(parts.iter().zip(&input.ignored)) {
                    *count += (a != b) as u32;
                }
            }
            self.ignored_parts = Some(input.ignored);
            if self.snapshot_ready_key != Some(input.key) && self.snapshot_pending.is_none() {
                if let Some(parts) = self.snapshot_parts {
                    for (count, changed) in self.rebuilds.iter_mut().zip(parts.iter().zip(&input.parts).map(|(a, b)| a != b)) {
                        *count += changed as u32;
                    }
                }
                self.snapshot_parts = Some(input.parts);
                let key = input.key;
                self.snapshot_pending = Some(key);
                let tx = self.snapshot_tx.clone();
                let ctx = ctx.clone();
                let previous = self.snapshot.clone();
                scene.jobs.run(move || {
                    let _ = tx.send((key, input.prepare(previous)));
                    ctx.request_repaint();
                });
            }
        }
        if self.rebuilds_since.elapsed() >= Duration::from_secs(10) {
            let [bakes, meshes, textures] = std::mem::take(&mut self.rebuilds);
            let [moves, looks] = std::mem::take(&mut self.ignored);
            if bakes + meshes + textures + moves + looks > 0 {
                log::info!(
                    "shape hints: built again for bakes {bakes}, worn meshes {meshes}, textures {textures} times in 10 s; left alone: rigid meshes moved {moves}, face tints changed {looks} times"
                );
            }
            self.rebuilds_since = Instant::now();
        }
    }

    pub fn request_hints(&mut self, world: &World, jobs: &Jobs, ctx: &egui::Context, visible: &[i32]) {
        let (Some(snapshot), Some(draft), Some(key)) = (&self.snapshot, &self.draft, self.snapshot_ready_key) else {
            return;
        };
        if !self.hints
            || self.editing
            || self.edited_at.is_some_and(|time| time.elapsed() < Duration::from_millis(180))
            || self.model_pending.is_some()
            || self.model_requested.elapsed() < Duration::from_millis(80)
        {
            return;
        }
        // A slider's own value is replaced by min/max in its hints: moving
        // that slider cannot change its comparison images.
        let visible: Vec<_> = visible
            .iter()
            .copied()
            .filter(|id| {
                self.hint_keys.get(id) != Some(&hint_key(key, world.server_visual_params(), &draft.edited.params, *id))
                    || !self.models.contains_key(&(*id, false))
                    || !self.models.contains_key(&(*id, true))
            })
            .collect();
        if visible.is_empty() {
            return;
        }
        let snapshot = snapshot.clone();
        let lib = world.avatar_lib.clone();
        let values = world.server_visual_params().to_vec();
        let params = draft.edited.params.clone();
        let generation = self.generation;
        let worker_generation = self.worker_generation.clone();
        self.model_pending = Some((generation, key));
        self.model_requested = Instant::now();
        if let Some(start) = self.demo_drag {
            log::info!(
                "shape hints: dispatch {} comparison images; demo_elapsed={:.2}s",
                visible.len() * 2,
                start.elapsed().as_secs_f32()
            );
        }
        let tx = self.model_tx.clone();
        let ctx = ctx.clone();
        jobs.run(move || {
            let models = visible
                .into_iter()
                .filter_map(|id| catalog::PARAMS.iter().find(|p| p.id == id))
                .flat_map(|param| [(param, false), (param, true)])
                .collect::<Vec<_>>()
                .into_par_iter()
                .filter_map(|(param, max)| {
                    if worker_generation.load(Ordering::Relaxed) != generation {
                        return None;
                    }
                    let mut changed = params.clone();
                    changed.insert(param.id, if max { param.max } else { param.min });
                    Some((param.id, max, snapshot.model(&lib, &values, &changed, param.group, param.elevation)))
                })
                .collect();
            let _ = tx.send((generation, key, models));
            ctx.request_repaint();
        });
    }
}

fn hint_key(snapshot: u64, values: &[u8], params: &std::collections::BTreeMap<i32, f32>, excluded: i32) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    snapshot.hash(&mut hasher);
    values.hash(&mut hasher);
    for (id, value) in params.iter().filter(|(id, _)| **id != excluded) {
        id.hash(&mut hasher);
        value.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}
