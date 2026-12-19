//! Imported images that are decoded again from their files when they are
//! needed, instead of being kept.
//!
//! A row keeps the original pixels of its image, since its preview and its
//! upload are both resized from them. A folder of large images then held
//! every one of them at once, until the PC ran out of memory (#5244).
//! [`Budget`] keeps the rows as they are up to a limit; past it, a row lets
//! go of its pixels and remembers how to make them again ([`Stored`]). No
//! file is ever refused for it (#4211). Firestorm's bulk upload keeps no
//! pixels either: it goes through the file names and decodes one at a time.

use super::*;

/// The decoded bytes the rows of the queue keep between them: 16 images of
/// 4096 × 4096, or 256 of 1024 × 1024.
const KEPT_BYTES: usize = 1024 * 1024 * 1024;

/// What an image whose pixels were let go of is made from again.
enum Recipe {
    /// An image file of its own; `hash` is the one of its pixels.
    File { path: PathBuf, hash: u64 },
    /// One map of a loose material (`files::loose_material`), packed or
    /// converted from some of the files of its group; `key` is the hash of
    /// its pixels.
    Group { maps: Vec<PathBuf>, slot: usize, key: Uuid },
}

/// An image decoded again from its files each time its pixels are needed.
pub struct Stored {
    recipe: Recipe,
    /// The files it is made from, as they were when the row read them, all of
    /// them known. The group's other files are not asked about: the slots
    /// they were for may have another map by now.
    stamp: local::Stamp,
    /// Its size and channels, without the pixels.
    header: Arc<DecodedImage>,
}

impl Stored {
    /// None when the version a file was read in is not known: its pixels are
    /// then kept, since another version could not be told from it.
    fn new(recipe: Recipe, read: &local::Stamp, image: &DecodedImage) -> Option<Arc<Self>> {
        let files = match &recipe {
            Recipe::File { path, .. } => vec![path.clone()],
            Recipe::Group { maps, slot, .. } => files::loose_material_files(maps, *slot),
        };
        if files.is_empty() {
            return None;
        }
        let stamp = files
            .iter()
            .map(|file| read.iter().find(|(path, stamp)| path == file && stamp.is_some()).cloned())
            .collect::<Option<local::Stamp>>()?;
        Some(Arc::new(Self {
            recipe,
            stamp,
            header: Arc::new(DecodedImage {
                width: image.width,
                height: image.height,
                components: image.components,
                data: Vec::new(),
                discard: image.discard,
            }),
        }))
    }

    /// Decodes the image again, on a worker. A file changed since the row
    /// read it is an error: the row would otherwise go up as something its
    /// preview never showed. Its pixels are compared too: a save can keep a
    /// file's time and length.
    pub(super) fn read(&self) -> Result<Arc<DecodedImage>, String> {
        self.unchanged()?;
        let pixels = match &self.recipe {
            Recipe::File { path, hash } => {
                let pixels = files::read(path)
                    .and_then(|bytes| import_texture::decode(&bytes))
                    .map_err(files::load_error)?;
                if pixels_hash(&pixels) != *hash {
                    return Err(self.changed());
                }
                Arc::new(pixels)
            }
            Recipe::Group { maps, slot, key } => {
                let entry = files::loose_material_slots(maps, Default::default(), std::array::from_fn(|wanted| wanted == *slot))?;
                let Some(Source::Material { mut images, .. }) = entry.source else {
                    return Err(self.changed());
                };
                images[*slot]
                    .take()
                    .filter(|image| image.key == *key)
                    .map(|image| image.pixels)
                    .ok_or_else(|| self.changed())?
            }
        };
        // saved while it was being read
        self.unchanged()?;
        let size = |image: &DecodedImage| (image.width, image.height, image.components);
        if size(&pixels) != size(&self.header) {
            return Err(self.changed());
        }
        Ok(pixels)
    }

    /// The error of pixels that are not the row's any more, with every file
    /// they are made from: which of them was saved cannot be told.
    fn changed(&self) -> String {
        changed(self.stamp.iter().map(|(path, _)| path.as_path()))
    }

    fn unchanged(&self) -> Result<(), String> {
        let files: Vec<PathBuf> = self.stamp.iter().map(|(path, _)| path.clone()).collect();
        let now = local::stamp(&files);
        match self.stamp.iter().zip(&now).find(|(before, now)| before != now) {
            Some(((path, _), _)) => Err(changed(std::iter::once(path.as_path()))),
            None => Ok(()),
        }
    }
}

/// Tells two versions of an image apart, within this run only.
fn pixels_hash(image: &DecodedImage) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = foldhash::quality::FixedState::with_seed(0).build_hasher();
    hasher.write(&image.data);
    hasher.finish()
}

/// The hash of a texture's pixels, taken by the worker that read them: the
/// row may let go of them later, on the frame loop. It holds for those very
/// pixels alone, never for what the row reads next.
#[derive(Clone)]
pub struct Fingerprint {
    pixels: std::sync::Weak<DecodedImage>,
    hash: u64,
}

fn changed<'a>(files: impl Iterator<Item = &'a std::path::Path>) -> String {
    let names: Vec<_> = files.map(|file| file.file_name().unwrap_or_default().to_string_lossy()).collect();
    aurora_i18n::tr!("import-file-changed", file = names.join(" / "))
}

impl LocalImage {
    /// Its pixels, decoded again if the row let go of them (on a worker).
    pub(super) fn loaded(&self) -> Result<Arc<DecodedImage>, String> {
        self.stored.as_ref().map_or_else(|| Ok(self.pixels.clone()), |stored| stored.read())
    }
}

