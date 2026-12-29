// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/daeexport.cpp
//     Copyright (C) 2013 Latif Khalifa
//     Authors: Latif Khalifa, Cinder Biscuits
//     originally LGPL 2.1 or later
//   newview/fsexportperms.cpp
//     Copyright (C) 2013 Cinder Biscuits
//     Authors: Cinder Biscuits
//     originally LGPL 2.1 or later
//   newview/lfsimfeaturehandler.cpp, newview/lfsimfeaturehandler.h
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//   newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Object › Save as › Collada / OBJ / glTF on the app's side: the window
//! opened on the menu's selection, the rights read again as properties,
//! shapes and texture comments arrive, then Save as: the file dialog, the
//! shapes gathered and the file written on a worker, the textures beside it
//! (or inside it, for glTF).
//! Port of ColladaExportFloater (indra/newview/daeexport.cpp, Latif Khalifa
//! and Cinder Biscuits, LGPL 2.1); the rules are in `build/export/`.

use super::App;
use crate::build::export::gather::{self, PrimInput, UploadedSculpt, Waiting};
use crate::build::export::rights::{self, Context};
use crate::build::export::storage::{Storage, Stored};
use crate::build::export::textures::{Saved, TexturePermit, TextureSaver};
use crate::build::export::{Format, ImageFormat, Settings, TextureFiles, collada, gltf, model, obj, sidecar};
use crate::build::ui::export::{Action, Progress, Summary};
use crate::scene::jobs::Jobs;
use crate::scene::meshes::{MaterialStatus, MaterialStreamer, render_material};
use crate::scene::textures::{EXPORT_TRANSFERS, PreviewSource, TextureStreamer};
use crate::world::inventory::actions::ExportGrid;
use crate::world::objects::{ObjKey, Object};
use aurora_assets::material::{PbrMaterial, PbrOverride};
use aurora_net::fetch::MAX_EXPORT_ORIGINAL_BYTES;
use crossbeam_channel::{Receiver, Sender};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How often the window reads the rights again while it is open.
const REFRESH: Duration = Duration::from_millis(250);
/// A prim's properties are asked again after this.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// Bound the demand for a texture and the worker's read independently.
const COMMENT_WAIT: Duration = Duration::from_secs(15);
/// The shapes not held by then are left out of the file.
const SHAPES_WAIT: Duration = Duration::from_secs(30);
/// A face's PBR material not loaded by then is written with its texture
/// entry, as the other formats do.
const MATERIAL_WAIT: Duration = Duration::from_secs(15);

/// The export's state on the app's side.
#[derive(Default)]
pub(super) struct Job {
    /// The prims of the menu's selection, the first root first.
    prims: Vec<gather::Target>,
    /// Those the rights allow, as of the last refresh.
    allowed: Vec<gather::Selection>,
    /// The textures we may save and their file names.
    files: Vec<(Uuid, String)>,
    permits: HashMap<Uuid, TexturePermit>,
    /// What Save offered to the user, minus what reached the writer.
    missing: Missing,
    /// The textures the rights take out of the allowed PBR materials.
    withheld: HashSet<Uuid>,
    /// The allowed PBR materials that cannot be read, or did not come in
    /// time: their faces keep their texture and colour.
    unread_materials: HashSet<Uuid>,
    /// Texture and sculpt map uploaders read from their J2C comments, or as
    /// their records name them (None: not us, or not read in time).
    comments: HashMap<Uuid, Option<Upload>>,
    reading: HashMap<Uuid, CommentRead>,
    /// Superseded receivers can still hold entire originals. Retire them
    /// together at the end of this frame's dispatch.
    retired: Vec<CommentRead>,
    /// Only ids wait here. Take resident buffers when a worker is available.
    pending: VecDeque<ReadTask>,
    /// Only a still-eligible mesh whose uploader is unknown holds Save open.
    waiting_mesh: bool,
    /// A PBR material the file may hold is still loading (glTF).
    waiting_material: bool,
    /// When Save began to verify the selection again.
    saving: Option<Instant>,
    storage: Option<Arc<Storage>>,
    asked: HashMap<ObjKey, Instant>,
    refreshed: Option<Instant>,
    stage: Stage,
}

#[derive(Default)]
struct Missing {
    shapes: HashSet<Uuid>,
    textures: HashSet<Uuid>,
    materials: HashSet<Uuid>,
}

impl Missing {
    fn offered(allowed: &[gather::Selection], files: &[(Uuid, String)]) -> Self {
        Self {
            shapes: allowed.iter().map(|s| s.object).collect(),
            textures: files.iter().map(|(id, _)| *id).collect(),
            materials: HashSet::new(),
        }
    }

    fn gathered(&mut self, object: Uuid, present: bool) {
        if present {
            self.shapes.remove(&object);
        } else {
            // A newly eligible shape can also time out during gathering.
            self.shapes.insert(object);
        }
    }

