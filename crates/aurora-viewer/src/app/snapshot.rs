// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagentui.cpp, newview/llagentui.h,
//   llcharacter/llanimationstates.cpp, llcharacter/llcharacter.cpp,
//   llcharacter/llcharacter.h, newview/llfloater360capture.cpp,
//   newview/llfloater360capture.h, newview/llfloaterperms.cpp,
//   newview/llfloaterperms.h, newview/llfloatersnapshot.cpp,
//   newview/llfloatersnapshot.h, newview/llinventorypanel.cpp,
//   newview/llinventorypanel.h, newview/llpanelsnapshotinventory.cpp,
//   newview/llpanelsnapshotpostcard.cpp, newview/llpanelsnapshotprofile.cpp,
//   newview/llpostcard.cpp, newview/llpostcard.h,
//   newview/llsnapshotlivepreview.cpp, newview/llsnapshotlivepreview.h,
//   newview/llstatusbar.cpp, newview/llstatusbar.h, newview/llviewermedia.cpp,
//   newview/llviewermedia.h, newview/llviewermenufile.cpp,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llwebprofile.cpp, newview/llwebprofile.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @showloc in photo names) and
//     PanteraPolnocy (FS:PP, snapshot sound)
//   newview/app_settings/commands.xml,
//   newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Photos in the app (LLFloaterSnapshot, LLSnapshotLivePreview,
//! LLViewerWindow::rawSnapshot / saveImageLocal, indra/newview, originally
//! LGPL 2.1): a photo is a job of one or more frames drawn offscreen at its
//! size (`Renderer::snapshot_request`), stitched when it is drawn in tiles,
//! then a preview, a held freeze frame, a file written on a worker, or a
//! texture encoded on a worker and uploaded to the Photo Album
//! (LLPanelSnapshotInventory::onSend, LLSnapshotLivePreview::saveTexture),
//! or a PNG posted to the profile feed (LLPanelSnapshotProfile::onSend,
//! LLWebProfile::uploadImage).

use super::App;
use super::exposure::{self, Exposure};
use super::painting::PaintedFrame;
use super::photo_isolate::HudChoice;
use crate::crash::photo as crash_photo;
use crate::snapshot::looks::{self, Placement, Resolved};
use crate::snapshot::luts::{Imported, LutLibrary};
use crate::snapshot::reel::Place;
use crate::snapshot::{self, ContextPass, PausedPart, TilePass, gallery, inventory, profile, save};
use crate::ui::snapshot::{Action, Destination, EmailView, InventoryView, ProfileView};
use crate::ui_sound::UiSound;
use aurora_net::NetCommand;
use aurora_net::inventory::upload::{self as upload, Kind, Prices, Receipt};
use aurora_render::{Renderer, SnapshotSpec};
use glam::Mat4;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The avatar raising its camera (ANIM_AGENT_SNAPSHOT, llanimationstates.cpp).
const ANIM_AGENT_SNAPSHOT: Uuid = Uuid::from_u128(0xeae8905b_271a_99e2_4c0e_31106afd100c);
/// Long side of the preview image.
const PREVIEW_SIDE: u32 = 720;
/// The preview follows the camera once it has been still this long.
const SETTLE: Duration = Duration::from_millis(250);
/// How long a part of a photo waits for a render thread still busy with
/// the frame before (a pipeline made for the photo quality, a slow part)
/// before the photo is given up: far past any frame, short of forever.
const PHOTO_WAIT: Duration = Duration::from_secs(30);
/// Bytes a photo may take when the driver does not report its memory.
const DEFAULT_TARGET_BYTES: u64 = 1_600_000_000;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Purpose {
    Preview,
    /// To a file; Some: the one chosen in "Save as".
    Save(Option<PathBuf>),
    /// Freeze frame: kept, shown, saved by "Take the photo".
    Hold,
    /// To the inventory, at the confirmed price.
    Inventory(i32),
    /// To the profile feed.
    Profile,
    /// By e-mail.
    Postcard,
    /// An outfit's picture, for the image request (#2716).
    Outfit(Uuid),
    /// The outfit's auto portrait or its square photo mode
    /// (`app::outfit_portrait`): the window's small preview, or the photo
    /// shown for confirmation.
    Portrait {
        preview: bool,
    },
}

impl Purpose {
    /// As the crash report names it.
    fn noted(&self) -> crash_photo::Kind {
        use crash_photo::Kind;
        match self {
            Purpose::Preview => Kind::Preview,
            Purpose::Save(_) => Kind::Disk,
            Purpose::Hold => Kind::Freeze,
            Purpose::Inventory(_) => Kind::Inventory,
            Purpose::Profile => Kind::Profile,
            Purpose::Postcard => Kind::Postcard,
            Purpose::Outfit(_) => Kind::Outfit,
            Purpose::Portrait { preview: false } => Kind::Portrait,
            Purpose::Portrait { preview: true } => Kind::PortraitPreview,
        }
    }

    /// A preview, drawn again and again: not logged, not "busy".
    pub(super) fn quiet(&self) -> bool {
        matches!(self, Purpose::Preview | Purpose::Portrait { preview: true })
    }

    /// An outfit's picture: square, never the interface, the HUDs or the
    /// photo quality.
    pub(super) fn outfit(&self) -> bool {
        matches!(self, Purpose::Outfit(_) | Purpose::Portrait { .. })
    }
}

/// The side of an outfit's picture as it is drawn, reduced to 256 afterwards.
pub(super) const OUTFIT_PHOTO_SIDE: u32 = 512;
/// The side of the auto portrait's live preview.
const PORTRAIT_PREVIEW_SIDE: u32 = 256;

/// A photo on its way to the inventory or the profile feed.
enum Upload {
    /// Scaled and encoded on a worker.
    Encoding {
        rx: crossbeam_channel::Receiver<Result<Vec<u8>, String>>,
        cost: i32,
        /// A 360° panorama: named for the marker (`capture_360::item_name`).
        pano: bool,
    },
    /// Sent (`NetCommand::UploadAsset`), its answer awaited.
    Sent(Uuid),
    /// Encoded, then posted to the web profile on the network's runtime.
    Profile {
        rx: crossbeam_channel::Receiver<ProfileStep>,
        /// The PNG's size, once encoded.
        bytes: Option<usize>,
    },
    /// Encoded, then sent through SendPostcard on the network's runtime.
    Postcard {
        rx: crossbeam_channel::Receiver<PostcardStep>,
        encoded: bool,
    },
}

/// How a postcard goes.
enum PostcardStep {
    Encoded,
    Done(Result<(), aurora_net::postcard::Error>),
}

/// How a profile post goes.
enum ProfileStep {
    Encoded(usize),
    Done(Result<(), profile::Error>),
}

struct Job {
    purpose: Purpose,
    /// The portrait session that asked for it (`outfit_portrait_stamp`): a
    /// job outlives its session, and its picture is no other session's.
    portrait: Option<Uuid>,
    size: (u32, u32),
    /// The photo window was open as it began (`Snapshots::order_open`).
    from_window: bool,
    tiles: Vec<TilePass>,
    next: usize,
    /// The current tile's frame is asked.
    asked: bool,
    /// Frames the current tile waited for the render thread (said once),
    /// since when.
    waited: u32,
    waiting: Option<Instant>,
    pixels: Vec<u8>,
    interface: bool,
    huds: bool,
    /// Which of them, and how, for all its parts.
    hud_choice: HudChoice,
    /// What it isolates, for all its parts (`App::photo_isolation_lent`).
    isolation: snapshot::isolate::Isolation,
    started: Instant,
    /// Drawn at this many times the photo's size, reduced once complete
    /// (the photo quality's supersampling).
    supersample: u32,
    /// Cut out by the isolation (`snapshot::isolate`): its alpha is kept.
    cutout: bool,
    /// The looks it is drawn with, chosen when it started, their strength,
    /// and the focus distance of their depth operations.
    looks: Vec<(Resolved, u8)>,
    focus: Option<f32>,
    /// The photo's size, before its supersampling or the preview's
    /// reduction: the look's pixels.
    photo: (u32, u32),
    /// Drawn in several parts: the instant of the first, which the others
    /// show (`snapshot::Hold`).
    hold: Option<snapshot::Hold>,
    /// The whole photo drawn small before its tiles, for their occlusion.
    context: ContextPass,
    /// Its parts wait while the 3D drawing is paused behind.
    paused: snapshot::PausedWait,
    /// What the crash report says of it (crash/photo.rs), its step's own
    /// figures filled in as each one is asked.
    noted: crash_photo::Photo,
    /// The crash report knows of it (a step asked, or its wait).
    known: bool,
    /// The next step noted is its first, or its first again.
    first: bool,
    /// The light painting it shows, whose light takes several frames a part
    /// (`app::exposure`).
    exposure: Option<Exposure>,
    /// Another frame of the part follows the one asked: nothing comes back
    /// for this one.
    more: bool,
}

impl Job {
    /// Notes the step about to be asked for a crash report, before its
    /// frame: `per_pixel` bytes of video memory a pixel, `cost` a pixel's
    /// GPU time.
    fn note_step(&mut self, step: crash_photo::Step, pass: (u32, u32), per_pixel: u64, cost: &snapshot::GpuCost) {
        let noted = &mut self.noted;
        noted.parts = self.tiles.len() as u32;
        noted.step = step;
        noted.set_pass(pass, per_pixel, cost);
        // (a photo planned again goes on: it began with its first step)
        let first = std::mem::replace(&mut self.first, false) && noted.again == 0;
        self.known = true;
        crash_photo::step(noted.clone(), first);
    }

    /// What its frames' GPU times come back with: a preview's are not
    /// followed, and one read with a photo's would hide it.
    fn timed(&self) -> u32 {
        if self.purpose.quiet() { 0 } else { self.noted.id }
    }

    /// Notes that it waits for the paused 3D drawing, before its first step
    /// too: the report would not know of it.
    fn note_wait(&mut self, per_pixel: u64, cost: &snapshot::GpuCost) {
        if !self.known {
            let (step, pass) = match self.context {
                ContextPass::Pending(size) => (crash_photo::Step::Depth, size),
                _ => (
                    crash_photo::Step::Part(self.next as u32 + 1),
                    self.tiles.get(self.next).map_or(self.size, |t| (t.draw.width, t.draw.height)),
                ),
            };
            self.note_step(step, pass, per_pixel, cost);
            // (its time counts from the step really asked)
            self.first = true;
        }
        crash_photo::ended(self.purpose.quiet(), crash_photo::End::Waiting);
    }

    /// Drawn again from its first part, in `tiles`: a new instant, so the
    /// whole photo's depth is drawn again before them.
    fn restart(&mut self, tiles: Vec<TilePass>, whole: bool) {
        self.context = ContextPass::plan(self.size, tiles.len(), whole);
        self.tiles = tiles;
        self.next = 0;
        self.pixels = Vec::new();
        self.hold = None;
        if let Some(exposure) = &mut self.exposure {
            exposure.restart();
        }
    }

    /// The frame it is at, and how many it takes.
    fn frame(&self) -> (usize, usize) {
        match &self.exposure {
            Some(exposure) => exposure.count(self.context, self.next, self.tiles.len()),
            None => self.context.part(self.next, self.tiles.len()),
        }
    }
}

/// A held photo (freeze frame) and what shows it.
struct Held {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    cutout: bool,
    texture: Option<egui::TextureHandle>,
}

/// The photo frame drawn this frame: how the app lays it out.
pub(super) struct PhotoFrame {
    /// Width over height of the whole photo.
    pub aspect: f32,
    /// Off-centre projection of the tile drawn (identity in one pass).
    pub tile: Mat4,
    /// The photo's height: the levels of detail are chosen for it.
    pub height: u32,
    /// How many times taller it is than the viewfinder's view of it
    /// (`snapshot::viewfinder_scale`).
    pub scale: f32,
    /// How many times its size it is drawn, to be reduced once complete
    /// (`Job::supersample`).
    pub reduced: u32,
    /// Its look, placed for the part drawn.
    pub look: Option<aurora_render::looks::PhotoLook>,
    pub context: aurora_render::PhotoContext,
    /// A face of a 360° snapshot: the square 90° projection, whatever the
    /// window's proportions (`app/capture_360.rs`).
    pub cube_face: bool,
}

type Thumb = (PathBuf, Option<(u32, u32, Vec<u8>)>);

/// Why a photo was given up, told with "Could not draw the photo".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawFailure {
    /// The video memory refused what the frame needed.
    Memory,
    /// The graphics device was lost, or the render thread is gone.
    Lost,
    /// The picture did not come in time.
    Late,
    /// No picture came back, for no reason known.
    NoPicture,
    /// A 360° capture holds the renderer's snapshot slot.
    Busy,
}

/// What draws a photo where the view's last frame was `drawing`: a photo is
/// drawn at its own size (renderer.rs `fsr_upscale`), so DLSS is DLAA there,
/// Ray Reconstruction too once refused for the photos (`rr_refused`, with
/// DLSS still on: the frame it was refused in was FSR's, the next is not),
/// and FSR takes MetalFX's place (`follow_metalfx`).
fn photo_upscaler(drawing: Option<aurora_render::DlssDrawing>, rr_refused: bool) -> Option<aurora_render::DlssDrawing> {
    use aurora_render::DlssDrawing::{Dlaa, Dlss, MetalFx, Rr};
    match drawing {
        _ if rr_refused => Some(Dlaa),
        Some(Dlss | Dlaa) => Some(Dlaa),
        Some(Rr) => Some(Rr),
        Some(MetalFx) | None => None,
    }
}

impl DrawFailure {
    /// As the crash report tells it.
    fn noted(self) -> crash_photo::End {
        match self {
            DrawFailure::Memory => crash_photo::End::Memory,
            DrawFailure::Lost => crash_photo::End::Lost,
            DrawFailure::Late => crash_photo::End::Late,
            DrawFailure::NoPicture | DrawFailure::Busy => crash_photo::End::NoPicture,
        }
    }

    fn message(self) -> String {
        let failed = aurora_i18n::tr!("photo-draw-failed");
        match self {
            Self::Memory => aurora_i18n::tr!("photo-draw-why-memory", failed = failed),
            Self::Lost => aurora_i18n::tr!("photo-draw-why-lost", failed = failed),
            Self::Late => aurora_i18n::tr!("photo-draw-why-late", failed = failed),
            Self::NoPicture => aurora_i18n::tr!("photo-draw-why-nothing", failed = failed),
            Self::Busy => aurora_i18n::tr!("photo-draw-why-360", failed = failed),
        }
    }
}

/// The outfit's portrait shown for confirmation, the one portrait whose
/// failure is told.
const PORTRAIT: Purpose = Purpose::Portrait { preview: false };

/// Why photos were given up, each kept for what it was asked for: a
/// portrait's shutter, or a photo started meanwhile, does not clear the
/// reason of an outfit's picture that failed before it was read. Previews
/// keep none (drawn again and again, never told).
#[derive(Default)]
struct Failures(Vec<(Purpose, DrawFailure)>);

impl Failures {
    /// The last few: a reason is read within frames of its failure. The
    /// portrait's is kept beyond them: an outfit batch reads it only once
    /// its wait for the shot runs out (`outfit_batch::SHOT_LIMIT`).
    const KEPT: usize = 4;

    fn set(&mut self, purpose: Purpose, why: DrawFailure) {
        if purpose.quiet() {
            return;
        }
        self.forget(&purpose);
        self.0.insert(0, (purpose, why));
        if self.0.len() > Self::KEPT
            && let Some(oldest) = self.0.iter().rposition(|(p, _)| *p != PORTRAIT)
        {
            self.0.remove(oldest);
        }
    }

    fn forget(&mut self, purpose: &Purpose) {
        self.0.retain(|(p, _)| p != purpose);
    }

    fn of(&self, purpose: &Purpose) -> Option<DrawFailure> {
        self.0.iter().find(|(p, _)| p == purpose).map(|&(_, why)| why)
    }
}

/// The window that asked for one of the photo window's file dialogs: a
/// refusal is said there, and an imported table goes to its looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asker {
    Photo,
    /// The Director's Filters tab.
    Director,
    /// The World filters window.
    World,
}

/// The file dialog that is open, if one is: the photo window's own (Save
/// as or the folder: `photo`), the 360° Save as (`pano`), then the LUT
/// import (`lut`). They open one at a time (`App::photo_dialog_busy`).
fn open_dialog(photo: Option<&'static str>, pano: Option<&'static str>, lut: Option<&'static str>) -> Option<&'static str> {
    photo.or(pano).or(lut)
}

/// How long a refusal is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Until {
    /// While the dialog of that title, the one it names, is open.
    Closed(&'static str),
    /// While the LUT import's chosen tables are read.
    Read,
}

type Refusal = (Asker, String, Until);

/// The refusals that end, and those kept: a dialog's refusal ends once the
/// dialog it names is not the `open` one any more, even with another opened
/// since; "the tables are still being read" once they are (`read`),
/// whatever dialog is open then (a Save as opened while they were read).
fn refusals_ending(refusals: Vec<Refusal>, open: Option<&str>, read: bool) -> (Vec<Refusal>, Vec<Refusal>) {
    refusals.into_iter().partition(|(_, _, until)| match until {
        Until::Closed(title) => open != Some(*title),
        Until::Read => read,
    })
}

/// The refusal still said to `asker` once another one ends: the last of
/// those `kept`.
fn refusal_left(kept: &[Refusal], asker: Asker) -> Option<&str> {
    kept.iter().rev().find(|(to, _, _)| *to == asker).map(|(_, text, _)| text.as_str())
}

/// The message line shows a notice (`Snapshots::notice`), not a result: it
/// offers no Show in inventory, View or Open of an earlier photo. A result
/// said since replaces the text, and its action comes back.
fn message_is_notice(message: Option<&(String, bool)>, notice: Option<&String>) -> bool {
    message.zip(notice).is_some_and(|((text, _), notice)| text == notice)
}

/// `Snapshots::message` and `Snapshots::notice`, set aside.
type Covered = (Option<(String, bool)>, Option<String>);

pub(super) struct Snapshots {
    pub ui: crate::ui::snapshot::SnapshotUi,
    job: Option<Job>,
    /// The photos started so far: the number of the one under way
    /// (`FrameParams::photo_job`).
    jobs: u64,
    /// The photo frame of the frame being drawn (its interface hidden).
    pub capturing: Option<SnapshotSpec>,
    /// That frame draws a part of the photo under way: not a face of a 360°
    /// picture, nor a frame of a film, which can come between two parts.
    part: bool,
    preview: Option<egui::TextureHandle>,
    /// What the preview was drawn for (photo size, interface, HUDs).
    preview_for: Option<((u32, u32), bool, bool)>,
    pub(super) preview_wanted: bool,
    /// The photo window was open last frame (its opening asks a preview).
    was_open: bool,
    /// What the photo mode was when last looked at (`App::photo_closing`).
    mode: ModeState,
    camera: Option<[f32; 7]>,
    camera_moved: Option<Instant>,
    saving: Option<save::Saving>,
    pub(super) message: Option<(String, bool)>,
    /// Counts the messages said: each one is new, the same text said again
    /// included (a long error scrolls from its top each time).
    pub(super) message_seq: u64,
    /// Why photos were given up (each cleared as the next of its kind
    /// starts), and whether the last frame said the video memory refused its
    /// targets.
    draw_failures: Failures,
    memory_full: bool,
    pub(super) last_saved: Option<PathBuf>,
    gallery: Vec<(PathBuf, Option<egui::TextureHandle>)>,
    /// The folder the gallery was read from.
    gallery_folder: Option<PathBuf>,
    thumbs: (crossbeam_channel::Sender<Thumb>, crossbeam_channel::Receiver<Thumb>),
    held: Option<Held>,
    held_view: Option<crossbeam_channel::Receiver<(u32, u32, Vec<u8>)>>,
    dialog: Option<crossbeam_channel::Receiver<(bool, Option<PathBuf>)>>,
    /// The title of that dialog (Save as or the folder), to find it again
    /// (`photo_dialog_busy`).
    dialog_title: &'static str,
    /// The photos' folder as the Disk rows show it, kept with the setting
    /// it was written from (`photo_folder_text`): not formatted every frame.
    folder_text: Option<(Option<PathBuf>, String)>,
    /// The user's 3D tables for the photo's look, opened the first time
    /// they are needed (`luts`).
    luts: Option<LutLibrary>,
    /// A table being imported (its file chosen, read and copied on a
    /// worker; None: the dialog was closed).
    pub(super) lut_import: Option<crossbeam_channel::Receiver<Option<Vec<Imported>>>>,
    /// Whether that import's file dialog is still open: once it closes, the
    /// worker may still be reading the chosen files.
    lut_picking: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The refusals said (`photo_dialog_refused`), each with the window
    /// it was said in and what ends it (`Until`): the dialog it names
    /// closed, or for "the tables chosen are still being read"
    /// (`photo-lut-importing`) the reading over, whatever other dialog is
    /// open then. Each goes only where its window still says it
    /// (`unrefuse`, `LooksUi::unrefuse`), so that a result or an error said
    /// since stays, and what it covered comes back. The
    /// viewfinder's line is held as long (`photo_refusals_hold`): its own
    /// time is too short to read behind the dialog that came to the front.
    refusals: Vec<Refusal>,
    /// The message line and its notice from before the refusal it says now:
    /// they come back when the refusal ends, a result with its action
    /// (`say_refusal`, `unrefuse`). None once anything else is said.
    covered: Option<Covered>,
    /// The LUT import's dialog title, as it was when that dialog opened: a
    /// language changed since does not change the window's title, which
    /// `raise_dialog` looks for.
    lut_dialog_title: &'static str,
    /// The window that asked for that import: its editor takes the first
    /// table (with its own Replace); the World filters window's goes into
    /// the world's stack. Set only once the import's dialog opens
    /// (`lut_import_ask`), never by a refused one.
    lut_import_for: Asker,
    /// The focus distance of the depth of field last frame, for the depth
    /// looks (None: off, the middle of the photo then).
    pub look_focus: Option<f32>,
    /// The World filters window's state (`ui/world_look.rs`).
    pub world_ui: crate::ui::world_look::WorldLookUi,
    /// The filters catalogue's pictures: which to draw, and when to take a
    /// new still (`snapshot::look_thumbs`).
    look_thumbs: crate::snapshot::look_thumbs::Thumbs,
    /// The window was closed when the photo was asked (Ctrl+`).
    quiet: bool,
    /// A photo to disk asked while the renderer draws the frame (the
    /// toolbar's Snapshot to disk): taken by the next `photo_update`.
    to_disk: bool,
    /// The price to confirm before the upload.
    pub(super) confirm: Option<i32>,
    /// The price the balance cannot pay.
    pub(super) short: Option<i32>,
    /// "Photo quality" was switched on: held off until this warning is
    /// answered ([`Snapshots::quality_held_off`]).
    quality_ask: Option<QualityAsk>,
    /// The close risk "Raise anyway" was answered for.
    quality_resets_answered: Option<Instant>,
    upload: Option<Upload>,
    /// The message tells of this item, saved to the inventory.
    pub(super) message_item: Option<Uuid>,
    /// The message tells of a post to the profile feed ("View").
    pub(super) message_profile: bool,
    /// The text of the last notice said in the message line (a refused
    /// dialog, an import in progress or done): while the message is that
    /// text, it offers no earlier result's action (`message_is_notice`).
    notice: Option<String>,
    /// The photo quality waits since then for the textures in view.
    detail_wait: Option<Instant>,
    /// The wait is over: the next "Take" goes ahead.
    detail_ready: bool,
    /// The photo quality's step for the video memory while it is on
    /// (`snapshot::quality::plan`).
    fit: Option<QualityFit>,
    /// The last frame whose 3D targets were not full size
    /// (`App::photo_targets_small`), stamped every frame whether the photo
    /// quality is on or not: turned on just after, it holds too
    /// (`quality_start`).
    targets_small_at: Option<Instant>,
    /// The photo quality was just lowered: the viewfinder says so once.
    fit_note: bool,
    /// What a pixel costs the GPU: the pixels of a photo pass.
    gpu_cost: snapshot::GpuCost,
    /// What a pixel's render targets take in video memory, as the renderer
    /// last measured them (`RenderStats::target_bytes_per_pixel`).
    target_bytes: Option<f32>,
    target_memory: Option<aurora_render::TargetMemory>,
    /// The world frozen by the photo mode (`SnapshotUi::freeze_world`):
    /// the instant and the shaders' clock it shows.
    world_freeze: Option<snapshot::Hold>,
    /// The free camera flies, started by the window.
    free_flying: bool,
    /// The Controls window was opened by the free camera: it closes with it.
    free_opened_controls: bool,
    /// The photo quality raised or restored the settings: applied like a
    /// change made in Preferences (renderer, draw distance sent to the
    /// region…).
    pub(super) settings_changed: bool,
    /// The web profile's session cookie, for the OpenID cookie it was
    /// asked with (getOpenIDCookieCoro gives it once per login).
    web_auth: std::sync::Arc<parking_lot::Mutex<Option<(String, String)>>>,
    /// The demo's web profile.
    demo_profile: Option<profile::demo::Server>,
    demo: Option<DemoPhoto>,
    /// The viewfinder's state for the session (`ui::viewfinder`).
    pub(super) vf: crate::ui::viewfinder::Viewfinder,
    /// The focus beep, the self-timer's beep and a lens ring's click, made
    /// on first use.
    pub(super) beep: Option<aurora_audio::SoundClip>,
    pub(super) tick: Option<aurora_audio::SoundClip>,
    pub(super) click: Option<aurora_audio::SoundClip>,
    /// The self-timer's last beep: (its slot, its beat).
    pub(super) vf_tick_slot: Option<(i64, u64)>,
    /// The shadow quality, the ambient occlusion, the shader paths kept
    /// (`photo_paths`), the projectors' shadow maps and the order of the
    /// transparent surfaces with its anti-aliasing (`drawn_order`) last given
    /// to the renderer (`photo_render_settings`).
    pub(super) quality_drawn: Option<(u8, u8, bool, u8, (u8, u8))>,
    /// The studio lights that lit the world last frame, by their
    /// `source_id` (`app::placed_lights`).
    pub(super) placed_lit: Vec<u32>,
    /// Their window was open in the world when the Avatar Studio opened: it is
    /// back as the Studio closes.
    pub(super) placed_window: bool,
    /// The file of those kept on.
    pub(super) placed_kept: crate::snapshot::kept_lights::KeptFile,
    /// The world's lights were left out last frame (`App::placed_only`).
    pub(super) world_out: bool,
    /// The move handles of the studio light the panel shows, and where the
    /// light was when they were grabbed (its slot, in the space of what it
    /// stays with).
    pub(super) placed_gizmo: crate::ik_edit::gizmo::Gizmo,
    /// The instant of the effects while a light painting's photo is drawn.
    effects_at: Option<Instant>,
    /// The light painting as the view shows it (`app::painting`).
    pub(super) canvas: super::painting::Canvas,
    /// The strobe as the view shows it (`app::strobe`).
    pub(super) strobe: super::strobe::StrobeView,
    pub(super) lens: super::true_lens::LensView,
    /// A photo was stopped while the frame had the renderer.
    drop_frame: bool,
    pub(super) placed_from: Option<(u8, [f64; 3])>,
    /// The viewfinder's tilt (radians) when it last closed: the view is
    /// levelled meanwhile, the next opening takes it back (feedback 585:
    /// leaving the photo mode to change a setting lost the angle).
    pub(super) roll_kept: f32,
    /// The viewfinder's view while it shows, then when it last closed: the
    /// next opening takes it back with the tilt (`app::viewfinder`).
    pub(super) view_kept: Option<crate::snapshot::viewfinder::KeptView>,
    /// The session's photos (`app::photo_reel`).
    pub(super) reel: super::photo_reel::ReelState,
    /// Choosing for the isolation (`app::photo_isolate`): the points asked
    /// of the renderer, this frame's point (window pixels), and the avatar
    /// or linkset under the pointer.
    pub(super) isolate_picks: Vec<(u64, super::photo_isolate::Pick)>,
    pub(super) isolate_point: Option<((f32, f32), super::photo_isolate::Pick)>,
    pub(super) isolate_hover: Option<Uuid>,
    /// The panel's isolation, while a part of a photo is laid out with its
    /// own.
    pub(super) isolation_aside: Option<snapshot::isolate::Isolation>,
    /// The inventory asked for over the picture (`app::photo_inventory`).
    pub(super) inventory_over: super::photo_inventory::PhotoInventory,
    /// The Build tools over it (app/photo_edit.rs).
    pub(super) edit: super::photo_edit::PhotoEdit,
}

/// What "Photo quality" asks before it is turned on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum QualityAsk {
    /// One more GPU loss closes the viewer until then
    /// (`OptionsUi::gpu_close_risk_until`): the question of a higher level.
    Resets(Instant),
    /// The first time (`Settings::quality_warned`).
    First,
}

impl Snapshots {
    /// The session ends: a photo on its way to the inventory or the profile
    /// has no answer to wait for, and one still encoding is not sent, nor
    /// paid for, by the next account.
    /// The same for one still being drawn, and for the last result said: its
    /// item or its post is that account's.
    pub(super) fn end_upload(&mut self) {
        self.upload = None;
        self.confirm = None;
        self.short = None;
        self.detail_wait = None;
        if let Some(job) = self
            .job
            .take_if(|job| matches!(job.purpose, Purpose::Inventory(_) | Purpose::Profile | Purpose::Postcard))
        {
            crash_photo::ended(job.purpose.quiet(), DrawFailure::NoPicture.noted());
        }
        if self.message_item.take().is_some() | std::mem::take(&mut self.message_profile) {
            self.empty_line();
        }
    }

    /// "Photo quality", just switched on, goes off again until its warnings
    /// are answered, one after the other; it stays on with none to ask.
    fn quality_held_off(&mut self, s: &mut snapshot::Settings, close_risk: Option<Instant>, now: Instant) {
        let risk = close_risk.filter(|until| now <= *until && self.quality_resets_answered != Some(*until));
        let first = (!s.quality_warned).then_some(QualityAsk::First);
        self.quality_ask = risk.map(QualityAsk::Resets).or(first);
        s.quality &= self.quality_ask.is_none();
    }

    /// The warning shown was accepted.
    fn quality_accepted(&mut self, s: &mut snapshot::Settings, close_risk: Option<Instant>, now: Instant) {
        match self.quality_ask {
            Some(QualityAsk::Resets(until)) => self.quality_resets_answered = Some(until),
            _ => s.quality_warned = true,
        }
        s.quality = true;
        self.quality_held_off(s, close_risk, now);
    }

    /// A photo is being drawn (the crash report's effects list).
    pub(super) fn drawing(&self) -> bool {
        self.job.is_some()
    }

    /// Whether the photo's order of the transparent surfaces is drawn, the
    /// photo window being open or not (`window`).
    pub(super) fn order_open(&self, window: bool) -> bool {
        order_open(self.job.as_ref().map(|job| job.from_window), window)
    }

