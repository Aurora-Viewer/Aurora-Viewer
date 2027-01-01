// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llaudio/llaudiodecodemgr.cpp, llaudio/llaudioengine.cpp,
//   llaudio/llaudioengine.h, llmessage/sound_ids.cpp,
//   llprimitive/llmaterialtable.cpp, llprimitive/llmaterialtable.h,
//   newview/llaudiosourcevo.cpp, newview/llaudiosourcevo.h,
//   newview/llgesturemgr.cpp, newview/llgesturemgr.h,
//   newview/llvieweraudio.cpp, newview/llviewermedia.cpp,
//   newview/llviewermessage.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! World and interface sounds, after the Second Life / Firestorm viewer
//! (originally LGPL 2.1, Copyright (C) 2001-2024 Linden Research, Inc. and the
//! Firestorm project): LLViewerObject::setAttachedSound, process_sound_trigger,
//! LLAudioEngine / LLAudioSource (priority by distance) and the FMOD Studio
//! 3D settings LL uses (inverse rolloff, factor 1, 5 under water; minimum
//! distance 1 m), the listener being the camera or the avatar
//! (MediaSoundsEarLocation, [`ear_position`]).
//!
//! Sounds are Ogg Vorbis assets fetched from the ViewerAsset capability,
//! cached on disk and decoded off the main thread.

use super::Scene;
use super::fetch_priority::urgent;
use super::jobs::{JobResult, Jobs};
use crate::world::World;
use aurora_audio::{AudioEngine, Channel, SoundClip};
use aurora_net::fetch::{FetchRequest, FetchResult, Fetcher, Lane};
use aurora_net::objects::AttachedSound;
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub mod doppler;
pub mod heard;
pub mod history;

#[cfg(test)]
mod parcel_tests;

pub const FETCH_KIND_SOUND: u64 = 5 << 60;

/// LL_SOUND_FLAG_*.
const FLAG_LOOP: u8 = 1 << 0;
const FLAG_QUEUE: u8 = 1 << 4;
const FLAG_STOP: u8 = 1 << 5;

/// Voices playing at once (the nearest ones; LL: AudioLevelMaxChannels-ish).
const MAX_VOICES: usize = 32;
/// FMOD minimum distance (full volume closer than this).
const MIN_DISTANCE: f32 = 1.0;
/// AUDIO_LEVEL_ROLLOFF / AUDIO_LEVEL_UNDERWATER_ROLLOFF.
const ROLLOFF: f32 = 1.0;
const UNDERWATER_ROLLOFF: f32 = 5.0;
/// A one-shot sound not played by then is dropped (a late sound would
/// be out of place): fifteen seconds, the postponed-sound delay of the
/// Second Life viewer and Firestorm (`PostponedSoundData::
/// MAXIMUM_PLAY_DELAY`, indra/newview/llviewermessage.cpp), the same
/// delay a loop waits out at a crossing.
pub(crate) const ONE_SHOT_PATIENCE: Duration = Duration::from_secs(15);
/// Decoded sounds kept in memory besides the interface ones: the oldest
/// unused goes first past this count (LL_MAX_AUDIO_BUFFERS and
/// LLAudioEngine::getFreeBuffer, llaudio/llaudioengine.cpp)...
const MAX_DECODED_CLIPS: usize = 60;
/// ...or past this memory (interleaved f32 stereo at 48 kHz: about six
/// minutes of sound). A sound dropped is decoded again from the disk cache
/// when it is wanted again; one playing or waiting to play is never dropped.
const DECODED_BUDGET: usize = 128 << 20;
/// How often those limits are looked at while no sound arrives: what a
/// sound that ends lets go counts too.
const TRIM_EVERY: Duration = Duration::from_secs(5);

/// Collision sounds (LLMaterialTable::isCollisionSound: SL and OpenSim
/// material pairs, llmessage/sound_ids.cpp): EnableCollisionSounds.
pub const COLLISION: [u128; 56] = [
    0xbe7295c0_a158_11e1_b3dd_0804204c9a66,
    0xbe7295c0_a158_11e1_b3dd_0804205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0804206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0802204c9a66,
    0xbe7295c0_a158_11e1_b3dd_0802202c9a66,
    0xbe7295c0_a158_11e1_b3dd_0802205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0802206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0802203c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801204c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801202c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801201c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0801203c9a66,
    0xbe7295c0_a158_11e1_b3dd_0805205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0805206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0806205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0806206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800204c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800202c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800201c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800200c9a66,
    0xbe7295c0_a158_11e1_b3dd_0800203c9a66,
    0xbe7295c0_a158_11e1_b3dd_0803205c9a66,
    0xbe7295c0_a158_11e1_b3dd_0803206c9a66,
    0xbe7295c0_a158_11e1_b3dd_0803203c9a66,
    0xdce5fdd4_afe4_4ea1_822f_dd52cac46b08,
    0x51011582_fbca_4580_ae9e_1a5593f094ec,
    0x68d62208_e257_4d0c_bbe2_20c9ea9760bb,
    0x75872e8c_bc39_451b_9b0b_042d7ba36cba,
    0x6a45ba0b_5775_4ea8_8513_26008a17f873,
    0x992a6d1b_8c77_40e0_9495_4098ce539694,
    0x2de4da5a_faf8_46be_bac6_c4d74f1e5767,
    0x6e3fb0f7_6d9c_42ca_b86b_1122ff562d7d,
    0x14209133_4961_4acc_9649_53fc38ee1667,
    0xbc4a4348_cfcc_4e5e_908e_8a52a8915fe6,
    0x9e5c1297_6eed_40c0_825a_d9bcd86e3193,
    0xe534761c_1894_4b61_b20c_658a6fb68157,
    0x8761f73f_6cf9_4186_8aaa_0948ed002db1,
    0x874a26fd_142f_4173_8c5b_890cd846c74d,
    0x0e24a717_b97e_4b77_9c94_b59a5a88b2da,
    0x75cf3ade_9a5b_4c4d_bb35_f9799bda7fb2,
    0x153c8bf7_fb89_4d89_b263_47e58b1b4774,
    0x55c3e0ce_275a_46fa_82ff_e0465f5e8703,
    0x24babf58_7156_4841_9a3f_761bdbb8e237,
    0xaca261d8_e145_4610_9e20_9eff990f2c12,
    0x0642fba6_5dcf_4d62_8e7b_94dbb529d117,
    0x25a863e8_dc42_4e8a_a357_e76422ace9b5,
    0x9538f37c_456e_4047_81be_6435045608d4,
    0x8c0f84c3_9afd_4396_b5f5_9bca2c911c20,
    0xbe582e5d_b123_41a2_a150_454c39e961c8,
    0xc70141d4_ba06_41ea_bcbc_35ea81cb8335,
    0x7d1826f4_24c4_4aac_8c2e_eff45df37783,
    0x063c97d3_033a_4e9b_98d8_05c8074922cb,
];

pub fn is_collision(id: &Uuid) -> bool {
    COLLISION.contains(&id.as_u128())
}

#[derive(Default)]
struct Clip {
    clip: Option<Arc<SoundClip>>,
    /// 0 new, 1 reading the cache, 2 downloading, 3 ready, 4 failed,
    /// 5 decoded once then dropped from memory (read again when wanted).
    state: u8,
    failures: u32,
    gesture: bool,
    retry_at: Option<Instant>,
    /// Interface sound (or one made locally): never dropped from memory.
    kept: bool,
    /// Last time it was wanted or played (a tick of `SoundManager::used`).
    used: u64,
}

#[derive(Debug, Clone, Copy)]
struct Playing {
    voice: u64,
    started: Instant,
    /// None for loops.
    length: Option<Duration>,
    gain: (f32, f32),
    /// Direction last sent in the listener's frame, when rendered
    /// binaurally (3D sound for headphones); None when panned.
    direction: Option<Vec3>,
    /// Doppler rate last sent (1 unshifted).
    rate: f32,
}

/// How long a loop waits for its object to (re)appear before it is given
/// up: the Second Life viewer's postponed attached sounds wait this long
/// for their object (`PostponedSoundData::MAXIMUM_PLAY_DELAY`,
/// indra/newview/llviewermessage.cpp). At a region crossing an object —
/// or its parent — can be a few packets behind its sound. A one-shot
/// (`llPlaySound`) waits out [`ONE_SHOT_PATIENCE`] instead.
const OBJECT_MISSING_GRACE: Duration = Duration::from_secs(15);

/// Sound of an object (LLAudioSourceVO).
struct Source {
    owner: Uuid,
    sound: Uuid,
    gain: f32,
    flags: u8,
    /// Waiting to start (since).
    pending: Option<Instant>,
    /// When the current sound was asked for: a one-shot's deadline across
    /// mixer rejections, which must not renew its patience.
    asked: Instant,
    /// Whether `asked` came from a packet: a packet ahead of its object
    /// keeps its own deadline when the object's first snapshot (stamped
    /// at arrival) is applied after it. A snapshot-stamped ask may still
    /// be refreshed by a later stored ask (a blocked packet's restore).
    asked_by_packet: bool,
    /// Whether the queued successor's `queued_since` came from a packet.
    queued_by_packet: bool,
    /// llPlaySound queue (LL_SOUND_FLAG_QUEUE): next sound once this one ends.
    queued: Option<Uuid>,
    /// When the queued successor was asked for: promoted because its
    /// predecessor expired unplayed, its deadline counts from there
    /// instead of gaining a fresh patience at promotion.
    queued_since: Option<Instant>,
    playing: Option<Playing>,
    /// When the sound's object last left the store (absent, as opposed
    /// to merely unplaced): an absent object's sound waits out its
    /// grace from here instead of being deleted. Time spent merely
    /// unplaced in the store does not count against it.
    absent_since: Option<Instant>,
    /// Voice ID of the playback suspended by a missing object, if any:
    /// the identity Sound explorer Stop matches, so stopping its row
    /// cannot cancel a newer request from the same source.
    suspended_voice: Option<u64>,
    /// Voice IDs this same logical playback had before suspensions, so
    /// its older Sound explorer rows still stop it after it resumes.
    /// Cleared when a new request or a queued successor replaces it.
    retired_voices: Vec<u64>,
    /// Previous voice of this source whose stop the mixer's full queue
    /// dropped: its restart waits until that stop lands, other sounds'
    /// starts do not (the suspended voice counts the same way).
    stopped_voice: Option<u64>,
    /// Where the object was last heard from: a playing sound whose object
    /// is unplaced for a moment keeps this placement (see `update`).
    last_place: Option<LastPlace>,
}

/// A source's last placement, as `update` computed it while its object
/// was placed.
#[derive(Debug, Clone, Copy)]
struct LastPlace {
    /// World position for the cut-off radius and the Sound explorer (the
    /// wearer's for an attachment, getPosGlobal).
    origin: Vec3,
    /// The object's own render-space position.
    pos: Vec3,
    /// Played at the listener (a HUD).
    hud: bool,
    /// Velocity for the Doppler shift.
    velocity: Vec3,
    /// The main region's origin the positions above are relative to.
    /// A border crossing moves the main region: every render-space
    /// position shifts by the origin change, so a cached placement
    /// must be rebased or it lands a region away (cut-off and parcel
    /// checks then judge a place the sound is not at).
    main_origin: Option<Vec3>,
}

impl LastPlace {
    fn cache(world: &World, origin: Vec3, pos: Vec3, hud: bool, velocity: Vec3) -> Self {
        Self {
            origin,
            pos,
            hud,
            velocity,
            main_origin: world.main_origin().map(|(x, y)| Vec3::new(x as f32, y as f32, 0.0)),
        }
    }

    /// This placement in the world's current render frame: both
    /// positions shift by the main origin's move since it was cached,
    /// so their global places (and distances to the listener) hold.
    fn rebased(&self, world: &World) -> (Vec3, Vec3) {
        let shift = match (self.main_origin, world.main_origin()) {
            (Some(cached), Some((x, y))) => cached - Vec3::new(x as f32, y as f32, 0.0),
            _ => Vec3::ZERO,
        };
        (self.origin + shift, self.pos + shift)
    }
}

/// Promote the queued successor (if any) to the waiting sound. The
/// successor is filtered here, at promotion: one queued before its
/// asset was blocked must not start from the queue. `carry_ask` is
/// for a predecessor that expired unplayed: the successor then keeps
/// its own ask time, so it cannot play long after it was requested.
/// Behind a predecessor that played (or was taken down blocked) it
/// starts fresh, as a queued sound waits for its turn.
fn promote_queued(world: &World, id: &Uuid, s: &mut Source, now: Instant, carry_ask: bool) {
    if let Some(q) = s.queued.take() {
        let queued_since = s.queued_since.take();
        let queued_by_packet = s.queued_by_packet;
        s.suspended_voice = None;
        s.stopped_voice = None;
        s.retired_voices.clear();
        // the successor gets its own missing-object patience
        s.absent_since = None;
        let owner = if s.owner.is_nil() {
            world
                .objects
                .index_of_uuid(id)
                .and_then(|i| world.objects.get(i))
                .map_or(s.owner, |o| o.sound_owner())
        } else {
            s.owner
        };
        if !world.sound_blocked(id, &owner) && !world.sound_blacklisted(q, *id, owner) {
            s.sound = q;
            let since = if carry_ask { queued_since.unwrap_or(now) } else { now };
            s.pending = Some(since);
            s.asked = since;
            s.asked_by_packet = carry_ask && queued_by_packet;
        }
    }
}

/// Stop a world voice, remembering the stop when the mixer's command queue
/// is full and drops it: `update` resends it, so no loop keeps sounding
/// after its source ended or moved out of reach. False when the stop was
/// dropped and the voice may still sound.
fn stop(engine: Option<&AudioEngine>, retry: &mut Vec<u64>, voice: u64) -> bool {
    if let Some(e) = engine
        && !e.stop_world(voice)
    {
        if !retry.contains(&voice) {
            retry.push(voice);
        }
        return false;
    }
    true
}

/// A filtered loop can resume, but a one-shot and its queue are discarded.
/// In either case a new sound must wait for the previous voice to stop.
fn silence_attached(s: &mut Source, now: Instant, stop_voice: impl FnOnce(u64) -> bool) {
    if let Some(p) = s.playing.take() {
        if s.flags & FLAG_LOOP != 0 {
            s.suspended_voice = Some(p.voice);
        }
        if !stop_voice(p.voice) {
            s.stopped_voice = Some(p.voice);
        }
    }
    if s.flags & FLAG_LOOP != 0 {
        s.pending = Some(now);
    } else {
        s.pending = None;
        s.queued = None;
        s.queued_since = None;
        s.queued_by_packet = false;
    }
}

/// Sound triggered at a place (LLAudioEngine::triggerSound).
struct Triggered {
    local: bool,
    source: Uuid,
    owner: Uuid,
    sound: Uuid,
    /// Render-space position, or an object to follow.
    pos: Vec3,
    follow: Option<Uuid>,
    gain: f32,
    asked: Instant,
    playing: Option<Playing>,
}

/// What the scene needs from the app each frame.
pub struct Listener {
    pub pos: Vec3,
    /// Camera right axis (stereo panning).
    pub right: Vec3,
    /// Camera look and up axes (with `right`, the frame of the 3D sound).
    pub forward: Vec3,
    pub up: Vec3,
    pub underwater: bool,
    /// World sounds rendered binaurally, for headphones (Aurora's own,
    /// Preferences › Sound; off: panned, as in the Legacy Viewer).
    pub binaural: bool,
}

impl Listener {
    /// A listener at `pos` looking along `forward` (any length), the up of
    /// the world above it.
    pub fn looking(pos: Vec3, forward: Vec3, underwater: bool, binaural: bool) -> Listener {
        let forward = forward.normalize_or(Vec3::X);
        let right = forward.cross(Vec3::Z).normalize_or(Vec3::X);
        Listener {
            pos,
            right,
            forward,
            up: right.cross(forward).normalize_or(Vec3::Z),
            underwater,
            binaural,
        }
    }
}

/// Where world sounds and media are heard from (MediaSoundsEarLocation):
/// the camera, or the agent's position (audio_update_listener,
/// llvieweraudio.cpp; LLAudioSourceVO::isInCutOffRadius,
/// llaudiosourcevo.cpp; LLViewerMediaImpl::calculateInterest,
/// llviewermedia.cpp). Only the position moves: the listener keeps the
/// camera's axes and its underwater test, as there.
pub fn ear_position(ear: crate::settings::VoiceEar, camera: Vec3, agent: Vec3) -> Vec3 {
    match ear {
        crate::settings::VoiceEar::Camera => camera,
        crate::settings::VoiceEar::Avatar => agent,
    }
}

/// `AURORA_SOUND_HRTF=0|1`: the 3D sound for headphones forced off or on
/// for this launch, without saving it.
pub fn binaural_forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("AURORA_SOUND_HRTF").as_deref() {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    })
}

/// How a playing world sound is placed for the listener.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Placement {
    /// (left, right) gains.
    Panned((f32, f32)),
    /// Distance gain and direction in the listener's frame (x right, y
    /// ahead, z up), for the head-related filters.
    Binaural(f32, Vec3),
}

impl Placement {
    /// The gains recorded in `Playing` (the distance gain on both sides
    /// when binaural).
    fn gains(self) -> (f32, f32) {
        match self {
            Placement::Panned(g) => g,
            Placement::Binaural(g, _) => (g, g),
        }
    }
}

/// A binaural sound's direction is sent again once it turned by this much
/// (cos 1 degree): the mixer glides between them.
const DIRECTION_RESEND_COS: f32 = 0.999_85;

pub struct Origin {
    pub object: Uuid,
    pub owner: Uuid,
}

/// A world sound playing at a place this frame (not at the listener, as
/// HUD sounds are), for its occlusion (scene/sound_occlusion.rs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Audible {
    pub voice: u64,
    pub pos: Vec3,
    /// The object that plays it (an attached sound's object, a triggered
    /// sound's source), nil when unknown.
    pub emitter: Uuid,
}

pub struct SoundManager {
    pub history: history::History,
    previews: HashMap<Uuid, (Instant, Option<Playing>)>,
    clips: HashMap<Uuid, Clip>,
    /// Clock of `Clip::used`.
    used: u64,
    by_key: HashMap<u64, Uuid>,
    next_key: u64,
    cache_dir: PathBuf,
    rx: crossbeam_channel::Receiver<(Uuid, Option<Arc<SoundClip>>, bool)>,
    tx: crossbeam_channel::Sender<(Uuid, Option<Arc<SoundClip>>, bool)>,
    /// Object sounds by object id.
    sources: HashMap<Uuid, Source>,
    /// One-shots to mark consumed in the object snapshots after this pass.
    discarded: Vec<(Uuid, Uuid)>,
    triggered: Vec<Triggered>,
    /// Interface sounds waiting for their clip.
    ui_pending: Vec<(Uuid, Instant)>,
    next_voice: u64,
    /// Sound cut-off radius of objects (llSetSoundRadius), from their updates.
    radius: HashMap<Uuid, f32>,
    /// The world sounds playing at a place, from the last update.
    audible: Vec<Audible>,
    /// The Doppler shift's factor and the listener's velocity, set by the
    /// app before each update.
    pub doppler: doppler::Doppler,
    /// Where the muffled sounds are heard from, from the occlusion
    /// (scene/sound_occlusion.rs).
    pub heard: heard::Heard,
    /// World voices whose stop the mixer's full command queue dropped:
    /// resent by `update` until the stop lands.
    stops_retry: Vec<u64>,
    /// Removing a loop drops its Source, but the mixer can still own the voice.
    removed_loop_stops: HashMap<Uuid, u64>,
    /// When the decoded sounds were last held against their limits.
    trimmed: Option<Instant>,
    /// Dropped sources since the last per-minute summary, by kind
    /// (loops, one-shots), and how many of them belonged to parked
    /// objects: the summary line is how much a busy crossing loses
    /// without counting the drop lines themselves.
    drops_since_summary: (u64, u64),
    /// The parked share of `drops_since_summary`.
    parked_drops_since_summary: u64,
    /// When the last drop summary was emitted.
    last_drop_summary: Option<Instant>,
    /// When the mixer was last told which Sfx voices this manager still
    /// owns ([`RETAIN_EVERY`]).
    retained_at: Option<Instant>,
}

/// How often the mixer is told which world voices of the Sfx channel the
/// sound manager still plays, so that it fades out any other loop (issue
/// #6248: a detached attachment's loop sounding on, untracked). A safety
/// net: the stops the full queue drops are already retried
/// (`stops_retry`), and no path that loses a stop is reproduced yet. Every
/// Sfx world voice is this manager's.
const RETAIN_EVERY: Duration = Duration::from_secs(1);

