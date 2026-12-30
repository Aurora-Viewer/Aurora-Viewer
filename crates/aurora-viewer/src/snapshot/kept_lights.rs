//! The studio lights kept on (`PlacedLight::keep`), from a session to the
//! next: one file per account and per grid (`studio_lights-<grid>.json`, in
//! the account's folder), for a place of one grid is nowhere on another.
//!
//! A light in the file is never lost to it: one that cannot be read is not
//! written over, a damaged one is copied aside before it is, a value that
//! cannot be read costs that value only, and a refused save is tried again
//! (`save_retry`). The four follow what the review of kiss-spicoli's "My
//! Lights" (K-Aurora) found. And one that finds no free number in the list
//! waits for it in the file (`KeptFile::waiting`).
//!
//! A spot's texture is kept as its item of the inventory, never as an asset
//! id: the right to copy it is looked up again at every frame. A gobo of the
//! viewer is kept by its name, and an image of this PC is not kept, as in a
//! camera preset.

use super::placed_lights::{LightTexture, PlacedLight, PlacedLights, Stays, mend_kept};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PREFIX: &str = "studio_lights-";
const SUFFIX: &str = ".json";
/// How long until a file that could not be read is tried again.
const AGAIN: Duration = Duration::from_secs(10);

/// The account's file on one grid (`grid` from `chat_log::grid_name`).
pub fn file_name(grid: &str) -> String {
    format!("{PREFIX}{grid}{SUFFIX}")
}