    /// The HUDs of the photo whose part this frame draws; None for any other
    /// frame.
    pub(super) fn part_huds(&self) -> Option<&HudChoice> {
        self.part().map(|job| &job.hud_choice)
    }

    /// The isolation of that photo.
    pub(super) fn part_isolation(&self) -> Option<&snapshot::isolate::Isolation> {
        self.part().map(|job| &job.isolation)
    }

    fn part(&self) -> Option<&Job> {
        self.job.as_ref().filter(|_| self.part)
    }

    /// A photo is being drawn (not a preview): the window stands still, or
    /// shows a frame now and then.
    pub(super) fn drawing_photo(&self) -> bool {
        self.job.as_ref().is_some_and(|job| !job.purpose.quiet())
    }

    /// The HUDs of a part were laid out in `view`: those that fill the
    /// photo's frame keep the first one for the others.
    pub(super) fn hold_hud_view(&mut self, view: Option<aurora_render::HudView>) {
        // (not the small picture of the whole photo that shows none)
        if self.part
            && self.capturing.is_some_and(|spec| spec.huds)
            && let Some(job) = &mut self.job
            && job.hud_choice.fill
            && job.hud_choice.view.is_none()
        {
            job.hud_choice.view = view;
        }
    }

    /// A photo taken in the photo mode is under way, and is drawn with what
    /// the mode sets (its lens, light, blur, camera). Not one of several
    /// frames, which stops when the mode closes, unless the mode was already
    /// waiting for it: the photo quality was loading its details, or the price
    /// of an upload is asked. Nor an outfit's, whose square gives the view back
    /// as it closes.
    fn needs_mode(&self) -> bool {
        let leaving = self.mode == ModeState::Leaving;
        self.detail_wait.is_some()
            || (leaving && self.confirm.is_some())
            || self
                .job
                .as_ref()
                .is_some_and(|job| job.from_window && (leaving || job.exposure.is_none()) && !job.purpose.quiet() && !job.purpose.outfit())
    }

    /// The photo mode is opened on purpose while it waited to close: it stays.
    pub(super) fn mode_stays(&mut self) {
        if self.mode == ModeState::Leaving {
            self.mode = ModeState::Open;
        }
    }

    /// The number of the photo begun last.
    pub(super) fn begun(&self) -> u64 {
        self.jobs
    }

    /// A part of the photo under way is asked of the renderer: false for a
    /// photo that has just taken another's place, whose part is still there.
    pub(super) fn part_asked(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.asked)
    }

    /// After a GPU recovery (gpu_recovery.rs): a photo under way is given up,
    /// its frames asked of the lost renderer never come back.
    pub(super) fn gpu_lost(&mut self) {
        if self.job.is_some() {
            log::warn!("photo: given up, the GPU was lost while it was drawn");
            self.give_up(DrawFailure::Lost);
        }
    }

    /// The safe graphics, forced after GPU losses, ended the photo quality
    /// (`safe_graphics.rs`): its step goes, and a crash later in the session
    /// is not laid to it.
    pub(super) fn photo_quality_ended(&mut self) {
        crate::crash::photo_quality(false);
        self.fit = None;
        self.fit_note = false;
        // a photo waiting for its details would be taken at once, of a world
        // half loaded at the Potato level
        if self.detail_wait.take().is_some() {
            log::warn!("photo: given up, the GPU was lost while it waited for its details");
            self.give_up(DrawFailure::Lost);
        }
    }

    /// A new portrait shot is asked for: the reason of the one before is
    /// not its own.
    pub(super) fn forget_portrait_failure(&mut self) {
        self.draw_failures.forget(&PORTRAIT);
    }

    /// The frames of the photo under way, where it is made of several.
    pub(super) fn exposure_mut(&mut self) -> Option<&mut Exposure> {
        self.job.as_mut()?.exposure.as_mut()
    }

    /// The photo under way is given up, and why is said.
    fn give_up(&mut self, why: DrawFailure) {
        if let Some(job) = self.job.take() {
            crash_photo::ended(job.purpose.quiet(), why.noted());
            self.draw_failures.set(job.purpose, why);
        }
        self.say(why.message(), true);
    }

    /// What to say of a photo asked for `purpose` that ended without its
    /// pixels.
    pub(super) fn failure_message(&self, purpose: &Purpose) -> String {
        self.draw_failures.of(purpose).unwrap_or(DrawFailure::NoPicture).message()
    }

    /// What to say of a batch's portrait that never came back: why it was
    /// given up, or that it is late.
    pub(super) fn late_shot_message(&self) -> String {
        self.draw_failures.of(&PORTRAIT).unwrap_or(DrawFailure::Late).message()
    }
}

/// [`Snapshots::order_open`]: while the window is open; the `photo` under way
/// (whether it began with the window open) keeps the order it began in to its
/// last part, the window closed or opened meanwhile: they would not match.
fn order_open(photo: Option<bool>, window: bool) -> bool {
    photo.unwrap_or(window)
}

/// The photo mode, from one look to the next (`App::photo_closing`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ModeState {
    #[default]
    Closed,
    Open,
    /// Closed while a photo needed it: still open, until that one is done.
    Leaving,
}

impl ModeState {
    /// `open`: what the panel says now (`Panels::snapshot`); `photo`: one
    /// under way needs the mode (`Snapshots::needs_mode`). Only a mode that
    /// was open waits: one that another window closed earlier does not come
    /// back.
    fn follow(self, open: bool, photo: bool) -> Self {
        match (self, open) {
            (Self::Leaving, _) | (Self::Open, false) if photo => Self::Leaving,
            (Self::Leaving, _) | (_, false) => Self::Closed,
            (_, true) => Self::Open,
        }
    }
}

/// Photo quality comes on only once the `photo` under way is complete (begun
/// with the window closed, and opened meanwhile): its parts would not match,
/// and MSAA would end the exact order they began in. A preview is drawn
/// again.
fn quality_waits(photo: Option<&Purpose>) -> bool {
    photo.is_some_and(|purpose| !purpose.quiet())
}

/// The photo quality's step for the video memory, and when it was read and
/// changed (`App::photo_quality_fit`).
struct QualityFit {
    step: usize,
    checked: Instant,
    changed: Instant,
    /// Rising from where it came on (`quality::choose`), each step once
    /// the one before has settled; over at the first reading that leaves
    /// no room for the next (not a fresh plan's, `quality_fit_reading`),
    /// or at a step down. The shutter waits for it.
    climbing: bool,
    /// Came on from the user's own settings because the 3D targets were
    /// small (`quality_start`): the first step up is planned afresh, as a
    /// turn-on is, not one step at a time (`quality_fit_from`).
    held_start: bool,
    /// The photo's order of the transparent surfaces it was planned for: the
    /// anti-aliasing follows it (`quality::boosted`).
    order: crate::graphics_presets::BlendMethod,
}

/// Whether the photo quality may step up now, `wait` after its last
/// change, and [`FIT_RAISE_AFTER`] after the 3D targets were last seen
/// small (`App::photo_targets_small`). While the drawing is paused they
/// are a sixteenth of the window on each side, and after a rebuild the
/// video memory refused they are a pixel, so the driver's figures show
/// room the full-size frame does not have: on a card near its budget, a
/// step raised then (a further draw distance, higher shadows) left no room
/// for the targets made again when the drawing resumed, and the world went
/// black behind the video-memory notice. The wait is the longer one even
/// while climbing: the frames of a busy card can take a second or more,
/// and the figures must follow the targets made again first. A step down
/// is never held.
fn quality_may_raise(since_change: Duration, since_small: Option<Duration>, wait: Duration) -> bool {
    since_change >= wait && since_small.is_none_or(|small| small >= FIT_RAISE_AFTER)
}

/// Where the photo quality starts when it comes on: the step the driver's
/// figures allow (`None`, `quality::choose`), or the user's own settings
/// (the last step, `usize::MAX`) when the 3D targets were small within
/// [`FIT_RAISE_AFTER`], whose figures show room that is not there
/// (`quality_may_raise`); it climbs from there once they are back. Turned
/// on just after the drawing resumes (the photo window opened right after
/// the click that brings the viewer back), the first frames still have the
/// small targets, and the figures follow the ones made again.
fn quality_start(since_small: Option<Duration>) -> Option<usize> {
    since_small.is_some_and(|small| small < FIT_RAISE_AFTER).then_some(usize::MAX)
}

/// The step a reading of the photo quality starts from: the one it holds,
/// or none (the step the figures allow, `quality::choose`, as at a turn-on)
/// at the first reading allowed to raise after it came on held back
/// (`quality_start`). Held back, it did not climb: on a card with room,
/// one step every `FIT_SETTLE` from the user's own settings took some
/// twenty seconds and as many rebuilds to reach what a turn-on gives at
/// once.
fn quality_fit_from(step: usize, held_start: bool, may_raise: bool) -> Option<usize> {
    (!(held_start && may_raise)).then_some(step)
}

/// What a reading of the photo quality leaves: its step, whether it still
/// climbs, whether its next step up is still to be planned afresh
/// (`quality_fit_from`), and whether the climb ended at this reading.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FitReading {
    step: usize,
    climbing: bool,
    held_start: bool,
    climbed: bool,
}

/// One reading of the photo quality, from the step it held (`current`)
/// and the step planned (`planned`), planned afresh or not (`fresh`). The
/// climb ends where no step up fits, but not on a fresh plan: that one
/// judges a step up as a turn-on does, its cost doubled, so the next
/// reading still tries the one step. Planned afresh only once, and never
/// after the step changed: the fresh plan counts the step held as the
/// user's own settings, which only the held start is.
fn quality_fit_reading(current: usize, planned: usize, climbing: bool, held_start: bool, fresh: bool, may_raise: bool) -> FitReading {
    if planned == current {
        let climbed = climbing && may_raise && !fresh;
        return FitReading {
            step: current,
            climbing: climbing && !climbed,
            held_start: held_start && !fresh,
            climbed,
        };
    }
    let lowered = planned > current;
    FitReading {
        step: planned,
        climbing: climbing && !lowered && planned > 0,
        held_start: false,
        climbed: false,
    }
}

/// The video memory read again this often while the photo quality is on…
const FIT_EVERY: Duration = Duration::from_secs(1);
/// …but not this soon after a step, while the driver's figures follow
/// the render targets just made or freed (the next step of the climb
/// waits this long)…
const FIT_SETTLE: Duration = Duration::from_secs(2);
/// …and, once it has climbed, a step up only this long after the last
/// change.
const FIT_RAISE_AFTER: Duration = Duration::from_secs(5);

/// AURORA_DEMO_SNAPSHOT=quality-tight: the driver's budget as the photo
/// quality reads it, `room` MB above what the viewer held when it came on,
/// `later` MB from AURORA_DEMO_SNAPSHOT_FRAME (the budget shrinking or
/// growing while the window stays open).
struct DemoTight {
    room: u64,
    later: Option<u64>,
    base: Option<u64>,
}

/// The demo's typed size: 3840 x 2160 in 16:9, its proportions locked.
fn demo_custom_size(s: &mut snapshot::Settings) {
    s.resolution = snapshot::Resolution::Custom;
    s.keep_ratio = true;
    s.custom = [3840, 2160];
    s.set_aspect(snapshot::Aspect::R16x9, (1920, 1080));
}

struct DemoPhoto {
    frame: u64,
    /// AURORA_DEMO_SNAPSHOT_EVERY=<frames>: the photo saved again every
    /// so many frames.
    every: Option<u64>,
    /// None: only the window.
    save: Option<((u32, u32), snapshot::FileFormat, Option<PathBuf>)>,
    full_frame: bool,
    aspect: Option<snapshot::Aspect>,
    /// AURORA_DEMO_SNAPSHOT=full-custom: the full-frame view with a typed
    /// size, its proportions locked.
    custom: bool,
    inventory: Option<DemoInventory>,
    /// AURORA_DEMO_SNAPSHOT=profile | profile-fail: posted to the demo's
    /// web profile (which refuses it with -fail).
    profile: bool,
    /// AURORA_DEMO_SNAPSHOT=postcard | postcard-fail: sent by e-mail, the
    /// demo answering itself (too big with -fail).
    postcard: bool,
    /// AURORA_DEMO_SNAPSHOT=dof | full-dof, then `:<f-number>[:<largest
    /// blur>[:<quality>]]`: the window's depth of field on (f/1.4 by
    /// default), focused by hand on the own avatar (3.3 m).
    dof: Option<crate::dof::PhotoDof>,
    /// AURORA_DEMO_SNAPSHOT=prefs-dof (or the viewfinder's prefsdof): the
    /// Preferences' depth of field on; prefs-dof leaves the window's at
    /// All sharp.
    prefs_dof: bool,
    /// AURORA_DEMO_SNAPSHOT=quality: the window with its photo quality on.
    quality: bool,
    /// AURORA_DEMO_SNAPSHOT=quality-tight[:<MB>[:<MB later>]]: the same
    /// on a card short of memory.
    tight: Option<DemoTight>,
    /// The photo mode's look for the run (classic, panel, full…,
    /// viewfinder…), the setting itself left alone.
    style: Option<crate::settings::PhotoWindowStyle>,
    /// AURORA_DEMO_SNAPSHOT=viewfinder[-essential|-hidden][-menu|-help|
    /// -drawer][-pano][-aperture][-mf|-afc][-point][-frozen][-focus|-shoot|-group]: the
    /// viewfinder, its display, a panel open, its focus mode, and the own
    /// avatar focused (then the photo taken, or the others in view added)
    /// at AURORA_DEMO_SNAPSHOT_FRAME.
    viewfinder: Option<DemoViewfinder>,
    /// AURORA_DEMO_SNAPSHOT=light: sunset, a brighter exposure, the clouds
    /// still and the worn lights off.
    light: bool,
    /// AURORA_DEMO_SNAPSHOT=windlight[-keep]: the library's "Coastal
    /// Sunset" sky and "Murky Water" with the sun turned low in the east,
    /// in the viewfinder with its light panel open; `-keep` keeps that
    /// light (frame 900) and leaves the photo mode (960).
    windlight: Option<bool>,
}

/// What AURORA_DEMO_SNAPSHOT=viewfinder… shows.
struct DemoViewfinder {
    display: crate::snapshot::viewfinder::Display,
    menu: bool,
    help: bool,
    drawer: bool,
    /// The drawer's tab.
    tab: crate::ui::snapshot::Tab,
    /// The 360° format.
    pano: bool,
    /// A typed size of 3840 x 2160, its proportions locked: as it is
    /// (false), or turned by its button (true).
    custom: Option<bool>,
    /// The lens ring on the aperture.
    aperture: bool,
    light: bool,
    focus_mode: Option<crate::dof::PhotoFocus>,
    point: bool,
    focus: bool,
    shoot: bool,
    /// After the own avatar's focus, the other avatars in view added to
    /// it (Shift + click: the group focus).
    group: bool,
    /// The aperture ring on All sharp (the window's depth of field off).
    sharp: bool,
    /// The camera pad, the self-timer (2 s), AE-L, the controls on hover
    /// or hidden.
    pad: bool,
    timer: bool,
    ael: bool,
    /// The world frozen (avatars, animations, objects, particles…).
    frozen: bool,
    controls: crate::snapshot::viewfinder::OnScreen,
    /// The camera tilted clockwise (degrees; 0: straight): 20° with
    /// `tilt`, a quarter turn with `tilt90` (the level turns the other
    /// way, the AF frame keeps the head's size).
    tilt: f32,
    /// The poser opened over the viewfinder (the dock's Poser, #1389).
    poser: bool,
    /// The inventory opened over it (the dock's Inventory, #2349).
    inventory: bool,
    /// Edit on, with an object selected (the dock's Edit).
    edit: bool,
    /// The dock's right-click menu open.
    dock_menu: bool,
    /// The photo's "Interface" on: a photo from the viewfinder has none.
    interface: bool,
    /// The warning of a first "Photo quality" shown (`qualitywarn`).
    quality_warning: bool,
}

/// AURORA_DEMO_SNAPSHOT=inventory…: the photo sent to the inventory.
struct DemoInventory {
    size: inventory::TextureSize,
    /// The price is confirmed 60 frames after it is asked.
    confirm: bool,
    /// A balance below the price.
    poor: bool,
}

impl Snapshots {
    /// The photo window's line (an outcome), said anew.
    pub(super) fn say(&mut self, text: String, error: bool) {
        self.message = Some((text, error));
        self.message_seq = self.message_seq.wrapping_add(1);
        self.covered = None;
    }

    /// The line empty again (a new photo), nothing left to come back in it.
    pub(super) fn empty_line(&mut self) {
        self.message = None;
        self.covered = None;
    }

    /// A refusal said in that line for a time. What it covers is set aside,
    /// not lost: an upload already done keeps its result and its action. A
    /// refusal over another keeps what the first one covered.
    fn say_refusal(&mut self, text: String) {
        let covered = self.covered.take().unwrap_or_else(|| (self.message.clone(), self.notice.clone()));
        self.notice = Some(text.clone());
        self.say(text, false);
        self.covered = Some(covered);
    }

    /// The line says a refusal: `covered` is set only while it does.
    fn refusal_said(&self) -> bool {
        self.covered.is_some()
    }

    /// A LUT import's outcome. A refusal still said (a file dialog opened
    /// while the tables were read) is not put away: the outcome takes the
    /// place of what it covers, and comes once it ends. It is a notice: said
    /// under a photo's progress too, with no action of an earlier result.
    fn say_outcome(&mut self, text: String, error: bool) {
        let notice = Some(text.clone());
        match &mut self.covered {
            Some(covered) => *covered = (Some((text, error)), notice),
            None => {
                self.notice = notice;
                self.say(text, error);
            }
        }
    }

    /// The refusal is over: the line says the one that still holds (`next`),
    /// if any, or again what they covered; nothing changes when it says
    /// something else since (a result, an error).
    fn unrefuse(&mut self, refusal: &str, next: Option<&str>) {
        if self.message.as_ref().is_some_and(|(text, _)| text == refusal) {
            match next {
                Some(next) => self.say_refusal(next.to_owned()),
                None => (self.message, self.notice) = self.covered.take().unwrap_or_default(),
            }
        }
    }

    /// The previous outcome is not a real new photo's: drop its line, as its
    /// stored draw failure is dropped when the photo starts. Quiet previews
    /// and requests rejected during a 360° capture must not erase an outcome
    /// that is already being shown (#6530).
    pub(super) fn clear_message_for_photo(&mut self, purpose: &Purpose, capturing: bool, now: f64) {
        if !capturing && !purpose.quiet() {
            // The viewfinder mirrors the same outcome on its own line; drop
            // its copy too when it is the one being cleared, so the stale
            // failure does not linger there until it expires, nor its time
            // hold back the photo's progress.
            if let Some((text, _)) = &self.message {
                self.vf.unsay(text, None, now);
            }
            self.empty_line();
        }
    }

    /// The photo window's latest photos read again from the folder (one of
    /// them deleted).
    pub(super) fn gallery_reread(&mut self) {
        self.gallery_folder = None;
    }

    /// A LUT import asked by `asker`, `open` being the file dialog already
    /// open (`App::photo_open_dialog`): refused with that dialog's title, or
    /// with `None` while the tables chosen are still being read, nothing
    /// recorded either way, so the import under way still brings its table
    /// where it was asked; else the table goes to `asker`'s looks.
    fn lut_import_ask(&mut self, asker: Asker, open: Option<&'static str>) -> Result<(), Option<&'static str>> {
        if open.is_some() || self.lut_import.is_some() {
            return Err(open);
        }
        self.lut_import_for = asker;
        Ok(())
    }

    /// The tables' list and its import are followed: something shows them
    /// (`shown`), or an import is under way. Its window can be closed while
    /// the tables chosen are read: they are kept and picked at once, not
    /// when one of those windows opens again.
    fn luts_followed(&self, shown: bool) -> bool {
        shown || self.lut_import.is_some()
    }
}

impl Default for Snapshots {
    fn default() -> Self {
        Snapshots {
            ui: Default::default(),
            job: None,
            draw_failures: Failures::default(),
            memory_full: false,
            capturing: None,
            part: false,
            jobs: 0,
            preview: None,
            preview_for: None,
            preview_wanted: false,
            was_open: false,
            mode: ModeState::default(),
            camera: None,
            camera_moved: None,
            saving: None,
            message: None,
            message_seq: 0,
            last_saved: None,
            gallery: Vec::new(),
            gallery_folder: None,
            thumbs: crossbeam_channel::unbounded(),
            held: None,
            held_view: None,
            dialog: None,
            dialog_title: "",
            folder_text: None,
            luts: None,
            lut_import: None,
            lut_picking: Default::default(),
            refusals: Vec::new(),
            covered: None,
            lut_dialog_title: "",
            lut_import_for: Asker::Photo,
            look_focus: None,
            world_ui: Default::default(),
            look_thumbs: Default::default(),
            quiet: false,
            to_disk: false,
            confirm: None,
            short: None,
            quality_ask: None,
            quality_resets_answered: None,
            upload: None,
            message_item: None,
            message_profile: false,
            notice: None,
            detail_wait: None,
            detail_ready: false,
            fit: None,
            targets_small_at: None,
            fit_note: false,
            gpu_cost: Default::default(),
            target_bytes: None,
            target_memory: None,
            world_freeze: None,
            free_flying: false,
            free_opened_controls: false,
            settings_changed: false,
            web_auth: Default::default(),
            demo_profile: None,
            demo: None,
            vf: Default::default(),
            beep: None,
            tick: None,
            click: None,
            vf_tick_slot: None,
            quality_drawn: None,
            placed_lit: Vec::new(),
            placed_window: false,
            placed_kept: Default::default(),
            world_out: false,
            placed_gizmo: Default::default(),
            effects_at: None,
            canvas: Default::default(),
            strobe: Default::default(),
            lens: Default::default(),
            drop_frame: false,
            placed_from: None,
            roll_kept: 0.0,
            view_kept: None,
            reel: Default::default(),
            isolate_picks: Vec::new(),
            isolate_point: None,
            isolate_hover: None,
            isolation_aside: None,
            inventory_over: Default::default(),
            edit: Default::default(),
        }
    }
}

impl App {
    /// The photo mode closed (Escape, its cross, the toolbar) while a photo
    /// taken in it is drawn closes once the photo is complete: its lens, its
    /// light, its blur and its camera go with it, and the parts left would be
    /// of another picture. Asked where it may just have closed: as a frame
    /// begins, before anything of it follows the mode, and once its window or
    /// viewfinder is laid out.
    pub(super) fn photo_closing(&mut self) {
        if self.photo_isolate_demo_closes() {
            self.panels.snapshot = false;
        }
        let photo = self.in_world() && !self.outfit_portrait_studio() && self.snapshots.needs_mode();
        let was = self.snapshots.mode;
        let mode = was.follow(self.panels.snapshot, photo);
        self.snapshots.mode = mode;
        self.panels.snapshot = mode != ModeState::Closed;
        if was == ModeState::Leaving && mode == ModeState::Closed {
            log::info!("photo mode: closed after its photo");
        }
        if was == ModeState::Leaving || mode != ModeState::Leaving {
            return;
        }
        log::info!("photo mode: closes after its photo");
        // (the window stands still while the parts are drawn: the line shows
        // over the photo quality's loading, seconds long)
        if self.snapshots.detail_wait.is_some() {
            let now = self.egui_ctx.input(|i| i.time);
            let text = aurora_i18n::tr!("photo-closes-after");
            self.snapshots.say(text.to_owned(), false);
            self.snapshots.vf.say(text, false, now);
        }
    }

    /// At the start of a frame: the instant the world shows while a photo
    /// is drawn in several parts, the first part's from its frame to the
    /// last part's (`snapshot::Hold`); None otherwise.
    /// The world frozen by the photo mode shows its instant throughout,
    /// the photo's parts included.
    pub(super) fn photo_hold(&mut self, now: Instant) -> Option<snapshot::Hold> {
        // (the Director's offline render keeps a clock of its own)
        if let Some(hold) = self.director_render_hold(now) {
            return Some(hold);
        }
        let clock = self.start.elapsed().as_secs_f32();
        let frozen = self.photo_freeze_world(now, clock);
        let Some(job) = self.snapshots.job.as_mut() else {
            return frozen;
        };
        let now = frozen.unwrap_or(snapshot::Hold {
            at: now,
            clock,
            later: false,
        });
        let (part, parts) = job.frame();
        snapshot::Hold::for_part(parts, part, &mut job.hold, now).or(frozen)
    }

    /// The world frozen for the photo (issue #1154), from the switch to the
    /// photo mode's end: what moves holds still (avatars, animations,
    /// objects, particles, flexible prims, animated textures, water,
    /// clouds), the camera flies on. LLFloater360Capture::freezeWorld
    /// (indra/newview/llfloater360capture.cpp, originally LGPL 2.1) pauses
    /// every character, sets FreezeTime and stops the particles and the
    /// clouds the same way.
    fn photo_freeze_world(&mut self, now: Instant, clock: f32) -> Option<snapshot::Hold> {
        // (a start and its arrival handled in one frame still count)
        let teleport = self.world.take_teleport_began() || self.world.teleporting;
        // (the Director's window has the switch too)
        if !freeze_world_kept(self.panels.snapshot || self.panels.director, self.in_world(), teleport) {
            if self.snapshots.ui.freeze_world && teleport {
                log::info!("world freeze ended by a teleport");
            }
            self.snapshots.ui.freeze_world = false;
        }
        if teleport {
            self.painting_forget();
        }
        // (a 360° snapshot holds the world still while its faces are drawn)
        let wanted = self.snapshots.ui.freeze_world || (self.capture_360.capturing() && self.in_world());
        if wanted != self.snapshots.world_freeze.is_some() {
            self.snapshots.world_freeze = wanted.then_some(snapshot::Hold {
                at: now,
                clock,
                later: false,
            });
            self.world.freeze_motion(wanted.then_some(now));
            // every avatar and animated object holds its pose
            // (LLCharacter::requestPause)
            self.scene.pause_all_skeletons = wanted;
        }
        self.snapshots.world_freeze
    }

    /// Whether this frame's 3D drawing is paused behind
    /// (texture_budget::Background::paused, busy_pause.rs): not for a frame
    /// that carries a part of a photo. No part is asked while the drawing is
    /// paused for memory (`snapshot::PausedWait`), but the pause can begin
    /// after the part of the frame was asked, or while one asked is still on
    /// its way; the busy card's pause only ends after the frame of a photo's
    /// first part. Drawn paused, it was only sky (the empty lists, at a
    /// sixteenth of its size).
    pub(super) fn scene_paused(&self) -> bool {
        self.drawing_paused() && self.snapshots.capturing.is_none()
    }

    /// Whether the photo mode holds the world still.
    pub(super) fn photo_world_frozen(&self) -> bool {
        self.snapshots.world_freeze.is_some()
    }

    /// Before a frame is laid out: the photo frame it carries, if any.
    pub(super) fn photo_frame(&mut self, renderer: &mut Renderer) -> Option<PhotoFrame> {
        self.snapshots.part = false;
        if let Some(frame) = self.director_render_photo_frame(renderer) {
            return Some(frame);
        }
        let textures = &self.scene.textures;
        // (the textures all at their last level wait as the pause does:
        // gaming mode ends for a photo, its textures load again, #4155)
        let paused = textures.drawing_paused() || textures.wants_dropped();
        let (pending, passes) = (textures.pending_in_view(), textures.wants_passes());
        let whole = self.photo_needs_context();
        let settles = self.studio_settles();
        let (per_pixel, _) = self.photo_pixel_cost(renderer);
        // (again for each step: Ray Reconstruction can be refused on the way)
        let asks = self.snapshots.job.as_ref().is_some_and(|job| !job.asked);
        let costly = asks.then(|| self.photo_costly(renderer));
        let s = &mut self.snapshots;
        s.capturing = None;
        // a 360° snapshot's face first: the photo's own parts wait for it
        if let Some(frame) = self.capture_360.photo_frame(renderer.size(), self.settings.render_scale_percent) {
            s.capturing = renderer.snapshot_request;
            return Some(frame);
        }
        let job = s.job.as_mut()?;
        if let Some(costly) = costly {
            job.noted.effects = costly;
        }
        // (a part already asked is drawn all the same: the frame that
        // carries it draws the scene, `App::scene_paused`)
        if !job.asked {
            let waited = job.paused.waiting();
            match job.paused.next(Instant::now(), paused, pending, passes) {
                PausedPart::Draw if waited => {
                    log::info!(
                        "photo: the 3D drawing and the textures are back, drawn from its first part ({pending} textures in view left)"
                    );
                }
                PausedPart::Draw => {}
                PausedPart::Wait => {
                    job.note_wait(per_pixel, &s.gpu_cost);
                    return None;
                }
                PausedPart::StartOver => {
                    log::info!(
                        "photo: the 3D drawing is paused behind or the textures dropped (gaming mode), the photo waits for them ({} of {} part(s) drawn, drawn again)",
                        job.next,
                        job.tiles.len()
                    );
                    let tiles = std::mem::take(&mut job.tiles);
                    job.restart(tiles, whole);
                    job.note_wait(per_pixel, &s.gpu_cost);
                    job.first = true;
                    return None;
                }
            }
        }
        if !job.asked
            && let Some(exposure) = &mut job.exposure
        {
            let now = Instant::now();
            // (nor before the view it reads its indirect light from is whole;
            // then the window has its turn now and then)
            let rests = if exposure.figures().is_some() {
                s.strobe.rests()
            } else {
                s.canvas.rests()
            };
            if !exposure.ready(rests, settles, now) || exposure.window_due(now) {
                return None;
            }
        }
        if job.asked {
            if renderer.failed() || renderer.device_lost() {
                // the frame asked never came back (the render thread is gone)
                log::warn!("photo: the frame of part {} was not drawn", job.next + 1);
                s.give_up(DrawFailure::Lost);
                return None;
            }
            // the GPU still had the frame before (the photo quality just
            // switched on, a part that took long): no frame was built and the
            // part is still asked, so this frame carries it again
            let since = *job.waiting.get_or_insert_with(Instant::now);
            if since.elapsed() > PHOTO_WAIT {
                // a GPU that never finishes, though not lost: the photo
                // is given up, not drawn later for nobody
                log::warn!(
                    "photo: part {} waited {:?} for the render thread: given up",
                    job.next + 1,
                    PHOTO_WAIT
                );
                renderer.drop_snapshot();
                s.give_up(DrawFailure::Late);
                return None;
            }
            if job.waited == 0 {
                log::info!("photo: part {} waits for the render thread", job.next + 1);
            }
            job.waited += 1;
        }
        let scale = snapshot::viewfinder_scale(job.size, renderer.size(), self.settings.render_scale_percent);
        if let ContextPass::Pending((width, height)) = job.context {
            // the whole photo, for the tiles' occlusion: nothing of it is kept
            let spec = SnapshotSpec {
                width,
                height,
                interface: false,
                huds: false,
                photo: (width, height),
                cube: None,
                id: job.timed(),
                preview: job.purpose.quiet(),
                more: false,
            };
            if !job.asked {
                job.note_step(crash_photo::Step::Depth, (width, height), per_pixel, &s.gpu_cost);
            }
            renderer.snapshot_request = Some(spec);
            job.asked = true;
            job.more = false;
            s.capturing = Some(spec);
            s.part = true;
            return Some(PhotoFrame {
                aspect: job.size.0 as f32 / job.size.1.max(1) as f32,
                tile: Mat4::IDENTITY,
                // (the tiles' levels of detail: the same depth)
                height: job.size.1,
                scale,
                reduced: job.supersample,
                look: None,
                context: aurora_render::PhotoContext::Record,
                cube_face: false,
            });
        }
        let tile = job.tiles[job.next].draw;
        let single = job.tiles.len() == 1;
        let spec = SnapshotSpec {
            width: tile.width,
            height: tile.height,
            // tiles are laid out for the whole photo: no interface, which
            // the window places on its own screen
            interface: job.interface && single,
            huds: job.huds,
            photo: job.size,
            cube: None,
            id: job.timed(),
            preview: job.purpose.quiet(),
            more: job.exposure.as_ref().is_some_and(Exposure::more),
        };
        // (once a part, whatever the frames it takes)
        if !job.asked && job.exposure.as_ref().is_none_or(Exposure::begins) {
            let part = crash_photo::Step::Part(job.next as u32 + 1);
            job.note_step(part, (tile.width, tile.height), per_pixel, &s.gpu_cost);
        }
        renderer.snapshot_request = Some(spec);
        job.asked = true;
        job.more = spec.more;
        s.capturing = Some(spec);
        s.part = true;
        // the look in the photo's own pixels, from the corner of the part
        // drawn; the tiles share the histogram of the live view's last frame
        let place = Placement {
            origin: [-(tile.x as f32), -(tile.y as f32)],
            photo: job.photo,
            scale: job.size.1 as f32 / job.photo.1.max(1) as f32,
        };
        let look = looks::frame_look(&job.looks, place, None, !single, job.focus);
        Some(PhotoFrame {
            aspect: job.size.0 as f32 / job.size.1.max(1) as f32,
            tile: if single {
                Mat4::IDENTITY
            } else {
                snapshot::tile_matrix(job.size, tile)
            },
            height: job.size.1,
            scale,
            reduced: job.supersample,
            look,
            context: if job.context == ContextPass::Drawn {
                aurora_render::PhotoContext::Use
            } else {
                aurora_render::PhotoContext::None
            },
            cube_face: false,
        })
    }