    fn writing(&mut self, files: &TextureFiles, save_textures: bool) {
        self.textures.retain(|id| save_textures && !files.names.contains_key(id));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verification {
    Preview,
    Save,
    /// No new requests. Finish only work that was available by the deadline.
    Drain,
    Final,
}

/// The window only needs an uploader, and takes the one that a texture's record
/// names. Save reads the file itself, afresh after the dialog, and keeps
/// exactly what the worker checked, including cache hits.
struct Upload {
    uploader: Uuid,
    original: Option<Arc<Stored>>,
    sculpt: SculptPixels,
}

/// A face can be verified before an object using the same map becomes
/// known. Preparing geometry never grants or revokes the face's permission.
enum SculptPixels {
    NotRequested,
    Ready(Arc<UploadedSculpt>),
    Failed,
}

impl SculptPixels {
    fn decode(bytes: &[u8], storage: &Storage) -> Self {
        let Ok(image) = aurora_assets::j2k::decode_export_original(bytes) else {
            return Self::Failed;
        };
        let Ok(pixels) = storage.store(Arc::new(image.data)) else {
            log::warn!("object export: could not retain verified sculpt pixels");
            return Self::Failed;
        };
        Self::Ready(Arc::new(UploadedSculpt {
            width: image.width,
            height: image.height,
            components: image.components,
            pixels,
        }))
    }
}

type CommentResult = Result<Option<Upload>, ()>;

impl Upload {
    fn from_source(
        source: PreviewSource,
        cache_dir: Option<PathBuf>,
        id: Uuid,
        storage: Option<&Storage>,
        sculpt: bool,
        agent: Uuid,
    ) -> CommentResult {
        let bytes = if let Some(dir) = cache_dir {
            // The disk may keep no more of a texture than its record, which
            // names the uploader that its file did. That refuses it at once,
            // and is enough for the window. Nothing is written on its word:
            // Save goes on to the file, fetched when it is not there.
            if let Some(by) = source.recorded(&id) {
                if by.uploader != Some(agent) {
                    return Ok(None);
                }
                if storage.is_none() {
                    return Ok(Some(Self {
                        uploader: agent,
                        original: None,
                        sculpt: SculptPixels::NotRequested,
                    }));
                }
            }
            let original = source.with_files(&dir, &id).original(&id, MAX_EXPORT_ORIGINAL_BYTES);
            Arc::new(original.ok_or(())?)
        } else {
            source.bytes
        };
        Ok(Self::read(bytes, storage, sculpt, agent))
    }

    fn read(bytes: Arc<Vec<u8>>, storage: Option<&Storage>, sculpt: bool, agent: Uuid) -> Option<Self> {
        if bytes.len() > MAX_EXPORT_ORIGINAL_BYTES {
            return None;
        }
        let stream = aurora_assets::j2k::locate_codestream(&bytes)?;
        if !stream.starts_with(&[0xff, 0x4f]) {
            return None;
        }
        let uploader = crate::ui::texture_library::texture_view::metadata(stream).uploader?;
        if uploader != agent {
            return None;
        }
        let mut upload = Self {
            uploader,
            original: None,
            sculpt: SculptPixels::NotRequested,
        };
        if let Some(storage) = storage {
            upload.original = Some(
                storage
                    .store(bytes.clone())
                    .inspect_err(|e| log::warn!("object export: {e}"))
                    .ok()?,
            );
            if sculpt {
                upload.sculpt = SculptPixels::decode(&bytes, storage);
            }
        }
        Some(upload)
    }
}

enum ReadTask {
    Check { id: Uuid, sculpt: bool },
    Decode(Uuid),
}

enum CommentRead {
    Waiting(Instant),
    /// Full file missing on disk, or only a prefix in memory.
    Original {
        since: Instant,
        epoch: u32,
        reply: Option<(u64, Receiver<Vec<u8>>)>,
    },
    /// Stop asking for the image. A refresh can hide a readable source
    /// longer than COMMENT_WAIT, so its eventual arrival still counts.
    Deferred,
    /// A cache-only preview is still readable. Wait for actual bytes
    /// before retrying a failed original request.
    DeferredOriginal,
    /// Decode from the retained original, never from a fresh UUID lookup.
    Sculpt(Receiver<SculptPixels>),
    Worker {
        since: Instant,
        epoch: u32,
        partial: bool,
        reply: Receiver<CommentResult>,
    },
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Choosing(Receiver<Option<PathBuf>>),
    Verifying {
        path: PathBuf,
        since: Instant,
    },
    Gathering {
        path: PathBuf,
        since: Instant,
        inputs: HashMap<ObjKey, PrimInput>,
    },
    Writing {
        path: PathBuf,
        reply: Receiver<WriterEvent>,
        saved: Sender<Saved>,
    },
    Textures {
        path: PathBuf,
        reply: Receiver<WriterEvent>,
        saver: Box<TextureSaver>,
        saved: Sender<Saved>,
    },
}

enum WriterEvent {
    Textures(Box<TextureSaver>),
    Done(Result<Missing, String>),
}

/// Owned by the dedicated export thread. The frame only polls texture
/// jobs and sends back the ids that actually reached their destinations.
struct ModelWriter {
    settings: Settings,
    header: collada::Header,
    files: Vec<(Uuid, String)>,
    permits: HashMap<Uuid, TexturePermit>,
    missing: Missing,
    /// The textures taken out of the faces' PBR materials: one of them
    /// offered in the window is missing from the file, whatever else its
    /// face does without.
    withheld: HashSet<Uuid>,
}

impl ModelWriter {
    fn write(
        mut self,
        target: &Path,
        generated: impl IntoIterator<Item = (Uuid, std::io::Result<model::SourcePrim>)>,
        save: impl FnOnce(TextureSaver) -> Result<Saved, String>,
    ) -> Result<Missing, String> {
        let mut prims = Vec::new();
        for (object, result) in generated {
            self.missing.gathered(object, result.is_ok());
            match result {
                Ok(prim) => prims.push(prim),
                Err(e) => log::warn!("object export: leaving out an unreadable shape: {e}"),
            }
        }
        if prims.is_empty() {
            return Err("no shapes available".into());
        }
        let model = model::build(&prims, &self.settings);
        let mut used = HashSet::new();
        if self.settings.textures {
            // a PBR face draws its material's textures, not its entry's
            for m in &model.materials {
                match &m.pbr {
                    Some(pbr) => used.extend(pbr.textures()),
                    None => {
                        used.insert(m.texture);
                    }
                }
            }
            // A face skipped by the model needs no image. Only discount
            // faces we actually gathered so a lost prim still gets reported.
            for face in prims.iter().flat_map(|p| &p.faces) {
                let pbr = face.pbr.iter().flat_map(|pbr| pbr.textures());
                for id in pbr
                    .chain([face.te.texture])
                    .filter(|id| !used.contains(id) && !self.withheld.contains(id))
                {
                    self.missing.textures.remove(&id);
                }
            }
        }
        drop(prims);
        let glb = self.settings.format == Format::Gltf;
        // a glTF file holds its textures, always as PNG
        let format = if glb { ImageFormat::Png } else { self.settings.texture_format };
        let mut files = TextureFiles::new(self.files.into_iter().filter(|(id, _)| used.contains(id)), format);
        let material = sidecar::plan(target, self.settings.format, &mut files).map_err(|e| e.to_string())?;
        let mut embedded = HashMap::new();
        if !files.names.is_empty() {
            // A stale file at this path cannot stand in for a failed decode.
            // Keep the exact assigned names, including any collision suffixes.
            self.missing.textures.extend(files.names.keys().copied());
            let saver = if glb {
                TextureSaver::embed(&files, self.permits)
            } else {
                TextureSaver::new(&files, target, format, self.permits)
            };
            let saved = save(saver)?;
            files.names.retain(|id, _| saved.written.contains(id));
            embedded = saved.embedded;
        }
        self.missing.writing(&files, self.settings.textures);
        let result = match material {
            None if glb => gltf::write_glb(&model, &files, &embedded, &self.settings, &self.header.tool)
                .and_then(|bytes| crate::atomic_file::write(target, &bytes)),
            None => {
                let text = collada::write(&model, &files, &self.settings, &self.header);
                crate::atomic_file::write(target, text.as_bytes())
            }
            Some(mtl) => {
                let mtl_name = mtl.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                sidecar::write(&mtl, obj::write_mtl(&model, &files, &self.settings, &self.header.tool).as_bytes())
                    .and_then(|()| crate::atomic_file::write(target, obj::write_obj(&model, &mtl_name, &self.header.tool).as_bytes()))
            }
        };
        result.map_err(|e| e.to_string())?;
        log::info!(
            "object export: {} prims, {} triangles, {} materials",
            model.prims.len(),
            model.triangles(),
            model.materials.len()
        );
        Ok(self.missing)
    }
}

impl Job {
    fn ready_original(read: &CommentRead) -> bool {
        matches!(read, CommentRead::Original { reply: Some((_, rx)), .. } if !rx.is_empty())
    }

    fn can_finish(read: &CommentRead) -> bool {
        matches!(read, CommentRead::Worker { .. } | CommentRead::Sculpt(_)) || Self::ready_original(read)
    }

    /// Also count replies already delivered but not yet handed to a worker.
    /// The scene independently counts abandoned transfers until completion.
    fn original_slots(&self) -> usize {
        EXPORT_TRANSFERS.saturating_sub(
            self.reading
                .values()
                .filter(|read| matches!(read, CommentRead::Original { reply: Some(_), .. }))
                .count(),
        )
    }

    fn verifying(&self) -> bool {
        self.waiting_mesh
            || self.waiting_material
            || !self.pending.is_empty()
            || self
                .reading
                .values()
                .any(|r| !matches!(r, CommentRead::Deferred | CommentRead::DeferredOriginal))
    }

    pub(super) fn wanted_images(&mut self) -> impl Iterator<Item = Uuid> + '_ {
        let saving = match &mut self.stage {
            Stage::Textures { saver, .. } => Some(saver.wanted_images.drain()),
            _ => None,
        };
        saving.into_iter().flatten()
    }

    fn start_comment_read(
        &mut self,
        id: Uuid,
        now: Instant,
        textures: &TextureStreamer,
        wanted: &mut HashSet<Uuid>,
        save: bool,
    ) -> Option<(PreviewSource, crossbeam_channel::Sender<CommentResult>)> {
        if self.comments.contains_key(&id) || matches!(self.reading.get(&id), Some(CommentRead::Worker { .. })) {
            return None;
        }
        let mut source = textures.preview_source_unnamed(&id);
        let epoch = textures.readable_epoch(&id);
        let complete = textures.export_complete(&id);
        if let Some(CommentRead::Original {
            epoch: requested,
            reply: Some(_),
            ..
        }) = self.reading.get(&id)
            && (epoch != Some(*requested) || complete || source.local.is_some() || source.procedural)
        {
            self.retired.extend(self.reading.remove(&id));
        }
        if source.local.is_some() || source.procedural {
            self.reading.remove(&id);
            self.comments.insert(id, None);
            return None;
        }
        let Some(epoch) = epoch else {
            self.reading.entry(id).or_insert(CommentRead::Waiting(now));
            wanted.insert(id);
            return None;
        };
        let mut partial = !source.bytes.is_empty() && !complete;
        // A worker slot can open between refreshes, after the source changed.
        if let Some(CommentRead::Original {
            epoch: requested, reply, ..
        }) = self.reading.get(&id)
            && *requested == epoch
            && !complete
        {
            match reply.as_ref()?.1.try_recv() {
                Ok(bytes) => {
                    source.bytes = Arc::new(bytes);
                    partial = false;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return None,
                Err(_) => {
                    self.comments.insert(id, None);
                    self.reading.insert(id, CommentRead::DeferredOriginal);
                    return None;
                }
            }
        } else if partial && source.has_record(&id) {
            // It was made from the whole header, which this prefix may cut.
            source.bytes = Arc::default();
            partial = false;
        } else if save && partial {
            self.reading.insert(
                id,
                CommentRead::Original {
                    since: now,
                    epoch,
                    reply: None,
                },
            );
            return None;
        }
        let (tx, reply) = crossbeam_channel::bounded(1);
        self.reading.insert(
            id,
            CommentRead::Worker {
                since: now,
                epoch,
                partial,
                reply,
            },
        );
        Some((source, tx))
    }

    fn start_sculpt(&mut self, id: Uuid) -> Option<(Arc<Stored>, crossbeam_channel::Sender<SculptPixels>)> {
        let upload = self.comments.get(&id)?.as_ref()?;
        if !matches!(upload.sculpt, SculptPixels::NotRequested) || self.reading.contains_key(&id) {
            return None;
        }
        let original = upload.original.as_ref()?.clone();
        let (tx, reply) = crossbeam_channel::bounded(1);
        self.reading.insert(id, CommentRead::Sculpt(reply));
        Some((original, tx))
    }

    fn collect_comments(&mut self, now: Instant, textures: &TextureStreamer) {
        self.reading.retain(|id, read| {
            match read {
                CommentRead::Sculpt(reply) => {
                    let pixels = match reply.try_recv() {
                        Ok(pixels) => pixels,
                        Err(crossbeam_channel::TryRecvError::Empty) => return true,
                        Err(_) => SculptPixels::Failed,
                    };
                    if let Some(Some(upload)) = self.comments.get_mut(id) {
                        upload.sculpt = pixels;
                    }
                    return false;
                }
                CommentRead::Waiting(since) => {
                    if now.duration_since(*since) > COMMENT_WAIT && textures.readable_epoch(id).is_none() {
                        // Let the inventory rule decide without uploader evidence.
                        self.comments.insert(*id, None);
                        *read = CommentRead::Deferred;
                    }
                }
                CommentRead::Original { since, epoch, .. } => {
                    if textures.readable_epoch(id) != Some(*epoch) {
                        self.retired.push(std::mem::replace(read, CommentRead::Deferred));
                        return false;
                    }
                    if now.duration_since(*since) > SHAPES_WAIT && !textures.export_complete(id) && !Self::ready_original(read) {
                        self.comments.insert(*id, None);
                        *read = CommentRead::DeferredOriginal;
                    }
                }
                CommentRead::DeferredOriginal => {
                    if textures.export_complete(id) {
                        self.comments.remove(id);
                        return false;
                    }
                }
                CommentRead::Deferred => {
                    if textures.readable_epoch(id).is_some() {
                        // Both sculpt maps and face textures will ask for the comment again.
                        self.comments.remove(id);
                        return false;
                    }
                }
                CommentRead::Worker {
                    since,
                    epoch,
                    partial,
                    reply,
                } => {
                    // Never give the new source the old uploader's permissions.
                    if textures.readable_epoch(id) != Some(*epoch) {
                        self.retired.push(std::mem::replace(read, CommentRead::Deferred));
                        return false;
                    }
                    let uploader = match reply.try_recv() {
                        Ok(Ok(Some(upload))) => Some(upload),
                        Ok(Ok(None)) if !*partial => None,
                        // The preview prefix can end inside the COM marker.
                        Ok(Ok(None) | Err(())) => {
                            *read = CommentRead::Original {
                                since: now,
                                epoch: *epoch,
                                reply: None,
                            };
                            return true;
                        }
                        Err(crossbeam_channel::TryRecvError::Empty) if now.duration_since(*since) <= COMMENT_WAIT => return true,
                        Err(_) => None,
                    };
                    self.comments.insert(*id, uploader);
                    return false;
                }
            }
            true
        });
    }

    /// Preserve the menu selection on retry. Buffered originals and the
    /// temporary file's last handle are released off the frame thread.
    fn reset(&mut self, jobs: &Jobs) {
        let mut old = std::mem::take(self);
        self.prims = std::mem::take(&mut old.prims);
        self.asked = std::mem::take(&mut old.asked);
        jobs.discard(old);
    }

    fn begin_save(&mut self, path: PathBuf, now: Instant, jobs: &Jobs) -> Stage {
        let offered = Missing::offered(&self.allowed, &self.files);
        // Never promote the window's preliminary decision to an export.
        self.reset(jobs);
        self.missing = offered;
        self.storage = Some(Arc::default());
        self.saving = Some(now);
        Stage::Verifying { path, since: now }
    }

    /// A worker may have finished between the last refresh and the deadline.
    fn verification_step(&self, now: Instant, since: Instant) -> Option<Verification> {
        let elapsed = now.duration_since(since);
        if elapsed >= SHAPES_WAIT + COMMENT_WAIT {
            Some(Verification::Final)
        } else if elapsed >= SHAPES_WAIT {
            if !self.reading.values().any(Self::can_finish) {
                return Some(Verification::Final);
            }
            self.refreshed
                .is_none_or(|t| t < since + SHAPES_WAIT || now.duration_since(t) >= REFRESH)
                .then_some(Verification::Drain)
        } else if self.refreshed.is_none_or(|t| now.duration_since(t) >= REFRESH) {
            Some(Verification::Save)
        } else {
            None
        }
    }
}

impl App {
    /// The rules' grid: Second Life, or OpenSim with or without the
    /// region's export (LFSimFeatureHandler::exportPolicy).
    fn export_grid(&self) -> ExportGrid {
        if self.second_life() {
            ExportGrid::SecondLife
        } else {
            ExportGrid::OpenSim {
                export_supported: self.world.export_supported(),
            }
        }
    }

    /// Object.ExportCollada (FSObjectExportCollada), and its OBJ sibling:
    /// the window on the menu's selection.
    pub(super) fn open_object_export(&mut self, id: Uuid, format: Format) {
        let Some(idx) = self.world.objects.index_of_uuid(&id) else {
            return;
        };
        if self.object_export.progress.is_some() {
            crate::ui::widgets::open_floater(&self.egui_ctx, crate::build::ui::export::WINDOW, &mut self.object_export.open);
            return;
        }
        let prims = gather::prims_of(&self.build, &self.world, idx);
        let root = prims.first().and_then(|target| target.resolve(&self.world));
        let name = root
            .and_then(|o| self.object_export_props(o.full_id))
            .map(|p| p.name)
            .unwrap_or_default();
        self.scene.jobs.discard(std::mem::take(&mut self.object_export_job));
        self.object_export_job.prims = prims;
        if self.settings.build.export.format != format {
            self.settings.build.export.format = format;
            self.settings.save();
        }
        self.object_export.name = name;
        self.object_export.summary = Summary::default();
        self.object_export.notice = None;
        self.object_export.progress = None;
        crate::ui::widgets::open_floater(&self.egui_ctx, crate::build::ui::export::WINDOW, &mut self.object_export.open);
        self.refresh_object_export(Instant::now(), Verification::Preview);
    }

    /// The full properties of a prim, from the selection or the menu's.
    fn object_export_props(&self, id: Uuid) -> Option<aurora_net::build::ObjectProps> {
        self.build
            .props
            .get(&id)
            .filter(|p| p.full)
            .or_else(|| self.interactions.props.get(&id).filter(|p| p.full))
            .cloned()
    }

    pub(super) fn object_export_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if !self.object_export.open && self.object_export.progress.is_none() {
            return;
        }
        let now = Instant::now();
        if self.object_export.progress.is_none() {
            if self.object_export_job.refreshed.is_none_or(|t| now.duration_since(t) >= REFRESH) {
                self.refresh_object_export(now, Verification::Preview);
            } else {
                self.poll_export_reads(now);
            }
        }
        self.advance_object_export(ctx, now);
        let mut settings = self.settings.build.export.clone();
        let action = self.object_export.show(ctx, p, &mut settings, &self.ui_images);
        if settings != self.settings.build.export {
            self.settings.build.export = settings;
            self.settings.save();
        }
        if action == Some(Action::Save) {
            self.object_export_choose_file(ctx);
        } else if !self.object_export.open && self.object_export.progress.is_none() {
            // Drop pending receivers too. A late original can be several MB.
            self.scene.jobs.discard(std::mem::take(&mut self.object_export_job));
            self.cancel_unused_originals();
        }
    }

    pub(super) fn cancel_unused_originals(&mut self) {
        let reads = &self.object_export_job.reading;
        self.scene.export_originals.cancel_unused(
            |key| {
                reads
                    .values()
                    .any(|r| matches!(r, CommentRead::Original { reply: Some((k, _)), .. } if *k == key))
            },
            |key| self.net.fetcher.cancel(key),
        );
    }

    /// ColladaExportFloater::addSelectedObjects and updateTextureInfo: the
    /// prims and textures the rules let through, asking what is missing.
    fn refresh_object_export(&mut self, now: Instant, phase: Verification) {
        let save = phase != Verification::Preview;
        let job = &mut self.object_export_job;
        job.refreshed = Some(now);
        job.collect_comments(now, &self.scene.textures);
        let grid = self.export_grid();
        // the PBR materials of the faces as drawn: only glTF writes them
        let gltf = self.settings.build.export.format == Format::Gltf;
        let mut drawn: HashMap<ObjKey, Vec<FacePbr>> = HashMap::new();
        if gltf {
            for target in &self.object_export_job.prims {
                if let Some(o) = target.resolve(&self.world) {
                    let overrides = self.world.gltf_overrides.get(&o.key).map(|o| &o[..]);
                    drawn.insert(o.key, face_pbr(o, overrides, &mut self.scene.materials));
                }
            }
        }
        let props = |id: Uuid| self.object_export_props(id);
        // every texture and sculpt map of the selection, its items read in
        // one pass of the inventory
        let assets: HashSet<Uuid> = self
            .object_export_job
            .prims
            .iter()
            .filter_map(|target| target.resolve(&self.world))
            .flat_map(|o| {
                let map = o.volume.sculpt.filter(|s| !s.is_mesh()).map(|s| s.texture);
                let faces = o.te.iter().flat_map(|te| te.faces.iter().map(|f| f.texture));
                let materials = o.extra.render_materials.iter().map(|(_, id)| *id);
                map.into_iter().chain(faces).chain(materials)
            })
            .chain(drawn.values().flatten().flat_map(FacePbr::textures))
            .collect();
        let cx = Context::new(self.world.agent_id, grid, &self.world.inventory, &assets);
        let mut total = 0;
        let mut waiting = false;
        let mut allowed = Vec::new();
        let mut maps = HashSet::new();
        let mut decode = HashSet::new();
        let mut meshes = HashSet::new();
        let mut ask = Vec::new();
        for target in &self.object_export_job.prims {
            let Some(o) = target.resolve(&self.world) else { continue };
            let comment = |id| self.object_export_job.comments.get(&id).map(|c| c.as_ref().map(|u| u.uploader));
            let Some(facts) = gather::facts(o, &self.scene, &props, &cx, comment) else {
                continue;
            };
            total += 1;
            let facts = match facts {
                Ok(facts) => facts,
                Err(reason) => {
                    waiting = true;
                    match reason {
                        Waiting::Properties => ask.push(o.key),
                        Waiting::Sculpt | Waiting::Mesh => {
                            if let Some(s) = o.volume.sculpt {
                                if s.is_mesh() {
                                    meshes.insert(s.texture);
                                } else {
                                    maps.insert(s.texture);
                                }
                            }
                        }
                    }
                    continue;
                }
            };
            if rights::prim(&cx, &facts) {
                let uploaded = match facts.shape {
                    rights::Shape::Sculpt { map, uploader: Some(_) } if save => {
                        let Some(upload) = self.object_export_job.comments.get(&map).and_then(Option::as_ref) else {
                            continue;
                        };
                        match &upload.sculpt {
                            SculptPixels::Ready(pixels) => Some(pixels.clone()),
                            SculptPixels::NotRequested => {
                                decode.insert(map);
                                continue;
                            }
                            SculptPixels::Failed => continue,
                        }
                    }
                    _ => None,
                };
                let mesh_creator =
                    (grid == ExportGrid::SecondLife && matches!(facts.shape, rights::Shape::Mesh { .. })).then_some(cx.agent);
                allowed.push(gather::Selection::new(o, uploaded, mesh_creator));
            }
        }
        // the PBR materials of the prims we may export, and the name each is
        // written under when the rights of its item and of a prim that has
        // it let it be; a prim that does not give its materials (a creation
        // of ours that came back restricted) keeps its texture and colour
        let mut materials: HashMap<Uuid, Option<String>> = HashMap::new();
        for selected in &allowed {
            let index = self.world.objects.index_of(&selected.key);
            let Some((i, o)) = index.and_then(|i| Some((i, self.world.objects.get(i)?))) else {
                continue;
            };
            let gives = self.build.object_exports_materials(&self.world, i);
            if !gives {
                drawn.remove(&selected.key);
            }
            for (face, id) in &o.extra.render_materials {
                if !id.is_nil() && usize::from(*face) < selected.face_count() {
                    let name = materials.entry(*id).or_default();
                    if gives && name.is_none() {
                        *name = rights::material(&cx, *id);
                    }
                }
            }
        }
        let named = |id: &Uuid| materials.get(id).and_then(Option::as_ref);
        // the textures of the prims we may export (updateTextureInfo)
        let mut textures: HashSet<Uuid> = allowed.iter().flat_map(|s| s.faces().map(|f| f.texture)).collect();
        for selected in &allowed {
            let faces = drawn.get(&selected.key).into_iter().flatten();
            for face in faces.filter(|f| f.face < selected.face_count() && named(&f.asset).is_some()) {
                textures.extend(face.textures());
            }
        }
        let mut files = Vec::new();
        let mut permits = HashMap::new();
        let mut unread = HashSet::new();
        for id in &textures {
            if save && !self.settings.build.export.textures {
                break;
            }
            let upload = if cx.needs_comment(*id, false) {
                let Some(comment) = self.object_export_job.comments.get(id) else {
                    unread.insert(*id);
                    continue;
                };
                comment.as_ref()
            } else {
                None
            };
            if let Some(name) = rights::texture(&cx, *id, upload.map(|u| u.uploader)) {
                if save {
                    let permit = match upload {
                        Some(u) => {
                            let Some(original) = &u.original else { continue };
                            TexturePermit::Upload(original.clone())
                        }
                        None => TexturePermit::Inventory,
                    };
                    permits.insert(*id, permit);
                }
                files.push((*id, name));
            }
        }
        // each PBR face written with its material, less the textures the
        // rights keep out of the file
        let waited = self.object_export_job.saving.is_none_or(|t| now.duration_since(t) > MATERIAL_WAIT);
        let mut waiting_material = false;
        let mut withheld = HashSet::new();
        let mut unread_materials = HashSet::new();
        // (a map asks more than a face's own texture: `rights::material_map`)
        let written: HashSet<Uuid> = files
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| rights::material_map(&cx, *id))
            .collect();
        for selected in &mut allowed {
            for face in drawn.remove(&selected.key).into_iter().flatten() {
                let Some(name) = named(&face.asset) else { continue };
                waiting_material |= face.pending && face.face < selected.face_count() && !waited;
                withheld.extend(face.textures().filter(|id| !written.contains(id)));
                if let Some(material) = face.material {
                    let pbr = model::Pbr {
                        name: name.clone(),
                        material: with_textures(material, &written),
                    };
                    selected.set_pbr(face.face, pbr);
                } else if face.face < selected.face_count() {
                    unread_materials.insert(face.asset);
                }
            }
        }
        let summary = Summary {
            total,
            allowed: allowed.len(),
            materials_total: materials.len(),
            materials: materials.values().filter(|m| m.is_some()).count(),
            waiting,
            textures_total: textures.len(),
            textures: {
                let names = TextureFiles::new(files.clone(), self.settings.build.export.texture_format);
                let mut list: Vec<(Uuid, String)> = names.names.into_iter().collect();
                list.sort_by(|a, b| a.1.cmp(&b.1));
                list
            },
        };
        self.object_export.summary = summary;
        // the root's name once its properties are here (NameText)
        if self.object_export.name.is_empty()
            && let Some(name) = self
                .object_export_job
                .prims
                .first()
                .and_then(|target| target.resolve(&self.world))
                .and_then(|o| self.object_export_props(o.full_id))
                .map(|p| p.name)
        {
            self.object_export.name = name;
        }
        let job = &mut self.object_export_job;
        job.allowed = allowed;
        job.files = files;
        job.permits = permits;
        job.waiting_mesh = !meshes.is_empty() && phase == Verification::Save;
        job.waiting_material = waiting_material && phase == Verification::Save;
        job.withheld = withheld;
        job.unread_materials = unread_materials;
        job.pending.clear();
        // The last pass consumes buffered replies and rebuilds the selection
        // without submitting work that would be discarded immediately.
        if phase == Verification::Final {
            return;
        }
        // A removed face, a changed sculpt or a newly qualifying item
        // must not hold up the remaining selection until the deadline.
        let draining = phase == Verification::Drain;
        job.retired.extend(
            job.reading
                .extract_if(|id, read| {
                    if draining && !Job::can_finish(read) {
                        return true;
                    }
                    match read {
                        CommentRead::Sculpt(_) => !decode.contains(id),
                        _ => !maps.contains(id) && !unread.contains(id) && !job.comments.contains_key(id),
                    }
                })
                .map(|(_, read)| read),
        );
        job.pending.extend(decode.into_iter().map(ReadTask::Decode));
        job.pending.extend(
            maps.union(&unread)
                .filter(|id| !draining || job.reading.get(*id).is_some_and(Job::ready_original))
                .map(|&id| ReadTask::Check {
                    id,
                    sculpt: maps.contains(&id),
                }),
        );
        self.cancel_unused_originals();
        if draining {
            self.poll_export_reads(now);
            return;
        }
        for id in meshes {
            self.scene.meshes.want(id, 3);
        }
        if !self.demo {
            let job = &mut self.object_export_job;
            let slots = job.original_slots();
            let requests = job.reading.iter_mut().filter_map(|(&id, read)| match read {
                CommentRead::Original { reply, .. } if reply.is_none() && !self.scene.textures.export_complete(&id) => Some((id, reply)),
                _ => None,
            });
            for (id, reply) in requests.take(slots) {
                let Some(base) = self.world.viewer_asset_url() else { break };
                let Some((request, rx)) = self.scene.export_originals.request(&base, id) else {
                    break;
                };
                *reply = Some((request.key, rx));
                self.net.fetcher.request(request);
            }
        }
        self.poll_export_reads(now);
        for key in ask {
            let again = self
                .object_export_job
                .asked
                .get(&key)
                .is_none_or(|t| now.duration_since(*t) >= ASK_AGAIN);
            if again {
                self.object_export_job.asked.insert(key, now);
                for command in self.build.prim_properties_query(&self.world, key) {
                    self.send(command);
                }
            }
        }
    }