/// The disk cache file of sound `id` in the store `cache_dir`.
pub fn cache_file(cache_dir: &Path, id: &Uuid) -> PathBuf {
    crate::cache::path(cache_dir, "sound", id, "ogg")
}

impl SoundManager {
    /// pipeline.cpp walks every audio source, including sources whose
    /// object is invisible and triggered sounds without a drawable.
    pub fn beacon_sources(&self, world: &World, now: Instant) -> Vec<(Option<usize>, Vec3)> {
        let position = |id: &Uuid| {
            let idx = world.objects.index_of_uuid(id)?;
            let (pos, _, hud) = Scene::object_transform(world, idx, now, 0)?;
            (!hud).then_some((Some(idx), pos))
        };
        self.sources
            .iter()
            .filter(|(_, source)| source.playing.is_some() || source.pending.is_some())
            .filter_map(|(id, _)| position(id))
            .chain(
                self.triggered
                    .iter()
                    .map(|s| s.follow.as_ref().and_then(position).unwrap_or((None, s.pos))),
            )
            .collect()
    }

    pub fn new(cache_dir: PathBuf) -> SoundManager {
        let _ = std::fs::create_dir_all(cache_dir.join("sound"));
        let (tx, rx) = crossbeam_channel::unbounded();
        SoundManager {
            history: Default::default(),
            previews: HashMap::new(),
            clips: HashMap::new(),
            used: 0,
            by_key: HashMap::new(),
            next_key: 1,
            cache_dir,
            rx,
            tx,
            sources: HashMap::new(),
            discarded: Vec::new(),
            triggered: Vec::new(),
            ui_pending: Vec::new(),
            next_voice: 1,
            radius: HashMap::new(),
            audible: Vec::new(),
            doppler: Default::default(),
            heard: Default::default(),
            stops_retry: Vec::new(),
            removed_loop_stops: HashMap::new(),
            trimmed: None,
            drops_since_summary: (0, 0),
            parked_drops_since_summary: 0,
            last_drop_summary: None,
            retained_at: None,
        }
    }

    /// The Sfx world voices this manager still plays: its sources' and its
    /// triggered sounds' (previews play on the Ui channel).
    fn owned_voices(&self) -> Vec<u64> {
        self.sources
            .values()
            .filter_map(|s| s.playing.map(|p| p.voice))
            .chain(self.triggered.iter().filter_map(|t| t.playing.map(|p| p.voice)))
            .collect()
    }

    /// Tell the mixer which Sfx world voices are still ours, at most every
    /// [`RETAIN_EVERY`] unless `now_anyway`: any other loop fades out, so
    /// no loop outlives the source that started it.
    fn retain_owned(&mut self, engine: Option<&AudioEngine>, now: Instant, now_anyway: bool) {
        let Some(e) = engine else {
            return;
        };
        if !now_anyway && self.retained_at.is_some_and(|at| now.duration_since(at) < RETAIN_EVERY) {
            return;
        }
        // (a list the full queue dropped goes again next frame)
        if e.retain_world(Channel::Sfx, &self.owned_voices()) {
            self.retained_at = Some(now);
        }
    }

    /// Another grid's store (`Scene::change_store`): its sounds have their
    /// own ids, and the same id can be another recording there. The interface
    /// sounds are read again from it, the other ones as they are wanted.
    /// Replies on their way for the grid left are lost with their channel.
    pub fn change_grid(&mut self, cache_dir: PathBuf) {
        let _ = std::fs::create_dir_all(cache_dir.join("sound"));
        self.cache_dir = cache_dir;
        (self.tx, self.rx) = crossbeam_channel::unbounded();
        self.by_key.clear();
        let waiting: HashSet<Uuid> = self.ui_pending.iter().map(|(id, _)| *id).collect();
        self.clips.retain(|id, clip| {
            let again = clip.kept || waiting.contains(id);
            *clip = Clip {
                kept: clip.kept,
                gesture: clip.gesture,
                used: clip.used,
                ..Default::default()
            };
            again
        });
    }

    /// A sound made locally (offline demo): kept, as no cache holds it.
    pub fn insert(&mut self, id: Uuid, clip: SoundClip) {
        self.clips.insert(
            id,
            Clip {
                clip: Some(Arc::new(clip)),
                state: 3,
                failures: 0,
                gesture: false,
                retry_at: None,
                kept: true,
                used: 0,
            },
        );
    }

    /// Ask for a sound (PreloadSound, or before playing it).
    pub fn want(&mut self, id: Uuid) {
        if id.is_nil() {
            return;
        }
        self.used += 1;
        let c = self.clips.entry(id).or_default();
        c.used = self.used;
        if c.state == 5 {
            c.state = 0;
        }
    }

    /// LLGestureMgr::playGesture's priority sound preload. Re-rank an
    /// existing queued download too, without sending a duplicate request.
    pub fn preload_gesture(&mut self, id: Uuid, fetcher: &Fetcher) {
        if id.is_nil() {
            return;
        }
        self.want(id);
        let clip = self.clips.get_mut(&id).expect("want registered the sound");
        if !clip.gesture {
            clip.gesture = true;
            for (&key, asset) in &self.by_key {
                if *asset == id {
                    fetcher.reprioritise(key, urgent::GESTURE);
                }
            }
        }
    }

    /// An interface sound: wanted, and kept in memory once decoded.
    pub fn want_kept(&mut self, id: Uuid) {
        self.want(id);
        if let Some(c) = self.clips.get_mut(&id) {
            c.kept = true;
        }
    }

    /// A cache miss still needs its first HTTP request; a failed download
    /// lets the gesture continue, as LLGestureMgr::onAssetLoadComplete does.
    pub fn asset_settled(&self, id: &Uuid) -> bool {
        self.clips
            .get(id)
            .is_some_and(|entry| matches!(entry.state, 3 | 5) || (entry.state == 4 && entry.failures > 0))
    }

    fn ready(&mut self, id: &Uuid) -> Option<Arc<SoundClip>> {
        let c = self.clips.get_mut(id)?;
        let clip = c.clip.clone()?;
        self.used += 1;
        c.used = self.used;
        Some(clip)
    }

    fn failed(&self, id: &Uuid) -> bool {
        self.clips.get(id).is_some_and(|c| c.state == 4 && c.failures > 3)
    }

    pub fn discard_denied_one_shot(&mut self, object: Uuid, sound: AttachedSound, allowed: bool) -> bool {
        let denied = !allowed && !sound.id.is_nil() && sound.flags & FLAG_LOOP == 0;
        if denied {
            self.discarded.push((object, sound.id));
        }
        denied
    }

    /// Mute and blacklist recovery consult the object's latest sound even
    /// after Scene has discarded it. Invalidate just that one-shot, leaving
    /// loops, unrelated sounds and newer object updates intact.
    pub fn forget_discarded(&mut self, world: &mut World) {
        for (object, sound) in self.discarded.drain(..) {
            if let Some(idx) = world.objects.index_of_uuid(&object)
                && let Some(o) = world.objects.get_mut_untracked(idx)
                && !o.sound_update
                && o.sound.id == sound
                && o.sound.flags & FLAG_LOOP == 0
            {
                o.sound_discarded = true;
            }
        }
    }

    #[cfg(test)]
    pub fn set_attached_filtered(&mut self, engine: Option<&AudioEngine>, object: Uuid, sound: AttachedSound, allowed: bool) {
        self.admit_sound(engine, object, sound, Instant::now(), true, allowed);
    }

    /// Re-sent snapshots still update attenuation, even after filtering.
    pub fn admit_snapshot(&mut self, engine: Option<&AudioEngine>, o: &crate::world::objects::Object, now: Instant, allowed: bool) {
        if o.sound_discarded {
            self.set_radius(o.full_id, o.sound.radius);
        } else {
            self.admit_sound(engine, o.full_id, o.sound, o.sound_asked.unwrap_or(now), false, allowed);
        }
    }

    /// Packets carry a fresh deadline. A snapshot keeps the original one,
    /// including when it is restored after a block or a region crossing.
    pub fn admit_sound(
        &mut self,
        engine: Option<&AudioEngine>,
        object: Uuid,
        sound: AttachedSound,
        asked: Instant,
        new_request: bool,
        allowed: bool,
    ) {
        if !new_request {
            self.set_radius(object, sound.radius);
        }
        if self.discard_denied_one_shot(object, sound, allowed) {
            if let Some(s) = self.sources.get_mut(&object) {
                if s.flags & FLAG_LOOP != 0 {
                    self.set_attached_at(engine, object, Uuid::nil(), 0.0, FLAG_STOP, asked, new_request);
                } else if sound.flags & FLAG_QUEUE == 0 {
                    silence_attached(s, asked, |voice| stop(engine, &mut self.stops_retry, voice));
                }
            }
            return;
        }
        self.attach_filtered_at(
            engine,
            object,
            sound.id,
            sound.gain,
            sound.flags,
            asked,
            new_request,
            Instant::now(),
            allowed,
        );
    }

    /// LLViewerObject::setAttachedSound for a new AttachedSound packet:
    /// a fresh request, asked now, even when it repeats the sound and
    /// flags already pending (a second horn press is a new request,
    /// not a re-send of the first). Production packets carry their
    /// stamp through `set_attached_at`; this is the tests' shorthand.
    #[cfg(test)]
    pub fn set_attached(&mut self, engine: Option<&AudioEngine>, object: Uuid, sound: Uuid, gain: f32, flags: u8) {
        self.set_attached_at(engine, object, sound, gain, flags, Instant::now(), true);
    }

    /// LLViewerObject::setAttachedSound with the request time the
    /// caller carries. `new_request` is a new AttachedSound packet:
    /// its `asked` becomes the deadline even when the same sound is
    /// already pending. A stored snapshot re-applied by an object
    /// update (`new_request` false) keeps its original `asked`, and
    /// an expired snapshot never revives its sound.
    pub fn set_attached_at(
        &mut self,
        engine: Option<&AudioEngine>,
        object: Uuid,
        sound: Uuid,
        gain: f32,
        flags: u8,
        asked: Instant,
        new_request: bool,
    ) {
        self.attach_at(engine, object, sound, gain, flags, asked, new_request, Instant::now());
    }

    fn attach_at(
        &mut self,
        engine: Option<&AudioEngine>,
        object: Uuid,
        sound: Uuid,
        gain: f32,
        flags: u8,
        asked: Instant,
        new_request: bool,
        now: Instant,
    ) {
        self.attach_filtered_at(engine, object, sound, gain, flags, asked, new_request, now, true);
    }

