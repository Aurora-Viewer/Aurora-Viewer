// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/fslslbridge.cpp, newview/fslslbridge.h
//     Copyright (C) 2011-2017, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Tozh Taurog (TT, the original LSL bridge)
//   newview/llviewercontrol.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings_per_account.xml,
//   newview/skins/default/xui/en/panel_preferences_firestorm.xml,
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's private attachment factory and confirmed Movelock state.
//! The library-copy/attach/script-upload sequence follows FSLSLBridge
//! (indra/newview/fslslbridge.cpp, originally LGPL 2.1).
use super::{World, inventory::FetchState};
use aurora_net::bridge::{Ack, Command, Endpoint, Motion};
use aurora_net::build::{BuildCmd, TaskItem};
use aurora_net::inventory::operations::{CopyItem, Mutation, Operation};
use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetCommand, NetEvent};
// (the tests build their own requests and uploads)
#[cfg(test)]
use aurora_net::{AttachRequest, scripts::ScriptTarget};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const FOLDER: &str = "#Aurora";
pub const SUBFOLDER: &str = "Aurora Bridge";
const OLD_SUBFOLDER: &str = "Bridge";
pub const NAME: &str = "#Aurora Bridge v1.0";
/// Center 2, where both viewers wear their bridge (FS_BRIDGE_POINT,
/// fslslbridge.h).
pub(crate) const POINT: u8 = 31;
// Stable inventory/script names let upgrades replace the existing controller
// instead of wearing two bridges with competing physics.
const VERSION: &str = "1.48";
/// The controller's and query script's owner-say tags, never shown in chat.
/// `<auroraPortal>` is a 1.42 query script's, kept hidden until it is
/// replaced: portals are this viewer's own and no longer relayed.
const PRIVATE_TAGS: [&str; 12] = [
    // The retired IK relay's tags: a bridge made before its removal runs it
    // until `RETIRED_IK_NAME` is deleted from the worn object.
    "<auroraBridgeIK>",
    "<auroraIKRelay>",
    "<auroraBridge>",
    "<auroraBridgeQuery>",
    "<auroraPose>",
    "<auroraPortal>",
    "<auroraMoveLock>",
    "<auroraAO>",
    "<auroraAOSync>",
    "<auroraAOEvent>",
    "<auroraBridgeError>",
    "<auroraBridgeStatus>",
];
/// The hello channel of bridges up to 1.40. A worn bridge older than this
/// session's scripts only listens there: see [`Bridge::discover`].
const LEGACY_DISCOVERY_CHANNEL: i32 = -184735219;
/// Silence on the bridge's own channel after which a worn bridge whose
/// version is not known yet is also asked on the old one, so that it answers
/// with its old version and gets updated well before its own 60 s detach.
const LEGACY_DISCOVERY_AFTER: Duration = Duration::from_secs(10);
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(5);
pub(crate) mod factory;
const ROCK: &str = factory::ROCK;
const SOURCE: &str = include_str!("bridge/bridge.lsl");
// Read-only services (radar heights, script and object information) run in a
// second script: Mono gives each script 64 KB, and the controller has little left.
pub const QUERY_NAME: &str = "#Aurora Bridge Query";
const QUERY_SOURCE: &str = include_str!("bridge/query.lsl");
/// The third script older bridges carried: a relay that listened on a fixed
/// region channel for hand contacts that objects published to Aurora viewers.
/// It was removed (Second Life's shared experience policy; AGENTS.md, "No
/// data of our own in shared places"), and the listing deletes it from a
/// bridge that still has it.
const RETIRED_IK_NAME: &str = "#Aurora Bridge IK";

pub mod services;
const TIMEOUT: Duration = Duration::from_secs(60);
// A worn bridge that moved keeps its scripts: it only renews its HTTP-in URLs.
// Without a hello by then, reinstall it as the old Attach path did at once.
const RELOCATION_TIMEOUT: Duration = Duration::from_secs(30);
// Existing scripts may be restored or briefly stopped at login. Try owner-only
// discovery and one bounded restart before deciding that they need repair.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(30);
// FSLSLBridge::processDetach and FSLSLBridgeReAttachTimer wait five seconds
// after detachment. An inventory asset UUID change is not a save receipt.
const STORE_DELAY: Duration = Duration::from_secs(5);
// A script halted by a run-time error (Stack-Heap Collision) keeps its worn
// object and URL, but nothing answers. After this much silence ask whether
// it still runs; past the limit, reinstall it even if it claims to.
const SILENCE_CHECK: Duration = Duration::from_secs(10);
const SILENCE_LIMIT: Duration = Duration::from_secs(90);
// Automatic reinstalls are bounded; Repair stays available after that.
const REINSTALL_WINDOW: Duration = Duration::from_secs(600);
const REINSTALL_LIMIT: usize = 3;
pub mod demo;
#[cfg(test)]
mod tests;

/// The negative chat channel the viewer and its own worn bridge talk on,
/// derived from a key both of them know: the worn root for the hello. The
/// worn root gets a new key at each rez, so the channel changes with every
/// login and is never a fixed one that any listener could watch. The bridge
/// scripts compute the same value: `-0x10000000 - (integer)("0x" + llGetSubString((string)key, 0, 6))`.
/// The agent's own folder `name`, directly under the inventory root.
fn root_folder(inv: &super::inventory::Inventory, name: &str) -> Option<Uuid> {
    inv.folders.get(&inv.root)?.children.iter().copied().find(|id| {
        inv.folders
            .get(id)
            .is_some_and(|f| f.info.parent == inv.root && f.info.name == name && !f.library)
    })
}

/// FS_BRIDGE_NAME (fslslbridge.h) with its exact version syntax: a chat tag
/// or a similarly named ordinary HUD is not the Legacy Viewer's bridge.
fn legacy_bridge_name(name: &str) -> bool {
    name.strip_prefix("#Firestorm LSL Bridge v")
        .and_then(|v| v.split_once('.'))
        .is_some_and(|(major, minor)| {
            [major, minor]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Whether the inventory item is a viewer's scripting bridge: ours in
/// `#Aurora`, or the one the Legacy Viewer left worn, in `#Firestorm`. The
/// name alone is not enough: the agent owns it and it lies under the
/// viewer's own folder. RLVa leaves such an object out of what the avatar
/// wears on `point` (FSLSLBridge::isBridgeValid and getAttachedID, used by
/// RlvHandler::onGetAttach and RlvForceWear::isForceDetachable).
pub(crate) fn viewer_bridge(world: &World, item: Uuid, point: u8) -> bool {
    point == POINT && bridge_item(&world.inventory, world.agent_id, item, true)
}

/// Aurora's own bridge item, by the rule of [`viewer_bridge`]: the outfit
/// actions keep it worn and linked in the COF, as LLAppearanceMgr keeps
/// `FSLSLBridge::getBridge` (updateCOF, removeItemsFromAvatar and
/// updateIsDirty, indra/newview/llappearancemgr.cpp). A bridge the Legacy
/// Viewer left worn is not this viewer's: an outfit change may take it off.
pub(crate) fn own_bridge(inv: &super::inventory::Inventory, item: Uuid) -> bool {
    bridge_item(inv, inv.owner, item, false)
}

fn bridge_item(inv: &super::inventory::Inventory, agent: Uuid, item: Uuid, legacy: bool) -> bool {
    inv.items.get(&item).is_some_and(|entry| {
        let folder = if entry.name == NAME {
            FOLDER
        } else if legacy && legacy_bridge_name(&entry.name) {
            "#Firestorm"
        } else {
            return false;
        };
        entry.owner == agent
            && entry.asset_type == 6
            && root_folder(inv, folder).is_some_and(|folder| super::inventory::actions::under(inv, item, folder))
    })
}

pub(crate) fn private_channel(key: Uuid) -> i32 {
    // The first seven hex digits of the key's text form: 28 bits.
    -0x1000_0000 - (key.as_u128() >> 100) as i32
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LockMode {
    Bridge,
    NativeSit,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Preferences {
    pub enabled: bool,
    pub indicator: bool,
    pub mode: LockMode,
    /// BridgeIntegrationOC: allow the OpenCollar protocol to pause or resume
    /// the built-in AO (Firestorm's preference of the same name, on by
    /// default). Per account, like the other bridge choices.
    pub opencollar_ao: bool,
    /// BridgeIntegrationLM: allow the LockMeister protocol to pause or resume
    /// the built-in AO (Firestorm's preference of the same name, on by
    /// default). Per account.
    pub lockmeister_ao: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            // The bottom-left indicator is opt-in; the toolbar button
            // already shows the lock state.
            indicator: false,
            mode: LockMode::Bridge,
            opencollar_ao: true,
            lockmeister_ao: true,
        }
    }
}
impl Preferences {
    fn bridge_lock(&self) -> bool {
        self.enabled && self.mode == LockMode::Bridge
    }

    pub fn state(&self) -> &'static str {
        if self.enabled {
            aurora_i18n::tr!("movelock-on")
        } else {
            aurora_i18n::tr!("movelock-off")
        }
    }
}

/// The built-in AO state a worn attachment asked for through OpenCollar or
/// LockMeister. The bridge relays Firestorm's `<clientAO state=…>` as
/// `<auroraAO>…</auroraAO>`: the viewer pauses or resumes the AO, it never
/// changes the account's own enabled choice (FSLSLBridge::lslToViewer,
/// indra/newview/fslslbridge.cpp, FIRE-9305).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptedAo {
    /// `on`: resume, and restore the standing poses.
    On,
    /// `off`: pause.
    Off,
    /// `standon`: restore the standing poses.
    StandOn,
    /// `standoff`: disable the standing poses.
    StandOff,
}

impl ScriptedAo {
    /// The pause state it asks for, when it changes it.
    pub fn paused(self) -> Option<bool> {
        match self {
            Self::On => Some(false),
            Self::Off => Some(true),
            Self::StandOn | Self::StandOff => None,
        }
    }
    /// The standing-poses state it asks for, when it changes it.
    pub fn stands(self) -> Option<bool> {
        match self {
            Self::On | Self::StandOn => Some(true),
            Self::Off => None,
            Self::StandOff => Some(false),
        }
    }
}

/// See [`Bridge::query_state`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueryState {
    #[default]
    Starting,
    Ready,
    /// Worn and answering, but its query script does not.
    Silent,
    Failed,
    /// The wearer took the bridge off.
    Detached,
    /// Turned off in Preferences › Aurora.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Inventory,
    Folder,
    Subfolder,
    Move,
    Copy,
    Attach,
    Listing,
    Verify,
    Script,
    Upload,
    Starting,
    Store,
    Restore,
    Handshake,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandshakeError {
    Format,
    Version,
    Folder,
    Endpoint,
    Token,
}
impl HandshakeError {
    fn message(self) -> &'static str {
        match self {
            Self::Format | Self::Token => aurora_i18n::tr!("bridge-response-invalid"),
            Self::Version => aurora_i18n::tr!("bridge-response-version"),
            Self::Folder => aurora_i18n::tr!("bridge-response-folder"),
            Self::Endpoint => aurora_i18n::tr!("bridge-response-endpoint"),
        }
    }
}

