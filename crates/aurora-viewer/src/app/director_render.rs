//! The Director's films in the app, beside `app/director.rs`: the offline
//! render (`director_render.rs`) and its world clock, the live film's frames
//! read back without waiting (aurora-render's film_readback.rs), its sound
//! (`film_sound.rs`), and the fades and title cards drawn into the picture
//! (`director_titles.rs`). Aurora's own: the Legacy Viewer has no camera
//! path tool.

use super::App;
use super::snapshot::PhotoFrame;
use crate::director::{self, Mode};
use crate::director_render::{self, Finishing, PngWriter, RENDER_TAG, RenderJob, Schedule, Step, Stopped, Writer};
use crate::director_titles::{self, Place, Tint};
use crate::film_memory::{self, Fit, Need, Room, Watch};
use crate::film_sound::{self, SoundWriter};
use crate::recorder::{self, Pace, Recording, Sink, Tool};
use crate::snapshot::PausedPart;
use aurora_render::{FilmRequest, LIVE_FILM_FRAMES, OverlayEffect, Renderer, SnapshotSpec};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

/// The title card of a title, as drawn for a picture of one height.
#[derive(Debug, Clone, PartialEq)]
struct CardKey {
    lines: Vec<String>,
    size: u32,
    place: Place,
    height: u32,
}

/// A title's card: drawn on a thread, then a texture of the renderer.
#[derive(Default)]
struct Card {
    key: Option<CardKey>,
    drawing: Option<Receiver<Option<director_titles::Card>>>,
    texture: Option<CardTexture>,
    /// Drawn for a picture of that height, its texture refused (video memory
    /// full): its texels, tried again from that time on.
    unplaced: Option<(director_titles::Card, u32, Instant)>,
}

/// The texture a card shows: while the card is drawn again for another
/// height, still the one drawn for the last.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CardTexture {
    slot: u32,
    size: (u32, u32),
    /// The height of the picture it was drawn for.
    height: u32,
    texels: Texels,
}

/// Whether a card's texels are in its texture: the frame after the one that
/// writes them knows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Texels {
    /// On their way: there for the frame that draws the card first, unless
    /// video memory refuses their staging.
    Sent,
    Written,
    /// Refused: the slot shows the loading placeholder.
    Lost,
}

impl Card {
    /// The texture it shows and the part of a frame of `frame` it covers
    /// (`director_titles::card_rect`): placed by the height that texture was
    /// drawn for, not by the one asked since. Nothing while its texels are
    /// lost.
    fn placed(&self, place: Place, picture: [f32; 4], frame: (f32, f32)) -> Option<(u32, [f32; 2], [f32; 2])> {
        let CardTexture { slot, size, height, .. } = self.texture.filter(|t| t.texels != Texels::Lost)?;
        let (min, max) = director_titles::card_rect(place, size, height, picture, frame);
        Some((slot, min, max))
    }

    /// Nothing more comes of its last drawing: its texels are in its
    /// texture, or it draws nothing.
    fn settled(&self) -> bool {
        self.key.is_some() && self.drawing.is_none() && self.unplaced.is_none() && self.texture.is_none_or(|t| t.texels == Texels::Written)
    }

    /// The renderer's word on its texture: `pending` while its texels may
    /// still be lost (`Renderer::texture_pending`).
    fn answered(&mut self, pending: bool) {
        if let Some(t) = &mut self.texture
            && t.texels == Texels::Sent
            && !pending
        {
            t.texels = Texels::Written;
        }
    }

    /// The renderer could not write the texels of `slot`: not shown until it
    /// is drawn again. `pending`: this card's are still on their way, those
    /// lost were an earlier texture's of the same slot.
    fn not_written(&mut self, slot: u32, pending: bool) {
        if let Some(t) = self.texture.as_mut().filter(|t| t.slot == slot && !pending) {
            t.texels = Texels::Lost;
        }
    }
}

/// How long a card whose texture video memory refused waits before it is
/// tried again (as the textures whose staging it refused, `LostTextures`).
const CARD_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a render's first frame waits for its titles at most: past it the
/// render goes on with the titles it has (a card's texture refused at each
/// `CARD_RETRY`, or a drawing that does not end).
const CARDS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a render's first frame waits for the animations of its track, at
/// the most (a download, the first time).
const ANIMATIONS_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The live film's sound, once its recording ends: what gives it to the
/// picture when the encoder has finished.
struct SoundToMux {
    sound: film_sound::Stopped,
    encoder: &'static str,
    ffmpeg: PathBuf,
    fps: u32,
}

/// The films' state beside `DirectorState`'s.
#[derive(Default)]
pub(super) struct Films {
    /// Render was pressed: it starts with the next frame (the renderer's
    /// size known).
    render_request: bool,
    job: Option<RenderJob>,
    /// The video memory watched during it.
    memory: Option<Watch>,
    /// It waits for the window to be in front: behind past the driver's
    /// memory budget, or in gaming mode, every texture is at its last level.
    behind: crate::snapshot::PausedWait,
    /// The window's size, and whether a render of the size chosen fits in
    /// the video memory, as of the last frame: the renderer is not there
    /// while the interface is drawn.
    window: Option<(u32, u32)>,
    fit: Fit,
    /// The renders started so far: the number of the one under way
    /// (`FrameParams::film_job`).
    jobs: u64,
    /// The render whose files are being finished.
    finishing: Option<Finishing>,
    /// The live film's frames asked of the renderer.
    pub(super) live_asked: LiveAsked,
    next_tag: u64,
    /// The live film's sound being written, its encoder, ffmpeg, rate.
    sound: Option<(SoundWriter, &'static str, PathBuf, u32)>,
    /// The sound of a film whose picture is being finished.
    to_mux: Option<SoundToMux>,
    /// The thread that puts the picture and its sound in one file.
    muxing: Option<Receiver<film_sound::Muxed>>,
    /// The threads deleting the sound of films that could not be written,
    /// once its writer has ended.
    discarding: Vec<std::thread::JoinHandle<()>>,
    cards: Vec<Card>,
    /// A live film has begun and has asked for no frame yet.
    pub(super) live_begins: bool,
    /// The titles' fonts were asked for (`Films::fonts_due`).
    fonts_asked: bool,
}

/// The live film's frames on their way back from the renderer, the oldest
/// first: each frame's tag, and when it was asked.
#[derive(Default)]
pub(super) struct LiveAsked(VecDeque<(u64, Instant)>);

impl LiveAsked {
    /// Another frame can be asked.
    pub(super) fn room(&self) -> bool {
        self.0.len() < LIVE_FILM_FRAMES
    }

