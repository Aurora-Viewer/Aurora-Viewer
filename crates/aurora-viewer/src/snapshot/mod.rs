// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/lldate.cpp, newview/llfloatersnapshot.cpp,
//   newview/llfloatersnapshot.h, newview/llsnapshotlivepreview.cpp,
//   newview/llsnapshotlivepreview.h, newview/llstartup.cpp,
//   newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010-2016, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, optional timestamps in names) and
//     Liny Odell (FS:LO, folder kept between sessions)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Photos of the world (Firestorm's snapshot floater and "Take Snapshot to
//! Disk", LLFloaterSnapshot / LLSnapshotLivePreview / LLViewerWindow::
//! rawSnapshot and saveImageLocal, indra/newview, originally LGPL 2.1): the
//! sizes and proportions a photo can have, how it is split when the card
//! cannot draw it in one pass, its file name, and the settings kept between
//! sessions. Saving runs on a worker (`save`), the recent photos are listed
//! by `gallery` and the session's kept by `reel`, a photo for the inventory
//! is prepared by `inventory`, one for the profile feed posted by
//! `profile`; what the photo shows is chosen by `isolate`; the window is
//! `ui::snapshot`, the frames `app::snapshot`.

pub mod capture_360;
pub mod gallery;
pub mod gobos;
pub mod inventory;
pub mod isolate;
pub mod kept_lights;
pub mod knobs;
pub mod light;
pub mod look_thumbs;
pub mod looks;
pub mod lut_packs;
pub mod luts;
pub mod painting;
pub mod placed_lights;
pub mod portrait;
pub mod profile;
pub mod quality;
pub mod reel;
pub mod save;
pub mod strobe;
pub mod sum_plan;
pub mod true_lens;
pub mod viewfinder;

use glam::{Mat4, Vec4};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// MAX_SNAPSHOT_IMAGE_SIZE of llviewerwindow.h: the largest side of the
/// presets and of the window's size, and the largest the photo quality
/// draws at twice the photo's size (`quality::supersample`).
pub const MAX_SIDE: u32 = 7680;
/// The largest side of a typed size: 16K. The Second Life viewer, Firestorm
/// and Alchemy stop a typed size at MAX_SNAPSHOT_IMAGE_SIZE too; Aurora
/// draws a photo in as many parts as the card needs ([`plan`]), so a larger
/// one, for a print or to crop, only takes longer (asked for on 2026-12-26).
pub const CUSTOM_MAX_SIDE: u32 = 15360;
/// The most pixels of a typed size: 16K widescreen (a square of 11520). A
/// save holds the photo up to three times (RGBA, the file's RGB and the
/// photo roll's copy), about 1.5 GB at this size, and the roll reads its
/// copy back within the 512 MB `image` decodes by default.
pub const CUSTOM_MAX_PIXELS: u64 = 15360 * 8640;
/// The smallest side (the floater's spinners, min_val="32").
pub const MIN_SIDE: u32 = 32;

/// Proportions of the photo, one click each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    /// Those of the window (Firestorm's default: "Current Window").
    Window,
    R16x9,
    R3x2,
    R4x3,
    R1x1,
    R4x5,
    R9x16,
}

impl Aspect {
    pub const ALL: [Aspect; 7] = [
        Aspect::Window,
        Aspect::R16x9,
        Aspect::R3x2,
        Aspect::R4x3,
        Aspect::R1x1,
        Aspect::R4x5,
        Aspect::R9x16,
    ];

    /// Width over height; the window's for `Window`.
    pub fn ratio(self, window: (u32, u32)) -> f32 {
        let (w, h) = match self {
            Aspect::Window => (window.0.max(1), window.1.max(1)),
            Aspect::R16x9 => (16, 9),
            Aspect::R3x2 => (3, 2),
            Aspect::R4x3 => (4, 3),
            Aspect::R1x1 => (1, 1),
            Aspect::R4x5 => (4, 5),
            Aspect::R9x16 => (9, 16),
        };
        w as f32 / h as f32
    }

    /// "16:9", or None for the window (its label is translated).
    pub fn short(self) -> Option<&'static str> {
        match self {
            Aspect::Window => None,
            Aspect::R16x9 => Some("16:9"),
            Aspect::R3x2 => Some("3:2"),
            Aspect::R4x3 => Some("4:3"),
            Aspect::R1x1 => Some("1:1"),
            Aspect::R4x5 => Some("4:5"),
            Aspect::R9x16 => Some("9:16"),
        }
    }
}

/// Size of the photo: its long side, or the window's, or typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// The window's size (with its proportions; otherwise its long side).
    Window,
    Hd,
    Qhd,
    Uhd,
    K5,
    K8,
    Custom,
}

impl Resolution {
    pub const ALL: [Resolution; 7] = [
        Resolution::Window,
        Resolution::Hd,
        Resolution::Qhd,
        Resolution::Uhd,
        Resolution::K5,
        Resolution::K8,
        Resolution::Custom,
    ];

    /// The long side of a preset.
    pub fn long_side(self) -> Option<u32> {
        match self {
            Resolution::Hd => Some(1920),
            Resolution::Qhd => Some(2560),
            Resolution::Uhd => Some(3840),
            Resolution::K5 => Some(5120),
            Resolution::K8 => Some(MAX_SIDE),
            Resolution::Window | Resolution::Custom => None,
        }
    }

    pub fn short(self) -> Option<&'static str> {
        match self {
            Resolution::Hd => Some("HD"),
            Resolution::Qhd => Some("QHD"),
            Resolution::Uhd => Some("4K"),
            Resolution::K5 => Some("5K"),
            Resolution::K8 => Some("8K"),
            Resolution::Window | Resolution::Custom => None,
        }
    }
}

/// File format on disk (SnapshotFormat: PNG, JPEG, BMP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileFormat {
    Png,
    Jpeg,
    Bmp,
}

impl FileFormat {
    pub const ALL: [FileFormat; 3] = [FileFormat::Png, FileFormat::Jpeg, FileFormat::Bmp];