/// One installed script's watchdog state (see SILENCE_CHECK).
#[derive(Default)]
struct Watch {
    silent_since: Option<Instant>,
    running_check: Option<Instant>,
}
impl Watch {
    /// Any HTTP reply proves the script alive; no reply at all starts the clock.
    fn heard(&mut self, error: Option<&str>, now: Instant) {
        if error.is_some_and(aurora_net::bridge::unreachable) {
            self.silent_since.get_or_insert(now);
        } else {
            self.silent_since = None;
        }
    }
    /// Ask whether a script silent for SILENCE_CHECK still runs, every STORE_DELAY.
    fn check(&mut self, object: Option<(u64, Uuid)>, script: Uuid, now: Instant) -> Option<NetCommand> {
        let (handle, object_id) = object?;
        if script.is_nil()
            || self.silent_since.is_none_or(|since| now.duration_since(since) < SILENCE_CHECK)
            || self.running_check.is_some_and(|at| now.duration_since(at) < STORE_DELAY)
        {
            return None;
        }
        self.running_check = Some(now);
        Some(NetCommand::Build(BuildCmd::GetScriptRunning {
            handle,
            object_id,
            item_id: script,
        }))
    }
}

// Even a failed HTTP request may have reached the script. Only the
// acknowledgement of a release proves that this lock is no longer active.
#[derive(Clone, Copy, Default)]
enum LockDelivery {
    #[default]
    Idle,
    LockSent,
    Releasing,
}

const MODE_RETRY_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Bridge {
    agent: Uuid,
    region: Option<u64>,
    folder: Uuid,
    container: Uuid,
    item: Uuid,
    object: Uuid,
    phase: Phase,
    since: Option<Instant>,
    poll: Option<Instant>,
    probe: Option<(Uuid, Instant)>,
    refresh_inventory: bool,
    /// Explicit Repair or a set of uploads not fully acknowledged yet.
    force_update: bool,
    /// At least one confirmed script write still needs an inventory save.
    save_pending: bool,
    user_detached: bool,
    mutation: Option<Uuid>,
    upload: Option<Uuid>,
    script: Uuid,
    restarted: bool,
    query_upload: Option<Uuid>,
    query_script: Uuid,
    query_restarted: bool,
    query: Option<Endpoint>,
    query_candidate: Option<(ChatMessage, Instant)>,
    checked_script: Option<Instant>,
    detached: Option<Instant>,
    boot: Option<(bool, bool)>,
    rejection: Option<HandshakeError>,
    candidate: Option<ChatMessage>,
    accepted: Option<(ChatMessage, Instant)>,
    /// The accepted hello replaced a live endpoint: the script had already
    /// renewed its URL, so it may belong to the region the agent moves into.
    accepted_renewal: bool,
    /// A ready bridge changed region or lost its URL: wait for its new hello
    /// in Handshake instead of reinstalling it.
    relocated: bool,
    endpoint: Option<Endpoint>,
    sequence: u32,
    pending: Option<(Uuid, u32, (bool, bool, Motion, bool, bool))>,
    sent: Option<(bool, bool, Motion, bool, bool)>,
    lock_delivery: LockDelivery,
    /// The AO switches last put in a bridge command, for the log.
    reported_ao: Option<(bool, bool)>,
    pub motion: Motion,
    last_send: Option<Instant>,
    capture_sent: Option<Instant>,
    firestorm_poll: Option<Instant>,
    firestorm_detached: HashSet<Uuid>,
    /// Preferences › Aurora "Use the Aurora bridge" is off.
    disabled: bool,
    own_poll: Option<Instant>,
    own_detached: HashSet<Uuid>,
    ack: Ack,
    watch: Watch,
    query_watch: Watch,
    reinstalls: Vec<Instant>,
    memory_low: Option<u32>,
    pub error: Option<String>,
    pub commands: Vec<NetCommand>,
}

