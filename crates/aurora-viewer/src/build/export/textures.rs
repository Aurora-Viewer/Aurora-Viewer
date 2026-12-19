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
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The texture files beside an exported model: each texture fetched at its
//! full resolution, then written in the chosen format next to the file.
//! Port of ColladaExportFloater::saveTextures and
//! CacheReadResponder::saveTexturesWorker / completed
//! (indra/newview/daeexport.cpp, Latif Khalifa and Cinder Biscuits, LGPL
//! 2.1): a texture that does not arrive within a minute is left out, the
//! others are still written. The Legacy Viewer saves one texture per frame
//! from its texture cache; here three at a time, decoded and encoded on
//! workers.

use super::storage::Stored;
use super::{ImageFormat, TextureFiles};
use crate::scene::Scene;
use crossbeam_channel::Receiver;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// TEXTURE_DOWNLOAD_TIMEOUT.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Textures fetched and written at once.
const PARALLEL: usize = 3;
/// The pixels asked of a texture: its full size (16384 is past the
/// largest texture a grid serves).
const FULL_SIZE_PX: f32 = 16384.0;

struct Job {
    id: Uuid,
    permit: TexturePermit,
    path: PathBuf,
    since: Instant,
    writing: Option<Receiver<Result<(), String>>>,
}

pub enum TexturePermit {
    Inventory,
    Upload(Arc<Stored>),
}

/// The texture files of one export, written over the next frames.
pub struct TextureSaver {
    format: ImageFormat,
    queue: VecDeque<(Uuid, PathBuf, TexturePermit)>,
    active: Vec<Job>,
    pub total: usize,
    /// Only successful writes from this run may be named by the model.
    pub written: HashSet<Uuid>,
    /// To keep resident while they are written (drained by the app).
    pub wanted_images: HashSet<Uuid>,
}

impl TextureSaver {
    /// The textures of `files`, beside `model` (their folder).
    pub fn new(files: &TextureFiles, model: &Path, format: ImageFormat, mut permits: HashMap<Uuid, TexturePermit>) -> Self {
        let folder = model.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut queue: Vec<_> = files
            .names
            .iter()
            .filter_map(|(id, name)| Some((*id, folder.join(format!("{name}.{}", files.extension)), permits.remove(id)?)))
            .collect();
        queue.sort_by(|a, b| a.1.cmp(&b.1));
        Self {
            format,
            total: queue.len(),
            queue: queue.into(),
            active: Vec::new(),
            written: HashSet::new(),
            wanted_images: HashSet::new(),
        }
    }

    pub fn left(&self) -> usize {
        self.queue.len() + self.active.len()
    }

    /// One frame of work: start, watch and finish the textures.
    pub fn poll(&mut self, ctx: &egui::Context, scene: &mut Scene, now: Instant) {
        while self.active.len() < PARALLEL
            && let Some((id, path, permit)) = self.queue.pop_front()
        {
            self.active.push(Job {
                id,
                permit,
                path,
                since: now,
                writing: None,
            });
        }
        let format = self.format;
        let mut finished = Vec::new();
        for (n, job) in self.active.iter_mut().enumerate() {
            if let Some(rx) = &job.writing {
                match rx.try_recv() {
                    Ok(result) => finished.push((n, result)),
                    Err(crossbeam_channel::TryRecvError::Disconnected) => finished.push((n, Err("texture worker stopped".into()))),
                    Err(crossbeam_channel::TryRecvError::Empty) => {}
                }
                continue;
            }
            if now.duration_since(job.since) > TIMEOUT {
                log::warn!("object export: texture timed out");
                finished.push((n, Err("timed out".into())));
                continue;
            }
            let source = if let TexturePermit::Upload(bytes) = &job.permit {
                Source::Upload(bytes.clone())
            } else {
                self.wanted_images.insert(job.id);
                scene.textures.note_usage_fixed(&job.id, FULL_SIZE_PX);
                let source = scene.textures.preview_source(&job.id);
                if source.local.is_none() && !source.procedural && source.decoded != Some(0) {
                    continue;
                }
                Source::Inventory(source)
            };
            let (tx, rx) = crossbeam_channel::bounded(1);
            job.writing = Some(rx);
            let (id, path, wake) = (job.id, job.path.clone(), ctx.clone());
            scene.jobs.execute(move || {
                let _ = tx.send(write(id, source, &path, format));
                wake.request_repaint();
            });
        }
        for (n, result) in finished.into_iter().rev() {
            let job = self.active.swap_remove(n);
            match result {
                Ok(()) => {
                    self.written.insert(job.id);
                }
                Err(reason) => log::warn!("object export: a texture was not saved: {reason}"),
            }
            if matches!(job.permit, TexturePermit::Upload(_)) {
                scene.jobs.discard(job);
            }
        }
    }
}

