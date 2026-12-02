//! Video recording directly from the Photo window (`Ctrl+Shift+S`), decoupled
//! from the Director.
//!
//! Captures the live 3D view with all active Photo filters (Looks), lighting,
//! depth of field, isolation/cutout, and HUD settings applied. Uses GPU-side
//! crop and bilinear downscale (`aurora_render::FilmTarget`) together with
//! non-blocking async readback and GPU hardware encoders (`recorder.rs`) so
//! recording stays smooth even on 4K/8K viewports.

use super::App;
use crate::film_sound::{self, SoundWriter};
use crate::recorder::{self, Finishing, Pace, Recording, Sink, Tool};
use aurora_render::{FilmRequest, FilmTarget, Renderer};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Tag bit distinguishing Photo-window video frames from Director frames
/// (`director_render::RENDER_TAG` uses bit 63, Director live uses neither).
pub const PHOTO_VIDEO_TAG: u64 = 1 << 62;

/// Status of the ffmpeg probe for the Photo window's recorder.
#[derive(Default)]
pub(super) enum Ffmpeg {
    #[default]
    Unknown,
    Asking(Receiver<Option<Tool>>),
    Missing,
    Ready(Tool),
}

struct SoundToMux {
    sound: film_sound::Stopped,
    encoder: &'static str,
    ffmpeg: PathBuf,
    fps: u32,
}

struct Countdown {
    started: Instant,
    seconds: u8,
}

impl Countdown {
    fn remaining(&self, now: Instant) -> f32 {
        (f32::from(self.seconds) - now.saturating_duration_since(self.started).as_secs_f32()).max(0.0)
    }

    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= Duration::from_secs(u64::from(self.seconds))
    }
}

/// Active live recording session started from the Photo window.
struct Active {
    recording: Recording,
    /// GPU crop + downscale target locked for the duration of the recording.
    target: FilmTarget,
    /// Window size when recording started; a resize stops cleanly.
    window: (u32, u32),
    /// Active ffmpeg encoder name (e.g. "h264_nvenc", "libx264").
    encoder: &'static str,
    /// Pending GPU readback tag and capture timestamp (at most 1 in flight).
    asked: Option<(u64, Instant)>,
}

/// Photo-window video recording state held inside `Snapshots`.
#[derive(Default)]
pub(super) struct PhotoVideo {
    pub(super) ffmpeg: Ffmpeg,
    /// File dialog asking the user to pick an ffmpeg executable.
    ffmpeg_dialog: Option<Receiver<Option<PathBuf>>>,
    /// Pending start request: `Some(true)` = immediate (skip countdown), `Some(false)` = honour countdown.
    start_request: Option<bool>,
    /// Active countdown before recording begins.
    countdown: Option<Countdown>,
    /// Active recording session.
    active: Option<Active>,
    /// Encoder finishing the video file after recording stops.
    finishing: Option<Finishing>,
    /// Live sound writer while recording.
    sound: Option<(SoundWriter, &'static str, PathBuf, u32)>,
    /// Sound waiting for the video file to finish before muxing.
    to_mux: Option<SoundToMux>,
    /// Background thread muxing video + audio.
    muxing: Option<Receiver<film_sound::Muxed>>,
    /// Last completed recording outcome (saved path or error message).
    pub(super) last: Option<Result<PathBuf, String>>,
    next_tag: u64,
}

impl PhotoVideo {
    pub(super) fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn is_countdown(&self) -> bool {
        self.countdown.is_some()
    }

    pub(super) fn is_finishing(&self) -> bool {
        self.finishing.is_some() || self.to_mux.is_some() || self.muxing.is_some()
    }
}

fn probe_ffmpeg(chosen: Option<PathBuf>) -> Receiver<Option<Tool>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("aurora-photo-ffmpeg".into())
        .spawn(move || {
            let path = chosen.or_else(|| std::env::var_os("PATH").and_then(|p| recorder::find_on_path(&p)));
            let tool = path.and_then(|p| match Tool::probe(&p) {
                Ok(tool) => Some(tool),
                Err(why) => {
                    log::warn!("photo video: ffmpeg probe failed ({why})");
                    None
                }
            });
            let _ = tx.send(tool);
        })
        .ok();
    rx
}

impl App {
    /// Ensure ffmpeg has been probed (called lazily when Video mode is opened
    /// or hold-to-record is triggered).
    pub(super) fn photo_video_ensure_ffmpeg(&mut self) {
        if matches!(self.snapshots.video.ffmpeg, Ffmpeg::Unknown) {
            let chosen = self
                .settings
                .snapshot
                .video
                .ffmpeg
                .clone()
                .or_else(|| self.settings.director_record.ffmpeg.clone());
            self.snapshots.video.ffmpeg = Ffmpeg::Asking(probe_ffmpeg(chosen));
        }
    }

