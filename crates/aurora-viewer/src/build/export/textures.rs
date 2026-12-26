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
//! from its texture cache; here three at a time (`PARALLEL`, and `IN_HAND` for
//! those that the disk has lost), decoded and encoded on workers.
//!
//! A glTF file holds its textures: `TextureSaver::embed` fetches them the
//! same way, under the same permits, but keeps each as PNG bytes in memory,
//! written into the file once they are all here.

use super::gltf::Embedded;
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
/// Textures fetched and written at once, but for those whose file has to come
/// again.
const PARALLEL: usize = 3;
/// With these ones: each has its minute, and the memory holds the pixels of all
/// those that come back together.
const IN_HAND: usize = 4 * PARALLEL;
/// The pixels asked of a texture: its full size (16384 is past the
/// largest texture a grid serves).
const FULL_SIZE_PX: f32 = 16384.0;
/// Between two looks at one whose pixels were not to be had.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// What such a look says.
const NOT_DECODED: &str = "not decoded";

struct Job {
    id: Uuid,
    permit: TexturePermit,
    path: PathBuf,
    since: Instant,
    writing: Option<Receiver<Result<Option<Embedded>, String>>>,
    /// One that the grid has is looked at more than once, not before this: the
    /// disk may have lost what is shown of it, and its file then comes again.
    again: Option<Instant>,
}

pub enum TexturePermit {
    Inventory,
    Upload(Arc<Stored>),
}

/// What a finished saver hands back to the model's writer.
#[derive(Default)]
pub struct Saved {
    /// The textures written beside the model, or held in `embedded`.
    pub written: HashSet<Uuid>,
    /// The PNG images of an embedding saver, by texture.
    pub embedded: HashMap<Uuid, Embedded>,
}