enum Source {
    /// Only an independently qualifying item permits the usual preview
    /// lookups (including local and procedural pixels).
    Inventory(crate::scene::textures::PreviewSource),
    Upload(Arc<Stored>),
}

/// CacheReadResponder::completed. A comment grants access only to the
/// bytes it came from. Never resolve a second source by UUID or path.
fn write(id: Uuid, source: Source, path: &Path, format: ImageFormat) -> Result<(), String> {
    let image = match source {
        Source::Upload(original) => {
            let data = original.read().map_err(|e| e.to_string())?;
            // HTTP completion and a readable COM marker do not prove that
            // the entire image arrived. Check the original even for J2C.
            let pixels = aurora_assets::j2k::decode_export_original(&data).map_err(|e| e.to_string())?;
            if format == ImageFormat::J2c {
                return crate::atomic_file::write(path, &data).map_err(|e| e.to_string());
            }
            Arc::new(aurora_render::preview::Image {
                size: [pixels.width, pixels.height],
                rgba: crate::scene::jobs::to_rgba(pixels.components, &pixels.data, (pixels.width * pixels.height) as usize).into(),
            })
        }
        Source::Inventory(source) if format == ImageFormat::J2c => {
            if source.decoded != Some(0) {
                return Err("no JPEG2000 data".into());
            }
            let data = if source.bytes.is_empty() {
                Arc::new(crate::cache::read(&source.jpeg).map_err(|e| e.to_string())?)
            } else {
                source.bytes
            };
            aurora_assets::j2k::decode_export_original(&data).map_err(|e| e.to_string())?;
            return crate::atomic_file::write(path, &data).map_err(|e| e.to_string());
        }
        Source::Inventory(source) => source.inspector_image(id).ok_or("not decoded")?,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let kind = if format == ImageFormat::Png {
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Tga
    };
    image::write_buffer_with_format(&mut out, &image.rgba, image.size[0], image.size[1], image::ColorType::Rgba8, kind)
        .map_err(|e| e.to_string())?;
    crate::atomic_file::write(path, out.get_ref()).map_err(|e| e.to_string())
}

#[test]
fn incomplete_original_never_replaces_a_saved_texture() {
    let id = Uuid::new_v4();
    let path = std::env::temp_dir().join(format!("aurora-missing-original-{id}.j2c"));
    let mut bytes = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[42; 16 * 16 * 3], true).unwrap();
    bytes.truncate(bytes.len() - 2);
    std::fs::write(&path, b"saved").unwrap();
    let original = super::storage::Storage::default().store(Arc::new(bytes)).unwrap();
    for format in ImageFormat::ALL {
        assert!(write(id, Source::Upload(original.clone()), &path, format).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"saved");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn all_formats_save_the_checked_upload_even_when_the_resident_texture_changed() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let id = Uuid::new_v4();
    let dir = std::env::temp_dir().join(format!("aurora-export-textures-{id}"));
    std::fs::create_dir(&dir).unwrap();
    let mut scene = Scene::new(dir.clone(), Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let encode = |value| aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[value; 16 * 16 * 3], true).unwrap();
    let checked = Arc::new(encode(42));
    let original = super::storage::Storage::disk_only().store(checked.clone()).unwrap();
    scene.textures.test_used(id, 1, Some(0));
    scene.textures.demo_attach_data(&id, encode(99));

    let ctx = egui::Context::default();
    let now = Instant::now();
    for format in ImageFormat::ALL {
        let files = TextureFiles::new([(id, "wood".into())], format);
        let permits = HashMap::from([(id, TexturePermit::Upload(original.clone()))]);
        let mut saver = TextureSaver::new(&files, &dir.join("model.obj"), format, permits);
        saver.poll(&ctx, &mut scene, now);
        saver.poll(&ctx, &mut scene, now);
        assert!(
            saver.left() == 0 && saver.written == HashSet::from([id]) && saver.wanted_images.is_empty(),
            "{format:?}"
        );
        let path = dir.join("wood").with_extension(format.extension());
        if format == ImageFormat::J2c {
            assert_eq!(std::fs::read(path).unwrap(), *checked);
        } else {
            assert_eq!(image::open(path).unwrap().to_rgba8().into_raw(), [42, 42, 42, 255].repeat(16 * 16));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
