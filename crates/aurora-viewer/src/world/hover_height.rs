// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterhoverheight.cpp, newview/llfloaterhoverheight.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llvoavatarself.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLFloaterHoverHeight / LLVOAvatarSelf::setHoverOffset (Firestorm,
//! originally LGPL 2.1): preview locally, persist and send on final commit.
//!
//! Aurora addition: sitting on an object, sitting on the ground and
//! crouching can each have their own height. The simulator keeps a single
//! hover value (AgentPreferences `hover_height`), so the one of the current
//! posture is sent again whenever the avatar sits down, stands up, crouches
//! or stops crouching. On the ground it can be automatic: the ground-sit
//! solver's change joins the height sent (`apply_ground_solve`), so every
//! viewer sees the sit on the ground.
use aurora_net::{NetCommand, RegionHandle};
use crossbeam_channel::{self as mpsc, Receiver, Sender};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MIN: f32 = -3.0;
pub const MAX: f32 = 3.0;
pub const FILE: &str = "hover_height.json";
/// How long our avatar takes, by default, to glide between its standing and
/// crouching heights (Aurora addition: other viewers jump, which looks
/// jarring with a crouching height of its own). The region still gets the
/// new value at once. The user chooses it in the Crouching tab.
pub const DEFAULT_CROUCH_GLIDE: f32 = 0.3;
pub const MAX_CROUCH_GLIDE: f32 = 1.0;
/// How long a crouch, or getting up from one, must last before the region
/// is told: a tap, a 3D mouse's jitter or the frames of a landing send
/// nothing, and a crouch costs at most one write each way (other viewers
/// write the hover only on a slider release). Drawing does not wait.
pub const CROUCH_SETTLE: Duration = Duration::from_millis(250);
/// An automatic ground-sit change glides this long on our own screen (the
/// region gets the new height at once).
const AUTO_GLIDE: Duration = Duration::from_millis(500);

/// A saved glide time, in seconds: 0 (a jump) to 1.
pub fn glide_seconds(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_CROUCH_GLIDE)
    } else {
        DEFAULT_CROUCH_GLIDE
    }
}
static REQUEST: AtomicU64 = AtomicU64::new(1);

pub fn bounded(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(MIN, MAX))
}

/// Firestorm's +/- buttons: 1 cm, Alt 10 cm, Ctrl/Shift 1 mm.
pub fn step(alt: bool, fine: bool) -> f32 {
    if alt {
        0.1
    } else if fine {
        0.001
    } else {
        0.01
    }
}

/// Which saved height applies to our avatar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Posture {
    /// Standing, walking, flying: the usual (manual or automatic) height.
    #[default]
    Standing,
    /// Sitting on an object (a seat, a pose ball).
    OnObject,
    /// Sitting on the ground.
    OnGround,
    /// Crouched on the ground, in place or crouch-walking: the down key held
    /// (or latched by the crouch toggle) while not flying, swimming or seated.
    Crouching,
}

/// Whether our avatar is crouched, for its crouching height: the controls
/// last sent held the down key (in place, crouch-walking, or latched by the
/// crouch toggle) while it walks on the ground. Flying, swimming and walking
/// on water descend or dive with that key instead; in the air (falling,
/// jumping: the region's own animations on us) the region does not crouch
/// us; and a script that took CONTROL_DOWN without passing it on (LLAgent's
/// isControlGrabbed) keeps the avatar from crouching.
pub fn crouching(down_sent: bool, walking: bool, airborne: bool, down_grabbed: bool) -> bool {
    down_sent && walking && !airborne && !down_grabbed
}

/// Standing to crouching or back: the changes that glide and settle.
fn crouch_change(from: Posture, to: Posture) -> bool {
    matches!(
        (from, to),
        (Posture::Standing, Posture::Crouching) | (Posture::Crouching, Posture::Standing)
    )
}

impl Posture {
    /// Sitting wins over a crouch: a seated avatar holding the down key is
    /// still seated. `crouching` is the down key sent while on the ground
    /// (not flying, not swimming): in place or crouch-walking.
    pub fn of(ground_sit: bool, seated: bool, crouching: bool) -> Posture {
        if ground_sit {
            Posture::OnGround
        } else if seated {
            Posture::OnObject
        } else if crouching {
            Posture::Crouching
        } else {
            Posture::Standing
        }
    }

    fn seat(self) -> Option<usize> {
        match self {
            Posture::Standing => None,
            Posture::OnObject => Some(0),
            Posture::OnGround => Some(1),
            Posture::Crouching => Some(2),
        }
    }
}

/// The height of one posture other than standing (the two sittings and
/// crouching; the methods say "seated" for all three). Without `separate`, the standing
/// height applies; `height` keeps the last separate value meanwhile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeatedHeight {
    pub separate: bool,
    pub height: Option<f32>,
    /// Aurora only, sitting on the ground: the ground-sit solver
    /// (`scene/anim/ground_sit.rs`) adds what puts the posed body on the
    /// ground to this posture's height, and that is what is sent, so every
    /// viewer sees the avatar sit on the ground.
    pub automatic: bool,
}