    /// The GPU time of a frame just reported, as a photo would spend it
    /// (its traced passes run more rounds), which plans the photo's passes
    /// (`snapshot::GpuCost`), and the video memory its targets take.
    pub(super) fn photo_gpu_time(&mut self, stats: &aurora_render::RenderStats) {
        self.snapshots.gpu_cost.note(stats.gpu_photo_ms, stats.gpu_pixels);
        crash_photo::measured(stats.gpu_snapshot);
        self.snapshots.memory_full = stats.video_memory_full;
        if stats.target_bytes_per_pixel.is_some() {
            self.snapshots.target_bytes = stats.target_bytes_per_pixel;
            self.snapshots.target_memory = stats.target_memory;
        }
    }

    /// After a frame was drawn: the part of the photo it carried.
    pub(super) fn photo_drawn(&mut self, renderer: &mut Renderer) {
        // (one of the frames whose light is added up: nothing of it comes back,
        // the next one is asked once the renderer has it)
        if let Some(job) = self.snapshots.job.as_mut().filter(|job| job.asked && job.more) {
            if renderer.snapshot_request.is_none() {
                job.asked = false;
                job.waited = 0;
                job.waiting = None;
                if let Some(exposure) = &mut job.exposure {
                    exposure.drawn();
                }
            }
            return;
        }
        let Some(answer) = renderer.snapshot.take() else {
            return;
        };
        // (for a photo drawn again, read before the job is borrowed)
        let whole = self.photo_needs_context();
        let Some(size) = self.snapshots.job.as_ref().map(|job| job.size) else {
            return;
        };
        let Some(job) = self.snapshots.job.as_mut() else {
            return;
        };
        job.asked = false;
        if job.waited > 0 {
            log::info!("photo: part {} drawn after {} frame(s) of waiting", job.next + 1, job.waited);
            job.waited = 0;
        }
        job.waiting = None;
        if let ContextPass::Pending(size) = job.context {
            // (its pixels are not the photo's; a frame that did not come
            // back leaves the tiles without it, as before)
            job.context = if answer.is_some_and(|(w, h, _)| (w, h) == size) {
                ContextPass::Drawn
            } else {
                log::warn!("photo: the whole photo's depth was not drawn, the tiles go without it");
                ContextPass::None
            };
            return;
        }
        let pass = job.tiles[job.next];
        let pass_pixels = u64::from(pass.draw.width) * u64::from(pass.draw.height);
        let answer = answer.filter(|(w, h, _)| (*w, *h) == (pass.draw.width, pass.draw.height));
        // a pass the driver ended (the GPU reset under it, past its time
        // limit) reads back black, its alpha opaque, and one the renderer
        // could not draw (the video memory refused what it needs) sends no
        // frame: drawn again from the start in smaller parts, for the rest of
        // the photo. A black part no larger than the window's frame, which is
        // drawn every frame, is not split: its black is real (a dark scene, a
        // look's bars) and kept. A part with no frame is split below the
        // window's size too (a card over its budget cannot hold the live
        // frame either), and gives the photo up once the parts are down to
        // `snapshot::MIN_REFUSED_PIXELS`
        let interface = job.interface;
        let overlaid = job.tiles.len() == 1 && interface;
        if snapshot::draw_again(answer.as_ref().map(|(_, _, pixels)| pixels.as_slice()), job.cutout, overlaid)
            && !renderer.device_lost()
            && if answer.is_none() {
                self.snapshots.gpu_cost.refused(pass_pixels)
            } else {
                self.snapshots.gpu_cost.failed(pass_pixels, renderer.size())
            }
        {
            let part = (job.next + 1, job.tiles.len());
            let missing = answer.is_none();
            let tiles = self.photo_tiles(renderer, size, interface);
            log::warn!(
                "photo: part {} of {} ({} x {}) {}: drawn again in {} part(s)",
                part.0,
                part.1,
                pass.draw.width,
                pass.draw.height,
                if missing {
                    "was not drawn"
                } else {
                    "came back black (a GPU reset, or a black part)"
                },
                tiles.len()
            );
            if let Some(job) = self.snapshots.job.as_mut() {
                job.noted.again += 1;
                job.restart(tiles, whole);
            }
            return;
        }
        let Some((_, _, pixels)) = answer else {
            log::warn!("photo: part {} of {} not drawn", job.next + 1, job.tiles.len());
            let why = if renderer.device_lost() {
                DrawFailure::Lost
            } else if self.snapshots.memory_full {
                DrawFailure::Memory
            } else {
                DrawFailure::NoPicture
            };
            self.snapshots.give_up(why);
            return;
        };
        // the device lost under the pass: nothing it read back is the photo
        if renderer.device_lost() {
            log::warn!(
                "photo: the GPU was lost while part {} of {} was drawn",
                job.next + 1,
                job.tiles.len()
            );
            self.snapshots.give_up(DrawFailure::Lost);
            return;
        }
        if job.tiles.len() == 1 {
            job.pixels = pixels;
        } else {
            if job.pixels.is_empty() {
                job.pixels = vec![0; job.size.0 as usize * job.size.1 as usize * 4];
            }
            snapshot::stitch(&mut job.pixels, job.size.0, pass, &pixels);
        }
        job.next += 1;
        if let Some(exposure) = &mut job.exposure {
            exposure.drawn();
        }
        if job.next < job.tiles.len() {
            return;
        }
        let Some(mut job) = self.snapshots.job.take() else {
            return;
        };
        crash_photo::ended(job.purpose.quiet(), crash_photo::End::Drawn);
        let (quiet, batch) = (job.purpose.quiet(), job.purpose.outfit() && self.outfit_batch.is_some());
        let untraced = !quiet && self.ray_tracing_aside.picture(batch);
        self.picture_drawn(quiet, batch, untraced);
        let render_ms = job.started.elapsed().as_millis();
        if let Some(pictures) = job.exposure.as_ref().and_then(Exposure::pictures) {
            let work = snapshot::true_lens::Work {
                pixels: snapshot::drawn_pixels(&job.tiles),
                parts: job.tiles.len(),
                count: pictures,
            };
            self.snapshots.lens.pace.photo(job.started.elapsed().as_secs_f32(), work);
        }
        if !job.purpose.quiet() {
            log::info!(
                "photo: {} x {} drawn in {} part(s), {render_ms} ms",
                job.size.0,
                job.size.1,
                job.tiles.len()
            );
        }
        if job.supersample > 1 {
            // back to the photo's size: each pixel the mean of the ones drawn
            let t0 = Instant::now();
            let (w, h) = (job.size.0 / job.supersample, job.size.1 / job.supersample);
            let (_, _, px) = save::downscale(job.size.0, job.size.1, &job.pixels, w.max(h));
            job.size = (w, h);
            job.pixels = px;
            log::info!("photo: reduced to {w} x {h} in {} ms", t0.elapsed().as_millis());
        }
        match job.purpose {
            Purpose::Preview => {
                let image = egui::ColorImage::from_rgba_unmultiplied([job.size.0 as usize, job.size.1 as usize], &job.pixels);
                self.snapshots.preview = Some(self.egui_ctx.load_texture("photo_preview", image, egui::TextureOptions::LINEAR));
            }
            Purpose::Hold => {
                let side = renderer.size().0.max(renderer.size().1);
                self.photo_hold_pixels(job.size, job.pixels, job.cutout, side);
                self.photo_shutter();
            }
            Purpose::Save(path) => self.photo_save(job.size, job.pixels, path, job.cutout),
            Purpose::Inventory(cost) => self.photo_encode(job.size, job.pixels, cost, job.cutout),
            Purpose::Profile => self.photo_post(job.size, job.pixels, job.cutout),
            Purpose::Postcard => self.photo_postcard(job.size, job.pixels, job.cutout),
            Purpose::Outfit(request) => {
                self.inventory_images.photo = None;
                self.prepare_inventory_photo(request, job.size.0, job.size.1, job.pixels);
            }
            Purpose::Portrait { preview } => self.outfit_portrait_drawn(preview, job.portrait, job.size, job.pixels, job.cutout),
        }
    }

    /// The size of the photo for the chosen destination: the disk's
    /// settings, or the inventory's size before it becomes a texture.
    pub(super) fn photo_size(&self, window: (u32, u32)) -> (u32, u32) {
        // the outfit's photo mode: its square
        if self.outfit_photo_mode() {
            return (OUTFIT_PHOTO_SIDE, OUTFIT_PHOTO_SIDE);
        }
        self.photo_size_for(self.snapshots.ui.destination, window)
    }

    /// Hold a photo (the freeze frame, or one of the reel sent again):
    /// "Take" and the destinations send it; shown at the screen's `side`,
    /// reduced on a worker.
    pub(super) fn photo_hold_pixels(&mut self, size: (u32, u32), rgba: Vec<u8>, cutout: bool, side: u32) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (w, h) = size;
        let view = rgba.clone();
        std::thread::spawn(move || {
            let _ = tx.send(save::downscale(w, h, &view, side));
        });
        self.snapshots.held_view = Some(rx);
        self.snapshots.held = Some(Held {
            width: w,
            height: h,
            rgba,
            cutout,
            texture: None,
        });
    }

    /// Save pixels to disk now, named and formatted as "Take" would (a
    /// photo of the reel saved again).
    pub(super) fn photo_save_pixels(&mut self, size: (u32, u32), rgba: Vec<u8>, cutout: bool) {
        if !self.photo_busy() {
            self.photo_save(size, rgba, None, cutout);
        }
    }

    /// The size of a photo for `destination` (`photo_size`).
    pub(super) fn photo_size_for(&self, destination: Destination, window: (u32, u32)) -> (u32, u32) {
        let s = &self.settings.snapshot;
        match destination {
            Destination::Disk => s.size(window),
            Destination::Inventory => inventory::capture_size(s.aspect, s.inventory_size, window),
            Destination::Profile => profile::capture_size(s.aspect, s.profile_size, window),
            Destination::Email => profile::capture_size(s.aspect, s.postcard_size, window),
        }
    }

    /// The web profile a post goes to: the grid's with the login's OpenID
    /// cookie, or the demo's server.
    fn photo_profile_web(&mut self) -> Option<profile::Web> {
        let user_agent = crate::media::user_agent();
        if self.demo {
            if self.snapshots.demo_profile.is_none() {
                let fail = std::env::var("AURORA_DEMO_SNAPSHOT").is_ok_and(|m| m == "profile-fail");
                match profile::demo::start(fail) {
                    Ok(server) => self.snapshots.demo_profile = Some(server),
                    Err(e) => log::warn!("photo: demo web profile not started: {e}"),
                }
            }
            let server = self.snapshots.demo_profile.as_ref()?;
            return Some(profile::Web {
                profile: server.url.clone(),
                openid: profile::demo::OPENID.into(),
                openid_host: profile::demo::SIGN_IN_HOST.into(),
                user_agent,
            });
        }
        let login = self.world.login.as_ref()?;
        let base = profile::grid_web_profile(&self.settings.grid, &login.raw["web_profile_url"].to_string_value())?;
        let (cookie, raw) = self.media.openid.current()?;
        Some(profile::Web {
            profile: profile::profile_url(&base)?,
            openid: raw,
            openid_host: cookie.domain,
            user_agent,
        })
    }

    /// What the window shows of a photo for the profile feed.
    pub(super) fn photo_profile_view(&self, window: (u32, u32)) -> ProfileView {
        ProfileView {
            connected: self.demo || self.world.login.is_some(),
            ready: self.demo || (self.world.login.is_some() && self.media.openid.current().is_some()),
            size: self.photo_size(window),
        }
    }

    /// "Post" (LLPanelSnapshotProfile::onSend): the held photo or a new one.
    fn photo_to_profile(&mut self, renderer: &Renderer) {
        if self.photo_busy() {
            return;
        }
        if let Some(held) = &self.snapshots.held {
            let (size, rgba, cutout) = ((held.width, held.height), held.rgba.clone(), held.cutout);
            self.photo_post(size, rgba, cutout);
            return;
        }
        self.photo_job(Purpose::Profile, renderer);
    }

    /// Encode the PNG and post it, off the main thread: the session cookie
    /// of the web profile first when it is not known for this login.
    fn photo_post(&mut self, size: (u32, u32), rgba: Vec<u8>, cutout: bool) {
        let Some(web) = self.photo_profile_web() else {
            self.snapshots.say(aurora_i18n::tr!("photo-profile-not-ready").to_owned(), true);
            return;
        };
        self.snapshots.reel.start(size, &rgba, cutout, &self.world.agent_id);
        let caption: String = self.snapshots.ui.caption.chars().take(profile::MAX_CAPTION).collect();
        let add_location = self.settings.snapshot.profile_location;
        let auth = self.snapshots.web_auth.clone();
        let (tx, rx) = crossbeam_channel::unbounded();
        self.net.runtime().spawn(async move {
            let encoded = tokio::task::spawn_blocking(move || profile::encode_png(size.0, size.1, &rgba)).await;
            let png = match encoded {
                Ok(Ok(png)) => png,
                Ok(Err(e)) => {
                    log::warn!("photo: PNG not encoded: {e}");
                    let _ = tx.send(ProfileStep::Done(Err(profile::Error::ConfigData)));
                    return;
                }
                Err(_) => return,
            };
            // nobody listens any more: the session ended (`end_upload`), and
            // its photo is not posted
            if tx.send(ProfileStep::Encoded(png.len())).is_err() {
                return;
            }
            let known = auth
                .lock()
                .as_ref()
                .filter(|(openid, _)| *openid == web.openid)
                .map(|(_, a)| a.clone());
            let cookie = match known {
                Some(cookie) => cookie,
                None => match profile::auth_cookie(&web).await {
                    Ok(cookie) => {
                        *auth.lock() = Some((web.openid.clone(), cookie.clone()));
                        cookie
                    }
                    Err(e) => {
                        let _ = tx.send(ProfileStep::Done(Err(e)));
                        return;
                    }
                },
            };
            // (asked again: the cookie took its time)
            if tx.send(ProfileStep::Encoded(png.len())).is_err() {
                return;
            }
            let result = profile::post(&web, &cookie, png, &caption, add_location).await;
            let _ = tx.send(ProfileStep::Done(result));
        });
        self.snapshots.upload = Some(Upload::Profile { rx, bytes: None });
        self.photo_shutter();
    }

    /// What the window shows of a postcard: the region takes them
    /// (SendPostcard), or the demo.
    pub(super) fn photo_email_view(&self, window: (u32, u32)) -> EmailView {
        EmailView {
            available: self.demo || self.world.main_has_cap("SendPostcard"),
            size: self.photo_size(window),
            sender: self.photo_postcard_sender(),
        }
    }

    /// "Send" (LLPanelSnapshotPostcard::onSend): the recipients checked
    /// first (PromptRecipientEmail), then the held photo or a new one.
    fn photo_to_postcard(&mut self, renderer: &Renderer) {
        if self.photo_busy() {
            return;
        }
        if !aurora_net::postcard::valid_recipients(&self.snapshots.ui.postcard.to) {
            let text = aurora_i18n::tr!("photo-email-bad-recipient");
            self.snapshots.say(text.to_owned(), true);
            self.photo_vf_error(text);
            return;
        }
        if let Some(held) = &self.snapshots.held {
            let (size, rgba, cutout) = ((held.width, held.height), held.rgba.clone(), held.cutout);
            self.photo_postcard(size, rgba, cutout);
            return;
        }
        self.photo_job(Purpose::Postcard, renderer);
    }

    /// Our full name, the sender's while "From" is empty
    /// (LLAgentUI::buildFullname).
    fn photo_postcard_sender(&self) -> String {
        self.world
            .legacy_name(&self.world.agent_id)
            .unwrap_or_else(|| self.world.own_name())
    }

    /// The postcard's fields, with the defaults of an empty name, subject
    /// or message (LLPanelSnapshotPostcard::onOpen, missingSubjMsgAlertCallback).
    fn photo_postcard_fields(&self) -> aurora_net::postcard::Postcard {
        let form = &self.snapshots.ui.postcard;
        let or = |text: &str, default: &str| {
            if text.trim().is_empty() {
                default.to_owned()
            } else {
                text.to_owned()
            }
        };
        let own = self.photo_postcard_sender();
        // the sender's address, off Second Life only (OpenSim compatibility)
        let from = (self.settings.grid == crate::settings::GridChoice::Custom)
            .then(|| self.world.user_info.info.as_ref().map(|i| i.email.clone()))
            .flatten()
            .filter(|e| !e.is_empty());
        aurora_net::postcard::Postcard {
            to: form.to.trim().to_owned(),
            name: or(&form.name, &own),
            subject: or(&form.subject, aurora_i18n::tr!("photo-email-default-subject")),
            message: or(&form.message, aurora_i18n::tr!("photo-email-default-message")),
            pos_global: self.world.agent_global().map_or([0.0; 3], |g| g.to_array()),
            from,
        }
    }

    /// Encode the JPEG and send the postcard, off the main thread; the
    /// demo has no simulator and answers itself (AURORA_DEMO_SNAPSHOT=
    /// postcard-fail: refused).
    pub(super) fn photo_postcard(&mut self, size: (u32, u32), rgba: Vec<u8>, cutout: bool) {
        let url = self.world.main().and_then(|r| r.caps.get("SendPostcard").cloned());
        if url.is_none() && !self.demo {
            self.snapshots.say(aurora_i18n::tr!("photo-email-unavailable").to_owned(), true);
            return;
        }
        self.snapshots.reel.start(size, &rgba, cutout, &self.world.agent_id);
        let postcard = self.photo_postcard_fields();
        let quality = self.settings.snapshot.jpeg_quality;
        let demo_fail = self.demo && std::env::var("AURORA_DEMO_SNAPSHOT").is_ok_and(|m| m == "postcard-fail");
        let http = self.net.caps_http();
        let (tx, rx) = crossbeam_channel::unbounded();
        self.net.runtime().spawn(async move {
            let encoded = tokio::task::spawn_blocking(move || save::encode_jpeg(size.0, size.1, &rgba, quality)).await;
            let jpeg = match encoded {
                Ok(Ok(jpeg)) => jpeg,
                Ok(Err(e)) => {
                    log::warn!("photo: JPEG not encoded: {e}");
                    let _ = tx.send(PostcardStep::Done(Err(aurora_net::postcard::Error::Failed(e))));
                    return;
                }
                Err(_) => return,
            };
            // (nobody listens any more: the session ended, `end_upload`)
            if tx.send(PostcardStep::Encoded).is_err() {
                return;
            }
            log::info!("photo: postcard of {} bytes", jpeg.len());
            let result = match url {
                Some(url) => aurora_net::postcard::send(&http, &url, &postcard, jpeg).await,
                None if demo_fail => Err(aurora_net::postcard::Error::TooBig),
                None => Ok(()),
            };
            let _ = tx.send(PostcardStep::Done(result));
        });
        self.snapshots.upload = Some(Upload::Postcard { rx, encoded: false });
        self.photo_shutter();
    }

    /// The postcard's progress and outcome (LLPostCard::reportPostResult).
    fn photo_postcard_poll(&mut self) {
        let Some(Upload::Postcard { rx, encoded }) = &mut self.snapshots.upload else {
            return;
        };
        let mut done = None;
        while let Ok(step) = rx.try_recv() {
            match step {
                PostcardStep::Encoded => *encoded = true,
                PostcardStep::Done(result) => done = Some(result),
            }
        }
        let Some(result) = done else {
            return;
        };
        self.snapshots.upload = None;
        let s = &mut self.snapshots;
        s.message_item = None;
        s.message_profile = false;
        match result {
            Ok(()) => {
                log::info!("photo: postcard sent");
                s.reel.done(Some(Place::Email), None);
                s.say(aurora_i18n::tr!("photo-email-sent").to_owned(), false);
                self.photo_review_show();
            }
            Err(e) => {
                log::warn!("photo: postcard not sent: {e}");
                s.reel.done(None, None);
                // CannotUploadSnapshotEmailTooBig
                let text = match e {
                    aurora_net::postcard::Error::TooBig => aurora_i18n::tr!("photo-email-too-big"),
                    aurora_net::postcard::Error::Failed(_) => aurora_i18n::tr!("photo-email-failed"),
                };
                s.say(text.to_owned(), true);
                self.photo_vf_error(text);
            }
        }
    }

    /// Start a photo of the destination's size.
    pub(super) fn photo_job(&mut self, purpose: Purpose, renderer: &Renderer) {
        // a 360° capture owns the renderer's snapshot slot and the frozen
        // world until its panorama is made: a photo would be taken for a face
        let capturing = self.capture_360.capturing();
        let now = self.egui_ctx.input(|i| i.time);
        self.snapshots.clear_message_for_photo(&purpose, capturing, now);
        self.snapshots.draw_failures.forget(&purpose);
        if capturing {
            self.snapshots.draw_failures.set(purpose, DrawFailure::Busy);
            log::info!("photo: not started, a 360° capture is under way");
            return;
        }
        let window = renderer.size();
        let outfit = purpose.outfit();
        let full = if purpose == (Purpose::Portrait { preview: false }) {
            // (the HD picture is chosen once the photo is shown)
            (snapshot::portrait::SHOT_SIDE, snapshot::portrait::SHOT_SIDE)
        } else if outfit {
            (OUTFIT_PHOTO_SIDE, OUTFIT_PHOTO_SIDE)
        } else {
            self.photo_size(window)
        };
        let size = if purpose.quiet() {
            let (w, h) = full;
            let side = if purpose == Purpose::Preview {
                PREVIEW_SIDE
            } else {
                PORTRAIT_PREVIEW_SIDE
            };
            let scale = (side as f32 / w.max(h) as f32).min(1.0);
            (
                ((w as f32 * scale).round() as u32).max(16),
                ((h as f32 * scale).round() as u32).max(16),
            )
        } else {
            full
        };
        // the photo quality draws a photo (not its preview) at twice its size (but
        // through a true lens, whose pictures smooth the edges as well together)
        let through_lens = exposure::exposed(&purpose) && self.true_lens_there();
        let supersample = if !purpose.quiet() && !outfit && !through_lens && self.settings.photo_held.is_some() {
            snapshot::quality::supersample(size)
        } else {
            1
        };
        let size = (size.0 * supersample, size.1 * supersample);
        // the choosing in the scene stops: its outlines are not in the
        // photo, which shows what is chosen (the scene follows before the
        // photo's frame is drawn)
        self.photo_isolation_opened();
        if !purpose.quiet() {
            self.world.photo_isolation.set_picking(false);
        }
        self.snapshots.gpu_cost.new_photo();
        let (interface, huds) = self.photo_overlays(full, window, outfit);
        let tiles = self.photo_tiles(renderer, size, interface);
        if !purpose.quiet() {
            log::info!(
                "photo: {} x {} planned in {} part(s), at most {} Mpx a pass (memory and GPU time; {} bytes a pixel, {})",
                size.0,
                size.1,
                tiles.len(),
                self.photo_max_pixels(renderer).min(self.photo_ordered_pixels(renderer)) / 1_000_000,
                self.photo_pixel_cost(renderer).0,
                if self.snapshots.target_bytes.is_some() {
                    "measured"
                } else {
                    "estimated"
                }
            );
        }
        // (for the ambient occlusion and the local exposure, `photo_needs_context`)
        let context = ContextPass::plan(size, tiles.len(), self.photo_needs_context());
        // (the outfit's photo mode keeps the viewfinder's looks: the
        // square shows them)
        let looks = !outfit || (matches!(purpose, Purpose::Portrait { .. }) && self.outfit_photo_mode());
        let noted = crash_photo::Photo {
            size: (size.0 / supersample, size.1 / supersample),
            supersample,
            ..self.photo_noted(purpose.noted(), size, renderer)
        };
        self.snapshots.jobs += 1;
        let exposure = if exposure::exposed(&purpose) {
            let job = self.snapshots.jobs;
            let lens = through_lens.then(|| Exposure::lens(job, self.true_lens_count(), Instant::now()));
            self.painting_exposure(job).or(lens)
        } else {
            None
        };
        // (a photo takes the place of the preview under way)
        if let Some(replaced) = &self.snapshots.job {
            crash_photo::ended(replaced.purpose.quiet(), crash_photo::End::Abandoned);
        }
        self.snapshots.job = Some(Job {
            noted,
            known: false,
            first: true,
            purpose,
            portrait: self.outfit_portrait_stamp(),
            size,
            from_window: self.panels.snapshot,
            tiles,
            next: 0,
            asked: false,
            waited: 0,
            waiting: None,
            pixels: Vec::new(),
            interface,
            huds,
            hud_choice: self.hud_choice(),
            isolation: self.world.photo_isolation.clone(),
            started: Instant::now(),
            supersample,
            cutout: self.world.photo_isolation.empty_background(),
            looks: Vec::new(),
            focus: self.snapshots.look_focus,
            photo: full,
            hold: None,
            context,
            paused: Default::default(),
            exposure,
            more: false,
        });
        if !looks {
            return;
        }
        let stack = self.settings.snapshot.looks.clone();
        let settings = self.settings.snapshot.look_settings.clone();
        let resolved = looks::resolve_stack(&stack, &settings, self.photo_luts());
        if let Some(job) = &mut self.snapshots.job {
            job.looks = resolved;
        }
    }

    /// What costs most in a photo, as the crash report's effect words, with
    /// the upscaler its next step draws with.
    pub(super) fn photo_costly(&self, renderer: &Renderer) -> String {
        let drawn = self.photo_choices_drawn();
        let dlss = self.settings.dlss && aurora_render::dlss_support() == aurora_render::DlssSupport::Ready;
        let rr_refused = dlss && aurora_render::dlss_rr_snapshot_refused();
        let upscaler = photo_upscaler(renderer.dlss_drawing(), rr_refused);
        // (as many samples as the card has, at most those asked)
        let msaa = format!("aa-msaa{}", self.msaa_samples(renderer));
        super::crash_state::effects_drawn(&self.settings, drawn, false, upscaler)
            .split(',')
            .map(|word| if word.starts_with("aa-msaa") { msaa.as_str() } else { word })
            .filter(|word| {
                ["contact-shadows", "ray-tracing", "rt-", "aa-", "blend-exact"]
                    .iter()
                    .any(|start| word.starts_with(start))
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// What a crash report says of a photo about to start, drawn at `size`:
    /// the free video memory before it, what costs in it. Its step's own
    /// figures come with each step.
    pub(super) fn photo_noted(&self, kind: crash_photo::Kind, size: (u32, u32), renderer: &Renderer) -> crash_photo::Photo {
        let video = renderer.video_memory.read(&renderer.device);
        crash_photo::Photo {
            id: crash_photo::new_id(),
            kind,
            size,
            supersample: 1,
            scale: (snapshot::viewfinder_scale(size, renderer.size(), self.settings.render_scale_percent) * 100.0).round() as u32,
            parts: 1,
            step: crash_photo::Step::Part(1),
            again: 0,
            pass: size,
            planned_ms: None,
            limit_ms: Some(self.photo_pass_ms() as u32),
            effects: self.photo_costly(renderer),
            quality: self.settings.photo_held.is_some(),
            free_mb: video.map(|v| (v.budget as i64 - v.usage as i64) >> 20),
            need_mb: None,
        }
    }

    /// Bytes of video memory a pixel of a photo's pass takes, and what it
    /// costs the GPU: the figures the photos are planned on.
    pub(super) fn photo_pixel_cost(&self, renderer: &Renderer) -> (u64, snapshot::GpuCost) {
        let bytes = snapshot::pass_bytes_per_pixel(self.snapshots.target_bytes, self.msaa_samples(renderer));
        let exposed = if self.painting_active() {
            exposure::BYTES
        } else if self.strobe_active() {
            aurora_render::strobe_bytes(self.settings.snapshot.strobe.style.into())
        } else if self.true_lens_on() {
            aurora_render::lens_bytes(self.settings.snapshot.dof.bokeh.highlights > 0)
        } else {
            0
        };
        (bytes + exposed, self.snapshots.gpu_cost)
    }

    /// The render targets' video memory, as last measured.
    pub(super) fn photo_target_memory(&self) -> Option<aurora_render::TargetMemory> {
        self.snapshots.target_memory
    }

    /// The library of the user's 3D tables.
    pub(super) fn photo_luts(&mut self) -> &mut LutLibrary {
        self.snapshots
            .luts
            .get_or_insert_with(|| LutLibrary::new(crate::settings::config_dir().join("photo-luts")))
    }

    /// The look of the live view (`snapshot::looks`) while the photo
    /// window is open: the filter pointed at in a list, or the one chosen,
    /// over the photo's frame of the `window` (pixels; `ui::snapshot::fit`),
    /// with the viewfinder's before / after line.
    pub(super) fn live_look(&mut self, window: (u32, u32), focus: Option<f32>) -> Option<aurora_render::looks::PhotoLook> {
        let (photo, frame) = self.look_frame(window)?;
        // the look pointed in the photo window's editor, or in the Director's
        let ui = match &self.snapshots.ui.looks.hover {
            None if self.panels.director && self.director.looks.hover.is_some() => &self.director.looks,
            _ => &self.snapshots.ui.looks,
        };
        let stack = looks::tried(
            &self.settings.snapshot.looks,
            ui.hover.as_ref().map(|h| h.as_deref()),
            ui.replace_target(self.settings.snapshot.looks.len()),
        );
        let settings = self.settings.snapshot.look_settings.clone();
        let layers = looks::resolve_stack(&stack, &settings, self.photo_luts());
        let place = Placement {
            origin: [frame.left(), frame.top()],
            photo,
            scale: frame.height() / photo.1.max(1) as f32,
        };
        let compare = self.snapshots.ui.looks.compare.filter(|_| self.viewfinder_on());
        looks::frame_look(&layers, place, compare, false, focus)
    }

    /// The picture the looks are drawn on in the live view, in a `window`
    /// of pixels: the photo's size and its frame on screen, or the
    /// Director's while only its window is open (None: neither).
    fn look_frame(&self, window: (u32, u32)) -> Option<((u32, u32), egui::Rect)> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window.0 as f32, window.1 as f32));
        if self.panels.snapshot {
            let photo = self.photo_size(window);
            Some((photo, crate::ui::snapshot::fit(screen, photo.0 as f32 / photo.1.max(1) as f32)))
        } else if self.panels.director {
            // the Director's Filters tab: the picture it films, between the
            // bars of its format
            let aspect = self.director.d.picture_aspect(window.0 as f32 / window.1.max(1) as f32);
            let frame = crate::ui::snapshot::fit(screen, aspect);
            Some((
                (frame.width().round().max(1.0) as u32, frame.height().round().max(1.0) as u32),
                frame,
            ))
        } else {
            None
        }
    }

