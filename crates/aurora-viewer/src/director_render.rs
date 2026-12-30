//! The Director's offline render: the track filmed not in real time, one
//! frame after another, each drawn whole at the film's own size, whatever
//! the window's. Aurora's own (the Legacy Viewer records no film).
//!
//! A live film (`recorder.rs`) keeps the clock: a frame the viewer drew late
//! is written twice. A render keeps the track: frame `n` shows the track at
//! `n / fps` seconds, and nothing is repeated nor dropped however long a
//! frame takes. The world's own clock follows it (`RenderJob::plan`): the
//! frame of the film is drawn at the instant `n / fps` after the render
//! began, with `1 / fps` of time stepped since the last, and the frames the
//! window draws in between (to keep the interface and the progress alive)
//! hold the world still, as the parts of a large photo do
//! (`snapshot::Hold`). What the viewer animates follows that clock (the
//! avatars' animations, the animated textures, the particles' time, the
//! water and the sky's clock, the motion of objects between the server's
//! updates); what the server moves keeps its own real time, and the sound is
//! not filmed.
//!
//! The frames go to ffmpeg as a live film's do, or to PNG images written by
//! a few threads (`PngWriter`), no ffmpeg needed.
//!
//! With the Director's motion blur on, a frame is drawn as several
//! sub-frames over the time its shutter stays open, from `n / fps` on
//! (`RenderJob::with_shutter`): each the world at its own instant, averaged
//! by the renderer (aurora-render's shutter.rs), only the last read back.

use crate::recorder::{self, Format, Recording};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Film frames asked of the renderer and not back yet: two keep the GPU
/// busy while the last one is read.
const IN_FLIGHT: usize = 2;
/// The window is drawn at least this often during a render: the interface
/// answers, the progress moves.
const WINDOW_EVERY: Duration = Duration::from_millis(250);
/// Frames waiting for the PNG writers.
const PNG_QUEUE: usize = 4;
/// The tags of a render's frames (`aurora_render::FilmRequest::tag`): the
/// live film's have this bit clear.
pub const RENDER_TAG: u64 = 1 << 63;

/// The size a render is drawn at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Resolution {
    /// The window's picture, as the live film.
    Window,
    #[default]
    Hd,
    Qhd,
    Uhd,
}

impl Resolution {
    pub const ALL: [Resolution; 4] = [Resolution::Window, Resolution::Hd, Resolution::Qhd, Resolution::Uhd];

    /// The box its picture fits in, landscape.
    fn bounds(self) -> Option<(u32, u32)> {
        match self {
            Resolution::Window => None,
            Resolution::Hd => Some((1920, 1080)),
            Resolution::Qhd => Some((2560, 1440)),
            Resolution::Uhd => Some((3840, 2160)),
        }
    }

    /// The label's number (`1080p`…), the window's has none.
    pub fn lines(self) -> Option<u32> {
        self.bounds().map(|(_, h)| h)
    }
}

/// The size of a render's frames: the picture of `aspect` (the track's
/// format; `None`: the window's proportions) as large as fits in the
/// resolution's box (turned upright for an upright picture: 1080 wide for a
/// 9:16 at 1080p), its sides even for the encoders.
pub fn render_size(resolution: Resolution, window: (u32, u32), aspect: Option<f32>, format: Format) -> (u32, u32) {
    let window_aspect = window.0.max(1) as f32 / window.1.max(1) as f32;
    let [w, h, ..] = match resolution.bounds() {
        None => recorder::picture(window, aspect, format),
        Some((long, short)) => {
            let aspect = aspect.filter(|a| a.is_finite() && *a > 0.0).unwrap_or(window_aspect);
            let bounds = if aspect < 1.0 { (short, long) } else { (long, short) };
            // (even both ways: any encoder takes it, a PNG does not mind)
            recorder::picture(bounds, Some(aspect), Format::Mp4)
        }
    };
    (w, h)
}

/// The frames of a track of `duration` seconds at `fps`: frame `n` at
/// `n / fps`, the last one on the track's end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Schedule {
    pub fps: u32,
    pub duration: f32,
}

impl Schedule {
    pub fn new(duration: f32, fps: u32) -> Schedule {
        Schedule {
            fps: fps.max(1),
            duration: if duration.is_finite() { duration.max(0.0) } else { 0.0 },
        }
    }

    pub fn count(&self) -> u64 {
        (f64::from(self.duration) * f64::from(self.fps) - 1e-6).ceil().max(0.0) as u64 + 1
    }

    /// Seconds of the track frame `n` shows.
    pub fn time(&self, n: u64) -> f32 {
        ((n as f64 / f64::from(self.fps)) as f32).min(self.duration)
    }
}

/// The file of frame `n` of `count`, named after `stem`: its number padded
/// so that the files sort in order (five digits at least, as editors and
/// ffmpeg's `%05d` expect).
pub fn png_name(stem: &str, n: u64, count: u64) -> String {
    let width = count.saturating_sub(1).to_string().len().max(5);
    format!("{stem}_{n:0width$}.png")
}

/// A folder of `parent` no render has yet, named after `stamp`.
pub fn free_folder(parent: &Path, stamp: &str) -> PathBuf {
    (0u32..)
        .map(|n| {
            let suffix = if n == 0 { String::new() } else { format!("_{n}") };
            parent.join(format!("Aurora_{stamp}{suffix}"))
        })
        .find(|path| !path.exists())
        .unwrap_or_else(|| parent.join(format!("Aurora_{stamp}")))
}

/// Seconds left to render `count - done` frames, at the pace of the `done`
/// first in `elapsed`; `None` before a pace is known.
pub fn time_left(done: u64, count: u64, elapsed: Duration) -> Option<f32> {
    (done >= 2 && done <= count).then(|| elapsed.as_secs_f32() / done as f32 * (count - done) as f32)
}

