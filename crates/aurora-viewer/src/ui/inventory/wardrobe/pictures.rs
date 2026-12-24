//! The pictures a user gives a Wardrobe card from a file or the clipboard
//! (docs/WARDROBE.md, section 10). They stay on the PC, in the account's
//! `wardrobe-pictures` folder: nothing is uploaded and no texture is
//! created on the grid. A picture is read, fitted in 512 pixels and saved
//! as a PNG by a worker; the demo, which writes nothing, keeps it in
//! memory.

use crate::world::wardrobe;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The side of a saved picture, the longest side kept while it is framed,
/// and the largest file read.
pub(super) const SIDE: u32 = 512;
const WORK_SIDE: u32 = 1536;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// What a picture is for, which says where it is kept: a card's picture in
/// the account's folder, a store's logo next to the shared catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Item,
    Logo,
}

fn folder(kind: Kind) -> Option<PathBuf> {
    wardrobe::with(|shared| match kind {
        Kind::Item => shared.pictures.clone(),
        Kind::Logo => shared.logos.clone(),
    })
}

enum Slot {
    Loading(crossbeam_channel::Receiver<Option<egui::ColorImage>>),
    /// With when a card last drew it.
    Ready(egui::TextureHandle, std::time::Instant),
    Failed,
}

impl Slot {
    /// A read that ended becomes its texture; its thread gone without an
    /// answer, a failure. Returns whether it did.
    fn arrive(&mut self, ctx: &egui::Context, name: &str, now: std::time::Instant) -> bool {
        let Slot::Loading(done) = self else { return false };
        *self = match done.try_recv() {
            Ok(Some(image)) => Slot::Ready(
                ctx.load_texture(format!("wardrobe-picture-{name}"), image, egui::TextureOptions::LINEAR),
                now,
            ),
            Ok(None) | Err(crossbeam_channel::TryRecvError::Disconnected) => Slot::Failed,
            Err(crossbeam_channel::TryRecvError::Empty) => return false,
        };
        true
    }
}

/// A picture no card drew for this long is let go (a scroll through a
/// large Wardrobe, the pictures of the account before a logout); it is
/// read again if a card shows it again.
const UNUSED_FOR: std::time::Duration = std::time::Duration::from_secs(30);
/// Pictures read at once: a fast scroll does not start a thread per card.
const READS_AT_ONCE: usize = 6;

static TEXTURES: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);
/// The demo's pictures, by name.
static MEMORY: Mutex<Option<HashMap<String, Arc<egui::ColorImage>>>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A name this module gave: nothing else is ever read from the folder,
/// whatever an account file says.
fn valid(name: &str) -> bool {
    name.strip_suffix(".png")
        .is_some_and(|stem| stem.len() == 36 && stem.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
}

fn color_image(image: &image::RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw())
}

/// The texture of a chosen picture, read off the frame thread the first
/// time it is asked for; `None` until it is there.
pub(super) fn texture(ctx: &egui::Context, kind: Kind, name: &str) -> Option<egui::TextureHandle> {
    if !valid(name) {
        return None;
    }
    let mut guard = lock(&TEXTURES);
    let slots = guard.get_or_insert_with(HashMap::new);
    let now = std::time::Instant::now();
    match slots.get_mut(name) {
        Some(Slot::Ready(texture, used)) => {
            *used = now;
            return Some(texture.clone());
        }
        Some(Slot::Failed) => return None,
        Some(slot @ Slot::Loading(_)) => {
            if slot.arrive(ctx, name, now) {
                ctx.request_repaint();
            }
            return None;
        }
        None => {}
    }
    // the reads whose card left the view end too: nobody asks for them, and
    // they would hold their places for good
    for (name, slot) in slots.iter_mut() {
        slot.arrive(ctx, name, now);
    }
    // the pictures nobody looked at lately go; past a few reads at once,
    // the next ones wait for a later frame
    slots.retain(|_, slot| !matches!(slot, Slot::Ready(_, used) if now.duration_since(*used) > UNUSED_FOR));
    if slots.values().filter(|slot| matches!(slot, Slot::Loading(_))).count() >= READS_AT_ONCE {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        return None;
    }
    let (tx, done) = crossbeam_channel::bounded(1);
    if let Some(image) = lock(&MEMORY).as_ref().and_then(|m| m.get(name).cloned()) {
        let _ = tx.send(Some((*image).clone()));
    } else if let Some(folder) = folder(kind) {
        let path = folder.join(name);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("aurora-wardrobe-picture".into()).spawn(move || {
            let read = std::fs::metadata(&path)
                .ok()
                .filter(|meta| meta.len() <= MAX_BYTES)
                .and_then(|_| std::fs::read(&path).ok())
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|image| color_image(&image.to_rgba8()));
            let _ = tx.send(read);
            ctx.request_repaint();
        });
        if spawned.is_err() {
            slots.insert(name.to_owned(), Slot::Failed);
            return None;
        }
    } else {
        slots.insert(name.to_owned(), Slot::Failed);
        return None;
    }
    slots.insert(name.to_owned(), Slot::Loading(done));
    None
}

