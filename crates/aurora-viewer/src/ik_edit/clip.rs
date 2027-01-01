// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsposeranimator.cpp, newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Native animation creation shares IK Edit's pose tools, while keeping its
//! runtime associations separate. Expensive encoding and file dialogs are jobs.
use super::*;
use crate::scene::{anim::BoundAnim, jobs::Jobs};
use aurora_assets::Animation;
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};
mod couple;
pub(super) mod document;
pub(super) mod files;
#[cfg(test)]
mod key_tests;
mod picker;
#[cfg(test)]
mod tests;
mod timeline;
mod together;
mod ui;
use document::{Document, FPS, MAX_FRAME};
pub use files::Prepared;
pub(super) use timeline::WINDOW_ID as TIMELINE_WINDOW;
pub(super) use ui::equal_width;

/// The animation editor's window: its own, narrower than IK contacts'.
pub(super) const WINDOW: &str = "animation-editor";

/// Drafts kept beside the current one. Creating, opening and importing all
/// stop here: a draft is never dropped to make room for another.
pub(super) const MAX_DRAFTS: usize = 15;

#[derive(Clone, Copy)]
pub(super) enum Capture {
    Bone(usize),
    Modified,
    AutoKeyModified,
    Pose,
}

/// The animation editor panel's pages, in tab order. Playback, scrubbing and
/// key navigation live in the timeline window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ClipTab {
    /// The bone picker and the selected bone's pose and track.
    #[default]
    Bone,
    /// Every keyed bone with its switch, priority and interpolation.
    Tracks,
    /// Range, FPS, loop, ease, hand pose and expression.
    Clip,
    /// Which skeleton groups show their handles.
    Display,
}

impl ClipTab {
    pub(super) const ALL: [Self; 4] = [Self::Bone, Self::Tracks, Self::Clip, Self::Display];
}
struct Preview {
    revision: u64,
    start: u32,
    end: u32,
    bound: Arc<BoundAnim>,
}
pub(super) struct TimelineTrack {
    pub bone: usize,
    pub name: String,
    pub enabled: bool,
    pub authored: bool,
    /// The frames of every key, the bone's own row.
    pub keys: Vec<u32>,
    /// The frames of the rotation keys, the bone's Rotation row.
    pub rotation: Vec<u32>,
    /// The frames of the location keys, the bone's Location row.
    pub location: Vec<u32>,
}

impl TimelineTrack {
    /// The keys a row of `channel` shows.
    pub(super) fn keys_of(&self, channel: document::Channel) -> &[u32] {
        match channel {
            document::Channel::Both => &self.keys,
            document::Channel::Rotation => &self.rotation,
            document::Channel::Location => &self.location,
        }
    }
}

fn wave_demo_bones(rig: &Rig) -> Option<[usize; 8]> {
    Some([
        *rig.names.get("mShoulderRight")?,
        *rig.names.get("mElbowRight")?,
        *rig.names.get("mWristRight")?,
        *rig.names.get("mHandIndex1Right")?,
        *rig.names.get("mHandMiddle1Right")?,
        *rig.names.get("mHandRing1Right")?,
        *rig.names.get("mHandPinky1Right")?,
        *rig.names.get("mHandThumb1Right")?,
    ])
}

pub(super) struct State {
    pub active: bool,
    rig: Option<Arc<Rig>>,
    pub(super) document: Option<Arc<Document>>,
    history: Vec<Arc<Document>>,
    /// Where the current document stands among the drafts, so that the list
    /// keeps every draft in its place when another one is opened.
    pub(super) draft_slot: usize,
    undo: Vec<Arc<Document>>,
    redo: Vec<Arc<Document>>,
    clipboard: Vec<document::Keyframe>,
    /// Keys copied from the timeline with their spacing. Only one of the two
    /// clipboards holds something: the last copy wins.
    key_clipboard: Vec<document::CopiedKey>,
    /// The press of a box: Shift or Ctrl went down over the lanes. The box
    /// starts once that press becomes a drag, wherever it began.
    key_box_armed: bool,
    /// The grabbed key's bone and row, the frame it left and the frame
    /// under the pointer.
    drag_key: Option<((usize, document::Channel), u32, u32)>,
    /// The keys picked in the timeline, as (bone, row, frame): a drag of
    /// one of them moves them all, Delete removes them all.
    pub(super) selected_keys: BTreeSet<document::KeyPick>,
    /// A box drawn over the lanes to pick the keys inside it.
    key_box: Option<timeline::KeyBox>,
    /// Presses the timeline's shortcuts acted on, until egui's next pass.
    taken_keys: Vec<(egui::Key, egui::Modifiers)>,
    timeline_zoom: f32,
    timeline_start: u32,
    pub(super) auto_key_pending: bool,
    pub(super) auto_key_retime_from: Option<f32>,
    pub(super) timeline_looping: bool,
    pub(super) timeline_loop_last_key: bool,
    pub(super) timeline_open: bool,
    auto_key_advance_to: Option<u32>,
    hold_source: bool,
    frame: u32,
    cursor: f64,
    playing: bool,
    at: Option<Instant>,
    /// The world holds still: so does the clip.
    held: bool,
    revision: u64,
    timeline_tracks: Option<(u64, Arc<Vec<TimelineTrack>>)>,
    preview_revision: Option<u64>,
    selection_sync: Option<(usize, u64, u64, Option<u64>)>,
    /// When the fields of an edited joint were last read from the pose
    /// (`authoring::sync_authored_selection`).
    pub(super) authored_sync: Option<((usize, u64, u64, Option<u64>, u64), u8)>,
    /// Counts the edits of the pose, for `authored_sync`.
    pub(super) edits: u64,
    building: bool,
    preview: Option<Preview>,
    pub(super) capture: Option<Capture>,
    pub(super) modified: HashSet<usize>,
    /// The joints that follow the selected one (`together`).
    pub(super) together: Vec<usize>,
    pub(super) translations: HashSet<usize>,
    /// What the Key button, K and auto-key record (`document::Keying`).
    pub(super) keying: document::Keying,
    /// The bones whose timeline row shows its rotation and location rows.
    pub(super) expanded: HashSet<usize>,
    clear_after: Option<u64>,
    clear_bones: Vec<usize>,
    saved_goals: Vec<Goal>,
    saved_authoring: authoring::State,
    saved_disabled: Vec<usize>,
    saved_pose_transform: Option<usize>,
    tab: ClipTab,
    picker: picker::Picker,
    /// The panel footer's height, measured each frame: the page above it
    /// scrolls in what is left.
    footer_height: f32,
    export: Option<files::Action>,
    busy: bool,
    error: Option<String>,
    message: Option<String>,
    tx: crossbeam_channel::Sender<files::Output>,
    rx: crossbeam_channel::Receiver<files::Output>,
    pub prepared: Vec<Prepared>,
    /// Couple mode: Person B beside our avatar (`couple`).
    pub(super) couple: Option<couple::Couple>,
    /// The pair a couple save or export writes (`prepare_couple_files`).
    couple_files: Option<files::CoupleFiles>,
    /// "Mirror yourself" pressed, waiting for the mirror to show.
    pub(super) mirror_wanted: Option<std::time::Instant>,
    from_avatar_studio: bool,
    pub(super) return_after_upload: bool,
}
impl Default for State {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            active: false,
            rig: None,
            document: None,
            history: Vec::new(),
            draft_slot: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            clipboard: Vec::new(),
            key_clipboard: Vec::new(),
            key_box_armed: false,
            drag_key: None,
            selected_keys: BTreeSet::new(),
            key_box: None,
            taken_keys: Vec::new(),
            timeline_zoom: 1.0,
            timeline_start: 0,
            auto_key_pending: false,
            auto_key_retime_from: None,
            timeline_looping: false,
            timeline_loop_last_key: false,
            timeline_open: true,
            auto_key_advance_to: None,
            hold_source: false,
            frame: 0,
            cursor: 0.0,
            playing: false,
            at: None,
            held: false,
            revision: 0,
            timeline_tracks: None,
            preview_revision: None,
            selection_sync: None,
            authored_sync: None,
            edits: 0,
            building: false,
            preview: None,
            capture: None,
            modified: HashSet::new(),
            together: Vec::new(),
            translations: HashSet::new(),
            keying: document::Keying::default(),
            expanded: HashSet::new(),
            clear_after: None,
            clear_bones: Vec::new(),
            saved_goals: Vec::new(),
            saved_authoring: authoring::State::default(),
            saved_disabled: Vec::new(),
            saved_pose_transform: None,
            tab: ClipTab::Bone,
            picker: picker::Picker::default(),
            footer_height: 0.0,
            export: None,
            busy: false,
            error: None,
            message: None,
            tx,
            rx,
            prepared: Vec::new(),
            couple: None,
            couple_files: None,
            mirror_wanted: None,
            from_avatar_studio: false,
            return_after_upload: false,
        }
    }
}
impl State {
    /// Location keying is on: joints move freely (`Keying::frees_joints`).
    pub(super) fn frees_joints(&self) -> bool {
        self.active && self.keying.frees_joints()
    }
    pub(super) fn is_playing(&self) -> bool {
        self.playing
    }