/// What PNG writers did: frames written, or why they stopped.
type Outcome = Result<u64, String>;

/// A frame for the PNG writers: its number and pixels.
type Png = (u64, Vec<u8>);

fn write_png(path: &Path, size: (u32, u32), pixels: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    // (a 4K frame a second or so with the default; fast keeps the writers
    // ahead of the GPU, the files a little larger)
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| format!("{}: {e}", path.display()))?;
    writer.write_image_data(pixels).map_err(|e| format!("{}: {e}", path.display()))?;
    writer.finish().map_err(|e| format!("{}: {e}", path.display()))
}

/// The PNG images of a render, written by a few threads.
pub struct PngWriter {
    frames: SyncSender<Png>,
    writers: Vec<JoinHandle<Outcome>>,
    folder: PathBuf,
    size: (u32, u32),
    written: u64,
}

impl PngWriter {
    /// Writers for frames of `size` into `folder` (made by the caller), the
    /// files named after `stem` for a render of `count` frames.
    pub fn start(folder: PathBuf, stem: String, count: u64, size: (u32, u32)) -> PngWriter {
        let (frames, queue) = sync_channel::<Png>(PNG_QUEUE);
        let queue = Arc::new(Mutex::new(queue));
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4));
        let writers = (0..threads)
            .map(|_| {
                let (queue, folder, stem) = (queue.clone(), folder.clone(), stem.clone());
                std::thread::spawn(move || png_writer(&queue, &folder, &stem, count, size))
            })
            .collect();
        PngWriter {
            frames,
            writers,
            folder,
            size,
            written: 0,
        }
    }

    /// Frame `n`: given back while the writers are busy.
    pub fn offer(&mut self, n: u64, pixels: Vec<u8>) -> Option<Vec<u8>> {
        if pixels.len() != self.size.0 as usize * self.size.1 as usize * 4 {
            log::warn!("director: a frame of the wrong size for the render, dropped");
            return None;
        }
        match self.frames.try_send((n, pixels)) {
            Ok(()) => {
                self.written += 1;
                None
            }
            Err(TrySendError::Full((_, pixels))) => Some(pixels),
            Err(TrySendError::Disconnected(_)) => None,
        }
    }

    /// A writer stopped on its own: the disk.
    pub fn failed(&self) -> bool {
        self.writers.iter().any(JoinHandle::is_finished)
    }
}

fn png_writer(queue: &Mutex<Receiver<Png>>, folder: &Path, stem: &str, count: u64, size: (u32, u32)) -> Outcome {
    let mut written = 0;
    loop {
        // (the lock only while one frame is taken: the others write)
        let next = match queue.lock() {
            Ok(queue) => queue.recv(),
            Err(_) => return Err("the writers stopped".to_owned()),
        };
        let Ok((n, pixels)) = next else {
            return Ok(written);
        };
        write_png(&folder.join(png_name(stem, n, count)), size, &pixels)?;
        written += 1;
    }
}

/// Where a render's frames go.
pub enum Writer {
    Film(Recording),
    Png(PngWriter),
}

impl Writer {
    fn offer(&mut self, n: u64, pixels: Vec<u8>) -> Option<Vec<u8>> {
        match self {
            Writer::Film(film) => film.offer(pixels),
            Writer::Png(png) => png.offer(n, pixels),
        }
    }

    fn failed(&self) -> bool {
        match self {
            Writer::Film(film) => film.failed(),
            Writer::Png(png) => png.failed(),
        }
    }

    fn finish(self) -> Finishing {
        match self {
            Writer::Film(film) => Finishing::Film(film.finish()),
            Writer::Png(png) => {
                let PngWriter {
                    frames, writers, folder, ..
                } = png;
                // (the queue closed: each writer ends once it is empty)
                drop(frames);
                Finishing::Png(writers, folder)
            }
        }
    }
}

/// A render whose files are being finished.
pub enum Finishing {
    Film(recorder::Finishing),
    Png(Vec<JoinHandle<Outcome>>, PathBuf),
}

impl Finishing {
    /// The file (or folder) and the frames written, or why it failed;
    /// `None` while the writers still work.
    pub fn done(&mut self) -> Option<Result<(PathBuf, u64), String>> {
        match self {
            Finishing::Film(film) => film.done(),
            Finishing::Png(writers, folder) => {
                if writers.is_empty() || !writers.iter().all(JoinHandle::is_finished) {
                    return None;
                }
                let mut written = 0;
                let mut failure = None;
                for writer in writers.drain(..) {
                    match writer.join().unwrap_or_else(|_| Err("a writer stopped".to_owned())) {
                        Ok(n) => written += n,
                        Err(why) => failure = Some(why),
                    }
                }
                Some(match failure {
                    Some(why) => Err(why),
                    None => Ok((folder.clone(), written)),
                })
            }
        }
    }
}

/// What a frame of the app is, during a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Frame `n` of the film, the track at `time`; `shutter`: the
    /// sub-frame of it this one is, when its shutter takes several.
    Film {
        n: u64,
        time: f32,
        shutter: Option<aurora_render::Shutter>,
    },
    /// A frame of the window: the world held at the last film frame's time.
    Window { time: f32 },
}