    /// When the last of them was asked.
    pub(super) fn last(&self) -> Option<Instant> {
        self.0.back().map(|(_, asked)| *asked)
    }

    fn ask(&mut self, tag: u64, now: Instant) {
        self.0.push_back((tag, now));
    }

    /// The frame of `tag` came back, or could not be drawn: when it was
    /// asked. `None` for one that is no longer waited for (an ended film's).
    fn answered(&mut self, tag: u64) -> Option<Instant> {
        let at = self.0.iter().position(|(asked, _)| *asked == tag)?;
        self.0.remove(at).map(|(_, asked)| asked)
    }

    fn clear(&mut self) {
        self.0.clear();
    }
}

impl Films {
    /// A render is under way and has a frame of its film to draw at `now`.
    pub(super) fn frame_due(&self, now: Instant) -> bool {
        self.job.as_ref().is_some_and(|job| job.frame_due(now))
    }

    /// Whether the titles' fonts are to be loaded now: once, when the
    /// Director first opens. Thousands of system fonts take a second or
    /// more to read, and a render started with the first title would wait
    /// for them.
    fn fonts_due(&mut self, open: bool) -> bool {
        open && !std::mem::replace(&mut self.fonts_asked, true)
    }
}

/// The audio encoder a live film of `options` gets its sound with: `None`
/// for a silent film (the sound off, or none this ffmpeg can write).
pub(super) fn sound_for(options: &recorder::Options, tool: &Tool, engine: bool) -> Option<&'static str> {
    (engine && !options.sound_channels().is_empty())
        .then(|| tool.audio_encoder(options.format))
        .flatten()
}

/// Where a picture of `aspect` (`None`: the whole frame) stands in a frame
/// of `frame`: left, top, width, height, pixels (the format's bars).
fn picture_in(frame: (f32, f32), aspect: Option<f32>) -> [f32; 4] {
    let (fw, fh) = (frame.0.max(1.0), frame.1.max(1.0));
    match aspect.filter(|a| a.is_finite() && *a > 0.0) {
        Some(a) if fw / fh > a => {
            let w = fh * a;
            [(fw - w) * 0.5, 0.0, w, fh]
        }
        Some(a) => {
            let h = fw / a;
            [0.0, (fh - h) * 0.5, fw, h]
        }
        None => [0.0, 0.0, fw, fh],
    }
}

impl Films {
    /// A render is under way.
    pub(super) fn rendering(&self) -> bool {
        self.job.is_some()
    }
}

impl App {
    /// A render is under way.
    pub(super) fn director_rendering(&self) -> bool {
        self.director.films.rendering()
    }

    /// The number of the render under way (`FrameParams::film_job`).
    pub(super) fn director_film_job(&self) -> Option<u64> {
        self.director_rendering().then_some(self.director.films.jobs)
    }

    /// A film's files are being finished (the render's, the sound added).
    pub(super) fn director_films_finishing(&self) -> bool {
        self.director.films.finishing.is_some() || self.director.films.muxing.is_some() || self.director.films.to_mux.is_some()
    }

    /// The sound of a film that could not be written is still being deleted.
    pub(super) fn director_sound_discarding(&self) -> bool {
        self.director.films.discarding.iter().any(|thread| !thread.is_finished())
    }

    /// At the start of a frame, during a render: the world's instant for it
    /// (`snapshot::Hold`), the film's next frame or the window's.
    pub(super) fn director_render_hold(&mut self, now: Instant) -> Option<crate::snapshot::Hold> {
        let hold = self.director.films.job.as_mut().map(|job| {
            job.plan(now);
            job.hold()
        });
        self.world.film_now = hold.map(|hold| hold.at);
        hold
    }

    /// The time this frame steps, during a render: one frame of the film,
    /// none between its frames.
    pub(super) fn director_render_dt(&self) -> Option<f32> {
        self.director.films.job.as_ref().map(RenderJob::dt)
    }

    /// The track's time this frame shows, during a render.
    pub(super) fn director_render_time(&self) -> Option<f32> {
        self.director.films.job.as_ref().map(RenderJob::time)
    }

    /// The render's first frame waits for the animations of its track.
    pub(super) fn director_render_awaits_animations(&self) -> bool {
        self.director.films.job.as_ref().is_some_and(RenderJob::awaits_animations)
    }

    /// They are loaded: it waits no longer.
    pub(super) fn director_render_animations_loaded(&mut self) {
        if let Some(waited) = self.director.films.job.as_mut().and_then(RenderJob::animations_loaded) {
            log::info!(
                "director: the first frame waited {:.1} ms for its animations",
                waited.as_secs_f32() * 1000.0
            );
        }
    }

    /// A network event's instant, on the render's clock: the world shows a
    /// time behind the real one, the event arrived that much earlier for it
    /// (a motion reported starts from there).
    pub(super) fn director_render_stamp(&self, sent: Instant) -> Instant {
        let Some(job) = &self.director.films.job else {
            return sent;
        };
        let lag = Instant::now().saturating_duration_since(job.hold().at);
        sent.checked_sub(lag).unwrap_or(sent)
    }

