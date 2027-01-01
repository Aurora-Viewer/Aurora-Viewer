// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewercamera.cpp, newview/llviewercamera.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, camera FOV limits)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Director in the app (`crate::director`, `ui/director.rs`): the view
//! it takes for a keyframe, the camera it moves to one, the playback that
//! hides the interface and the HUDs, the keys that end it, and its demo.

mod lights;
mod shots;

use super::App;
use crate::camera::track::Pose;
use crate::director::{self, Aim, Director, History, KeyAim, Mode, Target};
use crate::keybinds::Mods;
use crate::recorder::{self, Finishing, Recording, Sink, Tool};
use crate::scene::texture_budget::Film;
use crate::ui;
use crate::ui::director::Action;
use crate::ui::environment::EnvAction;
use aurora_render::Renderer;
use glam::Vec3;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;
use winit::keyboard::{Key, KeyCode};

mod library;

/// "Go to" with the avatar's camera: how far ahead of the keyframe the
/// alt-camera's focus is put, metres.
const GO_TO_FOCUS: f32 = 5.0;

/// The ffmpeg the films are recorded with (`recorder.rs`).
#[derive(Default)]
pub(super) enum Ffmpeg {
    /// Not looked for yet.
    #[default]
    Unknown,
    /// Found, and being asked what it encodes.
    Asking(Receiver<Result<Tool, String>>),
    Ready(Tool),
    /// None on the PATH nor chosen, or the one there did not answer.
    Missing,
}

/// What a thread did with the tracks' files.
enum Filed {
    /// The names of the tracks saved.
    Listed(Vec<String>),
    Saved(String),
    /// A track's file, to be read.
    Loaded(String, Vec<u8>),
    Failed(String),
}

