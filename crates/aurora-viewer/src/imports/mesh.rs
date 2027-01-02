// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llmodelpreview.cpp, newview/llmodelpreview.h
//     Copyright (C) 2020, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, physics presets, LOD suffixes,
//     LOD material subsets)
//   [Second Life viewer] llprimitive/llmodel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/lldaeloader.cpp
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/gltf/llgltfloader.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfloatermodelpreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmodelpreview.cpp
//     Copyright (C) 2020, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Mesh drafts, worker preparation and frozen fee requests. Reference:
//! LLModelPreview and LLMeshUploadThread (Firestorm, originally LGPL 2.1).

pub(super) mod inspector;
#[cfg(test)]
mod parity_tests;
pub(crate) mod preview;

use super::*;
use aurora_assets::{
    AssetError,
    import_mesh::{self as codec, Model, Scene, encode, process},
};
use aurora_llsd::{Llsd, llsd_map};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// How long a price is good for once nothing holds it (`Imports::expire_quotes`).
pub(super) const QUOTE_KEPT: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LodSource {
    File,
    Reliable,
    Above,
    /// Automatic generation retains the Legacy Viewer's chain and saved identity.
    #[serde(alias = "Auto", alias = "Combine", alias = "Fast")]
    Legacy,
    /// The Second Life viewer's "Generate Precise" and "Generate Sloppy"
    /// (MeshOptCombine and MeshOptSloppy in floater_model_preview.xml).
    Precise,
    Sloppy,
}
/// Lowest, Low, Medium and High targets, following
/// LLModelPreview::genMeshOptimizerLODs (indra/newview/llmodelpreview.cpp):
/// base triangles / 3^(3 - level), with at least one triangle per nonempty
/// material face so a generated level cannot discard one of its surfaces.
pub fn default_lod_targets(high_triangles: usize, minimum_triangles: usize) -> [usize; 4] {
    let minimum = minimum_triangles.min(high_triangles);
    std::array::from_fn(|level| (high_triangles / 3usize.pow((3 - level) as u32)).max(minimum))
}

pub fn minimum_lod_triangles(scene: &Scene) -> usize {
    scene.models.iter().map(process::minimum_lod_triangles).sum()
}

/// Whether a level is generated with a number of triangles as its limit.
fn by_triangles(lod: &Lod) -> bool {
    !matches!(lod.source, LodSource::File | LodSource::Above) && !lod.error_mode
}

/// The most triangles generated level `level` (0 Lowest … 3 High) may keep:
/// what the nearest level above it keeps (its file's triangles, or its
/// target), `whole` (the model's) for High or when nothing above says. A
/// level using the one above, or limited by error (no number of triangles to
/// compare), is passed over.
///
/// The Second Life viewer takes each level's limit as typed
/// (LLModelPreview::genMeshOptimizerLODs), so a lower level may ask for more
/// than the one above; Aurora keeps them in order (human decision,
/// 2026-11-30): a farther level never holds more detail than a nearer one.
pub fn lod_ceiling(lods: &[Lod; 4], level: usize, whole: usize) -> usize {
    for lod in lods.iter().skip(level + 1) {
        match lod.source {
            LodSource::Above => {}
            LodSource::File => {
                return lod
                    .file
                    .as_ref()
                    .map_or(whole, |scene| scene.models.iter().map(Model::triangles).sum());
            }
            _ if lod.error_mode => {}
            _ => return lod.triangles.min(whole),
        }
    }
    whole
}

/// Sets generated level `level`'s triangle target, kept between `minimum`
/// and the level above it, then pulls the levels under it down to it when
/// they now ask for more (human rule, 2026-11-30: moving a level to the left
/// moves the ones beneath with it). True when a target changed.
pub fn set_lod_target(lods: &mut [Lod; 4], level: usize, triangles: usize, whole: usize, minimum: usize) -> bool {
    let before = lods.each_ref().map(|lod| lod.triangles);
    let ceiling = lod_ceiling(lods, level, whole);
    lods[level].triangles = triangles.min(ceiling).max(minimum.min(ceiling));
    for lower in (0..level).rev() {
        if !by_triangles(&lods[lower]) {
            continue;
        }
        let ceiling = lod_ceiling(lods, lower, whole);
        if lods[lower].triangles > ceiling {
            lods[lower].triangles = ceiling;
        }
    }
    before != lods.each_ref().map(|lod| lod.triangles)
}

/// A level generated by a number of triangles that cannot be as small as
/// the level above it allows: the nearest level above that sets its ceiling
/// (`lod_ceiling`) is a file holding fewer triangles than `minimum`, what
/// the model's material faces need (`minimum_lod_triangles`), so the level
/// would keep more triangles than that file. The first such level from
/// High down: (that level, the file's level, its triangles).
pub fn file_floor_conflict(lods: &[Lod; 4], minimum: usize) -> Option<(usize, usize, usize)> {
    (0..3).rev().find_map(|level| {
        if !by_triangles(&lods[level]) {
            return None;
        }
        let (above, lod) = lods
            .iter()
            .enumerate()
            .skip(level + 1)
            .find(|(_, lod)| lod.source == LodSource::File || lod.source != LodSource::Above && !lod.error_mode)?;
        if lod.source != LodSource::File {
            return None;
        }
        let file: usize = lod.file.as_ref()?.models.iter().map(Model::triangles).sum();
        (file < minimum).then_some((level, above, file))
    })
}

