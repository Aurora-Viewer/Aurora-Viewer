// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterenvironmentadjust.cpp,
//   newview/llfloaterenvironmentadjust.h,
//   newview/llpanelsnapshotinventory.cpp, newview/llpanelsnapshotpostcard.cpp
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_snapshot.xml,
//   newview/skins/default/xui/en/panel_snapshot_local.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Beq Janus (FS:Beq, optional timestamps in names) and
//     Liny Odell (FS:LO, folder kept between sessions)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The photo window, anchored on the right of the world (Firestorm's
//! snapshot floater, floater_snapshot.xml / panel_snapshot_local.xml, laid
//! out for photographers: preview with its guide, proportions and sizes in
//! one click, file, what the image holds, focal length, latest photos), and
//! the full-frame view: the interface gone but a small command strip, the
//! world outside the photo's proportions darkened, a composition guide.
//! The window also takes 360° panoramas (the format chip after the
//! proportions): its settings follow, and its preview is the last panorama,
//! in the panorama viewer (`ui/panorama.rs`).

use super::widgets::{self, ActionKind, Floater};
use crate::snapshot::capture_360::Quality;
use crate::snapshot::inventory::TextureSize;
use crate::snapshot::profile::ProfileSize;
use crate::snapshot::{Aspect, FileFormat, Guide, Resolution, Settings};
use crate::theme::Palette;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::path::{Path, PathBuf};

pub const WINDOW: &str = "photo";
/// Firestorm's floater (Preferences › Aurora › Photo window): its own
/// place and size, kept apart from the panel's.
pub const CLASSIC_WINDOW: &str = "photo_classic";
/// Side of the classic window's preview (floater_snapshot.xml's
/// thumbnail_placeholder, 420 x 420).
const CLASSIC_PREVIEW: f32 = 420.0;
const WIDTH: f32 = 340.0;
/// The list of the transparent surfaces' orders, beside its label.
const ORDER_WIDTH: f32 = 120.0;
/// The height an error may take under the shutter before it scrolls: four
/// lines, so that many unreadable files imported at once never push the
/// gallery out of the window.
const ERROR_MAX_HEIGHT: f32 = 64.0;
/// Focal lengths of the slider and its presets (mm, full frame).
pub(crate) const FOCAL_RANGE: std::ops::RangeInclusive<f32> = 10.0..=135.0;
const FOCAL_PRESETS: [f32; 5] = [24.0, 35.0, 50.0, 85.0, 135.0];

#[derive(Default)]
pub struct SnapshotUi {
    /// The settings scroll to the depth of field once (the demo's).
    pub reveal_dof: bool,
    /// The open tab of the viewfinder's drawer, kept until the viewer closes.
    pub tab: Tab,
    /// The full-frame view instead of the interface.
    pub full_frame: bool,
    /// The photo is taken and shown still until saved or released.
    pub freeze: bool,
    /// The world holds still while the camera moves (never saved: the
    /// photo mode's end thaws it).
    pub freeze_world: bool,
    /// Where "Take the photo" sends it (the disk each time the viewer
    /// starts: a photo that costs L$ is never one by surprise).
    pub destination: Destination,
    /// The caption of a profile post (not kept, like Firestorm's editor).
    pub caption: String,
    /// The e-mail of a postcard (not kept either).
    pub postcard: PostcardForm,
    /// The quick light, for the photo only (never saved), set in the
    /// viewfinder's light panel (`light_only`).
    pub light: crate::snapshot::light::PhotoLight,
    /// The studio lights of the session, in the world and in the Avatar
    /// Studio. They last until the logout, but for those kept on
    /// (`snapshot::kept_lights`).
    pub placed: crate::snapshot::placed_lights::PlacedLights,
    /// The choice of a studio spot's texture.
    pub placed_texture: super::viewfinder::placed_lights::TexturePick,
    /// The light painting of the session (`app::painting`).
    pub painting: crate::snapshot::painting::Painting,
    /// It shows in the photo, which then takes no 360° format, nor a transparent
    /// background. (Not where it does not show: there would be no way to clear
    /// it there.)
    pub painted: bool,
    /// A drag in the picture paints.
    pub paint: bool,
    /// What the stage that is not on screen keeps: the Avatar Studio's, or the
    /// world's while the Studio is open.
    away: Exposed,
    /// The Studio's are those above.
    studio: bool,
    /// The strobe's recording (`app::strobe`), what its panel asks, and whether
    /// its poses show in the photo, as `painted`.
    pub strobe: crate::snapshot::strobe::Strobe,
    pub strobe_ask: Option<crate::app::strobe::Ask>,
    pub strobed: bool,
    /// The effect of the photo: the page chosen.
    pub effect: crate::snapshot::Effect,
    /// The free camera's switch and flight (never saved).
    pub free: crate::camera::free::FreeSettings,
    /// The looks editor's state (`ui::looks_editor`).
    pub looks: super::looks_editor::LooksUi,
    /// The user's 3D tables, by file name (`snapshot::luts`).
    pub lut_names: Vec<String>,
    /// The slot of each look's catalogue picture (`snapshot::look_thumbs`).
    pub thumbs: std::collections::HashMap<String, usize>,
    /// The 360° format: the shutter takes a panorama. Not kept between
    /// sessions, like the destination: Ctrl+` and the reel keep taking
    /// ordinary photos.
    pub pano: bool,
    /// The destination before the 360° format took the disk (the profile and
    /// the postcard have no panorama).
    pano_restore: Option<Destination>,
    /// The viewer of the last panorama, and the capture it was made for.
    pano_view: Option<super::panorama::PanoView>,
    pano_serial: u64,
}

/// What is painted and recorded on a stage, the world or the Avatar Studio.
#[derive(Default)]
struct Exposed {
    painting: crate::snapshot::painting::Painting,
    strobe: crate::snapshot::strobe::Strobe,
}

impl SnapshotUi {
    /// The painting and the recording are those of the Avatar Studio (`studio`), or
    /// the world's again. False when they are already.
    pub fn show_exposed(&mut self, studio: bool) -> bool {
        if self.studio == studio {
            return false;
        }
        self.studio = studio;
        std::mem::swap(&mut self.painting, &mut self.away.painting);
        std::mem::swap(&mut self.strobe, &mut self.away.strobe);
        true
    }

    /// Nothing recorded is left on either stage.
    pub fn forget_recordings(&mut self) {
        self.strobe.clear();
        self.away.strobe.clear();
    }

    /// Nothing painted nor recorded is left on either stage.
    pub fn forget_exposed(&mut self) {
        let painting = &mut self.painting;
        if !painting.strokes().is_empty() || painting.can_undo() || painting.can_redo() {
            painting.forget();
        }
        self.away.painting = Default::default();
        self.forget_recordings();
    }
}

/// The tabs of the viewfinder's drawer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    /// What the photo is and where it goes.
    #[default]
    Photo,
    Camera,
    Focus,
}

/// Kept under the drawer's settings for its shutter, the progress or the
/// outcome and the latest photos: the shutter stays in place when they come.
const DRAWER_UNDER: f32 = 124.0;

/// Where the settings show: the photo window (the Panel and Legacy looks), or
/// the viewfinder's drawer, whose rows have a line of explanation at most.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Window,
    Drawer,
}

/// A setting's explanation: the drawer shows the `short` one, and the `long`
/// one in its tooltip; the window shows the `long` one.
#[derive(Clone, Copy)]
struct Hint<'a> {
    short: &'a str,
    long: &'a str,
}

impl SnapshotUi {
    /// The photo is made of several frames: why it takes no 360° format, nor a
    /// transparent background.
    pub fn exposed(&self) -> Option<&'static str> {
        if self.painted {
            Some(aurora_i18n::tr!("photo-painting-not-here"))
        } else if self.strobed {
            Some(aurora_i18n::tr!("photo-strobe-not-here"))
        } else {
            None
        }
    }

    /// The size of the panorama the shutter will take: the quality's for the
    /// disk, the texture's for the inventory.
    pub fn pano_output(&self, s: &Settings) -> (u32, u32) {
        match self.destination {
            Destination::Inventory => crate::snapshot::capture_360::INVENTORY_OUTPUT,
            _ => s.capture_360.quality.output(),
        }
    }

    /// The 360° format on or off. Turning it on leaves the profile and the
    /// postcard (they take no panorama) for the disk, and lets the frozen
    /// photo go (it has no panorama): true when it was held, for the caller
    /// to release it (`Action::Freeze(false)`). Turning it off gives the
    /// destination back.
    pub fn set_pano(&mut self, on: bool) -> bool {
        if on == self.pano {
            return false;
        }
        self.pano = on;
        let mut released = false;
        if on {
            released = std::mem::take(&mut self.freeze);
            if matches!(self.destination, Destination::Profile | Destination::Email) {
                self.pano_restore = Some(self.destination);
                self.destination = Destination::Disk;
            }
        } else if let Some(destination) = self.pano_restore.take() {
            self.destination = destination;
        }
        released
    }
}

/// Where a photo goes (Firestorm's snapshot panels; the profile feed
/// comes later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Destination {
    #[default]
    Disk,
    Inventory,
    Profile,
    /// A postcard (LLPanelSnapshotPostcard).
    Email,
}

/// The e-mail of a postcard (panel_postcard_message.xml).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PostcardForm {
    /// The recipients, separated by commas.
    pub to: String,
    /// The sender's name; the app writes ours while it is empty.
    pub name: String,
    pub subject: String,
    pub message: String,
}

/// panel_postcard_message.xml's max_length_bytes / max_length.
const POSTCARD_NAME_MAX: usize = 100;
const POSTCARD_SUBJECT_MAX: usize = 100;
const POSTCARD_MESSAGE_MAX: usize = 700;

/// A photo sent by e-mail.
pub struct EmailView {
    /// The region takes postcards (SendPostcard), or the demo.
    pub available: bool,
    pub size: (u32, u32),
    /// Our name, sent while "From" is empty (shown as its hint).
    pub sender: String,
}

/// A photo for the profile feed.
pub struct ProfileView {
    /// Logged in (or in demo).
    pub connected: bool,
    /// The web profile knows who we are (the login's OpenID cookie came).
    pub ready: bool,
    pub size: (u32, u32),
}

/// The environment under the photo's light, for its Light section.
pub struct EnvView<'a> {
    /// The sky, water and day cycle lists (the environment window's).
    pub catalog: &'a crate::world::env_select::SettingsCatalog,
    /// What the user's own environment shows in each list.
    pub own: crate::world::eep_env::LocalView,
    /// The sun of the sky shown before the photo turns it: azimuth and
    /// elevation (degrees), what the sun sliders show and restore.
    pub sun: (f32, f32),
    /// RLVa holds the environment (@setenv): nothing to change.
    pub locked: bool,
    /// An item the photo picked is still loading.
    pub loading: bool,
}

/// A photo for the inventory: the texture it becomes and its price.
pub struct InventoryView {
    pub texture: (u32, u32),
    /// The upload cost in L$; None while it is not known.
    pub cost: Option<i32>,
    /// Logged in (or in demo): the upload is possible.
    pub connected: bool,
}

/// What the window shows besides the settings.
pub struct View<'a> {
    /// The viewfinder's drawer: its photos never carry the interface.
    pub viewfinder: bool,
    pub window: (u32, u32),
    pub photo: (u32, u32),
    /// Parts the photo is drawn in (1: one pass).
    pub tiles: usize,
    pub preview: Option<&'a egui::TextureHandle>,
    /// Work in progress: (0..1, what).
    pub busy: Option<(f32, String)>,
    /// Last outcome: (text, is an error).
    pub message: Option<&'a (String, bool)>,
    /// Which message it is (each one counted, the same text again included).
    pub message_seq: u64,
    pub last_saved: Option<&'a Path>,
    pub gallery: &'a [(PathBuf, Option<egui::TextureHandle>)],
    /// The session's photos, shown instead of the folder's once there is
    /// one (None in the Legacy style).
    pub reel: Option<crate::ui::photo_reel::ReelView<'a>>,
    /// The photos' folder, as shown.
    pub folder: &'a str,
    /// The destination is the inventory.
    pub inventory: Option<InventoryView>,
    /// The message tells of a photo saved to the inventory ("Show").
    pub item_saved: bool,
    /// The message is a notice (a refused dialog, an import), not a result:
    /// no button of an earlier result beside it.
    pub notice: bool,
    /// That notice is a refused click: what to do is said in it.
    pub refusal: bool,
    /// The destination is the profile feed.
    pub profile: Option<ProfileView>,
    /// The message tells of a post to the profile feed ("View").
    pub profile_posted: bool,
    /// The destination is a postcard.
    pub email: Option<EmailView>,
    /// Preferences' exposure, under the photo's own.
    pub exposure: f32,
    /// Preferences' shadow quality and ambient occlusion, under the
    /// photo's own (`snapshot::light`).
    pub shadow_quality: u8,
    pub ambient_occlusion: u8,
    /// The photo quality's boost is on: its levels are the most the photo
    /// can choose (`snapshot::light::photo_level`).
    pub quality_boost: bool,
    /// HDR and Emissive is on: without it no exposure applies, the row is
    /// greyed.
    pub hdr: bool,
    /// Preferences' shadow softness and intensity, under the photo's own.
    pub shadows: ShadowView,
    /// Preferences' largest blur and quality, under the photo's own.
    pub lens: LensView,
    pub env: EnvView<'a>,
    /// The key that brings the free camera back (Escape by default).
    pub back_key: Option<crate::keybinds::Binding>,
    /// RLVa holds the view (`Rlva::camera_view_held`): the free camera
    /// switch is greyed.
    pub free_refused: bool,
    /// The photo quality is lowered to stay within the video memory.
    pub quality_reduced: bool,
    /// The last 360° panorama made, for the 360° format's preview.
    pub pano: Option<PanoShown>,
}

/// The panorama the 360° format shows.
pub struct PanoShown {
    pub image: std::sync::Arc<aurora_render::preview::Image>,
    /// Radians: where the viewer opens.
    pub yaw: f32,
    /// Which capture it is: a new one starts the viewer afresh.
    pub serial: u64,
}

/// What the Light section shows of the sun's shadows: Preferences' values,
/// and whether the soft shadows are on (the softness acts only then).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowView {
    pub softness: f32,
    pub intensity: f32,
    pub soft: bool,
}

/// What the depth of field's rows show of Preferences' lens until the photo
/// has its own (`PhotoDof::max_coc`, `quality`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LensView {
    pub max_coc: f32,
    pub quality: f32,
    /// A true lens, once asked.
    pub through: Option<crate::snapshot::true_lens::Here>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Refresh,
    Take,
    SaveAs,
    ChooseFolder,
    OpenFolder,
    OpenPhoto(PathBuf),
    /// Freeze frame switched (on: take it now).
    Freeze(bool),
    /// "Turn to camera": the body turns once to face the camera.
    TurnToCamera,
    /// A setting that changes the photo changed: the preview follows.
    Changed,
    /// The settings changed (saved, the preview unchanged).
    Saved,
    /// Show the photo saved to the inventory.
    ShowItem,
    /// Open our profile (its feed shows the post).
    ShowProfile,
    /// Open the personal lighting window.
    PersonalLighting,
    /// "Keep this light": the photo's environment becomes the user's.
    KeepLight,
    /// Open the Controls window (it drives the free camera).
    Controls,
    /// The upload's price was confirmed (true) or not.
    Confirm(bool),
    /// The "cannot afford" message was closed.
    CloseAfford,
    /// The first "Photo quality" warning was answered: go on (true) or not.
    QualityWarning(bool),
    /// Choose a .cube file to add to the tables of the photo's look.
    ImportLut,
    /// Delete one of the tables (its file name).
    RemoveLut(String),
    /// Show the folder of the tables.
    OpenLutFolder,
    /// The session's photos (`ui::photo_reel`).
    Reel(crate::ui::photo_reel::ReelAction),
}