    /// Dispatch between inventory refreshes. Reserve before pinning any
    /// resident bytes. Closing the window cannot recycle a busy worker.
    fn poll_export_reads(&mut self, now: Instant) {
        static BUSY: LazyLock<Arc<AtomicU64>> = LazyLock::new(Arc::default);
        let job = &mut self.object_export_job;
        let textures = &self.scene.textures;
        // Poll outstanding replies once per frame, even between inventory
        // refreshes. An empty receiver goes to the back without holding a slot.
        for _ in 0..job.pending.len() {
            let Some(slot) = crate::cache::Reservation::claim(&BUSY, 1, 3) else {
                break;
            };
            match job.pending.pop_front().expect("nonempty pending reads") {
                ReadTask::Check { id, sculpt } => {
                    let Some((source, tx)) =
                        job.start_comment_read(id, now, textures, &mut self.object_export.wanted_images, job.storage.is_some())
                    else {
                        if matches!(job.reading.get(&id), Some(CommentRead::Original { reply: Some(_), .. })) {
                            job.pending.push_back(ReadTask::Check { id, sculpt });
                        }
                        continue;
                    };
                    let cache_dir = source.bytes.is_empty().then(|| textures.cache_dir().to_owned());
                    let wake = self.egui_ctx.clone();
                    let agent = self.world.agent_id;
                    let storage = job.storage.clone();
                    self.scene.jobs.execute(move || {
                        let result = Upload::from_source(source, cache_dir, id, storage.as_deref(), sculpt, agent);
                        let _ = tx.send(result);
                        drop(slot);
                        wake.request_repaint();
                    });
                }
                ReadTask::Decode(id) => {
                    let Some(storage) = job.storage.clone() else { continue };
                    let Some((original, tx)) = job.start_sculpt(id) else { continue };
                    let wake = self.egui_ctx.clone();
                    self.scene.jobs.execute(move || {
                        let result = original
                            .read()
                            .map_or(SculptPixels::Failed, |bytes| SculptPixels::decode(&bytes, &storage));
                        let _ = tx.send(result);
                        drop(slot);
                        wake.request_repaint();
                    });
                }
            }
        }
        if !job.retired.is_empty() {
            self.scene.jobs.discard(std::mem::take(&mut job.retired));
        }
    }

