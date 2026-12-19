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

//! Object › Save as › Collada / OBJ on the app's side: the window opened on
//! the menu's selection, the rights read again as properties, shapes and
//! texture comments arrive, then Save as: the file dialog, the shapes
//! gathered and the file written on a worker, the textures beside it.
//! Port of ColladaExportFloater (indra/newview/daeexport.cpp, Latif Khalifa
//! and Cinder Biscuits, LGPL 2.1); the rules are in `build/export/`.

use super::App;
use crate::build::export::gather::{self, PrimInput, UploadedSculpt, Waiting};
use crate::build::export::rights::{self, Context};
use crate::build::export::storage::{Storage, Stored};
use crate::build::export::textures::{TexturePermit, TextureSaver};
use crate::build::export::{Format, Settings, TextureFiles, collada, model, obj};
use crate::build::ui::export::{Action, Progress, Summary};
use crate::scene::textures::{EXPORT_TRANSFERS, PreviewSource, TextureStreamer};
use crate::world::inventory::actions::ExportGrid;
use crate::world::objects::ObjKey;
use aurora_net::fetch::MAX_EXPORT_ORIGINAL_BYTES;
use crossbeam_channel::Receiver;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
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
    /// Texture and sculpt map uploaders read from their J2C comments
    /// (None: no comment, or not read in time).
    comments: HashMap<Uuid, Option<Upload>>,
    reading: HashMap<Uuid, CommentRead>,
    /// Only ids wait here. Take resident buffers when a worker is available.
    pending: Vec<ReadTask>,
    storage: Option<Arc<Storage>>,
    asked: HashMap<ObjKey, Instant>,
    refreshed: Option<Instant>,
    stage: Stage,
}

#[derive(Default)]
struct Missing {
    shapes: HashSet<Uuid>,
    textures: HashSet<Uuid>,
}

impl Missing {
    fn offered(allowed: &[gather::Selection], files: &[(Uuid, String)]) -> Self {
        Self {
            shapes: allowed.iter().map(|s| s.object).collect(),
            textures: files.iter().map(|(id, _)| *id).collect(),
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
    Final,
}

/// The window only needs an uploader. Save reads the source afresh after the
/// dialog and keeps exactly what the worker checked, including cache hits.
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
            let path = source.with_files(&dir, &id).jpeg;
            // Check and read the same open file, even if the cache replaces it.
            let mut reader = crate::cache::reader(path).map_err(|_| ())?;
            if reader.len() > MAX_EXPORT_ORIGINAL_BYTES as u64 {
                return Err(());
            }
            let mut bytes = vec![0; reader.len() as usize];
            reader.read_exact(&mut bytes).map_err(|_| ())?;
            Arc::new(bytes)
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
        reply: Receiver<Result<(), String>>,
        textures: Option<TextureSaver>,
    },
    Textures {
        path: PathBuf,
        saver: TextureSaver,
    },
}

