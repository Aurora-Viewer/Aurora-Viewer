//! Skins: a folder `skins/<name>/` containing
//! - `theme.json`  colors, radii, font sizes (see `theme.rs`)
//! - `layout.json` toolbar buttons, chat options
//! - `icons/*.png` icon overrides (same file names as the built-in icons,
//!   plus any new icon referenced from layout.json)
//!
//! Skins are loaded once into memory and hot-reloaded when a file changes.
//! Another thread looks at the files once per second ([`FileWatch`]), so
//! they cost nothing per frame.

use super::icons::Icons;
use crate::file_watch::FileWatch;
use crate::theme::Theme;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolButton {
    /// Icon file name without extension.
    pub icon: String,
    /// Command identifier (see `Command`).
    pub command: String,
    pub tooltip: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub toolbar: Vec<ToolButton>,
    /// Fraction of the bottom bar used by the chat input.
    pub chat_bar_fraction: f32,
    pub chat_toasts: bool,
    pub chat_toast_seconds: f32,
    pub name_tag_distance: f32,
    pub top_bar_height: f32,
    pub nav_bar_height: f32,
    pub bottom_bar_height: f32,
    pub button_width: f32,
}

fn tb(icon: &str, command: &str, tooltip: &str) -> ToolButton {
    ToolButton {
        icon: icon.into(),
        command: command.into(),
        tooltip: tooltip.into(),
    }
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            toolbar: vec![
                tb("Command_Chat_Icon", "conversations", aurora_i18n::tr!("common-conversations")),
                tb("Command_Speak_Icon", "speak", aurora_i18n::tr!("ui-skin-speak")),
                tb("Command_Move_Icon", "move", aurora_i18n::tr!("controls-movement-title")),
                tb("video-filled", "view", aurora_i18n::tr!("controls-camera-title")),
                #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
                tb("device-vision-pro-filled", "vr_view", aurora_i18n::tr!("vr-view")),
                tb("Command_View_Icon", "mouselook", aurora_i18n::tr!("common-mouselook-m")),
                tb("Command_People_Icon", "people", aurora_i18n::tr!("common-people")),
                // The texture library stays in the catalogue (Customize) but is
                // not on the default bar: skins/default/toolbars.xml of the
                // Legacy Viewer has no such button.
                tb("Command_Inventory_Icon", "inventory", aurora_i18n::tr!("common-inventory")),
                tb("Command_Gestures_Icon", "gestures", aurora_i18n::tr!("gesture-title")),
                tb("Command_Appearance_Icon", "appearance", aurora_i18n::tr!("common-appearance")),
                tb("Command_Search_Icon", "search", aurora_i18n::tr!("search-title")),
                tb("bolt-filled", "command_search", aurora_i18n::tr!("command-search-title")),
                tb("Command_Places_Icon", "places", aurora_i18n::tr!("common-places")),
                tb("Command_Snapshot_Icon", "snapshot", aurora_i18n::tr!("photo-title")),
                tb("movie", "director", aurora_i18n::tr!("toolbar-command-director")),
                tb("Command_Map_Icon", "worldmap", aurora_i18n::tr!("common-world-map")),
                tb("Command_MiniMap_Icon", "minimap", aurora_i18n::tr!("common-mini-map")),
                tb("Command_Performance_Icon", "performance", aurora_i18n::tr!("common-performance")),
                tb("groundsit", "sit", aurora_i18n::tr!("extra-sit-on-ground-stand-up")),
                tb("lock-filled", "movelock", aurora_i18n::tr!("movelock-title")),
                tb("AO", "ao", aurora_i18n::tr!("ao-title")),
                tb("Command_Preferences_Icon", "preferences", aurora_i18n::tr!("common-preferences")),
            ],
            chat_bar_fraction: 0.22,
            chat_toasts: true,
            chat_toast_seconds: 20.0,
            name_tag_distance: 64.0,
            top_bar_height: 22.0,
            nav_bar_height: 24.0,
            bottom_bar_height: 30.0,
            button_width: 40.0,
        }
    }
}