/// Keeps every level generated by a number of triangles under the one above
/// it (`lod_ceiling`), from High down, as a hand edit's pull does
/// (`set_lod_target`): for a change that makes a level start imposing a
/// ceiling (its source, its limit mode, a file loaded for it) and for
/// targets put back by an Undo. A level using the one above or limited by
/// error is passed over. True when a target changed.
pub fn fit_lod_targets(lods: &mut [Lod; 4], whole: usize) -> bool {
    let mut changed = false;
    for level in (0..4).rev() {
        if !by_triangles(&lods[level]) {
            continue;
        }
        let ceiling = lod_ceiling(lods, level, whole);
        if lods[level].triangles > ceiling {
            lods[level].triangles = ceiling;
            changed = true;
        }
    }
    changed
}

/// Reserve every model's material faces before sharing the reducible triangles.
/// Cumulative integer shares spend the requested budget without rounding losses.
fn model_lod_targets(models: &[Model], triangles: usize) -> Vec<usize> {
    let minimum: usize = models.iter().map(process::minimum_lod_triangles).sum();
    let total: usize = models.iter().map(Model::triangles).sum();
    let available = total - minimum;
    let remaining = triangles.clamp(minimum, total) - minimum;
    let mut cumulative = 0u128;
    let mut assigned = 0;
    models
        .iter()
        .map(|model| {
            let minimum = process::minimum_lod_triangles(model);
            cumulative += (model.triangles() - minimum) as u128;
            let share = if available == 0 {
                0
            } else {
                (remaining as u128 * cumulative / available as u128) as usize
            };
            let target = minimum + share - assigned;
            assigned = share;
            target
        })
        .collect()
}
#[derive(Clone)]
pub struct Lod {
    pub source: LodSource,
    pub file: Option<Arc<Scene>>,
    pub path: Option<PathBuf>,
    pub triangles: usize,
    pub error: f32,
    pub error_mode: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub scale: f32,
    pub textures: bool,
    pub skin: bool,
    pub joints: bool,
    pub lock_scale: bool,
    pub pelvis: f32,
    pub normals: bool,
    pub crease: f32,
    /// -1 hull, 0..3 LOD, 4 bounds, 5 file, 6 cube, 7 hexagon, 8 user preset.
    pub physics_source: i32,
    pub decompose: bool,
    pub resolution: u32,
    pub max_hulls: u32,
    pub max_vertices: u32,
    pub tolerance: f32,
    pub fill_mode: u32,
    pub retain: f32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            scale: 1.0,
            textures: false,
            skin: false,
            joints: false,
            lock_scale: false,
            pelvis: 0.0,
            normals: false,
            crease: 75.0,
            physics_source: -1,
            decompose: false,
            resolution: 400000,
            max_hulls: 8,
            max_vertices: 32,
            tolerance: 1.0,
            fill_mode: 0,
            retain: 1.0,
        }
    }
}
#[derive(Clone)]
pub struct Draft {
    pub inspector: inspector::Inspector,
    pub scene: Arc<Scene>,
    pub images: HashMap<usize, LocalImage>,
    pub lods: [Lod; 4],
    pub physics_file: Option<Arc<Scene>>,
    pub physics_path: Option<PathBuf>,
    /// The physics file is the one My preset loaded (not one chosen for
    /// File): My preset prices only with it.
    pub physics_preset: bool,
    /// The newest file request asked and answered for each slot
    /// (`file_slot`): requests are numbered when My preset's file is asked
    /// for or a picker's file is chosen, and a reply older than either is
    /// left (`takes_file`), its failure as much as its file.
    pub file_asked: [u64; 5],
    pub file_done: [u64; 5],
    pub options: Options,
    pub lod_suffixes: [String; 5],
    pub upload_timeout: u32,
    pub prepared: Option<Arc<Prepared>>,
    /// A level's limit moved by a bar still held (`lod_moved`): `prepared`
    /// is the old limits' until the edit is finished, which a window closed
    /// mid-drag never does. Pricing and the next look at the card make the
    /// levels again first.
    pub lods_moved: bool,
    pub quote: Option<aurora_net::inventory::mesh_upload::Quote>,
    pub quoted_at: Option<std::time::Instant>,
    /// The figures of the last price answer once a change made it stale:
    /// the land impact card shows them dimmed until Calculate price runs
    /// again, so a one-press fix can be seen and undone.
    pub previous_quote: Option<aurora_llsd::Llsd>,
    pub discarded_quotes: Vec<Uuid>,
    /// A one-press fix (a tip's, the land impact card's) or its Undo asks
    /// Second Life for the new figures itself, once the shape is rebuilt
    /// (human decision, round 14 board 4, 2026-12-14). A setting changed by
    /// hand still waits for Calculate price.
    pub auto_quote: bool,
    /// The land impact before the last one-press fix, from a fresh answer:
    /// what the fix saved, once the new figures come.
    pub fix_baseline: Option<f64>,
    /// Calculate price pressed by hand since the last one-press fix: its
    /// answer covers more than the fixes, so the Land impact card's Undo
    /// history ends with it. Undoing a fix of the checks card does not set
    /// it (it clears `fix_baseline` only), so the other card's fixes stay
    /// undoable.
    pub priced_by_hand: bool,
    /// Why the last fee could not be asked (the shape could not be built,
    /// or Second Life refused): the Land impact card says it beside a
    /// fix's Undo. Cleared with the quote.
    pub quote_error: Option<String>,
    /// The fee request asked for and not answered yet: a reply with another
    /// id is a retired one.
    pub pending: Option<Uuid>,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<std::sync::atomic::AtomicU32>,
    pub preview_lod: usize,
    pub preview_physics: bool,
    pub show_textures: bool,
    pub explode: f32,
    pub preview_weights: bool,
    pub preview_bend: f32,
    pub show_joints: bool,
    pub show_overrides: bool,
    /// The body the Weights view draws the mesh on: the preferences' choice
    /// as it can be shown (`MeshBody::Own` while our own avatar's stage
    /// shows it; the model then has no body of its own).
    pub preview_body: super::MeshBody,
    /// The animations the Weights view's body plays (`MeshPose::animations`,
    /// set by the preview each frame).
    pub preview_motion: Vec<uuid::Uuid>,
}
#[derive(Clone)]
pub struct Prepared {
    pub lods: Vec<[Option<Model>; 4]>,
    pub physics: Vec<Option<Model>>,
    pub hulls: Vec<process::Physics>,
    pub degenerate_triangles: usize,
}
impl Prepared {
    pub fn physics_error(&self) -> Option<String> {
        (self.degenerate_triangles > 0).then(|| aurora_i18n::tr!("import-degenerate-physics", count = self.degenerate_triangles))
    }
}
impl Draft {
    /// The slot a file of `level` fills: a level of detail (0 to 3, High
    /// last) or the physics file (4 for File, 8 for My preset).
    pub fn file_slot(level: usize) -> usize {
        level.min(4)
    }
    /// Whether the reply to file request `request` for `level` is still
    /// wanted: no newer request for its slot was asked or answered. A
    /// wanted reply becomes the slot's answered one.
    pub fn takes_file(&mut self, level: usize, request: u64) -> bool {
        let slot = Self::file_slot(level);
        let wanted = request >= self.file_asked[slot] && request > self.file_done[slot];
        if wanted {
            self.file_done[slot] = request;
        }
        wanted
    }
    /// A file request for `level` is under way and not answered yet.
    #[cfg(test)]
    pub fn file_loading(&self, level: usize) -> bool {
        let slot = Self::file_slot(level);
        self.file_asked[slot] > self.file_done[slot]
    }
    /// LLModelPreview::rebuildUploadData: per-prim scale and whole-scene span
    /// both constrain the upload factor (64 m prims, 240 m linkset span on SL).
    pub fn dimensions_and_limit(&self) -> (glam::Vec3, f32) {
        let mut min = glam::Vec3::splat(f32::MAX);
        let mut max = glam::Vec3::splat(f32::MIN);
        let mut prim_scale = 0.0f32;
        for instance in &self.scene.instances {
            let matrix = instance.transform;
            prim_scale = prim_scale
                .max(matrix.x_axis.truncate().length())
                .max(matrix.y_axis.truncate().length())
                .max(matrix.z_axis.truncate().length());
            let bounds = self
                .scene
                .normalized_bounds
                .get(&instance.model)
                .copied()
                .unwrap_or([glam::Vec3::splat(-0.5), glam::Vec3::splat(0.5)]);
            for x in [bounds[0].x, bounds[1].x] {
                for y in [bounds[0].y, bounds[1].y] {
                    for z in [bounds[0].z, bounds[1].z] {
                        let point = matrix.transform_point3(glam::Vec3::new(x, y, z));
                        min = min.min(point);
                        max = max.max(point);
                    }
                }
            }
        }
        let span = max - min;
        if !span.is_finite() || prim_scale <= 0.0 {
            return (glam::Vec3::ZERO, 64.0);
        }
        (
            span * self.options.scale,
            (64.0 / prim_scale).min(240.0 / span.max_element().max(f32::EPSILON)),
        )
    }
    pub fn new(scene: Scene, images: HashMap<usize, LocalImage>) -> Self {
        Self::from_shared(Arc::new(scene), images)
    }
    pub fn from_shared(scene: Arc<Scene>, images: HashMap<usize, LocalImage>) -> Self {
        let triangles = scene.models.iter().map(Model::triangles).sum::<usize>();
        let targets = default_lod_targets(triangles, minimum_lod_triangles(&scene));
        let skin = scene.models.iter().any(|m| m.skin.is_some());
        let mut draft = Self {
            inspector: inspector::Inspector::new(&scene),
            scene,
            images,
            lods: std::array::from_fn(|i| Lod {
                source: if i == 3 { LodSource::File } else { LodSource::Legacy },
                file: None,
                path: None,
                triangles: targets[i],
                error: 0.01,
                error_mode: false,
            }),
            physics_file: None,
            physics_path: None,
            physics_preset: false,
            file_asked: [0; 5],
            file_done: [0; 5],
            options: Options {
                skin,
                ..Default::default()
            },
            lod_suffixes: Preferences::default().mesh_suffixes,
            upload_timeout: 600,
            prepared: None,
            lods_moved: false,
            quote: None,
            quoted_at: None,
            previous_quote: None,
            discarded_quotes: Vec::new(),
            auto_quote: false,
            fix_baseline: None,
            priced_by_hand: false,
            quote_error: None,
            pending: None,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            preview_lod: 3,
            preview_bend: 0.0,
            preview_physics: false,
            show_textures: true,
            explode: 0.0,
            preview_weights: skin,
            // Rig preview: on until the creator turns it off
            show_joints: true,
            show_overrides: false,
            preview_body: super::MeshBody::Own,
            preview_motion: vec![crate::own_motion::ANIM_STAND],
        };
        draft.clamp_scale();
        draft
    }
    /// LLModelPreview::rebuildUploadData clamps a newly loaded oversized
    /// scene to the per-prim and linkset limits before calculating its fee.
    pub fn clamp_scale(&mut self) {
        if self.options.scale.is_finite() {
            self.options.scale = self.options.scale.min(self.dimensions_and_limit().1).max(0.01);
        }
    }
    /// Before a one-press fix changes the draft: remember the land impact
    /// it starts from (only a fresh answer's, never figures already stale
    /// from changes made by hand) and ask for the new price once it is done.
    /// A fix pressed after another keeps the first one's: the saving shown
    /// is that of every fix still on.
    pub fn one_press_fix(&mut self) {
        self.priced_by_hand = false;
        if self.fix_baseline.is_none() {
            self.fix_baseline = self
                .quote
                .as_ref()
                .and_then(|quote| crate::imports::land_impact::Weights::from_quote(&quote.data))
                .map(|weights| weights.land_impact);
        }
        self.auto_quote = true;
    }
    /// A fix undone: the new price is asked for again, with nothing to
    /// compare it with.
    pub fn one_press_undo(&mut self) {
        self.fix_baseline = None;
        self.auto_quote = true;
    }
    pub fn invalidate(&mut self) {
        self.invalidate_quote();
        self.prepared = None;
        self.lods_moved = false;
    }
    /// Sets a generated level's triangle target: see [`set_lod_target`].
    pub fn set_lod_target(&mut self, level: usize, triangles: usize) -> bool {
        let whole = self.scene.models.iter().map(Model::triangles).sum();
        set_lod_target(&mut self.lods, level, triangles, whole, minimum_lod_triangles(&self.scene))
    }
    /// See [`file_floor_conflict`].
    pub fn file_floor_conflict(&self) -> Option<(usize, usize, usize)> {
        file_floor_conflict(&self.lods, minimum_lod_triangles(&self.scene))
    }
    /// Keeps the levels' targets in order: see [`fit_lod_targets`].
    pub fn fit_lod_targets(&mut self) -> bool {
        let whole = self.scene.models.iter().map(Model::triangles).sum();
        fit_lod_targets(&mut self.lods, whole)
    }
    pub fn finish_edit(&mut self, previous: &Options, lod_changed: bool) -> bool {
        if !lod_changed && *previous == self.options {
            return false;
        }
        let mut geometry = previous.clone();
        // These affect the instance resources or skin header, not the LODs
        // or convex geometry already computed on the workers.
        geometry.scale = self.options.scale;
        geometry.textures = self.options.textures;
        geometry.joints = self.options.joints;
        geometry.lock_scale = self.options.lock_scale;
        geometry.pelvis = self.options.pelvis;
        if lod_changed || geometry != self.options {
            self.invalidate();
        } else {
            self.invalidate_quote();
        }
        true
    }
    /// A level's limit moved while its bar is held: the levels are made
    /// again once it is let go, but the price of the old limits goes at
    /// once, and the old levels are marked stale (`lods_moved`), so a window
    /// closed mid-drag never leaves them payable nor priced again.
    pub fn lod_moved(&mut self) {
        self.lods_moved = true;
        if self.quote.is_some() || self.pending.is_some() {
            self.invalidate_quote();
        }
    }
    pub fn invalidate_quote(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.progress = Arc::new(std::sync::atomic::AtomicU32::new(0));
        // the session keeps an offer under its request's id: a request still
        // waiting for its turn is not sent any more
        self.discarded_quotes.extend(self.pending.take());
        self.quote_error = None;
        if let Some(quote) = self.quote.take() {
            self.previous_quote = Some(quote.data);
            self.discarded_quotes.push(quote.token);
        }
        self.quoted_at = None;
    }
}