/// A render under way.
pub struct RenderJob {
    pub size: (u32, u32),
    pub schedule: Schedule,
    /// The world's instant and the shaders' clock when it began: frame `n`
    /// shows them `n / fps` later.
    base: (Instant, f32),
    /// The next frame to ask for.
    next: u64,
    /// Its next sub-frame, with a shutter.
    sub: u32,
    /// The shutter: seconds it stays open from each frame's instant, and
    /// the sub-frames drawn over that time (`with_shutter`).
    shutter: Option<(f32, u32)>,
    /// Frames asked and not back, in order.
    asked: VecDeque<u64>,
    /// No other frame is begun: the video memory is short
    /// (`film_memory.rs`).
    pub waits: bool,
    /// Frames back and not taken by the writer yet, in order.
    backlog: VecDeque<Png>,
    /// Frames handed to the writer.
    written: u64,
    writer: Writer,
    started: Instant,
    last_window: Instant,
    /// The interface has had a frame since the film was last asked for one.
    window_drawn: bool,
    /// The first frame waits for its titles, until then at the latest
    /// (`wait_for_titles`).
    titles_until: Option<Instant>,
    /// And for the animations of its track (`wait_for_animations`).
    animations_until: Option<Instant>,
    /// This frame's step (`plan`).
    pub step: Option<Step>,
    /// The track time of the last film frame asked.
    shown: f32,
    /// The latest of them: what moves by steps has come this far, also while
    /// a frame is drawn again (`draw_again`).
    stepped: f32,
    pub out: PathBuf,
    /// The HUD attachments are drawn in it.
    pub huds: bool,
}

/// Why a render stopped before its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    /// A frame could not be drawn (video memory, a lost device).
    Draw,
    /// The writer stopped (the encoder, the disk).
    Write,
}

impl RenderJob {
    pub fn new(writer: Writer, size: (u32, u32), schedule: Schedule, base: (Instant, f32), out: PathBuf, huds: bool) -> RenderJob {
        let now = Instant::now();
        RenderJob {
            size,
            schedule,
            base,
            next: 0,
            sub: 0,
            shutter: None,
            asked: VecDeque::new(),
            waits: false,
            backlog: VecDeque::new(),
            written: 0,
            writer,
            started: now,
            last_window: now,
            window_drawn: false,
            titles_until: None,
            animations_until: None,
            step: None,
            shown: 0.0,
            stepped: 0.0,
            out,
            huds,
        }
    }

    /// The titles are still to be drawn at the film's size: no frame of the
    /// film is asked before `titles_drawn`, the window's meanwhile, for `limit`
    /// at the most.
    pub fn wait_for_titles(&mut self, limit: Duration) {
        self.titles_until = Some(self.started + limit);
    }

    /// The titles are drawn: the film begins. How long it waited for them,
    /// `None` when it did not.
    pub fn titles_drawn(&mut self) -> Option<Duration> {
        self.titles_until.take()?;
        self.step.map(|_| self.started.elapsed())
    }

    /// The animations the track starts are still to be loaded: no frame of
    /// the film is asked before `animations_loaded`, for `limit` at the most.
    /// Each then starts at its keyframe in every film of the track.
    pub fn wait_for_animations(&mut self, limit: Duration) {
        self.animations_until = Some(self.started + limit);
    }

    /// The film still waits for them.
    pub fn awaits_animations(&self) -> bool {
        self.animations_until.is_some()
    }

    /// They are loaded: how long the film waited for them, `None` when it
    /// did not.
    pub fn animations_loaded(&mut self) -> Option<Duration> {
        self.animations_until.take().map(|_| self.started.elapsed())
    }

    /// The first frame waits for nothing any more.
    fn ready(&self) -> bool {
        self.titles_until.is_none() && self.animations_until.is_none()
    }

    /// Each frame drawn as `count` sub-frames over the `open` seconds its
    /// shutter stays open (none when `count` is below 2 or `open` is not
    /// above 0).
    pub fn with_shutter(mut self, open: f32, count: u32) -> RenderJob {
        self.shutter = (open > 0.0 && open.is_finite() && count >= 2).then_some((open, count));
        self
    }

    /// The track's time of sub-frame `sub` of frame `n`: the middle of its
    /// share of the shutter's time.
    fn film_time(&self, n: u64, sub: u32) -> f32 {
        let base = self.schedule.time(n);
        match self.shutter {
            Some((open, count)) => base + open * (sub as f32 + 0.5) / count as f32,
            None => base,
        }
    }

    /// The sub-frame `sub` of a frame, with a shutter.
    fn sub_frame(&self, sub: u32) -> Option<aurora_render::Shutter> {
        self.shutter.map(|(_, count)| aurora_render::Shutter { index: sub, count })
    }

    /// The frame `now` begins: the film's next frame when it can be asked
    /// (few enough in flight, the writer keeping up, the window drawn
    /// lately, and never ahead of the real clock: the world's events then
    /// come in its past), else a frame of the window. Its first frame waits
    /// for its titles and animations (`wait_for_titles`, `wait_for_animations`).
    pub fn plan(&mut self, now: Instant) -> Step {
        if self.titles_until.is_some_and(|until| now >= until) {
            log::warn!("director: a title could not be drawn in time, the render goes on with those it has");
            self.titles_until = None;
        }
        if self.animations_until.is_some_and(|until| now >= until) {
            log::warn!("director: an animation could not be loaded in time, the render goes on without it");
            self.animations_until = None;
        }
        let time = self.film_time(self.next, self.sub);
        let at = self.base.0 + Duration::from_secs_f32(time);
        // (never two window frames running for the interface: on a slow card,
        // where one takes this long by itself, the film would stand still)
        let film = self.ready()
            && self.next < self.schedule.count()
            // (a frame begun is drawn whole: the renderer lets go of the sum
            // of its sub-frames when none comes for a while)
            && (!self.waits || self.sub > 0)
            && self.asked.len() < IN_FLIGHT
            && self.backlog.is_empty()
            && (now.saturating_duration_since(self.last_window) < WINDOW_EVERY || self.window_drawn)
            && at <= now;
        let step = if film {
            Step::Film {
                n: self.next,
                time,
                shutter: self.sub_frame(self.sub),
            }
        } else {
            self.last_window = self.last_window.max(now);
            self.window_drawn = true;
            Step::Window { time: self.shown }
        };
        self.step = Some(step);
        step
    }