/// The texture files of one export, written over the next frames.
pub struct TextureSaver {
    format: ImageFormat,
    /// Keep the textures in memory (`embedded`) instead of writing files.
    embed: bool,
    queue: VecDeque<(Uuid, PathBuf, TexturePermit)>,
    active: Vec<Job>,
    pub total: usize,
    /// Only successful writes from this run may be named by the model.
    pub written: HashSet<Uuid>,
    /// To keep resident while they are written (drained by the app).
    pub wanted_images: HashSet<Uuid>,
    embedded: HashMap<Uuid, Embedded>,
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
            embed: false,
            total: queue.len(),
            queue: queue.into(),
            active: Vec::new(),
            written: HashSet::new(),
            wanted_images: HashSet::new(),
            embedded: HashMap::new(),
        }
    }

    /// The textures of `files` as PNG in memory, for a glTF file (no path is
    /// written).
    pub fn embed(files: &TextureFiles, permits: HashMap<Uuid, TexturePermit>) -> Self {
        Self {
            embed: true,
            ..Self::new(files, Path::new(""), ImageFormat::Png, permits)
        }
    }

    /// The textures that reached their destination, once none is left.
    pub fn finish(self) -> Saved {
        Saved {
            written: self.written,
            embedded: self.embedded,
        }
    }

    pub fn left(&self) -> usize {
        self.queue.len() + self.active.len()
    }

    /// One frame of work: start, watch and finish the textures.
    pub fn poll(&mut self, ctx: &egui::Context, scene: &mut Scene, now: Instant) {
        // (one whose file is to come again leaves its place to the others)
        let at_work = |job: &&Job| job.writing.is_some() || job.again.is_none();
        while self.active.len() < IN_HAND
            && self.active.iter().filter(at_work).count() < PARALLEL
            && let Some((id, path, permit)) = self.queue.pop_front()
        {
            self.active.push(Job {
                id,
                permit,
                path,
                since: now,
                writing: None,
                again: None,
            });
        }
        let (format, embed) = (self.format, self.embed);
        let mut finished = Vec::new();
        for (n, job) in self.active.iter_mut().enumerate() {
            if let Some(rx) = &job.writing {
                match rx.try_recv() {
                    Ok(Err(reason)) if reason == NOT_DECODED && job.again.is_some() => job.writing = None,
                    Ok(result) => finished.push((n, result)),
                    Err(crossbeam_channel::TryRecvError::Disconnected) => finished.push((n, Err("texture worker stopped".into()))),
                    Err(crossbeam_channel::TryRecvError::Empty) => {}
                }
                continue;
            }
            if now.duration_since(job.since) > TIMEOUT {
                log::warn!("object export: texture timed out");
                let why = if job.again.is_some() { NOT_DECODED } else { "timed out" };
                finished.push((n, Err(why.into())));
                continue;
            }
            let source = if let TexturePermit::Upload(bytes) = &job.permit {
                Source::Upload(bytes.clone())
            } else {
                self.wanted_images.insert(job.id);
                scene.textures.note_usage_fixed(&job.id, FULL_SIZE_PX);
                if job.again.is_some_and(|at| now < at) {
                    continue;
                }
                let source = scene.textures.preview_source(&job.id);
                if source.local.is_none() && !source.procedural {
                    // (the disk cache may have no more of it than what the
                    // decoder read in its file)
                    let original = format == ImageFormat::J2c;
                    if original {
                        scene.textures.want_original(&job.id);
                    }
                    if source.decoded != Some(0) || (original && !scene.textures.export_complete(&job.id)) {
                        continue;
                    }
                    job.again = Some(now + LOOK_AGAIN);
                }
                Source::Inventory(source)
            };
            let (tx, rx) = crossbeam_channel::bounded(1);
            job.writing = Some(rx);
            let (id, path, wake) = (job.id, job.path.clone(), ctx.clone());
            scene.jobs.execute(move || {
                let _ = tx.send(if embed {
                    embed_png(id, source).map(Some)
                } else {
                    write(id, source, &path, format).map(|()| None)
                });
                wake.request_repaint();
            });
        }
        for (n, result) in finished.into_iter().rev() {
            let job = self.active.swap_remove(n);
            match result {
                Ok(image) => {
                    if let Some(image) = image {
                        self.embedded.insert(job.id, image);
                    }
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

/// The pixels of an uploaded original. HTTP completion and a readable COM
/// marker do not prove that the entire image arrived: the decoder checks it.
fn original_pixels(data: &[u8]) -> Result<Arc<aurora_render::preview::Image>, String> {
    let pixels = aurora_assets::j2k::decode_export_original(data).map_err(|e| e.to_string())?;
    Ok(Arc::new(aurora_render::preview::Image {
        size: [pixels.width, pixels.height],
        rgba: crate::scene::jobs::to_rgba(pixels.components, &pixels.data, (pixels.width * pixels.height) as usize).into(),
    }))
}

fn encode(image: &aurora_render::preview::Image, kind: image::ImageFormat) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut out, &image.rgba, image.size[0], image.size[1], image::ColorType::Rgba8, kind)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// A texture as PNG in memory, for a glTF file; `alpha` when a pixel is not
/// opaque (the material then blends).
fn embed_png(id: Uuid, source: Source) -> Result<Embedded, String> {
    let image = match source {
        Source::Upload(original) => original_pixels(&original.read().map_err(|e| e.to_string())?)?,
        Source::Inventory(source) => source.inspector_image(id).ok_or(NOT_DECODED)?,
    };
    Ok(Embedded {
        png: encode(&image, image::ImageFormat::Png)?,
        alpha: has_alpha(&image.rgba),
    })
}

/// Whether any RGBA pixel is not fully opaque.
fn has_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255)
}

/// CacheReadResponder::completed. A comment grants access only to the
/// bytes it came from. Never resolve a second source by UUID or path.
fn write(id: Uuid, source: Source, path: &Path, format: ImageFormat) -> Result<(), String> {
    let image = match source {
        Source::Upload(original) => {
            let data = original.read().map_err(|e| e.to_string())?;
            // Check the original even for J2C.
            let image = original_pixels(&data)?;
            if format == ImageFormat::J2c {
                return super::sidecar::write(path, &data).map_err(|e| e.to_string());
            }
            image
        }
        Source::Inventory(source) if format == ImageFormat::J2c => {
            if source.decoded != Some(0) || source.bytes.is_empty() {
                return Err("no JPEG2000 data".into());
            }
            aurora_assets::j2k::decode_export_original(&source.bytes).map_err(|e| e.to_string())?;
            return super::sidecar::write(path, &source.bytes).map_err(|e| e.to_string());
        }
        Source::Inventory(source) => source.inspector_image(id).ok_or(NOT_DECODED)?,
    };
    let kind = if format == ImageFormat::Png {
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Tga
    };
    super::sidecar::write(path, &encode(&image, kind)?).map_err(|e| e.to_string())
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
    // a glTF file gets the same checked pixels, and no file is written
    let listed = std::fs::read_dir(&dir).unwrap().count();
    let files = TextureFiles::new([(id, "wood".into())], ImageFormat::Png);
    let mut saver = TextureSaver::embed(&files, HashMap::from([(id, TexturePermit::Upload(original.clone()))]));
    saver.poll(&ctx, &mut scene, now);
    saver.poll(&ctx, &mut scene, now);
    assert_eq!(saver.left(), 0);
    let saved = saver.finish();
    assert_eq!(saved.written, HashSet::from([id]));
    let image = &saved.embedded[&id];
    assert!(!image.alpha);
    let pixels = image::load_from_memory(&image.png).unwrap().to_rgba8().into_raw();
    assert_eq!(pixels, [42, 42, 42, 255].repeat(16 * 16));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), listed);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The disk lost what some textures were shown from: their files come again