    pub(super) fn restrict_pose_transform(&mut self, transform: &mut usize) -> bool {
        if self.active && *transform > 1 {
            self.saved_pose_transform.get_or_insert(*transform);
            *transform = 0;
            true
        } else {
            false
        }
    }
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
        self.message = None;
        if self.clear_after.is_some() {
            self.clear_after = Some(self.revision);
        }
    }
    pub(super) fn timeline_tracks(&mut self) -> Option<Arc<Vec<TimelineTrack>>> {
        if let Some((revision, tracks)) = &self.timeline_tracks
            && *revision == self.revision
        {
            return Some(tracks.clone());
        }
        let document = self.document.as_ref()?;
        let tracks = Arc::new(couple::lanes_of(document));
        self.timeline_tracks = Some((self.revision, tracks.clone()));
        Some(tracks)
    }
    /// Whether `bone` has a key at `frame`, or with `None` whether any track
    /// the user authored has one. A fresh draft seeds every bone with a
    /// hidden rest-pose key at frame 0 (`authored` false): it is not a key
    /// of the frame, but a selected bone's own track still shows it.
    pub(super) fn has_key(&mut self, bone: Option<usize>, frame: u32) -> bool {
        self.timeline_tracks().is_some_and(|tracks| {
            tracks
                .iter()
                .any(|track| bone.map_or(track.authored, |bone| track.bone == bone) && track.keys.binary_search(&frame).is_ok())
        })
    }
    /// A key the user recorded on this bone at this frame. The rest baseline
    /// a fresh draft seeds on every bone is not one: deleting it would leave
    /// the preview without that joint.
    pub(super) fn has_authored_key(&mut self, bone: usize, frame: u32) -> bool {
        self.timeline_tracks().is_some_and(|tracks| {
            tracks
                .iter()
                .any(|track| track.bone == bone && track.authored && track.keys.binary_search(&frame).is_ok())
        })
    }
    fn checkpoint(&mut self) {
        if let Some(document) = self.document.as_ref() {
            self.undo.push(document.clone());
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }
    fn clear_undo_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.drag_key = None;
        self.selected_keys.clear();
        self.key_box = None;
    }
    /// Whether another document would push the current one out of the
    /// drafts. With no current document there is nothing to lose.
    pub(in crate::ik_edit::clip) fn drafts_full(&self) -> bool {
        self.document.is_some() && self.history.len() >= MAX_DRAFTS
    }
    /// Whether a file action can start. Opening a file with the drafts full
    /// is refused before its dialog opens, like creating a draft.
    pub(in crate::ik_edit::clip) fn file_action_allowed(&self, action: files::Action) -> bool {
        !self.busy && !(action.loads() && self.drafts_full())
    }
    /// The queued file action and the document it works on, once per
    /// request. Opening a file needs no document: it is how a first one
    /// arrives. Saving or exporting without one has nothing to do, and
    /// frees the buttons again.
    fn take_file_action(&mut self) -> Option<(files::Action, Option<Arc<Document>>)> {
        let action = self.export.take()?;
        if action.loads() {
            return Some((action, None));
        }
        if self.document.is_none() {
            self.busy = false;
            return None;
        }
        Some((action, self.document.clone()))
    }
    /// The editor stops being Avatar Studio's, unless an upload it prepared
    /// still has to bring it back there.
    pub(super) fn forget_avatar_studio(&mut self) {
        if !self.return_after_upload {
            self.from_avatar_studio = false;
        }
    }
    fn undo(&mut self) -> bool {
        // a key drag belongs to the document it started on
        self.drag_key = None;
        let Some(previous) = self.undo.pop() else { return false };
        if let Some(current) = self.document.replace(previous) {
            self.redo.push(current);
        }
        self.changed();
        true
    }
    fn redo(&mut self) -> bool {
        self.drag_key = None;
        let Some(next) = self.redo.pop() else { return false };
        if let Some(current) = self.document.replace(next) {
            self.undo.push(current);
        }
        self.changed();
        true
    }
    fn seek(&mut self, frame: u32) {
        self.frame = frame.min(MAX_FRAME);
        self.cursor = f64::from(self.frame);
        self.playing = false;
        self.capture = None;
        self.auto_key_pending = false;
        self.auto_key_advance_to = None;
        self.clear_after = None;
        self.modified.clear();
        self.translations.clear();
        self.selection_sync = None;
    }
    pub(super) fn finish_auto_key_on_release(&mut self, pointer_down: bool) {
        if self.auto_key_pending && !pointer_down {
            self.auto_key_pending = false;
            if !self.modified.is_empty() {
                self.capture = Some(Capture::AutoKeyModified);
            }
        }
    }
    /// What `authoring::sync_authored_selection` reads the fields again on.
    pub(super) fn authored_sync_key(&self, bone: usize) -> (usize, u64, u64, Option<u64>, u64) {
        (bone, self.cursor.to_bits(), self.revision, self.preview_revision, self.edits)
    }
    pub(super) fn mark(&mut self, goal: &Goal) {
        self.edits = self.edits.wrapping_add(1);
        self.playing = false;
        self.clear_bones.retain(|b| *b != goal.bone);
        if goal.mode == Mode::Direct {
            self.modified.insert(goal.bone);
            self.translations.insert(goal.bone);
        } else if let Some(path) = self.rig.as_ref().and_then(|r| ik::chain(r, goal.bone, goal.root)) {
            self.modified.extend(path);
        } else {
            self.modified.insert(goal.bone);
        }
        self.auto_key_pending |= self.document.as_ref().is_some_and(|document| document.auto_keyframe);
    }
    /// Keep the document that was current among the drafts, in its place;
    /// the new one comes last.
    pub(super) fn shelve(&mut self, old: Arc<Document>) {
        let at = self.draft_slot.min(self.history.len());
        self.history.insert(at, old);
        self.draft_slot = self.history.len();
    }
    /// Every draft in its place, the current one included (`None`), for
    /// the drafts list.
    pub(super) fn draft_order(&self) -> Vec<Option<usize>> {
        let slot = self.draft_slot.min(self.history.len());
        let mut order: Vec<_> = (0..self.history.len()).map(Some).collect();
        if self.document.is_some() {
            order.insert(slot, None);
        }
        order
    }
    /// Open the draft at `position` of `draft_order`: the others keep their
    /// places, the one that was current included.
    pub(super) fn pick_draft(&mut self, position: usize) -> bool {
        let Some(Some(index)) = self.draft_order().get(position).copied() else {
            return false;
        };
        match self.document.take() {
            Some(current) => {
                let slot = self.draft_slot.min(self.history.len());
                let mut all = std::mem::take(&mut self.history);
                all.insert(slot, current);
                self.document = Some(all.remove(position));
                self.history = all;
            }
            None => self.document = Some(self.history.remove(index)),
        }
        self.draft_slot = position;
        true
    }
    pub(super) fn waiting_source(&self) -> bool {
        self.active && self.hold_source && self.preview_revision != Some(self.revision)
    }
    pub fn sample(&self) -> Vec<ik::animations::Sample> {
        if !self.active || self.waiting_source() {
            return Vec::new();
        }
        self.preview.as_ref().map_or_else(Vec::new, |p| {
            let timeline_fps = self.document.as_ref().map_or(FPS, |document| document.fps as f32);
            vec![couple::sample_at(p, timeline_fps, self.cursor)]
        })
    }
    fn tick(&mut self, jobs: &Jobs, ctx: &egui::Context, rig: Arc<Rig>, skeleton: Option<&aurora_assets::Skeleton>) -> Vec<usize> {
        let mut clear = Vec::new();
        while let Ok(output) = self.rx.try_recv() {
            match output {
                files::Output::Preview {
                    revision,
                    start,
                    end,
                    result,
                } => {
                    self.building = false;
                    if revision == self.revision {
                        self.preview_revision = Some(revision);
                        match result {
                            Ok(bound) => {
                                self.hold_source = false;
                                self.preview = Some(Preview {
                                    revision,
                                    start,
                                    end,
                                    bound,
                                });
                                if self.clear_after == Some(revision) {
                                    clear = std::mem::take(&mut self.clear_bones);
                                    self.clear_after = None;
                                    self.modified.retain(|b| !clear.contains(b));
                                    self.translations.retain(|b| !clear.contains(b));
                                    if let Some(frame) = self.auto_key_advance_to.take() {
                                        self.frame = frame;
                                        self.cursor = f64::from(frame);
                                    }
                                }
                            }
                            Err(key) => self.error = Some(aurora_i18n::text(key).to_owned()),
                        }
                    }
                }
                files::Output::Prepared(value) => {
                    self.busy = false;
                    self.prepared.push(value);
                }
                files::Output::Loaded(document) => {
                    self.busy = false;
                    // The drafts filled while the dialog was open: keep the
                    // current document, never drop it for the loaded one.
                    if self.drafts_full() {
                        self.error = Some(aurora_i18n::text("anim-edit-drafts-full").to_owned());
                        continue;
                    }
                    if let Some(current) = self.document.replace(Arc::new(document)) {
                        self.shelve(current);
                    }
                    self.auto_key_retime_from = None;
                    let start = self.document.as_ref().map_or(0, |document| document.start);
                    self.frame = start;
                    self.cursor = f64::from(start);
                    self.playing = false;
                    self.clear_undo_history();
                    self.changed();
                }
                files::Output::Saved(path) => {
                    self.busy = false;
                    self.message = Some(aurora_i18n::tr!("anim-edit-saved", path = path.display().to_string()).to_string());
                }
                files::Output::Cancelled => self.busy = false,
                files::Output::Failed(error) => {
                    self.busy = false;
                    self.error = Some(error);
                }
            }
        }
        if let Some((action, document)) = self.take_file_action() {
            let import_skeleton = action.needs_skeleton().then(|| skeleton.cloned().map(Arc::new)).flatten();
            let couple = self.couple_files.take();
            files::start(jobs, ctx, self.tx.clone(), document, action, rig.clone(), import_skeleton, couple);
        }
        if let Some(document) = &self.document {
            if !self.building && self.preview_revision != Some(self.revision) {
                self.building = true;
                let revision = self.revision;
                let document = document.clone();
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                let preview_rig = rig.clone();
                jobs.execute(move || {
                    let result = document.preview().map(|a| Arc::new(BoundAnim::bind(a, &preview_rig)));
                    let _ = tx.send(files::Output::Preview {
                        revision,
                        start: document.start,
                        end: document.end,
                        result,
                    });
                    ctx.request_repaint();
                });
            }
            let now = Instant::now();
            let dt = self.at.map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64());
            self.at = Some(now);
            if self.active && self.playing && !self.held {
                (self.cursor, self.playing) =
                    advance_playhead(self.cursor, dt, document, self.timeline_looping, self.timeline_loop_last_key);
                self.frame = (self.cursor.round() as u32).clamp(document.start, document.end);
            }
        }
        clear
    }
}