    /// After the playback's tick: the track's view at the frame rendered.
    /// The render stops with what stops a playback.
    pub(super) fn director_render_scrub(&mut self, open: bool) {
        let Some(job) = &self.director.films.job else {
            return;
        };
        if !open || self.world.teleporting || self.director_restricted() {
            log::info!("director: the render stops (window closed, teleport or RLVa)");
            self.director_render_stop(Some(aurora_i18n::tr!("director-render-interrupted").to_owned()));
            return;
        }
        let time = job.time();
        self.director.d.scrub(time);
    }

    /// Before a frame is laid out, during a render: the film's frame it
    /// carries, drawn offscreen at the film's size and read back later.
    pub(super) fn director_render_photo_frame(&mut self, renderer: &mut Renderer) -> Option<PhotoFrame> {
        let job = self.director.films.job.as_mut()?;
        let Some(Step::Film { n, shutter, .. }) = job.step else {
            return None;
        };
        if renderer.snapshot_request.is_some() || renderer.film_request.is_some() {
            // (a photo asked first: this frame is the window's)
            job.not_asked();
            return None;
        }
        // (before `asked`: the film then stands at this frame)
        let dt = job.dt();
        let tag = job.asked(n);
        let size = job.size;
        let (width, height) = size;
        renderer.film_request = Some(FilmRequest {
            tag,
            size: Some(job.size),
            huds: job.huds,
            first: false,
            shutter,
            dt: Some(dt),
        });
        self.snapshots.capturing = Some(SnapshotSpec {
            width,
            height,
            interface: false,
            huds: job.huds,
            photo: job.size,
            cube: None,
            id: 0,
            preview: false,
            more: false,
        });
        Some(PhotoFrame {
            aspect: width as f32 / height.max(1) as f32,
            tile: glam::Mat4::IDENTITY,
            height,
            scale: crate::snapshot::viewfinder_scale(job.size, renderer.size(), self.settings.render_scale_percent),
            reduced: 1,
            // the Filters tab's looks, on the whole frame
            look: self.director_render_look(size),
            context: aurora_render::PhotoContext::None,
            cube_face: false,
        })
    }

    /// Render pressed: with the next frame.
    pub(super) fn director_render_request(&mut self) {
        self.director.films.render_request = true;
    }

    /// Start the render asked: the track from its start, at the size and
    /// in the format chosen, into a new file (or folder of images) of the
    /// films' folder. Not when the video memory has no room for it: the
    /// message says so, and the size stays the user's.
    fn director_render_start(&mut self, renderer: &Renderer) {
        let window = renderer.size();
        let d = &self.director.d;
        if !d.can_play() || self.director_restricted() || self.director.recording.is_some() || self.director_films_finishing() {
            return;
        }
        let options = self.settings.director_record.clone();
        let fps = options.rate();
        let size = director_render::render_size(options.resolution, window, d.format.aspect(), options.format);
        let schedule = Schedule::new(d.track.duration(), fps);
        let need = self.director_render_need(renderer, size);
        let free = self.director_memory_free(renderer);
        let fits = need.fits(free);
        log::info!(
            "director: a render of {}x{} takes {} MB of video memory, {} free: {}",
            size.0,
            size.1,
            need.bytes() >> 20,
            free.map_or("an unknown amount".to_owned(), |free| format!("{} MB", free >> 20)),
            if fits { "it fits" } else { "not started" }
        );
        if !fits {
            // (the Output section says why, `Films::fit`)
            return;
        }
        let folder = recorder::default_folder();
        if let Err(e) = std::fs::create_dir_all(&folder) {
            self.director.film = Some(Err(format!("{}: {e}", folder.display())));
            return;
        }
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
        let (writer, out) = if options.png {
            let out = director_render::free_folder(&folder, &stamp);
            if let Err(e) = std::fs::create_dir(&out) {
                self.director.film = Some(Err(format!("{}: {e}", out.display())));
                return;
            }
            (
                Writer::Png(PngWriter::start(out.clone(), "Aurora".to_owned(), schedule.count(), size)),
                out,
            )
        } else {
            let super::director::Ffmpeg::Ready(tool) = &self.director.ffmpeg else {
                return;
            };
            let Some(encoder) = tool.encoder(options.format) else {
                self.director.film = Some(Err(aurora_i18n::tr!("director-record-no-encoder").to_owned()));
                return;
            };
            let out = recorder::free_path(&folder, &stamp, options.format);
            let whole = [size.0, size.1, 0, 0];
            let args = recorder::arguments(encoder, options.format, options.quality, size, whole, fps, &out);
            let sink = Sink::Ffmpeg(tool.path.clone(), args);
            (Writer::Film(Recording::start_with(sink, size, Pace::new(fps), out.clone())), out)
        };
        // the HUDs as the playback shows them
        let huds = !(self.director.d.hide_huds && !self.world.rlva_has_locked_hud());
        let base = (Instant::now(), self.start.elapsed().as_secs_f32());
        // the Director's motion blur: a true shutter, its sub-frames over
        // the time it stays open
        let shutter = self
            .director
            .d
            .motion_blur
            .map(|angle| crate::motion_blur::render_shutter(angle, fps));
        log::info!(
            "director: rendering {} frames of {}x{} at {fps} a second to {}{}",
            schedule.count(),
            size.0,
            size.1,
            out.display(),
            match shutter {
                Some((open, count)) => format!(", shutter open {:.1} ms in {count} sub-frames", open * 1000.0),
                None => String::new(),
            }
        );
        self.director.d.stop();
        self.director.d.scrub(0.0);
        self.director.film = None;
        self.director.out_of_memory = false;
        let mut job = RenderJob::new(writer, size, schedule, base, out, huds);
        // the titles are drawn for the window's height so far
        if self.director.d.finish.titles.iter().any(|t| !t.text.trim().is_empty()) {
            job.wait_for_titles(CARDS_WAIT);
        }
        if self.director.d.track.keys().iter().any(|key| key.extra.start.is_some()) {
            job.wait_for_animations(ANIMATIONS_WAIT);
        }
        self.director.films.jobs += 1;
        self.director.films.job = Some(match shutter {
            Some((open, count)) => job.with_shutter(open, count),
            None => job,
        });
        self.director.films.memory = Some(Watch::default());
        self.director.films.behind = Default::default();
    }