/// Re-express an authored LOD in the High model's frame. Collision files do
/// not go through it (see `file_model`). The Second Life viewer keeps LOD
/// files in their own unit cube too: that divergence is a separate decision
/// (the AV plan, #5212 follow-up).
fn aligned(model: &Model, high: &Model) -> Model {
    let mut model = model.clone();
    for face in &mut model.faces {
        for vertex in &mut face.vertices {
            vertex.position = ((glam::Vec3::from_array(vertex.position) * model.size + model.center - high.center) / high.size).to_array();
            vertex.normal = (glam::Vec3::from_array(vertex.normal) / model.size * high.size)
                .normalize_or_zero()
                .to_array();
        }
    }
    model.center = high.center;
    model.size = high.size;
    model
}
fn file_model(draft: &Draft, scene: &Scene, index: usize, faces: bool, above: Option<&Model>) -> Result<Model, AssetError> {
    let high = &draft.scene.models[index];
    let name = |value: &str| {
        let (base, copy) = value
            .rsplit_once("_copy_")
            .filter(|(_, suffix)| suffix.parse::<usize>().is_ok())
            .map_or((value, None), |(base, suffix)| (base, Some(suffix)));
        let base = draft
            .lod_suffixes
            .iter()
            .filter(|suffix| !suffix.is_empty())
            .find_map(|suffix| base.strip_suffix(&format!("_{suffix}")))
            .unwrap_or(base);
        copy.map_or_else(|| base.to_owned(), |suffix| format!("{base}_copy_{suffix}"))
    };
    let candidates: Vec<_> = scene
        .models
        .iter()
        .enumerate()
        .filter(|(_, model)| model.submodel == high.submodel && name(&model.name) == name(&high.name))
        .map(|(index, _)| index)
        .collect();
    let matched = if candidates.len() == 1 {
        Some(candidates[0])
    } else if scene.models.len() == draft.scene.models.len() {
        Some(index)
    } else if !faces {
        scene.models.iter().position(|model| name(&model.name) == "default_physics_shape")
    } else {
        None
    };
    let Some(matched) = matched else {
        if faces && high.submodel > 0 {
            return Ok(above.unwrap_or(high).clone());
        }
        return Err(AssetError::invalid("LOD model names/counts disagree"));
    };
    if !faces {
        // A collision file keeps its own unit cube, so it fills the visual
        // model's box whatever its origin, size or units: the Second Life
        // viewer's loaders normalize each model to its own extents
        // (LLModel::normalizeVolumeFaces, indra/llprimitive/llmodel.cpp,
        // from LLDAELoader::loadModelsFromDomMesh and LLGLTFLoader),
        // LLModelPreview::rebuildUploadData (indra/newview/llmodelpreview.cpp)
        // takes the matched physics model as it is, LLModel::writeModel writes
        // it over its own position domain and normalized scale, and
        // LLMeshUploadThread::generateHulls (indra/newview/llmeshrepository.cpp)
        // builds the base hull from that same model. Creators rely on that
        // stretch; re-expressing the file in the visual model's frame shrank
        // or moved the collision shape (#5212).
        return Ok(scene.models[matched].clone());
    }
    let mut model = aligned(&scene.models[matched], high);
    let bindings = |scene: &Scene, index: usize| {
        scene.material_bindings.get(&index).cloned().unwrap_or_else(|| {
            scene.models[index]
                .faces
                .iter()
                .map(|face| {
                    scene
                        .materials
                        .get(face.material)
                        .map_or_else(|| format!("slot:{}", face.material), |material| material.name.clone())
                })
                .collect()
        })
    };
    let expected = bindings(&draft.scene, index);
    let found = bindings(scene, matched);
    let mut available: Vec<_> = found.into_iter().zip(model.faces).map(|(name, face)| (name, Some(face))).collect();
    model.faces = expected
        .iter()
        .enumerate()
        .map(|(slot, name)| {
            available
                .iter_mut()
                .find(|(candidate, face)| candidate == name && face.is_some())
                .and_then(|(_, face)| face.take())
                .unwrap_or_else(|| codec::Face {
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    material: high.faces[slot].material,
                })
        })
        .collect();
    if available.iter().any(|(_, face)| face.is_some()) {
        return Err(AssetError::invalid("LOD materials are not a subset of High"));
    }
    Ok(model)
}
fn box_model(high: &Model) -> Model {
    let positions = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    Model {
        name: high.name.clone(),
        submodel: high.submodel,
        skin: None,
        center: high.center,
        size: high.size,
        faces: vec![codec::Face {
            material: 0,
            vertices: positions
                .into_iter()
                .map(|position| codec::Vertex {
                    position,
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.0; 2],
                    joints: [0; 4],
                    weights: [0.0; 4],
                })
                .collect(),
            indices: vec![
                0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5,
            ],
        }],
    }
}