fn advance_playhead(
    mut cursor: f64,
    elapsed: f64,
    document: &Document,
    timeline_looping: bool,
    timeline_loop_last_key: bool,
) -> (f64, bool) {
    cursor += elapsed * f64::from(document.fps);
    if timeline_looping {
        let start = f64::from(document.start);
        let loop_end = if timeline_loop_last_key {
            document
                .last_authored_keyframe()
                .map_or(document.end, |last| last.saturating_add(1))
        } else {
            document.end
        };
        let end = f64::from(loop_end).max(start + 1.0);
        if end > start && cursor >= end {
            cursor = start + (cursor - end).rem_euclid(end - start);
        }
        (cursor, true)
    } else if cursor >= f64::from(document.end) {
        (f64::from(document.end), false)
    } else {
        (cursor, true)
    }
}

fn next_auto_key_frame(document: &mut Document, frame: u32) -> Option<u32> {
    let step = (document.auto_key_advance_seconds * document.fps as f32).round().max(1.0) as u32;
    let next = frame.saturating_add(step).min(document.max_frame());
    if next <= frame {
        return None;
    }
    if next > document.end {
        document.range(document.start, next);
    }
    Some(next)
}

impl Editor {
    pub(in crate::ik_edit::clip) fn queue_studio_file_action(&mut self, action: files::Action) {
        if action.loads() && self.clip.drafts_full() {
            self.clip.error = Some(aurora_i18n::text("anim-edit-drafts-full").to_owned());
            self.clip.message = None;
            return;
        }
        self.clip.export = Some(action);
        self.clip.busy = true;
        self.clip.error = None;
        self.clip.message = None;
    }