    /// onClickExport: the file dialog, off the frame thread.
    fn object_export_choose_file(&mut self, ctx: &egui::Context) {
        if !matches!(self.object_export_job.stage, Stage::Idle) || self.object_export_job.allowed.is_empty() {
            return;
        }
        let format = self.settings.build.export.format;
        let name = format!("{}.{}", rights::file_stem(&self.object_export.name), format.extension());
        let (filter, title) = match format {
            Format::Collada => (
                aurora_i18n::tr!("object-export-collada-files"),
                aurora_i18n::tr!("object-export-collada"),
            ),
            Format::Obj => (aurora_i18n::tr!("object-export-obj-files"), aurora_i18n::tr!("object-export-obj")),
            Format::Gltf => (aurora_i18n::tr!("object-export-gltf-files"), aurora_i18n::tr!("object-export-gltf")),
        };
        let (filter, title) = (filter.to_owned(), title.to_owned());
        let (tx, rx) = crossbeam_channel::bounded(1);
        let wake = ctx.clone();
        let spawned = std::thread::Builder::new().name("object-export-dialog".into()).spawn(move || {
            let path = rfd::FileDialog::new()
                .set_title(title)
                .add_filter(filter, &[format.extension()])
                .set_file_name(name)
                .save_file();
            let _ = tx.send(path);
            wake.request_repaint();
        });
        if let Err(e) = spawned {
            log::warn!("object export: no file dialog: {e}");
            return;
        }
        self.object_export_job.stage = Stage::Choosing(rx);
        self.object_export.progress = Some(Progress::Choosing);
        self.object_export.notice = None;
    }

    /// The steps after the file is chosen, a little each frame.
    fn advance_object_export(&mut self, ctx: &egui::Context, now: Instant) {
        let stage = std::mem::take(&mut self.object_export_job.stage);
        self.object_export_job.stage = match stage {
            Stage::Idle => Stage::Idle,
            Stage::Choosing(rx) => match rx.try_recv() {
                Ok(Some(path)) => {
                    self.object_export.progress = Some(Progress::Writing);
                    self.object_export_job.begin_save(path, now, &self.scene.jobs)
                }
                Ok(None) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.object_export.progress = None;
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Empty) => Stage::Choosing(rx),
            },
            Stage::Verifying { path, since } => {
                let phase = self.object_export_job.verification_step(now, since);
                if let Some(phase) = phase {
                    self.refresh_object_export(now, phase);
                } else {
                    self.poll_export_reads(now);
                }
                if phase != Some(Verification::Final) && self.object_export_job.verifying() {
                    Stage::Verifying { path, since }
                } else if self.object_export_job.allowed.is_empty() {
                    self.object_export_done(&path, Err("no exportable shapes".into()));
                    Stage::Idle
                } else {
                    self.scene.jobs.discard(std::mem::take(&mut self.object_export_job.reading));
                    self.cancel_unused_originals();
                    Stage::Gathering {
                        path,
                        since: now,
                        inputs: HashMap::new(),
                    }
                }
            }
            Stage::Gathering { path, since, mut inputs } => {
                let rigging = self.settings.build.export.format == Format::Gltf;
                for selected in &self.object_export_job.allowed {
                    if inputs.contains_key(&selected.key) {
                        continue;
                    }
                    if let Ok(input) = gather::input(&self.world, &mut self.scene, selected, rigging, now) {
                        inputs.insert(selected.key, input);
                    }
                }
                let complete = inputs.len() == self.object_export_job.allowed.len();
                if complete || now.duration_since(since) > SHAPES_WAIT {
                    if !complete {
                        log::warn!(
                            "object export: {} of {} shapes not loaded in time, left out",
                            self.object_export_job.allowed.len() - inputs.len(),
                            self.object_export_job.allowed.len()
                        );
                    }
                    self.object_export_write(ctx, path, inputs)
                } else {
                    Stage::Gathering { path, since, inputs }
                }
            }
            Stage::Writing { path, reply, saved } => match reply.try_recv() {
                Ok(WriterEvent::Textures(saver)) => Stage::Textures { path, reply, saver, saved },
                Ok(WriterEvent::Done(result)) => {
                    self.object_export_done(&path, result);
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.object_export_done(&path, Err("stopped".into()));
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Empty) => Stage::Writing { path, reply, saved },
            },
            Stage::Textures {
                path,
                reply,
                mut saver,
                saved,
            } => {
                saver.poll(ctx, &mut self.scene, now);
                if saver.left() == 0 {
                    let _ = saved.try_send(saver.finish());
                    self.object_export.progress = Some(Progress::Writing);
                    Stage::Writing { path, reply, saved }
                } else {
                    self.object_export.progress = Some(Progress::Textures {
                        left: saver.left(),
                        total: saver.total,
                    });
                    Stage::Textures { path, reply, saver, saved }
                }
            }
        };
    }

    /// DAESaver::saveDAE and its OBJ and glTF siblings, on a worker: the
    /// shapes made at their highest detail, the model, the file(s).
    fn object_export_write(&mut self, ctx: &egui::Context, path: PathBuf, mut inputs: HashMap<ObjKey, PrimInput>) -> Stage {
        let settings: Settings = self.settings.build.export.clone();
        // the file's prims in the selection's order, the first root first
        let job = &mut self.object_export_job;
        let mut ordered = Vec::with_capacity(inputs.len());
        for selected in &job.allowed {
            if let Some(input) = inputs.remove(&selected.key) {
                ordered.push((selected.object, input));
            } else {
                job.missing.gathered(selected.object, false);
            }
        }
        job.missing.materials = std::mem::take(&mut job.unread_materials);
        if ordered.is_empty() {
            self.object_export_done(&path, Err("no shapes available".into()));
            return Stage::Idle;
        }
        let tool = format!("Aurora Viewer {}", aurora_version::version());
        let author = Some(self.world.own_name())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Unknown".into());
        let date = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let writer = ModelWriter {
            settings,
            header: collada::Header { author, tool, date },
            files: std::mem::take(&mut job.files),
            permits: std::mem::take(&mut job.permits),
            missing: std::mem::take(&mut job.missing),
            withheld: std::mem::take(&mut job.withheld),
        };
        job.reset(&self.scene.jobs);
        let (tx, rx) = crossbeam_channel::bounded(1);
        // The sender belongs to the stage even before it receives the saver,
        // so logout also wakes a writer whose request has not been polled.
        let (saved, files) = crossbeam_channel::bounded(1);
        let wake = ctx.clone();
        let target = path.clone();
        let spawned = std::thread::Builder::new().name("object-export".into()).spawn(move || {
            crate::scene::jobs::background_pool_thread();
            let (objects, inputs): (Vec<_>, Vec<_>) = ordered.into_iter().unzip();
            let generated = objects.into_iter().zip(gather::generate_all(inputs));
            let result = writer.write(&target, generated, |saver| {
                // Only this dedicated thread waits. Closing the session drops
                // the sender and prevents publication with an incomplete list.
                tx.send(WriterEvent::Textures(Box::new(saver))).map_err(|_| "export closed")?;
                wake.request_repaint();
                files.recv().map_err(|_| "texture export stopped".to_owned())
            });
            let _ = tx.send(WriterEvent::Done(result));
            wake.request_repaint();
        });
        if let Err(e) = spawned {
            self.object_export_done(&path, Err(e.to_string()));
            return Stage::Idle;
        }
        Stage::Writing { path, reply: rx, saved }
    }

    /// onTexturesSaved: ExportColladaSuccess or ExportColladaFailure, and
    /// the window closes after a success.
    fn object_export_done(&mut self, path: &Path, result: Result<Missing, String>) {
        use crate::world::notifications::{Data, Kind};
        self.object_export_job.reset(&self.scene.jobs);
        self.cancel_unused_originals();
        self.object_export.progress = None;
        let object = self.object_export.name.clone();
        let file = path.display().to_string();
        match result {
            Ok(missing) => {
                log::info!("object export: saved");
                let mut body = aurora_i18n::tr!("object-export-success", object = object.as_str(), file = file.as_str());
                if !missing.shapes.is_empty() {
                    body.push(' ');
                    body.push_str(&aurora_i18n::tr!("object-export-shapes-missing", count = missing.shapes.len()));
                }
                let missing_textures = missing.textures.len();
                if missing_textures > 0 {
                    body.push(' ');
                    body.push_str(&aurora_i18n::tr!("object-export-textures-missing", count = missing_textures));
                }
                if !missing.materials.is_empty() {
                    body.push(' ');
                    body.push_str(&aurora_i18n::tr!(
                        "object-export-materials-missing",
                        count = missing.materials.len()
                    ));
                }
                self.world
                    .notifications
                    .push(Kind::Info, aurora_i18n::tr!("object-export-title").to_owned(), body, Data::None);
                self.object_export.open = false;
            }
            Err(reason) => {
                log::warn!("object export failed: {reason}");
                let body = aurora_i18n::tr!("object-export-failure", object = object.as_str(), file = file.as_str());
                self.object_export.notice = Some(body.clone());
                self.world
                    .notifications
                    .push(Kind::Alert, aurora_i18n::tr!("object-export-title").to_owned(), body, Data::None);
            }
        }
    }
}