    pub fn extension(self) -> &'static str {
        match self {
            FileFormat::Png => "png",
            FileFormat::Jpeg => "jpg",
            FileFormat::Bmp => "bmp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FileFormat::Png => "PNG",
            FileFormat::Jpeg => "JPEG",
            FileFormat::Bmp => "BMP",
        }
    }

    /// The format of a file name chosen in "Save as", by its extension.
    pub fn of_path(path: &Path) -> Option<FileFormat> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" => Some(FileFormat::Png),
            "jpg" | "jpeg" => Some(FileFormat::Jpeg),
            "bmp" => Some(FileFormat::Bmp),
            _ => None,
        }
    }

    /// The extensions "Save as" offers. A cut-out photo: PNG alone, the only
    /// format with an alpha, so that the system asks about the file really
    /// written (the reference viewers' picker takes the photo's own format
    /// alone too, LLViewerWindow::saveImageNumbered,
    /// indra/newview/llviewerwindow.cpp).
    pub fn save_as_extensions(cutout: bool) -> &'static [&'static str] {
        if cutout { &["png"] } else { &["png", "jpg", "jpeg", "bmp"] }
    }
}

/// Composition guides over the preview and the full-frame view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Guide {
    None,
    Thirds,
    Golden,
    Diagonals,
    Center,
}

impl Guide {
    pub const ALL: [Guide; 4] = [Guide::Thirds, Guide::Golden, Guide::Diagonals, Guide::Center];

    /// Lines in unit coordinates of the frame (0..1 both ways, y down).
    pub fn lines(self) -> Vec<[[f32; 2]; 2]> {
        let v = |x: f32| [[x, 0.0], [x, 1.0]];
        let h = |y: f32| [[0.0, y], [1.0, y]];
        match self {
            Guide::None => Vec::new(),
            Guide::Thirds => vec![v(1.0 / 3.0), v(2.0 / 3.0), h(1.0 / 3.0), h(2.0 / 3.0)],
            Guide::Golden => {
                // phi grid: lines at 1/phi^2 and 1/phi of each side
                let a = 1.0 - 1.0 / std::f32::consts::GOLDEN_RATIO;
                vec![v(a), v(1.0 - a), h(a), h(1.0 - a)]
            }
            Guide::Diagonals => vec![[[0.0, 0.0], [1.0, 1.0]], [[1.0, 0.0], [0.0, 1.0]]],
            Guide::Center => vec![v(0.5), h(0.5)],
        }
    }
}

/// Settings of the photo window, kept between sessions (Firestorm keeps
/// them in its settings: LastSnapshotToDiskWidth / Height, KeepAspect-
/// ForSnapshot, SnapshotFormat, SnapshotQuality, RenderUIInSnapshot,
/// RenderHUDInSnapshot, AutoSnapshot, FSSnapshotLocalNamesWithTimestamps,
/// FSRememberSnapshotPathSessions, PlayModeUISndSnapshot, SnapshotBaseDir).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub aspect: Aspect,
    pub resolution: Resolution,
    /// Typed size (Custom).
    pub custom: [u32; 2],
    /// "Constrain proportions": the typed size keeps the chosen aspect.
    pub keep_ratio: bool,
    /// The typed size keeps that aspect turned a quarter (3:2 held as 2:3),
    /// from [`Settings::flip_custom`] until an aspect is chosen.
    pub custom_turned: bool,
    pub format: FileFormat,
    /// JPEG quality, 0..=100 (SnapshotQuality, 75).
    pub jpeg_quality: u8,
    /// The interface drawn on the photo (only with the window's proportions).
    pub interface: bool,
    pub huds: bool,
    /// "Look at camera": while the photo window is open, our avatar's head
    /// and eyes follow the camera (`app::photo_gaze`). Aurora's own, off.
    pub look_at_camera: bool,
    /// "Look intensity" (%): how far the head turns to the camera under
    /// "Look at camera"; the eyes do the rest. 100 faces it, about 50 a
    /// three-quarter turn, 0 a side glance of the eyes alone.
    pub look_intensity: u8,
    /// "Others look at camera": while the photo window is open, the nearby
    /// avatars whose owners accepted our posing request look at the
    /// camera too, on our viewer only (`app::photo_gaze`). Off.
    pub look_at_camera_others: bool,
    /// The preview follows the camera.
    pub auto_refresh: bool,
    /// Date and time in the file name.
    pub timestamp_names: bool,
    /// Folder of the photos; None: the pictures folder.
    pub folder: Option<PathBuf>,
    /// Keep the folder chosen in "Save as" for the next sessions.
    pub remember_folder: bool,
    /// First part of the file name (SnapshotBaseName, "Snapshot").
    pub base_name: String,
    pub guide: Guide,
    /// The shutter sound and the snapshot animation, for everyone around;
    /// off: "Quiet photos" (PlayModeUISndSnapshot on). The photo window,
    /// Preferences › Privacy and › Sound, and Advanced › Quiet photos
    /// all switch it.
    pub sound: bool,
    /// Size of a photo for the inventory (LastSnapshotToInventoryResolution).
    pub inventory_size: inventory::TextureSize,
    /// Size of a photo for the profile feed (LastSnapshotToProfileResolution).
    pub profile_size: profile::ProfileSize,
    /// The place in the profile post (SnapshotToProfileIncludeLocation).
    pub profile_location: bool,
    /// Size of a postcard (LastSnapshotToEmailResolution: 800 × 600).
    pub postcard_size: profile::ProfileSize,
    /// The window's depth of field (the Preferences' own is left alone).
    pub dof: crate::dof::PhotoDof,
    /// "Photo quality": the graphics raised while the window is open
    /// (`quality`), the user's settings back once it closes.
    pub quality: bool,
    /// The warning before the first "Photo quality" was accepted: a modest
    /// PC may freeze or crash with every graphics setting at its maximum.
    pub quality_warned: bool,
    /// "Photo quality" turned off at the next start when the viewer crashed
    /// or was stopped while it was on (`crash::take_photo_quality_crash`).
    /// Two GPU losses within minutes turn it off at once, whatever this says
    /// (app/safe_graphics.rs `end_photo_quality`).
    pub quality_off_after_crash: bool,
    /// The order of the transparent surfaces while the window is open, over
    /// Preferences' own (`quality::photo_order`): Standard or Exact
    /// (`BlendMethod::for_photo`), the exact one by default, on every
    /// graphics level. Beyond the reference viewers, which sort object by
    /// object.
    pub blend_order: crate::graphics_presets::BlendMethod,
    /// The viewfinder's display, AF area, peaking and beep.
    pub viewfinder: viewfinder::Prefs,
    /// The photo's looks, the first one drawn first (`looks`); none: the
    /// Legacy Viewer's "No Filter".
    pub looks: Vec<looks::Layer>,
    /// The settings of Aurora's looks by id (`knobs`), kept when a look is
    /// taken out.
    pub look_settings: std::collections::BTreeMap<String, Vec<f32>>,
    /// The looks starred in the filters catalogue, by id, in the order they
    /// were starred (`looks::favorites_first`, the ★ list).
    pub look_favorites: Vec<String>,
    /// The light in the hand of a light painting (`painting`).
    pub brush: painting::Brush,
    /// How a strobe's poses are shown (`strobe`).
    pub strobe: strobe::Look,
    /// The 360° snapshot window's (`capture_360`).
    pub capture_360: capture_360::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            aspect: Aspect::Window,
            // 4K: a photo, not a screenshot of the window
            resolution: Resolution::Uhd,
            custom: [1920, 1080],
            keep_ratio: true,
            custom_turned: false,
            format: FileFormat::Png,
            jpeg_quality: 75,
            interface: false,
            huds: false,
            look_at_camera: false,
            look_intensity: 100,
            look_at_camera_others: false,
            auto_refresh: false,
            timestamp_names: true,
            folder: None,
            remember_folder: true,
            base_name: "Snapshot".into(),
            guide: Guide::Thirds,
            sound: true,
            inventory_size: inventory::TextureSize::S512,
            profile_size: profile::ProfileSize::S640,
            profile_location: true,
            postcard_size: profile::ProfileSize::S800,
            dof: Default::default(),
            quality: false,
            quality_warned: false,
            quality_off_after_crash: true,
            blend_order: Default::default(),
            viewfinder: Default::default(),
            looks: Vec::new(),
            look_settings: Default::default(),
            look_favorites: Vec::new(),
            brush: Default::default(),
            strobe: Default::default(),
            capture_360: Default::default(),
        }
    }
}