impl SnapshotUi {
    /// The window; `fov` is the camera's vertical field of view (radians),
    /// `default_fov` the viewer's.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        open: &mut bool,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        classic: bool,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.looks.hover = None;
        let screen = ctx.content_rect();
        let mut full = false;
        let full_tip = aurora_i18n::tr!("photo-full-frame");
        if classic {
            // a window of its own, placed and moved like Firestorm's floater
            let size = Vec2::new(WIDTH + CLASSIC_PREVIEW + 8.0, CLASSIC_PREVIEW + 160.0);
            Floater::new(CLASSIC_WINDOW, aurora_i18n::tr!("photo-title"), screen.center() - size * 0.5, size)
                .auto_height()
                .action("maximize", full_tip, &mut full)
                .show(ctx, p, open, |ui| self.body_classic(ui, p, s, fov, default_fov, view, &mut out));
        } else {
            Floater::new(
                WINDOW,
                aurora_i18n::tr!("photo-title"),
                Pos2::new(screen.right() - WIDTH - 24.0, screen.top() + 64.0),
                Vec2::new(WIDTH, 640.0),
            )
            .fixed()
            .auto_height()
            .action("maximize", full_tip, &mut full)
            .show(ctx, p, open, |ui| self.body(ui, p, s, fov, default_fov, view, &mut out));
        }
        if full {
            self.full_frame = true;
        }
        // the enlarged panorama, over the whole window
        if let (Some(pano), Some(shown)) = (&mut self.pano_view, &view.pano)
            && self.pano
            && *open
        {
            pano.show_full(ctx, p, egui::Id::unique("photo_panorama"), &shown.image);
        }
        if !*open {
            self.full_frame = false;
            if self.freeze {
                self.freeze = false;
                out.push(Action::Freeze(false));
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn body(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        out: &mut Vec<Action>,
    ) {
        ui.set_width(WIDTH - 24.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        if self.pano {
            self.pano_preview(ui, p, view, 300.0);
        } else if preview(ui, p, s, view) {
            out.push(Action::Refresh);
        }

        let before = s.clone();
        // the settings scroll between the preview and the shutter, which
        // stay in sight on a short screen
        let room = (ui.ctx().content_rect().height() - 490.0).max(150.0);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("photo_settings")
            .max_height(room)
            .show(ui, |ui| self.settings(ui, p, s, fov, default_fov, view, out));

        self.actions(ui, p, view, out);

        changed(s, &before, out);
    }

    /// The viewfinder's drawer: the settings of the panel in three tabs, and
    /// under them its shutter, progress, last outcome and latest photos,
    /// without the preview (the viewfinder is one). The filters have their own
    /// panel there. The settings scroll down to the bottom of the `screen`.
    #[allow(clippy::too_many_arguments)]
    pub fn drawer(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        screen: Rect,
        out: &mut Vec<Action>,
    ) {
        ui.spacing_mut().item_spacing.y = 6.0;
        let before = s.clone();
        let freeze = self.freeze;
        let measured = egui::Id::unique("photo_drawer_under");
        let under = ui.data(|d| d.get_temp::<f32>(measured)).unwrap_or(0.0).max(DRAWER_UNDER);
        // (the viewfinder is the preview of a photo; a panorama is shown here,
        // lower on a short screen: the tabs, their page at its smallest and
        // what is under it keep their room)
        if self.pano {
            let room = screen.bottom() - ui.cursor().top() - under - 160.0;
            self.pano_preview(ui, p, view, room.max(80.0));
        }
        if self.reveal_dof {
            self.tab = Tab::Focus;
        }
        let tabs = [
            (Tab::Photo, aurora_i18n::tr!("photo-title")),
            (Tab::Camera, aurora_i18n::tr!("photo-section-camera")),
            (Tab::Focus, aurora_i18n::tr!("photo-dof-focus")),
        ];
        let items = tabs.map(|(tab, name)| (name, self.tab == tab, ""));
        if let Some(i) = super::viewfinder::segmented(ui, p, &items, Some(ui.available_width())) {
            self.tab = tabs[i].0;
        }
        ui.add_space(4.0);
        let (tab, look) = (self.tab, Look::Drawer);
        let salt = match tab {
            Tab::Photo => "photo",
            Tab::Camera => "camera",
            Tab::Focus => "focus",
        };
        super::viewfinder::side_panel::page(ui, screen, salt, under, &mut |ui| match tab {
            Tab::Photo => {
                self.format_rows(ui, p, s, view, out);
                self.size_rows(ui, p, s, view);
                self.destination_rows(ui, p, s, view, look, out);
                self.image_rows(ui, p, s, view, look, out);
            }
            Tab::Camera => self.camera_rows(ui, p, s, fov, default_fov, view, look, out),
            Tab::Focus => self.focus_rows(ui, p, s, view, look),
        });
        let top = ui.cursor().top();
        ui.scope(|ui| {
            // (the gap the shutter leaves for the button beside it: a wider
            // one pushes the drawer's edge)
            ui.spacing_mut().item_spacing.x = 4.0;
            self.actions(ui, p, view, out);
        });
        let height = ui.min_rect().bottom() - top;
        ui.data_mut(|d| d.insert_temp(measured, height));
        changed(s, &before, out);
        if self.freeze != freeze && !out.contains(&Action::Changed) {
            out.push(Action::Changed);
        }
    }

    /// The viewfinder's light panel, opened by the dock's sun button: the
    /// only place of the photo's light.
    pub fn light_only(&mut self, ui: &mut egui::Ui, p: &Palette, view: &View, out: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = 6.0;
        let before = self.light;
        light_rows(
            ui,
            p,
            &mut self.light,
            (view.exposure, view.hdr, view.shadows),
            &view.env,
            Some(view),
            out,
        );
        if self.light != before && !out.contains(&Action::Changed) {
            out.push(Action::Changed);
        }
    }

    /// The 360° format's preview: the last panorama in the panorama viewer
    /// (2:1, the room's width, `tallest` points high at most), or a line telling to press the shutter.
    fn pano_preview(&mut self, ui: &mut egui::Ui, p: &Palette, view: &View, tallest: f32) {
        let width = ui.available_width();
        let size = Vec2::new(width, (width / 2.0).min(tallest));
        match &view.pano {
            Some(shown) => {
                if self.pano_serial != shown.serial || self.pano_view.is_none() {
                    self.pano_serial = shown.serial;
                    self.pano_view = Some(super::panorama::PanoView::new(shown.yaw));
                }
                if let Some(pano) = &mut self.pano_view {
                    pano.show(ui, p, egui::Id::unique("photo_panorama_view"), &shown.image, size);
                }
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    aurora_i18n::tr!("photo-360-placeholder"),
                    egui::FontId::proportional(12.0),
                    p.muted,
                );
            }
        }
    }

    /// The shutter (or the destination's button), the progress or the last
    /// outcome, and the latest photos.
    fn actions(&mut self, ui: &mut egui::Ui, p: &Palette, view: &View, out: &mut Vec<Action>) {
        ui.add_space(4.0);
        let busy = view.busy.is_some();
        ui.horizontal(|ui| match (&view.email, &view.inventory, &view.profile) {
            (Some(mail), _, _) => {
                let ready = !busy && mail.available;
                if widgets::action_button_if(
                    ui,
                    p,
                    "mail-filled",
                    aurora_i18n::tr!("photo-email-send"),
                    ActionKind::Primary,
                    Vec2::new(ui.available_width(), 32.0),
                    ready,
                )
                .clicked()
                {
                    out.push(Action::Take);
                }
            }
            (None, _, Some(prof)) => {
                let ready = !busy && prof.connected && prof.ready;
                if widgets::action_button_if(
                    ui,
                    p,
                    "send-filled",
                    aurora_i18n::tr!("photo-profile-post"),
                    ActionKind::Primary,
                    Vec2::new(ui.available_width(), 32.0),
                    ready,
                )
                .clicked()
                {
                    out.push(Action::Take);
                }
            }
            (None, Some(inv), None) => {
                let ready = !busy && inv.connected && inv.cost.is_some();
                if widgets::action_button_if(
                    ui,
                    p,
                    "file-upload-filled",
                    aurora_i18n::tr!("photo-save-inventory"),
                    ActionKind::Primary,
                    Vec2::new(ui.available_width(), 32.0),
                    ready,
                )
                .clicked()
                {
                    out.push(Action::Take);
                }
            }
            (None, None, None) => {
                let take_w = ui.available_width() - 34.0;
                ui.add_enabled_ui(!busy, |ui| {
                    if widgets::action_button(
                        ui,
                        p,
                        "camera-filled",
                        aurora_i18n::tr!("photo-take"),
                        ActionKind::Primary,
                        Vec2::new(take_w, 32.0),
                    )
                    .clicked()
                    {
                        out.push(Action::Take);
                    }
                    if widgets::action_button(ui, p, "folder-filled", "", ActionKind::Flat, Vec2::new(30.0, 32.0))
                        .on_hover_text(aurora_i18n::tr!("photo-save-as"))
                        .clicked()
                    {
                        out.push(Action::SaveAs);
                    }
                });
            }
        });
        if let Some((fraction, what)) = &view.busy {
            widgets::progress(ui, p, "photo_progress", *fraction, ui.available_width(), what, None);
        }
        // under the progress too, a notice is said: a click refused meanwhile
        // (a LUT import, its file dialog already open) is never silent. The
        // outcome of an earlier photo waits for the end of the progress.
        let message = view.message.filter(|_| !busy || view.notice);
        if let Some((text, error)) = message.filter(|(_, error)| *error || view.refusal) {
            // an error or a refusal has no button beside it: its reason
            // wraps, never cut, and scrolls past a few lines (from its top:
            // each message said, the same text again included, has its own
            // place)
            let color = if *error { p.danger } else { p.warn };
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("photo_error", view.message_seq))
                .max_height(ERROR_MAX_HEIGHT)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).wrap())
                });
        } else if let Some((text, _)) = message {
            // the button on the right, the text cut before it (a long file
            // name never widens the window)
            let line = Vec2::new(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = match () {
                    _ if view.notice => None,
                    _ if view.item_saved => Some((aurora_i18n::tr!("photo-show-in-inventory"), Action::ShowItem)),
                    _ if view.profile_posted => Some((aurora_i18n::tr!("photo-profile-show"), Action::ShowProfile)),
                    _ => view
                        .last_saved
                        .map(|path| (aurora_i18n::tr!("photo-open"), Action::OpenPhoto(path.to_path_buf()))),
                };
                if let Some((label, action)) = button
                    && widgets::flat_button(ui, p, label).clicked()
                {
                    out.push(action);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.success)).truncate());
                });
            });
        }
        gallery(ui, p, view, out);
    }

    /// The postcard's e-mail (panel_postcard_message.xml) and its JPEG
    /// quality (SnapshotQuality, shared with the disk's JPEG). An empty
    /// subject or message is sent with the default shown in the field
    /// (PromptMissingSubjMsg's choice, without the question).
    pub(crate) fn postcard_form(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, mail: &EmailView) {
        self.postcard_rows(ui, p, s, mail, Look::Window);
    }

    fn postcard_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, mail: &EmailView, look: Look) {
        if !mail.available {
            ui.label(RichText::new(aurora_i18n::tr!("photo-email-unavailable")).color(p.muted));
        }
        let form = &mut self.postcard;
        let fields: [(&str, &mut String, &str, usize); 3] = [
            (
                aurora_i18n::tr!("photo-email-to"),
                &mut form.to,
                aurora_i18n::tr!("photo-email-to-hint"),
                usize::MAX,
            ),
            (
                aurora_i18n::tr!("photo-email-from"),
                &mut form.name,
                &mail.sender,
                POSTCARD_NAME_MAX,
            ),
            (
                aurora_i18n::tr!("photo-email-subject"),
                &mut form.subject,
                aurora_i18n::tr!("photo-email-default-subject"),
                POSTCARD_SUBJECT_MAX,
            ),
        ];
        for (label, text, hint, max) in fields {
            ui.label(RichText::new(label).color(p.ink));
            ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .char_limit(max)
                    .desired_width(f32::INFINITY),
            );
        }
        ui.label(RichText::new(aurora_i18n::tr!("photo-email-message")).color(p.ink));
        let mut message = crate::ui::widgets::text_edit_output(
            ui,
            egui::TextEdit::multiline(&mut form.message)
                .hint_text(aurora_i18n::tr!("photo-email-default-message"))
                .char_limit(POSTCARD_MESSAGE_MAX)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        // spell checked, as panel_postcard_message.xml
        crate::ui::spelling::field(ui, p, &mut message, &mut form.message, false);
        setting(ui, p, look, aurora_i18n::tr!("photo-jpeg-quality"), None, |ui| {
            percent_slider(ui, look, egui::Slider::new(&mut s.jpeg_quality, 1..=100));
        });
    }

    /// Firestorm's snapshot floater (floater_snapshot.xml, Preferences ›
    /// Aurora › Photo window › Classic window): a floating window, the
    /// controls in a column on the left (Refresh first, then the options and
    /// the destination), the preview on the right; the same controls.
    #[allow(clippy::too_many_arguments)]
    fn body_classic(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        out: &mut Vec<Action>,
    ) {
        let before = s.clone();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(WIDTH - 24.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                // new_snapshot_btn
                if widgets::action_button(
                    ui,
                    p,
                    "refresh",
                    aurora_i18n::tr!("photo-refresh"),
                    ActionKind::Flat,
                    Vec2::new(ui.available_width(), 28.0),
                )
                .clicked()
                {
                    out.push(Action::Refresh);
                }
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("photo_settings_classic")
                    .max_height(CLASSIC_PREVIEW + 40.0)
                    .show(ui, |ui| self.settings(ui, p, s, fov, default_fov, view, out));
                self.actions(ui, p, view, out);
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.set_width(CLASSIC_PREVIEW);
                ui.spacing_mut().item_spacing.y = 6.0;
                if self.pano {
                    self.pano_preview(ui, p, view, 300.0);
                } else if preview(ui, p, s, view) {
                    out.push(Action::Refresh);
                }
            });
        });
        changed(s, &before, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn settings(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        out: &mut Vec<Action>,
    ) {
        let look = Look::Window;
        ui.set_width(WIDTH - 36.0);
        self.format_rows(ui, p, s, view, out);
        self.size_rows(ui, p, s, view);
        self.destination_rows(ui, p, s, view, look, out);
        self.image_rows(ui, p, s, view, look, out);
        self.camera_rows(ui, p, s, fov, default_fov, view, look, out);
        // (the photo's light: the viewfinder dock's sun button, `light_only`)
        self.focus_rows(ui, p, s, view, look);
        self.filter_rows(ui, p, s, out);
    }

    fn format_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View, out: &mut Vec<Action>) {
        section(ui, p, "aspect-ratio-filled", aurora_i18n::tr!("photo-section-format"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            for a in Aspect::ALL {
                let label = a.short().unwrap_or(aurora_i18n::tr!("photo-aspect-window"));
                // (a proportion chosen leaves the 360° format)
                if chip(ui, p, label, None, s.aspect == a && !self.pano, true).clicked() {
                    s.set_aspect(a, view.window);
                    if self.pano {
                        self.set_pano(false);
                        out.push(Action::Changed);
                    }
                }
            }
            let refused = self.exposed().filter(|_| !self.pano);
            let mut pano = chip(ui, p, aurora_i18n::tr!("photo-format-360"), None, self.pano, refused.is_none());
            if let Some(why) = refused {
                pano = pano.on_hover_text(why);
            }
            if pano.clicked() && refused.is_none() {
                if self.set_pano(!self.pano) {
                    out.push(Action::Freeze(false));
                }
                out.push(Action::Changed);
            }
        });
    }

    fn size_rows(&self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View) {
        section(ui, p, "dimensions", aurora_i18n::tr!("photo-section-resolution"));
        match (&view.email, &view.inventory, &view.profile) {
            (Some(mail), _, _) => long_sides(ui, p, &mut s.postcard_size, mail.size),
            (None, _, Some(prof)) => long_sides(ui, p, &mut s.profile_size, prof.size),
            (None, Some(_), None) if self.pano => {
                let (w, h) = crate::snapshot::capture_360::INVENTORY_OUTPUT;
                ui.label(RichText::new(aurora_i18n::tr!("photo-360-inventory-size", width = w, height = h)).color(p.ink));
            }
            (None, Some(inv), None) => texture_sizes(ui, p, s, inv),
            (None, None, None) if self.pano => pano_qualities(ui, p, s),
            (None, None, None) => resolutions(ui, p, s, view),
        }
        // the photo quality lowered for the video memory (the switch is
        // further down, often out of sight): with how the photo is drawn
        if view.quality_reduced && s.quality {
            ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("photo-quality-capped")).size(11.5).color(p.warn)).wrap());
        }
    }

    fn destination_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View, look: Look, out: &mut Vec<Action>) {
        section(ui, p, "send-filled", aurora_i18n::tr!("photo-section-destination"));
        let mut dest = match self.destination {
            Destination::Disk => 0,
            Destination::Inventory => 1,
            Destination::Profile => 2,
            Destination::Email => 3,
        };
        // (a panorama goes to the disk or the inventory: the profile and the
        // postcard are dimmed, with their reason)
        let off = self.pano.then(|| aurora_i18n::tr!("photo-not-in-360"));
        if widgets::segmented_with_disabled(
            ui,
            p,
            &mut dest,
            &[
                (aurora_i18n::tr!("photo-destination-disk"), true),
                (aurora_i18n::tr!("photo-destination-inventory"), true),
                (aurora_i18n::tr!("photo-destination-profile"), true),
                (aurora_i18n::tr!("photo-destination-email"), true),
            ],
            &[None, None, off, off],
        ) {
            self.destination = match dest {
                1 => Destination::Inventory,
                2 => Destination::Profile,
                3 => Destination::Email,
                _ => Destination::Disk,
            };
            out.push(Action::Changed);
        }
        match (&view.email, &view.inventory, &view.profile) {
            (Some(mail), _, _) => self.postcard_rows(ui, p, s, mail, look),
            (None, _, Some(prof)) => {
                if !prof.connected {
                    ui.label(RichText::new(aurora_i18n::tr!("photo-profile-offline")).color(p.muted));
                } else if !prof.ready {
                    ui.label(RichText::new(aurora_i18n::tr!("photo-profile-not-ready")).color(p.muted));
                }
                ui.label(RichText::new(aurora_i18n::tr!("photo-profile-caption")).color(p.ink));
                let mut caption = crate::ui::widgets::text_edit_output(
                    ui,
                    egui::TextEdit::multiline(&mut self.caption)
                        .hint_text(aurora_i18n::tr!("photo-profile-caption-hint"))
                        .char_limit(crate::snapshot::profile::MAX_CAPTION)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                // spell checked, as panel_snapshot_profile.xml
                crate::ui::spelling::field(ui, p, &mut caption, &mut self.caption, false);
                switch_setting(ui, p, look, aurora_i18n::tr!("photo-profile-location"), None, |ui| {
                    widgets::switch(ui, p, &mut s.profile_location);
                });
            }
            (None, Some(inv), None) => {
                let cost = match (inv.connected, inv.cost) {
                    (false, _) => aurora_i18n::tr!("photo-inventory-offline").to_string(),
                    (true, Some(cost)) => aurora_i18n::tr!("photo-upload-cost", cost = cost).to_string(),
                    (true, None) => aurora_i18n::tr!("photo-upload-cost-unknown").to_string(),
                };
                ui.label(RichText::new(cost).color(p.ink));
            }
            (None, None, None) if self.pano => {
                // (the Legacy Viewer's 360° picture: a JPEG at quality 95 with its
                // panorama XMP block)
                setting(ui, p, look, aurora_i18n::tr!("photo-file-format"), None, |ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("photo-360-format")).color(p.ink));
                });
                // (the 360° image takes its own name: the region and the time)
                file_rows(ui, p, s, view, look, false, out);
            }
            (None, None, None) => {
                setting(ui, p, look, aurora_i18n::tr!("photo-file-format"), None, |ui| {
                    let mut i = FileFormat::ALL.iter().position(|f| *f == s.format).unwrap_or(0);
                    let options: Vec<(&str, bool)> = FileFormat::ALL.iter().map(|f| (f.label(), true)).collect();
                    if widgets::segmented(ui, p, &mut i, &options) {
                        s.format = FileFormat::ALL[i];
                    }
                });
                if s.format == FileFormat::Jpeg {
                    setting(ui, p, look, aurora_i18n::tr!("photo-jpeg-quality"), None, |ui| {
                        percent_slider(ui, look, egui::Slider::new(&mut s.jpeg_quality, 1..=100));
                    });
                }
                file_rows(ui, p, s, view, look, true, out);
            }
        }
    }

    fn image_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View, look: Look, out: &mut Vec<Action>) {
        section(ui, p, "adjustments-horizontal-filled", aurora_i18n::tr!("photo-section-in-image"));
        let pano = self.pano;
        if pano {
            // (its faces are drawn in this order too; not right over the note,
            // which would seem to be about it)
            order_row(ui, p, look, &mut s.blend_order, view.busy.is_some());
            switch_setting(ui, p, look, aurora_i18n::tr!("capture-360-hide-avatars"), None, |ui| {
                widgets::switch(ui, p, &mut s.capture_360.hide_avatars);
            });
            not_in_360(ui, p);
        }
        ui.add_enabled_ui(!pano, |ui| {
            let interface_possible = crate::snapshot::same_proportions(view.photo, view.window) && !view.viewfinder;
            let hint = if view.viewfinder {
                aurora_i18n::tr!("photo-interface-viewfinder-hint")
            } else {
                aurora_i18n::tr!("photo-interface-hint")
            };
            switch_setting(
                ui,
                p,
                look,
                aurora_i18n::tr!("photo-interface"),
                (!interface_possible && !pano).then_some(Hint { short: hint, long: hint }),
                |ui| {
                    let mut on = s.interface && interface_possible && !pano;
                    ui.add_enabled_ui(interface_possible, |ui| {
                        if widgets::switch(ui, p, &mut on).changed() {
                            s.interface = on;
                        }
                    });
                },
            );
            switch_setting(ui, p, look, aurora_i18n::tr!("photo-huds"), None, |ui| {
                widgets::switch(ui, p, &mut s.huds);
            });
        });
        ui.add_enabled_ui(!pano, |ui| {
            switch_setting(
                ui,
                p,
                look,
                aurora_i18n::tr!("photo-quality"),
                Some(Hint {
                    short: aurora_i18n::tr!("photo-quality-short"),
                    long: aurora_i18n::tr!("photo-quality-help"),
                }),
                |ui| {
                    widgets::switch(ui, p, &mut s.quality);
                },
            );
            if !pano {
                order_row(ui, p, look, &mut s.blend_order, view.busy.is_some());
            }
            switch_setting(
                ui,
                p,
                look,
                aurora_i18n::tr!("photo-freeze"),
                Some(Hint {
                    short: aurora_i18n::tr!("photo-freeze-short"),
                    long: aurora_i18n::tr!("photo-freeze-hint"),
                }),
                |ui| {
                    let mut on = self.freeze;
                    if widgets::switch(ui, p, &mut on).changed() {
                        self.freeze = on;
                        out.push(Action::Freeze(on));
                    }
                },
            );
            switch_setting(
                ui,
                p,
                look,
                aurora_i18n::tr!("photo-freeze-world"),
                Some(Hint {
                    short: aurora_i18n::tr!("photo-freeze-world-short"),
                    long: aurora_i18n::tr!("photo-freeze-world-hint"),
                }),
                |ui| {
                    widgets::switch(ui, p, &mut self.freeze_world);
                },
            );
            // (the viewfinder has no preview to refresh)
            if look == Look::Window {
                switch_setting(
                    ui,
                    p,
                    look,
                    aurora_i18n::tr!("photo-auto-refresh"),
                    Some(Hint {
                        short: aurora_i18n::tr!("photo-auto-refresh-hint"),
                        long: aurora_i18n::tr!("photo-auto-refresh-hint"),
                    }),
                    |ui| {
                        widgets::switch(ui, p, &mut s.auto_refresh);
                    },
                );
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn camera_rows(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        view: &View,
        look: Look,
        out: &mut Vec<Action>,
    ) {
        // (the drawer's tab has this name)
        if look == Look::Window {
            section(ui, p, "camera-filled", aurora_i18n::tr!("photo-section-camera"));
        }
        // (a 360° picture is six faces of 90°)
        ui.add_enabled_ui(!self.pano, |ui| {
            if focal(ui, p, fov, default_fov) {
                out.push(Action::Saved);
            }
        });
        // (under the focal length: the rest of the tab still acts)
        if self.pano && look == Look::Drawer {
            not_in_360(ui, p);
        }
        let mut free = |ui: &mut egui::Ui| {
            switch_setting(ui, p, look, aurora_i18n::tr!("photo-free-camera"), None, |ui| {
                ui.add_enabled_ui(!view.free_refused, |ui| widgets::switch(ui, p, &mut self.free.on));
            });
            free_camera_hint(ui, p, view.back_key.as_ref(), look);
        };
        match look {
            Look::Window => free(ui),
            // (its explanation right under it, as the other rows')
            Look::Drawer => {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().interact_size.y = widgets::keycap::HEIGHT;
                    free(ui);
                });
            }
        }
        if widgets::action_button(
            ui,
            p,
            "video-filled",
            aurora_i18n::tr!("photo-free-camera-controls"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
        )
        .on_hover_text(aurora_i18n::tr!("photo-free-camera-controls-tip"))
        .clicked()
        {
            out.push(Action::Controls);
        }
        switch_setting(
            ui,
            p,
            look,
            aurora_i18n::tr!("photo-look-at-camera"),
            Some(Hint {
                short: aurora_i18n::tr!("photo-look-at-camera-short"),
                long: aurora_i18n::tr!("photo-look-at-camera-hint"),
            }),
            |ui| {
                widgets::switch(ui, p, &mut s.look_at_camera);
            },
        );
        switch_setting(
            ui,
            p,
            look,
            aurora_i18n::tr!("photo-look-others"),
            Some(Hint {
                short: aurora_i18n::tr!("photo-look-others-short"),
                long: aurora_i18n::tr!("photo-look-others-hint"),
            }),
            |ui| {
                widgets::switch(ui, p, &mut s.look_at_camera_others);
            },
        );
        ui.add_enabled_ui(s.look_at_camera || s.look_at_camera_others, |ui| {
            setting(
                ui,
                p,
                look,
                aurora_i18n::tr!("photo-look-intensity"),
                Some(Hint {
                    short: aurora_i18n::tr!("photo-look-intensity-short"),
                    long: aurora_i18n::tr!("photo-look-intensity-hint"),
                }),
                |ui| {
                    percent_slider(ui, look, egui::Slider::new(&mut s.look_intensity, 0..=100).suffix(" %"));
                },
            );
        });
        if widgets::action_button(
            ui,
            p,
            "camera-selfie",
            aurora_i18n::tr!("photo-turn-to-camera"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
        )
        .on_hover_text(aurora_i18n::tr!("photo-turn-to-camera-tip"))
        .clicked()
        {
            out.push(Action::TurnToCamera);
        }
        switch_setting(ui, p, look, aurora_i18n::tr!("photo-sound"), None, |ui| {
            widgets::switch(ui, p, &mut s.sound);
        });
    }

    fn focus_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View, look: Look) {
        let dof = ui.cursor();
        // (the drawer's first row has this name)
        if look == Look::Window {
            section(ui, p, "focus-centered", aurora_i18n::tr!("photo-section-dof"));
        }
        if self.pano && look == Look::Drawer {
            not_in_360(ui, p);
        }
        ui.add_enabled_ui(!self.pano, |ui| dof_rows(ui, p, &mut s.dof, view.lens, look));
        if std::mem::take(&mut self.reveal_dof) {
            ui.scroll_to_rect(dof.with_max_y(ui.cursor().top()), Some(egui::Align::Center));
        }
    }

    fn filter_rows(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, out: &mut Vec<Action>) {
        let filter = ui.cursor();
        section(ui, p, "color-filter", aurora_i18n::tr!("photo-looks"));
        let thumb = |id: &str| self.thumbs.get(id).copied();
        let opts = super::looks_editor::Options {
            list_height: 220.0,
            height: None,
            compare: false,
            luts: &self.lut_names,
            pano: self.pano,
            thumb: &thumb,
        };
        self.looks.show(ui, p, super::looks_editor::Stack::photo(s), opts, out);
        if std::mem::take(&mut self.looks.reveal) {
            ui.scroll_to_rect(filter.with_max_y(ui.cursor().top()), Some(egui::Align::Center));
        }
    }

    /// The warning before "Photo quality" is first turned on: it raises
    /// every graphics setting, which a modest PC or graphics card may not
    /// survive (a frozen window or a crash). Some(true): go on.
    pub fn quality_warning(&self, ctx: &egui::Context, p: &Palette) -> Option<bool> {
        use widgets::{Modal, action_button};
        let size = Vec2::new(0.0, 26.0);
        let mut answer = None;
        let response = Modal::new(egui::Id::unique("photo_quality_warning")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("photo-quality-warning-title"))
                    .size(17.0)
                    .color(p.ink),
            );
            ui.add_space(8.0);
            crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("photo-quality-warning-body"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = aurora_i18n::tr!("photo-quality-warning-ok");
                if action_button(ui, p, "sparkles-filled", ok, ActionKind::Primary, size).clicked() {
                    answer = Some(true);
                }
                if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    answer = Some(false);
                }
            });
        });
        if answer.is_none() && response.should_close() {
            answer = Some(false);
        }
        answer
    }

    /// The price to confirm before a paid upload (`confirm`), or the price
    /// the balance cannot pay (`short`: LLPanelSnapshotInventory::onSend
    /// and its ErrorPhotoCannotAfford).
    pub fn dialogs(&self, ctx: &egui::Context, p: &Palette, confirm: Option<i32>, short: Option<i32>) -> Vec<Action> {
        use widgets::{Modal, action_button};
        let mut out = Vec::new();
        let size = Vec2::new(0.0, 26.0);
        if let Some(cost) = confirm {
            let mut answer = None;
            let response = Modal::new(egui::Id::unique("photo_upload_confirm")).show(ctx, |ui| {
                ui.set_width(350.0);
                ui.label(RichText::new(aurora_i18n::tr!("photo-confirm-title")).size(17.0).color(p.ink));
                ui.add_space(8.0);
                crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("photo-confirm-text", cost = cost));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let ok = aurora_i18n::tr!("photo-confirm-ok", cost = cost);
                    if action_button(ui, p, "file-upload-filled", &ok, ActionKind::Primary, size).clicked() {
                        answer = Some(true);
                    }
                    if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                        answer = Some(false);
                    }
                });
            });
            // (above the reel's quick view, which raises its layers every frame)
            ctx.move_to_top(response.backdrop_response.layer_id);
            ctx.move_to_top(response.response.layer_id);
            if answer.is_none() && response.should_close() {
                answer = Some(false);
            }
            out.extend(answer.map(Action::Confirm));
        }
        if let Some(cost) = short {
            let mut close = false;
            let response = Modal::new(egui::Id::unique("photo_cannot_afford")).show(ctx, |ui| {
                ui.set_width(350.0);
                ui.label(aurora_i18n::tr!("photo-cannot-afford", cost = cost));
                ui.add_space(8.0);
                if action_button(ui, p, "check", aurora_i18n::tr!("common-ok"), ActionKind::Primary, size).clicked() {
                    close = true;
                }
            });
            ctx.move_to_top(response.backdrop_response.layer_id);
            ctx.move_to_top(response.response.layer_id);
            if close || response.should_close() {
                out.push(Action::CloseAfford);
            }
        }
        out
    }

    /// The full-frame view (instead of the interface); `photo` the photo's
    /// size, `window` the window's. The exit button leaves it, and Escape,
    /// which the caller reads.
    pub fn full_frame(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        s: &mut Settings,
        fov: &mut f32,
        default_fov: f32,
        photo: (u32, u32),
        window: (u32, u32),
    ) -> Vec<Action> {
        let mut out = Vec::new();
        let screen = ctx.content_rect();
        let frame = fit(screen, photo.0 as f32 / photo.1.max(1) as f32);
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("photo_full_frame")));
        let mask = p.navy.gamma_multiply(0.62);
        for r in outside(screen, frame) {
            painter.rect_filled(r, 0.0, mask);
        }
        painter.rect_stroke(frame, 0.0, Stroke::new(1.0, p.ink.gamma_multiply(0.7)), egui::StrokeKind::Inside);
        guide_lines(&painter, frame, s.guide, p.ink.gamma_multiply(0.55));

        let tag = |id: &str, pos: Pos2, align: egui::Align2, icon: &str, text: String| {
            egui::Area::new(egui::Id::unique(id))
                .order(egui::Order::Foreground)
                .pivot(align)
                .fixed_pos(pos)
                .interactable(false)
                .show(ctx, |ui| {
                    widgets::overlay(ui, p, egui::Margin::symmetric(8, 4), |ui| {
                        ui.horizontal(|ui| {
                            icon_image(ui, icon, 14.0, p.teal);
                            ui.label(RichText::new(text).size(12.0).color(p.ink));
                        });
                    });
                });
        };
        let label = s.aspect.short().unwrap_or(aurora_i18n::tr!("photo-aspect-window"));
        tag(
            "photo_full_size",
            screen.left_top() + Vec2::new(12.0, 12.0),
            egui::Align2::LEFT_TOP,
            "aspect-ratio-filled",
            format!("{label} · {} × {}", photo.0, photo.1),
        );
        tag(
            "photo_full_exit",
            screen.right_top() + Vec2::new(-12.0, 12.0),
            egui::Align2::RIGHT_TOP,
            "x",
            aurora_i18n::tr!("photo-exit-full-frame").to_string(),
        );

        let before = s.clone();
        egui::Area::new(egui::Id::unique("photo_full_strip"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(screen.center().x, screen.bottom() - 14.0))
            .show(ctx, |ui| {
                widgets::overlay(ui, p, egui::Margin::symmetric(10, 8), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for a in [
                            Aspect::Window,
                            Aspect::R16x9,
                            Aspect::R3x2,
                            Aspect::R1x1,
                            Aspect::R4x5,
                            Aspect::R9x16,
                        ] {
                            let label = a.short().unwrap_or(aurora_i18n::tr!("photo-aspect-window"));
                            if chip(ui, p, label, None, s.aspect == a, true).clicked() {
                                s.set_aspect(a, window);
                            }
                        }
                        ui.add_space(8.0);
                        for g in Guide::ALL {
                            let (icon, tip) = guide_face(g);
                            if widgets::icon_toggle(ui, p, icon, tip, s.guide == g) {
                                s.guide = if s.guide == g { Guide::None } else { g };
                            }
                        }
                        ui.add_space(8.0);
                        if shutter(ui, p).clicked() {
                            out.push(Action::Take);
                        }
                        ui.add_space(8.0);
                        if focal(ui, p, fov, default_fov) {
                            out.push(Action::Saved);
                        }
                        ui.add_space(4.0);
                        strip_aperture(ui, p, &mut s.dof);
                        ui.add_space(4.0);
                        if widgets::icon_button(ui, p, "minimize", aurora_i18n::tr!("photo-exit-full-frame"), true) {
                            self.full_frame = false;
                        }
                    });
                });
            });
        changed(s, &before, &mut out);
        out
    }
}