/// The names of the tracks saved in `folder`, sorted.
fn saved_tracks(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .filter_map(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// The Director's track and what the app keeps beside it.
#[derive(Default)]
pub(super) struct DirectorState {
    pub(super) d: Director,
    /// The Filters tab's editor: the photo window's stack, with its own
    /// cards and catalogue state, since both windows can show at once.
    pub(super) looks: ui::looks_editor::LooksUi,
    /// The window's "Free camera" switch (the photo window's free camera,
    /// `App::photo_free_camera`).
    pub(super) free: bool,
    /// What the timeline strip asked for this frame: it is drawn with the
    /// bars, while the skin is borrowed, and the window's turn applies it.
    pub(super) pending: Vec<Action>,
    /// The view angle and the roll the user had when the window opened:
    /// they come back when it closes.
    before: Option<(f32, f32)>,
    /// Where what the view looks at now is this frame (`Director::current_aim`),
    /// smoothed; `None` when it looks at nothing or it is not in sight.
    aim: Option<Vec3>,
    /// The corner of the region the track's positions are relative to
    /// (`follow_region`).
    origin: Option<(u32, u32)>,
    /// Where each target the lock and the keyframes look at is this frame,
    /// smoothed (`director::follow`), each on its own; the ones in sight.
    pub(super) aims: HashMap<Aim, Vec3>,
    /// A target asked for is not in sight.
    lost: bool,
    /// The playback hid the mouse pointer.
    pointer_hidden: bool,
    /// The filters were changed in the Filters tab, not saved yet (saved
    /// once no mouse button is held: a slider's drag is one save).
    looks_unsaved: bool,
    /// The move and turn handles of the selected keyframes' cameras
    /// (`ui::director_drag::key_gizmo`).
    pub(super) gizmo: crate::ik_edit::gizmo::Gizmo,
    pub(super) ffmpeg: Ffmpeg,
    /// The file dialog that chooses an ffmpeg, while it is open.
    choosing: Option<Receiver<Option<PathBuf>>>,
    /// The film being recorded, and whether it is the track's playback
    /// (it ends with it) or the live view (it ends when asked).
    pub(super) recording: Option<(Recording, bool)>,
    /// The film whose file the encoder is finishing.
    finishing: Option<Finishing>,
    /// Record was pressed: start, or stop, with the next frame.
    record_request: bool,
    /// The last film: its file, or why it could not be written.
    pub(super) film: Option<Result<PathBuf, String>>,
    /// The last recording was stopped, the video memory short for too long
    /// (`TextureStreamer::film_stops`): said beside its film.
    pub(super) out_of_memory: bool,
    /// The offline render, the film frames read back, the sound, the
    /// title cards (app/director_render.rs).
    pub(super) films: super::director_render::Films,
    /// The tracks saved for this account (their names), once listed, and
    /// the name typed to save this one under.
    tracks: Option<Vec<String>>,
    track_name: String,
    /// The threads that list, save and load the tracks' files answer here.
    filing: Option<Receiver<Filed>>,
    /// What the last save or load did, or why it failed.
    filed: Option<Result<String, String>>,
    /// The changes of the track, for Ctrl+Z and Ctrl+Y.
    history: History,
    /// The light of the track open in the Studio lights window, and what the
    /// window edited in the last frame (`App::placed_desk`).
    pub(super) light_open: Option<u8>,
    pub(super) desk: super::placed_lights::Desk,
    /// The steps undone and done again so far, and as many as the interface's
    /// own history has let pass (`stepped`).
    steps: u32,
    passed: u32,
    /// The Director has the keyboard (`ui::director::keys`): Delete, Ctrl+Z
    /// and Ctrl+Y are its own.
    keys: bool,
    /// Undo and Redo are its own all the same, after a press in the Studio
    /// lights window (`ui::director::undo_keys`).
    undo_keys: bool,
    demo_done: bool,
    /// The demo's film waits for the ffmpeg found to answer.
    demo_record: bool,
    /// The path taken by hand, the keyframes' animations and their list.
    pub(super) extra: super::director_extra::DirectorExtra,
    /// The saved tracks' library, the montage, the thumbnails and the
    /// ffmpeg pack (`library.rs`).
    library: library::DirectorLibrary,
}

/// What a place measured from the corner `old` gains once it is measured
/// from `new`.
fn moved(old: (u32, u32), new: (u32, u32)) -> Vec3 {
    Vec3::new(
        (f64::from(old.0) - f64::from(new.0)) as f32,
        (f64::from(old.1) - f64::from(new.1)) as f32,
        0.0,
    )
}

impl DirectorState {
    /// Undo the track's last change, or do it again (`redo`).
    fn step(&mut self, redo: bool) {
        self.steps = self.steps.wrapping_add(1);
        if redo {
            self.history.redo(&mut self.d);
        } else {
            self.history.undo(&mut self.d);
        }
    }

    /// What the Studio lights window edits: the light change selected, if the
    /// track's lights are the ones it has (`on`). Not the same after a step: a
    /// handle still held would put back at once what was undone.
    pub(super) fn desk_of(&self, on: bool) -> super::placed_lights::Desk {
        on.then(|| (self.d.light_change(), self.steps))
    }

    /// Whether a step was taken since the last call, once a frame: its key was
    /// the Director's, even if the step took away what made it so (the lights
    /// of the track, with their first change undone).
    pub(super) fn stepped(&mut self) -> bool {
        std::mem::replace(&mut self.passed, self.steps) != self.steps
    }

    /// Each frame in a world: the main region's corner is where positions
    /// are measured from. When it changed, by a border crossing, a teleport
    /// or another login, the track, its steps to undo and the montage move
    /// the other way: the path stays where it was laid in the world, and
    /// that is the place a save writes (`Track::to_file`). A drag of the
    /// keyframes ends there (true: `ui::director_drag::end_drag`), as it
    /// started from the places before.
    #[must_use]
    pub(super) fn follow_region(&mut self, origin: Option<(u32, u32)>) -> bool {
        let Some(new) = origin else { return false };
        let Some(old) = self.origin.replace(new).filter(|old| *old != new) else {
            return false;
        };
        let delta = moved(old, new);
        self.d.track.shift(delta);
        self.history.shift(delta);
        if let Some(player) = &mut self.library.player {
            player.shift(delta);
        }
        for point in self.aim.iter_mut().chain(self.aims.values_mut()) {
            *point += delta;
        }
        self.gizmo.cancel();
        self.library.shift(delta);
        true
    }

    /// A logout: the saved tracks and montages listed are the account's
    /// that leaves. The track being edited stays: it may not be saved.
    pub(super) fn session_ended(&mut self) {
        self.tracks = None;
        self.filing = None;
        self.filed = None;
        self.library.forget_lists();
    }

    /// A film is being made: a live recording, or the offline render. Until
    /// it ends, a window behind another or minimised keeps its frame rate
    /// (`frame_cap`), its drawing (app/busy_pause.rs) and its textures
    /// (`texture_budget::Background::filmed`).
    fn filming(&self) -> bool {
        self.recording.is_some() || self.films.rendering()
    }

    /// The film being recorded ends now: its encoder failed, the track it
    /// films is over, or the window or the session closed (`open`).
    fn recording_over(&self, open: bool) -> bool {
        let playing = matches!(self.d.mode, Mode::Playing { hold: None, .. });
        self.recording
            .as_ref()
            .is_some_and(|(recording, with_track)| recording.failed() || (*with_track && !playing) || !open)
    }

    /// A teleport arrival levelled the camera (`Camera::on_teleport_arrival`):
    /// the roll the window gives back when it closes is level too, or
    /// closing it would tilt the arrived view again.
    pub(super) fn level_roll_on_close(&mut self) {
        if let Some((_, roll)) = self.before.as_mut() {
            *roll = 0.0;
        }
    }
}

impl App {
    /// The track plays: the world alone, the interface out of sight.
    pub(super) fn director_playing(&self) -> bool {
        self.director.d.playing()
    }

    /// The HUDs go with the interface while the track plays, unless RLVa
    /// keeps one shown.
    pub(super) fn director_hides_huds(&self) -> bool {
        (self.director.d.playing() || self.director_filming()) && self.director.d.hide_huds && !self.world.rlva_has_locked_hud()
    }

    /// A film is being recorded, of the track or of the live view: the world
    /// is drawn alone, as while the track plays. The windows stay for the
    /// live view (the film takes the 3D view before them), but the name
    /// tags, the lock's ring, the guides and every other mark laid on the
    /// world are drawn into that view (to be hidden behind what is nearer)
    /// and would be filmed with it.
    pub(super) fn director_filming(&self) -> bool {
        self.director.filming()
    }

    /// What is made of the view, for the memory's rules behind
    /// (`texture_budget::Background::shown_as`).
    pub(super) fn director_film(&self) -> Film {
        if self.director.recording.is_some() {
            Film::Live
        } else if self.director_rendering() {
            Film::Render
        } else {
            Film::None
        }
    }

    /// The film being recorded keeps the transparency of the isolation's
    /// empty background (a format with alpha, or a render's PNG images):
    /// the frames carry it.
    pub(super) fn director_cutout_alpha(&self) -> bool {
        let options = &self.settings.director_record;
        let alpha = options.format.alpha() || (self.director_rendering() && options.png);
        self.director_filming() && alpha && self.world.photo_isolation.empty_background()
    }

    /// The ffmpeg chosen by hand, else the PATH's, else the project's pack,
    /// asked on a thread what it encodes (it is a program to run: never on
    /// the frame's thread). The PATH is read afresh, the system's and the
    /// user's as they are now (`director_ffmpeg::search_folders`): an ffmpeg
    /// installed while the viewer runs is found by "Look again", without a
    /// restart.
    fn director_find_ffmpeg(&mut self) {
        let pack_only = crate::director_ffmpeg::pack_only();
        let chosen = (!pack_only).then(|| self.settings.director_record.ffmpeg.clone()).flatten();
        if pack_only {
            log::info!("director: AURORA_DIRECTOR_FFMPEG=pack, only the ffmpeg pack is looked for");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let folders = if pack_only {
                Vec::new()
            } else {
                crate::director_ffmpeg::search_folders()
            };
            let found = crate::director_ffmpeg::candidates(chosen, &folders, crate::director_ffmpeg::pack_program());
            let mut answer = Err("no ffmpeg found".to_owned());
            for path in found {
                answer = Tool::probe(&path);
                if answer.is_ok() {
                    break;
                }
            }
            let _ = tx.send(answer);
        });
        self.director.ffmpeg = Ffmpeg::Asking(rx);
    }

    /// The Director's lens while its window is open with its depth of
    /// field on: its f-number, and the distance it is focused at along the
    /// view (the lock's target when one is in sight, else the distance set).
    pub(super) fn director_dof(&self) -> Option<(f32, f32)> {
        if !self.panels.director || !self.in_world() {
            return None;
        }
        let (eye, at) = (self.camera.position, self.camera.target - self.camera.position);
        let distance = match self.director.aim {
            Some(point) => crate::dof::distance_along(eye, at, point),
            None => self.director.d.focus,
        };
        // the keyframes' own lens while the track gives the view
        let (f_number, distance) = crate::director_keys::lens(&self.director.d, self.director.d.dof, distance);
        let f_number = f_number?;
        Some((
            f_number,
            if distance.is_finite() {
                distance.max(0.1)
            } else {
                self.director.d.focus
            },
        ))
    }

    /// The Director's shutter while its window is open with its motion
    /// blur on (°), at the film's frame rate.
    pub(super) fn director_shutter(&self) -> Option<f32> {
        if !self.panels.director || !self.in_world() {
            return None;
        }
        self.director.d.motion_blur
    }

    /// The motion blur of a frame drawn `dt` seconds after the last one:
    /// the Director's shutter while it has one, else the viewer's own.
    pub(super) fn motion_blur_frame(&self, dt: f32) -> Option<aurora_render::MotionBlur> {
        match self.director_shutter() {
            Some(angle) => crate::motion_blur::shutter(angle, self.settings.director_record.rate(), dt),
            None => crate::motion_blur::frame(crate::motion_blur::strength(&self.settings.motion_blur), dt),
        }
    }

    /// The folder of this account's saved tracks.
    fn director_tracks_folder(&self) -> PathBuf {
        crate::settings::account_dir(&self.world.agent_id).join("director")
    }

    /// Run `work` on a thread, its answers taken by `director_tracks_poll`
    /// (one such thread at a time: the last asked replaces the others).
    fn director_file(&mut self, work: impl FnOnce(&std::sync::mpsc::Sender<Filed>) + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || work(&tx));
        self.director.filing = Some(rx);
    }

    /// Save the track under the name typed: a JSON file of the account's
    /// `director` folder, written on a thread, then the list read again.
    fn director_save_track(&mut self) {
        let (Some(stem), Some(origin)) = (crate::camera::track::file_stem(&self.director.track_name), self.world.main_origin()) else {
            self.director.filed = Some(Err(aurora_i18n::tr!("director-track-bad-name").to_owned()));
            return;
        };
        let saved = crate::director_titles::SavedTrack {
            track: self.director.d.track.to_file(origin),
            finish: self.director.d.finish.clone(),
        };
        let bytes = match serde_json::to_vec_pretty(&saved) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.director.filed = Some(Err(e.to_string()));
                return;
            }
        };
        let folder = self.director_tracks_folder();
        self.director_file(move |tx| {
            let path = folder.join(format!("{stem}.json"));
            let written = std::fs::create_dir_all(&folder).and_then(|()| crate::atomic_file::write(&path, &bytes));
            let _ = tx.send(match written {
                Ok(()) => Filed::Saved(stem),
                Err(e) => Filed::Failed(format!("{}: {e}", path.display())),
            });
            let _ = tx.send(Filed::Listed(saved_tracks(&folder)));
        });
    }

    /// Load the saved track at `index` of the list: its file read on a
    /// thread, the track replaced when it comes back.
    fn director_load_track(&mut self, index: usize) {
        let Some(name) = self.director.tracks.as_ref().and_then(|names| names.get(index)).cloned() else {
            return;
        };
        let path = self.director_tracks_folder().join(format!("{name}.json"));
        self.director_file(move |tx| {
            let _ = tx.send(match std::fs::read(&path) {
                Ok(bytes) => Filed::Loaded(name, bytes),
                Err(e) => Filed::Failed(format!("{}: {e}", path.display())),
            });
        });
    }

    /// Each frame: the saved tracks listed once the window opens, and what
    /// the files' threads answered. A loaded file is data from outside: a
    /// track only when it reads as one (`Track::from_file`).
    fn director_tracks_poll(&mut self, open: bool) {
        if open && self.director.tracks.is_none() && self.director.filing.is_none() {
            self.director.tracks = Some(Vec::new());
            let folder = self.director_tracks_folder();
            self.director_file(move |tx| {
                let _ = tx.send(Filed::Listed(saved_tracks(&folder)));
            });
        }
        let Some(answers) = &self.director.filing else {
            return;
        };
        let answer = match answers.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.director.filing = None;
                return;
            }
        };
        match answer {
            Filed::Listed(names) => {
                self.director.tracks = Some(names);
                // each track read again for the library (a save changes one)
                self.director.library.stale = true;
            }
            Filed::Saved(name) => {
                log::info!("director: track saved as {name}");
                self.director.filed = Some(Ok(aurora_i18n::tr!("director-track-saved", name = name.as_str())));
            }
            Filed::Failed(why) => {
                log::warn!("director: track file: {why}");
                self.director.filed = Some(Err(aurora_i18n::tr!("director-track-failed", why = why.as_str())));
            }
            Filed::Loaded(name, bytes) => {
                let older = self.director.d.lock.aim();
                // (the fades and titles beside it, none in an older file)
                let saved = serde_json::from_slice::<crate::director_titles::SavedTrack>(&bytes).ok();
                let track = saved
                    .as_ref()
                    .zip(self.world.main_origin())
                    .and_then(|(saved, origin)| crate::camera::track::Track::from_file(&saved.track, origin, older));
                self.director.filed = Some(match track {
                    Some(track) => {
                        log::info!("director: track {name} loaded, {} keyframes", track.len());
                        self.director.d.load(track);
                        self.director.d.finish = saved.map(|saved| saved.finish.sanitized()).unwrap_or_default();
                        self.director.track_name = name.clone();
                        Ok(aurora_i18n::tr!("director-track-loaded", name = name.as_str()))
                    }
                    None => Err(aurora_i18n::tr!("director-track-failed", why = name.as_str())),
                });
            }
        }
    }

    /// Each frame: the answers of the threads (the ffmpeg asked, the file
    /// dialog, the encoder finishing a film).
    fn director_record_poll(&mut self, open: bool) {
        if open && matches!(self.director.ffmpeg, Ffmpeg::Unknown) {
            self.director_find_ffmpeg();
        }
        if let Ffmpeg::Asking(answer) = &self.director.ffmpeg {
            match answer.try_recv() {
                Ok(Ok(tool)) => {
                    log::info!("director: ffmpeg at {}", tool.path.display());
                    self.director.ffmpeg = Ffmpeg::Ready(tool);
                    self.director.library.ui.look.answered(true);
                }
                Ok(Err(why)) => {
                    log::warn!("director: ffmpeg did not answer ({why})");
                    self.director.ffmpeg = Ffmpeg::Missing;
                    self.director.library.ui.look.answered(false);
                }
                Err(TryRecvError::Disconnected) => {
                    self.director.ffmpeg = Ffmpeg::Missing;
                    self.director.library.ui.look.answered(false);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(dialog) = &self.director.choosing {
            match dialog.try_recv() {
                Ok(picked) => {
                    self.director.choosing = None;
                    if let Some(path) = picked {
                        self.settings.director_record.ffmpeg = Some(path);
                        self.settings.save();
                        self.director.ffmpeg = Ffmpeg::Unknown;
                    }
                }
                Err(TryRecvError::Disconnected) => self.director.choosing = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.director_picture_poll();
    }

    /// The live film's picture finished: its sound is added, or it is the
    /// film.
    fn director_picture_poll(&mut self) {
        if let Some(done) = self.director.finishing.as_mut().and_then(Finishing::done) {
            self.director.finishing = None;
            match &done {
                Ok((file, frames)) => log::info!("director: film of {frames} frames written to {}", file.display()),
                Err(why) => log::warn!("director: the film could not be written ({why})"),
            }
            self.director_film_done(done);
        }
    }

    /// Start a film of frames of `size`: through the ffmpeg found, in the
    /// format chosen, into a new file of the films' folder. With a track to
    /// play, the film is its playback (no start delay: nothing else films);
    /// without one, the live view until Record is pressed again.
    fn director_record_start(&mut self, size: (u32, u32)) {
        let options = self.settings.director_record.clone();
        let (format, fps) = (options.format, options.rate());
        // AURORA_DEMO_DIRECTOR_FILM: the raw frames into that file, no encoder
        let raw = self
            .demo
            .then(|| std::env::var_os("AURORA_DEMO_DIRECTOR_FILM"))
            .flatten()
            .map(PathBuf::from);
        // the sound's encoder and ffmpeg, when the film has sound (film_sound.rs)
        let mut sound = None;
        let (sink, out) = match (raw, &self.director.ffmpeg) {
            (Some(raw), _) => (Sink::Raw(raw.clone()), raw),
            (None, Ffmpeg::Ready(tool)) => {
                let Some(encoder) = tool.encoder(format) else {
                    self.director.film = Some(Err(aurora_i18n::tr!("director-record-no-encoder").to_owned()));
                    return;
                };
                let folder = recorder::default_folder();
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    self.director.film = Some(Err(format!("{}: {e}", folder.display())));
                    return;
                }
                let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
                let out = recorder::free_path(&folder, &stamp, format);
                let crop = recorder::picture(size, self.director.d.format.aspect(), format);
                sound = super::director_render::sound_for(&options, tool, self.audio_engine.is_some()).map(|e| (e, tool.path.clone()));
                // (with sound, the picture alone first; both in `out` at the end)
                let picture = if sound.is_some() {
                    crate::film_sound::picture_path(&out)
                } else {
                    out.clone()
                };
                let args = recorder::arguments(encoder, format, options.quality, size, crop, fps, &picture);
                (Sink::Ffmpeg(tool.path.clone(), args), out)
            }
            _ => return,
        };
        let with_track = self.director.d.can_play() && !self.director_restricted();
        if with_track {
            self.director_play();
            if !self.director.d.playing() {
                return;
            }
            self.director.d.mode = Mode::Playing { wait: 0.0, hold: None };
        }
        log::info!(
            "director: recording {}x{} at {fps} frames a second to {} ({})",
            size.0,
            size.1,
            out.display(),
            if with_track { "the track" } else { "the live view" }
        );
        self.director.film = None;
        self.director.out_of_memory = false;
        // a film with sound owes every frame: its picture lasts its sound
        let film = if sound.is_some() {
            Recording::start_with(sink, size, recorder::Pace::uncapped(fps), out.clone())
        } else {
            Recording::start(sink, size, fps, out.clone())
        };
        self.world.photo_isolation.list_hover = None;
        if self.world.photo_isolation.picking {
            self.world.photo_isolation.set_picking(false);
            self.world.photo_isolation.hover = None;
            self.snapshots.isolate_hover = None;
            self.snapshots.isolate_gen = self.snapshots.isolate_gen.wrapping_add(1);
            self.snapshots.isolate_hover_gen = self.snapshots.isolate_hover_gen.wrapping_add(1);
            if matches!(
                self.snapshots.isolate_point,
                Some((_, super::photo_isolate::Pick::Toggle(_, _) | super::photo_isolate::Pick::Hover(_)))
            ) {
                self.snapshots.isolate_point = None;
            }
        }
        self.director.recording = Some((film, with_track));
        self.director.films.live_begins = true;
        if let Some((encoder, ffmpeg)) = sound {
            self.director_sound_begin(encoder, ffmpeg, &out, fps);
        }
    }

    /// End the film: the encoder finishes its file on its own thread.
    pub(super) fn director_record_stop(&mut self) {
        self.director.films.live_begins = false;
        self.director_sound_end();
        if let Some((recording, _)) = self.director.recording.take() {
            if recording.skipped > 0 {
                log::info!("director: {} frames repeated, the encoder was behind", recording.skipped);
            }
            let finishing = recording.finish();
            log::info!("director: recording ended, {} frames to finish", finishing.frames);
            self.director.finishing = Some(finishing);
        }
    }

    /// The viewer closes: the film or the render under way ends as with its
    /// Stop button. Its files are finished on threads while the rest is
    /// saved (`director_finish_before_exit`).
    pub(super) fn director_end_films(&mut self) {
        self.director_record_stop();
        self.director_render_cancel();
    }

    /// What is finished on threads (the encoder, the sound put with the
    /// picture, or deleted with it) gets up to `limit`. Without it the
    /// process ended under them, and a film with sound stayed in two files.
    pub(super) fn director_finish_before_exit(&mut self, limit: std::time::Duration) {
        let start = Instant::now();
        loop {
            self.director_picture_poll();
            self.director_files_poll();
            if self.director.finishing.is_none() && !self.director_films_finishing() && !self.director_sound_discarding() {
                return;
            }
            if start.elapsed() >= limit {
                log::warn!("director: a film was still being finished at exit");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Before the frame is drawn: Record pressed starts or stops the film;
    /// a film of the track ends with its playback (before the hold on the
    /// last view), any film with the window or the session; and when a frame of the film is
    /// due, this frame's view is asked of the renderer (unless something
    /// else captures it: that frame of the film is then the next one's).
    pub(super) fn director_record_frame(&mut self, renderer: &mut Renderer) {
        self.director_thumbnails(renderer);
        self.director_render_frame(renderer);
        if std::mem::take(&mut self.director.record_request) {
            if self.director.recording.is_some() {
                self.director_record_stop();
            } else if self.director.finishing.is_none() && !self.director_films_finishing() && !self.director_rendering() {
                self.director_record_start(renderer.size());
            }
            // the film's first frame is the next one: this frame was laid
            // out before the recording began (its HUDs, its transparency)
            return;
        }
        if self.director.recording_over(self.panels.director && self.in_world()) {
            self.director_record_stop();
            return;
        }
        if self.director.recording.is_some() && self.scene.textures.film_stops() {
            log::warn!("director: the video memory stays past the driver's budget behind, the recording ends");
            self.director.out_of_memory = true;
            self.director_record_stop();
            // the interface is back, on the tab that says why
            self.director.d.stop();
            ui::director::set_tab(&self.egui_ctx, ui::director::Tab::Output);
            return;
        }
        // (begun as the window comes back from the memory's pause: this frame
        // is still the sky alone, the world is back within a reading of the
        // memory)
        if self.scene.drawing_paused {
            return;
        }
        let Some((recording, _)) = &self.director.recording else {
            return;
        };
        // (a photo's request out holds the film's back: asked now, it would
        // be drawn later than its time, and a second one take its place)
        let free = renderer.snapshot_request.is_none()
            && renderer.film_request.is_none()
            && !renderer.capture_scene
            && !renderer.capture_request
            && !self.scene_capture_pending
            && self.inventory_images.capturing.is_none();
        // (a few frames of the film on their way at a time: read back later,
        // the frame loop does not wait for them)
        let (asked, now) = (&self.director.films.live_asked, Instant::now());
        if free && asked.room() && recording.wants_frame_after(now, asked.last()) {
            let huds = !self.director_hides_huds();
            self.director_film_ask(renderer, huds, now);
        }
    }

    /// After the frame is sent: the views read back go to the film (at the
    /// instant each was asked), and the render goes on
    /// (`director_films_after`). A view of another size (the window was
    /// resized) ends the film: its frames all have one size.
    pub(super) fn director_recorded(&mut self, renderer: &mut Renderer) {
        self.director_films_after(renderer);
    }

    /// The key color (linear RGB) the isolation's empty background shows
    /// while the Director is open: a green screen to film against.
    pub(super) fn director_key_color(&self) -> Option<[f32; 3]> {
        self.director.d.key_color.filter(|_| self.panels.director).map(director::linear)
    }

    /// The track may not take the view: RLVa holds it (`camera_view_held`;
    /// under its other camera rules the track is bounded like the avatar's
    /// view), or the view is a headset's.
    pub(super) fn director_restricted(&self) -> bool {
        self.world.rlva.camera_view_held() || self.vr_camera.is_some()
    }

    /// The current view, as a keyframe keeps it.
    pub(super) fn director_pose(&self) -> Pose {
        Pose::from_view(
            self.camera.position,
            self.camera.forward(),
            self.camera.view_up(),
            self.camera.fov_y,
        )
    }

    /// Each frame, before the camera updates: the view angle and the roll
    /// kept for the window's closing, the playback's clock, and the view the
    /// track takes or gives back.
    pub(super) fn director_frame(&mut self, dt: f32) {
        self.director_demo();
        // (what a frame without the window's turn left behind)
        let pending = std::mem::take(&mut self.director.pending);
        self.director_actions(pending);
        // what the last frame changed in the track is a step to undo, a
        // whole drag one step
        let at_rest = !self.egui_ctx.input(|i| i.pointer.any_down());
        // (a montage puts its shots in the track's place: not a change)
        if !self.director_montage_on() {
            self.director.history.observe(&self.director.d, at_rest);
        }
        let open = self.panels.director && self.in_world();
        match (open, self.director.before) {
            (true, None) => {
                self.director.before = Some((self.settings.camera.fov, self.camera.roll));
                // a save made while it is open, the exit's too, writes the
                // user's own view angle: not the Director's lens, nor the
                // photo mode's when that one is open
                let own = self.settings.photo_fov_before.unwrap_or(self.settings.camera.fov);
                self.settings.director_fov_before = Some(own);
            }
            (false, Some((fov, roll))) => {
                self.director.before = None;
                let fov = self.settings.end_director_fov(fov);
                self.camera.roll = roll;
                if (self.settings.camera.fov - fov).abs() > 1e-6 {
                    self.settings.camera.fov = fov;
                    self.settings.save();
                    log::info!("director: field of view back to {:.1}°", fov.to_degrees());
                }
            }
            _ => {}
        }
        if !open {
            self.director.free = false;
        }
        self.director_record_poll(open);
        self.director_tracks_poll(open);
        self.director_library_frame(open);
        let was = self.director.d.mode;
        if !open || self.world.teleporting || self.director_restricted() {
            self.director.d.stop();
        }
        let before = self.director.d.time;
        self.director.d.tick(dt);
        self.director_extra_frame(open);
        self.director_montage_tick(before, dt);
        self.director_thumbnail_pass(before);
        self.director_render_scrub(open);
        if matches!(was, Mode::Playing { .. }) && !self.director.d.playing() {
            log::info!("director: playback ended at {:.1} s", self.director.d.time);
        }
        // where the targets are, those the live camera and the keyframes
        // look at: each followed smoothly, found again at once after a loss
        let wanted = if open && !self.director_restricted() {
            self.director.d.aims()
        } else {
            Vec::new()
        };
        let smoothing = self.director.d.lock.smoothing;
        let mut found = HashMap::with_capacity(wanted.len());
        for &aim in &wanted {
            if let Some(to) = self.director_target(aim) {
                found.insert(aim, director::follow(self.director.aims.get(&aim).copied(), to, smoothing, dt));
            }
        }
        self.director.lost = found.len() < wanted.len();
        self.director.aim = self.director.d.current_aim().and_then(|aim| found.get(&aim).copied());
        let view = self.director.d.view(|aim| found.get(&aim).copied());
        self.director.d.settle_light();
        self.director.aims = found;
        self.camera.set_track_view(view);
        if open {
            self.director_thumbnail_refresh();
        }
    }

    /// Where a target is now: the joint of the avatar as it was last drawn
    /// (its animation included), or the object's centre. `None` when it is
    /// not in the scene.
    fn director_target(&self, aim: Aim) -> Option<Vec3> {
        let now = Instant::now();
        match aim.target {
            Target::Own => self.scene.joint_world(&self.world, &self.world.agent_id, aim.joint.bone(), now),
            Target::Avatar(id) => self.scene.joint_world(&self.world, &id, aim.joint.bone(), now),
            Target::Object(id) => {
                let index = self.world.objects.index_of_uuid(&id)?;
                crate::scene::Scene::object_transform(&self.world, index, now, 0).map(|(position, ..)| position)
            }
        }
    }

    /// After the camera's update: the live lock turns the user's own camera
    /// to the target, wherever they moved it (`Camera::aim_at`). The track's
    /// view was aimed before it was handed over.
    pub(super) fn director_aim(&mut self) {
        if self.director.d.lock.on
            && self.director.d.mode == Mode::Editing
            && let Some(point) = self.director.aim
        {
            self.camera.aim_at(point);
        }
    }

    /// The mouse pointer goes while the track plays (and comes back with a
    /// question over the picture, or when a camera drag holds it: the hold
    /// shows it again itself when it ends).
    pub(super) fn director_pointer(&mut self, window: &winit::window::Window) {
        if self.cursor_hold.held() {
            self.director.pointer_hidden = false;
            return;
        }
        let hide = self.director.d.playing() && self.director.d.hide_pointer && !self.exit_prompt.open;
        if hide != self.director.pointer_hidden {
            window.set_cursor_visible(!hide);
            self.director.pointer_hidden = hide;
        }
    }

    /// Escape ends a playback or a scrub, or the choosing in the scene the
    /// Director's isolation started; true when it did.
    pub(super) fn director_escape(&mut self) -> bool {
        if self.director_render_cancel() || self.director_extra_escape() {
            return true;
        }
        if self.director.d.mode != Mode::Editing {
            self.director.d.stop();
            return true;
        }
        if self.panels.director && !self.panels.snapshot && self.world.photo_isolation.picking {
            self.world.photo_isolation.set_picking(false);
            return true;
        }
        false
    }

    /// The Director has the keyboard: its window open, no track playing,
    /// and, while a window popped out into its own has the system's focus
    /// (whose keys the viewer's handling also hears), that window being the
    /// Director's; otherwise the last click in the viewer's window on it,
    /// the timeline or a keyframe (`ui::director::keys`).
    /// `from`: the window popped out a key was pressed in (None: the viewer's own),
    /// which the last frame's focus may not show yet.
    fn director_keys_from(&self, from: Option<egui::ViewportId>) -> bool {
        let owns = match from {
            Some(from) => from == crate::outside::viewport(egui::Id::unique(ui::director::WINDOW)),
            None => self.director.keys,
        };
        owns && self.director_takes_keys()
    }

    /// Its window is open, and nothing plays.
    fn director_takes_keys(&self) -> bool {
        self.panels.director && !self.director.d.playing() && !self.director_montage_on()
    }

    /// The Director has Undo and Redo: with the rest of the keyboard, or alone
    /// while the Studio lights window edits the lights of its track, which is
    /// where they are changed.
    pub(super) fn director_has_undo(&self) -> bool {
        let front = crate::outside::front_window(&self.egui_ctx).map(crate::outside::viewport);
        self.director_keys_from(front) || self.director_undo_from(front)
    }

    /// The second half of that, for a key from `from` (`director_keys_from`).
    fn director_undo_from(&self, from: Option<egui::ViewportId>) -> bool {
        let owns = match from {
            Some(from) => from == crate::outside::viewport(egui::Id::unique(ui::viewfinder::placed_lights::WINDOW)),
            None => self.director.undo_keys,
        };
        owns && self.panels.studio_lights && self.track_lights_on() && self.director_takes_keys()
    }

    /// A key while the Director has the keyboard (the last click was on its
    /// timeline, its window or a keyframe in the world) and no field is being
    /// typed in: Delete removes the selected keyframe or light change, Ctrl+Z
    /// undoes the track's last change, Ctrl+Y or Ctrl+Shift+Z does it again;
    /// these two also while the Studio lights window edits a light change
    /// (`director_has_undo`). The letters
    /// are the layout's (Z is not where a QWERTY keyboard has it everywhere).
    /// True when the key was the Director's. `from`: the window popped out
    /// it was pressed in, None for the viewer's own.
    pub(super) fn director_key(&mut self, code: KeyCode, logical: &Key, pressed: bool, mods: Mods, from: Option<egui::ViewportId>) -> bool {
        let keys = self.director_keys_from(from);
        if !keys && !self.director_undo_from(from) {
            return false;
        }
        let letter = |wanted: &str| matches!(logical, Key::Character(text) if text.eq_ignore_ascii_case(wanted));
        let undo = mods.ctrl && !mods.alt && !mods.shift && letter("z");
        let redo = mods.ctrl && !mods.alt && (letter("y") || (mods.shift && letter("z")));
        let selected = !self.director.d.selection().is_empty() || self.director.d.light_change().is_some();
        let delete = keys && code == KeyCode::Delete && !mods.ctrl && !mods.alt && selected;
        if !(undo || redo || delete) {
            return false;
        }
        if pressed {
            if undo || redo {
                self.director.step(redo);
            } else {
                self.director.d.remove_selected();
            }
            ui::director::let_go(&self.egui_ctx);
        }
        // (the release is the Director's too: it must not reach a shortcut)
        true
    }

    /// The live camera and its restrictions, for the window and the strip.
    pub(super) fn director_live(&self) -> ui::director::Live {
        ui::director::Live {
            fov: self.settings.camera.fov,
            roll: self.camera.roll,
            free: self.camera.free().is_some(),
            free_speed: self.snapshots.ui.free.speed,
            // (the lens is the user's under @setcam too, bounded by the fov
            // limits: LLZoomer, LLViewerCamera::setDefaultFOV)
            lens_locked: false,
            restricted: self.director_restricted(),
            focus: self.camera.focus_object_id().is_some(),
            target: self.director.aim,
            lost: self.director.lost,
            can_undo: self.director.history.can_undo(),
            can_redo: self.director.history.can_redo(),
            can_record: matches!(self.director.ffmpeg, Ffmpeg::Ready(_))
                || (self.demo && std::env::var_os("AURORA_DEMO_DIRECTOR_FILM").is_some()),
            recording: self.director.recording.is_some(),
            shots: self.director_shots_here(),
            frozen: self.snapshots.ui.freeze_world,
            lights: self.placed_around(),
        }
    }

    /// The track in the world, with the world's other marks (under the
    /// bars and the windows).
    pub(super) fn director_world(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, projector: &ui::hud::Projector) {
        if !self.panels.director {
            return;
        }
        let mut actions = Vec::new();
        let aspect = self.director.d.picture_aspect(self.camera_aspect());
        ui::director::guides(ctx, p, projector, &self.director.d, self.director.aim);
        // choosing in the scene for the isolation, as the photo mode does
        let (_, hover) = self.photo_isolate_rows();
        let mut chosen = Vec::new();
        ui::director::isolate_picking(ctx, p, &self.world.photo_isolation, hover.as_ref(), &mut chosen);
        for choice in chosen {
            self.photo_isolate_out(choice, ctx.pixels_per_point());
        }
        let restricted = self.director_restricted();
        ui::director::world(
            ctx,
            p,
            projector,
            &mut self.director.d,
            aspect,
            &self.director.aims,
            &mut self.director.gizmo,
            restricted,
            &mut actions,
        );
        self.director_actions(actions);
    }

    /// The window, drawn with Quick preferences: the choices of its
    /// environment block come back for `env_actions`. What the timeline
    /// strip asked for earlier in the frame is applied first.
    pub(super) fn director_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, lighting: &mut bool) -> Vec<EnvAction> {
        let mut env = Vec::new();
        let mut actions = std::mem::take(&mut self.director.pending);
        let live = self.director_live();
        let (rows, _) = self.photo_isolate_rows();
        let mut isolate = Vec::new();
        // The animations a keyframe can start are read from the whole
        // inventory: ~30 ms on an account of 300,000 items, at every change
        // of the inventory (each wear, each folder read). Only the open
        // window lists them.
        if self.panels.director {
            self.director_refresh_choices();
        }
        let (ffmpeg, formats) = match &self.director.ffmpeg {
            Ffmpeg::Ready(tool) => (
                Some(Some(tool.path.as_path())),
                recorder::Format::ALL.map(|format| tool.encoder(format).is_some()),
            ),
            Ffmpeg::Missing => (Some(None), [false; 5]),
            Ffmpeg::Unknown | Ffmpeg::Asking(_) => (None, [false; 5]),
        };
        let (render, films_finishing) = (self.director_render_state(), self.director_films_finishing());
        let mut record_changed = false;
        let mut open = self.panels.director;
        let mut capture_out = Vec::new();
        let (capture, key_rows) = self.director.extra.views(&self.world.inventory, live.restricted, &mut capture_out);
        let looks_before = (
            self.settings.snapshot.looks.clone(),
            self.settings.snapshot.look_settings.clone(),
            self.settings.snapshot.look_favorites.clone(),
        );
        // set again below when a tile is pointed (the tab may not show)
        self.director.looks.hover = None;
        let mut looks_out = Vec::new();
        ui::director::window(
            ctx,
            p,
            &mut open,
            &mut self.director.d,
            &live,
            ui::director::IsolateView {
                isolation: &self.world.photo_isolation,
                rows: &rows,
                capturing_photo: self.snapshots.capturing_photo() || self.capture_360.capturing(),
                out: &mut isolate,
            },
            ui::director::Record {
                options: &mut self.settings.director_record,
                changed: &mut record_changed,
                ffmpeg,
                formats,
                recording: self.director.recording.as_ref().map(|(film, _)| film.elapsed(Instant::now())),
                finishing: self.director.finishing.is_some() || films_finishing,
                last: self
                    .director
                    .film
                    .as_ref()
                    .map(|film| film.as_ref().map(PathBuf::as_path).map_err(String::as_str)),
                out_of_memory: self.director.out_of_memory,
                render,
            },
            ui::director::Tracks {
                name: &mut self.director.track_name,
                saved: self.director.tracks.as_deref().unwrap_or_default(),
                note: self
                    .director
                    .filed
                    .as_ref()
                    .map(|note| note.as_ref().map(String::as_str).map_err(String::as_str)),
                library: &mut self.director.library.ui,
            },
            ui::director::Env {
                ui: &mut self.env_ui,
                view: self.world.eep.local_view(),
                loading: self.world.eep.local_loading(),
                time_of_day: self.panels.time_of_day,
                lighting,
                out: &mut env,
            },
            capture,
            key_rows,
            ui::director::Looks {
                ui: &mut self.director.looks,
                settings: &mut self.settings.snapshot,
                luts: &self.snapshots.ui.lut_names,
                thumbs: &self.snapshots.ui.thumbs,
                out: &mut looks_out,
            },
            &mut actions,
        );
        self.panels.director = open;
        self.director_looks_after(looks_before, looks_out, ctx);
        self.director_capture_actions(capture_out);
        if record_changed {
            self.settings.save();
        }
        self.director_actions(actions);
        self.director_library_actions();
        for choice in isolate {
            self.photo_isolate_out(choice, ctx.pixels_per_point());
        }
        self.director.keys = open && ui::director::keys(ctx, self.director.keys, self.director.d.track.len());
        self.director.undo_keys = open && ui::director::undo_keys(ctx, self.director.undo_keys);
        env
    }

    /// After the window: the Filters tab's changes saved once no mouse
    /// button is held, and what its editor asked (the LUTs' import, removal
    /// and folder), as the Photo window does it.
    fn director_looks_after(
        &mut self,
        before: (
            Vec<crate::snapshot::looks::Layer>,
            std::collections::BTreeMap<String, Vec<f32>>,
            Vec<String>,
        ),
        out: Vec<ui::snapshot::Action>,
        ctx: &egui::Context,
    ) {
        // (a star toggled in the tab is saved too: one list for every editor)
        if before.0 != self.settings.snapshot.looks
            || before.1 != self.settings.snapshot.look_settings
            || before.2 != self.settings.snapshot.look_favorites
        {
            self.director.looks_unsaved = true;
        }
        if self.director.looks_unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.director.looks_unsaved = false;
            self.settings.save();
        }
        for action in out {
            self.photo_lut_action(action, super::snapshot::Asker::Director);
        }
    }

    /// While the track plays: the countdown of its start delay, nothing else.
    pub(super) fn director_playing_ui(&self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let recording = self.director.recording.as_ref().map(|(film, _)| film.elapsed(Instant::now()));
        ui::director::playing(ctx, p, &self.director.d, recording);
    }

    fn director_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::AddKey => {
                    let pose = self.director_pose();
                    match self.director.d.add_key(pose) {
                        Some(index) => {
                            log::info!(
                                "director: keyframe {} at {:.1} s, {:.1?}, {:.0}°",
                                index + 1,
                                self.director.d.time,
                                pose.position,
                                pose.fov.to_degrees()
                            );
                            if let Some(key) = self.director.d.track.keys().get(index).copied() {
                                self.director_thumbnail(&key.pose);
                            }
                        }
                        None => log::info!("director: the track is full"),
                    }
                }
                Action::Update(index) => {
                    let pose = self.director_pose();
                    self.director.d.track.set_pose(index, pose);
                    self.director_key_laid_again(index);
                    if let Some(key) = self.director.d.track.keys().get(index).copied() {
                        self.director_thumbnail(&key.pose);
                    }
                }
                Action::KeyTravel(index, on) => self.director_key_travel(index, on),
                Action::GoTo(index) => {
                    self.director_go_to(index);
                    if let Some(key) = self.director.d.track.keys().get(index).copied() {
                        self.director_thumbnail_go_to(&key.pose);
                    }
                }
                Action::Play => self.director_play(),
                Action::Lens(fov) => self.director_lens(fov),
                Action::Roll(roll) => self.camera.roll = roll,
                Action::Free(on) => self.director.free = on,
                Action::FreeSpeed(speed) => self.snapshots.ui.free.speed = speed,
                Action::LockFocus => self.director_lock_focus(),
                Action::LightChange => self.director_light_change(),
                Action::ShowLights => self.director_show_lights(),
                Action::Record => self.director.record_request = true,
                Action::SaveTrack => self.director_save_track(),
                Action::LoadTrack(index) => self.director_load_track(index),
                Action::ChooseFfmpeg => {
                    if self.director.choosing.is_none() {
                        // (a dialog blocks its thread: not the frame's)
                        let (tx, rx) = std::sync::mpsc::channel();
                        let title = aurora_i18n::tr!("director-record-choose");
                        std::thread::spawn(move || {
                            let _ = tx.send(rfd::FileDialog::new().set_title(title).pick_file());
                        });
                        self.director.choosing = Some(rx);
                    }
                }
                Action::FindFfmpeg => {
                    self.director.library.ui.look.pressed();
                    self.director.ffmpeg = Ffmpeg::Unknown;
                }
                Action::FfmpegSite => ui::chat::open_web_link(&self.egui_ctx, recorder::DOWNLOAD_PAGE),
                Action::Render => self.director_render_request(),
                Action::CancelRender => {
                    self.director_render_cancel();
                }
                Action::RevealFilm => {
                    if let Some(Ok(file)) = &self.director.film {
                        crate::snapshot::gallery::reveal(&recorder::default_folder(), Some(file));
                    }
                }
                Action::Undo => self.director.step(false),
                Action::Redo => self.director.step(true),
                Action::MoveKey(index, pose) => self.director_move_key(index, pose),
                Action::FreezeWorld(on) => self.snapshots.ui.freeze_world = on,
            }
        }
    }

    /// Lock the view on what the camera is focused on (Alt + click): the
    /// avatar it is or belongs to (a worn body is its wearer), else the
    /// object, by its root prim. The lock turns on.
    fn director_lock_focus(&mut self) {
        let Some(focus) = self.camera.focus_object_id() else {
            return;
        };
        let root = self
            .world
            .objects
            .index_of_uuid(&focus)
            .and_then(|index| crate::snapshot::isolate::root_of(&self.world, index));
        let Some((index, id)) = root else {
            return;
        };
        let avatar = self.world.objects.get(index).is_some_and(|object| object.is_avatar());
        self.director.d.lock.target = match (avatar, id == self.world.agent_id) {
            (true, true) => Target::Own,
            (true, false) => Target::Avatar(id),
            (false, _) => Target::Object(id),
        };
        self.director.d.lock.on = !self.director_restricted();
        log::info!(
            "director: view locked on {}",
            match self.director.d.lock.target {
                Target::Own => "our avatar",
                Target::Avatar(_) => "another avatar",
                Target::Object(_) => "an object",
            }
        );
    }

    /// The view angle of the camera (the setting, as its shortcuts change
    /// it), within the window's limits and RLVa's; the user's own comes back
    /// when the Director closes.
    fn director_lens(&mut self, fov: f32) {
        self.world.rlva.user_chose_fov();
        let aspect = self.camera_aspect();
        let limits = self.world.rlva.camera_fov_limits(aspect);
        self.settings.camera.fov = crate::camera::zoom_lens(fov, Some(1.0), aspect, limits);
        if let Some(flight) = &mut self.camera.flycam {
            flight.set_fov(self.settings.camera.fov);
        }
    }

    /// The camera to a keyframe, to look through it or adjust it: the
    /// flycam or the free camera where they fly; else the alt-camera, put
    /// there like the `pstcampos` chat command does. Not while RLVa
    /// restricts the camera.
    fn director_go_to(&mut self, index: usize) {
        let Some(key) = self.director.d.track.keys().get(index).copied() else {
            return;
        };
        self.director.d.select(index);
        if self.director_restricted() {
            return;
        }
        let pose = key.pose;
        if self.camera.mouselook() {
            self.toggle_mouselook();
        }
        if let Some(flight) = &mut self.camera.flycam {
            flight.position = pose.position;
            flight.rotation = pose.rotation;
        } else if let Some(free) = self.camera.free_mut() {
            *free = crate::camera::FreeCamera::from_view(pose.position, pose.position + pose.forward());
        } else {
            self.camera.set_view(
                pose.position,
                pose.position + pose.forward() * GO_TO_FOCUS,
                &mut self.world.agent,
                &self.settings.camera,
            );
        }
        self.camera.roll = pose.roll();
        self.director_lens(pose.fov);
    }

    /// Play the track: mouselook ends, the HUDs are left if they go, and the
    /// interface is no longer drawn (`director_playing`).
    fn director_play(&mut self) {
        if self.director_restricted() || self.director.extra.taking() {
            return;
        }
        if self.camera.mouselook() {
            self.toggle_mouselook();
        }
        if !self.director.d.play() {
            return;
        }
        if self.director.d.hide_huds && !self.world.rlva_has_locked_hud() {
            self.leave_huds();
        }
        log::info!(
            "director: playing {} keyframes, {:.1} s from {:.1} s, start delay {:.1} s",
            self.director.d.track.len(),
            self.director.d.track.duration(),
            self.director.d.time,
            self.director.d.start_delay
        );
    }

    /// AURORA_DEMO_DIRECTOR: once in the world, the window opened on a
    /// track of four keyframes around our avatar; `play` plays it at once,
    /// without a start delay; `lock` locks the view on our avatar's neck,
    /// live and all along the track, its second keyframe on the neck and its
    /// third on the head (targets of their own, kept when the lock goes
    /// off), the fourth's target cleared, in a 2.39:1 frame with the rule
    /// of thirds; `green` shows our avatar alone on a green screen; `orbit`
    /// replaces the track by a shot (`app/director/shots.rs`);
    /// `montage` plays the track then the same track backwards, as a
    /// montage of two shots cut one to the other.
    fn director_demo(&mut self) {
        if !self.demo {
            return;
        }
        if self.director.demo_done {
            self.director_demo_record();
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_DIRECTOR") else {
            self.director.demo_done = true;
            return;
        };
        if self.frame_count < 620 || !matches!(self.screen, super::Screen::World) {
            return;
        }
        self.director.demo_done = true;
        let subject = self.world.agent.position + Vec3::Z * 1.0;
        for (angle, radius, height, fov) in [
            (-2.4_f32, 9.0, 1.0, 1.05),
            (-1.2, 7.0, 2.5, 0.9),
            (0.0, 5.0, 0.6, 0.6),
            (1.3, 8.0, 3.5, 1.0),
        ] {
            let eye = subject + Vec3::new(angle.cos() * radius, angle.sin() * radius, height);
            self.director.d.add_key(Pose::from_view(eye, subject - eye, Vec3::Z, fov));
        }
        self.director.d.select(2);
        ui::widgets::open_floater(&self.egui_ctx, ui::director::WINDOW, &mut self.panels.director);
        log::info!(
            "director demo: {} keyframes over {:.1} s, {:.1} m",
            self.director.d.track.len(),
            self.director.d.track.duration(),
            self.director.d.track.length()
        );
        self.director_lights_demo();
        if mode == "montage" {
            self.director_demo_montage();
        }
        if mode == "play" {
            self.director.d.start_delay = 0.0;
            self.director.d.time = 0.0;
            self.director_play();
        }
        if mode == "lock" {
            let d = &mut self.director.d;
            d.lock.on = true;
            // the first two keyframes on the neck, the third on the head
            // (a target of its own), the fourth not locked
            let own = |joint| {
                KeyAim::On(Aim {
                    target: Target::Own,
                    joint,
                })
            };
            d.track.set_aim(0, own(director::Joint::Neck));
            d.track.set_aim(1, own(director::Joint::Neck));
            d.track.set_aim(2, own(director::Joint::Head));
            d.track.set_aim(3, KeyAim::Free);
            d.format = director::Format::Scope;
            d.thirds = true;
            log::info!("director demo: view locked on our avatar's neck, 2.39:1");
        }
        if mode.starts_with("record") {
            // a second of film, through the ffmpeg found or, with
            // AURORA_DEMO_DIRECTOR_FILM, as raw frames
            self.director.d.track.set_duration(1.0);
            self.director.d.time = 0.0;
            self.settings.director_record.fps = 24;
            if mode == "record-alpha" {
                let isolation = &mut self.world.photo_isolation;
                isolation.set_mode(crate::snapshot::isolate::Mode::Own);
                isolation.set_transparent(true);
                self.settings.director_record.format = recorder::Format::ProResAlpha;
            }
            self.director.demo_record = true;
            log::info!("director demo: recording a second of the track");
        }
        // AURORA_DEMO_DIRECTOR_SHUTTER=<degrees>: the Director's motion blur
        // on at that shutter (its live view, and a render's true shutter)
        if let Some(angle) = std::env::var("AURORA_DEMO_DIRECTOR_SHUTTER")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|a| a.is_finite())
        {
            let range = director::SHUTTER_RANGE;
            self.director.d.motion_blur = Some(angle.clamp(*range.start(), *range.end()));
            log::info!("director demo: motion blur, shutter {angle}°");
        }
        self.director_render_demo(&mode);
        if mode == "green" {
            let isolation = &mut self.world.photo_isolation;
            isolation.set_mode(crate::snapshot::isolate::Mode::Own);
            isolation.set_transparent(true);
            self.director.d.key_color = Some(director::KEY_GREEN);
            log::info!("director demo: our avatar alone on a green screen");
        }
        if mode == "orbit" {
            self.director_shots_demo();
        }
        self.director_extra_demo(&mode);
        // the window opens on the tab that shows what the scenario sets
        let tab = match mode.as_str() {
            "lock" | "orbit" | "capture" => ui::director::Tab::Camera,
            "green" | "titles" => ui::director::Tab::Look,
            "record" | "record-alpha" | "render" => ui::director::Tab::Output,
            "montage" => ui::director::Tab::Library,
            _ => ui::director::Tab::Track,
        };
        ui::director::set_tab(&self.egui_ctx, tab);
    }

    /// The demo's film starts once there is something to write it with: the
    /// raw file at once, the ffmpeg found when it has said what it encodes
    /// (it is asked on a thread when the window opens).
    fn director_demo_record(&mut self) {
        if !self.director.demo_record {
            return;
        }
        let raw = std::env::var_os("AURORA_DEMO_DIRECTOR_FILM").is_some();
        let ready = raw || matches!(self.director.ffmpeg, Ffmpeg::Ready(_));
        let missing = !raw && matches!(self.director.ffmpeg, Ffmpeg::Missing);
        if missing {
            log::warn!("director demo: no ffmpeg to record with");
        }
        if ready || missing {
            self.director.demo_record = false;
            self.director.record_request = ready;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two keyframes and a light, its first change just added.
    fn lit() -> DirectorState {
        use crate::camera::track::Pose;
        use crate::snapshot::placed_lights::PlacedLight;

        let mut state = DirectorState::default();
        for x in [0.0, 6.0] {
            state.d.add_key(Pose::from_view(Vec3::new(x, 0.0, 22.0), Vec3::Y, Vec3::Z, 1.0));
        }
        state.history.observe(&state.d, true);
        state.d.time = 1.0;
        state.d.add_light_change(&[PlacedLight::default()]).expect("room");
        state.history.observe(&state.d, true);
        state
    }

    /// The lights go with the first change undone, and with them what made the
    /// key the Director's: the interface's own history, which hears the same
    /// key in the frame that follows, leaves it alone.
    #[test]
    fn the_key_that_takes_the_lights_away_is_not_heard_twice() {
        let mut state = lit();
        assert!(!state.stepped());
        state.step(false);
        assert!(state.d.track.lights.is_empty());
        assert!(state.stepped(), "the frame that has the same key");
        assert!(!state.stepped(), "and the next is free");
        state.step(true);
        assert!(!state.d.track.lights.is_empty() && state.stepped());
    }

    /// A handle held while a step is undone would put back at once what was
    /// undone, in the same light change.
    #[test]
    fn a_step_lets_go_of_the_light_held() {
        let mut state = lit();
        state.d.track.lights.set_fade(1, 3.0);
        state.history.observe(&state.d, true);
        let (change, desk) = (state.d.light_change(), state.desk_of(true));
        assert_eq!((change, desk), (Some(1), state.desk_of(true)));
        state.step(false);
        assert_eq!(state.d.light_change(), change, "the same one");
        assert_ne!(state.desk_of(true), desk);
        assert_eq!(state.desk_of(false), None, "one's own lights are not the track's");
    }

    #[test]
    fn a_levelled_arrival_levels_the_roll_given_back_on_close() {
        let mut state = DirectorState::default();
        state.level_roll_on_close();
        assert_eq!(state.before, None);
        state.before = Some((1.0, 0.4));
        state.level_roll_on_close();
        assert_eq!(state.before, Some((1.0, 0.0)));
    }

    /// The path stays in its place in the world through a teleport or a
    /// border crossing, and so do its steps to undo.
    #[test]
    fn the_track_stays_in_the_region_it_was_laid_in() {
        use crate::camera::track::Pose;

        let key = |x: f32| Pose::from_view(Vec3::new(x, 0.0, 20.0), Vec3::X, Vec3::Z, 1.0);
        let (here, there) = ((256_000, 256_000), (258_048, 255_744));
        let mut state = DirectorState::default();
        assert!(!state.follow_region(Some(here)));
        for x in [0.0, 10.0] {
            state.history.observe(&state.d, true);
            state.d.add_key(key(x));
        }
        state.history.observe(&state.d, true);
        let saved = state.d.track.to_file(here);
        // no region between two sessions moves nothing
        assert!(!state.follow_region(None));
        assert!(state.follow_region(Some(there)));
        assert_eq!(state.d.track.keys()[1].pose.position, Vec3::new(-2038.0, 256.0, 20.0));
        assert_eq!(state.d.track.to_file(there), saved, "saved from there, the path is still here");
        // the move is no step of its own, and the step before it is moved too
        state.history.observe(&state.d, true);
        assert!(state.history.undo(&mut state.d));
        assert_eq!(state.d.track.len(), 1);
        assert_eq!(state.d.track.keys()[0].pose.position, Vec3::new(-2048.0, 256.0, 20.0));
        assert!(state.history.redo(&mut state.d));
        assert!(state.follow_region(Some(here)));
        assert_eq!(state.d.track.to_file(here), saved);
    }

    /// A montage ended in another region gives the edited track back where
    /// it was laid.
    #[test]
    fn a_montage_follows_the_region_with_the_track_it_kept() {
        use crate::camera::track::{Pose, Track};
        use crate::director_montage::MontagePlayer;

        let track = |x: f32| {
            let mut track = Track::default();
            for i in 0..2 {
                track.append(Pose::from_view(Vec3::new(x + i as f32, 0.0, 20.0), Vec3::X, Vec3::Z, 1.0));
            }
            track
        };
        let mut state = DirectorState::default();
        let _ = state.follow_region(Some((256_000, 256_000)));
        state.d.track = track(100.0);
        state.library.player = MontagePlayer::start(&mut state.d, vec![("A".into(), track(0.0)), ("B".into(), track(20.0))]);
        let _ = state.follow_region(Some((256_256, 256_000)));
        assert_eq!(state.d.track, track(-256.0));
        let player = state.library.player.take().expect("a montage");
        player.finish(&mut state.d);
        assert_eq!(state.d.track, track(-156.0));
    }

    #[test]
    fn a_logout_forgets_the_accounts_lists_but_keeps_the_track() {
        let mut state = DirectorState {
            tracks: Some(vec!["Beach".into()]),
            ..Default::default()
        };
        state.library.ui.montages = vec!["Film".into()];
        state.library.stale = false;
        state.library.ui.busy = true;
        state
            .d
            .add_key(crate::camera::track::Pose::from_view(Vec3::ZERO, Vec3::X, Vec3::Z, 1.0));
        let answers = state.library.answers_to();
        assert!(answers());
        state.session_ended();
        assert!(!answers(), "a file read for the account that left answers no one");
        assert!(state.tracks.is_none() && state.library.ui.montages.is_empty());
        assert!(state.library.stale, "listed again for the next account");
        assert!(!state.library.ui.busy, "its answer will not come");
        assert_eq!(state.d.track.len(), 1);
    }

    #[test]
    fn a_live_film_keeps_full_speed_behind_until_it_stops_or_fails() {
        let settings = |fps_cap| crate::settings::Settings {
            fps_cap,
            fps_limit: 60,
            background_fps_cap: true,
            background_fps_limit: 15,
            ..Default::default()
        };
        // behind another window or minimised, in the world, not timed
        let rate =
            |state: &DirectorState, fps_cap| super::super::frame_cap(&settings(fps_cap), false, false, true, 144.0, state.filming(), None);
        let root = std::env::temp_dir().join(format!("aurora-live-behind-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("folder");
        let film = |sink| Some((Recording::start(sink, (2, 2), 30, root.join("film")), false));
        let mut state = DirectorState::default();
        assert_eq!(rate(&state, false), 15.0);
        assert!(!state.recording_over(false), "no film to end");
        state.recording = film(Sink::Raw(root.join("film")));
        assert_eq!(rate(&state, false), 0.0, "no limit");
        assert_eq!(rate(&state, true), 60.0, "the user's own limit holds");
        assert!(!state.recording_over(true));
        assert!(state.recording_over(false), "the window or the session closed");
        // stopped
        if let Some((recording, _)) = state.recording.take() {
            recording.finish();
        }
        assert_eq!(rate(&state, false), 15.0);
        // a film of the track ends with it
        state.recording = film(Sink::Raw(root.join("track"))).map(|(r, _)| (r, true));
        assert!(state.recording_over(true), "the track does not play");
        // an encoder that is not there: over at the next frames, then stopped
        state.recording = film(Sink::Ffmpeg(root.join("no-such-ffmpeg"), Vec::new()));
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while !state.recording_over(true) && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(state.recording_over(true));
        state.recording = None;
        assert_eq!(rate(&state, false), 15.0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
