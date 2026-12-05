//! The Studio's Advanced Deformation while it is open: the edited values
//! against those of the last save, the On / Off and symmetry, the Standard
//! / Advanced tab, the local preview and the save in progress.
//!
//! The preview is computed only when the values or the shape change: the
//! overrides, the deformer mesh, its asset and the skin read back from it
//! (`mesh::validate`). Closing without saving puts everything back.

use super::{
    PREVIEW_MESH, Preview, Values, catalog, engine,
    engine::{Base, Resolved},
    mesh,
    save::{self, Saver},
    store::Store,
};
use crate::world::World;
use aurora_assets::{SkinInfo, import_mesh::Model};
use std::{
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::Arc,
};
use uuid::Uuid;

/// The deformer of the current values, as computed for the preview.
pub struct Computed {
    pub resolved: Resolved,
    pub fingerprint: String,
    pub model: Option<Model>,
    pub skin: Option<Arc<SkinInfo>>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Session {
    pub agent: Uuid,
    pub path: Option<PathBuf>,
    pub store: Store,
    /// The shape item the values belong to.
    pub shape: Uuid,
    pub values: Values,
    pub opened: Values,
    pub enabled: bool,
    pub opened_enabled: bool,
    pub active: bool,
    /// The Advanced tab of the current category is shown.
    pub advanced_tab: bool,
    /// The unlock dialog is open, and was drawn once already.
    pub unlock_prompt: bool,
    pub unlock_shown: bool,
    /// The notice was answered since the Studio opened: it comes back on
    /// the next opening, unless "Don't show this message again" is ticked.
    pub notice_seen: bool,
    /// That box, in the dialog.
    pub notice_hide: bool,
    pub saver: Saver,
    /// Joints another worn attachment overrides too.
    pub conflicts: Vec<usize>,
    /// The sliders the worn mesh body does not follow (greyed out, still
    /// editable: the values serve another body).
    pub ignored: Vec<&'static str>,
    pub conflicts_checked: Option<std::time::Instant>,
    /// Joints other worn meshes override (a mesh body's own rigging), by
    /// rig index: the deformer moves a stand-in instead where it can
    /// (`engine::offsets_avoiding`).
    pub taken: Vec<usize>,
    /// The last save's outcome, shown under the sliders.
    pub status: Option<(String, bool)>,
    /// The user's answer to the fee (the dialog), for the app.
    pub answer: Option<FeeAnswer>,
    /// What the save in progress saves: shape item, values, On / Off.
    pub pending: Option<(Uuid, Values, bool)>,
    /// A Save As name waiting for the deformer steps.
    pub save_as: Option<Option<String>>,
    /// Undo / redo of the Advanced values, one step per drag or edit, each
    /// with its place in the Studio's shared order (`studio::next_step`).
    undo: Vec<Step>,
    redo: Vec<Step>,
    edit_base: Option<Values>,
    /// Frames into `AURORA_DEMO_ADVANCED_DEFORM` (app/deform.rs).
    pub demo_step: u32,
    /// The demo's Fitted Mesh body with a Bento head, being built.
    pub demo_body: Option<std::sync::mpsc::Receiver<Result<crate::shape_editor::demo::MeshAsset, String>>>,
    computed_key: u64,
    pub computed: Option<Arc<Computed>>,
}

/// One undo or redo step of the Advanced values. `enabled` is kept only
/// by the steps that also set the On / Off (Revert, a draft loaded): the
/// switch alone is a view, not an edit.
struct Step {
    step: u64,
    values: Values,
    enabled: Option<bool>,
}

/// What a Save asks of the deformer (`Session::begin_save`).
#[derive(Debug)]
pub enum Begin {
    /// Nothing for it to do: the shape's own save.
    Regular,
    /// The deformer steps take the save over, with these outputs first.
    Handled(Vec<save::Out>),
}

/// The answers of the fee dialog. Aurora's own, at the author's request
/// (2026-12-04): someone who tried Advanced and does not want to pay now
/// keeps the work as a local draft, or saves the shape without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeeAnswer {
    /// Upload the deformer (the fee), then save the shape.
    Upload,
    /// Nothing uploaded, nothing saved; the editor stays as it is.
    Cancel,
    /// Nothing uploaded, nothing saved on the grid: the shape and the
    /// Advanced values go to a local draft, to buy later.
    Draft,
    /// Advanced Deformation turned off (its values kept) and the shape
    /// saved alone, free; the editor goes back to the Standard tab.
    WithoutAdvanced,
}

