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
                tb("keyboard-filled", "command_search", aurora_i18n::tr!("command-search-title")),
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
    pub dir: Option<PathBuf>,
    pub theme: Theme,
    pub layout: Layout,
    pub icons: Icons,
    stamp: Stamp,
    /// None when the system refused its thread: no hot reload then.
    watch: Option<FileWatch<Stamp>>,
}

fn skin_dirs(name: &str) -> Vec<PathBuf> {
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
            find_checkout_skins(starts.iter().flatten().map(PathBuf::as_path), |dir| dir.is_dir())
        })
        .clone()
}

/// The skins folder inside a checkout.
const CHECKOUT_SKINS: &str = "crates/aurora-viewer/skins";

/// The first `crates/aurora-viewer/skins` above one of `starts`, joined part
/// by part so that the path uses one kind of separator.
fn find_checkout_skins<'a>(starts: impl IntoIterator<Item = &'a Path>, is_dir: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    starts
        .into_iter()
        .flat_map(Path::ancestors)
        .map(|dir| CHECKOUT_SKINS.split('/').fold(dir.to_path_buf(), |path, part| path.join(part)))
        .find(|dir| is_dir(dir))
}

/// Read the theme before graphics startup so early crashes use the same skin.
pub fn recovery_theme() -> Theme {
    skin_dirs("aurora")
        .into_iter()
        .find(|dir| dir.is_dir())
        .map(|dir| read_json(&dir.join("theme.json")))
        .unwrap_or_default()
}

/// Latest modification time of any file in a skin; None without a file.
type Stamp = Option<SystemTime>;

/// Read the date of the skin in `dir` (for hot reload). Waits for the disk.
fn stamp(dir: &Path) -> Stamp {
    let mut latest: Stamp = None;
    let mut visit = |p: &Path| {
        if let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified()) {
            latest = Some(latest.map_or(m, |l: SystemTime| l.max(m)));
        }
    };
    visit(&dir.join("theme.json"));
    visit(&dir.join("layout.json"));
    if let Ok(rd) = std::fs::read_dir(dir.join("icons")) {
        for e in rd.flatten() {
            visit(&e.path());
        }
    }
    latest
}

/// Time between two looks at the skin's files.
const CHECK_EVERY: Duration = Duration::from_secs(1);

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match std::fs::read(path) {
        // a value this build does not read costs that value only
        Ok(b) => crate::tolerant::from_slice(&b, &name).map(|read| read.value).unwrap_or_else(|| {
            log::warn!("{}: unreadable (using defaults)", path.display());
            T::default()
        }),
        Err(_) => T::default(),
    }
}

impl Skin {
    pub fn load(ctx: &egui::Context, name: &str, font_scale: f32) -> Skin {
        Skin::read(ctx, name, font_scale, FileWatch::start("aurora-skin", CHECK_EVERY, stamp))
    }

    /// Read the skin's files. `watch` goes on from one skin to the next, so
    /// that two looks never overlap.
    fn read(ctx: &egui::Context, name: &str, font_scale: f32, watch: Option<FileWatch<Stamp>>) -> Skin {
        let dir = skin_dirs(name).into_iter().find(|d| d.is_dir());
        // First run: write the default skin as an editable template.
        let dir = dir.or_else(|| {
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
        // Before the files are read: one saved meanwhile is newer than this
        // date, and the next look reloads it.
        let stamp = dir.as_deref().and_then(stamp);
        let theme = dir.as_ref().map(|d| read_json::<Theme>(&d.join("theme.json"))).unwrap_or_default();
        let layout = dir
            .as_ref()
            .map(|d| read_json::<Layout>(&d.join("layout.json")))
            .unwrap_or_default();
        theme.apply(ctx, font_scale);
        let icons = Icons::load(ctx, dir.as_deref().map(|d| d.join("icons")).as_deref());
        log::info!(
            "skin '{name}' loaded from {}",
            dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "(intégré)".into())
        );
        Skin {
            name: name.to_owned(),
            dir,
            theme,
            layout,
            icons,
            stamp,
            watch,
        }
    }

    /// Reload when files changed. Returns true if reloaded. Called every
    /// frame: only a reload reads files here.
    pub fn maybe_reload(&mut self, ctx: &egui::Context, font_scale: f32) -> bool {
        let (Some(dir), Some(watch)) = (&self.dir, &mut self.watch) else {
            return false;
        };
        let changed = watch.poll(dir, Instant::now()).is_some_and(|seen| seen != self.stamp);
        if changed {
            let watch = self.watch.take();
            *self = Skin::read(ctx, &self.name.clone(), font_scale, watch);
        }
        changed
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
    fn a_saved_theme_layout_or_icon_changes_the_date_of_the_skin() {
        let dir = std::env::temp_dir().join(format!("aurora-skin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("icons")).unwrap();
        assert_eq!(stamp(&dir), None);
        for (n, file) in (1..).zip(["theme.json", "layout.json", "icons/chat.png", "theme.json"]) {
            save(&dir.join(file), "{}", n);
            assert_eq!(stamp(&dir), Some(date(n)), "{file}");
        }
        std::fs::remove_dir_all(dir).unwrap();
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
        // nothing changed: a look finds the date the skin was read with
        let watch = skin.watch.as_mut().unwrap();
        watch.due_now();
        assert_eq!(frames(|| watch.poll(&dir, Instant::now())), skin.stamp);
        for (n, violet) in (2..).zip(["#200000", "#300000"]) {
            save(&theme, &format!(r#"{{ "violet": "{violet}" }}"#), n);
            skin.watch.as_mut().unwrap().due_now();
            frames(|| skin.maybe_reload(&ctx, 1.0).then_some(()));
            assert_eq!(skin.theme.violet, violet);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_theme_value_this_build_cannot_read_costs_only_that_value() {
        let dir = std::env::temp_dir().join(format!("aurora-skin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("theme.json");
        let file = serde_json::json!({ "violet": "#123456", "panel_alpha": "a newer kind of value", "a_newer_key": 1 });
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let theme: Theme = read_json(&path);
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

    #[test]
    fn the_checkout_skins_are_found_above_the_executable_or_the_working_directory() {
        let skins = Path::new("/co/crates/aurora-viewer/skins");
        let exists = |dir: &Path| dir == skins;
        let exe = Path::new("/co/target/debug/aurora-viewer.exe");
        assert_eq!(find_checkout_skins([exe], exists).as_deref(), Some(skins));
        // an executable outside the checkout: the package `cargo run` names,
        // or the working directory, decides
        let elsewhere = Path::new("/apps/aurora-viewer.exe");
        let package = Path::new("/co/crates/aurora-viewer");
        assert_eq!(find_checkout_skins([elsewhere, package], exists).as_deref(), Some(skins));
        // no checkout: only the user's and the executable's skins folders
        assert_eq!(find_checkout_skins([elsewhere], exists), None);
        // two checkouts sharing one target: the package `cargo run` names wins
        let other = Path::new("/other/crates/aurora-viewer/skins");
        let both = |dir: &Path| dir == skins || dir == other;
        let run_from = Path::new("/other/crates/aurora-viewer");
        assert_eq!(find_checkout_skins([run_from, exe], both).as_deref(), Some(other));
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