impl Source {
    /// Decodes again every image this copy of a row's source let go of, on
    /// the worker that needs them.
    pub(super) fn load_pixels(&mut self) -> Result<(), String> {
        let load = |image: &mut LocalImage| -> Result<(), String> {
            image.pixels = image.loaded()?;
            image.stored = None;
            Ok(())
        };
        match self {
            Self::Stored(_, stored) => *self = Self::Texture(stored.read()?),
            Self::Material { images, .. } => images.iter_mut().flatten().try_for_each(load)?,
            Self::Mesh(draft) => draft.images.values_mut().try_for_each(load)?,
            Self::Texture(_) | Self::Sound(_) | Self::Animation { .. } => {}
        }
        Ok(())
    }
}

impl Entry {
    /// Takes the hash of its pixels if it is a texture (on a worker).
    pub(super) fn take_fingerprint(&mut self) {
        self.fingerprint = match &self.source {
            Some(Source::Texture(image)) => Some(Fingerprint {
                pixels: Arc::downgrade(image),
                hash: pixels_hash(image),
            }),
            _ => None,
        };
    }

    /// Lets go of the pixels that can be made again from the row's files, and
    /// returns the source that held them, for the caller to free. None, and
    /// nothing changed, when there are none: local previews, whose pixels are
    /// shared with what they are shown on, glTF files and meshes.
    fn store_pixels(&mut self) -> Option<Source> {
        if self.local {
            return None;
        }
        let stored = match self.source.as_ref()? {
            Source::Texture(image) => {
                let known = self
                    .fingerprint
                    .as_ref()
                    .filter(|known| std::ptr::eq(known.pixels.as_ptr(), Arc::as_ptr(image)))?;
                let recipe = Recipe::File {
                    path: self.path.clone(),
                    hash: known.hash,
                };
                let stored = Stored::new(recipe, &self.read_stamp, image)?;
                Source::Stored(stored.header.clone(), stored)
            }
            Source::Material { value, images } if !self.loose_maps.is_empty() => {
                let mut images = images.clone();
                let mut any = false;
                for (slot, image) in images.iter_mut().enumerate() {
                    // a map chosen for the slot since is not the group's
                    let Some(image) = image.as_mut().filter(|image| image.from_group && image.stored.is_none()) else {
                        continue;
                    };
                    let recipe = Recipe::Group {
                        maps: self.loose_maps.clone(),
                        slot,
                        key: image.key,
                    };
                    if let Some(stored) = Stored::new(recipe, &self.read_stamp, &image.pixels) {
                        image.pixels = stored.header.clone();
                        image.stored = Some(stored);
                        any = true;
                    }
                }
                if !any {
                    return None;
                }
                Source::Material {
                    value: value.clone(),
                    images,
                }
            }
            _ => return None,
        };
        self.source.replace(stored)
    }
}

/// The decoded bytes a batch of rows keeps, counted as they are loaded.
pub(super) struct Budget {
    limit: usize,
    kept: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self::of(KEPT_BYTES)
    }
}

impl Budget {
    pub(super) fn of(limit: usize) -> Self {
        Self { limit, kept: 0 }
    }

    /// Counts a row just loaded. Past the limit it lets go of its pixels,
    /// returned for the caller to free. The first row keeps its own whatever
    /// its size: one large image alone previews as fast as it always did.
    pub(super) fn admit(&mut self, entry: &mut Entry) -> Option<Source> {
        let bytes = entry.source.as_ref().map_or(0, Source::retained_bytes);
        if self.kept > 0
            && self.kept + bytes > self.limit
            && let Some(released) = entry.store_pixels()
        {
            self.kept += entry.source.as_ref().map_or(0, Source::retained_bytes);
            return Some(released);
        }
        self.kept += bytes;
        None
    }
}

impl Entry {
    /// Its files changed or are gone: a file to fix. It stays selected, so
    /// nothing of the queue is paid for until it is loaded again, restored or
    /// left out (`Imports::estimate`). A step under way answers for itself; if
    /// the upload is cancelled first, the row keeps the error instead of going
    /// back to the ones Resume takes (`Imports::cancel_remaining`).
    fn unreadable(&mut self, error: &str) {
        self.preview_error = Some(error.into());
        match self.status {
            Status::Ready | Status::Cancelled => self.status = Status::Error(error.into()),
            Status::Preparing => self.unreadable = Some(error.into()),
            _ => {}
        }
    }
}

impl Imports {
    /// What a worker found when it read again the files of the row `id`, or
    /// of the row it is the twin of: the twin's source is the row's, so the
    /// row has the error as well, until it is loaded again.
    pub(super) fn unreadable(&mut self, id: Uuid, generation: u64, error: String) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) else {
            return;
        };
        entry.preview_pending = false;
        entry.preview_not_before = None;
        let mut from = id;
        if let Some(row) = entry.twin_of {
            entry.preview_error = Some(error.clone());
            let synced = entry.twin_synced;
            // loaded again since, the row has another source to give
            if let Some(row) = self.entries.iter_mut().find(|e| e.id == row && e.preview_generation == synced) {
                row.unreadable(&error);
                from = row.id;
            }
        } else {
            entry.unreadable(&error);
        }
        self.message_preview = Some((from, error.clone()));
        self.message = error;
    }

    /// Keeps the whole queue within the budget once a batch has joined it or
    /// a row was loaded again: each batch is loaded on its own, with no count
    /// of the rows already there.
    pub(super) fn release_pixels(&mut self, jobs: &crate::scene::jobs::Jobs) {
        self.release_past(Budget::default(), jobs);
    }

    fn release_past(&mut self, mut budget: Budget, jobs: &crate::scene::jobs::Jobs) {
        for entry in self.entries.iter_mut().filter(|entry| !entry.local) {
            if let Some(released) = budget.admit(entry) {
                jobs.discard(released);
            }
        }
    }
}

#[cfg(test)]
mod tests;
