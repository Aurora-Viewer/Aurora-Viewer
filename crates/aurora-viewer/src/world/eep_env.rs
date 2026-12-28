// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llfloaterenvironmentadjust.cpp,
//   newview/llfloaterenvironmentadjust.h,
//   newview/llfloaterfixedenvironment.cpp,
//   newview/llfloaterfixedenvironment.h, newview/llfloaterregioninfo.cpp,
//   newview/llinventorybridge.cpp, llinventory/llsettingssky.cpp,
//   llinventory/llsettingssky.h, llinventory/llsettingswater.cpp,
//   llinventory/llsettingswater.h, newview/llviewermessage.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, manual environment transition time)
//   newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/quickprefs.cpp
//     Copyright (C) 2011, WoLf Loonie @ Second Life
//     Copyright (C) 2013, Zi Ree @ Second Life
//     Copyright (C) 2013, Ansariel Hiller @ Second Life
//     Copyright (C) 2013, Cinder Biscuits @ Me too
//     originally LGPL 2.1 only
//   newview/rlvenvironment.cpp, newview/rlvenvironment.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Which environment (sky and water) the agent sees, and the crossfades
//! between environments.
//!
//! Port of LLEnvironment's selection (newview/llenvironment.cpp, Second Life
//! viewer / Firestorm, Copyright (C) Linden Research, Inc., originally LGPL
//! 2.1): recordEnvironment (region and parcel answers), the environment slots
//! with getSelectedEnvironmentInstance (local > parcel > region > default),
//! updateEnvironment with DayTransition (crossfade from what is shown to the
//! new environment) and LLTrackBlenderLoopingTime::switchTrack (altitude
//! tracks). Firestorm keeps a slot until an answer replaces or clears it, so
//! the region of the previous region stays shown until the new region
//! answers; a parcel slot only applies in its own region.
//!
//! The local environment (ENV_LOCAL) is what the user picks: the environment
//! selector's sky, water and day cycle items (LLEnvironment::setEnvironment
//! with a settings asset: a day replaces everything, a sky or a water is
//! fixed on top, the missing half taken from what is shown), Aurora's time
//! of day presets, "Personal lighting" (LLFloaterEnvironmentAdjust) and
//! "Shared environment" (setSharedEnvironment). It survives region
//! changes and, like EnvironmentPersistAcrossLogin, sessions
//! (saveToSettings / loadFromSettings).

use super::eep::{self, DayCycle, EnvAnswer, Settings, SkyFrame, WaterFrame};
use super::eep_photo::{PhotoChoice, PhotoLayer};
use super::eep_push::PushLayer;
use super::env_select::{SettingsKind, Shown as ListShown};
use aurora_llsd::Llsd;
use aurora_net::RegionHandle;
use glam::{Quat, Vec3};
use std::collections::VecDeque;
use std::sync::Arc;
use uuid::Uuid;

/// LLEnvironment::TRANSITION_DEFAULT (s): environment changes.
pub const TRANSITION_DEFAULT: f32 = 5.0;
/// LLEnvironment::TRANSITION_FAST (s): answers received while teleporting.
pub const TRANSITION_FAST: f32 = 1.0;
/// LLEnvironment::TRANSITION_ALTITUDE (s): sky track switches.
pub const TRANSITION_ALTITUDE: f32 = 5.0;

/// Where a fixed sky or water of the local environment comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalOrigin {
    /// A settings item (its asset).
    Item(Uuid),
    /// A time of day preset (1..=5): its library sky, or the built-in sky
    /// with the preset's sun when that sky could not be fetched.
    Preset(u8),
    /// Edited in "Personal lighting", with the rights of what it was
    /// taken from.
    Personal(SourceRights),
    /// What was shown when the other half was picked
    /// (LLEnvironment::setEnvironment(fixedEnvironment_t) fills the missing
    /// half with the current sky or water, frozen), with its rights.
    Inherited(SourceRights),
}

impl LocalOrigin {
    /// The rights a sky or water of this origin has.
    fn rights(self) -> SourceRights {
        match self {
            LocalOrigin::Item(asset) => SourceRights::Asset(asset),
            // a library sky (or the built-in one with the preset's sun)
            LocalOrigin::Preset(_) => SourceRights::Flags(0),
            LocalOrigin::Personal(r) | LocalOrigin::Inherited(r) => r,
        }
    }
}

/// The rights of the settings a shown sky or water comes from, for the
/// editors that start from what is shown (the snapshots). Kept with the
/// local sky and water taken from what was shown, so a sky frozen or edited
/// in "Personal lighting" keeps the rights of the one it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRights {
    /// The settings' own flags (FLAG_NOCOPY…, `env_edit`).
    Flags(u32),
    /// A settings asset applied from the inventory: the permissions of the
    /// items holding it.
    Asset(Uuid),
    /// No settings to read them from (an experience's environment, a day
    /// an editor applied to oneself).
    Unknown,
}

impl SourceRights {
    /// How the local environment file keeps them (`saved_local`).
    fn to_llsd(self) -> Llsd {
        let mut m = aurora_llsd::Map::new();
        match self {
            SourceRights::Flags(f) => {
                m.insert("flags".into(), Llsd::from(f as i32));
            }
            SourceRights::Asset(id) => {
                m.insert("asset".into(), Llsd::from(id));
            }
            SourceRights::Unknown => {
                m.insert("unknown".into(), Llsd::from(true));
            }
        }
        Llsd::Map(m)
    }

    /// A file without them (a sky the user kept from a library preset, an
    /// own item or the shared environment): no restriction, as the
    /// settings' own flags would read.
    fn from_llsd(v: &Llsd) -> SourceRights {
        if v.has("flags") {
            SourceRights::Flags(v["flags"].as_u32())
        } else if v.has("asset") && !v["asset"].as_uuid().is_nil() {
            SourceRights::Asset(v["asset"].as_uuid())
        } else if v["unknown"].as_bool() {
            SourceRights::Unknown
        } else {
            SourceRights::Flags(0)
        }
    }
}

/// The local environment (DayInstance of ENV_LOCAL): an animated day cycle
/// and / or a fixed sky and water (NO_ANIMATE_SKY / NO_ANIMATE_WATER); a
/// fixed half overrides the day's.
#[derive(Debug, Clone)]
pub struct LocalEnv {
    pub day: Option<(Uuid, Arc<DayCycle>)>,
    pub sky: Option<(LocalOrigin, SkyFrame)>,
    pub water: Option<(LocalOrigin, WaterFrame)>,
    /// Day length and offset (DEFAULT_DAYLENGTH / DEFAULT_DAYOFFSET unless
    /// restored from the last session).
    pub length: f64,
    pub offset: f64,
    generation: u64,
}

impl LocalEnv {
    fn new(generation: u64) -> LocalEnv {
        LocalEnv {
            day: None,
            sky: None,
            water: None,
            length: eep::DEFAULT_DAY_LENGTH,
            offset: eep::DEFAULT_DAY_OFFSET,
            generation,
        }
    }

    /// Sky track, sky and water at a time (the fixed halves first).
    fn frames(&self, altitudes: &[f32; 4], input: &FrameInput) -> (usize, SkyFrame, WaterFrame) {
        let pos = eep::cycle_position(input.unix_secs, self.length, self.offset);
        let track = match (&self.day, &self.sky) {
            (Some((_, d)), None) => d.track_for_altitude(altitudes, input.altitude),
            _ => 0,
        };
        let sky = match (&self.sky, &self.day) {
            (Some((_, s)), _) => *s,
            (None, Some((_, d))) => d.sky_at(pos, track),
            (None, None) => SkyFrame::default(),
        };
        let water = match (&self.water, &self.day) {
            (Some((_, w)), _) => *w,
            (None, Some((_, d))) => d.water_at(pos),
            (None, None) => WaterFrame::default(),
        };
        (track, sky, water)
    }

    /// What the selector's lists show (FloaterQuickPrefs::setSelectedEnvironment):
    /// a day shows in the day list ("Nothing" otherwise) and makes the sky and
    /// water "Based on day cycle" unless a fixed one with an asset
    /// overrides it; a fixed half without an asset matches no entry.
    pub fn shown(&self) -> LocalView {
        let other = if self.day.is_some() {
            ListShown::DayBased
        } else {
            ListShown::Shared
        };
        let half = |o: Option<LocalOrigin>| match o {
            Some(LocalOrigin::Item(id)) => ListShown::Item(id),
            Some(LocalOrigin::Preset(n)) => ListShown::Preset(n),
            Some(LocalOrigin::Personal(_)) => ListShown::Personal,
            Some(LocalOrigin::Inherited(_)) | None => other,
        };
        LocalView {
            sky: half(self.sky.map(|s| s.0)),
            water: half(self.water.map(|w| w.0)),
            day: self.day.as_ref().map_or(ListShown::DayBased, |d| ListShown::Item(d.0)),
        }
    }
}

/// What the selector shows for the sky, water and day lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalView {
    pub sky: ListShown,
    pub water: ListShown,
    pub day: ListShown,
}

impl LocalView {
    pub const SHARED: LocalView = LocalView {
        sky: ListShown::Shared,
        water: ListShown::Shared,
        day: ListShown::Shared,
    };
}

#[derive(Debug, Clone)]
enum PendingState {
    Waiting,
    Ready(Arc<Settings>, Option<LocalOrigin>),
    Failed,
}

/// A settings asset on its way to the local environment, applied in the
/// order they were asked for (a restored day before its fixed sky / water,
/// as loadFromSettings waits for the day).
#[derive(Debug, Clone)]
struct Pending {
    /// Nil for settings restored from the last session's file.
    asset: Uuid,
    kind: SettingsKind,
    state: PendingState,
    /// Restored day length and offset.
    timing: Option<(f64, f64)>,
    /// The time of day preset whose library sky this is (0: none).
    preset: u8,
}

/// The local environment put aside by a parcel's saved one
/// (`world/parcel_env.rs`), with what was still loading for it.
#[derive(Debug, Clone, Default)]
struct Outside {
    local: Option<LocalEnv>,
    preset: u8,
    pending: VecDeque<Pending>,
}

/// Snapshot of the user's local environment choice (applied local state, active
/// preset index, and any in-flight asset loads) so temporary overrides such as
/// MCP lease rollbacks restore pending user choices verbatim.
#[derive(Debug, Clone, Default)]
pub struct LocalEnvSnapshot {
    local: Option<LocalEnv>,
    preset: u8,
    pending: VecDeque<Pending>,
}

/// LOCAL_ENV_STORAGE_FILE of LLEnvironment (in the account folder).
pub const LOCAL_ENV_FILE: &str = "local_environment_data.bin";

/// The local environments whose write was refused: tried again without
/// another change of them, and at exit.
static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-environment-retry", "local environment");

/// A local environment asked to be kept (`None`: its file goes) and not
/// written yet, numbered: the save that ends takes its own away only.
struct Asked {
    path: std::path::PathBuf,
    number: u64,
    bytes: Option<Arc<Vec<u8>>>,
}

/// The latest one asked of each file, until its save has run: a login that
/// comes first reads it here, without a wait.
static ASKED: parking_lot::Mutex<Vec<Asked>> = parking_lot::Mutex::new(Vec::new());

/// The local environment kept for the next session, whole or not at all;
/// `None`: there is nothing to keep, its file goes. Written on the file's
/// save thread (`saves`): a slider of the personal lighting asks for it at
/// each step.
pub fn write_session(path: &std::path::Path, data: Option<&Llsd>) {
    static NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bytes = data.map(|data| Arc::new(aurora_llsd::to_binary(data)));
    let path = path.to_owned();
    {
        let mut asked = ASKED.lock();
        asked.retain(|a| a.path != path);
        asked.push(Asked {
            path: path.clone(),
            number,
            bytes: bytes.clone(),
        });
    }
    crate::saves::replace(path.clone(), move || {
        let written = match bytes {
            Some(bytes) => OWED.write(&path, bytes.to_vec()),
            None => OWED.remove(&path),
        };
        // (written, or owed from here on)
        ASKED.lock().retain(|a| a.number != number);
        if let Err(e) = written {
            log::warn!("local environment not saved ({e}): {}", path.display());
        }
    });
}

/// What `write_session` kept, written yet or not.
pub fn read_session(path: &std::path::Path) -> Option<Vec<u8>> {
    let asked = ASKED.lock().iter().find(|a| a.path == path).map(|a| a.bytes.clone());
    if let Some(bytes) = asked {
        return bytes.map(|bytes| bytes.to_vec());
    }
    if OWED.removal_owed(path) {
        return None;
    }
    OWED.owed(path).or_else(|| std::fs::read(path).ok())
}

/// The viewer closing: a refused one is tried once more, waited for 3 s at
/// most like the settings' (settings.rs): a disk that does not answer never
/// keeps the viewer open.
pub fn save_before_exit() {
    if !OWED.finish_within(std::time::Duration::from_secs(3)) {
        log::warn!("local environment: the last try of a refused write still runs, the viewer closes without it");
    }
}

/// A day cycle in one of the environment slots (LLEnvironment::DayInstance).
#[derive(Debug, Clone)]
struct Slot {
    handle: RegionHandle,
    day: Arc<DayCycle>,
    /// The day's settings map as received (None for Firestorm's default
    /// day, whose asset the settings streamer keeps).
    settings: Option<Arc<Llsd>>,
    length: f64,
    offset: f64,
    /// Bumped on every change: a new slot crossfades even with the same source.
    generation: u64,
}

impl Slot {
    fn position(&self, unix_secs: f64) -> f32 {
        eep::cycle_position(unix_secs, self.length, self.offset)
    }
}

/// Where the shown environment comes from, by priority (EnvSelection_t).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// ENV_EDIT: what an open sky or water editor shows, above everything.
    Edit,
    /// ENV_LOCAL: the environment selector, the time-of-day presets,
    /// "Personal lighting".
    Local(u64),
    /// The photo's own sky, water or day over what lies beneath
    /// (`eep_photo`), while the photo window is open.
    Photo(u64),
    /// ENV_PUSH: what an experience's environment controller pushed.
    Push(u64),
    /// ENV_PARCEL of the main region.
    Parcel(u64),
    /// ENV_REGION: the region's day, or Firestorm's default day asset when
    /// the region has no valid day.
    Region(u64),
    /// ENV_DEFAULT (LLSettingsSky / LLSettingsWater defaults): before the
    /// first answer, or while the default day asset loads.
    BuiltIn,
    /// A region without EEP (no ExtEnvironment capability): the simulator's
    /// legacy sun. Never used for an EEP region (process_time_synch ignores
    /// the simulator sun there).
    Legacy,
}

/// What the frame needs from the world to pick the environment.
#[derive(Debug, Clone, Copy)]
pub struct FrameInput {
    pub main_region: Option<RegionHandle>,
    /// The main region has the ExtEnvironment capability (None: its
    /// capabilities have not arrived yet).
    pub eep_region: Option<bool>,
    /// Sun direction for [`Source::Legacy`].
    pub legacy_sun: Vec3,
    pub unix_secs: f64,
    /// Monotonic seconds (crossfades).
    pub now: f64,
    /// Agent altitude (m) for the sky track.
    pub altitude: f32,
}

/// Agent state when an answer is applied.
#[derive(Debug, Clone, Copy)]
pub struct AnswerContext {
    pub main_region: Option<RegionHandle>,
    /// Local id of the parcel the agent stands on, when known.
    pub agent_parcel: Option<i32>,
    pub teleporting: bool,
}

/// What an ExtEnvironment answer did (logged by the caller, and tested).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerOutcome {
    /// Answer for another region than the agent's (recordEnvironment).
    StaleRegion,
    /// Answer for a parcel the agent has left.
    StaleParcel,
    RegionDay,
    /// The region has no valid day: Firestorm's default day applies.
    RegionDefault,
    ParcelDay,
    /// The parcel has no (valid) day of its own: the region's applies.
    ParcelCleared,
}

#[derive(Debug, Clone, Copy)]
struct Shown {
    source: Source,
    /// Where its sky comes from: `source`, or the environment beneath a
    /// layer that keeps its sky (a water-only push or photo choice).
    sky_source: Source,
    /// The source of `target_sky` and `target_water` (beneath the photo's
    /// layer).
    target_source: Source,
    track: usize,
    sky: SkyFrame,
    water: WaterFrame,
    /// The selected environment without the crossfade (what Firestorm's
    /// DayInstance holds: the half a fixed sky or water inherits, the sky
    /// "Personal lighting" starts from), without the photo's layer.
    target_sky: SkyFrame,
    target_water: WaterFrame,
    /// The same with the photo's layer (what "Keep this light" keeps).
    photo_sky: SkyFrame,
    /// The sun of that sky before the photo turns it (what the photo's
    /// sun sliders restore).
    unturned_sun: Quat,
}

#[derive(Debug, Clone, Copy)]
struct Fade {
    sky: SkyFrame,
    water: WaterFrame,
    start: f64,
    duration: f32,
    /// A crossfade to another environment (`resets_probes`), or one that
    /// took over from it: the local reflection probes wait it out
    /// (`crossfading`).
    to_another: bool,
}