    /// The photo's looks on a frame of the Director's offline render, the
    /// whole frame `size` (pixels) its picture.
    pub(super) fn director_render_look(&mut self, size: (u32, u32)) -> Option<aurora_render::looks::PhotoLook> {
        let stack = self.settings.snapshot.looks.clone();
        let settings = self.settings.snapshot.look_settings.clone();
        let layers = looks::resolve_stack(&stack, &settings, self.photo_luts());
        let place = Placement {
            origin: [0.0, 0.0],
            photo: size,
            scale: 1.0,
        };
        looks::frame_look(&layers, place, None, false, self.snapshots.look_focus)
    }

    /// The filters catalogue's pictures (`snapshot::look_thumbs`): while its
    /// tiles show, a still of the photo's frame now and then and one look
    /// drawn on it a frame, at its settings, the photo's proportions cropped
    /// to the tiles'.
    pub(super) fn look_thumbs_request(
        &mut self,
        window: (u32, u32),
        focus: Option<f32>,
    ) -> Option<aurora_render::look_thumbs::ThumbRequest> {
        use aurora_render::look_thumbs::{MAX_THUMBS, THUMB_SIZE, still_rect};
        // the tiles the catalogues drew last frame, the photo window's, the
        // Director's and the World filters window's (none: none is shown)
        let mut shown = std::mem::take(&mut self.snapshots.ui.looks.shown);
        let others = [
            std::mem::take(&mut self.director.looks.shown),
            std::mem::take(&mut self.snapshots.world_ui.looks.shown),
        ];
        for id in others.into_iter().flatten() {
            if !shown.contains(&id) {
                shown.push(id);
            }
        }
        if shown.is_empty() {
            return None;
        }
        // the photo's frame and its looks' settings; with only the World
        // filters window, the whole 3D view and the world's settings
        let (photo, frame, settings) = match self.look_frame(window) {
            Some((photo, frame)) => (photo, frame, &self.settings.snapshot.look_settings),
            None => (
                window,
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window.0 as f32, window.1 as f32)),
                &self.settings.world_look.look_settings,
            ),
        };
        let settings = settings.clone();
        let edges = [frame.left(), frame.top(), frame.right(), frame.bottom()].map(|v| v.round().max(0.0) as u32);
        self.snapshots.look_thumbs.source(edges);
        let now = self.egui_ctx.input(|i| i.time);
        let plan = self.snapshots.look_thumbs.plan(now, &shown, MAX_THUMBS, &settings);
        let (w, h) = (window.0.max(1) as f32, window.1.max(1) as f32);
        let capture = plan
            .capture
            .then(|| still_rect([frame.left() / w, frame.top() / h, frame.right() / w, frame.bottom() / h], window));
        let failed = plan.draw.as_ref().map(|(_, id)| id.clone());
        let draw = plan.draw.and_then(|(slot, id)| {
            // the still holds the middle of the photo at the tiles' proportions
            let want = THUMB_SIZE.0 as f32 / THUMB_SIZE.1 as f32;
            let (pw, ph) = (photo.0.max(1) as f32, photo.1.max(1) as f32);
            let crop = if pw / ph > want { (ph * want, ph) } else { (pw, pw / want) };
            let place = Placement {
                origin: [0.0, 0.0],
                photo: (crop.0.round() as u32, crop.1.round() as u32),
                scale: THUMB_SIZE.0 as f32 / crop.0.max(1.0),
            };
            let layers = looks::resolve_stack(&[looks::Layer::new(id)], &settings, self.photo_luts());
            Some((slot, looks::frame_look(&layers, place, None, false, focus)?))
        });
        if let (Some(id), None) = (failed, &draw) {
            self.snapshots.look_thumbs.failed(&id);
        }
        self.snapshots.ui.thumbs = self.snapshots.look_thumbs.slots();
        Some(aurora_render::look_thumbs::ThumbRequest { capture, draw })
    }

    /// How a photo of `size` is drawn (`snapshot::plan`), with the guard
    /// band its effects need: the bloom and the depth of field (at the blur
    /// this photo gets, its `max_coc` grows with its height) read the image
    /// farther than the screen-space passes, and the contact shadows as far
    /// as their rays reach at this photo's scale. `overlaid`: it shows the
    /// interface (`photo_overlays`).
    fn photo_tiles(&self, renderer: &Renderer, size: (u32, u32), overlaid: bool) -> Vec<snapshot::TilePass> {
        let bloom = if self.settings.bloom { self.settings.bloom_strength } else { 0.0 };
        let dof = self.photo_dof_reach(size, renderer.size());
        let scale = snapshot::viewfinder_scale(size, renderer.size(), self.settings.render_scale_percent);
        let contact = aurora_render::contact_tile_reach(self.settings.contact_shadows, scale);
        let soft = aurora_render::soft_shadow_tile_reach(self.settings.soft_shadows);
        let guard = snapshot::TILE_GUARD
            .max(soft)
            .max(aurora_render::bloom_tile_reach(bloom))
            .max(dof)
            .max(contact);
        snapshot::plan_ordered(
            size,
            self.photo_max_side(renderer),
            self.photo_max_pixels(renderer),
            self.photo_ordered_pixels(renderer),
            overlaid,
            guard,
        )
    }

    /// The largest side drawn in one pass: the card's, or in demo
    /// AURORA_DEMO_SNAPSHOT_TILE (to see the tiles and their seams).
    fn photo_max_side(&self, renderer: &Renderer) -> u32 {
        let forced = self
            .demo
            .then(|| std::env::var("AURORA_DEMO_SNAPSHOT_TILE").ok()?.parse::<u32>().ok())
            .flatten();
        forced.unwrap_or_else(|| renderer.max_texture_dimension())
    }

    /// MSAA samples the frames are drawn with (the renderer takes the most
    /// the GPU supports up to the setting's).
    fn msaa_samples(&self, renderer: &Renderer) -> u32 {
        match self.photo_render_settings().aa {
            aurora_render::AntiAliasing::Msaa(n) => renderer.msaa_supported().iter().copied().filter(|&m| m <= n).max().unwrap_or(1),
            _ => 1,
        }
    }

    /// Whether a photo of `full` shows the interface, which one in parts
    /// leaves out, and the HUDs. An outfit's picture shows the outfit:
    /// neither of them, whatever the Photo window has chosen.
    fn photo_overlays(&self, full: (u32, u32), window: (u32, u32), outfit: bool) -> (bool, bool) {
        let s = &self.settings.snapshot;
        let interface = super::photo_inventory::photo_interface(
            s.interface,
            snapshot::same_proportions(full, window),
            outfit,
            self.photo_full_frame(),
        );
        (interface, !outfit && self.photo_huds())
    }

    /// The photo holds HUDs: all of them (its switch), or those its
    /// isolation keeps.
    fn photo_huds(&self) -> bool {
        self.settings.snapshot.huds || self.photo_isolates_huds()
    }

    /// The GPU time a part is planned within (ms).
    fn photo_pass_ms(&self) -> f32 {
        let s = &self.settings.snapshot;
        // (a view that hides the interface takes none: `photo_interface`)
        if s.interface && !self.photo_full_frame() {
            snapshot::OVERLAY_PASS_GPU_MS
        } else {
            snapshot::PASS_GPU_MS
        }
    }

    /// The most pixels drawn in one pass (`snapshot::pass_pixels`): half of
    /// the free video memory, besides what the window's frame holds, and
    /// what the GPU draws within its time (`snapshot::GpuCost`; longer with
    /// the interface, which a photo in parts leaves out), never fewer than
    /// the window's.
    fn photo_max_pixels(&self, renderer: &Renderer) -> u64 {
        let ms = self.photo_pass_ms();
        let (per_pixel, _) = self.photo_pixel_cost(renderer);
        let free = renderer
            .video_memory
            .read(&renderer.device)
            .map_or(DEFAULT_TARGET_BYTES, |m| m.budget.saturating_sub(m.usage) / 2);
        snapshot::pass_pixels(free, per_pixel, renderer.size()).min(self.snapshots.gpu_cost.pass_pixels(renderer.size(), ms))
    }

    /// The most pixels of a pass that keeps the exact order of the
    /// transparent surfaces, while the viewfinder has it
    /// (`snapshot::ordered_pixels`): a larger one draws them sorted, unlike
    /// the viewfinder (54 Mpx on a card with bindings of 4 GB: an 8K photo
    /// has its lists, one of 16K in one pass had none).
    fn photo_ordered_pixels(&self, renderer: &Renderer) -> u64 {
        self.snapshots
            .target_memory
            .filter(|m| m.blend_lists > 0)
            .map_or(u64::MAX, |m| snapshot::ordered_pixels(renderer.blend_lists_most(), m.world_pixels))
    }

    /// LLViewerWindow::playSnapshotAnimAndSound: the snapshot animation and
    /// the shutter (UISndSnapshot) as a SoundTrigger, both seen and heard by
    /// everyone around; "Quiet photos" (PlayModeUISndSnapshot, the
    /// setting off) skips the two.
    pub(super) fn photo_shutter(&mut self) {
        if !self.settings.snapshot.sound {
            return;
        }
        self.own_animation(ANIM_AGENT_SNAPSHOT, true);
        self.send_sound_trigger(self.settings.audio.ui.uuid(UiSound::Snapshot));
    }

    fn photo_save(&mut self, size: (u32, u32), rgba: Vec<u8>, chosen: Option<PathBuf>, cutout: bool) {
        let s = &self.settings.snapshot;
        // a cut-out photo is a PNG whatever the format chosen: the only
        // one of them with an alpha
        let wanted = if cutout { snapshot::FileFormat::Png } else { s.format };
        let (format, path) = match chosen {
            Some(path) if cutout => (wanted, path.with_extension(wanted.extension())),
            Some(path) => (snapshot::FileFormat::of_path(&path).unwrap_or(wanted), path),
            None => {
                let stamp = s.timestamp_names.then(snapshot::local_stamp);
                (wanted, snapshot::free_path(&s.folder(), &s.base_name, stamp.as_deref(), wanted))
            }
        };
        self.snapshots.message_item = None;
        self.snapshots.message_profile = false;
        self.snapshots.reel.start(size, &rgba, cutout, &self.world.agent_id);
        self.snapshots.saving = Some(save::Saving::start(save::Job {
            width: size.0,
            height: size.1,
            rgba,
            format,
            jpeg_quality: s.jpeg_quality,
            path,
            alpha: cutout,
        }));
        self.photo_shutter();
    }

    /// The title of the photo window's file dialog that is open, if one is:
    /// Save as, the photos' folder, the 360° Save as or the LUT import.
    fn photo_open_dialog(&self) -> Option<&'static str> {
        open_dialog(
            self.snapshots.dialog.is_some().then_some(self.snapshots.dialog_title),
            self.capture_360.open_dialog_title(),
            (self.snapshots.lut_import.is_some() && self.snapshots.lut_picking.load(std::sync::atomic::Ordering::Relaxed))
                .then_some(self.snapshots.lut_dialog_title),
        )
    }

    /// A file dialog asked by `asker` while another of the photo window's is
    /// open (#5871): one at a time, as Firestorm's pickers are modal, but the
    /// click is not dropped in silence. The dialogs run on their own thread
    /// with no parent, so the open one may sit behind the viewer: it comes
    /// back to the front (Windows), and the window that asked says which
    /// one is open. True: a dialog is open, do not open another.
    pub(super) fn photo_dialog_busy(&mut self, asker: Asker) -> bool {
        let Some(title) = self.photo_open_dialog() else {
            return false;
        };
        self.photo_dialog_refused(asker, title);
        true
    }

    /// `title` being open, the dialog `asker` asked for does not open: the
    /// open one comes to the front and `asker` says so.
    fn photo_dialog_refused(&mut self, asker: Asker, title: &'static str) {
        let raised = raise_dialog(title);
        log::info!("photo: a file dialog is already open ({title}), raised: {raised}");
        let text = aurora_i18n::tr!("photo-dialog-already-open", dialog = title).to_owned();
        self.photo_refuse(asker, text, Until::Closed(title));
    }

    /// A refusal said in `asker` until the dialog it names closes, or the
    /// LUT import's tables are read (`photo_refusals_end`).
    fn photo_refuse(&mut self, asker: Asker, text: String, until: Until) {
        // (each kept once, however often the click is repeated)
        let refusal = (asker, text.clone(), until);
        if !self.snapshots.refusals.contains(&refusal) {
            self.snapshots.refusals.push(refusal);
        }
        match asker {
            Asker::Photo if self.viewfinder_on() => {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say_refusal(&text, now);
            }
            Asker::Photo => self.snapshots.say_refusal(text),
            Asker::Director => self.director.looks.say_refusal(text),
            Asker::World => self.snapshots.world_ui.looks.say_refusal(text),
        }
    }

    /// The refusals that are over go: a dialog's once that dialog is closed
    /// (the LUT picker closed, its tables still being read, included),
    /// "still being read" once they are, either even with another dialog
    /// opened since (a Save as asked while they were read). Called once the
    /// answers of every photo file dialog are read (the 360° one's before
    /// `photo_update`) and before the interface: a dialog of the same title
    /// asked by the next click never keeps the refusal of the one that ended.
    fn photo_refusals_settle(&mut self) {
        if self.snapshots.refusals.is_empty() {
            return;
        }
        let open = self.photo_open_dialog();
        let read = self.snapshots.lut_import.is_none();
        self.photo_refusals_end(open, read);
    }

    /// The refusals naming a dialog that is not `open` any more go, and with
    /// `read`, the LUT import's "still being read"; each from the looks
    /// editor's note or the Photo window's line only while it still says
    /// it, so that a result or an error said since stays; the refusal that
    /// still holds there is said in its place, or what they covered comes
    /// back.
    fn photo_refusals_end(&mut self, open: Option<&str>, read: bool) {
        let (ended, kept) = refusals_ending(std::mem::take(&mut self.snapshots.refusals), open, read);
        for (asker, text, _) in ended {
            let next = refusal_left(&kept, asker);
            match asker {
                Asker::Photo => {
                    let now = self.egui_ctx.input(|i| i.time);
                    self.snapshots.vf.unsay(&text, next, now);
                    self.snapshots.unrefuse(&text, next);
                }
                Asker::Director => self.director.looks.unrefuse(&text, next),
                Asker::World => self.snapshots.world_ui.looks.unrefuse(&text, next),
            }
        }
        self.snapshots.refusals = kept;
    }

    /// The Photo window's refusals still said stay on the viewfinder's line
    /// while their dialog is open (or the tables are read): its lines go
    /// after 2.6 s, and the dialog brought to the front hides that moment.
    /// Called inside the interface's pass, before the line is drawn, with
    /// that pass's `now`: before the pass, egui's clock is still the last
    /// pass's, and a frame slower than the hold's margin would let the line
    /// go while its dialog is open.
    fn photo_refusals_hold(&mut self, now: f64) {
        for (asker, text, _) in &self.snapshots.refusals {
            if *asker == Asker::Photo {
                self.snapshots.vf.hold(text, now);
            }
        }
    }

    /// `text` in the window `asker`: the Photo window's message line (the
    /// viewfinder's while it shows: its Filters panel draws no message), or
    /// the note of the Director's or the World filters' looks editor.
    fn photo_say_to(&mut self, asker: Asker, text: String, error: bool) {
        match asker {
            Asker::Photo if self.viewfinder_on() => {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say_outcome(&text, error, now);
            }
            Asker::Photo => self.snapshots.say_outcome(text, error),
            Asker::Director => self.director.looks.say(text, error),
            Asker::World => self.snapshots.world_ui.looks.say(text, error),
        }
    }

    /// The photos' folder as the Disk rows show it, written again only when
    /// the setting changes.
    fn photo_folder_text(&mut self) {
        let set = &self.settings.snapshot.folder;
        if self.snapshots.folder_text.as_ref().is_none_or(|(was, _)| was != set) {
            let text = self.settings.snapshot.folder().display().to_string();
            self.snapshots.folder_text = Some((set.clone(), text));
        }
    }

    /// A photo is being taken, saved or uploaded.
    pub(super) fn photo_busy(&self) -> bool {
        let s = &self.snapshots;
        s.saving.is_some()
            || s.upload.is_some()
            || s.detail_wait.is_some()
            || s.job.as_ref().is_some_and(|j| !j.purpose.quiet())
            || self.capture_360.busy()
    }

    /// What the frame draws of the light painting of the photo under way: in one
    /// of its frames, or in the window's between two. None: the view's own.
    pub(super) fn photo_painting(&mut self, renderer: &mut Renderer) -> Option<PaintedFrame> {
        let job = self.snapshots.job.as_ref()?;
        let exposure = job.exposure.as_ref().filter(|exposure| exposure.began())?;
        if self.snapshots.capturing.is_none() {
            return Some(exposure.view());
        }
        if matches!(job.context, ContextPass::Pending(_)) {
            return Some(exposure.small());
        }
        let beam = if exposure.torches() {
            self.scene.light_beam.slot(renderer)
        } else {
            0
        };
        Some(exposure.frame(beam))
    }

    /// The same of a strobe, and what the avatars recorded look like in the
    /// frame: asked before their poses.
    pub(super) fn photo_strobe(&self) -> Option<(aurora_render::StrobeFrame, snapshot::strobe::plan::Figures)> {
        use snapshot::strobe::plan::Figures;
        let job = self.snapshots.job.as_ref()?;
        let exposure = job.exposure.as_ref().filter(|exposure| exposure.began())?;
        let figures = exposure.figures()?;
        let (frame, figures) = if self.snapshots.capturing.is_none() {
            (exposure.view(), Figures::Own)
        } else if matches!(job.context, ContextPass::Pending(_)) {
            (exposure.small(), Figures::Own)
        } else {
            (exposure.frame(0), figures)
        };
        Some((frame.strobe?, figures))
    }

    /// A frame of a photo that takes several is drawn from where its first one was:
    /// the camera in the hand, to give back once it is laid out.
    pub(super) fn photo_tripod(&mut self) -> Option<crate::camera::Camera> {
        self.snapshots.capturing.as_ref()?;
        let exposure = self.snapshots.job.as_mut()?.exposure.as_mut()?;
        exposure.began().then(|| exposure.tripod.frame(false, &mut self.camera))?
    }

    /// Whether the painting of the photo under way has torches; None without one.
    pub(super) fn photo_torches(&self) -> Option<bool> {
        let exposure = self.snapshots.job.as_ref()?.exposure.as_ref()?;
        exposure.began().then(|| exposure.torches())
    }

    /// The photo under way is seen through a true lens.
    pub(super) fn photo_through_lens(&self) -> bool {
        self.photo_exposing().is_some_and(Exposure::through_lens)
    }

    /// The frames of a photo made of several, once they began.
    pub(super) fn photo_exposing(&self) -> Option<&Exposure> {
        let exposure = self.snapshots.job.as_ref()?.exposure.as_ref()?;
        exposure.began().then_some(exposure)
    }

    /// The recording the strobe of the photo under way is of.
    pub(super) fn photo_recording(&self) -> Option<&snapshot::strobe::Recording> {
        self.snapshots.job.as_ref()?.exposure.as_ref()?.recording()
    }

    /// A part of the photo under way is being added up (`Exposure::holds`).
    pub(super) fn photo_adds_up(&self) -> bool {
        let exposure = self.snapshots.job.as_ref().and_then(|job| job.exposure.as_ref());
        exposure.is_some_and(Exposure::holds)
    }

    /// The effects' instant while the frames of a light painting's photo are
    /// drawn (`later`: past the first): the first one's.
    pub(super) fn photo_effects_at(&mut self, later: bool) -> Option<Instant> {
        let s = &mut self.snapshots;
        if later && s.job.as_ref().is_some_and(|job| job.exposure.is_some()) {
            return Some(*s.effects_at.get_or_insert(self.last_frame));
        }
        s.effects_at = None;
        None
    }

    /// Escape while a light painting's photo is drawn: it stops. False without
    /// one.
    pub(super) fn photo_stop_exposing(&mut self) -> bool {
        let Some(job) = self.snapshots.job.take_if(|job| job.exposure.is_some()) else {
            return false;
        };
        log::info!("photo: stopped at frame {} of {}", job.frame().0 + 1, job.frame().1);
        crash_photo::ended(job.purpose.quiet(), crash_photo::End::Abandoned);
        match &mut self.gfx {
            Some(gfx) => gfx.renderer.drop_snapshot(),
            // (the frame has it: `photo_update`)
            None => self.snapshots.drop_frame = true,
        }
        let now = self.egui_ctx.input(|i| i.time);
        let text = aurora_i18n::tr!("photo-exposing-stopped");
        self.snapshots.say(text.to_owned(), false);
        self.snapshots.vf.say(text.to_owned(), false, now);
        true
    }

    /// A photo is being drawn in parts, waits between them included
    /// (`FrameParams::photo_job`).
    pub(super) fn photo_job_open(&self) -> Option<aurora_render::PhotoJob> {
        let job = self.snapshots.job.as_ref()?;
        let pixels = |t: &TilePass| u64::from(t.draw.width) * u64::from(t.draw.height);
        Some(aurora_render::PhotoJob {
            id: self.snapshots.jobs,
            // (its context too, from a first frame that only waits: the
            // photo keeps the pixels it began with)
            pixels: job.tiles.iter().map(pixels).max().unwrap_or(0).max(job.context.pixels()),
        })
    }

    /// Any photo work that still owns the renderer's snapshot slot: a
    /// part or a preview drawn or awaited, a request out, an answer not yet
    /// taken (a 360° capture waits for all of it).
    pub(super) fn photo_work_pending(&self, renderer: &Renderer) -> bool {
        self.photo_busy() || self.snapshots.job.is_some() || renderer.snapshot_request.is_some() || renderer.snapshot.is_some()
    }

    /// Upload prices: the account's benefits (texture_upload_cost, by area
    /// for the large ones), the demo's, or the economy's single price.
    pub(super) fn photo_prices(&self) -> Prices {
        let prices = if self.demo {
            Prices {
                texture: Some(10),
                large_texture: Some(40),
                sound: Some(10),
                animation: Some(10),
            }
        } else {
            self.world.login.as_ref().map(|l| Prices::from_login(&l.raw)).unwrap_or_default()
        };
        prices.with_fallback(self.world.upload_cost)
    }

    /// What the window shows of a photo for the inventory.
    pub(super) fn photo_inventory_view(&self, window: (u32, u32)) -> InventoryView {
        // a photo of the reel sent again goes at its own size (never above
        // the largest texture when it was read back): its price follows
        let capture = match &self.snapshots.reel.pending {
            Some((_, (w, h, _))) => (*w, *h),
            // a 360° panorama is the largest texture the grid takes
            None if self.snapshots.ui.pano => crate::snapshot::capture_360::INVENTORY_OUTPUT,
            None => self.photo_size(window),
        };
        let texture = inventory::texture_size(capture);
        InventoryView {
            texture,
            cost: self.photo_prices().cost(Kind::Snapshot, texture),
            connected: self.demo || self.world.login.is_some(),
        }
    }

    /// "Save to inventory" (LLPanelSnapshotInventory::onSend): the price
    /// confirmed first, refused when the balance cannot pay it
    /// (can_afford_transaction, ErrorPhotoCannotAfford).
    fn photo_to_inventory(&mut self, renderer: &Renderer) {
        if self.photo_busy() {
            return;
        }
        let view = self.photo_inventory_view(renderer.size());
        let Some(cost) = view.cost.filter(|_| view.connected) else {
            return;
        };
        if self.world.balance.is_some_and(|b| b < cost) {
            self.snapshots.short = Some(cost);
        } else if cost > 0 {
            self.snapshots.confirm = Some(cost);
        } else {
            self.photo_inventory_start(cost, renderer);
        }
    }

    /// The price confirmed: the held photo, or a new one.
    fn photo_inventory_start(&mut self, cost: i32, renderer: &Renderer) {
        if self.photo_busy() {
            return;
        }
        if self.snapshots.ui.pano {
            self.capture_360_shutter(super::capture_360::Shutter::Inventory(cost));
            return;
        }
        if let Some(held) = &self.snapshots.held {
            let (size, rgba, cutout) = ((held.width, held.height), held.rgba.clone(), held.cutout);
            self.photo_encode(size, rgba, cost, cutout);
            return;
        }
        self.photo_job(Purpose::Inventory(cost), renderer);
    }

    /// Scale and encode the texture on a worker; the shutter sounds as the
    /// upload starts, like saveTexture's playSnapshotAnimAndSound.
    pub(super) fn photo_encode(&mut self, size: (u32, u32), rgba: Vec<u8>, cost: i32, cutout: bool) {
        self.snapshots.reel.start(size, &rgba, cutout, &self.world.agent_id);
        self.photo_encode_texture(size, rgba, cost, false);
    }

    /// A 360° panorama of the inventory, rolled to its heading: the same
    /// upload, named for the marker, and not in the photo reel.
    /// (the panorama is shared with the photo window's picture, not copied)
    pub(super) fn photo_encode_panorama(&mut self, size: (u32, u32), rgba: std::sync::Arc<Vec<u8>>, cost: i32) {
        self.photo_encode_texture(size, SharedRgba(rgba), cost, true);
    }

    fn photo_encode_texture(&mut self, size: (u32, u32), rgba: impl AsRef<[u8]> + Send + 'static, cost: i32, pano: bool) {
        let texture = inventory::texture_size(size);
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let encoded = inventory::encode(size.0, size.1, rgba.as_ref(), texture);
            if let Ok(data) = &encoded {
                log::info!(
                    "photo: texture {} x {} encoded in {} ms ({} KB)",
                    texture.0,
                    texture.1,
                    t0.elapsed().as_millis(),
                    data.len() >> 10
                );
            }
            let _ = tx.send(encoded);
        });
        self.snapshots.upload = Some(Upload::Encoding { rx, cost, pano });
        self.photo_shutter();
    }

    /// The encoded texture: its upload to the Photo Album, named after the
    /// place (LLSnapshotLivePreview::saveTexture).
    fn photo_upload(&mut self, data: Vec<u8>, cost: i32, pano: bool) {
        let w = &self.world;
        let place = photo_place(w);
        // LLAgentUI::buildFullname: the legacy name
        let who = w
            .login
            .as_ref()
            .map(|l| format!("{} {}", l.first_name, l.last_name).trim().to_owned())
            .unwrap_or_else(|| w.own_name());
        let folder = crate::world::inventory::actions::system(&w.inventory, inventory::PHOTO_ALBUM).unwrap_or(w.inventory.root);
        let uploads = self.settings.imports.permissions();
        let request = Uuid::new_v4();
        let upload = upload::Request {
            kind: Kind::Snapshot,
            folder,
            name: if pano {
                crate::snapshot::capture_360::item_name(&place)
            } else {
                inventory::item_name(&place)
            },
            description: inventory::item_description(&who, &place),
            // PERM_ALL for the next owner; the group and everyone masks of
            // the uploads (LLFloaterPerms::getGroupPerms("Uploads"))
            permissions: upload::Permissions {
                next_owner: 0x7fff_ffff,
                ..uploads
            },
            expected_cost: cost,
            data,
        };
        log::info!("photo: upload of {} bytes to the Photo Album for L$ {cost}", upload.data.len());
        self.snapshots.upload = Some(Upload::Sent(request));
        self.send(NetCommand::UploadAsset { request, upload });
    }

    /// The upload this request belongs to is a photo's.
    pub(super) fn photo_owns_upload(&self, request: Uuid) -> bool {
        matches!(self.snapshots.upload, Some(Upload::Sent(r)) if r == request)
    }

    /// The server's answer to a photo's upload.
    pub(super) fn photo_uploaded(&mut self, result: Result<Receipt, upload::Error>) {
        self.snapshots.upload = None;
        match result {
            Ok(receipt) => {
                let item = receipt.item;
                log::info!("photo: saved to the inventory for L$ {}", receipt.cost);
                let id = item.id;
                self.world.inventory.add_items(vec![item]);
                // the inventory shows the new photo (upload_done_callback,
                // openInventoryPanelAndSetSelection)
                crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                self.inventory_ui.show_original(&self.world.inventory, id);
                self.snapshots.say(aurora_i18n::tr!("photo-uploaded").to_owned(), false);
                self.snapshots.message_item = Some(id);
                self.snapshots.reel.done(Some(Place::Inventory(id)), None);
                self.snapshots.message_profile = false;
                self.photo_review_show();
            }
            Err(e) => {
                log::warn!("photo: upload failed: {e}");
                self.snapshots.reel.done(None, None);
                let text = match e {
                    upload::Error::Unknown | upload::Error::Uncertain(_) | upload::Error::Verification => {
                        aurora_i18n::tr!("photo-upload-unknown").to_owned()
                    }
                    upload::Error::Rejected | upload::Error::Refused(_) => aurora_i18n::tr!("photo-upload-refused").to_owned(),
                    other => aurora_i18n::tr!("photo-upload-failed", error = other.to_string()).to_owned(),
                };
                self.photo_vf_error(&text);
                self.snapshots.say(text, true);
                self.snapshots.message_item = None;
                self.snapshots.message_profile = false;
            }
        }
    }

    /// The profile post's progress and outcome (reportImageUploadStatus).
    fn photo_profile_poll(&mut self) {
        let Some(Upload::Profile { rx, bytes }) = &mut self.snapshots.upload else {
            return;
        };
        let mut done = None;
        while let Ok(step) = rx.try_recv() {
            match step {
                ProfileStep::Encoded(n) => *bytes = Some(n),
                ProfileStep::Done(result) => done = Some(result),
            }
        }
        let Some(result) = done else {
            return;
        };
        let too_big = bytes.is_some_and(|n| n > profile::MAX_WEB_DATASIZE);
        self.snapshots.upload = None;
        let s = &mut self.snapshots;
        s.message_item = None;
        match result {
            Ok(()) => {
                log::info!("photo: posted to the profile feed");
                s.reel.done(Some(Place::Profile), None);
                s.say(aurora_i18n::tr!("photo-profile-posted").to_owned(), false);
                s.message_profile = true;
                self.photo_review_show();
            }
            Err(e) => {
                log::warn!("photo: not posted to the profile feed: {e}");
                // the web profile's session may be the cause: the next post
                // asks for a new one instead of failing the same way again
                *s.web_auth.lock() = None;
                s.reel.done(None, None);
                // CannotUploadSnapshotWebTooBig when the PNG is over the limit
                let text = if too_big {
                    aurora_i18n::tr!("photo-profile-too-big")
                } else {
                    aurora_i18n::tr!("photo-profile-failed")
                };
                s.say(text.to_owned(), true);
                s.message_profile = false;
                self.photo_vf_error(text);
            }
        }
    }

    /// "Take the photo" to disk: the held one, or a new one.
    fn photo_take(&mut self, renderer: &Renderer, chosen: Option<PathBuf>) {
        if self.photo_busy() {
            return;
        }
        if let Some(held) = &self.snapshots.held {
            let (size, rgba, cutout) = ((held.width, held.height), held.rgba.clone(), held.cutout);
            self.photo_save(size, rgba, chosen, cutout);
            return;
        }
        self.photo_job(Purpose::Save(chosen), renderer);
    }

    /// "Take a photo to disk" (Firestorm Ctrl+`): the settings of the photo
    /// window, without it.
    pub(super) fn photo_to_disk(&mut self) {
        let Some(gfx) = self.gfx.take() else {
            // (the frame's UI actions run while the frame is drawn)
            self.snapshots.to_disk = true;
            return;
        };
        self.snapshots.quiet = !self.panels.snapshot;
        self.photo_take(&gfx.renderer, None);
        self.gfx = Some(gfx);
    }

    /// Every frame: the saves, thumbnails, dialogs and preview to follow.
    pub(super) fn photo_update(&mut self, renderer: &mut Renderer) {
        // (the frames left of a photo of several would be of something else)
        if !self.panels.snapshot || !self.in_world() {
            self.photo_stop_exposing();
        }
        if std::mem::take(&mut self.snapshots.drop_frame) {
            renderer.drop_snapshot();
        }
        let (full_frame, facts) = (self.photo_full_frame(), self.photo_inventory_facts());
        self.snapshots.inventory_over.follow(full_frame, facts);
        self.photo_edit_follow();
        if !full_frame {
            crate::ui::widgets::end_photo_windows(&self.egui_ctx);
        }
        // every opening (toolbar, menu, shortcut, Phototools…) draws a fresh
        // preview, as LLFloaterSnapshot::onOpen's updateSnapshot(true); the
        // preview's own guards (frozen, viewfinder, 360°) still hold it
        if just_opened(&mut self.snapshots.was_open, self.panels.snapshot) {
            self.snapshots.preview_wanted = true;
        }
        if std::mem::take(&mut self.snapshots.to_disk) {
            self.snapshots.quiet = !self.panels.snapshot;
            self.photo_take(renderer, None);
        }
        self.photo_demo(renderer);
        self.world_look_demo();
        self.photo_reel_demo(renderer);
        self.photo_luts_update();
        self.photo_quality(renderer);
        self.photo_light();
        self.painting_demo(renderer);
        self.strobe_demo(renderer);
        self.painting_update();
        self.strobe_update();
        self.placed_update();
        // the photo's shadows and occlusion reach the renderer when they
        // change (the window opening and closing included), not every frame
        let drawn = (
            self.photo_shadow_quality(),
            self.photo_ambient_occlusion(),
            snapshot::light::photo_paths(&self.settings, &self.snapshots.ui.light, self.panels.snapshot),
            snapshot::light::projector_budget(&self.settings, &self.snapshots.ui.light, self.panels.snapshot),
            self.photo_order(),
        );
        if self.snapshots.quality_drawn != Some(drawn) {
            let (order, antialiasing) = drawn.4;
            if self.snapshots.quality_drawn.is_some_and(|before| before.4 != drawn.4) {
                let window = if self.panels.snapshot { "open" } else { "closed" };
                log::info!("transparent surfaces: order {order}, anti-aliasing {antialiasing} (photo window {window})");
            }
            self.snapshots.quality_drawn = Some(drawn);
            renderer.apply_settings(self.photo_render_settings());
        }
        self.photo_free_camera();
        if let Some(t) = self.snapshots.detail_wait {
            let pending = self.scene.textures.pending_in_view();
            let off = self.settings.photo_held.is_none();
            // (no time limit for the pipelines: without them the photo
            // would not have the quality's MSAA, nor the shadows it asks)
            let settled = pending == 0 && !self.photo_quality_climbing();
            if (off || settled || t.elapsed() >= snapshot::quality::DETAIL_WAIT) && renderer.photo_ready() {
                log::info!(
                    "photo quality: details loaded in {} ms ({pending} textures left)",
                    t.elapsed().as_millis()
                );
                self.snapshots.detail_wait = None;
                self.snapshots.detail_ready = true;
                self.photo_action(Action::Take, renderer);
                self.snapshots.detail_ready = false;
            }
        }
        // the texture encoded on its worker: its upload
        if let Some(Upload::Encoding { rx, cost, pano }) = &self.snapshots.upload
            && let Ok(encoded) = rx.try_recv()
        {
            let (cost, pano) = (*cost, *pano);
            match encoded {
                Ok(data) => self.photo_upload(data, cost, pano),
                Err(e) => {
                    log::warn!("photo: texture not encoded: {e}");
                    if !pano {
                        self.snapshots.reel.done(None, None);
                    }
                    self.snapshots.upload = None;
                    self.snapshots
                        .say(aurora_i18n::tr!("photo-upload-failed", error = e.as_str()).to_owned(), true);
                }
            }
        }
        self.photo_profile_poll();
        self.photo_postcard_poll();
        self.photo_reel_update();
        let viewfinder = self.viewfinder_on();
        let s = &mut self.snapshots;
        // the save on its worker
        if let Some(r) = s.saving.as_ref().and_then(|saving| saving.poll()) {
            s.saving = None;
            match r {
                Ok(saved) => {
                    let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    log::info!(
                        "photo saved: {} ({} KB, written in {} ms)",
                        saved.path.display(),
                        saved.bytes >> 10,
                        saved.millis
                    );
                    s.say(aurora_i18n::tr!("photo-saved", name = name.as_str()).to_owned(), false);
                    let (w, h, px) = saved.thumb;
                    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                    let tex = self.egui_ctx.load_texture("photo_thumb", image, egui::TextureOptions::LINEAR);
                    s.gallery.retain(|(p, _)| *p != saved.path);
                    s.gallery.insert(0, (saved.path.clone(), Some(tex.clone())));
                    s.reel.done(Some(Place::Disk(saved.path.clone())), Some(tex));
                    // (a photo of the reel saved again from the quick view: no card)
                    if viewfinder && !s.reel.sent_again {
                        s.vf.review_until = self.egui_ctx.input(|i| i.time) + crate::ui::viewfinder::CARD_TIME;
                    }
                    s.gallery.truncate(gallery::SHOWN);
                    if std::mem::take(&mut s.quiet) {
                        self.world.notifications.push(
                            crate::world::notifications::Kind::Info,
                            aurora_i18n::tr!("photo-saved-title"),
                            saved.path.display().to_string(),
                            crate::world::notifications::Data::None,
                        );
                    }
                    s.last_saved = Some(saved.path);
                }
                Err(e) => {
                    log::warn!("photo: not saved: {e}");
                    s.reel.done(None, None);
                    let text = aurora_i18n::tr!("photo-failed", error = e.as_str()).to_owned();
                    let now = self.egui_ctx.input(|i| i.time);
                    s.vf.say(text.clone(), true, now);
                    s.say(text, true);
                }
            }
        }
        // the gallery, read when the window shows it and its folder changed
        let folder = self.settings.snapshot.folder();
        if self.panels.snapshot && s.gallery_folder.as_ref() != Some(&folder) {
            s.gallery_folder = Some(folder.clone());
            let files = gallery::recent(&folder, gallery::SHOWN);
            s.gallery = files.iter().map(|p| (p.clone(), None)).collect();
            let tx = s.thumbs.0.clone();
            std::thread::spawn(move || {
                for path in files {
                    let thumb = gallery::load_thumbnail(&path);
                    if tx.send((path, thumb)).is_err() {
                        break;
                    }
                }
            });
        }
        while let Ok((path, thumb)) = s.thumbs.1.try_recv() {
            if let (Some(slot), Some((w, h, px))) = (s.gallery.iter_mut().find(|(p, _)| *p == path), thumb) {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                slot.1 = Some(self.egui_ctx.load_texture("photo_thumb", image, egui::TextureOptions::LINEAR));
            }
        }
        // the held photo, reduced for the screen
        if let Some(rx) = &s.held_view
            && let Ok((w, h, px)) = rx.try_recv()
        {
            s.held_view = None;
            if let Some(held) = &mut s.held {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                held.texture = Some(self.egui_ctx.load_texture("photo_held", image, egui::TextureOptions::LINEAR));
            }
        }
        // a file dialog's answer: (Save as, the path). A thread that ended
        // without one (a panic) ends the dialog too, as the 360° Save as
        // does, or every photo file dialog would stay refused
        let answer = s.dialog.as_ref().map(|rx| rx.try_recv());
        if let Some(answer) = answer
            && !matches!(answer, Err(crossbeam_channel::TryRecvError::Empty))
        {
            s.dialog = None;
            if answer.is_err() {
                log::warn!("photo: the file dialog's thread ended without an answer");
            }
            if let Ok((save_as, Some(path))) = answer {
                if save_as {
                    if let Some(folder) = path.parent() {
                        self.settings.snapshot.folder = Some(folder.to_path_buf());
                    }
                    let path = if snapshot::FileFormat::of_path(&path).is_some() {
                        path
                    } else {
                        path.with_extension(self.settings.snapshot.format.extension())
                    };
                    self.settings.save();
                    self.photo_take(renderer, Some(path));
                } else {
                    self.settings.snapshot.folder = Some(path);
                    self.settings.save();
                }
            }
        }
        self.photo_refusals_settle();
        let in_world = self.in_world();
        let viewfinder = self.viewfinder_on();
        let s = &mut self.snapshots;
        // the preview: asked, its photo changed, or the camera settled (the
        // viewfinder needs none: it is one)
        if !self.panels.snapshot || s.held.is_some() || viewfinder {
            return;
        }
        let window = renderer.size();
        let key = (self.photo_size(window), self.settings.snapshot.interface, self.photo_huds());
        let s = &mut self.snapshots;
        if s.preview_for != Some(key) {
            s.preview_wanted = true;
        }
        let cam = &self.camera;
        let now = [
            cam.position.x,
            cam.position.y,
            cam.position.z,
            cam.target.x,
            cam.target.y,
            cam.target.z,
            cam.fov_y,
        ];
        if s.camera != Some(now) {
            s.camera = Some(now);
            s.camera_moved = Some(Instant::now());
        } else if self.settings.snapshot.auto_refresh && s.camera_moved.is_some_and(|t| t.elapsed() >= SETTLE) {
            s.camera_moved = None;
            s.preview_wanted = true;
        }
        // (a 360° panorama has no preview to draw: its picture is the last panorama)
        if s.preview_wanted && s.job.is_none() && in_world && !self.capture_360.capturing() && !s.ui.pano {
            s.preview_wanted = false;
            s.preview_for = Some(key);
            self.photo_job(Purpose::Preview, renderer);
        }
    }

    /// What the photo window asked.
    pub(super) fn photo_action(&mut self, action: Action, renderer: &Renderer) {
        match action {
            Action::Refresh => self.snapshots.preview_wanted = true,
            // the outfit's photo mode: its own photo, shown for confirmation
            Action::Take if self.outfit_photo_mode() => self.outfit_portrait_shoot(),
            Action::Take => {
                self.snapshots.quiet = false;
                // the photo quality waits for the textures in view to load
                // at full resolution (photo_update takes it then, or after
                // quality::DETAIL_WAIT); every photo waits for the pipelines
                // its settings compile on a worker: the quality's MSAA
                // (#1746), and the sun shadows or the traced light the
                // window's shadow quality turns on (the scene shaders leave
                // them out while they are off, `ShaderPaths`)
                let quality =
                    self.settings.photo_held.is_some() && (self.scene.textures.pending_in_view() > 0 || self.photo_quality_climbing());
                if !self.snapshots.ui.pano && (quality || !renderer.photo_ready()) && !std::mem::take(&mut self.snapshots.detail_ready) {
                    if self.snapshots.detail_wait.is_none() && !self.photo_busy() {
                        log::info!(
                            "photo quality: waiting for {} textures{}{}",
                            self.scene.textures.pending_in_view(),
                            if renderer.photo_ready() { "" } else { " and the pipelines" },
                            if self.photo_quality_climbing() {
                                ", the boost climbing"
                            } else {
                                ""
                            }
                        );
                        self.snapshots.detail_wait = Some(Instant::now());
                    }
                    return;
                }
                match self.snapshots.ui.destination {
                    // 360°: the panorama's own capture (Ctrl+` and the reel
                    // keep taking ordinary photos)
                    Destination::Disk if self.snapshots.ui.pano => self.capture_360_shutter(super::capture_360::Shutter::Disk(None)),
                    Destination::Disk => self.photo_take(renderer, None),
                    Destination::Inventory => self.photo_to_inventory(renderer),
                    Destination::Profile => self.photo_to_profile(renderer),
                    Destination::Email => self.photo_to_postcard(renderer),
                }
            }
            Action::Confirm(yes) => {
                let cost = self.snapshots.confirm.take();
                // a photo of the reel waiting for its price, or a new one
                if !self.photo_reel_confirmed(cost.filter(|_| yes))
                    && let Some(cost) = cost
                    && yes
                {
                    self.photo_inventory_start(cost, renderer);
                }
            }
            Action::CloseAfford => self.snapshots.short = None,
            Action::QualityWarning(yes) => {
                if yes {
                    log::info!("photo quality: warning accepted");
                    let risk = self.options_ui.gpu_close_risk_until;
                    self.snapshots.quality_accepted(&mut self.settings.snapshot, risk, Instant::now());
                    self.settings.save();
                } else {
                    self.snapshots.quality_ask = None;
                }
            }
            Action::PersonalLighting => {
                crate::ui::widgets::open_floater(&self.egui_ctx, "personal_lighting", &mut self.panels.personal_lighting)
            }
            Action::KeepLight => self.keep_photo_light(),
            Action::Controls => {
                if !self.panels.camera_controls && !self.panels.movement_controls {
                    self.panels.camera_controls = true;
                }
                crate::ui::widgets::expand_floater(&self.egui_ctx, crate::ui::controls::WINDOW);
                // opened by hand: it stays when the flight ends
                self.snapshots.free_opened_controls = false;
            }
            Action::ShowItem => {
                if let Some(id) = self.snapshots.message_item {
                    crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                    self.inventory_ui.show_original(&self.world.inventory, id);
                }
            }
            // our profile, whose Feed tab shows the post
            Action::ShowProfile => {
                let me = self.world.agent_id;
                self.profile_ui.open(&mut self.world, me);
            }
            Action::SaveAs if self.snapshots.ui.pano => self.capture_360_ask_path(renderer),
            Action::SaveAs | Action::ChooseFolder => {
                if self.photo_dialog_busy(Asker::Photo) {
                    return;
                }
                let save_as = action == Action::SaveAs;
                self.snapshots.dialog_title = if save_as {
                    aurora_i18n::tr!("photo-save-dialog")
                } else {
                    aurora_i18n::tr!("photo-folder-dialog")
                };
                let s = &self.settings.snapshot;
                let folder = s.folder();
                let _ = std::fs::create_dir_all(&folder);
                let stamp = s.timestamp_names.then(snapshot::local_stamp);
                let name = snapshot::free_path(&folder, &s.base_name, stamp.as_deref(), s.format);
                let name = name.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let title = self.snapshots.dialog_title;
                let (tx, rx) = crossbeam_channel::bounded(1);
                std::thread::spawn(move || {
                    let dialog = rfd::FileDialog::new().set_directory(&folder).set_title(title);
                    let path = if save_as {
                        dialog
                            .set_file_name(name)
                            .add_filter(aurora_i18n::tr!("photo-images"), &["png", "jpg", "jpeg", "bmp"])
                            .save_file()
                    } else {
                        dialog.pick_folder()
                    };
                    let _ = tx.send((save_as, path));
                });
                self.snapshots.dialog = Some(rx);
            }
            Action::OpenFolder => {
                // the folder shown, its last photo selected only when it
                // is in it (a photo saved before the folder changed is not)
                let folder = self.settings.snapshot.folder();
                let last = self
                    .snapshots
                    .last_saved
                    .as_deref()
                    .filter(|f| f.parent() == Some(folder.as_path()));
                gallery::reveal(&folder, last);
            }
            Action::OpenPhoto(path) => gallery::open(&path),
            Action::Freeze(on) => {
                self.snapshots.held = None;
                self.snapshots.held_view = None;
                self.snapshots.reel.held = None;
                if on {
                    self.photo_job(Purpose::Hold, renderer);
                } else {
                    self.snapshots.preview_wanted = true;
                }
            }
            Action::TurnToCamera => self.photo_turn_to_camera(),
            Action::Changed => {
                self.snapshots.preview_wanted = true;
                self.settings.save();
            }
            Action::Saved => self.settings.save(),
            Action::ImportLut | Action::RemoveLut(_) | Action::OpenLutFolder => self.photo_lut_action(action, Asker::Photo),
            Action::Reel(a) => self.photo_reel_action(a, renderer),
        }
    }

    /// The LUTs' actions of the looks editor: import, remove, open their
    /// folder (the Photo window's, the Director's Filters tab or the World
    /// filters window: `asker`).
    pub(super) fn photo_lut_action(&mut self, action: Action, asker: Asker) {
        match action {
            Action::ImportLut => {
                let open = self.photo_open_dialog();
                match self.snapshots.lut_import_ask(asker, open) {
                    Ok(()) => {}
                    Err(Some(title)) => {
                        self.photo_dialog_refused(asker, title);
                        return;
                    }
                    // the dialog closed, the tables it chose still being
                    // read: one import at a time, and it says so
                    Err(None) => {
                        self.photo_refuse(asker, aurora_i18n::tr!("photo-lut-importing").to_owned(), Until::Read);
                        return;
                    }
                }
                let dir = self.photo_luts().dir().to_path_buf();
                let (tx, rx) = crossbeam_channel::bounded(1);
                let picking = self.snapshots.lut_picking.clone();
                picking.store(true, std::sync::atomic::Ordering::Relaxed);
                let title = aurora_i18n::tr!("photo-lut-dialog");
                self.snapshots.lut_dialog_title = title;
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new()
                        .set_title(title)
                        .add_filter(aurora_i18n::tr!("photo-lut-files"), &["cube", "CUBE"])
                        .pick_files();
                    picking.store(false, std::sync::atomic::Ordering::Relaxed);
                    let _ = tx.send(picked.map(|paths| LutLibrary::import_all(&dir, &paths)));
                });
                self.snapshots.lut_import = Some(rx);
            }
            Action::RemoveLut(name) => {
                if let Err(e) = self.photo_luts().remove(&name) {
                    log::warn!("photo LUT {name} not removed: {e}");
                }
                let id = format!("{}{name}", looks::LUT);
                self.settings.snapshot.looks.retain(|l| l.id != id);
                self.settings.world_look.looks.retain(|l| l.id != id);
                self.settings.save();
            }
            Action::OpenLutFolder => {
                let dir = self.photo_luts().dir().to_path_buf();
                let _ = std::fs::create_dir_all(&dir);
                gallery::reveal(&dir, None);
            }
            _ => {}
        }
    }

    /// The tables' list for the interface, and an import that came back:
    /// the table chosen and said.
    fn photo_luts_update(&mut self) {
        // (the world's filters read a table of the library too)
        let shown = self.panels.snapshot || self.panels.director || self.panels.world_look || self.settings.world_look.on;
        if !self.snapshots.luts_followed(shown) {
            return;
        }
        self.photo_luts().poll();
        for failure in self.photo_luts().take_failures() {
            let text = aurora_i18n::tr!("photo-lut-failed", error = failure);
            self.snapshots.say(text.clone(), true);
            self.photo_vf_error(&text);
        }
        let names = self.photo_luts().names().to_vec();
        if self.snapshots.ui.lut_names != names {
            self.snapshots.ui.lut_names = names;
        }
        let Some(rx) = &self.snapshots.lut_import else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            // the dialog's thread ended without an answer (a panic): the
            // import is over, or every photo file dialog would stay refused
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                log::warn!("photo LUT import: the dialog's thread ended without an answer");
                self.snapshots.lut_import = None;
                self.snapshots.lut_picking.store(false, std::sync::atomic::Ordering::Relaxed);
                // the refusals said while it was open go this frame too
                // (`photo_refusals_settle`); the error is said in the window
                // that asked, and kept
                let text = aurora_i18n::tr!("photo-lut-import-stopped");
                let asker = self.snapshots.lut_import_for;
                self.photo_say_to(asker, text.to_owned(), true);
                return;
            }
        };
        self.snapshots.lut_import = None;
        // (the refusals said while its dialog was open or its tables read go
        // this frame, `photo_refusals_settle`; its outcome stays where it is
        // said)
        let asker = self.snapshots.lut_import_for;
        let to_world = asker == Asker::World;
        let Some(results) = result else { return };
        // the tables kept, the first one chosen; the failures said together
        let mut first = None;
        let mut count = 0;
        let mut failures = Vec::new();
        for outcome in results {
            match outcome {
                Ok((name, lut)) => {
                    self.photo_luts().imported(name.clone(), lut);
                    count += 1;
                    first.get_or_insert(name);
                }
                Err(e) => {
                    log::warn!("photo LUT not imported: {e}");
                    failures.push(e);
                }
            }
        }
        if let Some(name) = first {
            let text = if count == 1 {
                aurora_i18n::tr!("photo-lut-imported", name = looks::lut_display(&name))
            } else {
                aurora_i18n::tr!("photo-lut-imported-many", count = count)
            };
            let id = format!("{}{name}", looks::LUT);
            if to_world {
                let world = &mut self.settings.world_look;
                self.snapshots.world_ui.looks.pick(
                    &mut crate::ui::looks_editor::Stack::world(world, &mut self.settings.snapshot.look_favorites),
                    &id,
                );
                world.on = true;
            } else {
                let editor = match self.snapshots.lut_import_for {
                    Asker::Director => &mut self.director.looks,
                    _ => &mut self.snapshots.ui.looks,
                };
                editor.pick(&mut crate::ui::looks_editor::Stack::photo(&mut self.settings.snapshot), &id);
            }
            self.settings.save();
            // the outcome is said in the window that asked, like a refusal
            if asker == Asker::Photo {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say_outcome(&text, false, now);
                self.snapshots.say_outcome(text, false);
            } else {
                self.photo_say_to(asker, text, false);
            }
        }
        if !failures.is_empty() {
            let text = aurora_i18n::tr!("photo-lut-failed", error = failures.join("; "));
            if asker == Asker::Photo {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say_outcome(&text, true, now);
                self.snapshots.say_outcome(text, true);
            } else {
                self.photo_say_to(asker, text, true);
            }
        }
    }

    /// AURORA_DEMO_PHOTO_LOOK=<look>[+<look>…][:<percent>][:compare][:panel[=<left>]]
    /// [:open][:menu][:replace][:folded][:favorites]
    /// [:tab=legacy|aurora|luts][:search=<text>][:set=<n>,<v>,…], with
    /// AURORA_DEMO_SNAPSHOT: the looks stacked in that order (`Sepia`,
    /// `aurora:vhs`, `lut:<file>`, `lut:demo` for a warm table written
    /// into the library, or `pack:<pack>/<table>` for a creator's table
    /// built in), the last one chosen, at that strength (100 by
    /// default), the before / after line in the middle, the viewfinder's
    /// filter panel open on the chosen look's tab or the one given, a
    /// search typed, the chosen Aurora look's settings set (the photo
    /// window's settings scrolled to the filters), the cards open to their
    /// settings, the last card's ⋯ actions shown, Replace on, the catalogue
    /// folded, the stack's looks starred with the ★ list shown. Without it,
    /// the scenarios start with no look.
    fn photo_look_demo(&mut self) {
        let value = std::env::var("AURORA_DEMO_PHOTO_LOOK").unwrap_or_default();
        let mut parts: Vec<&str> = value.split('+').collect();
        let last = parts.pop().unwrap_or_default();
        let mut tokens = last.split(':');
        // `aurora:`, `lut:` and `pack:` ids hold a colon
        let id_of = |tokens: &mut std::str::Split<'_, char>| {
            let mut id = tokens.next().unwrap_or_default().to_owned();
            if matches!(id.as_str(), "aurora" | "lut" | "pack")
                && let Some(rest) = tokens.next()
            {
                id = format!("{id}:{rest}");
            }
            id
        };
        let mut ids: Vec<String> = parts.iter().map(|part| id_of(&mut part.split(':'))).collect();
        ids.push(id_of(&mut tokens));
        for id in &mut ids {
            if id == "lut:demo" {
                *id = format!("{}{}", looks::LUT, self.photo_demo_lut());
            }
        }
        let s = &mut self.settings.snapshot;
        s.looks = ids
            .iter()
            .filter(|id| looks::name(id).is_some())
            .map(|id| looks::Layer::new(id.clone()))
            .collect();
        let ui = &mut self.snapshots.ui.looks;
        ui.selected = s.looks.len().saturating_sub(1);
        ui.compare = None;
        ui.replace = false;
        if let Some(layer) = s.looks.last() {
            ui.tab = looks::tab_of(&layer.id);
        }
        for part in tokens {
            match part.split_once('=') {
                Some(("tab", tab)) => {
                    ui.tab = match tab {
                        "aurora" => looks::Tab::Aurora,
                        "luts" => looks::Tab::Luts,
                        _ => looks::Tab::Legacy,
                    };
                }
                Some(("search", text)) => ui.query = text.to_owned(),
                Some(("panel", left)) => {
                    self.snapshots.vf.looks = true;
                    self.snapshots.vf.hinted = true;
                    self.snapshots.vf.looks_from = left.parse::<f32>().ok().map(|left| [left / 100.0, 0.2]);
                    ui.reveal = true;
                }
                Some(("set", values)) => {
                    if let Some(layer) = s.looks.last() {
                        let values: Vec<f32> = values.split(',').filter_map(|v| v.parse().ok()).collect();
                        s.look_settings.insert(layer.id.clone(), values);
                    }
                }
                _ => match part {
                    "compare" => ui.compare = Some(0.5),
                    "replace" => ui.replace = true,
                    "open" => {
                        for layer in &s.looks {
                            ui.open_card(&layer.id);
                        }
                    }
                    "menu" => ui.show_menu(s.looks.len().saturating_sub(1)),
                    "folded" => ui.folded = true,
                    "favorites" => {
                        for layer in &s.looks {
                            looks::toggle_favorite(&mut s.look_favorites, &layer.id);
                        }
                        ui.favorites = true;
                    }
                    "panel" => {
                        self.snapshots.vf.looks = true;
                        self.snapshots.vf.hinted = true;
                        ui.reveal = true;
                    }
                    strength => {
                        if let (Ok(v), Some(layer)) = (strength.parse::<u8>(), s.looks.last_mut()) {
                            layer.strength = v.min(100);
                        }
                    }
                },
            }
        }
        looks::sanitize(&mut s.looks);
        for layer in &s.looks {
            log::info!("photo look demo: {} at {} %", layer.id, layer.strength);
        }
    }

    /// The demo's table: warm lights and teal shadows, 17 points a side,
    /// written into the library once.
    fn photo_demo_lut(&mut self) -> String {
        const NAME: &str = "Demo warm.cube";
        let path = self.photo_luts().dir().join(NAME);
        if !path.exists() {
            let n = 17;
            let mut text = format!(
                "TITLE \"Demo warm\"
LUT_3D_SIZE {n}
"
            );
            for b in 0..n {
                for g in 0..n {
                    for r in 0..n {
                        let c = [r, g, b].map(|v| v as f32 / (n - 1) as f32);
                        let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                        let tint = [0.08 * l - 0.04 * (1.0 - l), 0.02 * l, -0.06 * l + 0.05 * (1.0 - l)];
                        let o = [0, 1, 2].map(|k| (c[k] + tint[k]).clamp(0.0, 1.0));
                        text.push_str(&format!(
                            "{:.5} {:.5} {:.5}
",
                            o[0], o[1], o[2]
                        ));
                    }
                }
            }
            let _ = std::fs::create_dir_all(self.photo_luts().dir());
            if let Err(e) = std::fs::write(&path, text) {
                log::warn!("photo look demo: {NAME} not written: {e}");
            }
            self.photo_luts().refresh();
        }
        NAME.to_owned()
    }

    /// What the photo is doing, for a progress line: details loading, the
    /// drawing, the save, the upload.
    fn photo_busy_line(&self) -> Option<(f32, String)> {
        if let Some(line) = self.capture_360.busy_line() {
            return Some(line);
        }
        let s = &self.snapshots;
        if let Some(line) = s.strobe.recording_line() {
            return Some(line);
        }
        if let Some(t) = s.detail_wait {
            let wait = snapshot::quality::DETAIL_WAIT.as_secs_f32();
            Some((
                (t.elapsed().as_secs_f32() / wait).min(1.0) * 0.5,
                aurora_i18n::tr!("photo-quality-loading", count = self.scene.textures.pending_in_view()).to_owned(),
            ))
        } else if let Some(saving) = &s.saving {
            Some((0.5 + 0.5 * saving.fraction(), aurora_i18n::tr!("photo-saving").to_owned()))
        } else if let Some(upload) = &s.upload {
            Some(match upload {
                Upload::Encoding { .. } => (0.6, aurora_i18n::tr!("photo-encoding").to_owned()),
                Upload::Sent(_) => (0.85, aurora_i18n::tr!("photo-uploading").to_owned()),
                Upload::Profile { bytes: None, .. } => (0.6, aurora_i18n::tr!("photo-profile-encoding").to_owned()),
                Upload::Profile { bytes: Some(_), .. } => (0.85, aurora_i18n::tr!("photo-profile-posting").to_owned()),
                Upload::Postcard { encoded: false, .. } => (0.6, aurora_i18n::tr!("photo-profile-encoding").to_owned()),
                Upload::Postcard { encoded: true, .. } => (0.85, aurora_i18n::tr!("photo-email-sending").to_owned()),
            })
        } else {
            s.job.as_ref().filter(|j| !j.purpose.quiet()).map(|j| {
                let (frame, count) = j.frame();
                if let Some(exposure) = j.exposure.as_ref().filter(|_| count > j.tiles.len() + 1) {
                    let what = match exposure.left((frame, count), Instant::now()) {
                        Some(left) => {
                            aurora_i18n::tr!(
                                "photo-exposing-left",
                                frame = frame + 1,
                                count = count,
                                seconds = left.ceil() as u32
                            )
                        }
                        None => aurora_i18n::tr!("photo-exposing", frame = frame + 1, count = count),
                    };
                    return (0.5 * frame as f32 / count as f32, what.to_owned());
                }
                let f = 0.5 * j.next as f32 / j.tiles.len().max(1) as f32;
                let what = if j.tiles.len() > 1 {
                    aurora_i18n::tr!("photo-rendering-tiles", tile = j.next + 1, count = j.tiles.len()).to_owned()
                } else {
                    aurora_i18n::tr!("photo-rendering").to_owned()
                };
                (f, what)
            })
        }
    }

    /// The photo mode's look: Preferences', or the demo's for the run
    /// (AURORA_DEMO_SNAPSHOT=classic the Legacy floater, viewfinder… the
    /// viewfinder, any other scenario the panel).
    pub(super) fn photo_style(&self) -> crate::settings::PhotoWindowStyle {
        // the outfit's photo mode is the viewfinder's square, whatever the
        // window chosen
        if self.outfit_photo_mode() {
            return crate::settings::PhotoWindowStyle::Aurora;
        }
        self.snapshots
            .demo
            .as_ref()
            .and_then(|d| d.style)
            .unwrap_or(self.settings.photo_window)
    }

    /// The demo's viewfinder steps due this frame: aim at the own avatar's
    /// face and half-press, then release.
    pub(super) fn photo_demo_viewfinder(&self) -> (bool, bool) {
        let Some(d) = self.snapshots.demo.as_ref() else {
            return (false, false);
        };
        let Some(v) = d.viewfinder.as_ref() else {
            return (false, false);
        };
        (
            (v.focus || v.shoot || v.group) && self.frame_count == d.frame,
            v.shoot && self.frame_count == d.frame + 2,
        )
    }

    /// The demo adds the other avatars in view to the focus this frame
    /// (`group`), once the own avatar's has locked.
    pub(super) fn photo_demo_group(&self) -> bool {
        self.snapshots
            .demo
            .as_ref()
            .is_some_and(|d| d.viewfinder.as_ref().is_some_and(|v| v.group) && self.frame_count == d.frame + 40)
    }

    /// The card shows a photo sent to the inventory, the profile feed or by
    /// e-mail (its picture is the reel's card photo).
    fn photo_review_show(&mut self) {
        // (a photo of the reel sent again from the quick view: no card)
        if self.viewfinder_on() && !self.snapshots.reel.sent_again {
            self.snapshots.vf.review_until = self.egui_ctx.input(|i| i.time) + crate::ui::viewfinder::CARD_TIME;
        }
    }

    /// An upload's error, on the viewfinder's line too.
    fn photo_vf_error(&mut self, text: &str) {
        let now = self.egui_ctx.input(|i| i.time);
        self.snapshots.vf.say(text.to_owned(), true, now);
    }

    /// The photo window, the viewfinder, the full-frame view or the held
    /// photo, in the interface of the world.
    pub(super) fn photo_ui(
        &mut self,
        ctx: &egui::Context,
        p: &crate::theme::Palette,
        projector: &crate::ui::hud::Projector,
        renderer: &Renderer,
    ) {
        // a photo with the interface does not show the photo window
        if self.snapshots.capturing.is_some_and(|c| c.interface) {
            return;
        }
        let window = renderer.size();
        let photo = self.photo_size(window);
        let (interface, _) = self.photo_overlays(photo, window, self.outfit_photo_mode());
        // (not while it climbs: it is on its way up, not held back)
        let quality_reduced = self.settings.photo_held.is_some() && self.snapshots.fit.as_ref().is_some_and(|f| f.step > 0 && !f.climbing);
        // (the panel shows it in its own line, the viewfinder once at the top)
        let quality_note = std::mem::take(&mut self.snapshots.fit_note) && quality_reduced;
        // (over the quick view, open: drawn after it, photo_reel_quick)
        let mut actions = if self.snapshots.reel.quick.is_open() {
            Vec::new()
        } else {
            self.snapshots.ui.dialogs(ctx, p, self.snapshots.confirm, self.snapshots.short)
        };
        let quality_answer = match self.snapshots.quality_ask {
            Some(QualityAsk::Resets(_)) => crate::ui::options::gpu_resets_ask(ctx, p, "photo_quality_resets_warning"),
            Some(QualityAsk::First) => self.snapshots.ui.quality_warning(ctx, p),
            None => None,
        };
        actions.extend(quality_answer.map(Action::QualityWarning));
        // every switch of it (panel, viewfinder, its menu) goes through here
        let quality_before = self.settings.snapshot.quality;
        if self.viewfinder_on() {
            // the held photo under the overlay
            if let Some(t) = self.snapshots.held.as_ref().and_then(|h| h.texture.as_ref()) {
                crate::ui::snapshot::frozen(ctx, p, t);
            }
            let inventory = (self.snapshots.ui.destination == Destination::Inventory).then(|| self.photo_inventory_view(window));
            let profile = (self.snapshots.ui.destination == Destination::Profile).then(|| self.photo_profile_view(window));
            let email = (self.snapshots.ui.destination == Destination::Email).then(|| self.photo_email_view(window));
            let parts = self.photo_tiles(renderer, photo, interface);
            let (tiles, lens) = (parts.len(), self.photo_lens_view(&parts));
            // (held with this pass's clock, before a progress or the line
            // itself is drawn)
            self.photo_refusals_hold(ctx.input(|i| i.time));
            let busy = self.photo_busy_line();
            if let Some((_, what)) = &busy {
                let now = ctx.input(|i| i.time);
                self.snapshots.vf.busy(what, now);
            } else if quality_note {
                // the photo quality lowered for the video memory: said once
                let now = ctx.input(|i| i.time);
                let line = aurora_i18n::tr!("photo-quality-capped").to_owned();
                self.snapshots.vf.note(line, now, 4.0);
            }
            let message = self.snapshots.message.clone();
            let last_saved = self.snapshots.last_saved.clone();
            let gallery = self.snapshots.gallery.clone();
            self.photo_folder_text();
            let folder_text = self.snapshots.folder_text.take();
            // (lent to the light panel while the viewfinder draws)
            self.photo_env_lists(ctx);
            let env_ui = std::mem::take(&mut self.env_ui);
            let view = crate::ui::snapshot::View {
                viewfinder: true,
                window,
                photo,
                tiles,
                preview: None,
                busy,
                message: message.as_ref(),
                message_seq: self.snapshots.message_seq,
                last_saved: last_saved.as_deref(),
                gallery: &gallery,
                // (the dock has the reel's stack)
                reel: None,
                folder: folder_text.as_ref().map_or("", |(_, text)| text),
                inventory,
                item_saved: self.snapshots.message_item.is_some(),
                notice: message_is_notice(self.snapshots.message.as_ref(), self.snapshots.notice.as_ref()),
                refusal: self.snapshots.refusal_said(),
                profile,
                profile_posted: self.snapshots.message_profile,
                email,
                exposure: self.settings.exposure,
                shadow_quality: self.settings.shadow_quality,
                ambient_occlusion: self.settings.ssao,
                quality_boost: self.settings.photo_held.is_some(),
                hdr: self.settings.hdr_emissive,
                shadows: self.photo_shadow_view(),
                lens,
                env: env_view(&env_ui, &self.world.eep),
                back_key: self.settings.keybinds.get(crate::keybinds::Action::ResetCamera)[0].clone(),
                free_refused: self.world.rlva.camera_view_held(),
                quality_reduced,
                pano: self.capture_360.shown().map(|shown| crate::ui::snapshot::PanoShown {
                    image: shown.image.clone(),
                    yaw: shown.yaw,
                    serial: shown.serial,
                }),
            };
            // (under the reel's quick view, nothing of the viewfinder acts:
            // no focus by a click, no shutter)
            if !self.snapshots.reel.quick.is_open() {
                self.viewfinder_ui(ctx, p, projector, renderer, &view);
            }
            self.outfit_photo_mode_ui(ctx, p);
            drop(view);
            self.snapshots.folder_text = folder_text;
            self.env_ui = env_ui;
        } else if self.snapshots.ui.full_frame && self.panels.snapshot {
            actions.extend(self.snapshots.ui.full_frame(
                ctx,
                p,
                &mut self.settings.snapshot,
                &mut self.settings.camera.fov,
                crate::camera::DEFAULT_FOV,
                photo,
                window,
            ));
            let editing = self.photo_editing();
            let inventory = self.snapshots.inventory_over.keeps_full_frame();
            let edit = self.snapshots.edit.keeps_full_frame(editing);
            // (a menu or a dialog over the picture, the region restart's for
            // one, is drawn after this: the press closes it alone)
            let menu = crate::ui::menu::menu_or_dialog_open(ctx);
            if !inventory && !edit && !menu && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.snapshots.ui.full_frame = false;
            }
        } else if self.panels.snapshot {
            let inventory = (self.snapshots.ui.destination == Destination::Inventory).then(|| self.photo_inventory_view(window));
            let profile = (self.snapshots.ui.destination == Destination::Profile).then(|| self.photo_profile_view(window));
            let email = (self.snapshots.ui.destination == Destination::Email).then(|| self.photo_email_view(window));
            // (before the state is taken: it says what the photo is made of)
            let parts = self.photo_tiles(renderer, photo, interface);
            let (tiles, lens) = (parts.len(), self.photo_lens_view(&parts));
            let mut state = std::mem::take(&mut self.snapshots.ui);
            self.photo_folder_text();
            let s = &self.snapshots;
            let busy = if let Some(line) = self.capture_360.busy_line() {
                Some(line)
            } else if let Some(t) = s.detail_wait {
                let wait = snapshot::quality::DETAIL_WAIT.as_secs_f32();
                Some((
                    (t.elapsed().as_secs_f32() / wait).min(1.0) * 0.5,
                    aurora_i18n::tr!("photo-quality-loading", count = self.scene.textures.pending_in_view()).to_owned(),
                ))
            } else if let Some(saving) = &s.saving {
                Some((0.5 + 0.5 * saving.fraction(), aurora_i18n::tr!("photo-saving").to_owned()))
            } else if let Some(upload) = &s.upload {
                Some(match upload {
                    Upload::Encoding { .. } => (0.6, aurora_i18n::tr!("photo-encoding").to_owned()),
                    Upload::Sent(_) => (0.85, aurora_i18n::tr!("photo-uploading").to_owned()),
                    Upload::Profile { bytes: None, .. } => (0.6, aurora_i18n::tr!("photo-profile-encoding").to_owned()),
                    Upload::Profile { bytes: Some(_), .. } => (0.85, aurora_i18n::tr!("photo-profile-posting").to_owned()),
                    Upload::Postcard { encoded: false, .. } => (0.6, aurora_i18n::tr!("photo-profile-encoding").to_owned()),
                    Upload::Postcard { encoded: true, .. } => (0.85, aurora_i18n::tr!("photo-email-sending").to_owned()),
                })
            } else {
                s.job.as_ref().filter(|j| !j.purpose.quiet()).map(|j| {
                    let f = 0.5 * j.next as f32 / j.tiles.len().max(1) as f32;
                    let what = if j.tiles.len() > 1 {
                        aurora_i18n::tr!("photo-rendering-tiles", tile = j.next + 1, count = j.tiles.len()).to_owned()
                    } else {
                        aurora_i18n::tr!("photo-rendering").to_owned()
                    };
                    (f, what)
                })
            };
            let classic = self.photo_style() == crate::settings::PhotoWindowStyle::Legacy;
            let no_time = |_: i64| String::new();
            let gallery = s.gallery.clone();
            let view = crate::ui::snapshot::View {
                viewfinder: false,
                window,
                photo,
                tiles,
                preview: s.held.as_ref().and_then(|h| h.texture.as_ref()).or(s.preview.as_ref()),
                busy,
                message: s.message.as_ref(),
                message_seq: s.message_seq,
                last_saved: s.last_saved.as_deref(),
                gallery: &gallery,
                reel: (!classic).then(|| s.reel.view(&[], &no_time)),
                folder: s.folder_text.as_ref().map_or("", |(_, text)| text),
                inventory,
                item_saved: s.message_item.is_some(),
                notice: message_is_notice(s.message.as_ref(), s.notice.as_ref()),
                refusal: s.refusal_said(),
                profile,
                profile_posted: s.message_profile,
                email,
                exposure: self.settings.exposure,
                shadow_quality: self.settings.shadow_quality,
                ambient_occlusion: self.settings.ssao,
                quality_boost: self.settings.photo_held.is_some(),
                hdr: self.settings.hdr_emissive,
                shadows: self.photo_shadow_view(),
                lens,
                env: env_view(&self.env_ui, &self.world.eep),
                back_key: self.settings.keybinds.get(crate::keybinds::Action::ResetCamera)[0].clone(),
                free_refused: self.world.rlva.camera_view_held(),
                quality_reduced,
                pano: self.capture_360.shown().map(|shown| crate::ui::snapshot::PanoShown {
                    image: shown.image.clone(),
                    yaw: shown.yaw,
                    serial: shown.serial,
                }),
            };
            let mut open = self.panels.snapshot;
            actions.extend(state.show(
                ctx,
                p,
                &mut open,
                &mut self.settings.snapshot,
                &mut self.settings.camera.fov,
                crate::camera::DEFAULT_FOV,
                &view,
                classic,
            ));
            self.snapshots.ui = state;
            self.panels.snapshot = open;
        }
        if !quality_before && self.settings.snapshot.quality {
            let risk = self.options_ui.gpu_close_risk_until;
            self.snapshots.quality_held_off(&mut self.settings.snapshot, risk, Instant::now());
        }
        for a in actions {
            self.photo_action(a, renderer);
        }
        self.photo_closing();
        // the quick view: photo mode's, closed with it; or the toolbar's
        // Photo roll's, opened without it
        if self.panels.snapshot || !self.snapshots.reel.in_photo_mode {
            self.photo_reel_quick(ctx, p, renderer);
        } else {
            self.snapshots.reel.quick.close();
        }
        // (its "Show item" and "Show profile" close the mode too)
        self.photo_closing();
        if !self.panels.snapshot {
            // (a closed window leaves the 360° format, and its panorama is let go)
            self.snapshots.ui.set_pano(false);
            self.capture_360.release_shown();
            self.snapshots.quality_ask = None;
            self.snapshots.ui.full_frame = false;
            if self.snapshots.held.take().is_some() {
                self.snapshots.ui.freeze = false;
                self.snapshots.reel.held = None;
            }
        }
    }

    /// The frozen photo let go, as "Freeze frame" switched off does.
    pub(super) fn photo_release_freeze(&mut self) {
        self.snapshots.ui.freeze = false;
        self.snapshots.held = None;
        self.snapshots.held_view = None;
        self.snapshots.reel.held = None;
        self.snapshots.preview_wanted = true;
    }

    /// The held photo over the world (drawn first, under the windows).
    pub(super) fn photo_held(&self, ctx: &egui::Context, p: &crate::theme::Palette) -> bool {
        match self.snapshots.held.as_ref().and_then(|h| h.texture.as_ref()) {
            Some(t) if self.panels.snapshot => {
                crate::ui::snapshot::frozen(ctx, p, t);
                true
            }
            _ => false,
        }
    }

    /// The full-frame view and the viewfinder hide the rest of the
    /// interface.
    pub(super) fn photo_full_frame(&self) -> bool {
        self.panels.snapshot && (self.snapshots.ui.full_frame || self.viewfinder_on())
    }

    /// Ctrl+Shift+S (Action::PhotoWindow) and the menu's Photo. Port of the
    /// "Take Snapshot" menu item, `Floater.Show` "snapshot" (menu_viewer.xml),
    /// and of LLFloaterSnapshot::onOpen (indra/newview/llfloatersnapshot.cpp):
    /// opens the photo window, or brings an open one forward with a fresh
    /// preview, and never closes it (#4625); the viewfinder is the exception
    /// ([`photo_shortcut`]). The toolbar button stays a toggle
    /// ([`Self::photo_window_toggle`]).
    pub(super) fn photo_window_shortcut(&mut self) {
        let style = self.photo_style();
        match photo_shortcut(self.panels.snapshot, style) {
            PhotoShortcut::Leave => self.panels.snapshot = false,
            PhotoShortcut::Show => {
                let id = photo_window_id(style);
                if self.panels.snapshot {
                    self.snapshots.mode_stays();
                    crate::ui::widgets::bring_floater_front(&self.egui_ctx, id);
                } else {
                    crate::ui::widgets::open_floater(&self.egui_ctx, id, &mut self.panels.snapshot);
                }
                // (the viewfinder needs none: its view is live)
                self.snapshots.preview_wanted = true;
            }
        }
    }

    /// The toolbar's Photo button (the snapshot command, `Floater.Toggle`,
    /// commands.xml): the window of the chosen style, a minimized one
    /// expanded.
    pub(super) fn photo_window_toggle(&mut self) {
        let id = photo_window_id(self.photo_style());
        crate::ui::widgets::toggle_floater(&self.egui_ctx, id, &mut self.panels.snapshot);
    }

    /// The toolbar's 360 button closes the photo window, minimized or not.
    pub(super) fn photo_window_toggled_off(&mut self) {
        self.panels.snapshot = false;
        crate::ui::widgets::closed_by_user(&self.egui_ctx, photo_window_id(self.photo_style()));
    }

    /// Escape closes the right-click menu of the viewfinder's dock; true
    /// when it was open.
    pub(super) fn dock_menu_escape(&mut self) -> bool {
        if !self.viewfinder_on() {
            return false;
        }
        let events = self.gfx.as_mut().map(|g| &mut g.egui_state.egui_input_mut().events);
        self.snapshots.vf.escape_dock_menu(events)
    }

    /// Escape leaves the full-frame view, then brings the free camera back,
    /// instead of resetting the camera. In the viewfinder: the dock's
    /// right-click menu closes, before what Edit shows, then a menu open
    /// closes, then the selection, Edit and the inventory over the picture,
    /// the free camera comes
    /// back, the first person view ends, then the photo mode closes.
    pub(super) fn photo_escape(&mut self) -> bool {
        // (again here for a key other than Escape bound to this)
        if self.dock_menu_escape() {
            return true;
        }
        if self.photo_edit_asks() {
            return true;
        }
        // a link's question over the picture reads it from egui (not with the
        // interface off: it is not drawn)
        if self.photo_full_frame() && self.url_confirm.is_some() && !self.interface.ui_off {
            return true;
        }
        if self.viewfinder_on() {
            let v = &mut self.snapshots.vf;
            if v.countdown.is_some() {
                v.countdown = None;
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.say(aurora_i18n::tr!("photo-vf-timer-cancelled"), false, now);
            } else if self.world.photo_isolation.picking {
                // the choosing in the scene stops, its panel left open
                self.world.photo_isolation.set_picking(false);
            } else if v.preset_form.picking {
                v.preset_form.picking = false;
            } else if v.menu || v.help || v.drawer || v.isolate || v.presets || v.light || v.open_shutter {
                v.menu = false;
                v.help = false;
                v.drawer = false;
                v.isolate = false;
                v.presets = false;
                v.light = false;
                v.open_shutter = false;
            } else if self.photo_edit_escape() {
                // Edit's own steps, or the selection's
            } else if self.snapshots.inventory_over.escape() {
                // the inventory over the picture closes, the shot stays
            } else if self.camera.free().is_some() {
                self.snapshots.ui.free.on = false;
                self.photo_free_camera();
            } else if self.camera.mouselook() {
                self.toggle_mouselook();
            } else {
                self.panels.snapshot = false;
            }
            return true;
        }
        if self.photo_full_frame() {
            if self.photo_edit_escape() {
                return true;
            }
            if self.snapshots.inventory_over.escape() {
                return true;
            }
            self.snapshots.ui.full_frame = false;
            return true;
        }
        if self.camera.free().is_some() {
            if crate::snapshot::viewfinder::escape_resets_camera(self.panels.snapshot, self.director.free) {
                return false;
            }
            self.snapshots.ui.free.on = false;
            self.photo_free_camera();
            return true;
        }
        false
    }

    /// The free camera follows the window's switch while the window is
    /// open: it leaves the avatar where it is and the Controls window opens
    /// to drive it; the switch off, the window closed or Escape bring it
    /// back. Mouselook and a teleport end it too (`Camera::free`), which
    /// turns the switch off.
    pub(super) fn photo_free_camera(&mut self) {
        let flying = self.camera.free().is_some();
        if self.snapshots.free_flying && !flying {
            log::info!("free camera: ended by the camera (mouselook or teleport)");
            self.photo_free_finish();
            return;
        }
        if !self.panels.snapshot {
            // the next opening of the window starts on the avatar
            self.snapshots.ui.free.on = false;
        }
        // RLVa holds the view: the free camera ends and does not start
        // (`Rlva::camera_view_held`)
        if self.world.rlva.camera_view_held() {
            self.snapshots.ui.free.on = false;
            self.director.free = false;
        }
        // (the Director's window has the same switch, `director.free`)
        let want = ((self.panels.snapshot && self.snapshots.ui.free.on) || self.director.free) && self.in_world();
        if want && !flying {
            let mouselook = self.camera.mouselook();
            self.camera.start_free(&mut self.world.agent, &self.settings.camera);
            if mouselook {
                self.set_mouselook_grab(false);
            }
            // the Controls window drives it, on its camera tab
            self.snapshots.free_opened_controls = !self.panels.camera_controls && !self.panels.movement_controls;
            self.panels.camera_controls = true;
            self.panels.movement_controls = false;
            self.snapshots.free_flying = true;
            log::info!("free camera: on at {:.1?}", self.camera.position);
        } else if !want && flying {
            self.camera.end_free(&self.settings.camera);
            log::info!("free camera: back to the avatar");
            self.photo_free_finish();
        }
    }

    /// After a flight: the switch off for the next one, the Controls window
    /// closed again if the flight opened it.
    fn photo_free_finish(&mut self) {
        self.snapshots.free_flying = false;
        self.snapshots.ui.free.on = false;
        self.director.free = false;
        if std::mem::take(&mut self.snapshots.free_opened_controls) {
            self.panels.camera_controls = false;
            self.panels.movement_controls = false;
        }
    }

    /// The free camera this frame: the movement keys, the Controls window's
    /// buttons (`i`, held like the keys) and its joysticks move it, and the
    /// photo viewfinder's pad with them; Shift faster, Ctrl slower; with
    /// collisions it stops short of the objects and the ground and slides
    /// along them.
    pub(super) fn photo_free_move(&mut self, i: &crate::agent::MoveInput, dt: f32) {
        use crate::camera::free::{self, FreeMove};
        let Some(mut cam) = self.camera.free().copied() else {
            return;
        };
        // the pad adds to the joysticks: either one alone, or both pushed
        // the same way, goes at the full rate
        let pad = if self.viewfinder_on() {
            super::viewfinder::free_pad(self.snapshots.vf.pad)
        } else {
            Default::default()
        };
        let full = egui::Vec2::splat(1.0);
        let stick = (self.controls_free.0 + pad.fly).clamp(-full, full);
        let look = (self.controls_free.1 + pad.look).clamp(-full, full);
        let axis = |pos: bool, neg: bool| f32::from(u8::from(pos)) - f32::from(u8::from(neg));
        let m = FreeMove {
            forward: axis(i.forward, i.back) + stick.y,
            // the turn keys slide: the free camera turns with the mouse
            left: axis(i.turn_left || i.strafe_left, i.turn_right || i.strafe_right) - stick.x,
            up: axis(i.up, i.down) + pad.rise,
            fast: self.shift,
            slow: self.ctrl,
        };
        cam.turn(-look.x * free::LOOK_RATE * dt, look.y * free::LOOK_RATE * dt);
        let flight = self.snapshots.ui.free;
        if !m.is_still() {
            let delta = cam.step(m, flight.speed, dt);
            cam.position += if flight.no_collisions {
                delta
            } else {
                self.photo_free_collide(cam.position, delta)
            };
        }
        if let Some(f) = self.camera.free_mut() {
            *f = cam;
        }
    }

    /// `delta` from `from`, stopped short of the objects (their real
    /// triangles, the ones a click finds, phantom ones included) and of the
    /// ground.
    fn photo_free_collide(&self, from: glam::Vec3, delta: glam::Vec3) -> glam::Vec3 {
        use crate::camera::free::{CLEARANCE, collide};
        let (world, scene) = (&self.world, &self.scene);
        let moved = collide(from, delta, |at, dir, length| {
            let hit = scene.photo_probe(world, (at, dir), length);
            let mut room = hit.map_or(length, |p| (p - at).dot(dir).clamp(0.0, length));
            if dir.z < 0.0
                && let Some(land) = world.ground_height(at)
            {
                room = room.min(((at.z - land) / -dir.z).max(0.0));
            }
            room
        });
        // a slope under a level move
        let mut to = from + moved;
        if let Some(land) = world.ground_height(to) {
            to.z = to.z.max(land + CLEARANCE);
        }
        to - from
    }

    /// The photo's quick light (`snapshot::light`) while the window is open;
    /// the user's own as soon as it closes.
    fn photo_light(&mut self) {
        // the Director's keyframes give the sun while its track plays: over
        // the photo's own light, on the local environment alone
        if let Some(sun) = self.director_sun() {
            let under = if self.panels.snapshot {
                self.snapshots.ui.light.env
            } else {
                crate::world::eep_photo::PhotoChoice::default()
            };
            self.world
                .eep
                .set_photo(crate::world::eep_photo::PhotoChoice { sun: Some(sun), ..under });
            return;
        }
        if !self.panels.snapshot {
            self.snapshots.ui.light = self.snapshots.ui.light.closed();
            // the outfit's auto portrait in its studio light
            if let Some(studio) = self.outfit_portrait_light() {
                self.world.eep.set_photo(studio);
                self.scene.attached_lights = self.snapshots.ui.light.attached_lights;
                return;
            }
            // (the user's own fades back in)
            self.world.eep.close_photo();
        }
        let light = &mut self.snapshots.ui.light;
        // a change made elsewhere, a camera preset or "Keep this light"
        // took over part of the photo's environment
        if self.world.eep.take_photo_changed() && self.panels.snapshot {
            light.env = self.world.eep.photo_choice();
        }
        self.world.eep.set_photo(light.env);
        self.scene.attached_lights = light.attached_lights;
    }

    /// "Keep this light" (the photo window's button and Phototools'
    /// banner): the photo's environment becomes the user's own, and only it
    /// (`EnvSelector::keep_photo`).
    pub(super) fn keep_photo_light(&mut self) {
        if self.world.eep.keep_photo() {
            self.snapshots.ui.light.env = Default::default();
        }
    }

    /// The lists of the Light section load like the environment window's.
    fn photo_env_lists(&mut self, ctx: &egui::Context) {
        if !self.env_scan {
            self.env_scan = true;
            self.env_ui.scan_left = usize::MAX;
        }
        self.env_ui.refresh(ctx, &self.world.inventory);
    }

    /// The shadow quality the world is drawn with (`snapshot::light`).
    pub(super) fn photo_shadow_quality(&self) -> u8 {
        snapshot::light::drawn_levels(&self.settings, &self.snapshots.ui.light, self.panels.snapshot).0
    }

    /// The ambient occlusion the world is drawn with (`snapshot::light`).
    pub(super) fn photo_ambient_occlusion(&self) -> u8 {
        snapshot::light::drawn_levels(&self.settings, &self.snapshots.ui.light, self.panels.snapshot).1
    }

    /// The order of the transparent surfaces and the anti-aliasing the world
    /// is drawn with (`snapshot::light::drawn_order`).
    pub(super) fn photo_order(&self) -> (u8, u8) {
        snapshot::light::drawn_order(&self.settings, self.snapshots.order_open(self.panels.snapshot))
    }

    /// What the photo window's own choices change in the crash report's
    /// effect words.
    pub(super) fn photo_choices_drawn(&self) -> super::crash_state::Drawn {
        super::crash_state::Drawn {
            levels: (self.photo_shadow_quality(), self.photo_ambient_occlusion()),
            order: self.photo_order(),
        }
    }

    /// Whether a photo in tiles draws the whole of it first, small: for the
    /// ambient occlusion (GTAO may be forced over its method) and for the
    /// local exposure, which measures the whole picture.
    fn photo_needs_context(&self) -> bool {
        self.photo_ambient_occlusion() > 0 || (self.settings.hdr_emissive && self.settings.local_exposure_now().on)
    }

    /// The render settings with the photo's levels (`snapshot::light::render_settings`).
    pub(super) fn photo_render_settings(&self) -> aurora_render::RenderSettings {
        let open = self.panels.snapshot;
        snapshot::light::render_settings(&self.settings, &self.snapshots.ui.light, open, self.snapshots.order_open(open))
    }

    /// The exposure the frame is drawn with: the photo's, else Preferences'.
    pub(super) fn photo_exposure(&self) -> f32 {
        self.snapshots.ui.light.exposure.unwrap_or(self.settings.exposure)
    }

    /// The sun's shadows the frame is drawn with (softness, intensity): the
    /// photo's while its window is open, else Preferences'.
    pub(super) fn photo_shadows(&self) -> (f32, f32) {
        snapshot::light::drawn_shadows(&self.settings, &self.snapshots.ui.light, self.panels.snapshot)
    }

    /// Preferences' shadow values and the soft shadows' state, for the
    /// Light section's rows.
    fn photo_shadow_view(&self) -> crate::ui::snapshot::ShadowView {
        crate::ui::snapshot::ShadowView {
            softness: self.settings.shadow_softness,
            intensity: self.settings.shadow_intensity,
            soft: self.settings.soft_shadows,
        }
    }

    /// Preferences' largest blur and quality, for the photo's rows, and what they say of
    /// a true lens for a photo in `parts`.
    fn photo_lens_view(&self, parts: &[snapshot::TilePass]) -> crate::ui::snapshot::LensView {
        crate::ui::snapshot::LensView {
            through: self.true_lens_here(snapshot::drawn_pixels(parts), parts.len()),
            max_coc: self.settings.dof.max_coc,
            quality: self.settings.dof.quality,
        }
    }

    /// The clouds are held still: a switch of the session (never saved)
    /// shared by the photo window and Phototools, kept when the photo
    /// window closes (`PhotoLight::closed`).
    pub(super) fn photo_clouds_paused(&self) -> bool {
        self.snapshots.ui.light.clouds_paused
    }

    /// "Photo quality": raised while the window is open and the switch on,
    /// the user's values back as soon as either is off (they are also what
    /// a save in the meantime writes, `Settings::to_saved`).
    fn photo_quality(&mut self, renderer: &Renderer) {
        // switched on from Preferences › Graphics: the photo window's
        // warnings still come before the boost
        let now = Instant::now();
        if self.panels.snapshot && self.settings.snapshot.quality {
            let risk = self.options_ui.gpu_close_risk_until;
            self.snapshots.quality_held_off(&mut self.settings.snapshot, risk, now);
        }
        if self.photo_targets_small() {
            self.snapshots.targets_small_at = Some(now);
        }
        let want = self.panels.snapshot && self.settings.snapshot.quality;
        match (&self.settings.photo_held, want) {
            (None, true) if quality_waits(self.snapshots.job.as_ref().map(|job| &job.purpose)) => {}
            (None, true) => {
                // marked before the boost: a crash while it is drawn turns
                // the switch off at the next start
                crate::crash::photo_quality(true);
                let mut held = snapshot::quality::boost(&mut self.settings);
                // within what the video memory leaves, from the start, and
                // with room for what the estimate leaves out: the whole
                // boost is never drawn first on a card short of it, it
                // climbs there a step at a time (`photo_quality_fit`)
                // (with the 3D targets small, or just back, their figures
                // show room that is not there: from the user's own
                // settings, climbing once the targets are back,
                // `quality_start`)
                let start = quality_start(self.snapshots.targets_small_at.map(|at| now.duration_since(at)));
                let plan = self.photo_quality_plan(renderer, held.photo(&self.settings), start, false);
                if plan.reduced() {
                    held.retarget(&mut self.settings, plan.values);
                }
                let samples = self.msaa_samples(renderer);
                log::info!(
                    "photo quality: on (draw distance {} m, shadows {}, LOD {}, MSAA {samples}x{})",
                    self.settings.draw_distance,
                    self.settings.shadow_quality,
                    self.settings.lod_factor,
                    if plan.reduced() {
                        ", climbing as the video memory allows"
                    } else if (2..8).contains(&samples) {
                        // (1: the exact order of the transparent surfaces,
                        // drawn without MSAA)
                        ", the most this GPU supports"
                    } else {
                        ""
                    }
                );
                if plan.reduced() {
                    self.photo_quality_log(renderer, &plan);
                }
                self.snapshots.fit = Some(QualityFit {
                    step: plan.step,
                    checked: now,
                    changed: now,
                    climbing: plan.reduced(),
                    held_start: start.is_some(),
                    order: self.settings.snapshot.blend_order,
                });
                // (said once the climb stops short of the whole boost)
                self.snapshots.fit_note = false;
                self.settings.photo_held = Some(held);
                self.snapshots.settings_changed = true;
            }
            (Some(_), false) => {
                if let Some(mut held) = self.settings.photo_held.take() {
                    held.sync(&self.settings);
                    held.restore(&mut self.settings);
                }
                log::info!("photo quality: off, the user's settings back");
                crate::crash::photo_quality(false);
                self.snapshots.fit = None;
                self.snapshots.settings_changed = true;
            }
            (Some(_), true) => {
                // what the user changes meanwhile (Preferences) is theirs
                let mut held = self.settings.photo_held.take();
                if let Some(h) = held.as_mut() {
                    h.sync(&self.settings);
                    self.photo_quality_fit(renderer, h);
                }
                self.settings.photo_held = held;
            }
            (None, false) => {}
        }
        // the textures in view at full resolution only with the whole boost:
        // lowered, the video memory has no room for them either
        self.scene.textures.full_resolution = self.settings.photo_held.is_some() && self.snapshots.fit.as_ref().is_none_or(|f| f.step == 0);
    }

    /// The last session crashed or was stopped with "Photo quality" on: the
    /// switch goes off (the graphics settings themselves were never saved
    /// raised), and the login screen says so with a way to turn it back on.
    /// The Legacy Viewer has no such boost. `AURORA_DEMO_PHOTO_QUALITY_CRASH=1`
    /// shows the card in demo.
    pub(super) fn photo_quality_at_start(&mut self) {
        let crashed = crate::crash::take_photo_quality_crash();
        let demo = std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_DEMO_PHOTO_QUALITY_CRASH").is_some();
        if demo || (crashed && self.settings.snapshot.quality && self.settings.snapshot.quality_off_after_crash) {
            log::warn!("the last session ended badly with the photo quality on: switched off");
            self.settings.snapshot.quality = false;
            self.settings.save();
            self.login_form.photo_quality_off = true;
        } else if crashed {
            log::info!("the last session ended badly with the photo quality on: left as it is");
        }
    }

    /// The login card's answer: back on (true) or just read.
    pub(super) fn photo_quality_off_answer(&mut self, back_on: bool) {
        self.login_form.photo_quality_off = false;
        if back_on {
            log::info!("photo quality turned back on from the login card");
            self.settings.snapshot.quality = true;
            self.settings.save();
        }
    }

    /// The photo quality still climbing towards the whole boost: a photo
    /// taken now waits for it (with the details, quality::DETAIL_WAIT).
    /// Not while the drawing is paused: the climb waits for it to resume
    /// (`quality_may_raise`), the photo does not. A rebuild the video
    /// memory refused is still waited for, paused or not: the photo would
    /// be drawn while the targets are a pixel.
    fn photo_quality_climbing(&self) -> bool {
        self.settings.photo_held.is_some()
            && self.snapshots.fit.as_ref().is_some_and(|f| f.climbing)
            && (!self.drawing_paused() || self.last_render.video_memory_full)
    }

    /// The 3D targets are not full size: the drawing paused
    /// (`App::drawing_paused`, a sixteenth of the window on each side) or
    /// their rebuild refused by the video memory (a pixel, made again on a
    /// backoff). The driver's figures then show room that is not there.
    fn photo_targets_small(&self) -> bool {
        self.drawing_paused() || self.last_render.video_memory_full
    }

    /// The photo quality follows the video memory while it is on (the
    /// budget the driver grants can shrink while the window stays open):
    /// a step down as soon as the boost no longer fits, a step up once
    /// there is room to spare (`snapshot::quality::choose`). Never while a
    /// photo is drawn: its passes keep the targets they started with.
    fn photo_quality_fit(&mut self, renderer: &Renderer, held: &mut snapshot::quality::Held) {
        let now = Instant::now();
        let since_small = self.snapshots.targets_small_at.map(|at| now.duration_since(at));
        let Some(fit) = &mut self.snapshots.fit else {
            return;
        };
        if self.snapshots.job.is_some() {
            return;
        }
        // another order of the transparent surfaces takes its anti-aliasing
        // at once: waiting for the next reading would make the targets twice
        let order = self.settings.snapshot.blend_order;
        let before = std::mem::replace(&mut fit.order, order);
        if before != order {
            let whole = fit.step == 0;
            self.photo_quality_reorder(renderer, held, before, whole, since_small);
            return;
        }
        if now.duration_since(fit.checked) < FIT_EVERY || now.duration_since(fit.changed) < FIT_SETTLE {
            return;
        }
        // climbing, the next step once this one settled; then only with
        // time between; never before the renderer has the step's targets,
        // which the readings must hold, nor on the readings of small 3D
        // targets (`quality_may_raise`)
        let wait = if fit.climbing { FIT_SETTLE } else { FIT_RAISE_AFTER };
        let may_raise = quality_may_raise(now.duration_since(fit.changed), since_small, wait) && renderer.photo_ready();
        let current = fit.step;
        let from = quality_fit_from(current, fit.held_start, may_raise);
        let plan = self.photo_quality_plan(renderer, held.photo(&self.settings), from, may_raise);
        let Some(fit) = &mut self.snapshots.fit else {
            return;
        };
        fit.checked = now;
        let next = quality_fit_reading(current, plan.step, fit.climbing, fit.held_start, from.is_none(), may_raise);
        (fit.climbing, fit.held_start) = (next.climbing, next.held_start);
        if next.step == current {
            if next.climbed {
                // no room for the next step: the climb ends here
                self.snapshots.fit_note = current > 0;
                log::info!("photo quality: climbed to step {current} of {}", plan.steps - 1);
                self.photo_quality_log(renderer, &plan);
            }
            // The step held, but the user's values may have changed
            // meanwhile (Preferences): the plan is rebuilt from them, so its
            // values must be reconciled even at the same step, or a change
            // that only alters the boost's never reaches the settings.
            // `retarget` keeps the settings the user changed themselves.
            let before = crate::graphics_presets::Values::read(&self.settings);
            held.retarget(&mut self.settings, plan.values);
            if crate::graphics_presets::Values::read(&self.settings) != before {
                self.snapshots.settings_changed = true;
            }
            return;
        }
        let lowered = next.step > current;
        fit.step = next.step;
        fit.changed = now;
        held.retarget(&mut self.settings, plan.values);
        self.snapshots.settings_changed = true;
        self.snapshots.fit_note |= lowered;
        log::info!(
            "photo quality: {} (draw distance {} m, shadows {}, MSAA {}x)",
            if lowered { "lowered" } else { "raised" },
            self.settings.draw_distance,
            self.settings.shadow_quality,
            self.msaa_samples(renderer),
        );
        self.photo_quality_log(renderer, &plan);
    }

    /// The photo's order of the transparent surfaces changed from `before`
    /// while the photo quality is on, the whole of it or not (`whole`): its
    /// step for the new one, within the video memory
    /// (`snapshot::quality::replan`), then a climb from there as at a turn-on.
    /// With the 3D targets small, or just back, from the user's own settings
    /// (`quality_start`).
    fn photo_quality_reorder(
        &mut self,
        renderer: &Renderer,
        held: &mut snapshot::quality::Held,
        before: crate::graphics_presets::BlendMethod,
        whole: bool,
        since_small: Option<Duration>,
    ) {
        let user = held.photo(&self.settings);
        let start = quality_start(since_small);
        let plan = if start.is_some() {
            self.photo_quality_plan(renderer, user, start, false)
        } else {
            let asked = snapshot::quality::in_order(crate::graphics_presets::Values::read(&self.settings), before);
            let drawn = snapshot::quality::drawn_yet(asked, renderer.photo_ready());
            let (memory, screen) = (self.photo_memory(renderer), self.photo_quality_screen(renderer));
            snapshot::quality::replan(memory, user, drawn, screen, whole)
        };
        held.retarget(&mut self.settings, plan.values);
        self.snapshots.settings_changed = true;
        self.snapshots.fit_note = false;
        let now = Instant::now();
        self.snapshots.fit = Some(QualityFit {
            step: plan.step,
            checked: now,
            changed: now,
            climbing: plan.reduced(),
            held_start: start.is_some(),
            order: self.settings.snapshot.blend_order,
        });
        log::info!(
            "photo quality: another order of the transparent surfaces, step {} of {} (draw distance {} m, MSAA {}x)",
            plan.step,
            plan.steps - 1,
            self.settings.draw_distance,
            self.msaa_samples(renderer),
        );
        self.photo_quality_log(renderer, &plan);
    }

    /// The step of the photo quality for the video memory of the moment.
    fn photo_quality_plan(
        &mut self,
        renderer: &Renderer,
        user: crate::graphics_presets::Values,
        current: Option<usize>,
        may_raise: bool,
    ) -> snapshot::quality::Plan {
        let (memory, screen) = (self.photo_memory(renderer), self.photo_quality_screen(renderer));
        snapshot::quality::plan(memory, user, screen, current, may_raise)
    }

    /// The window the photo quality is planned for.
    fn photo_quality_screen(&self, renderer: &Renderer) -> snapshot::quality::Screen {
        let (w, h) = renderer.size();
        let samples = self.msaa_samples(renderer);
        snapshot::quality::Screen {
            pixels: u64::from(w) * u64::from(h),
            max_samples: renderer.msaa_supported().iter().copied().filter(|&n| n <= 8).max().unwrap_or(1),
            // (the renderer's measure, else the photo plan's fallback)
            target_bytes: snapshot::pass_bytes_per_pixel(self.snapshots.target_bytes, samples) - snapshot::PASS_OUTPUT_BYTES,
            wide_normals: self.settings.normals_high(),
        }
    }

    /// The video memory as the photo quality reads it: the driver's
    /// figures (what it counts or the live resources, the larger) and the
    /// textures' pressure; in demo with `quality-tight`, a budget of its own.
    fn photo_memory(&mut self, renderer: &Renderer) -> Option<snapshot::quality::Memory> {
        let video = renderer.video_memory.read(&renderer.device)?;
        let mut memory = snapshot::quality::Memory {
            budget: video.budget,
            usage: video.usage.max(video.allocated),
            pressure: self.scene.textures.stats.pressure,
        };
        let frame = self.frame_count;
        if let Some(demo) = self.snapshots.demo.as_mut()
            && let Some(tight) = demo.tight.as_mut()
        {
            let base = *tight.base.get_or_insert(memory.usage);
            let room = if frame >= demo.frame {
                tight.later.unwrap_or(tight.room)
            } else {
                tight.room
            };
            memory.budget = base + (room << 20);
        }
        Some(memory)
    }

    /// The step chosen, with the figures it was chosen on.
    fn photo_quality_log(&mut self, renderer: &Renderer, plan: &snapshot::quality::Plan) {
        let Some(m) = self.photo_memory(renderer) else {
            return;
        };
        let live = renderer.video_memory.read(&renderer.device).map_or(0, |v| v.allocated);
        log::info!(
            "photo quality: step {} of {} for the video memory, about {} MB beyond the user's settings ({} MB taken, {} MB of resources, of a budget of {} MB, {} MB kept free, texture pressure {})",
            plan.step,
            plan.steps - 1,
            plan.extra >> 20,
            m.usage >> 20,
            live >> 20,
            m.budget >> 20,
            snapshot::quality::margin(m) >> 20,
            m.pressure,
        );
    }

    /// AURORA_DEMO_SNAPSHOT=open | full[-<W>x<H> proportions, e.g. full-4x5] |
    /// save[-viewfinder[-<words>]]:<W>x<H>[:png|jpg|bmp][:<folder>] |
    /// inventory… | profile[-fail] |
    /// dof | full-dof | prefs-dof | classic | viewfinder[-<words>]
    /// (AURORA_DEMO_SNAPSHOT_FRAME, 700 by default): the window at frame
    /// 600, the photo saved, sent or posted at that frame.
    fn photo_demo(&mut self, renderer: &Renderer) {
        if !self.demo {
            return;
        }
        if self.snapshots.demo.is_none() {
            let Ok(mode) = std::env::var("AURORA_DEMO_SNAPSHOT") else {
                return;
            };
            let frame = std::env::var("AURORA_DEMO_SNAPSHOT_FRAME")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(700);
            let mut parts = mode.split(':');
            let kind = parts.next().unwrap_or("open");
            // quality-tight[:<MB>[:<MB later>]], 900 MB by default
            let tight = (kind == "quality-tight").then(|| {
                let mut mb = mode.split(':').skip(1).map(|v| v.trim().parse::<u64>().ok());
                DemoTight {
                    room: mb.next().flatten().unwrap_or(900),
                    later: mb.next().flatten(),
                    base: None,
                }
            });
            // save-quality: the same with the photo quality on
            let save = kind.starts_with("save").then(|| {
                let size = parts
                    .next()
                    .and_then(|s| s.split_once('x'))
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .unwrap_or((3840, 2160));
                let format = match parts.next() {
                    Some("jpg" | "jpeg") => snapshot::FileFormat::Jpeg,
                    Some("bmp") => snapshot::FileFormat::Bmp,
                    _ => snapshot::FileFormat::Png,
                };
                // a folder may hold a drive letter: the rest of the value
                let rest: Vec<&str> = parts.collect();
                let folder = (!rest.is_empty()).then(|| PathBuf::from(rest.join(":")));
                (size, format, folder)
            });
            // full-4x5: the full-frame view with those proportions
            let aspect = kind.strip_prefix("full-").and_then(|a| {
                snapshot::Aspect::ALL
                    .into_iter()
                    .find(|x| x.short().is_some_and(|s| s.replace(':', "x") == a))
            });
            // inventory[:<side>|window], inventory-ask (the price left on
            // screen), inventory-poor (a balance below it)
            let inventory = kind.starts_with("inventory").then(|| {
                let side = std::env::var("AURORA_DEMO_SNAPSHOT").ok().and_then(|m| {
                    let v = m.split(':').nth(1)?.to_owned();
                    inventory::TextureSize::ALL
                        .into_iter()
                        .find(|t| t.side().map_or(v == "window", |s| s.to_string() == v))
                });
                DemoInventory {
                    size: side.unwrap_or(inventory::TextureSize::S512),
                    confirm: kind == "inventory",
                    poor: kind == "inventory-poor",
                }
            });
            let words: Vec<&str> = kind.split('-').collect();
            // (windlight: the photo's light lives in the viewfinder's panel)
            let windlight = words[0] == "windlight";
            // (save-viewfinder[-<words>]: saved from the viewfinder)
            let saves = words[0] == "save" && words.get(1) == Some(&"viewfinder");
            let viewfinder = (words[0] == "viewfinder" || saves || windlight).then(|| {
                use crate::snapshot::viewfinder::Display;
                let has = |w: &str| words.contains(&w);
                DemoViewfinder {
                    display: if has("essential") {
                        Display::Essential
                    } else if has("hidden") {
                        Display::Hidden
                    } else {
                        Display::Full
                    },
                    menu: has("menu"),
                    help: has("help"),
                    drawer: has("drawer"),
                    pano: has("pano"),
                    custom: (has("custom") || has("flip")).then(|| has("flip")),
                    tab: if has("camera") {
                        crate::ui::snapshot::Tab::Camera
                    } else if has("lens") {
                        crate::ui::snapshot::Tab::Focus
                    } else {
                        crate::ui::snapshot::Tab::Photo
                    },
                    aperture: has("aperture"),
                    light: has("light") || windlight,
                    focus_mode: if has("mf") {
                        Some(crate::dof::PhotoFocus::Manual)
                    } else if has("afc") {
                        Some(crate::dof::PhotoFocus::Pointer)
                    } else {
                        None
                    },
                    point: has("point"),
                    focus: has("focus"),
                    shoot: has("shoot"),
                    group: has("group"),
                    sharp: has("sharp"),
                    pad: has("pad"),
                    timer: has("timer"),
                    ael: has("ael"),
                    frozen: has("frozen"),
                    controls: if has("hover") {
                        crate::snapshot::viewfinder::OnScreen::Hover
                    } else if has("nocontrols") {
                        crate::snapshot::viewfinder::OnScreen::Hidden
                    } else {
                        crate::snapshot::viewfinder::OnScreen::Always
                    },
                    tilt: if has("tilt90") {
                        90.0
                    } else if has("tilt") {
                        20.0
                    } else {
                        0.0
                    },
                    poser: has("poser"),
                    inventory: has("inventory"),
                    edit: has("edit"),
                    dock_menu: has("dockmenu"),
                    interface: has("interface"),
                    quality_warning: has("qualitywarn"),
                }
            });
            let style = if kind == "classic" {
                Some(crate::settings::PhotoWindowStyle::Legacy)
            } else if viewfinder.is_some() {
                Some(crate::settings::PhotoWindowStyle::Aurora)
            } else {
                // the panel's scenarios keep the panel (open, full…, save…,
                // inventory…, profile…, dof, quality, light, panel)
                Some(crate::settings::PhotoWindowStyle::Panel)
            };
            self.snapshots.demo = Some(DemoPhoto {
                frame,
                every: std::env::var("AURORA_DEMO_SNAPSHOT_EVERY")
                    .ok()
                    .and_then(|v| v.trim().parse().ok())
                    .filter(|every| *every > 0),
                save,
                full_frame: kind.starts_with("full"),
                aspect,
                custom: kind == "full-custom",
                inventory,
                profile: kind.starts_with("profile"),
                postcard: kind.starts_with("postcard"),
                // dof[:<f-number>[:<largest blur>[:<quality>[:<bokeh>]]]]
                dof: (kind.ends_with("dof") && kind != "prefs-dof").then(|| {
                    let mut lens = mode.split(':').skip(1).map(|v| v.trim().parse::<f32>().ok());
                    let bokeh = mode.split(':').nth(4).map_or_else(Default::default, super::dof::parse_bokeh);
                    let mut dof = crate::dof::PhotoDof {
                        enabled: true,
                        f_number: lens.next().flatten().unwrap_or(1.4),
                        focus: crate::dof::PhotoFocus::Manual,
                        distance: 3.3,
                        max_coc: lens.next().flatten(),
                        quality: lens.next().flatten(),
                        bokeh,
                        true_lens: false,
                    };
                    dof.sanitize();
                    dof
                }),
                prefs_dof: kind == "prefs-dof" || words.contains(&"prefsdof"),
                quality: kind.ends_with("quality") || tight.is_some(),
                tight,
                light: kind == "light",
                windlight: kind.starts_with("windlight").then(|| kind == "windlight-keep"),
                style,
                viewfinder,
            });
        }
        if self.frame_count == 600 && self.snapshots.demo.is_some() {
            self.photo_look_demo();
        }
        let Some(demo) = self.snapshots.demo.as_ref() else {
            return;
        };
        if self.frame_count == 600 {
            self.panels.snapshot = true;
            self.panels.chat = false;
            self.panels.people = false;
            self.panels.perf = false;
            self.snapshots.ui.full_frame = demo.full_frame;
            // (the window's size counts for its own proportions only)
            if let Some(a) = demo.aspect {
                self.settings.snapshot.set_aspect(a, (1920, 1080));
            }
            if demo.custom {
                demo_custom_size(&mut self.settings.snapshot);
            }
            if let Some(inv) = &demo.inventory {
                self.snapshots.ui.destination = Destination::Inventory;
                self.settings.snapshot.inventory_size = inv.size;
                if inv.poor {
                    self.world.balance = Some(5);
                }
            }
            if demo.quality {
                self.settings.snapshot.quality = true;
                self.settings.snapshot.quality_warned = true;
            }
            if demo.light {
                let mut light = snapshot::light::PhotoLight {
                    exposure: Some(1.6),
                    clouds_paused: true,
                    attached_lights: false,
                    ..Default::default()
                };
                light.env.set_time(Some(3));
                self.snapshots.ui.light = light;
            }
            if demo.windlight.is_some() {
                let (sky, water) = crate::demo::env::photo_picks();
                let env = &mut self.snapshots.ui.light.env;
                env.pick(crate::world::env_select::SettingsKind::Sky, Some(sky));
                env.pick(crate::world::env_select::SettingsKind::Water, Some(water));
                env.sun = Some(crate::ui::environment::rotation_from(80.0, 12.0));
            }
            if let Some(dof) = &demo.dof {
                self.settings.snapshot.dof = dof.clone();
            }
            self.settings.snapshot.dof.true_lens = super::true_lens::demo().is_some();
            if demo.prefs_dof {
                // a strong lens (its defaults, f/9 at 50 mm, hardly blur
                // the viewfinder's wide view), the window's own at All
                // sharp (the viewfinder's words below decide for it): the
                // view must stay sharp
                self.settings.dof.enabled = true;
                self.settings.dof.f_number = 1.0;
                self.settings.dof.focal_length = 100.0;
                self.settings.snapshot.dof.enabled = false;
            }
            if demo.profile {
                self.snapshots.ui.destination = Destination::Profile;
                self.snapshots.ui.caption = aurora_i18n::tr!("demo-photo-caption").to_owned();
            }
            if demo.postcard {
                self.snapshots.ui.destination = Destination::Email;
                self.snapshots.ui.postcard.to = "friend@example.com".into();
                self.snapshots.ui.postcard.message = aurora_i18n::tr!("demo-photo-caption").to_owned();
            }
            if let Some(v) = &demo.viewfinder {
                let s = &mut self.settings.snapshot;
                s.viewfinder.display = v.display;
                s.dof.enabled = !v.sharp;
                s.dof.f_number = 1.8;
                s.dof.focus = v.focus_mode.unwrap_or(crate::dof::PhotoFocus::Click);
                if v.focus_mode == Some(crate::dof::PhotoFocus::Manual) {
                    s.dof.distance = 3.3;
                }
                if v.point {
                    s.viewfinder.area = crate::snapshot::viewfinder::AfArea::Point;
                }
                s.viewfinder.pad = v.pad;
                s.viewfinder.timer = if v.timer { 2 } else { 0 };
                s.viewfinder.controls = v.controls;
                if let Some(flip) = v.custom {
                    demo_custom_size(s);
                    if flip {
                        s.flip_custom((1920, 1080));
                    }
                }
                if v.tilt != 0.0 {
                    self.camera.roll = v.tilt.to_radians();
                }
                self.snapshots.ui.freeze_world = v.frozen;
                self.snapshots.ui.tab = v.tab;
                self.snapshots.ui.set_pano(v.pano);
                let screen = self.egui_ctx.content_rect();
                let (inventory, edit) = (self.photo_inventory_facts().button(), self.photo_edit_button());
                let room = crate::ui::viewfinder::windows_room(screen, &self.settings.snapshot.viewfinder, inventory, edit);
                let dock_left_top = room.right_top() + egui::Vec2::Y * 260.0;
                let vf = &mut self.snapshots.vf;
                vf.ae_lock = v.ael;
                vf.menu = v.menu;
                vf.help = v.help;
                vf.drawer = v.drawer;
                if v.aperture {
                    vf.dial = crate::ui::viewfinder::Dial::Aperture;
                }
                vf.light = v.light;
                if v.dock_menu {
                    // (where a right click near its top asks it)
                    vf.dock_menu = Some(dock_left_top);
                }
                vf.hinted = v.menu || v.help || v.drawer || vf.looks || v.light;
                if v.poser && self.ik_editor.toggle_poser(&self.egui_ctx) {
                    // the window in its mode (the compact one by default)
                    let window = self.ik_editor.poser_window(&self.settings.poser);
                    crate::ui::widgets::open_floater(&self.egui_ctx, window, &mut self.ik_editor.open);
                }
                if v.inventory {
                    crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.snapshots.inventory_over.over);
                }
                self.settings.snapshot.interface |= v.interface;
                self.snapshots.quality_ask = v.quality_warning.then_some(QualityAsk::First);
            }
        }
        // Edit pressed once the photo mode has begun, then an object clicked
        if self.frame_count == 604 && demo.viewfinder.as_ref().is_some_and(|v| v.edit) {
            self.photo_edit_demo();
        }
        let Some(demo) = self.snapshots.demo.as_ref() else {
            return;
        };
        // (once the settings are laid out)
        if self.frame_count == 640 && (demo.dof.is_some() || demo.viewfinder.as_ref().is_some_and(|v| v.drawer && v.aperture)) {
            self.snapshots.ui.reveal_dof = true;
        }
        if demo.windlight == Some(true) {
            if self.frame_count == 900 {
                log::info!("demo photo: the photo's light kept");
                self.photo_action(Action::KeepLight, renderer);
            }
            if self.frame_count == 960 {
                self.panels.snapshot = false;
            }
            return;
        }
        if demo.profile {
            if self.frame_count == demo.frame {
                self.snapshots.quiet = false;
                self.photo_to_profile(renderer);
            }
            return;
        }
        if demo.postcard {
            if self.frame_count == demo.frame {
                self.snapshots.quiet = false;
                self.photo_to_postcard(renderer);
            }
            return;
        }
        if let Some(inv) = &demo.inventory {
            let (frame, confirm) = (demo.frame, inv.confirm);
            if self.frame_count == frame {
                self.snapshots.quiet = false;
                self.photo_to_inventory(renderer);
            }
            if confirm && self.frame_count == frame + 60 {
                self.photo_action(Action::Confirm(true), renderer);
            }
            return;
        }
        let again = demo
            .every
            .is_some_and(|every| self.frame_count > demo.frame && (self.frame_count - demo.frame).is_multiple_of(every));
        if (self.frame_count == demo.frame || again)
            && let Some((size, format, folder)) = demo.save.clone()
        {
            let s = &mut self.settings.snapshot;
            s.resolution = snapshot::Resolution::Custom;
            s.keep_ratio = false;
            s.custom = [size.0, size.1];
            s.format = format;
            if let Some(folder) = folder {
                s.folder = Some(folder);
            }
            self.snapshots.ui.destination = Destination::Disk;
            self.photo_action(Action::Take, renderer);
        }
    }
}