impl Settings {
    /// Bring loaded values back into their ranges.
    pub fn sanitize(&mut self) {
        self.custom = within_custom(self.custom);
        self.jpeg_quality = self.jpeg_quality.min(100);
        self.look_intensity = self.look_intensity.min(100);
        // a file from another build, or edited by hand: the stack's rules
        looks::sanitize(&mut self.looks);
        if self.base_name.trim().is_empty() {
            self.base_name = "Snapshot".into();
        }
        // FSRememberSnapshotPathSessions off: the folder lasts one session
        self.dof.sanitize();
        self.brush.sanitize();
        self.strobe.sanitize();
        if !self.remember_folder {
            self.folder = None;
        }
    }

    /// The size of the photo for a window of `window` pixels.
    pub fn size(&self, window: (u32, u32)) -> (u32, u32) {
        photo_size(self.aspect, self.resolution, self.custom, window)
    }

    /// Choose the proportions: a typed size whose proportions are kept
    /// takes the new ones, its long side kept (otherwise it stayed as
    /// typed and the choice changed nothing).
    pub fn set_aspect(&mut self, aspect: Aspect, window: (u32, u32)) {
        self.aspect = aspect;
        self.custom_turned = false;
        if self.resolution == Resolution::Custom && self.keep_ratio {
            let long = f64::from(self.custom[0].max(self.custom[1]));
            let ratio = f64::from(aspect.ratio((window.0.max(1), window.1.max(1))));
            self.custom = fit_custom(if ratio >= 1.0 { long } else { long * ratio }, ratio);
        }
    }

    /// The typed size after one side changed, the other following when the
    /// proportions are kept (both then stop where one reaches its limit).
    /// Typed freely, a side that takes the photo over [`CUSTOM_MAX_PIXELS`]
    /// is kept and the other gives way.
    pub fn set_custom(&mut self, width: Option<u32>, height: Option<u32>, window: (u32, u32)) {
        let ratio = f64::from(self.aspect.ratio(window));
        let ratio = if self.custom_turned { 1.0 / ratio } else { ratio };
        let side = |v: u32| v.clamp(MIN_SIDE, CUSTOM_MAX_SIDE);
        // the most the other side of `v` may have (an even number, which the
        // photo keeps)
        let room = |v: u32| (CUSTOM_MAX_PIXELS / u64::from(v)) as u32 / 2 * 2;
        if let Some(w) = width.map(side) {
            self.custom = if self.keep_ratio {
                fit_custom(f64::from(w), ratio)
            } else {
                [w, self.custom[1].min(room(w))]
            };
        }
        if let Some(h) = height.map(side) {
            self.custom = if self.keep_ratio {
                fit_custom(f64::from(h) * ratio, ratio)
            } else {
                [self.custom[0].min(room(h)), h]
            };
        }
    }

    /// Swap the width and the height of the typed size: a landscape photo
    /// becomes a portrait, and back (Aurora's own: the Second Life viewer,
    /// Firestorm and Alchemy have the two spinners only). The limits are the
    /// same both ways, so the two values are kept as they are. Kept
    /// proportions turn with them: 16:9 and 9:16 take each other's place,
    /// the others, which have no opposite in the list, are kept turned.
    pub fn flip_custom(&mut self, window: (u32, u32)) {
        self.custom.swap(0, 1);
        self.custom_turned = self.lies_across(window);
        let opposite = match self.aspect {
            Aspect::R16x9 => Aspect::R9x16,
            Aspect::R9x16 => Aspect::R16x9,
            _ => return,
        };
        if self.keep_ratio && self.custom_turned {
            self.aspect = opposite;
            self.custom_turned = false;
        }
    }

    /// Keep the proportions of the typed size, or type it freely. An aspect
    /// turned by [`Self::flip_custom`] stays so unless the size was typed
    /// back the other way since (a square lies neither way).
    pub fn set_keep_ratio(&mut self, keep: bool, window: (u32, u32)) {
        self.keep_ratio = keep;
        self.custom_turned &= self.custom[0] == self.custom[1] || self.lies_across(window);
    }

    /// The typed size is a portrait and the chosen aspect a landscape, or
    /// the reverse.
    fn lies_across(&self, window: (u32, u32)) -> bool {
        let ratio = self.aspect.ratio(window);
        let [w, h] = self.custom;
        (w < h && ratio > 1.0) || (w > h && ratio < 1.0)
    }