/// The per-account file. Older files hold the standing height alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    standing: f32,
    on_object: SeatedHeight,
    on_ground: SeatedHeight,
    crouching: SeatedHeight,
}

impl Saved {
    fn parse(bytes: &[u8]) -> Option<Saved> {
        let saved = match serde_json::from_slice::<Saved>(bytes) {
            Ok(saved) => saved,
            Err(_) => Saved {
                standing: serde_json::from_slice::<f32>(bytes).ok()?,
                ..Saved::default()
            },
        };
        let seat = |s: SeatedHeight| SeatedHeight {
            height: s.height.and_then(bounded),
            ..s
        };
        Some(Saved {
            standing: bounded(saved.standing).unwrap_or(0.0),
            on_object: seat(saved.on_object),
            on_ground: seat(saved.on_ground),
            crouching: seat(saved.crouching),
        })
    }

    fn seats(&self) -> [SeatedHeight; 3] {
        [self.on_object, self.on_ground, self.crouching]
    }

    fn seat_mut(&mut self, seat: usize) -> &mut SeatedHeight {
        match seat {
            0 => &mut self.on_object,
            1 => &mut self.on_ground,
            _ => &mut self.crouching,
        }
    }

    fn height(&self, posture: Posture) -> f32 {
        posture
            .seat()
            .map(|seat| self.seats()[seat])
            .filter(|seat| seat.separate)
            .and_then(|seat| seat.height)
            .unwrap_or(self.standing)
    }
}