    fn attach_filtered_at(
        &mut self,
        engine: Option<&AudioEngine>,
        object: Uuid,
        sound: Uuid,
        gain: f32,
        flags: u8,
        asked: Instant,
        new_request: bool,
        now: Instant,
        allowed: bool,
    ) {
        let gain = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 0.0 };
        if sound.is_nil() {
            let Some(s) = self.sources.get_mut(&object) else {
                return;
            };
            if s.flags & FLAG_LOOP != 0 {
                // llStopSound removes the loop, not its outstanding stop.
                if let Some(p) = s.playing
                    && !stop(engine, &mut self.stops_retry, p.voice)
                {
                    s.stopped_voice = Some(p.voice);
                }
                if let Some(voice) = s.stopped_voice.or(s.suspended_voice)
                    && self.stops_retry.contains(&voice)
                {
                    self.removed_loop_stops.insert(object, voice);
                }
                self.sources.remove(&object);
            } else {
                if flags & FLAG_STOP != 0 {
                    if let Some(p) = s.playing.take() {
                        stop(engine, &mut self.stops_retry, p.voice);
                    }
                    s.pending = None;
                }
                // a nil snapshot ends the request: a later snapshot of
                // the same sound is a fresh ask of its own, not an
                // unchanged replay of the expired packet
                s.asked_by_packet = false;
            }
            return;
        }
        // already looping this sound: only the volume changes
        if flags & FLAG_LOOP != 0
            && let Some(s) = self.sources.get_mut(&object)
            && s.flags & FLAG_LOOP != 0
            && s.sound == sound
            && (s.playing.is_some() || s.pending.is_some())
        {
            s.gain = gain;
            return;
        }
        // a pending one-shot re-applied unchanged from its stored
        // snapshot (every object update re-applies its sound): only
        // the volume changes, so its deadline stays the first ask
        // instead of sliding with each re-send across a string of
        // crossings. A new packet for the same sound is a new
        // request and falls through with its own deadline below.
        // A snapshot carrying a later first ask (its packet reached
        // the store before this source saw it, split packets at a
        // crossing) refreshes the deadline to that ask: later is
        // the packet's own time, never a slide.
        if !new_request
            && flags & FLAG_LOOP == 0
            && let Some(s) = self.sources.get_mut(&object)
            && s.flags & FLAG_LOOP == 0
            && s.sound == sound
            && s.flags == flags
            && s.playing.is_none()
            && s.pending.is_some()
        {
            s.gain = gain;
            // a packet's own ask is the deadline: the object's first
            // snapshot is stamped when the object arrives, possibly long
            // after its packet, and must not extend it. A snapshot-stamped
            // ask may still refresh to a later stored ask (a blocked
            // packet's restore replays its recorded ask).
            if asked > s.asked && !s.asked_by_packet && !(s.queued == Some(sound) && s.queued_since == Some(asked)) {
                s.asked = asked;
                s.pending = Some(asked);
            }
            return;
        }
        // Reapplying the request that is already playing only changes gain.
        // Matched by sound and flags, not by ask time: a queued successor
        // promoted after its predecessor played runs on its promotion
        // deadline while its stored snapshot still carries its packet ask.
        if !new_request
            && flags & FLAG_LOOP == 0
            && let Some(s) = self.sources.get_mut(&object)
            && s.sound == sound
            && s.flags == flags
            && s.playing.is_some()
        {
            s.gain = gain;
            return;
        }
        // an unchanged replay of a packet-asked one-shot whose packet
        // deadline has passed is refused even when the snapshot's own
        // (later) ask is still inside its patience: the expiry above
        // left the packet ask in the source, and the general path below
        // would re-pend it on the snapshot's later ask and play it late
        if !new_request
            && flags & FLAG_LOOP == 0
            && let Some(s) = self.sources.get(&object)
            && s.sound == sound
            && s.flags == flags
            && s.playing.is_none()
            && s.pending.is_none()
            && s.asked_by_packet
            && now.saturating_duration_since(s.asked) > ONE_SHOT_PATIENCE
        {
            return;
        }
        // a stored snapshot past its deadline never revives its
        // one-shot: an unchanged object update arriving after the
        // sound expired (or was dropped) must not restart it with a
        // fresh patience. A sound still playing is left alone.
        if !new_request && flags & FLAG_LOOP == 0 && now.saturating_duration_since(asked) > ONE_SHOT_PATIENCE {
            log::debug!(
                "sound: source {object} snapshot replay refused, asked {}s ago (already past its patience)",
                now.saturating_duration_since(asked).as_secs()
            );
            return;
        }
        if allowed {
            self.want(sound);
        }
        let created = !self.sources.contains_key(&object);
        let s = self.sources.entry(object).or_insert(Source {
            owner: Uuid::nil(),
            sound,
            gain,
            flags,
            pending: None,
            asked,
            asked_by_packet: new_request,
            queued: None,
            queued_since: None,
            queued_by_packet: false,
            playing: None,
            absent_since: None,
            suspended_voice: None,
            retired_voices: Vec::new(),
            stopped_voice: None,
            last_place: None,
        });
        if created {
            // where a fresh source came from is what tells a packet
            // ahead of its object from a snapshot waking a dead sound
            log::debug!(
                "sound: source {object} created by {} ({})",
                if new_request { "packet" } else { "snapshot" },
                if flags & FLAG_LOOP != 0 { "loop" } else { "one-shot" }
            );
        }
        let queue = flags & FLAG_QUEUE != 0;
        s.gain = gain;
        // after the current one: a playing one-shot, or one waiting to
        // play or restart (suspended by a missing object, its queued
        // successor must wait behind it instead of replacing it)
        if queue && (s.playing.is_some_and(|p| p.length.is_some()) || (s.pending.is_some() && s.flags & FLAG_LOOP == 0)) {
            s.queued = Some(sound);
            s.queued_since = Some(asked);
            s.queued_by_packet = new_request;
            s.flags = flags;
            return;
        }
        // not queued: stop the current sound first (SL-1541)
        if let Some(p) = s.playing.take()
            && !stop(engine, &mut self.stops_retry, p.voice)
        {
            s.stopped_voice = Some(p.voice);
        }
        s.sound = sound;
        s.flags = flags;
        s.queued = None;
        s.queued_since = None;
        s.queued_by_packet = false;
        s.pending = Some(asked);
        s.asked = asked;
        s.asked_by_packet = new_request;
        // a new request replaces any suspended playback's identity and
        // gets its own missing-object patience; a stop of the previous
        // playback that the queue dropped still gates this source's
        // first start, until it lands
        if s.suspended_voice.is_some_and(|v| self.stops_retry.contains(&v)) {
            s.stopped_voice = s.suspended_voice;
        }
        s.suspended_voice = None;
        s.retired_voices.clear();
        s.absent_since = None;
    }

    /// AttachedSoundGainChange (llAdjustSoundVolume).
    pub fn set_gain(&mut self, object: Uuid, gain: f32) {
        if let Some(s) = self.sources.get_mut(&object) {
            s.gain = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 0.0 };
        }
    }

    /// Sound cut-off radius of an object (0 = none).
    pub fn set_radius(&mut self, object: Uuid, radius: f32) {
        if radius >= 0.1 {
            self.radius.insert(object, radius);
        } else {
            self.radius.remove(&object);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_radius(&self, object: Uuid) -> Option<f32> {
        self.radius.get(&object).copied()
    }

    /// A sound played once at a place (or following an object).
    pub fn trigger(&mut self, sound: Uuid, pos: Vec3, follow: Option<Uuid>, gain: f32) {
        let source = follow.unwrap_or_default();
        self.enqueue_trigger(
            sound,
            pos,
            follow,
            gain,
            Origin {
                object: source,
                owner: source,
            },
            true,
        );
    }

    pub fn trigger_owned(&mut self, sound: Uuid, pos: Vec3, follow: Option<Uuid>, gain: f32, origin: Origin) {
        self.enqueue_trigger(sound, pos, follow, gain, origin, false);
    }

    fn enqueue_trigger(&mut self, sound: Uuid, pos: Vec3, follow: Option<Uuid>, gain: f32, origin: Origin, local: bool) {
        let gain = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 0.0 };
        if sound.is_nil() || gain < f32::EPSILON * 2.0 || self.triggered.len() > 128 {
            return;
        }
        self.want(sound);
        self.triggered.push(Triggered {
            local,
            source: origin.object,
            owner: origin.owner,
            sound,
            pos,
            follow,
            gain,
            asked: Instant::now(),
            playing: None,
        });
    }

    /// An interface sound (Ui channel, not placed).
    pub fn play_ui(&mut self, engine: Option<&AudioEngine>, sound: Uuid) {
        match (self.ready(&sound), engine) {
            (Some(c), Some(e)) => e.play_clip(Channel::Ui, &c, 1.0),
            _ => {
                self.want(sound);
                self.ui_pending.push((sound, Instant::now()));
            }
        }
    }

    /// Stop everything (the session ends: logout or disconnect).
    pub fn clear(&mut self, engine: Option<&AudioEngine>) {
        self.stop_previews(engine);
        self.history.sync(std::iter::empty(), Instant::now());
        for s in self.sources.values() {
            if let Some(p) = s.playing {
                stop(engine, &mut self.stops_retry, p.voice);
            }
        }
        for t in &self.triggered {
            if let Some(p) = t.playing {
                stop(engine, &mut self.stops_retry, p.voice);
            }
        }
        self.sources.clear();
        self.discarded.clear();
        self.removed_loop_stops.clear();
        self.triggered.clear();
        // and whatever Sfx voice was lost track of before: nothing of the
        // session left sounds once it has ended
        self.retained_at = None;
        self.retain_owned(engine, Instant::now(), true);
        self.radius.clear();
        self.audible.clear();
        self.heard = Default::default();
    }

    /// Send again what [`Self::clear`] could not hand to a full mixer queue
    /// (its stops and its last retain list). Called on the frames without a
    /// session, where `update` does not run: a loop of the session left
    /// would otherwise sound on over the login screen. Nothing once sent.
    pub fn finish_clear(&mut self, engine: Option<&AudioEngine>) {
        let Some(e) = engine else {
            return;
        };
        self.stops_retry.retain(|&voice| !e.stop_world(voice));
        if self.retained_at.is_none() {
            self.retain_owned(engine, Instant::now(), true);
        }
    }

    // ------------------------------------------------------------ assets

    /// Cache reads and downloads of the wanted sounds.
    pub fn fetch(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>) {
        let mut decoded = false;
        while let Ok((id, clip, from_cache)) = self.rx.try_recv() {
            if let Some(c) = self.clips.get_mut(&id) {
                match clip {
                    Some(clip) => {
                        c.clip = Some(clip);
                        c.state = 3;
                        decoded = true;
                    }
                    None if from_cache => c.state = 4,
                    None => {
                        c.state = 4;
                        c.failures += 1;
                        c.retry_at = Some(Instant::now() + Duration::from_secs(30));
                    }
                }
            }
        }
        let now = Instant::now();
        if decoded || self.trimmed.is_none_or(|t| now.duration_since(t) >= TRIM_EVERY) {
            self.trimmed = Some(now);
            self.drop_unused_clips(MAX_DECODED_CLIPS, DECODED_BUDGET);
        }
        for (id, c) in self.clips.iter_mut() {
            if c.retry_at.is_some_and(|t| now < t) {
                continue;
            }
            if c.state == 0 {
                c.state = 1;
                let path = cache_file(&self.cache_dir, id);
                let tx = self.tx.clone();
                let id = *id;
                jobs.spawn(move || {
                    // (a failed decode is a cache miss: the sound is downloaded)
                    let clip = super::jobs::caught(|| {
                        crate::cache::read_touch(&path)
                            .ok()
                            .and_then(|d| SoundClip::decode_asset(&d).ok())
                            .map(Arc::new)
                    })
                    .flatten();
                    let _ = tx.send((id, clip, true));
                    JobResult::Done
                });
            } else if c.state == 4 && c.failures <= 3 {
                let Some(base) = viewer_asset else {
                    continue;
                };
                let key = FETCH_KIND_SOUND | self.next_key;
                self.next_key += 1;
                self.by_key.insert(key, *id);
                c.state = 2;
                fetcher.request(FetchRequest {
                    key,
                    url: super::textures::asset_url(base, "sound_id", id),
                    range: None,
                    // sounds are small and late ones are useless
                    priority: if c.gesture { urgent::GESTURE } else { urgent::SOUND },
                    lane: Lane::Urgent,
                    accept: "*/*",
                });
            }
        }
    }

    /// Gaming mode (app/gaming_mode.rs): every decoded sound nothing plays
    /// or waits for goes, with the same protections as the budget's (the
    /// interface sounds, those playing, queued, triggered, previewed); each
    /// is decoded again from the disk cache when it is wanted. Not in the
    /// Legacy Viewer.
    pub fn release_idle(&mut self) {
        self.drop_unused_clips(0, 0);
    }

    /// Drops the least recently used decoded sounds past
    /// [`MAX_DECODED_CLIPS`] or [`DECODED_BUDGET`], except the kept ones
    /// and those playing or waiting to play (LLAudioEngine::getFreeBuffer
    /// takes over the oldest buffer not in use).
    fn drop_unused_clips(&mut self, max_clips: usize, budget: usize) {
        let held = |c: &Clip| c.clip.as_ref().filter(|_| !c.kept).map(|clip| clip.memory_bytes());
        let (mut count, mut bytes) = self
            .clips
            .values()
            .filter_map(held)
            .fold((0usize, 0usize), |(n, b), size| (n + 1, b + size));
        if count <= max_clips && bytes <= budget {
            return;
        }
        let wanted: HashSet<Uuid> = self
            .sources
            .values()
            // (an object keeps its last sound's entry once it is over, for
            // as long as it is there: that sound is idle)
            .flat_map(|s| [(s.playing.is_some() || s.pending.is_some()).then_some(s.sound), s.queued])
            .flatten()
            .chain(self.triggered.iter().map(|t| t.sound))
            .chain(self.previews.keys().copied())
            .chain(self.ui_pending.iter().map(|(id, _)| *id))
            .collect();
        let mut idle: Vec<(u64, Uuid, usize)> = self
            .clips
            .iter()
            .filter(|(id, c)| !wanted.contains(*id) && c.clip.as_ref().is_some_and(|clip| !clip.is_shared()))
            .filter_map(|(id, c)| Some((c.used, *id, held(c)?)))
            .collect();
        idle.sort_unstable_by_key(|&(used, ..)| used);
        for (_, id, size) in idle {
            if count <= max_clips && bytes <= budget {
                break;
            }
            if let Some(c) = self.clips.get_mut(&id) {
                c.clip = None;
                c.state = 5;
            }
            count -= 1;
            bytes -= size;
        }
    }

    pub fn on_fetch(&mut self, r: FetchResult, jobs: &Jobs) {
        let Some(id) = self.by_key.remove(&r.key) else {
            return;
        };
        match r.data {
            Ok(d) => {
                let path = cache_file(&self.cache_dir, &id);
                let (tx, disk) = (self.tx.clone(), jobs.raw_writer());
                jobs.kept().spawn(move || {
                    // (a failed decode counts as a failure: retried later)
                    let clip = super::jobs::caught(|| match SoundClip::decode_asset(&d) {
                        Ok(c) => Some(Arc::new(c)),
                        Err(e) => {
                            // A warning, as the Legacy Viewer's "Bad asset" in
                            // LLVorbisDecodeState::initDecode: the sound stays silent.
                            log::warn!("sound {id} not decoded: {e}");
                            None
                        }
                    })
                    .flatten();
                    let good = clip.is_some();
                    let _ = tx.send((id, clip, false));
                    if good {
                        disk.keep(path, d);
                    }
                    JobResult::Done
                });
            }
            Err(_) => {
                if let Some(c) = self.clips.get_mut(&id) {
                    c.state = 4;
                    c.failures += 1;
                    // missing (404, or the asset CDN's 403, #1859): asked
                    // again in ten minutes, not every ten seconds
                    let missing = aurora_net::fetch::asset_missing(r.status);
                    c.retry_at = Some(Instant::now() + Duration::from_secs(if missing { 600 } else { 10 }));
                }
            }
        }
    }

    // ------------------------------------------------------------ playback

    /// The distance attenuation at `d` metres (FMOD's inverse rolloff).
    fn attenuation(l: &Listener, d: f32) -> f32 {
        let rolloff = if l.underwater { UNDERWATER_ROLLOFF } else { ROLLOFF };
        if d <= MIN_DISTANCE {
            1.0
        } else {
            MIN_DISTANCE / (MIN_DISTANCE + rolloff * (d - MIN_DISTANCE))
        }
    }

    /// (left, right) gains of a sound at `pos` for the listener.
    fn gains(l: &Listener, pos: Vec3, gain: f32) -> (f32, f32) {
        let to = pos - l.pos;
        let d = to.length();
        let g = gain * Self::attenuation(l, d);
        // constant power panning, centered at 0.707 x sqrt 2 = 1 per side
        let pan = if d > 1e-3 { (to / d).dot(l.right).clamp(-1.0, 1.0) } else { 0.0 };
        let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        let s = std::f32::consts::SQRT_2;
        ((a.cos() * s).min(1.0) * g, (a.sin() * s).min(1.0) * g)
    }

    /// The placement of a sound at `pos`: binaural when the listener wants
    /// it, except at the listener's head (HUD sounds, a source at the
    /// camera), which stays centred as panned.
    fn placement(l: &Listener, pos: Vec3, gain: f32, at_listener: bool) -> Placement {
        let to = pos - l.pos;
        if !l.binaural || at_listener || to.length() <= 1e-3 {
            return Placement::Panned(Self::gains(l, pos, gain));
        }
        let d = to.length();
        let dir = to / d;
        Placement::Binaural(
            gain * Self::attenuation(l, d),
            Vec3::new(dir.dot(l.right), dir.dot(l.forward), dir.dot(l.up)),
        )
    }

    /// Plays the mixer dropped at its voice cap never sounded, though the
    /// command queue accepted them: un-believe those voices so their
    /// sounds start again (a loop pending, a one-shot within its
    /// patience) instead of a phantom "playing" nothing restarts.
    fn reconcile_dropped(&mut self, dropped: &[u64], now: Instant) {
        if dropped.is_empty() {
            return;
        }
        for s in self.sources.values_mut() {
            if s.playing.is_some_and(|p| dropped.contains(&p.voice)) {
                s.playing = None;
                // a one-shot keeps its original deadline (`asked`): the
                // placed-branch patience check drops it then, however
                // often the mixer rejects it meanwhile; a loop retries freely
                s.pending = Some(if s.flags & FLAG_LOOP != 0 { now } else { s.asked });
            }
        }
        for t in &mut self.triggered {
            if t.playing.is_some_and(|p| dropped.contains(&p.voice)) {
                t.playing = None;
            }
        }
        for (_, playing) in self.previews.values_mut() {
            if playing.is_some_and(|p| dropped.contains(&p.voice)) {
                *playing = None;
            }
        }
        for &voice in dropped {
            self.heard.forget(voice);
        }
    }

    /// The audio output just opened: what was believed playing until now,
    /// without an engine, never sounded and starts as after a drop.
    pub fn engine_arrived(&mut self, now: Instant) {
        // (not a one-shot over by now, which the next `update` ends)
        let lasts = |p: &Playing| p.length.is_none_or(|len| now.duration_since(p.started) < len);
        let unheard: Vec<u64> = (self.sources.values().map(|s| s.playing))
            .chain(self.triggered.iter().map(|t| t.playing))
            .chain(self.previews.values().map(|(_, playing)| *playing))
            .flatten()
            .filter(lasts)
            .map(|p| p.voice)
            .collect();
        // the restart continues that playback: the Sound explorer row it had
        // still stops it
        for s in self.sources.values_mut() {
            if let Some(p) = s.playing.filter(lasts) {
                s.suspended_voice = Some(p.voice);
            }
        }
        self.reconcile_dropped(&unheard, now);
    }

    /// Start, place and end the sounds (every frame).
    pub fn update(&mut self, engine: Option<&AudioEngine>, world: &World, l: &Listener, now: Instant) {
        if let Some(e) = engine {
            let dropped = e.take_dropped_world();
            self.reconcile_dropped(&dropped, now);
        }
        // stops the mixer's full command queue dropped earlier, resent
        // until they land (a kept voice here would sound on for good)
        if let Some(e) = engine {
            self.stops_retry.retain(|&voice| !e.stop_world(voice));
        }
        self.removed_loop_stops.retain(|_, voice| self.stops_retry.contains(voice));
        self.update_previews(engine, world, now);
        // Blacklist checks cover pending assets and already playing sounds,
        // including AttachedSound packets whose snapshot still contains nil.
        let blocked: Vec<_> = self
            .sources
            .iter()
            .filter_map(|(id, s)| {
                let owner = world
                    .objects
                    .index_of_uuid(id)
                    .and_then(|i| world.objects.get(i))
                    .map_or(s.owner, |o| if s.owner.is_nil() { o.sound_owner() } else { s.owner });
                (world.sound_blocked(id, &owner) || world.sound_blacklisted(s.sound, *id, owner)).then_some(*id)
            })
            .collect();
        for id in blocked {
            // a queued successor that is itself allowed outlives a
            // blocked predecessor: promote it (filtered there) instead
            // of dropping the whole source with the blocked asset
            let mut promoted = false;
            if let Some(s) = self.sources.get_mut(&id)
                && s.queued.is_some()
            {
                if let Some(p) = s.playing.take() {
                    stop(engine, &mut self.stops_retry, p.voice);
                }
                let before = s.sound;
                promote_queued(world, &id, s, now, false);
                promoted = s.sound != before;
            }
            if !promoted
                && let Some(s) = self.sources.remove(&id)
                && let Some(p) = s.playing
            {
                stop(engine, &mut self.stops_retry, p.voice);
            }
        }
        self.triggered.retain(|t| {
            if !world.sound_blocked(&t.source, &t.owner)
                && !world.sound_blacklisted(t.sound, t.source, t.owner)
                && (t.local || world.friend_sound_allowed(t.source, t.owner))
            {
                return true;
            }
            if let Some(p) = t.playing {
                stop(engine, &mut self.stops_retry, p.voice);
            }
            false
        });
        // interface sounds whose clip arrived
        let mut ui_play = Vec::new();
        self.ui_pending.retain(|(id, at)| {
            if self.clips.get(id).is_some_and(|c| c.clip.is_some()) {
                ui_play.push(*id);
                return false;
            }
            now.duration_since(*at) < Duration::from_secs(3)
        });
        if let Some(e) = engine {
            for id in ui_play {
                if let Some(c) = self.ready(&id) {
                    e.play_clip(Channel::Ui, &c, 1.0);
                }
            }
        }

        // positions; objects gone stop their sound
        let pos_of = |id: &Uuid| {
            let idx = world.objects.index_of_uuid(id)?;
            let (pos, _, hud) = Scene::object_transform(world, idx, now, 0)?;
            Some((idx, pos, hud))
        };
        let mut gone: Vec<(Uuid, &'static str)> = Vec::new();
        // Candidates: (distance, kind, key, audio position, within cut-off,
        // played at the listener, velocity for the Doppler shift).
        let mut active: Vec<(f32, usize, Uuid, Vec3, bool, bool, Vec3)> = Vec::new();
        for (id, s) in self.sources.iter_mut() {
            // a one-shot that ended while its object was missing ends here
            // too: only its queued successor (if any) waits below, the
            // finished sound itself is never replayed on placement
            if let Some(p) = s.playing
                && p.length.is_some_and(|len| now.duration_since(p.started) >= len)
            {
                s.playing = None;
                promote_queued(world, id, s, now, false);
            }
            // The wearer can be known before its seat arrives. The object
            // snapshot can hold the queued successor instead of the current sound.
            let denied = (s.pending.is_some() || s.playing.is_some()) && !world.friend_sound_allowed(*id, s.owner);
            if denied && s.flags & FLAG_LOOP == 0 {
                self.discarded.push((*id, s.sound));
                if let Some(queued) = s.queued {
                    self.discarded.push((*id, queued));
                }
            }
            if denied {
                silence_attached(s, now, |voice| stop(engine, &mut self.stops_retry, voice));
            }
            let Some((idx, pos, hud)) = pos_of(id) else {
                // No transform: the object is absent, or in the store but
                // unplaced (its parent or wearer has not arrived yet — at a
                // region crossing packets arrive split over frames). The
                // sound waits out the missing object (the Second Life
                // viewer's postponed attached sounds) instead of being
                // deleted for good: a loop for [`OBJECT_MISSING_GRACE`], a
                // one-shot (`llPlaySound`, queued one included) for its
                // patience — a packet ahead of its object must not lose the
                // sound. A playing sound of an unplaced object plays on; an
                // absent object's is suspended and starts again when the
                // object is placed. Only a sound that was playing or
                // waiting to play waits: one stopped on purpose (the Sound
                // explorer) stays stopped when the object returns.
                let grace = if s.flags & FLAG_LOOP != 0 {
                    OBJECT_MISSING_GRACE
                } else {
                    ONE_SHOT_PATIENCE
                };
                // An object still in the store but unplaced keeps its
                // sound however long placement takes, as the Second
                // Life viewer's voice object lives on the object until
                // the object dies (LLViewerObject::markDead in
                // llviewerobject.cpp). Only an absent object — killed,
                // or its packet ahead of it — waits out the grace, the
                // postponed-sound window, counted from when it became
                // absent: time spent merely unplaced in the store must
                // not eat into it, or a loop kept through a long
                // unplaced crossing would be deleted on its first
                // absent frame. So the timer clears while the object
                // is in the store and starts again on absence.
                if world.objects.index_of_uuid(id).is_none() {
                    let since = *s.absent_since.get_or_insert(now);
                    if now.duration_since(since) >= grace {
                        gone.push((*id, "its object stayed missing"));
                        continue;
                    }
                } else {
                    s.absent_since = None;
                }
                if s.playing.is_some()
                    && let Some(idx) = world.objects.index_of_uuid(id)
                    && let Some(last) = s.last_place
                {
                    // Unplaced but not gone: the Second Life viewer keeps
                    // the object and its LLAudioSourceVO over a border
                    // (LLViewerObject::setRegion), where it last was, so its
                    // sound plays on from there instead of stopping and
                    // starting over from the beginning of its clip (an
                    // engine's loop cut at every crossing). It stays a
                    // candidate like any other: gain changes, occlusion,
                    // its cut-off and the voice budget still apply, and
                    // parcel hearing is checked at its last placement.
                    let (placed_origin, placed_pos) = last.rebased(world);
                    if !world.can_hear_sound(placed_origin) && !same_seat(world, idx) {
                        if let Some(p) = s.playing.take() {
                            if s.flags & FLAG_LOOP != 0 {
                                s.suspended_voice = Some(p.voice);
                            }
                            stop(engine, &mut self.stops_retry, p.voice);
                        }
                        if s.flags & FLAG_LOOP != 0 {
                            s.pending = Some(now);
                        } else {
                            s.pending = None;
                            s.queued = None;
                            s.queued_since = None;
                            s.queued_by_packet = false;
                        }
                        continue;
                    }
                    let within_radius = self.radius.get(id).is_none_or(|radius| placed_origin.distance(l.pos) < *radius);
                    let pos = if last.hud { l.pos } else { placed_pos };
                    active.push((pos.distance(l.pos), 0, *id, pos, within_radius, last.hud, last.velocity));
                    continue;
                }
                // Absent: the object was killed (LLViewerObject::markDead
                // silences it at once) and may come back under the same id
                // at a crossing, so the playback is suspended and restarts
                // if it does.
                let was_playing = s.playing.is_some();
                let waiting = was_playing || s.pending.is_some();
                if let Some(p) = s.playing.take() {
                    if waiting {
                        s.suspended_voice = Some(p.voice);
                    }
                    stop(engine, &mut self.stops_retry, p.voice);
                }
                if waiting && s.pending.is_none() {
                    // a one-shot keeps its first ask as its deadline: an
                    // interrupted restart expires with the original
                    // request instead of gaining a fresh patience here
                    // (and again at the next crossing)
                    s.pending = Some(if s.flags & FLAG_LOOP != 0 { now } else { s.asked });
                }
                continue;
            };
            s.absent_since = None;
            // (a finished one-shot and its queued successor were handled
            // before the transform lookup)
            if s.pending
                .is_some_and(|t| s.flags & FLAG_LOOP == 0 && now.duration_since(t) > ONE_SHOT_PATIENCE)
            {
                // expiry is silent otherwise, and a log reader cannot
                // tell a sound that waited too long for its object
                // from one that waited too long for its asset
                let asset_ready = self.clips.get(&s.sound).is_some_and(|c| c.clip.is_some());
                log::info!(
                    "sound: source {id} pending one-shot expired, asked {}s ago (object placed, asset ready {asset_ready})",
                    now.saturating_duration_since(s.asked).as_secs()
                );
                s.pending = None;
                // a predecessor that actually played (suspended by a
                // missing object) gives its successor a fresh patience,
                // as a queued sound waits for its turn; one that never
                // played keeps the successor on its own ask
                let predecessor_played = s.suspended_voice.is_some();
                s.suspended_voice = None;
                s.retired_voices.clear();
                promote_queued(world, id, s, now, !predecessor_played);
            }
            if s.playing.is_none() && s.pending.is_none() {
                continue;
            }
            // getPosGlobal uses the wearer for every attachment, including
            // linked HUD prims. Parcel isolation follows that world position,
            // never the HUD's screen position or the camera.
            let origin = Scene::wearer_avatar(world, idx)
                .and_then(|(_, wearer)| Scene::object_transform(world, wearer, now, 0))
                .map_or(pos, |t| t.0);
            if denied {
                continue;
            }
            if !world.can_hear_sound(origin) && !same_seat(world, idx) {
                if let Some(p) = s.playing.take() {
                    if s.flags & FLAG_LOOP != 0 {
                        s.suspended_voice = Some(p.voice);
                    }
                    stop(engine, &mut self.stops_retry, p.voice);
                }
                if s.flags & FLAG_LOOP != 0 {
                    s.pending = Some(now);
                } else {
                    s.pending = None;
                    s.queued = None;
                    s.queued_since = None;
                    s.queued_by_packet = false;
                }
                continue;
            }
            // LLAudioSourceVO::update places HUD audio at the camera, not
            // in HUD coordinates. Its cut-off still uses the wearer's world
            // position (getPosGlobal / updateMute, llaudiosourcevo.cpp).
            let within_radius = self.radius.get(id).is_none_or(|radius| origin.distance(l.pos) < *radius);
            let velocity = doppler::source_velocity(&world.objects, idx);
            s.last_place = Some(LastPlace::cache(world, origin, pos, hud, velocity));
            let pos = if hud { l.pos } else { pos };
            active.push((pos.distance(l.pos), 0, *id, pos, within_radius, hud, velocity));
        }
        // collected once for the whole batch (an absent-region crossing
        // drops hundreds): each drop's parked question is a set lookup
        let parked_ids = if gone.is_empty() { Default::default() } else { world.parked_ids() };
        for (id, why) in gone {
            if let Some(s) = self.sources.remove(&id) {
                // the ages and the state at removal are what a log
                // reader needs to tell a sound lost for good (absent
                // object, asked long ago) from one caught mid-crossing;
                // parked says whether the object is merely out of
                // reach in a parked region or gone altogether
                let kind = if s.flags & FLAG_LOOP != 0 { "loop" } else { "one-shot" };
                let state = if s.playing.is_some() {
                    "was playing"
                } else if s.pending.is_some() {
                    "was pending"
                } else {
                    "was stopped"
                };
                let absent = s.absent_since.map_or(0, |t| now.duration_since(t).as_secs());
                let parked = parked_ids.contains(&id);
                log::info!(
                    "sound: source {id} dropped, {why} for {absent}s ({kind}, {state}, asked {}s ago{})",
                    now.saturating_duration_since(s.asked).as_secs(),
                    if parked { ", object parked" } else { "" }
                );
                if s.flags & FLAG_LOOP != 0 {
                    self.drops_since_summary.0 += 1;
                } else {
                    self.drops_since_summary.1 += 1;
                }
                if parked {
                    self.parked_drops_since_summary += 1;
                }
                if let Some(p) = s.playing {
                    stop(engine, &mut self.stops_retry, p.voice);
                }
            }
        }
        // once a minute, say how much the last minute lost and how
        // many sounds are being held for objects still in the store
        // but unplaced (the exemption above): a fast crossing shows
        // up here as one line instead of hundreds of drop lines
        match self.last_drop_summary {
            None => self.last_drop_summary = Some(now),
            Some(t) if now.duration_since(t) >= Duration::from_secs(60) => {
                self.last_drop_summary = Some(now);
                let held = self
                    .sources
                    .keys()
                    .filter(|id| {
                        world
                            .objects
                            .index_of_uuid(id)
                            .is_some_and(|idx| Scene::object_transform(world, idx, now, 0).is_none())
                    })
                    .count();
                let (loops, one_shots) = self.drops_since_summary;
                let parked = self.parked_drops_since_summary;
                if loops > 0 || one_shots > 0 || parked > 0 || held > 0 {
                    log::info!(
                        "sound: drops in the last minute: {loops} loops, {one_shots} one-shots ({parked} parked); {held} sources held for unplaced objects"
                    );
                }
                self.drops_since_summary = (0, 0);
                self.parked_drops_since_summary = 0;
            }
            _ => {}
        }
        // Recheck delayed and playing triggers as well as their admission:
        // crossing a parcel border must silence an already accepted sound.
        self.triggered.retain_mut(|t| {
            if let Some(f) = t.follow
                && let Some((_, p, false)) = pos_of(&f)
            {
                t.pos = p;
            }
            if world.can_hear_sound(t.pos) {
                return true;
            }
            if let Some(p) = t.playing {
                stop(engine, &mut self.stops_retry, p.voice);
            }
            false
        });
        for (i, t) in self.triggered.iter().enumerate() {
            // (a triggered sound keeps a zero velocity, as LLAudioSource)
            active.push((t.pos.distance(l.pos), 1, Uuid::from_u128(i as u128), t.pos, true, false, Vec3::ZERO));
        }
        // the nearest within their cut-off radius play (unplaced voices
        // playing on from their last placement count here like any voice)
        active.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut voices = 0usize;
        // previews playing and stops the mixer has not landed yet share
        // the mixer's voice cap with the world sounds: one budget for
        // both, so a world play is not started past the cap either (the
        // mixer would drop it unseen; reconcile_dropped is the backstop
        // for the other producers sharing the mixer)
        let mut in_mixer = self.previews.values().filter(|(_, p)| p.is_some()).count() + self.stops_retry.len();
        self.audible.clear();
        let glide = self.heard.step(now);
        for (_, kind, key, pos, within_radius, at_listener, velocity) in active {
            let (sound, gain, looped, playing, emitter, prev_voice, asked) = if kind == 0 {
                let Some(s) = self.sources.get(&key) else {
                    continue;
                };
                (
                    s.sound,
                    s.gain,
                    s.flags & FLAG_LOOP != 0,
                    s.playing,
                    key,
                    s.stopped_voice
                        .or(s.suspended_voice)
                        .or_else(|| self.removed_loop_stops.get(&key).copied()),
                    s.asked,
                )
            } else {
                let Some(t) = self.triggered.get(key.as_u128() as usize) else {
                    continue;
                };
                (
                    t.sound,
                    t.gain,
                    false,
                    t.playing,
                    if t.source.is_nil() {
                        t.follow.unwrap_or_default()
                    } else {
                        t.source
                    },
                    None,
                    t.asked,
                )
            };
            // a restart waits while its own previous voice's stop is
            // still unqueued (the mixer would admit it alongside the old
            // rendition); other sounds' starts do not wait for it
            let audible = within_radius
                && voices < MAX_VOICES
                && in_mixer < aurora_audio::MAX_WORLD_VOICES
                && (playing.is_some() || !prev_voice.is_some_and(|v| self.stops_retry.contains(&v)));
            // (panned from where it is heard; its distance stays its own)
            // (a new sound of an object heard from elsewhere starts there)
            let heard_at = match playing {
                Some(p) if audible && !at_listener => self.heard.apparent(p.voice, l.pos, pos, glide),
                // (only when it starts now: the entry is the next voice's)
                None if audible && !at_listener && self.clips.get(&sound).is_some_and(|c| c.clip.is_some()) => {
                    self.heard.start(self.next_voice, emitter, l.pos, pos, now)
                }
                _ => pos,
            };
            let place = if audible {
                Self::placement(l, heard_at, gain, at_listener)
            } else {
                Placement::Panned((0.0, 0.0))
            };
            match playing {
                Some(mut p) => {
                    if !audible && looped {
                        // out of reach: a loop stops and starts again later
                        stop(engine, &mut self.stops_retry, p.voice);
                        self.set_playing(kind, key, None, true);
                        continue;
                    }
                    voices += 1;
                    in_mixer += 1;
                    if !at_listener {
                        self.audible.push(Audible {
                            voice: p.voice,
                            pos,
                            emitter,
                        });
                    }
                    let resend = match (place, p.direction) {
                        (Placement::Panned(g), None) => (p.gain.0 - g.0).abs() > 0.004 || (p.gain.1 - g.1).abs() > 0.004,
                        (Placement::Binaural(g, d), Some(sent)) => (p.gain.0 - g).abs() > 0.004 || d.dot(sent) < DIRECTION_RESEND_COS,
                        // switched between panned and binaural
                        _ => true,
                    };
                    let rate = self.doppler.rate(l.pos, pos, velocity, at_listener);
                    if (p.rate - rate).abs() > doppler::RATE_RESEND {
                        // a dropped command leaves the old rate in the
                        // mixer: only a sent one is recorded as sent
                        if engine.is_none_or(|e| e.world_rate(p.voice, rate)) {
                            p.rate = rate;
                        }
                        if !resend {
                            self.set_playing(kind, key, Some(p), false);
                        }
                    }
                    if resend {
                        let sent = engine.is_none_or(|e| match place {
                            Placement::Panned(g) => e.world_gain(p.voice, g),
                            Placement::Binaural(g, d) => e.world_binaural(p.voice, g, d.to_array()),
                        });
                        if sent {
                            p.gain = place.gains();
                            p.direction = match place {
                                Placement::Binaural(_, d) => Some(d),
                                Placement::Panned(_) => None,
                            };
                        }
                        self.set_playing(kind, key, Some(p), false);
                    }
                }
                None if audible => {
                    // the deadline is enforced at the start itself: a
                    // one-shot restored or re-applied just before it
                    // expired does not gain a fresh patience from
                    // however it became ready (placement, its asset)
                    if !looped && now.saturating_duration_since(asked) > ONE_SHOT_PATIENCE {
                        // the tentative heard-from start above belongs to
                        // the next voice ID, which the next sound reuses:
                        // forget it, as the mixer-rejection path below does
                        self.heard.forget(self.next_voice);
                        if kind == 0
                            && let Some(s) = self.sources.get_mut(&key)
                        {
                            s.pending = None;
                            let predecessor_played = s.suspended_voice.is_some();
                            s.suspended_voice = None;
                            s.retired_voices.clear();
                            promote_queued(world, &key, s, now, !predecessor_played);
                        }
                        continue;
                    }
                    // A filtered loop was retained without preloading its asset.
                    if looped && self.clips.get(&sound).is_none_or(|clip| clip.state == 5) {
                        self.want(sound);
                    }
                    let Some(clip) = self.ready(&sound) else {
                        if self.failed(&sound) {
                            self.set_playing(kind, key, None, false);
                            // a permanently failed sound advances its
                            // queue: the successor keeps its own ask
                            // time instead of waiting behind a dead
                            // predecessor
                            if kind == 0
                                && let Some(s) = self.sources.get_mut(&key)
                            {
                                promote_queued(world, &key, s, now, true);
                            }
                        }
                        continue;
                    };
                    let voice = self.next_voice;
                    let rate = self.doppler.rate(l.pos, pos, velocity, at_listener);
                    // a play the mixer's full command queue drops never
                    // started: keep the sound pending and retry next frame
                    // instead of believing a phantom voice is playing
                    let sent = engine.is_none_or(|e| match place {
                        Placement::Panned(g) => e.play_world(voice, Channel::Sfx, &clip, looped, g),
                        Placement::Binaural(g, d) => e.play_world_binaural(voice, Channel::Sfx, &clip, looped, g, d.to_array()),
                    });
                    if !sent {
                        // the tentative heard-from start above belongs to
                        // this voice ID, which the next sound reuses
                        self.heard.forget(voice);
                        continue;
                    }
                    self.next_voice += 1;
                    voices += 1;
                    in_mixer += 1;
                    let sent_rate = rate == 1.0 || engine.is_none_or(|e| e.world_rate(voice, rate));
                    if !at_listener {
                        self.audible.push(Audible { voice, pos, emitter });
                    }
                    let p = Playing {
                        voice,
                        started: now,
                        length: (!looped).then(|| clip.duration()),
                        gain: place.gains(),
                        direction: match place {
                            Placement::Binaural(_, d) => Some(d),
                            Placement::Panned(_) => None,
                        },
                        rate: if sent_rate { rate } else { 1.0 },
                    };
                    // a one-shot that starts measurably after it was
                    // asked is the late honk a log reader is hunting;
                    // debug: every slow clip download writes it. The
                    // emitter names the source for both kinds (`key` is
                    // only a triggered sound's list position).
                    if !looped && now.saturating_duration_since(asked) > Duration::from_secs(1) {
                        log::debug!(
                            "sound: source {emitter} started {}s after ask (one-shot)",
                            now.saturating_duration_since(asked).as_secs()
                        );
                    }
                    self.set_playing(kind, key, Some(p), false);
                }
                None => {}
            }
        }
        // triggered sounds: done once played, or too late
        self.triggered.retain(|t| match t.playing {
            Some(p) => p.length.is_none_or(|len| now.duration_since(p.started) < len),
            None => {
                if now.duration_since(t.asked) >= ONE_SHOT_PATIENCE {
                    log::info!(
                        "sound: triggered {} from {} expired pending, asked {}s ago",
                        t.sound,
                        t.source,
                        now.duration_since(t.asked).as_secs()
                    );
                }
                now.duration_since(t.asked) < ONE_SHOT_PATIENCE
            }
        });
        let (x, y) = world.main_origin().unwrap_or_default();
        let origin = glam::DVec3::new(f64::from(x), f64::from(y), 0.0);
        let attached = self.sources.iter().filter_map(|(id, s)| {
            let p = s.playing?;
            let (idx, pos) = match pos_of(id) {
                Some((idx, pos, true)) => (
                    idx,
                    Scene::wearer_avatar(world, idx)
                        .and_then(|(_, wearer)| Scene::object_transform(world, wearer, now, 0))
                        .map_or(pos, |t| t.0),
                ),
                Some((idx, pos, false)) => (idx, pos),
                // an unplaced object's sound playing on, from its last place
                None => {
                    let last = s.last_place?;
                    let (origin, pos) = last.rebased(world);
                    (world.objects.index_of_uuid(id)?, if last.hud { origin } else { pos })
                }
            };
            let owner = if s.owner.is_nil() {
                world.objects.get(idx)?.sound_owner()
            } else {
                s.owner
            };
            Some(history::Entry {
                id: p.voice,
                asset: s.sound,
                source: *id,
                owner,
                position: origin + pos.as_dvec3(),
                started: p.started,
                stopped: None,
                triggered: false,
                looped: s.flags & FLAG_LOOP != 0,
            })
        });
        let triggered = self.triggered.iter().filter_map(|t| {
            let p = t.playing?;
            Some(history::Entry {
                id: p.voice,
                asset: t.sound,
                source: t.source,
                owner: t.owner,
                position: origin + t.pos.as_dvec3(),
                started: p.started,
                stopped: None,
                triggered: true,
                looped: false,
            })
        });
        self.history.sync(attached.chain(triggered), now);
        self.retain_owned(engine, now, false);
    }

    pub fn set_owner(&mut self, object: Uuid, owner: Uuid) {
        if let Some(s) = self.sources.get_mut(&object) {
            s.owner = owner;
        }
    }

    /// Stop the selected playback, never a newer sound from the same source.
    pub fn stop_logged(&mut self, engine: Option<&AudioEngine>, ids: &[u64]) {
        for s in self.sources.values_mut() {
            if let Some(p) = s
                .playing
                .filter(|p| ids.contains(&p.voice) || s.retired_voices.iter().any(|v| ids.contains(v)))
            {
                stop(engine, &mut self.stops_retry, p.voice);
                s.playing = None;
                s.pending = None;
                s.queued = None;
                s.queued_since = None;
                s.queued_by_packet = false;
                s.suspended_voice = None;
                s.retired_voices.clear();
            } else if s.playing.is_none()
                && (s.suspended_voice.is_some_and(|v| ids.contains(&v)) || s.retired_voices.iter().any(|r| ids.contains(r)))
            {
                // the suspended playback itself (matched by a voice ID it
                // had, never by asset alone): cancelling it cannot touch
                // a newer request from the same source
                s.pending = None;
                s.queued = None;
                s.queued_since = None;
                s.queued_by_packet = false;
                s.suspended_voice = None;
                s.retired_voices.clear();
            }
        }
        self.triggered.retain(|t| {
            if let Some(p) = t.playing.filter(|p| ids.contains(&p.voice)) {
                stop(engine, &mut self.stops_retry, p.voice);
                return false;
            }
            true
        });
        for id in ids {
            self.history.stop(*id, Instant::now());
        }
    }

    pub fn preview(&mut self, assets: impl Iterator<Item = Uuid>) {
        for asset in assets {
            if self.previews.len() >= MAX_VOICES {
                break;
            }
            self.want(asset);
            self.previews.entry(asset).or_insert((Instant::now(), None));
        }
    }

    pub fn previewing(&self) -> bool {
        !self.previews.is_empty()
    }

    pub fn stop_previews(&mut self, engine: Option<&AudioEngine>) {
        for (_, (_, p)) in self.previews.drain() {
            if let Some(p) = p {
                stop(engine, &mut self.stops_retry, p.voice);
            }
        }
    }

    fn update_previews(&mut self, engine: Option<&AudioEngine>, world: &World, now: Instant) {
        // previews share the mixer's world voices with what is playing
        // (and with stops it has not landed yet): past its cap a play is
        // dropped there, so start none past it
        let mut used = self.voices() + self.previews.values().filter(|(_, p)| p.is_some()).count() + self.stops_retry.len();
        self.previews.retain(|asset, (asked, playing)| {
            if world.derender.sound_blocked(*asset, Uuid::nil(), 0) {
                if let Some(p) = *playing {
                    stop(engine, &mut self.stops_retry, p.voice);
                }
                return false;
            }
            if let Some(p) = playing {
                return p.length.is_some_and(|len| now.saturating_duration_since(p.started) < len);
            }
            if now.saturating_duration_since(*asked) > ONE_SHOT_PATIENCE {
                return false;
            }
            if used < aurora_audio::MAX_WORLD_VOICES
                && let Some(c) = self.clips.get(asset).and_then(|c| c.clip.as_ref())
            {
                let voice = self.next_voice;
                // kept pending (retried next frame) when the queue drops it
                if engine.is_none_or(|e| e.play_world(voice, Channel::Ui, c, false, (1.0, 1.0))) {
                    self.next_voice += 1;
                    used += 1;
                    *playing = Some(Playing {
                        voice,
                        started: now,
                        length: Some(c.duration()),
                        gain: (1.0, 1.0),
                        direction: None,
                        rate: 1.0,
                    });
                }
            }
            true
        });
    }

    /// Record what a source / triggered sound plays. `keep_pending`: a loop
    /// out of reach waits to start again.
    fn set_playing(&mut self, kind: usize, key: Uuid, p: Option<Playing>, keep_pending: bool) {
        if kind == 0 {
            if let Some(s) = self.sources.get_mut(&key) {
                let was = s.playing;
                let started = p.is_some() && was.is_none();
                s.playing = p;
                if started {
                    s.pending = None;
                    s.stopped_voice = None;
                    // the resumed rendition retires the suspended voice
                    // ID: its older explorer rows still stop this playback
                    if let Some(old) = s.suspended_voice.take() {
                        s.retired_voices.push(old);
                    }
                } else if p.is_none() && keep_pending {
                    s.pending = Some(Instant::now());
                    // the pending restart is this playback continuing:
                    // keep its voice identity (the restart gate and the
                    // Sound explorer row match on it)
                    if let Some(old) = was {
                        s.suspended_voice = Some(old.voice);
                    }
                } else if p.is_none() && !keep_pending {
                    s.pending = None;
                }
            }
        } else if let Some(t) = self.triggered.get_mut(key.as_u128() as usize) {
            t.playing = p;
            if p.is_none() && !keep_pending {
                // failed sound: let it expire
                t.asked = Instant::now() - ONE_SHOT_PATIENCE;
            }
        }
    }

    /// Object sound changes carried by object updates.
    pub fn apply_object_sound(&mut self, engine: Option<&AudioEngine>, object: Uuid, sound: AttachedSound) {
        self.apply_object_sound_at(engine, object, sound, Instant::now());
    }

    /// A stored snapshot re-applied with the request time it carries:
    /// its one-shot keeps the deadline from that first ask, however
    /// late the re-apply or a deferred restore happens.
    pub fn apply_object_sound_at(&mut self, engine: Option<&AudioEngine>, object: Uuid, sound: AttachedSound, asked: Instant) {
        self.set_radius(object, sound.radius);
        self.attach_at(engine, object, sound.id, sound.gain, sound.flags, asked, false, Instant::now());
    }

    /// An object's stored sound, once the block that silenced it is lifted.
    /// Only a loop starts again: it would still be playing. A one-shot is
    /// over, however recent (set_attached_sound, llviewermessage.cpp, drops
    /// a blocked sound and never plays it later), so what the block left of
    /// the source is stopped, its cut-off radius kept for the next sound.
    pub fn restore_object_sound(&mut self, engine: Option<&AudioEngine>, object: Uuid, sound: AttachedSound, allowed: bool) {
        let sound = if sound.flags & FLAG_LOOP != 0 {
            sound
        } else {
            AttachedSound {
                id: Uuid::nil(),
                flags: FLAG_STOP,
                ..sound
            }
        };
        self.admit_sound(engine, object, sound, Instant::now(), false, allowed);
    }

    /// The world sounds playing at a place, nearest first, as the last
    /// update left them.
    pub fn audible(&self) -> &[Audible] {
        &self.audible
    }

    /// Playing voices (performance panel).
    pub fn voices(&self) -> usize {
        self.sources.values().filter(|s| s.playing.is_some()).count() + self.triggered.iter().filter(|t| t.playing.is_some()).count()
    }
}

/// LLAudioSourceVO::updateMute keeps the vehicle we ride audible when its
/// root has crossed a parcel/region border ahead of the seated avatar.
fn same_seat(world: &World, source: usize) -> bool {
    let Some(agent) = world.objects.index_of_uuid(&world.agent_id) else {
        return false;
    };
    if world.objects.get(agent).is_none_or(|o| o.parent_id == 0) {
        return false;
    }
    let root = |mut idx| {
        for _ in 0..64 {
            let object = world.objects.get(idx)?;
            if object.parent_id == 0 {
                return Some(idx);
            }
            idx = world.objects.parent_of(object)?;
        }
        None
    };
    root(source).zip(root(agent)).is_some_and(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_sound_preload_waits_past_a_cache_miss() {
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-gesture-sound-preload-tests"));
        let id = Uuid::from_u128(2931);
        sounds.want(id);
        assert!(!sounds.asset_settled(&id));
        sounds.clips.get_mut(&id).expect("requested").state = 4;
        assert!(!sounds.asset_settled(&id), "a cache miss still needs its HTTP request");
        sounds.clips.get_mut(&id).expect("requested").failures = 1;
        assert!(sounds.asset_settled(&id), "an actual failure must let the gesture continue");
    }

    #[test]
    fn another_grid_s_sounds_are_not_heard_here() {
        let dir = std::env::temp_dir().join(format!("aurora-sound-grid-{}", Uuid::new_v4()));
        let mut sounds = SoundManager::new(dir.join("a"));
        let clip = || Arc::new(SoundClip::from_pcm(&[0.0; 48], 1, 48_000));
        let (ui, world, late) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        sounds.want_kept(ui);
        sounds.want(world);
        sounds.want(late);
        for id in [ui, world] {
            let c = sounds.clips.get_mut(&id).expect("wanted");
            (c.clip, c.state) = (Some(clip()), 3);
        }
        sounds.by_key.insert(9, late);
        let from_a = sounds.tx.clone();
        sounds.change_grid(dir.join("b"));
        assert!(from_a.send((late, Some(clip()), true)).is_err(), "a late reply has nowhere to go");
        assert!(sounds.by_key.is_empty());
        assert!(sounds.ready(&ui).is_none() && sounds.ready(&world).is_none());
        assert!(!sounds.clips.contains_key(&world), "read again when it is wanted");
        // the interface's is asked for at once, and still kept in memory
        assert!(sounds.clips[&ui].state == 0 && sounds.clips[&ui].kept);
        assert!(cache_file(&sounds.cache_dir, &ui).starts_with(dir.join("b")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saturate the fetcher, then play a sound while crowd animations wait.
    /// A fresh preload and an existing queued download must both take the
    /// next free slot, without duplicate downloads (#2931).
    #[test]
    fn gesture_sound_download_passes_queued_crowd_animations() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;
        for already_queued in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").expect("loopback");
            let address = listener.local_addr().expect("address");
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let server = std::thread::spawn(move || {
                let mut paths = Vec::new();
                for index in 0..3 {
                    let (mut stream, _) = listener.accept().expect("connection");
                    stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
                    let mut headers = Vec::new();
                    while !headers.ends_with(b"\r\n\r\n") {
                        let mut byte = [0];
                        stream.read_exact(&mut byte).expect("headers");
                        headers.push(byte[0]);
                    }
                    paths.push(
                        String::from_utf8(headers)
                            .expect("HTTP")
                            .lines()
                            .next()
                            .expect("request")
                            .to_owned(),
                    );
                    if index == 0 {
                        started_tx.send(()).expect("started");
                        release_rx.recv_timeout(Duration::from_secs(10)).expect("release");
                    }
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .expect("reply");
                }
                paths
            });
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("runtime");
            let (fetcher, results) = Fetcher::new(
                runtime.handle(),
                reqwest::Client::builder().no_proxy().build().expect("HTTP"),
                1,
                Arc::new(aurora_net::stats::NetStats::default()),
            );
            let request = |key, path: &str, priority| FetchRequest {
                key,
                url: format!("http://{address}/{path}"),
                range: None,
                priority,
                lane: Lane::Urgent,
                accept: "*/*",
            };
            fetcher.request(request(1, "busy", urgent::ANIMATION));
            started_rx.recv_timeout(Duration::from_secs(10)).expect("saturated");
            fetcher.request(request(2, "crowd", urgent::ANIMATION));
            let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-gesture-queue-tests"));
            let id = Uuid::from_u128(2931);
            sounds.want(id);
            sounds.clips.get_mut(&id).expect("wanted").state = 4;
            let (jobs, _) = Jobs::new();
            let base = format!("http://{address}/asset");
            if already_queued {
                sounds.fetch(&jobs, &fetcher, Some(&base));
            }
            sounds.preload_gesture(id, &fetcher);
            if !already_queued {
                sounds.fetch(&jobs, &fetcher, Some(&base));
            }
            release_tx.send(()).expect("free the slot");
            for _ in 0..3 {
                assert!(results.recv_timeout(Duration::from_secs(10)).expect("result").data.is_ok());
            }
            let paths = server.join().expect("server");
            assert!(paths[1].contains("sound_id="), "gesture waited behind crowd: {paths:?}");
            assert!(paths[2].contains("/crowd "), "one gesture request only: {paths:?}");
        }
    }

    /// A sound decoded from the cache (not kept), wanted now.
    fn decoded(sounds: &mut SoundManager, id: Uuid, frames: usize) {
        sounds.want(id);
        let c = sounds.clips.get_mut(&id).expect("wanted");
        c.clip = Some(Arc::new(SoundClip::from_pcm(&vec![0.0; frames], 1, 48_000)));
        c.state = 3;
    }

    fn in_memory(sounds: &SoundManager, id: u128) -> bool {
        sounds.clips.get(&Uuid::from_u128(id)).is_some_and(|c| c.clip.is_some())
    }

    #[test]
    fn decoded_sounds_past_the_count_go_oldest_first_except_those_in_use() {
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-memory-tests"));
        for i in 1..=8u128 {
            decoded(&mut sounds, Uuid::from_u128(i), 480);
        }
        // in use: an object's sound, a queued one, a triggered one, a clip the mixer plays
        sounds.set_attached(None, Uuid::from_u128(100), Uuid::from_u128(1), 1.0, FLAG_LOOP);
        sounds.sources.get_mut(&Uuid::from_u128(100)).expect("source").queued = Some(Uuid::from_u128(2));
        sounds.trigger(Uuid::from_u128(3), Vec3::ZERO, None, 1.0);
        let voice = sounds.clips[&Uuid::from_u128(4)].clip.as_deref().cloned();
        // an interface sound, kept however old
        sounds.want_kept(Uuid::from_u128(5));
        sounds.clips.get_mut(&Uuid::from_u128(5)).expect("kept").used = 0;
        // 6 is the oldest idle sound, then 7; 8 was just played
        let _ = sounds.ready(&Uuid::from_u128(8));

        sounds.drop_unused_clips(5, usize::MAX);
        for kept in [1, 2, 3, 4, 5, 8] {
            assert!(in_memory(&sounds, kept), "{kept}");
        }
        assert!(!in_memory(&sounds, 6) && !in_memory(&sounds, 7));
        assert!(sounds.asset_settled(&Uuid::from_u128(6)), "a dropped sound stays known as good");

        // the object's sound is over: idle like any other, though the
        // object is still there, and read again when it plays it again
        sounds.sources.get_mut(&Uuid::from_u128(100)).expect("source").pending = None;
        sounds.drop_unused_clips(4, usize::MAX);
        assert!(!in_memory(&sounds, 1) && in_memory(&sounds, 2));
        sounds.set_attached(None, Uuid::from_u128(100), Uuid::from_u128(1), 1.0, 0);
        assert_eq!(sounds.clips[&Uuid::from_u128(1)].state, 0);

        // wanted again: read from the cache again
        sounds.want(Uuid::from_u128(6));
        assert_eq!(sounds.clips[&Uuid::from_u128(6)].state, 0);
        drop(voice);
    }

    #[test]
    fn gaming_mode_releases_every_idle_sound_and_keeps_those_in_use() {
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-memory-tests"));
        for i in 1..=4u128 {
            decoded(&mut sounds, Uuid::from_u128(i), 480);
        }
        // an object's looping sound, a triggered one, an interface sound
        sounds.set_attached(None, Uuid::from_u128(100), Uuid::from_u128(1), 1.0, FLAG_LOOP);
        sounds.trigger(Uuid::from_u128(2), Vec3::ZERO, None, 1.0);
        sounds.want_kept(Uuid::from_u128(3));
        sounds.release_idle();
        assert!(in_memory(&sounds, 1) && in_memory(&sounds, 2) && in_memory(&sounds, 3));
        assert!(!in_memory(&sounds, 4), "idle, however recent");
        assert!(sounds.asset_settled(&Uuid::from_u128(4)), "known as good, read again when wanted");
    }

    #[test]
    fn decoded_sounds_past_the_memory_budget_are_dropped() {
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-memory-tests"));
        // 4800 mono frames: 38 400 bytes once stereo
        for i in 1..=4u128 {
            decoded(&mut sounds, Uuid::from_u128(i), 4_800);
        }
        sounds.drop_unused_clips(MAX_DECODED_CLIPS, 2 * 38_400);
        assert!(!in_memory(&sounds, 1) && !in_memory(&sounds, 2));
        assert!(in_memory(&sounds, 3) && in_memory(&sounds, 4));

        // nothing to drop when everything is in use: the budget is exceeded, not the playback
        sounds.trigger(Uuid::from_u128(3), Vec3::ZERO, None, 1.0);
        sounds.trigger(Uuid::from_u128(4), Vec3::ZERO, None, 1.0);
        sounds.drop_unused_clips(MAX_DECODED_CLIPS, 0);
        assert!(in_memory(&sounds, 3) && in_memory(&sounds, 4));
    }

    #[test]
    fn sound_explorer_logs_actual_playback_and_stops_only_that_voice() {
        let world = hud_world();
        let object = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(17);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-explorer-tests"));
        let l = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.set_attached(None, object, asset, 1.0, FLAG_LOOP);
        sounds.update(None, &world, &l, now);
        assert_eq!(sounds.history.entries().count(), 0, "pending assets are not playing");
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.update(None, &world, &l, now + Duration::from_millis(10));
        let first = sounds.history.entries().next().unwrap().clone();
        assert!(first.looped && first.stopped.is_none());
        sounds.set_attached(None, object, asset, 1.0, 0);
        sounds.update(None, &world, &l, now + Duration::from_millis(20));
        let second = sounds.sources[&object].playing.unwrap().voice;
        assert_ne!(first.id, second);
        sounds.stop_logged(None, &[first.id]);
        assert_eq!(
            sounds.sources[&object].playing.unwrap().voice,
            second,
            "a frozen row cannot stop its replacement"
        );
        sounds.stop_logged(None, &[second]);
        sounds.update(None, &world, &l, now + Duration::from_millis(30));
        assert!(sounds.sources[&object].playing.is_none());
        assert!(sounds.history.entries().all(|e| e.stopped.is_some()));
        sounds.preview([asset, asset].into_iter());
        sounds.update(None, &world, &l, now + Duration::from_millis(40));
        assert_eq!(sounds.previews.len(), 1, "preview unique assets only");
        assert_eq!(sounds.history.entries().count(), 2, "previews never enter the world log");
        sounds.stop_previews(None);
        assert!(!sounds.previewing());
    }

    #[test]
    fn sound_explorer_blacklisting_stops_current_and_pending_sources_and_previews() {
        use crate::world::derender::{Entry, Kind};
        let mut world = hud_world();
        let object = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(21);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-explorer-tests"));
        let l = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, object, asset, 1.0, FLAG_LOOP);
        sounds.preview(std::iter::once(asset));
        sounds.trigger_owned(
            asset,
            Vec3::ZERO,
            None,
            1.0,
            Origin {
                object: world.agent_id,
                owner: world.agent_id,
            },
        );
        sounds.update(None, &world, &l, now);
        assert_eq!(sounds.voices(), 2);
        world.derender.add_sound(
            asset,
            Entry {
                name: String::new(),
                region: String::new(),
                kind: Kind::Sound(0),
                date: 0,
                permanent: false,
            },
        );
        sounds.update(None, &world, &l, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0);
        assert!(!sounds.previewing());
        assert!(sounds.history.entries().all(|e| e.stopped.is_some()));
        sounds.set_attached(None, object, asset, 1.0, FLAG_LOOP);
        sounds.update(None, &world, &l, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0, "a blocked pending source cannot restart");
        world.derender.remove(&[asset]);
        sounds.set_attached(None, object, asset, 1.0, FLAG_LOOP);
        sounds.update(None, &world, &l, now + Duration::from_millis(30));
        assert_eq!(sounds.voices(), 1, "removal permits future playback");
    }

    #[test]
    fn directly_muted_object_stops_without_muting_unrelated_objects_of_the_same_owner() {
        use crate::world::mutes::{Mute, MuteType};
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let owner = world.agent_id;
        let other = Uuid::from_u128(555);
        let asset = Uuid::from_u128(21);
        world.mutes.reset(owner);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-direct-sound-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 1.0, FLAG_LOOP);
        sounds.set_owner(child, owner);
        sounds.trigger_owned(asset, Vec3::ZERO, None, 1.0, Origin { object: other, owner });
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 2);
        world
            .mutes
            .add(
                Mute {
                    id: child,
                    name: "Object".into(),
                    kind: MuteType::Object,
                    flags: 0,
                },
                0,
            )
            .unwrap();
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 1);
        assert!(sounds.history.entries().filter(|e| e.stopped.is_none()).all(|e| e.source == other));
    }

    /// Issue #6248: once its attachment is taken off, a loop's voice is no
    /// longer among those the manager owns, so the mixer's retain list
    /// fades it out even if its own stop was lost; another object's loop
    /// stays owned.
    #[test]
    fn a_detached_loops_voice_leaves_the_owned_voices() {
        let mut world = hud_world();
        let root = object_id(&world, crate::demo::hud::FIRST);
        // (another HUD point's root: the demo's child prim hangs from FIRST)
        let other = object_id(&world, crate::demo::hud::FIRST + 1);
        let asset = Uuid::from_u128(41);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-detach-retain-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, root, asset, 1.0, FLAG_LOOP);
        sounds.set_attached(None, other, asset, 1.0, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let detached = sounds.sources[&root].playing.expect("the worn loop plays").voice;
        let kept = sounds.sources[&other].playing.expect("the other loop plays").voice;
        assert!(sounds.owned_voices().contains(&detached));
        // taken off: the region kills the attachment
        world.objects.remove_idx(world.objects.index_of_uuid(&root).unwrap());
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        let owned = sounds.owned_voices();
        assert!(!owned.contains(&detached), "{owned:?}");
        assert!(owned.contains(&kept), "{owned:?}");
        // the end of the session leaves none
        sounds.clear(None);
        assert!(sounds.owned_voices().is_empty());
    }

    /// Issue #6689: "Block worn sounds" on another resident silences the
    /// loop their attachment plays (FSAssetBlacklist WORN flag).
    #[test]
    fn a_worn_sound_block_silences_another_avatars_attachment_loop() {
        use crate::world::derender::{Entry, Kind};
        let mut world = hud_world();
        let hat = crate::demo::wolf_hat();
        let idx = world.objects.index_of_uuid(&hat).expect("the wolf's hat");
        let wolf = world
            .objects
            .parent_of(world.objects.get(idx).unwrap())
            .and_then(|i| world.objects.get(i))
            .map(|o| o.full_id)
            .expect("the wolf wears it");
        let asset = Uuid::from_u128(31);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-worn-block-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, hat, asset, 1.0, FLAG_LOOP);
        sounds.set_owner(hat, wolf);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 1);
        world.derender.set_sound_category(
            wolf,
            1,
            true,
            Entry {
                name: String::new(),
                region: String::new(),
                kind: Kind::Sound(1),
                date: 0,
                permanent: false,
            },
        );
        assert!(world.sound_blacklisted(asset, hat, wolf));
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0);
    }

    fn hud_world() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(event);
        }
        world
    }

    fn object_id(world: &World, local_id: u32) -> Uuid {
        world.objects.iter().find(|(_, o)| o.key.local_id == local_id).unwrap().1.full_id
    }

    /// Kills the demo object `local_id` (gone from the store, as after a
    /// KillObject) and returns the update that brings it back.
    fn kill(world: &mut World, local_id: u32) -> (u64, aurora_net::objects::ObjectUpdate) {
        let (handle, update) = crate::demo::events()
            .into_iter()
            .chain(crate::demo::hud::events())
            .find_map(|e| match e {
                aurora_net::NetEvent::ObjectUpdates { handle, objects } => {
                    objects.into_iter().find(|u| u.local_id == local_id).map(|u| (handle, u))
                }
                _ => None,
            })
            .expect("the demo object's update");
        world.objects.remove_idx(world.objects.index_of_uuid(&update.full_id).unwrap());
        (handle, update)
    }

    #[test]
    fn friends_filter_drops_denied_one_shots_but_keeps_local_typing() {
        let mut world = hud_world();
        let worn = object_id(&world, 9100);
        let wearer = Scene::wearer_avatar(&world, world.objects.index_of_uuid(&worn).unwrap()).unwrap().0;
        world.agent_id = Uuid::from_u128(900001);
        world.social.friends.clear();
        world.gesture_sounds_friends_only = true;
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-typing-tests"));
        let asset = Uuid::from_u128(900003);
        for flags in [0, FLAG_QUEUE] {
            sounds.set_attached_filtered(
                None,
                worn,
                AttachedSound {
                    id: asset,
                    gain: 1.0,
                    flags: FLAG_LOOP,
                    ..Default::default()
                },
                false,
            );
            assert!(sounds.sources.contains_key(&worn));

            sounds.set_attached_filtered(
                None,
                worn,
                AttachedSound {
                    id: asset,
                    gain: 1.0,
                    flags,
                    ..Default::default()
                },
                false,
            );
            assert!(!sounds.sources.contains_key(&worn));
        }
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 48_000], 1, 48_000));
        sounds.trigger(asset, world.agent.position, Some(wearer), 1.0);
        sounds.trigger_owned(
            asset,
            world.agent.position,
            None,
            1.0,
            Origin {
                object: wearer,
                owner: wearer,
            },
        );
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        sounds.update(None, &world, &listener, Instant::now());
        assert_eq!(sounds.triggered.len(), 1);
        assert!(sounds.triggered[0].local);
    }

    #[test]
    fn friends_filter_preserves_queued_predecessors_and_outstanding_stops() {
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-stop-tests"));
        let object = Uuid::from_u128(42);
        let sound = |id, flags| AttachedSound {
            id: Uuid::from_u128(id),
            gain: 1.0,
            flags,
            ..Default::default()
        };
        sounds.set_attached_filtered(None, object, sound(1, 0), true);
        sounds.set_attached_filtered(None, object, sound(2, FLAG_QUEUE), false);
        let source = &sounds.sources[&object];
        assert_eq!(source.sound, Uuid::from_u128(1));
        assert!(source.pending.is_some() && source.queued.is_none());

        // Simulate a mixer stop that has not landed, then a denied
        // replacement and a new eligible loop on that same object.
        sounds.stops_retry.push(7);
        sounds.sources.get_mut(&object).unwrap().stopped_voice = Some(7);
        sounds.set_attached_filtered(None, object, sound(3, 0), false);
        assert!(sounds.sources[&object].pending.is_none());
        sounds.set_attached_filtered(None, object, sound(4, FLAG_LOOP), true);
        assert_eq!(sounds.sources[&object].stopped_voice, Some(7));
        assert_eq!(sounds.sources[&object].sound, Uuid::from_u128(4));
    }

    #[test]
    fn friends_filter_discards_pending_one_shots_while_the_wearers_seat_is_missing() {
        let mut world = hud_world();
        let worn = object_id(&world, 9100);
        let idx = world.objects.index_of_uuid(&worn).unwrap();
        let (_, wearer) = Scene::wearer_avatar(&world, idx).unwrap();
        world.agent_id = Uuid::from_u128(900001);
        world.social.friends.clear();
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-seat-tests"));
        let sound = AttachedSound {
            id: Uuid::from_u128(1),
            gain: 1.0,
            ..Default::default()
        };
        sounds.set_attached_filtered(None, worn, sound, true);
        sounds.set_attached_filtered(
            None,
            worn,
            AttachedSound {
                flags: FLAG_QUEUE,
                ..sound
            },
            true,
        );
        world.objects.get_mut_untracked(wearer).unwrap().parent_id = 999_999;
        let now = Instant::now();
        assert!(Scene::object_transform(&world, idx, now, 0).is_none());
        world.gesture_sounds_friends_only = true;
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&worn].pending.is_none());
        assert!(sounds.sources[&worn].queued.is_none());
        world.objects.get_mut_untracked(wearer).unwrap().parent_id = 0;
        world.gesture_sounds_friends_only = false;
        sounds.insert(sound.id, SoundClip::from_pcm(&[0.0; 48_000], 1, 48_000));
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0);
    }

    #[test]
    fn denied_replacement_keeps_the_removed_loops_stop_until_the_mixer_accepts_it() {
        let world = hud_world();
        let worn = object_id(&world, 9100);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-loop-gate-tests"));
        let shot = AttachedSound {
            id: Uuid::from_u128(1),
            gain: 1.0,
            ..Default::default()
        };
        sounds.insert(shot.id, SoundClip::from_pcm(&[0.0; 48_000], 1, 48_000));
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        let now = Instant::now();
        sounds.set_attached_filtered(None, worn, AttachedSound { flags: FLAG_LOOP, ..shot }, true);
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 1);
        // The mixer refused the loop's stop just before its replacement.
        silence_attached(sounds.sources.get_mut(&worn).unwrap(), now, |voice| {
            sounds.stops_retry.push(voice);
            false
        });
        sounds.set_attached_filtered(None, worn, shot, false);
        assert!(!sounds.sources.contains_key(&worn));
        sounds.set_attached_filtered(None, worn, shot, true);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0);
        sounds.stops_retry.clear();
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 1);
        assert!(sounds.removed_loop_stops.is_empty());
    }

    #[test]
    fn a_retained_loop_requests_its_evicted_clip_only_when_allowed() {
        let mut world = hud_world();
        let worn = object_id(&world, 9100);
        world.agent_id = Uuid::from_u128(900001);
        world.social.friends.clear();
        world.gesture_sounds_friends_only = true;
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-eviction-tests"));
        let id = Uuid::from_u128(900003);
        sounds.insert(id, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.clips.get_mut(&id).unwrap().kept = false;
        sounds.release_idle();
        assert_eq!(sounds.clips[&id].state, 5);
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        sounds.set_attached_filtered(
            None,
            worn,
            AttachedSound {
                id,
                gain: 1.0,
                flags: FLAG_LOOP,
                ..Default::default()
            },
            false,
        );
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.clips[&id].state, 5);
        world.gesture_sounds_friends_only = false;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.clips[&id].state, 0);
        sounds.clips.get_mut(&id).unwrap().state = 2;
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.clips[&id].state, 2);
    }

    #[test]
    fn friends_filter_live_denial_gates_the_next_one_shot_until_the_stop_lands() {
        let world = hud_world();
        let worn = object_id(&world, 9100);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friend-gate-tests"));
        let sound = AttachedSound {
            id: Uuid::from_u128(1),
            gain: 1.0,
            ..Default::default()
        };
        sounds.insert(sound.id, SoundClip::from_pcm(&[0.0; 48_000], 1, 48_000));
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        sounds.set_attached_filtered(None, worn, sound, true);
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 1);
        silence_attached(sounds.sources.get_mut(&worn).unwrap(), now, |voice| {
            sounds.stops_retry.push(voice);
            false
        });
        sounds.set_attached_filtered(None, worn, sound, true);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0);
        sounds.stops_retry.clear();
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 1);
    }

    #[test]
    fn friends_filter_follows_wearer_and_updates_live_loops_without_replaying_one_shots() {
        let mut world = hud_world();
        let worn = object_id(&world, 9100);
        let wearer = Scene::wearer_avatar(&world, world.objects.index_of_uuid(&worn).unwrap()).unwrap().0;
        world.agent_id = Uuid::from_u128(900001);
        world.social.friends.clear();
        world.gesture_sounds_friends_only = true;
        let rezzed = object_id(&world, 101);
        assert!(!world.friend_sound_allowed(wearer, wearer));
        assert!(
            !world.friend_sound_allowed(worn, world.agent_id),
            "wearer, not owner, determines friendship"
        );
        assert!(world.friend_sound_allowed(rezzed, wearer), "ordinary rezzed objects remain audible");
        assert!(
            world.friend_sound_allowed(Uuid::from_u128(900002), wearer),
            "unknown objects follow the reference rule"
        );
        assert!(world.friend_sound_allowed(world.agent_id, world.agent_id));
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-friends-sound-tests"));
        let asset = Uuid::from_u128(900003);
        let sound = AttachedSound {
            id: asset,
            gain: 1.0,
            flags: FLAG_LOOP,
            ..Default::default()
        };
        sounds.set_attached_filtered(None, worn, sound, world.friend_sound_allowed(worn, wearer));
        assert!(!sounds.clips.contains_key(&asset), "filtered admission does not preload the sound");
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 48_000], 1, 48_000));
        let listener = Listener::looking(world.agent.position, Vec3::X, false, false);
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 0);
        world.social.friends.push(crate::world::social::Friend {
            id: wearer,
            online: false,
            rights_given: 0,
            rights_has: 0,
        });
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 1, "friendship restores a retained loop");
        sounds.trigger_owned(
            asset,
            world.agent.position,
            None,
            1.0,
            Origin {
                object: wearer,
                owner: wearer,
            },
        );
        world.social.friends.clear();
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0, "unfriending stops current and pending sounds");
        assert!(sounds.triggered.is_empty());
        world.gesture_sounds_friends_only = false;
        sounds.update(None, &world, &listener, now + Duration::from_millis(30));
        assert_eq!(sounds.voices(), 1, "only the loop resumes");
        world.gesture_sounds_friends_only = true;
        sounds.set_attached_filtered(None, worn, AttachedSound::default(), false);
        world.gesture_sounds_friends_only = false;
        sounds.update(None, &world, &listener, now + Duration::from_millis(40));
        assert_eq!(sounds.voices(), 0, "a stop received while filtered must not resurrect the loop");
        world.agent_id = wearer;
        world.gesture_sounds_friends_only = true;
        assert!(world.friend_sound_allowed(worn, Uuid::nil()), "own attachments are always allowed");
    }

    fn assert_gain(playing: Option<Playing>, gain: (f32, f32)) {
        let actual = playing.expect("sound is playing").gain;
        assert!(
            (actual.0 - gain.0).abs() < 1e-5 && (actual.1 - gain.1).abs() < 1e-5,
            "{actual:?} != {gain:?}"
        );
    }

    #[test]
    fn hud_sounds_play_at_the_listener_on_roots_and_linked_prims() {
        let world = hud_world();
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-hud-sound-tests"));
        let sound = Uuid::from_u128(1);
        sounds.insert(sound, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let mut ids = Vec::new();
        for point in 31..=38 {
            let id = object_id(&world, 8200 + point);
            sounds.set_attached(None, id, sound, 0.6, if point % 2 == 0 { FLAG_LOOP } else { 0 });
            ids.push(id);
        }
        let child = object_id(&world, crate::demo::hud::CHILD);
        sounds.set_attached(None, child, sound, 0.4, 0);
        let mut listener = Listener {
            pos: Vec3::new(100.0, 200.0, 300.0),
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 9);
        for id in &ids {
            assert_gain(sounds.sources[id].playing, (0.6, 0.6));
        }
        assert_gain(sounds.sources[&child].playing, (0.4, 0.4));
        listener.pos += Vec3::splat(1000.0);
        listener.right = Vec3::Y;
        listener.underwater = true;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        for id in &ids {
            assert_gain(sounds.sources[id].playing, (0.6, 0.6));
        }
        assert_gain(sounds.sources[&child].playing, (0.4, 0.4));
        assert!(sounds.beacon_sources(&world, now).is_empty());
    }

    #[test]
    fn hud_sounds_wait_for_assets_then_honor_queue_gain_stop_and_detach() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let root = object_id(&world, crate::demo::hud::FIRST);
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-hud-sound-tests"));
        let listener = Listener {
            pos: Vec3::splat(100.0),
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.set_attached(None, child, first, 0.8, 0);
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources.get(&child).is_some_and(|s| s.pending.is_some()));
        for sound in [first, second] {
            sounds.insert(sound, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        }
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        let voice = sounds.sources[&child].playing.expect("loaded HUD sound").voice;
        sounds.set_attached(None, child, second, 0.5, FLAG_QUEUE);
        sounds.set_gain(child, 0.3);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.sources[&child].playing.unwrap().voice, voice);
        assert_gain(sounds.sources[&child].playing, (0.3, 0.3));
        sounds.update(None, &world, &listener, now + Duration::from_millis(120));
        assert_eq!(sounds.sources[&child].sound, second);
        assert_ne!(sounds.sources[&child].playing.unwrap().voice, voice);
        sounds.set_attached(None, child, Uuid::nil(), 0.0, FLAG_STOP);
        sounds.set_attached(None, root, first, 0.7, FLAG_LOOP);
        sounds.update(None, &world, &listener, now + Duration::from_millis(130));
        assert!(sounds.sources[&child].playing.is_none());
        assert_gain(sounds.sources[&root].playing, (0.7, 0.7));
        sounds.set_attached(None, root, Uuid::nil(), 0.0, FLAG_STOP);
        assert!(!sounds.sources.contains_key(&root));
        sounds.set_attached(None, root, first, 0.7, FLAG_LOOP);
        sounds.update(None, &world, &listener, now + Duration::from_millis(140));
        world.objects.remove_idx(world.objects.index_of_uuid(&root).unwrap());
        sounds.update(None, &world, &listener, now + Duration::from_millis(150));
        assert_eq!(sounds.voices(), 0, "detaching stops the sound at once");
        // a loop whose object is gone waits out the missing grace (#3023:
        // at a crossing the object can be packets behind its sound), then goes
        assert!(
            sounds
                .sources
                .get(&root)
                .is_some_and(|s| s.playing.is_none() && s.pending.is_some())
        );
        sounds.update(
            None,
            &world,
            &listener,
            now + Duration::from_millis(150) + OBJECT_MISSING_GRACE + Duration::from_secs(1),
        );
        assert!(!sounds.sources.contains_key(&root));
        assert!(!sounds.sources.contains_key(&child));
    }

    /// At a region crossing the `AttachedSound` packet can arrive before
    /// its object update (#3023): the loop waits for the object instead of
    /// being deleted by the first update that cannot place it.
    #[test]
    fn a_loop_arriving_after_its_packet_waits_for_its_object() {
        let mut world = hud_world();
        let (handle, update) = crate::demo::events()
            .into_iter()
            .find_map(|e| match e {
                aurora_net::NetEvent::ObjectUpdates { handle, objects } => {
                    objects.into_iter().find(|u| u.local_id == 101).map(|u| (handle, u))
                }
                _ => None,
            })
            .expect("the demo's object 101 update");
        let object = update.full_id;
        assert_eq!(object_id(&world, 101), object);
        world.objects.remove_idx(world.objects.index_of_uuid(&object).unwrap());
        let asset = Uuid::from_u128(41);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, object, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 0);
        assert!(
            sounds.sources.get(&object).is_some_and(|s| s.pending.is_some()),
            "the loop is kept pending while its object is missing"
        );
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 1, "the loop starts when its object arrives");
        assert!(sounds.sources[&object].playing.is_some());
    }

    /// A one-shot packet ahead of its object keeps the packet's deadline:
    /// the object's first snapshot is stamped at arrival (10 s later
    /// here) and must not extend it, so a clip ready at 16 s is refused.
    #[test]
    fn a_oneshot_packet_ahead_of_its_object_keeps_the_packet_deadline() {
        let mut world = hud_world();
        let (handle, update) = crate::demo::events()
            .into_iter()
            .find_map(|e| match e {
                aurora_net::NetEvent::ObjectUpdates { handle, objects } => {
                    objects.into_iter().find(|u| u.local_id == 101).map(|u| (handle, u))
                }
                _ => None,
            })
            .expect("the demo's object 101 update");
        let object = update.full_id;
        world.objects.remove_idx(world.objects.index_of_uuid(&object).unwrap());
        let asset = Uuid::from_u128(44);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let packet = Instant::now();
        sounds.set_attached_at(None, object, asset, 0.6, 0, packet, true);
        sounds.update(None, &world, &listener, packet);
        assert!(
            sounds.sources.get(&object).is_some_and(|s| s.pending.is_some()),
            "the packet's one-shot waits for its object"
        );
        // the object arrives 10 s after its packet; its first snapshot
        // carries the arrival stamp, as the store stamps it
        world.objects.upsert(handle, update);
        sounds.set_attached_at(None, object, asset, 0.6, 0, packet + Duration::from_secs(10), false);
        sounds.update(None, &world, &listener, packet + Duration::from_secs(16));
        assert_eq!(sounds.voices(), 0, "past the packet's deadline: refused");
        assert!(
            sounds.sources.get(&object).is_none_or(|s| s.pending.is_none()),
            "and not left pending"
        );
    }

    /// An unchanged snapshot replayed after the source's packet deadline
    /// expired (the pending one-shot lapsed at 16 s) is refused even
    /// though the snapshot's own later ask (10 s) is still inside its
    /// patience: the general path must not re-pend it on that later ask.
    #[test]
    fn an_unchanged_replay_after_the_packet_deadline_is_refused() {
        let world = hud_world();
        let object = object_id(&world, 101);
        let asset = Uuid::from_u128(45);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        // no clip inserted yet: the one-shot waits for its asset
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let t0 = Instant::now();
        let t10 = t0 + Duration::from_secs(10);
        sounds.attach_at(None, object, asset, 0.6, 0, t0, true, t0);
        sounds.attach_at(None, object, asset, 0.6, 0, t10, false, t10);
        sounds.update(None, &world, &listener, t0 + Duration::from_secs(16));
        assert!(
            sounds.sources.get(&object).is_some_and(|s| s.pending.is_none()),
            "the pending one-shot expired at the packet deadline"
        );
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let t17 = t0 + Duration::from_secs(17);
        sounds.attach_at(None, object, asset, 0.6, 0, t10, false, t17);
        sounds.update(None, &world, &listener, t17);
        assert_eq!(sounds.voices(), 0, "the unchanged replay does not play late");
        assert!(
            sounds.sources.get(&object).is_none_or(|s| s.pending.is_none()),
            "and is not re-pended on the snapshot's later ask"
        );
    }

    /// A sound changed twice between flushes (A to B and back to A)
    /// reaches the manager as two changes when each update is flushed
    /// before the next is applied: the return to A is a snapshot-stamped
    /// request of its own, so placement after the original packet
    /// deadline still starts it on the later ask.
    #[test]
    fn a_sound_changed_twice_between_flushes_keeps_the_later_ask() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let first = Uuid::from_u128(46);
        let second = Uuid::from_u128(47);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let t0 = Instant::now();
        sounds.attach_at(None, child, first, 0.6, 0, t0, true, t0);
        sounds.update(None, &world, &listener, t0);
        assert!(sounds.sources[&child].pending.is_some(), "the packet one-shot waits unplaced");
        // first change reaches the manager (flushed before the next update)
        sounds.attach_at(None, child, second, 0.6, 0, t0 + Duration::from_secs(10), false, t0);
        assert_eq!(sounds.sources[&child].sound, second);
        // and back: a snapshot-stamped request of its own
        sounds.attach_at(None, child, first, 0.6, 0, t0 + Duration::from_secs(12), false, t0);
        let s = &sounds.sources[&child];
        assert_eq!(s.sound, first);
        assert_eq!(s.asked, t0 + Duration::from_secs(12), "the return to A carries its own ask");
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, t0 + Duration::from_secs(16));
        assert!(sounds.sources[&child].playing.is_some(), "placed inside the later ask's patience");
    }

    /// A nil snapshot between two asks of the same sound ends the first
    /// request: a fresh snapshot after it uses its own ask, even though
    /// the expired packet's ask is past its patience by then.
    #[test]
    fn a_nil_snapshot_clears_the_packet_identity() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let asset = Uuid::from_u128(48);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let t0 = Instant::now();
        sounds.attach_at(None, child, asset, 0.6, 0, t0, true, t0);
        sounds.update(None, &world, &listener, t0);
        assert!(sounds.sources[&child].pending.is_some(), "the packet one-shot waits unplaced");
        // the object clears its sound, then asks for it again at 17 s
        sounds.attach_at(None, child, Uuid::nil(), 0.0, 0, t0 + Duration::from_secs(1), false, t0);
        let t17 = t0 + Duration::from_secs(17);
        sounds.attach_at(None, child, asset, 0.6, 0, t17, false, t17);
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, t17);
        assert!(
            sounds.sources[&child].playing.is_some(),
            "the fresh ask plays on its own deadline, not the expired packet's"
        );
    }

    /// A triggered one-shot refused at the deadline leaves no tentative
    /// heard-from turn behind for the next voice reusing its ID.
    #[test]
    fn an_expired_trigger_leaves_no_tentative_turn() {
        let world = hud_world();
        let emitter = Uuid::from_u128(49);
        let asset = Uuid::from_u128(50);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let t0 = Instant::now();
        // recent emitter memory: this emitter was last heard from the side
        sounds
            .heard
            .set(999, emitter, Some((Vec3::new(3.0, 0.0, 0.0), 1.0)), t0 + Duration::from_secs(10));
        let pos = Vec3::new(0.0, 10.0, 0.0);
        sounds.triggered.push(Triggered {
            local: false,
            source: emitter,
            owner: emitter,
            sound: asset,
            pos,
            follow: None,
            gain: 1.0,
            asked: t0,
            playing: None,
        });
        sounds.update(None, &world, &listener, t0 + Duration::from_secs(16));
        assert_eq!(sounds.voices(), 0, "the expired trigger does not play");
        assert_eq!(
            sounds.heard.apparent(sounds.next_voice, Vec3::ZERO, pos, 1.0),
            pos,
            "no tentative turn survives for the next voice to inherit"
        );
    }

    /// A looped child prim arriving before its parent has no transform for
    /// a frame or two (#3023): it waits unplaced instead of dying.
    #[test]
    fn a_loop_on_a_child_whose_parent_has_not_arrived_waits() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        assert_ne!(parent_id, 0, "the demo child hangs from its root");
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let asset = Uuid::from_u128(42);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::splat(100.0),
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 0);
        assert!(
            sounds.sources.get(&child).is_some_and(|s| s.pending.is_some()),
            "unplaced is not gone: the loop waits for its parent"
        );
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 1, "the loop starts once the parent is back");
    }

    /// The wait is bounded: a loop whose object never arrives is dropped
    /// after the grace, a one-shot (`llPlaySound`) packet ahead of its
    /// object after its patience (issue #3023).
    #[test]
    fn a_loop_whose_object_never_arrives_is_dropped_after_the_grace() {
        let world = hud_world();
        let missing = Uuid::from_u128(9876);
        let asset = Uuid::from_u128(43);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, missing, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources.contains_key(&missing));
        sounds.update(None, &world, &listener, now + OBJECT_MISSING_GRACE - Duration::from_secs(1));
        assert!(sounds.sources.contains_key(&missing), "still within the grace");
        sounds.update(None, &world, &listener, now + OBJECT_MISSING_GRACE + Duration::from_secs(1));
        assert!(!sounds.sources.contains_key(&missing), "dropped once the grace expires");
        assert_eq!(sounds.drops_since_summary, (1, 0), "the loop drop is counted for the summary");
        let missing_oneshot = Uuid::from_u128(9877);
        sounds.set_attached(None, missing_oneshot, asset, 0.6, 0);
        let asked = now + OBJECT_MISSING_GRACE + Duration::from_secs(2);
        sounds.update(None, &world, &listener, asked);
        assert!(
            sounds.sources.contains_key(&missing_oneshot),
            "a one-shot packet ahead of its object waits"
        );
        sounds.update(None, &world, &listener, asked + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        assert!(!sounds.sources.contains_key(&missing_oneshot), "dropped once the patience expires");
        assert_eq!(
            sounds.drops_since_summary,
            (1, 1),
            "the one-shot drop joins the loop drop in the summary counters"
        );
    }

    /// A playing one-shot (`llPlaySound`) whose object is briefly
    /// unplaced at a crossing (a child prim before its parent) is not
    /// deleted: it plays on under the same voice, its queued next sound
    /// survives, and it is placed again when the parent is back.
    #[test]
    fn a_playing_oneshot_whose_parent_has_not_arrived_plays_on() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        assert_ne!(parent_id, 0);
        let first = Uuid::from_u128(47);
        let second = Uuid::from_u128(48);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, first, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("the one-shot plays").voice;
        sounds.set_attached(None, child, second, 0.6, FLAG_QUEUE);
        assert_eq!(sounds.sources[&child].queued, Some(second));
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 1, "unplaced keeps the voice");
        let s = &sounds.sources[&child];
        assert_eq!(s.playing.map(|p| p.voice), Some(voice), "the one-shot plays on");
        assert_eq!(s.queued, Some(second), "the queued sound survives");
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let s = &sounds.sources[&child];
        assert!(
            s.sound == first && s.playing.map(|p| p.voice) == Some(voice),
            "same voice once placed"
        );
        assert_eq!(s.queued, Some(second));
    }

    /// A playing loop whose object is unplaced at a crossing plays on
    /// under the same voice, never restarted from its beginning, and its
    /// Sound explorer row stays playing (LLViewerObject::setRegion keeps
    /// the object's sound over a border). It is kept past the missing
    /// grace while the object is in the store but unplaced, as the
    /// voice object lives on the object until it dies. Time merely
    /// unplaced does not count against the absent grace: a loop
    /// unplaced past the grace and then killed still waits a full
    /// grace from the killing. A killed object's loop is silenced at
    /// once (LLViewerObject::markDead) and waits for it.
    #[test]
    fn a_playing_loop_plays_on_while_its_object_is_unplaced() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        assert_ne!(parent_id, 0);
        let asset = Uuid::from_u128(64);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let row_open = |sounds: &SoundManager| sounds.history.entries().any(|e| e.id == voice && e.stopped.is_none());
        assert!(row_open(&sounds));
        // unplaced for a few frames: same voice, row still playing
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        for ms in [10, 20, 30] {
            sounds.update(None, &world, &listener, now + Duration::from_millis(ms));
            assert_eq!(sounds.sources[&child].playing.map(|p| p.voice), Some(voice), "plays on at {ms} ms");
            assert!(row_open(&sounds), "the explorer row stays playing at {ms} ms");
        }
        assert_eq!(sounds.voices(), 1);
        // placed again: the same voice goes on, nothing restarted
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_millis(40));
        assert_eq!(sounds.sources[&child].playing.map(|p| p.voice), Some(voice));
        assert!(sounds.sources[&child].absent_since.is_none());
        // unplaced past the grace: kept, as the object is still in the
        // store — the grace deletes only an absent object's sound
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let lost = now + Duration::from_millis(50);
        sounds.update(None, &world, &listener, lost);
        sounds.update(None, &world, &listener, lost + OBJECT_MISSING_GRACE + Duration::from_secs(1));
        assert_eq!(
            sounds.sources[&child].playing.map(|p| p.voice),
            Some(voice),
            "kept past the grace while its object is in the store"
        );
        assert!(row_open(&sounds), "and its row stays playing");
        // gone from the store while still unplaced, without first being
        // placed again: the absent grace counts from this moment, not
        // from when the object first went unplaced, so the loop is not
        // deleted on its first absent frame
        let absent_at = lost + OBJECT_MISSING_GRACE + Duration::from_secs(1);
        let (gone_handle, gone_update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, absent_at);
        assert!(sounds.sources.contains_key(&child), "kept on its first absent frame");
        assert!(sounds.sources[&child].pending.is_some(), "and waits while absent");
        sounds.update(None, &world, &listener, absent_at + OBJECT_MISSING_GRACE - Duration::from_secs(1));
        assert!(sounds.sources.contains_key(&child), "still kept a grace after becoming absent");
        world.objects.upsert(gone_handle, gone_update);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        // killed: silenced at once, waiting for the object to come back
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let later = absent_at + OBJECT_MISSING_GRACE + Duration::from_millis(40);
        sounds.update(None, &world, &listener, later);
        assert!(sounds.sources[&child].playing.is_some(), "a new loop plays");
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, later + Duration::from_millis(10));
        assert_eq!(sounds.voices(), 0, "a killed object's loop stops at once");
        assert!(sounds.sources[&child].pending.is_some(), "and waits for its object");
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, later + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 1, "it starts again when the object comes back");
    }

    /// A world loop playing on while its object is unplaced stays a
    /// candidate at its last place: a gain change (`llAdjustSoundVolume`)
    /// still reaches its voice, and it stays among the audible sounds the
    /// occlusion follows.
    #[test]
    fn an_unplaced_loop_still_takes_gain_changes_and_stays_audible() {
        let mut world = hud_world();
        let object = object_id(&world, 101);
        let idx = world.objects.index_of_uuid(&object).unwrap();
        let now = Instant::now();
        let at = Scene::object_transform(&world, idx, now, 0).expect("the demo object is placed").0;
        let asset = Uuid::from_u128(67);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, object, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: at + Vec3::X * 2.0,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &listener, now);
        let before = sounds.sources[&object].playing.expect("loop playing");
        // unplaced: a parent that has not arrived
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        sounds.set_gain(object, 0.3);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        let after = sounds.sources[&object].playing.expect("the loop plays on");
        assert_eq!(after.voice, before.voice);
        assert!(
            (after.gain.0 - before.gain.0 * 0.5).abs() < 1e-4 && (after.gain.1 - before.gain.1 * 0.5).abs() < 1e-4,
            "the new gain reaches the voice: {:?} then {:?}",
            before.gain,
            after.gain
        );
        assert!(
            sounds.audible().iter().any(|a| a.voice == before.voice),
            "still followed by the occlusion"
        );
    }

    /// A loop stopped on purpose (the Sound explorer) is not restarted by
    /// its object briefly going missing: the crossing wait only keeps
    /// loops that were playing or waiting to play.
    #[test]
    fn a_stopped_loop_stays_stopped_when_its_object_goes_missing() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        assert_ne!(parent_id, 0);
        let asset = Uuid::from_u128(44);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("loop playing").voice;
        sounds.stop_logged(None, &[voice]);
        assert!(sounds.sources[&child].playing.is_none() && sounds.sources[&child].pending.is_none());
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(
            sounds.sources[&child].pending.is_none(),
            "a missing object does not rearm a stopped loop"
        );
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0, "the loop stays stopped when its object returns");
        assert!(sounds.sources[&child].playing.is_none() && sounds.sources[&child].pending.is_none());
    }

    /// A play the mixer dropped at its voice cap never sounds, though the
    /// queue accepted it: un-believed, the loop and the preview start
    /// again under fresh voices instead of a phantom "playing".
    #[test]
    fn a_voice_dropped_at_the_mixer_cap_starts_again() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let loop_asset = Uuid::from_u128(45);
        let preview_asset = Uuid::from_u128(46);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(loop_asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(preview_asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, loop_asset, 0.6, FLAG_LOOP);
        sounds.preview(std::iter::once(preview_asset));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let loop_voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let preview_voice = sounds.previews[&preview_asset].1.expect("preview playing").voice;
        sounds.reconcile_dropped(&[loop_voice, preview_voice], now + Duration::from_millis(10));
        assert!(sounds.sources[&child].playing.is_none() && sounds.sources[&child].pending.is_some());
        assert!(sounds.previews[&preview_asset].1.is_none());
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let restarted = sounds.sources[&child].playing.expect("loop restarted");
        assert_ne!(restarted.voice, loop_voice);
        let restarted_preview = sounds.previews[&preview_asset].1.expect("preview restarted");
        assert_ne!(restarted_preview.voice, preview_voice);
    }

    /// The audio output opens in the background, and the audio system can
    /// take minutes: what was believed playing without it starts when it
    /// comes, as it was never heard.
    #[test]
    fn sounds_believed_playing_start_when_the_output_comes() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let [looped, preview, triggered] = [47, 48, 49].map(Uuid::from_u128);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-late-output-tests"));
        for asset in [looped, preview, triggered] {
            sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        }
        sounds.set_attached(None, child, looped, 0.6, FLAG_LOOP);
        sounds.preview(std::iter::once(preview));
        sounds.trigger(triggered, Vec3::Y, None, 1.0);
        let listener = Listener::looking(Vec3::ZERO, Vec3::Y, false, false);
        let voices = |sounds: &SoundManager| {
            [
                sounds.sources[&child].playing,
                sounds.previews[&preview].1,
                sounds.triggered[0].playing,
            ]
            .map(|p| p.map(|p| p.voice))
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let unheard = voices(&sounds);
        assert!(unheard.iter().all(Option::is_some), "{unheard:?}");
        sounds.engine_arrived(now + Duration::from_millis(10));
        assert_eq!(voices(&sounds), [None; 3]);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let heard = voices(&sounds);
        assert!(heard.iter().all(Option::is_some), "{heard:?}");
        assert!(heard.iter().all(|voice| !unheard.contains(voice)), "{unheard:?} then {heard:?}");
        // the loop's row, selected before the output came, still stops it
        sounds.stop_logged(None, &[unheard[0].expect("loop playing")]);
        assert_eq!(voices(&sounds)[0], None);
        sounds.update(None, &world, &listener, now + Duration::from_millis(30));
        assert_eq!(voices(&sounds)[0], None, "the loop does not start again");
    }

    /// A one-shot that ended in the frame before the output came is over: it
    /// is not played late, from its beginning.
    #[test]
    fn sounds_over_when_the_output_comes_are_not_replayed() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let [attached, preview, triggered] = [53, 54, 55].map(Uuid::from_u128);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-late-output-tests"));
        for asset in [attached, preview, triggered] {
            sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        }
        sounds.set_attached(None, child, attached, 0.6, 0);
        sounds.preview(std::iter::once(preview));
        sounds.trigger(triggered, Vec3::Y, None, 1.0);
        let listener = Listener::looking(Vec3::ZERO, Vec3::Y, false, false);
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some());
        assert!(sounds.previews[&preview].1.is_some());
        assert!(sounds.triggered[0].playing.is_some());
        let over = now + Duration::from_millis(100);
        sounds.engine_arrived(over);
        sounds.update(None, &world, &listener, over);
        let left = sounds.sources.get(&child).map(|s| (s.playing.is_some(), s.pending.is_some()));
        assert!(matches!(left, None | Some((false, false))), "{left:?}");
        assert!(sounds.previews.is_empty());
        assert!(sounds.triggered.is_empty());
    }

    /// A one-shot the mixer keeps rejecting keeps its original deadline:
    /// a retry inside the patience starts it, one after it does not,
    /// however often it was rejected meanwhile. A loop retries freely.
    #[test]
    fn a_oneshot_rejected_by_the_mixer_keeps_its_deadline() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let root = object_id(&world, crate::demo::hud::FIRST);
        let oneshot = Uuid::from_u128(51);
        let loop_asset = Uuid::from_u128(52);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(oneshot, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(loop_asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, oneshot, 0.6, 0);
        sounds.set_attached(None, root, loop_asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let first_voice = sounds.sources[&child].playing.expect("one-shot playing").voice;
        let loop_voice = sounds.sources[&root].playing.expect("loop playing").voice;
        // rejected near the deadline: inside the patience it starts again
        sounds.reconcile_dropped(&[first_voice], now + ONE_SHOT_PATIENCE - Duration::from_secs(1));
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE - Duration::from_secs(1));
        let retry_voice = sounds.sources[&child]
            .playing
            .expect("one-shot restarted inside its patience")
            .voice;
        assert_ne!(retry_voice, first_voice);
        // rejected again after the original deadline: no restart
        sounds.reconcile_dropped(&[retry_voice], now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        assert!(sounds.sources[&child].playing.is_none(), "the stale one-shot does not start");
        assert!(sounds.sources[&child].pending.is_none(), "its patience expired");
        // a loop rejected at any time retries freely
        sounds.reconcile_dropped(&[loop_voice], now + Duration::from_secs(60));
        sounds.update(None, &world, &listener, now + Duration::from_secs(60));
        assert!(sounds.sources[&root].playing.is_some(), "the loop restarted");
    }

    /// A pending one-shot re-applied unchanged (every object update
    /// re-applies its sound while its object is unplaced at a crossing)
    /// keeps its first deadline: placed again after the patience, it
    /// does not start late.
    #[test]
    fn a_pending_oneshot_reapplied_unchanged_keeps_its_deadline() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        // the parent has not arrived: the child stays unplaced
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let oneshot = Uuid::from_u128(53);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(oneshot, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, oneshot, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].pending.is_some(), "pending while unplaced");
        // re-applied unchanged from the stored snapshot, as the next
        // object updates do
        let asked = sounds.sources[&child].asked;
        sounds.set_attached_at(None, child, oneshot, 0.6, 0, asked, false);
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE - Duration::from_secs(1));
        assert!(sounds.sources[&child].pending.is_some(), "still pending inside its patience");
        // the parent arrives after the original deadline: no late start,
        // however often the sound was re-applied meanwhile
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        assert!(sounds.sources[&child].playing.is_none(), "the stale one-shot does not start");
        assert!(sounds.sources[&child].pending.is_none(), "its patience expired");
    }

    /// A snapshot re-applied with a later first ask (its packet
    /// reached the store before this source saw it) refreshes the
    /// pending deadline to that ask: placed again after the first
    /// ask's patience but inside the later one, it starts.
    #[test]
    fn a_pending_oneshot_refreshed_by_a_later_snapshot_ask_starts() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let oneshot = Uuid::from_u128(54);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(oneshot, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        // the source is created by a snapshot application (not a packet):
        // a later stored ask may still refresh it (a packet that reached
        // the store before this source saw it). A packet-created ask
        // does not refresh: see the packet-ahead test.
        let now = Instant::now();
        sounds.set_attached_at(None, child, oneshot, 0.6, 0, now, false);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].pending.is_some(), "pending while unplaced");
        let later = now + Duration::from_secs(10);
        sounds.set_attached_at(None, child, oneshot, 0.6, 0, later, false);
        assert_eq!(sounds.sources[&child].asked, later);
        assert_eq!(sounds.sources[&child].pending, Some(later));
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        assert!(sounds.sources[&child].playing.is_some(), "the refreshed one-shot starts");
    }

    /// An unchanged object-update snapshot arriving after a one-shot
    /// expired (here: after it played and ended) does not revive it.
    #[test]
    fn an_expired_oneshot_snapshot_does_not_revive_it() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let oneshot = Uuid::from_u128(56);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(oneshot, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.set_attached_at(None, child, oneshot, 0.6, 0, now, true);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the honk plays");
        // it ends (the clip is a tenth of a second) and its patience
        // runs out: the source goes dormant
        let after = now + ONE_SHOT_PATIENCE + Duration::from_secs(1);
        sounds.update(None, &world, &listener, after);
        assert!(
            sounds.sources[&child].playing.is_none() && sounds.sources[&child].pending.is_none(),
            "ended and expired"
        );
        // an unchanged full update re-applies the stored snapshot now
        sounds.attach_at(None, child, oneshot, 0.6, 0, now, false, after);
        assert!(sounds.sources[&child].pending.is_none(), "the expired snapshot does not revive it");
        sounds.update(None, &world, &listener, after);
        assert_eq!(sounds.voices(), 0, "no late honk");
    }

    /// Two identical honks while the vehicle is unplaced: the second
    /// packet is a new request with its own deadline. Placement
    /// resolves after the first honk's deadline but inside the
    /// second's, so only the second plays, exactly once.
    #[test]
    fn a_second_identical_honk_gets_its_own_deadline() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        // the parent has not arrived: the vehicle stays unplaced
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let oneshot = Uuid::from_u128(57);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(oneshot, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.attach_at(None, child, oneshot, 0.6, 0, now, true, now);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].pending.is_some(), "the first honk waits while unplaced");
        // a second press of the same sound, same flags, 14 seconds on
        let second = now + Duration::from_secs(14);
        sounds.attach_at(None, child, oneshot, 0.6, 0, second, true, second);
        assert_eq!(sounds.sources[&child].asked, second, "the new packet restamps the deadline");
        sounds.update(None, &world, &listener, second);
        assert!(sounds.sources[&child].pending.is_some(), "still waiting while unplaced");
        // placement resolves at 16 seconds: past the first honk's
        // deadline (15), inside the second's
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        let placed_at = now + Duration::from_secs(16);
        sounds.update(None, &world, &listener, placed_at);
        let voice = sounds.sources[&child].playing.expect("only the second honk plays").voice;
        assert_eq!(sounds.voices(), 1);
        // it ends and is not replayed, by the first honk or its own snapshot
        sounds.update(None, &world, &listener, placed_at + Duration::from_secs(1));
        assert_eq!(sounds.voices(), 0, "the honk ended");
        sounds.update(None, &world, &listener, placed_at + Duration::from_secs(2));
        assert_eq!(sounds.voices(), 0, "exactly once");
        assert_eq!(
            sounds.history.entries().filter(|e| e.source == child).count(),
            1,
            "one start in the explorer history"
        );
        assert!(
            sounds.history.entries().any(|e| e.id == voice),
            "the one start is the second honk's voice"
        );
    }

    /// A one-shot that already ended while its object was missing is not
    /// replayed when the object returns: completion is processed before
    /// the missing-object wait, and only its queued successor is kept.
    #[test]
    fn a_oneshot_that_ended_while_missing_is_not_replayed() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        assert_ne!(parent_id, 0);
        let first = Uuid::from_u128(53);
        let second = Uuid::from_u128(54);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, first, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the one-shot plays");
        sounds.set_attached(None, child, second, 0.6, FLAG_QUEUE);
        assert_eq!(sounds.sources[&child].queued, Some(second));
        // the parent goes missing before the first update after the
        // 100 ms clip ended: completion wins over retention
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        sounds.update(None, &world, &listener, now + Duration::from_millis(200));
        let s = &sounds.sources[&child];
        assert!(
            s.playing.is_none() && s.sound == second && s.pending.is_some(),
            "only the successor waits"
        );
        assert_eq!(s.queued, None);
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_millis(210));
        let s = &sounds.sources[&child];
        assert!(
            s.playing.is_some() && s.sound == second,
            "the successor plays, the ended sound is not replayed"
        );
    }

    /// Stopping a suspended loop's Sound explorer row cancels the
    /// restart its missing-object wait would otherwise make.
    #[test]
    fn stopping_a_suspended_loops_row_cancels_its_restart() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(55);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(
            sounds.sources[&child].playing.is_none() && sounds.sources[&child].pending.is_some(),
            "suspended"
        );
        sounds.stop_logged(None, &[voice]);
        assert!(sounds.sources[&child].pending.is_none(), "the row stop cancels the pending restart");
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0, "the loop does not restart");
    }

    /// When a mixer-rejected one-shot expires at its deadline, its
    /// queued successor is promoted with its own patience instead of
    /// stranded in `queued` for good.
    #[test]
    fn a_queued_successor_survives_its_predecessors_expiry() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let first = Uuid::from_u128(56);
        let second = Uuid::from_u128(57);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, first, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("one-shot playing").voice;
        sounds.set_attached_at(None, child, second, 0.6, FLAG_QUEUE, now + Duration::from_secs(5), true);
        assert_eq!(sounds.sources[&child].queued, Some(second));
        // rejected past its deadline: expiry promotes the successor
        sounds.reconcile_dropped(&[voice], now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        sounds.update(None, &world, &listener, now + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_some() && s.sound == second, "the successor starts on expiry");
        assert_eq!(s.queued, None);
    }

    #[test]
    fn queued_snapshot_does_not_refresh_its_predecessor() {
        let object = Uuid::from_u128(9001);
        let asset = Uuid::from_u128(9002);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        let now = Instant::now();
        sounds.set_attached_at(None, object, asset, 0.5, FLAG_QUEUE, now, true);
        let queued = now + Duration::from_secs(5);
        sounds.set_attached_at(None, object, asset, 0.5, FLAG_QUEUE, queued, true);
        sounds.set_attached_at(None, object, asset, 0.7, FLAG_QUEUE, queued, false);
        assert_eq!(sounds.sources[&object].asked, now);
        assert_eq!(sounds.sources[&object].queued_since, Some(queued));
    }

    #[test]
    fn playing_snapshot_does_not_queue_itself() {
        let world = hud_world();
        let object = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(9003);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let now = Instant::now();
        sounds.set_attached_at(None, object, asset, 0.5, FLAG_QUEUE, now, true);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&object].playing.unwrap().voice;
        sounds.set_attached_at(None, object, asset, 0.7, FLAG_QUEUE, now, false);
        assert_eq!(sounds.sources[&object].playing.unwrap().voice, voice);
        assert!(sounds.sources[&object].queued.is_none());
        assert_eq!(sounds.sources[&object].gain, 0.7);
    }

    #[test]
    fn triggered_sound_cannot_start_after_its_deadline() {
        let world = hud_world();
        let asset = Uuid::from_u128(9004);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.trigger(asset, Vec3::ZERO, None, 0.5);
        let asked = sounds.triggered[0].asked;
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &listener, asked + ONE_SHOT_PATIENCE + Duration::from_secs(1));
        assert!(sounds.triggered.is_empty());
        assert_eq!(sounds.voices(), 0);
    }

    /// A successor queued behind a predecessor that expires unplayed
    /// keeps its own ask time: placed again after the successor's
    /// deadline, it is consumed without playing instead of gaining
    /// a fresh patience at promotion.
    #[test]
    fn a_successor_queued_behind_an_expiring_predecessor_keeps_its_ask() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let parent_id = world.objects.get(idx).unwrap().parent_id;
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        let first = Uuid::from_u128(60);
        let second = Uuid::from_u128(61);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.set_attached_at(None, child, first, 0.6, 0, now, true);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].pending.is_some(), "the predecessor waits unplaced");
        sounds.set_attached_at(None, child, second, 0.6, FLAG_QUEUE, now + Duration::from_secs(5), true);
        assert_eq!(sounds.sources[&child].queued, Some(second));
        // placement returns 21 s after the first ask, 16 s after the
        // successor's: both are past their deadlines
        world.objects.get_mut_untracked(idx).unwrap().parent_id = parent_id;
        sounds.update(None, &world, &listener, now + Duration::from_secs(21));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_none(), "the stale successor does not start");
        assert!(s.pending.is_none(), "its patience expired on promotion");
        assert_eq!(s.queued, None);
    }

    /// Stopping a suspended loop's old row must not cancel a newer
    /// request from the same source for the same asset: the suspended
    /// playback is matched by its voice identity, not by asset alone.
    #[test]
    fn stopping_a_suspended_row_does_not_cancel_a_newer_request() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(58);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(sounds.sources[&child].pending.is_some(), "the loop is suspended");
        // a newer one-shot request, same object and asset
        sounds.set_attached(None, child, asset, 0.6, 0);
        sounds.stop_logged(None, &[voice]);
        assert!(
            sounds.sources[&child].pending.is_some(),
            "the newer request survives the old row's stop"
        );
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_some() && s.flags & FLAG_LOOP == 0, "the newer one-shot plays");
    }

    /// A replacement request for a source whose object is already
    /// absent gets its own missing-object patience, not what is left
    /// of its predecessor's.
    #[test]
    fn a_replacement_request_gets_its_own_missing_patience() {
        let world = hud_world();
        let missing = Uuid::from_u128(59);
        let asset = Uuid::from_u128(60);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, missing, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources.contains_key(&missing), "the loop waits out its missing object");
        // a one-shot replaces it 14 s into the absence: its own patience run
        sounds.set_attached(None, missing, asset, 0.6, 0);
        sounds.update(None, &world, &listener, now + Duration::from_secs(14));
        assert!(
            sounds.sources.contains_key(&missing),
            "the replacement did not inherit the old absence"
        );
        sounds.update(
            None,
            &world,
            &listener,
            now + Duration::from_secs(14) + ONE_SHOT_PATIENCE + Duration::from_secs(1),
        );
        assert!(!sounds.sources.contains_key(&missing), "dropped after its own patience");
    }

    /// A queued `llPlaySound` received while its one-shot is suspended
    /// by a missing object waits behind it instead of replacing it.
    #[test]
    fn a_queued_sound_waits_behind_a_suspended_oneshot() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let first = Uuid::from_u128(61);
        let second = Uuid::from_u128(62);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, first, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the one-shot plays");
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(sounds.sources[&child].pending.is_some(), "suspended");
        sounds.set_attached(None, child, second, 0.6, FLAG_QUEUE);
        let s = &sounds.sources[&child];
        assert_eq!(s.queued, Some(second), "queued behind the suspended one-shot");
        assert_eq!(s.sound, first, "the suspended one-shot is not replaced");
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert!(sounds.sources[&child].playing.is_some(), "the one-shot restarts");
        sounds.update(None, &world, &listener, now + Duration::from_millis(170));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_some() && s.sound == second, "then the queued sound plays");
    }

    /// A queued successor promoted after its predecessor played runs on
    /// its promotion deadline while its stored snapshot still carries
    /// its packet ask: re-applying that snapshot only changes its gain,
    /// it neither restarts it nor re-queues it.
    #[test]
    fn a_promoted_successor_takes_gain_from_its_snapshot() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let first = Uuid::from_u128(65);
        let second = Uuid::from_u128(66);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.set_attached_at(None, child, first, 0.6, 0, now, true);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the predecessor plays");
        sounds.set_attached_at(None, child, second, 0.6, FLAG_QUEUE, now, true);
        // the predecessor finishes: the successor is promoted fresh
        sounds.update(None, &world, &listener, now + Duration::from_secs(1));
        let voice = sounds.sources[&child].playing.expect("the successor plays").voice;
        assert_eq!(sounds.sources[&child].sound, second);
        // its stored snapshot (packet ask) is re-applied with a new gain
        sounds.set_attached_at(None, child, second, 0.9, FLAG_QUEUE, now, false);
        let s = &sounds.sources[&child];
        assert_eq!(s.playing.expect("still playing").voice, voice, "not restarted");
        assert_eq!(s.gain, 0.9, "the gain change lands");
        assert_eq!(s.queued, None, "not re-queued behind itself");
    }

    /// A queued successor behind a predecessor that played and was then
    /// suspended by a missing object gets a fresh patience when the
    /// predecessor's own restart expires: it waited for its turn.
    #[test]
    fn a_successor_behind_a_suspended_played_predecessor_starts_fresh() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let first = Uuid::from_u128(67);
        let second = Uuid::from_u128(68);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.set_attached_at(None, child, first, 0.6, 0, now, true);
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the predecessor plays");
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(sounds.sources[&child].pending.is_some(), "suspended by the missing object");
        sounds.set_attached_at(None, child, second, 0.6, FLAG_QUEUE, now, true);
        assert_eq!(sounds.sources[&child].queued, Some(second), "queued behind it");
        // the object returns 16 s after both asks: the predecessor's
        // restart is stale, the successor's turn has come
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_secs(16));
        let s = &sounds.sources[&child];
        assert!(
            s.playing.is_some() && s.sound == second,
            "the successor starts fresh instead of expiring with its predecessor's ask"
        );
    }

    /// A loop resumed under a new voice ID is still stopped by its
    /// original Sound explorer row: the suspended ID retires into the
    /// source's identity until a new request replaces it.
    #[test]
    fn an_old_row_stops_a_resumed_loop() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(63);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let first_voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let resumed = sounds.sources[&child].playing.expect("loop resumed").voice;
        assert_ne!(resumed, first_voice);
        sounds.stop_logged(None, &[first_voice]);
        assert!(sounds.sources[&child].playing.is_none(), "the old row stops the resumed loop");
        sounds.update(None, &world, &listener, now + Duration::from_millis(30));
        assert_eq!(sounds.voices(), 0, "and it does not restart");
    }

    /// A queued successor plays after its waiting predecessor fails
    /// permanently: the failed start advances the queue instead of
    /// leaving the successor stranded behind a dead sound.
    #[test]
    fn a_queued_successor_plays_after_its_predecessor_fails() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let failed_asset = Uuid::from_u128(64);
        let good = Uuid::from_u128(65);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(failed_asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(good, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        {
            let c = sounds.clips.get_mut(&failed_asset).unwrap();
            c.clip = None;
            c.state = 4;
            c.failures = 4;
        }
        sounds.set_attached(None, child, failed_asset, 0.6, 0);
        sounds.set_attached(None, child, good, 0.6, FLAG_QUEUE);
        assert_eq!(sounds.sources[&child].queued, Some(good));
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let s = &sounds.sources[&child];
        assert!(
            s.sound == good && s.pending.is_some() && s.queued.is_none(),
            "the successor was promoted"
        );
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(sounds.sources[&child].playing.is_some(), "the successor plays");
    }

    /// After a loop resumes and then waits out of reach, its original
    /// Sound explorer row still cancels the pending restart through
    /// the retired voice ID.
    #[test]
    fn an_old_row_stops_a_loop_pending_out_of_reach() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(66);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let first_voice = sounds.sources[&child].playing.expect("loop playing").voice;
        let (handle, update) = kill(&mut world, crate::demo::hud::CHILD);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        world.objects.upsert(handle, update);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        let resumed_voice = sounds.sources[&child].playing.expect("the loop resumed").voice;
        assert_ne!(resumed_voice, first_voice, "the resume is a new rendition");
        // out of reach: pending restart, no suspended voice, retired ID only
        sounds.set_radius(child, 2.0);
        let far = Listener {
            pos: Vec3::splat(100.0),
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &far, now + Duration::from_millis(30));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_none() && s.pending.is_some(), "pending out of reach");
        // the pending restart keeps the resumed rendition's identity,
        // and the superseded first voice stays retired, so either row
        // cancels it
        assert_eq!(
            s.suspended_voice,
            Some(resumed_voice),
            "the pending restart keeps its voice identity"
        );
        assert!(s.retired_voices.contains(&first_voice), "the superseded voice stays retired");
        sounds.stop_logged(None, &[first_voice]);
        assert!(sounds.sources[&child].pending.is_none(), "the old row cancels the pending restart");
        sounds.set_radius(child, 0.0);
        sounds.update(None, &world, &listener, now + Duration::from_millis(40));
        assert_eq!(sounds.voices(), 0, "the loop does not restart in reach");
    }

    /// A loop that goes out of reach keeps its voice identity on the
    /// pending restart: its current Sound explorer row cancels it.
    #[test]
    fn stopping_the_current_row_cancels_a_loop_pending_out_of_reach() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let asset = Uuid::from_u128(67);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let voice = sounds.sources[&child].playing.expect("loop playing").voice;
        sounds.set_radius(child, 2.0);
        let far = Listener {
            pos: Vec3::splat(100.0),
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &far, now + Duration::from_millis(10));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_none() && s.pending.is_some(), "pending out of reach");
        assert_eq!(s.suspended_voice, Some(voice), "the pending restart keeps its voice identity");
        sounds.stop_logged(None, &[voice]);
        assert!(sounds.sources[&child].pending.is_none(), "its row cancels the pending restart");
        sounds.set_radius(child, 0.0);
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0, "the loop does not restart in reach");
    }

    /// Blacklisting the playing asset does not discard its allowed
    /// queued successor with it: the successor is promoted and plays.
    #[test]
    fn a_blocked_predecessor_does_not_discard_its_allowed_successor() {
        use crate::world::derender::{Entry, Kind};
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let first = Uuid::from_u128(68);
        let second = Uuid::from_u128(69);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(first, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.insert(second, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, first, 0.6, 0);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        assert!(sounds.sources[&child].playing.is_some(), "the predecessor plays");
        sounds.set_attached(None, child, second, 0.6, FLAG_QUEUE);
        assert_eq!(sounds.sources[&child].queued, Some(second));
        world.derender.add_sound(
            first,
            Entry {
                name: String::new(),
                region: String::new(),
                kind: Kind::Sound(0),
                date: 0,
                permanent: false,
            },
        );
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        let s = &sounds.sources[&child];
        assert!(s.playing.is_some() && s.sound == second, "the allowed successor plays");
        assert_eq!(s.queued, None);
    }

    /// A gain change (`llAdjustSoundVolume`) reaches a loop playing on
    /// an unplaced object through the active pass, instead of waiting
    /// for the object to be placed again.
    #[test]
    fn a_gain_change_reaches_an_unplaced_loop() {
        let mut world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let idx = world.objects.index_of_uuid(&child).unwrap();
        let asset = Uuid::from_u128(70);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-sound-crossing-tests"));
        sounds.insert(asset, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, child, asset, 0.6, FLAG_LOOP);
        let listener = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let now = Instant::now();
        sounds.update(None, &world, &listener, now);
        let before = sounds.sources[&child].playing.expect("loop playing");
        assert!(before.gain.0 > 0.0 || before.gain.1 > 0.0, "audible before: {:?}", before.gain);
        world.objects.get_mut_untracked(idx).unwrap().parent_id = 999_999;
        sounds.set_gain(child, 0.0);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        let p = sounds.sources[&child].playing.expect("still playing unplaced");
        assert_eq!(p.gain, (0.0, 0.0), "the mute reached the unplaced voice");
    }

    /// A cached placement made under another main region rebases into
    /// the current frame: a crossing moves the main origin, and every
    /// render-space position with it, so the unplaced voice keeps its
    /// global place (and its distance to the listener) instead of
    /// landing a region away.
    #[test]
    fn a_cached_placement_rebases_when_the_main_origin_moves() {
        let world = hud_world();
        let (mx, my) = world.main_origin().expect("the demo world has a main region");
        // cached one region west of the current main region, as after
        // an eastward crossing moved the main region east
        let cached_main = Vec3::new(mx as f32 - 256.0, my as f32, 0.0);
        let last = LastPlace {
            origin: Vec3::new(10.0, 20.0, 3.0),
            pos: Vec3::new(4.0, 5.0, 3.0),
            hud: false,
            velocity: Vec3::ZERO,
            main_origin: Some(cached_main),
        };
        let (origin, pos) = last.rebased(&world);
        assert_eq!(origin, Vec3::new(10.0 - 256.0, 20.0, 3.0));
        assert_eq!(pos, Vec3::new(4.0 - 256.0, 5.0, 3.0));
        // the global place is unchanged: cached origin + position
        let current_main = Vec3::new(mx as f32, my as f32, 0.0);
        assert_eq!(current_main + origin, cached_main + last.origin);
        assert_eq!(current_main + pos, cached_main + last.pos);
    }

    #[test]
    fn hud_sounds_honor_cutoff_at_the_wearer() {
        let world = hud_world();
        let child = object_id(&world, crate::demo::hud::CHILD);
        let now = Instant::now();
        let avatar = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let wearer_pos = Scene::object_transform(&world, avatar, now, 0).unwrap().0;
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-hud-sound-tests"));
        let sound = Uuid::from_u128(1);
        sounds.insert(sound, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.apply_object_sound(
            None,
            child,
            AttachedSound {
                id: sound,
                gain: 0.6,
                flags: FLAG_LOOP,
                radius: 2.0,
            },
        );
        let mut listener = Listener {
            pos: wearer_pos + Vec3::X * 4.0,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        sounds.update(None, &world, &listener, now);
        assert_eq!(sounds.voices(), 0, "HUD radius is measured from its wearer, not its audio position");
        listener.pos = wearer_pos + Vec3::X;
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert_gain(sounds.sources[&child].playing, (0.6, 0.6));
        listener.pos = wearer_pos + Vec3::X * 4.0;
        sounds.update(None, &world, &listener, now + Duration::from_millis(20));
        assert_eq!(sounds.voices(), 0);
        sounds.set_radius(child, 0.0);
        sounds.update(None, &world, &listener, now + Duration::from_millis(30));
        assert_gain(sounds.sources[&child].playing, (0.6, 0.6));
    }

    #[test]
    fn hud_sounds_leave_world_and_triggered_sounds_spatial() {
        let world = hud_world();
        let object = object_id(&world, 101);
        let hud = object_id(&world, crate::demo::hud::CHILD);
        let now = Instant::now();
        let idx = world.objects.index_of_uuid(&object).unwrap();
        let pos = Scene::object_transform(&world, idx, now, 0).unwrap().0;
        let listener = Listener {
            pos: pos + Vec3::X * 4.0,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        let sound = Uuid::from_u128(1);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-hud-sound-tests"));
        sounds.insert(sound, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, object, sound, 0.6, FLAG_LOOP);
        // SoundTrigger positions remain in the world, even if the emitter is a HUD.
        sounds.trigger(sound, pos, Some(hud), 0.6);
        sounds.update(None, &world, &listener, now);
        assert_gain(sounds.sources[&object].playing, SoundManager::gains(&listener, pos, 0.6));
        assert_gain(sounds.triggered[0].playing, SoundManager::gains(&listener, pos, 0.6));
        assert_eq!(sounds.triggered[0].pos, pos);
        assert!(sounds.sources[&object].playing.unwrap().gain.1 < 1e-5);
        sounds.set_radius(object, 2.0);
        sounds.update(None, &world, &listener, now + Duration::from_millis(10));
        assert!(sounds.sources[&object].playing.is_none());
        assert!(sounds.triggered[0].playing.is_some());
    }

    #[test]
    fn sounds_are_heard_from_the_camera_or_the_avatar() {
        use crate::settings::VoiceEar;
        let world = hud_world();
        let object = object_id(&world, 101);
        let now = Instant::now();
        let idx = world.objects.index_of_uuid(&object).unwrap();
        let pos = Scene::object_transform(&world, idx, now, 0).unwrap().0;
        // the camera 10 m away, the avatar 1 m from the sound
        let (camera, agent) = (pos + Vec3::X * 10.0, pos + Vec3::Y);
        assert_eq!(ear_position(VoiceEar::Camera, camera, agent), camera);
        assert_eq!(ear_position(VoiceEar::Avatar, camera, agent), agent);
        let sound = Uuid::from_u128(1);
        let mut sounds = SoundManager::new(std::env::temp_dir().join("aurora-ear-sound-tests"));
        sounds.insert(sound, SoundClip::from_pcm(&[0.0; 4800], 1, 48_000));
        sounds.set_attached(None, object, sound, 0.6, FLAG_LOOP);
        // a 2 m cut-off radius, measured from the ear
        // (LLAudioSourceVO::isInCutOffRadius)
        sounds.set_radius(object, 2.0);
        let listener = |ear: VoiceEar| Listener::looking(ear_position(ear, camera, agent), -Vec3::X, false, false);
        sounds.update(None, &world, &listener(VoiceEar::Camera), now);
        assert!(sounds.sources[&object].playing.is_none(), "out of the radius at the camera");
        let at_avatar = listener(VoiceEar::Avatar);
        sounds.update(None, &world, &at_avatar, now + Duration::from_millis(10));
        assert_gain(sounds.sources[&object].playing, SoundManager::gains(&at_avatar, pos, 0.6));
    }

    #[test]
    fn sound_beacons_follow_pending_sources_and_drop_stopped_sounds() {
        let lib = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events() {
            world.apply(event);
        }
        world.apply(crate::demo::beacons::events());
        let object = world.objects.iter().find(|(_, o)| o.key.local_id == 68203).unwrap().1.full_id;
        let mut scene = Scene::new(Default::default(), lib);
        scene.sounds.set_attached(None, object, Uuid::from_u128(1), 0.0, 0);
        assert_eq!(
            scene.sounds.beacon_sources(&world, Instant::now()).len(),
            1,
            "inaudible and waiting for its asset"
        );
        scene.sounds.set_attached(None, object, Uuid::nil(), 0.0, FLAG_STOP);
        assert!(scene.sounds.beacon_sources(&world, Instant::now()).is_empty());
        scene.sounds.trigger(Uuid::from_u128(2), Vec3::new(3.0, 4.0, 5.0), None, 1.0);
        assert_eq!(
            scene.sounds.beacon_sources(&world, Instant::now()),
            [(None, Vec3::new(3.0, 4.0, 5.0))]
        );
    }

    #[test]
    fn distance_and_panning() {
        let l = Listener {
            pos: Vec3::ZERO,
            right: Vec3::X,
            forward: Vec3::Y,
            up: Vec3::Z,
            underwater: false,
            binaural: false,
        };
        // in front, near: full volume on both sides
        let (a, b) = SoundManager::gains(&l, Vec3::new(0.0, 0.5, 0.0), 1.0);
        assert!((a - 1.0).abs() < 1e-3 && (b - 1.0).abs() < 1e-3, "{a} {b}");
        // 11 m ahead: 1 / (1 + 10)
        let (a, _) = SoundManager::gains(&l, Vec3::new(0.0, 11.0, 0.0), 1.0);
        assert!((a - 1.0 / 11.0).abs() < 1e-3, "{a}");
        // on the right: right channel only
        let (a, b) = SoundManager::gains(&l, Vec3::new(3.0, 0.0, 0.0), 1.0);
        assert!(a < 1e-3 && b > 0.3, "{a} {b}");
        // under water it fades much faster
        let w = Listener { underwater: true, ..l };
        let (a, _) = SoundManager::gains(&w, Vec3::new(0.0, 11.0, 0.0), 1.0);
        assert!((a - 1.0 / 51.0).abs() < 1e-3, "{a}");
    }

    #[test]
    fn binaural_placement_is_the_direction_in_the_listeners_frame() {
        // looking east (+x) from (10, 0, 0): north (+y) is on the left
        let off = Listener::looking(Vec3::new(10.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), false, false);
        assert_eq!((off.right, off.forward, off.up), (Vec3::new(0.0, -1.0, 0.0), Vec3::X, Vec3::Z));
        let on = Listener { binaural: true, ..off };
        let pos = Vec3::new(10.0, 6.0, 8.0);
        // off: the panning, unchanged
        assert_eq!(
            SoundManager::placement(&off, pos, 0.8, false),
            Placement::Panned(SoundManager::gains(&off, pos, 0.8))
        );
        // on: the panning's distance gain, the direction (left, above)
        let Placement::Binaural(g, d) = SoundManager::placement(&on, pos, 0.8, false) else {
            panic!("binaural");
        };
        assert!((g - 0.8 / 10.0).abs() < 1e-6, "{g}");
        assert!((d - Vec3::new(-0.6, 0.0, 0.8)).length() < 1e-6, "{d}");
        // behind, below
        let Placement::Binaural(_, d) = SoundManager::placement(&on, Vec3::new(7.0, 0.0, -4.0), 1.0, false) else {
            panic!("binaural");
        };
        assert!((d - Vec3::new(0.0, -0.6, -0.8)).length() < 1e-6, "{d}");
        // HUD sounds and sounds at the head stay centred
        assert_eq!(
            SoundManager::placement(&on, pos, 1.0, true),
            Placement::Panned(SoundManager::gains(&on, pos, 1.0))
        );
        assert!(matches!(SoundManager::placement(&on, on.pos, 1.0, false), Placement::Panned(_)));
        // looking straight up or down still has a frame
        let up = Listener::looking(Vec3::ZERO, Vec3::Z, false, true);
        assert!(up.right.is_normalized() && up.forward.is_normalized() && up.up.is_normalized());
    }
}