    /// The folder photos go to.
    pub fn folder(&self) -> PathBuf {
        self.folder.clone().unwrap_or_else(default_folder)
    }

    /// The format of a photo on disk: a cut-out one is a PNG whatever the
    /// format chosen, the only one of them with an alpha.
    pub fn format_for(&self, cutout: bool) -> FileFormat {
        if cutout { FileFormat::Png } else { self.format }
    }
}

/// A photo of `size` has the window's proportions (to 1 %): the interface
/// can be drawn on it (it is laid out for the window and scaled, not moved).
pub fn same_proportions(size: (u32, u32), window: (u32, u32)) -> bool {
    let photo = size.0 as f32 / size.1.max(1) as f32;
    let win = window.0 as f32 / window.1.max(1) as f32;
    (photo - win).abs() <= 0.01 * win
}

/// The typed size `width` wide with the proportions `ratio` (width over
/// height), or the largest one with them within [`CUSTOM_MAX_SIDE`] and
/// [`CUSTOM_MAX_PIXELS`].
fn fit_custom(width: f64, ratio: f64) -> [u32; 2] {
    let side = f64::from(CUSTOM_MAX_SIDE);
    let most = side.min(side * ratio).min((CUSTOM_MAX_PIXELS as f64 * ratio).sqrt());
    let over = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h) > CUSTOM_MAX_PIXELS;
    let mut size = [width.round() as u32, (width / ratio).round() as u32];
    // (rounded up, a size just under the total can pass it)
    if width > most || over(size) {
        // (16:9 is not exact in 32 bits: a hundredth of a pixel short of the
        // limit is the limit)
        let even = |v: f64| (v + 0.01) as u32 / 2 * 2;
        let width = width.min(most);
        size = [even(width), even(width / ratio)];
        if over(size) {
            size[0] -= 2;
        }
    }
    size.map(|v| v.clamp(MIN_SIDE, CUSTOM_MAX_SIDE))
}

/// A typed size within its limits: each side, then both together over the
/// total.
fn within_custom(custom: [u32; 2]) -> [u32; 2] {
    let [w, h] = custom.map(|v| v.clamp(MIN_SIDE, CUSTOM_MAX_SIDE));
    if u64::from(w) * u64::from(h) <= CUSTOM_MAX_PIXELS {
        [w, h]
    } else {
        fit_custom(f64::from(w), f64::from(w) / f64::from(h))
    }
}

/// `<Pictures>/Aurora Viewer`, or the data folder when there is no
/// pictures folder (Firestorm asks the first time; a ready folder lets the
/// first photo be one click).
pub fn default_folder() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.picture_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| crate::settings::config_dir().join("photos"))
        .join("Aurora Viewer")
}

/// Size of a photo: the preset's long side with the proportions, the
/// window's size, or the typed one; even sides (the encoders and the
/// viewers of most sites prefer them) between MIN_SIDE and MAX_SIDE, a typed
/// size's own limits ([`CUSTOM_MAX_SIDE`], [`CUSTOM_MAX_PIXELS`]) apart.
pub fn photo_size(aspect: Aspect, resolution: Resolution, custom: [u32; 2], window: (u32, u32)) -> (u32, u32) {
    let window = (window.0.max(1), window.1.max(1));
    let ratio = aspect.ratio(window);
    let even = |v: u32| (v / 2 * 2).max(MIN_SIDE);
    let (w, h) = match resolution {
        Resolution::Custom => {
            let [w, h] = within_custom(custom);
            return (even(w), even(h));
        }
        Resolution::Window if aspect == Aspect::Window => window,
        _ => {
            let long = resolution.long_side().unwrap_or(window.0.max(window.1));
            if ratio >= 1.0 {
                (long, (long as f32 / ratio).round() as u32)
            } else {
                ((long as f32 * ratio).round() as u32, long)
            }
        }
    };
    (even(w.min(MAX_SIDE)), even(h.min(MAX_SIDE)))
}

/// A part of a photo, in its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// One pass of a photo: the tile it keeps, and the larger part of the photo
/// it draws for it (the tile and its guard band, see [`TILE_GUARD`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TilePass {
    pub keep: Tile,
    pub draw: Tile,
}

/// The pixels `parts` draw in all, their guard bands included.
pub fn drawn_pixels(parts: &[TilePass]) -> u64 {
    parts
        .iter()
        .map(|part| u64::from(part.draw.width) * u64::from(part.draw.height))
        .sum()
}

/// Photo pixels drawn around a tile on each side it shares with another
/// tile, then cropped, at least. The screen-space passes read the depth
/// around each pixel: GTAO's horizon search, its normal and its edges, the
/// contact shadows' rays (60 pixels). A tile drawn alone had no scene past
/// its border, and GTAO took the border row it read again beyond it for a
/// wall: a dark line along the seams. GTAO's radius (0.73 m) spans fewer
/// pixels than the band beyond 9 m in a photo 1,800 pixels high; nearer,
/// its samples past the band read the whole photo's depth ([`ContextPass`]).
/// The band costs 128 pixels of a side of 4,096 or more in the photos that
/// need tiles. The bloom, the depth of
/// field and the contact shadows of a photo larger than the viewfinder
/// (their rays as much longer, [`viewfinder_scale`]) reach farther and
/// widen it while they are on (`aurora_render::bloom_tile_reach`,
/// `dof_tile_reach`, `contact_tile_reach`).
pub const TILE_GUARD: u32 = 128;

/// How many times taller, in pixels, a photo of `photo` pixels is than the
/// viewfinder's view of it, in a window of `window` pixels whose 3D is drawn
/// at `render_percent` of it (50 to 100, as the setting is kept): the
/// photo's projection keeps the window's
/// height of view when it is narrower than the window, its width when it is
/// wider (`Camera::photo_proj`), so the viewfinder shows it `window height`
/// or `window width / its aspect` pixels high. The contact shadows march
/// that many times further in the photo (issue #1662). At least 1.
pub fn viewfinder_scale(photo: (u32, u32), window: (u32, u32), render_percent: u32) -> f32 {
    let (pw, ph) = (photo.0.max(1) as f32, photo.1.max(1) as f32);
    let (ww, wh) = (window.0.max(1) as f32, window.1.max(1) as f32);
    let shown = wh.min(ww * ph / pw) * render_percent.clamp(50, 100) as f32 / 100.0;
    (ph / shown).max(1.0)
}