/// Why the rows that follow are greyed in a 360° picture.
fn not_in_360(ui: &mut egui::Ui, p: &Palette) {
    ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("photo-not-in-360")).size(11.0).color(p.muted)).wrap());
}

/// The 360° panorama's qualities: the side of the six faces, and the
/// panorama they make (four faces across).
fn pano_qualities(ui: &mut egui::Ui, p: &Palette, s: &mut Settings) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for q in Quality::ALL {
            let sub = q.output().0.to_string();
            if chip(
                ui,
                p,
                aurora_i18n::text(q.label_key()),
                Some(&sub),
                s.capture_360.quality == q,
                true,
            )
            .clicked()
            {
                s.capture_360.quality = q;
            }
        }
    });
    let (w, h) = s.capture_360.quality.output();
    ui.label(RichText::new(aurora_i18n::tr!("photo-360-output", width = w, height = h)).color(p.ink));
}

/// The disk's sizes: presets, the window's, or typed, with how the photo
/// is drawn.
fn resolutions(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for r in Resolution::ALL {
            let (label, sub) = match r {
                Resolution::Window => (aurora_i18n::tr!("photo-resolution-window"), None),
                Resolution::Custom => (aurora_i18n::tr!("photo-resolution-custom"), None),
                _ => (r.short().unwrap_or(""), r.long_side().map(|v| v.to_string())),
            };
            if chip(ui, p, label, sub.as_deref(), s.resolution == r, true).clicked() {
                if r == Resolution::Custom && s.resolution != Resolution::Custom {
                    // the typed size starts from the photo of the moment
                    let (w, h) = s.size(view.window);
                    s.custom = [w, h];
                    s.custom_turned = false;
                }
                s.resolution = r;
            }
        }
    });
    ui.horizontal(|ui| {
        if s.resolution == Resolution::Custom {
            let (mut w, mut h) = (s.custom[0], s.custom[1]);
            let range = crate::snapshot::MIN_SIDE..=crate::snapshot::CUSTOM_MAX_SIDE;
            let wc = ui.add(egui::DragValue::new(&mut w).range(range.clone()).speed(4.0)).changed();
            let lock = if s.keep_ratio { "lock-filled" } else { "lock-open" };
            if widgets::icon_toggle(ui, p, lock, aurora_i18n::tr!("photo-keep-ratio"), s.keep_ratio) {
                s.set_keep_ratio(!s.keep_ratio, view.window);
            }
            let hc = ui.add(egui::DragValue::new(&mut h).range(range).speed(4.0)).changed();
            if wc || hc {
                s.set_custom(wc.then_some(w), hc.then_some(h), view.window);
            }
            // (a square has nothing to turn)
            let tip = aurora_i18n::tr!("photo-flip-size");
            if widgets::icon_button(ui, p, "arrows-exchange", tip, s.custom[0] != s.custom[1]) {
                s.flip_custom(view.window);
            }
        } else {
            let (w, h) = view.photo;
            ui.label(RichText::new(aurora_i18n::tr!("photo-size", width = w, height = h)).color(p.ink));
        }
        let passes = if view.tiles <= 1 {
            aurora_i18n::tr!("photo-one-pass").to_string()
        } else {
            aurora_i18n::tr!("photo-tiles", count = view.tiles).to_string()
        };
        ui.label(RichText::new(passes).size(11.5).color(p.muted));
    });
}

/// The photo's aperture on a slider, the same here and in Phototools: by
/// hundredths under f/1, where a tenth is half a stop.
pub(crate) fn aperture_slider(f: &mut f32) -> egui::Slider<'_> {
    let decimals = if *f < 1.0 { 2 } else { 1 };
    egui::Slider::new(f, crate::dof::PHOTO_F_NUMBER)
        .logarithmic(true)
        .prefix("f/")
        .fixed_decimals(decimals)
        .clamping(egui::SliderClamping::Edits)
        .custom_parser(aurora_i18n::parse_number)
}

/// The photo's largest blur (pixels at the window's height) on a slider.
pub(crate) fn largest_blur_slider(px: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(px, crate::dof::MAX_COC)
        .suffix(" px")
        .fixed_decimals(1)
        .clamping(egui::SliderClamping::Edits)
        .custom_parser(aurora_i18n::parse_number)
}

/// The quality of the photo's blur on a slider.
pub(crate) fn blur_quality_slider(quality: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(quality, crate::dof::QUALITY)
        .fixed_decimals(2)
        .clamping(egui::SliderClamping::Edits)
        .custom_parser(aurora_i18n::parse_number)
}

/// A value that is the photo's own once moved (`own`), Preferences'
/// (`base`) until then: its slider, and the button that gives Preferences'
/// back.
pub(crate) fn own_slider(
    ui: &mut egui::Ui,
    p: &Palette,
    own: &mut Option<f32>,
    base: f32,
    reset: &str,
    slider: impl for<'a> FnOnce(&'a mut f32) -> egui::Slider<'a>,
) {
    // (shown, Preferences' value must not turn into the photo's own)
    let mut value = own.unwrap_or(base);
    if ui.add(slider(&mut value)).changed() {
        *own = Some(value);
    }
    if widgets::icon_button(ui, p, "restore", reset, own.is_some()) {
        *own = None;
    }
}

/// A row of the lens: its label (`tip` on hover), then its slider, as wide
/// as the rest of the line allows with `after` points kept for what
/// follows it: the wider it is, the finer the aperture turns.
fn lens_row(ui: &mut egui::Ui, p: &Palette, label: &str, tip: &str, after: f32, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let label_w = ui.available_width() * 0.32;
        let left = ui.cursor().left();
        let text = widgets::elided_label(ui, RichText::new(label).color(p.ink), label_w);
        let shown = ui.add(text);
        if !tip.is_empty() {
            shown.on_hover_text(tip);
        }
        ui.add_space((left + label_w - ui.cursor().left()).max(0.0));
        // (the value's box, as wide on every row, then what follows)
        ui.spacing_mut().interact_size.x = 70.0;
        ui.spacing_mut().slider_width = (ui.available_width() - 82.0 - after).max(60.0);
        control(ui);
    });
}