    /// The film has a frame to draw at `now`: titles and animations there, not at its end,
    /// not waiting for video memory or the 3D view (`waits`), the writer
    /// keeping up, and not ahead of the real clock. Only then the user's frame
    /// rate limit leaves the render alone (app.rs `render_cap`): the frames in
    /// between are the window's. With enough frames in flight it still does:
    /// the window's frames are what brings those back.
    pub fn frame_due(&self, now: Instant) -> bool {
        self.ready()
            && self.next < self.schedule.count()
            && (!self.waits || self.sub > 0)
            && self.backlog.is_empty()
            && self.base.0 + Duration::from_secs_f32(self.film_time(self.next, self.sub)) <= now
    }

    /// The world's instant and clock, and whether it holds still, for this
    /// frame (`snapshot::Hold`). The network's events wait between two film
    /// frames, but not while the render itself waits (`waits`), which may be
    /// as long as the window stays behind: chat, messages, a teleport and a
    /// lost link go on then. They come in the world's past as during a slow
    /// render (`App::director_render_stamp`), and its instant stays.
    pub fn hold(&self) -> crate::snapshot::Hold {
        let (time, later) = match self.step {
            Some(Step::Film { time, .. }) => (time, false),
            Some(Step::Window { time }) => (time, !self.waits),
            None => (self.shown, true),
        };
        crate::snapshot::Hold {
            at: self.base.0 + Duration::from_secs_f32(time),
            clock: self.base.1 + time,
            later,
        }
    }

    /// The track's time this frame shows: the film frame's, or the last
    /// one's in a frame of the window.
    pub fn time(&self) -> f32 {
        match self.step {
            Some(Step::Film { time, .. } | Step::Window { time }) => time,
            None => 0.0,
        }
    }

    /// The time stepped by this frame: from the last film frame (or
    /// sub-frame) asked to this one, 1 / fps without a shutter (none for
    /// the first), none for the window's, nor again for the sub-frames of a
    /// frame drawn again.
    pub fn dt(&self) -> f32 {
        match self.step {
            Some(Step::Film { time, .. }) if self.next > 0 || self.sub > 0 => (time - self.stepped).max(0.0),
            _ => 0.0,
        }
    }

    /// The film frame planned for this frame is asked of the renderer: its
    /// tag. With a shutter, a sub-frame before the last is answered by
    /// nothing: the frame is waited for once its last is asked.
    pub fn asked(&mut self, n: u64) -> u64 {
        self.stepped = self.stepped.max(self.film_time(n, self.sub));
        self.shown = self.film_time(n, self.sub);
        self.window_drawn = false;
        match self.sub_frame(self.sub) {
            Some(s) if !s.last() => self.sub += 1,
            _ => {
                self.asked.push_back(n);
                self.next = n + 1;
                self.sub = 0;
            }
        }
        n | RENDER_TAG
    }

    /// The frame begun is drawn again from its first sub-frame, which
    /// starts its sum anew (aurora-render's shutter.rs): what it holds and
    /// what comes after a long wait would not make one picture.
    pub fn draw_again(&mut self) {
        self.sub = 0;
    }

    /// The frame planned could not be asked (a photo went first): the
    /// frame is a window's.
    pub fn not_asked(&mut self) {
        self.step = Some(Step::Window { time: self.shown });
        self.window_drawn = true;
    }

    /// A frame back from the renderer (a render's: `RENDER_TAG`): to the
    /// writer, in order. An error when it could not be drawn, whichever of
    /// the frames asked it is: a frame refused is answered at once, before
    /// an older one still read back (`FilmReads::end_frame`), and would
    /// otherwise be waited for without end.
    pub fn answer(&mut self, tag: u64, pixels: Option<(u32, u32, Vec<u8>)>) -> Result<(), Stopped> {
        let n = tag & !RENDER_TAG;
        if pixels.is_none() && self.asked.contains(&n) {
            self.asked.retain(|asked| *asked != n);
            return Err(Stopped::Draw);
        }
        if self.asked.front() != Some(&n) {
            // (an answer of another render, cancelled)
            return Ok(());
        }
        self.asked.pop_front();
        match pixels {
            Some((w, h, pixels)) if (w, h) == self.size => {
                self.backlog.push_back((n, pixels));
                Ok(())
            }
            _ => Err(Stopped::Draw),
        }
    }

    /// Each frame: the frames back handed to the writer while it takes
    /// them. An error when it stopped.
    pub fn feed(&mut self) -> Result<(), Stopped> {
        while let Some((n, pixels)) = self.backlog.pop_front() {
            if let Some(pixels) = self.writer.offer(n, pixels) {
                self.backlog.push_front((n, pixels));
                break;
            }
            self.written += 1;
        }
        if self.writer.failed() { Err(Stopped::Write) } else { Ok(()) }
    }

    /// Frames handed to the writer, of how many.
    pub fn progress(&self) -> (u64, u64) {
        (self.written, self.schedule.count())
    }

    /// Every frame is with the writer.
    pub fn complete(&self) -> bool {
        self.written >= self.schedule.count()
    }

    /// Seconds left, at the pace so far.
    pub fn time_left(&self, now: Instant) -> Option<f32> {
        time_left(self.written, self.schedule.count(), now.saturating_duration_since(self.started))
    }