struct Storage {
    loaded: Receiver<Saved>,
    writer: Option<Sender<Saved>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.writer.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct HoverHeight {
    /// What the sliders show and our avatar is drawn with.
    preview: Saved,
    /// Saved, and sent to the simulator.
    committed: Saved,
    posture: Posture,
    /// The posture whose height goes to the region: `posture`, once a crouch
    /// or getting up from one has lasted `CROUCH_SETTLE`.
    sent_posture: Posture,
    posture_since: Option<Instant>,
    /// The value of the last failed write, while `failed`.
    failed_value: Option<f32>,
    region: Option<RegionHandle>,
    sent: Option<f32>,
    pending: Option<(u64, RegionHandle, f32)>,
    /// The automatic ground-sit offset of the current ground sit (m), on
    /// top of the on-ground height; not saved, back to 0 on standing up.
    ground_auto: f32,
    /// The last ground-sit solve taken into `ground_auto`.
    ground_solve: Option<u64>,
    /// Where the avatar was drawn when `ground_auto` last changed, and when:
    /// the change glides over `AUTO_GLIDE` instead of popping.
    auto_glide: Option<(f32, Instant)>,
    pub failed: bool,
    storage: Option<Storage>,
    loading: bool,
    edited: bool,
    /// Crouching or getting up: the height drawn when it started, and when.
    glide: Option<(f32, Instant)>,
    /// The user's glide time; None until the app sets it (the default).
    glide_time: Option<Duration>,
}

impl HoverHeight {
    /// The account path is chosen only after login. Reading and ordered,
    /// atomic writes stay off the frame thread; demo uses Default in memory.
    pub fn load(path: PathBuf) -> Self {
        let (loaded_tx, loaded) = mpsc::unbounded();
        let (writer, writes) = mpsc::unbounded::<Saved>();
        let worker = std::thread::Builder::new().name("aurora-hover-height".into()).spawn(move || {
            let saved = match std::fs::read(&path) {
                Ok(bytes) => Saved::parse(&bytes).unwrap_or_default(),
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        log::warn!("Cannot read hover height: {error}");
                    }
                    Saved::default()
                }
            };
            let _ = loaded_tx.send(saved);
            // a refused write is tried again, and once more when the
            // storage goes (save_retry)
            crate::save_retry::write_latest("hover height", &writes, |saved| {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let json = serde_json::to_vec(saved).map_err(std::io::Error::other)?;
                crate::atomic_file::write(&path, &json)
            });
        });
        match worker {
            Ok(worker) => Self {
                storage: Some(Storage {
                    loaded,
                    writer: Some(writer),
                    worker: Some(worker),
                }),
                loading: true,
                ..Self::default()
            },
            Err(error) => {
                log::warn!("Cannot start hover height storage: {error}");
                Self::default()
            }
        }
    }

    /// The standing height (manual, or the automatic estimate).
    pub fn value(&self) -> f32 {
        self.preview.standing
    }

    /// The height of our avatar's current posture: sent, and drawn once a
    /// crouch glide is over.
    pub fn effective(&self) -> f32 {
        self.with_auto(self.posture, self.preview.height(self.posture))
    }

    /// The automatic ground-sit offset applies on top of the on-ground
    /// height.
    fn with_auto(&self, posture: Posture, height: f32) -> f32 {
        if posture == Posture::OnGround && self.committed.on_ground.automatic {
            bounded(height + self.ground_auto).unwrap_or(height)
        } else {
            height
        }
    }

    /// Automatic height when sitting on the ground (`SeatedHeight::automatic`).
    pub fn ground_automatic(&self) -> bool {
        self.committed.on_ground.automatic
    }

    /// Saved at once; turning it off drops the current automatic offset.
    pub fn set_ground_automatic(&mut self, on: bool) {
        for saved in [&mut self.preview, &mut self.committed] {
            saved.on_ground.automatic = on;
        }
        if !on {
            self.ground_auto = 0.0;
            self.ground_solve = None;
        }
        self.save();
    }

    /// The automatic offset of the current ground sit (m).
    pub fn ground_auto(&self) -> f32 {
        self.ground_auto
    }

    /// A completed ground-sit solve (`solve` counts them): the body is
    /// `delta` metres from its ground once the current offset applies, so
    /// it joins the offset, within `limit`. Each solve is taken once;
    /// a change under 5 mm is not worth a new send.
    pub fn apply_ground_solve(&mut self, solve: u64, delta: f32, limit: f32) {
        if !self.committed.on_ground.automatic || self.posture != Posture::OnGround || self.ground_solve == Some(solve) {
            return;
        }
        self.ground_solve = Some(solve);
        let limit = limit.max(0.0);
        let next = (self.ground_auto + delta).clamp(-limit, limit);
        if delta.is_finite() && (next - self.ground_auto).abs() >= 0.005 {
            log::info!(
                "automatic ground hover: solve {solve} asks {delta:+.3} m, offset {:+.3} → {next:+.3} m (limit {limit:.2})",
                self.ground_auto
            );
            let now = Instant::now();
            self.auto_glide = Some((self.drawn_at(now), now));
            self.ground_auto = next;
        }
    }

    /// The height our avatar is drawn with now.
    pub fn drawn(&self) -> f32 {
        self.drawn_at(Instant::now())
    }

    /// Eases (smoothstep) from where the avatar was drawn to the posture's
    /// height; a slider dragged meanwhile moves the target, so it still
    /// follows the pointer.
    pub fn drawn_at(&self, now: Instant) -> f32 {
        let target = self.effective();
        // a crouch glide first; otherwise an automatic ground-sit change
        let (glide, time) = match (self.glide, self.auto_glide) {
            (Some(glide), _) => (glide, self.glide_time()),
            (None, Some(glide)) => (glide, AUTO_GLIDE),
            (None, None) => return target,
        };
        let (from, since) = glide;
        let time = time.as_secs_f32();
        if time <= 0.0 {
            return target;
        }
        let t = (now.saturating_duration_since(since).as_secs_f32() / time).min(1.0);
        from + (target - from) * t * t * (3.0 - 2.0 * t)
    }

    pub fn posture(&self) -> Posture {
        self.posture
    }

    /// Sitting down, standing up, crouching or no longer crouching switches
    /// the height that is drawn and sent.
    fn glide_time(&self) -> Duration {
        self.glide_time.unwrap_or_else(|| Duration::from_secs_f32(DEFAULT_CROUCH_GLIDE))
    }

    /// The crouch glide's time, in seconds (`glide_seconds`); 0 jumps.
    pub fn set_crouch_glide(&mut self, seconds: f32) {
        self.glide_time = Some(Duration::from_secs_f32(glide_seconds(seconds)));
    }

    pub fn set_posture(&mut self, posture: Posture) {
        self.set_posture_at(posture, Instant::now());
    }

    /// Starting or ending a crouch glides, and reaches the region once it
    /// has lasted `CROUCH_SETTLE`; sitting down and standing up still jump
    /// and are sent at once, as before. Called every frame.
    pub fn set_posture_at(&mut self, posture: Posture, now: Instant) {
        if let Some((_, since)) = self.glide
            && now.saturating_duration_since(since) >= self.glide_time()
        {
            self.glide = None;
        }
        if posture != Posture::OnGround {
            // a new ground sit solves its own offset again
            self.ground_auto = 0.0;
            self.ground_solve = None;
            self.auto_glide = None;
        }
        if self
            .auto_glide
            .is_some_and(|(_, since)| now.saturating_duration_since(since) >= AUTO_GLIDE)
        {
            self.auto_glide = None;
        }
        if posture != self.posture {
            let crouch = crouch_change(self.posture, posture);
            self.glide = (crouch && !self.glide_time().is_zero()).then(|| (self.drawn_at(now), now));
            self.posture = posture;
            self.posture_since = Some(now);
        }
        if self.sent_posture != self.posture
            && (!crouch_change(self.sent_posture, self.posture)
                || self
                    .posture_since
                    .is_none_or(|since| now.saturating_duration_since(since) >= CROUCH_SETTLE))
        {
            self.sent_posture = self.posture;
        }
    }

    pub fn ready(&self) -> bool {
        !self.loading
    }

    pub fn preview(&mut self, value: f32) {
        if let Some(value) = bounded(value) {
            self.preview.standing = value;
        }
    }

    pub fn commit(&mut self) {
        if self.preview.standing != self.committed.standing {
            self.committed.standing = self.preview.standing;
            self.save();
        }
    }

    /// A sitting posture's own height, previewed (`Standing` has none).
    pub fn seated(&self, posture: Posture) -> SeatedHeight {
        posture.seat().map(|seat| self.preview.seats()[seat]).unwrap_or_default()
    }

    /// The height a sitting posture uses: its own, or the standing one.
    pub fn seated_value(&self, posture: Posture) -> f32 {
        self.preview.height(posture)
    }

    /// Turning a posture's own height on starts from the standing height the
    /// first time, then from its last value. Saved at once.
    pub fn set_separate(&mut self, posture: Posture, separate: bool) {
        let Some(seat) = posture.seat() else { return };
        let standing = self.committed.standing;
        for saved in [&mut self.preview, &mut self.committed] {
            let seat = saved.seat_mut(seat);
            seat.separate = separate;
            seat.height.get_or_insert(standing);
        }
        self.save();
    }

    pub fn preview_seated(&mut self, posture: Posture, value: f32) {
        if let (Some(seat), Some(value)) = (posture.seat(), bounded(value)) {
            let seat = self.preview.seat_mut(seat);
            if seat.separate {
                seat.height = Some(value);
            }
        }
    }

    pub fn commit_seated(&mut self, posture: Posture) {
        let Some(seat) = posture.seat() else { return };
        let preview = self.preview.seats()[seat];
        if preview != self.committed.seats()[seat] {
            *self.committed.seat_mut(seat) = preview;
            self.save();
        }
    }

    fn save(&mut self) {
        self.edited = true;
        self.failed = false;
        if let Some(writer) = self.storage.as_ref().and_then(|storage| storage.writer.as_ref()) {
            let _ = writer.send(self.committed);
        }
    }

    pub fn retry(&mut self) {
        self.failed = false;
    }

    /// One HTTP write at a time, coalescing rapid commits. A height goes out
    /// only when it differs from the last one a region accepted, as
    /// LLVOAvatarSelf::setHoverOffset compares with mLastHoverOffsetSent
    /// (Second Life viewer, indra/newview/llvoavatarself.cpp): a region
    /// change (LLVOAvatarSelf::updateRegion, setHoverIfRegionEnabled) sends
    /// nothing when the height is unchanged, the simulator hands it to the
    /// next region. One difference on purpose: mLastHoverOffsetSent is set
    /// when the post leaves, `sent` when the region accepted it, so a write a
    /// region refused goes out again in the next one. `region` is None until
    /// the region has confirmed the arrival (`World::hover_height_target`).
    pub fn next_update(&mut self, region: Option<RegionHandle>) -> Option<NetCommand> {
        if self.loading
            && let Some(storage) = &self.storage
        {
            match storage.loaded.try_recv() {
                Ok(saved) => {
                    if !self.edited {
                        self.preview = saved;
                        self.committed = saved;
                    }
                    self.loading = false;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.loading = false,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.region != region {
            self.region = region;
            self.failed = false;
            self.preview = self.committed;
        }
        let region = region?;
        let target = self.with_auto(self.sent_posture, self.committed.height(self.sent_posture));
        // A failed write blocks only its own value: a new posture or edit goes out.
        if self.failed && self.failed_value != Some(target) {
            self.failed = false;
        }
        if self.loading || self.pending.is_some() || self.failed || self.sent == Some(target) {
            return None;
        }
        let request = REQUEST.fetch_add(1, Ordering::Relaxed);
        log::info!("hover height: sending {target:+.3} m ({:?})", self.posture);
        self.pending = Some((request, region, target));
        Some(NetCommand::SetHoverHeight {
            region,
            request,
            value: target,
        })
    }

    pub fn reply(&mut self, request: u64, region: RegionHandle, success: bool) {
        let Some((pending, target, value)) = self.pending else { return };
        if request != pending || region != target {
            return;
        }
        self.pending = None;
        if self.region == Some(region) {
            if success {
                self.sent = Some(value);
            }
            // A failed older value must not block a newer user edit or posture.
            self.failed = !success && self.with_auto(self.sent_posture, self.committed.height(self.sent_posture)) == value;
            self.failed_value = self.failed.then_some(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(state: &mut HoverHeight, region: u64) -> (u64, f32) {
        let Some(NetCommand::SetHoverHeight { request, value, .. }) = state.next_update(Some(region)) else {
            panic!("queued height")
        };
        (request, value)
    }

    #[test]
    fn ground_automatic_offset_is_sent_for_ground_sits_once_per_solve_within_its_limit() {
        let region = 1;
        let mut height = HoverHeight::default();
        height.set_separate(Posture::OnGround, true);
        height.preview_seated(Posture::OnGround, 0.1);
        height.commit_seated(Posture::OnGround);
        height.set_posture(Posture::OnGround);
        // off: a solve changes nothing
        height.apply_ground_solve(1, -0.08, 0.25);
        assert_eq!(height.effective(), 0.1);
        height.set_ground_automatic(true);
        let at = Instant::now();
        height.apply_ground_solve(2, -0.08, 0.25);
        assert!((height.effective() - 0.02).abs() < 1e-6);
        // our avatar glides to it rather than popping
        assert!(height.drawn_at(at) > 0.09, "{}", height.drawn_at(at));
        assert!((height.drawn_at(at + AUTO_GLIDE) - 0.02).abs() < 1e-6);
        // the same solve is taken once; a later one adds to the offset
        height.apply_ground_solve(2, -0.08, 0.25);
        assert!((height.ground_auto() + 0.08).abs() < 1e-6);
        height.apply_ground_solve(3, -0.3, 0.25);
        assert!((height.ground_auto() + 0.25).abs() < 1e-6, "within the limit");
        // a few millimetres are not worth a send
        height.apply_ground_solve(4, 0.003, 0.25);
        assert!((height.ground_auto() + 0.25).abs() < 1e-6);
        // what is sent is the height with the offset
        let Some(NetCommand::SetHoverHeight { value, request, .. }) = height.next_update(Some(region)) else {
            panic!("a send");
        };
        assert!((value + 0.15).abs() < 1e-6, "{value}");
        height.reply(request, region, true);
        assert!(height.next_update(Some(region)).is_none(), "nothing more to send");
        // standing up goes back to the standing height and drops the offset
        height.set_posture(Posture::Standing);
        assert_eq!(height.ground_auto(), 0.0);
        height.set_posture(Posture::OnGround);
        assert_eq!(height.effective(), 0.1);
        // a solve while not sitting on the ground is ignored
        height.set_posture(Posture::OnObject);
        height.apply_ground_solve(5, -0.1, 0.25);
        assert_eq!(height.ground_auto(), 0.0);
    }

    #[test]
    fn previews_wait_for_commit_and_writes_are_ordered_and_coalesced() {
        let mut height = HoverHeight::default();
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        height.preview(0.25);
        assert_eq!(height.value(), 0.25);
        assert!(height.next_update(Some(1)).is_none());
        height.commit();
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, 0.25);
        for value in [0.5, 0.75] {
            height.preview(value);
            height.commit();
        }
        assert!(height.next_update(Some(1)).is_none());
        height.reply(first, 1, true);
        assert!(height.next_update(Some(1)).is_none());
        height.reply(second, 1, true);
        assert_eq!(request(&mut height, 1).1, 0.75);
    }

    #[test]
    fn region_changes_failures_and_retry_preserve_the_committed_preference() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        let (first, _) = request(&mut height, 1);
        assert!(height.next_update(None).is_none());
        height.reply(first, 1, false);
        let (second, value) = request(&mut height, 2);
        assert_eq!(value, 0.2);
        height.reply(second, 2, false);
        assert!(height.failed);
        assert!(height.next_update(Some(2)).is_none());
        height.retry();
        let (third, _) = request(&mut height, 2);
        height.reply(third, 2, true);
        assert!(height.next_update(Some(2)).is_none());
        assert_eq!(height.value(), 0.2);
    }

    #[test]
    fn a_region_change_sends_only_a_height_no_region_has_accepted() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        // a crossing, a teleport and back: the simulator hands the height on
        for region in [None, Some(2), None, Some(3), Some(1)] {
            assert!(height.next_update(region).is_none(), "nothing sent again in {region:?}");
        }
        // a new height goes out where the avatar is
        height.preview(-0.1);
        height.commit();
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, -0.1);
        // refused there: the next region gets it, once it has confirmed the arrival
        height.reply(second, 1, false);
        assert!(height.failed);
        assert!(height.next_update(None).is_none());
        assert!(!height.failed, "the failure was the region's");
        let (third, value) = request(&mut height, 2);
        assert_eq!(value, -0.1);
        height.reply(third, 2, true);
        assert!(height.next_update(Some(3)).is_none());
    }

    #[test]
    fn an_answer_that_comes_after_the_region_was_left_counts_for_nothing() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        let (first, _) = request(&mut height, 1);
        assert!(height.next_update(None).is_none());
        // whether the region left handed the new height on is not known
        height.reply(first, 1, true);
        assert_eq!(request(&mut height, 2).1, 0.2);
    }

    #[test]
    fn limits_reject_non_finite_values_and_buttons_keep_firestorm_steps() {
        assert_eq!(bounded(f32::NAN), None);
        assert_eq!(bounded(f32::INFINITY), None);
        assert_eq!(bounded(4.0), Some(MAX));
        assert_eq!(bounded(-4.0), Some(MIN));
        assert_eq!([step(false, false), step(false, true), step(true, true)], [0.01, 0.001, 0.1]);
    }

    #[test]
    fn sitting_sends_the_posture_height_and_standing_up_restores_the_usual_one() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        // Without a separate height, sitting keeps the standing one: nothing to send.
        height.set_posture(Posture::OnObject);
        assert_eq!(height.effective(), 0.2);
        assert!(height.next_update(Some(1)).is_none());
        height.set_separate(Posture::OnObject, true);
        assert_eq!(
            height.seated(Posture::OnObject).height,
            Some(0.2),
            "starts from the standing height"
        );
        height.preview_seated(Posture::OnObject, -0.15);
        assert_eq!(height.effective(), -0.15, "drawn while dragging");
        assert!(height.next_update(Some(1)).is_none(), "sent on release only");
        height.commit_seated(Posture::OnObject);
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, -0.15);
        height.reply(second, 1, true);
        // The ground posture has no separate height yet: the standing one.
        height.set_posture(Posture::OnGround);
        let (third, value) = request(&mut height, 1);
        assert_eq!(value, 0.2);
        height.reply(third, 1, true);
        height.set_separate(Posture::OnGround, true);
        height.preview_seated(Posture::OnGround, 0.4);
        height.commit_seated(Posture::OnGround);
        let (fourth, value) = request(&mut height, 1);
        assert_eq!(value, 0.4);
        height.reply(fourth, 1, true);
        height.set_posture(Posture::Standing);
        assert_eq!(height.effective(), 0.2);
        assert_eq!(request(&mut height, 1).1, 0.2);
        // A standing edit (manual or automatic) leaves the sitting heights alone.
        height.preview(0.3);
        height.commit();
        assert_eq!(height.seated_value(Posture::OnObject), -0.15);
        assert_eq!(height.seated_value(Posture::OnGround), 0.4);
        // Off again: the standing height applies, the separate value is kept.
        height.set_separate(Posture::OnObject, false);
        assert_eq!(height.seated_value(Posture::OnObject), 0.3);
        height.preview_seated(Posture::OnObject, 1.0);
        assert_eq!(height.seated(Posture::OnObject).height, Some(-0.15), "inactive slider");
        height.set_separate(Posture::OnObject, true);
        assert_eq!(height.seated_value(Posture::OnObject), -0.15);
    }

    #[test]
    fn a_failed_posture_height_does_not_block_the_next_posture() {
        let mut height = HoverHeight::default();
        height.set_separate(Posture::OnGround, true);
        height.preview_seated(Posture::OnGround, 0.5);
        height.commit_seated(Posture::OnGround);
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        height.set_posture(Posture::OnGround);
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, 0.5);
        height.set_posture(Posture::Standing); // stood up while the write was in flight
        height.reply(second, 1, false);
        assert!(!height.failed);
        assert!(height.next_update(Some(1)).is_none(), "the simulator kept the standing height");
        height.set_posture(Posture::OnGround);
        assert_eq!(request(&mut height, 1).1, 0.5, "sitting again retries");
    }

    #[test]
    fn crouching_sends_its_own_height_and_getting_up_restores_the_standing_one() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // Off by default: a crouch keeps the standing height, nothing is sent.
        height.set_posture_at(Posture::Crouching, start);
        height.set_posture_at(Posture::Crouching, at(300));
        assert_eq!(height.effective(), 0.2);
        assert!(height.next_update(Some(1)).is_none());
        height.set_separate(Posture::Crouching, true);
        height.preview_seated(Posture::Crouching, -0.12);
        assert_eq!(height.effective(), -0.12, "drawn while dragging");
        height.commit_seated(Posture::Crouching);
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, -0.12);
        height.reply(second, 1, true);
        height.set_posture_at(Posture::Standing, at(400));
        assert_eq!(height.effective(), 0.2, "drawn standing at once");
        assert!(height.next_update(Some(1)).is_none(), "the region waits for the settle");
        height.set_posture_at(Posture::Standing, at(650));
        let (third, value) = request(&mut height, 1);
        assert_eq!(value, 0.2, "standing up again sends the usual height");
        height.reply(third, 1, true);
        // A fixed value: a new standing (or automatic) height leaves it alone,
        // and the sitting heights are not the crouching one.
        height.preview(0.5);
        height.commit();
        assert_eq!(height.seated_value(Posture::Crouching), -0.12);
        assert_eq!(height.seated_value(Posture::OnObject), 0.5);
        assert_eq!(height.seated_value(Posture::OnGround), 0.5);
        height.set_separate(Posture::OnGround, true);
        height.preview_seated(Posture::OnGround, 0.9);
        height.commit_seated(Posture::OnGround);
        assert_eq!(height.seated_value(Posture::Crouching), -0.12);
    }

    #[test]
    fn crouching_glides_between_the_two_heights_and_sitting_still_jumps() {
        let mut height = HoverHeight::default();
        height.preview(0.2);
        height.commit();
        height.set_separate(Posture::Crouching, true);
        height.preview_seated(Posture::Crouching, -0.2);
        height.commit_seated(Posture::Crouching);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        height.set_posture_at(Posture::Crouching, start);
        assert_eq!(height.effective(), -0.2, "the region gets the crouching height at once");
        assert_eq!(height.drawn_at(start), 0.2, "drawn from where the avatar stood");
        assert!((height.drawn_at(at(150)) - 0.0).abs() < 1e-5, "halfway");
        assert_eq!(height.drawn_at(at(300)), -0.2);
        // getting up halfway through the next glide starts from where it is drawn
        height.set_posture_at(Posture::Crouching, at(400));
        height.set_posture_at(Posture::Standing, at(400));
        height.set_posture_at(Posture::Crouching, at(550));
        let middle = height.drawn_at(at(550));
        assert!((middle - 0.0).abs() < 1e-5, "{middle}");
        assert!(height.drawn_at(at(560)) < middle, "and goes down again, without a jump");
        assert_eq!(height.drawn_at(at(900)), -0.2);
        // sitting down jumps, as before
        height.set_posture_at(Posture::OnGround, at(1000));
        assert_eq!(height.drawn_at(at(1000)), 0.2);
        // without its own height, a crouch draws the standing one throughout
        height.set_separate(Posture::Crouching, false);
        height.set_posture_at(Posture::Standing, at(1100));
        height.set_posture_at(Posture::Crouching, at(1200));
        assert_eq!(height.drawn_at(at(1250)), 0.2);
    }

    #[test]
    fn a_crouch_reaches_the_region_once_it_has_lasted_and_taps_send_nothing() {
        let mut height = HoverHeight::default();
        height.set_separate(Posture::Crouching, true);
        height.preview_seated(Posture::Crouching, -0.3);
        height.commit_seated(Posture::Crouching);
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // taps and jitter: crouched and up again within the settle time
        for (ms, posture) in [
            (0, Posture::Crouching),
            (100, Posture::Standing),
            (200, Posture::Crouching),
            (300, Posture::Standing),
            (500, Posture::Standing),
        ] {
            height.set_posture_at(posture, at(ms));
            assert!(height.next_update(Some(1)).is_none(), "nothing sent at {ms} ms");
        }
        // a held crouch: one write once it has lasted
        height.set_posture_at(Posture::Crouching, at(600));
        height.set_posture_at(Posture::Crouching, at(800));
        assert!(height.next_update(Some(1)).is_none());
        height.set_posture_at(Posture::Crouching, at(850));
        let (second, value) = request(&mut height, 1);
        assert_eq!(value, -0.3);
        height.reply(second, 1, true);
        // sitting down from a crouch is sent at once, as before
        height.set_posture_at(Posture::OnObject, at(900));
        assert_eq!(request(&mut height, 1).1, 0.0);
    }

    #[test]
    fn a_failed_crouch_write_does_not_block_the_next_crouch() {
        let mut height = HoverHeight::default();
        height.set_separate(Posture::Crouching, true);
        height.preview_seated(Posture::Crouching, -0.3);
        height.commit_seated(Posture::Crouching);
        let (first, _) = request(&mut height, 1);
        height.reply(first, 1, true);
        let start = Instant::now();
        height.set_posture_at(Posture::Crouching, start);
        height.set_posture_at(Posture::Crouching, start + CROUCH_SETTLE);
        let (second, _) = request(&mut height, 1);
        height.reply(second, 1, false); // still crouched: the failure is shown
        assert!(height.failed);
        assert!(height.next_update(Some(1)).is_none(), "the same value waits for Retry");
        height.set_posture_at(Posture::Standing, start + CROUCH_SETTLE * 2);
        height.set_posture_at(Posture::Standing, start + CROUCH_SETTLE * 3);
        assert!(height.next_update(Some(1)).is_none(), "the region kept the standing height");
        assert!(!height.failed, "no stale error once up");
        height.set_posture_at(Posture::Crouching, start + CROUCH_SETTLE * 4);
        height.set_posture_at(Posture::Crouching, start + CROUCH_SETTLE * 5);
        assert_eq!(request(&mut height, 1).1, -0.3, "the next crouch is sent again");
    }

    #[test]
    fn the_glide_time_is_the_users_and_zero_jumps() {
        let mut height = HoverHeight::default();
        height.set_separate(Posture::Crouching, true);
        height.preview_seated(Posture::Crouching, -0.4);
        height.commit_seated(Posture::Crouching);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        height.set_crouch_glide(1.0);
        height.set_posture_at(Posture::Crouching, start);
        assert!((height.drawn_at(at(500)) + 0.2).abs() < 1e-5, "halfway after half a second");
        assert!(height.drawn_at(at(900)) > -0.4);
        assert_eq!(height.drawn_at(at(1000)), -0.4);
        height.set_crouch_glide(0.0);
        height.set_posture_at(Posture::Standing, at(2000));
        assert_eq!(height.drawn_at(at(2000)), 0.0, "0 s: a jump");
        assert_eq!(
            [glide_seconds(f32::NAN), glide_seconds(-1.0), glide_seconds(5.0)],
            [DEFAULT_CROUCH_GLIDE, 0.0, MAX_CROUCH_GLIDE]
        );
    }

    #[test]
    fn only_the_down_key_on_the_ground_is_a_crouch() {
        assert!(crouching(true, true, false, false));
        assert!(!crouching(false, true, false, false), "no down key");
        assert!(!crouching(true, false, false, false), "flying, swimming or on water: descends");
        assert!(
            !crouching(true, true, true, false),
            "falling or jumping: the region does not crouch"
        );
        assert!(!crouching(true, true, false, true), "a script took the key");
    }

    #[test]
    fn sitting_wins_over_a_crouch() {
        assert_eq!(Posture::of(false, false, false), Posture::Standing);
        assert_eq!(Posture::of(false, false, true), Posture::Crouching);
        assert_eq!(Posture::of(false, true, true), Posture::OnObject);
        assert_eq!(Posture::of(true, false, true), Posture::OnGround);
    }

    #[test]
    fn older_files_hold_only_the_standing_height() {
        assert_eq!(
            Saved::parse(b"0.25"),
            Some(Saved {
                standing: 0.25,
                ..Saved::default()
            })
        );
        let saved = Saved::parse(br#"{"standing":9,"on_ground":{"separate":true,"height":-0.1}}"#).unwrap();
        assert_eq!(saved.standing, MAX);
        assert_eq!(saved.on_object, SeatedHeight::default());
        assert_eq!(saved.height(Posture::OnGround), -0.1);
        assert_eq!(saved.crouching, SeatedHeight::default(), "a file from before crouching");
        assert_eq!(saved.height(Posture::Crouching), MAX);
        let saved = Saved::parse(br#"{"standing":0.1,"crouching":{"separate":true,"height":-7}}"#).unwrap();
        assert_eq!(saved.height(Posture::Crouching), MIN);
        assert_eq!(Saved::parse(b"garbage"), None);
    }

    #[test]
    fn all_posture_heights_and_separate_switches_remain_independent_between_accounts() {
        let root = std::env::temp_dir().join(format!("aurora-hover-accounts-{}", uuid::Uuid::new_v4()));
        let first_path = root.join("first").join(FILE);
        let second_path = root.join("second").join(FILE);
        for (path, standing, object, ground, ground_separate) in
            [(&first_path, 0.2, -0.15, 0.4, true), (&second_path, -0.1, 0.3, -0.2, false)]
        {
            let mut height = HoverHeight::load(path.clone());
            height.preview(standing);
            height.commit();
            height.set_separate(Posture::OnObject, true);
            height.preview_seated(Posture::OnObject, object);
            height.commit_seated(Posture::OnObject);
            height.set_separate(Posture::OnGround, true);
            height.preview_seated(Posture::OnGround, ground);
            height.commit_seated(Posture::OnGround);
            height.set_separate(Posture::OnGround, ground_separate);
            // the crouching height: the ground's, a little lower
            height.set_separate(Posture::Crouching, true);
            height.preview_seated(Posture::Crouching, ground - 0.05);
            height.commit_seated(Posture::Crouching);
            drop(height);
        }
        for (path, standing, object, ground, ground_separate) in
            [(&second_path, -0.1, 0.3, -0.2, false), (&first_path, 0.2, -0.15, 0.4, true)]
        {
            let mut height = HoverHeight::load(path.clone());
            for _ in 0..1000 {
                let _ = height.next_update(None);
                if height.ready() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(height.ready(), "account height loaded");
            assert_eq!(height.value(), standing);
            assert_eq!(
                height.seated(Posture::OnObject),
                SeatedHeight {
                    separate: true,
                    height: Some(object),
                    automatic: false,
                }
            );
            assert_eq!(
                height.seated(Posture::OnGround),
                SeatedHeight {
                    separate: ground_separate,
                    height: Some(ground),
                    automatic: false,
                }
            );
            height.set_posture(Posture::OnObject);
            assert_eq!(height.effective(), object);
            height.set_posture(Posture::OnGround);
            assert_eq!(height.effective(), if ground_separate { ground } else { standing });
            height.set_posture(Posture::Crouching);
            assert_eq!(height.effective(), ground - 0.05);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn persisted_heights_are_per_account_and_the_latest_commit_survives_restart() {
        let root = std::env::temp_dir().join(format!("aurora-hover-{}", uuid::Uuid::new_v4()));
        let path = root.join("first").join(FILE);
        let mut height = HoverHeight::load(path.clone());
        height.preview(0.2);
        height.commit();
        height.preview(-0.135);
        height.commit();
        height.set_separate(Posture::OnObject, true);
        height.preview_seated(Posture::OnObject, 0.07);
        height.commit_seated(Posture::OnObject);
        drop(height); // drains the ordered writer
        let saved = Saved::parse(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.standing, -0.135);
        assert_eq!(saved.height(Posture::OnObject), 0.07);
        let mut reloaded = HoverHeight::load(path);
        reloaded.set_posture(Posture::OnObject);
        for _ in 0..1000 {
            if let Some(NetCommand::SetHoverHeight { value, .. }) = reloaded.next_update(Some(1)) {
                assert_eq!(value, 0.07);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!reloaded.loading);
        assert_eq!(reloaded.value(), -0.135);
        assert!(!root.join("second").join(FILE).exists());
        drop(reloaded);
        std::fs::remove_dir_all(root).unwrap();
    }
}