fn hex_model(high: &Model) -> Model {
    // Firestorm fs_resources/hex_phys.dae: six sides, capped, normalized.
    let mut model = box_model(high);
    let face = &mut model.faces[0];
    face.vertices = (0..12)
        .map(|i| {
            let angle = (i % 6) as f32 * std::f32::consts::TAU / 6.0;
            codec::Vertex {
                position: [angle.sin() * 0.5, angle.cos() * 0.5, if i < 6 { -0.5 } else { 0.5 }],
                normal: [angle.sin(), angle.cos(), 0.0],
                uv: [0.0; 2],
                joints: [0; 4],
                weights: [0.0; 4],
            }
        })
        .collect();
    face.indices.clear();
    for i in 0..6 {
        let j = (i + 1) % 6;
        face.indices.extend_from_slice(&[i, j, i + 6, j, j + 6, i + 6]);
    }
    for i in 1..5 {
        face.indices.extend_from_slice(&[0, i + 1, i, 6, i + 6, i + 7]);
    }
    model
}

pub fn prepare(draft: &Draft) -> Result<Prepared, AssetError> {
    let options = &draft.options;
    if !options.scale.is_finite() || options.scale < 0.01 || options.scale > draft.dimensions_and_limit().1 || draft.scene.models.is_empty()
    {
        return Err(AssetError::invalid("mesh scale or linkset size"));
    }
    let targets = draft
        .lods
        .each_ref()
        .map(|lod| model_lod_targets(&draft.scene.models, lod.triangles));
    let mut hull_scales = vec![Vec::new(); draft.scene.models.len()];
    for instance in &draft.scene.instances {
        if let Some(scales) = hull_scales.get_mut(instance.model) {
            scales.push(instance.transform.to_scale_rotation_translation().0.abs());
        }
    }
    let mut prepared = Prepared {
        lods: Vec::new(),
        physics: Vec::new(),
        hulls: Vec::new(),
        degenerate_triangles: 0,
    };
    let results: Result<Vec<_>, AssetError> = draft
        .scene
        .models
        .par_iter()
        .enumerate()
        .map(|(index, high)| {
            if draft.cancel.load(Ordering::Relaxed) {
                return Err(AssetError::invalid("cancelled"));
            }
            let mut lods: [Option<Model>; 4] = std::array::from_fn(|_| None);
            for level in (0..4).rev() {
                let spec = &draft.lods[level];
                let mut model = match spec.source {
                    LodSource::File => {
                        if let Some(scene) = &spec.file {
                            file_model(draft, scene, index, true, lods.get(level + 1).and_then(Option::as_ref))?
                        } else if level == 3 {
                            high.clone()
                        } else {
                            return Err(AssetError::invalid("LOD file missing"));
                        }
                    }
                    LodSource::Above => lods
                        .get(level + 1)
                        .and_then(Option::as_ref)
                        .cloned()
                        .ok_or_else(|| AssetError::invalid("high LOD cannot use the LOD above"))?,
                    source @ (LodSource::Legacy | LodSource::Reliable | LodSource::Precise | LodSource::Sloppy) => process::lod(
                        high,
                        process::LodOptions {
                            triangles: if spec.error_mode { 0 } else { targets[level][index] },
                            // Firestorm uses 100% error in triangle-budget mode;
                            // the saved error threshold applies only to error mode.
                            error: if spec.error_mode { spec.error } else { 1.0 },
                            method: match source {
                                LodSource::Legacy => process::Method::Legacy,
                                LodSource::Precise => process::Method::Precise,
                                LodSource::Sloppy => process::Method::Sloppy,
                                _ => process::Method::Reliable,
                            },
                            crease_angle: None,
                            error_only: spec.error_mode,
                        },
                        &draft.cancel,
                    )?,
                };
                if options.normals {
                    for face in &mut model.faces {
                        process::normals(face, options.crease)?;
                    }
                }
                if options.skin && level < 3 {
                    codec::skin::transfer_weights(&mut model, high)?;
                }
                lods[level] = Some(model);
            }
            if high.submodel > 0 {
                // LLMeshUploadThread::generateHulls / packModelIntance
                // (indra/newview/llmeshrepository.cpp) also supplies a base
                // hull for split models whose instance collision is None.
                let hulls = process::Physics {
                    base: Some(process::adaptive_base_hull(
                        hull_source(None, &lods, high),
                        &hull_scales[index],
                        &draft.cancel,
                    )?),
                    hulls: Vec::new(),
                };
                return Ok((lods, None, hulls));
            }
            let mut physics = match options.physics_source {
                -1 => None,
                0..=3 => lods[options.physics_source as usize].clone(),
                4 | 6 => Some(box_model(high)),
                7 => Some(hex_model(high)),
                // No file chosen yet: no physics shape, as LLModelPreview
                // leaves the physics LOD empty until one is loaded
                // (indra/newview/llmodelpreview.cpp); the check of the
                // settings column asks for one.
                5 | 8 => draft
                    .physics_file
                    .as_deref()
                    .map(|scene| file_model(draft, scene, index, false, None))
                    .transpose()?,
                _ => return Err(AssetError::invalid("physics source")),
            };
            // Retain thins a level of detail taken as the shape, the only
            // sources the Collision card shows it for: a file of its own is
            // used as made, and the box and prism shapes have nothing to thin
            if let Some(model) = &mut physics
                && (0..=3).contains(&options.physics_source)
                && options.retain < 1.0
            {
                *model = process::lod(
                    model,
                    process::LodOptions {
                        triangles: (model.triangles() as f32 * options.retain) as usize,
                        error: 1.0,
                        method: process::Method::Fast,
                        crease_angle: None,
                        error_only: false,
                    },
                    &draft.cancel,
                )?;
            }
            let hulls = if options.decompose {
                process::analyze_progress(
                    physics
                        .as_ref()
                        .ok_or_else(|| AssetError::invalid("choose a physics source before analyzing"))?,
                    process::PhysicsOptions {
                        resolution: options.resolution,
                        max_hulls: options.max_hulls,
                        max_vertices: options.max_vertices,
                        tolerance: options.tolerance,
                        fill_mode: options.fill_mode,
                    },
                    &draft.cancel,
                    &draft.progress,
                )?
            } else {
                process::Physics {
                    base: Some(if physics.is_none() {
                        process::adaptive_base_hull(hull_source(None, &lods, high), &hull_scales[index], &draft.cancel)?
                    } else {
                        process::base_hull(hull_source(physics.as_ref(), &lods, high))?
                    }),
                    hulls: Vec::new(),
                }
            };
            Ok((lods, physics, hulls))
        })
        .collect();
    for (lods, physics, hulls) in results? {
        if hulls.hulls.is_empty()
            && let Some(model) = &physics
        {
            prepared.degenerate_triangles += model
                .faces
                .iter()
                .map(|face| {
                    face.indices
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .filter(|t| {
                            **t != [0; 3]
                                && process::degenerate(t.map(|i| glam::Vec3::from_array(face.vertices[i as usize].position) * 0.5))
                        })
                        .count()
                })
                .sum::<usize>();
        }
        prepared.lods.push(lods);
        prepared.physics.push(physics);
        prepared.hulls.push(hulls);
    }
    Ok(prepared)
}