    /// The video memory a render of `size` takes beside what the viewer
    /// holds.
    fn director_render_need(&self, renderer: &Renderer, size: (u32, u32)) -> Need {
        let shutter = self.director.d.motion_blur.is_some();
        let lists_fit = renderer.blend_lists_fit(u64::from(size.0) * u64::from(size.1));
        let targets = film_memory::film_targets(self.photo_target_memory(), lists_fit);
        let per_pixel = film_memory::film_pixel(targets, self.photo_pixel_cost(renderer).0);
        Need::new(size, per_pixel, shutter)
    }

    /// The video memory free, as last read: no driver call.
    fn director_memory_free(&self, renderer: &Renderer) -> Option<u64> {
        let budget = renderer.video_memory.free_lasting();
        film_memory::free(self.scene.textures.card_memory(), budget)
    }

    /// Whether a render of `size` fits in the memory `free`, and which of
    /// the sizes offered does.
    fn director_render_fit(&self, renderer: &Renderer, size: (u32, u32), free: Option<u64>) -> Fit {
        let options = &self.settings.director_record;
        let aspect = self.director.d.format.aspect();
        let others = director_render::Resolution::ALL.map(|resolution| {
            let size = director_render::render_size(resolution, renderer.size(), aspect, options.format);
            ((resolution, size), self.director_render_need(renderer, size))
        });
        let need = self.director_render_need(renderer, size);
        Fit::of(free, need, &others)
    }

    /// Each frame of a render: it waits while the video memory is short,
    /// then stops. Behind past the driver's budget it waits without end, as
    /// a photo does (`snapshot::PausedWait`), until the window is in front
    /// and its textures in view have loaded again.
    fn director_render_room(&mut self, renderer: &Renderer) {
        // (what is free now: the lowest budget of the last minute would keep
        // it waiting long after the room is back)
        let free = film_memory::free(self.scene.textures.card_memory(), renderer.video_memory.free_now());
        let textures = &self.scene.textures;
        let paused = textures.drawing_paused() || textures.wants_dropped();
        let (pending, passes) = (textures.pending_in_view(), textures.wants_passes());
        let films = &mut self.director.films;
        let (Some(job), Some(memory)) = (films.job.as_mut(), films.memory.as_mut()) else {
            return;
        };
        let now = Instant::now();
        let behind = films.behind.next(now, paused, pending, passes);
        let room = if behind == PausedPart::Draw {
            memory.update(free, now)
        } else {
            // (the time behind does not count towards the stop)
            *memory = Watch::default();
            Room::Enough
        };
        if behind == PausedPart::StartOver {
            job.draw_again();
        }
        let free_mb = free.unwrap_or(0) >> 20;
        let waits = room != Room::Enough || behind != PausedPart::Draw;
        if waits != job.waits {
            if !waits {
                log::info!("director: {free_mb} MB of video memory free, the render goes on");
            } else if behind != PausedPart::Draw {
                log::warn!("director: the 3D view is paused (behind with the video memory short, or gaming mode), the render waits for it");
            } else {
                log::warn!("director: {free_mb} MB of video memory free, the render waits for room");
            }
            job.waits = waits;
        }
        if room == Room::Stop {
            log::warn!("director: {free_mb} MB of video memory free, the room did not come back");
            self.director_render_stop(Some(aurora_i18n::tr!("director-render-ran-short").to_owned()));
        }
    }

    /// End the render: its writer finishes what it has (the frames written
    /// so far, when it is stopped before its end). `why`: it stopped early.
    fn director_render_stop(&mut self, why: Option<String>) {
        let Some(job) = self.director.films.job.take() else {
            return;
        };
        self.director.films.memory = None;
        let (done, count) = job.progress();
        match &why {
            None => log::info!("director: render of {count} frames drawn, finishing its files"),
            Some(why) => log::info!(
                "director: render stopped at frame {done} of {count} ({why}), in {}",
                job.out.display()
            ),
        }
        self.director.films.finishing = Some(job.finish());
        if let Some(why) = why {
            // (what was written stays; the message says why it is short)
            self.director.film = Some(Err(why));
        }
        self.director.d.stop();
    }

    /// The renderer is replaced (a lost graphics card): the frames asked of
    /// it never come. A render still under way stops, where the loss came
    /// after this frame's own look at it (`director_films_after`); a live
    /// film asks the new renderer.
    pub(super) fn director_films_lost(&mut self) {
        self.director.films.live_asked.clear();
        self.director_render_stop(Some(aurora_i18n::tr!("director-render-draw-failed").to_owned()));
    }

    /// Escape, or Cancel: the render stops; true when there was one.
    pub(super) fn director_render_cancel(&mut self) -> bool {
        if !self.director_rendering() {
            return false;
        }
        self.director_render_stop(Some(aurora_i18n::tr!("director-render-cancelled").to_owned()));
        true
    }

    /// Before the frame is sent: Render pressed starts one. What a render
    /// stopped since had asked, and a busy render thread not taken yet, is
    /// let go: nobody waits for it.
    pub(super) fn director_render_frame(&mut self, renderer: &mut Renderer) {
        if !self.director_rendering() && renderer.film_request.is_some_and(|r| r.tag & RENDER_TAG != 0) {
            renderer.film_request = None;
        }
        if std::mem::take(&mut self.director.films.render_request) && !self.director_rendering() {
            self.director_render_start(renderer);
        }
        self.director.films.window = Some(renderer.size());
        self.director.films.fit = self.director_render_fit_now(renderer);
    }

    /// Whether a render of the size chosen fits, while the Director's
    /// window can say so.
    fn director_render_fit_now(&self, renderer: &Renderer) -> Fit {
        let options = &self.settings.director_record;
        if !self.panels.director || !options.render || self.director_rendering() {
            return Fit::Whole;
        }
        let size = director_render::render_size(options.resolution, renderer.size(), self.director.d.format.aspect(), options.format);
        self.director_render_fit(renderer, size, self.director_memory_free(renderer))
    }