    pub(super) fn studio_clip_undo(&mut self) {
        if self.clip.undo() {
            let frame = self.clip.frame;
            self.clip.seek(frame);
            self.goals.clear();
            self.authoring = authoring::State::default();
        }
    }

    pub(super) fn studio_toggle_clip_playback(&mut self) {
        let Some(document) = self.clip.document.as_ref() else { return };
        let (start, end) = (document.start, document.end);
        self.goals.clear();
        self.authoring = authoring::State::default();
        self.clip.modified.clear();
        self.clip.translations.clear();
        self.clip.clear_after = None;
        self.clip.auto_key_pending = false;
        self.clip.auto_key_advance_to = None;
        self.clip.playing = !self.clip.playing;
        if self.clip.playing && self.clip.cursor >= f64::from(end) {
            self.clip.frame = start;
            self.clip.cursor = f64::from(start);
        }
        self.refresh = true;
    }

    pub(super) fn reset_animation_from_studio(&mut self, world: &World) {
        let rig = &world.avatar_lib.rig;
        let Some(current) = Frame::new(world) else { return };
        let mut document = Document::new();
        let base = Frame {
            model: current.model,
            joints: rig
                .world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
                .iter()
                .map(|joint| current.model * *joint)
                .collect(),
            at: current.at,
        };
        let bones: Vec<_> = (0..rig.len()).collect();
        if let Err(key) = document.record(rig, &base, 0, &bones, &[]) {
            self.clip.error = Some(aurora_i18n::text(key).to_owned());
            return;
        }
        // The rest pose is the hidden baseline of a fresh draft, as in
        // `new_clip`: left authored, every bone would be exported and freeze
        // the whole body over the other animations.
        for track in &mut document.tracks {
            track.authored = false;
        }
        self.clip.drag_key = None;
        self.clip.checkpoint();
        self.clip.document = Some(Arc::new(document));
        self.clip.auto_key_retime_from = None;
        self.clip.changed();
        // Drop the staged pose edits with the keys, as a seek does: left in
        // place, the bones posed by hand would hold their pose over the
        // rest pose the reset just restored.
        self.clip_seek(0);
    }

    pub(super) fn studio_clip_redo(&mut self) {
        if self.clip.redo() {
            let frame = self.clip.frame;
            self.clip.seek(frame);
            self.goals.clear();
            self.authoring = authoring::State::default();
        }
    }

    /// Copy the picked keys when several are picked, else the pose of the
    /// frame, as before multi-key selection: a single picked key is the one
    /// a click on the lanes leaves, and Copy pose must keep working there.
    pub(super) fn studio_copy_clip_keyframe(&mut self) {
        if let Some(document) = &self.clip.document {
            // one key picked on a Rotation or Location row is that key, not
            // the frame's pose: the row is there to take one channel
            let channel_key = self.clip.selected_keys.len() == 1
                && self
                    .clip
                    .selected_keys
                    .first()
                    .is_some_and(|(_, channel, _)| *channel != document::Channel::Both);
            if self.clip.selected_keys.len() > 1 || channel_key {
                self.clip.key_clipboard = document.copy_keys(&self.clip.selected_keys);
                self.clip.clipboard.clear();
            } else {
                self.clip.clipboard = document.copy_keyframe(self.clip.frame);
                self.clip.key_clipboard.clear();
            }
        }
    }

    pub(super) fn has_clip_clipboard(&self) -> bool {
        !self.clip.clipboard.is_empty() || !self.clip.key_clipboard.is_empty()
    }