/// LLAgentUI::buildLocationString(LOCATION_FORMAT_FULL), the place a photo
/// is named after (LLSnapshotLivePreview::saveTexture): under RLVa
/// `@showloc` "(Hidden parcel), (Hidden region) - Maturity", no position
/// (the restriction turns FULL into LOCATION_FORMAT_NO_COORDS,
/// indra/newview/llagentui.cpp).
pub(crate) fn photo_place(w: &crate::world::World) -> String {
    let maturity = w
        .main()
        .and_then(|r| r.info.as_ref())
        .map(|i| crate::ui::bars::maturity_name(i.sim_access))
        .unwrap_or("");
    if w.rlva.has("showloc") {
        let mut s = format!(
            "{}, {}",
            aurora_i18n::tr!("rlva-hidden-parcel"),
            aurora_i18n::tr!("rlva-hidden-region")
        );
        if !maturity.is_empty() {
            s.push_str(" - ");
            s.push_str(maturity);
        }
        return s;
    }
    inventory::location(&w.parcel_name, &w.region_name(), w.agent.position, maturity)
}

/// The Light section's view of the environment beneath the photo's.
pub(super) fn env_view<'a>(
    env_ui: &'a crate::ui::environment::EnvironmentUi,
    eep: &crate::world::eep_env::EnvSelector,
) -> crate::ui::snapshot::EnvView<'a> {
    // (the sky's own sun: the photo's turned one would be its own reset)
    let sun = eep.unturned_sun().unwrap_or(crate::world::eep::SkyFrame::default().sun_rotation);
    crate::ui::snapshot::EnvView {
        catalog: env_ui.catalog(),
        own: eep.local_view(),
        sun: crate::ui::environment::azimuth_elevation(sun),
        locked: eep.rlva_locked,
        loading: eep.photo_loading(),
    }
}