/// The environment slots and the transition state.
#[derive(Debug, Default)]
pub struct EnvSelector {
    pub rlva_locked: bool,
    local: Option<LocalEnv>,
    /// Time of day preset shown by the local sky (0: none).
    local_preset: u8,
    /// The preset was dropped by another local change: the panels follow.
    preset_dropped: bool,
    /// A parcel changed the preset: the panels follow, even when its sky has
    /// loaded by the time they ask.
    preset_moved: bool,
    pending: VecDeque<Pending>,
    /// Assets that could not be loaded, for the FailedToFindSettings message.
    failed_local: Vec<Uuid>,
    /// The local environment changed since the last save.
    local_dirty: bool,
    /// EnvironmentPersistAcrossLogin was off at the last look
    /// ([`Self::take_to_save`]).
    not_kept: bool,
    /// FSEnvironmentManualTransitionTime (s): crossfade of manual changes.
    manual_transition: f32,
    /// Next local change without crossfade (TRANSITION_INSTANT).
    instant_next: bool,
    /// The photo window closed with a light of its own (`close_photo`).
    photo_closing: bool,
    parcel: Option<Slot>,
    region: Option<Slot>,
    /// Region track altitudes (LLEnvironment::mTrackAltitudes), from the
    /// last valid region answer; parcels use them too.
    altitudes: [f32; 4],
    /// The region has no valid day: (region, length, offset) waiting for
    /// the default day asset.
    default_pending: Option<(RegionHandle, f64, f64)>,
    /// Firestorm's default day asset once loaded.
    default_day: Option<Arc<DayCycle>>,
    default_failed: bool,
    generation: u64,
    /// Crossfade length of the next environment change.
    next_fade: f32,
    shown: Option<Shown>,
    fade: Option<Fade>,
    /// Another environment took over since the last `take_sky_change`.
    sky_change: bool,
    /// ENV_EDIT (setEnvironment(ENV_EDIT, sky or water)): the edited half,
    /// the other one frozen at what was shown when the editor opened.
    edit: Option<(SkyFrame, WaterFrame)>,
    /// The photo's own light over the local environment (`eep_photo`).
    photo: PhotoLayer,
    /// What experience environment controllers pushed (`eep_push`).
    push: PushLayer,
    /// The local environment on arrival at a parcel with nothing saved:
    /// what a save there sets aside, rather than the picks leading to it.
    arrival: Option<Outside>,
    /// A parcel's saved environment is on: what comes back on leaving.
    held: Option<Outside>,
    /// A local item failed since a save for a parcel was asked.
    failed_for_save: bool,
    /// The selector changed the photo's choice (a change made elsewhere, a
    /// camera preset, "Keep this light"): the photo window follows.
    photo_changed: bool,
}

impl EnvSelector {
    /// RlvEnvironment's `daytime` without `@setenv=n` (rlvenvironment.cpp):
    /// the day of ENV_LOCAL, ENV_PUSH, ENV_PARCEL then ENV_REGION, blended
    /// at `pos` on the ground-level sky track
    /// (LLTrackBlenderLoopingManual(sky, day, 1): track 1 of the Legacy
    /// Viewer is the first sky track, 0 here), whatever the altitude.
    pub fn rlva_daytime_sky(&self, pos: f32) -> Option<SkyFrame> {
        self.local
            .as_ref()
            .and_then(|l| l.day.as_ref().map(|(_, d)| d))
            .or_else(|| self.push.day())
            .or_else(|| self.parcel.as_ref().map(|s| &s.day))
            .or_else(|| self.region.as_ref().map(|s| &s.day))
            .map(|day| day.sky_at(pos, 0))
    }

    /// RlvEnvironment::getTargetSky (rlvenvironment.cpp) without `@setenv=n`:
    /// the fixed sky of the user's ENV_LOCAL when it has one, the sky shown
    /// otherwise. Read from the local environment itself, not from the
    /// frame shown, so that several forces in one message build on each
    /// other.
    pub fn rlva_target_sky(&self) -> SkyFrame {
        self.local
            .as_ref()
            .and_then(|l| l.sky.as_ref().map(|(_, sky)| *sky))
            .unwrap_or_else(|| self.current().0)
    }

    /// RlvEnvironment writes a force made without `@setenv=n` into ENV_LOCAL
    /// (getTargetEnvironment, getTargetSky(true), rlvenvironment.cpp): the
    /// user's own local environment, which keeps its day (the instance is
    /// cloned) and, when it is new, freezes the water shown
    /// (setEnvironment(fixedEnvironment_t)), with TRANSITION_INSTANT. It
    /// stays once the object is gone, and the user's next choice replaces
    /// it. Not refused by `rlva_locked`: a lock later in the same message
    /// came after it.
    pub fn rlva_local_sky(&mut self, sky: SkyFrame) {
        let rights = self.current_rights_pair().0;
        self.photo_yield(SettingsKind::Sky);
        self.local_mut().sky = Some((LocalOrigin::Personal(rights), sky));
        self.instant_next = true;
        self.drop_preset();
        self.note_local_choice();
    }

    /// `@setenv_asset`, `preset` and `daycycle` without `@setenv=n`:
    /// LLEnvironment::setEnvironment(ENV_LOCAL, asset), by its type.
    pub fn rlva_local_settings(&mut self, asset: Uuid, settings: &Settings) {
        self.photo_yield(match settings {
            Settings::Sky(_) => SettingsKind::Sky,
            Settings::Water(_) => SettingsKind::Water,
            Settings::Day(_) => SettingsKind::Day,
        });
        self.apply_settings(asset, settings, None, None);
    }
    /// An editor shows its sky or water (LLFloaterFixedEnvironment::
    /// updateEditEnvironment, TRANSITION_INSTANT); the other half stays what
    /// was shown when the editing began.
    pub fn set_edit_sky(&mut self, sky: SkyFrame) {
        let water = self.edit.map_or_else(|| self.current().1, |e| e.1);
        self.edit = Some((sky, water));
    }

    /// The day cycle editor: the day at its time cursor.
    pub fn set_edit(&mut self, sky: SkyFrame, water: WaterFrame) {
        self.edit = Some((sky, water));
    }

    /// "Apply only to myself" of the day cycle editor (setEnvironment(
    /// ENV_LOCAL, day)): a local day without an asset.
    pub fn apply_local_day(&mut self, day: DayCycle) {
        if self.rlva_locked {
            return;
        }
        self.photo_yield(SettingsKind::Day);
        self.apply_settings(Uuid::nil(), &Settings::Day(day), None, None);
    }

    pub fn set_edit_water(&mut self, water: WaterFrame) {
        let sky = self.edit.map_or_else(|| self.current().0, |e| e.0);
        self.edit = Some((sky, water));
    }

    /// The editor closed (clearEnvironment(ENV_EDIT)): back to what lies
    /// beneath, with the default transition.
    pub fn clear_edit(&mut self) {
        self.edit = None;
    }

    #[cfg(test)]
    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// The selected sky and water without the crossfade (ENV_CURRENT), what
    /// a new editor starts from.
    pub fn current(&self) -> (SkyFrame, WaterFrame) {
        self.shown
            .map_or((SkyFrame::default(), WaterFrame::default()), |s| (s.target_sky, s.target_water))
    }

    /// "Apply only to myself" of an editor (setEnvironment(ENV_LOCAL, sky or
    /// water)): a fixed half of the local environment, without an asset,
    /// with the rights of the editor's settings.
    pub fn apply_local_sky(&mut self, sky: SkyFrame, rights: SourceRights) {
        if self.rlva_locked {
            return;
        }
        // an edited sky without an asset: "Personal lighting" edits it next
        self.photo_yield(SettingsKind::Sky);
        self.apply_sky(LocalOrigin::Personal(rights), sky);
    }

    pub fn apply_local_water(&mut self, water: WaterFrame, rights: SourceRights) {
        if self.rlva_locked {
            return;
        }
        self.photo_yield(SettingsKind::Water);
        self.apply_water(LocalOrigin::Inherited(rights), water);
    }

    /// The rights of the sky or water `current` returns (what a snapshot
    /// editor starts from). Asked on a user action only.
    pub fn current_rights(&self, kind: SettingsKind) -> SourceRights {
        let Some(shown) = self.shown else {
            return SourceRights::Flags(0);
        };
        let slot = |slot: Option<&Slot>| match slot {
            // the parcel's or region's day: its flags and its frames' (none
            // without a flags key)
            Some(Slot { settings: Some(map), .. }) => SourceRights::Flags(super::env_edit::source_flags(map)),
            // the default day asset of the Legacy Viewer's library
            Some(Slot { settings: None, .. }) => SourceRights::Flags(0),
            None => SourceRights::Unknown,
        };
        match shown.target_source {
            // an open editor's settings (the app knows them), an
            // experience's environment
            Source::Edit | Source::Push(_) | Source::Photo(_) => SourceRights::Unknown,
            Source::Local(_) => self.local.as_ref().map_or(SourceRights::Unknown, |l| local_rights(l, kind)),
            Source::Parcel(_) => slot(self.parcel.as_ref()),
            Source::Region(_) => slot(self.region.as_ref()),
            Source::BuiltIn | Source::Legacy => SourceRights::Flags(0),
        }
    }

    /// `current_rights` of the sky and the water.
    fn current_rights_pair(&self) -> (SourceRights, SourceRights) {
        (self.current_rights(SettingsKind::Sky), self.current_rights(SettingsKind::Water))
    }
    fn slot(&mut self, handle: RegionHandle, day: Arc<DayCycle>, settings: Option<Arc<Llsd>>, length: f64, offset: f64) -> Slot {
        self.generation += 1;
        Slot {
            handle,
            day,
            settings,
            length,
            offset,
            generation: self.generation,
        }
    }

    /// Apply an ExtEnvironment answer for `handle`, requested for
    /// `requested_parcel` (-1: the region). Port of recordEnvironment.
    pub fn on_answer(&mut self, handle: RegionHandle, requested_parcel: i32, answer: EnvAnswer, ctx: AnswerContext) -> AnswerOutcome {
        if ctx.main_region != Some(handle) {
            return AnswerOutcome::StaleRegion;
        }
        let parcel_id = answer.parcel_id;
        if parcel_id != eep::REGION_PARCEL_ID && ctx.agent_parcel.is_some_and(|p| p != requested_parcel) {
            return AnswerOutcome::StaleParcel;
        }
        // the parcel slot of a region the agent left never applies again
        if self.parcel.as_ref().is_some_and(|p| p.handle != handle) {
            self.parcel = None;
        }
        // requestParcel: TRANSITION_FAST while a teleport is in progress
        self.next_fade = if ctx.teleporting { TRANSITION_FAST } else { TRANSITION_DEFAULT };
        let altitudes = answer.altitudes;
        let settings = answer.day_settings.clone();
        let day = answer.valid_day();
        if parcel_id == eep::REGION_PARCEL_ID {
            // a valid region day leaves the parcel's in place (RegionInfo
            // re-requests the region while the agent stays on its parcel)
            match day {
                Some(d) => {
                    self.altitudes = altitudes;
                    self.default_pending = None;
                    let (length, offset) = (d.length, d.offset);
                    self.region = Some(self.slot(handle, Arc::new(d), settings, length, offset));
                    AnswerOutcome::RegionDay
                }
                None => {
                    self.parcel = None;
                    // setEnvironment(ENV_REGION, GetDefaultAssetId()): the
                    // current region slot stays until the asset is loaded,
                    // and gives its length and offset to the default day
                    let (length, offset) = self
                        .region
                        .as_ref()
                        .map_or((eep::DEFAULT_DAY_LENGTH, eep::DEFAULT_DAY_OFFSET), |r| (r.length, r.offset));
                    self.default_pending = Some((handle, length, offset));
                    self.apply_default_day();
                    AnswerOutcome::RegionDefault
                }
            }
        } else {
            match day {
                Some(d) => {
                    let (length, offset) = (d.length, d.offset);
                    self.parcel = Some(self.slot(handle, Arc::new(d), settings, length, offset));
                    AnswerOutcome::ParcelDay
                }
                None => {
                    self.parcel = None;
                    AnswerOutcome::ParcelCleared
                }
            }
        }
    }