/// The window's depth of field (the mockup's card): on, aperture, largest
/// blur and quality, focus by click, pointer or a distance set by hand. It
/// drives the view's effect while the window is open; Preferences ›
/// Graphics keeps its own. The largest blur (CameraMaxCoF, "Circle of
/// Confusion" in Black Dragon) and the quality (CameraDoFResScale) are
/// Preferences' (`base`) until moved here. Under them, the lens's bokeh.
fn dof_rows(ui: &mut egui::Ui, p: &Palette, d: &mut crate::dof::PhotoDof, base: LensView, look: Look) {
    use crate::dof::PhotoFocus;
    switch_setting(
        ui,
        p,
        look,
        aurora_i18n::tr!("photo-dof-enable"),
        Some(Hint {
            short: aurora_i18n::tr!("photo-dof-enable-short"),
            long: aurora_i18n::tr!("photo-dof-enable-hint"),
        }),
        |ui| {
            widgets::switch(ui, p, &mut d.enabled);
        },
    );
    ui.add_enabled_ui(d.enabled, |ui| {
        lens_row(ui, p, aurora_i18n::tr!("photo-dof-aperture"), "", 0.0, |ui| {
            ui.add(aperture_slider(&mut d.f_number));
        });
        switch_setting(
            ui,
            p,
            look,
            aurora_i18n::tr!("photo-true-lens"),
            Some(Hint {
                short: aurora_i18n::tr!("photo-true-lens-short"),
                long: aurora_i18n::tr!("photo-true-lens-tip"),
            }),
            |ui| {
                widgets::switch(ui, p, &mut d.true_lens);
            },
        );
        for line in base.through.iter().flat_map(crate::snapshot::true_lens::Here::lines) {
            super::viewfinder::placed_lights::hint(ui, p, &line);
        }
        let unlimited = base.through.is_some_and(|here| here.why.is_none());
        const RESET_W: f32 = 30.0;
        // (the drawer's arrows name the value they give back)
        let reset = |value: String| match look {
            Look::Window => aurora_i18n::tr!("photo-light-shadow-reset").to_owned(),
            Look::Drawer => aurora_i18n::tr!("photo-dof-reset-to", value = value),
        };
        let blur = reset(format!("{} px", aurora_i18n::number(f64::from(base.max_coc), 1)));
        let quality = reset(aurora_i18n::number(f64::from(base.quality), 2));
        let help = if unlimited {
            aurora_i18n::tr!("photo-true-lens-no-limit")
        } else {
            aurora_i18n::tr!("ui-options-dof-max-blur-help")
        };
        lens_row(ui, p, aurora_i18n::tr!("ui-options-dof-max-blur"), help, RESET_W, |ui| {
            ui.add_enabled_ui(!unlimited, |ui| {
                own_slider(ui, p, &mut d.max_coc, base.max_coc, &blur, largest_blur_slider);
            })
            .response
            .on_disabled_hover_text(help);
        });
        lens_row(
            ui,
            p,
            aurora_i18n::tr!("ui-options-dof-quality"),
            aurora_i18n::tr!("ui-options-dof-quality-help"),
            RESET_W,
            |ui| own_slider(ui, p, &mut d.quality, base.quality, &quality, blur_quality_slider),
        );
        setting(ui, p, look, aurora_i18n::tr!("photo-dof-focus"), None, |ui| {
            let modes = [PhotoFocus::Click, PhotoFocus::Pointer, PhotoFocus::Manual];
            let mut i = modes.iter().position(|m| *m == d.focus).unwrap_or(0);
            let options = [
                (aurora_i18n::tr!("photo-dof-focus-click"), true),
                (aurora_i18n::tr!("photo-dof-focus-pointer"), true),
                (aurora_i18n::tr!("photo-dof-focus-manual"), true),
            ];
            if widgets::segmented(ui, p, &mut i, &options) {
                d.focus = modes[i];
            }
        });
        if d.focus == PhotoFocus::Manual {
            lens_row(ui, p, aurora_i18n::tr!("photo-dof-distance"), "", 0.0, |ui| {
                ui.add(
                    egui::Slider::new(&mut d.distance, 0.3..=200.0)
                        .logarithmic(true)
                        .suffix(" m")
                        .fixed_decimals(1)
                        .clamping(egui::SliderClamping::Edits)
                        .custom_parser(aurora_i18n::parse_number),
                );
            });
        }
        light_group(ui, p, aurora_i18n::tr!("photo-dof-bokeh"), |ui| {
            bokeh_rows(ui, p, &mut d.bokeh, look)
        });
    });
}

/// What the lens makes of the small lights out of focus (`dof::Bokeh`, which
/// names where its options come from).
fn bokeh_rows(ui: &mut egui::Ui, p: &Palette, b: &mut crate::dof::Bokeh, look: Look) {
    use crate::dof::Bokeh;
    use aurora_i18n::tr;
    lens_row(ui, p, tr!("photo-dof-highlights"), tr!("photo-dof-highlights-tip"), 0.0, |ui| {
        ui.add(percent(egui::Slider::new(&mut b.highlights, Bokeh::HIGHLIGHTS)));
    });
    setting(ui, p, look, tr!("photo-dof-shape"), None, |ui| {
        let sides: Vec<u32> = std::iter::once(0).chain(Bokeh::SIDES).collect();
        let names: Vec<String> = sides[1..].iter().map(|n| aurora_i18n::integer(i64::from(*n))).collect();
        let mut options = vec![(tr!("photo-dof-shape-round"), true)];
        options.extend(names.iter().map(|n| (n.as_str(), true)));
        let mut i = sides.iter().position(|n| *n == b.sides).unwrap_or(0);
        ui.scope(|ui| {
            if widgets::segmented(ui, p, &mut i, &options) {
                b.sides = sides[i];
            }
        })
        .response
        .on_hover_text(tr!("photo-dof-shape-tip"));
    });
    lens_row(ui, p, tr!("photo-dof-rim"), tr!("photo-dof-rim-tip"), 0.0, |ui| {
        ui.add(percent(egui::Slider::new(&mut b.rim, Bokeh::RIM)));
    });
}

/// A slider out of a hundred on the lens's rows.
fn percent(slider: egui::Slider<'_>) -> egui::Slider<'_> {
    slider
        .suffix(" %")
        .clamping(egui::SliderClamping::Edits)
        .custom_parser(aurora_i18n::parse_number)
}

/// A level of the photo's (shadows, occlusion) on Preferences' stepped
/// slider: Preferences' `current` until one is chosen; under the photo
/// quality's boost, never past it.
pub(crate) fn quality_slider(ui: &mut egui::Ui, p: &Palette, value: &mut Option<u8>, current: u8, boost: bool, labels: &[&str]) {
    use crate::snapshot::light::photo_level;
    ui.horizontal(|ui| {
        let mut level = photo_level(true, *value, current, boost);
        if super::options::stepped(ui, p, &mut level, labels) {
            *value = Some(photo_level(true, Some(level), current, boost));
        }
    });
}

/// The photo's quick light (the time of day, the sky, water and day cycle
/// lists, Pause Clouds, Attached Lights, Exposure, and the sun of
/// "Personal lighting"). Closing the photo mode gives the user's own back,
/// unless "Keep this light", except Pause Clouds, a switch of the session
/// that Phototools shares.
fn light_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    l: &mut crate::snapshot::light::PhotoLight,
    (exposure, hdr, shadows): (f32, bool, ShadowView),
    env: &EnvView,
    quality: Option<&View>,
    out: &mut Vec<Action>,
) {
    use crate::snapshot::light::{EXPOSURE, SHADOW_INTENSITY, SHADOW_SOFTNESS};
    ui.add_enabled_ui(!env.locked, |ui| env_rows(ui, p, l, env, true))
        .response
        .on_disabled_hover_text(aurora_i18n::tr!("rlva-blocked"));
    light_group(ui, p, aurora_i18n::tr!("photo-light-group-shadows"), |ui| {
        if let Some(view) = quality {
            use aurora_i18n::tr;
            ui.add_enabled_ui(view.busy.is_none(), |ui| {
                level_row(ui, p, tr!("ui-options-shadow-quality"), None, |ui| {
                    quality_slider(
                        ui,
                        p,
                        &mut l.shadow_quality,
                        view.shadow_quality,
                        view.quality_boost,
                        &[
                            tr!("ui-options-disabled-2"),
                            tr!("ui-options-low"),
                            tr!("common-medium"),
                            tr!("ui-options-high"),
                            tr!("ui-options-ultra"),
                        ],
                    );
                });
                level_row(ui, p, tr!("ui-options-ambient-occlusion"), None, |ui| {
                    quality_slider(
                        ui,
                        p,
                        &mut l.ambient_occlusion,
                        view.ambient_occlusion,
                        view.quality_boost,
                        &[tr!("ui-options-disabled"), tr!("ui-options-low"), tr!("ui-options-high")],
                    );
                });
            });
        }
        level_row(ui, p, aurora_i18n::tr!("photo-light-exposure"), None, |ui| {
            // (no exposure without HDR: LLPipeline::gammaCorrect)
            ui.add_enabled_ui(hdr, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    // (the value and the reset button after it)
                    ui.spacing_mut().slider_width = (ui.available_width() - 130.0).max(40.0);
                    let mut value = l.exposure.unwrap_or(exposure);
                    // (shown, the sky's exposure must not turn into a fixed one)
                    let slider = egui::Slider::new(&mut value, EXPOSURE)
                        .logarithmic(true)
                        .fixed_decimals(2)
                        .clamping(egui::SliderClamping::Edits)
                        .custom_parser(aurora_i18n::parse_number);
                    if ui.add(slider).changed() {
                        l.exposure = Some(value);
                    }
                    if widgets::icon_button(
                        ui,
                        p,
                        "restore",
                        aurora_i18n::tr!("photo-light-exposure-reset"),
                        l.exposure.is_some(),
                    ) {
                        l.exposure = None;
                    }
                })
            })
            .response
            .on_disabled_hover_text(aurora_i18n::tr!("ui-options-needs-hdr-emissive"));
        });
        // (the softness acts with the soft shadows only: greyed otherwise)
        level_row(ui, p, aurora_i18n::tr!("photo-light-shadow-softness"), None, |ui| {
            ui.add_enabled_ui(shadows.soft, |ui| {
                shadow_slider(
                    ui,
                    p,
                    &mut l.shadow_softness,
                    shadows.softness,
                    SHADOW_SOFTNESS,
                    aurora_i18n::tr!("photo-light-shadow-reset"),
                )
            })
            .response
            .on_disabled_hover_text(aurora_i18n::tr!("ui-options-shadow-softness-needs-soft"));
        });
        level_row(ui, p, aurora_i18n::tr!("photo-light-shadow-intensity"), None, |ui| {
            shadow_slider(
                ui,
                p,
                &mut l.shadow_intensity,
                shadows.intensity,
                SHADOW_INTENSITY,
                aurora_i18n::tr!("photo-light-shadow-reset"),
            );
        });
    });
    light_group(ui, p, aurora_i18n::tr!("photo-light-group-scene"), |ui| {
        level_switch(
            ui,
            p,
            aurora_i18n::tr!("photo-light-pause-clouds"),
            aurora_i18n::tr!("photo-light-pause-clouds-hint"),
            &mut l.clouds_paused,
        );
        level_switch(
            ui,
            p,
            aurora_i18n::tr!("photo-light-attached"),
            aurora_i18n::tr!("photo-light-attached-hint"),
            &mut l.attached_lights,
        );
    });
    ui.horizontal(|ui| {
        let keep = !l.env.is_empty() && !env.loading && !env.locked;
        if ui
            .add_enabled_ui(keep, |ui| widgets::flat_button(ui, p, aurora_i18n::tr!("photo-light-keep")))
            .inner
            .on_hover_text(aurora_i18n::tr!("photo-light-keep-tip"))
            .on_disabled_hover_text(aurora_i18n::tr!("photo-light-keep-tip"))
            .clicked()
        {
            out.push(Action::KeepLight);
        }
        if widgets::flat_button(ui, p, aurora_i18n::tr!("common-personal-lighting")).clicked() {
            out.push(Action::PersonalLighting);
        }
    });
}

/// A slider of the Light section for a value that is the photo's own once
/// moved (`own`), Preferences' (`base`) until then, with the restore button
/// of the exposure row.
fn shadow_slider(ui: &mut egui::Ui, p: &Palette, own: &mut Option<f32>, base: f32, range: std::ops::RangeInclusive<f32>, reset: &str) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 130.0).max(40.0);
        own_slider(ui, p, own, base, reset, |value| {
            egui::Slider::new(value, range)
                .fixed_decimals(2)
                .clamping(egui::SliderClamping::Edits)
                .custom_parser(aurora_i18n::parse_number)
        });
    });
}

/// A group of rows of the Light panel, as the studio lights' (`placed_lights`).
fn light_group(ui: &mut egui::Ui, p: &Palette, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    super::viewfinder::placed_lights::group(ui, p, title, body);
}

/// Width of a list's label in the Light section.
const ENV_LABEL_W: f32 = 86.0;

/// The photo's time of day, sky, water, day cycle and sun over the
/// environment shown (`world::eep_photo`); each row's restore button gives
/// the user's own back. `grouped`: in titled wells, the labels level with
/// their controls, as the viewfinder shows them; Phototools does not.
pub(crate) fn env_rows(ui: &mut egui::Ui, p: &Palette, l: &mut crate::snapshot::light::PhotoLight, env: &EnvView, grouped: bool) {
    let time = aurora_i18n::tr!("photo-light-time");
    if grouped {
        light_group(ui, p, time, |ui| time_chips(ui, p, l));
        light_group(ui, p, aurora_i18n::tr!("photo-light-group-environment"), |ui| {
            env_lists(ui, p, l, env)
        });
        light_group(ui, p, aurora_i18n::tr!("photo-light-group-sun"), |ui| sun_rows(ui, p, l, env, true));
    } else {
        ui.label(RichText::new(time).color(p.ink));
        time_chips(ui, p, l);
        ui.add_space(2.0);
        env_lists(ui, p, l, env);
        sun_rows(ui, p, l, env, false);
    }
}

fn time_chips(ui: &mut egui::Ui, p: &Palette, l: &mut crate::snapshot::light::PhotoLight) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        let times = [
            (None, aurora_i18n::tr!("photo-light-time-current")),
            (Some(1), aurora_i18n::tr!("ui-environment-sunrise")),
            (Some(2), aurora_i18n::tr!("common-midday")),
            (Some(3), aurora_i18n::tr!("ui-environment-lie-down")),
            (Some(4), aurora_i18n::tr!("common-midnight")),
        ];
        for (time, label) in times {
            if chip(ui, p, label, None, l.env.time == time, true).clicked() {
                l.env.set_time(time);
            }
        }
    });
}

/// The photo's sky, water and day cycle.
fn env_lists(ui: &mut egui::Ui, p: &Palette, l: &mut crate::snapshot::light::PhotoLight, env: &EnvView) {
    use crate::world::env_select::SettingsKind;
    let shown = l.env.shown(env.own);
    let lists = [
        (
            SettingsKind::Sky,
            aurora_i18n::tr!("photo-light-sky"),
            aurora_i18n::tr!("ui-environment-sky-settings"),
            shown.sky,
        ),
        (
            SettingsKind::Water,
            aurora_i18n::tr!("common-water"),
            aurora_i18n::tr!("ui-environment-water-settings"),
            shown.water,
        ),
        (
            SettingsKind::Day,
            aurora_i18n::tr!("photo-light-day"),
            aurora_i18n::tr!("ui-environment-day-cycle-settings"),
            shown.day,
        ),
    ];
    for (kind, label, tip, shown) in lists {
        ui.horizontal(|ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ENV_LABEL_W, 20.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.5),
                p.ink,
            );
            resp.on_hover_text(tip);
            // the two arrows and the restore button after the list
            let gap = ui.spacing().item_spacing.x;
            let width = (ui.available_width() - 3.0 * (20.0 + gap) - 12.0).max(60.0);
            // "Shared environment" stays a state label here: the photo's
            // reset (the ↺ after the list) returns to the user's own
            // environment, which need not be the shared one
            let salt = ("photo_env_list", kind as u8);
            if let Some(super::environment::ListPick::Item(id)) =
                super::environment::settings_list(ui, p, env.catalog, kind, shown, salt, width, false)
            {
                l.env.pick(kind, Some(id));
            }
            let own = l.env.of(kind).is_some() || (kind == SettingsKind::Sky && l.env.time.is_some());
            if widgets::icon_button(ui, p, "restore", aurora_i18n::tr!("photo-light-own"), own) {
                if kind == SettingsKind::Sky {
                    l.env.set_time(None);
                }
                l.env.pick(kind, None);
            }
        });
    }
}

fn sun_rows(ui: &mut egui::Ui, p: &Palette, l: &mut crate::snapshot::light::PhotoLight, env: &EnvView, level: bool) {
    // the sun: LLFloaterEnvironmentAdjust's azimuth and elevation, over any
    // sky; each row's restore button gives back the sky's own value of its
    // slider and keeps the other's
    let own = env.sun;
    let (mut az, mut el) = l.env.sun.map_or(own, super::environment::azimuth_elevation);
    let (mut moved, mut restored) = (false, false);
    for (label, tip, value, range, own_value, wraps) in [
        (
            aurora_i18n::tr!("photo-light-sun-azimuth"),
            aurora_i18n::tr!("photo-light-sun-azimuth-reset"),
            &mut az,
            0.0..=359.99,
            own.0,
            true,
        ),
        (
            aurora_i18n::tr!("photo-light-sun-elevation"),
            aurora_i18n::tr!("photo-light-sun-elevation-reset"),
            &mut el,
            -90.0..=90.0,
            own.1,
            false,
        ),
    ] {
        let control = |ui: &mut egui::Ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 100.0).max(40.0);
                // (shown, the sky's sun must not turn into a fixed one)
                let slider = egui::Slider::new(value, range)
                    .fixed_decimals(0)
                    .suffix("°")
                    .clamping(egui::SliderClamping::Edits)
                    .custom_parser(aurora_i18n::parse_number);
                moved |= ui.add(slider).changed();
                let off = l.env.sun.is_some() && sun_differs(*value, own_value, wraps);
                if widgets::icon_button(ui, p, "restore", tip, off) {
                    *value = own_value;
                    restored = true;
                }
            });
        };
        if level {
            level_row(ui, p, label, None, control);
        } else {
            row(ui, p, label, None, control);
        }
    }
    if restored {
        // both back: the sky's own sun again, moving with its day
        let fixed = sun_differs(az, own.0, true) || sun_differs(el, own.1, false);
        l.env.sun = fixed.then(|| super::environment::rotation_from(az, el));
    } else if moved {
        l.env.sun = Some(super::environment::rotation_from(az, el));
    }
}

/// A sun slider's value is off the sky's own (degrees; an azimuth wraps
/// at 360°), past what its whole-degree display shows.
fn sun_differs(value: f32, own: f32, wraps: bool) -> bool {
    let mut d = (value - own).abs();
    if wraps {
        d = d.min(360.0 - d);
    }
    d >= 0.5
}

/// The full-frame strip's depth of field: its switch and the aperture.
fn strip_aperture(ui: &mut egui::Ui, p: &Palette, d: &mut crate::dof::PhotoDof) {
    if widgets::icon_toggle(ui, p, "focus-centered", aurora_i18n::tr!("photo-section-dof"), d.enabled) {
        d.enabled = !d.enabled;
    }
    ui.add_enabled_ui(d.enabled, |ui| {
        ui.label(RichText::new(aurora_i18n::tr!("photo-dof-aperture")).size(12.0).color(p.muted));
        // (a hundredth of the value a point: as fine wide open as closed)
        let (speed, decimals) = (d.f_number * 0.01, if d.f_number < 1.0 { 2 } else { 1 });
        ui.add(
            egui::DragValue::new(&mut d.f_number)
                .range(crate::dof::PHOTO_F_NUMBER)
                .speed(speed)
                .prefix("f/")
                .fixed_decimals(decimals),
        );
    });
}

/// The profile feed's and the postcard's sizes (panel_snapshot_profile.xml's
/// and panel_snapshot_postcard.xml's combos): long sides, or the window.
fn long_sides(ui: &mut egui::Ui, p: &Palette, current: &mut ProfileSize, shown: (u32, u32)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for size in ProfileSize::ALL {
            let label = match size.side() {
                Some(side) => side.to_string(),
                None => aurora_i18n::tr!("photo-resolution-window").to_string(),
            };
            if chip(ui, p, &label, None, *current == size, true).clicked() {
                *current = size;
            }
        }
    });
    let (w, h) = shown;
    ui.label(RichText::new(aurora_i18n::tr!("photo-size", width = w, height = h)).color(p.ink));
}