/// What Ctrl+Shift+S does to the photo mode ([`App::photo_window_shortcut`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhotoShortcut {
    /// Open the window, or bring it forward with a fresh preview.
    Show,
    /// Leave the viewfinder.
    Leave,
}

/// The Legacy and Panel windows only open, as the Legacy Viewer's
/// `Floater.Show`. The viewfinder (the Aurora style) is a full-screen mode
/// with a live view and no preview to refresh: the key that entered it
/// leaves it, as M does mouselook.
fn photo_shortcut(open: bool, style: crate::settings::PhotoWindowStyle) -> PhotoShortcut {
    if open && style == crate::settings::PhotoWindowStyle::Aurora {
        PhotoShortcut::Leave
    } else {
        PhotoShortcut::Show
    }
}

/// Whether "Freeze the world" stays on this frame: only while the Photo or
/// Director window is open in-world, and never through a teleport.
/// LLAgent::setTeleportState (indra/newview/llagent.cpp, originally LGPL
/// 2.1) hides the snapshot floater when a teleport starts or moves on while
/// FreezeTime is on, and hiding it sets FreezeTime off
/// (LLFloaterSnapshotBase::onClose, indra/newview/llfloatersnapshot.cpp,
/// originally LGPL 2.1): Firestorm never arrives frozen. Here the switch
/// alone goes off and the windows stay open; our frozen avatar would
/// otherwise stay held where it left.
fn freeze_world_kept(window_open: bool, in_world: bool, teleport: bool) -> bool {
    window_open && in_world && !teleport
}