    /// Settings assets the selector waits for: Firestorm's default day and
    /// the items picked for the local environment.
    pub fn wanted_settings(&self) -> Vec<Uuid> {
        let mut out = Vec::new();
        if self.default_pending.is_some() && self.default_day.is_none() && !self.default_failed {
            out.push(eep::DEFAULT_DAY_ASSET);
        }
        for p in &self.pending {
            if matches!(p.state, PendingState::Waiting) && !out.contains(&p.asset) {
                out.push(p.asset);
            }
        }
        for id in self.photo.wanted().chain(self.push.wanted()) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// A `PushExpEnvironment` message from an experience controller.
    pub fn push_experience(&mut self, experience: Uuid, message: &Llsd) {
        self.push.handle(experience, message);
    }

    /// The agent forgot or blocked an experience: its environment goes
    /// (Forget fades fast, Block is instant: TRANSITION_FAST / INSTANT).
    pub fn clear_experience(&mut self, experience: Uuid, transition: f32) {
        self.push.clear(experience, transition);
    }

    /// Experiences with something pushed or waiting, for the parcel check
    /// (testExperiencesOnParcel).
    pub fn pushing_experiences(&self) -> Vec<Uuid> {
        self.push.experiences()
    }

    /// A settings asset arrived (`None`: it could not be fetched or parsed).
    pub fn on_settings(&mut self, id: Uuid, settings: Option<Arc<Settings>>) {
        self.photo.on_settings(id, settings.as_ref());
        // onSetEnvAssetLoaded for a pushed environment: FailedToFindSettings
        let failed = self.push.on_settings(id, settings.as_ref());
        self.failed_local.extend(failed);
        let mut local = false;
        for p in self.pending.iter_mut().filter(|p| p.asset == id) {
            if matches!(p.state, PendingState::Waiting) {
                local = true;
                p.state = match &settings {
                    Some(s) => PendingState::Ready(s.clone(), (p.preset != 0).then_some(LocalOrigin::Preset(p.preset))),
                    None => PendingState::Failed,
                };
            }
        }
        if local {
            self.drain_pending();
        }
        if id != eep::DEFAULT_DAY_ASSET {
            return;
        }
        match settings {
            Some(s) => {
                let day = Settings::clone(&s).into_day();
                log::info!(
                    "EEP default day loaded: {} sky keys, {} water keys",
                    day.sky_tracks[0].len(),
                    day.water.len()
                );
                self.default_day = Some(Arc::new(day));
                self.apply_default_day();
            }
            None => {
                // onSetEnvAssetLoaded: Firestorm keeps the current environment
                log::warn!("EEP default day {id} unavailable; keeping the current sky");
                self.default_failed = true;
            }
        }
    }

    fn apply_default_day(&mut self) {
        let (Some((handle, length, offset)), Some(day)) = (self.default_pending, self.default_day.clone()) else {
            return;
        };
        self.default_pending = None;
        self.region = Some(self.slot(handle, day, None, length, offset));
    }

    /// The day of the parcel slot (`parcel`, falling back to the region's,
    /// like createDayCycleFromEnvironment) or of the region slot, as a
    /// settings map with its length and offset (s). `Err(true)`: the region
    /// shows Firestorm's default day, whose map the settings streamer keeps;
    /// `Err(false)`: no day at all.
    pub fn day_settings(&self, parcel: bool) -> Result<(Arc<Llsd>, f64, f64), bool> {
        let slot = if parcel {
            self.parcel.as_ref().or(self.region.as_ref())
        } else {
            self.region.as_ref()
        };
        match slot {
            Some(s) => match &s.settings {
                Some(m) => Ok((m.clone(), s.length, s.offset)),
                None => Err(true),
            },
            None => Err(false),
        }
    }

    /// Length and offset (s) of the region's day (LLPanelRegionEnvironment's
    /// mCurrentEnvironment), when it has one.
    pub fn region_timing(&self) -> Option<(f64, f64)> {
        self.region.as_ref().map(|r| (r.length, r.offset))
    }

    /// Where sky tracks 1..=4 start (LLEnvironment::getRegionAltitudes).
    pub fn altitudes(&self) -> [f32; 4] {
        self.altitudes
    }

    /// Time-of-day preset (0 = none) as the local environment: its library
    /// sky as a fixed local sky, as World > Environment does
    /// (setManualEnvironment(ENV_LOCAL, KNOWN_SKY_*)); 0 is "Use shared
    /// environments" (setSharedEnvironment). The sky shown stays until the
    /// asset arrives, like any settings item picked. If it cannot be
    /// fetched the Legacy Viewer keeps the sky shown (FailedToFindSettings);
    /// Aurora shows its built-in sky with the preset's sun instead, so the
    /// preset still does what its name says.
    pub fn set_time_of_day(&mut self, preset: u8) {
        if self.rlva_locked {
            return;
        }
        if preset == self.local_preset {
            return;
        }
        if preset == 0 {
            self.clear_local();
            self.preset_dropped = false;
            return;
        }
        let Some(asset) = super::env::time_of_day_sky(preset) else {
            return;
        };
        self.photo_yield(SettingsKind::Sky);
        self.push_preset(preset, asset);
        self.preset_dropped = false;
    }

    fn push_preset(&mut self, preset: u8, asset: Uuid) {
        self.pending
            .retain(|p| !(p.kind == SettingsKind::Sky && matches!(p.state, PendingState::Waiting) && !p.asset.is_nil()));
        self.pending.push_back(Pending {
            asset,
            kind: SettingsKind::Sky,
            state: PendingState::Waiting,
            timing: None,
            preset,
        });
        self.local_preset = preset;
    }

    /// The preset to show after a local change that replaced its sky (the
    /// panels' time of day follows), once.
    pub fn take_preset_change(&mut self) -> Option<u8> {
        let moved = std::mem::take(&mut self.preset_moved);
        (std::mem::take(&mut self.preset_dropped) || moved).then_some(self.local_preset)
    }

    /// Each frame: the panels' time of day and the selector's follow each
    /// other. While RLVa holds the environment the panels' choice is put
    /// back to the preset shown, never kept for later: a choice made under
    /// @setenv (a menu still open, a shortcut) is dropped, and nothing
    /// changes when the restriction lifts, as in the Legacy Viewer, whose
    /// greyed entries (menu_viewer.xml, RLV.EnableIfNot setenv) set nothing.
    pub fn sync_time_of_day(&mut self, time_of_day: &mut u8) {
        if let Some(p) = self.take_preset_change() {
            *time_of_day = p;
        }
        if self.rlva_locked {
            *time_of_day = self.local_preset;
        }
        self.set_time_of_day(*time_of_day);
    }

    /// FSEnvironmentManualTransitionTime (s, 0 = instant).
    pub fn set_manual_transition(&mut self, seconds: f32) {
        self.manual_transition = if seconds.is_finite() { seconds.clamp(0.0, 60.0) } else { 0.0 };
    }

    /// Pick a settings item from the `kind` list (selectSkyPreset /
    /// selectWaterPreset / selectDayCyclePreset → setManualEnvironment): its
    /// asset is fetched, then applied by its own type. A newer pick from the
    /// same list replaces one still loading.
    pub fn request_local(&mut self, asset: Uuid, kind: SettingsKind) {
        if self.rlva_locked {
            return;
        }
        self.request_local_item(asset, kind);
    }

    /// An inventory item's "Apply only to myself": no RLVa check there
    /// (LLSettingsBridge::performAction, indra/newview/llinventorybridge.cpp),
    /// so under `@setenv` the item still becomes the local environment, shown
    /// once the lock goes (setManualEnvironment(ENV_LOCAL); only
    /// setSelectedEnvironment is refused, indra/newview/llenvironment.cpp).
    pub fn request_local_item(&mut self, asset: Uuid, kind: SettingsKind) {
        self.photo_yield(kind);
        let mut preset_replaced = false;
        self.pending.retain(|p| {
            let replaced = p.kind == kind && matches!(p.state, PendingState::Waiting) && !p.asset.is_nil();
            preset_replaced |= replaced && p.preset != 0;
            !replaced
        });
        if preset_replaced {
            // the preset's sky will not come: the panels no longer show it
            self.drop_preset();
        }
        self.pending.push_back(Pending {
            asset,
            kind,
            state: PendingState::Waiting,
            timing: None,
            preset: 0,
        });
    }

    /// "Shared environment" (setSharedEnvironment: clearEnvironment(ENV_LOCAL)).
    pub fn clear_local(&mut self) {
        if self.rlva_locked {
            return;
        }
        self.pending.clear();
        if self.local.take().is_some() {
            self.note_local_choice();
        }
        self.drop_preset();
    }

    /// Snapshots the current local environment (sky, water, day cycle, preset,
    /// and any in-flight pending loads) so temporary overrides (such as MCP
    /// lease rollbacks) can restore the user's choice verbatim.
    pub fn snapshot_local(&self) -> LocalEnvSnapshot {
        LocalEnvSnapshot {
            local: self.local.clone(),
            preset: self.local_preset,
            pending: self.pending.clone(),
        }
    }

    /// Restores a previously snapshotted local environment verbatim (including
    /// any pending user asset loads and active preset). Returns `false` if RLVa
    /// currently locks the environment and restoration was refused.
    pub fn restore_local_snapshot(&mut self, prev: LocalEnvSnapshot) -> bool {
        if self.rlva_locked {
            return false;
        }
        self.generation += 1;
        self.local = prev.local.map(|mut l| {
            l.generation = self.generation;
            l
        });
        self.pending = prev.pending;
        self.note_local_choice();
        if prev.preset != 0 {
            if self.local_preset != prev.preset {
                self.local_preset = prev.preset;
                self.preset_moved = true;
            }
            self.preset_dropped = false;
        } else {
            self.drop_preset();
        }
        self.drain_pending();
        true
    }

    pub fn has_local(&self) -> bool {
        self.local.is_some()
    }

    /// An item is still loading for the local environment.
    pub fn local_loading(&self) -> bool {
        !self.pending.is_empty()
    }

    /// What the selector's lists show.
    pub fn local_view(&self) -> LocalView {
        self.local.as_ref().map_or(LocalView::SHARED, LocalEnv::shown)
    }

    /// Assets that could not be loaded since the last call.
    pub fn take_failed(&mut self) -> Vec<Uuid> {
        std::mem::take(&mut self.failed_local)
    }

    fn drain_pending(&mut self) {
        while self.pending.front().is_some_and(|p| !matches!(p.state, PendingState::Waiting)) {
            let Some(p) = self.pending.pop_front() else {
                return;
            };
            match p.state {
                PendingState::Ready(s, origin) => self.apply_settings(p.asset, &s, origin, p.timing),
                PendingState::Failed if p.preset != 0 => {
                    log::warn!(
                        "library sky {} of time of day preset {} could not be loaded: built-in sky with the preset's sun",
                        p.asset,
                        p.preset
                    );
                    let sky = SkyFrame::with_sun(super::env::time_of_day_sun(p.preset));
                    self.apply_sky(LocalOrigin::Preset(p.preset), sky);
                }
                PendingState::Failed => {
                    // onSetEnvAssetLoaded: FailedToFindSettings, nothing changes
                    log::warn!("environment settings {} could not be loaded", p.asset);
                    self.failed_local.push(p.asset);
                    self.failed_for_save = true;
                }
                PendingState::Waiting => {}
            }
        }
    }

    /// LLEnvironment::setEnvironment(ENV_LOCAL, settings) by the settings type.
    fn apply_settings(&mut self, asset: Uuid, settings: &Settings, origin: Option<LocalOrigin>, timing: Option<(f64, f64)>) {
        let origin = origin.unwrap_or(LocalOrigin::Item(asset));
        match settings {
            Settings::Day(d) => {
                // DayInstance::clear + setDay: the fixed sky and water go
                self.generation += 1;
                let mut l = LocalEnv::new(self.generation);
                if let Some((length, offset)) = timing {
                    l.length = if length > 0.0 { length } else { eep::DEFAULT_DAY_LENGTH };
                    l.offset = offset;
                }
                l.day = Some((asset, Arc::new(d.clone())));
                log::info!("local environment: day cycle {asset}");
                self.local = Some(l);
                self.drop_preset();
                self.note_local_choice();
            }
            Settings::Sky(s) => self.apply_sky(origin, *s),
            Settings::Water(w) => self.apply_water(origin, *w),
        }
    }

    /// A preset whose sky is still loading stands: a day restored with it
    /// comes first (`restore_local`), and must not clear it on the way.
    fn drop_preset(&mut self) {
        if self.local_preset != 0 && !self.pending.iter().any(|p| p.preset == self.local_preset) {
            self.local_preset = 0;
            self.preset_dropped = true;
        }
    }

    /// The local environment to change, created with the frozen current
    /// sky and water (setEnvironment(fixedEnvironment_t): a half missing in a
    /// new local environment is what is shown).
    fn local_mut(&mut self) -> &mut LocalEnv {
        self.generation += 1;
        let generation = self.generation;
        let (sky, water) = self
            .shown
            .map_or((SkyFrame::default(), WaterFrame::default()), |s| (s.target_sky, s.target_water));
        let rights = self.current_rights_pair();
        let l = self.local.get_or_insert_with(|| LocalEnv::new(generation));
        l.generation = generation;
        if l.day.is_none() {
            l.sky.get_or_insert((LocalOrigin::Inherited(rights.0), sky));
            l.water.get_or_insert((LocalOrigin::Inherited(rights.1), water));
        }
        l
    }

    fn apply_sky(&mut self, origin: LocalOrigin, sky: SkyFrame) {
        log::info!("local environment: sky {origin:?}");
        self.local_mut().sky = Some((origin, sky));
        match origin {
            // the preset's own sky: the panels keep showing it
            LocalOrigin::Preset(n) => {
                self.local_preset = n;
                self.preset_dropped = false;
            }
            _ => self.drop_preset(),
        }
        self.note_local_choice();
    }

    fn apply_water(&mut self, origin: LocalOrigin, water: WaterFrame) {
        log::info!("local environment: water {origin:?}");
        self.local_mut().water = Some((origin, water));
        self.note_local_choice();
    }

    /// "Personal lighting" opens (LLFloaterEnvironmentAdjust::
    /// captureCurrentEnvironment): the sky and water shown become a fixed
    /// local environment at once (a local day is frozen; a fixed local sky
    /// is edited as it is).
    pub fn capture_personal(&mut self) {
        if self.rlva_locked {
            return;
        }
        // "Personal lighting" edits the light shown: the photo's becomes the
        // user's first (opened from the photo's Light section, or meanwhile)
        self.keep_photo();
        if self.local.as_ref().is_some_and(|l| l.day.is_none()) {
            return;
        }
        let (sky, water) = self
            .shown
            .map_or((SkyFrame::default(), WaterFrame::default()), |s| (s.target_sky, s.target_water));
        let rights = self.current_rights_pair();
        self.generation += 1;
        let mut l = self.local.take().unwrap_or_else(|| LocalEnv::new(self.generation));
        l.generation = self.generation;
        l.sky = Some((LocalOrigin::Personal(rights.0), sky));
        l.water = Some((LocalOrigin::Inherited(rights.1), water));
        self.local = Some(l);
        self.instant_next = true;
        self.drop_preset();
        self.note_local_choice();
    }

    /// The local sky "Personal lighting" edits (nothing without a local
    /// fixed sky). `edit` returns true when it changed something: the sky
    /// becomes the personal one, shown at once.
    pub fn edit_personal(&mut self, edit: impl FnOnce(&mut SkyFrame) -> bool) -> bool {
        if self.rlva_locked {
            return false;
        }
        if !self.photo.choice.is_empty() {
            // the photo's light chosen while the window was open: it is
            // what the user sees, and edits
            self.keep_photo();
            if self.personal_sky().is_none() {
                self.capture_personal();
            }
        }
        let Some((origin, sky)) = self.local.as_mut().and_then(|l| l.sky.as_mut()) else {
            return false;
        };
        let mut s = *sky;
        if !edit(&mut s) {
            return false;
        }
        *sky = s;
        *origin = LocalOrigin::Personal(origin.rights());
        self.drop_preset();
        self.note_local_choice();
        true
    }

    /// The local fixed sky, if any ("Personal lighting" shows it).
    pub fn personal_sky(&self) -> Option<SkyFrame> {
        self.local.as_ref().and_then(|l| l.sky.map(|s| s.1))
    }

    /// The local environment changed since the last call (to save it).
    /// Waits for a set-aside one that is still loading: its file stands.
    pub fn take_local_dirty(&mut self) -> bool {
        if self.held.as_ref().is_some_and(|o| !o.pending.is_empty()) {
            return false;
        }
        std::mem::take(&mut self.local_dirty)
    }

    /// The file of the next session is to be written, or to go: the local
    /// environment changed, or whether it is kept (`persist`,
    /// EnvironmentPersistAcrossLogin). LLEnvironment::saveToSettings looks at
    /// the option as the session ends, changed environment or not.
    pub fn take_to_save(&mut self, persist: bool) -> bool {
        if self.not_kept == persist {
            self.not_kept = !persist;
            self.local_dirty = true;
        }
        if !persist {
            // (nothing of it is written: no load to wait for)
            return std::mem::take(&mut self.local_dirty);
        }
        self.take_local_dirty()
    }

    /// A choice changed the local environment: to save.
    fn note_local_choice(&mut self) {
        self.local_dirty = true;
    }

    /// `saved_local` for the next session: a parcel's saved environment
    /// comes from the parcel, not from this file.
    pub fn saved_session(&self) -> Option<Llsd> {
        match &self.held {
            Some(outside) => outside.local.as_ref().and_then(saved_of),
            None => self.saved_local(),
        }
    }

    /// A parcel's saved environment is on.
    pub fn parcel_held(&self) -> bool {
        self.held.is_some()
    }

    /// The time of day to keep in the settings, likewise.
    pub fn session_time_of_day(&self, shown: u8) -> u8 {
        self.held.as_ref().map_or(shown, |outside| outside.preset)
    }

    fn outside_now(&self) -> Outside {
        Outside {
            local: self.local.clone(),
            preset: self.local_preset,
            pending: self.pending.clone(),
        }
    }

    /// The agent is on a parcel with nothing saved: what a saved environment
    /// had set aside comes back, and this is what a save here would set
    /// aside.
    pub fn settle_parcel(&mut self) {
        if let Some(outside) = self.held.take() {
            self.generation += 1;
            self.local = outside.local.map(|mut l| {
                l.generation = self.generation;
                l
            });
            self.pending = outside.pending;
            self.preset_moved |= self.local_preset != outside.preset;
            self.local_preset = outside.preset;
            self.drain_pending();
        }
        self.arrival = Some(self.outside_now());
    }

    /// The agent is on a parcel with a saved environment (`saved_local`
    /// form, time of day preset): it replaces the local one, set aside until
    /// the agent leaves. Over the photo's light, which stays.
    pub fn hold_parcel(&mut self, data: Option<&Llsd>, preset: u8) {
        if self.held.is_none() {
            // not the arrival: what was picked on the parcel left stands
            self.held = Some(self.outside_now());
        }
        self.arrival = None;
        let dirty = self.local_dirty;
        self.pending.clear();
        self.local = None;
        self.drop_preset();
        if let Some(data) = data {
            self.restore_local(data);
        }
        if let Some(asset) = super::env::time_of_day_sky(preset) {
            self.push_preset(preset, asset);
            self.preset_moved = true;
        }
        self.local_dirty = dirty;
    }

    /// Changes with the local environment or its preset.
    pub fn local_stamp(&self) -> (u64, u8) {
        (self.local.as_ref().map_or(0, |l| l.generation), self.local_preset)
    }

    /// What a save for a parcel would keep.
    pub fn parcel_form(&self) -> (Option<Llsd>, u8) {
        (self.saved_local(), self.local_preset)
    }

    /// A save for a parcel is asked: what fails from now on fails it.
    pub fn arm_parcel_save(&mut self) {
        self.failed_for_save = false;
    }

    /// Save here: the local environment for the parcel, and what stood on
    /// arrival set aside as if it had been saved all along. None with
    /// nothing to keep, or when the item picked for it could not load.
    pub fn capture_parcel(&mut self) -> Option<(Option<Llsd>, u8)> {
        if self.failed_for_save {
            return None;
        }
        let saved = self.saved_local();
        if saved.is_none() && self.local_preset == 0 {
            return None;
        }
        if self.held.is_none() {
            let outside = self.arrival.take().unwrap_or_else(|| self.outside_now());
            self.held = Some(outside);
            // the next session's file goes back to it
            self.local_dirty = true;
        }
        Some((saved, self.local_preset))
    }

    /// The local environment to keep for the next session
    /// (LLEnvironment::saveToSettings): asset ids, or the settings themselves
    /// for a sky / water without an asset; None when there is nothing to keep
    /// (the file is removed). A time of day preset is kept by the settings.
    pub fn saved_local(&self) -> Option<Llsd> {
        self.local.as_ref().and_then(saved_of)
    }

    /// What a camera preset keeps of the light shown: the photo's, as "Keep
    /// this light" would make it (`saved_local` form, time of day preset);
    /// None without a photo light.
    pub fn saved_photo(&self) -> Option<(Option<Llsd>, u8)> {
        if self.photo.choice.is_empty() {
            return None;
        }
        let (local, preset) = self.kept_photo();
        Some((local.as_ref().and_then(saved_of), preset))
    }

    /// The photo's choice, as the selector last left it.
    pub fn photo_choice(&self) -> PhotoChoice {
        self.photo.choice
    }

    /// The photo window's choice for this frame (nothing while RLVa holds
    /// the environment, @setenv: the user's own light is not theirs to
    /// change).
    pub fn set_photo(&mut self, choice: PhotoChoice) {
        if self.rlva_locked && !choice.is_empty() {
            self.photo.set(PhotoChoice::default());
            self.photo_changed = true;
            return;
        }
        self.photo.set(choice);
    }

    /// The photo window closed: the user's own light fades back in over
    /// TRANSITION_DEFAULT, like leaving a local environment, whatever lies
    /// beneath and even when the photo only turned the sun (no change of
    /// source, which alone would not fade).
    pub fn close_photo(&mut self) {
        if !self.photo.choice.is_empty() {
            self.photo.set(PhotoChoice::default());
            self.photo_closing = true;
        }
    }

    /// A camera preset's light replaces the photo's too.
    pub fn drop_photo(&mut self) {
        if !self.photo.choice.is_empty() {
            self.photo.set(PhotoChoice::default());
            self.photo_changed = true;
        }
    }

    /// The selector changed the photo's choice since the last call.
    pub fn take_photo_changed(&mut self) -> bool {
        std::mem::take(&mut self.photo_changed)
    }

    /// An item of the photo's is still loading.
    pub fn photo_loading(&self) -> bool {
        self.photo.loading()
    }

    /// The sun of the sky shown, the photo's sky included but not its own
    /// sun: the one the photo's sun sliders start from and restore.
    pub fn unturned_sun(&self) -> Option<Quat> {
        self.shown.map(|s| s.unturned_sun)
    }

    /// A change made elsewhere (environment window, World menu, an editor's
    /// "Apply only to myself") takes over the photo's own choice of that
    /// list: like the photo's time of day before, it is the user's.
    fn photo_yield(&mut self, kind: SettingsKind) {
        let mut c = self.photo.choice;
        match kind {
            SettingsKind::Sky => {
                c.sky = None;
                c.time = None;
            }
            SettingsKind::Water => c.water = None,
            SettingsKind::Day => c.day = None,
        }
        if c != self.photo.choice {
            self.photo.set(c);
            self.photo_changed = true;
        }
    }

    /// The local environment and its preset as "Keep this light" leaves
    /// them: the photo's loaded choices applied as the lists apply them
    /// (a day replaces the fixed halves, a sky or water is fixed on top
    /// with the other half inherited from what is shown), then its sun on a
    /// fixed sky, the day's frozen if there is none
    /// (captureCurrentEnvironment).
    fn kept_photo(&self) -> (Option<LocalEnv>, u8) {
        let r = self.photo.resolved();
        let (under_sky, under_water) = self.current();
        let under = (self.current_rights_pair(), under_sky, under_water);
        let mut local = self.local.clone();
        let mut preset = self.local_preset;
        if let Some((id, day)) = r.day {
            let mut l = LocalEnv::new(self.generation);
            l.day = Some((id, day));
            local = Some(l);
            preset = 0;
        }
        if let Some((origin, sky)) = r.sky {
            fixed_halves(&mut local, under).sky = Some((origin, sky));
            preset = match origin {
                LocalOrigin::Preset(n) => n,
                _ => 0,
            };
        }
        if let Some((id, water)) = r.water {
            fixed_halves(&mut local, under).water = Some((LocalOrigin::Item(id), water));
        }
        if let Some(sun) = self.photo.choice.sun {
            let shown = self.shown.map_or_else(SkyFrame::default, |s| s.photo_sky);
            let l = fixed_halves(&mut local, under);
            // (without a fixed sky, the sky shown is the local day's)
            let day = l.day.as_ref().map_or(SourceRights::Unknown, |d| day_rights(d.0));
            match &mut l.sky {
                Some((origin, sky)) => {
                    sky.sun_rotation = sun;
                    *origin = LocalOrigin::Personal(origin.rights());
                }
                None => {
                    l.sky = Some((
                        LocalOrigin::Personal(day),
                        SkyFrame {
                            sun_rotation: sun,
                            ..shown
                        },
                    ));
                }
            }
            preset = 0;
        }
        (local, preset)
    }

    /// "Keep this light": the photo's light becomes the user's local
    /// environment, kept for the next session like any choice, and the
    /// photo's layer goes. False when there was nothing to keep.
    pub fn keep_photo(&mut self) -> bool {
        if self.rlva_locked || self.photo.choice.is_empty() {
            return false;
        }
        let (local, preset) = self.kept_photo();
        log::info!("photo light kept as the local environment (time of day {preset})");
        self.generation += 1;
        self.local = local.map(|mut l| {
            l.generation = self.generation;
            l
        });
        if preset != self.local_preset {
            // the panels' time of day follows (`take_preset_change`)
            self.local_preset = preset;
            self.preset_dropped = true;
        }
        self.pending.clear();
        self.note_local_choice();
        // the same light, now the user's: no crossfade
        self.instant_next = true;
        self.photo.set(PhotoChoice::default());
        self.photo_changed = true;
        true
    }

    /// A local environment kept by a camera preset (`saved_local`), chosen
    /// as one from the lists: it replaces the local one and is kept for the
    /// next session like any choice.
    pub fn apply_saved(&mut self, data: &Llsd) {
        if self.rlva_locked {
            return;
        }
        self.drop_photo();
        self.clear_local();
        self.restore_local(data);
        self.note_local_choice();
    }

    /// Restore the last session's local environment (loadFromSettings): the
    /// day first, then the fixed sky and water.
    pub fn restore_local(&mut self, data: &Llsd) {
        let timing = Some((data["day_length"].as_i32() as f64, data["day_offset"].as_i32() as f64));
        if data.has("day_id") && !data["day_id"].as_uuid().is_nil() {
            self.pending.push_back(Pending {
                asset: data["day_id"].as_uuid(),
                kind: SettingsKind::Day,
                state: PendingState::Waiting,
                timing,
                preset: 0,
            });
        } else if data.has("day_llsd")
            && let Some(Settings::Day(day)) = Settings::from_llsd(&data["day_llsd"])
            && day.is_valid()
        {
            self.pending.push_back(Pending {
                asset: Uuid::nil(),
                kind: SettingsKind::Day,
                state: PendingState::Ready(Arc::new(Settings::Day(day)), None),
                timing,
                preset: 0,
            });
        }
        for (kind, id_key, llsd_key) in [
            (SettingsKind::Sky, "sky_id", "sky_llsd"),
            (SettingsKind::Water, "water_id", "water_llsd"),
        ] {
            if data.has(id_key) && !data[id_key].as_uuid().is_nil() {
                self.pending.push_back(Pending {
                    asset: data[id_key].as_uuid(),
                    kind,
                    state: PendingState::Waiting,
                    timing: None,
                    preset: 0,
                });
            } else if data.has(llsd_key)
                && let Some(s) = Settings::from_llsd(&data[llsd_key])
            {
                let rights_key = if kind == SettingsKind::Sky { "sky_rights" } else { "water_rights" };
                let rights = SourceRights::from_llsd(&data[rights_key]);
                let origin = if kind == SettingsKind::Sky && data["sky_personal"].as_bool() {
                    LocalOrigin::Personal(rights)
                } else {
                    LocalOrigin::Inherited(rights)
                };
                self.pending.push_back(Pending {
                    asset: Uuid::nil(),
                    kind,
                    state: PendingState::Ready(Arc::new(s), Some(origin)),
                    timing: None,
                    preset: 0,
                });
            }
        }
        self.drain_pending();
        // restoring is not a change to save again
        self.local_dirty = false;
    }

    /// The selected shared slot (getSelectedEnvironmentInstance below ENV_LOCAL).
    fn selected(&self, input: &FrameInput) -> (Source, Option<&Slot>) {
        if input.eep_region == Some(false) {
            return (Source::Legacy, None);
        }
        if let Some(p) = self.parcel.as_ref().filter(|p| Some(p.handle) == input.main_region) {
            return (Source::Parcel(p.generation), Some(p));
        }
        if let Some(r) = &self.region {
            return (Source::Region(r.generation), Some(r));
        }
        if input.eep_region == Some(true) || self.default_pending.is_some() {
            return (Source::BuiltIn, None);
        }
        (Source::Legacy, None)
    }

    /// Source of the environment shown last (tests, sky log).
    pub fn shown_source(&self) -> Option<Source> {
        self.shown.map(|s| s.source)
    }

    /// Another environment took over since the last call (`resets_probes`):
    /// the reflection probes hold the sky it replaced.
    pub fn take_sky_change(&mut self) -> bool {
        std::mem::take(&mut self.sky_change)
    }

    /// A crossfade to another environment is going: the local reflection
    /// probes wait it out, lest they keep a sky half way
    /// (LLReflectionMapManager::pause, which DayTransition::animate calls
    /// for the transition's length). Asked of the crossfade itself, every
    /// frame: one cut short by another environment, or over while the
    /// probes were not drawn, holds them no longer.
    pub fn crossfading(&self) -> bool {
        self.fade.is_some_and(|f| f.to_another)
    }

    /// Sky and water for this frame, crossfading when the source or the
    /// sky track changes.
    pub fn frame(&mut self, input: &FrameInput) -> (SkyFrame, WaterFrame) {
        let (source, sky_source, track, sky, water) = if let Some((sky, water)) = self.edit {
            (Source::Edit, Source::Edit, 0, sky, water)
        } else if let Some(l) = &self.local {
            let (track, sky, water) = l.frames(&self.altitudes, input);
            let source = Source::Local(l.generation);
            (source, source, track, sky, water)
        } else {
            let (source, slot) = self.selected(input);
            let pushed_day = self.push.day();
            let (track, sky, water) = match slot {
                Some(s) => {
                    let pos = s.position(input.unix_secs);
                    let day = pushed_day.unwrap_or(&s.day);
                    let track = day.track_for_altitude(&self.altitudes, input.altitude);
                    (track, day.sky_at(pos, track), day.water_at(pos))
                }
                None if source == Source::Legacy => (0, SkyFrame::with_sun(input.legacy_sun), WaterFrame::default()),
                None => (0, SkyFrame::default(), WaterFrame::default()),
            };
            if self.push.is_active() {
                let (sky, water) = self.push.apply(sky, water);
                let pushed = Source::Push(self.push.generation());
                (pushed, if self.push.hides_sky() { pushed } else { source }, track, sky, water)
            } else {
                (source, source, track, sky, water)
            }
        };
        // the photo's layer, under an open editor only (`eep_photo`); the
        // targets stay those beneath it, for what a local change inherits
        let (target_sky, target_water, target_source) = (sky, water, source);
        let (source, sky_source, track, mut sky, water) = if source == Source::Edit || self.photo.choice.is_empty() {
            (source, sky_source, track, sky, water)
        } else {
            let r = self.photo.resolve();
            let (t, s, w) = r.compose(&self.altitudes, input, (track, sky, water));
            let photo = Source::Photo(self.photo.generation);
            let source = if r.any() { photo } else { source };
            (source, if r.hides_sky() { photo } else { sky_source }, t, s, w)
        };
        // then the photo's sun, over any sky
        let unturned_sun = sky.sun_rotation;
        if source != Source::Edit
            && let Some(q) = self.photo.choice.sun
        {
            sky.sun_rotation = q;
        }
        // (an open editor hides the photo's light: nothing to fade from)
        let closing = std::mem::take(&mut self.photo_closing) && source != Source::Edit;
        if let Some(prev) = self.shown
            && (closing || prev.source != source || prev.track != track)
        {
            // updateEnvironment: from what is shown (itself possibly mid-fade).
            // Manual local changes use FSEnvironmentManualTransitionTime
            // (Firestorm only fades into a new local environment and changes
            // a live one at once: Aurora fades both, identical with the
            // default 0 s); going back to the shared environment fades over
            // TRANSITION_DEFAULT (setSelectedEnvironment's default).
            let duration = if closing {
                // the photo window closed (`close_photo`); otherwise a local
                // environment beneath would come back as a manual change
                TRANSITION_DEFAULT
            } else if prev.source == source {
                TRANSITION_ALTITUDE
            } else if source == Source::Edit {
                // an editor shows its settings at once (TRANSITION_INSTANT)
                0.0
            } else if prev.source == Source::Edit {
                // onClose: setSelectedEnvironment(ENV_LOCAL), default transition
                TRANSITION_DEFAULT
            } else if matches!(source, Source::Local(_) | Source::Photo(_)) {
                // (the photo's choices are manual changes too)
                if std::mem::take(&mut self.instant_next) {
                    0.0
                } else {
                    self.manual_transition
                }
            } else if matches!(prev.source, Source::Local(_) | Source::Photo(_)) {
                TRANSITION_DEFAULT
            } else if matches!(source, Source::Push(_)) || matches!(prev.source, Source::Push(_)) {
                self.push.transition()
            } else {
                self.next_fade
            };
            log::info!(
                "environment: {:?} track {} -> {source:?} track {track} ({duration} s crossfade)",
                prev.source,
                prev.track
            );
            // (a sky that changed beneath a layer that keeps it with the
            // track: another environment too)
            let instance_changed = closing || prev.source != source || prev.sky_source != sky_source;
            let to_another = resets_probes(instance_changed, duration, &prev.sky, &sky);
            self.sky_change |= to_another;
            self.fade = (duration > 0.0).then_some(Fade {
                sky: prev.sky,
                water: prev.water,
                start: input.now,
                duration,
                // (from a sky still half way to another environment)
                to_another: to_another || self.fade.is_some_and(|f| f.to_another),
            });
        } else if let Some(prev) = self.shown
            && prev.sky_source != sky_source
            && resets_probes(true, 0.0, &prev.photo_sky, &sky)
        {
            // another environment beneath a layer that keeps its sky (a
            // water-only push or photo choice): its sky shows at once, the
            // probes follow it. The Second Life viewer fades it in
            // (DayInjection::onEnvironmentChanged, InjectedTransition over
            // TRANSITION_DEFAULT) and leaves the probes as they are
            // (InjectedTransition::animate neither pauses nor resets them).
            log::info!("environment: the sky beneath {source:?} changed, {sky_source:?} shown at once");
            self.sky_change = true;
        }
        let photo_sky = sky;
        let (sky, water) = match self.fade {
            Some(f) => {
                let t = ((input.now - f.start) as f32 / f.duration).clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.fade = None;
                    (sky, water)
                } else {
                    (f.sky.lerp(&sky, t), f.water.lerp(&water, t))
                }
            }
            None => (sky, water),
        };
        self.shown = Some(Shown {
            source,
            sky_source,
            target_source,
            track,
            sky,
            water,
            target_sky,
            target_water,
            photo_sky,
            unturned_sun,
        });
        (sky, water)
    }
}