    /// Open a file picker to let the user locate `ffmpeg`.
    pub(super) fn photo_video_choose_ffmpeg(&mut self) {
        if self.snapshots.video.ffmpeg_dialog.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("aurora-photo-ffmpeg-pick".into())
            .spawn(move || {
                let mut dialog = rfd::FileDialog::new();
                #[cfg(windows)]
                {
                    dialog = dialog.add_filter("ffmpeg", &["exe"]);
                }
                let _ = tx.send(dialog.pick_file());
            })
            .ok();
        self.snapshots.video.ffmpeg_dialog = Some(rx);
    }

    /// Toggle recording from the Photo window's Video shutter button.
    pub(super) fn photo_video_toggle(&mut self) {
        if self.snapshots.video.is_recording() || self.snapshots.video.is_countdown() {
            self.photo_video_stop();
        } else {
            self.photo_video_request_start(false);
        }
    }

    /// Request recording start (`immediate == true` bypasses countdown, e.g.
    /// press-and-hold shutter).
    pub(super) fn photo_video_request_start(&mut self, immediate: bool) {
        self.photo_video_ensure_ffmpeg();
        if self.snapshots.video.is_recording() || self.snapshots.video.is_finishing() {
            return;
        }
        if self.snapshots.video.is_countdown() {
            return;
        }
        if !immediate {
            let secs = self.settings.snapshot.video.countdown_secs();
            if secs > 0 {
                self.snapshots.video.countdown = Some(Countdown {
                    started: Instant::now(),
                    seconds: secs,
                });
                self.snapshots.video.last = None;
                return;
            }
        }
        self.snapshots.video.start_request = Some(immediate);
    }

    /// Stop recording (or cancel an active countdown).
    pub(super) fn photo_video_stop(&mut self) {
        self.snapshots.video.start_request = None;
        if self.snapshots.video.countdown.take().is_some() {
            return;
        }
        self.photo_video_sound_end();
        if let Some(active) = self.snapshots.video.active.take() {
            if active.recording.skipped > 0 {
                log::info!("photo video: {} frames repeated while encoder was busy", active.recording.skipped);
            }
            let finishing = active.recording.finish();
            log::info!("photo video: recording ended, {} frames to finish", finishing.frames);
            self.snapshots.video.finishing = Some(finishing);
        }
    }

    fn photo_video_start_now(&mut self, window: (u32, u32)) {
        if self.snapshots.video.is_recording() || self.snapshots.video.is_finishing() {
            return;
        }
        let Ffmpeg::Ready(tool) = &self.snapshots.video.ffmpeg else {
            self.snapshots.video.last = Some(Err(aurora_i18n::tr!("photo-video-no-ffmpeg").to_owned()));
            return;
        };
        let opts = self.settings.snapshot.video.clone();
        let format = opts.format;
        let fps = opts.rate();
        let (crop, output) = opts.target_for(window, self.settings.snapshot.aspect);
        let Some(encoder) = tool.encoder_for_size(format, output) else {
            self.snapshots.video.last = Some(Err(aurora_i18n::tr!("director-record-no-encoder").to_owned()));
            return;
        };
        let folder = recorder::default_folder();
        if let Err(e) = std::fs::create_dir_all(&folder) {
            self.snapshots.video.last = Some(Err(format!("{}: {e}", folder.display())));
            return;
        }
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
        let out = recorder::free_path(&folder, &stamp, format);
        let sound = (self.audio_engine.is_some() && !opts.sound_channels().is_empty())
            .then(|| tool.audio_encoder(format))
            .flatten()
            .map(|enc| (enc, tool.path.clone()));
        let picture_path = if sound.is_some() {
            film_sound::picture_path(&out)
        } else {
            out.clone()
        };
        // Frames arrive already cropped & scaled by the GPU to `output`.
        let whole = [output.0, output.1, 0, 0];
        let args = recorder::arguments(encoder, format, opts.quality, output, whole, fps, &picture_path);
        let sink = Sink::Ffmpeg(tool.path.clone(), args);
        log::info!(
            "photo video: recording {}x{} (crop {:?} from {}x{}) at {fps} fps using {encoder} to {}",
            output.0,
            output.1,
            crop,
            window.0,
            window.1,
            out.display(),
        );
        self.snapshots.video.last = None;
        let recording = if sound.is_some() {
            Recording::start_with(sink, output, Pace::uncapped(fps), out.clone())
        } else {
            Recording::start(sink, output, fps, out.clone())
        };
        self.snapshots.video.active = Some(Active {
            recording,
            target: FilmTarget { crop, output },
            window,
            encoder,
            asked: None,
        });
        if let Some((audio_enc, ffmpeg_path)) = sound {
            self.photo_video_sound_begin(audio_enc, ffmpeg_path, &out, fps);
        }
    }