    /// A frame of the live film is due `now`: this frame's 3D view is asked of
    /// the renderer, read back later (`director_films_after`).
    pub(super) fn director_film_ask(&mut self, renderer: &mut Renderer, huds: bool, now: Instant) {
        let films = &mut self.director.films;
        let tag = films.next_tag & !RENDER_TAG;
        films.next_tag = films.next_tag.wrapping_add(1);
        renderer.film_request = Some(FilmRequest {
            tag,
            size: None,
            huds,
            first: std::mem::take(&mut films.live_begins),
            shutter: None,
            dt: None,
        });
        films.live_asked.ask(tag, now);
    }

    /// The live film's sound starts with its picture: the engine's mix of
    /// the channels chosen, written beside the film (`film_sound.rs`).
    pub(super) fn director_sound_begin(&mut self, encoder: &'static str, ffmpeg: PathBuf, out: &std::path::Path, fps: u32) {
        let Some(engine) = &self.audio_engine else {
            return;
        };
        let channels = self.settings.director_record.sound_channels();
        let tap = engine.start_recording(&channels);
        log::info!("director: the film's sound ({channels:?}) written with {encoder}");
        let writer = SoundWriter::start(tap, film_sound::sound_path(out));
        self.director.films.sound = Some((writer, encoder, ffmpeg, fps));
    }

    /// The live film ends: so does its sound, kept until its picture is
    /// finished.
    pub(super) fn director_sound_end(&mut self) {
        let Some((writer, encoder, ffmpeg, fps)) = self.director.films.sound.take() else {
            return;
        };
        if let Some(engine) = &self.audio_engine {
            engine.stop_recording();
        }
        self.director.films.to_mux = Some(SoundToMux {
            sound: writer.stop(),
            encoder,
            ffmpeg,
            fps,
        });
    }