/// Whether an environment change sends the reflection probes back to the
/// sky's (`take_sky_change`), as the Second Life viewer and Firestorm do
/// (LLReflectionMapManager::reset, from indra/newview/llenvironment.cpp):
/// - another environment taking over with a crossfade, always
///   (DayTransition::animate, which also pauses the local probes' updates
///   for its length: `EnvSelector::crossfading`;
///   DayInjection::animateSkyChange for an experience's);
/// - one taking over at once, when its sky differs from the one shown
///   (setEnvironment of a fixed sky: DayInstance::setSky compares the
///   skies' hashes). The Second Life viewer leaves the probes as they are
///   when a day cycle takes over at once, holding the old sky until each
///   is drawn again; Aurora sends them back for any sky that differs;
/// - never for a change of altitude track within one day (the day's blender
///   switches tracks without them), nor for the day going by.
fn resets_probes(instance_changed: bool, crossfade: f32, from: &SkyFrame, to: &SkyFrame) -> bool {
    instance_changed && (crossfade > 0.0 || from != to)
}

/// The local environment a fixed half goes into (`EnvSelector::local_mut`
/// without its generation): created with the frozen sky and water shown
/// when it has neither a day nor its own.
fn fixed_halves(local: &mut Option<LocalEnv>, under: ((SourceRights, SourceRights), SkyFrame, WaterFrame)) -> &mut LocalEnv {
    let ((sky_rights, water_rights), sky, water) = under;
    let l = local.get_or_insert_with(|| LocalEnv::new(0));
    if l.day.is_none() {
        l.sky.get_or_insert((LocalOrigin::Inherited(sky_rights), sky));
        l.water.get_or_insert((LocalOrigin::Inherited(water_rights), water));
    }
    l
}

/// The rights of a local day: its item's, Unknown for a day without an
/// asset (an editor's "Apply only to myself").
fn day_rights(asset: Uuid) -> SourceRights {
    if asset.is_nil() {
        SourceRights::Unknown
    } else {
        SourceRights::Asset(asset)
    }
}

/// The rights of the local sky or water: the fixed half's, else the day's.
fn local_rights(l: &LocalEnv, kind: SettingsKind) -> SourceRights {
    let half = if kind == SettingsKind::Water {
        l.water.map(|w| w.0)
    } else {
        l.sky.map(|s| s.0)
    };
    match (half, &l.day) {
        (Some(origin), _) => origin.rights(),
        (None, Some((asset, _))) => day_rights(*asset),
        (None, None) => SourceRights::Flags(0),
    }
}