pub struct Skin {
    pub name: String,
    pub theme: Theme,
    pub layout: Layout,
    pub icons: Icons,
    /// The folder read, None for the built-in skin, and its files as a look saw
    /// them just before. None when one of its files could not be read at the
    /// start: the next look reads the skin again, whatever it sees.
    seen: Option<Seen>,
    /// A file of the skin to read cannot be read now (said once in the log).
    held: bool,
    /// None when the system refused its thread: no hot reload then.
    watch: Option<FileWatch<Seen>>,
}

fn skin_dirs(name: impl AsRef<Path>) -> Vec<PathBuf> {
    let name = name.as_ref();
    let mut v = vec![crate::settings::config_dir().join("skins").join(name)];
    if let Some(exe) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        v.push(exe.join("skins").join(name));
    }
    if looks_in_checkout(env!("AURORA_BUILD_PROFILE"))
        && let Some(dir) = checkout_skins()
    {
        v.push(dir.join(name));
    }
    v
}

/// Whether a build of this profile looks for skins in its source checkout:
/// development builds alone (every profile folder but `release`), as the
/// shader reload does. A published build reads the user's and the
/// executable's `skins` folders only, even when started inside a checkout.
fn looks_in_checkout(profile: &str) -> bool {
    profile != "release"
}

/// The `skins` folder of the checkout a development build was built from,
/// found at run time: above the package `cargo run` names in the environment
/// (`CARGO_MANIFEST_DIR`, read when the viewer starts, so the checkout that
/// ran it even when two checkouts share a `target`), else above the
/// executable (`<checkout>/target/<profile>/`), else above the working
/// directory. Not `env!("CARGO_MANIFEST_DIR")`: a path baked into this crate
/// would make each checkout compile it again, and a build cache could not
/// share it between two checkouts of the same commit.
fn checkout_skins() -> Option<PathBuf> {
    static FOLDER: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let starts = [
                std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from),
                std::env::current_exe().ok(),
                std::env::current_dir().ok(),
            ];
            find_checkout_skins(starts.iter().flatten().map(PathBuf::as_path), Path::is_file)
        })
        .clone()
}

/// The skins folder inside a checkout.
const CHECKOUT_SKINS: &str = "crates/aurora-viewer/skins";

/// The file that marks a checkout of this repository.
const CHECKOUT_MARK: &str = "crates/aurora-viewer/Cargo.toml";

/// Where the skins are in the nearest checkout above the first of `starts`
/// that has one, or None. The nearest only, even when that folder is missing:
/// a checkout nested in another (a task's folder inside the main repository)
/// never reads the outer one's skins. Paths are joined part by part so that
/// they use one kind of separator.
fn find_checkout_skins<'a>(starts: impl IntoIterator<Item = &'a Path>, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let join = |dir: &Path, rel: &str| rel.split('/').fold(dir.to_path_buf(), |path, part| path.join(part));
    let checkout = starts
        .into_iter()
        .find_map(|start| start.ancestors().find(|dir| is_file(&join(dir, CHECKOUT_MARK))))?;
    Some(join(checkout, CHECKOUT_SKINS))
}

/// Whether the folder changes anything: a theme, a layout or an icon (a note
/// left in `icons` is none). The template written at the first run
/// (`*.example.json`, no icon) does not. An `icons` folder that cannot be
/// listed now counts: it may hold some.
fn customises(dir: &Path) -> bool {
    let icons = dir.join("icons");
    dir.join("theme.json").is_file()
        || dir.join("layout.json").is_file()
        || match std::fs::read_dir(&icons) {
            Ok(entries) => entries.flatten().any(|icon| super::icons::is_skin_icon(&icon.path())),
            Err(_) => icons.is_dir(),
        }
}

/// The skin folder to read among `dirs`, in their order: the first that
/// customises something, else the first that exists. So the template of the
/// first run never hides a real skin that comes after the user's folder.
fn choose(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .find(|dir| customises(dir))
        .or_else(|| dirs.iter().find(|dir| dir.is_dir()))
        .cloned()
}