/// The pixel a drawn tile starts on, and the multiple its size is rounded
/// to (but at the photo's edges): the bloom halves the image six times, so
/// its levels' texels (and the depth of field's tiles of 32 pixels) fall
/// on those of one pass. Off them, each tile blurred its own grid and the
/// halos stepped at the seams.
const TILE_ALIGN: u32 = 64;

/// The most pixels a photo pass may draw: half of the video memory left
/// under the driver's budget (`free_bytes`), at `per_pixel` bytes each, but
/// never fewer than the window's frame (LLViewerWindow::rawSnapshot falls
/// back to tiles of the window's size). A card already over its budget, its
/// textures under pressure in a busy region, left nothing free: the photo
/// was drawn in tiles of 32 pixels, thousands of frames with the world held
/// still, and the viewer looked frozen for minutes.
pub fn pass_pixels(free_bytes: u64, per_pixel: u64, window: (u32, u32)) -> u64 {
    let window = u64::from(window.0) * u64::from(window.1);
    (free_bytes / per_pixel.max(1)).max(window)
}

/// The most pixels of a pass whose transparent surfaces keep the exact order
/// of the viewfinder's, when the card has its lists for `most` pixels at once
/// (`Renderer::blend_lists_most`) and the world is drawn at `live` pixels.
/// No limit when that view is too large for them: it is drawn sorted, and so
/// is the photo.
pub fn ordered_pixels(most: u64, live: u64) -> u64 {
    if live <= most { most } else { u64::MAX }
}

/// Bytes a photo pass takes beyond its render targets, for each pixel: its
/// own output texture (8-bit RGBA) and the buffer it is read back into.
pub const PASS_OUTPUT_BYTES: u64 = 8;

/// Bytes of render targets a pixel takes when the renderer has not measured
/// them yet, besides [`FALLBACK_BYTES_PER_SAMPLE`] per MSAA sample: fitted
/// on 2026-11-02 to the targets measured (87 bytes a pixel without MSAA on
/// Agni, 187 with 8x in demo), with some room.
const FALLBACK_BYTES_PER_PIXEL: u64 = 120;
const FALLBACK_BYTES_PER_SAMPLE: u64 = 12;

/// Bytes of video memory a pixel of a photo pass takes: the render targets
/// the renderer measured at its last size (`measured`,
/// `RenderStats::target_bytes_per_pixel`, which follows every effect and
/// the MSAA of the current settings), or the fallback with `samples`, and
/// the pass's output. Constants of 16 bytes a pixel and 18 a sample, from
/// October, counted under half of what the targets took by November
/// without MSAA (34 bytes for 87, and 8 more for the output): an 8K photo
/// was planned in one pass of
/// 31 Mpx on a card with 2.4 GB free, the driver moved memory out to the
/// system's and the GPU, crawling, was reset after a few seconds.
pub fn pass_bytes_per_pixel(measured: Option<f32>, samples: u32) -> u64 {
    let targets = match measured.filter(|b| b.is_finite() && *b > 0.0) {
        Some(bytes) => bytes.ceil() as u64,
        None => FALLBACK_BYTES_PER_PIXEL + FALLBACK_BYTES_PER_SAMPLE * u64::from(samples.max(1)),
    };
    targets + PASS_OUTPUT_BYTES
}

/// A pass read back black in every pixel (RGBA, alpha left out): what a
/// pass the driver ended returns. A lit scene never is.
pub fn blank(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0])
}

/// Whether a pass is drawn again in smaller parts: it read back black
/// ([`blank`]), or no frame came back for it. A cut-out photo is black where
/// nothing is drawn: its black is not checked. A single pass with the
/// interface (`overlaid`) that has no frame is not split: parts leave it
/// out.
pub fn draw_again(frame: Option<&[u8]>, cutout: bool, overlaid: bool) -> bool {
    match frame {
        Some(rgba) => !cutout && blank(rgba),
        None => !overlaid,
    }
}

/// The GPU time a photo pass is planned to take (ms). A driver ends a job
/// that keeps the GPU past about two seconds: Windows resets the card
/// (TDR, 2 s by default), Linux's amdgpu resets the ring (measured on a
/// Radeon 610M: passes of 2.46 s went through, 2.67 s did not). The pass
/// then reads back black, which was saved as the photo, or the device is
/// lost and the viewer closes. A quarter of that leaves room for the
/// estimate (`GpuCost`), which scales a frame of the window to the photo.
pub const PASS_GPU_MS: f32 = 500.0;

/// The GPU time of a photo that shows the interface (ms):
/// it is drawn in a single pass only (the window places it on its own
/// screen), so such a photo is split only past three times
/// [`PASS_GPU_MS`], still within the driver's limit, the estimate erring
/// slow.
pub const OVERLAY_PASS_GPU_MS: f32 = 1500.0;

/// The pixels of a pass when the GPU time is not measured (no timestamp
/// queries): 4K, which the slowest GPU measured draws in 1.1 s.
pub const UNTIMED_PASS_PIXELS: u64 = 3840 * 2160;

/// Frames smaller than this tell little of a pixel's cost: their fixed
/// work (shadow maps, culling) weighs on few pixels. The preview's frames
/// are 720 pixels high.
const MIN_TIMED_PIXELS: u64 = 1_000_000;

/// The share of the slowest cost kept from one frame to the next.
const COST_DECAY: f32 = 0.99;

/// What a pixel of a frame costs the GPU, which bounds the pixels of a
/// photo pass ([`PASS_GPU_MS`]). The slowest of the recent frames: a new
/// measure higher than it replaces it, otherwise it falls by
/// [`COST_DECAY`] a frame (half in about a second). The whole frame's time
/// over its pixels counts its fixed work as if it grew with them: a large
/// photo is estimated slower than it is, never faster.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuCost {
    /// Nanoseconds a pixel.
    ns: Option<f32>,
    /// The pixels of a pass the GPU failed to draw, divided by 4: never
    /// more in one pass for the rest of the photo.
    ceiling: Option<u64>,
    /// The same for a pass whose targets the video memory refused
    /// ([`GpuCost::refused`]): below the window's frame too.
    refused: Option<u64>,
}