    /// No more frames: the writer finishes its files.
    pub fn finish(self) -> Finishing {
        self.writer.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_is_the_format_as_large_as_its_resolution_allows() {
        let window = (1683, 900);
        // the window: its picture, as the live film
        assert_eq!(render_size(Resolution::Window, window, None, Format::Mp4), (1682, 900));
        assert_eq!(render_size(Resolution::Window, window, Some(2.39), Format::Mp4), (1682, 704));
        // 16:9 fills the box
        assert_eq!(render_size(Resolution::Hd, window, Some(16.0 / 9.0), Format::Mp4), (1920, 1080));
        assert_eq!(render_size(Resolution::Uhd, window, Some(16.0 / 9.0), Format::Mp4), (3840, 2160));
        assert_eq!(render_size(Resolution::Qhd, window, Some(16.0 / 9.0), Format::Mp4), (2560, 1440));
        // scope: the full width, cut above and below
        assert_eq!(render_size(Resolution::Hd, window, Some(2.39), Format::Mp4), (1920, 802));
        // upright: the box turned, 1080 wide
        assert_eq!(render_size(Resolution::Hd, window, Some(9.0 / 16.0), Format::Mp4), (1080, 1920));
        // square, and the window's own proportions with no format
        assert_eq!(render_size(Resolution::Hd, window, Some(1.0), Format::Mp4), (1080, 1080));
        let (w, h) = render_size(Resolution::Uhd, window, None, Format::ProRes);
        assert!(w == 3840 && h <= 2160 && h % 2 == 0, "{w}x{h}");
        for resolution in Resolution::ALL {
            let (w, h) = render_size(resolution, (0, 0), Some(f32::NAN), Format::Mp4);
            assert!(w >= 2 && h >= 2 && w % 2 == 0 && h % 2 == 0);
        }
        assert_eq!(Resolution::Uhd.lines(), Some(2160));
        assert_eq!(Resolution::default(), Resolution::Hd);
    }

    #[test]
    fn every_frame_of_the_track_is_rendered_once_the_last_on_its_end() {
        let s = Schedule::new(2.0, 30);
        assert_eq!(s.count(), 61);
        assert_eq!(s.time(0), 0.0);
        assert!((s.time(15) - 0.5).abs() < 1e-6);
        assert_eq!(s.time(60), 2.0);
        // a duration between two frames: one more, on the end
        let s = Schedule::new(1.01, 24);
        assert_eq!(s.count(), 26);
        assert_eq!(s.time(25), 1.01);
        assert!(s.time(24) < 1.01);
        // the steps between frames are all one frame long
        let s = Schedule::new(10.0, 60);
        for n in 1..s.count() {
            assert!((s.time(n) - s.time(n - 1) - 1.0 / 60.0).abs() < 1e-4);
        }
        assert_eq!(Schedule::new(0.0, 30).count(), 1);
        assert_eq!(Schedule::new(f32::NAN, 0).count(), 1);
    }

    #[test]
    fn the_images_sort_in_order_in_a_folder_of_their_own() {
        assert_eq!(png_name("Aurora", 7, 61), "Aurora_00007.png");
        assert_eq!(png_name("Aurora", 123_456, 200_000), "Aurora_123456.png");
        let root = std::env::temp_dir().join(format!("aurora-render-folder-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("Aurora_x"));
        assert_eq!(free_folder(&root, "x"), root.join("Aurora_x_1"));
        assert_eq!(free_folder(&root, "y"), root.join("Aurora_y"));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(time_left(0, 100, Duration::from_secs(5)), None);
        assert_eq!(time_left(10, 100, Duration::from_secs(5)), Some(45.0));
        assert_eq!(time_left(100, 100, Duration::from_secs(5)), Some(0.0));
    }

    fn png_job(root: &Path, schedule: Schedule, base: Instant) -> RenderJob {
        let _ = std::fs::create_dir_all(root);
        let writer = Writer::Png(PngWriter::start(root.to_owned(), "f".to_owned(), schedule.count(), (2, 2)));
        RenderJob::new(writer, (2, 2), schedule, (base, 10.0), root.to_owned(), false)
    }

    #[test]
    fn the_world_steps_one_frame_per_film_frame_and_holds_in_between() {
        let root = std::env::temp_dir().join(format!("aurora-render-plan-{}", std::process::id()));
        // (the render began a minute after the world's base: its frames are
        // all in the real clock's past)
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        let late = job.started;
        // the first frame of the film: the world at its start, no step
        let Step::Film { n: 0, time, .. } = job.plan(late) else {
            panic!("the first frame is the film's");
        };
        assert_eq!(time, 0.0);
        assert_eq!(job.dt(), 0.0);
        let hold = job.hold();
        assert!(!hold.later && hold.at == base && hold.clock == 10.0);
        assert_eq!(job.asked(0), RENDER_TAG);
        // the second: one step later
        assert_eq!(
            job.plan(late),
            Step::Film {
                n: 1,
                time: 0.1,
                shutter: None
            }
        );
        assert!((job.dt() - 0.1).abs() < 1e-6);
        assert!((job.hold().clock - 10.1).abs() < 1e-5);
        job.asked(1);
        // no step is left once it is asked: what eases by the film's time
        // reads it before
        assert_eq!(job.dt(), 0.0);
        // two in flight: the window's frame, the world held at the last
        let Step::Window { time } = job.plan(late) else {
            panic!("a window frame");
        };
        assert!((time - 0.1).abs() < 1e-6);
        let hold = job.hold();
        assert!(hold.later, "nothing moves");
        assert_eq!(job.dt(), 0.0);
        // the answers go to the writer in order
        assert_eq!(job.answer(RENDER_TAG, Some((2, 2, vec![1; 16]))), Ok(()));
        assert_eq!(job.answer(RENDER_TAG | 7, Some((2, 2, vec![1; 16]))), Ok(()), "not ours: ignored");
        assert_eq!(job.answer(RENDER_TAG | 1, Some((2, 2, vec![2; 16]))), Ok(()));
        assert_eq!(job.feed(), Ok(()));
        assert_eq!(job.progress(), (2, 11));
        // never ahead of the real clock: the film's frame at 0.2 s waits
        // until 0.2 s after the start
        assert!(matches!(job.plan(base + Duration::from_millis(100)), Step::Window { .. }));
        // a frame that could not be drawn stops the render
        assert!(matches!(job.plan(late), Step::Film { n: 2, .. }));
        job.asked(2);
        assert_eq!(job.answer(RENDER_TAG | 2, None), Err(Stopped::Draw));
        let mut finishing = job.finish();
        let done = loop {
            if let Some(done) = finishing.done() {
                break done;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(done, Ok((root.clone(), 2)));
        let image = image::open(root.join("f_00001.png")).expect("a PNG").to_rgba8();
        assert_eq!((image.width(), image.height()), (2, 2));
        assert!(image.pixels().all(|p| p.0 == [2, 2, 2, 2]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_render_s_frame_is_due_only_until_it_has_caught_up() {
        let root = std::env::temp_dir().join(format!("aurora-render-due-{}", std::process::id()));
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        // 11 pictures, one each 0.1 s, of two sub-frames: 0.0125 s and
        // 0.0375 s after its instant
        let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 2);
        assert!(!job.frame_due(at(10)));
        assert!(job.frame_due(at(15)));
        // (whatever this frame is: the window's turn, too)
        job.last_window = base;
        assert!(matches!(job.plan(at(300)), Step::Window { .. }));
        assert!(job.frame_due(at(300)));
        // it caught up: the next sub-frame, then the next picture, not due yet
        job.asked(0);
        assert!(!job.frame_due(at(30)));
        assert!(job.frame_due(at(40)));
        job.asked(0);
        assert!(!job.frame_due(at(100)));
        assert!(job.frame_due(at(120)));
        // waiting for its titles, and once its last picture is asked
        job.wait_for_titles(Duration::from_secs(5));
        assert!(!job.frame_due(at(120)));
        job.titles_drawn();
        assert!(job.frame_due(at(120)));
        job.next = job.schedule.count();
        assert!(!job.frame_due(at(60_000)));
        drop(job);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_render_whose_writer_is_behind_keeps_the_user_s_limit() {
        let root = std::env::temp_dir().join(format!("aurora-render-behind-{}", std::process::id()));
        let base = Instant::now();
        let late = base + Duration::from_millis(500);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        // its frames in flight come back with the window's: no limit
        job.asked(0);
        job.asked(1);
        assert!(job.frame_due(late));
        // one came back that the writer has no room for: nothing to draw
        job.asked.pop_front();
        job.backlog.push_back((0, vec![0; 16]));
        assert!(!job.frame_due(late));
        assert!(matches!(job.plan(late), Step::Window { .. }));
        // the writer took it
        job.backlog.clear();
        assert!(job.frame_due(late));
        drop(job);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_frame_refused_while_an_older_one_is_on_its_way_stops_the_render() {
        let root = std::env::temp_dir().join(format!("aurora-render-refused-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        for n in 0..2 {
            assert!(matches!(job.plan(job.started), Step::Film { .. }));
            job.asked(n);
        }
        // (the renderer answers a frame it could not draw at once, before
        // the older one is read back: `FilmReads::end_frame`)
        assert_eq!(job.answer(RENDER_TAG | 1, None), Err(Stopped::Draw));
        // its picture may still come after: the render's own, no error
        assert_eq!(job.answer(RENDER_TAG, Some((2, 2, vec![1; 16]))), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shutter_draws_each_frame_as_sub_frames_over_its_open_time_and_waits_for_the_last() {
        let root = std::env::temp_dir().join(format!("aurora-render-shutter-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        // 10 frames a second, a 180° shutter (0.05 s) in 4 sub-frames
        let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 4);
        let late = job.started;
        let mut times = Vec::new();
        for sub in 0..4 {
            let Step::Film { n: 0, time, shutter } = job.plan(late) else {
                panic!("sub-frame {sub} of the first frame");
            };
            assert_eq!(shutter, Some(aurora_render::Shutter { index: sub, count: 4 }));
            if sub == 0 {
                assert_eq!(job.dt(), 0.0, "nothing before the first");
            } else {
                assert!((job.dt() - 0.0125).abs() < 1e-6, "{}", job.dt());
            }
            times.push(time);
            assert_eq!(job.asked(0), RENDER_TAG);
        }
        // the middles of the four quarters of the open time
        for (t, want) in times.iter().zip([0.00625, 0.01875, 0.03125, 0.04375]) {
            assert!((t - want).abs() < 1e-6, "{times:?}");
        }
        // one frame waited for, then the next frame from its own instant
        assert_eq!(job.asked.len(), 1);
        let Step::Film { n: 1, time, shutter } = job.plan(late) else {
            panic!("the next frame");
        };
        assert!((time - 0.10625).abs() < 1e-6);
        assert_eq!(shutter.map(|s| s.index), Some(0));
        assert!((job.dt() - (0.10625 - 0.04375)).abs() < 1e-6);
        // too few sub-frames or no open time: no shutter
        let plain = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 1);
        assert_eq!(plain.shutter, None);
        let plain = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(f32::NAN, 8);
        assert_eq!(plain.shutter, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_render_plays_the_keyframes_animations() {
        use crate::camera::track::Pose;
        use crate::director_anim::{Cue, Schedule as Animations};
        use crate::director_keys::{AnimRef, KeyExtra};
        use glam::Vec3;
        let dance = AnimRef::new(uuid::Uuid::from_u128(1), "Dance");
        let mut d = crate::director::Director::default();
        for x in 0..3 {
            d.add_key(Pose::from_view(Vec3::new(x as f32, 0.0, 20.0), Vec3::X, Vec3::Z, 1.0));
        }
        d.track.set_duration(1.0);
        // the first keyframe starts it, the second (0.5 s) stops it
        d.track.set_extra(
            0,
            KeyExtra {
                start: Some(dance),
                ..Default::default()
            },
        );
        crate::director_anim::set_stop(&mut d.track, 0, Some(1));
        let root = std::env::temp_dir().join(format!("aurora-render-anims-{}", std::process::id()));
        // the animations' cues of a render of the track, one frame of the app
        // each `pace`, with the film's time each came at
        let render = |shutter: Option<(f32, u32)>, pace: Duration| {
            let mut now = Instant::now();
            let mut job = png_job(&root, Schedule::new(1.0, 10), now);
            if let Some((open, count)) = shutter {
                job = job.with_shutter(open, count);
            }
            job.wait_for_animations(Duration::from_secs(5));
            let mut d = d.clone();
            let mut animations = Animations::default();
            let mut cues = Vec::new();
            let mut again = true;
            while job.next < job.schedule.count() {
                let step = job.plan(now);
                job.animations_loaded();
                cues.extend(animations.update(&d, Some(job.time())).into_iter().map(|cue| (cue, job.time())));
                d.scrub(job.time());
                if let Step::Film { n, .. } = step {
                    job.asked(n);
                }
                // one frame begun is drawn again from its first sub-frame
                if job.next == 3 && job.sub == 2 && std::mem::take(&mut again) {
                    job.draw_again();
                }
                job.asked.clear();
                now += pace;
            }
            // the render over, or cancelled there: nothing plays on
            assert!(animations.update(&d, None).is_empty());
            cues
        };
        // without motion blur, and with a shutter open for two frames: each
        // frame then begins before the one before it ends
        for shutter in [None, Some((0.2, 4))] {
            let quick = render(shutter, Duration::from_millis(5));
            let [(Cue::Start(started), start), (Cue::Stop(stopped), stop)] = quick[..] else {
                panic!("once each, shutter {shutter:?}: {quick:?}");
            };
            assert_eq!((started, stopped), (dance.item, dance.item));
            assert_eq!(start, 0.0);
            assert!((0.5..0.6).contains(&stop), "stopped at {stop} s, shutter {shutter:?}");
            // a picture takes seconds: the same film
            assert_eq!(render(shutter, Duration::from_secs(3)), quick, "shutter {shutter:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_frame_waits_for_its_animations_but_not_for_good() {
        let root = std::env::temp_dir().join(format!("aurora-render-anims-wait-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let limit = Duration::from_secs(5);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        assert!(!job.awaits_animations());
        assert_eq!(job.animations_loaded(), None);
        job.wait_for_animations(limit);
        // the window's frames meanwhile, the film's clock at its start
        let late = job.started + Duration::from_secs(1);
        assert!(!job.frame_due(late));
        assert_eq!(job.plan(late), Step::Window { time: 0.0 });
        assert_eq!((job.time(), job.hold().at), (0.0, base));
        // loaded: the film begins, however long it took
        assert!(job.animations_loaded().is_some());
        assert!(!job.awaits_animations());
        assert!(job.frame_due(late));
        assert!(matches!(job.plan(late), Step::Film { n: 0, time: 0.0, .. }));
        // the titles still to be drawn: it waits for both
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        job.wait_for_titles(limit);
        job.wait_for_animations(limit);
        job.animations_loaded();
        assert!(matches!(job.plan(late), Step::Window { .. }));
        // never loaded: the film begins at the limit
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        job.wait_for_animations(limit);
        assert!(matches!(job.plan(job.started + limit / 2), Step::Window { .. }));
        assert!(matches!(job.plan(job.started + limit), Step::Film { n: 0, .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_frame_waits_for_its_titles_but_not_for_good() {
        let root = std::env::temp_dir().join(format!("aurora-render-titles-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let limit = Duration::from_secs(5);
        // no title: the film begins with the first frame
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        assert_eq!(job.titles_drawn(), None);
        assert!(matches!(job.plan(job.started), Step::Film { n: 0, .. }));
        // titles to draw: the window's frames, the world held at the start
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        job.wait_for_titles(limit);
        let start = job.started;
        for ms in [0, 10, 400, 4999] {
            assert_eq!(job.plan(start + Duration::from_millis(ms)), Step::Window { time: 0.0 });
            assert_eq!(job.dt(), 0.0);
            let hold = job.hold();
            assert!(hold.later && hold.at == base);
        }
        // drawn: the film's first frame is the next one
        assert!(job.titles_drawn().is_some());
        assert_eq!(
            job.plan(start + Duration::from_secs(5)),
            Step::Film {
                n: 0,
                time: 0.0,
                shutter: None
            }
        );
        // drawn before a frame was held back: no wait
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        job.wait_for_titles(limit);
        assert_eq!(job.titles_drawn(), None);
        assert!(matches!(job.plan(job.started), Step::Film { n: 0, .. }));
        // never drawn: the film goes on without them
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        job.wait_for_titles(limit);
        let start = job.started;
        assert!(matches!(job.plan(start), Step::Window { .. }));
        assert!(matches!(job.plan(start + limit), Step::Window { .. } | Step::Film { n: 0, .. }));
        assert_eq!(job.titles_until, None);
        assert!(matches!(job.plan(start + limit), Step::Film { n: 0, .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_render_told_to_wait_draws_the_frame_it_began_whole() {
        let root = std::env::temp_dir().join(format!("aurora-render-wait-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 4);
        let late = job.started;
        assert!(matches!(job.plan(late), Step::Film { n: 0, .. }));
        job.asked(0);
        // short of memory after the first of four sub-frames
        job.waits = true;
        for sub in 1..4 {
            let Step::Film { n: 0, shutter, .. } = job.plan(late) else {
                panic!("sub-frame {sub} of the frame begun");
            };
            assert_eq!(shutter.map(|s| s.index), Some(sub));
            job.asked(0);
        }
        assert!(matches!(job.plan(late), Step::Window { .. }), "no other frame is begun");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_render_that_waits_has_no_frame_due() {
        let root = std::env::temp_dir().join(format!("aurora-render-wait-due-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 2);
        let late = job.started;
        assert!(job.frame_due(late));
        job.asked(0);
        // the frame begun is drawn whole, then the user's limit holds the
        // window's frames until the wait is over
        job.waits = true;
        assert!(job.frame_due(late));
        job.asked(0);
        assert!(!job.frame_due(late));
        job.waits = false;
        assert!(job.frame_due(late));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_frame_drawn_again_starts_at_its_first_sub_frame() {
        let root = std::env::temp_dir().join(format!("aurora-render-again-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 4);
        let late = job.started;
        let index = |step| match step {
            Step::Film { n, shutter: Some(s), .. } => (n, s.index),
            other => panic!("{other:?}"),
        };
        for sub in 0..2 {
            assert_eq!(index(job.plan(late)), (0, sub));
            job.asked(0);
        }
        // behind, its textures gone: nothing more of it is drawn meanwhile
        job.draw_again();
        job.waits = true;
        assert!(matches!(job.plan(late), Step::Window { .. }));
        job.waits = false;
        for sub in 0..4 {
            assert_eq!(index(job.plan(late)), (0, sub));
            assert!(job.dt() >= 0.0, "the world never steps back");
            job.asked(0);
        }
        assert_eq!(index(job.plan(late)), (1, 0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_frame_drawn_again_does_not_step_the_world_twice() {
        let root = std::env::temp_dir().join(format!("aurora-render-again-dt-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        // the time stepped by two frames, the first begun again after `begun`
        // of its four sub-frames
        let stepped = |begun: u32| {
            let mut job = png_job(&root, Schedule::new(1.0, 10), base).with_shutter(0.05, 4);
            let late = job.started;
            let mut sum = 0.0;
            let mut film = |job: &mut RenderJob, n: u64, count: u32| {
                for _ in 0..count {
                    assert!(matches!(job.plan(late), Step::Film { n: planned, .. } if planned == n));
                    sum += job.dt();
                    job.asked(n);
                }
            };
            film(&mut job, 0, begun);
            job.draw_again();
            film(&mut job, 0, 4);
            film(&mut job, 1, 4);
            sum
        };
        let whole = stepped(0);
        for begun in 1..4 {
            assert!(
                (stepped(begun) - whole).abs() < 1e-6,
                "{begun} sub-frames: {} for {whole}",
                stepped(begun)
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_networks_events_come_in_while_a_render_waits() {
        let root = std::env::temp_dir().join(format!("aurora-render-events-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(1.0, 10), base);
        let start = job.started;
        assert!(matches!(job.plan(start), Step::Film { n: 0, .. }));
        job.asked(0);
        assert!(matches!(job.plan(start), Step::Film { n: 1, .. }));
        job.asked(1);
        // two on their way: the window's frame between them holds the events
        assert!(matches!(job.plan(start), Step::Window { .. }));
        let between = job.hold();
        assert!(between.later);
        // behind with its textures gone, for an hour: they come in at every
        // frame, and the world shows the instant it had
        job.waits = true;
        for s in [1, 60, 3600] {
            assert!(matches!(job.plan(start + Duration::from_secs(s)), Step::Window { .. }));
            let hold = job.hold();
            assert!(!hold.later, "after {s} s");
            assert_eq!((hold.at, hold.clock, job.dt()), (between.at, between.clock, 0.0));
        }
        job.waits = false;
        assert!(matches!(job.plan(start), Step::Window { .. }));
        assert!(job.hold().later);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_window_is_drawn_between_film_frames_to_keep_the_interface_alive() {
        let root = std::env::temp_dir().join(format!("aurora-render-window-{}", std::process::id()));
        let base = Instant::now() - Duration::from_secs(60);
        let mut job = png_job(&root, Schedule::new(100.0, 30), base);
        let start = job.started;
        let mut window = 0;
        for i in 0..200u64 {
            let now = start + Duration::from_millis(i * 10);
            match job.plan(now) {
                Step::Film { n, .. } => {
                    let tag = job.asked(n);
                    job.answer(tag, Some((2, 2, vec![0; 16]))).expect("drawn");
                }
                Step::Window { .. } => window += 1,
            }
            let _ = job.feed();
        }
        // two seconds: at least one window frame every quarter second
        assert!(window >= 7, "{window} window frames");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_card_too_slow_for_a_window_frame_in_time_still_draws_the_film() {
        // each frame of the viewer takes longer than the window may wait
        for frame in [WINDOW_EVERY, WINDOW_EVERY * 4] {
            let root = std::env::temp_dir().join(format!("aurora-render-slow-{}-{}", frame.as_millis(), std::process::id()));
            let base = Instant::now() - Duration::from_secs(60);
            let mut job = png_job(&root, Schedule::new(1.0, 10), base);
            let start = job.started;
            let (mut film, mut window) = (0, 0);
            for i in 0..40 {
                match job.plan(start + frame * i) {
                    Step::Film { n, .. } => {
                        assert_eq!(n, film, "each frame once, in order");
                        film += 1;
                        let tag = job.asked(n);
                        job.answer(tag, Some((2, 2, vec![0; 16]))).expect("drawn");
                    }
                    // (after the last film frame only the window is drawn)
                    Step::Window { .. } => window += u64::from(film < job.schedule.count()),
                }
                let deadline = Instant::now() + Duration::from_secs(5);
                while !job.backlog.is_empty() && Instant::now() < deadline {
                    let _ = job.feed();
                    std::thread::yield_now();
                }
            }
            assert_eq!(film, job.schedule.count(), "{frame:?} a frame: {window} window frames");
            assert!(window >= film - 1, "the interface keeps its turn: {window} window frames");
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