impl Job {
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
        !self.pending.is_empty()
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
        if source.local.is_some() || source.procedural {
            self.reading.remove(&id);
            self.comments.insert(id, None);
            return None;
        }
        let Some(epoch) = textures.readable_epoch(&id) else {
            self.reading.entry(id).or_insert(CommentRead::Waiting(now));
            wanted.insert(id);
            return None;
        };
        let complete = textures.export_complete(&id);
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
                        return false;
                    }
                    if now.duration_since(*since) > SHAPES_WAIT && !textures.export_complete(id) {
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

    fn begin_save(&mut self, path: PathBuf, now: Instant) -> Stage {
        self.missing = Missing::offered(&self.allowed, &self.files);
        // Never promote the window's preliminary decision to an export.
        self.comments.clear();
        self.reading.clear();
        self.pending.clear();
        self.storage = Some(Arc::default());
        self.refreshed = None;
        Stage::Verifying { path, since: now }
    }

    /// A worker may have finished between the last refresh and the deadline.
    fn verification_step(&self, now: Instant, since: Instant) -> Option<Verification> {
        if now.duration_since(since) >= SHAPES_WAIT {
            Some(Verification::Final)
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
        self.object_export_job = Job {
            prims,
            ..Default::default()
        };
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
            self.object_export_job = Job::default();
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
                map.into_iter().chain(faces)
            })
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
            // a mesh whose header is not read yet: asked for, counted later
            if let rights::Shape::Mesh { creator: None } = facts.shape {
                waiting = true;
                if let Some(s) = o.volume.sculpt {
                    meshes.insert(s.texture);
                }
            }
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
                allowed.push(gather::Selection::new(o, uploaded));
            }
        }
        // the textures of the prims we may export (updateTextureInfo)
        let textures: HashSet<Uuid> = allowed.iter().flat_map(|s| s.faces().map(|f| f.texture)).collect();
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
        let summary = Summary {
            total,
            allowed: allowed.len(),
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
        job.pending.clear();
        // The last pass consumes buffered replies and rebuilds the selection
        // without submitting work that would be discarded immediately.
        if phase == Verification::Final {
            return;
        }
        for id in meshes {
            self.scene.meshes.want(id, 3);
        }
        // A removed face, a changed sculpt or a newly qualifying item
        // must not hold up the remaining selection until the deadline.
        job.reading.retain(|id, read| match read {
            CommentRead::Sculpt(_) => decode.contains(id),
            _ => maps.contains(id) || unread.contains(id) || job.comments.contains_key(id),
        });
        job.pending.extend(maps.union(&unread).map(|&id| ReadTask::Check {
            id,
            sculpt: maps.contains(&id),
        }));
        job.pending.extend(decode.into_iter().map(ReadTask::Decode));
        self.cancel_unused_originals();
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
        while !job.pending.is_empty() {
            let Some(slot) = crate::cache::Reservation::claim(&BUSY, 1, 3) else {
                break;
            };
            match job.pending.pop().expect("nonempty pending reads") {
                ReadTask::Check { id, sculpt } => {
                    let Some((source, tx)) =
                        job.start_comment_read(id, now, textures, &mut self.object_export.wanted_images, job.storage.is_some())
                    else {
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
                    self.object_export_job.begin_save(path, now)
                }
                Ok(None) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.object_export.progress = None;
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Empty) => Stage::Choosing(rx),
            },
            Stage::Verifying { path, since } => {
                if let Some(phase) = self.object_export_job.verification_step(now, since) {
                    self.refresh_object_export(now, phase);
                } else {
                    self.poll_export_reads(now);
                }
                if self.object_export_job.verifying() && now.duration_since(since) < SHAPES_WAIT {
                    Stage::Verifying { path, since }
                } else if self.object_export_job.allowed.is_empty() {
                    self.object_export_done(&path, Err("no exportable shapes".into()));
                    Stage::Idle
                } else {
                    self.object_export_job.reading.clear();
                    self.cancel_unused_originals();
                    Stage::Gathering {
                        path,
                        since: now,
                        inputs: HashMap::new(),
                    }
                }
            }
            Stage::Gathering { path, since, mut inputs } => {
                for selected in &self.object_export_job.allowed {
                    if inputs.contains_key(&selected.key) {
                        continue;
                    }
                    if let Ok(input) = gather::input(&self.world, &mut self.scene, selected, now) {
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
            Stage::Writing { path, reply, textures } => match reply.try_recv() {
                Ok(Ok(())) => match textures {
                    Some(saver) => Stage::Textures { path, saver },
                    None => {
                        self.object_export_done(&path, Ok(0));
                        Stage::Idle
                    }
                },
                Ok(Err(reason)) => {
                    self.scene.jobs.discard(textures);
                    self.object_export_done(&path, Err(reason));
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.scene.jobs.discard(textures);
                    self.object_export_done(&path, Err("stopped".into()));
                    Stage::Idle
                }
                Err(crossbeam_channel::TryRecvError::Empty) => Stage::Writing { path, reply, textures },
            },
            Stage::Textures { path, mut saver } => {
                saver.poll(ctx, &mut self.scene, now);
                self.object_export.progress = Some(Progress::Textures {
                    left: saver.total - saver.written - saver.failed.len(),
                    total: saver.total,
                });
                if saver.done() {
                    self.object_export_done(&path, Ok(saver.failed.len()));
                    Stage::Idle
                } else {
                    Stage::Textures { path, saver }
                }
            }
        };
    }

    /// DAESaver::saveDAE and its OBJ sibling, on a worker: the shapes made
    /// at their highest detail, the model, the file(s).
    fn object_export_write(&mut self, ctx: &egui::Context, path: PathBuf, mut inputs: HashMap<ObjKey, PrimInput>) -> Stage {
        let settings: Settings = self.settings.build.export.clone();
        // the file's prims in the selection's order, the first root first
        let job = &mut self.object_export_job;
        let mut ordered = Vec::with_capacity(inputs.len());
        let mut used = HashSet::new();
        for selected in &job.allowed {
            let input = inputs.remove(&selected.key);
            job.missing.gathered(selected.object, input.is_some());
            if let Some(input) = input {
                if settings.textures {
                    used.extend(selected.faces().map(|f| f.texture));
                }
                ordered.push(input);
            }
        }
        if ordered.is_empty() {
            self.object_export_done(&path, Err("no shapes available".into()));
            return Stage::Idle;
        }
        let format = settings.texture_format;
        let files = TextureFiles::new(job.files.drain(..).filter(|(id, _)| used.contains(id)), format);
        job.missing.writing(&files, settings.textures);
        let tool = format!("Aurora Viewer {}", aurora_version::version());
        let author = Some(self.world.own_name())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Unknown".into());
        let date = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let permits = std::mem::take(&mut self.object_export_job.permits);
        self.object_export_job.comments.clear();
        self.object_export_job.allowed.clear();
        let textures = (settings.textures && !files.names.is_empty()).then(|| TextureSaver::new(&files, &path, format, permits));
        let (tx, rx) = crossbeam_channel::bounded(1);
        let wake = ctx.clone();
        let target = path.clone();
        let spawned = std::thread::Builder::new().name("object-export".into()).spawn(move || {
            crate::scene::jobs::background_pool_thread();
            let prims = match gather::generate_all(ordered) {
                Ok(prims) => prims,
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    wake.request_repaint();
                    return;
                }
            };
            let model = model::build(&prims, &settings);
            let result = match settings.format {
                Format::Collada => {
                    let header = collada::Header { author, tool, date };
                    let text = collada::write(&model, &files, &settings, &header);
                    crate::atomic_file::write(&target, text.as_bytes())
                }
                Format::Obj => {
                    let mtl = target.with_extension("mtl");
                    let mtl_name = mtl.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    crate::atomic_file::write(&mtl, obj::write_mtl(&model, &files, &settings, &tool).as_bytes())
                        .and_then(|()| crate::atomic_file::write(&target, obj::write_obj(&model, &mtl_name, &tool).as_bytes()))
                }
            };
            log::info!(
                "object export: {} prims, {} triangles, {} materials",
                model.prims.len(),
                model.triangles(),
                model.materials.len()
            );
            let _ = tx.send(result.map_err(|e| e.to_string()));
            wake.request_repaint();
        });
        if let Err(e) = spawned {
            self.object_export_done(&path, Err(e.to_string()));
            return Stage::Idle;
        }
        Stage::Writing { path, reply: rx, textures }
    }

    /// onTexturesSaved: ExportColladaSuccess or ExportColladaFailure, and
    /// the window closes after a success.
    fn object_export_done(&mut self, path: &std::path::Path, result: Result<usize, String>) {
        use crate::world::notifications::{Data, Kind};
        let job = &mut self.object_export_job;
        let missing = std::mem::take(&mut job.missing);
        job.reading.clear();
        job.pending.clear();
        job.comments.clear();
        job.permits.clear();
        job.allowed.clear();
        if let Some(storage) = job.storage.take() {
            self.scene.jobs.discard(storage);
        }
        job.refreshed = None;
        self.cancel_unused_originals();
        self.object_export.progress = None;
        let object = self.object_export.name.clone();
        let file = path.display().to_string();
        match result {
            Ok(failed) => {
                log::info!("object export: saved");
                let mut body = aurora_i18n::tr!("object-export-success", object = object.as_str(), file = file.as_str());
                if !missing.shapes.is_empty() {
                    body.push(' ');
                    body.push_str(&aurora_i18n::tr!("object-export-shapes-missing", count = missing.shapes.len()));
                }
                let missing_textures = missing.textures.len() + failed;
                if missing_textures > 0 {
                    body.push(' ');
                    body.push_str(&aurora_i18n::tr!("object-export-textures-missing", count = missing_textures));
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
    /// AURORA_DEMO_OBJECT_EXPORT: the garden lamp before us, then the window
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
                log::info!("demo object export: lamp at {at:?}");
            }
            700 => {
                let format = if mode == "obj" { Format::Obj } else { Format::Collada };
                self.open_object_export(root, format);
            }
            900 => {
                if let Some(path) = fixture::file()
                    && self.object_export.open
                    && matches!(self.object_export_job.stage, Stage::Idle)
                {
                    log::info!(
                        "demo object export: {}/{} prims, {}/{} textures, saving",
                        self.object_export.summary.allowed,
                        self.object_export.summary.total,
                        self.object_export.summary.textures.len(),
                        self.object_export.summary.textures_total
                    );
                    self.object_export_job.stage = self.object_export_job.begin_save(path, Instant::now());
                    self.object_export.progress = Some(Progress::Writing);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_reads_hold_verification_open_and_buffered_originals_hold_their_slots() {
        let mut job = Job::default();
        let id = Uuid::new_v4();
        job.pending.push(ReadTask::Decode(id));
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
        job.begin_save(PathBuf::new(), Instant::now());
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
        assert!(matches!(job.verification_step(end, start), Some(Verification::Final)));
        job.collect_comments(end, &textures);
        assert_eq!(job.comments[&id].as_ref().unwrap().uploader, me);
        assert!(job.reading.is_empty());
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
        job.stage = job.begin_save(PathBuf::new(), now);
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
            keep_rgba: false,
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
            keep_rgba: false,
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
            keep_rgba: false,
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
        std::fs::remove_dir_all(dir).unwrap();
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