fn hash_values(values: &Values, state: &mut impl Hasher) {
    for slider in catalog::SLIDERS {
        if let Some([a, b]) = values.get(slider.id) {
            slider.id.hash(state);
            a.to_bits().hash(state);
            b.to_bits().hash(state);
        }
    }
}

impl Session {
    /// The record of `agent`, read once per account.
    pub fn ensure_store(&mut self, agent: Uuid, path: Option<PathBuf>) {
        if self.agent == agent && self.path == path {
            return;
        }
        self.agent = agent;
        self.store = path.as_deref().map(Store::load).unwrap_or_default();
        self.path = path;
    }

    pub fn write_store(&self) {
        if let Some(path) = &self.path {
            self.store.save(path);
        }
    }

    /// The Studio opened on `shape`: the values of its last save, else those
    /// recovered from the Aurora deformer worn now.
    pub fn open(&mut self, shape: Uuid, recovered: impl FnOnce() -> Option<Values>) {
        self.shape = shape;
        self.values = match self.store.values.get(&shape) {
            Some(values) => values.clone(),
            None => recovered().unwrap_or_default(),
        };
        self.opened = self.values.clone();
        self.enabled = self.store.enabled;
        self.opened_enabled = self.enabled;
        self.active = true;
        self.advanced_tab = false;
        self.unlock_prompt = false;
        self.notice_seen = false;
        self.status = None;
        self.computed_key = 0;
        self.computed = None;
        self.undo.clear();
        self.redo.clear();
        self.edit_base = None;
    }

    /// What a local draft keeps of Advanced Deformation: its values and its
    /// On / Off, once it is unlocked and some slider is set.
    pub fn draft_part(&self) -> Option<crate::shape_editor::drafts::AdvancedDraft> {
        (self.unlocked() && !self.values.is_neutral()).then(|| crate::shape_editor::drafts::AdvancedDraft {
            values: self.values.clone(),
            enabled: self.enabled,
        })
    }

    /// A local draft loaded, as the step `step` the shape's part of the
    /// draft shares (one undo takes both back): its Advanced values and
    /// On / Off; a draft without any sets the values back to neutral, as
    /// it was saved. True when anything changed.
    pub fn load_draft(&mut self, step: u64, part: Option<&crate::shape_editor::drafts::AdvancedDraft>) -> bool {
        match part {
            Some(part) => self.set_step(step, part.values.clone(), part.enabled),
            None => self.set_step(step, Values::default(), self.enabled),
        }
    }

    /// Revert: the values and the On / Off of the last save, as the step
    /// `step` the shape's revert shares.
    pub fn revert(&mut self, step: u64) -> bool {
        self.set_step(step, self.opened.clone(), self.opened_enabled)
    }

    /// The values and the On / Off set as one undo step numbered `step`.
    fn set_step(&mut self, step: u64, values: Values, enabled: bool) -> bool {
        self.end_edit();
        if values == self.values && enabled == self.enabled {
            return false;
        }
        let values = std::mem::replace(&mut self.values, values);
        let enabled = std::mem::replace(&mut self.enabled, enabled);
        self.undo.push(Step {
            step,
            values,
            enabled: Some(enabled),
        });
        self.redo.clear();
        true
    }

    /// A change of the values began from `before` (one undo step per edit).
    pub fn begin_edit(&mut self, before: &Values) {
        if self.edit_base.is_none() {
            self.edit_base = Some(before.clone());
        }
    }

    /// The edit ended (pointer released, field left): it becomes a step.
    pub fn end_edit(&mut self) {
        if let Some(before) = self.edit_base.take()
            && before != self.values
        {
            self.undo.push(Step {
                step: crate::shape_editor::studio::next_step(),
                values: before,
                enabled: None,
            });
            self.redo.clear();
        }
    }

    /// The place of the newest step undo would take back (an edit still
    /// open is the newest of all).
    pub fn undo_top(&self) -> Option<u64> {
        if self.edit_base.as_ref().is_some_and(|b| *b != self.values) {
            return Some(u64::MAX);
        }
        self.undo.last().map(|s| s.step)
    }

    /// The place of the step redo would bring back.
    pub fn redo_top(&self) -> Option<u64> {
        self.redo.last().map(|s| s.step)
    }

    /// Drops the redo steps older than `newest`: a step made since in the
    /// shape's history.
    pub fn prune_redo(&mut self, newest: u64) {
        self.redo.retain(|s| s.step > newest);
    }