/// `open` rose since the last frame; `was` follows it.
fn just_opened(was: &mut bool, open: bool) -> bool {
    let opened = open && !*was;
    *was = open;
    opened
}

/// The floater of a photo window style: the Legacy one has its own.
fn photo_window_id(style: crate::settings::PhotoWindowStyle) -> &'static str {
    if style == crate::settings::PhotoWindowStyle::Legacy {
        crate::ui::snapshot::CLASSIC_WINDOW
    } else {
        crate::ui::snapshot::WINDOW
    }
}

/// A picture shared with another reader (the photo window's panorama),
/// handed to the texture encoder without a copy.
struct SharedRgba(std::sync::Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedRgba {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Brings this process's open file dialog with that title to the front
/// (`photo_dialog_busy`): the common item dialog rfd opens is a top-level
/// "#32770" window with no owner. True when Windows brought it there.
#[cfg(windows)]
fn raise_dialog(title: &str) -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    let class: Vec<u16> = "#32770".encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    // SAFETY: reads the id of the calling process.
    let me = unsafe { GetCurrentProcessId() };
    let mut after = std::ptr::null_mut();
    loop {
        // SAFETY: a search of the top-level windows with two NUL-terminated
        // UTF-16 strings that outlive the call.
        let hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), after, class.as_ptr(), title.as_ptr()) };
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0;
        // SAFETY: a read-only query on a window handle just returned, with a
        // valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == me {
            // SAFETY: window manager calls on this process's own dialog; the
            // viewer is in front (the click that asked for it), so Windows
            // lets it hand the foreground over.
            return unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd) != 0
            };
        }
        after = hwnd;
    }
}