/// Where a new picture comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    File,
    Clipboard,
}

/// A picture being chosen: the picture read, ready to be framed, `None`
/// when the user cancelled, or why it failed.
pub(super) type Job = crossbeam_channel::Receiver<Result<Option<Arc<image::RgbaImage>>, String>>;
/// A framed picture being saved: the name of its file.
pub(super) type SaveJob = crossbeam_channel::Receiver<Result<String, String>>;

fn fitted(image: image::DynamicImage, side: u32) -> image::RgbaImage {
    if image.width().max(image.height()) > side {
        image.thumbnail(side, side).to_rgba8()
    } else {
        image.to_rgba8()
    }
}

/// The square of `image` the user framed: `center` in the picture (0 to 1
/// on each axis) and `zoom` (1 shows the whole shorter side), saved `SIDE`
/// pixels wide.
pub(super) fn framed(image: &image::RgbaImage, center: [f32; 2], zoom: f32) -> image::RgbaImage {
    let (width, height) = (image.width().max(1), image.height().max(1));
    let side = ((width.min(height) as f32 / zoom.max(1.0)).round() as u32).clamp(1, width.min(height));
    let left = ((center[0] * width as f32) - side as f32 / 2.0)
        .round()
        .clamp(0.0, (width - side) as f32) as u32;
    let top = ((center[1] * height as f32) - side as f32 / 2.0)
        .round()
        .clamp(0.0, (height - side) as f32) as u32;
    let square = image::imageops::crop_imm(image, left, top, side, side).to_image();
    if side == SIDE {
        square
    } else {
        image::imageops::resize(&square, SIDE, SIDE, image::imageops::FilterType::Triangle)
    }
}

fn from_file() -> Result<Option<image::DynamicImage>, String> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter(
            aurora_i18n::tr!("wardrobe-picture-filter"),
            &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tga"],
        )
        .pick_file()
    else {
        return Ok(None);
    };
    let unreadable = || aurora_i18n::tr!("wardrobe-picture-unreadable").to_owned();
    if std::fs::metadata(&path).map_err(|_| unreadable())?.len() > MAX_BYTES {
        return Err(aurora_i18n::tr!("wardrobe-picture-too-large").to_owned());
    }
    let bytes = std::fs::read(&path).map_err(|_| unreadable())?;
    decode(&path, &bytes).map(Some).map_err(|_| unreadable())
}

/// A picture's format is the one its bytes tell, whatever its name; a TGA
/// has nothing in its bytes to tell it by, and goes by its name.
fn decode(path: &std::path::Path, bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    let format = image::guess_format(bytes).or_else(|_| image::ImageFormat::from_path(path))?;
    image::load_from_memory_with_format(bytes, format)
}

fn from_clipboard() -> Result<Option<image::DynamicImage>, String> {
    let empty = || aurora_i18n::tr!("wardrobe-picture-no-clipboard").to_owned();
    let mut board = arboard::Clipboard::new().map_err(|_| empty())?;
    let copied = board.get_image().map_err(|_| empty())?;
    let (width, height) = (copied.width as u32, copied.height as u32);
    image::RgbaImage::from_raw(width, height, copied.bytes.into_owned())
        .map(|image| Some(image::DynamicImage::ImageRgba8(image)))
        .ok_or_else(empty)
}