impl App {
    /// AURORA_DEMO_OBJECT_EXPORT (collada, obj or gltf): the garden lamp before us, then the window
    /// on it; with
    /// AURORA_DEMO_OBJECT_EXPORT_FILE, Save as to that file without the
    /// dialog.
    pub(super) fn object_export_demo_steps(&mut self) {
        use crate::demo::object_export as fixture;
        let Some(mode) = fixture::mode().filter(|_| self.demo) else {
            return;
        };
        let root = fixture::id(fixture::ROOT);
        match self.frame_count {
            // saved panels must not cover the lamp
            580 => {
                self.panels.chat = false;
                self.panels.people = false;
                self.panels.inventory = false;
                self.panels.minimap = false;
                self.panels.settings = false;
            }
            600 => {
                let forward = self.camera.forward().with_z(0.0).normalize_or(glam::Vec3::X);
                let side = glam::Vec3::new(forward.y, -forward.x, 0.0);
                let at = self.world.agent.position + forward * 3.5 + side * 1.4;
                let at = glam::Vec3::new(at.x, at.y, at.z - 0.6);
                for ev in fixture::events(at) {
                    self.world.apply(ev);
                }
                let parent = self.world.inventory.root;
                self.world.inventory.add_items(fixture::inventory_items(parent));
                for (id, material) in fixture::materials() {
                    self.scene.materials.insert(id, material);
                }
                log::info!("demo object export: lamp at {at:?}");
            }
            700 => {
                let format = match mode {
                    "obj" => Format::Obj,
                    "gltf" => Format::Gltf,
                    _ => Format::Collada,
                };
                self.open_object_export(root, format);
            }
            900 => {
                if let Some(path) = fixture::file()
                    && self.object_export.open
                    && matches!(self.object_export_job.stage, Stage::Idle)
                {
                    log::info!(
                        "demo object export: {}/{} prims, {}/{} textures, {}/{} PBR materials, saving",
                        self.object_export.summary.allowed,
                        self.object_export.summary.total,
                        self.object_export.summary.textures.len(),
                        self.object_export.summary.textures_total,
                        self.object_export.summary.materials,
                        self.object_export.summary.materials_total
                    );
                    self.object_export_job.stage = self.object_export_job.begin_save(path, Instant::now(), &self.scene.jobs);
                    self.object_export.progress = Some(Progress::Writing);
                }
            }
            _ => {}
        }
    }
}

/// A face's PBR material as drawn: the asset, its override on top.
struct FacePbr {
    face: usize,
    asset: Uuid,
    /// None while it loads (`pending`), or when it cannot be read.
    material: Option<PbrMaterial>,
    pending: bool,
}

impl FacePbr {
    fn textures(&self) -> impl Iterator<Item = Uuid> + use<> {
        let ids = self.material.as_ref().map(texture_slots);
        ids.into_iter().flatten().flatten().filter(|id| !id.is_nil())
    }
}

fn texture_slots(m: &PbrMaterial) -> [Option<Uuid>; 4] {
    [
        m.base_color_texture,
        m.normal_texture,
        m.metallic_roughness_texture,
        m.emissive_texture,
    ]
}

/// The PBR faces of `o`; a material not loaded yet is asked for. The
/// object's own materials, not a local one shown on this viewer only, as the
/// other formats leave local textures out (`gather::Selection`).
fn face_pbr(o: &Object, overrides: Option<&[(u8, PbrOverride)]>, streamer: &mut MaterialStreamer) -> Vec<FacePbr> {
    let faces = o.extra.render_materials.iter().filter(|(_, id)| !id.is_nil());
    faces
        .map(|(face, id)| {
            let status = streamer.resolve(id);
            let ov = overrides.and_then(|o| o.iter().find(|(f, _)| f == face).map(|(_, ov)| ov));
            FacePbr {
                face: usize::from(*face),
                asset: *id,
                material: matches!(status, MaterialStatus::Loaded(_)).then(|| render_material(&status, ov)),
                pending: matches!(status, MaterialStatus::Pending),
            }
        })
        .collect()
}