/// Whether `name` is one of [`file_name`]'s, for the settings backup: a name
/// read from a backup is never taken as a path.
pub fn is_file(name: &str) -> bool {
    let grid = name.strip_prefix(PREFIX).and_then(|n| n.strip_suffix(SUFFIX));
    grid.is_some_and(|g| !g.is_empty() && g.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// The files whose write was refused: tried again, once more at exit, and read
/// from here by a login meanwhile.
static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-studio-lights", "studio lights kept on");

/// The viewer closing: a file still owed is tried once more.
pub fn save_before_exit() {
    OWED.finish();
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    lights: Vec<PlacedLight>,
}

/// The account's file, as this session holds it.
#[derive(Debug, Default)]
pub struct KeptFile {
    /// None: nothing is saved (the demo, or no session).
    path: Option<PathBuf>,
    /// The lights the file holds, or will once written.
    saved: Vec<PlacedLight>,
    /// Those of them that no number was free for when the file was read, late:
    /// they stay in it, and come back once one is.
    waiting: Vec<PlacedLight>,
    /// The file is there and could not be read (another program holds it, or
    /// the last session's save is still under way): when it is tried again.
    /// Nothing is written over it until then.
    unread: Option<Instant>,
}

/// The lights in a file's bytes, and whether all of it was understood. One
/// that stays with something this build does not know (a later version's, a
/// damaged value) is left out: its place is measured from there, and read as
/// the world's it would be lost at the corner of the map. One with an unknown
/// texture (a later version's gobo) stays, with its round beam.
fn read(bytes: &[u8]) -> (Vec<PlacedLight>, bool) {
    let Ok(mut file) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (Vec::new(), false);
    };
    let known = |light: &serde_json::Value| light.get("stays").is_none_or(|stays| Stays::deserialize(stays).is_ok());
    let texture = |light: &serde_json::Value| light.get("texture").is_none_or(|t| Option::<LightTexture>::deserialize(t).is_ok());
    let mut whole = true;
    if let Some(lights) = file.get_mut("lights").and_then(serde_json::Value::as_array_mut) {
        let count = lights.len();
        lights.retain(known);
        whole = lights.len() == count && lights.iter().all(texture);
    }
    let Some(file) = crate::tolerant::from_value::<File>(file, "studio lights") else {
        return (Vec::new(), false);
    };
    whole &= !file.repaired();
    let mut lights = file.value.lights;
    let count = lights.len();
    mend_kept(&mut lights);
    whole &= lights.len() == count;
    (lights, whole)
}

/// A light as the file holds it.
fn stored(light: &PlacedLight) -> PlacedLight {
    PlacedLight {
        texture: light.texture.filter(LightTexture::lasts),
        other_place: None,
        ..*light
    }
}

/// A file of an account put back from a settings backup, after its saves under
/// way: a write of it still owed, an older one, is dropped, or it would come
/// over this one. Not on the frame thread, which would wait.
pub fn write_restored(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if !crate::saves::wait_for(path, crate::saves::BEFORE_READ) {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    OWED.write(path, bytes.to_vec())
}

/// What a settings backup takes of the file: its last state, on the disk or
/// still owed. Not on the frame thread, as [`write_restored`].
pub fn read_for_backup(path: &std::path::Path) -> Option<Vec<u8>> {
    crate::saves::wait_for(path, crate::saves::BEFORE_READ);
    OWED.owed(path).or_else(|| std::fs::read(path).ok())
}

/// Lights kept in a session that ends before its file could be read, added to
/// it by its save thread, once the saves under way are done. Refused then too,
/// the file is left as it is and these lights are not saved (AV-5470).
fn add_later(path: PathBuf, kept: Vec<PlacedLight>) {
    use crate::atomic_file::Published;
    crate::saves::in_turn(path.clone(), move || {
        let bytes = match OWED
            .owed(&path)
            .map_or_else(|| crate::atomic_file::read_published(&path), Published::Bytes)
        {
            Published::Bytes(bytes) => Some(bytes),
            Published::Absent => None,
            Published::Refused(e) => {
                log::warn!(
                    "studio lights: the file cannot be read ({e}), {} kept in this session are not saved",
                    kept.len()
                );
                return;
            }
        };
        let mut all = PlacedLights::default();
        let mut file = KeptFile {
            path: Some(path.clone()),
            ..KeptFile::default()
        };
        if let Some(bytes) = bytes {
            file.take(bytes, &mut all);
        }
        file.waiting.extend(all.restore(kept));
        if let Some(bytes) = file.changed(&all)
            && let Err(e) = OWED.write(&path, bytes)
        {
            log::warn!("studio lights not saved ({e}); kept, tried again later");
        }
    });
}

impl KeptFile {
    /// The file at `path`, its lights put in `lights`.
    pub fn open(path: PathBuf, lights: &mut PlacedLights) -> Self {
        Self::open_within(path, lights, crate::saves::BEFORE_READ)
    }

    /// [`KeptFile::open`], waiting `patience` at most for a save of the file
    /// still under way. Past it the file holds an older state: it is not read,
    /// nor written over, before that save has ended.
    fn open_within(path: PathBuf, lights: &mut PlacedLights, patience: Duration) -> Self {
        let mut file = KeptFile {
            path: Some(path.clone()),
            ..Self::default()
        };
        if !crate::saves::wait_for(&path, patience) {
            file.unread = Some(Instant::now() + AGAIN);
            return file;
        }
        // (one whose last write was refused is read from memory)
        if let Some(bytes) = OWED.owed(&path) {
            file.take(bytes, lights);
            return file;
        }
        let read = crate::tolerant::read_list(path);
        if read.save_to.is_none() {
            file.unread = Some(Instant::now() + AGAIN);
        } else if let Some(bytes) = read.bytes {
            file.take(bytes, lights);
        }
        file
    }

    /// The file's lights, beside those there are.
    fn take(&mut self, bytes: Vec<u8>, lights: &mut PlacedLights) {
        let Some(path) = &self.path else { return };
        let (kept, whole) = read(&bytes);
        if !whole {
            crate::tolerant::backup_bytes(path, bytes);
        }
        log::info!("studio lights: {} kept on", kept.len());
        self.saved.clone_from(&kept);
        self.waiting = lights.restore(kept);
    }

    /// A file that could not be read, tried again: its lights come beside
    /// those kept since. Read once, without the patience of the login: this
    /// is the frame thread.
    fn read_again(&mut self, lights: &mut PlacedLights) {
        let Some(path) = &self.path else { return };
        if !crate::saves::wait_for(path, Duration::ZERO) {
            self.unread = Some(Instant::now() + AGAIN);
            return;
        }
        match OWED.owed(path).map_or_else(|| std::fs::read(path), Ok) {
            Ok(bytes) => {
                self.unread = None;
                self.take(bytes, lights);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.unread = None,
            Err(_) => self.unread = Some(Instant::now() + AGAIN),
        }
    }

    /// What the file is to hold, if the lights kept are no longer those it
    /// has.
    fn changed(&mut self, lights: &PlacedLights) -> Option<Vec<u8>> {
        let kept = || lights.kept().chain(&self.waiting).map(stored);
        if kept().eq(self.saved.iter().copied()) {
            return None;
        }
        self.saved = kept().collect();
        let file = File {
            lights: self.saved.clone(),
        };
        serde_json::to_vec_pretty(&file)
            .inspect_err(|e| log::warn!("studio lights not saved: {e}"))
            .ok()
    }

    /// Written if the lights kept are no longer those of the file.
    pub fn save(&mut self, lights: &mut PlacedLights) {
        if self.unread.is_some_and(|at| Instant::now() >= at) {
            self.read_again(lights);
        }
        if self.waiting.iter().any(|l| lights.has_number(l.stays)) {
            self.waiting = lights.restore(std::mem::take(&mut self.waiting));
        }
        let Some(path) = self.path.clone().filter(|_| self.unread.is_none()) else {
            return;
        };
        let Some(bytes) = self.changed(lights) else { return };
        crate::saves::replace(path.clone(), move || {
            if let Err(e) = OWED.write(&path, bytes) {
                log::warn!("studio lights not saved ({e}); kept, tried again later");
            }
        });
    }

    /// The session or the viewer ends: the last save. When the file still
    /// cannot be read, the lights kept since the login are added to it later
    /// ([`add_later`]).
    pub fn close(&mut self, lights: &mut PlacedLights) {
        if self.unread.is_some() {
            self.unread = Some(Instant::now());
        }
        self.save(lights);
        let kept: Vec<_> = lights.kept().map(stored).collect();
        if let Some(path) = self.path.take_if(|_| self.unread.is_some() && !kept.is_empty()) {
            add_later(path, kept);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::gobos::Gobo;
    use crate::snapshot::placed_lights::{Kind, MAX_KEPT, MOST_READ};
    use uuid::Uuid;

    /// A folder of the test's own, taken away with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("aurora-kept-lights-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(file_name("agni"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn light(n: u8, keep: bool) -> PlacedLight {
        PlacedLight {
            slot: n,
            id: Uuid::from_u128(u128::from(n) + 1),
            keep,
            kind: Kind::Spot,
            position: [256_100.0 + f64::from(n), 256_128.0, 25.0],
            target: [256_100.0, 256_128.0, 25.0],
            ..Default::default()
        }
    }

    fn lights(list: impl IntoIterator<Item = PlacedLight>) -> PlacedLights {
        let mut all = PlacedLights::default();
        all.lights.extend(list);
        all
    }

    /// The file's lights, as a login finds them.
    fn login(path: &std::path::Path) -> (KeptFile, PlacedLights) {
        let mut found = PlacedLights::default();
        let file = KeptFile::open(path.to_owned(), &mut found);
        (file, found)
    }

    fn written(path: &std::path::Path) -> bool {
        crate::saves::wait_for(path, Duration::from_secs(10))
    }

    #[test]
    fn the_lights_kept_are_back_after_the_next_login() {
        let folder = Folder::new();
        let path = folder.file();
        let (mut file, mut now) = login(&path);
        assert!(now.lights.is_empty());
        file.save(&mut now);
        assert!(written(&path) && !path.exists(), "nothing kept: no file");
        let follows = PlacedLight {
            stays: Stays::Avatar,
            position: [2.0, 0.5, 1.0],
            target: [0.0, 0.0, 0.7],
            ..light(1, true)
        };
        let podium = PlacedLight {
            stays: Stays::Studio,
            ..PlacedLight {
                slot: 2,
                id: Uuid::from_u128(99),
                ..follows
            }
        };
        now = lights([light(0, true), follows, podium, light(3, false)]);
        file.save(&mut now);
        assert!(written(&path));
        let (_, back) = login(&path);
        assert_eq!(back.lights, [light(0, true), follows, podium], "all but the one that was not kept");
        // no longer kept: gone from the file too
        now.lights.iter_mut().for_each(|l| l.keep = false);
        file.close(&mut now);
        assert!(written(&path));
        assert!(login(&path).1.lights.is_empty());
    }

    #[test]
    fn a_texture_is_kept_by_its_item_and_never_an_image_of_the_pc() {
        let folder = Folder::new();
        let path = folder.file();
        let (item, local) = (Uuid::from_u128(0x17E3), Uuid::from_u128(0x10CA1));
        let mut now = lights([
            PlacedLight {
                texture: Some(LightTexture::Item(item)),
                ..light(0, true)
            },
            PlacedLight {
                texture: Some(LightTexture::Local(local)),
                ..light(1, true)
            },
        ]);
        let (mut file, _) = login(&path);
        file.save(&mut now);
        assert!(written(&path));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&item.to_string()) && !text.contains(&local.to_string()));
        let (_, back) = login(&path);
        let textures: Vec<_> = back.lights.iter().map(|l| l.texture).collect();
        assert_eq!(textures, [Some(LightTexture::Item(item)), None], "the light itself is kept");
        // (and it is no change to save again at each frame)
        std::fs::remove_file(&path).unwrap();
        file.save(&mut now);
        assert!(written(&path) && !path.exists());
    }

    /// A gobo is kept by its name. One of a later version costs the light its
    /// picture here, and the file is copied aside before it is saved without.
    #[test]
    fn a_gobo_is_kept_by_its_name_and_a_later_one_is_copied_aside() {
        let folder = Folder::new();
        let path = folder.file();
        let spot = PlacedLight {
            texture: Some(LightTexture::Gobo(Gobo::Window)),
            ..light(0, true)
        };
        let (mut file, _) = login(&path);
        file.save(&mut lights([spot]));
        assert!(written(&path));
        assert_eq!(login(&path).1.lights, [spot]);
        let aside = crate::tolerant::backup_path(&path);
        assert!(!aside.exists(), "all of it was understood");
        let newer = std::fs::read_to_string(&path).unwrap().replace(r#""Window""#, r#""Lighthouse""#);
        std::fs::write(&path, &newer).unwrap();
        assert_eq!(login(&path).1.lights, [PlacedLight { texture: None, ..spot }]);
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), newer);
    }

    #[test]
    fn a_light_kept_below_zero_is_back_as_it_was() {
        let folder = Folder::new();
        let path = folder.file();
        let shade = PlacedLight {
            brightness: -0.4,
            ..light(0, true)
        };
        let (mut file, _) = login(&path);
        file.save(&mut lights([shade]));
        assert!(written(&path));
        assert_eq!(login(&path).1.lights, [shade]);
    }

    /// One bad value costs that value; what could not be read is copied aside
    /// before anything is saved over it.
    #[test]
    fn a_damaged_file_costs_what_is_damaged() {
        let folder = Folder::new();
        let path = folder.file();
        let place = r#""position":[256100.0,256128.0,25.0],"target":[256100.0,256130.0,25.0]"#;
        // (the last one stays with something of a later version: its place is
        // counted from there)
        let text = format!(
            r#"{{"lights":[{{"kind":"Laser","brightness":0.7,{place}}},{{"brightness":"bright",{place}}},{{"kind":"Spot"}},
            {{"stays":"Hand","position":[0.5,0.0,1.0],"target":[0.0,0.0,1.0]}}],"later":1}}"#
        );
        std::fs::write(&path, &text).unwrap();
        let (mut file, mut found) = login(&path);
        let read: Vec<_> = found.lights.iter().map(|l| (l.kind, l.brightness, l.keep)).collect();
        assert_eq!(
            read,
            [(Kind::Bulb, 0.7, true), (Kind::Bulb, 0.5, true)],
            "but those without a place, or nowhere"
        );
        let aside = crate::tolerant::backup_path(&path);
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), text);
        found.lights.truncate(1);
        file.save(&mut found);
        assert!(written(&path));
        assert_eq!(login(&path).1.lights.len(), 1);
        // not a list of lights at all
        for bytes in [&b"{ not json"[..], b"[1,2]", b""] {
            std::fs::write(&path, bytes).unwrap();
            assert!(login(&path).1.lights.is_empty());
            assert_eq!(std::fs::read(&aside).unwrap(), bytes);
        }
    }

    /// A file held by another program at the login: nothing is written over
    /// it, and its lights come beside those kept meanwhile once it is free,
    /// one that a preset gave here too (the same id) included.
    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        let folder = Folder::new();
        let path = folder.file();
        // (a folder in its place is refused on every system)
        std::fs::create_dir(&path).unwrap();
        let (mut file, mut now) = login(&path);
        assert!(file.unread.is_some());
        now.lights.push(light(7, true));
        file.save(&mut now);
        assert!(written(&path) && path.is_dir(), "left as it is");
        // nor as another session ends, whose lights could not join it
        let (mut other, mut gone) = login(&path);
        gone.lights.push(light(8, true));
        other.close(&mut gone);
        assert!(written(&path) && path.is_dir());
        std::fs::remove_dir(&path).unwrap();
        let kept = File {
            lights: vec![light(0, true), light(7, true)],
        };
        std::fs::write(&path, serde_json::to_vec(&kept).unwrap()).unwrap();
        file.save(&mut now);
        assert_eq!(now.lights.len(), 1, "not tried again at every frame");
        file.unread = Some(Instant::now());
        file.save(&mut now);
        assert!(written(&path));
        let ids: Vec<_> = login(&path).1.lights.iter().map(|l| (l.slot, l.id.as_u128())).collect();
        assert_eq!(ids, [(0, 1), (1, 8), (7, 8)]);
    }

    /// A file read late, once lights not kept have taken every number: those
    /// of the file wait for one, and are never lost to it meanwhile.
    #[test]
    fn lights_kept_wait_for_a_free_number() {
        let folder = Folder::new();
        let path = folder.file();
        std::fs::create_dir(&path).unwrap();
        let (mut file, mut now) = login(&path);
        now.lights.extend((0..=u8::MAX).map(|n| light(n, false)));
        std::fs::remove_dir(&path).unwrap();
        let named = |n: u8, id: u128| PlacedLight {
            id: Uuid::from_u128(id),
            ..light(n, true)
        };
        let follows = PlacedLight {
            stays: Stays::Avatar,
            position: [2.0, 0.5, 1.0],
            target: [0.0, 0.0, 0.7],
            ..named(1, 1001)
        };
        let kept = File {
            lights: vec![named(0, 1000), follows],
        };
        std::fs::write(&path, serde_json::to_vec(&kept).unwrap()).unwrap();
        let ids = |lights: &PlacedLights| lights.kept().map(|l| l.id.as_u128()).collect::<Vec<_>>();
        file.unread = Some(Instant::now());
        file.save(&mut now);
        assert!(written(&path));
        assert!(ids(&now).is_empty(), "no number is free");
        assert_eq!(ids(&login(&path).1), [1000, 1001], "both are still in the file");
        // another one kept meanwhile joins them there
        now.lights[9].keep = true;
        file.save(&mut now);
        assert!(written(&path));
        assert_eq!(ids(&login(&path).1).len(), 3);
        // one light goes: the first that waits takes its number
        now.lights.retain(|l| l.slot != 5);
        file.save(&mut now);
        assert_eq!(ids(&now), [1000, 10]);
        // and the session ends with one that still waits
        file.close(&mut now);
        assert!(written(&path));
        let mut back = ids(&login(&path).1);
        back.sort_unstable();
        assert_eq!(back, [10, 1000, 1001]);
        now.lights.retain(|l| l.slot != 200);
        file.save(&mut now);
        assert!(ids(&now).contains(&1001));
        // once here, it is a light as any other: no longer kept, it goes
        now.lights.iter_mut().for_each(|l| l.keep = false);
        file.save(&mut now);
        assert!(written(&path));
        assert!(login(&path).1.lights.is_empty());
    }

    /// The world's lights and the Avatar Studio's have numbers of their own:
    /// one that waits for a number of its stage does not wait for the other's.
    #[test]
    fn a_light_waits_for_a_number_of_its_own_stage() {
        for (stays, other) in [(Stays::Place, Stays::Studio), (Stays::Studio, Stays::Place)] {
            let on = |stays: Stays, n: u8, keep: bool| PlacedLight {
                stays,
                position: [2.0, 0.5, 1.0],
                target: [0.0, 0.0, 0.7],
                ..light(n, keep)
            };
            let mut now = lights((0..=u8::MAX).map(|n| on(stays, n, false)));
            now.lights.extend((0..8).map(|n| on(other, n, false)));
            let mut file = KeptFile {
                waiting: vec![on(stays, 0, true)],
                ..KeptFile::default()
            };
            file.save(&mut now);
            assert_eq!((now.kept().count(), file.waiting.len()), (0, 1), "{stays:?}: none is free");
            now.lights.retain(|l| l.stays != other || l.slot != 5);
            file.save(&mut now);
            assert_eq!(
                (now.kept().count(), file.waiting.len()),
                (0, 1),
                "{stays:?}: one of the other stage"
            );
            now.lights.retain(|l| l.stays != stays || l.slot != 9);
            file.save(&mut now);
            let back: Vec<_> = now.kept().map(|l| (l.stays, l.slot)).collect();
            assert_eq!((back, file.waiting.len()), (vec![(stays, 9)], 0));
        }
    }

    /// The last session's save is still under way at the login: the file holds
    /// an older state, which is neither shown nor saved over the newer one.
    #[test]
    fn a_save_still_under_way_is_waited_for() {
        let folder = Folder::new();
        let path = folder.file();
        let bytes = |n| {
            serde_json::to_vec(&File {
                lights: vec![light(n, true)],
            })
            .unwrap()
        };
        std::fs::write(&path, bytes(0)).unwrap();
        let saving = crate::saves::ticket(&path);
        let mut now = PlacedLights::default();
        let mut file = KeptFile::open_within(path.clone(), &mut now, Duration::ZERO);
        now.lights.push(light(5, true));
        file.save(&mut now);
        assert_eq!(now.lights, [light(5, true)], "the older state is not shown");
        // the session ends first: its light waits for that save, and joins it
        file.close(&mut now);
        std::fs::write(&path, bytes(1)).unwrap();
        drop(saving);
        assert!(written(&path));
        assert_eq!(login(&path).1.lights, [light(1, true), light(5, true)]);
        // nothing else is written of that session
        now.lights.clear();
        file.close(&mut now);
        assert!(written(&path));
        assert_eq!(login(&path).1.lights.len(), 2);
    }

    /// A backup taken while a save is refused has the lights of now.
    #[test]
    fn a_backup_has_what_is_still_owed() {
        let folder = Folder::new();
        let path = folder.file();
        assert_eq!(read_for_backup(&path), None);
        std::fs::write(&path, b"older").unwrap();
        assert_eq!(read_for_backup(&path).as_deref(), Some(&b"older"[..]));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(OWED.write(&path, b"newer".to_vec()).is_err());
        assert_eq!(read_for_backup(&path).as_deref(), Some(&b"newer"[..]));
        std::fs::remove_dir(&path).unwrap();
        OWED.retry_now();
    }

    /// Put back from a backup, a file is the one a login reads, whatever was
    /// owed for it.
    #[test]
    fn a_restored_file_takes_the_place_of_what_was_owed() {
        let folder = Folder::new();
        let path = folder.file();
        std::fs::create_dir(&path).unwrap();
        assert!(OWED.write(&path, b"{}".to_vec()).is_err(), "refused, and owed");
        std::fs::remove_dir(&path).unwrap();
        let bytes = serde_json::to_vec(&File {
            lights: vec![light(4, true)],
        })
        .unwrap();
        write_restored(&path, &bytes).unwrap();
        OWED.retry_now();
        assert_eq!(login(&path).1.lights, [light(4, true)]);
    }

    /// The write is refused (a folder stands there): the lights are owed, and
    /// a login meanwhile finds them.
    #[test]
    fn a_refused_save_is_kept_and_written_later() {
        let folder = Folder::new();
        let path = folder.file();
        let (mut file, _) = login(&path);
        std::fs::create_dir(&path).unwrap();
        let mut now = lights([light(0, true)]);
        file.close(&mut now);
        assert!(written(&path));
        assert_eq!(login(&path).1.lights, now.lights, "read from memory");
        std::fs::remove_dir(&path).unwrap();
        OWED.retry_now();
        assert_eq!(login(&path).1.lights, now.lights);
        assert!(path.is_file());
    }

    /// A small grid may have a region at the corner of its map: a light kept
    /// there is a place of the world like another.
    #[test]
    fn a_light_at_the_corner_of_the_map_is_kept() {
        let corner = PlacedLight {
            position: [140.0, 130.0, 25.0],
            target: [140.0, 128.0, 25.0],
            ..light(0, true)
        };
        let bytes = serde_json::to_vec(&File { lights: vec![corner] }).unwrap();
        assert_eq!(read(&bytes), (vec![corner], true));
    }

    #[test]
    fn no_more_than_the_most_are_read() {
        let folder = Folder::new();
        let path = folder.file();
        let many = File {
            lights: (0..200).map(|n| light(n, true)).collect(),
        };
        std::fs::write(&path, serde_json::to_vec(&many).unwrap()).unwrap();
        assert_eq!(login(&path).1.lights.len(), MOST_READ);
        assert!(crate::tolerant::backup_path(&path).is_file(), "the others are not lost");
        // more than can be kept, when the file came late: none is dropped
        let late = File {
            lights: (0..MAX_KEPT as u8 + 5).map(|n| light(n, true)).collect(),
        };
        assert_eq!(read(&serde_json::to_vec(&late).unwrap()), (late.lights, true));
    }

    #[test]
    fn a_file_name_is_one_grids_and_never_a_path() {
        for grid in ["agni", "aditi", "custom_https___example_org_8002"] {
            assert!(is_file(&file_name(grid)), "{grid}");
        }
        for name in [
            "studio_lights-.json",
            "studio_lights-../../settings.json",
            "studio_lights-a\\b.json",
            "studio_lights-a.newer-backup.json",
            "settings.json",
            "studio_lights-agni",
        ] {
            assert!(!is_file(name), "{name}");
        }
    }

    /// Without a session, as in the demo, nothing is written.
    #[test]
    fn nothing_is_saved_without_a_file() {
        let mut now = lights([light(0, true)]);
        let mut file = KeptFile::default();
        file.save(&mut now);
        file.close(&mut now);
        assert!(file.path.is_none() && file.saved.is_empty());
    }
}