/// The saved form of a local environment (`EnvSelector::saved_local`).
fn saved_of(l: &LocalEnv) -> Option<Llsd> {
    let mut m = aurora_llsd::Map::new();
    if let Some((id, day)) = &l.day {
        // a day without an asset (the editor's "Apply only to myself") is kept
        // whole (LLEnvironment::saveToSettings, "day_llsd")
        if id.is_nil() {
            m.insert("day_llsd".into(), day.settings_llsd());
        } else {
            m.insert("day_id".into(), Llsd::from(*id));
        }
        m.insert("day_length".into(), Llsd::from(l.length as i32));
        m.insert("day_offset".into(), Llsd::from(l.offset as i32));
    }
    match l.sky {
        Some((LocalOrigin::Item(id), _)) => {
            m.insert("sky_id".into(), Llsd::from(id));
        }
        Some((o @ (LocalOrigin::Personal(_) | LocalOrigin::Inherited(_)), s)) => {
            m.insert("sky_llsd".into(), s.settings_llsd());
            m.insert("sky_personal".into(), Llsd::from(matches!(o, LocalOrigin::Personal(_))));
            m.insert("sky_rights".into(), o.rights().to_llsd());
        }
        Some((LocalOrigin::Preset(_), _)) | None => {}
    }
    match l.water {
        Some((LocalOrigin::Item(id), _)) => {
            m.insert("water_id".into(), Llsd::from(id));
        }
        Some((o, w)) => {
            m.insert("water_llsd".into(), w.settings_llsd());
            m.insert("water_rights".into(), o.rights().to_llsd());
        }
        None => {}
    }
    (!m.is_empty()).then_some(Llsd::Map(m))
}