/// The inventory's sizes (panel_snapshot_inventory.xml's combo) and the
/// texture the photo becomes.
fn texture_sizes(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, inv: &InventoryView) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for t in TextureSize::ALL {
            let label = match t.side() {
                Some(side) => side.to_string(),
                None => aurora_i18n::tr!("photo-resolution-window").to_string(),
            };
            if chip(ui, p, &label, None, s.inventory_size == t, true).clicked() {
                s.inventory_size = t;
            }
        }
    });
    let (w, h) = inv.texture;
    ui.label(RichText::new(aurora_i18n::tr!("photo-texture-size", width = w, height = h)).color(p.ink));
    if w != h {
        ui.label(RichText::new(aurora_i18n::tr!("photo-texture-hint")).size(11.5).color(p.muted));
    }
}

/// What a change of the settings asks: a new preview when the photo
/// changes, a save otherwise.
fn changed(s: &Settings, before: &Settings, out: &mut Vec<Action>) {
    if s != before {
        let photo_changed = s.aspect != before.aspect
            || s.resolution != before.resolution
            || s.custom != before.custom
            || s.inventory_size != before.inventory_size
            || s.profile_size != before.profile_size
            || s.dof != before.dof
            || s.interface != before.interface
            || s.huds != before.huds
            || s.blend_order != before.blend_order
            || s.looks != before.looks
            || s.look_settings != before.look_settings;
        out.push(if photo_changed { Action::Changed } else { Action::Saved });
    }
}

/// The photo held by "Freeze frame", over the whole world, in its
/// proportions.
pub fn frozen(ctx: &egui::Context, p: &Palette, texture: &egui::TextureHandle) {
    let screen = ctx.content_rect();
    let size = texture.size_vec2();
    let rect = fit(screen, size.x / size.y.max(1.0));
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("photo_frozen")));
    painter.rect_filled(screen, 0.0, p.navy);
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        widgets::PICTURE_TINT,
    );
}

/// The largest rectangle of `ratio` (width / height) centred in `area`.
pub fn fit(area: Rect, ratio: f32) -> Rect {
    let ratio = ratio.max(0.01);
    let size = if area.width() / area.height().max(1.0) > ratio {
        Vec2::new(area.height() * ratio, area.height())
    } else {
        Vec2::new(area.width(), area.width() / ratio)
    };
    Rect::from_center_size(area.center(), size)
}

/// The parts of `screen` outside `frame` (at most four bands).
pub fn outside(screen: Rect, frame: Rect) -> Vec<Rect> {
    let mut v = Vec::new();
    if frame.left() > screen.left() {
        v.push(Rect::from_min_max(screen.left_top(), Pos2::new(frame.left(), screen.bottom())));
    }
    if frame.right() < screen.right() {
        v.push(Rect::from_min_max(Pos2::new(frame.right(), screen.top()), screen.right_bottom()));
    }
    if frame.top() > screen.top() {
        v.push(Rect::from_min_max(
            Pos2::new(frame.left(), screen.top()),
            Pos2::new(frame.right(), frame.top()),
        ));
    }
    if frame.bottom() < screen.bottom() {
        v.push(Rect::from_min_max(
            Pos2::new(frame.left(), frame.bottom()),
            Pos2::new(frame.right(), screen.bottom()),
        ));
    }
    v
}

/// Icon and name of a guide.
fn guide_face(g: Guide) -> (&'static str, &'static str) {
    match g {
        Guide::Thirds => ("grid-3x3", aurora_i18n::tr!("photo-guide-thirds")),
        Guide::Golden => ("spiral", aurora_i18n::tr!("photo-guide-golden")),
        Guide::Diagonals => ("slash", aurora_i18n::tr!("photo-guide-diagonals")),
        Guide::Center => ("focus-centered", aurora_i18n::tr!("photo-guide-center")),
        Guide::None => ("x", aurora_i18n::tr!("photo-guide-off")),
    }
}

pub(crate) fn guide_lines(painter: &egui::Painter, frame: Rect, guide: Guide, color: Color32) {
    let at = |v: [f32; 2]| Pos2::new(frame.left() + v[0] * frame.width(), frame.top() + v[1] * frame.height());
    for [a, b] in guide.lines() {
        painter.line_segment([at(a), at(b)], Stroke::new(1.0, color));
    }
}

/// Preview with its guide, size badge and refresh button; true when the
/// refresh was clicked.
fn preview(ui: &mut egui::Ui, p: &Palette, s: &Settings, view: &View) -> bool {
    let width = ui.available_width();
    let ratio = view.photo.0 as f32 / view.photo.1.max(1) as f32;
    let height = (width / ratio).min(300.0);
    let (outer, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let rect = fit(outer, ratio);
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(outer, radius, p.field);
    match view.preview {
        Some(t) => {
            ui.painter().image(
                t.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                widgets::PICTURE_TINT,
            );
        }
        None => {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                aurora_i18n::tr!("photo-preview-pending"),
                egui::FontId::proportional(12.0),
                p.muted,
            );
        }
    }
    guide_lines(ui.painter(), rect, s.guide, p.ink.gamma_multiply(0.55));
    // the size badge
    let badge = match (&view.email, &view.inventory, &view.profile) {
        (Some(mail), _, _) => format!("{} × {} · JPEG", mail.size.0, mail.size.1),
        (None, _, Some(prof)) => format!("{} × {} · PNG", prof.size.0, prof.size.1),
        (None, Some(inv), None) => aurora_i18n::tr!("photo-texture-size", width = inv.texture.0, height = inv.texture.1).to_string(),
        (None, None, None) => format!("{} × {} · {}", view.photo.0, view.photo.1, s.format.label()),
    };
    let galley = ui.painter().layout_no_wrap(badge, egui::FontId::proportional(11.0), p.ink);
    let badge_rect = Rect::from_min_size(
        rect.right_bottom() - galley.size() - Vec2::new(14.0, 10.0),
        galley.size() + Vec2::new(10.0, 4.0),
    );
    ui.painter().rect_filled(badge_rect, radius, p.navy.gamma_multiply(0.72));
    ui.painter().galley(badge_rect.min + Vec2::new(5.0, 2.0), galley, p.ink);
    // the refresh button
    let button = Rect::from_min_size(rect.left_bottom() + Vec2::new(6.0, -28.0), Vec2::splat(22.0));
    let resp = ui.interact(button, ui.scope_id().with("photo_refresh"), Sense::click());
    let fill = if resp.hovered() { p.raised } else { p.navy.gamma_multiply(0.72) };
    ui.painter().rect_filled(button, radius, fill);
    if let Some(t) = super::icons::global("refresh") {
        ui.painter().image(
            t.id(),
            Rect::from_center_size(button.center(), Vec2::splat(14.0)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            p.ink,
        );
    }
    resp.on_hover_text(aurora_i18n::tr!("photo-refresh")).clicked()
}

/// The latest photos and "Open the folder": the session's reel once it
/// has a photo (its stack, the older ones after it; a click opens the
/// quick view), the folder's latest before that and in the Legacy style.
fn gallery(ui: &mut egui::Ui, p: &Palette, view: &View, out: &mut Vec<Action>) {
    ui.add_space(2.0);
    if let Some(reel) = view.reel.filter(|r| !r.photos.is_empty()) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mut asked = Vec::new();
            let stack = crate::ui::photo_reel::stack(ui, p, &reel, 34.0, reel.photos.len());
            if stack.clicked() {
                asked.push(crate::ui::photo_reel::ReelAction::Show(reel.photos[0].id));
            }
            // the room left of the folder's button
            let width = ui.available_width() - 30.0 - ui.spacing().item_spacing.x;
            crate::ui::photo_reel::strip(ui, p, &reel, 1, width, &mut asked);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::action_button(ui, p, "folder-open-filled", "", ActionKind::Flat, Vec2::new(30.0, 26.0))
                    .on_hover_text(aurora_i18n::tr!("photo-open-folder"))
                    .clicked()
                {
                    out.push(Action::OpenFolder);
                }
            });
            out.extend(asked.into_iter().map(Action::Reel));
        });
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let radius = ui.visuals().window_corner_radius;
        for (path, tex) in view.gallery {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(54.0, 34.0), Sense::click());
            // the middle of the photo, filling the thumbnail
            crate::ui::photo_reel::picture(ui.painter(), p, rect, radius, tex.as_ref());
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if resp.on_hover_text(name).clicked() {
                out.push(Action::OpenPhoto(path.clone()));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::action_button(
                ui,
                p,
                "folder-open-filled",
                aurora_i18n::tr!("photo-open-folder"),
                ActionKind::Flat,
                Vec2::new(0.0, 26.0),
            )
            .clicked()
            {
                out.push(Action::OpenFolder);
            }
        });
    });
}

/// The focal length slider and presets (mm, full frame) on the camera's
/// field of view; true when it changed.
fn focal(ui: &mut egui::Ui, p: &Palette, fov: &mut f32, default_fov: f32) -> bool {
    let mut changed = false;
    let mut mm = crate::snapshot::focal_of_fov(*fov).clamp(*FOCAL_RANGE.start(), *FOCAL_RANGE.end());
    ui.horizontal(|ui| {
        ui.label(RichText::new(aurora_i18n::tr!("photo-focal")).color(p.ink))
            .on_hover_text(aurora_i18n::tr!("photo-focal-hint"));
        ui.spacing_mut().slider_width = 110.0;
        if ui
            .add(
                // clamped and rounded only when the user moves it: egui's
                // default rounds the shown value back into `mm` (60° is
                // 20.8 mm, shown 21), which changed the view on opening
                egui::Slider::new(&mut mm, FOCAL_RANGE)
                    .logarithmic(true)
                    .suffix(" mm")
                    .fixed_decimals(0)
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            *fov = crate::snapshot::fov_of_focal(mm);
            changed = true;
        }
        if widgets::icon_button(
            ui,
            p,
            "restore",
            aurora_i18n::tr!("photo-focal-reset"),
            (*fov - default_fov).abs() > 1e-3,
        ) {
            *fov = default_fov;
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for preset in FOCAL_PRESETS {
            let on = (mm - preset).abs() < 0.5;
            if chip(ui, p, &format!("{preset:.0}"), None, on, true).clicked() {
                *fov = crate::snapshot::fov_of_focal(preset);
                changed = true;
            }
        }
    });
    changed
}

/// Under the free camera's switch: the avatar stays, and what brings the
/// camera back, its key drawn as a keycap in the sentence.
/// The drawer says the key alone, the rest in its tooltip.
fn free_camera_hint(ui: &mut egui::Ui, p: &Palette, key: Option<&crate::keybinds::Binding>, look: Look) {
    const MARK: &str = "\u{1}";
    let text = match (look, key) {
        (Look::Window, _) => aurora_i18n::tr!("photo-free-camera-hint", key = MARK),
        (Look::Drawer, Some(_)) => aurora_i18n::tr!("photo-free-camera-short", key = MARK),
        // (no key: nothing to say in the drawer)
        (Look::Drawer, None) => return,
    };
    let (before, after) = text.split_once(MARK).unwrap_or((text.as_str(), ""));
    let style = |t: &str| RichText::new(t).size(11.0).color(p.muted);
    let line = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(style(before.trim_end()));
        if let Some(b) = key {
            let caps = widgets::keycap::caps(ui, b, p.panel);
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(widgets::keycap::row_width(&caps), widgets::keycap::HEIGHT),
                Sense::hover(),
            );
            widgets::keycap::paint_row(ui, p, &caps, egui::pos2(rect.left(), rect.center().y), p.panel);
        }
        ui.label(style(after.trim_start()));
    });
    if let (Look::Drawer, Some(key)) = (look, key) {
        line.response
            .on_hover_text(aurora_i18n::tr!("photo-free-camera-hint", key = key.label()));
    }
}

fn section(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        icon_image(ui, icon, 14.0, p.violet_light);
        ui.label(RichText::new(title).size(12.5).strong().color(p.ink));
    });
}

fn icon_image(ui: &mut egui::Ui, icon: &str, side: f32, tint: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    if let Some(t) = super::icons::global(icon) {
        ui.painter()
            .image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
    }
}

/// The photo's order of the transparent surfaces, over Preferences' own
/// while the window is open (`snapshot::quality::photo_order`): the ones a
/// photo is drawn in (`BlendMethod::for_photo`). Held while a photo is made
/// (`busy`): its parts would not match.
fn order_row(ui: &mut egui::Ui, p: &Palette, look: Look, order: &mut crate::graphics_presets::BlendMethod, busy: bool) {
    use aurora_i18n::tr;
    use widgets::ChoiceList as _;
    let hint = Hint {
        short: tr!("photo-blend-order-short"),
        long: tr!("photo-blend-order-hint"),
    };
    setting(ui, p, look, tr!("photo-blend-order"), Some(hint), |ui| {
        ui.add_enabled_ui(!busy, |ui| {
            let methods = super::options::blend_methods();
            let methods = methods.iter().filter(|(method, _)| method.for_photo() == *method);
            let chosen = order.for_photo();
            let shown = methods
                .clone()
                .find(|(method, _)| *method == chosen)
                .map_or("", |(_, label)| *label);
            egui::ComboBox::from_id_salt("photo blend order")
                .width(ORDER_WIDTH)
                .selected_text(shown)
                .truncate()
                .show_choices(ui, |ui| {
                    for (method, label) in methods {
                        widgets::choice_value(ui, order, *method, *label);
                    }
                });
        });
    });
}

/// The file rows of the Disk destination, under the destination rather
/// than in a section of their own at the end of the settings (#5870): the
/// folder and name options sit with saving to the computer, as in
/// Firestorm's panel_snapshot_local.xml ("Persist location and filename",
/// "Include date/time in filename"). The folder's own row, with Change… and
/// Open the folder, is Aurora's: Firestorm asks for it in Save As….
/// Alchemy keeps the Second Life viewer's panel_snapshot_local.xml, without
/// these two options: Firestorm followed.
/// `names`: the file name and the date in it, which the 360° image does not
/// take (`app::capture_360`, the region and the time).
fn file_rows(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, view: &View, look: Look, names: bool, out: &mut Vec<Action>) {
    let buttons = |ui: &mut egui::Ui| {
        if widgets::action_button(ui, p, "folder-open-filled", "", ActionKind::Flat, Vec2::new(30.0, 26.0))
            .on_hover_text(aurora_i18n::tr!("photo-open-folder"))
            .clicked()
        {
            out.push(Action::OpenFolder);
        }
        if widgets::flat_button(ui, p, aurora_i18n::tr!("photo-folder-change")).clicked() {
            out.push(Action::ChooseFolder);
        }
    };
    let folder = aurora_i18n::tr!("photo-folder");
    match look {
        Look::Window => row(ui, p, folder, Some(view.folder), buttons),
        // (the path on a line of its own: its tooltip has the whole of it
        // when it is cut)
        Look::Drawer => {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                setting(ui, p, look, folder, None, buttons);
                ui.add(egui::Label::new(RichText::new(view.folder).size(11.0).color(p.muted)).truncate());
            });
        }
    }
    switch_setting(ui, p, look, aurora_i18n::tr!("photo-remember-folder"), None, |ui| {
        widgets::switch(ui, p, &mut s.remember_folder);
    });
    if !names {
        return;
    }
    setting(ui, p, look, aurora_i18n::tr!("photo-base-name"), None, |ui| {
        ui.add(egui::TextEdit::singleline(&mut s.base_name).desired_width(150.0));
    });
    switch_setting(ui, p, look, aurora_i18n::tr!("photo-timestamp"), None, |ui| {
        widgets::switch(ui, p, &mut s.timestamp_names);
    });
}

/// A setting of the photo: a `row` in the window, a `level_row` in the drawer.
fn setting(ui: &mut egui::Ui, p: &Palette, look: Look, label: &str, hint: Option<Hint>, control: impl FnOnce(&mut egui::Ui)) {
    setting_dyn(ui, p, look, (label, LEVEL_LABEL), hint, &mut widgets::dyn_once(control));
}

/// A `setting` whose control is a switch, which leaves its explanation most
/// of the drawer's row.
fn switch_setting(ui: &mut egui::Ui, p: &Palette, look: Look, label: &str, hint: Option<Hint>, control: impl FnOnce(&mut egui::Ui)) {
    setting_dyn(ui, p, look, (label, LEVEL_SWITCH), hint, &mut widgets::dyn_once(control));
}

/// The slider of a `setting` out of a hundred. In the drawer its value comes
/// after its rail, as on the lens' rows.
fn percent_slider(ui: &mut egui::Ui, look: Look, slider: egui::Slider) {
    match look {
        Look::Window => {
            ui.spacing_mut().slider_width = 130.0;
            ui.add(slider);
        }
        Look::Drawer => {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().interact_size.x = 70.0;
                ui.spacing_mut().slider_width = (ui.available_width() - 82.0).max(60.0);
                ui.add(slider);
            });
        }
    }
}

fn setting_dyn(
    ui: &mut egui::Ui,
    p: &Palette,
    look: Look,
    (label, share): (&str, f32),
    hint: Option<Hint>,
    control: &mut dyn FnMut(&mut egui::Ui),
) {
    if look == Look::Window {
        row(ui, p, label, hint.map(|h| h.long), |ui| control(ui));
        return;
    }
    let (at, _) = level_row_dyn(ui, p, label, hint.map(|h| h.short), share, control);
    if let Some(h) = hint.filter(|h| h.short != h.long) {
        // (greyed too: it says what the setting is for)
        ui.interact(at, ui.scope_id().with(("photo_setting", label)), Sense::hover())
            .on_hover_text(h.long)
            .on_disabled_hover_text(h.long);
    }
}

/// A setting: its label (and a hint under it) on the left, its control on
/// the right.
pub(crate) fn row(ui: &mut egui::Ui, p: &Palette, label: &str, hint: Option<&str>, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let width = ui.available_width();
        ui.vertical(|ui| {
            ui.set_width(width * 0.55);
            ui.label(RichText::new(label).color(p.ink));
            if let Some(h) = hint {
                ui.add(egui::Label::new(RichText::new(h).size(11.0).color(p.muted)).wrap());
            }
        });
        // (a long hint: the control stays next to its label)
        let align = if hint.is_some() { egui::Align::Min } else { egui::Align::Center };
        ui.with_layout(egui::Layout::right_to_left(align), control);
    });
}

/// The part of a `level_row` its label takes.
const LEVEL_LABEL: f32 = 0.42;
/// The same beside a switch.
const LEVEL_SWITCH: f32 = 0.8;

/// A row of the viewfinder's Light panel: its label (and a hint under it),
/// level with its control on the right. `row`, which other windows share,
/// hangs its label from the top instead. Where the label and the control are.
pub(crate) fn level_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
    control: impl FnOnce(&mut egui::Ui),
) -> (Rect, Rect) {
    level_row_dyn(ui, p, label, hint, LEVEL_LABEL, &mut widgets::dyn_once(control))
}

/// A `level_row` whose control is `tall` points high, past a line of text.
pub(crate) fn tall_level_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
    tall: f32,
    control: impl FnOnce(&mut egui::Ui),
) -> (Rect, Rect) {
    ui.scope(|ui| {
        let line = &mut ui.spacing_mut().interact_size.y;
        *line = line.max(tall);
        level_row(ui, p, label, hint, control)
    })
    .inner
}

/// A `level_row` of a switch, small enough to leave its hint most of the row.
pub(crate) fn level_switch(ui: &mut egui::Ui, p: &Palette, label: &str, hint: &str, on: &mut bool) {
    level_row_dyn(ui, p, label, Some(hint), LEVEL_SWITCH, &mut |ui| {
        let switch = widgets::switch(ui, p, on);
        let (enabled, on) = (ui.is_enabled(), *on);
        switch.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, on, label));
    });
}