    /// Paste at the playhead what was copied last: keys keep their spacing
    /// from there and are picked once pasted.
    pub(super) fn studio_paste_clip_keyframe(&mut self) {
        if !self.has_clip_clipboard() {
            return;
        }
        self.clip.checkpoint();
        if let Some(document) = self.clip.document.as_mut() {
            if self.clip.key_clipboard.is_empty() {
                Arc::make_mut(document).paste_keyframe(self.clip.frame, &self.clip.clipboard);
            } else {
                self.clip.selected_keys = Arc::make_mut(document).paste_keys(self.clip.frame, &self.clip.key_clipboard);
                // a key copied from a channel row is picked there: show that row
                self.clip.expanded.extend(
                    self.clip
                        .selected_keys
                        .iter()
                        .filter(|(_, channel, _)| *channel != document::Channel::Both)
                        .map(|(bone, _, _)| *bone),
                );
            }
            self.clip.changed();
        }
    }

    pub(super) fn studio_delete_clip_keyframe(&mut self) {
        self.clip.checkpoint();
        if let Some(document) = self.clip.document.as_mut() {
            Arc::make_mut(document).remove_keyframe(self.clip.frame);
            self.clip.changed();
        }
        self.clip_seek(self.clip.frame);
    }

    /// Whether Delete has picked keys to remove: at least one of them on a
    /// track the user authored (the hidden rest keys of a draft stay).
    pub(super) fn has_deletable_key_selection(&mut self) -> bool {
        let Some(tracks) = self.clip.timeline_tracks() else { return false };
        self.clip.selected_keys.iter().any(|(bone, channel, frame)| {
            tracks
                .iter()
                .any(|track| track.bone == *bone && track.authored && track.keys_of(*channel).binary_search(frame).is_ok())
        })
    }

    /// Delete every picked key in one step of the undo history.
    pub(super) fn studio_delete_selected_keys(&mut self) {
        if !self.has_deletable_key_selection() {
            return;
        }
        self.clip.checkpoint();
        let keys = std::mem::take(&mut self.clip.selected_keys);
        if let Some(document) = self.clip.document.as_mut() {
            Arc::make_mut(document).remove_selected_keys(&keys);
            self.clip.changed();
        }
        self.clip_seek(self.clip.frame);
    }

    pub(super) fn studio_delete_selected_clip_bone_keyframe(&mut self) {
        let Some(bone) = self.selected else { return };
        if !self.clip.has_authored_key(bone, self.clip.frame) {
            return;
        }
        self.clip.checkpoint();
        if let Some(document) = self.clip.document.as_mut() {
            Arc::make_mut(document).remove_track_keyframe(bone, document::Channel::Both, self.clip.frame);
            self.clip.changed();
        }
        // Drop the staged pose edits like a seek does: the avatar then shows
        // the clip without the key instead of holding the deleted pose.
        self.clip_seek(self.clip.frame);
    }

    pub(super) fn open_from_avatar_studio(&mut self, world: &World) {
        self.open = true;
        self.tab = 2;
        self.clip.tab = ClipTab::Bone;
        self.clip.from_avatar_studio = true;
        self.clip.timeline_open = true;
        // The clip editor has its own keyed pose controls. Leaving the Poser
        // session active makes Editor::show return through show_poser before
        // clip capture runs, so manual and automatic keying silently miss edits.
        self.poser.active = false;
        if self.clip.active {
            return;
        }
        if let Some(frame) = Frame::new(world) {
            if self.clip.document.is_some() {
                self.enter_clip(world, &frame);
            } else {
                self.new_clip(world, &frame);
            }
        }
    }

    pub(super) fn wave_demo_from_avatar_studio(&mut self, world: &World) {
        let Some(frame) = Frame::new(world) else { return };
        self.open_from_avatar_studio(world);
        let rig = &world.avatar_lib.rig;
        let Some([shoulder, elbow, wrist, index, middle, ring, pinky, thumb]) = wave_demo_bones(rig) else {
            return;
        };
        let model_rotation = frame.model.to_scale_rotation_translation().1;
        let mut samples = Vec::new();
        for (at, shoulder_angle, elbow_angle, wrist_angle, finger_curl) in [
            (0, 0.0, 0.0, 0.0, 0.0),
            (30, 1.15, -0.25, 0.0, 0.25),
            (60, 1.15, -0.25, 0.65, 0.25),
            (90, 1.15, -0.25, -0.65, 0.25),
            (120, 1.15, -0.25, 0.65, 0.25),
            (150, 0.0, 0.0, 0.0, 0.0),
        ] {
            let mut sample = Frame {
                model: frame.model,
                joints: frame.joints.clone(),
                at: frame.at,
            };
            for (bone, axis, angle) in [
                (shoulder, Vec3::X, shoulder_angle),
                (elbow, Vec3::X, elbow_angle),
                (wrist, Vec3::Z, wrist_angle),
                (index, Vec3::X, -finger_curl),
                (middle, Vec3::X, -finger_curl * 0.9),
                (ring, Vec3::X, -finger_curl * 0.8),
                (pinky, Vec3::X, -finger_curl * 0.7),
                (thumb, Vec3::Y, finger_curl * 0.45),
            ] {
                let (scale, rotation, position) = sample.joints[bone].to_scale_rotation_translation();
                let delta = model_rotation * Quat::from_axis_angle(axis, angle) * model_rotation.inverse();
                sample.joints[bone] = Mat4::from_scale_rotation_translation(scale, delta * rotation, position);
            }
            samples.push((at, sample));
        }
        if let Some(document) = self.clip.document.as_mut() {
            let document = Arc::make_mut(document);
            for (at, sample) in samples {
                let _ = document.record(rig, &sample, at, &[shoulder, elbow, wrist, index, middle, ring, pinky, thumb], &[]);
            }
            document.range(0, 150);
            document.meta.ease_in = 0.12;
            document.meta.ease_out = 0.12;
            document.timing();
        }
        self.clip.changed();
        self.clip.seek(0);
        self.clip.playing = true;
        self.select(wrist, rig, &frame);
        self.clip.tab = ClipTab::Bone;
        self.clip.picker.view = picker::View::Body;
    }