impl super::World {
    /// Sky and water to render this frame (`time_of_day`: the local preset,
    /// 0 for the shared environment; reset when another local choice
    /// replaced the preset's sky).
    pub fn environment_frames(&mut self, time_of_day: &mut u8) -> (SkyFrame, WaterFrame) {
        let main = self.main_region.and_then(|h| self.regions.get(&h));
        let eep_region = main.filter(|r| !r.caps.is_empty()).map(|r| r.caps.contains_key("ExtEnvironment"));
        let input = FrameInput {
            main_region: self.main_region,
            eep_region,
            legacy_sun: self.sun.map(|(s, _)| s.sun_direction).unwrap_or_else(super::env::midday_sun),
            unix_secs: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
            now: self.env_clock.elapsed().as_secs_f64(),
            altitude: self.agent.position.z,
        };
        self.eep.sync_time_of_day(time_of_day);
        let (sky, water) = self.eep.frame(&input);
        self.rlva_environment_frames((sky, water))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use aurora_llsd::{Llsd, llsd_map};

    const REGION: RegionHandle = 7;

    /// A day whose only sky has the given gamma (an easy marker).
    fn answer(parcel_id: i32, gamma: Option<f64>) -> EnvAnswer {
        let mut env = llsd_map! {
            "parcel_id" => parcel_id,
            "day_length" => 14400,
            "day_offset" => 0,
            "track_altitudes" => Llsd::Array(vec![1000.0.into(), 2000.0.into(), 3000.0.into()]),
        };
        if let Some(g) = gamma {
            let mut frames = aurora_llsd::Map::new();
            frames.insert("s".into(), llsd_map! { "type" => "sky", "gamma" => g });
            frames.insert("w".into(), llsd_map! { "type" => "water" });
            env.insert(
                "day_cycle",
                llsd_map! {
                    "frames" => Llsd::Map(frames),
                    "tracks" => Llsd::Array(vec![
                        Llsd::Array(vec![llsd_map!{"key_keyframe" => 0.0, "key_name" => "w"}]),
                        Llsd::Array(vec![llsd_map!{"key_keyframe" => 0.0, "key_name" => "s"}]),
                    ]),
                },
            );
        }
        EnvAnswer::from_llsd(&env)
    }

    fn ctx(parcel: Option<i32>) -> AnswerContext {
        AnswerContext {
            main_region: Some(REGION),
            agent_parcel: parcel,
            teleporting: false,
        }
    }

    fn input(now: f64) -> FrameInput {
        FrameInput {
            main_region: Some(REGION),
            eep_region: Some(true),
            legacy_sun: Vec3::Z,
            unix_secs: 1000.0,
            now,
            altitude: 25.0,
        }
    }

    fn gamma(sel: &mut EnvSelector, now: f64) -> f32 {
        sel.frame(&input(now)).0.gamma
    }

    #[test]
    fn an_experience_push_overrides_the_parcel_fades_and_clears() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        gamma(&mut sel, 0.0);
        let experience = Uuid::from_u128(9);
        sel.push_experience(
            experience,
            &llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! {
                    "transition_time" => 2.0,
                    "settings" => llsd_map! { "sky" => llsd_map! { "gamma" => 3.0 } },
                },
            },
        );
        assert!((gamma(&mut sel, 1.0) - 0.7).abs() < 1e-6, "the fade starts from the region sky");
        assert!((gamma(&mut sel, 3.1) - 3.0).abs() < 1e-6);
        assert!(matches!(sel.shown_source(), Some(Source::Push(_))));
        assert_eq!(sel.pushing_experiences(), vec![experience]);
        // Forget: back to the shared environment over the fast transition
        sel.clear_experience(experience, 1.0);
        gamma(&mut sel, 4.0);
        assert!((gamma(&mut sel, 5.1) - 0.7).abs() < 1e-6);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
    }

    #[test]
    fn experience_scene_switching_stays_above_refreshed_region_lighting() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        gamma(&mut sel, 0.0);
        let experience = Uuid::from_u128(9);
        let scene = |value| {
            llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! { "settings" => llsd_map! { "sky" => llsd_map! { "gamma" => value } } },
            }
        };
        sel.push_experience(experience, &scene(3.0));
        assert_eq!(gamma(&mut sel, 1.0), 3.0);
        sel.on_answer(REGION, -1, answer(-1, Some(1.2)), ctx(None));
        assert_eq!(gamma(&mut sel, 2.0), 3.0, "a region refresh must not pin the viewer to its sky");
        sel.push_experience(experience, &scene(2.0));
        assert_eq!(gamma(&mut sel, 3.0), 2.0);
        sel.clear_experience(experience, 0.0);
        assert!((gamma(&mut sel, 4.0) - 1.2).abs() < 1e-6);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
    }

    #[test]
    fn parcel_without_day_keeps_the_region_environment() {
        // the Yikes log: region day, then the parcel answer without one
        let mut sel = EnvSelector::default();
        assert_eq!(
            sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None)),
            AnswerOutcome::RegionDay
        );
        assert!((gamma(&mut sel, 0.0) - 0.7).abs() < 1e-6);
        assert_eq!(
            sel.on_answer(REGION, 5, answer(5, None), ctx(Some(5))),
            AnswerOutcome::ParcelCleared
        );
        assert!((gamma(&mut sel, 0.4) - 0.7).abs() < 1e-6);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
        assert!(sel.wanted_settings().is_empty());
    }

    #[test]
    fn parcel_day_overrides_the_region_then_falls_back() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        gamma(&mut sel, 0.0);
        assert_eq!(
            sel.on_answer(REGION, 5, answer(5, Some(1.9)), ctx(Some(5))),
            AnswerOutcome::ParcelDay
        );
        // crossfades over TRANSITION_DEFAULT, then shows the parcel's day
        let g = gamma(&mut sel, 10.0);
        assert!((g - 0.7).abs() < 1e-6, "fade starts from the region sky: {g}");
        assert!((gamma(&mut sel, 15.1) - 1.9).abs() < 1e-6);
        // the region answers again (RegionInfo): the parcel's day stays
        assert_eq!(
            sel.on_answer(REGION, -1, answer(-1, Some(0.8)), ctx(Some(5))),
            AnswerOutcome::RegionDay
        );
        assert!((gamma(&mut sel, 16.0) - 1.9).abs() < 1e-6);
        // another parcel without a day: back to the region
        sel.on_answer(REGION, 6, answer(6, None), ctx(Some(6)));
        gamma(&mut sel, 20.0);
        assert!((gamma(&mut sel, 25.1) - 0.8).abs() < 1e-6);
        // the parcel slot never applies in another region
        sel.on_answer(REGION, 6, answer(6, Some(1.9)), ctx(Some(6)));
        let other = FrameInput {
            main_region: Some(REGION + 1),
            ..input(40.0)
        };
        sel.frame(&other);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
    }

    #[test]
    fn region_without_valid_day_uses_the_default_day() {
        let mut sel = EnvSelector::default();
        assert_eq!(sel.on_answer(REGION, -1, answer(-1, None), ctx(None)), AnswerOutcome::RegionDefault);
        assert_eq!(sel.wanted_settings(), vec![eep::DEFAULT_DAY_ASSET]);
        // built-in defaults while the asset loads, never the legacy sun
        let (sky, _) = sel.frame(&input(0.0));
        assert_eq!(sky.sun_rotation, SkyFrame::default().sun_rotation);
        assert_eq!(sel.shown_source(), Some(Source::BuiltIn));
        let asset = Settings::Day(DayCycle::fixed(
            SkyFrame {
                gamma: 1.3,
                ..Default::default()
            },
            WaterFrame::default(),
        ));
        sel.on_settings(eep::DEFAULT_DAY_ASSET, Some(Arc::new(asset)));
        assert!(sel.wanted_settings().is_empty());
        gamma(&mut sel, 1.0);
        assert!((gamma(&mut sel, 6.1) - 1.3).abs() < 1e-6);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
        let r = sel.region.as_ref().expect("region slot");
        assert_eq!((r.length, r.offset), (eep::DEFAULT_DAY_LENGTH, eep::DEFAULT_DAY_OFFSET));
        // a region day with an empty water track is invalid too
        let mut a = answer(-1, Some(0.7));
        if let Some(d) = a.day.as_mut() {
            d.water.clear();
        }
        assert_eq!(sel.on_answer(REGION, -1, a, ctx(None)), AnswerOutcome::RegionDefault);
    }

    #[test]
    fn stale_answers_are_ignored() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        // the agent already left parcel 5 for parcel 6
        assert_eq!(
            sel.on_answer(REGION, 5, answer(5, Some(1.9)), ctx(Some(6))),
            AnswerOutcome::StaleParcel
        );
        // an answer for the region the agent left
        assert_eq!(
            sel.on_answer(REGION + 1, -1, answer(-1, None), ctx(Some(6))),
            AnswerOutcome::StaleRegion
        );
        assert!((gamma(&mut sel, 0.0) - 0.7).abs() < 1e-6);
        assert!(sel.wanted_settings().is_empty());
    }

    #[test]
    fn crossfade_interpolates_and_is_fast_when_teleporting() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(1.0)), ctx(None));
        gamma(&mut sel, 0.0);
        sel.on_answer(REGION, -1, answer(-1, Some(2.0)), ctx(None));
        assert!((gamma(&mut sel, 10.0) - 1.0).abs() < 1e-6);
        assert!((gamma(&mut sel, 12.5) - 1.5).abs() < 1e-5, "halfway through 5 s");
        assert!((gamma(&mut sel, 15.0) - 2.0).abs() < 1e-6);
        let tp = AnswerContext {
            teleporting: true,
            ..ctx(None)
        };
        sel.on_answer(REGION, -1, answer(-1, Some(3.0)), tp);
        gamma(&mut sel, 20.0);
        assert!((gamma(&mut sel, 20.5) - 2.5).abs() < 1e-5, "halfway through 1 s");
        assert!((gamma(&mut sel, 21.0) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn altitude_track_switch_fades() {
        let mut sel = EnvSelector::default();
        let mut a = answer(-1, Some(1.0));
        if let Some(d) = a.day.as_mut() {
            let high = SkyFrame {
                gamma: 2.0,
                ..Default::default()
            };
            d.sky_tracks[1] = vec![(0.0, high)];
        }
        sel.on_answer(REGION, -1, a, ctx(None));
        assert!((gamma(&mut sel, 0.0) - 1.0).abs() < 1e-6);
        let high = |now| FrameInput {
            altitude: 1500.0,
            ..input(now)
        };
        assert!((sel.frame(&high(1.0)).0.gamma - 1.0).abs() < 1e-6);
        assert!((sel.frame(&high(3.5)).0.gamma - 1.5).abs() < 1e-5);
        assert!((sel.frame(&high(6.0)).0.gamma - 2.0).abs() < 1e-6);
    }

    #[test]
    fn an_editor_shows_its_settings_at_once_and_fades_back_on_close() {
        let mut sel = EnvSelector::default();
        sel.frame(&input(0.0));
        let base = sel.current();
        let edited = SkyFrame { gamma: 3.0, ..base.0 };
        sel.set_edit_sky(edited);
        assert!(sel.editing());
        assert!((gamma(&mut sel, 1.0) - 3.0).abs() < 1e-6, "instant");
        assert_eq!(sel.shown_source(), Some(Source::Edit));
        // a water edit keeps the edited sky
        sel.set_edit_water(WaterFrame {
            fog_density: 7.0,
            ..base.1
        });
        let (sky, water) = sel.frame(&input(1.5));
        assert!((sky.gamma - 3.0).abs() < 1e-6 && water.fog_density == 7.0);
        // applying it to myself changes what lies beneath, not what is shown
        sel.apply_local_sky(edited, SourceRights::Flags(0));
        assert!((gamma(&mut sel, 2.0) - 3.0).abs() < 1e-6);
        sel.clear_edit();
        assert!(!sel.editing());
        assert!((gamma(&mut sel, 3.0) - 3.0).abs() < 1e-6, "the local sky is the edited one");
        assert!(matches!(sel.shown_source(), Some(Source::Local(_))));
        assert_eq!(sel.local_view().sky, ListShown::Personal);
    }

    #[test]
    fn legacy_region_and_local_presets() {
        let mut sel = EnvSelector::default();
        let legacy = FrameInput {
            eep_region: Some(false),
            ..input(0.0)
        };
        let (sky, _) = sel.frame(&legacy);
        assert!(sky.sun_direction().z > 0.99);
        assert_eq!(sel.shown_source(), Some(Source::Legacy));
        // capabilities not there yet and no answer: legacy too
        sel.frame(&FrameInput {
            eep_region: None,
            ..input(1.0)
        });
        assert_eq!(sel.shown_source(), Some(Source::Legacy));
        sel.set_time_of_day(4);
        library_sky_arrives(&mut sel, 4);
        sel.frame(&input(2.0));
        assert!(matches!(sel.shown_source(), Some(Source::Local(_))));
        let (sky, _) = sel.frame(&input(7.1));
        assert!(sky.sun_direction().z < 0.0, "midnight preset");
    }

    #[test]
    fn only_another_environment_sends_the_reflection_probes_back() {
        let day = SkyFrame::with_sun(Vec3::new(0.3, 0.0, 0.95));
        let night = SkyFrame::with_sun(Vec3::new(0.3, 0.0, -0.95));
        // with a crossfade, always (DayTransition), even to the same sky
        assert!(resets_probes(true, TRANSITION_DEFAULT, &day, &day));
        // at once, only to another sky (setSky's hash)
        assert!(resets_probes(true, 0.0, &day, &night));
        assert!(!resets_probes(true, 0.0, &day, &day));
        // an altitude track, the day going by: never
        assert!(!resets_probes(false, TRANSITION_ALTITUDE, &day, &night));
        assert!(!resets_probes(false, 0.0, &day, &night));
    }

    #[test]
    fn a_sky_switched_at_once_is_reported_once_and_the_day_going_by_never() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        // the first environment shown replaces none
        gamma(&mut sel, 0.0);
        assert!(!sel.take_sky_change());
        for (now, unix_secs) in [(1.0, 4600.0), (2.0, 9000.0)] {
            sel.frame(&FrameInput { unix_secs, ..input(now) });
        }
        assert!(!sel.take_sky_change(), "the day going by");
        // night picked at once (no manual transition by default)
        let night = SkyFrame {
            gamma: 2.0,
            ..SkyFrame::with_sun(Vec3::new(0.3, 0.0, -0.95))
        };
        sel.apply_local_sky(night, SourceRights::Flags(0));
        gamma(&mut sel, 3.0);
        assert!(sel.take_sky_change() && !sel.crossfading());
        assert!(!sel.take_sky_change(), "once");
        // the same sky applied again: the probes hold it already
        sel.apply_local_sky(night, SourceRights::Flags(0));
        gamma(&mut sel, 4.0);
        assert!(matches!(sel.shown_source(), Some(Source::Local(_))));
        assert!(!sel.take_sky_change());
        // back to the shared environment: the local probes wait out its
        // crossfade
        sel.clear_local();
        gamma(&mut sel, 5.0);
        assert!(matches!(sel.shown_source(), Some(Source::Region(_))));
        assert!(sel.take_sky_change() && sel.crossfading());
        gamma(&mut sel, 5.0 + f64::from(TRANSITION_DEFAULT) - 0.1);
        assert!(sel.crossfading());
        gamma(&mut sel, 5.0 + f64::from(TRANSITION_DEFAULT) + 0.1);
        assert!(!sel.crossfading());
    }

    #[test]
    fn a_new_day_beneath_a_water_only_push_on_another_track_is_reported_and_the_altitude_alone_not() {
        let mut sel = EnvSelector::default();
        let high = |now| FrameInput {
            altitude: 1500.0,
            ..input(now)
        };
        // a day with its ground track only: the high altitude takes it too
        sel.on_answer(REGION, -1, answer(-1, Some(1.0)), ctx(None));
        sel.frame(&high(0.0));
        sel.push_experience(
            Uuid::from_u128(9),
            &llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! {
                    "transition_time" => 0.0,
                    "settings" => llsd_map! { "water" => llsd_map! { "water_fog_density" => 4.0 } },
                },
            },
        );
        sel.frame(&high(1.0));
        assert!(!sel.take_sky_change(), "the same sky");
        // a new region day whose high track the altitude selects: another
        // environment beneath the pushed water, on another track
        let mut b = answer(-1, Some(1.0));
        if let Some(d) = b.day.as_mut() {
            let high_sky = SkyFrame {
                gamma: 2.0,
                ..Default::default()
            };
            d.sky_tracks[1] = vec![(0.0, high_sky)];
        }
        sel.on_answer(REGION, -1, b, ctx(None));
        sel.frame(&high(2.0));
        assert!(sel.take_sky_change() && sel.crossfading());
        assert!((sel.frame(&high(8.0)).0.gamma - 2.0).abs() < 1e-6);
        assert!(!sel.crossfading());
        // down to the same day's ground track: an altitude switch alone
        sel.frame(&input(9.0));
        assert!(!sel.take_sky_change() && !sel.crossfading());
    }

    #[test]
    fn a_crossfade_cut_short_by_another_environment_holds_the_probes_no_longer() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        let region_sky = sel.frame(&input(0.0)).0;
        // an experience's water over 5 s: a crossfade to another
        // environment, which the local probes wait out
        let experience = Uuid::from_u128(9);
        sel.push_experience(
            experience,
            &llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! {
                    "transition_time" => 5.0,
                    "settings" => llsd_map! { "water" => llsd_map! { "water_fog_density" => 4.0 } },
                },
            },
        );
        gamma(&mut sel, 1.0);
        assert!(sel.take_sky_change() && sel.crossfading());
        gamma(&mut sel, 3.0);
        assert!(sel.crossfading());
        // the same sky picked at once: that crossfade is over
        sel.apply_local_sky(region_sky, SourceRights::Flags(0));
        gamma(&mut sel, 3.5);
        assert!(!sel.crossfading());
    }

    #[test]
    fn a_new_sky_beneath_a_water_only_push_is_reported_and_beneath_a_pushed_sky_not() {
        let push = |part: &str, transition: f64| {
            let settings = match part {
                "water" => llsd_map! { "water" => llsd_map! { "water_fog_density" => 4.0 } },
                _ => llsd_map! { "sky" => llsd_map! { "gamma" => 3.0 } },
            };
            llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! { "transition_time" => transition, "settings" => settings },
            }
        };
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        gamma(&mut sel, 0.0);
        let experience = Uuid::from_u128(9);
        sel.push_experience(experience, &push("water", 0.0));
        gamma(&mut sel, 1.0);
        assert!(matches!(sel.shown_source(), Some(Source::Push(_))));
        assert!(!sel.take_sky_change(), "the same sky");
        // the region's sky changes beneath the pushed water: shown at once
        sel.on_answer(REGION, -1, answer(-1, Some(1.2)), ctx(None));
        assert!((gamma(&mut sel, 2.0) - 1.2).abs() < 1e-6);
        assert!(sel.take_sky_change());
        for (now, unix_secs) in [(3.0, 4600.0), (4.0, 9000.0)] {
            sel.frame(&FrameInput { unix_secs, ..input(now) });
        }
        assert!(!sel.take_sky_change(), "the day going by");
        // the pushed gamma over the region's sky: a region sky that differs
        // in its gamma alone leaves the sky shown as it is
        sel.push_experience(experience, &push("sky", 0.0));
        gamma(&mut sel, 5.0);
        assert!(sel.take_sky_change());
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        assert_eq!(gamma(&mut sel, 6.0), 3.0);
        assert!(!sel.take_sky_change());
    }

    /// The library sky of a time of day preset arrives (here the built-in
    /// sky with the preset's sun).
    fn library_sky_arrives(sel: &mut EnvSelector, preset: u8) {
        let id = super::super::env::time_of_day_sky(preset).expect("a preset");
        assert_eq!(sel.wanted_settings(), vec![id]);
        let sky = SkyFrame::with_sun(super::super::env::time_of_day_sun(preset));
        sel.on_settings(id, Some(Arc::new(Settings::Sky(sky))));
    }

    const SKY: Uuid = Uuid::from_u128(0x51);
    const WATER: Uuid = Uuid::from_u128(0x52);
    const DAY: Uuid = Uuid::from_u128(0x53);

    pub(in crate::world) fn sky_asset(gamma: f32) -> Arc<Settings> {
        Arc::new(Settings::Sky(SkyFrame {
            gamma,
            ..Default::default()
        }))
    }

    fn water_asset(fog: f32) -> Arc<Settings> {
        Arc::new(Settings::Water(WaterFrame {
            fog_density: fog,
            ..Default::default()
        }))
    }

    fn day_asset(gamma: f32, fog: f32) -> Arc<Settings> {
        Arc::new(Settings::Day(DayCycle::fixed(
            SkyFrame {
                gamma,
                ..Default::default()
            },
            WaterFrame {
                fog_density: fog,
                ..Default::default()
            },
        )))
    }

    /// A selector showing a region day (gamma 0.7, default water).
    fn region_selector() -> EnvSelector {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        sel.frame(&input(0.0));
        sel
    }

    #[test]
    fn local_sky_and_water_compose_over_the_shared_environment() {
        let mut sel = region_selector();
        sel.request_local(SKY, SettingsKind::Sky);
        assert_eq!(sel.wanted_settings(), vec![SKY]);
        assert!(sel.local_loading());
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        assert!(sel.wanted_settings().is_empty());
        // instant by default (FSEnvironmentManualTransitionTime 0)
        let (sky, water) = sel.frame(&input(1.0));
        assert!((sky.gamma - 1.9).abs() < 1e-6);
        assert!(
            (water.fog_density - WaterFrame::default().fog_density).abs() < 1e-6,
            "water inherited"
        );
        assert!(matches!(sel.shown_source(), Some(Source::Local(_))));
        assert_eq!(
            sel.local_view(),
            LocalView {
                sky: ListShown::Item(SKY),
                water: ListShown::Shared,
                day: ListShown::DayBased,
            }
        );
        // then a water on top: the sky stays
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, Some(water_asset(9.0)));
        let (sky, water) = sel.frame(&input(2.0));
        assert!((sky.gamma - 1.9).abs() < 1e-6);
        assert!((water.fog_density - 9.0).abs() < 1e-6);
        // the region changes underneath: the local environment stays
        sel.on_answer(REGION, -1, answer(-1, Some(0.3)), ctx(None));
        let other = FrameInput {
            main_region: Some(REGION + 1),
            ..input(3.0)
        };
        assert!((sel.frame(&other).0.gamma - 1.9).abs() < 1e-6, "kept across regions");
        // shared environment: back to the region over TRANSITION_DEFAULT
        sel.clear_local();
        assert!(!sel.has_local());
        assert_eq!(sel.local_view(), LocalView::SHARED);
        assert!((gamma(&mut sel, 10.0) - 1.9).abs() < 1e-6);
        assert!((gamma(&mut sel, 12.5) - 1.1).abs() < 1e-5, "halfway through 5 s");
        assert!((gamma(&mut sel, 15.0) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn local_day_replaces_fixed_halves_and_a_sky_overrides_it() {
        let mut sel = region_selector();
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.request_local(DAY, SettingsKind::Day);
        sel.on_settings(DAY, Some(day_asset(1.2, 4.0)));
        let (sky, water) = sel.frame(&input(1.0));
        assert!((sky.gamma - 1.2).abs() < 1e-6, "the day clears the fixed sky");
        assert!((water.fog_density - 4.0).abs() < 1e-6);
        assert_eq!(
            sel.local_view(),
            LocalView {
                sky: ListShown::DayBased,
                water: ListShown::DayBased,
                day: ListShown::Item(DAY),
            }
        );
        // a fixed sky over the day: the water keeps animating from the day
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(2.2)));
        let (sky, water) = sel.frame(&input(2.0));
        assert!((sky.gamma - 2.2).abs() < 1e-6);
        assert!((water.fog_density - 4.0).abs() < 1e-6);
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
        assert_eq!(sel.local_view().water, ListShown::DayBased);
    }

    #[test]
    fn picks_apply_in_order_and_failures_change_nothing() {
        let mut sel = region_selector();
        // a day picked before a sky: the sky applies over the day even if it
        // loads first
        sel.request_local(DAY, SettingsKind::Day);
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(2.0)));
        assert!(!sel.has_local(), "waits for the day");
        sel.on_settings(DAY, Some(day_asset(1.0, 3.0)));
        assert!((sel.frame(&input(1.0)).0.gamma - 2.0).abs() < 1e-6);
        // a newer pick from the same list replaces one still loading
        let other = Uuid::from_u128(0x99);
        sel.request_local(other, SettingsKind::Water);
        sel.request_local(WATER, SettingsKind::Water);
        assert_eq!(sel.wanted_settings(), vec![WATER]);
        // FailedToFindSettings: nothing changes
        sel.on_settings(WATER, None);
        assert_eq!(sel.take_failed(), vec![WATER]);
        assert!(!sel.local_loading());
        assert!((sel.frame(&input(2.0)).1.fog_density - 3.0).abs() < 1e-6);
    }

    #[test]
    fn manual_transition_time_fades_local_changes() {
        let mut sel = region_selector();
        sel.set_manual_transition(2.0);
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.7)));
        assert!((gamma(&mut sel, 1.0) - 0.7).abs() < 1e-6);
        assert!((gamma(&mut sel, 2.0) - 1.2).abs() < 1e-5, "halfway through 2 s");
        assert!((gamma(&mut sel, 3.0) - 1.7).abs() < 1e-6);
    }

    #[test]
    fn presets_and_selector_share_the_local_sky() {
        let mut sel = region_selector();
        sel.set_time_of_day(2);
        library_sky_arrives(&mut sel, 2);
        sel.frame(&input(1.0));
        assert_eq!(sel.local_view().sky, ListShown::Preset(2));
        assert_eq!(sel.take_preset_change(), None);
        // a water keeps the preset sky
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, Some(water_asset(5.0)));
        assert_eq!(sel.take_preset_change(), None);
        assert_eq!(sel.local_view().sky, ListShown::Preset(2));
        // a sky item replaces it: the panels' time of day goes back to 0
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.4)));
        assert_eq!(sel.take_preset_change(), Some(0));
        sel.set_time_of_day(0);
        assert!(sel.has_local(), "dropping the preset is not « shared »");
        assert!((sel.frame(&input(2.0)).1.fog_density - 5.0).abs() < 1e-6);
        // "Use shared environments"
        sel.set_time_of_day(3);
        sel.set_time_of_day(0);
        assert!(!sel.has_local());
    }

    #[test]
    fn each_preset_has_the_legacy_viewers_library_sky() {
        use super::super::env::{TIME_OF_DAY_ORDER, TIME_OF_DAY_PRESETS, time_of_day_sky};
        let ids: Vec<Uuid> = (1..=TIME_OF_DAY_PRESETS).filter_map(time_of_day_sky).collect();
        assert_eq!(ids.len(), 5);
        assert!(ids.iter().enumerate().all(|(i, a)| !ids[i + 1..].contains(a)), "one sky each");
        assert_eq!(time_of_day_sky(0), None);
        assert_eq!(time_of_day_sky(6), None);
        // LLEnvironment::KNOWN_SKY_MIDDAY and KNOWN_SKY_LEGACY_MIDDAY
        assert_eq!(
            time_of_day_sky(2).map(|u| u.to_string()).as_deref(),
            Some("c46226b4-0e43-5a56-9708-d27ca1df3292")
        );
        assert_eq!(
            time_of_day_sky(5).map(|u| u.to_string()).as_deref(),
            Some("6c83e853-e7f8-cad7-8ee6-5f31c453721c")
        );
        let mut order = TIME_OF_DAY_ORDER;
        order.sort_unstable();
        assert_eq!(order, [1, 2, 3, 4, 5], "the menu shows every preset once");
    }

    #[test]
    fn a_preset_shows_its_library_sky_once_loaded() {
        let mut sel = region_selector();
        sel.set_time_of_day(2);
        // the sky shown stays while the asset loads, the preset is already
        // the one picked
        assert!(sel.local_loading());
        assert!((gamma(&mut sel, 1.0) - 0.7).abs() < 1e-6);
        assert_eq!(sel.take_preset_change(), None);
        // another preset picked meanwhile replaces it
        sel.set_time_of_day(5);
        let legacy = super::super::env::time_of_day_sky(5).expect("legacy midday");
        assert_eq!(sel.wanted_settings(), vec![legacy]);
        sel.on_settings(legacy, Some(sky_asset(1.6)));
        assert!((gamma(&mut sel, 2.0) - 1.6).abs() < 1e-6);
        assert_eq!(sel.local_view().sky, ListShown::Preset(5));
        assert_eq!(sel.take_preset_change(), None);
    }

    #[test]
    fn a_preset_whose_sky_cannot_be_loaded_shows_the_built_in_sky() {
        let mut sel = region_selector();
        sel.set_time_of_day(4);
        let id = super::super::env::time_of_day_sky(4).expect("midnight");
        sel.on_settings(id, None);
        assert!(sel.take_failed().is_empty(), "no failure to report: the preset still shows");
        let (sky, _) = sel.frame(&input(1.0));
        assert!(sky.sun_direction().z < 0.0, "midnight sun");
        assert_eq!(sel.local_view().sky, ListShown::Preset(4));
        assert_eq!(sel.take_preset_change(), None);
    }

    #[test]
    fn a_sky_item_picked_while_a_preset_loads_replaces_it() {
        let mut sel = region_selector();
        sel.set_time_of_day(1);
        sel.request_local(SKY, SettingsKind::Sky);
        assert_eq!(sel.wanted_settings(), vec![SKY]);
        assert_eq!(sel.take_preset_change(), Some(0), "the panels no longer show the preset");
        sel.set_time_of_day(0);
        assert!(sel.local_loading(), "dropping the preset keeps the item loading");
        sel.on_settings(SKY, Some(sky_asset(1.3)));
        assert!((gamma(&mut sel, 1.0) - 1.3).abs() < 1e-6);
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
    }

    #[test]
    fn personal_lighting_freezes_then_edits_the_sky() {
        let mut sel = region_selector();
        sel.capture_personal();
        assert!(sel.has_local());
        // at once, from the region's sky
        assert!((gamma(&mut sel, 1.0) - 0.7).abs() < 1e-6);
        assert_eq!(sel.local_view().sky, ListShown::Personal);
        assert!(sel.edit_personal(|s| {
            s.gamma = 2.5;
            true
        }));
        assert!((gamma(&mut sel, 1.1) - 2.5).abs() < 1e-6, "edits show at once");
        assert!(!sel.edit_personal(|_| false));
        // a local day is frozen: the personal sky replaces its animation
        sel.request_local(DAY, SettingsKind::Day);
        sel.on_settings(DAY, Some(day_asset(1.3, 6.0)));
        sel.frame(&input(2.0));
        sel.capture_personal();
        let (sky, water) = sel.frame(&input(3.0));
        assert!((sky.gamma - 1.3).abs() < 1e-6);
        assert!((water.fog_density - 6.0).abs() < 1e-6);
        assert_eq!(sel.personal_sky().map(|s| s.gamma), Some(1.3));
    }

    /// A sky on arrival, then the parcel settled.
    fn arrived(gamma: f32) -> EnvSelector {
        let mut sel = region_selector();
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(gamma)));
        sel.frame(&input(1.0));
        sel.take_local_dirty();
        sel.settle_parcel();
        sel
    }

    #[test]
    fn a_parcels_environment_gives_way_to_what_came_before_on_leaving() {
        let mut sel = arrived(1.1);
        // picked and saved here: leaving brings back the sky of the arrival
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, Some(water_asset(8.0)));
        let (saved, preset) = sel.capture_parcel().expect("something to save");
        assert_eq!(preset, 0);
        assert_eq!(saved.as_ref().expect("saved")["water_id"].as_uuid(), WATER);
        assert!(sel.take_local_dirty(), "the session's file goes back to the arrival's");
        let session = sel.saved_session().expect("the arrival's sky");
        assert_eq!(session["sky_id"].as_uuid(), SKY);
        assert!(!session.has("water_id"));
        sel.settle_parcel();
        let (sky, _) = sel.frame(&input(50.0));
        assert!((sky.gamma - 1.1).abs() < 1e-6);
        assert!(sel.local_view().water != ListShown::Item(WATER));
        // back on the parcel: the saved environment returns
        sel.hold_parcel(saved.as_ref(), 0);
        assert_eq!(sel.wanted_settings(), vec![SKY, WATER]);
        assert!(!sel.take_local_dirty(), "not a change for the session's file");
    }

    #[test]
    fn a_pick_inside_a_saved_parcel_lasts_until_leaving() {
        let mut sel = arrived(1.1);
        sel.hold_parcel(Some(&llsd_map! {"water_id" => WATER}), 0);
        sel.on_settings(WATER, Some(water_asset(8.0)));
        sel.request_local(DAY, SettingsKind::Day);
        sel.on_settings(DAY, Some(day_asset(1.0, 2.0)));
        assert_eq!(sel.local_view().day, ListShown::Item(DAY));
        assert_eq!(sel.saved_session().expect("kept")["sky_id"].as_uuid(), SKY);
        sel.settle_parcel();
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
    }

    #[test]
    fn from_one_saved_parcel_to_the_next_the_first_arrival_stands() {
        let mut sel = arrived(1.1);
        sel.hold_parcel(Some(&llsd_map! {"water_id" => WATER}), 0);
        sel.hold_parcel(Some(&llsd_map! {"day_id" => DAY}), 0);
        assert_eq!(sel.wanted_settings(), vec![DAY], "the first parcel's load is dropped");
        sel.settle_parcel();
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
    }

    #[test]
    fn a_day_restored_with_a_preset_leaves_the_preset_standing() {
        let mut sel = region_selector();
        sel.hold_parcel(Some(&llsd_map! {"day_id" => DAY}), 4);
        let sky = crate::world::env::time_of_day_sky(4).expect("a library sky");
        // the day is first in the queue, and the sky comes in a later frame
        sel.on_settings(DAY, Some(day_asset(1.1, 8.0)));
        assert_eq!(sel.parcel_form().1, 4);
        // the panels follow, and their value comes back next frame
        let shown = sel.take_preset_change().expect("the panels hear of it");
        sel.set_time_of_day(shown);
        assert!(sel.has_local(), "the day stays");
        sel.on_settings(sky, Some(sky_asset(1.1)));
        assert_eq!(sel.parcel_form().1, 4);
        assert_eq!(sel.local_view().sky, ListShown::Preset(4));
    }

    #[test]
    fn a_preset_goes_with_the_parcel_and_comes_back() {
        let mut sel = region_selector();
        sel.set_time_of_day(2);
        sel.settle_parcel();
        sel.hold_parcel(None, 4);
        assert_eq!(sel.take_preset_change(), Some(4), "the panels follow");
        assert_eq!(sel.session_time_of_day(4), 2);
        sel.settle_parcel();
        assert_eq!(sel.take_preset_change(), Some(2));
        assert_eq!(sel.session_time_of_day(2), 2);
    }

    #[test]
    fn the_panels_hear_of_a_parcels_preset_whose_sky_is_already_in() {
        let mut sel = region_selector();
        sel.set_time_of_day(2);
        sel.settle_parcel();
        sel.hold_parcel(None, 4);
        let asset = crate::world::env::time_of_day_sky(4).expect("a library sky");
        sel.on_settings(asset, Some(sky_asset(1.1)));
        assert_eq!(sel.take_preset_change(), Some(4));
        // and the panels' value then holds
        sel.set_time_of_day(4);
        assert!(sel.wanted_settings().is_empty());
    }

    #[test]
    fn an_environment_still_loading_is_set_aside_with_its_load() {
        let mut sel = region_selector();
        sel.restore_local(&llsd_map! {"sky_id" => SKY});
        sel.settle_parcel();
        sel.hold_parcel(Some(&llsd_map! {"water_id" => WATER}), 0);
        sel.local_dirty = true;
        assert!(!sel.take_local_dirty(), "the session's file stands");
        sel.settle_parcel();
        assert_eq!(sel.wanted_settings(), vec![SKY]);
        sel.on_settings(SKY, Some(sky_asset(1.1)));
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
    }

    #[test]
    fn a_pick_made_on_the_way_comes_back_after_a_saved_parcel() {
        let mut sel = arrived(1.1);
        sel.request_local(DAY, SettingsKind::Day);
        sel.on_settings(DAY, Some(day_asset(1.0, 2.0)));
        sel.hold_parcel(Some(&llsd_map! {"water_id" => WATER}), 0);
        sel.settle_parcel();
        assert_eq!(sel.local_view().day, ListShown::Item(DAY));
    }

    #[test]
    fn a_failed_pick_is_remembered_past_its_notification() {
        let mut sel = arrived(1.1);
        sel.arm_parcel_save();
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, None);
        assert_eq!(sel.take_failed(), vec![WATER]);
        assert!(sel.capture_parcel().is_none());
        sel.arm_parcel_save();
        assert!(sel.capture_parcel().is_some(), "the next save starts afresh");
    }

    #[test]
    fn nothing_to_keep_saves_nothing() {
        let mut sel = region_selector();
        sel.settle_parcel();
        assert!(sel.capture_parcel().is_none());
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, None);
        assert!(sel.capture_parcel().is_none(), "a failed pick is not saved");
    }

    /// A write refused once is made later without another change, a relog
    /// meanwhile reads it, and a removal forgets it.
    #[test]
    fn a_refused_write_of_the_local_environment_stays_owed() {
        let dir = std::env::temp_dir().join(format!("aurora-local-env-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("account").join(LOCAL_ENV_FILE);
        let data = aurora_llsd::llsd_map! { "day_id" => DAY };
        let bytes = aurora_llsd::to_binary(&data);
        let write = |data| {
            write_session(&path, data);
            assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        };
        // a file stands where the account's folder goes
        std::fs::write(dir.join("account"), b"").unwrap();
        write(Some(&data));
        assert!(std::fs::read(&path).is_err());
        assert_eq!(read_session(&path).as_ref(), Some(&bytes));
        std::fs::remove_file(dir.join("account")).unwrap();
        OWED.retry_now();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(OWED.owed(&path).is_none());
        write(None);
        assert!(!path.exists() && read_session(&path).is_none());
        // gone while its write is still owed: no later try makes it
        std::fs::remove_dir(dir.join("account")).unwrap();
        std::fs::write(dir.join("account"), b"").unwrap();
        write(Some(&data));
        assert!(OWED.owed(&path).is_some());
        write(None);
        std::fs::remove_file(dir.join("account")).unwrap();
        OWED.retry_now();
        assert!(!path.exists() && read_session(&path).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A login that comes before the last save has run reads what was asked,
    /// a removal too, not the file as it still is, and waits for nothing.
    #[test]
    fn a_local_environment_not_written_yet_is_read_as_asked() {
        let dir = std::env::temp_dir().join(format!("aurora-local-env-asked-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LOCAL_ENV_FILE);
        std::fs::write(&path, b"older").unwrap();
        // the file's save thread is held
        let (release, held) = std::sync::mpsc::channel::<()>();
        crate::saves::in_turn(path.clone(), move || {
            let _ = held.recv();
        });
        let data = aurora_llsd::llsd_map! { "day_id" => DAY };
        write_session(&path, Some(&data));
        assert_eq!(read_session(&path), Some(aurora_llsd::to_binary(&data)));
        write_session(&path, None);
        assert!(read_session(&path).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), b"older", "nothing written yet");
        release.send(()).unwrap();
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        assert!(!path.exists() && read_session(&path).is_none());
        assert!(!ASKED.lock().iter().any(|a| a.path == path), "nothing is kept of it");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The option alone changes what is kept: off, the file goes; on again,
    /// the environment of now is written.
    #[test]
    fn turning_the_option_off_or_on_is_to_save() {
        let mut sel = region_selector();
        assert!(!sel.take_to_save(true));
        assert!(sel.take_to_save(false) && !sel.take_to_save(false));
        assert!(sel.take_to_save(true) && !sel.take_to_save(true));
        // off since before the login: a file left from earlier goes
        assert!(region_selector().take_to_save(false));
        // a parcel's own is on over one that still loads: its file stands,
        // but not once the option is off
        let mut sel = region_selector();
        sel.request_local(DAY, SettingsKind::Day);
        sel.hold_parcel(None, 0);
        assert!(!sel.take_to_save(true));
        assert!(sel.take_to_save(false) && !sel.take_to_save(false));
    }

    #[test]
    fn local_environment_is_saved_and_restored_like_firestorm() {
        let mut sel = region_selector();
        assert!(sel.saved_local().is_none());
        sel.request_local(DAY, SettingsKind::Day);
        sel.on_settings(DAY, Some(day_asset(1.0, 2.0)));
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, Some(water_asset(8.0)));
        sel.frame(&input(1.0));
        sel.edit_personal(|_| true); // no fixed sky over the day: nothing
        assert!(sel.take_local_dirty());
        let saved = sel.saved_local().expect("something to keep");
        assert_eq!(saved["day_id"].as_uuid(), DAY);
        assert_eq!(saved["water_id"].as_uuid(), WATER);
        assert!(!saved.has("sky_id") && !saved.has("sky_llsd"));
        // next session: the day loads after the water, still applied first
        let mut next = region_selector();
        next.restore_local(&saved);
        assert!(!next.take_local_dirty());
        let mut wanted = next.wanted_settings();
        wanted.sort();
        assert_eq!(wanted, vec![WATER, DAY]);
        next.on_settings(WATER, Some(water_asset(8.0)));
        next.on_settings(DAY, Some(day_asset(1.0, 2.0)));
        let (sky, water) = next.frame(&input(2.0));
        assert!((sky.gamma - 1.0).abs() < 1e-6);
        assert!((water.fog_density - 8.0).abs() < 1e-6);
        assert_eq!(next.local_view(), sel.local_view());
        // a personal sky is kept as settings
        let mut sel = region_selector();
        sel.capture_personal();
        sel.edit_personal(|s| {
            s.gamma = 3.0;
            true
        });
        let saved = sel.saved_local().expect("personal sky");
        let mut next = region_selector();
        next.restore_local(&saved);
        assert!(next.wanted_settings().is_empty());
        assert!((next.frame(&input(1.0)).0.gamma - 3.0).abs() < 1e-6);
        assert_eq!(next.local_view().sky, ListShown::Personal);
        // shared: nothing to keep
        next.clear_local();
        assert!(next.saved_local().is_none());
    }

    /// A day the editor applied "only to myself" has no asset: it is kept
    /// whole, all its tracks, for a parcel, a camera preset or the next login.
    #[test]
    fn a_local_day_without_an_asset_is_kept_whole() {
        let sky = |gamma| SkyFrame {
            gamma,
            ..SkyFrame::default()
        };
        let water = |fog_density| WaterFrame {
            fog_density,
            ..WaterFrame::default()
        };
        let mut day = DayCycle::fixed(sky(1.5), water(4.0));
        day.sky_tracks[0].push((0.5, sky(2.5)));
        day.sky_tracks[2].push((0.25, sky(3.5)));
        day.water.push((0.75, water(9.0)));
        let mut sel = region_selector();
        sel.apply_local_day(day.clone());
        let saved = sel.saved_local().expect("something to keep");
        assert!(!saved.has("day_id"));
        // through the file it is written in
        let saved = aurora_llsd::from_notation(aurora_llsd::to_notation(&saved).as_bytes()).expect("notation");
        let mut next = region_selector();
        next.restore_local(&saved);
        assert!(next.wanted_settings().is_empty() && !next.take_local_dirty());
        let kept = next.local.as_ref().and_then(|l| l.day.as_ref()).expect("the day is back");
        assert!(kept.0.is_nil());
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        for (was, is) in day.sky_tracks.iter().zip(&kept.1.sky_tracks) {
            assert_eq!(was.len(), is.len());
            assert!(was.iter().zip(is).all(|(a, b)| near(a.0, b.0) && near(a.1.gamma, b.1.gamma)));
        }
        assert_eq!(day.water.len(), kept.1.water.len());
        assert!(
            day.water
                .iter()
                .zip(&kept.1.water)
                .all(|(a, b)| near(a.0, b.0) && near(a.1.fog_density, b.1.fog_density))
        );
        // an unusable day restores nothing
        let mut next = region_selector();
        next.restore_local(&llsd_map! {"day_llsd" => llsd_map! {"type" => "daycycle"}});
        assert!(next.saved_local().is_none());
    }

    #[test]
    fn a_camera_preset_light_replaces_the_local_environment_and_is_kept() {
        let mut sel = region_selector();
        sel.capture_personal();
        sel.edit_personal(|s| {
            s.gamma = 2.5;
            true
        });
        let preset = sel.saved_local().expect("personal sky");
        // later, a water was chosen: the preset's light comes back whole
        let mut now = region_selector();
        now.request_local(WATER, SettingsKind::Water);
        now.on_settings(WATER, Some(water_asset(8.0)));
        now.take_local_dirty();
        now.apply_saved(&preset);
        assert!(now.take_local_dirty(), "a choice: kept for the next session");
        assert!((now.frame(&input(1.0)).0.gamma - 2.5).abs() < 1e-6);
        assert_eq!(now.local_view().sky, ListShown::Personal);
        assert_ne!(now.local_view().water, ListShown::Item(WATER));
    }

    fn photo(sky: Option<Uuid>, water: Option<Uuid>) -> PhotoChoice {
        PhotoChoice {
            sky,
            water,
            ..PhotoChoice::default()
        }
    }

    #[test]
    fn the_photos_light_lies_over_the_users_and_leaves_it_alone() {
        let mut sel = region_selector();
        sel.request_local(WATER, SettingsKind::Water);
        sel.on_settings(WATER, Some(water_asset(9.0)));
        sel.frame(&input(1.0));
        sel.take_local_dirty();
        let saved = sel.saved_local();
        // the photo's sky and sun: the sky shows once loaded
        let sun = crate::ui::environment::rotation_from(45.0, 10.0);
        sel.set_photo(PhotoChoice {
            sun: Some(sun),
            ..photo(Some(SKY), None)
        });
        assert_eq!(sel.wanted_settings(), vec![SKY]);
        assert!(sel.photo_loading());
        let (sky, _) = sel.frame(&input(2.0));
        assert!((sky.gamma - 0.7).abs() < 1e-6, "the region's sky until the asset arrives");
        assert!(sky.sun_rotation.abs_diff_eq(sun, 1e-6), "the sun turns at once");
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        let (sky, water) = sel.frame(&input(3.0));
        assert!((sky.gamma - 1.9).abs() < 1e-6);
        assert!((water.fog_density - 9.0).abs() < 1e-6, "the user's water beneath");
        assert!(matches!(sel.shown_source(), Some(Source::Photo(_))));
        // the user's environment is neither changed nor to save
        assert!(!sel.take_local_dirty());
        assert_eq!(sel.saved_local(), saved);
        assert_eq!(sel.local_view().sky, ListShown::Shared);
        // the window closes: the user's own again
        sel.set_photo(PhotoChoice::default());
        let (sky, water) = sel.frame(&input(4.0));
        assert!((sky.gamma - 0.7).abs() < 1e-6);
        assert!((water.fog_density - 9.0).abs() < 1e-6);
        assert!(!sel.take_local_dirty());
    }

    #[test]
    fn closing_the_photo_window_fades_back_to_the_users_light() {
        let mut sel = region_selector();
        let own = sel.frame(&input(1.0)).0.sun_rotation;
        // the sun alone: no change of source, yet a fade
        let sun = crate::ui::environment::rotation_from(45.0, 10.0);
        sel.set_photo(PhotoChoice {
            sun: Some(sun),
            ..PhotoChoice::default()
        });
        assert!(sel.frame(&input(2.0)).0.sun_rotation.abs_diff_eq(sun, 1e-6));
        let unturned = sel.unturned_sun().expect("a frame shown");
        assert!(
            unturned.abs_diff_eq(own, 1e-6),
            "the sliders restore the sky's sun, not the photo's"
        );
        sel.close_photo();
        sel.set_photo(PhotoChoice::default());
        let start = 3.0;
        assert!(
            sel.frame(&input(start)).0.sun_rotation.abs_diff_eq(sun, 1e-6),
            "from the photo's sun"
        );
        let mid = sel.frame(&input(start + f64::from(TRANSITION_DEFAULT) / 2.0)).0.sun_rotation;
        assert!(!mid.abs_diff_eq(sun, 1e-3) && !mid.abs_diff_eq(own, 1e-3), "halfway");
        let end = sel.frame(&input(start + f64::from(TRANSITION_DEFAULT) + 0.1)).0.sun_rotation;
        assert!(end.abs_diff_eq(own, 1e-6));
        // over a local sky: its fade too, not a manual change's (instant)
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.frame(&input(20.0));
        sel.set_photo(photo(None, Some(WATER)));
        sel.on_settings(WATER, Some(water_asset(9.0)));
        assert!((sel.frame(&input(21.0)).1.fog_density - 9.0).abs() < 1e-6);
        sel.close_photo();
        assert!((sel.frame(&input(22.0)).1.fog_density - 9.0).abs() < 1e-6, "no instant change");
        let water = sel.frame(&input(22.0 + f64::from(TRANSITION_DEFAULT) / 2.0)).1;
        assert!(water.fog_density < 9.0 && water.fog_density > WaterFrame::default().fog_density);
        // nothing of the photo's left: closing again starts no fade
        sel.frame(&input(40.0));
        sel.close_photo();
        sel.frame(&input(41.0));
        assert!(sel.fade.is_none());
    }

    #[test]
    fn keeping_the_photos_light_makes_it_the_users() {
        let mut sel = region_selector();
        let sun = crate::ui::environment::rotation_from(200.0, 25.0);
        sel.set_photo(PhotoChoice {
            sun: Some(sun),
            ..photo(Some(SKY), Some(WATER))
        });
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.on_settings(WATER, Some(water_asset(9.0)));
        let shown = sel.frame(&input(1.0));
        // a camera preset saved now keeps that light
        let (data, preset) = sel.saved_photo().expect("a photo light");
        assert_eq!(preset, 0);
        let data = data.expect("a local environment");
        assert!(data.has("sky_llsd"), "the turned sun makes the sky a personal one");
        assert_eq!(data["water_id"].as_uuid(), WATER);
        assert!(sel.keep_photo());
        assert!(sel.take_photo_changed());
        assert!(sel.photo_choice().is_empty());
        assert!(sel.take_local_dirty(), "kept for the next session");
        assert_eq!(sel.local_view().sky, ListShown::Personal);
        assert_eq!(sel.local_view().water, ListShown::Item(WATER));
        let kept = sel.frame(&input(2.0));
        assert!((kept.0.gamma - shown.0.gamma).abs() < 1e-6, "the same light, without a crossfade");
        assert!(kept.0.sun_rotation.abs_diff_eq(sun, 1e-6));
        assert!((kept.1.fog_density - 9.0).abs() < 1e-6);
        // nothing more to keep
        assert!(!sel.keep_photo());
    }

    #[test]
    fn a_kept_time_of_day_is_the_panels_one() {
        let mut sel = region_selector();
        sel.set_photo(PhotoChoice {
            time: Some(3),
            ..PhotoChoice::default()
        });
        let asset = super::super::env::time_of_day_sky(3).expect("a preset");
        sel.on_settings(asset, Some(sky_asset(1.4)));
        sel.frame(&input(1.0));
        assert_eq!(sel.saved_photo().map(|s| s.1), Some(3));
        assert!(sel.keep_photo());
        let mut time = 0;
        let mut world_sel = std::mem::take(&mut sel);
        if let Some(p) = world_sel.take_preset_change() {
            time = p;
        }
        world_sel.set_time_of_day(time);
        assert_eq!(time, 3, "the panels follow the kept preset");
        assert!((world_sel.frame(&input(2.0)).0.gamma - 1.4).abs() < 1e-6);
    }

    #[test]
    fn a_pick_made_elsewhere_takes_over_the_photos_and_a_preset_replaces_it() {
        let mut sel = region_selector();
        sel.set_photo(PhotoChoice {
            time: Some(1),
            water: Some(WATER),
            ..PhotoChoice::default()
        });
        // the environment window's sky: the photo's time goes, its water stays
        sel.request_local(SKY, SettingsKind::Sky);
        assert!(sel.take_photo_changed());
        assert_eq!(sel.photo_choice(), photo(None, Some(WATER)));
        assert!(!sel.take_photo_changed());
        // a camera preset's light replaces all of it
        sel.drop_photo();
        assert!(sel.take_photo_changed());
        assert!(sel.photo_choice().is_empty());
        // RLVa holds the environment: no photo light either
        sel.rlva_locked = true;
        sel.set_photo(photo(Some(SKY), None));
        assert!(sel.photo_choice().is_empty());
        assert!(sel.take_photo_changed());
    }

    #[test]
    fn personal_lighting_starts_from_the_photos_light() {
        let mut sel = region_selector();
        sel.set_photo(photo(Some(SKY), None));
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.frame(&input(1.0));
        sel.capture_personal();
        assert!(sel.photo_choice().is_empty());
        assert!((sel.personal_sky().expect("a personal sky").gamma - 1.9).abs() < 1e-6);
    }

    #[test]
    fn the_photos_sun_over_a_day_freezes_its_sky_when_kept() {
        let mut sel = region_selector();
        let sun = crate::ui::environment::rotation_from(10.0, 40.0);
        sel.set_photo(PhotoChoice {
            day: Some(DAY),
            sun: Some(sun),
            ..PhotoChoice::default()
        });
        sel.on_settings(DAY, Some(day_asset(1.2, 4.0)));
        sel.frame(&input(1.0));
        assert!(sel.keep_photo());
        assert_eq!(sel.local_view().day, ListShown::Item(DAY));
        assert_eq!(sel.local_view().sky, ListShown::Personal);
        let (sky, water) = sel.frame(&input(2.0));
        assert!((sky.gamma - 1.2).abs() < 1e-6);
        assert!(sky.sun_rotation.abs_diff_eq(sun, 1e-6));
        assert!((water.fog_density - 4.0).abs() < 1e-6, "the day's water");
    }

    /// A region day whose own flags are `day` and whose sky frame's `sky`.
    fn flagged_answer(day: u32, sky: u32) -> EnvAnswer {
        let mut frames = aurora_llsd::Map::new();
        frames.insert("s".into(), llsd_map! { "type" => "sky", "gamma" => 0.7, "flags" => sky as i32 });
        frames.insert("w".into(), llsd_map! { "type" => "water" });
        let env = llsd_map! {
            "parcel_id" => -1,
            "day_length" => 14400,
            "day_offset" => 0,
            "day_cycle" => llsd_map! {
                "flags" => day as i32,
                "frames" => Llsd::Map(frames),
                "tracks" => Llsd::Array(vec![
                    Llsd::Array(vec![llsd_map!{"key_keyframe" => 0.0, "key_name" => "w"}]),
                    Llsd::Array(vec![llsd_map!{"key_keyframe" => 0.0, "key_name" => "s"}]),
                ]),
            },
        };
        EnvAnswer::from_llsd(&env)
    }

    #[test]
    fn the_shown_rights_are_those_of_the_source_settings() {
        use crate::world::env_edit::{FLAG_NOCOPY, FLAG_NOTRANS};
        // before any answer: the built-in sky
        let mut sel = EnvSelector::default();
        sel.frame(&input(0.0));
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Flags(0));
        // a region day without flags: no restriction, as the Legacy Viewer reads it
        let sel = region_selector();
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Flags(0));
        assert_eq!(sel.current_rights(SettingsKind::Water), SourceRights::Flags(0));
        // with flags: the day's with its frames'
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, flagged_answer(FLAG_NOTRANS, FLAG_NOCOPY), ctx(None));
        sel.frame(&input(0.0));
        let both = SourceRights::Flags(FLAG_NOTRANS | FLAG_NOCOPY);
        assert_eq!(sel.current_rights(SettingsKind::Sky), both);
        // a sky item on top: the item's; the water inherited keeps the day's
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.frame(&input(1.0));
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Asset(SKY));
        assert_eq!(sel.current_rights(SettingsKind::Water), both);
        // an experience's environment: not known
        sel.clear_local();
        sel.push_experience(
            Uuid::from_u128(9),
            &llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => llsd_map! {
                    "transition_time" => 0.0,
                    "settings" => llsd_map! { "sky" => llsd_map! { "gamma" => 3.0 } },
                },
            },
        );
        sel.frame(&input(2.0));
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Unknown);
    }

    #[test]
    fn a_sky_taken_from_what_is_shown_keeps_its_rights() {
        use crate::world::env_edit::FLAG_NOCOPY;
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, flagged_answer(0, FLAG_NOCOPY), ctx(None));
        sel.frame(&input(0.0));
        // "Personal lighting" freezes the region's sky, then edits it
        sel.capture_personal();
        assert!(sel.edit_personal(|s| {
            s.gamma = 2.5;
            true
        }));
        sel.frame(&input(1.0));
        let kept = SourceRights::Flags(FLAG_NOCOPY);
        assert_eq!(sel.current_rights(SettingsKind::Sky), kept);
        // and across sessions
        let saved = sel.saved_local().expect("personal sky");
        let mut next = region_selector();
        next.restore_local(&saved);
        next.frame(&input(1.0));
        assert_eq!(next.current_rights(SettingsKind::Sky), kept);
        // a file saved without the rights: free, so a user keeps saving their own sky
        let mut old = saved.clone();
        if let Llsd::Map(m) = &mut old {
            m.remove("sky_rights");
        }
        let mut next = region_selector();
        next.restore_local(&old);
        next.frame(&input(1.0));
        assert_eq!(next.current_rights(SettingsKind::Sky), SourceRights::Flags(0));
        // each kind of rights reads back as written
        for r in [SourceRights::Flags(FLAG_NOCOPY), SourceRights::Asset(SKY), SourceRights::Unknown] {
            assert_eq!(SourceRights::from_llsd(&r.to_llsd()), r);
        }
        // an editor's settings applied to oneself keep the editor's rights
        sel.set_edit_sky(SkyFrame::default());
        sel.frame(&input(2.0));
        assert_eq!(
            sel.current_rights(SettingsKind::Sky),
            SourceRights::Unknown,
            "the editor knows them"
        );
        sel.apply_local_sky(SkyFrame::default(), SourceRights::Flags(0));
        sel.clear_edit();
        sel.frame(&input(3.0));
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Flags(0));
        // a local day from an editor has no item: not known
        sel.apply_local_day(DayCycle::fixed(SkyFrame::default(), WaterFrame::default()));
        sel.frame(&input(4.0));
        assert_eq!(sel.current_rights(SettingsKind::Water), SourceRights::Unknown);
    }

    /// A sky kept for a parcel (`world/parcel_env.rs`) and put back from the
    /// account's file, in LLSD notation as it is written there.
    fn kept_for_a_parcel_and_back(sel: &mut EnvSelector) -> EnvSelector {
        let (saved, _) = sel.capture_parcel().expect("something to save");
        let text = aurora_llsd::to_notation(&saved.expect("a sky"));
        let read = aurora_llsd::from_notation(text.as_bytes()).expect("notation");
        let mut next = region_selector();
        next.hold_parcel(Some(&read), 0);
        next
    }

    #[test]
    fn a_no_copy_or_no_modify_sky_kept_for_a_parcel_comes_back_with_its_rights() {
        use crate::world::env_edit::{FLAG_NOCOPY, FLAG_NOMOD};
        for flags in [FLAG_NOCOPY, FLAG_NOMOD, FLAG_NOCOPY | FLAG_NOMOD] {
            let mut sel = EnvSelector::default();
            sel.on_answer(REGION, -1, flagged_answer(0, flags), ctx(None));
            sel.frame(&input(0.0));
            sel.capture_personal();
            sel.frame(&input(1.0));
            assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Flags(flags));
            let mut next = kept_for_a_parcel_and_back(&mut sel);
            next.frame(&input(1.0));
            assert_eq!(
                next.current_rights(SettingsKind::Sky),
                SourceRights::Flags(flags),
                "flags {flags:#x}"
            );
        }
    }

    #[test]
    fn an_item_kept_for_a_parcel_comes_back_as_that_item() {
        let mut sel = region_selector();
        sel.request_local(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.3)));
        sel.frame(&input(1.0));
        assert_eq!(sel.current_rights(SettingsKind::Sky), SourceRights::Asset(SKY));
        let mut next = kept_for_a_parcel_and_back(&mut sel);
        // the item's own permissions are read again from the inventory
        assert!(next.wanted_settings().contains(&SKY));
        next.on_settings(SKY, Some(sky_asset(1.3)));
        next.frame(&input(2.0));
        assert_eq!(next.current_rights(SettingsKind::Sky), SourceRights::Asset(SKY));
    }

    #[test]
    fn a_time_of_day_chosen_while_rlva_holds_the_environment_is_dropped() {
        let mut sel = region_selector();
        // a preset chosen freely follows the panels
        let mut panels = 2;
        sel.sync_time_of_day(&mut panels);
        library_sky_arrives(&mut sel, 2);
        sel.frame(&input(1.0));
        assert_eq!((panels, sel.local_view().sky), (2, ListShown::Preset(2)));
        // @setenv: another preset, then the shared environment, are refused
        // and the panels go back to what is shown
        sel.rlva_locked = true;
        for chosen in [4, 0] {
            panels = chosen;
            sel.sync_time_of_day(&mut panels);
            assert_eq!(panels, 2, "choice {chosen}");
            assert!(sel.wanted_settings().is_empty());
        }
        // the restriction lifts: nothing was kept to apply now
        sel.rlva_locked = false;
        sel.sync_time_of_day(&mut panels);
        sel.frame(&input(2.0));
        assert_eq!((panels, sel.local_view().sky), (2, ListShown::Preset(2)));
        assert!(sel.wanted_settings().is_empty());
        // and a choice made from then on applies again
        panels = 4;
        sel.sync_time_of_day(&mut panels);
        assert_eq!(
            sel.wanted_settings(),
            vec![super::super::env::time_of_day_sky(4).expect("a preset")]
        );
    }

    /// registerSetEnvFn("daytime") (rlvenvironment.cpp): the day of LOCAL,
    /// then PUSH, PARCEL and REGION, always its track 1 (the ground sky
    /// track, index 0 here); no day, no sky.
    #[test]
    fn rlva_daytime_takes_the_nearest_day_and_its_ground_sky_track() {
        let mut sel = EnvSelector::default();
        assert!(sel.rlva_daytime_sky(0.5).is_none(), "no day: nothing happens");
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        assert!((sel.rlva_daytime_sky(0.5).expect("the region day").gamma - 0.7).abs() < 1e-6);
        let sky = |gamma| SkyFrame {
            gamma,
            ..Default::default()
        };
        let mut day = DayCycle::default();
        day.sky_tracks[0] = vec![(0.0, sky(2.0))];
        day.sky_tracks[1] = vec![(0.0, sky(3.0))];
        sel.apply_local_day(day);
        assert!(
            (sel.rlva_daytime_sky(0.5).expect("the local day").gamma - 2.0).abs() < 1e-6,
            "the local day first, its ground track whatever the altitude"
        );
    }

    /// getTargetSky (rlvenvironment.cpp): forces build on ENV_LOCAL's sky,
    /// not on the frame drawn before them.
    #[test]
    fn rlva_forces_build_on_the_local_sky_before_it_is_drawn() {
        let mut sel = EnvSelector::default();
        sel.on_answer(REGION, -1, answer(-1, Some(0.7)), ctx(None));
        gamma(&mut sel, 0.0);
        sel.rlva_local_sky(SkyFrame {
            gamma: 2.0,
            ..sel.rlva_target_sky()
        });
        assert!((sel.rlva_target_sky().gamma - 2.0).abs() < 1e-6);
        assert!(sel.has_local());
        // the user's next choice replaces it
        sel.clear_local();
        assert!(!sel.has_local());
    }

    /// "Apply only to myself" from the inventory under `@setenv`: kept as the
    /// local environment (no RLVa check in LLSettingsBridge::performAction),
    /// where the environment window's pick is refused.
    #[test]
    fn rlva_lock_keeps_an_inventory_environment_for_after_the_lock() {
        let mut sel = region_selector();
        sel.rlva_locked = true;
        sel.request_local(SKY, SettingsKind::Sky);
        assert!(!sel.local_loading(), "the window's pick is refused");
        sel.request_local_item(SKY, SettingsKind::Sky);
        sel.on_settings(SKY, Some(sky_asset(1.9)));
        sel.frame(&input(1.0));
        assert!(sel.has_local());
        assert_eq!(sel.local_view().sky, ListShown::Item(SKY));
    }

    #[test]
    fn restore_local_snapshot_restores_preset_metadata_and_respects_rlva_lock() {
        let mut sel = region_selector();
        // Select time-of-day preset 1 (Sunrise) and resolve its library sky.
        sel.set_time_of_day(1);
        let asset = crate::world::env::time_of_day_sky(1).expect("preset 1 has library sky");
        sel.on_settings(asset, Some(sky_asset(1.4)));
        sel.frame(&input(1.0));
        assert_eq!(sel.local_preset, 1);

        let snap = sel.snapshot_local();
        sel.clear_local();
        assert_eq!(sel.local_preset, 0);

        // Refused under RLVa lock without altering state.
        sel.rlva_locked = true;
        assert!(!sel.restore_local_snapshot(snap.clone()));
        assert!(!sel.has_local());
        assert_eq!(sel.local_preset, 0);

        // Permitted after RLVa lock clears: restores preset metadata so sync_time_of_day
        // does not trigger a redundant asset load.
        sel.rlva_locked = false;
        assert!(sel.restore_local_snapshot(snap));
        assert_eq!(sel.local_preset, 1);
        let mut tod = 1u8;
        sel.sync_time_of_day(&mut tod);
        assert_eq!(tod, 1);
        assert!(!sel.local_loading(), "restoring preset 1 must not queue a redundant asset load");
    }

    #[test]
    fn restore_local_snapshot_preserves_pending_user_environment_choice() {
        let mut sel = region_selector();
        // User picks preset 2 (Midday), whose asset has not finished loading yet.
        sel.set_time_of_day(2);
        let asset = crate::world::env::time_of_day_sky(2).expect("preset 2 has library sky");
        assert!(sel.local_loading(), "preset 2 should be pending before asset arrives");
        assert_eq!(sel.local_preset, 2);

        let snap = sel.snapshot_local();
        // Temporary MCP override replaces the environment with shared/sunset.
        sel.clear_local();
        assert!(!sel.local_loading());
        assert_eq!(sel.local_preset, 0);

        // Rollback restores the user's pending load and preset.
        assert!(sel.restore_local_snapshot(snap));
        assert!(sel.local_loading(), "user's pending load must be preserved");
        assert_eq!(sel.local_preset, 2);

        // When the asset finally arrives, the user's preset applies cleanly.
        sel.on_settings(asset, Some(sky_asset(1.6)));
        sel.frame(&input(1.0));
        assert!(sel.has_local());
        assert!(!sel.local_loading());
    }
}