fn level_row_dyn(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
    share: f32,
    control: &mut dyn FnMut(&mut egui::Ui),
) -> (Rect, Rect) {
    let width = ui.available_width();
    let label_w = width * share;
    let hint = hint.map(|h| {
        ui.painter()
            .layout(h.to_owned(), egui::FontId::proportional(11.0), p.muted, label_w)
    });
    let line = ui.text_style_height(&egui::TextStyle::Body);
    // egui lines up what follows with the row's height, not what is laid
    // already: the row is as tall as its tallest part from the start
    let button = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    let block = line + hint.as_ref().map_or(0.0, |g| g.size().y);
    let height = block.max(button).max(ui.spacing().interact_size.y).max(24.0);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(Vec2::new(width, height), layout, |ui| {
        ui.set_min_height(height);
        let block = Vec2::new(label_w, block);
        let shown = ui.allocate_ui_with_layout(block, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_size(block);
            ui.spacing_mut().item_spacing.y = 0.0;
            let text = widgets::elided_label(ui, RichText::new(label).color(p.ink), label_w);
            ui.add(text);
            if let Some(hint) = hint {
                ui.label(hint);
            }
        });
        // (with larger text a slider's value is taller than its rail: they
        // share the line from the start, or the value hangs under it)
        ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.max(button);
        let control = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| control(ui));
        (shown.response.rect, control.response.rect)
    })
    .inner
}

/// How wide `chip` draws these texts.
pub(crate) fn chip_width(ui: &egui::Ui, label: &str, sub: Option<&str>) -> f32 {
    let width = |text: &str, size: f32| {
        let font = egui::FontId::proportional(size);
        ui.painter().layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER).size().x
    };
    width(label, 12.0) + sub.map_or(0.0, |t| width(t, 10.0) + 4.0) + 16.0
}

/// A choice among several shown side by side: the accent when chosen.
pub(crate) fn chip(ui: &mut egui::Ui, p: &Palette, label: &str, sub: Option<&str>, on: bool, enabled: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.0);
    let main = ui.painter().layout_no_wrap(label.to_owned(), font, p.ink);
    let sub = sub.map(|t| ui.painter().layout_no_wrap(t.to_owned(), egui::FontId::proportional(10.0), p.ink));
    let width = main.size().x + sub.as_ref().map_or(0.0, |g| g.size().x + 4.0) + 16.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = match (on, resp.hovered() && enabled) {
        (true, _) if !enabled => p.violet.gamma_multiply(0.3),
        (true, _) => p.violet,
        (false, true) => p.raised,
        (false, false) => p.bar,
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, fill);
    let text = if on && enabled {
        p.on_accent
    } else if enabled {
        p.muted
    } else {
        p.muted_dim
    };
    let mut x = rect.left() + 8.0;
    let main_w = main.size().x;
    let at = crate::ui::widgets::row_text_origin(ui.painter(), &main, x, rect.center().y);
    if enabled {
        ui.painter().galley(at, main, if on { text } else { p.ink });
    } else {
        ui.painter().galley_with_override_text_color(at, main, text);
    }
    x += main_w + 4.0;
    if let Some(g) = sub {
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, x, rect.center().y);
        if enabled {
            ui.painter().galley(at, g, text.gamma_multiply(0.8));
        } else {
            ui.painter().galley_with_override_text_color(at, g, text);
        }
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, label));
    resp
}