/// Read the theme before graphics startup so early crashes use the same skin.
pub fn recovery_theme() -> Theme {
    choose(&skin_dirs("aurora"))
        .map(|dir| dir.join("theme.json"))
        .and_then(|path| Some(parse_json(&path, read_file(&path).ok()?)))
        .unwrap_or_default()
}

/// A file of a skin with its time and size.
type FileStamp = (PathBuf, Option<SystemTime>, u64);

/// What a look at the skin folders sees: a skin is read again when it changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Seen {
    /// The folder to read ([`choose`]).
    dir: Option<PathBuf>,
    /// Its files. All of them, not the newest time alone: an icon removed, or
    /// one copied in with its older time, leaves the newest as it was.
    files: Vec<FileStamp>,
}

/// Look at a skin's folders. Waits for the disk.
fn look(dirs: &[PathBuf]) -> Seen {
    let dir = choose(dirs);
    let files = dir.as_deref().map(stamps).unwrap_or_default();
    Seen { dir, files }
}

/// The files of the skin in `dir`, in the order of their names.
fn stamps(dir: &Path) -> Vec<FileStamp> {
    // (an entry that cannot be listed stands in as the folder itself: the look
    // differs, so the skin is read and the read reports the error)
    let folder = dir.join("icons");
    let icons = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .map(|entry| entry.map_or_else(|_| folder.clone(), |e| e.path()));
    let mut files: Vec<FileStamp> = [dir.join("theme.json"), dir.join("layout.json")]
        .into_iter()
        .chain(icons)
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            Some((path, meta.modified().ok(), meta.len()))
        })
        .collect();
    // (the system lists a folder in any order)
    files.sort();
    files
}

/// Time between two looks at the skin's files.
const CHECK_EVERY: Duration = Duration::from_secs(1);

/// A file of the skin, None when it is not there. An error when it is there but
/// cannot be read now (another program holds it, or no permission).
fn read_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if path.is_file() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A JSON file of the skin as [`read_file`] gave it, its defaults when it is
/// not there or is no JSON.
fn parse_json<T: for<'de> Deserialize<'de> + Default>(path: &Path, bytes: Option<Vec<u8>>) -> T {
    let Some(bytes) = bytes else { return T::default() };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // a value this build does not read costs that value only
    crate::tolerant::from_slice(&bytes, &name)
        .map(|read| read.value)
        .unwrap_or_else(|| {
            log::warn!("{}: unreadable (using defaults)", path.display());
            T::default()
        })
}

/// The files of a skin, read before anything of it is put in use.
#[derive(Default)]
struct Files {
    dir: PathBuf,
    /// None when it is not there or cannot be read, like the layout.
    theme: Option<Vec<u8>>,
    layout: Option<Vec<u8>>,
    icons: Vec<super::icons::IconFile>,
    /// Which one is there but cannot be read now, and why.
    error: Option<String>,
}

impl Files {
    fn read(dir: &Path) -> Files {
        let (icons, mut error) = super::icons::read_skin_icons(&dir.join("icons"));
        let mut read = |name: &str| {
            let path = dir.join(name);
            read_file(&path).unwrap_or_else(|e| {
                error = Some(format!("{}: {e}", path.display()));
                None
            })
        };
        let (theme, layout) = (read("theme.json"), read("layout.json"));
        Files {
            dir: dir.to_path_buf(),
            theme,
            layout,
            icons,
            error,
        }
    }
}

impl Skin {
    pub fn load(ctx: &egui::Context, name: &str, font_scale: f32) -> Skin {
        let watch = FileWatch::start("aurora-skin", CHECK_EVERY, |name: &Path| look(&skin_dirs(name)));
        let (seen, mut files) = Skin::read(name);
        let error = files.error.take();
        let mut skin = Skin::show(ctx, name, font_scale, (seen, files), watch);
        if let Some(error) = error {
            log::warn!("skin '{name}': a file cannot be read now, its defaults until it can: {error}");
            skin.seen = None;
            skin.held = true;
        }
        skin
    }