impl Bridge {
    /// The production receive path: private protocol must never reach chat,
    /// while ordinary world events (copies, detach) must still be applied.
    pub fn receive(&mut self, world: &mut World, event: NetEvent, now: Instant, received: Instant) -> Option<NetEvent> {
        if self.event(world, &event, now) {
            None
        } else {
            world.apply_received(event, received)
        }
    }
    /// The bridge's inventory item, nil before it is found or made.
    pub fn item(&self) -> Uuid {
        self.item
    }
    pub fn folder(&self) -> Uuid {
        self.folder
    }
    /// Whether `source` is the exact worn root whose private replies the
    /// bridge accepts (the only one whose `<auroraAO>` state is applied).
    pub fn owns_scripted_ao(&self, source: Uuid) -> bool {
        !self.disabled && !self.object.is_nil() && source == self.object
    }
    /// Whether the bridge makes `#Aurora` when it is missing: it runs for
    /// this account, on, worn, still looking for its folder, and the grid
    /// lets it write (`inventory_writable_with_ais`). What else keeps its
    /// folders under `#Aurora` at login waits for it instead of asking for
    /// a second `#Aurora` in the same seconds (the Favorite Wearables; the
    /// AO's bootstrap waits the same way).
    pub fn makes_brand_folder(&self, world: &World) -> bool {
        !self.agent.is_nil()
            && self.agent == world.agent_id
            && !self.disabled
            && !self.user_detached
            && matches!(self.phase, Phase::Inventory | Phase::Folder)
            && (self.mutation.is_some() || world.inventory_writable_with_ais())
    }
    pub fn locked(&self) -> bool {
        self.phase == Phase::Ready && self.ack.locked && self.error.is_none()
    }
    /// Process user releases even while simulator silence suspends normal
    /// bridge work. Silence alone is no evidence of a halted script.
    pub fn update_in_world(&mut self, world: &mut World, prefs: &Preferences, interrupted: bool, now: Instant) {
        if !interrupted {
            self.update(world, prefs, true, now);
            return;
        }
        self.watch = Watch::default();
        self.query_watch = Watch::default();
        // Simulator UDP silence need not affect the script's HTTP endpoint.
        // Supersede a lock immediately. Retry only after a failed reply,
        // at the usual rate, without replaying motion or duplicating a POST.
        let release_due = match self.lock_delivery {
            LockDelivery::Idle => false,
            LockDelivery::LockSent => true,
            LockDelivery::Releasing => {
                self.pending.is_none() && self.last_send.is_some_and(|last| now.duration_since(last) >= MODE_RETRY_INTERVAL)
            }
        };
        if self.ready() && release_due && !prefs.bridge_lock() {
            self.queue_mode(prefs, false, world.agent.is_sitting(), Motion::default(), now);
        }
    }
    pub fn ready(&self) -> bool {
        self.phase == Phase::Ready && self.endpoint.is_some()
    }
    pub fn available(&self) -> bool {
        self.ready() && self.error.is_none()
    }
    pub fn query_endpoint(&self) -> Option<Endpoint> {
        self.available().then(|| self.query.clone()).flatten()
    }
    /// Why the query service (posing requests, script information) is or is
    /// not usable, so a waiting button can say what is wrong. A worn bridge
    /// whose query script stays silent past SILENCE_CHECK (it stopped, or did
    /// not compile as in bridge 1.34) is not "missing".
    pub fn query_state(&self, now: Instant) -> QueryState {
        if self.disabled {
            QueryState::Off
        } else if self.query_endpoint().is_some() {
            QueryState::Ready
        } else if self.user_detached {
            QueryState::Detached
        } else if self.error.is_some() {
            QueryState::Failed
        } else if self.available()
            && self
                .query_watch
                .silent_since
                .is_some_and(|since| now.duration_since(since) >= SILENCE_CHECK)
        {
            QueryState::Silent
        } else {
            QueryState::Starting
        }
    }
    /// A failed read can reveal a replaced HTTP-in URL while movement is idle.
    /// Rediscovery is throttled and must not reset the motor or its pending ack.
    pub fn query_reply(&mut self, world: &World, error: Option<&str>, now: Instant) {
        if error.is_none() || self.available() {
            self.query_watch.heard(error, now);
        }
        if error.is_some() && self.available() {
            if error.is_some_and(aurora_net::bridge::gone) {
                self.query = None;
            }
            self.discover(world, now);
        }
    }
    /// Return true when the controller was handed to reinstallation.
    fn watch_silence(&mut self, world: &mut World, now: Instant) -> bool {
        if let Some(since) = self.watch.silent_since
            && now.duration_since(since) >= SILENCE_LIMIT
        {
            log::warn!("Aurora bridge: no reply for {} s", now.duration_since(since).as_secs());
            self.reinstall(world, true, now);
            return true;
        }
        let object = world
            .objects
            .index_of_uuid(&self.object)
            .and_then(|i| world.objects.get(i))
            .map(|o| (o.key.region, o.full_id));
        let checks = [
            self.watch.check(object, self.script, now),
            self.query_watch.check(object, self.query_script, now),
        ];
        self.commands.extend(checks.into_iter().flatten());
        false
    }
    /// Recompile and restart the worn bridge through the Repair path: the
    /// upload resets a halted script, then it is saved by detach/reattach.
    /// Only the controller's silence alone counts; the query service is
    /// reinstalled once the simulator says it stopped, never at Movelock's cost.
    fn reinstall(&mut self, world: &mut World, controller: bool, now: Instant) {
        self.reinstalls.retain(|at| now.duration_since(*at) < REINSTALL_WINDOW);
        self.watch = Watch::default();
        self.query_watch = Watch::default();
        if self.reinstalls.len() >= REINSTALL_LIMIT {
            if controller {
                self.fail(aurora_i18n::tr!("bridge-stopped").into());
            }
            return;
        }
        log::warn!("Aurora bridge: reinstalling a bridge that stopped responding");
        self.reinstalls.push(now);
        world.system_message(aurora_i18n::tr!("bridge-reinstalling"));
        self.retry(now);
    }
    pub fn diagnostic(&self) -> Option<&str> {
        self.error.as_deref().or_else(|| self.progress())
    }
    pub fn motor_report(&self, now: Instant) -> Option<aurora_net::bridge::MotorReport> {
        (self.available() && self.capture_sent.is_some_and(|at| now.duration_since(at) < Duration::from_secs(2)))
            .then_some(self.ack.motor)
            .flatten()
    }
    pub fn passage_report(&self) -> Option<aurora_net::bridge::PassageReport> {
        self.ready().then_some(self.ack.passage).flatten()
    }
    fn acknowledge(&mut self, mut ack: Ack) {
        // OwnerSay completion can arrive before the HTTP response generated
        // at motor startup. Do not let that response erase a terminal result.
        if let Some(previous) = self.ack.passage
            && previous.finished()
            && ack
                .passage
                .is_some_and(|report| report.action == previous.action && !report.finished())
        {
            ack.passage = Some(previous);
        }
        // Mono's 64 KB includes the compiled script: record each new low
        // margin, so a grid log shows how close the bridge came to a collision.
        if let Some(free) = ack.free_memory
            && self.memory_low.is_none_or(|low| free + 1024 <= low)
        {
            log::info!("Aurora bridge: script memory low mark {free} bytes free");
            self.memory_low = Some(free);
        }
        if ack.sequence == self.sequence && !ack.enabled && matches!(self.lock_delivery, LockDelivery::Releasing) {
            self.lock_delivery = LockDelivery::Idle;
        }
        self.ack = ack;
    }
    /// Provisioning diagnostics are separate from the user's on/off selection.
    /// Physical convergence, movement and background replies never change it.
    pub fn progress(&self) -> Option<&'static str> {
        if self.error.is_some() {
            return Some(aurora_i18n::tr!("movelock-failed"));
        }
        if self.ready() {
            return None;
        }
        if let Some(rejection) = self.rejection {
            return Some(rejection.message());
        }
        Some(match self.phase {
            Phase::Starting | Phase::Handshake | Phase::Verify => match self.boot {
                Some((false, _)) => aurora_i18n::tr!("bridge-waiting-permissions"),
                Some((true, false)) => aurora_i18n::tr!("bridge-waiting-url"),
                Some((true, true)) => aurora_i18n::tr!("bridge-waiting-handshake"),
                _ => aurora_i18n::tr!("bridge-starting"),
            },
            Phase::Store => aurora_i18n::tr!("bridge-saving"),
            _ => aurora_i18n::tr!("bridge-preparing"),
        })
    }
    /// The acknowledged swimming mode captures native translation in LSL.
    /// Stop forwarding vertical swim controls before its 1.5 s watchdog can
    /// release that capture, even when HTTP replies are delayed or lost.
    pub fn captures_motion(&self, now: Instant) -> bool {
        self.available()
            && !self.ack.seated
            && matches!(self.motion.mode, 3 | 6 | 7 | 8 | 9 | 10 | 13)
            // A confirmed surface capture remains valid while its dive/return
            // command is in flight. Masking that first edge added an HTTP RTT.
            && self.sent.is_some_and(|mode| matches!(mode.2.mode, 3 | 6 | 7 | 8 | 9 | 10 | 13))
            && self.capture_sent.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1))
    }
    /// The viewer asks the bridge to take the movement controls outright:
    /// one of the modes bridge.lsl syncControls captures, not seated. The
    /// simulator's ScriptControlChange for that capture arrives after this
    /// is set (`ScriptControls::set_own_capture`). `seated` is the viewer's
    /// own seating now, not the bridge's last acknowledgement: after standing
    /// up over water a stale acknowledged seat would arm the tracking only
    /// once the bridge's take had already arrived, and its hold would then
    /// count as a script's (#3827).
    pub fn capture_requested(&self, seated: bool) -> bool {
        self.available() && !seated && Self::captures_in(self.motion.mode)
    }
    /// bridge.lsl syncControls' capture modes.
    fn captures_in(mode: u8) -> bool {
        matches!(mode, 3 | 4 | 6 | 7 | 8 | 9 | 10 | 13)
    }
    fn enter(&mut self, phase: Phase, now: Instant) {
        log::info!("Aurora bridge: {:?} -> {:?}", self.phase, phase);
        self.phase = phase;
        self.since = Some(now);
        self.poll = None;
        self.checked_script = None;
        self.restarted = false;
        self.query_restarted = false;
        self.watch = Watch::default();
        self.query_watch = Watch::default();
        // A query hello is valid from compilation until the next save or move.
        if !matches!(phase, Phase::Starting | Phase::Handshake | Phase::Verify | Phase::Ready) {
            self.query = None;
        }
        if !matches!(phase, Phase::Attach | Phase::Handshake) {
            self.relocated = false;
        }
        if phase == Phase::Upload {
            // A recompiled script starts with all of its memory again.
            self.memory_low = None;
            self.boot = None;
            self.rejection = None;
        }
    }
    fn fail(&mut self, reason: String) {
        // Never log protocol messages, endpoints, source or identities.
        log::warn!("Aurora bridge: timeout or failure in {:?}", self.phase);
        self.phase = Phase::Failed;
        self.error = Some(reason);
        self.ack.locked = false;
        self.pending = None;
    }
    pub fn retry(&mut self, now: Instant) {
        // Repair and the features that retry a failed bridge must not bring
        // back one the wearer turned off.
        if self.disabled {
            return;
        }
        self.force_update = true;
        self.user_detached = false;
        self.mutation = None;
        self.upload = None;
        self.query_upload = None;
        self.query_candidate = None;
        self.commands.clear();
        self.refresh_inventory = true;
        self.probe = None;
        self.endpoint = None;
        self.pending = None;
        self.sent = None;
        self.ack = Ack::default();
        self.capture_sent = None;
        self.error = None;
        self.candidate = None;
        self.accepted = None;
        self.boot = None;
        self.rejection = None;
        self.detached = None;
        self.enter(Phase::Inventory, now);
    }
    /// Distinguish an explicit inventory/outfit detach from the factory's
    /// internal save. Region/object loss alone is not evidence of user intent.
    /// Return true when the app must turn off its requested Movelock mode.
    pub fn observe_command(&mut self, command: &NetCommand, now: Instant) -> bool {
        match command {
            NetCommand::DetachAttachments(items)
                if !self.disabled
                    && !self.item.is_nil()
                    && !self.user_detached
                    && items.contains(&self.item)
                    && self.phase != Phase::Store =>
            {
                let release = self.release();
                self.retry(now);
                // A user removal already saves the object. Wearing it again
                // should verify the existing scripts rather than reinstall them.
                self.force_update = false;
                self.save_pending = false;
                self.user_detached = true;
                self.error = Some(aurora_i18n::tr!("bridge-detached").into());
                self.enter(Phase::Failed, now);
                self.commands.extend(release);
                true
            }
            NetCommand::RezAttachments(items) if self.user_detached && items.iter().any(|item| item.item_id == self.item) => {
                self.retry(now);
                self.force_update = false;
                false
            }
            _ => false,
        }
    }
    /// Preferences › Aurora "Use the Aurora bridge", the Legacy Viewer's
    /// UseLSLBridge (fslslbridge.cpp: initBridge and processDetach do
    /// nothing while it is off). Off, nothing is made, worn or checked; unlike
    /// the Legacy Viewer, which leaves a worn bridge running and ignores its
    /// handshake, a worn bridge is unlocked then detached, so no script of
    /// ours runs on the avatar. Its inventory is kept for the way back.
    pub fn set_enabled(&mut self, enabled: bool, now: Instant) {
        if enabled != self.disabled {
            return;
        }
        if enabled {
            self.disabled = false;
            self.own_detached.clear();
            self.retry(now);
            return;
        }
        let release = self.release();
        self.retry(now);
        self.force_update = false;
        self.disabled = true;
        self.hold_off(now);
        self.commands.extend(release);
    }
    fn hold_off(&mut self, now: Instant) {
        if self.phase != Phase::Failed {
            self.enter(Phase::Failed, now);
        }
        let reason = aurora_i18n::tr!("bridge-disabled");
        if self.error.as_deref() != Some(reason) {
            self.error = Some(reason.into());
        }
    }
    /// Detach our own worn bridge, found by its exact name in `#Aurora`,
    /// each worn object once: wearing it again while off detaches it again.
    fn detach_own(&mut self, world: &World, now: Instant) {
        if self.own_poll.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
            return;
        }
        self.own_poll = Some(now);
        let inv = &world.inventory;
        let folder = root_folder(inv, FOLDER);
        let mut detach = Vec::new();
        for item in world.worn_attachment_items() {
            let ours = item == self.item
                || inv.items.get(&item).is_some_and(|entry| {
                    entry.owner == world.agent_id
                        && entry.asset_type == 6
                        && entry.name == NAME
                        && folder.is_some_and(|folder| super::inventory::actions::under(inv, item, folder))
                });
            if ours
                && !item.is_nil()
                && let Some(root) = world.worn_attachment(&item).and_then(|i| world.objects.get(i))
                && self.own_detached.insert(root.full_id)
            {
                detach.push(item);
            }
        }
        if !detach.is_empty() {
            log::info!("Aurora bridge: turned off in Preferences, detaching the worn bridge");
            self.commands.push(NetCommand::DetachAttachments(detach));
        }
    }
    pub fn release(&mut self) -> Option<NetCommand> {
        let endpoint = self.endpoint.take()?;
        self.sequence = self.sequence.saturating_add(1);
        self.pending = None;
        self.commands.clear();
        self.phase = Phase::Failed;
        self.ack = Ack::default();
        self.capture_sent = None;
        Some(NetCommand::Bridge {
            request: Uuid::new_v4(),
            command: Command {
                endpoint,
                sequence: self.sequence,
                enabled: false,
                relock: true,
                motion: Motion::default(),
                opencollar: false,
                lockmeister: false,
            },
        })
    }
    fn mutate(&mut self, change: Mutation, phase: Phase, now: Instant) {
        let request = Uuid::new_v4();
        self.mutation = Some(request);
        self.commands.push(NetCommand::EditInventory { request, change });
        self.enter(phase, now);
    }
    fn attach(&mut self, world: &World, phase: Phase, now: Instant) {
        let Some(item) = world.inventory.items.get(&self.item) else {
            return;
        };
        self.commands.push(NetCommand::RezAttachments(vec![factory::attach_request(
            item,
            world.agent_id,
            POINT,
        )]));
        self.enter(phase, now);
    }
    fn detach_firestorm(&mut self, world: &World, now: Instant) {
        if self
            .firestorm_poll
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(1))
        {
            return;
        }
        self.firestorm_poll = Some(now);
        let inv = &world.inventory;
        let Some(folder) = root_folder(inv, "#Firestorm") else {
            return;
        };
        let mut detach = Vec::new();
        for item in world.worn_attachment_items() {
            let Some(entry) = inv.items.get(&item) else { continue };
            // FS_BRIDGE_NAME and FS_BRIDGE_POINT (fslslbridge.h). Exact
            // version syntax, inventory ancestry and a worn root are required.
            if entry.owner != world.agent_id
                || entry.asset_type != 6
                || !legacy_bridge_name(&entry.name)
                || !super::inventory::actions::under(inv, item, folder)
            {
                continue;
            }
            if let Some(root) = world.worn_attachment(&item).and_then(|i| world.objects.get(i))
                && root.attachment_point() == POINT
                && self.firestorm_detached.insert(root.full_id)
            {
                detach.push(item);
            }
        }
        if !detach.is_empty() {
            // Detach only. Never edit/move/delete its inventory item, folders,
            // contents or script, and never authenticate the legacy bridge.
            self.commands.push(NetCommand::DetachAttachments(detach));
        }
    }
    fn request_contents(&mut self, world: &World) {
        if let Some(object) = world.objects.index_of_uuid(&self.object).and_then(|i| world.objects.get(i)) {
            self.commands.push(NetCommand::RequestTaskInventory {
                handle: object.key.region,
                local_id: object.key.local_id,
                object: object.full_id,
            });
        }
    }
    fn discover(&mut self, world: &World, now: Instant) {
        let Some(object) = world.worn_attachment(&self.item).and_then(|i| world.objects.get(i)) else {
            return;
        };
        if object.full_id != self.object
            || Some(object.key.region) != world.main_region
            || self
                .probe
                .is_some_and(|(id, at)| id == self.object && now.duration_since(at) < DISCOVERY_INTERVAL)
        {
            return;
        }
        // Firestorm really_send_chat_from_viewer (fsnearbychathub.cpp):
        // ChatFromViewer is rejected on negative channels. ScriptDialogReply
        // with the agent as ObjectID emits avatar chat without opening UI.
        // llListen is filtered to the wearer and this root's exact message.
        // No endpoint/token or public chat, and no physical command in this
        // request. A quiet attachment can be rediscovered after any login.
        self.probe = Some((self.object, now));
        let hello = |channel| NetCommand::ScriptDialogReply {
            sender: None,
            object_id: self.agent,
            channel,
            index: 0,
            label: format!("auroraHello|{}", self.object),
        };
        self.commands.push(hello(private_channel(self.object)));
        // A bridge worn since before this version listens on the old fixed
        // channel only. Ask there too, only while the worn scripts are not
        // verified yet and nothing answered on the new channel: current
        // scripts answer a hello at once, with their hello or their status.
        if self.phase == Phase::Verify
            && self.since.is_some_and(|since| now.duration_since(since) >= LEGACY_DISCOVERY_AFTER)
            && self.boot.is_none()
            && self.candidate.is_none()
            && self.rejection.is_none()
        {
            self.commands.push(hello(LEGACY_DISCOVERY_CHANNEL));
        }
    }
    /// Accept the query service's hello only from the exact root we wear in
    /// the current region, with this bridge's folder and version.
    fn accept_query(&mut self, world: &World) {
        let Some((chat, _)) = self.query_candidate.as_ref() else { return };
        if !world
            .worn_attachment(&self.item)
            .and_then(|i| world.objects.get(i))
            .is_some_and(|o| o.full_id == chat.source_id && Some(o.key.region) == world.main_region)
        {
            return;
        }
        if let Ok((folder, endpoint)) = query_handshake(&chat.message)
            && folder == self.folder
        {
            if self.query.as_ref().is_none_or(|current| current.token != endpoint.token) {
                log::info!("Aurora bridge: query service ready");
            }
            self.query = Some(endpoint);
            self.query_watch = Watch::default();
        }
        self.query_candidate = None;
    }
    fn accept_candidate(&mut self, world: &World, now: Instant) -> bool {
        let Some(chat) = self.candidate.as_ref() else { return false };
        // An inventory name or OwnerSay on its own is insufficient: this
        // must be the exact root worn by us from the selected inventory item.
        if !world
            .worn_attachment(&self.item)
            .and_then(|i| world.objects.get(i))
            .is_some_and(|o| o.full_id == chat.source_id && Some(o.key.region) == world.main_region)
        {
            return false;
        }
        let Ok((folder, endpoint)) = handshake(&chat.message) else {
            return false;
        };
        if folder != self.folder {
            self.rejection = Some(HandshakeError::Folder);
            return false;
        }
        if self.phase == Phase::Verify && self.query.is_none() {
            return false;
        }
        self.rejection = None;
        if self.ready()
            && self
                .endpoint
                .as_ref()
                .is_some_and(|current| current.url == endpoint.url && current.token == endpoint.token)
        {
            // A repeated hello can already be in flight when the first POST
            // stops the retry timer. It must not erase a confirmed lock or
            // abandon the request whose acknowledgement is still pending.
            self.candidate = None;
            return false;
        }
        if matches!(self.phase, Phase::Starting | Phase::Verify) && self.save_pending {
            // Compilation is not proof that state_entry/permissions/HTTP-in
            // have run. Let the new script finish startup before saving it.
            self.detached = None;
            self.candidate = None;
            self.endpoint = None;
            self.boot = None;
            self.commands.push(NetCommand::DetachAttachments(vec![self.item]));
            self.enter(Phase::Store, now);
            return true;
        }
        self.object = chat.source_id;
        self.accepted = Some((chat.clone(), now));
        self.accepted_renewal = self.ready();
        // The script keeps gEnabled when its HTTP URL changes. Drop the
        // old endpoint's pending request, but keep the release obligation.
        self.endpoint = Some(endpoint);
        self.candidate = None;
        self.sent = None;
        self.pending = None;
        self.last_send = None;
        self.ack = Ack::default();
        self.capture_sent = None;
        self.error = None;
        self.rejection = None;
        self.enter(Phase::Ready, now);
        true
    }
    pub fn update(&mut self, world: &mut World, prefs: &Preferences, online: bool, now: Instant) {
        self.advance(world, prefs, online, now);
        world.concealed_attachment = if online { self.concealed() } else { Uuid::nil() };
    }
    /// The item whose worn object the HUD pass leaves out: ours while the
    /// factory works on it. A new bridge is worn as the Library rock, on a
    /// HUD point (31, Center 2), and the simulator takes a moment to apply
    /// the look sent by `disguise`, longer still to run the script; a rock
    /// must not show in the middle of the screen meanwhile. A finished
    /// bridge is an invisible 1 cm box; a failed one shows again, so that
    /// what is worn can be seen and removed.
    fn concealed(&self) -> Uuid {
        if self.disabled || self.user_detached || matches!(self.phase, Phase::Ready | Phase::Failed) {
            Uuid::nil()
        } else {
            self.item
        }
    }
    /// The look of the bridge, sent as soon as the Library container is worn
    /// (FSLSLBridge::setupBridgePrim, indra/newview/fslslbridge.cpp,
    /// originally LGPL 2.1): 1 cm, a plain box, transparent. The values are
    /// those `initialize` of bridge.lsl sets again once it runs, so that the
    /// script's own pass changes nothing.
    fn disguise(&mut self, handle: u64, local_id: u32) {
        const FACES: usize = 6;
        let face = aurora_prim::te::TextureFace {
            color: [1.0, 1.0, 1.0, 0.0],
            ..Default::default()
        };
        let look = aurora_prim::te::TextureEntry { faces: vec![face; FACES] };
        self.commands.extend([
            NetCommand::Build(BuildCmd::Transform {
                handle,
                updates: vec![aurora_net::build::TransformUpdate {
                    local_id,
                    position: None,
                    rotation: None,
                    scale: Some(glam::Vec3::splat(0.01)),
                    linked: true,
                    uniform: false,
                }],
            }),
            NetCommand::Build(BuildCmd::SetShape {
                handle,
                local_ids: vec![local_id],
                shape: aurora_prim::VolumeParams::default().to_raw(),
            }),
            NetCommand::Build(BuildCmd::SetTextures {
                handle,
                local_id,
                media_url: String::new(),
                texture_entry: aurora_prim::te::pack_texture_entry(&look, FACES),
            }),
        ]);
    }
    fn advance(&mut self, world: &mut World, prefs: &Preferences, online: bool, now: Instant) {
        if !online || world.agent_id.is_nil() || world.main_region.is_none() {
            return;
        }
        if self.agent != world.agent_id {
            let candidate = self.candidate.take();
            *self = Self {
                agent: world.agent_id,
                candidate,
                since: Some(now),
                disabled: self.disabled,
                ..Default::default()
            };
        }
        self.detach_firestorm(world, now);
        if self.disabled {
            self.hold_off(now);
            self.detach_own(world, now);
            self.region = world.main_region;
            return;
        }
        if self.user_detached {
            self.region = world.main_region;
            return;
        }
        let region_changed = self.region.is_some() && self.region != world.main_region;
        if region_changed {
            // Installed scripts survive the move; only their URLs change.
            let installed = matches!(self.phase, Phase::Ready | Phase::Handshake);
            self.probe = None;
            self.endpoint = None;
            self.query = None;
            self.pending = None;
            self.sent = None;
            self.ack = Ack::default();
            self.capture_sent = None;
            if self.candidate.is_none() && self.accepted_renewal {
                // Only a hello that renewed a live endpoint can come from the
                // new region. The one that made the bridge ready in the old
                // region carries a URL that died with the move (HTTP 404).
                self.candidate = self
                    .accepted
                    .as_ref()
                    .filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(3))
                    .map(|(chat, _)| chat.clone());
            }
            // The query script renews its URL too; a hello that came with the
            // crossing may precede the region change, as the controller's can.
            self.query_candidate = self
                .query_candidate
                .take()
                .filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(3));
            self.upload = None;
            self.query_upload = None;
            // An explicit resume/repair must still discover and rez an absent
            // inventory item, even when the region changed while paused.
            self.enter(
                if self.item.is_nil() || self.phase == Phase::Inventory {
                    Phase::Inventory
                } else {
                    Phase::Attach
                },
                now,
            );
            self.relocated = installed && self.phase == Phase::Attach;
        }
        self.region = world.main_region;
        if self.refresh_inventory {
            // A timed-out mutation may have succeeded. Refetch before any
            // creation so Repair cannot duplicate an unacknowledged copy.
            let ids = [world.inventory.root, self.container, self.folder];
            world.inventory.mark_unread(ids);
            self.refresh_inventory = false;
        }
        if matches!(
            self.phase,
            Phase::Attach | Phase::Listing | Phase::Verify | Phase::Starting | Phase::Handshake | Phase::Ready
        ) {
            self.accept_query(world);
        }
        // Ready mode only walks our attachment list; provisioning polls at
        // most four times a second, never scanning the entire inventory per frame.
        if (matches!(self.phase, Phase::Verify | Phase::Starting | Phase::Handshake | Phase::Ready)
            || (self.phase == Phase::Attach && self.relocated))
            && self.accept_candidate(world, now)
        {
            if self.ready() {
                self.send_mode(prefs, world.agent.is_sitting(), now);
            }
            return;
        }
        if self.phase == Phase::Ready {
            if world.worn_attachment(&self.item).is_none() {
                self.endpoint = None;
                self.pending = None;
                self.ack = Ack::default();
                self.capture_sent = None;
                self.attach(world, Phase::Attach, now);
            } else {
                if self.query.is_none() {
                    // A query script that never answers the probe is checked
                    // like a silent one: the simulator may report it stopped.
                    self.query_watch.silent_since.get_or_insert(now);
                }
                if self.error.is_some() || self.query.is_none() {
                    self.discover(world, now);
                }
                if !self.watch_silence(world, now) {
                    self.send_mode(prefs, world.agent.is_sitting(), now);
                }
            }
            return;
        }
        if self.phase == Phase::Failed {
            return;
        }
        if self.phase == Phase::Verify
            && (self.rejection == Some(HandshakeError::Version)
                || self.since.is_some_and(|since| now.duration_since(since) >= VERIFY_TIMEOUT))
        {
            self.force_update = true;
            self.enter(Phase::Listing, now);
            self.request_contents(world);
            return;
        }
        if matches!(
            self.phase,
            Phase::Inventory | Phase::Folder | Phase::Subfolder | Phase::Move | Phase::Copy
        ) && self.mutation.is_none()
            && !world.inventory_writable_with_ais()
        {
            // A cache hit is not proof that AIS and its readback service are
            // ready. Wait before sending anything, without spending the stage
            // timeout or consuming a rename/create attempt. In-flight edits
            // retain their own deadline and never get silently replayed. On a
            // grid without AIS the wait lasts: the Legacy Viewer's bridge does
            // not create itself on OpenSim (FSLSLBridge::recreateBridge,
            // fslslbridge.cpp), as its object may not be in the Library.
            self.since = Some(now);
            return;
        }
        if self.relocated && self.since.is_some_and(|since| now.duration_since(since) > RELOCATION_TIMEOUT) {
            log::warn!("Aurora bridge: no hello since its URL changed");
            self.reinstall(world, true, now);
            return;
        }
        if self.since.is_some_and(|since| now.duration_since(since) > TIMEOUT) {
            self.fail(self.timeout_message());
            return;
        }
        if self.poll.is_some_and(|poll| now.duration_since(poll) < Duration::from_millis(250)) {
            return;
        }
        self.poll = Some(now);
        match self.phase {
            Phase::Inventory | Phase::Folder | Phase::Subfolder | Phase::Move | Phase::Copy => {
                if self.mutation.is_some() {
                    return;
                }
                let worn = world.worn_attachment_items();
                let inv = &mut world.inventory;
                if inv.root.is_nil() || inv.held.is_some() {
                    return;
                }
                inv.request(inv.root);
                let Some(root) = inv.folders.get(&inv.root).filter(|f| f.state == FetchState::Fetched) else {
                    return;
                };
                let folder = root
                    .children
                    .iter()
                    .filter_map(|id| inv.folders.get(id))
                    .filter(|f| !f.library && f.info.name == FOLDER)
                    .map(|f| f.info.id)
                    .min();
                let Some(folder) = folder else {
                    if self.phase == Phase::Inventory {
                        self.mutate(
                            Mutation {
                                operations: vec![Operation::Folder {
                                    id: Uuid::new_v4(),
                                    parent: inv.root,
                                    name: FOLDER.into(),
                                    type_default: -1,
                                }],
                                refresh: vec![inv.root],
                                ..Default::default()
                            },
                            Phase::Folder,
                            now,
                        );
                    }
                    return;
                };
                self.container = folder;
                inv.request(folder);
                let Some(container) = inv.folders.get(&folder).filter(|f| f.state == FetchState::Fetched) else {
                    return;
                };
                let named = |name: &str| {
                    container
                        .children
                        .iter()
                        .filter_map(|id| inv.folders.get(id))
                        .filter(|f| !f.library && f.info.parent == folder && f.info.name == name)
                        .map(|f| f.info.id)
                        .min()
                };
                let subfolder = named(SUBFOLDER);
                if subfolder.is_none()
                    && let Some(old) = named(OLD_SUBFOLDER)
                {
                    self.folder = old;
                    if self.phase != Phase::Subfolder {
                        // Keep the folder UUID used by the script handshake,
                        // its contents and any currently worn controller intact.
                        self.mutate(
                            Mutation {
                                operations: vec![Operation::Patch {
                                    id: old,
                                    folder: true,
                                    body: aurora_llsd::llsd_map! { "name" => SUBFOLDER },
                                }],
                                refresh: vec![folder, old],
                                ..Default::default()
                            },
                            Phase::Subfolder,
                            now,
                        );
                    }
                    return;
                }
                let Some(folder) = subfolder else {
                    if self.phase != Phase::Subfolder {
                        self.mutate(
                            Mutation {
                                operations: vec![Operation::Folder {
                                    id: Uuid::new_v4(),
                                    parent: folder,
                                    name: SUBFOLDER.into(),
                                    type_default: -1,
                                }],
                                refresh: vec![folder],
                                ..Default::default()
                            },
                            Phase::Subfolder,
                            now,
                        );
                    }
                    return;
                };
                self.folder = folder;
                inv.request(folder);
                let Some(contents) = inv.folders.get(&folder).filter(|f| f.state == FetchState::Fetched) else {
                    return;
                };
                // Move the first version's existing bridge and strokes. Never
                // copy another worn physics controller during the migration.
                let old: Vec<_> = inv
                    .folders
                    .get(&self.container)
                    .into_iter()
                    .flat_map(|f| f.items.iter())
                    .filter_map(|id| inv.items.get(id))
                    .filter(|item| {
                        item.owner == world.agent_id
                            && ((item.asset_type == 6 && item.name == NAME)
                                || (item.asset_type == 20
                                    && (crate::movement::Style::ALL.iter().any(|style| item.name == style.name())
                                        || crate::movement::strokes::WATER_CLIPS.iter().any(|(_, name)| item.name == *name))))
                    })
                    .map(|item| item.id)
                    .collect();
                if !old.is_empty() {
                    if self.phase != Phase::Move {
                        self.mutate(
                            Mutation {
                                operations: old
                                    .into_iter()
                                    .map(|id| Operation::Patch {
                                        id,
                                        folder: false,
                                        body: aurora_llsd::llsd_map! { "parent_id" => folder },
                                    })
                                    .collect(),
                                refresh: vec![self.container, folder],
                                ..Default::default()
                            },
                            Phase::Move,
                            now,
                        );
                    }
                    return;
                }
                if let Some(item) = contents
                    .items
                    .iter()
                    .filter_map(|id| inv.items.get(id))
                    .filter(|i| i.asset_type == 6 && i.name == NAME && i.owner == world.agent_id)
                    .min_by_key(|i| (!worn.contains(&i.id), i.id))
                {
                    self.item = item.id;
                    if let Some(object) = world.worn_attachment(&self.item).and_then(|i| world.objects.get(i)) {
                        self.object = object.full_id;
                        self.enter(Phase::Attach, now);
                    } else {
                        self.attach(world, Phase::Attach, now);
                    }
                    return;
                }
                if self.phase == Phase::Copy {
                    return;
                }
                // (the search of the Library is shared with the RLVa
                // self-test's controller: bridge/factory.rs)
                match factory::library_object(inv, ROCK) {
                    factory::LibraryObject::Found(rock) => {
                        let owner = inv.lib_owner;
                        self.mutate(
                            Mutation {
                                copies: vec![CopyItem {
                                    item: rock.id,
                                    owner,
                                    parent: folder,
                                    name: NAME.into(),
                                }],
                                refresh: vec![folder],
                                ..Default::default()
                            },
                            Phase::Copy,
                            now,
                        );
                    }
                    factory::LibraryObject::Missing => self.fail(aurora_i18n::tr!("bridge-library-missing").into()),
                    factory::LibraryObject::Waiting => {}
                }
            }
            Phase::Attach | Phase::Restore => {
                if let Some(object) = world.worn_attachment(&self.item).and_then(|i| world.objects.get(i)) {
                    if Some(object.key.region) != world.main_region {
                        return;
                    }
                    self.object = object.full_id;
                    // A moved bridge is back in our region before its new
                    // hello, often: probe it rather than recompile and resave.
                    if self.phase == Phase::Restore || self.relocated {
                        self.enter(Phase::Handshake, now);
                    } else {
                        // The freshly copied Library object takes the bridge's
                        // look at once, not when its script is compiled.
                        let (handle, local_id) = (object.key.region, object.key.local_id);
                        self.disguise(handle, local_id);
                        self.enter(Phase::Listing, now);
                        self.request_contents(world);
                    }
                }
            }
            Phase::Script => {
                if self.since.is_some_and(|since| now.duration_since(since).as_millis() % 1000 < 250) {
                    self.request_contents(world);
                }
            }
            Phase::Starting | Phase::Handshake | Phase::Verify => {
                self.discover(world, now);
                // An upload's running flag can be lost when the simulator
                // restores a saved attachment. Query the actual task state;
                // one bounded restart repairs that without rebuilding it.
                if !self.script.is_nil()
                    && self.since.is_some_and(|since| now.duration_since(since) >= Duration::from_secs(2))
                    && self.checked_script.is_none_or(|at| now.duration_since(at) >= STORE_DELAY)
                    && let Some(object) = world.objects.index_of_uuid(&self.object).and_then(|i| world.objects.get(i))
                {
                    self.checked_script = Some(now);
                    for item_id in [self.script, self.query_script] {
                        if !item_id.is_nil() {
                            self.commands.push(NetCommand::Build(BuildCmd::GetScriptRunning {
                                handle: object.key.region,
                                object_id: self.object,
                                item_id,
                            }));
                        }
                    }
                }
            }
            Phase::Store if world.worn_attachment(&self.item).is_none() => {
                let detached = *self.detached.get_or_insert_with(|| {
                    log::info!("Aurora bridge: detachment observed; waiting for simulator save delay");
                    now
                });
                if now.duration_since(detached) >= STORE_DELAY {
                    self.save_pending = false;
                    self.candidate = None;
                    self.attach(world, Phase::Restore, now);
                } else if self
                    .checked_script
                    .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(2))
                {
                    self.checked_script = Some(now);
                    self.commands.push(NetCommand::FetchItems {
                        items: vec![self.item],
                        owner: world.agent_id,
                    });
                }
            }
            _ => {}
        }
    }
    fn timeout_message(&self) -> String {
        let stage = self.rejection.map(HandshakeError::message).unwrap_or_else(|| match self.phase {
            Phase::Inventory | Phase::Folder | Phase::Subfolder | Phase::Move | Phase::Copy => aurora_i18n::tr!("bridge-stage-inventory"),
            Phase::Attach | Phase::Restore => aurora_i18n::tr!("bridge-stage-attach"),
            Phase::Listing | Phase::Script => aurora_i18n::tr!("bridge-stage-contents"),
            Phase::Upload => aurora_i18n::tr!("bridge-stage-compile"),
            Phase::Store => aurora_i18n::tr!("bridge-saving"),
            _ => match self.boot {
                Some((false, _)) => aurora_i18n::tr!("bridge-waiting-permissions"),
                Some((true, false)) => aurora_i18n::tr!("bridge-waiting-url"),
                Some((true, true)) => aurora_i18n::tr!("bridge-waiting-handshake"),
                _ => aurora_i18n::tr!("bridge-starting"),
            },
        });
        aurora_i18n::tr!("bridge-timeout-stage", stage = stage.to_owned())
    }
    /// The send key includes the seat state: the script keeps no timer to
    /// notice a sit or stand, so the viewer's command carries the transition
    /// and the script re-reads the simulator's AGENT_SITTING for it (v1.45).
    fn send_mode(&mut self, prefs: &Preferences, seated: bool, now: Instant) {
        if self.error.is_some() && self.last_send.is_some_and(|last| now.duration_since(last) < MODE_RETRY_INTERVAL) {
            return;
        }
        let motion = if self.motion.valid() { self.motion } else { Motion::default() };
        let enabled = prefs.bridge_lock();
        let mode = (enabled, seated, motion, prefs.opencollar_ao, prefs.lockmeister_ao);
        // Release / lock / seat / one-shot action transitions must not sit
        // behind a slow HTTP reply. A higher sequence supersedes the older
        // command on the simulator; its late acknowledgement is ignored by
        // the receive path.
        let supersedes = self.pending.is_some_and(|(_, _, pending)| {
            pending.0 != mode.0
                || pending.1 != mode.1
                || pending.2.mode != motion.mode
                || pending.2.action != motion.action
                || pending.3 != mode.3
                || pending.4 != mode.4
        });
        if supersedes {
            self.pending = None;
        }
        let interval = Duration::from_millis(500);
        if self.pending.is_some()
            || (!supersedes
                && ((self
                    .last_send
                    .is_some_and(|last| now.duration_since(last) < Duration::from_millis(500))
                    && self.sent.is_some_and(|last| {
                        last.0 == mode.0
                            && last.1 == mode.1
                            && last.2.mode == mode.2.mode
                            && last.2.action == motion.action
                            && last.3 == mode.3
                            && last.4 == mode.4
                    }))
                    || (self.sent == Some(mode)
                        && (motion.mode == 0 || self.last_send.is_some_and(|last| now.duration_since(last) < interval)))))
        {
            return;
        }
        self.queue_mode(prefs, enabled, seated, motion, now);
    }

    fn queue_mode(&mut self, prefs: &Preferences, enabled: bool, seated: bool, motion: Motion, now: Instant) {
        let Some(endpoint) = self.endpoint.clone() else { return };
        self.sequence = self.sequence.saturating_add(1);
        if enabled {
            self.lock_delivery = LockDelivery::LockSent;
        } else if !matches!(self.lock_delivery, LockDelivery::Idle) {
            self.lock_delivery = LockDelivery::Releasing;
        }
        let request = Uuid::new_v4();
        let mode = (enabled, seated, motion, prefs.opencollar_ao, prefs.lockmeister_ao);
        self.pending = Some((request, self.sequence, mode));
        self.last_send = Some(now);
        if self.reported_ao != Some((prefs.opencollar_ao, prefs.lockmeister_ao)) {
            self.reported_ao = Some((prefs.opencollar_ao, prefs.lockmeister_ao));
            log::info!(
                "Aurora bridge: AO control OpenCollar={} LockMeister={}",
                prefs.opencollar_ao,
                prefs.lockmeister_ao
            );
        }
        self.commands.push(NetCommand::Bridge {
            request,
            command: Command {
                endpoint,
                sequence: self.sequence,
                enabled,
                relock: true,
                motion,
                opencollar: prefs.opencollar_ao,
                lockmeister: prefs.lockmeister_ao,
            },
        });
    }
    /// Return true only for events consumed by this bridge. Never show an
    /// Aurora handshake, token, endpoint or script's raw protocol in chat.
    pub fn event(&mut self, world: &mut World, event: &NetEvent, now: Instant) -> bool {
        if self.disabled {
            // Hide a still-worn bridge's messages until its detach lands, as
            // FSLSLBridge::lslToViewer does while UseLSLBridge is off.
            return match event {
                NetEvent::Chat(chat) => {
                    chat.source_type == ChatSourceType::Object
                        && chat.chat_type == ChatType::OwnerSay
                        && PRIVATE_TAGS.iter().any(|tag| chat.message.starts_with(tag))
                }
                NetEvent::BridgeReply { .. } => true,
                _ => false,
            };
        }
        match event {
            NetEvent::Chat(chat)
                if chat.source_type == ChatSourceType::Object
                    && chat.chat_type == ChatType::OwnerSay
                    && PRIVATE_TAGS.iter().any(|tag| chat.message.starts_with(tag)) =>
            {
                if chat.owner_id == world.agent_id && chat.message.len() <= 1200 {
                    if chat.message.starts_with("<auroraBridgeQuery>") {
                        // Validated against the exact worn root in update().
                        if query_handshake(&chat.message).is_ok() {
                            self.query_candidate = Some((chat.clone(), now));
                        }
                    } else if chat.message.starts_with("<auroraBridge>") {
                        match handshake(&chat.message) {
                            Ok(_) => self.candidate = Some(chat.clone()),
                            Err(rejection) if chat.source_id == self.object && self.rejection != Some(rejection) => {
                                // A rejected URL is not a stopped script. Only
                                // record the reason, never the private reply.
                                log::warn!("Aurora bridge: rejected response ({rejection:?})");
                                self.rejection = Some(rejection);
                            }
                            Err(_) => {}
                        }
                    } else if chat.source_id == self.object {
                        if chat.message.starts_with("<auroraPose>")
                            && self.available()
                            && world
                                .objects
                                .index_of_uuid(&self.object)
                                .and_then(|i| world.objects.get(i))
                                .is_some_and(|o| Some(o.key.region) == world.main_region)
                        {
                            let mut consent = std::mem::take(&mut world.poser_consent);
                            consent.sync(world, now);
                            consent.receive(world, &chat.message, now);
                            world.poser_consent = consent;
                        }
                        if let Some(flags) = chat
                            .message
                            .strip_prefix("<auroraAOSync>")
                            .and_then(|text| text.strip_suffix("</auroraAOSync>"))
                        {
                            log::info!("Aurora bridge: query AO switches {flags}");
                        }
                        if let Some(event) = chat
                            .message
                            .strip_prefix("<auroraAOEvent>")
                            .and_then(|text| text.strip_suffix("</auroraAOEvent>"))
                        {
                            log::info!("Aurora bridge: AO control event {event}");
                        }
                        if let Some(state) = scripted_ao_tag(&chat.message) {
                            log::info!("Aurora bridge: scripted AO {state:?}");
                        }
                        if let Some(boot) = boot_status(&chat.message, self.folder)
                            && world
                                .worn_attachment(&self.item)
                                .and_then(|i| world.objects.get(i))
                                .is_some_and(|object| object.full_id == chat.source_id && Some(object.key.region) == world.main_region)
                        {
                            if self.boot != Some(boot) {
                                log::info!("Aurora bridge: script status permissions={} url={}", boot.0, boot.1);
                            }
                            self.boot = Some(boot);
                        }
                        if let Some(ack) = chat
                            .message
                            .strip_prefix("<auroraMoveLock>")
                            .and_then(|s| s.strip_suffix("</auroraMoveLock>"))
                            .and_then(Ack::parse)
                            && ack.sequence == self.sequence
                            && self.ready()
                        {
                            self.acknowledge(ack);
                        }
                        if chat.message == "<auroraBridgeError>url</auroraBridgeError>" {
                            self.error = Some(aurora_i18n::tr!("bridge-url-unavailable").into());
                        }
                    }
                }
                true
            }
            NetEvent::InventoryEdited { request, result } if self.mutation == Some(*request) => {
                match result {
                    Ok(reply) => {
                        world.inventory.apply(reply.contents.clone());
                        world.inventory.created_folders(reply.folders.clone());
                        if !reply.copies.is_empty() {
                            self.commands.push(NetCommand::FinishInventoryCopies {
                                request: *request,
                                reply: reply.clone(),
                            });
                        } else {
                            self.mutation = None;
                        }
                    }
                    Err(_) => {
                        self.mutation = None;
                        self.fail(aurora_i18n::tr!("bridge-inventory-failed").into());
                    }
                }
                true
            }
            NetEvent::TaskInventory { object, result, .. }
                if *object == self.object && matches!(self.phase, Phase::Listing | Phase::Script) =>
            {
                let Ok(items) = result else {
                    self.fail(aurora_i18n::tr!("bridge-script-failed").into());
                    return true;
                };
                let Some(root) = world.objects.index_of_uuid(object).and_then(|i| world.objects.get(i)) else {
                    return true;
                };
                let find = |name: &str| items.iter().find(|i| i.asset_type == 10 && i.name == name).map(|i| i.item_id);
                if let Some(retired) = find(RETIRED_IK_NAME) {
                    self.commands.push(NetCommand::Build(BuildCmd::RemoveTaskInventory {
                        handle: root.key.region,
                        local_id: root.key.local_id,
                        item_id: retired,
                    }));
                }
                if let (Some(script), Some(query)) = (find(NAME), find(QUERY_NAME)) {
                    self.script = script;
                    self.query_script = query;
                    if self.phase == Phase::Listing && !self.force_update {
                        self.enter(Phase::Verify, now);
                        return true;
                    }
                    self.candidate = None;
                    self.query_candidate = None;
                    // Keep the update intent until every upload is confirmed;
                    // a circuit change during compilation must finish it.
                    self.force_update = true;
                    let folder = self.folder.to_string();
                    let mut upload = |item: Uuid, source: &str| {
                        let request = Uuid::new_v4();
                        self.commands.push(factory::save_script(
                            request,
                            root.key.region,
                            *object,
                            item,
                            source.replace("__FOLDER__", &folder),
                        ));
                        request
                    };
                    let controller = upload(script, SOURCE);
                    let query = upload(query, QUERY_SOURCE);
                    self.upload = Some(controller);
                    self.query_upload = Some(query);
                    self.enter(Phase::Upload, now);
                } else if self.phase == Phase::Listing {
                    // A bridge made before the query service gets only the
                    // missing script; the controller keeps its item. RezScript
                    // uses the active group (LLViewerObject::saveScript,
                    // indra/newview/llviewerobject.cpp), even for attachments.
                    for name in [NAME, QUERY_NAME] {
                        if find(name).is_none() {
                            self.commands.push(factory::rez_script(
                                root.key.region,
                                root.key.local_id,
                                *object,
                                world.agent_id,
                                world.groups.active,
                                name,
                                "Aurora's private bridge",
                            ));
                        }
                    }
                    self.enter(Phase::Script, now);
                }
                true
            }
            NetEvent::ScriptSaved { request, result, .. }
                if self.phase == Phase::Upload && [self.upload, self.query_upload].contains(&Some(*request)) =>
            {
                if self.upload == Some(*request) {
                    self.upload = None;
                } else {
                    self.query_upload = None;
                }
                if result.as_ref().is_ok_and(|r| r.compiled) {
                    self.save_pending = true;
                    // An early hello can arrive before the HTTP upload reply.
                    // Keep it; Starting validates it against the exact object.
                    if self.upload.is_none() && self.query_upload.is_none() {
                        self.force_update = false;
                        self.endpoint = None;
                        self.enter(Phase::Starting, now);
                    }
                } else {
                    self.fail(aurora_i18n::tr!("bridge-script-failed").into());
                }
                true
            }
            NetEvent::ScriptRunning {
                object_id,
                item_id,
                running: false,
                ..
            } if *object_id == self.object
                && matches!(self.phase, Phase::Starting | Phase::Handshake | Phase::Verify)
                && ((*item_id == self.script && !self.restarted) || (*item_id == self.query_script && !self.query_restarted)) =>
            {
                if let Some(object) = world.objects.index_of_uuid(&self.object).and_then(|i| world.objects.get(i)) {
                    if *item_id == self.script {
                        self.restarted = true;
                    } else {
                        self.query_restarted = true;
                    }
                    self.commands.push(NetCommand::Build(BuildCmd::SetScriptRunning {
                        handle: object.key.region,
                        object_id: self.object,
                        item_id: *item_id,
                        running: true,
                    }));
                }
                true
            }
            NetEvent::ScriptRunning {
                object_id,
                item_id,
                running: false,
                ..
            } if *object_id == self.object
                && self.phase == Phase::Ready
                && ((*item_id == self.script && self.watch.silent_since.is_some())
                    || (*item_id == self.query_script && self.query_watch.silent_since.is_some())) =>
            {
                // A run-time error halts the script; only a recompile resets it.
                let controller = *item_id == self.script;
                log::warn!(
                    "Aurora bridge: the {} script is not running",
                    if controller { "controller" } else { "query" }
                );
                self.reinstall(world, controller, now);
                true
            }
            NetEvent::BridgeReply { request, result } => {
                if let Some((pending, sequence, mode)) = self.pending
                    && *request == pending
                {
                    self.pending = None;
                    self.watch.heard(result.as_ref().err().map(String::as_str), now);
                    match result {
                        Ok(ack) if ack.sequence == sequence && ack.enabled == mode.0 => {
                            self.acknowledge(*ack);
                            // Use the send time as a conservative lower bound
                            // for the script's motion watchdog, not response time.
                            self.capture_sent = self.last_send;
                            self.sent = Some(mode);
                            self.error = None;
                        }
                        Err(reason) if aurora_net::bridge::gone(reason) => {
                            // The simulator dropped this URL (the agent moved
                            // or the region restarted); the script announces
                            // its new one. Wait for it as after a region change.
                            self.endpoint = None;
                            self.sent = None;
                            self.ack = Ack::default();
                            self.capture_sent = None;
                            self.probe = None;
                            self.enter(Phase::Handshake, now);
                            self.relocated = true;
                        }
                        _ => {
                            self.sent = None;
                            self.ack.locked = false;
                            self.error = Some(match result {
                                Err(reason) if !reason.is_empty() => reason.clone(),
                                _ => aurora_i18n::tr!("bridge-request-failed").into(),
                            });
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }
}

/// The AO state of a worn bridge's `<auroraAO>on|off|standon|standoff</auroraAO>`
/// reply (FSLSLBridge's `<clientAO state=…>`, indra/newview/fslslbridge.cpp).
pub(crate) fn scripted_ao_tag(text: &str) -> Option<ScriptedAo> {
    match text.strip_prefix("<auroraAO>").and_then(|text| text.strip_suffix("</auroraAO>"))? {
        "on" => Some(ScriptedAo::On),
        "off" => Some(ScriptedAo::Off),
        "standon" => Some(ScriptedAo::StandOn),
        "standoff" => Some(ScriptedAo::StandOff),
        _ => None,
    }
}

fn boot_status(text: &str, folder: Uuid) -> Option<(bool, bool)> {
    let fields: Vec<_> = text
        .strip_prefix("<auroraBridgeStatus>")?
        .strip_suffix("</auroraBridgeStatus>")?
        .split('|')
        .collect();
    if fields.len() != 4 || fields[0] != VERSION || fields[1].parse::<Uuid>().ok()? != folder || folder.is_nil() {
        return None;
    }
    let flag = |value| match value {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    Some((flag(fields[2])?, flag(fields[3])?))
}

fn handshake(text: &str) -> Result<(Uuid, Endpoint), HandshakeError> {
    parse_hello(text, "<auroraBridge>", "</auroraBridge>")
}

fn query_handshake(text: &str) -> Result<(Uuid, Endpoint), HandshakeError> {
    parse_hello(text, "<auroraBridgeQuery>", "</auroraBridgeQuery>")
}

fn parse_hello(text: &str, open: &str, close: &str) -> Result<(Uuid, Endpoint), HandshakeError> {
    let body = text
        .strip_prefix(open)
        .and_then(|text| text.strip_suffix(close))
        .ok_or(HandshakeError::Format)?;
    let parts: Vec<_> = body.split('|').collect();
    if parts.len() != 4 {
        return Err(HandshakeError::Format);
    }
    if parts[0] != VERSION {
        return Err(HandshakeError::Version);
    }
    if !aurora_net::bridge::valid_url(parts[2]) {
        return Err(HandshakeError::Endpoint);
    }
    let folder = Uuid::parse_str(parts[1])
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(HandshakeError::Folder)?;
    let token = Uuid::parse_str(parts[3])
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(HandshakeError::Token)?;
    Ok((
        folder,
        Endpoint {
            url: parts[2].into(),
            token,
        },
    ))
}