/// The round shutter button of the full-frame strip.
fn shutter(ui: &mut egui::Ui, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let c = rect.center();
    ui.painter().circle_filled(c, 21.0, p.violet.gamma_multiply(0.35));
    ui.painter()
        .circle_filled(c, 18.0, if resp.hovered() { p.violet_light } else { p.violet });
    if let Some(t) = super::icons::global("camera-filled") {
        ui.painter().image(
            t.id(),
            Rect::from_center_size(c, Vec2::splat(20.0)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            p.on_accent,
        );
    }
    resp.on_hover_text(aurora_i18n::tr!("photo-take"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 360° format leaves the profile and the postcard (no panorama) for
    /// the disk, gives the destination back, and lets a held photo go.
    #[test]
    fn the_360_format_takes_the_disk_and_gives_the_destination_back() {
        for destination in [Destination::Profile, Destination::Email] {
            let mut ui = SnapshotUi {
                destination,
                ..Default::default()
            };
            assert!(!ui.set_pano(true));
            assert_eq!(ui.destination, Destination::Disk);
            assert!(!ui.set_pano(true), "already on: nothing changes");
            ui.set_pano(false);
            assert_eq!(ui.destination, destination);
        }
        // the inventory is kept, and a frozen photo is released (true)
        let mut ui = SnapshotUi {
            destination: Destination::Inventory,
            freeze: true,
            ..Default::default()
        };
        assert!(ui.set_pano(true));
        assert!(!ui.freeze);
        assert_eq!(ui.destination, Destination::Inventory);
        ui.set_pano(false);
        assert_eq!(ui.destination, Destination::Inventory);
    }

    fn exposed_ui() -> SnapshotUi {
        use crate::snapshot::strobe::{Moment, Recording};
        let mut ui = SnapshotUi::default();
        ui.painting.begin(Default::default(), glam::DVec3::ZERO, glam::DVec3::X);
        ui.painting.end();
        let mut recording = Recording::new(&[uuid::Uuid::from_u128(1)]);
        for k in 0..30 {
            recording.add(Moment {
                at: std::time::Duration::from_millis(40 * k),
                figures: Vec::new(),
            });
        }
        ui.strobe.set(recording);
        ui
    }

    /// A painting around a podium means nothing in a street, nor the other way
    /// round.
    #[test]
    fn each_stage_keeps_its_own() {
        let mut ui = exposed_ui();
        let has = |ui: &SnapshotUi| (ui.painting.strokes().len(), ui.strobe.recording().is_some());
        assert_eq!(has(&ui), (1, true));
        assert!(!ui.show_exposed(false), "it is the world's");
        assert!(ui.show_exposed(true));
        assert_eq!(has(&ui), (0, false), "the Studio has none yet");
        for _ in 0..2 {
            ui.painting.begin(Default::default(), glam::DVec3::ZERO, glam::DVec3::X);
            ui.painting.end();
        }
        assert!(!ui.show_exposed(true));
        assert_eq!(has(&ui), (2, false));
        assert!(ui.show_exposed(false));
        assert_eq!(has(&ui), (1, true), "the world's are back");
        assert!(ui.show_exposed(true));
        assert_eq!(has(&ui), (2, false));
    }

    #[test]
    fn a_teleport_forgets_both() {
        for studio in [false, true] {
            let mut ui = exposed_ui();
            ui.show_exposed(true);
            ui.painting.begin(Default::default(), glam::DVec3::ZERO, glam::DVec3::X);
            ui.painting.end();
            ui.show_exposed(studio);
            ui.forget_exposed();
            for studio in [studio, !studio] {
                ui.show_exposed(studio);
                assert!(ui.painting.strokes().is_empty() && !ui.painting.can_undo() && !ui.painting.can_redo());
                assert!(ui.strobe.recording().is_none());
            }
        }
    }

    /// The places of a recording are those of the region it was made in.
    #[test]
    fn another_region_forgets_the_recordings_of_both_stages() {
        let mut ui = exposed_ui();
        ui.show_exposed(true);
        ui.strobe = exposed_ui().strobe;
        ui.forget_recordings();
        assert!(ui.strobe.recording().is_none());
        ui.show_exposed(false);
        assert!(ui.strobe.recording().is_none());
        assert_eq!(ui.painting.strokes().len(), 1);
    }

    fn test_view<'a>(catalog: &'a crate::world::env_select::SettingsCatalog) -> View<'a> {
        View {
            viewfinder: false,
            window: (1280, 720),
            photo: (1280, 720),
            tiles: 1,
            preview: None,
            busy: None,
            message: None,
            message_seq: 0,
            last_saved: None,
            gallery: &[],
            reel: None,
            folder: "",
            inventory: None,
            item_saved: false,
            notice: false,
            refusal: false,
            profile: None,
            profile_posted: false,
            email: None,
            exposure: 0.0,
            shadow_quality: 0,
            ambient_occlusion: 0,
            quality_boost: false,
            hdr: true,
            shadows: ShadowView {
                softness: 0.25,
                intensity: 1.0,
                soft: false,
            },
            lens: LensView {
                max_coc: 10.0,
                quality: 0.7,
                through: None,
            },
            env: EnvView {
                catalog,
                own: crate::world::eep_env::LocalView::SHARED,
                sun: (0.0, 45.0),
                locked: false,
                loading: false,
            },
            back_key: None,
            free_refused: false,
            quality_reduced: false,
            pano: None,
        }
    }

    /// The viewfinder's drawer in the 360° format (its settings, the
    /// panorama above them, the shutter's row under them) keeps its size at
    /// every scale; hosted in a window here, which measures it.
    #[test]
    fn the_viewfinder_drawer_in_360_keeps_its_size() {
        widgets::steady_tests::assert_window_steady(
            "drawer-360-test",
            &[Vec2::new(384.0, 640.0)],
            aurora_i18n::tr!("photo-take"),
            || {
                let mut ui = SnapshotUi::default();
                ui.set_pano(true);
                (ui, Settings::default(), crate::camera::DEFAULT_FOV)
            },
            |(panel, settings, fov), ctx, p| {
                let catalog = crate::world::env_select::SettingsCatalog::default();
                let view = test_view(&catalog);
                let mut open = true;
                Floater::new("drawer-360-test", "Drawer", Pos2::new(40.0, 40.0), Vec2::new(384.0, 640.0))
                    .fixed()
                    .auto_height()
                    .show(ctx, p, &mut open, |ui| {
                        ui.set_width(super::super::viewfinder::side_panel::WIDTH);
                        let screen = ui.ctx().content_rect();
                        let mut out = Vec::new();
                        panel.drawer(ui, p, settings, fov, crate::camera::DEFAULT_FOV, &view, screen, &mut out);
                    });
            },
        );
    }

    /// The first place along the row labelled `label` where a click changes
    /// `start`, and what it makes of it (None: nowhere).
    fn click_along(label: &str, start: &crate::dof::PhotoDof, base: LensView) -> Option<crate::dof::PhotoDof> {
        clicks_along(label, start, base).into_iter().find(|d| d != start)
    }

    /// What a click makes of `start` at each place along the row labelled
    /// `label` of the depth of field's rows.
    fn clicks_along(label: &str, start: &crate::dof::PhotoDof, base: LensView) -> Vec<crate::dof::PhotoDof> {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let mut out = Vec::new();
        for x in (8..(WIDTH as i32 - 36)).step_by(6) {
            let mut d = start.clone();
            let mut frames = Frames::new();
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(WIDTH - 36.0);
                dof_rows(ui, &p, &mut d, base, Look::Window);
            };
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let Some(row) = texts.iter().find(|t| t.source == label).map(|t| t.rect) else {
                panic!("no row labelled {label}");
            };
            frames.click(egui::pos2(x as f32, row.center().y), &mut draw);
            out.push(d);
        }
        out
    }

    /// The switch of the true lens, on and off again; with one, the largest blur is let
    /// be (it has none) unless the photo has the quick blur all the same.
    #[test]
    fn a_true_lens_has_no_largest_blur() {
        use crate::snapshot::true_lens::{Here, Why};
        let mut base = LensView {
            max_coc: 10.0,
            quality: 0.7,
            through: None,
        };
        let start = crate::dof::PhotoDof {
            enabled: true,
            ..Default::default()
        };
        let switch = aurora_i18n::tr!("photo-true-lens");
        let on = click_along(switch, &start, base).expect("a switch");
        assert_eq!(
            on,
            crate::dof::PhotoDof {
                true_lens: true,
                ..start.clone()
            }
        );
        base.through = Some(Here::default());
        assert_eq!(click_along(switch, &on, base), Some(start.clone()));
        let largest = aurora_i18n::tr!("ui-options-dof-max-blur");
        assert_eq!(click_along(largest, &on, base), None);
        base.through = Some(Here {
            why: Some(Why::Effect),
            ..Default::default()
        });
        assert!(click_along(largest, &on, base).is_some());
    }

    /// The photo window's depth of field has the largest blur and the
    /// quality: Preferences' until moved, then the photo's own, and
    /// Preferences' again from the button beside each.
    #[test]
    fn the_largest_blur_and_the_quality_are_the_photos_once_moved() {
        use crate::dof::PhotoDof;
        let base = LensView {
            max_coc: 10.0,
            quality: 0.7,
            through: None,
        };
        let start = PhotoDof::default();
        let blur = aurora_i18n::tr!("ui-options-dof-max-blur");
        let moved = click_along(blur, &start, base).expect("the largest blur is changed by a click on its row");
        let own = moved.max_coc.expect("the photo's own blur");
        assert!((1.0..=64.0).contains(&own) && own != base.max_coc);
        assert_eq!(
            PhotoDof {
                max_coc: None,
                ..moved.clone()
            },
            start,
            "only the largest blur"
        );
        assert!(
            clicks_along(blur, &moved, base).contains(&start),
            "a button gives Preferences' blur back"
        );

        let quality = aurora_i18n::tr!("ui-options-dof-quality");
        let moved = click_along(quality, &start, base).expect("the quality is changed by a click on its row");
        let own = moved.quality.expect("the photo's own quality");
        assert!((0.25..=1.0).contains(&own) && own != base.quality);
        assert_eq!(
            PhotoDof {
                quality: None,
                ..moved.clone()
            },
            start,
            "only the quality"
        );
        assert!(
            clicks_along(quality, &moved, base).contains(&start),
            "a button gives Preferences' quality back"
        );
    }

    /// The aperture's slider reaches the whole lens, f/0.5 to f/128.
    #[test]
    fn the_aperture_slider_reaches_both_ends_of_the_lens() {
        let base = LensView {
            max_coc: 10.0,
            quality: 0.7,
            through: None,
        };
        let start = crate::dof::PhotoDof::default();
        let all: Vec<f32> = clicks_along(aurora_i18n::tr!("photo-dof-aperture"), &start, base)
            .iter()
            .map(|d| d.f_number)
            .collect();
        assert!(all.iter().any(|f| *f < 0.7), "wide open: {all:?}");
        assert!(all.iter().any(|f| *f > 90.0), "closed down: {all:?}");
    }

    /// The bokeh's rows: each changes its own value only, and the shape goes
    /// from round to nine sides.
    #[test]
    fn the_bokeh_rows_change_the_photos_lens() {
        use crate::dof::{Bokeh, PhotoDof};
        let base = LensView {
            max_coc: 10.0,
            quality: 0.7,
            through: None,
        };
        let start = PhotoDof::default();
        let made = |label: &str| -> Vec<Bokeh> {
            let all = clicks_along(label, &start, base);
            for d in &all {
                let rest = PhotoDof {
                    bokeh: start.bokeh,
                    ..d.clone()
                };
                assert_eq!(rest, start, "{label}: only the bokeh");
            }
            all.into_iter().map(|d| d.bokeh).collect()
        };
        let highlights = made(aurora_i18n::tr!("photo-dof-highlights"));
        assert!(highlights.iter().any(|b| b.highlights > 80), "{highlights:?}");
        assert!(highlights.iter().all(|b| (b.sides, b.rim) == (0, 0)));
        let shapes = made(aurora_i18n::tr!("photo-dof-shape"));
        for sides in Bokeh::SIDES {
            assert!(shapes.iter().any(|b| b.sides == sides), "no {sides} sides: {shapes:?}");
        }
        let rims = made(aurora_i18n::tr!("photo-dof-rim"));
        assert!(rims.iter().any(|b| b.rim < -60) && rims.iter().any(|b| b.rim > 60), "{rims:?}");
    }

    /// Showing the lens changes none of its values, whatever they are (a
    /// slider rounds only what the user moves).
    #[test]
    fn showing_the_lens_leaves_it_alone() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let odd = crate::dof::PhotoDof {
            f_number: 0.5637,
            distance: 3.3333,
            focus: crate::dof::PhotoFocus::Manual,
            max_coc: Some(33.337),
            quality: Some(0.3333),
            bokeh: crate::dof::Bokeh {
                highlights: 37,
                sides: 7,
                rim: -21,
            },
            ..Default::default()
        };
        for start in [odd, Default::default()] {
            let mut d = start.clone();
            let mut frames = Frames::new();
            for _ in 0..3 {
                frames.run(Vec::new(), |ui| {
                    ui.set_width(WIDTH - 36.0);
                    let base = LensView {
                        max_coc: 12.345,
                        quality: 0.6789,
                        through: None,
                    };
                    dof_rows(ui, &p, &mut d, base, Look::Window);
                });
            }
            assert_eq!(d, start);
        }
    }

    /// The photo window in its 360° format keeps its size at every scale, in
    /// both styles, with its shutter inside it.
    #[test]
    fn the_360_photo_window_keeps_its_size_in_both_styles() {
        for (id, classic, size) in [
            (WINDOW, false, Vec2::new(WIDTH, 640.0)),
            (
                CLASSIC_WINDOW,
                true,
                Vec2::new(WIDTH + CLASSIC_PREVIEW + 8.0, CLASSIC_PREVIEW + 160.0),
            ),
        ] {
            widgets::steady_tests::assert_window_steady(
                id,
                &[size],
                aurora_i18n::tr!("photo-take"),
                || {
                    let mut ui = SnapshotUi::default();
                    ui.set_pano(true);
                    (ui, Settings::default(), crate::camera::DEFAULT_FOV)
                },
                |(ui, settings, fov), ctx, p| {
                    let catalog = crate::world::env_select::SettingsCatalog::default();
                    let view = test_view(&catalog);
                    ui.show(ctx, p, &mut true, settings, fov, crate::camera::DEFAULT_FOV, &view, classic);
                },
            );
        }
    }

    /// The texts painted by the photo window's shutter row and its line.
    fn actions_texts(view: &View) -> Vec<String> {
        let (galleys, _) = actions_galleys(view);
        galleys.iter().map(|galley| galley.text().to_owned()).collect()
    }

    /// The same as laid out, with the palette they are painted in.
    fn actions_galleys(view: &View) -> (Vec<std::sync::Arc<egui::Galley>>, Palette) {
        fn texts(shape: &egui::Shape, out: &mut Vec<std::sync::Arc<egui::Galley>>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut panel = SnapshotUi::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(WIDTH);
            panel.actions(ui, &p, view, &mut Vec::new());
        });
        output.textures_delta.clear();
        let mut out = Vec::new();
        output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut out));
        (out, p)
    }

    /// A refusal is read whole, on several rows, in the warning colour; a
    /// result keeps its one row in the success one.
    #[test]
    fn a_refusal_wraps_in_the_warning_colour() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let title = aurora_i18n::tr!("photo-folder-dialog");
        // said twice: longer than a row in every language
        let refusal = aurora_i18n::tr!("photo-dialog-already-open", dialog = title);
        let message = (format!("{refusal} {refusal}"), false);
        let drawn = |refusal: bool| {
            let view = View {
                message: Some(&message),
                notice: true,
                refusal,
                ..test_view(&catalog)
            };
            let (galleys, p) = actions_galleys(&view);
            let line = galleys.iter().find(|galley| galley.text() == message.0).expect("the line is drawn");
            (line.elided, line.rows.len() > 1, line.job.sections[0].format.color, p)
        };
        let (cut, wrapped, color, p) = drawn(true);
        assert!(!cut && wrapped, "never cut");
        assert_eq!(color, p.warn);
        let (_, wrapped, color, p) = drawn(false);
        assert!(!wrapped, "a result has one row");
        assert_eq!(color, p.success);
    }

    /// A click refused while a photo is sent says so under the progress
    /// (both window styles draw this row); the outcome of an earlier photo
    /// is not said there.
    #[test]
    fn a_refusal_shows_under_the_progress_and_an_earlier_outcome_does_not() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let message = ("the line".to_owned(), false);
        let said = |busy: bool, notice: bool| {
            let view = View {
                busy: busy.then(|| (0.5, "sending".to_owned())),
                message: Some(&message),
                notice,
                ..test_view(&catalog)
            };
            actions_texts(&view).iter().any(|text| text == "the line")
        };
        assert!(said(true, true), "a refusal during the progress");
        assert!(!said(true, false), "an earlier outcome during the progress");
        assert!(said(false, true) && said(false, false), "nothing in progress");
    }

    /// A result has its action beside it (Show in inventory, View, Open);
    /// a refusal said in its place offers none, and the result that comes
    /// back once it ends has it again.
    #[test]
    fn a_result_shows_its_action_and_a_refusal_none() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let message = ("the line".to_owned(), false);
        let photo = std::path::Path::new("photo.png");
        let labels = [
            aurora_i18n::tr!("photo-show-in-inventory"),
            aurora_i18n::tr!("photo-profile-show"),
            aurora_i18n::tr!("photo-open"),
        ];
        let shown = |item_saved: bool, profile_posted: bool, notice: bool| {
            let view = View {
                message: Some(&message),
                last_saved: Some(photo),
                item_saved,
                profile_posted,
                notice,
                ..test_view(&catalog)
            };
            let texts = actions_texts(&view);
            assert!(texts.iter().any(|text| text == "the line"));
            labels.map(|label| texts.iter().filter(|text| *text == label).count())
        };
        for (item, profile, action) in [(true, false, 0), (false, true, 1), (false, false, 2)] {
            // the action alone (the first two have one name in some languages)
            let alone = labels.map(|label| usize::from(label == labels[action]));
            assert_eq!(shown(item, profile, false), alone, "a result");
            assert_eq!(shown(item, profile, true), [0; 3], "a refusal");
        }
    }

    #[test]
    fn a_sun_value_differs_past_its_shown_degree_and_azimuths_wrap() {
        assert!(!sun_differs(120.3, 120.0, true));
        assert!(sun_differs(121.0, 120.0, true));
        assert!(!sun_differs(359.8, 0.1, true), "across north");
        assert!(sun_differs(359.8, 0.1, false));
        assert!(sun_differs(-10.0, 10.0, false));
    }

    #[test]
    fn the_photo_fits_the_screen_and_the_rest_is_masked() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let frame = fit(screen, 4.0 / 5.0);
        assert!((frame.height() - 900.0).abs() < 0.01);
        assert!((frame.width() - 720.0).abs() < 0.01);
        assert!((frame.center().x - 800.0).abs() < 0.01);
        let bands = outside(screen, frame);
        assert_eq!(bands.len(), 2);
        let masked: f32 = bands.iter().map(|r| r.area()).sum();
        assert!((masked + frame.area() - screen.area()).abs() < 1.0);
        // the screen's own proportions: nothing masked
        assert!(outside(screen, fit(screen, 16.0 / 9.0)).is_empty());
        // wider than the screen: bands above and below
        let wide = fit(screen, 3.0);
        assert_eq!(outside(screen, wide).len(), 2);
    }

    #[test]
    fn showing_the_focal_length_leaves_the_field_of_view_alone() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        // 60° is 20.8 mm: the slider shows 21 mm, and must not write it back
        for start in [crate::camera::DEFAULT_FOV, 0.7, 1.31] {
            let mut fov = start;
            let mut changed = false;
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    changed |= focal(ui, &p, &mut fov, crate::camera::DEFAULT_FOV)
                });
                output.textures_delta.clear();
            }
            assert!(!changed, "opening the window changed the focal length");
            assert_eq!(fov, start);
        }
        // the sky's exposure (1.234 shown 1.23) and its sun (shown in whole
        // degrees) are not taken over either
        let mut light = crate::snapshot::light::PhotoLight::default();
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let env = EnvView {
            catalog: &catalog,
            own: crate::world::eep_env::LocalView::SHARED,
            sun: (123.456, 21.7),
            locked: false,
            loading: false,
        };
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let shadows = ShadowView {
                    softness: 1.0,
                    intensity: 1.0,
                    soft: true,
                };
                light_rows(ui, &p, &mut light, (1.234, true, shadows), &env, None, &mut Vec::new())
            });
            output.textures_delta.clear();
        }
        assert_eq!(light.exposure, None);
        assert_eq!((light.shadow_softness, light.shadow_intensity), (None, None));
        assert!(light.env.is_empty(), "showing the Light section picked {:?}", light.env);
    }

    /// The label of a row of the Light panel stands level with its control,
    /// whatever the control and the text size, and nothing leaves the row.
    #[test]
    fn a_level_rows_label_is_level_with_its_control() {
        for text in [1.0, 2.0] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, text);
            let p = theme.palette();
            let mut rows: Vec<(&str, Rect, Rect, Rect)> = Vec::new();
            for _ in 0..2 {
                rows.clear();
                crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_max_width(328.0);
                    let room = ui.max_rect();
                    let (mut value, mut on) = (0.5_f32, true);
                    let (label, control) = level_row(ui, &p, "Brightness", None, |ui| {
                        ui.spacing_mut().slider_width = 60.0;
                        ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                    });
                    rows.push(("slider", label, control, room));
                    let (label, control) = level_row(ui, &p, "On", None, |ui| {
                        widgets::switch(ui, &p, &mut on);
                    });
                    rows.push(("switch", label, control, room));
                    let (label, control) = level_row(ui, &p, "Type", Some("A hint long enough to take two lines"), |ui| {
                        chip(ui, &p, "Spot", None, true, true);
                    });
                    rows.push(("chips", label, control, room));
                    let (label, control) = tall_level_row(ui, &p, "Texture", Some("Blinds"), 40.0, |ui| {
                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                    });
                    rows.push(("swatch", label, control, room));
                }));
            }
            for (what, label, control, room) in &rows {
                let off = (label.center().y - control.center().y).abs();
                assert!(off <= 1.0, "{what}, text {text}: {label:?} {control:?}");
                assert!(control.right() <= room.right() + 0.5, "{what}, text {text}: {control:?}");
            }
        }
    }

    /// The texts `draw` paints, in a panel as wide as the Light panel.
    fn texts_of(mut draw: impl FnMut(&mut egui::Ui, &Palette)) -> Vec<String> {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 2000.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(360.0);
            draw(ui, &p);
            assert!(ui.min_rect().width() <= 360.5, "{}", ui.min_rect().width());
        });
        output.textures_delta.clear();
        let mut out = Vec::new();
        output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut out));
        out
    }

    fn sky_titles() -> [&'static str; 4] {
        use aurora_i18n::tr;
        [
            tr!("photo-light-group-environment"),
            tr!("photo-light-group-sun"),
            tr!("photo-light-group-shadows"),
            tr!("photo-light-group-scene"),
        ]
    }

    /// Grouped, the Sky page has every row it had, and its titles.
    #[test]
    fn the_sky_page_keeps_every_row() {
        use aurora_i18n::tr;
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let view = test_view(&catalog);
        let mut panel = SnapshotUi::default();
        let drawn = texts_of(|ui, p| panel.light_only(ui, p, &view, &mut Vec::new()));
        let rows = [
            tr!("photo-light-time"),
            tr!("photo-light-time-current"),
            tr!("photo-light-sky"),
            tr!("common-water"),
            tr!("photo-light-day"),
            tr!("photo-light-sun-azimuth"),
            tr!("photo-light-sun-elevation"),
            tr!("ui-options-shadow-quality"),
            tr!("ui-options-ambient-occlusion"),
            tr!("photo-light-exposure"),
            tr!("photo-light-shadow-softness"),
            tr!("photo-light-shadow-intensity"),
            tr!("photo-light-pause-clouds"),
            tr!("photo-light-attached"),
            tr!("photo-light-keep"),
            tr!("common-personal-lighting"),
        ];
        for text in rows.into_iter().chain(sky_titles()) {
            assert!(drawn.iter().any(|t| t == text), "{text} is missing: {drawn:?}");
        }
    }

    /// Phototools shares the environment's rows, without the groups.
    #[test]
    fn phototools_keeps_its_environment_rows() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let view = test_view(&catalog);
        let mut light = crate::snapshot::light::PhotoLight::default();
        let drawn = texts_of(|ui, p| env_rows(ui, p, &mut light, &view.env, false));
        assert!(drawn.iter().any(|t| t == aurora_i18n::tr!("photo-light-sky")));
        for title in sky_titles() {
            assert!(!drawn.iter().any(|t| t == title), "{title}");
        }
    }

    /// The hint of a switch has the width the switch leaves: in the labels'
    /// column it stood four lines high, and the panel with it.
    #[test]
    fn a_switchs_hint_takes_the_width_it_leaves() {
        let mut height = 0.0;
        texts_of(|ui, p| {
            let top = ui.cursor().top();
            level_switch(ui, p, "Clouds", aurora_i18n::tr!("photo-light-pause-clouds-hint"), &mut false);
            height = ui.min_rect().bottom() - top;
        });
        assert!(height < 54.0, "{height}");
    }

    /// What each destination, and the 360° format, show besides the settings.
    fn with_destination<'a>(view: View<'a>, destination: Destination) -> View<'a> {
        let size = (1280, 720);
        match destination {
            Destination::Disk => view,
            Destination::Inventory => View {
                inventory: Some(InventoryView {
                    texture: (512, 512),
                    cost: Some(10),
                    connected: true,
                }),
                ..view
            },
            Destination::Profile => View {
                profile: Some(ProfileView {
                    connected: true,
                    ready: true,
                    size,
                }),
                ..view
            },
            Destination::Email => View {
                email: Some(EmailView {
                    available: true,
                    size,
                    sender: "Nova".into(),
                }),
                ..view
            },
        }
    }

    const DESTINATIONS: [(Destination, bool); 5] = [
        (Destination::Disk, false),
        (Destination::Inventory, false),
        (Destination::Profile, false),
        (Destination::Email, false),
        (Destination::Disk, true),
    ];

    /// The texts of the photo window's settings, in order, down to the
    /// filters' title; true for an explanation.
    fn window_rows(destination: Destination, pano: bool) -> Vec<(bool, String)> {
        use aurora_i18n::tr;
        let label = |text: &str| (false, text.to_owned());
        let hint = |text: &str| (true, text.to_owned());
        let mut rows = vec![label(tr!("photo-section-format")), label(tr!("photo-aspect-window"))];
        rows.extend(["16:9", "3:2", "4:3", "1:1", "4:5", "9:16"].map(label));
        rows.extend([tr!("photo-format-360"), tr!("photo-section-resolution")].map(label));
        match destination {
            Destination::Disk if pano => {
                for (quality, side) in Quality::ALL.into_iter().zip(["512", "2048", "4096", "8192"]) {
                    rows.extend([aurora_i18n::text(quality.label_key()), side].map(label));
                }
                rows.push(label(&tr!("photo-360-output", width = 512, height = 256)));
            }
            Destination::Disk => {
                rows.push(label(tr!("photo-resolution-window")));
                rows.extend(["HD", "1920", "QHD", "2560", "4K", "3840", "5K", "5120", "8K", "7680"].map(label));
                rows.push(label(tr!("photo-resolution-custom")));
                rows.push(label(&tr!("photo-size", width = 1280, height = 720)));
                rows.push(label(tr!("photo-one-pass")));
            }
            Destination::Inventory => {
                rows.extend(["128", "256", "512", "1024", "2048", tr!("photo-resolution-window")].map(label));
                rows.push(label(&tr!("photo-texture-size", width = 512, height = 512)));
            }
            Destination::Profile | Destination::Email => {
                rows.extend(["640", "800", "1024", tr!("photo-resolution-window")].map(label));
                rows.push(label(&tr!("photo-size", width = 1280, height = 720)));
            }
        }
        rows.extend(
            [
                tr!("photo-section-destination"),
                tr!("photo-destination-disk"),
                tr!("photo-destination-inventory"),
                tr!("photo-destination-profile"),
                tr!("photo-destination-email"),
            ]
            .map(label),
        );
        match destination {
            Destination::Disk => {
                rows.push(label(tr!("photo-file-format")));
                if pano {
                    rows.push(label(tr!("photo-360-format")));
                } else {
                    rows.extend(["PNG", "JPEG", "BMP"].map(label));
                }
                rows.extend(
                    [
                        tr!("photo-folder"),
                        FOLDER,
                        tr!("photo-folder-change"),
                        tr!("photo-remember-folder"),
                    ]
                    .map(label),
                );
                if !pano {
                    rows.extend([tr!("photo-base-name"), "Snapshot", tr!("photo-timestamp")].map(label));
                }
            }
            Destination::Inventory => rows.push(label(&tr!("photo-upload-cost", cost = 10))),
            Destination::Profile => rows.extend(
                [
                    tr!("photo-profile-caption"),
                    tr!("photo-profile-caption-hint"),
                    tr!("photo-profile-location"),
                ]
                .map(label),
            ),
            Destination::Email => rows.extend(
                [
                    tr!("photo-email-to"),
                    tr!("photo-email-to-hint"),
                    tr!("photo-email-from"),
                    "Nova",
                    tr!("photo-email-subject"),
                    tr!("photo-email-default-subject"),
                    tr!("photo-email-message"),
                    tr!("photo-email-default-message"),
                    tr!("photo-jpeg-quality"),
                    "75",
                ]
                .map(label),
            ),
        }
        rows.push(label(tr!("photo-section-in-image")));
        // (the order holds in a 360° picture too: over what is greyed there)
        let order = [
            label(tr!("photo-blend-order")),
            hint(tr!("photo-blend-order-hint")),
            label(tr!("ui-options-blend-order-exact")),
        ];
        if pano {
            rows.extend(order.clone());
            rows.extend([tr!("capture-360-hide-avatars"), tr!("photo-not-in-360")].map(label));
        }
        rows.extend([tr!("photo-interface"), tr!("photo-huds")].map(label));
        rows.extend([label(tr!("photo-quality")), hint(tr!("photo-quality-help"))]);
        if !pano {
            rows.extend(order);
        }
        for (name, long) in [
            (tr!("photo-freeze"), tr!("photo-freeze-hint")),
            (tr!("photo-freeze-world"), tr!("photo-freeze-world-hint")),
            (tr!("photo-auto-refresh"), tr!("photo-auto-refresh-hint")),
        ] {
            rows.extend([label(name), hint(long)]);
        }
        rows.extend([tr!("photo-section-camera"), tr!("photo-focal"), "21", " mm"].map(label));
        rows.extend(["24", "35", "50", "85", "135", tr!("photo-free-camera")].map(label));
        let back = tr!("photo-free-camera-hint", key = "\u{1}");
        rows.extend(back.split('\u{1}').map(|part| hint(part.trim())));
        rows.push(label(tr!("photo-free-camera-controls")));
        for (name, long) in [
            (tr!("photo-look-at-camera"), tr!("photo-look-at-camera-hint")),
            (tr!("photo-look-others"), tr!("photo-look-others-hint")),
            (tr!("photo-look-intensity"), tr!("photo-look-intensity-hint")),
        ] {
            rows.extend([label(name), hint(long)]);
        }
        rows.extend(["100", " %", tr!("photo-turn-to-camera"), tr!("photo-sound")].map(label));
        rows.extend([tr!("photo-section-dof"), tr!("photo-dof-enable")].map(label));
        rows.push(hint(tr!("photo-dof-enable-hint")));
        // (the decimal separator is that of the run's language)
        let [aperture, blur, quality] = ["2.8", "10.0", "0.70"].map(aurora_i18n::number_text);
        rows.extend([tr!("photo-dof-aperture"), "f/", &aperture].map(label));
        rows.extend([label(tr!("photo-true-lens")), hint(tr!("photo-true-lens-tip"))]);
        rows.extend([tr!("ui-options-dof-max-blur"), &blur, " px"].map(label));
        rows.extend([tr!("ui-options-dof-quality"), &quality].map(label));
        rows.extend([tr!("photo-dof-focus"), tr!("photo-dof-focus-click"), tr!("photo-dof-focus-pointer")].map(label));
        rows.push(label(tr!("photo-dof-focus-manual")));
        rows.extend([tr!("photo-dof-bokeh"), tr!("photo-dof-highlights"), "0", " %"].map(label));
        rows.extend([tr!("photo-dof-shape"), tr!("photo-dof-shape-round")].map(label));
        rows.extend(["5", "6", "7", "8", "9"].map(label));
        rows.extend([tr!("photo-dof-rim"), "0", " %"].map(label));
        rows.push(label(tr!("photo-looks")));
        rows
    }

    const FOLDER: &str = "Pictures";

    /// `draw`'s texts, without the empty ones and the arrows, which a test
    /// without icons names.
    fn row_texts(draw: impl FnMut(&mut egui::Ui, &Palette)) -> Vec<String> {
        let mut texts = texts_of(draw);
        texts.retain(|text| !text.is_empty() && text != "restore");
        texts
    }

    /// The Panel and Legacy looks keep every row, its text and its place.
    #[test]
    fn the_photo_window_keeps_its_rows() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        for (destination, pano) in DESTINATIONS {
            let view = View {
                folder: FOLDER,
                ..with_destination(test_view(&catalog), destination)
            };
            let mut panel = SnapshotUi {
                destination,
                pano,
                ..Default::default()
            };
            let (mut s, mut fov) = (Settings::default(), crate::camera::DEFAULT_FOV);
            let drawn = row_texts(|ui, p| panel.settings(ui, p, &mut s, &mut fov, crate::camera::DEFAULT_FOV, &view, &mut Vec::new()));
            let rows: Vec<String> = window_rows(destination, pano).into_iter().map(|(_, text)| text).collect();
            assert_eq!(drawn[..rows.len().min(drawn.len())], rows, "{destination:?}, 360: {pano}");
        }
    }

    /// The drawer's explanations hold on one line beside their control, in
    /// the three languages kept with the code (268 points beside a switch,
    /// 141 in the labels' column).
    #[test]
    fn an_explanation_is_one_line() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |_| {}));
        let mut wide = Vec::new();
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            for language in ["en", "fr", "ja"] {
                let key = egui::Key::Escape.name();
                let free = aurora_i18n::tr_in!(language, "photo-free-camera-short", key = key);
                let mut texts = vec![(free, 250.0)];
                for (id, room) in [
                    ("photo-quality-short", 268.0),
                    ("photo-blend-order-short", 141.0),
                    ("photo-freeze-short", 268.0),
                    ("photo-freeze-world-short", 268.0),
                    ("photo-look-at-camera-short", 268.0),
                    ("photo-look-others-short", 268.0),
                    ("photo-look-intensity-short", 141.0),
                    ("photo-dof-enable-short", 268.0),
                    ("photo-true-lens-short", 268.0),
                ] {
                    texts.push((aurora_i18n::text_in(language, id).to_owned(), room));
                }
                for (text, room) in texts {
                    assert!(!text.starts_with("photo-"), "{text}: no text");
                    // (the tests' fonts lack the Japanese letters, as wide as high)
                    let width = if language == "ja" {
                        text.chars().map(|c| if c.is_ascii() { 7.0 } else { 11.0 }).sum()
                    } else {
                        let font = egui::FontId::proportional(11.0);
                        ui.painter().layout_no_wrap(text.clone(), font, Color32::PLACEHOLDER).size().x
                    };
                    if width > room {
                        wide.push((language, text, width));
                    }
                }
            }
        }));
        assert!(wide.is_empty(), "{wide:?}");
    }

    /// The arrows of the drawer's lens name Preferences' value, the window's
    /// keep their text.
    #[test]
    fn the_reset_of_the_lens_names_the_value() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let base = LensView {
            max_coc: 10.0,
            quality: 0.7,
            through: None,
        };
        let tips = |look: Look, label: &str| {
            let mut d = crate::dof::PhotoDof {
                enabled: true,
                max_coc: Some(4.0),
                quality: Some(0.5),
                ..Default::default()
            };
            let mut frames = Frames::new();
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(WIDTH - 36.0);
                dof_rows(ui, &p, &mut d, base, look);
            };
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let row = texts.iter().find(|t| t.source == label).expect("the row").rect.center().y;
            // (the arrow is the last thing of the row: a tip there is its own)
            let mut shown = Vec::new();
            for x in ((WIDTH as i32 - 76)..(WIDTH as i32 - 28)).step_by(6) {
                let texts = frames.hover(Pos2::new(x as f32, row), &mut draw);
                shown.extend(texts.into_iter().map(|t| t.source));
            }
            shown
        };
        for (label, value) in [
            (
                aurora_i18n::tr!("ui-options-dof-max-blur"),
                format!("{} px", aurora_i18n::number(10.0, 1)),
            ),
            (aurora_i18n::tr!("ui-options-dof-quality"), aurora_i18n::number(0.7, 2)),
        ] {
            let named = aurora_i18n::tr!("photo-dof-reset-to", value = value.as_str());
            assert!(named.contains(&value));
            let drawer = tips(Look::Drawer, label);
            assert!(drawer.contains(&named), "{label}: {drawer:?}");
            let window = tips(Look::Window, label);
            assert!(
                window.iter().any(|t| t == aurora_i18n::tr!("photo-light-shadow-reset")),
                "{label}: {window:?}"
            );
        }
    }

    /// The long explanation is the tooltip of the label, greyed or not.
    #[test]
    fn a_drawers_setting_explains_itself_on_hover_even_greyed() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        for enabled in [true, false] {
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(336.0);
                ui.add_enabled_ui(enabled, |ui| {
                    let hint = Hint {
                        short: "Short",
                        long: "The long text",
                    };
                    switch_setting(ui, &p, Look::Drawer, "Setting", Some(hint), |ui| {
                        widgets::switch(ui, &p, &mut true);
                    });
                });
            };
            let mut frames = Frames::new();
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            assert!(!texts.iter().any(|t| t.source == "The long text"));
            let at = texts.iter().find(|t| t.source == "Setting").expect("the label").rect.center();
            let texts = frames.hover(at, &mut draw);
            assert!(texts.iter().any(|t| t.source == "The long text"), "enabled: {enabled}");
        }
    }

    use super::super::viewfinder::side_panel;

    const TABS: [Tab; 3] = [Tab::Photo, Tab::Camera, Tab::Focus];

    /// The drawer's texts on `tab`.
    fn tab_texts(tab: Tab, destination: Destination, pano: bool) -> Vec<String> {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let view = View {
            viewfinder: true,
            folder: FOLDER,
            ..with_destination(test_view(&catalog), destination)
        };
        let mut panel = SnapshotUi {
            destination,
            pano,
            tab,
            ..Default::default()
        };
        let (mut s, mut fov) = (Settings::default(), crate::camera::DEFAULT_FOV);
        row_texts(|ui, p| {
            let screen = ui.ctx().content_rect();
            let default_fov = crate::camera::DEFAULT_FOV;
            panel.drawer(ui, p, &mut s, &mut fov, default_fov, &view, screen, &mut Vec::new());
        })
    }

    /// Every setting of the window is in one of the drawer's tabs, and in one
    /// only, but the filters (their own panel) and the preview's refresh.
    #[test]
    fn every_setting_has_its_tab() {
        use aurora_i18n::tr;
        for (destination, pano) in DESTINATIONS {
            let tabs = TABS.map(|tab| tab_texts(tab, destination, pano));
            for (explains, text) in window_rows(destination, pano) {
                if explains || text == tr!("photo-looks") || text == tr!("photo-auto-refresh") {
                    continue;
                }
                assert!(tabs.iter().any(|t| t.contains(&text)), "{destination:?}, 360: {pano}: {text}");
            }
            let everywhere = [
                tr!("photo-title"),
                tr!("photo-section-camera"),
                tr!("photo-dof-focus"),
                tr!("photo-not-in-360"),
                tr!("photo-360-placeholder"),
                tr!("photo-take"),
                tr!("photo-email-send"),
                tr!("photo-profile-post"),
                tr!("photo-save-inventory"),
                tr!("photo-open-folder"),
                // (a unit: the intensity of the look, the bokeh's sliders)
                " %",
            ];
            for (i, texts) in tabs.iter().enumerate() {
                assert!(texts.iter().any(|t| t == tr!("photo-open-folder")), "{texts:?}");
                assert!(!texts.iter().any(|t| t == tr!("photo-looks") || t == tr!("photo-auto-refresh")));
                for text in texts.iter().filter(|t| !everywhere.contains(&t.as_str())) {
                    let others = tabs.iter().enumerate().filter(|(j, _)| *j != i);
                    assert!(others.into_iter().all(|(_, t)| !t.contains(text)), "{text} in two tabs");
                }
            }
            if destination == Destination::Disk {
                assert!(tabs.iter().all(|t| t.iter().any(|t| t == tr!("photo-take"))));
            }
        }
    }

    #[test]
    fn every_360_tab_says_why_it_is_greyed() {
        for tab in TABS {
            let said = |pano: bool| {
                let texts = tab_texts(tab, Destination::Disk, pano);
                texts.iter().filter(|t| *t == aurora_i18n::tr!("photo-not-in-360")).count()
            };
            assert_eq!((said(true), said(false)), (1, 0), "{tab:?}");
        }
    }

    /// The photo's order is chosen from its list, for a photo and for a 360°
    /// picture, and the preview follows; not while a photo is made, whose
    /// parts would not match.
    #[test]
    fn the_photos_order_is_chosen_from_its_list() {
        use crate::graphics_presets::BlendMethod;
        use aurora_i18n::tr;
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let p = crate::theme::Theme::default().palette();
        for (pano, busy) in [(false, false), (true, false), (false, true)] {
            let view = View {
                viewfinder: true,
                busy: busy.then(|| (0.5, "Saving".to_owned())),
                ..test_view(&catalog)
            };
            let mut panel = SnapshotUi {
                pano,
                ..Default::default()
            };
            let (mut s, mut fov) = (Settings::default(), crate::camera::DEFAULT_FOV);
            let mut out = Vec::new();
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            frames.screen_size = Vec2::new(1600.0, 1400.0);
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(side_panel::WIDTH);
                let screen = ui.ctx().content_rect();
                let default_fov = crate::camera::DEFAULT_FOV;
                panel.drawer(ui, &p, &mut s, &mut fov, default_fov, &view, screen, &mut out);
            };
            frames.run(Vec::new(), &mut draw);
            for choice in [tr!("ui-options-blend-order-exact"), tr!("ui-options-blend-order-standard")] {
                let texts = frames.run(Vec::new(), &mut draw);
                if let Some(text) = texts.iter().find(|t| t.source == choice) {
                    frames.click(text.rect.center(), &mut draw);
                    // (the list opens on a layout nobody sees first)
                    let texts = frames.run(Vec::new(), &mut draw);
                    // a photo is never drawn in it: not offered
                    let stochastic = tr!("ui-options-blend-order-stochastic");
                    assert!(!texts.iter().any(|t| t.source == stochastic), "360: {pano}");
                }
            }
            let (order, told) = if busy {
                (BlendMethod::Exact, false)
            } else {
                (BlendMethod::Standard, true)
            };
            assert_eq!(s.blend_order, order, "360: {pano}, busy: {busy}");
            assert_eq!(out.contains(&Action::Changed), told, "360: {pano}, busy: {busy}");
        }
    }

    /// Showing a tab writes nothing, whatever the values.
    #[test]
    fn showing_a_tab_changes_nothing() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        for (destination, pano) in DESTINATIONS {
            for tab in TABS {
                let view = View {
                    viewfinder: true,
                    ..with_destination(test_view(&catalog), destination)
                };
                let mut panel = SnapshotUi {
                    destination,
                    pano,
                    tab,
                    ..Default::default()
                };
                let mut s = Settings {
                    look_at_camera: true,
                    dof: crate::dof::PhotoDof {
                        enabled: true,
                        f_number: 0.5637,
                        distance: 3.3333,
                        focus: crate::dof::PhotoFocus::Manual,
                        max_coc: Some(33.337),
                        quality: Some(0.3333),
                        bokeh: crate::dof::Bokeh {
                            highlights: 37,
                            sides: 7,
                            rim: -21,
                        },
                        true_lens: true,
                    },
                    ..Default::default()
                };
                let mut fov = 1.2345;
                let (settings, light) = (s.clone(), panel.light);
                let mut out = Vec::new();
                let mut frames = crate::ui::widgets::elide_tests::Frames::new();
                let p = crate::theme::Theme::default().palette();
                for _ in 0..3 {
                    frames.run(Vec::new(), |ui| {
                        ui.set_width(side_panel::WIDTH);
                        let screen = ui.ctx().content_rect();
                        let default_fov = crate::camera::DEFAULT_FOV;
                        panel.drawer(ui, &p, &mut s, &mut fov, default_fov, &view, screen, &mut out);
                    });
                }
                assert_eq!(s, settings, "{tab:?}");
                assert_eq!((fov, panel.tab, panel.destination), (1.2345, tab, destination));
                assert!(panel.light == light && !panel.freeze && !panel.freeze_world && !panel.free.on);
                assert!(out.is_empty(), "{tab:?}: {out:?}");
            }
        }
    }

    /// A click on a tab opens it and gives the keyboard back: Enter is the
    /// shutter.
    #[test]
    fn a_tab_leaves_the_keyboard_to_the_viewfinder() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let view = View {
            viewfinder: true,
            ..test_view(&catalog)
        };
        let p = crate::theme::Theme::default().palette();
        let mut panel = SnapshotUi::default();
        let (mut s, mut fov) = (Settings::default(), crate::camera::DEFAULT_FOV);
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        for (tab, name) in [
            (Tab::Camera, aurora_i18n::tr!("photo-section-camera")),
            (Tab::Focus, aurora_i18n::tr!("photo-dof-focus")),
            (Tab::Photo, aurora_i18n::tr!("photo-title")),
        ] {
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(side_panel::WIDTH);
                let screen = ui.ctx().content_rect();
                let default_fov = crate::camera::DEFAULT_FOV;
                panel.drawer(ui, &p, &mut s, &mut fov, default_fov, &view, screen, &mut Vec::new());
            };
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let at = texts.iter().find(|t| t.source == name).expect("the tab").rect.center();
            frames.click(at, &mut draw);
            assert_eq!(panel.tab, tab);
            assert_eq!(frames.ctx.memory(|m| m.focused()), None, "{tab:?}");
        }
    }

    /// The drawer as the viewfinder shows it: its place, and that of the
    /// shutter's text.
    fn drawer_place(screen: Rect, text: f32, tab: Tab, pano: bool, view: &View) -> (Rect, Rect) {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        frames.screen_size = screen.size();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, text);
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
        let p = theme.palette();
        let mut panel = SnapshotUi {
            pano,
            tab,
            ..Default::default()
        };
        let (mut s, mut fov) = (Settings::default(), crate::camera::DEFAULT_FOV);
        let mut take = None;
        for _ in 0..6 {
            let texts = frames.run(Vec::new(), |ui| {
                side_panel::shell(ui.ctx(), &p, "vf_drawer", screen, screen.right() - 84.0, &mut |ui| {
                    side_panel::title(ui, &p, aurora_i18n::tr!("photo-vf-drawer"));
                    let default_fov = crate::camera::DEFAULT_FOV;
                    panel.drawer(ui, &p, &mut s, &mut fov, default_fov, view, screen, &mut Vec::new());
                });
            });
            take = texts.iter().find(|t| t.source == aurora_i18n::tr!("photo-take")).map(|t| t.rect);
        }
        let place = frames.ctx.memory(|m| m.area_rect(egui::Id::unique("vf_drawer")));
        (place.expect("the drawer"), take.expect("the shutter"))
    }

    /// Whatever it shows, the drawer keeps its width (at the normal text size)
    /// and stays on the screen,
    /// in English and in French. The language is the process's: run alone.
    #[test]
    fn the_drawer_stays_on_the_screen() {
        const ALONE: &str = "AURORA_TEST_PHOTO_DRAWER_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::the_drawer_stays_on_the_screen");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let error = ("The photo could not be saved: the disk is full. ".repeat(5), true);
        let gallery: Vec<(PathBuf, Option<egui::TextureHandle>)> = (0..4).map(|i| (format!("{i}.png").into(), None)).collect();
        let mut wrong = Vec::new();
        for language in ["en", "fr"] {
            aurora_i18n::select(language, None);
            for size in [Vec2::new(1280.0, 640.0), Vec2::new(1600.0, 900.0)] {
                let screen = Rect::from_min_size(Pos2::ZERO, size);
                for (text, tab, pano) in [1.0, 2.0]
                    .into_iter()
                    .flat_map(|text| TABS.map(|tab| (text, tab)))
                    .flat_map(|(text, tab)| [false, true].map(|pano| (text, tab, pano)))
                {
                    for state in ["idle", "busy", "error"] {
                        let view = View {
                            viewfinder: true,
                            folder: r"C:\Users\Somebody\OneDrive\Pictures\Aurora Viewer\Photos of the winter",
                            busy: (state == "busy").then(|| (0.5, "Saving".to_owned())),
                            message: (state == "error").then_some(&error),
                            gallery: &gallery,
                            ..test_view(&catalog)
                        };
                        let (place, take) = drawer_place(screen, text, tab, pano, &view);
                        // (its margins and its edge)
                        let width = place.width() - side_panel::WIDTH - 26.0;
                        // (letters twice as large widen it, to its left, rather than be cut)
                        let more = if text > 1.0 { 80.0 } else { 0.0 };
                        // (egui slides a panel too tall for its place up: its top tells)
                        let edge = if text > 1.0 { 0.0 } else { 8.0 };
                        let slid = (place.top() - side_panel::TOP).abs() > 0.5;
                        if slid
                            || place.bottom() > screen.bottom() - edge
                            || !(-1.0..=more + 1.0).contains(&width)
                            || !place.contains_rect(take)
                        {
                            wrong.push(format!(
                                "{language}, {size:?}, text {text}, {tab:?}, 360 {pano}, {state}: {place:?}"
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// The button beside the typed size swaps its values, one being typed
    /// included, and its row keeps to the drawer's width.
    #[test]
    fn the_typed_size_has_a_button_that_flips_it() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let view = View {
            tiles: 32,
            ..test_view(&catalog)
        };
        let passes = aurora_i18n::tr!("photo-tiles", count = 32).to_string();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
        let p = theme.palette();
        let mut s = Settings {
            aspect: Aspect::R3x2,
            resolution: Resolution::Custom,
            custom: [12_000, 8_000],
            ..Settings::default()
        };
        // (the room's right edge, and the gap between two controls)
        let (right, gap) = (std::cell::Cell::new(0.0), std::cell::Cell::new(0.0));
        let draw = |ui: &mut egui::Ui, s: &mut Settings| {
            ui.set_width(side_panel::WIDTH);
            right.set(ui.max_rect().right());
            gap.set(ui.spacing().item_spacing.x);
            resolutions(ui, &p, s, &view);
        };
        let place = |texts: &[crate::ui::widgets::elide_tests::Text], source: &str| {
            texts.iter().find(|t| t.source == source).expect("in the row").rect
        };
        // (the button, 20 points wide, is the last thing before the passes)
        let button = |passes: Rect| passes.left_center() - Vec2::new(gap.get() + 10.0, 0.0);
        frames.run(Vec::new(), |ui| draw(ui, &mut s));
        let texts = frames.run(Vec::new(), |ui| draw(ui, &mut s));
        let row = place(&texts, &passes);
        assert!(row.right() <= right.get() + 0.5, "{row:?}, {}", right.get());
        // a width typed, then the button without leaving the field first
        frames.click(place(&texts, &aurora_i18n::number_text("12000")).center(), |ui| draw(ui, &mut s));
        frames.run(vec![egui::Event::Text("9000".into())], |ui| draw(ui, &mut s));
        assert_eq!(s.custom, [9_000, 6_000]);
        let texts = frames.run(Vec::new(), |ui| draw(ui, &mut s));
        frames.click(button(place(&texts, &passes)), |ui| draw(ui, &mut s));
        for _ in 0..3 {
            frames.run(Vec::new(), |ui| draw(ui, &mut s));
        }
        assert_eq!((s.custom, s.aspect), ([6_000, 9_000], Aspect::R3x2));
        // a square has nothing to turn
        s.custom = [6_000, 6_000];
        let before = s.clone();
        frames.run(Vec::new(), |ui| draw(ui, &mut s));
        let texts = frames.run(Vec::new(), |ui| draw(ui, &mut s));
        frames.click(button(place(&texts, &passes)), |ui| draw(ui, &mut s));
        assert!(s == before);
    }

    /// A format chosen in the full-frame view's strip reshapes the typed
    /// size kept in proportion, as the photo window's own formats do.
    #[test]
    fn the_full_frame_strip_reshapes_a_typed_size() {
        // (not the screen's proportions: the formats follow the window)
        let window = (2_000, 1_000);
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
        let p = theme.palette();
        let mut panel = SnapshotUi::default();
        let mut s = Settings {
            aspect: Aspect::R16x9,
            resolution: Resolution::Custom,
            custom: [3_840, 2_160],
            keep_ratio: true,
            ..Settings::default()
        };
        let mut choose = |s: &mut Settings, format: &str| {
            let mut asked = Vec::new();
            let mut draw = |ui: &mut egui::Ui| {
                let photo = crate::snapshot::photo_size(s.aspect, s.resolution, s.custom, window);
                let mut fov = 1.0;
                asked.extend(panel.full_frame(ui.ctx(), &p, s, &mut fov, 1.0, photo, window));
            };
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let chip = texts.iter().find(|t| t.source == format).expect("in the strip").rect.center();
            frames.click(chip, &mut draw);
            asked
        };
        assert_eq!(choose(&mut s, "1:1"), [Action::Changed]);
        assert_eq!((s.aspect, s.custom), (Aspect::R1x1, [3_840, 3_840]));
        assert_eq!(choose(&mut s, "4:5"), [Action::Changed]);
        assert_eq!(s.custom, [3_072, 3_840]);
        choose(&mut s, aurora_i18n::tr!("photo-aspect-window"));
        assert_eq!(s.custom, [3_840, 1_920]);
        // turned by its button, its format chosen again turns it back: the
        // photo changes though the format does not
        s.set_aspect(Aspect::R3x2, window);
        s.flip_custom(window);
        assert_eq!(s.custom, [2_560, 3_840]);
        assert_eq!(choose(&mut s, "3:2"), [Action::Changed]);
        assert_eq!(s.custom, [3_840, 2_560]);
        // typed freely, it stays as it is
        s.keep_ratio = false;
        choose(&mut s, "9:16");
        assert_eq!((s.aspect, s.custom), (Aspect::R9x16, [3_840, 2_560]));
    }

    /// The shutter stays under the pointer when the progress comes.
    #[test]
    fn the_drawers_shutter_stays_in_place_when_the_progress_comes() {
        let catalog = crate::world::env_select::SettingsCatalog::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let at = |busy: bool| {
            let view = View {
                viewfinder: true,
                busy: busy.then(|| (0.5, "Saving".to_owned())),
                ..test_view(&catalog)
            };
            drawer_place(screen, 1.0, Tab::Photo, false, &view).1
        };
        assert_eq!(at(false), at(true));
    }
}