    /// Read the skin's files.
    fn read(name: &str) -> (Seen, Files) {
        // Before the files are read: one saved meanwhile differs from what is
        // seen here, and the next look reloads it.
        let mut seen = look(&skin_dirs(name));
        // First run: write the default skin as an editable template.
        seen.dir = seen.dir.or_else(|| {
            let d = crate::settings::config_dir().join("skins").join(name);
            std::fs::create_dir_all(d.join("icons")).ok()?;
            let theme = serde_json::to_vec_pretty(&Theme::default()).ok()?;
            let layout = serde_json::to_vec_pretty(&Layout::default()).ok()?;
            // Templates only: copy to theme.json / layout.json to customise.
            std::fs::write(d.join("theme.example.json"), theme).ok()?;
            std::fs::write(d.join("layout.example.json"), layout).ok()?;
            let _ = std::fs::write(
                d.join(aurora_i18n::tr!("status-readme-txt")),
                aurora_i18n::tr!("status-aurora-viewer-skin-theme-json-colors"),
            );
            Some(d)
        });
        let files = seen.dir.as_deref().map(Files::read).unwrap_or_default();
        (seen, files)
    }

    /// Put a skin read in use. `watch` goes on from one skin to the next, so
    /// that two looks never overlap.
    fn show(ctx: &egui::Context, name: &str, font_scale: f32, (seen, files): (Seen, Files), watch: Option<FileWatch<Seen>>) -> Skin {
        let theme: Theme = parse_json(&files.dir.join("theme.json"), files.theme);
        let layout = parse_json(&files.dir.join("layout.json"), files.layout);
        theme.apply(ctx, font_scale);
        let icons = Icons::with_files(ctx, files.icons);
        log::info!(
            "skin '{name}' loaded from {}",
            seen.dir
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| "(intégré)".into())
        );
        Skin {
            name: name.to_owned(),
            theme,
            layout,
            icons,
            seen: Some(seen),
            held: false,
            watch,
        }
    }

    /// Reload when files changed. Returns true if reloaded. Called every
    /// frame: only a reload reads files here, or the try of one at each look
    /// while a file of the skin cannot be read.
    pub fn maybe_reload(&mut self, ctx: &egui::Context, font_scale: f32) -> bool {
        let Some(watch) = &mut self.watch else {
            return false;
        };
        // (the watch looks at all the folders of this name: another one than
        // the folder in use may be the one to read now)
        let Some(seen) = watch.poll(Path::new(&self.name), Instant::now()) else {
            return false;
        };
        if self.seen.as_ref() == Some(&seen) {
            self.held = false;
            return false;
        }
        let (seen, files) = Skin::read(&self.name);
        if let Some(error) = &files.error {
            // The skin in use stays, and what was seen of it: the next look
            // differs again, even when the file let go keeps its date.
            if !std::mem::replace(&mut self.held, true) {
                log::warn!("skin '{}': a file cannot be read now, tried again: {error}", self.name);
            }
            return false;
        }
        let watch = self.watch.take();
        *self = Skin::show(ctx, &self.name, font_scale, (seen, files), watch);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_watch::testing::frames;

    /// The `n`th of a series of dates.
    fn date(n: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 * n)
    }

    /// Save a file with the `n`th date: two saves in a row may share the
    /// clock's.
    fn save(path: &Path, contents: &str, n: u64) {
        std::fs::write(path, contents).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(date(n)).unwrap();
    }

    #[test]
    fn a_skin_is_reloaded_each_time_one_of_its_files_is_saved() {
        let name = format!("test-{}", uuid::Uuid::new_v4());
        let dir = crate::settings::config_dir().join("skins").join(&name);
        std::fs::create_dir_all(&dir).unwrap();
        let theme = dir.join("theme.json");
        save(&theme, r##"{ "violet": "#100000" }"##, 1);
        let ctx = egui::Context::default();
        let mut skin = Skin::load(&ctx, &name, 1.0);
        assert_eq!(skin.theme.violet, "#100000");
        // nothing changed: a look sees what the skin was read with
        let watch = skin.watch.as_mut().unwrap();
        watch.due_now();
        assert_eq!(
            frames(|| watch.poll(Path::new(&name), Instant::now())),
            *skin.seen.as_ref().unwrap()
        );
        for (n, violet) in (2..).zip(["#200000", "#300000"]) {
            save(&theme, &format!(r#"{{ "violet": "{violet}" }}"#), n);
            skin.watch.as_mut().unwrap().due_now();
            frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
            assert_eq!(skin.theme.violet, violet);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_skin_moves_to_the_folder_to_read_now() {
        let name = format!("test-{}", uuid::Uuid::new_v4());
        let dirs = skin_dirs(&name);
        let (user, shipped) = (&dirs[0], &dirs[1]);
        let ctx = egui::Context::default();
        // no folder yet: the template is written in the user's, and read
        let mut skin = Skin::load(&ctx, &name, 1.0);
        assert_eq!(skin.seen.as_ref().unwrap().dir.as_ref(), Some(user));
        // a skin beside the executable, then the user's own
        for (dir, violet) in [(shipped, "#100000"), (user, "#200000")] {
            std::fs::create_dir_all(dir).unwrap();
            save(&dir.join("theme.json"), &format!(r#"{{ "violet": "{violet}" }}"#), 1);
            skin.watch.as_mut().unwrap().due_now();
            frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
            assert_eq!(skin.seen.as_ref().unwrap().dir.as_ref(), Some(dir));
            assert_eq!(skin.theme.violet, violet);
        }
        std::fs::remove_dir_all(user).unwrap();
        std::fs::remove_dir_all(shipped).unwrap();
        // (the executable's `skins` folder, when this test made it)
        let _ = std::fs::remove_dir(shipped.parent().unwrap());
    }

    /// Only Windows lets a program keep others from reading a file.
    #[cfg(windows)]
    #[test]
    fn a_skin_file_another_program_holds_is_read_once_it_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let name = format!("test-{}", uuid::Uuid::new_v4());
        let dir = skin_dirs(&name).remove(0);
        std::fs::create_dir_all(&dir).unwrap();
        let theme = dir.join("theme.json");
        // (an antivirus may be reading the file just saved)
        let hold = |path: &Path| frames(|| std::fs::OpenOptions::new().read(true).share_mode(0).open(path).ok());
        let ctx = egui::Context::default();
        save(&theme, r##"{ "violet": "#100000" }"##, 1);
        // held at the start: the defaults, until it can be read
        let held = hold(&theme);
        let mut skin = Skin::load(&ctx, &name, 1.0);
        assert_eq!(skin.theme.violet, Theme::default().violet);
        drop(held);
        skin.watch.as_mut().unwrap().due_now();
        frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
        assert_eq!(skin.theme.violet, "#100000");
        // held after a save: the skin in use stays meanwhile
        save(&theme, r##"{ "violet": "#200000" }"##, 2);
        let held = hold(&theme);
        skin.watch.as_mut().unwrap().due_now();
        frames(|| {
            assert!(!skin.maybe_reload(&ctx, 1.0), "read while it is held");
            (!skin.watch.as_ref().unwrap().under_way()).then_some(())
        });
        assert_eq!(skin.theme.violet, "#100000");
        drop(held);
        skin.watch.as_mut().unwrap().due_now();
        frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
        assert_eq!(skin.theme.violet, "#200000");
        // read again: nothing is left to do
        skin.watch.as_mut().unwrap().due_now();
        frames(|| {
            assert!(!skin.maybe_reload(&ctx, 1.0), "read again for nothing");
            (!skin.watch.as_ref().unwrap().under_way()).then_some(())
        });
        // an icon alike: the skin changes once all of it can be read
        let icon = dir.join("icons").join("test-held.svg");
        std::fs::create_dir_all(dir.join("icons")).unwrap();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#fff"/></svg>"##;
        save(&icon, svg, 3);
        save(&theme, r##"{ "violet": "#300000" }"##, 3);
        let held = hold(&icon);
        skin.watch.as_mut().unwrap().due_now();
        frames(|| {
            assert!(!skin.maybe_reload(&ctx, 1.0), "read while an icon is held");
            (!skin.watch.as_ref().unwrap().under_way()).then_some(())
        });
        assert_eq!(skin.theme.violet, "#200000");
        // at the start, what can be read is used meanwhile
        let mut other = Skin::load(&ctx, &name, 1.0);
        assert_eq!(other.theme.violet, "#300000");
        assert!(other.icons.get("test-held").is_none());
        drop(held);
        for skin in [&mut skin, &mut other] {
            skin.watch.as_mut().unwrap().due_now();
            frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
            assert_eq!(skin.theme.violet, "#300000");
            assert!(skin.icons.get("test-held").is_some());
        }
        // held at the start, then the whole skin removed: it goes too
        let held = hold(&icon);
        let mut skin = Skin::load(&ctx, &name, 1.0);
        assert_eq!(skin.theme.violet, "#300000");
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
        skin.watch.as_mut().unwrap().due_now();
        frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
        assert_eq!(skin.theme.violet, Theme::default().violet);
        let _ = std::fs::remove_dir_all(skin_dirs(&name).remove(0));
    }

    #[test]
    fn a_theme_value_this_build_cannot_read_costs_only_that_value() {
        let dir = std::env::temp_dir().join(format!("aurora-skin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("theme.json");
        let file = serde_json::json!({ "violet": "#123456", "panel_alpha": "a newer kind of value", "a_newer_key": 1 });
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let theme: Theme = parse_json(&path, read_file(&path).unwrap());
        assert_eq!(theme.violet, "#123456");
        assert_eq!(theme.panel_alpha, Theme::default().panel_alpha);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_development_builds_look_for_skins_in_their_checkout() {
        for profile in ["debug", "ci", "debugging"] {
            assert!(looks_in_checkout(profile), "{profile}");
        }
        assert!(!looks_in_checkout("release"));
    }

    /// A stand-in file system where only these checkouts have their mark.
    fn marks<'a>(checkouts: &'a [&str]) -> impl Fn(&Path) -> bool + 'a {
        move |path| checkouts.iter().any(|co| path == Path::new(co).join(CHECKOUT_MARK))
    }

    #[test]
    fn the_checkout_skins_are_found_above_the_executable_or_the_working_directory() {
        let skins = Path::new("/co/crates/aurora-viewer/skins");
        let one = marks(&["/co"]);
        let exe = Path::new("/co/target/debug/aurora-viewer.exe");
        assert_eq!(find_checkout_skins([exe], &one).as_deref(), Some(skins));
        // an executable outside the checkout: the package `cargo run` names,
        // or the working directory, decides
        let elsewhere = Path::new("/apps/aurora-viewer.exe");
        let package = Path::new("/co/crates/aurora-viewer");
        assert_eq!(find_checkout_skins([elsewhere, package], &one).as_deref(), Some(skins));
        // no checkout: only the user's and the executable's skins folders
        assert_eq!(find_checkout_skins([elsewhere], &one), None);
        // two checkouts sharing one target: the package `cargo run` names wins
        let other = Path::new("/other/crates/aurora-viewer/skins");
        let run_from = Path::new("/other/crates/aurora-viewer");
        assert_eq!(
            find_checkout_skins([run_from, exe], marks(&["/co", "/other"])).as_deref(),
            Some(other)
        );
    }

    #[test]
    fn a_nested_checkout_never_reads_the_outer_one_s_skins() {
        let exe = Path::new("/outer/work/task/target/debug/aurora-viewer.exe");
        // the inner checkout's folder, whether it is there now or not
        let inner = Path::new("/outer/work/task/crates/aurora-viewer/skins");
        assert_eq!(
            find_checkout_skins([exe], marks(&["/outer", "/outer/work/task"])).as_deref(),
            Some(inner)
        );
        // a folder that is no checkout (no mark) is passed over
        let outer = Path::new("/outer/crates/aurora-viewer/skins");
        assert_eq!(find_checkout_skins([exe], marks(&["/outer"])).as_deref(), Some(outer));
    }

    #[test]
    fn the_first_run_template_never_hides_a_real_skin() {
        let root = std::env::temp_dir().join(format!("aurora-skin-{}", uuid::Uuid::new_v4()));
        let (user, shipped) = (root.join("user"), root.join("shipped"));
        let dirs = [user.clone(), shipped.clone()];
        assert_eq!(choose(&dirs), None);
        // the template alone: it is the folder read, and watched
        std::fs::create_dir_all(user.join("icons")).unwrap();
        std::fs::write(user.join("theme.example.json"), "{}").unwrap();
        std::fs::write(user.join("layout.example.json"), "{}").unwrap();
        assert_eq!(choose(&dirs).as_ref(), Some(&user));
        // a real skin after it: that one
        std::fs::create_dir_all(&shipped).unwrap();
        std::fs::write(shipped.join("layout.json"), "{}").unwrap();
        assert_eq!(choose(&dirs).as_ref(), Some(&shipped));
        // what is no icon customises nothing: a note, a folder
        std::fs::write(user.join("icons").join("README.txt"), "").unwrap();
        std::fs::create_dir(user.join("icons").join("old.png")).unwrap();
        assert_eq!(choose(&dirs).as_ref(), Some(&shipped));
        // the user customises theirs, with an icon or a theme: first again
        let icon = user.join("icons").join("a.SVG");
        std::fs::write(&icon, "").unwrap();
        assert_eq!(choose(&dirs).as_ref(), Some(&user));
        std::fs::remove_file(icon).unwrap();
        std::fs::write(user.join("theme.json"), "{}").unwrap();
        assert_eq!(choose(&dirs).as_ref(), Some(&user));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_look_sees_any_change_of_a_skin_s_files() {
        let root = std::env::temp_dir().join(format!("aurora-skin-{}", uuid::Uuid::new_v4()));
        let dirs = [root.join("user"), root.join("shipped")];
        let dir = dirs[0].as_path();
        let icon = |name: &str| dir.join("icons").join(name);
        let mut seen = look(&dirs);
        assert_eq!(seen, Seen::default(), "no folder at all");
        let mut changed = |what: &str| {
            let now = look(&dirs);
            assert_ne!(now, seen, "{what}");
            assert_eq!(look(&dirs), now, "nothing changed since: {what}");
            seen = now;
        };
        std::fs::create_dir_all(dir.join("icons")).unwrap();
        changed("the first folder to appear");
        // the newest file, dated in the future, never hides the others
        save(&dir.join("theme.json"), "{}", 9_000);
        changed("a theme");
        save(&dir.join("layout.json"), "{}", 2);
        changed("a layout");
        save(&icon("a.png"), "a", 2);
        changed("an icon");
        save(&icon("a.png"), "b", 3);
        changed("an icon saved again");
        save(&icon("b.png"), "b", 1);
        changed("an older icon copied in");
        std::fs::remove_file(icon("a.png")).unwrap();
        changed("an icon removed");
        std::fs::create_dir_all(&dirs[1]).unwrap();
        save(&dirs[1].join("theme.json"), "{}", 1);
        assert_eq!(look(&dirs), seen, "a skin that comes after the one in use");
        // the user's folder removed: that one is the skin to read now
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(look(&dirs).dir.as_ref(), Some(&dirs[1]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_default_bar_leaves_the_texture_library_to_the_catalogue() {
        let bar = Layout::default().toolbar;
        assert!(bar.iter().all(|b| b.command != "texture_library"));
        assert!(bar.iter().any(|b| b.command == "inventory"));
        assert!(
            crate::ui::toolbar::command("texture_library").is_some_and(|c| c.ready),
            "still offered in Customize"
        );
    }
}
