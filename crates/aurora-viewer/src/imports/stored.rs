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
use std::time::Duration;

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
    /// `Entry::scanned` of its row.
    scanned: Option<Arc<Path>>,
    /// Its size and channels, without the pixels.
    header: Arc<DecodedImage>,
}

impl Stored {
    /// None when the version a file was read in is not known: its pixels are
    /// then kept, since another version could not be told from it.
    fn new(recipe: Recipe, read: &local::Stamp, scanned: Option<Arc<Path>>, image: &DecodedImage) -> Option<Arc<Self>> {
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
            scanned,
            header: Arc::new(DecodedImage {
                width: image.width,
                height: image.height,
                components: image.components,
                data: Vec::new(),
                discard: image.discard,
            }),
        }))
    }

    /// Decodes the image again, on a worker. Pixels that are not the row's
    /// any more are an error: it would otherwise go up as something its
    /// preview never showed. The pixels alone decide, not the files' times: a
    /// copy or a backup can touch a file, and a save can keep its time.
    pub(super) fn read(&self) -> Result<Arc<DecodedImage>, Unread> {
        self.read_within(&mut WAITS.iter())
    }

    fn read_within(&self, waits: &mut std::slice::Iter<Duration>) -> Result<Arc<DecodedImage>, Unread> {
        patiently(waits, || {
            self.open()?;
            self.decode()
        })
    }

    /// Whether `read` would give the row's pixels, on a worker. Only a file
    /// whose time or length moved is decoded for it.
    fn check(&self, waits: &mut std::slice::Iter<Duration>) -> Result<(), Unread> {
        patiently(waits, || {
            self.open()?;
            if self.moved().is_empty() { Ok(()) } else { self.decode().map(drop) }
        })
    }

    /// Its files are there, and no other program keeps them from being read.
    /// A scanned folder leaves links out, so one put there since is not the
    /// row's file, wherever it leads.
    fn open(&self) -> Result<(), Unread> {
        if let Some(folder) = &self.scanned {
            let linked = |path: &Path| path.symlink_metadata().is_ok_and(|found| found.file_type().is_symlink());
            let files = self.stamp.iter().map(|(path, _)| path);
            let linked: Vec<PathBuf> = files
                .filter(|path| path.ancestors().take_while(|part| *part != &**folder).any(linked))
                .cloned()
                .collect();
            if !linked.is_empty() {
                return Err(Unread::Changed(linked));
            }
        }
        let mut held = Vec::new();
        for (path, _) in &self.stamp {
            match std::fs::File::open(path) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(self.changed()),
                Err(_) => held.push(path.clone()),
            }
        }
        if held.is_empty() { Ok(()) } else { Err(Unread::Held(held)) }
    }

    fn decode(&self) -> Result<Arc<DecodedImage>, Unread> {
        // another program took a file since `open`, or a file that was
        // replaced may not be an image at all
        let failed = |error: String| match self.open() {
            Err(held) => held,
            Ok(()) if self.moved().is_empty() => Unread::Failed(error),
            Ok(()) => self.changed(),
        };
        let pixels = match &self.recipe {
            Recipe::File { path, hash } => files::read(path)
                .and_then(|bytes| import_texture::decode(&bytes))
                .map(|pixels| (pixels_hash(&pixels) == *hash).then(|| Arc::new(pixels)))
                .map_err(files::load_error),
            Recipe::Group { maps, slot, key } => {
                files::loose_material_slots(maps, Default::default(), std::array::from_fn(|wanted| wanted == *slot)).map(|entry| {
                    let Some(Source::Material { mut images, .. }) = entry.source else {
                        return None;
                    };
                    images[*slot].take().filter(|image| image.key == *key).map(|image| image.pixels)
                })
            }
        };
        let size = |image: &DecodedImage| (image.width, image.height, image.components);
        pixels
            .map_err(failed)?
            .filter(|pixels| size(pixels) == size(&self.header))
            .ok_or_else(|| self.changed())
    }

    /// The files whose time or length is not the one the row read them with.
    fn moved(&self) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = self.stamp.iter().map(|(path, _)| path.clone()).collect();
        let now = local::stamp(&files);
        let before = self.stamp.iter();
        before
            .zip(now)
            .filter(|(before, now)| *before != now)
            .map(|(_, (path, _))| path)
            .collect()
    }

    /// The error of pixels that are not the row's any more: the files that
    /// moved, or every file they are made from when none tells.
    fn changed(&self) -> Unread {
        let moved = self.moved();
        Unread::Changed(if moved.is_empty() {
            self.stamp.iter().map(|(path, _)| path.clone()).collect()
        } else {
            moved
        })
    }
}