    fn photo_video_sound_begin(&mut self, encoder: &'static str, ffmpeg: PathBuf, out: &std::path::Path, fps: u32) {
        let Some(engine) = &self.audio_engine else {
            return;
        };
        let channels = self.settings.snapshot.video.sound_channels();
        let tap = engine.start_recording(&channels);
        log::info!("photo video: recording sound ({channels:?}) with {encoder}");
        let writer = SoundWriter::start(tap, film_sound::sound_path(out));
        self.snapshots.video.sound = Some((writer, encoder, ffmpeg, fps));
    }

    fn photo_video_sound_end(&mut self) {
        let Some((writer, encoder, ffmpeg, fps)) = self.snapshots.video.sound.take() else {
            return;
        };
        if let Some(engine) = &self.audio_engine {
            engine.stop_recording();
        }
        self.snapshots.video.to_mux = Some(SoundToMux {
            sound: writer.stop(),
            encoder,
            ffmpeg,
            fps,
        });
    }

    fn photo_video_finish_done(&mut self, done: Result<(PathBuf, u64), String>) {
        let Some(sound) = self.snapshots.video.to_mux.take() else {
            self.snapshots.video.last = Some(done.map(|(file, _)| file));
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
                self.snapshots.video.muxing = Some(rx);
            }
            Err(why) => {
                std::thread::spawn(move || {
                    if let Ok((path, _)) = sound.sound.join() {
                        let _ = std::fs::remove_file(path);
                    }
                });
                self.snapshots.video.last = Some(Err(why));
            }
        }
    }

    /// Poll background tasks, advance countdown, and submit a GPU film frame
    /// request whenever the next frame is due.
    pub(super) fn photo_video_frame(&mut self, renderer: &mut Renderer) {
        // 1. Poll ffmpeg file picker
        if let Some(rx) = &self.snapshots.video.ffmpeg_dialog {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.snapshots.video.ffmpeg_dialog = None;
                    self.settings.snapshot.video.ffmpeg = Some(path.clone());
                    self.settings.save();
                    self.snapshots.video.ffmpeg = Ffmpeg::Asking(probe_ffmpeg(Some(path)));
                }
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    self.snapshots.video.ffmpeg_dialog = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        // 2. Poll ffmpeg probe
        if let Ffmpeg::Asking(rx) = &self.snapshots.video.ffmpeg {
            match rx.try_recv() {
                Ok(Some(tool)) => self.snapshots.video.ffmpeg = Ffmpeg::Ready(tool),
                Ok(None) | Err(TryRecvError::Disconnected) => self.snapshots.video.ffmpeg = Ffmpeg::Missing,
                Err(TryRecvError::Empty) => {}
            }
        }

        // 3. Poll finishing video encoder
        if let Some(done) = self.snapshots.video.finishing.as_mut().and_then(Finishing::done) {
            self.snapshots.video.finishing = None;
            match &done {
                Ok((file, frames)) => log::info!("photo video: {frames} frames written to {}", file.display()),
                Err(why) => log::warn!("photo video: could not write video ({why})"),
            }
            self.photo_video_finish_done(done);
        }

        // 4. Poll audio muxing
        if let Some(rx) = &self.snapshots.video.muxing {
            match rx.try_recv() {
                Ok(muxed) => {
                    self.snapshots.video.muxing = None;
                    match &muxed.sound {
                        Ok(()) => log::info!("photo video: film with sound written to {}", muxed.file.display()),
                        Err(why) => log::warn!("photo video: sound could not be muxed ({why}), keeping picture"),
                    }
                    self.snapshots.video.last = Some(Ok(muxed.file));
                }
                Err(TryRecvError::Disconnected) => {
                    self.snapshots.video.muxing = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        // 5. Advance countdown
        let now = Instant::now();
        if let Some(cd) = &self.snapshots.video.countdown {
            if !self.panels.snapshot {
                self.snapshots.video.countdown = None;
            } else if cd.done(now) {
                self.snapshots.video.countdown = None;
                self.snapshots.video.start_request = Some(true);
            }
        }

        // 6. Start recording if requested (wait until ffmpeg probe finishes if still asking)
        if self.snapshots.video.start_request.is_some() && !matches!(self.snapshots.video.ffmpeg, Ffmpeg::Asking(_)) {
            self.snapshots.video.start_request = None;
            let window = renderer.size();
            self.photo_video_start_now(window);
            return;
        }

        // 7. Submit next frame if recording and due
        let window = renderer.size();
        let should_stop = self
            .snapshots
            .video
            .active
            .as_ref()
            .is_some_and(|a| a.recording.failed() || a.window != window || !self.panels.snapshot);
        if should_stop {
            self.photo_video_stop();
            return;
        }

        let Some(active) = &mut self.snapshots.video.active else {
            return;
        };
        let free = !renderer.capture_scene
            && !renderer.capture_request
            && renderer.snapshot_request.is_none()
            && renderer.film_request.is_none()
            && !self.scene_capture_pending
            && self.inventory_images.capturing.is_none();
        if free && active.asked.is_none() && active.recording.wants_frame(now) {
            let tag = PHOTO_VIDEO_TAG | (self.snapshots.video.next_tag & !(PHOTO_VIDEO_TAG | crate::director_render::RENDER_TAG));
            self.snapshots.video.next_tag = self.snapshots.video.next_tag.wrapping_add(1);
            renderer.film_request = Some(FilmRequest {
                tag,
                size: None,
                huds: self.settings.snapshot.huds,
                shutter: None,
                target: Some(active.target),
            });
            active.asked = Some((tag, now));
        }
    }

    /// Harvest async GPU readback frames belonging to Photo-window video
    /// recording without touching Director frames.
    pub(super) fn photo_video_recorded(&mut self, renderer: &mut Renderer) {
        if renderer.films.is_empty() {
            return;
        }
        let mut ours = Vec::new();
        let mut rest = Vec::new();
        for film in std::mem::take(&mut renderer.films) {
            if film.tag & PHOTO_VIDEO_TAG != 0 {
                ours.push(film);
            } else {
                rest.push(film);
            }
        }
        renderer.films = rest;

        for film in ours {
            let Some(active) = &mut self.snapshots.video.active else {
                continue;
            };
            let Some((tag, asked)) = active.asked else {
                continue;
            };
            if tag != film.tag {
                continue;
            }
            active.asked = None;
            let Some((width, height, pixels)) = film.pixels else {
                continue;
            };
            if !active.recording.frame(asked, (width, height), pixels) {
                log::info!("photo video: frame size changed, stopping recording");
                self.photo_video_stop();
                break;
            }
        }
    }

    /// Snapshot of Photo-window video state for `ui::snapshot::View`.
    pub(super) fn photo_video_view(&self, window: (u32, u32)) -> crate::ui::snapshot::VideoView {
        let v = &self.snapshots.video;
        let opts = &self.settings.snapshot.video;
        let (ffmpeg, formats, active_encoder) = match &v.ffmpeg {
            Ffmpeg::Ready(tool) => (
                Some(Some(tool.path.clone())),
                recorder::Format::ALL.map(|f| tool.encoder(f).is_some()),
                tool.encoder(opts.format),
            ),
            Ffmpeg::Missing => (Some(None), [false; recorder::Format::ALL.len()], None),
            Ffmpeg::Unknown | Ffmpeg::Asking(_) => (None, [false; recorder::Format::ALL.len()], None),
        };
        let now = Instant::now();
        let (crop, output) = opts.target_for(window, self.settings.snapshot.aspect);
        crate::ui::snapshot::VideoView {
            ffmpeg,
            formats,
            encoder_badge: v
                .active
                .as_ref()
                .map(|a| recorder::encoder_label(a.encoder))
                .or_else(|| active_encoder.map(recorder::encoder_label)),
            recording: v.active.as_ref().map(|a| a.recording.elapsed(now)),
            skipped: v.active.as_ref().map_or(0, |a| a.recording.skipped),
            countdown: v.countdown.as_ref().map(|c| c.remaining(now)),
            finishing: v.is_finishing(),
            last: v.last.clone(),
            output,
            downscaled: output != (crop[2], crop[3]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_video_tag_never_collides_with_director_render_tag() {
        assert_eq!(PHOTO_VIDEO_TAG & crate::director_render::RENDER_TAG, 0);
        assert_ne!(PHOTO_VIDEO_TAG, 0);
    }

    #[test]
    fn countdown_ticks_down_and_completes() {
        let start = Instant::now();
        let cd = Countdown {
            started: start,
            seconds: 3,
        };
        assert!(!cd.done(start));
        assert!((cd.remaining(start) - 3.0).abs() < 0.01);
        let later = start + Duration::from_secs(3);
        assert!(cd.done(later));
        assert_eq!(cd.remaining(later), 0.0);
    }
}