/// Reads a picture off the frame thread: the file dialog blocks, and so
/// may the clipboard.
pub(super) fn choose(ctx: &egui::Context, from: From) -> Job {
    let (tx, job) = crossbeam_channel::bounded(1);
    let ctx = ctx.clone();
    let failed = tx.clone();
    let spawned = std::thread::Builder::new().name("aurora-wardrobe-picture".into()).spawn(move || {
        let chosen = match from {
            From::File => from_file(),
            From::Clipboard => from_clipboard(),
        };
        let _ = tx.send(chosen.map(|image| image.map(|image| Arc::new(fitted(image, WORK_SIDE)))));
        ctx.request_repaint();
    });
    if let Err(error) = spawned {
        let _ = failed.send(Err(error.to_string()));
    }
    job
}

/// Saves a framed picture as a PNG of its folder, off the frame thread;
/// the demo keeps it in memory.
pub(super) fn save(ctx: &egui::Context, kind: Kind, image: image::RgbaImage) -> SaveJob {
    store(ctx, kind, image, |_| format!("{}.png", uuid::Uuid::new_v4()))
}

/// Saves a kept look under a name drawn from its pixels: the same look
/// kept again (each login, or by two items of one framing) is the same
/// file, written once.
pub(super) fn save_kept(ctx: &egui::Context, image: image::RgbaImage) -> SaveJob {
    store(ctx, Kind::Item, image, content_name)
}

fn content_name(image: &image::RgbaImage) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::new()
        .chain_update(image.width().to_le_bytes())
        .chain_update(image.height().to_le_bytes())
        .chain_update(image.as_raw())
        .finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    format!("{}.png", uuid::Uuid::from_bytes(bytes))
}

fn store(ctx: &egui::Context, kind: Kind, image: image::RgbaImage, name_of: fn(&image::RgbaImage) -> String) -> SaveJob {
    let (tx, job) = crossbeam_channel::bounded(1);
    let folder = folder(kind);
    let ctx = ctx.clone();
    let failed = tx.clone();
    let spawned = std::thread::Builder::new().name("aurora-wardrobe-picture".into()).spawn(move || {
        let name = name_of(&image);
        let saved = match &folder {
            Some(folder) if folder.join(&name).is_file() => Ok(()),
            Some(folder) => {
                let mut bytes = Vec::new();
                image::DynamicImage::ImageRgba8(image)
                    .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
                    .map_err(|error| error.to_string())
                    .and_then(|()| std::fs::create_dir_all(folder).map_err(|error| error.to_string()))
                    .and_then(|()| crate::atomic_file::write(&folder.join(&name), &bytes).map_err(|error| error.to_string()))
            }
            None => {
                lock(&MEMORY)
                    .get_or_insert_with(HashMap::new)
                    .insert(name.clone(), Arc::new(color_image(&image)));
                Ok(())
            }
        };
        let _ = tx.send(saved.map(|()| name));
        ctx.request_repaint();
    });
    if let Err(error) = spawned {
        let _ = failed.send(Err(error.to_string()));
    }
    job
}

/// The picture being framed, as a texture for the framing dialog.
pub(super) fn preview(ctx: &egui::Context, image: &image::RgbaImage) -> egui::TextureHandle {
    ctx.load_texture("wardrobe-picture-framing", color_image(image), egui::TextureOptions::LINEAR)
}