    pub fn undo(&mut self) -> bool {
        self.end_edit();
        let Some(step) = self.undo.pop() else {
            return false;
        };
        let back = self.swap(step);
        self.redo.push(back);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end_edit();
        let Some(step) = self.redo.pop() else {
            return false;
        };
        let back = self.swap(step);
        self.undo.push(back);
        true
    }

    /// Puts a step's values (and On / Off) in place; returns the step that
    /// takes them back.
    fn swap(&mut self, step: Step) -> Step {
        Step {
            step: step.step,
            values: std::mem::replace(&mut self.values, step.values),
            enabled: step.enabled.map(|e| std::mem::replace(&mut self.enabled, e)),
        }
    }

    /// Whether the Advanced tab asks first: the first time (the unlock),
    /// then once per opening of the Studio until "Don't show this message
    /// again" is ticked.
    pub fn asks_first(&self) -> bool {
        !self.store.unlocked || (!self.store.hide_notice && !self.notice_seen)
    }

    /// Closing without saving: the values of the last save come back.
    pub fn close(&mut self) {
        self.values = self.opened.clone();
        self.enabled = self.opened_enabled;
        self.active = false;
        self.unlock_prompt = false;
        self.computed = None;
        self.computed_key = 0;
    }

    pub fn dirty(&self) -> bool {
        self.values != self.opened || self.enabled != self.opened_enabled
    }

    pub fn unlocked(&self) -> bool {
        self.store.unlocked
    }

    /// The user accepted the unlock dialog: Advanced Deformation is on.
    pub fn unlock(&mut self) {
        // the first time it turns on; later the notice leaves On / Off be
        if !self.store.unlocked {
            self.enabled = true;
        }
        self.store.unlocked = true;
        self.store.hide_notice = self.notice_hide;
        self.notice_seen = true;
        self.unlock_prompt = false;
        self.advanced_tab = true;
        self.write_store();
    }

    pub fn symmetry(&self) -> bool {
        self.store.symmetry
    }

    pub fn set_symmetry(&mut self, on: bool) {
        self.store.symmetry = on;
        if on {
            // a pair edited apart joins on its left value
            for slider in catalog::SLIDERS.iter().filter(|s| s.sided) {
                if self.values.asymmetric(slider.id) {
                    let left = self.values.value(slider.id, 0);
                    self.values.set(slider.id, 0, left, true);
                }
            }
        }
        self.write_store();
    }

    /// The deformer of the current values on the current shape, computed
    /// again only when either changed.
    pub fn compute(&mut self, world: &World) -> Option<Arc<Computed>> {
        let params = world.visual_params(&world.agent_id).unwrap_or(&[]);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        params.hash(&mut hasher);
        hash_values(&self.values, &mut hasher);
        self.taken.hash(&mut hasher);
        let key = hasher.finish() | 1;
        if key == self.computed_key {
            return self.computed.clone();
        }
        self.computed_key = key;
        let lib = &world.avatar_lib;
        let rig = &lib.rig;
        let shape = lib.shape_params.shape(params, rig);
        let base = Base {
            local_pos: &shape.local_pos,
            scale: &shape.scale,
        };
        let resolved = engine::resolve_avoiding(rig, &base, &self.values, &self.taken);
        let fingerprint = engine::fingerprint(rig, &resolved);
        let mut computed = Computed {
            resolved,
            fingerprint,
            model: None,
            skin: None,
            error: None,
        };
        if !computed.resolved.is_empty() {
            match mesh::model(rig, &computed.resolved)
                .and_then(|model| mesh::local_asset(&model).map(|asset| (model, asset)))
                .and_then(|(model, asset)| mesh::validate(rig, &computed.resolved, &asset).map(|skin| (model, skin)))
            {
                Ok((model, skin)) => {
                    computed.model = Some(model);
                    computed.skin = Some(skin);
                }
                Err(error) => {
                    log::warn!("advanced deformation: deformer not built: {error}");
                    computed.error = Some(error.to_string());
                }
            }
        }
        self.computed = Some(Arc::new(computed));
        self.computed.clone()
    }