/// The fewest pixels a pass is split down to after the video memory
/// refused one (`GpuCost::refused`): 1 Mpx, well under a 4K window.
pub const MIN_REFUSED_PIXELS: u64 = 1024 * 1024;

impl GpuCost {
    /// A frame's GPU time (`RenderStats::gpu_ms`) and its world pixels.
    pub fn note(&mut self, ms: Option<f32>, pixels: u64) {
        if let Some(ms) = ms.filter(|ms| ms.is_finite() && *ms > 0.0)
            && pixels >= MIN_TIMED_PIXELS
        {
            let ns = ms * 1e6 / pixels as f32;
            self.ns = Some(self.ns.map_or(ns, |old| ns.max(old * COST_DECAY)));
        }
    }

    /// A new photo: the passes of the one before that came back blank
    /// bound it no more (a dark scene, a look's black bars, read back as
    /// black as a pass the driver ended).
    pub fn new_photo(&mut self) {
        self.ceiling = None;
        self.refused = None;
    }

    /// A pass of `pixels` came back blank (the GPU may have been reset
    /// under it): false when it cannot be split further than the
    /// `window`'s frame, which is drawn every frame: the black is the
    /// photo's.
    pub fn failed(&mut self, pixels: u64, window: (u32, u32)) -> bool {
        let window = u64::from(window.0) * u64::from(window.1);
        if pixels <= window.max(u64::from(MIN_SIDE) * u64::from(MIN_SIDE)) {
            return false;
        }
        let ceiling = (pixels / 4).max(window);
        self.ceiling = Some(self.ceiling.map_or(ceiling, |c| c.min(ceiling)));
        true
    }

    /// A pass of `pixels` came back without a frame: the video memory
    /// refused its targets. Unlike a blank pass ([`GpuCost::failed`]), the
    /// window's frame is no floor: on a card already over its budget the
    /// live frame does not fit either (render scale 100 % on a 4K window,
    /// 7.9 GB used of a 6.9 GB budget). False once the pass is no larger
    /// than [`MIN_REFUSED_PIXELS`]: the photo is then given up.
    pub fn refused(&mut self, pixels: u64) -> bool {
        if pixels <= MIN_REFUSED_PIXELS {
            return false;
        }
        let ceiling = (pixels / 4).max(MIN_REFUSED_PIXELS);
        self.refused = Some(self.refused.map_or(ceiling, |c| c.min(ceiling)));
        true
    }

    /// The GPU time a pass of `pixels` is estimated to take (ms), None
    /// while unmeasured: what a crash report says of a photo.
    pub fn pass_ms(&self, pixels: u64) -> Option<f32> {
        self.ns.map(|ns| (f64::from(ns) * pixels as f64 / 1e6) as f32)
    }

    /// The most pixels one pass may draw within `ms` ([`PASS_GPU_MS`] or
    /// [`OVERLAY_PASS_GPU_MS`]), never fewer than the `window`'s frame,
    /// which is drawn every frame. Unmeasured: [`UNTIMED_PASS_PIXELS`]
    /// whatever `ms`, the slowest GPU's limit.
    pub fn pass_pixels(&self, window: (u32, u32), ms: f32) -> u64 {
        let window = u64::from(window.0) * u64::from(window.1);
        let timed = self
            .ns
            .map_or(UNTIMED_PASS_PIXELS, |ns| (f64::from(ms) * 1e6 / f64::from(ns.max(1e-3))) as u64);
        // (a pass the video memory refused bounds the rest below the
        // window's frame too)
        timed
            .min(self.ceiling.unwrap_or(u64::MAX))
            .max(window)
            .min(self.refused.unwrap_or(u64::MAX))
    }
}

/// How a photo of `size` is drawn: one pass when the card holds it (a side
/// within `max_side`, the pixels within `max_pixels`, the memory its render
/// targets take), otherwise the fewest equal tiles that fit with their guard
/// bands of `guard` pixels (LLViewerWindow::rawSnapshot draws tiles of the
/// window's size; one pass keeps the screen-space effects exact, so tiles
/// are the fallback only).
pub fn plan(size: (u32, u32), max_side: u32, max_pixels: u64, guard: u32) -> Vec<TilePass> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let max_side = max_side.max(MIN_SIDE);
    let max_pixels = max_pixels.max(u64::from(MIN_SIDE) * u64::from(MIN_SIDE));
    // at most a quarter of the side a pass can draw, with its alignment, so
    // that the tiles keep about half of what they draw (and always fit, down
    // to the smallest limits)
    let room = (max_side / 4).min(max_pixels.isqrt() as u32 / 4);
    let guard = guard.min(room);
    let align = TILE_ALIGN.min(prev_power_of_two(guard.max(2)));
    // the widest a pass draws when `side` is split in `n`: a tile, a band
    // on each side it shares and the pixels that put its edges on the
    // alignment (at most 2 x guard + 2 x (align - 1) more than the tile:
    // n large enough always fits)
    let drawn = |side: u32, n: u32| {
        let t = side.div_ceil(n);
        (0..n)
            .map(|i| i * t)
            .take_while(|&x| x < side)
            .map(|x| band(side, x, t.min(side - x), guard, align).1)
            .max()
            .unwrap_or(side)
    };
    let mut nx = w.div_ceil(max_side);
    let mut ny = h.div_ceil(max_side);
    loop {
        let (dw, dh) = (drawn(w, nx), drawn(h, ny));
        if dw > max_side {
            nx += 1;
        } else if dh > max_side {
            ny += 1;
        } else if u64::from(dw) * u64::from(dh) > max_pixels {
            // split the longer tile side
            if w.div_ceil(nx) >= h.div_ceil(ny) {
                nx += 1;
            } else {
                ny += 1;
            }
        } else {
            break;
        }
    }
    let (tw, th) = (w.div_ceil(nx), h.div_ceil(ny));
    let mut tiles = Vec::with_capacity((nx * ny) as usize);
    for j in 0..ny {
        for i in 0..nx {
            let (x, y) = (i * tw, j * th);
            if x < w && y < h {
                let keep = Tile {
                    x,
                    y,
                    width: tw.min(w - x),
                    height: th.min(h - y),
                };
                tiles.push(TilePass {
                    keep,
                    draw: guarded((w, h), keep, guard, align),
                });
            }
        }
    }
    tiles
}