/// `material` with only the textures of `written`. The transparent texture
/// leaves its alpha, 0 everywhere, whether it is written or not (its pixels
/// may not be read in time): the face it hides stays hidden, in "Skip
/// transparent" (`model::skip_face`) and in the file.
fn with_textures(mut material: PbrMaterial, written: &HashSet<Uuid>) -> PbrMaterial {
    let clear = aurora_prim::te::TRANSPARENT_TEXTURE;
    if material.base_color_texture == Some(clear) {
        material.base_color_factor[3] = 0.0;
    }
    for slot in [
        &mut material.base_color_texture,
        &mut material.normal_texture,
        &mut material.metallic_roughness_texture,
        &mut material.emissive_texture,
    ] {
        *slot = slot.filter(|id| written.contains(id));
    }
    material
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::texture_pack::Bench;

    #[test]
    fn a_mesh_header_keeps_verification_open_but_cannot_extend_the_deadline() {
        let start = Instant::now();
        let mut job = Job {
            waiting_mesh: true,
            ..Default::default()
        };
        assert!(job.verifying());
        assert!(matches!(
            job.verification_step(start + SHAPES_WAIT, start),
            Some(Verification::Final)
        ));
        job.waiting_mesh = false;
        assert!(!job.verifying());
    }

    fn model_writer(format: Format) -> ModelWriter {
        ModelWriter {
            settings: Settings {
                format,
                textures: true,
                ..Default::default()
            },
            header: collada::Header {
                author: "Test".into(),
                tool: "Aurora".into(),
                date: "2026-12-19T00:00:00".into(),
            },
            files: Vec::new(),
            permits: HashMap::new(),
            missing: Missing::default(),
            withheld: HashSet::new(),
        }
    }

    fn textured_prim(ids: &[Uuid]) -> model::SourcePrim {
        model::SourcePrim {
            position: glam::Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            scale: glam::Vec3::ONE,
            faces: ids
                .iter()
                .map(|&texture| model::SourceFace {
                    positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                    normals: vec![[0., 0., 1.]; 3],
                    uvs: vec![[0., 0.], [1., 0.], [0., 1.]],
                    indices: vec![0, 1, 2],
                    te: aurora_prim::te::TextureFace {
                        texture,
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            skin: None,
        }
    }

    #[test]
    fn a_gltf_file_holds_its_checked_textures_and_writes_nothing_beside_it() {
        use crate::scene::{Scene, avatar::AvatarLibrary};
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let me = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("aurora-export-gltf-{me}"));
        std::fs::create_dir(&dir).unwrap();
        let mut scene = Scene::new(dir.clone(), Arc::new(AvatarLibrary::load()));
        let out = dir.join("out");
        std::fs::create_dir(&out).unwrap();
        // the name of an image already there is not changed: none is written
        std::fs::write(out.join("wood.png"), "previous image").unwrap();
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let mut writer = model_writer(Format::Gltf);
        writer.settings.texture_format = ImageFormat::Tga;
        let storage = Storage::default();
        for (id, name) in [(ids[0], "torn"), (ids[1], "wood")] {
            let mut data = texture(me, 52);
            if id == ids[0] {
                data.truncate(data.len() - 2);
            }
            writer.files.push((id, name.into()));
            writer
                .permits
                .insert(id, TexturePermit::Upload(storage.store(Arc::new(data)).unwrap()));
        }
        writer.missing = Missing::offered(&[], &writer.files);
        let path = out.join("model.glb");
        let missing = writer
            .write(&path, [(Uuid::new_v4(), Ok(textured_prim(&ids)))], |mut saver| {
                for _ in 0..2 {
                    saver.poll(&egui::Context::default(), &mut scene, Instant::now());
                }
                assert_eq!(saver.left(), 0);
                Ok(saver.finish())
            })
            .unwrap();
        assert_eq!(missing.textures, HashSet::from([ids[0]]));
        let bytes = std::fs::read(&path).unwrap();
        let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
        let images = doc["images"].as_array().unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(
            (images[0]["name"].as_str(), images[0]["mimeType"].as_str()),
            (Some("wood"), Some("image/png"))
        );
        assert_eq!(std::fs::read_to_string(out.join("wood.png")).unwrap(), "previous image");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The transparent texture, not saved, still hides the faces it hid.
    #[test]
    fn the_transparent_texture_left_out_keeps_the_face_transparent() {
        let clear = aurora_prim::te::TRANSPARENT_TEXTURE;
        let material = |base| PbrMaterial {
            base_color_texture: Some(base),
            alpha_mode: aurora_assets::material::AlphaMode::Blend,
            ..Default::default()
        };
        let skipped = |material| {
            let pbr = model::Pbr {
                name: "Clear".into(),
                material,
            };
            model::skip_face(
                &Settings {
                    skip_transparent: true,
                    ..Default::default()
                },
                &Default::default(),
                &Some(Arc::new(pbr)),
            )
        };
        let none = HashSet::new();
        assert!(skipped(with_textures(material(clear), &none)));
        assert!(skipped(with_textures(material(clear), &HashSet::from([clear]))));
        assert!(!skipped(with_textures(material(Uuid::from_u128(1)), &none)));
        // written or not: its pixels may still fail to be read
        let kept = with_textures(material(clear), &HashSet::from([clear]));
        assert_eq!(kept.base_color_factor[3], 0.0);
    }

    /// A PBR face in a glTF file asks for its material's textures, not its
    /// texture entry's, which is then not reported as missing.
    #[test]
    fn a_pbr_face_embeds_its_materials_textures_only() {
        let dir = std::env::temp_dir().join(format!("aurora-export-pbr-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let [entry, base, normal] = [1, 2, 3].map(Uuid::from_u128);
        let mut writer = model_writer(Format::Gltf);
        writer.files = vec![(entry, "entry".into()), (base, "steel".into())];
        writer.permits = HashMap::from([entry, base].map(|id| (id, TexturePermit::Inventory)));
        // offered in the window, then kept out by the checks of the save
        let offered = [writer.files.clone(), vec![(normal, "bumps".into())]].concat();
        writer.missing = Missing::offered(&[], &offered);
        writer.withheld = HashSet::from([normal]);
        let material = PbrMaterial {
            base_color_texture: Some(base),
            normal_texture: Some(normal),
            ..Default::default()
        };
        let written = writer.files.iter().map(|(id, _)| *id).collect();
        let material = with_textures(material, &written);
        assert_eq!(
            texture_slots(&material),
            [Some(base), None, None, None],
            "the rights keep the normal map out"
        );
        // the second face's own entry, unused too, is the normal map kept out
        let mut prim = textured_prim(&[entry, normal]);
        let pbr = Arc::new(model::Pbr {
            name: "Steel".into(),
            material,
        });
        for face in &mut prim.faces {
            face.pbr = Some(pbr.clone());
        }
        let path = dir.join("model.glb");
        let missing = writer
            .write(&path, [(Uuid::new_v4(), Ok(prim))], |saver| {
                assert_eq!(saver.left(), 1, "the base colour map alone");
                let image = gltf::Embedded {
                    png: vec![7; 8],
                    alpha: false,
                };
                Ok(Saved {
                    written: HashSet::from([base]),
                    embedded: HashMap::from([(base, image)]),
                })
            })
            .unwrap();
        assert_eq!(missing.textures, HashSet::from([normal]), "the entry's texture is not missed");
        let bytes = std::fs::read(&path).unwrap();
        let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
        assert_eq!(doc["materials"][0]["name"], "Steel");
        assert_eq!(doc["images"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn both_models_only_reference_successful_writes_and_keep_collision_suffixes() {
        use crate::build::export::ImageFormat;
        use crate::scene::{Scene, avatar::AvatarLibrary};
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let me = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("aurora-export-reuse-{me}"));
        std::fs::create_dir(&dir).unwrap();
        let mut scene = Scene::new(dir.clone(), Arc::new(AvatarLibrary::load()));
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let storage = Storage::disk_only();
        for format in [Format::Obj, Format::Collada] {
            for image in ImageFormat::ALL {
                let dir = dir.join(format!("{format:?}-{image:?}"));
                std::fs::create_dir(&dir).unwrap();
                let mut writer = model_writer(format);
                writer.settings.texture_format = image;
                let path = dir.join("model").with_extension(format.extension());
                let stale = dir.join("wood").with_extension(image.extension());
                std::fs::write(&path, "previous model").unwrap();
                std::fs::write(&stale, "previous image").unwrap();
                for id in ids {
                    let mut data = texture(me, 52);
                    if id == ids[0] {
                        data.truncate(data.len() - 2);
                    }
                    let upload = Upload::read(Arc::new(data), Some(&storage), false, me).unwrap();
                    writer.files.push((id, "wood".into()));
                    writer.permits.insert(id, TexturePermit::Upload(upload.original.unwrap()));
                }
                writer.missing = Missing::offered(&[], &writer.files);
                let lost = Uuid::new_v4();
                let generated = [
                    (lost, Err(std::io::Error::other("unreadable sculpt"))),
                    (Uuid::new_v4(), Ok(textured_prim(&ids))),
                ];
                let missing = writer
                    .write(&path, generated, |mut saver| {
                        let ctx = egui::Context::default();
                        for _ in 0..2 {
                            saver.poll(&ctx, &mut scene, Instant::now());
                        }
                        assert_eq!(saver.left(), 0);
                        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous model");
                        assert_eq!(saver.written, HashSet::from([ids[1]]));
                        Ok(saver.finish())
                    })
                    .unwrap();
                assert_eq!(missing.shapes, HashSet::from([lost]));
                assert_eq!(missing.textures, HashSet::from([ids[0]]));
                assert_eq!(std::fs::read_to_string(&stale).unwrap(), "previous image");
                let references = if format == Format::Obj { path.with_extension("mtl") } else { path };
                let text = std::fs::read_to_string(references).unwrap();
                assert!(!text.contains(&format!("wood.{}", image.extension())));
                assert!(text.contains(&format!("wood_2.{}", image.extension())));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn both_models_save_only_textures_that_contribute_materials() {
        use crate::scene::{Scene, avatar::AvatarLibrary};

        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let me = Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("aurora-export-transparent-{me}"));
        std::fs::create_dir(&root).unwrap();
        let mut scene = Scene::new(root.clone(), Arc::new(AvatarLibrary::load()));
        let (shared, hidden, empty, lost) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let original = Storage::default().store(Arc::new(texture(me, 52))).unwrap();
        for format in [Format::Obj, Format::Collada] {
            for skip in [true, false] {
                let dir = root.join(format!("{format:?}-{skip}"));
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join("model").with_extension(format.extension());
                let mut writer = model_writer(format);
                writer.settings.skip_transparent = skip;
                for (id, name) in [(shared, "shared"), (hidden, "hidden"), (empty, "empty"), (lost, "lost")] {
                    writer.files.push((id, name.into()));
                    writer.permits.insert(id, TexturePermit::Upload(original.clone()));
                }
                writer.missing = Missing::offered(&[], &writer.files);
                let mut prim = textured_prim(&[shared, shared, hidden, empty]);
                prim.faces[1].te.color[3] = 0.0;
                prim.faces[2].te.color[3] = 0.0;
                prim.faces[3].positions.clear();
                let generated = [
                    (Uuid::new_v4(), Ok(prim)),
                    (Uuid::new_v4(), Err(std::io::Error::other("lost prim"))),
                ];
                let missing = writer
                    .write(&path, generated, |mut saver| {
                        assert_eq!(saver.total, if skip { 1 } else { 2 });
                        let ctx = egui::Context::default();
                        for _ in 0..2 {
                            saver.poll(&ctx, &mut scene, Instant::now());
                        }
                        Ok(saver.finish())
                    })
                    .unwrap();
                assert_eq!(missing.textures, HashSet::from([lost]));
                let references = if format == Format::Obj { path.with_extension("mtl") } else { path };
                let text = std::fs::read_to_string(references).unwrap();
                for (file, present) in [
                    ("shared.png", true),
                    ("hidden.png", !skip),
                    ("empty.png", false),
                    ("lost.png", false),
                ] {
                    assert_eq!(dir.join(file).exists(), present, "{file}");
                    assert_eq!(text.contains(file), present, "{file}");
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_model_cannot_overwrite_its_image_or_material() {
        let id = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("aurora-export-paths-{id}"));
        std::fs::create_dir(&dir).unwrap();
        for format in [Format::Obj, Format::Collada] {
            for name in ["wood.png", "Wood.PNG", "wood.mtl"] {
                let path = dir.join(name);
                std::fs::write(&path, "original").unwrap();
                let mut writer = model_writer(format);
                writer.files.push((id, "wood".into()));
                let result = writer.write(&path, [(id, Ok(textured_prim(&[id])))], |_| panic!("invalid export destination"));
                assert!(result.is_err());
                assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_and_repeated_exports_preserve_previous_images_and_materials() {
        use crate::scene::{Scene, avatar::AvatarLibrary};
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let id = Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("aurora-export-existing-{id}"));
        std::fs::create_dir(&root).unwrap();
        let mut scene = Scene::new(root.clone(), Arc::new(AvatarLibrary::load()));
        for format in [Format::Obj, Format::Collada] {
            for fail in [true, false] {
                let dir = root.join(format!("{format:?}-{fail}"));
                std::fs::create_dir(&dir).unwrap();
                let path = dir.join("model").with_extension(format.extension());
                if fail {
                    // This destination cannot be replaced even when siblings can be created.
                    std::fs::create_dir(&path).unwrap();
                }
                std::fs::write(dir.join("wood.png"), "original image").unwrap();
                std::fs::write(dir.join("model.mtl"), "original material").unwrap();
                let mut writer = model_writer(format);
                writer.files.push((id, "wood".into()));
                let image = Storage::default().store(Arc::new(texture(id, 17))).unwrap();
                writer.permits.insert(id, TexturePermit::Upload(image));
                let result = writer.write(&path, [(id, Ok(textured_prim(&[id])))], |mut saver| {
                    let ctx = egui::Context::default();
                    for _ in 0..2 {
                        saver.poll(&ctx, &mut scene, Instant::now());
                    }
                    assert_eq!(saver.written, HashSet::from([id]));
                    Ok(saver.finish())
                });
                assert_eq!(result.is_err(), fail);
                assert_eq!(std::fs::read_to_string(dir.join("wood.png")).unwrap(), "original image");
                assert_eq!(std::fs::read_to_string(dir.join("model.mtl")).unwrap(), "original material");
                if !fail {
                    let mut text = std::fs::read_to_string(path).unwrap();
                    if format == Format::Obj {
                        assert!(text.contains("model_2.mtl"));
                        text = std::fs::read_to_string(dir.join("model_2.mtl")).unwrap();
                    }
                    assert!(text.contains("wood_2.png"));
                    assert!(dir.join("wood_2.png").is_file());
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_readable_shapes_or_a_closed_texture_stage_leave_the_model_untouched() {
        let id = Uuid::new_v4();
        let path = std::env::temp_dir().join(format!("aurora-export-aborted-{id}.dae"));
        std::fs::write(&path, "existing").unwrap();
        let errors = [(id, Err(std::io::Error::other("unreadable sculpt")))];
        assert!(
            model_writer(Format::Collada)
                .write(&path, errors, |_| panic!("no textures"))
                .is_err()
        );
        let mut writer = model_writer(Format::Collada);
        writer.files.push((id, "tile".into()));
        writer.permits.insert(id, TexturePermit::Inventory);
        assert!(
            writer
                .write(&path, [(id, Ok(textured_prim(&[id])))], |_| Err("closed".into()))
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn pending_reads_hold_verification_open_and_buffered_originals_hold_their_slots() {
        let mut job = Job::default();
        let id = Uuid::new_v4();
        job.pending.push_back(ReadTask::Decode(id));
        assert!(job.verifying());
        job.pending.clear();
        assert!(!job.verifying());
        for i in 0..EXPORT_TRANSFERS {
            let (tx, rx) = crossbeam_channel::bounded(1);
            tx.send(vec![1]).unwrap();
            job.reading.insert(
                Uuid::new_v4(),
                CommentRead::Original {
                    since: Instant::now(),
                    epoch: 0,
                    reply: Some((i as u64, rx)),
                },
            );
        }
        assert_eq!(job.original_slots(), 0);
        assert!(job.verifying());
        job.begin_save(PathBuf::new(), Instant::now(), &Jobs::new().0);
        assert_eq!(job.original_slots(), EXPORT_TRANSFERS);
        assert!(!job.verifying());
    }

    fn texture(agent: Uuid, value: u8) -> Vec<u8> {
        let mut bytes = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[value; 16 * 16 * 3], true).unwrap();
        let tile = bytes.windows(2).position(|w| w == [0xff, 0x90]).unwrap();
        let comment = format!("a={agent}");
        let mut marker = vec![0xff, 0x64, 0, (comment.len() + 4) as u8, 0, 1];
        marker.extend_from_slice(comment.as_bytes());
        bytes.splice(tile..tile, marker);
        bytes
    }

    #[test]
    fn late_sculpt_uses_the_retained_face_original_once() {
        let (id, me) = (Uuid::new_v4(), Uuid::new_v4());
        let original = Arc::new(texture(me, 12));
        let mut job = Job::default();
        let storage = Storage::default();
        job.comments.insert(id, Upload::read(original.clone(), Some(&storage), false, me));
        let (stored, tx) = job.start_sculpt(id).unwrap();
        let bytes = stored.read().unwrap();
        assert!(Arc::ptr_eq(&bytes, &original));
        assert!(job.start_sculpt(id).is_none());
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        textures.demo_attach_data(&id, texture(Uuid::new_v4(), 99));
        job.collect_comments(Instant::now(), &textures);
        assert!(job.reading.contains_key(&id));
        tx.send(SculptPixels::decode(&bytes, &storage)).unwrap();
        job.collect_comments(Instant::now(), &textures);
        assert!(job.reading.is_empty() && job.start_sculpt(id).is_none());
        let upload = job.comments[&id].as_ref().unwrap();
        let SculptPixels::Ready(pixels) = &upload.sculpt else {
            panic!("missing sculpt")
        };
        assert_eq!(*pixels.pixels.read().unwrap(), [12; 16 * 16 * 3]);
        assert!(Arc::ptr_eq(upload.original.as_ref().unwrap(), &stored));
    }

    #[test]
    fn a_failed_sculpt_does_not_consume_the_face_permission() {
        let (id, me) = (Uuid::new_v4(), Uuid::new_v4());
        let original = Arc::new(texture(me, 12));
        let mut job = Job::default();
        let storage = Storage::default();
        job.comments.insert(id, Upload::read(original.clone(), Some(&storage), false, me));
        let (_, tx) = job.start_sculpt(id).unwrap();
        drop(tx);
        job.collect_comments(Instant::now(), &TextureStreamer::new(std::env::temp_dir()));
        assert!(job.start_sculpt(id).is_none());
        let upload = job.comments[&id].as_ref().unwrap();
        assert!(matches!(upload.sculpt, SculptPixels::Failed));
        assert_eq!(upload.uploader, me);
        assert!(Arc::ptr_eq(&upload.original.as_ref().unwrap().read().unwrap(), &original));

        let mut damaged = texture(me, 34);
        damaged.truncate(damaged.len() - 2);
        let upload = Upload::read(Arc::new(damaged), Some(&storage), true, me).unwrap();
        assert!(matches!(upload.sculpt, SculptPixels::Failed));
        assert_eq!(upload.uploader, me);
    }

    #[test]
    fn deadline_drains_ready_workers_between_refreshes() {
        let (id, me) = (Uuid::new_v4(), Uuid::new_v4());
        let mut job = Job::default();
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        textures.demo_attach_data(&id, texture(me, 42));
        let start = Instant::now();
        let end = start + SHAPES_WAIT;
        let last = end - REFRESH / 2;
        job.refreshed = Some(last);
        let (source, tx) = job.start_comment_read(id, last, &textures, &mut HashSet::new(), true).unwrap();
        tx.send(Upload::from_source(source, None, id, Some(&Storage::default()), false, me))
            .unwrap();
        assert!(job.verification_step(end - Duration::from_millis(1), start).is_none());
        assert!(matches!(job.verification_step(end, start), Some(Verification::Drain)));
        job.collect_comments(end, &textures);
        assert_eq!(job.comments[&id].as_ref().unwrap().uploader, me);
        assert!(job.reading.is_empty());
    }

    #[test]
    fn a_ready_original_gets_time_to_verify_without_extending_transfers() {
        let (id, me) = (Uuid::new_v4(), Uuid::new_v4());
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        textures.on_job(crate::scene::jobs::JobResult::TextureCache {
            id,
            data: Some(vec![0xff, 0x4f]),
            complete: false,
        });
        let mut job = Job::default();
        let start = Instant::now();
        let end = start + SHAPES_WAIT + Duration::from_millis(1);
        let (tx, rx) = crossbeam_channel::bounded(1);
        job.reading.insert(
            id,
            CommentRead::Original {
                since: start,
                epoch: textures.readable_epoch(&id).unwrap(),
                reply: Some((1, rx)),
            },
        );
        assert!(matches!(job.verification_step(end, start), Some(Verification::Final)));
        tx.send(texture(me, 42)).unwrap();
        assert!(matches!(job.verification_step(end, start), Some(Verification::Drain)));
        job.collect_comments(end, &textures);
        let (source, verify) = job.start_comment_read(id, end, &textures, &mut HashSet::new(), true).unwrap();
        assert!(matches!(
            job.verification_step(end + COMMENT_WAIT, start),
            Some(Verification::Final)
        ));
        verify
            .send(Upload::from_source(source, None, id, Some(&Storage::default()), false, me))
            .unwrap();
        job.collect_comments(end, &textures);
        assert_eq!(job.comments[&id].as_ref().unwrap().uploader, me);
        assert!(!job.verifying());
    }

    #[test]
    fn omitted_components_count_only_the_offer_and_exclude_writer_jobs() {
        let (kept, lost, late) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let files = vec![(kept, "kept".into()), (lost, "lost".into())];
        let mut missing = Missing::offered(&[], &files);
        missing.shapes.extend([kept, lost]);
        missing.gathered(kept, true);
        missing.gathered(late, false);
        assert_eq!(missing.shapes, HashSet::from([lost, late]));
        let written = TextureFiles::new([(kept, "kept".into()), (late, "late".into())], Default::default());
        missing.writing(&written, true);
        assert_eq!(missing.textures, HashSet::from([lost]));
        let mut disabled = Missing::offered(&[], &files);
        disabled.writing(&TextureFiles::new([], Default::default()), false);
        assert!(disabled.textures.is_empty());
    }

    #[test]
    fn save_discards_the_preview_and_checks_the_same_epoch_replacement() {
        let (id, me, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        textures.demo_attach_data(&id, texture(me, 12));
        let epoch = textures.readable_epoch(&id);
        let now = Instant::now();
        let mut job = Job::default();
        let mut wanted = HashSet::new();
        let (source, tx) = job.start_comment_read(id, now, &textures, &mut wanted, false).unwrap();
        tx.send(Upload::from_source(source, None, id, None, true, me)).unwrap();
        job.collect_comments(now, &textures);
        let preview = job.comments[&id].as_ref().unwrap();
        assert!(preview.original.is_none() && matches!(preview.sculpt, SculptPixels::NotRequested));

        textures.demo_attach_data(&id, texture(other, 89));
        assert_eq!(textures.readable_epoch(&id), epoch);
        job.stage = job.begin_save(PathBuf::new(), now, &Jobs::new().0);
        assert!(job.comments.is_empty());
        let (source, tx) = job.start_comment_read(id, now, &textures, &mut wanted, true).unwrap();
        tx.send(Upload::from_source(source, None, id, job.storage.as_deref(), true, me))
            .unwrap();
        job.collect_comments(now, &textures);
        assert!(
            job.comments[&id].is_none(),
            "neither the face nor the sculpt can borrow the preview"
        );
    }

    #[test]
    fn incomplete_preview_comment_does_not_rule_out_an_owned_sculpt() {
        let (id, me) = (Uuid::new_v4(), Uuid::new_v4());
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        let original = texture(me, 12);
        let start = original.windows(2).position(|w| w == b"a=").unwrap();
        textures.on_job(crate::scene::jobs::JobResult::TextureCache {
            id,
            data: Some(original[..start].to_vec()),
            complete: false,
        });
        let now = Instant::now();
        let mut wanted = HashSet::new();
        let mut job = Job::default();
        let (source, tx) = job.start_comment_read(id, now, &textures, &mut wanted, false).unwrap();
        tx.send(Upload::from_source(source, None, id, None, true, me)).unwrap();
        job.collect_comments(now, &textures);
        assert!(matches!(job.reading.get(&id), Some(CommentRead::Original { .. })));
        textures.demo_attach_data(&id, original);
        let (source, tx) = job.start_comment_read(id, now, &textures, &mut wanted, false).unwrap();
        tx.send(Upload::from_source(source, None, id, None, true, me)).unwrap();
        job.collect_comments(now, &textures);
        assert_eq!(job.comments[&id].as_ref().unwrap().uploader, me);
    }

    #[test]
    fn a_buffered_original_is_discarded_if_the_source_changed_while_waiting_for_a_worker() {
        let id = Uuid::new_v4();
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        textures.on_job(crate::scene::jobs::JobResult::TextureCache {
            id,
            data: Some(vec![0xff, 0x4f]),
            complete: false,
        });
        let epoch = textures.readable_epoch(&id).unwrap();
        let (tx, rx) = crossbeam_channel::bounded(1);
        tx.send(texture(Uuid::new_v4(), 42)).unwrap();
        let mut job = Job::default();
        let now = Instant::now();
        job.reading.insert(
            id,
            CommentRead::Original {
                since: now,
                epoch: epoch.wrapping_sub(1),
                reply: Some((1, rx)),
            },
        );
        assert!(job.start_comment_read(id, now, &textures, &mut HashSet::new(), true).is_none());
        assert!(matches!(job.reading[&id], CommentRead::Original { epoch: e, reply: None, .. } if e == epoch));
        assert!(job.retired.iter().any(Job::ready_original));
    }

    #[test]
    fn a_partial_source_cannot_supply_the_uploader_for_a_fetched_original() {
        let (id, me, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        let mut prefix = texture(me, 12);
        prefix.truncate(prefix.len() - 8);
        textures.on_job(crate::scene::jobs::JobResult::TextureCache {
            id,
            data: Some(prefix),
            complete: false,
        });
        let now = Instant::now();
        let mut wanted = HashSet::new();
        let mut job = Job::default();
        assert!(job.start_comment_read(id, now, &textures, &mut wanted, true).is_none());
        let Some(CommentRead::Original { reply, .. }) = job.reading.get_mut(&id) else {
            panic!("a partial file needs a full response");
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        *reply = Some((1, rx));
        let fetched = texture(other, 89);
        tx.send(fetched.clone()).unwrap();
        let (source, tx) = job.start_comment_read(id, now, &textures, &mut wanted, true).unwrap();
        assert_eq!(*source.bytes, fetched);
        tx.send(Upload::from_source(source, None, id, Some(&Storage::default()), true, me))
            .unwrap();
        job.collect_comments(now, &textures);
        assert!(job.comments[&id].is_none());
    }

    #[test]
    fn cache_replacements_cannot_change_the_checked_face_or_sculpt() {
        let (id, me, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let dir = std::env::temp_dir().join(format!("aurora-object-export-{id}"));
        std::fs::create_dir_all(dir.join("tex")).unwrap();
        let mut textures = TextureStreamer::new(dir.clone());
        textures.test_used(id, 1, Some(0));
        let path = textures.preview_source(&id).jpeg;
        let storage = Storage::disk_only();
        let read = |save: bool| {
            Upload::from_source(
                textures.preview_source_unnamed(&id),
                Some(dir.clone()),
                id,
                save.then_some(&storage),
                true,
                me,
            )
        };
        let original = texture(me, 32);
        let replacement = texture(other, 77);
        crate::cache::write(path.with_extension("part"), &original).unwrap();
        assert!(read(true).is_err(), "a partial file needs an original");
        crate::cache::write(&path, &original).unwrap();
        assert!(read(false).unwrap().is_some());
        crate::cache::write(&path, &replacement).unwrap();
        assert!(read(true).unwrap().is_none());
        crate::cache::write(&path, &original).unwrap();
        let checked = read(true).unwrap().unwrap();
        crate::cache::write(&path, &replacement).unwrap();
        assert_eq!(*checked.original.as_ref().unwrap().read().unwrap(), original);
        let SculptPixels::Ready(map) = checked.sculpt else {
            panic!("missing sculpt pixels")
        };
        assert_eq!((map.width, map.height, map.components), (16, 16, 3));
        assert_eq!(*map.pixels.read().unwrap(), [32; 16 * 16 * 3]);
        // the pack may have it, and only the whole of it says who may
        let pack = crate::scene::texture_pack::Bench::new();
        let read = || {
            let mut source = textures.preview_source_unnamed(&id);
            source.pack = Some(pack.textures());
            Upload::from_source(source, Some(dir.clone()), id, None, false, me)
        };
        crate::cache::remove(&path).unwrap();
        pack.keep_file(id, &original, false);
        assert!(read().is_err());
        pack.keep_file(id, &original, true);
        assert!(read().unwrap().is_some());
        pack.keep_file(id, &replacement, true);
        assert!(read().unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A streamer in a folder of its own, whose records are in `pack`.
    fn with_records(pack: &Bench) -> TextureStreamer {
        let dir = std::env::temp_dir().join(format!("aurora-export-records-{}", Uuid::new_v4()));
        let mut textures = TextureStreamer::new(dir);
        textures.test_pack(pack.textures());
        textures
    }

    /// Textures that the disk has the record of and no more, made from `file`:
    /// of its full size, of a smaller one, and one whose bytes are damaged.
    fn recorded(pack: &Bench, file: &[u8]) -> [Uuid; 3] {
        let ids: [Uuid; 3] = std::array::from_fn(|_| Uuid::new_v4());
        pack.keep(ids[0], file, 0, false);
        pack.keep(ids[1], file, 1, false);
        pack.damage(ids[2], file, 0);
        ids
    }

    /// The answer for a texture that the memory has nothing of: to the window,
    /// or to Save when there is a `storage`.
    fn answer(textures: &TextureStreamer, id: Uuid, storage: Option<&Storage>, sculpt: bool, agent: Uuid) -> CommentResult {
        let source = textures.preview_source_unnamed(&id);
        Upload::from_source(source, Some(textures.cache_dir().to_owned()), id, storage, sculpt, agent)
    }

    #[test]
    fn a_record_of_somebody_else_or_of_nobody_refuses_a_texture_without_its_file() {
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let pack = Bench::new();
        let textures = with_records(&pack);
        let bare = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[5; 16 * 16 * 3], true).unwrap();
        let [theirs, of_nobody] = [texture(other, 34), bare].map(|file| recorded(&pack, &file));
        let storage = Storage::default();
        for (storage, sculpt) in [(None, false), (None, true), (Some(&storage), false), (Some(&storage), true)] {
            for id in theirs.iter().chain(&of_nobody) {
                assert!(matches!(answer(&textures, *id, storage, sculpt, me), Ok(None)));
            }
            let unknown = answer(&textures, Uuid::new_v4(), storage, sculpt, me);
            assert!(unknown.is_err(), "without a record its file is fetched");
        }
        std::fs::remove_dir_all(textures.cache_dir()).unwrap();
    }

    #[test]
    fn a_record_of_ours_lists_a_texture_and_its_file_alone_lets_it_be_saved() {
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let pack = Bench::new();
        let textures = with_records(&pack);
        let storage = Storage::default();
        let (mine, theirs) = (texture(me, 12), texture(other, 34));
        for sculpt in [false, true] {
            for id in recorded(&pack, &mine) {
                let save = || answer(&textures, id, Some(&storage), sculpt, me);
                let is_listed = || {
                    let upload = answer(&textures, id, None, sculpt, me).unwrap();
                    upload.is_some_and(|u| u.uploader == me && u.original.is_none() && matches!(u.sculpt, SculptPixels::NotRequested))
                };
                assert!(is_listed());
                assert!(save().is_err(), "its file is fetched");
                // the file decides, whatever the record says
                pack.keep_file(id, &theirs, true);
                assert!(is_listed() && matches!(save(), Ok(None)));
                pack.keep_file(id, &mine, true);
                let saved = save().unwrap().unwrap();
                assert_eq!(*saved.original.as_ref().unwrap().read().unwrap(), mine);
                assert_eq!(matches!(saved.sculpt, SculptPixels::Ready(_)), sculpt);
            }
        }
        std::fs::remove_dir_all(textures.cache_dir()).unwrap();
    }

    /// A read as `poll_export_reads` files it, and its answer.
    fn read_once(job: &mut Job, id: Uuid, textures: &TextureStreamer, agent: Uuid) {
        let (now, save) = (Instant::now(), job.storage.is_some());
        let (source, tx) = job.start_comment_read(id, now, textures, &mut HashSet::new(), save).unwrap();
        let cache_dir = source.bytes.is_empty().then(|| textures.cache_dir().to_owned());
        let answer = Upload::from_source(source, cache_dir, id, job.storage.as_deref(), false, agent);
        tx.send(answer).unwrap();
        job.collect_comments(now, textures);
    }

    #[test]
    fn save_fetches_the_file_of_a_texture_that_its_record_has_listed() {
        let (id, me, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let pack = Bench::new();
        let mut textures = with_records(&pack);
        textures.test_used(id, 1, Some(0));
        pack.keep(id, &texture(me, 12), 0, false);
        for (fetched, is_saved) in [(texture(other, 89), false), (texture(me, 12), true)] {
            let mut job = Job::default();
            read_once(&mut job, id, &textures, me);
            assert!(job.comments[&id].as_ref().is_some_and(|u| u.uploader == me && u.original.is_none()));
            assert!(job.reading.is_empty(), "the window asks for no file");

            job.stage = job.begin_save(PathBuf::new(), Instant::now(), &Jobs::new().0);
            read_once(&mut job, id, &textures, me);
            assert!(!job.comments.contains_key(&id));
            let Some(CommentRead::Original { reply, .. }) = job.reading.get_mut(&id) else {
                panic!("Save needs the file");
            };
            let (tx, rx) = crossbeam_channel::bounded(1);
            *reply = Some((1, rx));
            tx.send(fetched.clone()).unwrap();
            read_once(&mut job, id, &textures, me);
            let saved = job.comments[&id].as_ref().map(|u| u.original.as_ref().unwrap().read().unwrap());
            assert_eq!(saved.map(|bytes| bytes.to_vec()), is_saved.then_some(fetched));
        }
        std::fs::remove_dir_all(textures.cache_dir()).unwrap();
    }

    #[test]
    fn the_record_of_a_texture_held_in_part_answers_before_its_file_is_fetched() {
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let pack = Bench::new();
        let mut textures = with_records(&pack);
        for (uploader, save) in [(other, false), (other, true), (me, false), (me, true)] {
            let (id, file) = (Uuid::new_v4(), texture(uploader, 12));
            textures.test_used(id, 1, Some(1));
            textures.on_job(crate::scene::jobs::JobResult::TextureCache {
                id,
                data: Some(file[..file.len() - 8].to_vec()),
                complete: false,
            });
            pack.keep(id, &file, 1, false);
            let mut job = Job {
                storage: save.then(Arc::default),
                ..Default::default()
            };
            read_once(&mut job, id, &textures, me);
            let is_ours = uploader == me;
            let is_fetched = matches!(job.reading.get(&id), Some(CommentRead::Original { .. }));
            assert_eq!(is_fetched, is_ours && save);
            let answer = job.comments.get(&id).map(|upload| upload.as_ref().map(|u| u.uploader));
            assert_eq!(answer, (!is_fetched).then_some(is_ours.then_some(me)));
        }
        std::fs::remove_dir_all(textures.cache_dir()).unwrap();
    }

    #[test]
    fn uploader_must_belong_to_the_decoded_codestream() {
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let mut jp2 = vec![0, 0, 0, 12, 0x6a, 0x50, 0x20, 0x20, 13, 10, 135, 10];
        let unrelated = texture(me, 7);
        jp2.extend_from_slice(&((unrelated.len() + 8) as u32).to_be_bytes());
        jp2.extend_from_slice(b"free");
        jp2.extend_from_slice(&unrelated);
        jp2.extend_from_slice(b"\0\0\0\0jp2c");
        jp2.extend_from_slice(&texture(other, 71));
        assert!(Upload::read(Arc::new(jp2), Some(&Storage::default()), false, me).is_none());
        let bare = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[5; 16 * 16 * 3], true).unwrap();
        assert!(Upload::read(Arc::new(bare), Some(&Storage::default()), false, me).is_none());
    }

    fn upload(uploader: Uuid) -> Upload {
        Upload {
            uploader,
            original: None,
            sculpt: SculptPixels::NotRequested,
        }
    }

    #[test]
    fn a_slow_refresh_retries_the_comment_once_without_using_the_old_uploader() {
        let id = Uuid::from_u128(17);
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        textures.test_used(id, 1, Some(0));
        let mut job = Job::default();
        let mut wanted = HashSet::new();
        let now = Instant::now();
        let (_, stale) = job.start_comment_read(id, now, &textures, &mut wanted, false).unwrap();
        assert!(textures.refresh(&id));
        stale.send(Ok(Some(upload(Uuid::from_u128(1))))).unwrap();
        job.collect_comments(now, &textures);
        assert!(!job.comments.contains_key(&id));
        assert!(job.start_comment_read(id, now, &textures, &mut wanted, false).is_none());
        assert!(wanted.remove(&id));

        let later = now + COMMENT_WAIT + REFRESH;
        job.collect_comments(later, &textures);
        assert!(job.comments[&id].is_none());
        assert!(job.start_comment_read(id, later, &textures, &mut wanted, false).is_none());
        assert!(wanted.is_empty(), "the demand for a missing image is bounded");

        textures.test_used(id, 1, Some(0));
        job.collect_comments(later, &textures);
        assert!(!job.comments.contains_key(&id), "both sculpt maps and faces can ask again");
        let (_, fresh) = job.start_comment_read(id, later, &textures, &mut wanted, false).unwrap();
        assert!(job.start_comment_read(id, later, &textures, &mut wanted, false).is_none());
        let uploader = Uuid::from_u128(2);
        fresh.send(Ok(Some(upload(uploader)))).unwrap();
        job.collect_comments(later + REFRESH, &textures);
        assert_eq!(job.comments[&id].as_ref().unwrap().uploader, uploader);
        assert!(job.reading.is_empty());
    }

    #[test]
    fn a_worker_gets_its_own_deadline_and_a_negative_result_is_final() {
        let mut textures = TextureStreamer::new(std::env::temp_dir());
        let mut job = Job::default();
        let mut wanted = HashSet::new();
        let now = Instant::now();
        let later = now + COMMENT_WAIT + REFRESH;
        let absent = Uuid::from_u128(17);
        let slow = Uuid::from_u128(18);
        for id in [absent, slow] {
            assert!(job.start_comment_read(id, now, &textures, &mut wanted, false).is_none());
            textures.test_used(id, 1, Some(0));
        }
        job.collect_comments(later, &textures);
        let (_, first) = job.start_comment_read(absent, later, &textures, &mut wanted, false).unwrap();
        let (_, second) = job.start_comment_read(slow, later, &textures, &mut wanted, false).unwrap();
        first.send(Ok(None)).unwrap();
        job.collect_comments(later + REFRESH, &textures);
        assert!(job.comments[&absent].is_none());
        assert!(!job.comments.contains_key(&slow));

        let timeout = later + COMMENT_WAIT + REFRESH;
        job.collect_comments(timeout, &textures);
        assert!(second.send(Ok(Some(upload(Uuid::from_u128(1))))).is_err());
        assert!(job.comments[&slow].is_none());
        assert!(job.reading.is_empty());
        for id in [absent, slow] {
            assert!(job.start_comment_read(id, timeout, &textures, &mut wanted, false).is_none());
        }
    }
}