    pub(super) fn jump_demo_from_avatar_studio(&mut self, world: &World, frame: &Frame) {
        self.open_from_avatar_studio(world);
        let rig = &world.avatar_lib.rig;
        let pelvis = rig.pelvis;
        if let Some(document) = self.clip.document.as_mut() {
            let document = Arc::make_mut(document);
            document.range(0, 90);
            document.meta.looping = false;
            for (at, height) in [(15, 0.65), (30, 1.0), (45, 0.65), (60, 0.0)] {
                let mut sample = Frame {
                    model: frame.model,
                    joints: frame.joints.clone(),
                    at: frame.at,
                };
                sample.joints[pelvis].w_axis += frame.model.transform_vector3(Vec3::Z * height).extend(0.0);
                let _ = document.record(rig, &sample, at, &[pelvis], &[pelvis]);
            }
        }
        self.clip.changed();
        self.clip.seek(30);
        self.select(pelvis, rig, frame);
        // the Bone page with its Root height slider, the timeline out of the way
        self.clip.tab = ClipTab::Bone;
        self.clip.picker.view = picker::View::Body;
        self.clip.timeline_open = false;
    }

    pub(super) fn close_from_avatar_studio(&mut self) {
        self.leave_clip();
        self.open = false;
        self.clip.from_avatar_studio = false;
        self.clip.return_after_upload = false;
    }

    pub(super) fn clip_demo(&mut self, world: &World, frame: &Frame, mode: &str) {
        self.enter_clip(world, frame);
        let rig = &world.avatar_lib.rig;
        let head = rig.names["mHead"];
        let pelvis = rig.pelvis;
        if let Some(document) = &mut self.clip.document {
            let document = Arc::make_mut(document);
            for (at, angle, height) in [(30, 0.7, 0.06), (60, -0.4, 0.0)] {
                let mut sample = Frame {
                    model: frame.model,
                    joints: frame.joints.clone(),
                    at: frame.at,
                };
                let (scale, q, p) = sample.joints[head].to_scale_rotation_translation();
                let model_q = frame.model.to_scale_rotation_translation().1;
                sample.joints[head] =
                    Mat4::from_scale_rotation_translation(scale, model_q * Quat::from_rotation_z(angle) * model_q.inverse() * q, p);
                sample.joints[pelvis].w_axis += frame.model.transform_vector3(Vec3::Z * height).extend(0.0);
                let _ = document.record(rig, &sample, at, &[head, pelvis], &[]);
            }
            for track in &mut document.tracks {
                if track.bone == head {
                    track.motion.priority = 5;
                }
                if track.bone == pelvis {
                    track.motion.priority = 4;
                }
            }
            document.meta.loop_in = 0.2;
            document.meta.loop_out = 1.8;
            document.meta.ease_in = 0.2;
            document.meta.ease_out = 0.3;
            if mode == "clip-crop" {
                document.range(15, 45);
            }
            if mode == "clip-channels" {
                // the head's location keyed alone at 45, and the pelvis's
                // rotation alone at 75: each lands on its own row
                let mut sample = Frame {
                    model: frame.model,
                    joints: frame.joints.clone(),
                    at: frame.at,
                };
                sample.joints[head].w_axis += frame.model.transform_vector3(Vec3::new(0.03, 0.0, 0.02)).extend(0.0);
                let _ = document.record_keying(rig, &sample, 45, &[head], &[], document::Keying::Location, &[head]);
                let (scale, q, p) = frame.joints[pelvis].to_scale_rotation_translation();
                let model_q = frame.model.to_scale_rotation_translation().1;
                sample.joints[pelvis] =
                    Mat4::from_scale_rotation_translation(scale, model_q * Quat::from_rotation_z(0.5) * model_q.inverse() * q, p);
                let _ = document.record_keying(rig, &sample, 75, &[pelvis], &[], document::Keying::Rotation, &[pelvis]);
            }
        }
        if mode == "clip-channels" {
            self.clip.keying = document::Keying::Location;
            self.clip.expanded = HashSet::from([head, pelvis]);
        }
        self.clip.changed();
        self.clip.frame = if mode == "clip-frame" { 45 } else { 15 };
        self.clip.cursor = f64::from(self.clip.frame);
        self.clip.tab = if mode == "clip-priority" || mode == "animation-editor" {
            ClipTab::Tracks
        } else if ["clip-settings", "clip-crop"].contains(&mode) {
            ClipTab::Clip
        } else {
            ClipTab::Bone
        };
        self.select(head, rig, frame);
        self.tab = 2;
        self.visibility.body();
        if mode == "clip-import" {
            self.queue_studio_file_action(files::Action::Import { last_key_only: false });
        }
    }
    pub fn take_clip_imports(&mut self) -> Vec<Prepared> {
        let prepared = std::mem::take(&mut self.clip.prepared);
        // Preparing an upload leaves every Poser subject posed, so another
        // subject can be exported too. Only the animation editor gives up
        // its preview while the import window takes over.
        if !prepared.is_empty() && !self.poser.active {
            self.clip.return_after_upload = self.clip.from_avatar_studio;
            self.leave_clip();
            self.open = false;
        }
        prepared
    }
    pub fn resume_after_upload(&mut self, world: &World) -> bool {
        if !self.clip.return_after_upload || !self.clip.from_avatar_studio {
            self.clip.return_after_upload = false;
            return false;
        }
        self.clip.return_after_upload = false;
        self.open_from_avatar_studio(world);
        self.clip.active
    }
    /// The photo mode holds the world still, or lets it go: a clip that plays waits
    /// meanwhile, and goes on from there.
    pub fn hold_clip(&mut self, held: bool) {
        self.clip.held = held;
    }