    /// The live film's picture is finished: its sound is added (on a
    /// thread), or it is the film.
    pub(super) fn director_film_done(&mut self, done: Result<(PathBuf, u64), String>) {
        let Some(sound) = self.director.films.to_mux.take() else {
            self.director.film = Some(done.map(|(file, _)| file));
            return;
        };
        match done {
            Ok((out, frames)) => {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let picture = film_sound::picture_path(&out);
                    let muxed = film_sound::mux(&sound.ffmpeg, sound.encoder, sound.sound, &picture, frames, sound.fps, &out);
                    let _ = tx.send(muxed);
                });
                self.director.films.muxing = Some(rx);
            }
            Err(why) => {
                // (the sound of a film that could not be written goes too)
                let discarding = &mut self.director.films.discarding;
                discarding.retain(|thread| !thread.is_finished());
                discarding.push(std::thread::spawn(move || {
                    if let Ok((path, _)) = sound.sound.join() {
                        let _ = std::fs::remove_file(path);
                    }
                }));
                self.director.film = Some(Err(why));
            }
        }
    }

    /// After the frame is sent: the film frames read back go to the live
    /// film or the render, the render goes on or ends, the files being
    /// finished are polled, and the title cards are drawn.
    pub(super) fn director_films_after(&mut self, renderer: &mut Renderer) {
        let films = std::mem::take(&mut renderer.films);
        for film in films {
            if film.tag & RENDER_TAG != 0 {
                let answered = match self.director.films.job.as_mut() {
                    Some(job) => job.answer(film.tag, film.pixels),
                    None => Ok(()),
                };
                if answered.is_err() {
                    log::warn!("director: a frame of the render could not be drawn");
                    self.director_render_stop(Some(aurora_i18n::tr!("director-render-draw-failed").to_owned()));
                }
                continue;
            }
            let Some(asked) = self.director.films.live_asked.answered(film.tag) else {
                continue;
            };
            let Some((width, height, pixels)) = film.pixels else {
                continue;
            };
            let kept = self
                .director
                .recording
                .as_mut()
                .is_none_or(|(recording, _)| recording.frame(asked, (width, height), pixels));
            if !kept {
                log::info!("director: the window changed size, the recording ends");
                self.director_record_stop();
            }
        }
        if self.director.recording.is_none() {
            self.director.films.live_asked.clear();
        }
        if let Some(job) = self.director.films.job.as_mut() {
            let fed = job.feed();
            let complete = job.complete();
            if renderer.failed() || renderer.device_lost() {
                self.director_render_stop(Some(aurora_i18n::tr!("director-render-draw-failed").to_owned()));
            } else if let Err(stopped) = fed {
                let why = match stopped {
                    Stopped::Draw => aurora_i18n::tr!("director-render-draw-failed"),
                    Stopped::Write => aurora_i18n::tr!("director-render-write-failed"),
                };
                self.director_render_stop(Some(why.to_owned()));
            } else if complete {
                self.director_render_stop(None);
            }
        }
        self.director_render_room(renderer);
        self.director_files_poll();
        self.director_cards(renderer);
    }

    /// The files being finished on threads: a render's, and the live film
    /// given its sound.
    pub(super) fn director_files_poll(&mut self) {
        if let Some(done) = self.director.films.finishing.as_mut().and_then(Finishing::done) {
            self.director.films.finishing = None;
            match &done {
                Ok((file, frames)) => log::info!("director: render of {frames} frames written to {}", file.display()),
                Err(why) => log::warn!("director: the render could not be written ({why})"),
            }
            // (a render stopped early keeps the message of why)
            if !matches!(self.director.film, Some(Err(_))) || done.is_err() {
                self.director.film = Some(done.map(|(file, _)| file));
            }
        }
        if let Some(muxing) = &self.director.films.muxing {
            match muxing.try_recv() {
                Ok(muxed) => {
                    match &muxed.sound {
                        Ok(()) => log::info!("director: film with its sound written to {}", muxed.file.display()),
                        Err(why) => log::warn!("director: the film's sound could not be added ({why})"),
                    }
                    self.director.films.muxing = None;
                    self.director.film = Some(Ok(muxed.file));
                }
                Err(TryRecvError::Disconnected) => self.director.films.muxing = None,
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// The height a title card is drawn for: the render's picture, or the
    /// window's.
    fn director_card_height(&self, window: (u32, u32)) -> u32 {
        match &self.director.films.job {
            Some(job) => job.size.1,
            None => picture_in((window.0 as f32, window.1 as f32), self.director.d.format.aspect())[3].round() as u32,
        }
    }

    /// The title cards kept drawn while the Director is open: a card drawn
    /// again (on a thread) when its title or the picture's height changes,
    /// its texture freed when it goes.
    fn director_cards(&mut self, renderer: &mut Renderer) {
        let open = self.panels.director && self.in_world();
        if self.director.films.fonts_due(open) {
            // (a title drawn meanwhile, on its own thread, waits for this one)
            std::thread::spawn(|| {
                let start = Instant::now();
                director_titles::fonts();
                log::info!(
                    "director: the titles' fonts are loaded ({:.0} ms)",
                    start.elapsed().as_secs_f32() * 1000.0
                );
            });
        }
        let wanted = if open { self.director.d.finish.titles.len() } else { 0 };
        let height = self.director_card_height(renderer.size()).max(2);
        let cards = &mut self.director.films.cards;
        while cards.len() > wanted {
            if let Some(texture) = cards.pop().and_then(|card| card.texture) {
                renderer.free_texture(texture.slot);
            }
        }
        cards.resize_with(wanted, Card::default);
        for (card, title) in cards.iter_mut().zip(&self.director.d.finish.titles) {
            let key = CardKey {
                lines: title.lines(),
                size: title.size().to_bits(),
                place: title.place,
                height,
            };
            if card.key.as_ref() != Some(&key) {
                card.key = Some(key);
                let (tx, rx) = std::sync::mpsc::channel();
                let title = title.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(director_titles::rasterize(&title, height));
                });
                // (the old card shows until the new one is drawn)
                card.drawing = Some(rx);
            }
            if let Some(drawing) = &card.drawing {
                let drawn = match drawing.try_recv() {
                    Ok(drawn) => drawn,
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => None,
                };
                card.drawing = None;
                if let Some(texture) = card.texture.take() {
                    renderer.free_texture(texture.slot);
                }
                card.unplaced = drawn.map(|d| (d, height, Instant::now()));
            }
            // its texture refused, the card keeps its texels and is tried
            // again, not drawn again
            let Some(((w, h, rgba), drawn_for, at)) = &card.unplaced else {
                continue;
            };
            let now = Instant::now();
            if now < *at {
                continue;
            }
            let (w, h, drawn_for) = (*w, *h, *drawn_for);
            let mip = aurora_render::textures::MipLevel {
                width: w,
                height: h,
                data: rgba,
            };
            match renderer.create_texture(&[mip]) {
                Some(slot) => {
                    card.texture = Some(CardTexture {
                        slot,
                        size: (w, h),
                        height: drawn_for,
                        texels: Texels::Sent,
                    });
                    card.unplaced = None;
                }
                None => {
                    if let Some((.., at)) = &mut card.unplaced {
                        *at = now + CARD_RETRY;
                    }
                }
            }
        }
        // (a texture made here has its texels before the next frame draws,
        // unless video memory refuses their staging: a render waits for the
        // answer)
        for card in &mut self.director.films.cards {
            if let Some(slot) = card.texture.map(|t| t.slot) {
                card.answered(renderer.texture_pending(slot));
            }
        }
        if self.director.films.cards.iter().all(Card::settled)
            && let Some(waited) = self.director.films.job.as_mut().and_then(RenderJob::titles_drawn)
        {
            log::info!(
                "director: the first frame waited {:.1} ms for its titles",
                waited.as_secs_f32() * 1000.0
            );
        }
    }

    /// The GPU device is lost (app/gpu_recovery.rs): the cards' slots were
    /// the lost renderer's, and the new one gives those numbers to other
    /// textures. The cards are drawn again on the new renderer
    /// (`director_cards`), and none of their slots is freed: freed there,
    /// those numbers would free someone else's texture.
    pub(super) fn director_cards_forget_gpu(&mut self) {
        self.director.films.cards.clear();
    }

    /// The slots whose texels the renderer could not stage, as soon as it
    /// says so: a title card holding one is not shown, and a render that has
    /// not begun waits, until it is drawn again (`director_card_lost`).
    pub(super) fn director_cards_not_written(&mut self, lost: &[u32], renderer: &Renderer) {
        for &slot in lost {
            for card in &mut self.director.films.cards {
                card.not_written(slot, renderer.texture_pending(slot));
            }
        }
    }

    /// The renderer could not stage this slot's texels, and the wait after
    /// that is over: the title card holding it is drawn again
    /// (`director_cards`).
    pub(super) fn director_card_lost(&mut self, slot: u32) -> bool {
        let Some(card) = self
            .director
            .films
            .cards
            .iter_mut()
            .find(|c| c.texture.is_some_and(|t| t.slot == slot))
        else {
            return false;
        };
        card.key = None;
        true
    }

    /// The fades and titles of this frame, drawn into the picture by the
    /// renderer (after the world's labels, before the HUDs): while the
    /// track plays, is scrubbed, filmed or rendered, not while it is edited.
    pub(super) fn director_finish_overlays(&self, window: (u32, u32)) -> Vec<OverlayEffect> {
        let d = &self.director.d;
        let filming = self.director.recording.is_some() || self.director_rendering();
        if !self.panels.director || !self.in_world() || d.finish.is_empty() || (d.mode == Mode::Editing && !filming) {
            return Vec::new();
        }
        // a film frame of the render is the picture alone; else the
        // window's frame, the picture between the format's bars
        let film = self
            .director
            .films
            .job
            .as_ref()
            .filter(|job| matches!(job.step, Some(Step::Film { .. })) && self.snapshots.capturing.is_some());
        let (frame, picture) = match film {
            Some(job) => {
                let frame = (job.size.0 as f32, job.size.1 as f32);
                (frame, [0.0, 0.0, frame.0, frame.1])
            }
            None => {
                let frame = (window.0 as f32, window.1 as f32);
                (frame, picture_in(frame, d.format.aspect()))
            }
        };
        let (time, duration) = (d.time, d.track.duration());
        let mut effects: Vec<OverlayEffect> = Tint::black(d.finish.black(time, duration)).effect().into_iter().collect();
        for (title, card) in d.finish.titles.iter().zip(&self.director.films.cards) {
            let opacity = title.opacity(time, duration);
            if opacity <= 1e-3 {
                continue;
            }
            let Some((slot, min, max)) = card.placed(title.place, picture, frame) else {
                continue;
            };
            let [x, y, z] = aurora_render::overlay_rect(min, max);
            let [r, g, b] = director::linear(title.color);
            effects.push(OverlayEffect {
                color: [r, g, b, opacity],
                texture: [slot, x, y, z],
            });
        }
        effects
    }

    /// What the Output section shows of a render.
    pub(super) fn director_render_state(&self) -> crate::ui::director_output::RenderState {
        let options = &self.settings.director_record;
        let window = self.director.films.window.unwrap_or((1920, 1080));
        let job = self.director.films.job.as_ref();
        let sound = match &self.director.ffmpeg {
            super::director::Ffmpeg::Ready(tool) => tool.audio_encoder(options.format),
            _ => None,
        };
        let size = job.map_or_else(
            || director_render::render_size(options.resolution, window, self.director.d.format.aspect(), options.format),
            |job| job.size,
        );
        // (during a render: what it does, not what a new one could)
        let memory = match &self.director.films.memory {
            Some(memory) if job.is_some() && memory.waits() => Fit::Waits,
            _ if job.is_some() && self.director.films.behind.waiting() => Fit::WaitsFront,
            _ if job.is_some() => Fit::Whole,
            _ => self.director.films.fit,
        };
        crate::ui::director_output::RenderState {
            progress: job.map(|job| {
                let (done, count) = job.progress();
                (done, count, job.time_left(Instant::now()))
            }),
            size,
            memory,
            can_render: self.director.d.can_play() && !self.director_restricted(),
            sound,
        }
    }

    /// `AURORA_DEMO_DIRECTOR=titles`: fades and two titles on the demo's
    /// track, played; `render`: that track rendered as PNG images at
    /// 1080p, a second of it.
    pub(super) fn director_render_demo(&mut self, mode: &str) {
        if mode != "titles" && mode != "render" {
            return;
        }
        let finish = &mut self.director.d.finish;
        finish.fade_in = 1.0;
        finish.fade_out = 1.0;
        finish.titles = vec![
            director_titles::Title {
                text: "Aurora Viewer\nDirector".to_owned(),
                ..Default::default()
            },
            director_titles::Title {
                text: "A lower third".to_owned(),
                when: director_titles::When::Range,
                from: 1.0,
                to: 4.0,
                place: Place::LowerThird,
                size: 0.045,
                color: [250, 210, 90],
                ..Default::default()
            },
        ];
        log::info!("director demo: fades of 1 s and two titles");
        if mode == "titles" {
            self.director.d.start_delay = 0.0;
            self.director.d.time = 0.0;
            self.director.pending.push(crate::ui::director::Action::Play);
        } else {
            self.director.d.track.set_duration(1.0);
            let options = &mut self.settings.director_record;
            options.render = true;
            options.png = true;
            options.resolution = director_render::Resolution::Hd;
            options.fps = 24;
            self.director_render_request();
            log::info!("director demo: rendering a second of the track as PNG images");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_s_frame_rate_limit_is_back_once_the_render_is_over() {
        let settings = crate::settings::Settings {
            fps_cap: true,
            fps_limit: 60,
            ..Default::default()
        };
        // in front, in the world
        let start = Instant::now();
        let rate_at =
            |films: &Films, now| super::super::frame_limits(films.frame_due(now))(&settings, true, false, true, 144.0, false, None);
        let rate = |films: &Films| rate_at(films, start + std::time::Duration::from_secs(1));
        let mut films = Films::default();
        assert_eq!(rate(&films), 60.0, "no render: a live recording either");
        let root = std::env::temp_dir().join(format!("aurora-render-limit-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("folder");
        let schedule = Schedule::new(1.0, 24);
        let writer = Writer::Png(PngWriter::start(root.clone(), "f".to_owned(), schedule.count(), (2, 2)));
        films.job = Some(RenderJob::new(
            writer,
            (2, 2),
            schedule,
            (start + std::time::Duration::from_millis(500), 0.0),
            root.clone(),
            false,
        ));
        assert_eq!(rate(&films), 0.0, "no limit");
        assert_eq!(rate_at(&films, start), 60.0, "nothing to draw yet");
        // finished, stopped or failed: `director_render_stop` takes the job
        let job = films.job.take().expect("the render");
        assert_eq!(rate(&films), 60.0);
        // (while its files are finished too)
        let mut finishing = job.finish();
        while finishing.done().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_picture_stands_between_the_format_s_bars() {
        assert_eq!(picture_in((1920.0, 1080.0), None), [0.0, 0.0, 1920.0, 1080.0]);
        let [x, y, w, h] = picture_in((1920.0, 1080.0), Some(2.0));
        assert_eq!((x, w), (0.0, 1920.0));
        assert!((y - 60.0).abs() < 1e-3 && (h - 960.0).abs() < 1e-3);
        let [x, y, w, h] = picture_in((1920.0, 1080.0), Some(1.0));
        assert_eq!((x, y, w, h), (420.0, 0.0, 1080.0, 1080.0));
        assert_eq!(picture_in((0.0, 0.0), Some(f32::NAN)), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn a_live_films_frames_come_back_each_with_its_own_time() {
        let start = Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut asked = LiveAsked::default();
        assert!(asked.room());
        assert_eq!(asked.last(), None);
        asked.ask(7, at(0));
        assert!(asked.room(), "a second one goes while the first is on its way");
        asked.ask(8, at(42));
        assert!(asked.room(), "and a third one");
        assert_eq!(asked.last(), Some(at(42)));
        // one that could not be drawn is answered before the older one
        assert_eq!(asked.answered(8), Some(at(42)));
        assert_eq!(asked.last(), Some(at(0)));
        asked.ask(9, at(84));
        asked.ask(11, at(125));
        assert!(!asked.room());
        assert_eq!(asked.answered(7), Some(at(0)));
        assert_eq!(asked.answered(7), None, "once");
        // the film ends, or the graphics card is lost: the one on its way is
        // no longer waited for, and the next film has its whole room
        asked.clear();
        assert!(asked.room());
        assert_eq!(asked.answered(9), None);
        asked.ask(10, at(126));
        assert!(asked.room());
    }

    #[test]
    fn a_title_keeps_its_size_while_it_is_drawn_for_another_height() {
        let title = |height| CardKey {
            lines: vec!["Aurora".to_owned()],
            size: 0.06f32.to_bits(),
            place: Place::Centre,
            height,
        };
        // drawn for a window 1771 pixels high, a tenth of it
        let mut card = Card {
            key: Some(title(1771)),
            texture: Some(CardTexture {
                slot: 7,
                size: (885, 177),
                height: 1771,
                texels: Texels::Written,
            }),
            ..Default::default()
        };
        assert!(card.settled());
        let height = |card: &Card, frame: (f32, f32)| {
            let (slot, min, max) = card.placed(Place::Centre, [0.0, 0.0, frame.0, frame.1], frame).expect("a texture");
            assert_eq!(slot, 7);
            max[1] - min[1]
        };
        let tenth = 177.0 / 1771.0;
        assert!((height(&card, (3200.0, 1771.0)) - tenth).abs() < 1e-5);
        // a render of 1416 pixels begins: the card is drawn again, the old
        // one shown meanwhile at the same share of the picture
        let (_tx, rx) = std::sync::mpsc::channel();
        card.key = Some(title(1416));
        card.drawing = Some(rx);
        assert!(!card.settled(), "the render waits for it");
        assert!((height(&card, (2560.0, 1416.0)) - tenth).abs() < 1e-5);
        assert!((height(&card, (3200.0, 1771.0)) - tenth).abs() < 1e-5);
        // and in a picture higher than the one it was drawn for
        assert!((height(&card, (3840.0, 2160.0)) - tenth).abs() < 1e-5);
        // drawn, its texture refused: still waited for
        card.drawing = None;
        card.unplaced = Some(((1, 1, vec![255; 4]), 1416, Instant::now()));
        assert!(!card.settled());
        // no text to draw: nothing to wait for, nothing shown
        let blank = Card {
            key: Some(title(1416)),
            ..Default::default()
        };
        assert!(blank.settled());
        assert_eq!(blank.placed(Place::Centre, [0.0, 0.0, 16.0, 9.0], (16.0, 9.0)), None);
        // not looked at yet, or its texels lost: drawn first
        assert!(!Card::default().settled());
    }

    #[test]
    fn a_title_is_there_for_a_render_once_its_texels_are_written() {
        let card = |texels| Card {
            key: Some(CardKey {
                lines: vec!["Aurora".to_owned()],
                size: 0.06f32.to_bits(),
                place: Place::Centre,
                height: 1440,
            }),
            texture: Some(CardTexture {
                slot: 7,
                size: (720, 144),
                height: 1440,
                texels,
            }),
            ..Default::default()
        };
        let shown = |card: &Card| card.placed(Place::Centre, [0.0, 0.0, 2560.0, 1440.0], (2560.0, 1440.0)).is_some();
        // made this frame: the window shows it, a render waits for the
        // answer of the frame that writes it
        let mut sent = card(Texels::Sent);
        sent.answered(true);
        assert!(shown(&sent) && !sent.settled());
        // an earlier texture of its slot was lost, or another's: not this one
        sent.not_written(7, true);
        sent.not_written(8, false);
        assert!(shown(&sent) && !sent.settled());
        sent.answered(false);
        assert!(shown(&sent) && sent.settled());
        // refused: neither shown, in the window nor a film, nor begun with
        let mut refused = card(Texels::Sent);
        refused.not_written(7, false);
        assert!(!shown(&refused) && !refused.settled());
        refused.answered(false);
        assert!(!shown(&refused) && !refused.settled(), "until it is drawn again");
    }

    #[test]
    fn the_titles_fonts_are_loaded_once_when_the_director_opens() {
        let mut films = Films::default();
        assert!(!films.fonts_due(false), "never opened: nothing is read");
        assert!(films.fonts_due(true));
        assert!(!films.fonts_due(true), "the next frame");
        assert!(!films.fonts_due(false), "closed");
        assert!(!films.fonts_due(true), "opened again");
    }

    #[test]
    fn a_film_has_sound_only_with_an_encoder_and_a_channel() {
        let tool = Tool::with(&["libx264"]);
        let mut options = recorder::Options::default();
        assert_eq!(sound_for(&options, &tool, true), Some("aac"));
        assert_eq!(sound_for(&options, &tool, false), None, "no audio engine");
        options.format = recorder::Format::Webm;
        assert_eq!(sound_for(&options, &tool, true), None, "no Opus in that ffmpeg");
        options.format = recorder::Format::Mp4;
        options.sound = false;
        assert_eq!(sound_for(&options, &tool, true), None);
        assert!(options.sound_channels().is_empty());
        options.sound = true;
        let channels = options.sound_channels();
        assert!(!channels.contains(&aurora_audio::Channel::Voice), "voice only when asked");
        assert!(!channels.contains(&aurora_audio::Channel::Ui));
        options.voice = true;
        assert!(options.sound_channels().contains(&aurora_audio::Channel::Voice));
    }
}