/// Forgets a picture that no card shows any more, and deletes its file.
pub(super) fn discard(kind: Kind, name: &str) {
    if !valid(name) {
        return;
    }
    if let Some(slots) = lock(&TEXTURES).as_mut() {
        slots.remove(name);
    }
    if let Some(memory) = lock(&MEMORY).as_mut() {
        memory.remove(name);
    }
    if let Some(folder) = folder(kind) {
        let path: PathBuf = folder.join(name);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("Cannot delete a Wardrobe picture: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tga_goes_by_its_name_and_the_others_by_their_bytes() {
        let picture = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255])));
        let bytes = |format| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut bytes, format).expect("written");
            bytes.into_inner()
        };
        let read = |name: &str, bytes: &[u8]| decode(std::path::Path::new(name), bytes).map(|image| image.to_rgba8().dimensions());
        assert_eq!(read("look.TGA", &bytes(image::ImageFormat::Tga)).expect("a TGA"), (4, 2));
        assert_eq!(
            read("look.tga", &bytes(image::ImageFormat::Png)).expect("a PNG by another name"),
            (4, 2)
        );
        assert!(read("look.png", b"nothing").is_err());
    }

    /// A read that ended while its card was out of view gives its place
    /// back, a dead thread's too.
    #[test]
    fn a_read_nobody_waits_for_ends_all_the_same() {
        let ctx = egui::Context::default();
        let now = std::time::Instant::now();
        let (tx, done) = crossbeam_channel::bounded(1);
        let mut slot = Slot::Loading(done);
        assert!(!slot.arrive(&ctx, "a", now) && matches!(slot, Slot::Loading(_)));
        tx.send(Some(egui::ColorImage::filled([1, 1], egui::Color32::BLACK))).expect("sent");
        assert!(slot.arrive(&ctx, "a", now) && matches!(slot, Slot::Ready(..)));
        let (tx, done) = crossbeam_channel::bounded::<Option<egui::ColorImage>>(1);
        drop(tx);
        let mut slot = Slot::Loading(done);
        assert!(slot.arrive(&ctx, "b", now) && matches!(slot, Slot::Failed));
    }

    #[test]
    fn only_the_names_this_module_gives_are_read() {
        assert!(valid(&format!("{}.png", uuid::Uuid::new_v4())));
        // a kept look's name is valid, and the same for the same pixels
        let look = image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
        assert!(valid(&content_name(&look)));
        assert_eq!(content_name(&look), content_name(&look.clone()));
        assert_ne!(content_name(&look), content_name(&image::RgbaImage::new(8, 8)));
        for name in [
            "../../secret.png",
            "a.png",
            "x/y.png",
            "00000000-0000-0000-0000-00000000000g.png",
            "picture.jpg",
            "",
        ] {
            assert!(!valid(name), "{name}");
        }
    }

    #[test]
    fn a_large_picture_is_fitted_and_a_small_one_kept() {
        let large = image::DynamicImage::ImageRgba8(image::RgbaImage::new(2048, 1024));
        let fitted_large = fitted(large, 512);
        assert_eq!((fitted_large.width(), fitted_large.height()), (512, 256));
        let small = image::DynamicImage::ImageRgba8(image::RgbaImage::new(200, 300));
        let fitted_small = fitted(small, 512);
        assert_eq!((fitted_small.width(), fitted_small.height()), (200, 300));
    }

    #[test]
    fn a_framed_picture_is_the_square_the_user_chose() {
        // a wide picture, red at the left and blue at the right
        let mut wide = image::RgbaImage::new(400, 200);
        for (x, _, pixel) in wide.enumerate_pixels_mut() {
            *pixel = if x < 200 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            };
        }
        let left = framed(&wide, [0.0, 0.5], 1.0);
        assert_eq!((left.width(), left.height()), (SIDE, SIDE));
        assert_eq!(left.get_pixel(SIDE / 2, SIDE / 2).0, [255, 0, 0, 255]);
        // panned to the right edge: the frame stays inside the picture
        let right = framed(&wide, [1.0, 0.5], 1.0);
        assert_eq!(right.get_pixel(SIDE / 2, SIDE / 2).0, [0, 0, 255, 255]);
        // zoomed in on the middle: half of each colour
        let middle = framed(&wide, [0.5, 0.5], 4.0);
        assert_eq!(middle.get_pixel(2, SIDE / 2).0, [255, 0, 0, 255]);
        assert_eq!(middle.get_pixel(SIDE - 3, SIDE / 2).0, [0, 0, 255, 255]);
    }
}