/// The parts of a photo ([`plan`]), none larger than `ordered` pixels
/// ([`ordered_pixels`]). One that shows the interface (`overlaid`) and that
/// a single pass draws stays whole: its parts would leave it out.
pub fn plan_ordered(size: (u32, u32), max_side: u32, max_pixels: u64, ordered: u64, overlaid: bool, guard: u32) -> Vec<TilePass> {
    if overlaid {
        let tiles = plan(size, max_side, max_pixels, guard);
        if tiles.len() == 1 {
            return tiles;
        }
    }
    plan(size, max_side, max_pixels.min(ordered), guard)
}

/// The largest power of two within `v` (at least 1).
fn prev_power_of_two(v: u32) -> u32 {
    1 << (31 - v.max(1).leading_zeros())
}

/// `tile` of a photo of `size` and `guard` pixels around it, within the
/// photo, its edges on multiples of `align` (an even number): its own edges
/// stay those of one pass. The origin is at least on an even pixel, the
/// pixels GTAO at half resolution reads in one pass.
fn guarded(size: (u32, u32), tile: Tile, guard: u32, align: u32) -> Tile {
    let (x, width) = band(size.0, tile.x, tile.width, guard, align);
    let (y, height) = band(size.1, tile.y, tile.height, guard, align);
    Tile { x, y, width, height }
}

/// The start and the length drawn along one side of `side` pixels for the
/// `len` pixels kept from `start` (see [`guarded`]).
fn band(side: u32, start: u32, len: u32, guard: u32, align: u32) -> (u32, u32) {
    let from = start.saturating_sub(guard) / align * align;
    let to = (start + len + guard).next_multiple_of(align).min(side);
    (from, to - from)
}

/// The projection that draws `tile` of a photo of `size` with the photo's
/// projection `proj` in front of it: the tile's part of clip space is
/// stretched to the whole target (an off-centre frustum, like the tiles
/// of LLViewerCamera::setPerspective with its subregion).
pub fn tile_matrix(size: (u32, u32), tile: Tile) -> Mat4 {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let sx = w / tile.width.max(1) as f32;
    let sy = h / tile.height.max(1) as f32;
    // the tile's centre in normalised device coordinates (y up)
    let cx = 2.0 * (tile.x as f32 + tile.width as f32 * 0.5) / w - 1.0;
    let cy = 1.0 - 2.0 * (tile.y as f32 + tile.height as f32 * 0.5) / h;
    Mat4::from_cols(
        Vec4::new(sx, 0.0, 0.0, 0.0),
        Vec4::new(0.0, sy, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(-sx * cx, -sy * cy, 0.0, 1.0),
    )
}

/// Copy the RGBA rows of the tile a pass keeps, out of the `pixels` it
/// drew, into the photo.
pub fn stitch(photo: &mut [u8], photo_width: u32, pass: TilePass, pixels: &[u8]) {
    let (keep, draw) = (pass.keep, pass.draw);
    let row = keep.width as usize * 4;
    let (dx, dy) = ((keep.x - draw.x) as usize, (keep.y - draw.y) as usize);
    for y in 0..keep.height as usize {
        let from = ((dy + y) * draw.width as usize + dx) * 4;
        let start = ((keep.y as usize + y) * photo_width as usize + keep.x as usize) * 4;
        photo[start..start + row].copy_from_slice(&pixels[from..from + row]);
    }
}

/// Which effect of the open shutter the photo has: the one whose page is chosen,
/// never both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Effect {
    #[default]
    Painting,
    Strobe,
}

/// The instant a photo drawn in several frames shows, kept from its first
/// part to its last (issues #977, #1109). The Legacy Viewer draws every tile
/// in one call (LLViewerWindow::rawSnapshot, indra/newview/llviewerwindow.cpp,
/// originally LGPL 2.1: display() per tile, no idle() between them), so
/// nothing moves from one tile to the next; Aurora draws a tile per frame and
/// stops the world's clock instead, or an avatar that moves is cut at every
/// seam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hold {
    /// The world's time: animations, motions, flexible prims, rez effects.
    pub at: std::time::Instant,
    /// The shaders' clock (water, portals), seconds since the start.
    pub clock: f32,
    /// A later part: nothing moves since the first (no network event
    /// applied, no step of time); the first part is drawn from the live
    /// world, whose instant is kept.
    pub later: bool,
}

impl Hold {
    /// The hold of the frame that draws part `next` of a photo of `tiles`
    /// parts, `now` this frame's; `kept`, the job's, records the first
    /// part's. None for a photo in one pass.
    pub fn for_part(tiles: usize, next: usize, kept: &mut Option<Hold>, now: Hold) -> Option<Hold> {
        if tiles <= 1 {
            return None;
        }
        match *kept {
            Some(first) if next > 0 => Some(Hold { later: true, ..first }),
            _ => {
                let first = Hold { later: false, ..now };
                *kept = Some(first);
                Some(first)
            }
        }
    }
}

/// A photo while the window's 3D drawing is paused behind (the viewer past
/// the driver's video memory budget, texture_budget::Background::paused):
/// nothing of the scene would be drawn, at a sixteenth of the photo's size,
/// with every texture at its last level. No part is asked while it lasts;
/// once the window is in front, the photo is drawn again from its first
/// part when the textures in view have loaded again (or after
/// `quality::DETAIL_WAIT`, as the photo quality waits). From the first part,
/// not where it stopped: its parts show the instant of the first
/// (`Hold`), which would hold the world and the network's events for as
/// long as the window stays behind.
#[derive(Debug, Default)]
pub struct PausedWait {
    /// The photo waits for the drawing.
    waiting: bool,
    /// The drawing came back then, and the textures' wants had been
    /// computed this many times (their count in view before is stale).
    resumed: Option<(std::time::Instant, u64)>,
}

/// What a photo's next part does this frame (`PausedWait::next`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PausedPart {
    /// Asked, as usual.
    Draw,
    /// Not asked.
    Wait,
    /// Not asked, and the photo starts over from its first part.
    StartOver,
}