    pub fn tick_clip(&mut self, jobs: &Jobs, ctx: &egui::Context, world: &World) {
        self.prepare_couple_files(world);
        let clear = self
            .clip
            .tick(jobs, ctx, world.avatar_lib.rig.clone(), world.avatar_lib.skeleton.as_ref());
        self.tick_couple(world);
        // Location keying keeps the selected joint out of its IK chain,
        // whatever set it back to IK since (the editor left and entered
        // again, a pole picked): the IK choice is greyed out meanwhile
        if self.clip.frees_joints() && !self.poser.active {
            self.free_joint();
        }
        if self.clip.active && !clear.is_empty() {
            let baked = self.authoring.baked(&clear);
            self.goals.retain(|g| !clear.contains(&g.bone) && !baked.contains(&g.bone));
            self.refresh_clip_marks();
            self.refresh = true;
        }
    }
    /// Rebuild an authored frame from the rest skeleton, local pose edits and
    /// contacts, never from the displayed animation. Keep the shape so later
    /// keys do not read it as a translation.
    ///
    /// Outside the clip, the edits sit on the session's base (the frozen
    /// live pose and the animation layers, `scene::ik::EditBase`): they are
    /// solved on it, as shown, and only their change from it is kept, on the
    /// rest skeleton, like the poser's export (`data::Session::authored`,
    /// after FSPoserAnimator::getJointExportRotation,
    /// indra/newview/fsposeranimator.cpp). A touched joint never brings the
    /// base's rotation along. Inside the clip, the base is the clip itself.
    fn authored_frame(&self, rig: &Rig, frame: &Frame, world: &World) -> Option<Frame> {
        let (shaped, scales) = authoring::local_pose(rig, frame)?;
        let base = if !self.clip.active || self.clip.waiting_source() {
            let base = world
                .ik_edit_base
                .clone()
                .filter(|b| b.pose.rotations.len() == rig.len() && b.pose.positions.len() == rig.len() && b.rest.len() == rig.len());
            // without its base an edit cannot be told from it: nothing is
            // recorded. With no edit yet there is nothing to tell apart, and
            // the base only exists once an edit session ran: Avatar Studio's
            // first Animate came here before any, and its new animation
            // failed until a second press. It starts from the rest skeleton.
            if base.is_none() && !self.authoring.request(&self.goals, &self.disabled).is_empty() {
                return None;
            }
            base
        } else {
            None
        };
        let mut pose = match &base {
            Some(base) => base.pose.clone(),
            None => ik::LocalPose {
                rotations: rig.local_rot.clone(),
                positions: shaped.positions,
            },
        };
        if base.is_none() {
            pose.positions[rig.pelvis] = rig.local_pos[rig.pelvis];
        }
        for joint in self.authoring.request(&self.goals, &self.disabled) {
            if joint.bone >= rig.len() || !joint.weight.is_finite() || !(0.0..=1.0).contains(&joint.weight) {
                continue;
            }
            if let Some(rotation) = joint
                .rotation
                .filter(|rotation| rotation.is_finite() && (0.9..=1.1).contains(&rotation.length_squared()))
            {
                pose.rotations[joint.bone] = pose.rotations[joint.bone].slerp(rotation.normalize(), joint.weight).normalize();
            }
            if let Some(translation) = joint.translation.filter(|translation| translation.is_finite()) {
                pose.positions[joint.bone] += translation * joint.weight;
            }
        }
        for goal in &self.request().goals {
            ik::apply_goal(rig, &mut pose, Vec3::ZERO, &scales, goal);
        }
        if let Some(base) = base {
            for bone in 0..rig.len() {
                pose.rotations[bone] = (rig.local_rot[bone] * base.pose.rotations[bone].inverse() * pose.rotations[bone]).normalize();
                let rest = if bone == rig.pelvis { rig.local_pos[bone] } else { base.rest[bone] };
                pose.positions[bone] = rest + pose.positions[bone] - base.pose.positions[bone];
            }
        }
        Some(Frame {
            model: frame.model,
            joints: rig
                .world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &rig.scale)
                .iter()
                .map(|m| frame.model * *m)
                .collect(),
            at: frame.at,
        })
    }
    fn new_clip(&mut self, world: &World, frame: &Frame) {
        if self.clip.history.len() >= MAX_DRAFTS {
            return;
        }
        let rig = &world.avatar_lib.rig;
        let mut document = Document::new();
        let recorded = self.authored_frame(rig, frame, world).map_or(Err("anim-edit-invalid"), |authored| {
            document.record(rig, &authored, 0, &(0..rig.len()).collect::<Vec<_>>(), &[])
        });
        if let Err(key) = recorded {
            self.clip.error = Some(aurora_i18n::text(key).to_owned());
            return;
        }
        for track in &mut document.tracks {
            track.authored = false;
        }
        if let Some(old) = self.clip.document.replace(Arc::new(document)) {
            self.clip.shelve(old);
        }
        self.clip.clear_undo_history();
        self.clip.seek(0);
        self.clip.changed();
        self.enter_clip(world, frame);
    }
    fn capture_ik_clip(&mut self, world: &World, frame: &Frame) {
        let translations: Vec<_> = self.goals.iter().filter(|g| g.mode == Mode::Direct).map(|g| g.bone).collect();
        let rig = &world.avatar_lib.rig;
        let bones: Vec<_> = (0..rig.len()).collect();
        let at = self.clip.frame;
        let authored = self.authored_frame(rig, frame, world);
        self.clip.checkpoint();
        let Some(document) = self.clip.document.as_mut() else { return };
        let recorded = authored.map_or(Err("anim-edit-invalid"), |authored| {
            Arc::make_mut(document).record(rig, &authored, at, &bones, &translations)
        });
        match recorded {
            Ok(()) => {
                self.clip.changed();
                self.enter_clip(world, frame);
            }
            Err(key) => self.clip.error = Some(aurora_i18n::text(key).to_owned()),
        }
    }
    fn enter_clip(&mut self, world: &World, frame: &Frame) {
        let rig = &world.avatar_lib.rig;
        self.clip.rig = Some(rig.clone());
        if self.clip.document.is_none() {
            let mut document = Document::new();
            let bones: Vec<_> = (0..rig.len()).collect();
            let recorded = self
                .authored_frame(rig, frame, world)
                .map_or(Err("anim-edit-invalid"), |authored| document.record(rig, &authored, 0, &bones, &[]));
            if let Err(key) = recorded {
                self.clip.error = Some(aurora_i18n::text(key).to_owned());
                return;
            }
            for track in &mut document.tracks {
                track.authored = false;
            }
            self.clip.document = Some(Arc::new(document));
            self.clip.auto_key_retime_from = None;
            self.clip.changed();
        }
        if !self.clip.active {
            self.clip.saved_pose_transform = Some(self.poser.transform);
            if self.poser.transform == 2 {
                self.poser.transform = 0;
                self.tool = Tool::Rotate;
                self.poser.cancel_scale_gizmo();
            }
        }
        let previous = self.request();
        self.clip.saved_goals = self.goals.clone();
        self.clip.saved_authoring = self.authoring.clone();
        self.clip.saved_disabled = self.disabled.clone();
        self.clip.capture = None;
        self.clip.auto_key_pending = false;
        self.clip.auto_key_advance_to = None;
        self.goals = previous.goals;
        self.goals
            .extend(self.clip.saved_goals.iter().filter(|g| self.authoring.owns(g.bone)).cloned());
        self.clip.hold_source = true;
        self.clip.active = true;
        self.clip.playing = false;
        self.clip.modified.clear();
        self.clip.translations.clear();
        self.clip.clear_after = Some(self.clip.revision);
        self.clip.clear_bones = (0..rig.len()).collect();
        if self.clip.preview.as_ref().is_some_and(|p| p.revision == self.clip.revision) {
            self.goals.clear();
            self.authoring = authoring::State::default();
            self.clip.clear_after = None;
            self.clip.hold_source = false;
        }
        self.goals.retain(|g| !self.disabled.contains(&g.bone));
        self.disabled.clear();
        self.drag = None;
        self.gizmo.cancel();
        self.weight = 1.0;
        self.tab = 2;
        self.refresh = true;
    }
    pub(super) fn leave_clip(&mut self) {
        if !self.clip.active {
            return;
        }
        self.end_couple();
        self.clip.active = false;
        self.clip.playing = false;
        self.clip.capture = None;
        self.clip.drag_key = None;
        self.clip.auto_key_pending = false;
        self.clip.modified.clear();
        self.clip.together.clear();
        self.clip.translations.clear();
        self.clip.clear_after = None;
        self.clip.clear_bones.clear();
        self.goals = std::mem::take(&mut self.clip.saved_goals);
        self.authoring = std::mem::take(&mut self.clip.saved_authoring);
        self.disabled = std::mem::take(&mut self.clip.saved_disabled);
        if let Some(transform) = self.clip.saved_pose_transform.take() {
            self.poser.transform = transform.min(2);
            self.tool = if self.poser.transform == 0 { Tool::Rotate } else { Tool::Move };
        }
        self.drag = None;
        self.gizmo.cancel();
        self.refresh = true;
        self.tab = 2;
    }
    pub(super) fn capture_clip(&mut self, world: &World, frame: &Frame) {
        // the held source is the displayed pose, which is never recorded
        if self.clip.waiting_source() {
            return;
        }
        let Some(capture) = self.clip.capture.take() else { return };
        if !self.clip.active {
            return;
        }
        let rig = &world.avatar_lib.rig;
        let advance_after_auto_key = matches!(capture, Capture::AutoKeyModified);
        // the joints the Key button keys and those the user edited: Location
        // keying keys their location even unmoved; Key pose keys every joint,
        // and only where Auto would (`Document::record_keying`)
        let explicit_key = !matches!(capture, Capture::Pose);
        let bones: Vec<_> = match capture {
            Capture::Bone(b) => {
                let mut selected = vec![b];
                // the joints selected with it are keyed with it
                if self.selected == Some(b) {
                    let followers = self.clip_followers();
                    for bone in followers {
                        selected.push(bone);
                        if self.symmetry
                            && let Some(other) = self.mirrors.counterpart(bone)
                        {
                            selected.push(other);
                        }
                    }
                }
                if self.symmetry
                    && let Some(other) = self.mirrors.counterpart(b)
                {
                    selected.push(other);
                }
                let mut result = Vec::new();
                for bone in selected {
                    if self.authoring.owns(bone) {
                        result.extend(self.authoring.bones(bone));
                    } else if let Some(goal) = self.goals.iter().find(|g| g.bone == bone && g.mode == Mode::Ik)
                        && let Some(chain) = ik::chain(rig, bone, goal.root)
                    {
                        result.extend(chain);
                    } else {
                        result.push(bone);
                    }
                }
                result.sort_unstable();
                result.dedup();
                result
            }
            Capture::Modified | Capture::AutoKeyModified => self.clip.modified.iter().copied().collect(),
            Capture::Pose => (0..rig.len()).collect(),
        };
        let translations: Vec<_> = self.clip.translations.iter().copied().collect();
        let Some(authored) = self.authored_frame(rig, frame, world) else {
            self.clip.error = Some(aurora_i18n::text("anim-edit-invalid").to_owned());
            return;
        };
        self.clip.checkpoint();
        let Some(document) = self.clip.document.as_mut() else { return };
        let explicit: &[usize] = if explicit_key { &bones } else { &[] };
        let keying = self.clip.keying;
        match Arc::make_mut(document).record_keying(rig, &authored, self.clip.frame, &bones, &translations, keying, explicit) {
            Ok(()) => {
                if advance_after_auto_key && let Some(document) = self.clip.document.as_mut() {
                    let document = Arc::make_mut(document);
                    self.clip.auto_key_advance_to = next_auto_key_frame(document, self.clip.frame);
                }
                self.clip.changed();
                // a one-channel key leaves the edit of the other channel on
                // screen, not keyed, as Blender does, until the playhead moves:
                // dropping it would undo a turn the Location choice did not key
                if !matches!(keying, document::Keying::Rotation | document::Keying::Location) {
                    self.clip.clear_after = Some(self.clip.revision);
                    self.clip.clear_bones = bones;
                }
            }
            Err(key) => self.clip.error = Some(aurora_i18n::text(key).to_owned()),
        }
    }
    pub(super) fn sync_clip_selection(&mut self, frame: &Frame) {
        if !self.clip.active || self.selected.is_some_and(|b| self.goals.iter().any(|g| g.bone == b)) {
            return;
        }
        let Some(bone) = self.selected else { return };
        let sync_key = (bone, self.clip.cursor.to_bits(), self.clip.revision, self.clip.preview_revision);
        if !self.clip.playing && self.clip.selection_sync == Some(sync_key) {
            return;
        }
        if let Some(matrix) = frame.joints.get(bone) {
            let local = frame.model.inverse() * *matrix;
            self.position = frame.model.inverse().transform_point3(matrix.transform_point3(self.contact));
            self.set_rotation(local.to_scale_rotation_translation().1);
            self.clip.selection_sync = Some(sync_key);
        }
    }
    pub(super) fn refresh_clip_marks(&mut self) {
        if !self.clip.active {
            return;
        }
        self.clip.modified.clear();
        self.clip.translations.clear();
        for goal in &self.goals {
            if self.authoring.owns(goal.bone) {
                for joint in self.authoring.request(std::slice::from_ref(goal), &self.disabled) {
                    self.clip.modified.insert(joint.bone);
                    if joint.translation.is_some() {
                        self.clip.translations.insert(joint.bone);
                    }
                }
            } else {
                self.clip.mark(goal);
            }
        }
    }
}