    /// What the scene shows: our worn deformers (their mesh assets) give way
    /// to the edited one, or to none (Before, preview off, Off).
    pub fn preview(&mut self, world: &World, worn_meshes: &[Uuid], comparing: bool) -> Option<Arc<Preview>> {
        if !self.active {
            return None;
        }
        // Before: the appearance as it was, worn deformer included
        if comparing {
            return None;
        }
        let show = self.enabled;
        let skin = if show {
            self.compute(world).and_then(|c| c.skin.clone())
        } else {
            None
        };
        if skin.is_none() && worn_meshes.is_empty() {
            return None;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.computed_key.hash(&mut hasher);
        show.hash(&mut hasher);
        worn_meshes.hash(&mut hasher);
        Some(Arc::new(Preview {
            skin,
            mesh: worn_meshes.first().copied().unwrap_or(PREVIEW_MESH),
            hide: worn_meshes.to_vec(),
            key: hasher.finish(),
        }))
    }

    /// After a finished save: the saved values are the new reference (also
    /// when the Studio was closed while the deformer was being worn).
    pub fn saved(&mut self) {
        let Some((shape, values, enabled)) = self.pending.take() else {
            return;
        };
        self.store.values.insert(shape, values.clone());
        self.store.enabled = enabled;
        if self.active && self.shape == shape {
            self.opened = values;
            self.opened_enabled = enabled;
        }
        self.write_store();
    }

    /// The fee dialog's answer, the shape's rights asked again first: they
    /// may have changed while it was shown (the shape taken off or swapped,
    /// its rights changed). A refused Upload becomes Cancel: the fee offer
    /// is released and nothing is uploaded. Returns the answer kept and what
    /// the saver sends.
    pub fn answer_fee(&mut self, world: &World, edited: Option<Uuid>, mut answer: FeeAnswer) -> (FeeAnswer, Vec<save::Out>) {
        if answer == FeeAnswer::Upload
            && let Err(refusal) = self.save_permission(world, edited)
        {
            log::info!("advanced deformation: upload refused ({refusal:?})");
            self.status = Some((refusal.text().into(), true));
            answer = FeeAnswer::Cancel;
        }
        let outs = self.saver.confirm(answer == FeeAnswer::Upload);
        (answer, outs)
    }

    /// Save / Save As of the Studio for the shape item `edited` (the
    /// Studio's draft), `name` the Save As name. `Regular` when the deformer
    /// has nothing to do (the shape's own save follows, with its own
    /// rights); otherwise the deformer steps take the save over, starting
    /// with these outputs (none when refused or failed: `status` says why).
    pub fn begin_save(&mut self, world: &World, edited: Option<Uuid>, name: Option<String>, attachment_limit: usize) -> Begin {
        if !self.active || !self.unlocked() {
            return Begin::Regular;
        }
        if self.saver.busy() {
            return Begin::Handled(Vec::new());
        }
        let worn = self.worn_ours(world);
        let clean = !self.dirty();
        // nothing for the deformer to do: the regular save alone (its own
        // rights apply there: `ShapeEditor::save`)
        if clean && self.current(world, &worn) {
            return Begin::Regular;
        }
        // the shape's rights, here in the save and not only in the
        // interface: before any fee query, upload, wear or take-off, for
        // Save and Save As alike, whatever the values came from
        if let Err(refusal) = self.save_permission(world, edited) {
            log::info!("advanced deformation: save refused ({refusal:?})");
            self.status = Some((refusal.text().into(), true));
            return Begin::Handled(Vec::new());
        }
        let attachments = world.worn_attachment_points().len();
        let computed = if self.enabled { self.compute(world) } else { None };
        if let Some(c) = &computed
            && let Some(error) = &c.error
        {
            self.status = Some((aurora_i18n::tr!("shape-deform-error-build", reason = error.clone()), true));
            return Begin::Handled(Vec::new());
        }
        let fingerprint = computed.as_ref().map(|c| c.fingerprint.clone()).unwrap_or_default();
        let neutral = computed.as_ref().is_none_or(|c| c.resolved.is_empty());
        // an unconfirmed earlier upload of the same deformer is reused
        if !neutral && let Some(record) = self.saver.adopt_uncertain(&world.inventory, &fingerprint) {
            self.store.record(record, world.agent_id);
            self.write_store();
        }
        // a deformer is reused only when this account made it
        let (inventory, agent, store) = (&world.inventory, world.agent_id, &self.store);
        let exists = |item: &Uuid| store.verified(inventory.items.get(item), agent);
        let plan = save::plan(&save::PlanInputs {
            store: &self.store,
            enabled: self.enabled,
            neutral,
            fingerprint: &fingerprint,
            worn_ours: &worn,
            exists: &exists,
            attachments,
            attachment_limit,
        });
        log::info!("advanced deformation: save plan {plan:?}");
        let job = if matches!(plan, save::Plan::Upload { .. }) {
            let shape_name = name.clone().unwrap_or_else(|| {
                edited
                    .and_then(|id| world.inventory.items.get(&id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default()
            });
            let model = computed.as_ref().and_then(|c| c.model.clone());
            let request = model.as_ref().map(|model| {
                mesh::request(
                    model,
                    world.inventory.root,
                    &mesh::item_name(&shape_name),
                    aurora_i18n::tr!("shape-deform-item-description"),
                )
            });
            match request {
                Some(Ok(request)) => Some(save::Job {
                    request,
                    fingerprint: fingerprint.clone(),
                    values: self.values.clone(),
                    shape: self.shape,
                    detach: Vec::new(),
                }),
                Some(Err(error)) => {
                    self.status = Some((aurora_i18n::tr!("shape-deform-error-build", reason = error.to_string()), true));
                    return Begin::Handled(Vec::new());
                }
                None => None,
            }
        } else {
            None
        };
        self.pending = Some((self.shape, self.values.clone(), self.enabled));
        self.save_as = Some(name);
        self.status = Some((aurora_i18n::tr!("shape-deform-saving").into(), false));
        let folder = save::existing_folder(&world.inventory);
        Begin::Handled(self.saver.start(plan, job, folder, std::time::Instant::now()))
    }

    /// Whether the worn deformer state already matches the saved values.
    fn current(&mut self, world: &World, worn: &[Uuid]) -> bool {
        if !self.enabled {
            return worn.is_empty();
        }
        let Some(computed) = self.compute(world) else {
            return true;
        };
        match worn {
            [] => computed.resolved.is_empty(),
            [one] => self.store.by_item(one).is_some_and(|d| d.fingerprint == computed.fingerprint),
            _ => false,
        }
    }

    /// Whether this account may save Advanced Deformation now
    /// (`save::shape_permission`): `edited` (the Studio's draft item) is the
    /// shape the values belong to, worn, and grants modify. What the save
    /// itself asks, before anything is sent.
    pub fn save_permission(&self, world: &World, edited: Option<Uuid>) -> Result<(), save::Refusal> {
        let Some(edited) = edited else {
            return Err(save::Refusal::Unknown);
        };
        if edited.is_nil() || edited != self.shape {
            return Err(save::Refusal::Unknown);
        }
        save::shape_permission(
            world.inventory.items.get(&edited),
            world.agent_id,
            crate::shape_editor::worn_shape(world),
        )
    }

    /// Our deformer items among the worn ones: only those this account
    /// made (`Store::verified`), whatever the local record says. Everything
    /// that reads, recovers, reuses or takes off a deformer goes through it.
    pub fn worn_ours(&self, world: &World) -> Vec<Uuid> {
        let mut worn: Vec<_> = world
            .worn_attachment_items()
            .into_iter()
            .filter(|item| self.store.verified(world.inventory.items.get(item), world.agent_id))
            .collect();
        worn.sort();
        worn
    }

    /// Values recovered from the overrides of a worn deformer this account
    /// made (`worn_ours`), when the record has no values for the shape (a
    /// copy of the shape, or values lost). `skin_of` gives a worn item's
    /// mesh skin, asked only once the item is verified. None when no such
    /// deformer is worn or it cannot be verified (no record of its upload
    /// here, as on another PC, or another creator): a bought, given or
    /// passed-on deformer of another creator is never read back.
    pub fn recover_worn(&self, world: &World, skin_of: impl Fn(&Uuid) -> Option<Arc<SkinInfo>>) -> Option<Values> {
        let item = self.worn_ours(world).into_iter().next()?;
        // asked again on the item itself: the list above already checks it,
        // this keeps the rule next to the read
        if !self.store.verified(world.inventory.items.get(&item), world.agent_id) {
            return None;
        }
        let skin = skin_of(&item)?;
        let lib = &world.avatar_lib;
        let rig = &lib.rig;
        let shape = lib.shape_params.shape(world.visual_params(&world.agent_id).unwrap_or(&[]), rig);
        let base = Base {
            local_pos: &shape.local_pos,
            scale: &shape.scale,
        };
        Some(engine::recover(rig, &base, &mesh::overrides_of(rig, &skin)))
    }
}