/// while the others are written, beside the model or in it. None of them is left
/// out, nor keeps the others waiting.
#[test]
fn a_texture_whose_pixels_are_not_to_be_had_is_looked_at_again() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    for embeds in [false, true] {
        let comes = Uuid::new_v4();
        let lost: [Uuid; PARALLEL] = std::array::from_fn(|_| Uuid::new_v4());
        let dir = std::env::temp_dir().join(format!("aurora-export-again-{comes}"));
        std::fs::create_dir(&dir).unwrap();
        let mut scene = Scene::new(dir.clone(), Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        // (in the order of their names, the one that comes is the last)
        let named = lost.iter().map(|id| (*id, "stone".to_owned())).chain([(comes, "wood".to_owned())]);
        let files = TextureFiles::new(named, ImageFormat::Png);
        let ids = lost.iter().chain([&comes]);
        let permits = ids.clone().map(|id| (*id, TexturePermit::Inventory)).collect();
        let mut saver = if embeds {
            TextureSaver::embed(&files, permits)
        } else {
            TextureSaver::new(&files, &dir.join("model.obj"), ImageFormat::Png, permits)
        };
        for id in ids {
            scene.textures.test_used(*id, 1, Some(0));
        }

        let start = Instant::now();
        let looks = |saver: &mut TextureSaver, scene: &mut Scene, after| {
            // (one starts what the next one hears of, then the last texture has
            // its place)
            for _ in 0..4 {
                saver.poll(&ctx, scene, start + after);
            }
            (saver.left(), saver.written.contains(&comes))
        };
        assert_eq!(looks(&mut saver, &mut scene, Duration::ZERO), (4, false));
        let file = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &[42; 16 * 16 * 3], true).unwrap();
        scene.textures.demo_attach_data(&comes, file);
        assert_eq!(looks(&mut saver, &mut scene, LOOK_AGAIN / 2), (4, false), "not at every frame");
        assert_eq!(looks(&mut saver, &mut scene, LOOK_AGAIN), (3, true));
        assert_eq!(dir.join("wood.png").exists(), !embeds);
        assert_eq!(saver.embedded.contains_key(&comes), embeds);
        // the others never come
        assert_eq!(looks(&mut saver, &mut scene, TIMEOUT), (3, true));
        assert_eq!(looks(&mut saver, &mut scene, TIMEOUT + LOOK_AGAIN), (0, true));
        assert_eq!(saver.finish().written, HashSet::from([comes]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The disk lost every texture of a large object.
#[test]
fn only_some_textures_wait_for_their_file_together() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ids: Vec<Uuid> = (0..2 * IN_HAND).map(|_| Uuid::new_v4()).collect();
    let dir = std::env::temp_dir().join(format!("aurora-export-some-{}", ids[0]));
    std::fs::create_dir(&dir).unwrap();
    let mut scene = Scene::new(dir.clone(), Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let files = TextureFiles::new(ids.iter().map(|id| (*id, "stone".to_owned())), ImageFormat::Png);
    let permits = ids.iter().map(|id| (*id, TexturePermit::Inventory)).collect();
    let mut saver = TextureSaver::embed(&files, permits);
    for id in &ids {
        scene.textures.test_used(*id, 1, Some(0));
    }
    let start = Instant::now();
    for _ in 0..ids.len() {
        saver.poll(&egui::Context::default(), &mut scene, start);
    }
    assert_eq!((saver.active.len(), saver.left()), (IN_HAND, ids.len()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_embedding_saver_needs_a_permit_and_names_png() {
    let (allowed, refused) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let files = TextureFiles::new([(allowed, "Brick".into()), (refused, "Wood".into())], ImageFormat::Png);
    let saver = TextureSaver::embed(&files, HashMap::from([(allowed, TexturePermit::Inventory)]));
    assert!(saver.embed);
    assert_eq!(saver.format, ImageFormat::Png);
    assert_eq!((saver.total, saver.left()), (1, 1));
    assert_eq!(saver.queue[0].0, allowed);
}

#[test]
fn alpha_is_any_pixel_below_opaque() {
    assert!(!has_alpha(&[1, 2, 3, 255, 4, 5, 6, 255]));
    assert!(has_alpha(&[1, 2, 3, 255, 4, 5, 6, 254]));
    assert!(!has_alpha(&[]));
}