/// The waits before a file another program holds is tried again: most are
/// done with it by then.
const WAITS: [Duration; 3] = [Duration::from_millis(100), Duration::from_millis(300), Duration::from_millis(600)];

/// Tries again, after each of `waits`, while a file is held. A decode that
/// fails is tried again too: its file is the one the row was decoded from, so
/// what stopped it may pass (a program that took the file since
/// `Stored::open` and gave it back).
fn patiently<T>(waits: &mut std::slice::Iter<Duration>, mut attempt: impl FnMut() -> Result<T, Unread>) -> Result<T, Unread> {
    loop {
        let result = attempt();
        if !matches!(result, Err(Unread::Held(_) | Unread::Failed(_))) {
            return result;
        }
        let Some(wait) = waits.next() else {
            return result;
        };
        std::thread::sleep(*wait);
    }
}

/// Why the pixels a row let go of could not be made again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// These files are gone, or are not what the row read any more.
    Changed(Vec<PathBuf>),
    /// These files are there, and cannot be opened now.
    Held(Vec<PathBuf>),
    /// Anything else, such as no memory left.
    Failed(String),
}

impl Unread {
    /// The error of two images of one row: the files of both to fix.
    fn and(self, other: Self) -> Self {
        let both = |mut files: Vec<PathBuf>, more: Vec<PathBuf>| {
            for file in more {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
            files
        };
        match (self, other) {
            (Self::Changed(files), Self::Changed(more)) => Self::Changed(both(files, more)),
            (Self::Changed(files), _) | (_, Self::Changed(files)) => Self::Changed(files),
            (Self::Held(files), Self::Held(more)) => Self::Held(both(files, more)),
            (Self::Held(files), _) | (_, Self::Held(files)) => Self::Held(files),
            (failed, _) => failed,
        }
    }

    /// Tries `read` on every item, so that the error has all their files.
    fn of_all<T>(items: impl Iterator<Item = T>, mut read: impl FnMut(T) -> Result<(), Self>) -> Result<(), Self> {
        items.filter_map(|item| read(item).err()).reduce(Self::and).map_or(Ok(()), Err)
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = |files: &[PathBuf]| {
            let names: Vec<_> = files
                .iter()
                .map(|file| file.file_name().unwrap_or_default().to_string_lossy())
                .collect();
            names.join(" / ")
        };
        match self {
            Self::Changed(files) => f.write_str(&aurora_i18n::tr!("import-file-changed", file = names(files))),
            Self::Held(files) => f.write_str(&aurora_i18n::tr!("import-file-held", file = names(files))),
            Self::Failed(error) => f.write_str(error),
        }
    }
}

impl From<String> for Unread {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl From<Unread> for String {
    fn from(error: Unread) -> Self {
        error.to_string()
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

impl LocalImage {
    /// Its pixels, decoded again if the row let go of them (on a worker).
    pub(super) fn loaded(&self) -> Result<Arc<DecodedImage>, Unread> {
        self.loaded_within(&mut WAITS.iter())
    }

    fn loaded_within(&self, waits: &mut std::slice::Iter<Duration>) -> Result<Arc<DecodedImage>, Unread> {
        match &self.stored {
            Some(stored) => stored.read_within(waits),
            None => Ok(self.pixels.clone()),
        }
    }
}

impl Source {
    /// Decodes again every image this copy of a row's source let go of, on
    /// the worker that needs them.
    pub(super) fn load_pixels(&mut self) -> Result<(), Unread> {
        let mut waits = WAITS.iter();
        let load = |image: &mut LocalImage| -> Result<(), Unread> {
            image.pixels = image.loaded_within(&mut waits)?;
            image.stored = None;
            Ok(())
        };
        match self {
            Self::Stored(_, stored) => *self = Self::Texture(stored.read()?),
            Self::Material { images, .. } => Unread::of_all(images.iter_mut().flatten(), load)?,
            Self::Mesh(draft) => Unread::of_all(draft.images.values_mut(), load)?,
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
                let stored = Stored::new(recipe, &self.read_stamp, self.scanned.clone(), image)?;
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
                    if let Some(stored) = Stored::new(recipe, &self.read_stamp, self.scanned.clone(), &image.pixels) {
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

    /// The budget of a batch that joins rows keeping `kept` bytes already.
    pub(super) fn after(self, kept: usize) -> Self {
        Self { kept, ..self }
    }

    /// What is left of it once `rows`, loaded with it, joined: the next
    /// load of the same batch (a folder dropped beside files) counts them.
    pub(super) fn after_rows(&self, rows: &[Entry]) -> Self {
        let loaded: usize = rows
            .iter()
            .filter_map(|entry| entry.source.as_ref())
            .map(Source::retained_bytes)
            .sum();
        Self {
            limit: self.limit,
            kept: self.kept + loaded,
        }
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

/// The look at the files of an upload before its first step.
#[derive(Default)]
pub(super) enum Check {
    #[default]
    Done,
    /// `Imports::start` made the steps; the next `poll` looks.
    Due,
    Running(Uuid),
}

/// The turn of a preview that decodes a row's files again: given back, and
/// the next one asked for, once its pixels are gone.
pub(super) struct Turn {
    held: Option<Arc<()>>,
    wake: egui::Context,
}
impl Drop for Turn {
    fn drop(&mut self) {
        if self.held.take().is_some() {
            self.wake.request_repaint();
        }
    }
}

impl Source {
    /// The maps of this material that were let go of.
    fn stored(&self) -> Vec<Arc<Stored>> {
        match self {
            Self::Material { images, .. } => map_images(images).filter_map(|(_, image)| image.stored.clone()).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn lets_go(&self) -> bool {
        matches!(self, Self::Stored(..)) || !self.stored().is_empty()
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
    /// row has the error as well, until it is loaded again. A file that is
    /// only held by another program fails the preview alone: the upload looks
    /// at it again before it pays for anything.
    pub(super) fn unreadable(&mut self, id: Uuid, generation: u64, error: Unread) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) else {
            return;
        };
        let changed = matches!(error, Unread::Changed(_));
        let error = error.to_string();
        entry.preview_pending = false;
        entry.preview_not_before = None;
        let mut from = id;
        if let Some(row) = entry.twin_of {
            entry.preview_error = Some(error.clone());
            let synced = entry.twin_synced;
            // loaded again since, the row has another source to give
            if let Some(row) = self.entries.iter_mut().find(|e| e.id == row && e.preview_generation == synced) {
                if changed {
                    row.unreadable(&error);
                }
                from = row.id;
            }
        } else if changed {
            entry.unreadable(&error);
        } else {
            entry.preview_error = Some(error.clone());
        }
        self.message_preview = Some((from, error.clone()));
        self.message = error;
    }

    /// The files of the local preview `id` were read: what an earlier try said
    /// of them is taken back, unless the row it is the twin of says it too.
    pub(super) fn read_at_last(&mut self, id: Uuid) {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        if !entry.source.as_ref().is_some_and(Source::lets_go) {
            return;
        }
        let row = entry.twin_of.unwrap_or(id);
        let Some(error) = entry.preview_error.take() else { return };
        let told = |entry: &Entry| entry.id == row && entry.preview_error.as_ref() == Some(&error);
        if self.entries.iter().any(told) {
            return;
        }
        if let Some((from, _)) = self.message_preview.as_ref().filter(|(_, message)| *message == error)
            && (*from == row || *from == id)
        {
            self.clear_preview_message(*from);
        }
    }

    /// Whether the steps of an upload may go on: before the first one, a
    /// worker looks at the files they will be decoded from again. A file
    /// found changed at its own step would be found once the steps before it
    /// are paid for. Steps that keep their pixels wait for nothing, and files
    /// no step reads are not asked about: those of a row left out, or of a map
    /// another row sends.
    pub(super) fn files_checked(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) -> bool {
        match self.check {
            Check::Done => return true,
            Check::Running(_) => return false,
            Check::Due => {}
        }
        let read: HashSet<*const Stored> = self
            .queue
            .iter()
            .filter_map(|step| match &step.source {
                Source::Stored(_, stored) => Some(Arc::as_ptr(stored)),
                _ => None,
            })
            .collect();
        let mut rows = Vec::new();
        for entry in self.entries.iter().filter(|entry| matches!(entry.status, Status::Preparing)) {
            let mut files: Vec<Arc<Stored>> = match &entry.source {
                Some(Source::Stored(_, stored)) => vec![stored.clone()],
                Some(source) => source.stored(),
                None => Vec::new(),
            };
            files.retain(|stored| read.contains(&Arc::as_ptr(stored)));
            if !files.is_empty() {
                rows.push((entry.id, files));
            }
        }
        if rows.is_empty() {
            self.check = Check::Done;
            return true;
        }
        let request = Uuid::new_v4();
        self.check = Check::Running(request);
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            // one patience for them all: a whole folder can be held
            let mut waits = WAITS.iter();
            let failed = rows
                .into_iter()
                .filter_map(|(id, files)| {
                    let read = Unread::of_all(files.iter(), |stored| stored.check(&mut waits));
                    read.err().map(|error| (id, error))
                })
                .collect();
            let _ = tx.send(Worker::Checked(request, failed));
            wake.request_repaint();
        });
        false
    }

    /// The answer of that look. With a file to fix nothing is sent or paid
    /// for, and the other rows are as they were before Upload.
    pub(super) fn checked(&mut self, request: Uuid, failed: Vec<(Uuid, Unread)>) {
        if !matches!(self.check, Check::Running(id) if id == request) {
            return;
        }
        self.check = Check::Done;
        let Some((first, error)) = failed.first() else {
            return;
        };
        let (first, message) = (*first, error.to_string());
        log::warn!("import: nothing uploaded, {} rows cannot be read again: {message}", failed.len());
        let failed: HashMap<Uuid, Unread> = failed.into_iter().collect();
        for entry in &mut self.entries {
            if !matches!(entry.status, Status::Preparing) {
                continue;
            }
            if let Some(error @ Unread::Changed(_)) = failed.get(&entry.id) {
                entry.unreadable(&error.to_string());
            }
        }
        self.stop(Some(first), message);
    }

    /// Ends an upload that cannot read a file of the row `from`. The rows not
    /// sent are as they were before Upload, but for those with a file to fix.
    fn stop(&mut self, from: Option<Uuid>, message: String) {
        self.message_preview = from.map(|id| (id, message.clone()));
        self.message = message;
        for entry in &mut self.entries {
            if matches!(entry.status, Status::Preparing) {
                entry.status = entry.unreadable.take().map_or(Status::Ready, Status::Error);
            }
        }
        self.cancel_remaining();
    }

    /// Another program holds a file of the current step: no row is at fault,
    /// and Upload takes the rest up again.
    pub(super) fn held(&mut self, error: &Unread) {
        let Some((_, step)) = self.current.take() else { return };
        let message = error.to_string();
        log::warn!("import: upload stopped at {}: {message}", step.name);
        let row = self.rows_of(&step).first().copied();
        self.stop(row, message);
    }

    /// The turn of a preview of `source`, or None while another one decodes a
    /// row again: going quickly through a queue would decode all the rows
    /// passed at once. A row that keeps its pixels never waits.
    pub(super) fn preview_turn(&self, source: &Source, ctx: &egui::Context) -> Option<Turn> {
        let lets_go = source.lets_go();
        (!lets_go || Arc::strong_count(&self.reading) == 1).then(|| Turn {
            held: lets_go.then(|| self.reading.clone()),
            wake: ctx.clone(),
        })
    }

    /// The decoded bytes the rows of the queue keep (`release_past`).
    fn kept(&self) -> usize {
        let rows = self.entries.iter().filter(|entry| !entry.local);
        rows.filter_map(|entry| entry.source.as_ref()).map(Source::retained_bytes).sum()
    }

    /// The budget of a batch about to be loaded: what the queue leaves of it.
    pub(super) fn batch_budget(&self) -> Budget {
        Budget::default().after(self.kept())
    }

    /// Keeps the whole queue within the budget once a batch has joined it or
    /// a row was loaded again or staged.
    pub fn release_pixels(&mut self, jobs: &crate::scene::jobs::Jobs) {
        self.release_past(Budget::default(), jobs);
    }

    fn release_past(&mut self, mut budget: Budget, jobs: &crate::scene::jobs::Jobs) {
        let mut rows = HashMap::new();
        for entry in self.entries.iter_mut().filter(|entry| !entry.local) {
            if let Some(released) = budget.admit(entry) {
                jobs.discard(released);
                rows.insert(entry.id, (entry.preview_generation, entry.source.clone()));
            }
        }
        // a twin has its row's source, and would keep the pixels for it; a
        // staged one is a local preview of its own
        for twin in self.entries.iter_mut().filter(|entry| !entry.staged) {
            if let Some((generation, Some(source))) = twin.twin_of.and_then(|row| rows.get(&row))
                && twin.twin_synced == *generation
            {
                jobs.discard(twin.source.replace(source.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests;