/// Custom collision comes first, as LLMeshUploadThread::generateHulls
/// (indra/newview/llmeshrepository.cpp) requires for volumetric physics files
/// on flat visual parts (#4213). The human-requested adaptive default starts
/// at Lowest, then falls back through Low, Medium and High.
/// This deliberately differs from the Legacy Viewer's Low-first default.
fn hull_source<'a>(physics: Option<&'a Model>, lods: &'a [Option<Model>; 4], high: &'a Model) -> &'a Model {
    [physics, lods[0].as_ref(), lods[1].as_ref(), lods[2].as_ref()]
        .into_iter()
        .flatten()
        .find(|model| model.triangles() > 0)
        .unwrap_or(high)
}

fn floats(values: impl IntoIterator<Item = f32>) -> Llsd {
    Llsd::Array(values.into_iter().map(|f| Llsd::Real(f64::from(f))).collect())
}
pub fn request(
    draft: &Draft,
    prepared: &Prepared,
    folder: Uuid,
    textures_folder: Uuid,
    name: &str,
    description: &str,
    rights: Permissions,
    texture_options: import_texture::Options,
) -> Result<aurora_net::inventory::mesh_upload::Request, AssetError> {
    if name.trim().is_empty() || name.len() > 63 || description.len() > 127 || name.contains('\0') || description.contains('\0') {
        return Err(AssetError::invalid("mesh name or description"));
    }
    if let Some(error) = prepared.physics_error() {
        return Err(AssetError::invalid(error));
    }
    let meshes = prepared
        .lods
        .par_iter()
        .enumerate()
        .map(|(i, lods)| {
            encode::upload_asset(
                lods,
                prepared.physics[i].as_ref(),
                &prepared.hulls[i],
                encode::Options {
                    // never weights with joints Second Life does not know
                    skin: draft.options.skin && draft.inspector.avatar.valid(),
                    joints: draft.options.joints,
                    lock_scale: draft.options.lock_scale,
                    pelvis_offset: draft.options.pelvis,
                    secondary: (draft.scene.models[i].submodel > 0).then_some(draft.scene.models[i].submodel),
                },
            )
            .map(Llsd::Binary)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut texture_list = Vec::new();
    let mut texture_info = Vec::new();
    let mut texture_index = HashMap::new();
    let used_materials = draft.scene.used_materials();
    if draft.options.textures {
        if draft
            .scene
            .materials
            .iter()
            .enumerate()
            .filter(|(index, _)| used_materials.contains(index))
            .any(|(_, m)| m.images[0].is_some_and(|i| !draft.images.contains_key(&i)))
        {
            return Err(AssetError::invalid("mesh diffuse texture missing"));
        }
        for (index, material) in draft.scene.materials.iter().enumerate() {
            if !used_materials.contains(&index) {
                continue;
            }
            if let Some(index) = material.images[0]
                && let Some(image) = draft.images.get(&index)
                && !texture_index.contains_key(&image.key)
            {
                let pixels = import_texture::prepare(
                    &*image.loaded().map_err(|error| AssetError::invalid(error.to_string()))?,
                    texture_options,
                )?;
                texture_index.insert(image.key, texture_list.len() as i32);
                texture_info.push(llsd_map! { "width" => pixels.width as i32, "height" => pixels.height as i32 });
                texture_list.push(Llsd::Binary(import_texture::encode(&pixels, texture_options)?));
            }
        }
    }
    let mut instances = Vec::new();
    for instance in &draft.scene.instances {
        let model = draft
            .scene
            .models
            .get(instance.model)
            .ok_or_else(|| AssetError::invalid("mesh instance index"))?;
        let (scale, rotation, position) = instance.transform.to_scale_rotation_translation();
        if !scale.is_finite() || !rotation.is_finite() || !position.is_finite() || scale.min_element() <= 0.0 {
            return Err(AssetError::invalid("mesh instance transform"));
        }
        let faces = model.faces.iter().enumerate().map(|(slot, face)| {
            let material = draft.scene.materials.get(*instance.materials.get(slot).unwrap_or(&face.material));
            let mut face = llsd_map! { "diffuse_color" => floats(material.map(|m| m.value.base_color_factor).unwrap_or([1.0;4])), "fullbright" => false };
            if let Some(material) = material && let Some(image) = material.images[0].and_then(|i| draft.images.get(&i))
                && let Some(index) = texture_index.get(&image.key) {
                face.insert("image", Llsd::Integer(*index));
                for (key, value) in [("scales",1.0),("scalet",1.0),("offsets",0.0),("offsett",0.0),("imagerot",0.0)] { face.insert(key, Llsd::Real(value)); }
            }
            face
        }).collect();
        instances.push(
            llsd_map! { "position" => floats((position * draft.options.scale).to_array()), "rotation" => floats(rotation.to_array()),
            "scale" => floats((scale * draft.options.scale).to_array()), "material" => 3,
            "physics_shape_type" => if model.submodel > 0 { 1 } else if prepared.physics[instance.model].is_some() { 0 } else { 2 },
            "mesh" => instance.model as i32, "mesh_name" => instance.name.as_str(), "face_list" => Llsd::Array(faces) },
        );
    }
    let mut formats = llsd_map! { "high" => 0, "physics" => if draft.options.physics_source == -1 { "none" } else { "generated" } };
    for (i, key) in ["lowest", "low", "medium", "high"].into_iter().enumerate() {
        formats.insert(
            key,
            match draft.lods[i].source {
                LodSource::File => Llsd::String(
                    draft.lods[i]
                        .path
                        .as_ref()
                        .and_then(|p| p.extension())
                        .map(|e| e.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "file".into()),
                ),
                LodSource::Above => "lod above".into(),
                _ => "generated".into(),
            },
        );
    }
    let resources = llsd_map! { "mesh_list" => Llsd::Array(meshes), "texture_list" => Llsd::Array(texture_list),
    "instance_list" => Llsd::Array(instances), "source_format" => formats, "metric" => "MUT_Unspecified" };
    // A fee query carries compressed mesh geometry and dimensions, but no
    // texture bytes. The final transfer carries the same frozen geometry.
    let mut query_resources = resources.clone();
    query_resources.insert(
        "texture_list",
        Llsd::Array(texture_info.iter().map(|_| Llsd::Binary(Vec::new())).collect()),
    );
    query_resources.insert("texture_info", Llsd::Array(texture_info));
    let query = llsd_map! { "folder_id" => folder, "texture_folder_id" => textures_folder, "asset_type" => "mesh", "inventory_type" => "object",
    "name" => name, "description" => description, "next_owner_mask" => rights.next_owner as i32, "group_mask" => rights.group as i32,
    "everyone_mask" => rights.everyone as i32, "asset_resources" => query_resources };
    Ok(aurora_net::inventory::mesh_upload::Request {
        folder,
        texture_folder: textures_folder,
        name: name.into(),
        description: description.into(),
        query: Arc::new(aurora_llsd::to_xml(&query)),
        resources: Arc::new(aurora_llsd::to_xml(&resources)),
        timeout_secs: draft.upload_timeout,
    })
}

impl Imports {
    pub fn quote_mesh(
        &mut self,
        id: Uuid,
        ctx: &egui::Context,
        jobs: &crate::scene::jobs::Jobs,
        world: &crate::world::World,
        prefs: &crate::ui::inventory::InventoryPreferences,
        rights: Permissions,
    ) {
        if !self.with_choice(Choice::Mesh, |imports| imports.folder_plan_valid(world)) {
            self.message = aurora_i18n::tr!("import-invalid-request").into();
            return;
        }
        self.clear_quote_message(id);
        // A pinned pick follows no plan and keeps its textures with it (`pinned`).
        let pinned = self.pinned.contains_key(&id);
        let planned_folder = if self.folders.active() && !pinned {
            self.entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.upload_path.as_ref())
                .and_then(|path| self.folders.resolved(path, &world.inventory))
                .or(Some(self.folders.destination))
        } else {
            None
        };
        let shared_destination = self.folders.active() || !self.load_preferences.use_default_folders || pinned;
        let textures = Self::default_folder(world, prefs, Kind::Texture);
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && !e.reloading) else {
            return;
        };
        entry.sync_image_size(self.load_preferences.limit_texture_size);
        let Some(Source::Mesh(draft)) = &mut entry.source else {
            return;
        };
        if self.mesh_permission_account != world.agent_id {
            self.mesh_permission_account = world.agent_id;
            self.mesh_permission_denied = false;
        }
        // File or My preset chosen with no file loaded: the preview shows the
        // hull Second Life would make, but no price is asked for it (a file
        // is what was chosen)
        let file_missing = match draft.options.physics_source {
            5 => draft.physics_file.is_none(),
            8 => draft.physics_file.is_none() || !draft.physics_preset,
            _ => false,
        };
        if file_missing {
            self.message = aurora_i18n::tr!("import-physics-file-needed").into();
            return;
        }
        // levels moved by a bar never let go (the window closed mid-drag):
        // made again from their new limits, not priced as they were
        if draft.lods_moved {
            draft.invalidate();
        }
        draft.invalidate_quote();
        draft.inspector.clear();
        draft.upload_timeout = self.load_preferences.mesh_upload_timeout.max(1);
        draft.inspector.push(aurora_i18n::tr!("import-log-calculating"), false);
        let request_id = Uuid::new_v4();
        draft.pending = Some(request_id);
        log::info!("import fee: preparing {} ({request_id})", entry.name);
        let draft = draft.clone();
        let folder = planned_folder.unwrap_or(entry.folder);
        let textures = if shared_destination { folder } else { textures };
        let name = entry.name.clone();
        let description = entry.description.clone();
        let options = entry.options;
        let wake = ctx.clone();
        let tx = self.tx.clone();
        jobs.execute(move || {
            let result = draft
                .prepared
                .as_ref()
                .map_or_else(|| prepare(&draft).map(Arc::new), |prepared| Ok(prepared.clone()))
                .and_then(|prepared| {
                    // Preserve the geometry for the repair action, including when
                    // a batch requests its fee before its preview has completed.
                    if prepared.degenerate_triangles > 0 {
                        Ok((prepared, None))
                    } else {
                        request(&draft, &prepared, folder, textures, &name, &description, rights, options)
                            .map(|request| (prepared, Some(request)))
                    }
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(Worker::MeshPrepared(id, request_id, result));
            wake.request_repaint();
        });
    }
    /// Drops the prices held for too long, and gathers those to give back to
    /// the session. The queue is one: a price waits as long as another one is
    /// asked, the confirmation is open or an upload runs, and its time counts
    /// from there, or the first prices of a long queue would go before the
    /// last one came, or before their turn to be sent. (The Second Life
    /// viewer keeps its one price without a limit: onModelPhysicsFeeReceived,
    /// indra/newview/llfloatermodelpreview.cpp.)
    pub fn expire_quotes(&mut self) {
        let asked = |entry: &Entry| matches!(&entry.source, Some(Source::Mesh(draft)) if draft.pending.is_some());
        let held = self.confirm || self.busy() || self.entries.iter().any(asked);
        for entry in &mut self.entries {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                if held {
                    draft.quoted_at = draft.quoted_at.map(|_| std::time::Instant::now());
                } else if draft.quoted_at.is_some_and(|at| at.elapsed() >= QUOTE_KEPT) {
                    draft.invalidate_quote();
                }
                self.discarded_quotes.append(&mut draft.discarded_quotes);
            }
        }
    }
    pub fn mesh_quoted(&mut self, request: Uuid, result: Result<aurora_net::inventory::mesh_upload::Quote, Error>) {
        for entry in &mut self.entries {
            // the request alone, as for its preparation (Imports::poll)
            if let Some(Source::Mesh(draft)) = &mut entry.source
                && draft.pending == Some(request)
            {
                log::info!(
                    "import fee: {} answered ({request}): {}",
                    entry.name,
                    result.as_ref().map_or_else(ToString::to_string, |_| "ok".to_owned())
                );
                draft.pending = None;
                match result {
                    Ok(quote) => {
                        self.mesh_permission_denied = false;
                        draft.quoted_at = Some(std::time::Instant::now());
                        draft.quote = Some(quote);
                    }
                    Err(error) => {
                        if matches!(error, Error::MeshPermission) {
                            self.mesh_permission_denied = true;
                        }
                        self.message = ui::quote_error(&entry.name, error);
                        self.message_quote = Some((entry.id, self.message.clone()));
                        draft.quote_error = Some(self.message.clone());
                        draft.inspector.push(&self.message, true);
                    }
                }
                return;
            }
        }
        log::info!("import fee: answer {request} no longer asked for, dropped");
        if let Ok(quote) = result {
            self.discarded_quotes.push(quote.token);
        }
    }
}