/// Elsewhere the dialog is left where it is: the window that asked says
/// it is open.
#[cfg(not(windows))]
fn raise_dialog(_title: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PhotoWindowStyle;

    /// A photo sent as the session ends has no answer: the next session's
    /// photos do not wait for it.
    #[test]
    fn an_upload_ends_with_its_session() {
        let mut s = Snapshots {
            upload: Some(Upload::Sent(Uuid::from_u128(1))),
            confirm: Some(10),
            short: Some(10),
            detail_wait: Some(Instant::now()),
            ..Default::default()
        };
        s.say("Saved to the inventory".to_owned(), false);
        s.message_item = Some(Uuid::from_u128(2));
        s.end_upload();
        assert!(s.upload.is_none() && s.confirm.is_none() && s.short.is_none() && s.detail_wait.is_none());
        assert!(s.message.is_none() && s.message_item.is_none(), "that item is the account's");
        // a photo to the disk says where it is to anyone
        s.say("Saved".to_owned(), false);
        s.end_upload();
        assert!(s.message.is_some());
        // also under a refusal, where a result of the account goes
        s.say_refusal("A file window is already open".to_owned());
        s.end_upload();
        s.unrefuse("A file window is already open", None);
        assert_eq!(s.message, Some(("Saved".to_owned(), false)));
        s.say("Saved to the inventory".to_owned(), false);
        s.message_item = Some(Uuid::from_u128(2));
        s.say_refusal("A file window is already open".to_owned());
        s.end_upload();
        s.unrefuse("A file window is already open", None);
        assert!(s.message.is_none());
    }

    #[test]
    fn a_photo_is_told_with_what_draws_it_not_the_view() {
        use aurora_render::DlssDrawing::{Dlaa, Dlss, MetalFx, Rr};
        assert_eq!(photo_upscaler(None, false), None);
        assert_eq!(photo_upscaler(Some(Dlss), false), Some(Dlaa));
        assert_eq!(photo_upscaler(Some(Rr), false), Some(Rr));
        assert_eq!(photo_upscaler(Some(Rr), true), Some(Dlaa));
        assert_eq!(photo_upscaler(None, true), Some(Dlaa), "after the frame it was refused in");
        assert_eq!(photo_upscaler(Some(MetalFx), false), None);
    }

    #[test]
    fn the_photo_mode_closes_once_its_photo_is_complete() {
        use ModeState::{Closed, Leaving, Open};
        // no photo: as asked, at once
        assert_eq!(Closed.follow(true, false), Open);
        assert_eq!(Open.follow(false, false), Closed);
        // one drawn with nobody leaving
        assert_eq!(Open.follow(true, true), Open);
        // closed in the middle of one, asked again or not: open until it is
        // drawn, then closed for good
        assert_eq!(Open.follow(false, true), Leaving);
        assert_eq!(Leaving.follow(true, true), Leaving);
        assert_eq!(Leaving.follow(false, true), Leaving);
        assert_eq!(Leaving.follow(true, false), Closed);
        // another window closed it while that one held it (the auto portrait):
        // the photo does not bring it back
        assert_eq!(Open.follow(false, false).follow(false, true), Closed);
        // opened again on purpose while it waited: it stays
        let mut photo = Snapshots {
            mode: Leaving,
            ..Default::default()
        };
        photo.mode_stays();
        assert_eq!(photo.mode.follow(true, false), Open);
    }

    /// The price of an upload asked after the photo quality's loading: the
    /// photo is still to come, with what the mode sets.
    #[test]
    fn the_photo_mode_waits_for_an_answer_only_when_it_is_leaving() {
        let mut photo = Snapshots {
            confirm: Some(10),
            mode: ModeState::Open,
            ..Default::default()
        };
        assert!(!photo.needs_mode(), "closed on the question: as it always did");
        photo.mode = ModeState::Leaving;
        assert!(photo.needs_mode());
        photo.confirm = None;
        assert!(!photo.needs_mode(), "answered no");
    }

    /// The parts of a photo must match: the window closed, or opened, while
    /// it is drawn changes the order of the next photo only.
    #[test]
    fn a_photo_keeps_the_order_it_began_in() {
        // no photo under way: the window's
        assert!(order_open(None, true) && !order_open(None, false));
        assert!(order_open(Some(true), false), "closed under it");
        assert!(!order_open(Some(false), true), "opened under it");
        // nor does Photo quality come on under it, with its MSAA
        assert!(quality_waits(Some(&Purpose::Save(None))));
        // (a preview is drawn again)
        assert!(!quality_waits(Some(&Purpose::Preview)) && !quality_waits(None));
    }

    /// After two GPU losses within minutes, one more closes the viewer:
    /// Photo quality asks before it raises the graphics again, as a higher
    /// level does, once for each such risk and before its first warning.
    #[test]
    fn photo_quality_asks_while_one_more_gpu_loss_closes_the_viewer() {
        let (mut photo, t) = (Snapshots::default(), Instant::now());
        let (risk, later) = (Some(t + Duration::from_secs(300)), Some(t + Duration::from_secs(400)));
        let on = |warned| snapshot::Settings {
            quality: true,
            quality_warned: warned,
            ..Default::default()
        };
        let mut s = on(true);
        photo.quality_held_off(&mut s, None, t);
        assert!(s.quality && photo.quality_ask.is_none(), "no risk");
        photo.quality_held_off(&mut s, risk, t);
        assert!(!s.quality, "raised without a word");
        assert_eq!(photo.quality_ask, risk.map(QualityAsk::Resets));
        photo.quality_accepted(&mut s, risk, t);
        assert!(s.quality && photo.quality_ask.is_none(), "answered");
        photo.quality_held_off(&mut s, later, t);
        assert!(!s.quality, "another recovery since the answer");
        let mut s = on(true);
        photo.quality_held_off(&mut s, later, t + Duration::from_secs(401));
        assert!(s.quality && photo.quality_ask.is_none(), "the risk is over");
        // the first time, its own warning comes after
        let mut s = on(false);
        photo.quality_held_off(&mut s, later, t);
        photo.quality_accepted(&mut s, later, t);
        assert!(!s.quality && !s.quality_warned);
        assert_eq!(photo.quality_ask, Some(QualityAsk::First));
        photo.quality_accepted(&mut s, later, t);
        assert!(s.quality && s.quality_warned && photo.quality_ask.is_none());
    }

    /// An outfit's picture that failed keeps its reason through a portrait's
    /// shutter and a portrait that fails after it; previews keep none.
    #[test]
    fn the_same_message_said_again_is_a_new_one() {
        // (a long error scrolls from its top each time it is said)
        let mut s = Snapshots::default();
        s.say("no LUT".to_owned(), true);
        let first = s.message_seq;
        s.say("no LUT".to_owned(), true);
        assert_ne!(s.message_seq, first);
        assert_eq!(s.message, Some(("no LUT".to_owned(), true)));
    }

    /// A real new photo drops the previous outcome's line, so a stale failure
    /// is not shown as if it were the new photo's (#6530). A quiet preview or
    /// a request rejected by a 360° capture leaves the current line alone.
    #[test]
    fn only_a_real_new_photo_drops_the_previous_outcome() {
        let mut s = Snapshots::default();
        s.say("Could not draw the photo.".to_owned(), true);
        assert!(s.message.is_some());
        s.clear_message_for_photo(&Purpose::Preview, false, 1.0);
        assert!(s.message.is_some(), "an automatic preview must not erase a failure");
        s.clear_message_for_photo(&Purpose::Save(None), true, 1.0);
        assert!(s.message.is_some(), "a rejected 360° request is not a new photo");
        s.clear_message_for_photo(&Purpose::Save(None), false, 1.0);
        assert_eq!(s.message, None);

        // the viewfinder's copy of the same outcome goes with it
        let mut s = Snapshots::default();
        s.say("Could not draw the photo.".to_owned(), true);
        s.vf.say("Could not draw the photo.".to_owned(), true, 0.0);
        s.clear_message_for_photo(&Purpose::Save(None), false, 1.0);
        assert_eq!(s.message, None);
        assert_eq!(s.vf.message, None, "the mirrored viewfinder line is dropped too");
        s.vf.busy("Saving", 1.0);
        assert!(s.vf.message.is_some(), "the photo's progress shows at once");
        // a different viewfinder line is left alone
        let mut s = Snapshots::default();
        s.say("Could not draw the photo.".to_owned(), true);
        s.vf.say("Shutter set.".to_owned(), false, 0.0);
        s.clear_message_for_photo(&Purpose::Save(None), false, 1.0);
        assert_eq!(s.message, None);
        assert!(s.vf.message.is_some(), "an unrelated viewfinder line stays");
        // a refusal goes too, and an import's outcome after it is the line
        // at once, not left waiting under a refusal no longer said
        let mut s = Snapshots::default();
        s.say_refusal("A file window is already open".to_owned());
        s.clear_message_for_photo(&Purpose::Save(None), false, 1.0);
        s.say_outcome("LUT imported".to_owned(), false);
        assert_eq!(s.message, Some(("LUT imported".to_owned(), false)));
    }

    #[test]
    fn failure_reasons_stay_with_their_request() {
        let outfit = Purpose::Outfit(Uuid::from_u128(1));
        let portrait = Purpose::Portrait { preview: false };
        let mut s = Snapshots::default();
        s.draw_failures.set(outfit.clone(), DrawFailure::Memory);
        s.forget_portrait_failure();
        assert_eq!(s.draw_failures.of(&outfit), Some(DrawFailure::Memory));
        s.draw_failures.set(portrait.clone(), DrawFailure::Lost);
        assert_eq!(s.draw_failures.of(&outfit), Some(DrawFailure::Memory));
        assert_eq!(s.failure_message(&outfit), DrawFailure::Memory.message());
        assert_eq!(s.late_shot_message(), DrawFailure::Lost.message());
        s.forget_portrait_failure();
        assert_eq!(s.late_shot_message(), DrawFailure::Late.message());
        assert_eq!(
            s.failure_message(&Purpose::Outfit(Uuid::from_u128(2))),
            DrawFailure::NoPicture.message()
        );
        s.draw_failures.set(Purpose::Preview, DrawFailure::Busy);
        assert_eq!(s.draw_failures.of(&Purpose::Preview), None);
        for i in 0..Failures::KEPT as u128 {
            s.draw_failures.set(Purpose::Outfit(Uuid::from_u128(10 + i)), DrawFailure::Late);
        }
        assert_eq!(s.draw_failures.of(&outfit), None, "only the last few are kept");
        s.draw_failures.set(portrait.clone(), DrawFailure::Memory);
        for i in 0..=Failures::KEPT as u128 {
            s.draw_failures.set(Purpose::Outfit(Uuid::from_u128(20 + i)), DrawFailure::Late);
        }
        assert_eq!(
            s.late_shot_message(),
            DrawFailure::Memory.message(),
            "the portrait's waits for its batch"
        );
        assert_eq!(s.draw_failures.of(&Purpose::Outfit(Uuid::from_u128(20))), None);
        assert_eq!(
            s.draw_failures.of(&Purpose::Outfit(Uuid::from_u128(20 + Failures::KEPT as u128))),
            Some(DrawFailure::Late)
        );
    }

    /// One file dialog at a time (#5871): whichever is open counts, the
    /// photo window's own first, then the 360° Save as, then the LUT import.
    #[test]
    fn one_file_dialog_at_a_time() {
        assert_eq!(open_dialog(None, None, None), None);
        assert_eq!(open_dialog(Some("save"), None, None), Some("save"));
        assert_eq!(open_dialog(None, Some("360"), None), Some("360"));
        assert_eq!(open_dialog(None, None, Some("lut")), Some("lut"));
        assert_eq!(open_dialog(Some("folder"), Some("360"), Some("lut")), Some("folder"));
        assert_eq!(open_dialog(None, Some("360"), Some("lut")), Some("360"));
    }

    /// A refusal said after an upload offers no Show in inventory of that
    /// upload, and gives the result back with its action once it ends; a
    /// line said since stays.
    #[test]
    fn a_refusal_goes_with_its_dialog_but_a_later_line_stays() {
        let refusal = "A file window is already open".to_owned();
        let posted = Some(("Posted to the profile feed".to_owned(), false));
        let notice = |s: &Snapshots| message_is_notice(s.message.as_ref(), s.notice.as_ref());
        // nothing said before: the line is empty again
        let mut s = Snapshots::default();
        s.say_refusal(refusal.clone());
        s.unrefuse(&refusal, None);
        assert_eq!(s.message, None);
        // a post's result, covered twice (two clicks, then the tables read)
        s.say("Posted to the profile feed".to_owned(), false);
        s.message_profile = true;
        s.say_refusal(refusal.clone());
        s.say_refusal(refusal.clone());
        s.say_refusal("Still reading".to_owned());
        assert!(notice(&s), "no View under a refusal");
        assert!(s.refusal_said());
        s.unrefuse(&refusal, None);
        assert!(notice(&s), "the line says the other refusal");
        s.unrefuse("Still reading", None);
        assert_eq!(s.message, posted, "the result is back");
        assert!(!s.refusal_said(), "and is no refusal");
        assert!(s.message_profile && !notice(&s), "with its View");
        // an import's notice covered stays a notice: no View under it
        s.notice = Some("LUT imported".to_owned());
        s.say("LUT imported".to_owned(), false);
        s.say_refusal(refusal.clone());
        s.unrefuse(&refusal, None);
        assert_eq!(s.message, Some(("LUT imported".to_owned(), false)));
        assert!(notice(&s));
        // a line said since stays, and what was covered is forgotten
        s.say_refusal(refusal.clone());
        s.say("Photo saved".to_owned(), false);
        s.unrefuse(&refusal, None);
        assert_eq!(s.message, Some(("Photo saved".to_owned(), false)));
        assert!(s.covered.is_none());
        // an import's outcome waits under a refusal still said, in place of
        // what it covered; with none said it is the line at once
        s.say_refusal(refusal.clone());
        s.say_outcome("LUT imported".to_owned(), false);
        assert_eq!(s.message, Some((refusal.clone(), false)), "the refusal is still said");
        s.unrefuse(&refusal, None);
        assert_eq!(s.message, Some(("LUT imported".to_owned(), false)));
        assert!(notice(&s), "no View under an import");
        s.say_outcome("LUT not imported".to_owned(), true);
        assert_eq!(s.message, Some(("LUT not imported".to_owned(), true)));
        assert!(notice(&s), "said under a photo's progress too");
        // the one said last ending first: the other still holds, and what
        // they covered comes back after it
        s.say_refusal("Still reading".to_owned());
        s.say_refusal(refusal.clone());
        s.unrefuse(&refusal, Some("Still reading"));
        assert_eq!(s.message, Some(("Still reading".to_owned(), false)));
        assert!(notice(&s));
        s.unrefuse("Still reading", None);
        assert_eq!(s.message, Some(("LUT not imported".to_owned(), true)));
        // a new photo's empty line forgets it too
        s.say_refusal(refusal.clone());
        s.empty_line();
        s.say_refusal(refusal.clone());
        s.unrefuse(&refusal, None);
        assert_eq!(s.message, None);
    }

    /// The LUT picker closed, its tables still being read: the refusal
    /// naming the picker goes, even with a Save as opened since, and "still
    /// being read" waits for the reading.
    #[test]
    fn a_dialog_refusal_ends_with_the_dialog_and_a_reading_one_with_the_reading() {
        let dialog = (Asker::Director, "Import LUTs is open".to_owned(), Until::Closed("Import LUTs"));
        let reading = (Asker::World, "Still reading".to_owned(), Until::Read);
        let both = || vec![dialog.clone(), reading.clone()];
        for open in [None, Some("Save as")] {
            let (ended, kept) = refusals_ending(both(), open, false);
            assert_eq!(ended, vec![dialog.clone()], "{open:?}");
            assert_eq!(kept, vec![reading.clone()], "{open:?}");
        }
        assert_eq!(refusals_ending(both(), Some("Import LUTs"), false), (Vec::new(), both()));
        assert_eq!(refusals_ending(both(), None, true), (both(), Vec::new()));
    }

    /// The dialog closed while the tables are still read: the window told of
    /// both hears of the reading again, another window's refusal is not its.
    #[test]
    fn a_refusal_that_still_holds_follows_the_one_that_ended() {
        let dialog = (Asker::Director, "Import LUTs is open".to_owned(), Until::Closed("Import LUTs"));
        let reading = (Asker::Director, "Still reading".to_owned(), Until::Read);
        let (ended, kept) = refusals_ending(vec![reading, dialog.clone()], None, false);
        assert_eq!(ended, vec![dialog]);
        assert_eq!(refusal_left(&kept, Asker::Director), Some("Still reading"));
        assert_eq!(refusal_left(&kept, Asker::Photo), None);
    }

    /// The tables read while a Save as asked since is open: "still being
    /// read" goes with the reading, the Save as's own refusal waits for it.
    #[test]
    fn a_reading_refusal_ends_with_the_reading_while_another_dialog_is_open() {
        let save_as = (Asker::Photo, "Save as is open".to_owned(), Until::Closed("Save as"));
        let reading = (Asker::Director, "Still reading".to_owned(), Until::Read);
        let (ended, kept) = refusals_ending(vec![save_as.clone(), reading.clone()], Some("Save as"), true);
        assert_eq!(ended, vec![reading]);
        assert_eq!(kept, vec![save_as]);
    }

    #[test]
    fn a_notice_offers_no_earlier_result_action() {
        let refused = ("A file dialog is already open".to_owned(), false);
        let uploaded = ("Saved to the inventory".to_owned(), false);
        let notice = Some(refused.0.clone());
        assert!(message_is_notice(Some(&refused), notice.as_ref()));
        assert!(!message_is_notice(Some(&uploaded), notice.as_ref()));
        assert!(!message_is_notice(Some(&uploaded), None));
        assert!(!message_is_notice(None, notice.as_ref()));
    }

    /// A LUT import refused because another dialog is open names that
    /// dialog and records nothing: the World filters window refused while
    /// the photo window's Save as is open does not send the photo window's
    /// next import into the world's stack; an import let through takes the
    /// window that asked.
    #[test]
    fn refused_lut_import_keeps_where_the_open_one_goes() {
        let mut s = Snapshots::default();
        assert_eq!(s.lut_import_ask(Asker::World, Some("Save the photo")), Err(Some("Save the photo")));
        assert_eq!(s.lut_import_for, Asker::Photo);
        assert_eq!(s.lut_import_ask(Asker::Photo, None), Ok(()));
        assert_eq!(s.lut_import_for, Asker::Photo);

        // the Director's import is open: the World filters' is refused
        assert_eq!(s.lut_import_ask(Asker::Director, None), Ok(()));
        assert_eq!(s.lut_import_ask(Asker::World, Some("Import LUTs")), Err(Some("Import LUTs")));
        assert_eq!(s.lut_import_for, Asker::Director);
        // its picker closed, its tables still being read: refused too, and
        // the Director's tables still go to the Director
        let (_tx, rx) = crossbeam_channel::bounded(1);
        s.lut_import = Some(rx);
        assert_eq!(s.lut_import_ask(Asker::World, None), Err(None));
        assert_eq!(s.lut_import_for, Asker::Director);
        // (and are read to the end with every window that shows them closed)
        assert!(s.luts_followed(false));
        s.lut_import = None;
        assert!(!s.luts_followed(false) && s.luts_followed(true));

        assert_eq!(s.lut_import_ask(Asker::World, None), Ok(()));
        assert_eq!(s.lut_import_for, Asker::World);
    }

    /// Ctrl+Shift+S opens the windowed photo styles and keeps them open
    /// (#4625); only the viewfinder is left by it.
    #[test]
    fn photo_shortcut_opens_and_never_closes_a_photo_window() {
        for style in [PhotoWindowStyle::Legacy, PhotoWindowStyle::Panel, PhotoWindowStyle::Aurora] {
            assert_eq!(photo_shortcut(false, style), PhotoShortcut::Show, "{style:?} closed");
        }
        assert_eq!(photo_shortcut(true, PhotoWindowStyle::Legacy), PhotoShortcut::Show);
        assert_eq!(photo_shortcut(true, PhotoWindowStyle::Panel), PhotoShortcut::Show);
        assert_eq!(photo_shortcut(true, PhotoWindowStyle::Aurora), PhotoShortcut::Leave);
    }

    /// "Freeze the world" holds only while the Photo or Director window is
    /// open in-world, and a teleport switches it off (LLAgent::
    /// setTeleportState hides the snapshot floater while FreezeTime is on).
    #[test]
    fn a_teleport_switches_the_frozen_world_off() {
        assert!(freeze_world_kept(true, true, false));
        assert!(!freeze_world_kept(true, true, true), "teleport");
        assert!(!freeze_world_kept(false, true, false), "windows closed");
        assert!(!freeze_world_kept(true, false, false), "not in-world");
    }

    /// Only the frame the window opens asks a preview (#4625: the toolbar's
    /// opening refreshes it too).
    #[test]
    fn photo_window_opening_is_seen_once() {
        let mut was = false;
        assert!(!just_opened(&mut was, false));
        assert!(just_opened(&mut was, true));
        assert!(!just_opened(&mut was, true), "still open");
        assert!(!just_opened(&mut was, false));
        assert!(just_opened(&mut was, true), "opened again");
    }

    /// The Legacy style's window is its own floater: the toolbar and the
    /// shortcut expand that one when it is minimized.
    #[test]
    fn photo_window_id_follows_the_style() {
        assert_eq!(photo_window_id(PhotoWindowStyle::Legacy), crate::ui::snapshot::CLASSIC_WINDOW);
        assert_eq!(photo_window_id(PhotoWindowStyle::Panel), crate::ui::snapshot::WINDOW);
        assert_eq!(photo_window_id(PhotoWindowStyle::Aurora), crate::ui::snapshot::WINDOW);
    }

    /// The photo quality never climbs on the figures of small 3D targets (a
    /// paused drawing, a rebuild refused), nor on the first ones after
    /// them: a step up waits FIT_RAISE_AFTER after they were last small,
    /// climbing or not; the step timer still applies.
    #[test]
    fn photo_quality_never_raises_on_small_targets() {
        let s = Duration::from_secs;
        assert!(quality_may_raise(FIT_SETTLE, None, FIT_SETTLE), "never small: climbs on its timer");
        assert!(!quality_may_raise(s(30), Some(Duration::ZERO), FIT_SETTLE), "small now");
        assert!(!quality_may_raise(s(30), Some(Duration::from_millis(300)), FIT_SETTLE), "just back");
        assert!(!quality_may_raise(s(30), Some(s(3)), FIT_SETTLE), "climbing: still the longer wait");
        assert!(quality_may_raise(s(30), Some(FIT_RAISE_AFTER), FIT_SETTLE), "settled after them");
        assert!(!quality_may_raise(s(1), None, FIT_SETTLE), "too soon after a step");
    }

    /// Turned on while the 3D targets are small, or within FIT_RAISE_AFTER
    /// of them, the photo quality starts from the user's own settings
    /// whatever room the figures show; otherwise from what they allow.
    #[test]
    fn photo_quality_turned_on_on_small_targets_starts_from_the_users_settings() {
        assert_eq!(quality_start(None), None, "never small: from the figures");
        assert_eq!(quality_start(Some(Duration::ZERO)), Some(usize::MAX), "small now");
        assert_eq!(
            quality_start(Some(Duration::from_millis(300))),
            Some(usize::MAX),
            "the first frames after a pause"
        );
        assert_eq!(quality_start(Some(FIT_RAISE_AFTER)), None, "back long enough");
        let room = snapshot::quality::Memory {
            budget: 32 << 30,
            usage: 1 << 30,
            pressure: 0,
        };
        let costs = [3 << 30, 2 << 30, 1 << 30, 0];
        let made = |_: usize, _: usize| 0;
        let step = |since| snapshot::quality::choose(Some(room), &costs, made, quality_start(since), false);
        assert_eq!(step(None), 0, "full size: the whole boost");
        assert_eq!(step(Some(Duration::ZERO)), 3, "small: the user's own");
    }

    /// Readings of the photo quality as `photo_quality_fit` makes them, on
    /// fixed figures: the user's own settings take `base`, the step held its
    /// cost on top; each entry of `allowed` is a reading, allowed to raise
    /// or not. Gives the step each reading started from and what it left.
    fn fit_readings(base: u64, costs: &[u64], held_start: bool, allowed: &[bool]) -> Vec<(Option<usize>, FitReading)> {
        let last = costs.len() - 1;
        let mut r = FitReading {
            step: last,
            climbing: true,
            held_start,
            climbed: false,
        };
        let mut out = Vec::new();
        for &may_raise in allowed {
            let memory = snapshot::quality::Memory {
                budget: 32 << 30,
                usage: base + costs[r.step],
                pressure: 0,
            };
            let from = quality_fit_from(r.step, r.held_start, may_raise);
            let planned = snapshot::quality::choose(Some(memory), costs, |_, _| 0, from, may_raise);
            r = quality_fit_reading(r.step, planned, r.climbing, r.held_start, from.is_none(), may_raise);
            out.push((from, r));
        }
        out
    }

    /// Came on held back, the first reading allowed to raise plans afresh
    /// (the whole boost at once where there is room), once; a fresh plan
    /// that finds no room at a turn-on's doubled cost does not end the
    /// climb, the next reading tries the one step; a change of step ends
    /// the fresh plan; a normal climb ends where no step up fits.
    #[test]
    fn photo_quality_held_back_plans_afresh_once_allowed_to_raise() {
        const GB: u64 = 1 << 30;
        let costs = [3 * GB, 2 * GB, GB, 0];
        // room for everything
        let r = fit_readings(GB, &costs, true, &[false, false, true, true]);
        assert_eq!((r[0].0, r[1].0), (Some(3), Some(3)), "held: from the step held");
        assert!(r[1].1.held_start && r[1].1.climbing, "held: still to plan afresh");
        assert_eq!(r[2].0, None, "allowed: planned afresh");
        assert_eq!(r[2].1.step, 0, "the whole boost at once");
        assert!(!r[2].1.held_start && !r[2].1.climbing);
        assert_eq!(r[3].0, Some(0), "afresh only once");
        // a normal climb on the same figures: one step
        assert_eq!(fit_readings(GB, &costs, false, &[true])[0].1.step, 2);
        // a card with room for the next step at its cost, not at the doubled
        // cost of a turn-on (budget 32 GB: 3.2 GB kept free, 3 GB of room; a
        // step up needs its cost and 1.6 GB more, the step up costs 1 GB)
        let tight = 32 * GB - 16 * GB / 5 - 3 * GB;
        let memory = snapshot::quality::Memory {
            budget: 32 << 30,
            usage: tight,
            pressure: 0,
        };
        assert_eq!(
            snapshot::quality::choose(Some(memory), &costs, |_, _| 0, None, true),
            3,
            "afresh: no room"
        );
        assert_eq!(
            snapshot::quality::choose(Some(memory), &costs, |_, _| 0, Some(3), true),
            2,
            "one step: room"
        );
        let r = fit_readings(tight, &costs, true, &[true, true]);
        assert_eq!((r[0].0, r[0].1.step), (None, 3), "afresh: stays");
        assert!(r[0].1.climbing && !r[0].1.climbed, "the climb goes on");
        assert_eq!((r[1].0, r[1].1.step), (Some(3), 2), "then one step up");
        // 5 GB of room: the fresh plan lands between (step 2: 2 + 1.6 GB, not
        // step 1: 4 + 1.6 GB), the climb goes on one step (1: 2 + 1.6 GB), and
        // ends short of the whole boost (0: 6 + 1.6 GB)
        let r = fit_readings(32 * GB - 16 * GB / 5 - 5 * GB, &costs, true, &[true, true, true]);
        assert_eq!((r[0].0, r[0].1.step), (None, 2), "afresh: a step between");
        assert!(r[0].1.climbing && !r[0].1.held_start, "still climbing, from the step reached");
        assert_eq!((r[1].0, r[1].1.step), (Some(2), 1), "then one step");
        assert_eq!((r[2].0, r[2].1.step), (Some(1), 1));
        assert!(r[2].1.climbed && !r[2].1.climbing, "the climb ends there");
        // a normal climb where no step up fits ends there
        let top = quality_fit_reading(2, 2, true, false, false, true);
        assert!(top.climbed && !top.climbing);
        // a step down before the hold ends: no fresh plan from that step
        let down = quality_fit_reading(0, 2, true, true, false, false);
        assert_eq!((down.step, down.held_start, down.climbing), (2, false, false));
    }
}