impl PausedWait {
    /// The photo waits for the drawing (or, once back, for the textures).
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// A frame where the photo would ask its next part: `paused`, the 3D
    /// drawing now; `pending`, the textures in view still loading, from
    /// the `passes`-th computation of their wants.
    pub fn next(&mut self, now: std::time::Instant, paused: bool, pending: usize, passes: u64) -> PausedPart {
        if paused {
            self.resumed = None;
            return if std::mem::replace(&mut self.waiting, true) {
                PausedPart::Wait
            } else {
                PausedPart::StartOver
            };
        }
        if !self.waiting {
            return PausedPart::Draw;
        }
        let (since, before) = *self.resumed.get_or_insert((now, passes));
        if (passes > before && pending == 0) || now.duration_since(since) >= quality::DETAIL_WAIT {
            *self = Self::default();
            return PausedPart::Draw;
        }
        PausedPart::Wait
    }
}

/// A tiled photo's frame of the whole photo at a fraction of its size,
/// drawn before its tiles: GTAO keeps its depth, which the tiles' samples
/// past their border read, and the local exposure its measure, one for all
/// the tiles (`aurora_render::PhotoContext`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextPass {
    /// A photo in one pass, or with neither ambient occlusion nor local
    /// exposure.
    None,
    /// To draw, at this size.
    Pending((u32, u32)),
    Drawn,
}

/// How many times smaller, on each side, the context is than the photo:
/// GTAO's samples past a tile's guard band are 128 pixels or more away,
/// where they read depth levels of 16 photo pixels or coarser; the
/// context's first level is 4 of them (8 when GTAO runs at half
/// resolution).
const CONTEXT_DIVISOR: u32 = 4;

impl ContextPass {
    /// What a photo of `size` drawn in `tiles` passes needs, `whole` where
    /// something reads the whole photo.
    pub fn plan(size: (u32, u32), tiles: usize, whole: bool) -> Self {
        if tiles > 1 && whole {
            ContextPass::Pending((size.0.div_ceil(CONTEXT_DIVISOR).max(16), size.1.div_ceil(CONTEXT_DIVISOR).max(16)))
        } else {
            ContextPass::None
        }
    }

    /// The pixels left to draw for it: more than one tile's in a photo of
    /// many small ones.
    pub fn pixels(self) -> u64 {
        match self {
            ContextPass::Pending((width, height)) => u64::from(width) * u64::from(height),
            ContextPass::None | ContextPass::Drawn => 0,
        }
    }

    /// The part drawn while part `next` of `tiles` is the next tile, and
    /// how many parts: the context counts as the first, so that it shows
    /// the tiles' instant (`Hold::for_part`).
    pub fn part(self, next: usize, tiles: usize) -> (usize, usize) {
        match self {
            ContextPass::None => (next, tiles),
            ContextPass::Pending(_) => (0, tiles + 1),
            ContextPass::Drawn => (next + 1, tiles + 1),
        }
    }
}

/// Vertical field of view of a focal length on a full-frame camera (the
/// 24 mm side of 36 x 24 mm), the photographer's way to set the camera's.
pub fn fov_of_focal(mm: f32) -> f32 {
    2.0 * (12.0 / mm.max(1.0)).atan()
}

pub fn focal_of_fov(fov_y: f32) -> f32 {
    12.0 / (fov_y * 0.5).tan().max(1e-4)
}

/// File name of a photo, like LLViewerWindow::saveImageLocal:
/// `<base>[_YYYY-MM-DD_HHMMSS]_NNN.<ext>`, NNN the first number not taken
/// in the folder.
pub fn file_name(base: &str, stamp: Option<&str>, number: u32, format: FileFormat) -> String {
    let base: String = base
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    match stamp {
        Some(s) => format!("{base}_{s}_{number:03}.{}", format.extension()),
        None => format!("{base}_{number:03}.{}", format.extension()),
    }
}

/// The first free file name in `folder`.
pub fn free_path(folder: &Path, base: &str, stamp: Option<&str>, format: FileFormat) -> PathBuf {
    let mut n = 1;
    loop {
        let path = folder.join(file_name(base, stamp, n, format));
        if !path.exists() || n >= 9999 {
            return path;
        }
        n += 1;
    }
}

/// The format and the file of a photo saved under the name `chosen` in "Save
/// as". The name is kept when its extension suits the photo (`only`: it can be
/// `format` alone); otherwise it takes the one of `format`. The system's overwrite question was then about
/// another file: a photo already there is never replaced, the new one takes
/// the next free number, as LLViewerWindow::saveImageLocal gives every photo
/// (indra/newview/llviewerwindow.cpp).
pub fn chosen_path(chosen: PathBuf, format: FileFormat, only: bool) -> (FileFormat, PathBuf) {
    if let Some(typed) = FileFormat::of_path(&chosen)
        && (typed == format || !only)
    {
        return (typed, chosen);
    }
    let path = chosen.with_extension(format.extension());
    if !path.exists() {
        return (format, path);
    }
    let base = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = path.parent().unwrap_or(Path::new(""));
    (format, free_path(folder, &base, None, format))
}

/// Local date and time for file names, `YYYY-MM-DD_HHMMSS`
/// (LLDate::toLocalDateString("%Y-%m-%d_%H%M%S")).
pub fn local_stamp() -> String {
    let (y, mo, d, h, mi, s) = local_time();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}{mi:02}{s:02}")
}

/// The local date and time: year, month, day, hour, minute, second.
#[cfg(windows)]
pub(crate) fn local_time() -> (u16, u16, u16, u16, u16, u16) {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime only fills the structure it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// The local date and time: year, month, day, hour, minute, second.
#[cfg(not(windows))]
pub(crate) fn local_time() -> (u16, u16, u16, u16, u16, u16) {
    // the TZ variable, else the system zone (/etc/localtime)
    civil(&chrono::Local::now())
}

/// A date and time's fields in its own time zone, as `local_time` gives them.
#[cfg_attr(windows, allow(dead_code))]
fn civil(t: &(impl chrono::Datelike + chrono::Timelike)) -> (u16, u16, u16, u16, u16, u16) {
    (
        u16::try_from(t.year()).unwrap_or(0),
        t.month() as u16,
        t.day() as u16,
        t.hour() as u16,
        t.minute() as u16,
        t.second() as u16,
    )
}

#[cfg(test)]
mod tests;
