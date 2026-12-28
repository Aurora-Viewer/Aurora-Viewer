//! Main-thread bridge between the `aurora-mcp` async server and `App` (`World`,
//! `Scene`, `Camera`, `Settings`, `Poser`, `Build`, and `Renderer`).
//!
//! Enforces a strict `1.5ms` per-frame execution budget so MCP tool traffic
//! never degrades the viewer's frame rate.

use super::*;

#[path = "mcp_bridge/building.rs"]
mod building;
#[path = "mcp_bridge/contents.rs"]
mod contents;
#[path = "mcp_bridge/inventory.rs"]
mod inv_tools;
#[path = "mcp_bridge/offers.rs"]
mod offers;
#[path = "mcp_bridge/perception.rs"]
mod perception;
#[path = "mcp_bridge/social.rs"]
mod social;
use aurora_mcp::{
    AppearanceOperation, BoneTransform, CameraCommand, CaptureBufferType, ChatKind, EventBus, FRAME_BUDGET_MICROS, KNOWN_EVENT_SOURCES,
    LinksetDataStore, LsdOperation, McpError, McpRequestEnvelope, McpServerHandle, PrimTransformSpec, RawCapturedFrame, RollbackAction,
    ViewerRequest, ViewerResponse, create_bridge_channels, spawn_server,
};
use aurora_net::build::{BuildCmd, NewPrim, TransformUpdate, perm};
use aurora_net::land::{AL_ACCESS, AL_BAN, AccessEntry, LandCommand, ParcelUpdate};
use aurora_net::scripts::{ScriptOptions, ScriptTarget};
use glam::{EulerRot, Quat, Vec3};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

/// Hard per-frame budget for draining MCP requests on the main UI thread.
const MCP_FRAME_BUDGET: Duration = Duration::from_micros(FRAME_BUDGET_MICROS);
const MCP_STATUS_SNAPSHOT_INTERVAL: Duration = Duration::from_millis(500);
const MCP_RADAR_POLL_INTERVAL: Duration = Duration::from_millis(250);
const MCP_OBJECT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MCP_VOICE_POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_LSD_STORES: usize = 128;
const MAX_MESH_TEXTURES_CONFIGURED: usize = 256;

fn radar_avatar_animations(
    world: &crate::world::World,
    ids: &crate::world::inventory::asset_ids::AssetIds,
    avatar_id: &Uuid,
) -> Vec<String> {
    world
        .animations
        .get(avatar_id)
        .map(|list| list.iter().map(|a| ids.id(a.id).to_string()).collect())
        .unwrap_or_default()
}

fn script_source_fingerprint(source_code: &str) -> (usize, String) {
    use sha2::Digest;
    let sha256 = sha2::Sha256::digest(source_code.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    (source_code.len(), sha256)
}

fn contains_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    if h.len() < n.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Entry in the serialized COF (Current Outfit Folder) mutation queue.
pub struct QueuedCofMutation {
    pub operation: AppearanceOperation,
    pub lease_id: Option<String>,
    pub reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Active in-flight COF mutation waiting for the viewer's outfit state to settle.
pub struct ActiveCofMutation {
    pub operation: AppearanceOperation,
    pub started_at: Instant,
    pub reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// State machine ensuring COF (Current Outfit Folder) mutations never overlap.
#[derive(Default)]
pub struct CofMutationQueue {
    pub queue: VecDeque<QueuedCofMutation>,
    pub active: Option<ActiveCofMutation>,
}

impl CofMutationQueue {
    pub fn enqueue(
        &mut self,
        operation: AppearanceOperation,
        lease_id: Option<String>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        self.queue.push_back(QueuedCofMutation {
            operation,
            lease_id,
            reply_tx,
        });
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn pending_len(&self) -> usize {
        self.queue.len()
    }
}

/// Pending object rez transaction awaiting simulator `ObjectUpdate` confirmation.
pub struct PendingRezTransaction {
    pub expected_pos: [f32; 3],
    pub name: Option<String>,
    pub known_local_ids: HashSet<u32>,
    pub started_at: Instant,
    pub reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Pending `object_touch` release awaiting `hold_ms` expiry.
struct PendingObjectRelease {
    handle: aurora_net::RegionHandle,
    local_id: u32,
    face: i32,
    uv: [f32; 2],
    st: [f32; 2],
    hold_ms: u64,
    surface: aurora_net::TouchSurface,
    release_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Pending partial physics edit awaiting `GetObjectPhysicsData` confirmation.
struct PendingPhysicsEdit {
    handle: aurora_net::RegionHandle,
    local_id: u32,
    object_uuid: Uuid,
    physics: Option<bool>,
    temporary: Option<bool>,
    phantom: Option<bool>,
    shape_type: Option<u8>,
    density: Option<f32>,
    friction: Option<f32>,
    restitution: Option<f32>,
    gravity_multiplier: Option<f32>,
    animated_mesh: Option<bool>,
    started_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

const MAX_CONCURRENT_DEPTH_CAPTURES: usize = 2;
static DEPTH_CAPTURE_IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct DepthCaptureSlot;

impl DepthCaptureSlot {
    fn try_acquire() -> Option<Self> {
        let mut cur = DEPTH_CAPTURE_IN_FLIGHT.load(std::sync::atomic::Ordering::Relaxed);
        while cur < MAX_CONCURRENT_DEPTH_CAPTURES {
            match DEPTH_CAPTURE_IN_FLIGHT.compare_exchange_weak(
                cur,
                cur + 1,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => cur = actual,
            }
        }
        None
    }
}

impl Drop for DepthCaptureSlot {
    fn drop(&mut self) {
        DEPTH_CAPTURE_IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Correlates asynchronous simulator object creation (`BuildCmd::Add`) back to the
/// originating MCP `prim_rez_new` request.
#[derive(Default)]
pub struct BuildTransactionManager {
    pub pending_rez: VecDeque<PendingRezTransaction>,
    pub claimed_local_ids: HashSet<u32>,
}

impl BuildTransactionManager {
    pub fn register_rez(
        &mut self,
        expected_pos: [f32; 3],
        name: Option<String>,
        known_local_ids: HashSet<u32>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        self.pending_rez.push_back(PendingRezTransaction {
            expected_pos,
            name,
            known_local_ids,
            started_at: Instant::now(),
            reply_tx,
        });
    }

    /// Checks whether a candidate object matches the oldest pending rez within `0.5m`.
    pub fn try_match_candidate(
        &mut self,
        local_id: u32,
        object_uuid: Uuid,
        pos: [f32; 3],
    ) -> Option<(Option<String>, oneshot::Sender<Result<ViewerResponse, McpError>>)> {
        if self.claimed_local_ids.contains(&local_id) {
            return None;
        }
        let idx = self.pending_rez.iter().position(|tx| {
            if tx.known_local_ids.contains(&local_id) {
                return false;
            }
            let dx = tx.expected_pos[0] - pos[0];
            let dy = tx.expected_pos[1] - pos[1];
            let dz = (tx.expected_pos[2] - pos[2]).abs();
            let xy_dist = (dx * dx + dy * dy).sqrt();
            // Simulators (and DemoSim::build_rez) may offset Z by +scale.z * 0.5 on surface rez.
            xy_dist <= 0.5 && dz <= 2.5
        })?;
        let tx = self.pending_rez.remove(idx)?;
        self.claimed_local_ids.insert(local_id);
        if self.pending_rez.is_empty() {
            self.claimed_local_ids.clear();
        }
        let _ = object_uuid;
        Some((tx.name, tx.reply_tx))
    }
}

/// Pending viewport capture request awaiting the next GPU frame readback.
struct PendingCapture {
    include_ui: bool,
    include_hud: bool,
    dispatched_to_renderer: bool,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Active upload fee budget reservation that is converted into confirmed
/// `session_upload_spent` only as `Imports::spent` advances and released if
/// preparation fails before any paid upload completes.
#[derive(Debug, Clone, Copy)]
struct UploadReservation {
    reserved: i32,
    imports_spent_baseline: i32,
}

/// Pending LSL script source read request.
struct PendingScriptRead {
    local_id: u32,
    object_uuid: Uuid,
    item_id: Uuid,
    script_name: String,
    started_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Pending LSL script compile/save request.
struct PendingScriptCompile {
    local_id: u32,
    object_uuid: Uuid,
    item_id: Uuid,
    script_name: String,
    source_bytes: usize,
    source_sha256: String,
    running: bool,
    started_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// radar_scan_objects waiting for the names of objects in range.
struct PendingRadar {
    max_radius_m: f32,
    root_only: bool,
    name_filter: Option<String>,
    limit: usize,
    missing_uuids: Vec<Uuid>,
    started: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// A take / take_copy waiting for its new inventory item.
struct PendingTake {
    local_id: u32,
    action: String,
    name: String,
    folder: Uuid,
    before: HashSet<Uuid>,
    last_checked_gen: Option<u64>,
    started: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

struct PendingTakeSpec {
    local_id: u32,
    action: String,
    name: String,
    folder: Uuid,
    before: HashSet<Uuid>,
    started: Instant,
}

struct PendingSaveToContents {
    handle: aurora_net::RegionHandle,
    local_id: u32,
    object_uuid: Uuid,
    started: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

struct PendingSaveToContentsSpec {
    handle: aurora_net::RegionHandle,
    local_id: u32,
    object_uuid: Uuid,
    started: Instant,
}

enum TakeOrDerezOutcome {
    Pending(PendingTakeSpec),
    PendingSave(PendingSaveToContentsSpec),
    Immediate(ViewerResponse),
}

fn dispatch_take_or_derez_outcome(
    pending_takes: &mut VecDeque<PendingTake>,
    pending_saves: &mut VecDeque<PendingSaveToContents>,
    outcome: Result<TakeOrDerezOutcome, McpError>,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
) {
    match outcome {
        // a take: answered once the new inventory item exists
        Ok(TakeOrDerezOutcome::Pending(take)) => {
            pending_takes.push_back(PendingTake {
                local_id: take.local_id,
                action: take.action,
                name: take.name,
                folder: take.folder,
                before: take.before,
                last_checked_gen: None,
                started: take.started,
                reply_tx,
            });
        }
        // save back to object contents: waiting for full ObjectProperties (from_task_id)
        Ok(TakeOrDerezOutcome::PendingSave(save)) => {
            pending_saves.push_back(PendingSaveToContents {
                handle: save.handle,
                local_id: save.local_id,
                object_uuid: save.object_uuid,
                started: save.started,
                reply_tx,
            });
        }
        Ok(TakeOrDerezOutcome::Immediate(resp)) => {
            let _ = reply_tx.send(Ok(resp));
        }
        Err(e) => {
            let _ = reply_tx.send(Err(e));
        }
    }
}

/// Pending task inventory fetch for `lsl_inspect_object_scripts`.
struct PendingScriptInspect {
    local_id: u32,
    object_uuid: Uuid,
    started_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Pending asynchronous `RezScript` creation awaiting simulator task inventory update
/// before dispatching `NetCommand::SaveScript`.
struct PendingScriptCreation {
    handle: u64,
    local_id: u32,
    object_uuid: Uuid,
    known_script_ids: HashSet<Uuid>,
    wanted_name: String,
    script_name: String,
    source_code: String,
    source_bytes: usize,
    source_sha256: String,
    compile: aurora_net::scripts::CompileTarget,
    running: bool,
    experience: Uuid,
    started_at: Instant,
    last_requested: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// Matches a newly listed task script against the `RezScript` request's owner
/// and requested name (allowing simulator numeric disambiguation suffixes like
/// `"MyScript 1"`), preventing accidental overwrites of unrelated scripts.
fn matches_created_script(it: &aurora_net::build::TaskItem, me: Uuid, wanted_name: &str) -> bool {
    if it.asset_type != 10 && it.inv_type != 10 {
        return false;
    }
    if !me.is_nil() && (it.owner_id != me || (!it.creator_id.is_nil() && it.creator_id != me)) {
        return false;
    }
    if it.name == wanted_name {
        return true;
    }
    it.name
        .strip_prefix(wanted_name)
        .and_then(|rest| rest.strip_prefix(' '))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()))
}

struct PendingNotecardTaskTarget {
    local_id: u32,
    object_uuid: Uuid,
    known_notecard_ids: HashSet<Uuid>,
}

struct PendingNotecardCreate {
    note_name: String,
    bytes: usize,
    started_at: Instant,
    target_object: Option<PendingNotecardTaskTarget>,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

struct PendingNotecardSave {
    object_local_id: Option<u32>,
    item_id: Uuid,
    name: Option<String>,
    bytes: usize,
    started_at: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

struct PendingNotecardDrop {
    local_id: u32,
    object_uuid: Uuid,
    known_notecard_ids: HashSet<Uuid>,
    agent_item_id: Uuid,
    note_name: String,
    bytes: usize,
    started_at: Instant,
    last_requested: Instant,
    reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
}

/// A walk started through MCP and how it ended.
#[derive(Debug, Clone)]
struct McpWalk {
    op_id: u64,
    target: Vec3,
    stop_distance: f32,
    deadline: Option<Instant>,
    /// arrived, no_progress, timed_out, stopped or interrupted; None while walking.
    outcome: Option<&'static str>,
}

/// Main-thread state for the Model Context Protocol (MCP) bridge.
#[derive(Default)]
pub struct McpBridge {
    /// The MCP camera holds the free camera (`set_free_view`) with this slot id:
    /// release and the lease's rollback end only this matching slot rather than
    /// a newer user-owned or agent-owned free camera.
    camera_free_slot: Option<u64>,
    /// MCP microphone transmission intent bound to the lease that started it,
    /// kept separate from pointer-held `mic_button_held` and human toggle
    /// `mic_on`, and cleared immediately when the lease ends or is taken back.
    pub(super) voice_transmit_lease: Option<String>,
    rx: Option<mpsc::Receiver<McpRequestEnvelope>>,
    server_handle: Option<McpServerHandle>,
    init_checked: bool,
    status_snapshot: Option<Arc<std::sync::RwLock<Value>>>,
    last_status_snapshot: Option<Instant>,
    pub events: Option<Arc<EventBus>>,
    pub policy: Option<Arc<aurora_mcp::McpPolicy>>,
    last_seen_notification_id: u64,
    known_radar_avatars: HashMap<Uuid, String>,
    radar_seeded: bool,
    last_radar_poll: Option<Instant>,
    last_rez_poll: Option<Instant>,
    last_voice_poll: Option<Instant>,
    pub(super) last_offscreen_render: Option<Instant>,
    pub(super) offscreen_render_dt: f32,
    radar_seen_scratch: HashSet<Uuid>,
    last_health: Option<f32>,
    pending_captures: VecDeque<PendingCapture>,
    pub cof_queue: CofMutationQueue,
    pub build_tx_mgr: BuildTransactionManager,
    pending_script_inspects: VecDeque<PendingScriptInspect>,
    pending_script_creations: VecDeque<PendingScriptCreation>,
    pending_contents: VecDeque<contents::PendingContents>,
    pub(crate) mcp_owned_copy_requests: HashSet<Uuid>,
    pub(crate) early_copied_folders: HashMap<Uuid, Result<Uuid, String>>,
    pub(crate) mcp_owned_notecard_requests: HashSet<Uuid>,
    pub(crate) early_notecard_saves: HashMap<Uuid, Result<Uuid, String>>,
    pending_takes: VecDeque<PendingTake>,
    claimed_take_item_ids: HashSet<Uuid>,
    pending_saves: VecDeque<PendingSaveToContents>,
    pending_trash: VecDeque<inv_tools::PendingTrash>,
    pending_radar: VecDeque<PendingRadar>,
    pending_offers: VecDeque<offers::PendingOffer>,
    pending_object_inspects: VecDeque<perception::PendingObjectInspect>,
    pending_map_lookups: VecDeque<perception::PendingMapLookup>,
    pending_searches: VecDeque<perception::PendingSearch>,
    pending_profiles: VecDeque<perception::PendingProfile>,
    pending_media_info: VecDeque<perception::PendingMediaInfo>,
    pending_landmarks: VecDeque<social::PendingLandmark>,
    claimed_landmark_ids: HashSet<Uuid>,
    pending_duplicates: VecDeque<building::PendingDuplicate>,
    claimed_duplicate_ids: HashSet<u32>,
    pending_media_edits: VecDeque<building::PendingMediaEdit>,
    rez_probed_uuids: HashSet<Uuid>,
    pre_lease_local_env: Option<crate::world::eep_env::LocalEnvSnapshot>,
    pending_env_rollback: Option<(Option<crate::world::eep_env::LocalEnvSnapshot>, u8)>,
    pending_folder_creates: VecDeque<inv_tools::PendingFolderCreate>,
    pending_inv_moves: VecDeque<inv_tools::PendingInvMove>,
    pending_inv_renames: VecDeque<inv_tools::PendingInvRename>,
    pending_script_reads: HashMap<Uuid, PendingScriptRead>,
    pending_script_compiles: HashMap<Uuid, PendingScriptCompile>,
    claimed_script_ids: HashSet<Uuid>,
    pending_object_releases: VecDeque<PendingObjectRelease>,
    pending_physics_edits: VecDeque<PendingPhysicsEdit>,
    pending_notecard_creates: HashMap<Uuid, PendingNotecardCreate>,
    pending_notecard_saves: HashMap<Uuid, PendingNotecardSave>,
    pending_notecard_drops: VecDeque<PendingNotecardDrop>,
    lsd_stores: HashMap<Uuid, LinksetDataStore>,
    mcp_poses: HashMap<Uuid, Arc<crate::ik_edit::poser::SubjectPose>>,
    mesh_textures_configured: HashSet<Uuid>,
    local_mesh_auto_reload: bool,
    pub last_voice_speaking: HashMap<Uuid, bool>,
    session_lindens_spent: i32,
    /// L$ spent on uploads through MCP this session (AURORA_MCP_UPLOAD_BUDGET).
    session_upload_spent: i32,
    pending_upload_reservation: Option<UploadReservation>,
    /// The walk an MCP agent started (avatar_walk_to): its deadline and how it ended.
    mcp_walk: Option<McpWalk>,
    /// The operation id of the most recent MCP teleport request awaiting completion.
    active_teleport_op: Option<u64>,
    /// What the RLVa send boundary made of the command `mcp_send` sent.
    pub(crate) last_boundary: Option<crate::world::rlva::Boundary>,
    pub(crate) recording_boundary: bool,
    pub(crate) shutdown_requested: bool,
    pub(crate) shutdown_completed: bool,
}

const MAX_PENDING_PER_QUEUE: usize = 32;
const MAX_MCP_URL_BYTES: usize = 1024;

/// Validates an in-world media/music URL: empty string clears it; non-empty
/// URLs must start with one of `allowed_schemes`, contain no ASCII whitespace
/// or control characters, and fit within [`MAX_MCP_URL_BYTES`].
pub(super) fn validate_mcp_url(raw: &str, allowed_schemes: &[&str], field: &str) -> Result<String, McpError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > MAX_MCP_URL_BYTES {
        return Err(McpError::InvalidParams(format!(
            "{field} exceeds maximum length of {MAX_MCP_URL_BYTES} bytes"
        )));
    }
    if trimmed.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace()) {
        return Err(McpError::InvalidParams(format!(
            "{field} must not contain whitespace or control characters"
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    if !allowed_schemes.iter().any(|scheme| lower.starts_with(scheme)) {
        return Err(McpError::PermissionDenied(format!(
            "{field} scheme is not permitted; allowed: {}",
            allowed_schemes.join(", ")
        )));
    }
    Ok(trimmed.to_owned())
}

impl McpBridge {
    #[inline]
    pub(super) fn is_active(&self) -> bool {
        self.server_handle.is_some() || self.rx.is_some() || self.events.is_some()
    }

    pub(super) fn is_lease_active(&self, id: &str) -> bool {
        self.server_handle.as_ref().is_some_and(|h| h.leases.is_lease_active(id))
    }

    pub(super) fn voice_transmit_active(&self) -> bool {
        self.voice_transmit_lease.as_deref().is_some_and(|id| self.is_lease_active(id))
    }

    #[inline]
    pub(super) fn has_pending_capture(&self) -> bool {
        !self.pending_captures.is_empty()
    }

    #[inline]
    pub(super) fn mcp_capture_in_flight(&self) -> bool {
        self.pending_captures.front().is_some_and(|p| p.dispatched_to_renderer)
    }

    #[inline]
    pub(super) fn mcp_capture_hud_override(&self) -> Option<bool> {
        self.pending_captures
            .front()
            .filter(|p| p.dispatched_to_renderer)
            .map(|p| p.include_hud)
    }

    pub(super) fn pending_save_uuids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.pending_saves.iter().map(|s| s.object_uuid)
    }

    pub(super) fn shift_walk_target(&mut self, delta: Vec3) {
        if let Some(walk) = &mut self.mcp_walk {
            walk.target += delta;
        }
    }

    fn check_queue_capacity_for(&self, req: &ViewerRequest) -> Result<(), McpError> {
        let queue: Option<(&'static str, usize)> = match req {
            ViewerRequest::ViewportCapture { .. } => Some(("viewport_capture", self.pending_captures.len())),
            ViewerRequest::RadarScanObjects { .. } => Some(("radar_scan_objects", self.pending_radar.len())),
            ViewerRequest::LslInspectObjectScripts { .. } => Some(("lsl_inspect_object_scripts", self.pending_script_inspects.len())),
            ViewerRequest::LslReadScript { .. } => Some(("lsl_read_script", self.pending_script_reads.len())),
            ViewerRequest::LslWriteAndCompile { .. } => Some((
                "lsl_write_and_compile",
                self.pending_script_creations.len().max(self.pending_script_compiles.len()),
            )),
            ViewerRequest::NotecardWrite { .. } => Some((
                "notecard_write",
                self.pending_notecard_creates.len().max(self.pending_notecard_drops.len()),
            )),
            ViewerRequest::ObjectContents { .. }
            | ViewerRequest::ObjectCopyContents { .. }
            | ViewerRequest::TaskItemPermissions { .. }
            | ViewerRequest::ObjectSetPermissions { .. }
            | ViewerRequest::TaskItemRemove { .. }
            | ViewerRequest::TaskItemAdd { .. }
            | ViewerRequest::TaskNotecardWrite { .. } => Some(("object_contents", self.pending_contents.len())),
            ViewerRequest::ObjectTakeOrDerez { .. } => Some(("object_take_or_derez", self.pending_takes.len() + self.pending_saves.len())),
            ViewerRequest::InventoryDelete { .. } => Some(("inventory_delete", self.pending_trash.len())),
            ViewerRequest::InventoryOfferRespond { .. } => Some(("inventory_offer_respond", self.pending_offers.len())),
            ViewerRequest::ObjectInspect { .. } => Some(("object_inspect", self.pending_object_inspects.len())),
            ViewerRequest::MapLookup { .. } => Some(("map_lookup", self.pending_map_lookups.len())),
            ViewerRequest::SearchPeople { .. } | ViewerRequest::SearchPlaces { .. } => Some(("search", self.pending_searches.len())),
            ViewerRequest::AvatarProfile { .. } => Some(("avatar_profile", self.pending_profiles.len())),
            ViewerRequest::MediaInfo { .. } => Some(("media_info", self.pending_media_info.len())),
            ViewerRequest::LandmarkCreate { .. } => Some(("landmark_create", self.pending_landmarks.len())),
            ViewerRequest::PrimDuplicate { .. } => Some(("prim_duplicate", self.pending_duplicates.len())),
            ViewerRequest::PrimSetMedia { .. } => Some(("prim_set_media", self.pending_media_edits.len())),
            ViewerRequest::InventoryCreateFolder { .. } => Some(("inventory_create_folder", self.pending_folder_creates.len())),
            ViewerRequest::InventoryMove { .. } => Some(("inventory_move", self.pending_inv_moves.len())),
            ViewerRequest::InventoryRename { .. } => Some(("inventory_rename", self.pending_inv_renames.len())),
            ViewerRequest::PrimRezNew { .. } => Some(("prim_rez_new", self.build_tx_mgr.pending_rez.len())),
            ViewerRequest::ObjectTouch { .. } => Some(("object_touch", self.pending_object_releases.len())),
            ViewerRequest::PrimSetPhysicsProperties { .. } => Some(("prim_set_physics_properties", self.pending_physics_edits.len())),
            _ => None,
        };
        if let Some((name, len)) = queue
            && len >= MAX_PENDING_PER_QUEUE
        {
            return Err(McpError::RateLimited {
                category: name.to_owned(),
                retry_after_ms: 1000,
                detail: format!("too many in-flight '{name}' requests ({len}/{MAX_PENDING_PER_QUEUE})"),
            });
        }
        Ok(())
    }

    fn clear_session_caches(&mut self, region_only: bool) {
        self.radar_seeded = false;
        self.known_radar_avatars.clear();
        self.last_voice_speaking.clear();
        if !region_only {
            self.lsd_stores.clear();
            self.mesh_textures_configured.clear();
        }
    }

    fn lsd_store_mut(&mut self, root_uuid: Uuid) -> &mut LinksetDataStore {
        if !self.lsd_stores.contains_key(&root_uuid) && self.lsd_stores.len() >= MAX_LSD_STORES {
            self.lsd_stores.clear();
        }
        self.lsd_stores.entry(root_uuid).or_default()
    }

    /// Applies any active MCP poser bone overrides on top of the scene's pose map.
    pub fn apply_poses(&self, poser_map: &mut HashMap<Uuid, Arc<crate::ik_edit::poser::SubjectPose>>) {
        for (subject_id, pose) in &self.mcp_poses {
            poser_map.insert(*subject_id, Arc::clone(pose));
        }
    }

    /// Pushes a viewer event onto the shared [`EventBus`] so per-session
    /// subscribers, SSE streams, and `wait_for_event` callers receive it.
    pub fn push_event(&mut self, source: &str, event_type: &str, payload: Value) {
        if let Some(events) = &self.events {
            events.publish(source, event_type, payload);
        }
    }

    /// Returns the server's active [`aurora_mcp::McpPolicy`] (loaded from config file
    /// + environment overrides), falling back to loading once if uninitialized.
    pub fn effective_policy(&self) -> Arc<aurora_mcp::McpPolicy> {
        self.policy
            .clone()
            .unwrap_or_else(|| Arc::new(aurora_mcp::McpPolicy::from_env_and_file()))
    }
}

impl App {
    /// Initializes the background MCP server if requested via `--mcp` or `AURORA_MCP`.
    pub(super) fn init_mcp_bridge(&mut self) {
        if self.mcp_bridge.init_checked || self.mcp_bridge.server_handle.is_some() {
            return;
        }
        self.mcp_bridge.init_checked = true;
        let cli = crate::cli::get();
        let env_enabled = std::env::var("AURORA_MCP")
            .ok()
            .is_some_and(|v| v != "0" && !v.eq_ignore_ascii_case("false"));
        if !cli.mcp && !env_enabled && cli.mcp_port.is_none() {
            return;
        }

        let (tx, rx) = create_bridge_channels();
        match spawn_server(self.net.runtime(), tx, cli.mcp_port) {
            Ok(handle) => {
                log::info!("MCP server listening on http://{}/mcp", handle.bind_addr);
                *handle.status_snapshot.write().unwrap_or_else(|e| e.into_inner()) = self.build_mcp_status_snapshot(None);
                self.mcp_bridge.last_status_snapshot = Some(Instant::now());
                self.mcp_bridge.status_snapshot = Some(handle.status_snapshot.clone());
                self.mcp_bridge.events = Some(handle.events.clone());
                self.mcp_bridge.policy = Some(handle.policy.clone());
                self.mcp_bridge.rx = Some(rx);
                self.mcp_bridge.server_handle = Some(handle);
            }
            Err(err) => {
                log::error!("Failed to start MCP server: {err}");
            }
        }
    }

    fn current_frame_ms(&self) -> f32 {
        let raw = self
            .perf
            .frame_ms
            .back()
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| Some(self.perf.frames.avg).filter(|v| v.is_finite() && *v > 0.0))
            .unwrap_or_else(|| {
                if self.perf.fps.is_finite() && self.perf.fps > 0.0 {
                    1000.0 / self.perf.fps
                } else {
                    0.0
                }
            });
        (raw * 100.0).round() / 100.0
    }

    fn build_mcp_status_snapshot(&self, renderer: Option<&Renderer>) -> Value {
        let region_name = if self.in_world() {
            self.world.region_name()
        } else {
            "Offline".to_string()
        };
        let region_info = self
            .world
            .main_region
            .and_then(|h| self.world.regions.get(&h))
            .and_then(|r| r.info.as_ref());
        let is_estate_manager =
            region_info.is_some_and(|i| i.is_estate_manager || i.owner == self.world.agent_id) || self.world.god_level > 0;
        let is_region_owner = region_info.is_some_and(|i| i.owner == self.world.agent_id);
        let region_owner_id = region_info.map(|i| i.owner.to_string());
        let pos = self.world.agent.position;
        let rot = self.world.agent.body_rotation();
        let vel = self.world.agent.velocity;
        let (w, h) = renderer.map_or((0, 0), |r| r.size());
        let fps = if self.perf.fps.is_finite() {
            (self.perf.fps * 10.0).round() / 10.0
        } else {
            0.0
        };
        json!({
            "connected": self.in_world(),
            "headless": crate::cli::get().headless,
            "offscreen_gpu": crate::cli::get().offscreen_gpu,
            "screen": format!("{:?}", self.screen),
            "login_state": {
                "error": self.login_form.error.as_deref(),
                "busy": self.login_form.busy,
                "show_mfa": self.login_form.show_mfa,
                "progress": self.login_progress.as_ref().map(|(msg, frac)| json!({ "stage": msg, "fraction": frac })),
            },
            "demo_mode": self.demo,
            "agent_id": self.world.agent_id.to_string(),
            "display_name": self.world.social.display_name_of(&self.world.agent_id),
            "region_name": region_name,
            "is_estate_manager": is_estate_manager,
            "is_region_owner": is_region_owner,
            "region_owner_id": region_owner_id,
            "can_manage_estate": is_estate_manager,
            "parcel_name": self.world.parcel_name,
            "position": [pos.x, pos.y, pos.z],
            "rotation_quat": [rot.x, rot.y, rot.z, rot.w],
            "velocity": [vel.x, vel.y, vel.z],
            "flying": self.world.agent.flying,
            "sitting": self.world.agent.is_sitting(),
            "ground_sit": self.world.agent.ground_sit,
            "health": self.world.health,
            "balance": self.world.balance,
            "fps": fps,
            "frame_ms": self.current_frame_ms(),
            "viewport": [w, h],
            "draw_distance": self.settings.draw_distance,
            "rlva_enabled": self.settings.rlva_enabled,
        })
    }

    /// Observes incoming `NetEvent`s for MCP script reads/compiles and event subscriptions.
    pub(super) fn mcp_observe_event(&mut self, ev: &NetEvent) {
        if !self.mcp_bridge.is_active() {
            return;
        }
        match ev {
            NetEvent::Chat(msg) => {
                let chat_payload = json!({
                    "from_name": msg.from_name,
                    "source_id": msg.source_id.to_string(),
                    "owner_id": msg.owner_id.to_string(),
                    "chat_type": format!("{:?}", msg.chat_type),
                    "source_type": format!("{:?}", msg.source_type),
                    "message": msg.message,
                    "position": [msg.position.x, msg.position.y, msg.position.z],
                });
                if msg.chat_type == aurora_net::ChatType::Debug {
                    self.mcp_bridge.push_event("chat", "ChatFromSimulator", chat_payload.clone());
                    self.mcp_bridge.push_event("script", "ScriptError", chat_payload);
                } else {
                    self.mcp_bridge.push_event("chat", "ChatFromSimulator", chat_payload);
                }
            }
            NetEvent::InstantMessage(im) => {
                self.mcp_bridge.push_event(
                    "im",
                    "InstantMessage",
                    json!({
                        "from_agent_id": im.from_agent_id.to_string(),
                        "from_name": im.from_name,
                        "message": im.message,
                        "dialog": im.dialog,
                        "session_id": im.session_id.to_string(),
                    }),
                );
            }
            NetEvent::TeleportStarted { flags } => {
                self.mcp_bridge.push_event(
                    "teleport",
                    "TeleportStarted",
                    json!({ "flags": flags, "op_id": self.mcp_bridge.active_teleport_op }),
                );
            }
            NetEvent::TeleportProgress { message, flags } => {
                self.mcp_bridge
                    .push_event("teleport", "TeleportProgress", json!({ "message": message, "flags": flags }));
            }
            NetEvent::AgentMovementComplete { handle, position, .. } => {
                let region_name = self
                    .world
                    .regions
                    .get(handle)
                    .and_then(|r| r.info.as_ref())
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| self.world.region_name());
                let mut payload = json!({
                    "handle": handle,
                    "region_name": region_name,
                    "position": [position.x, position.y, position.z],
                });
                // Attach op_id only when a real teleport is finishing so incidental
                // region crossings never satisfy a pending teleport wait.
                if self.world.teleporting
                    && let Some(op_id) = self.mcp_bridge.active_teleport_op.take()
                {
                    payload["op_id"] = json!(op_id);
                }
                self.mcp_bridge.push_event("teleport", "AgentMovementComplete", payload);
            }
            NetEvent::TeleportFailed { reason, code, region } => {
                let op_id = self.mcp_bridge.active_teleport_op.take();
                self.mcp_bridge.push_event(
                    "teleport",
                    "TeleportFailed",
                    json!({
                        "reason": reason,
                        "code": code,
                        "region": region,
                        "op_id": op_id,
                    }),
                );
            }
            NetEvent::TeleportAccessBlocked(blocked) => {
                let op_id = self.mcp_bridge.active_teleport_op.take();
                self.mcp_bridge.push_event(
                    "teleport",
                    "TeleportAccessBlocked",
                    json!({
                        "code": blocked.code,
                        "region_access": blocked.region_access,
                        "op_id": op_id,
                    }),
                );
            }
            NetEvent::MainRegionChanged { handle } => {
                self.flush_mcp_object_releases();
                self.mcp_bridge.clear_session_caches(true);
                let region_name = self
                    .world
                    .regions
                    .get(handle)
                    .and_then(|r| r.info.as_ref())
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| self.world.region_name());
                self.mcp_bridge.push_event(
                    "region",
                    "MainRegionChanged",
                    json!({
                        "handle": handle,
                        "region_name": region_name,
                    }),
                );
            }
            NetEvent::RegionRestart(notice) => {
                self.mcp_bridge.push_event(
                    "region",
                    "RegionRestart",
                    json!({
                        "seconds": notice.seconds,
                        "region": notice.region,
                        "opensim": notice.opensim,
                    }),
                );
            }
            NetEvent::RegionRestartCancelled => {
                self.mcp_bridge.push_event("region", "RegionRestartCancelled", json!({}));
            }
            NetEvent::Disconnected { reason, lost } => {
                self.flush_mcp_object_releases();
                self.mcp_bridge.clear_session_caches(false);
                self.mcp_bridge.push_event(
                    "region",
                    "Disconnected",
                    json!({
                        "reason": reason,
                        "lost": lost,
                    }),
                );
            }
            NetEvent::LoggedOut => {
                self.flush_mcp_object_releases();
                self.mcp_bridge.clear_session_caches(false);
                self.mcp_bridge.push_event("region", "LoggedOut", json!({}));
            }
            NetEvent::Alert { message } => {
                self.mcp_bridge.push_event("region", "Alert", json!({ "message": message }));
            }
            NetEvent::MeanCollisions(list) if !list.is_empty() => {
                let items: Vec<Value> = list
                    .iter()
                    .map(|c| {
                        json!({
                            "perp": c.perp.to_string(),
                            "time": c.time,
                            "magnitude": c.magnitude,
                            "kind": c.kind,
                        })
                    })
                    .collect();
                self.mcp_bridge
                    .push_event("collision", "MeanCollisions", json!({ "collisions": items }));
            }
            NetEvent::Health(h) => {
                if let Some(prev) = self.mcp_bridge.last_health
                    && (prev - *h).abs() > 0.01
                {
                    self.mcp_bridge.push_event(
                        "collision",
                        "HealthChanged",
                        json!({
                            "previous": prev,
                            "health": *h,
                        }),
                    );
                }
                self.mcp_bridge.last_health = Some(*h);
            }
            NetEvent::ScriptLoaded { request, target, result } => {
                let pending = self
                    .mcp_bridge
                    .pending_script_reads
                    .remove(request)
                    .or_else(|| self.mcp_bridge.pending_script_reads.remove(&target.item));
                if let Some(pending) = pending {
                    let resp = match result {
                        Ok(text) => Ok(ViewerResponse::Json(json!({
                            "object_local_id": pending.local_id,
                            "object_uuid": pending.object_uuid.to_string(),
                            "script_item_id": pending.item_id.to_string(),
                            "script_name": pending.script_name,
                            "source_code": text,
                        }))),
                        Err(err) => Err(McpError::Internal(format!(
                            "Failed to load script '{}': {err}",
                            pending.script_name
                        ))),
                    };
                    let _ = pending.reply_tx.send(resp);
                }
            }
            NetEvent::ScriptSaved { request, target, result } => {
                if self.mcp_bridge.events.is_some() {
                    let (compiled, errors) = match result {
                        Ok(saved) => (saved.compiled, saved.errors.clone()),
                        Err(err) => (false, vec![err.clone()]),
                    };
                    self.mcp_bridge.push_event(
                        "script",
                        "ScriptSaved",
                        json!({
                            "object_uuid": target.object.to_string(),
                            "item_id": target.item.to_string(),
                            "compiled": compiled,
                            "errors": errors,
                        }),
                    );
                }
                let pending = self
                    .mcp_bridge
                    .pending_script_compiles
                    .remove(request)
                    .or_else(|| self.mcp_bridge.pending_script_compiles.remove(&target.item));
                if let Some(pending) = pending {
                    if let Ok(saved) = result {
                        if let Some(inv) = self.build.contents.objects.get_mut(&pending.object_uuid)
                            && let Some(item) = inv.items.iter_mut().find(|it| it.item_id == pending.item_id)
                        {
                            item.asset_id = saved.asset;
                        }
                        if let Some(idx) = self.world.objects.index_of_uuid(&pending.object_uuid) {
                            let wanted_name = pending.script_name.trim();
                            // the exact name even when it did not compile: a broken
                            // script must be found by its name, not as "New Script"
                            if !wanted_name.is_empty() {
                                let needs_rename = self
                                    .build
                                    .contents
                                    .objects
                                    .get(&pending.object_uuid)
                                    .and_then(|inv| inv.items.iter().find(|it| it.item_id == pending.item_id))
                                    .is_some_and(|it| it.name != wanted_name);
                                if needs_rename {
                                    self.build.rename_item(&self.world, idx, pending.item_id, wanted_name);
                                }
                            }
                            let handle = self.world.objects.get(idx).map(|o| o.key.region).unwrap_or_default();
                            // forget what was known: only the simulator's ScriptRunning
                            // reply (asked for below) may say whether it runs and what
                            // it was compiled to
                            self.build.contents.running.remove(&(pending.object_uuid, pending.item_id));
                            if saved.compiled {
                                self.send(NetCommand::Build(BuildCmd::SetScriptRunning {
                                    handle,
                                    object_id: pending.object_uuid,
                                    item_id: pending.item_id,
                                    running: pending.running,
                                }));
                            }
                            self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                                handle,
                                object_id: pending.object_uuid,
                                item_id: pending.item_id,
                            }));
                            self.flush_build();
                        }
                    }
                    let resp = match result {
                        Ok(saved) => {
                            let asset_ids = crate::world::inventory::asset_ids::AssetIds::of(&self.world);
                            Ok(ViewerResponse::Json(json!({
                                "compiled": saved.compiled,
                                "object_local_id": pending.local_id,
                                "object_uuid": pending.object_uuid.to_string(),
                                "script_item_id": pending.item_id.to_string(),
                                "script_name": pending.script_name,
                                "asset_id": asset_ids.id(saved.asset).to_string(),
                                "source_bytes": pending.source_bytes,
                                "source_sha256": pending.source_sha256,
                                "errors": saved.errors,
                            })))
                        }
                        Err(err) => Ok(ViewerResponse::Json(json!({
                            "compiled": false,
                            "object_local_id": pending.local_id,
                            "object_uuid": pending.object_uuid.to_string(),
                            "script_item_id": pending.item_id.to_string(),
                            "script_name": pending.script_name,
                            "errors": [err],
                        }))),
                    };
                    // a saved script: answer once a fresh listing shows it under its name
                    // (the next tool may look for it by name straight away)
                    match resp {
                        Ok(ViewerResponse::Json(json)) if json.get("asset_id").is_some() => {
                            self.verify_script_listed(
                                pending.object_uuid,
                                pending.local_id,
                                pending.item_id,
                                pending.script_name.clone(),
                                json,
                                pending.reply_tx,
                            );
                        }
                        other => {
                            let _ = pending.reply_tx.send(other);
                        }
                    }
                }
            }
            NetEvent::InventoryContentSaved { request, result, .. } => {
                if let Some(pending) = self.mcp_bridge.pending_notecard_creates.remove(request) {
                    match result {
                        Ok(inv_item) => {
                            if let Some(target) = pending.target_object {
                                let Some(idx) = self.world.objects.index_of_uuid(&target.object_uuid) else {
                                    let _ = pending.reply_tx.send(Err(McpError::InvalidParams(format!(
                                        "Object with local_id {} not found in region",
                                        target.local_id
                                    ))));
                                    return;
                                };
                                let Some(drop) = crate::build::contents_drop::item_drop(&self.world, idx, inv_item, false) else {
                                    let _ = pending.reply_tx.send(Err(McpError::PermissionDenied(
                                        "Target object does not accept dropped notecards".into(),
                                    )));
                                    return;
                                };
                                self.send(NetCommand::Build(drop.command));
                                self.build.contents_changed(target.object_uuid);
                                self.build.request_contents(&self.world, idx, true);
                                self.flush_build();
                                self.mcp_bridge.pending_notecard_drops.push_back(PendingNotecardDrop {
                                    local_id: target.local_id,
                                    object_uuid: target.object_uuid,
                                    known_notecard_ids: target.known_notecard_ids,
                                    agent_item_id: inv_item.id,
                                    note_name: pending.note_name,
                                    bytes: pending.bytes,
                                    started_at: pending.started_at,
                                    last_requested: Instant::now(),
                                    reply_tx: pending.reply_tx,
                                });
                            } else {
                                let _ = pending.reply_tx.send(Ok(ViewerResponse::Json(json!({
                                    "ok": true,
                                    "created": true,
                                    "item_id": inv_item.id.to_string(),
                                    "folder_id": inv_item.parent.to_string(),
                                    "name": inv_item.name,
                                    "bytes": pending.bytes,
                                }))));
                            }
                        }
                        Err(err) => {
                            let _ = pending
                                .reply_tx
                                .send(Err(McpError::Internal(format!("Failed to create notecard: {err}"))));
                        }
                    }
                } else if let Some(pending) = self.mcp_bridge.pending_notecard_saves.remove(request) {
                    match result {
                        Ok(inv_item) => {
                            let _ = pending.reply_tx.send(Ok(ViewerResponse::Json(json!({
                                "ok": true,
                                "created": false,
                                "item_id": pending.item_id.to_string(),
                                "name": pending.name.unwrap_or_else(|| inv_item.name.clone()),
                                "bytes": pending.bytes,
                            }))));
                        }
                        Err(err) => {
                            let _ = pending
                                .reply_tx
                                .send(Err(McpError::Internal(format!("Failed to save notecard: {err}"))));
                        }
                    }
                } else {
                    self.mcp_on_contents_notecard_saved(*request, result.as_ref().map(|it| it.id).map_err(Clone::clone));
                }
            }
            NetEvent::TaskNotecardSaved { request, result, .. } => {
                if let Some(pending) = self.mcp_bridge.pending_notecard_saves.remove(request) {
                    match result {
                        Ok(_) => {
                            let _ = pending.reply_tx.send(Ok(ViewerResponse::Json(json!({
                                "ok": true,
                                "created": false,
                                "object_local_id": pending.object_local_id,
                                "item_id": pending.item_id.to_string(),
                                "bytes": pending.bytes,
                            }))));
                        }
                        Err(err) => {
                            let _ = pending
                                .reply_tx
                                .send(Err(McpError::Internal(format!("Failed to save task notecard: {err}"))));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Intercepts completed GPU frame captures owned by MCP.
    pub(super) fn mcp_on_captured(&mut self, renderer: &mut Renderer) {
        if self.scene_capture_pending
            || self.inventory_images.capturing.is_some()
            || self.report_abuse.capture_pending
            || self.inventory_images.auto_capture_pending
        {
            return;
        }
        if let Some(front) = self.mcp_bridge.pending_captures.front()
            && front.dispatched_to_renderer
            && renderer.captured.is_some()
            && let Some((width, height, rgba_bytes)) = renderer.captured.take()
            && let Some(pending) = self.mcp_bridge.pending_captures.pop_front()
        {
            let frame = RawCapturedFrame {
                width,
                height,
                buffer_type: CaptureBufferType::ColorRgb,
                rgba_bytes,
                near_clip: self.camera.near,
                far_clip: self.settings.draw_distance,
                camera_position: [self.camera.position.x, self.camera.position.y, self.camera.position.z],
                camera_focus: [self.camera.target.x, self.camera.target.y, self.camera.target.z],
                in_demo_mode: self.demo,
            };
            let _ = pending.reply_tx.send(Ok(ViewerResponse::FrameCaptured(frame)));
        }
    }

    /// Drains queued MCP requests and progresses multi-frame state machines within `1.5ms`.
    pub(super) fn update_mcp_bridge(&mut self, mut renderer: Option<&mut Renderer>) {
        self.init_mcp_bridge();
        if !self.mcp_bridge.is_active() {
            return;
        }
        // Automatically expire timed-out leases and restore temporary viewer
        // overrides even when no further MCP requests arrive.
        if let Some(leases) = self.mcp_bridge.server_handle.as_ref().map(|h| h.leases.clone()) {
            let (_expired, rollbacks) = leases.drain_expired_and_pending_rollbacks();
            if !rollbacks.is_empty() {
                self.mcp_apply_rollbacks(rollbacks);
            }
        }
        // Retry any environment rollback previously refused by an active RLVa @setenv lock.
        if !self.world.eep.rlva_locked
            && let Some((saved_local, time_of_day)) = self.mcp_bridge.pending_env_rollback.take()
        {
            self.apply_env_rollback_snapshot(saved_local, time_of_day);
        }
        let start = Instant::now();

        if let Some(snapshot) = &self.mcp_bridge.status_snapshot
            && self
                .mcp_bridge
                .last_status_snapshot
                .is_none_or(|t| start.saturating_duration_since(t) >= MCP_STATUS_SNAPSHOT_INTERVAL)
        {
            *snapshot.write().unwrap_or_else(|e| e.into_inner()) = self.build_mcp_status_snapshot(renderer.as_deref());
            self.mcp_bridge.last_status_snapshot = Some(start);
        }

        self.progress_mcp_state_machines(renderer.as_deref_mut());

        let mut processed_any = false;
        while !processed_any || start.elapsed() < MCP_FRAME_BUDGET {
            let Some(rx) = self.mcp_bridge.rx.as_mut() else {
                break;
            };
            let Ok(envelope) = rx.try_recv() else {
                break;
            };
            self.handle_mcp_envelope(envelope, renderer.as_deref_mut());
            processed_any = true;
        }

        if let Some(r) = renderer {
            self.progress_mcp_captures(r);
        }
    }

    fn progress_mcp_captures(&mut self, renderer: &mut Renderer) {
        if renderer.capture_request
            || renderer.capture_scene
            || renderer.captured.is_some()
            || renderer.film_request.is_some()
            || self.inventory_images.capturing.is_some()
            || self.inventory_images.staged
            || self.inventory_images.auto_capture_pending
            || self.scene_capture_pending
            || self.report_abuse.capture_pending
        {
            return;
        }

        if let Some(front) = self.mcp_bridge.pending_captures.front_mut()
            && !front.dispatched_to_renderer
        {
            front.dispatched_to_renderer = true;
            if front.include_ui {
                renderer.capture_request = true;
            } else {
                renderer.capture_scene = true;
            }
        }
    }

    /// Releases stale MCP capture dispatch flags when the GPU renderer is
    /// replaced during device recovery so captures redispatch cleanly and
    /// never block Director film frames or abuse-report screenshots.
    pub(super) fn mcp_captures_gpu_lost(&mut self) {
        for pending in &mut self.mcp_bridge.pending_captures {
            pending.dispatched_to_renderer = false;
        }
    }

    /// Per-frame HUD visibility override while an MCP viewport capture is
    /// dispatched to the renderer (honors `include_hud` without mutating
    /// `self.settings.show_huds`).
    pub(super) fn mcp_capture_hud_override(&self) -> Option<bool> {
        self.mcp_bridge.mcp_capture_hud_override()
    }

    fn progress_mcp_state_machines(&mut self, renderer: Option<&mut Renderer>) {
        let now = Instant::now();

        // Headless sessions skip the login screen UI, so advance pending auto-login once the credential store answers.
        if !self.in_world() && self.login_form.auto_login.is_some() && !self.login_form.busy {
            self.command_line_login();
        }

        // Headless or pre-World sessions skip `App::show_imports`, so drive pending importer workers here.
        if (renderer.is_none() || !self.in_world()) && (self.imports.pending_files.is_some() || !self.imports.entries.is_empty()) {
            let commands = self
                .imports
                .poll(&self.egui_ctx, &self.scene.jobs, &self.world, &self.settings.inventory);
            for command in commands {
                self.send(command);
            }
        }

        // Convert confirmed paid uploads into `session_upload_spent` and release
        // any unused reservation once the importer finishes or fails before upload.
        if let Some(res) = self.mcp_bridge.pending_upload_reservation.as_mut() {
            let delta = self.imports.spent.saturating_sub(res.imports_spent_baseline).max(0);
            if delta > 0 {
                self.mcp_bridge.session_upload_spent = self.mcp_bridge.session_upload_spent.saturating_add(delta);
                res.reserved = res.reserved.saturating_sub(delta);
                res.imports_spent_baseline = self.imports.spent;
            }
            if !self.imports.busy() {
                self.mcp_bridge.pending_upload_reservation = None;
            }
        }

        // 1. Progress pending PrimRezNew transactions
        if self.mcp_bridge.build_tx_mgr.pending_rez.is_empty() {
            self.mcp_bridge.last_rez_poll = None;
        } else {
            if self
                .mcp_bridge
                .last_rez_poll
                .is_none_or(|t| now.saturating_duration_since(t) >= MCP_OBJECT_POLL_INTERVAL)
            {
                self.mcp_bridge.last_rez_poll = Some(now);
                let mut matched = Vec::new();
                let mut to_probe = Vec::new();
                for (idx, o) in self.world.objects.iter() {
                    if o.is_avatar() || o.parent_id != 0 {
                        continue;
                    }
                    let pos = [o.position.x, o.position.y, o.position.z];
                    if self.mcp_bridge.build_tx_mgr.claimed_local_ids.contains(&o.key.local_id) {
                        continue;
                    }
                    let near_any = self.mcp_bridge.build_tx_mgr.pending_rez.iter().any(|tx| {
                        !tx.known_local_ids.contains(&o.key.local_id)
                            && ((tx.expected_pos[0] - pos[0]).hypot(tx.expected_pos[1] - pos[1]) <= 0.5)
                            && (tx.expected_pos[2] - pos[2]).abs() <= 2.5
                    });
                    if !near_any {
                        continue;
                    }
                    // Verify ownership before claiming and renaming an object so a foreign
                    // prim rezzed nearby cannot be hijacked or renamed.
                    if !self.demo {
                        let owner = self.linkset_owner(idx);
                        if owner.is_nil() {
                            if !self.mcp_bridge.rez_probed_uuids.contains(&o.full_id) {
                                to_probe.push((o.key.region, o.full_id));
                            }
                            continue;
                        }
                        if owner != self.world.agent_id {
                            continue;
                        }
                    }
                    if let Some((name, reply_tx)) = self.mcp_bridge.build_tx_mgr.try_match_candidate(o.key.local_id, o.full_id, pos) {
                        matched.push((o.key.local_id, o.full_id, pos, o.key, name, reply_tx));
                        if self.mcp_bridge.build_tx_mgr.pending_rez.is_empty() {
                            break;
                        }
                    }
                }
                for (region, uid) in to_probe {
                    self.mcp_bridge.rez_probed_uuids.insert(uid);
                    self.send(NetCommand::RequestObjectProperties {
                        handle: region,
                        object: uid,
                    });
                }
                for (local_id, object_uuid, pos, key, name, reply_tx) in matched {
                    let assigned_name = name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Object")
                        .to_string();
                    if assigned_name != "Object" {
                        self.send(NetCommand::Build(BuildCmd::SetName {
                            handle: key.region,
                            local_ids: vec![local_id],
                            name: assigned_name.clone(),
                        }));
                    }
                    let rezzed_payload = json!({
                        "local_id": local_id,
                        "uuid": object_uuid.to_string(),
                        "name": assigned_name,
                        "position": pos,
                    });
                    self.mcp_bridge.push_event("script", "ObjectRezzed", rezzed_payload);
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                        "status": "rezzed",
                        "local_id": local_id,
                        "uuid": object_uuid.to_string(),
                        "name": assigned_name,
                        "position": pos,
                    }))));
                }
            }

            // Expire unconfirmed rez transactions (10 s). Not a failure: the
            // simulator may still carry the rez out (a stuck avatar's rezzes were
            // queued and all landed after a teleport, so retries made copies).
            while let Some(front) = self.mcp_bridge.build_tx_mgr.pending_rez.front() {
                if now.duration_since(front.started_at) > Duration::from_secs(10) {
                    if let Some(expired) = self.mcp_bridge.build_tx_mgr.pending_rez.pop_front() {
                        let _ = expired.reply_tx.send(Err(McpError::Internal(
                            "not confirmed within 10 s, which is NOT a failure: the simulator may still rez it. Do not retry: scan with radar_scan_objects in about 10 s. If nothing appears and the avatar does not walk either, the region has stopped acting on this avatar: a short teleport (nav_move_and_teleport) clears it, then try once more.".into(),
                        )));
                    }
                } else {
                    break;
                }
            }
            if self.mcp_bridge.build_tx_mgr.pending_rez.is_empty() {
                self.mcp_bridge.build_tx_mgr.claimed_local_ids.clear();
                self.mcp_bridge.rez_probed_uuids.clear();
            }
        }

        // 2. Progress pending task inventory script inspections
        let mut remaining_inspects = VecDeque::new();
        while let Some(inspect) = self.mcp_bridge.pending_script_inspects.pop_front() {
            let loaded = self
                .build
                .contents
                .objects
                .get(&inspect.object_uuid)
                .is_some_and(|inv| !inv.loading);
            if loaded {
                let resp = self.build_script_inspect_json(inspect.local_id, inspect.object_uuid);
                let _ = inspect.reply_tx.send(resp);
            } else if now.duration_since(inspect.started_at) > Duration::from_secs(3) {
                let _ = inspect.reply_tx.send(Err(McpError::Timeout(3000)));
            } else {
                remaining_inspects.push_back(inspect);
            }
        }
        self.mcp_bridge.pending_script_inspects = remaining_inspects;

        // 2a. Object contents requests (mcp_bridge/contents.rs)
        self.poll_mcp_contents();
        self.poll_mcp_inventory_delete();
        self.poll_mcp_offers();
        let scans = std::mem::take(&mut self.mcp_bridge.pending_radar);
        for scan in scans {
            let all_named = scan
                .missing_uuids
                .iter()
                .all(|id| self.build.props.get(id).is_some_and(|p| !p.name.is_empty()));
            if all_named || now.duration_since(scan.started) > Duration::from_millis(2500) {
                let (json, _) = self.mcp_radar_objects_quiet(scan.max_radius_m, scan.root_only, scan.name_filter, scan.limit);
                let _ = scan.reply_tx.send(Ok(ViewerResponse::Json(json)));
            } else {
                self.mcp_bridge.pending_radar.push_back(scan);
            }
        }

        // 2a'. Takes waiting for their inventory item
        let takes = std::mem::take(&mut self.mcp_bridge.pending_takes);
        for mut take in takes {
            if now.duration_since(take.started) > Duration::from_secs(15) {
                let _ = take.reply_tx.send(Err(McpError::Internal(format!(
                    "timed out: '{}' was sent to inventory but no new item appeared in folder {}",
                    take.name, take.folder
                ))));
                continue;
            }
            let inv_gen = self.world.inventory.generation;
            if take.last_checked_gen == Some(inv_gen) {
                self.mcp_bridge.pending_takes.push_back(take);
                continue;
            }
            take.last_checked_gen = Some(inv_gen);
            let inv = &self.world.inventory;
            let made = if let Some(folder) = inv
                .folders
                .get(&take.folder)
                .filter(|f| f.state == crate::world::inventory::FetchState::Fetched)
            {
                folder
                    .items
                    .iter()
                    .filter_map(|id| inv.items.get(id))
                    .find(|it| {
                        it.parent == take.folder
                            && it.name == take.name
                            && !take.before.contains(&it.id)
                            && !self.mcp_bridge.claimed_take_item_ids.contains(&it.id)
                    })
                    .map(|it| it.id)
            } else {
                inv.items
                    .values()
                    .find(|it| {
                        it.parent == take.folder
                            && it.name == take.name
                            && !take.before.contains(&it.id)
                            && !self.mcp_bridge.claimed_take_item_ids.contains(&it.id)
                    })
                    .map(|it| it.id)
            };
            if let Some(item_id) = made {
                self.mcp_bridge.claimed_take_item_ids.insert(item_id);
                let _ = take.reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "verified": true,
                    "local_id": take.local_id,
                    "action": take.action,
                    "item_id": item_id.to_string(),
                    "name": take.name,
                    "folder_id": take.folder.to_string(),
                }))));
            } else {
                self.mcp_bridge.pending_takes.push_back(take);
            }
        }
        if self.mcp_bridge.pending_takes.is_empty() {
            self.mcp_bridge.claimed_take_item_ids.clear();
        }

        // 2a''. Save back to object contents waiting for full ObjectProperties (from_task_id)
        let saves = std::mem::take(&mut self.mcp_bridge.pending_saves);
        for save in saves {
            let ready = self.build.props.get(&save.object_uuid).filter(|p| p.full).map(|p| p.from_task_id);
            if let Some(from_task_id) = ready {
                let current = self
                    .world
                    .objects
                    .index_of_uuid(&save.object_uuid)
                    .and_then(|i| self.world.objects.get(i))
                    .map(|o| (o.key.region, o.key.local_id, o.parent_id));
                let (deselect_handle, deselect_local_id) = current.map(|(h, lid, _)| (h, lid)).unwrap_or((save.handle, save.local_id));
                if !self
                    .build
                    .selection
                    .iter()
                    .any(|k| k.region == deselect_handle && k.local_id == deselect_local_id)
                {
                    let _ = self.mcp_send(NetCommand::Build(BuildCmd::Deselect {
                        handle: deselect_handle,
                        local_ids: vec![deselect_local_id],
                    }));
                }
                let Some((current_handle, current_local_id, parent_id)) = current else {
                    let _ = save.reply_tx.send(Err(McpError::InvalidParams(format!(
                        "object {} is no longer present in the region",
                        save.object_uuid
                    ))));
                    continue;
                };
                if parent_id != 0 {
                    let _ = save
                        .reply_tx
                        .send(Err(McpError::InvalidParams("object is no longer an unattached root prim".into())));
                    continue;
                }
                if from_task_id.is_nil() {
                    let _ = save.reply_tx.send(Err(McpError::InvalidParams(
                        "object was not rezzed from another object's contents (from_task_id is nil)".into(),
                    )));
                    continue;
                }
                let res = self.mcp_send(NetCommand::Build(BuildCmd::DeRez {
                    handle: current_handle,
                    local_ids: vec![current_local_id],
                    destination: aurora_net::build::derez::SAVE_INTO_TASK_INVENTORY,
                    destination_id: from_task_id,
                    group_id: self.world.groups.active,
                }));
                match res {
                    Ok(()) => {
                        self.build.contents_changed(from_task_id);
                        let _ = save.reply_tx.send(Ok(ViewerResponse::Json(json!({
                            "ok": true,
                            "local_id": current_local_id,
                            "action": "save_to_object_contents",
                            "destination_object_id": from_task_id.to_string(),
                        }))));
                    }
                    Err(e) => {
                        let _ = save.reply_tx.send(Err(e));
                    }
                }
            } else if now.duration_since(save.started) > Duration::from_secs(5) {
                if !self
                    .build
                    .selection
                    .iter()
                    .any(|k| k.region == save.handle && k.local_id == save.local_id)
                {
                    let _ = self.mcp_send(NetCommand::Build(BuildCmd::Deselect {
                        handle: save.handle,
                        local_ids: vec![save.local_id],
                    }));
                }
                let _ = save.reply_tx.send(Err(McpError::Internal(format!(
                    "timed out waiting for full object properties for local_id {} to resolve from_task_id",
                    save.local_id
                ))));
            } else {
                self.mcp_bridge.pending_saves.push_back(save);
            }
        }

        // 2b. Progress pending async RezScript creations awaiting task inventory
        let mut remaining_creations = VecDeque::new();
        let me = self.world.agent_id;
        while let Some(mut creation) = self.mcp_bridge.pending_script_creations.pop_front() {
            let candidates: Vec<Uuid> = self
                .build
                .contents
                .objects
                .get(&creation.object_uuid)
                .filter(|inv| !inv.loading)
                .map(|inv| {
                    inv.items
                        .iter()
                        .filter(|it| {
                            matches_created_script(it, me, &creation.wanted_name)
                                && !creation.known_script_ids.contains(&it.item_id)
                                && !self.mcp_bridge.claimed_script_ids.contains(&it.item_id)
                                && !self
                                    .mcp_bridge
                                    .pending_script_compiles
                                    .values()
                                    .any(|c| c.object_uuid == creation.object_uuid && c.item_id == it.item_id)
                        })
                        .map(|it| it.item_id)
                        .collect()
                })
                .unwrap_or_default();
            if candidates.len() > 1 {
                let _ = creation.reply_tx.send(Err(McpError::Internal(format!(
                    "ambiguous script creation: {} newly listed scripts matched '{}'; inspect object scripts and retry with script_item_id",
                    candidates.len(),
                    creation.wanted_name
                ))));
            } else if let Some(&item_id) = candidates.first() {
                self.mcp_bridge.claimed_script_ids.insert(item_id);
                let request = Uuid::new_v4();
                let target = ScriptTarget {
                    object: creation.object_uuid,
                    item: item_id,
                };
                self.mcp_bridge.pending_script_compiles.insert(
                    request,
                    PendingScriptCompile {
                        local_id: creation.local_id,
                        object_uuid: creation.object_uuid,
                        item_id,
                        script_name: creation.script_name,
                        source_bytes: creation.source_bytes,
                        source_sha256: creation.source_sha256,
                        running: creation.running,
                        started_at: now,
                        reply_tx: creation.reply_tx,
                    },
                );
                self.send(NetCommand::SaveScript {
                    request,
                    target,
                    handle: creation.handle,
                    options: ScriptOptions {
                        compile: creation.compile,
                        running: creation.running,
                        experience: creation.experience,
                    },
                    source: creation.source_code,
                });
            } else if now.duration_since(creation.started_at) > Duration::from_secs(12) {
                let _ = creation.reply_tx.send(Err(McpError::Timeout(12000)));
            } else {
                if now.duration_since(creation.last_requested) >= Duration::from_millis(500) {
                    creation.last_requested = now;
                    if let Some(idx) = self.world.objects.index_of_uuid(&creation.object_uuid) {
                        self.build.request_contents(&self.world, idx, true);
                        self.flush_build();
                    }
                }
                remaining_creations.push_back(creation);
            }
        }
        self.mcp_bridge.pending_script_creations = remaining_creations;
        if self.mcp_bridge.pending_script_creations.is_empty() && self.mcp_bridge.pending_script_compiles.is_empty() {
            self.mcp_bridge.claimed_script_ids.clear();
        }

        // 2b'. Complete delayed object_touch releases once hold_ms has elapsed.
        let mut remaining_releases = VecDeque::new();
        while let Some(rel) = self.mcp_bridge.pending_object_releases.pop_front() {
            if now >= rel.release_at {
                let _ = self.mcp_send(NetCommand::ObjectRelease {
                    handle: rel.handle,
                    local_id: rel.local_id,
                    surface: rel.surface,
                });
                let _ = rel.reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "local_id": rel.local_id,
                    "face": rel.face,
                    "uv": rel.uv,
                    "st": rel.st,
                    "hold_ms": rel.hold_ms,
                }))));
            } else {
                remaining_releases.push_back(rel);
            }
        }
        self.mcp_bridge.pending_object_releases = remaining_releases;

        // 2b''. Progress partial physics edits awaiting GetObjectPhysicsData.
        let mut remaining_physics = VecDeque::new();
        while let Some(edit) = self.mcp_bridge.pending_physics_edits.pop_front() {
            let still_matches = self.world.main_region == Some(edit.handle)
                && self
                    .world
                    .objects
                    .index_of_uuid(&edit.object_uuid)
                    .and_then(|i| self.world.objects.get(i))
                    .is_some_and(|o| o.key.region == edit.handle && o.key.local_id == edit.local_id);
            if !still_matches {
                let _ = edit.reply_tx.send(Err(McpError::InvalidParams(format!(
                    "target prim {} (local_id {}) is no longer present in its original region",
                    edit.object_uuid, edit.local_id
                ))));
                continue;
            }
            let need_materials =
                edit.density.is_none() || edit.friction.is_none() || edit.restitution.is_none() || edit.gravity_multiplier.is_none();
            let cached = self.build.physics.get(&edit.object_uuid).copied();
            let materials_ok = !need_materials || self.build.physics_materials_known.contains(&edit.object_uuid);
            if let Some(base) = cached
                && materials_ok
            {
                let res = self.apply_mcp_physics_edit(
                    edit.handle,
                    edit.local_id,
                    edit.physics,
                    edit.temporary,
                    edit.phantom,
                    edit.shape_type,
                    edit.density,
                    edit.friction,
                    edit.restitution,
                    edit.gravity_multiplier,
                    edit.animated_mesh,
                    Some(base),
                );
                let _ = edit.reply_tx.send(res);
            } else if now.duration_since(edit.started_at) > Duration::from_secs(5) {
                let _ = edit.reply_tx.send(Err(McpError::Timeout(5000)));
            } else {
                remaining_physics.push_back(edit);
            }
        }
        self.mcp_bridge.pending_physics_edits = remaining_physics;

        // 2c. Progress pending task notecard drops awaiting task inventory
        let mut remaining_notecard_drops = VecDeque::new();
        while let Some(mut drop_req) = self.mcp_bridge.pending_notecard_drops.pop_front() {
            let found_item = self
                .build
                .contents
                .objects
                .get(&drop_req.object_uuid)
                .filter(|inv| !inv.loading)
                .and_then(|inv| {
                    inv.items
                        .iter()
                        .rfind(|it| {
                            (it.asset_type == 7 || it.inv_type == 7)
                                && !drop_req.known_notecard_ids.contains(&it.item_id)
                                && it.name == drop_req.note_name
                        })
                        .or_else(|| {
                            inv.items
                                .iter()
                                .rfind(|it| (it.asset_type == 7 || it.inv_type == 7) && !drop_req.known_notecard_ids.contains(&it.item_id))
                        })
                        .cloned()
                });
            if let Some(found) = found_item {
                if let Some(trash) = crate::world::inventory::actions::system(&self.world.inventory, 14)
                    && let Ok(change) = crate::world::inventory::actions::move_selection(
                        &self.world.inventory,
                        &[drop_req.agent_item_id],
                        trash,
                        &HashSet::new(),
                        &HashSet::new(),
                    )
                {
                    self.send(NetCommand::EditInventory {
                        request: Uuid::new_v4(),
                        change,
                    });
                }
                let _ = drop_req.reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "created": true,
                    "object_local_id": drop_req.local_id,
                    "item_id": found.item_id.to_string(),
                    "name": found.name,
                    "bytes": drop_req.bytes,
                }))));
            } else if now.duration_since(drop_req.started_at) > Duration::from_secs(12) {
                let _ = drop_req.reply_tx.send(Err(McpError::Timeout(12000)));
            } else {
                if now.duration_since(drop_req.last_requested) >= Duration::from_millis(500) {
                    drop_req.last_requested = now;
                    if let Some(idx) = self.world.objects.index_of_uuid(&drop_req.object_uuid) {
                        self.build.request_contents(&self.world, idx, true);
                        self.flush_build();
                    }
                }
                remaining_notecard_drops.push_back(drop_req);
            }
        }
        self.mcp_bridge.pending_notecard_drops = remaining_notecard_drops;

        // 3. Expire timed-out script reads / compiles and notecard creates
        self.mcp_bridge
            .pending_script_reads
            .retain(|_, pending| now.duration_since(pending.started_at) <= Duration::from_secs(20));
        self.mcp_bridge
            .pending_script_compiles
            .retain(|_, pending| now.duration_since(pending.started_at) <= Duration::from_secs(20));
        let expired_notecard_reqs: Vec<Uuid> = self
            .mcp_bridge
            .pending_notecard_creates
            .iter()
            .filter(|(_, pending)| now.duration_since(pending.started_at) > Duration::from_secs(12))
            .map(|(req, _)| *req)
            .collect();
        for req in expired_notecard_reqs {
            if let Some(expired) = self.mcp_bridge.pending_notecard_creates.remove(&req) {
                let _ = expired.reply_tx.send(Err(McpError::Timeout(12000)));
            }
        }
        let expired_notecard_save_reqs: Vec<Uuid> = self
            .mcp_bridge
            .pending_notecard_saves
            .iter()
            .filter(|(_, pending)| now.duration_since(pending.started_at) > Duration::from_secs(12))
            .map(|(req, _)| *req)
            .collect();
        for req in expired_notecard_save_reqs {
            if let Some(expired) = self.mcp_bridge.pending_notecard_saves.remove(&req) {
                let _ = expired.reply_tx.send(Err(McpError::Timeout(12000)));
            }
        }

        // 4. Progress serialized COF mutation queue
        let cof_ready = self.world.outfit.is_done() && self.appearance_ui.pending.is_none() && !self.world.rlva_detach_in_flight(now);

        if let Some(active) = &self.mcp_bridge.cof_queue.active {
            if cof_ready {
                let completed = self.mcp_bridge.cof_queue.active.take().unwrap();
                let worn = self.collect_worn_appearance();
                let _ = completed.reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "settled",
                    "operation": format!("{:?}", completed.operation),
                    "message": self.appearance_ui.message,
                    "worn": worn,
                }))));
            } else if now.duration_since(active.started_at) > Duration::from_secs(5) {
                let expired = self.mcp_bridge.cof_queue.active.take().unwrap();
                let _ = expired.reply_tx.send(Err(McpError::Timeout(5000)));
            }
        }

        if self.mcp_bridge.cof_queue.active.is_none() && cof_ready {
            while let Some(next) = self.mcp_bridge.cof_queue.queue.pop_front() {
                if next.reply_tx.is_closed() {
                    continue;
                }
                if let Some(lid) = next.lease_id.as_deref()
                    && !self.mcp_bridge.is_lease_active(lid)
                {
                    let _ = next.reply_tx.send(Err(McpError::NoActiveLease));
                    continue;
                }
                match self.dispatch_cof_operation(&next.operation) {
                    Ok(immediate_done) => {
                        if immediate_done || self.appearance_ui.pending.is_none() {
                            let worn = self.collect_worn_appearance();
                            let _ = next.reply_tx.send(Ok(ViewerResponse::Json(json!({
                                "status": "settled",
                                "message": self.appearance_ui.message,
                                "worn": worn,
                            }))));
                        } else {
                            self.mcp_bridge.cof_queue.active = Some(ActiveCofMutation {
                                operation: next.operation,
                                started_at: now,
                                reply_tx: next.reply_tx,
                            });
                        }
                    }
                    Err(err) => {
                        let _ = next.reply_tx.send(Err(err));
                    }
                }
                break;
            }
        }

        if self.mcp_bridge.voice_transmit_lease.is_some() && !self.mcp_bridge.voice_transmit_active() {
            self.mcp_bridge.voice_transmit_lease = None;
            self.voice.set_transmit(self.talking());
        }

        // 5. An MCP walk: its timeout, and how it ended
        self.progress_mcp_walk();

        // 6. Voice speaker activity, notification prompts/offers, and radar deltas
        if self.mcp_bridge.events.is_some()
            && self.voice.connected
            && self
                .mcp_bridge
                .last_voice_poll
                .is_none_or(|t| t.elapsed() >= MCP_VOICE_POLL_INTERVAL)
        {
            self.mcp_bridge.last_voice_poll = Some(Instant::now());
            let agent_id = self.world.agent_id;
            let bridge = &mut self.mcp_bridge;
            self.voice.for_each_level(agent_id, |id, level, speaking| {
                let was_speaking = bridge.last_voice_speaking.get(&id).copied().unwrap_or(false);
                if was_speaking != speaking {
                    bridge.last_voice_speaking.insert(id, speaking);
                    bridge.push_event(
                        "voice",
                        "SpeakerChanged",
                        json!({
                            "avatar_uuid": id.to_string(),
                            "speaking": speaking,
                            "level": level,
                        }),
                    );
                }
            });
        }
        self.poll_mcp_object_inspect();
        self.poll_mcp_map_lookup();
        self.poll_mcp_search();
        self.poll_mcp_profile();
        self.poll_mcp_media_info();
        self.poll_mcp_landmark_create();
        self.poll_mcp_prim_duplicate();
        self.poll_mcp_prim_set_media();
        self.poll_mcp_inventory_create_folder();
        self.poll_mcp_inventory_move();
        self.poll_mcp_inventory_rename();
        self.progress_mcp_notification_events();
        self.progress_mcp_radar_events();
    }

    /// Emits `prompt` and `offer` events once for newly arrived notifications.
    fn progress_mcp_notification_events(&mut self) {
        if self.mcp_bridge.events.is_none() {
            return;
        }
        use crate::world::notifications::Data;
        let last_seen = self.mcp_bridge.last_seen_notification_id;
        if self.world.notifications.list.last().is_none_or(|n| n.id <= last_seen) {
            return;
        }
        let mut max_id = last_seen;
        let mut outgoing: Vec<(&'static str, &'static str, Value)> = Vec::new();
        for n in &self.world.notifications.list {
            if n.id <= last_seen {
                continue;
            }
            max_id = max_id.max(n.id);
            let mapped = match &n.data {
                Data::Dialog {
                    object,
                    object_name,
                    channel,
                    buttons,
                    ..
                } => Some((
                    "prompt",
                    "ScriptDialog",
                    json!({
                        "prompt_id": n.id,
                        "object_id": object.to_string(),
                        "object_name": object_name,
                        "channel": channel,
                        "message": n.body,
                        "buttons": buttons,
                    }),
                )),
                Data::TextBox { object, channel, .. } => Some((
                    "prompt",
                    "ScriptTextBox",
                    json!({
                        "prompt_id": n.id,
                        "object_id": object.to_string(),
                        "channel": channel,
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                Data::Permissions {
                    task,
                    questions,
                    experience,
                    caution,
                    ..
                } => {
                    let debit = (*questions & PERMISSION_DEBIT) != 0;
                    let debit_ok = debit.then(|| self.mcp_debit_allowed(*task, caution.as_ref().map(|c| c.owner_name.as_str())));
                    Some((
                        "prompt",
                        "ScriptPermissions",
                        json!({
                            "prompt_id": n.id,
                            "object_id": task.to_string(),
                            "title": n.title,
                            "message": n.body,
                            "questions": questions,
                            "permissions": crate::world::notifications::permission_lines(*questions),
                            "takes_money": debit,
                            "debit_allowed": debit_ok,
                            "experience": experience.as_ref().map(|e| json!({ "id": e.id.to_string(), "name": e.name })),
                            "caution": caution.is_some(),
                        }),
                    ))
                }
                Data::Inventory {
                    from,
                    tx,
                    asset_type,
                    object,
                    task,
                    ..
                } => Some((
                    "offer",
                    "InventoryOffer",
                    json!({
                        "offer_id": n.id,
                        "from_id": from.to_string(),
                        "item_name": n.title,
                        "message": n.body,
                        "asset_type": asset_type,
                        "item_id": (!object.is_nil()).then(|| object.to_string()),
                        "from_object": task,
                        "transaction_id": tx.to_string(),
                    }),
                )),
                Data::Lure {
                    from,
                    invite,
                    change_rating,
                } => Some((
                    "offer",
                    "TeleportLure",
                    json!({
                        "offer_id": n.id,
                        "from_id": from.to_string(),
                        "invite": invite,
                        "change_rating": change_rating,
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                Data::TeleportRequest { from, invite } => Some((
                    "offer",
                    "TeleportRequest",
                    json!({
                        "offer_id": n.id,
                        "from_id": from.to_string(),
                        "invite": invite,
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                Data::Friend { from, tx, offline } => Some((
                    "offer",
                    "FriendshipOffer",
                    json!({
                        "offer_id": n.id,
                        "from_id": from.to_string(),
                        "transaction_id": tx.to_string(),
                        "offline": offline,
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                Data::Group {
                    group, tx, offline, fee, ..
                } => Some((
                    "offer",
                    "GroupInvitation",
                    json!({
                        "offer_id": n.id,
                        "group_id": group.to_string(),
                        "transaction_id": tx.to_string(),
                        "offline": offline,
                        "fee": fee,
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                Data::GroupNotice { group, attachment } => Some((
                    "offer",
                    "GroupNotice",
                    json!({
                        "offer_id": n.id,
                        "group_id": group.to_string(),
                        "has_attachment": attachment.is_some(),
                        "title": n.title,
                        "message": n.body,
                    }),
                )),
                _ => None,
            };
            if let Some(ev) = mapped {
                outgoing.push(ev);
            }
        }
        self.mcp_bridge.last_seen_notification_id = max_id;
        for (source, event_type, payload) in outgoing {
            self.mcp_bridge.push_event(source, event_type, payload);
        }
    }

    /// Emits `radar` `AvatarEntered` and `AvatarLeft` diffs while in-world.
    fn progress_mcp_radar_events(&mut self) {
        if self.mcp_bridge.events.is_none() {
            return;
        }
        if !self.in_world() {
            self.mcp_bridge.known_radar_avatars.clear();
            self.mcp_bridge.radar_seeded = false;
            self.mcp_bridge.last_radar_poll = None;
            return;
        }
        let now = Instant::now();
        if self.mcp_bridge.radar_seeded
            && self
                .mcp_bridge
                .last_radar_poll
                .is_some_and(|t| now.saturating_duration_since(t) < MCP_RADAR_POLL_INTERVAL)
        {
            return;
        }
        self.mcp_bridge.last_radar_poll = Some(now);
        self.world.objects.refresh_labelled();

        if !self.mcp_bridge.radar_seeded {
            self.mcp_bridge.known_radar_avatars.clear();
            for (_, o) in self.world.objects.avatars() {
                if o.full_id != self.world.agent_id {
                    let name = self.world.social.display_name_of(&o.full_id);
                    self.mcp_bridge.known_radar_avatars.insert(o.full_id, name);
                }
            }
            self.mcp_bridge.radar_seeded = true;
            return;
        }

        let me = self.world.agent.position;
        let mut seen = std::mem::take(&mut self.mcp_bridge.radar_seen_scratch);
        seen.clear();
        let mut entered = Vec::new();
        for (idx, o) in self.world.objects.avatars() {
            if o.full_id == self.world.agent_id {
                continue;
            }
            seen.insert(o.full_id);
            if !self.mcp_bridge.known_radar_avatars.contains_key(&o.full_id) {
                let name = self.world.social.display_name_of(&o.full_id);
                let (wpos, _) = perception::resolve_object_world_pose(&self.world, idx).unwrap_or((o.position, o.rotation));
                let dist = wpos.distance(me);
                entered.push((o.full_id, name, [wpos.x, wpos.y, wpos.z], dist));
            }
        }
        let mut left = Vec::new();
        self.mcp_bridge.known_radar_avatars.retain(|id, name| {
            if seen.contains(id) {
                true
            } else {
                left.push((*id, std::mem::take(name)));
                false
            }
        });
        seen.clear();
        self.mcp_bridge.radar_seen_scratch = seen;

        for (id, name, pos, dist) in entered {
            self.mcp_bridge.known_radar_avatars.insert(id, name.clone());
            self.mcp_bridge.push_event(
                "radar",
                "AvatarEntered",
                json!({
                    "uuid": id.to_string(),
                    "name": name,
                    "position": pos,
                    "distance_m": (dist * 100.0).round() / 100.0,
                }),
            );
        }
        for (id, name) in left {
            self.mcp_bridge.push_event(
                "radar",
                "AvatarLeft",
                json!({
                    "uuid": id.to_string(),
                    "name": name,
                }),
            );
        }
    }

    /// Send a command an MCP tool reports on: through the same RLVa send
    /// boundary as the interface, but a refused or dropped command fails the
    /// tool instead of being claimed as done.
    pub(super) fn mcp_send(&mut self, cmd: NetCommand) -> Result<(), McpError> {
        self.mcp_bridge.last_boundary = None;
        self.mcp_bridge.recording_boundary = true;
        self.send(cmd);
        self.mcp_bridge.recording_boundary = false;
        match self.mcp_bridge.last_boundary.take() {
            Some(crate::world::rlva::Boundary::Refused) => Err(McpError::PermissionDenied(
                "an RLVa restriction refused this action (the person's own RLV locks apply to agents too)".into(),
            )),
            Some(crate::world::rlva::Boundary::Dropped) => Err(McpError::PermissionDenied(
                "the viewer did not send this action (RLVa or a lock left nothing of it)".into(),
            )),
            _ => Ok(()),
        }
    }

    /// An MCP walk past its deadline stops; one whose autopilot ended (or
    /// was replaced by the person's own walk) records how.
    fn progress_mcp_walk(&mut self) {
        let Some(walk) = self.mcp_bridge.mcp_walk.as_ref().filter(|w| w.outcome.is_none()) else {
            return;
        };
        let (target, deadline) = (walk.target, walk.deadline);
        let ours = self.autopilot.as_ref().is_some_and(|ap| ap.target == target);
        if ours {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                self.stop_autopilot(false);
                self.mcp_finish_walk("timed_out");
            }
            return;
        }
        let pos = self.world.agent.position;
        let close = Vec3::new(target.x - pos.x, target.y - pos.y, 0.0).length() <= walk.stop_distance.max(0.5) + 0.25;
        let outcome = match (&self.autopilot, close) {
            (_, true) => "arrived",
            (None, false) => "no_progress",
            (Some(_), false) => "interrupted",
        };
        self.mcp_finish_walk(outcome);
    }

    fn mcp_finish_walk(&mut self, outcome: &'static str) {
        let Some(walk) = self.mcp_bridge.mcp_walk.as_mut().filter(|w| w.outcome.is_none()) else {
            return;
        };
        walk.outcome = Some(outcome);
        let pos = self.world.agent.position;
        let target = walk.target;
        let op_id = walk.op_id;
        self.mcp_bridge.push_event(
            "nav",
            "WalkFinished",
            json!({
                "op_id": op_id,
                "outcome": outcome,
                "position": [pos.x, pos.y, pos.z],
                "target": [target.x, target.y, target.z],
            }),
        );
    }

    fn handle_mcp_envelope(&mut self, envelope: McpRequestEnvelope, mut renderer: Option<&mut Renderer>) {
        let McpRequestEnvelope {
            lease_id,
            request,
            reply_tx,
        } = envelope;
        // Skip queued requests whose caller already timed out or disconnected
        // so stale mutations are never executed late, except fire-and-forget
        // internal rollback requests whose receiver is intentionally dropped.
        if reply_tx.is_closed() && !matches!(request, ViewerRequest::ApplyRollbacks { .. }) {
            return;
        }
        if let Err(err) = self.mcp_bridge.check_queue_capacity_for(&request) {
            let _ = reply_tx.send(Err(err));
            return;
        }
        match request {
            ViewerRequest::ConnectionStatus | ViewerRequest::GetAgentStatus => {
                let status = self.build_mcp_status_snapshot(renderer.as_deref());
                let _ = reply_tx.send(Ok(ViewerResponse::Json(status)));
            }
            ViewerRequest::CapabilitiesRefresh => {
                let region_name = self.in_world().then(|| self.world.region_name());
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "refreshed": true,
                    "connected": self.in_world(),
                    "region": region_name,
                }))));
            }
            ViewerRequest::CapabilitiesSummary => {
                let region_name = self.in_world().then(|| self.world.region_name());
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "connected": self.in_world(),
                    "agent_id": self.world.agent_id.to_string(),
                    "display_name": self.world.notifications.own_name,
                    "region_name": region_name,
                    "rlva_enabled": self.settings.rlva_enabled,
                    "rlva_restrictions_count": self.world.rlva.restrictions().len(),
                    "balance": self.world.balance,
                    "session_lindens_spent": self.mcp_bridge.session_lindens_spent,
                    "session_upload_spent": self.mcp_bridge.session_upload_spent,
                    "parcel": self.mcp_capabilities_parcel_summary(),
                }))));
            }
            ViewerRequest::ViewerCall { api, operation, arguments } => {
                let resp = self.handle_legacy_viewer_call(&api, &operation, &arguments);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EventsSubscribe { source } => {
                match self.mcp_bridge.events.as_ref().map(|e| e.subscribe_session("default", &source)) {
                    Some(Ok(active)) => {
                        let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                            "subscribed": active,
                            "available_sources": KNOWN_EVENT_SOURCES,
                        }))));
                    }
                    Some(Err(e)) => {
                        let _ = reply_tx.send(Err(e));
                    }
                    None => {
                        let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                            "subscribed": Vec::<String>::new(),
                            "available_sources": KNOWN_EVENT_SOURCES,
                        }))));
                    }
                }
            }
            ViewerRequest::EventsUnsubscribe { source } => {
                let active = self
                    .mcp_bridge
                    .events
                    .as_ref()
                    .map(|e| e.unsubscribe_session("default", &source))
                    .unwrap_or_default();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "subscribed": active,
                }))));
            }
            ViewerRequest::EventsRead { after } => {
                let resp = match &self.mcp_bridge.events {
                    Some(bus) => match bus.read_for_session("default", Some(after), None, 200) {
                        Ok((evs, _, last, _)) => {
                            let events: Vec<Value> = evs.into_iter().map(|e| e.to_json()).collect();
                            Ok(ViewerResponse::Json(json!({
                                "count": events.len(),
                                "last_seq": last,
                                "events": events,
                            })))
                        }
                        Err(e) => Err(e),
                    },
                    None => Ok(ViewerResponse::Json(json!({
                        "count": 0,
                        "last_seq": 0,
                        "events": [],
                    }))),
                };
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::RadarScanAvatars { max_radius_m, limit } => {
                self.world.objects.refresh_labelled();
                let me = self.world.agent.position;
                let mut rows: Vec<(f32, usize, Vec3)> = self
                    .world
                    .objects
                    .avatars()
                    .filter_map(|(idx, o)| {
                        let (wpos, _) = perception::resolve_object_world_pose(&self.world, idx).unwrap_or((o.position, o.rotation));
                        let dist = wpos.distance(me);
                        (dist <= max_radius_m).then_some((dist, idx, wpos))
                    })
                    .collect();
                if limit == 0 {
                    rows.clear();
                } else if rows.len() > limit {
                    rows.select_nth_unstable_by(limit, |a, b| a.0.total_cmp(&b.0));
                    rows.truncate(limit);
                }
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                let asset_ids = crate::world::inventory::asset_ids::AssetIds::of(&self.world);
                let avatars: Vec<Value> = rows
                    .into_iter()
                    .filter_map(|(dist, idx, wpos)| {
                        let o = self.world.objects.get(idx)?;
                        let anims = radar_avatar_animations(&self.world, &asset_ids, &o.full_id);
                        let name = self.world.social.display_name_of(&o.full_id);
                        Some(json!({
                            "uuid": o.full_id.to_string(),
                            "local_id": o.key.local_id,
                            "name": name,
                            "position": [wpos.x, wpos.y, wpos.z],
                            "distance_m": (dist * 100.0).round() / 100.0,
                            "sitting_on": o.parent_id,
                            "animations": anims,
                            "is_self": o.full_id == self.world.agent_id,
                        }))
                    })
                    .collect();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "count": avatars.len(),
                    "avatars": avatars,
                }))));
            }
            ViewerRequest::RadarScanObjects {
                max_radius_m,
                root_only,
                name_filter,
                limit,
            } => {
                // linkset children are named by their own properties: ask, and
                // answer once they came (or ~2.5 s), not with "Prim <id>" at once
                let (json, missing_uuids) = self.mcp_radar_objects(max_radius_m, root_only, name_filter.clone(), limit);
                if missing_uuids.is_empty() {
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json)));
                } else {
                    self.mcp_bridge.pending_radar.push_back(PendingRadar {
                        max_radius_m,
                        root_only,
                        name_filter,
                        limit,
                        missing_uuids,
                        started: Instant::now(),
                        reply_tx,
                    });
                }
            }
            ViewerRequest::CommsReadHistory { channel_filter, limit } => {
                let filter = channel_filter.unwrap_or_else(|| "all".to_string()).to_ascii_lowercase();
                let mut entries = Vec::new();
                if filter == "all" || filter == "local" || filter == "script" || filter == "nearby" {
                    for line in self.world.chat.iter().rev() {
                        let kind_str = match line.kind {
                            crate::world::ChatKind::Local(_) | crate::world::ChatKind::Own(_) => "local",
                            crate::world::ChatKind::Object(_) | crate::world::ChatKind::ObjectIm => "script",
                            crate::world::ChatKind::Im => "im",
                            crate::world::ChatKind::System => "system",
                            _ => "other",
                        };
                        if filter != "all" && !(filter == "nearby" && kind_str == "local") && filter != kind_str {
                            continue;
                        }
                        entries.push(json!({
                            "kind": kind_str,
                            "from": line.from,
                            "source_id": line.source.to_string(),
                            "text": line.text,
                        }));
                        if entries.len() >= limit {
                            break;
                        }
                    }
                }
                if (filter == "all" || filter == "script") && entries.len() < limit {
                    for line in self.world.script_debug.lines.iter().rev() {
                        entries.push(json!({
                            "kind": "script_debug",
                            "from": line.from,
                            "source_id": line.source.to_string(),
                            "text": line.text,
                        }));
                        if entries.len() >= limit {
                            break;
                        }
                    }
                }
                if (filter == "all" || filter == "im") && entries.len() < limit {
                    for session in &self.world.social.ims {
                        for line in session.lines.iter().rev() {
                            entries.push(json!({
                                "kind": "im",
                                "session_with": session.other.to_string(),
                                "from": line.from,
                                "text": line.text,
                            }));
                            if entries.len() >= limit {
                                break;
                            }
                        }
                        if entries.len() >= limit {
                            break;
                        }
                    }
                }
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "count": entries.len(),
                    "messages": entries,
                }))));
            }
            ViewerRequest::CommsSend {
                message,
                channel,
                chat_type,
                target_uuid,
            } => {
                if let Some(target) = target_uuid {
                    if let Err(e) = self.mcp_send(NetCommand::SendIm {
                        to: target,
                        message: message.clone(),
                    }) {
                        let _ = reply_tx.send(Err(e));
                        return;
                    }
                    self.world.own_im(target, &message);
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                        "sent": true,
                        "mode": "im",
                        "target_uuid": target.to_string(),
                        "message": message,
                    }))));
                } else {
                    let ct = match chat_type {
                        ChatKind::Whisper => aurora_net::ChatType::Whisper,
                        ChatKind::Normal => aurora_net::ChatType::Normal,
                        ChatKind::Shout => aurora_net::ChatType::Shout,
                    };
                    // the same RLVa filter the chat bar's line goes through
                    // (@sendchat, @sendchannel, @redirchat), asked first so a
                    // refused line is reported instead of claimed as said
                    let outgoing = self.world.rlva.outgoing_chat(&message, channel, ct);
                    let altered = match outgoing.as_slice() {
                        [] => {
                            let _ = reply_tx.send(Err(McpError::PermissionDenied(format!(
                                "an RLVa restriction (@sendchat / @sendchannel) keeps this line off channel {channel}"
                            ))));
                            return;
                        }
                        [
                            NetCommand::Chat {
                                message: m, channel: c, ..
                            },
                        ] => m != &message || *c != channel,
                        _ => true,
                    };
                    self.send(NetCommand::Chat {
                        message: message.clone(),
                        channel,
                        chat_type: ct,
                    });
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                        "sent": true,
                        "rlva_altered": altered,
                        "mode": "chat",
                        "channel": channel,
                        "chat_type": format!("{ct:?}"),
                        "message": message,
                    }))));
                }
            }
            ViewerRequest::NavWalkTo {
                position,
                allow_flying,
                stop_distance,
                timeout_ms,
                op_id,
            } => {
                let target = Vec3::from_array(position);
                // a double click's walk: the point must be one RLVa lets a
                // local teleport reach (@tplocal, @sittp, @unsit when seated)
                if let Some(here) = self.world.agent_global() {
                    let global = here + (target - self.world.agent.position).as_dvec3();
                    if !self.world.rlva_can_teleport_local(global) {
                        let _ = reply_tx.send(Err(McpError::PermissionDenied(
                            "an RLVa restriction (@tplocal / @sittp / @unsit) blocks walking there".into(),
                        )));
                        return;
                    }
                }
                if !stop_distance.is_finite() || stop_distance <= 0.0 {
                    let _ = reply_tx.send(Err(McpError::InvalidParams(
                        "stop_distance must be a finite positive number".into(),
                    )));
                    return;
                }
                if allow_flying {
                    self.world.agent.flying = true;
                }
                let now = Instant::now();
                let pilot =
                    crate::autopilot::AutoPilot::start(self.world.agent.position, target, false, now).with_stop_distance(stop_distance);
                let effective_stop_distance = pilot.stop_distance();
                self.autopilot = Some(pilot);
                self.mcp_bridge.mcp_walk = Some(McpWalk {
                    op_id,
                    target,
                    stop_distance: effective_stop_distance,
                    deadline: (timeout_ms > 0).then(|| now + Duration::from_millis(timeout_ms)),
                    outcome: None,
                });
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "moving",
                    "target": position,
                    "stop_distance": effective_stop_distance,
                    "timeout_ms": timeout_ms,
                    "flying": self.world.agent.flying,
                    "note": "poll avatar_movement_status for walk_outcome, or subscribe to the 'nav' event source",
                }))));
            }
            ViewerRequest::NavMovementStatus => {
                let pos = self.world.agent.position;
                let (moving, target, dist) = match &self.autopilot {
                    Some(ap) => {
                        let d = Vec3::new(ap.target.x - pos.x, ap.target.y - pos.y, 0.0).length();
                        (!ap.reached(pos), Some([ap.target.x, ap.target.y, ap.target.z]), Some(d))
                    }
                    None => (false, None, None),
                };
                let walk = self.mcp_bridge.mcp_walk.as_ref();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "moving": moving,
                    "walk_outcome": walk.map(|w| w.outcome.unwrap_or("walking")),
                    "target": target,
                    "current_position": [pos.x, pos.y, pos.z],
                    "distance_remaining": dist,
                    "flying": self.world.agent.flying,
                    "sitting": self.world.agent.is_sitting(),
                    "ground_sit": self.world.agent.ground_sit,
                }))));
            }
            ViewerRequest::NavStop => {
                self.stop_autopilot(true);
                self.mcp_finish_walk("stopped");
                let pos = self.world.agent.position;
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "stopped",
                    "position": [pos.x, pos.y, pos.z],
                }))));
            }
            ViewerRequest::NavSit { target } => {
                if let Some(target_str) = target.filter(|s| !s.trim().is_empty()) {
                    let Some(obj_idx) = self.resolve_prim_index(&target_str) else {
                        let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                            "Sit target object '{target_str}' not found in region"
                        ))));
                        return;
                    };
                    let obj = self.world.objects.get(obj_idx).unwrap();
                    let target_uuid = obj.full_id;
                    let handle = obj.key.region;
                    if let Err(e) = self.mcp_send(NetCommand::RequestSit {
                        handle,
                        target: target_uuid,
                        offset: Vec3::ZERO,
                    }) {
                        let _ = reply_tx.send(Err(e));
                        return;
                    }
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                        "status": "sit_requested",
                        "target_uuid": target_uuid.to_string(),
                    }))));
                } else {
                    if let Err(e) = self.mcp_send(NetCommand::OneShotControl(aurora_net::control::SIT_ON_GROUND)) {
                        let _ = reply_tx.send(Err(e));
                        return;
                    }
                    self.world.agent.ground_sit = true;
                    let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                        "status": "ground_sitting",
                    }))));
                }
            }
            ViewerRequest::NavStand => {
                if let Err(e) = self.mcp_send(NetCommand::OneShotControl(aurora_net::control::STAND_UP)) {
                    let _ = reply_tx.send(Err(e));
                    return;
                }
                self.world.agent.ground_sit = false;
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "standing",
                }))));
            }
            ViewerRequest::NavTeleport {
                region_name,
                position,
                op_id,
            } => {
                let dest = Vec3::from_array(position);
                let current_name = self.world.region_name();
                let target_region = region_name.unwrap_or_else(|| current_name.clone());
                let sent = if (target_region.is_empty() || target_region.eq_ignore_ascii_case(&current_name))
                    && let Some(handle) = self.world.main_region
                {
                    self.mcp_send(NetCommand::TeleportTo {
                        handle,
                        position: dest,
                        look_at: self.world.agent.forward(),
                    })
                } else {
                    self.mcp_send(NetCommand::TeleportToRegion {
                        request: Uuid::new_v4(),
                        name: target_region.clone(),
                        position: dest,
                        look_at: self.world.agent.forward(),
                    })
                };
                if let Err(e) = sent {
                    let _ = reply_tx.send(Err(e));
                    return;
                }
                self.mcp_bridge.active_teleport_op = (op_id != 0).then_some(op_id);
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "teleport_initiated",
                    "note": "subscribe to the 'teleport' event source for AgentMovementComplete / TeleportFailed",
                    "region_name": target_region,
                    "position": position,
                }))));
            }
            ViewerRequest::RlvaExecute { commands } => {
                let resp = self.handle_mcp_rlva_execute(commands);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::SettingsQuery {
                search,
                modified_only,
                limit,
            } => {
                let resp = self.handle_mcp_settings_query(&search, modified_only, limit);
                let _ = reply_tx.send(Ok(resp));
            }
            ViewerRequest::SettingGet { group: _, key } => {
                let resp = self.handle_mcp_setting_get(&key);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::SettingSet { group: _, key, value } => {
                let resp = self.handle_mcp_setting_set(&key, value);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::CameraControl { command } => {
                let prev_action = RollbackAction::RestoreCamera {
                    mode: format!("{:?}", self.camera.mode),
                    position: [self.camera.position.x, self.camera.position.y, self.camera.position.z],
                    focus: [self.camera.target.x, self.camera.target.y, self.camera.target.z],
                    fov: self.settings.camera.fov,
                };
                match command {
                    CameraCommand::FollowAvatar | CameraCommand::Release => {
                        if let Some(slot_id) = self.mcp_bridge.camera_free_slot.take() {
                            self.camera.end_agent_free(slot_id, &self.settings.camera);
                        } else if self.camera.free().is_none() {
                            self.camera.handle_reset_view(&mut self.world.agent, &self.settings.camera);
                        }
                    }
                    CameraCommand::FocusObject {
                        object_id,
                        distance,
                        pitch_deg,
                        yaw_deg,
                    } => {
                        let focus = self
                            .resolve_prim_index(&object_id)
                            .and_then(|idx| crate::build::replace::region_transform(&self.world, idx).map(|(p, _)| p))
                            .unwrap_or(self.world.agent.position);
                        let pitch = pitch_deg.to_radians();
                        let yaw = yaw_deg.to_radians();
                        let dist = distance.max(0.5);
                        let horiz = dist * pitch.cos();
                        let dz = dist * pitch.sin();
                        let eye = focus + Vec3::new(horiz * yaw.cos(), horiz * yaw.sin(), dz);
                        let slot_id = self.camera.set_free_view(eye, focus, &mut self.world.agent, &self.settings.camera);
                        self.mcp_bridge.camera_free_slot = Some(slot_id);
                    }
                    CameraCommand::ManualTransform { position, focus, fov_deg } => {
                        let slot_id = self.camera.set_free_view(
                            Vec3::from_array(position),
                            Vec3::from_array(focus),
                            &mut self.world.agent,
                            &self.settings.camera,
                        );
                        self.mcp_bridge.camera_free_slot = Some(slot_id);
                        if let Some(fov) = fov_deg {
                            let rad = fov.clamp(10.0, 140.0).to_radians();
                            self.settings.camera.fov = rad;
                            self.camera.fov_y = rad;
                        }
                    }
                    CameraCommand::Orbit {
                        delta_yaw_deg,
                        delta_pitch_deg,
                        zoom_delta,
                    } => {
                        let current_dist = (self.camera.position - self.camera.target).length().max(0.5);
                        let new_dist = (current_dist + zoom_delta).max(0.5);
                        if self.mcp_bridge.camera_free_slot.is_some() {
                            // orbit the shot itself, around what it looks at
                            let target = self.camera.target;
                            let off = self.camera.position - target;
                            let yaw = off.y.atan2(off.x) + delta_yaw_deg.to_radians();
                            let pitch = (off.z / off.length().max(1e-4)).clamp(-1.0, 1.0).asin() + delta_pitch_deg.to_radians();
                            let pitch = pitch.clamp(-1.5, 1.5);
                            let eye = target + new_dist * Vec3::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), pitch.sin());
                            let slot_id = self.camera.set_free_view(eye, target, &mut self.world.agent, &self.settings.camera);
                            self.mcp_bridge.camera_free_slot = Some(slot_id);
                        } else {
                            self.camera.demo_orbit(
                                delta_yaw_deg.to_radians(),
                                delta_pitch_deg.to_radians(),
                                Some(new_dist),
                                &self.settings.camera,
                            );
                        }
                    }
                    CameraCommand::MeshPreview {
                        yaw_deg,
                        pitch_deg,
                        distance,
                    } => {
                        let focus = self.world.agent.position + Vec3::new(0.0, 0.0, 0.5);
                        let yaw = yaw_deg.to_radians();
                        let pitch = pitch_deg.to_radians();
                        let dist = distance.max(0.5);
                        let horiz = dist * pitch.cos();
                        let dz = dist * pitch.sin();
                        let eye = focus + Vec3::new(horiz * yaw.cos(), horiz * yaw.sin(), dz);
                        let slot_id = self.camera.set_free_view(eye, focus, &mut self.world.agent, &self.settings.camera);
                        self.mcp_bridge.camera_free_slot = Some(slot_id);
                    }
                }
                self.mcp_bridge.last_offscreen_render = None;
                let state = json!({
                    "mode": format!("{:?}", self.camera.mode),
                    "position": [self.camera.position.x, self.camera.position.y, self.camera.position.z],
                    "focus": [self.camera.target.x, self.camera.target.y, self.camera.target.z],
                    "fov_deg": self.settings.camera.fov.to_degrees(),
                });
                let _ = reply_tx.send(Ok(ViewerResponse::CameraMutated {
                    previous_camera: Some(prev_action),
                    state,
                }));
            }
            ViewerRequest::PoserInspect { subject } => {
                let subject_id = subject.unwrap_or(self.world.agent_id);
                let resp = self.handle_mcp_poser_inspect(subject_id);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PoserSetBones { subject, transforms } => {
                let subject_id = subject.unwrap_or(self.world.agent_id);
                let resp = self.handle_mcp_poser_set_bones(subject_id, transforms);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PoserReset { subject } => {
                if let Some(subject_id) = subject {
                    self.mcp_bridge.mcp_poses.remove(&subject_id);
                } else {
                    self.mcp_bridge.mcp_poses.clear();
                }
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "reset": true,
                    "subject": subject.map(|id| id.to_string()),
                }))));
            }
            ViewerRequest::ScriptPromptList => {
                let _ = reply_tx.send(Ok(self.mcp_script_prompts()));
            }
            ViewerRequest::ScriptPromptRespond {
                id,
                button,
                text,
                grant,
                ignore,
            } => {
                let resp = self.mcp_script_prompt_respond(id, button, text, grant, ignore);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ObjectContents { object_local_id } => {
                self.start_mcp_contents(object_local_id, contents::ContentsOp::List, reply_tx);
            }
            ViewerRequest::ObjectCopyContents { object_local_id } => {
                self.start_mcp_contents(object_local_id, contents::ContentsOp::CopyToInventory, reply_tx);
            }
            ViewerRequest::TaskItemPermissions {
                object_local_id,
                item_id,
                name,
                copy,
                modify,
                transfer,
            } => match contents::ItemRef::from_args(item_id, name) {
                Ok(item) => self.start_mcp_contents(
                    object_local_id,
                    contents::ContentsOp::NextOwner {
                        item,
                        copy,
                        modify,
                        transfer,
                    },
                    reply_tx,
                ),
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                }
            },
            ViewerRequest::ObjectSetPermissions {
                object_local_id,
                copy,
                modify,
                transfer,
            } => self.start_mcp_contents(
                object_local_id,
                contents::ContentsOp::ObjectNextOwner { copy, modify, transfer },
                reply_tx,
            ),
            ViewerRequest::TaskItemRemove {
                object_local_id,
                item_id,
                name,
            } => match contents::ItemRef::from_args(item_id, name) {
                Ok(item) => self.start_mcp_contents(object_local_id, contents::ContentsOp::Remove { item }, reply_tx),
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                }
            },
            ViewerRequest::TaskItemAdd {
                object_local_id,
                inventory_item_id,
                running,
                replace,
            } => self.start_mcp_contents(
                object_local_id,
                contents::ContentsOp::Add {
                    inventory_item: inventory_item_id,
                    running,
                    replace,
                },
                reply_tx,
            ),
            ViewerRequest::TaskNotecardWrite {
                object_local_id,
                name,
                body,
                replace,
            } => self.start_mcp_contents(object_local_id, contents::ContentsOp::Notecard { name, body, replace }, reply_tx),
            ViewerRequest::FloaterList => {
                let floaters = self.collect_floater_list();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "floaters": floaters,
                }))));
            }
            ViewerRequest::FloaterOpen { name, open } => {
                let resp = self.set_floater_open(&name, open);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ViewportCapture {
                buffer_type,
                include_ui,
                include_hud,
                max_dimensions,
            } => match buffer_type {
                CaptureBufferType::DepthNormalized => {
                    let _ = reply_tx.send(Err(McpError::NotImplemented(
                        "rendered GPU DepthNormalized readback is not implemented; use buffer_type 'DepthApprox' for coarse bounding-sphere + ground-plane approximation"
                            .into(),
                    )));
                }
                CaptureBufferType::DepthApprox => {
                    self.spawn_normalized_depth_frame(max_dimensions.0, max_dimensions.1, renderer.as_deref(), reply_tx);
                }
                CaptureBufferType::ColorRgb => {
                    // Only a real CPU-headless run has no renderer at all. A
                    // request handled between frames (about_to_wait) arrives
                    // without this frame's renderer, but the window has one:
                    // queue it, and the next frame takes the picture.
                    if renderer.is_none() && self.gfx.is_none() && crate::cli::get().headless {
                        let _ = reply_tx.send(Err(McpError::Internal(
                            "viewport_capture ColorRgb is unavailable in CPU --headless mode; restart with --offscreen-gpu".into(),
                        )));
                    } else {
                        self.mcp_bridge.pending_captures.push_back(PendingCapture {
                            include_ui,
                            include_hud,
                            dispatched_to_renderer: false,
                            reply_tx,
                        });
                    }
                }
            },
            ViewerRequest::InventoryBrowse {
                folder_id_or_path,
                depth,
                limit,
            } => {
                // a UUID, "/" for the root, or a path resolved name by name: an
                // unknown path is an error, never the root in its place
                let wanted = folder_id_or_path.trim();
                let folder_uuid = if let Ok(id) = Uuid::parse_str(wanted) {
                    Ok(Some(id))
                } else if wanted.is_empty() || wanted == "/" {
                    Ok(None)
                } else {
                    self.resolve_inventory_path(wanted).map(Some)
                };
                let resp = folder_uuid.and_then(|f| self.handle_mcp_inventory_browse(f, None, None, false, usize::from(depth), limit));
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::InventoryOffers => {
                let _ = reply_tx.send(Ok(self.mcp_inventory_offers()));
            }
            ViewerRequest::InventoryOfferRespond { offer_id, accept } => {
                self.start_mcp_offer_respond(offer_id, accept, reply_tx);
            }
            ViewerRequest::GiveInventory { item_id, to_avatar } => {
                let resp = self.mcp_give_inventory(item_id, to_avatar);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::InventoryDelete { item_ids } => {
                self.start_mcp_inventory_delete(item_ids, reply_tx);
            }
            ViewerRequest::InventorySearch {
                folder_id,
                query,
                asset_type,
                worn_only,
                limit,
            } => {
                let folder_uuid = match folder_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(s) => match Uuid::parse_str(s) {
                        Ok(id) => Some(id),
                        Err(e) => {
                            let _ = reply_tx.send(Err(McpError::InvalidParams(format!("invalid folder_id UUID '{s}': {e}"))));
                            return;
                        }
                    },
                    None => None,
                };
                let resp = self.handle_mcp_inventory_browse(folder_uuid, Some(query), asset_type, worn_only, 1, limit);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::AppearanceGetWorn => {
                let worn = self.collect_worn_appearance();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "cof_ready": self.world.outfit.is_done() && self.appearance_ui.pending.is_none(),
                    "cof_busy": self.mcp_bridge.cof_queue.is_busy(),
                    "cof_pending": self.mcp_bridge.cof_queue.pending_len(),
                    "worn": worn,
                }))));
            }
            ViewerRequest::AppearanceMutate { operation } => {
                self.mcp_bridge.cof_queue.enqueue(operation, lease_id, reply_tx);
            }
            ViewerRequest::PrimRezNew {
                position,
                scale,
                rotation_quat,
                pcode,
                name,
            } => {
                let Some(handle) = self.world.main_region else {
                    let _ = reply_tx.send(Err(McpError::NotInWorld));
                    return;
                };
                let known_local_ids: HashSet<u32> = self.world.objects.iter().map(|(_, o)| o.key.local_id).collect();
                let pos_vec = Vec3::from_array(position);
                let rot_quat = Quat::from_array(rotation_quat);
                let scale_vec = Vec3::from_array(scale);
                let shape = crate::build::shapes::shapes()[0].raw();

                self.mcp_bridge.build_tx_mgr.register_rez(position, name, known_local_ids, reply_tx);

                let prim = NewPrim {
                    handle,
                    group_id: self.world.group_for_rez(self.settings.build.rez_under_land_group),
                    pcode: if pcode == 0 { aurora_prim::params::LL_PCODE_VOLUME } else { pcode },
                    material: 3, // Wood default
                    add_flags: 0x02,
                    shape,
                    ray_start: pos_vec,
                    ray_end: pos_vec,
                    ray_target: Uuid::nil(),
                    ray_end_is_intersection: false,
                    bypass_raycast: true,
                    scale: scale_vec,
                    rotation: rot_quat,
                    state: 0,
                };
                self.send(NetCommand::Build(BuildCmd::Add(Box::new(prim))));
                // Immediately check if synchronous DemoSim already added the prim
                self.progress_mcp_state_machines(renderer.as_deref_mut());
            }
            ViewerRequest::PrimTransform { transforms } => {
                let resp = self.handle_mcp_prim_transform(transforms);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimSetShape {
                local_id,
                path_cut,
                profile_cut,
                hollow,
                twist,
                color,
                texture_id,
            } => {
                let resp = self.handle_mcp_prim_set_shape(local_id, path_cut, profile_cut, hollow, twist, color, texture_id);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimLink { local_ids, delink } => {
                let resp = self.handle_mcp_prim_link(local_ids, delink);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimDelete { local_ids } => {
                let resp = self.handle_mcp_prim_delete(local_ids);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LslInspectObjectScripts { object_local_id } => {
                self.handle_mcp_lsl_inspect(object_local_id, reply_tx);
            }
            ViewerRequest::LslReadScript {
                object_local_id,
                script_item_id,
            } => {
                self.handle_mcp_lsl_read(object_local_id, script_item_id, reply_tx);
            }
            ViewerRequest::LslWriteAndCompile {
                object_local_id,
                script_item_id,
                script_name,
                source_code,
                mono,
                compile_target,
                running,
                if_exists,
                experience_id,
            } => {
                // decided on a FRESH listing of the prim's contents: on a stale or
                // empty cache an existing script looked missing (a second copy)
                // or another item looked new (overwritten)
                self.start_mcp_contents(
                    object_local_id,
                    contents::ContentsOp::Script(Box::new(contents::ScriptWrite {
                        script_item_id,
                        script_name,
                        source_code,
                        mono,
                        compile_target,
                        running,
                        if_exists,
                        experience_id,
                    })),
                    reply_tx,
                );
            }
            ViewerRequest::LslListenScriptOutput {
                object_id,
                local_id,
                duration_ms: _,
            } => {
                let resp = self.handle_mcp_lsl_listen_output(object_id, local_id);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LsdInspect {
                object_local_id,
                filter_regex,
                include_protected,
                passphrase,
                limit,
            } => {
                let resp = self.handle_mcp_lsd_inspect(object_local_id, filter_regex, include_protected, passphrase, limit);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LsdMutate {
                object_local_id,
                operations,
            } => {
                let resp = self.handle_mcp_lsd_mutate(object_local_id, operations);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LocalMeshOpen { open } => {
                self.imports.open = open;
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "open": self.imports.open,
                    "entries_count": self.imports.entries.len(),
                }))));
            }
            ViewerRequest::LocalMeshStatus => {
                let entries: Vec<Value> = self
                    .imports
                    .entries
                    .iter()
                    .map(|e| {
                        json!({
                            "id": e.id.to_string(),
                            "name": e.name,
                            "local": e.local,
                            "local_published": e.local_published,
                        })
                    })
                    .collect();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "open": self.imports.open,
                    "busy": self.imports.busy(),
                    "auto_reload": self.settings.imports.local_mesh_auto_reload,
                    "entries_count": entries.len(),
                    "entries": entries,
                }))));
            }
            ViewerRequest::LocalMeshAutoReload { enabled } => {
                self.settings.imports.local_mesh_auto_reload = enabled;
                self.mcp_bridge.local_mesh_auto_reload = enabled;
                let updated_entries = self.imports.set_local_mesh_auto_reload(enabled);
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "auto_reload": self.settings.imports.local_mesh_auto_reload,
                    "updated_entries": updated_entries,
                }))));
            }
            ViewerRequest::ApplyRollbacks { actions } => {
                let restored = self.mcp_apply_rollbacks(actions);
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "restored_count": restored,
                }))));
            }
            // ---- Phase 6: Suite 1 — Direct Asset Upload, LiveMesh, Inventory Rez & Materials ----
            ViewerRequest::LiveMeshControl { action, source_id } => {
                let resp = self.handle_mcp_livemesh_control(&action, source_id);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::AssetUpload {
                action,
                paths,
                choice,
                include_textures,
                include_skin_weights,
                include_joint_positions,
                lock_scale,
                entry_ids,
            } => {
                let resp = self.handle_mcp_asset_upload(
                    &action,
                    paths,
                    choice.as_deref(),
                    include_textures,
                    include_skin_weights,
                    include_joint_positions,
                    lock_scale,
                    entry_ids,
                );
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::InventoryRezObject { item_id, position, select } => {
                self.handle_mcp_inventory_rez_object(item_id, position, select, reply_tx, renderer);
            }
            ViewerRequest::ObjectTakeOrDerez {
                local_id,
                action,
                folder_id,
                folder_name,
                destination_object_id,
            } => {
                self.handle_mcp_object_take_or_derez(local_id, &action, folder_id, folder_name, destination_object_id, reply_tx);
            }
            ViewerRequest::PrimSetMaterial {
                local_id,
                face,
                texture_id,
                material_id,
                color,
                repeats,
                offsets,
                rotation_rad,
                glow,
                fullbright,
                alpha_mode,
                bump_shiny,
            } => {
                let resp = self.handle_mcp_prim_set_material(
                    local_id,
                    face,
                    texture_id,
                    material_id,
                    color,
                    repeats,
                    offsets,
                    rotation_rad,
                    glow,
                    fullbright,
                    alpha_mode,
                    bump_shiny,
                );
                let _ = reply_tx.send(resp);
            }
            // ---- Phase 6: Suite 2 — Remaining 13 Legacy Viewer MCP Tools ----
            ViewerRequest::MeshUploadOpen => {
                self.imports.open(crate::imports::Choice::Mesh);
                self.imports.open = true;
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "open": true,
                    "choice": "mesh",
                }))));
            }
            ViewerRequest::MeshUploadStatus => {
                let resp = self.handle_mcp_mesh_upload_status();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::NativeFileDialogs => {
                let dialogs = self.handle_mcp_native_file_dialogs();
                let _ = reply_tx.send(Ok(ViewerResponse::Json(dialogs)));
            }
            ViewerRequest::NativeFileChoose { dialog_id, filename } => {
                let resp = self.handle_mcp_native_file_choose(dialog_id, &filename);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiInspect { path } => {
                let resp = self.handle_mcp_ui_inspect(&path);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiFind {
                query,
                under,
                search_in,
                match_mode,
                max_depth,
                include_info,
                offset,
                limit,
            } => {
                let resp = self.handle_mcp_ui_find(&query, &under, &search_in, &match_mode, max_depth, include_info, offset, limit);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiClick {
                path,
                button,
                floater,
                observe_path,
            } => {
                let resp = self.handle_mcp_ui_click(&path, &button, floater.as_deref(), observe_path.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiGetValue { path } => {
                let resp = self.handle_mcp_ui_get_value(&path);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiSetText { path, text } => {
                let resp = self.handle_mcp_ui_set_text(&path, &text);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiSelect { path, value } => {
                let resp = self.handle_mcp_ui_select(&path, value);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiPressKey {
                path,
                keysym,
                modifiers,
                observe_path,
            } => {
                let resp = self.handle_mcp_ui_press_key(&path, &keysym, &modifiers, observe_path.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiListMenus { query } => {
                let resp = self.handle_mcp_ui_list_menus(&query);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::UiInvokeMenu { name } => {
                let resp = self.handle_mcp_ui_invoke_menu(&name);
                let _ = reply_tx.send(resp);
            }
            // ---- Phase 6: Suite 3 — In-World Object Interaction, Notecards & Particles ----
            ViewerRequest::ObjectTouch {
                local_id,
                face,
                uv,
                st,
                hold_ms,
            } => {
                self.handle_mcp_object_touch(local_id, face, uv, st, hold_ms, reply_tx);
            }
            ViewerRequest::AvatarSit {
                action,
                target_local_id,
                target_uuid,
                offset,
            } => {
                let resp = self.handle_mcp_avatar_sit(&action, target_local_id, target_uuid, offset);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::NotecardRead { item_id, object_local_id } => {
                let resp = self.handle_mcp_notecard_read(item_id, object_local_id);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::NotecardWrite {
                item_id,
                object_local_id,
                name,
                folder_id,
                body,
            } => {
                self.handle_mcp_notecard_write(item_id, object_local_id, name, folder_id, &body, reply_tx);
            }
            ViewerRequest::PrimSetParticles {
                local_id,
                clear,
                pattern,
                texture_id,
                start_color,
                end_color,
                start_scale,
                end_scale,
                particle_max_age,
                burst_rate,
                burst_part_count,
                burst_radius,
                burst_speed_min,
                burst_speed_max,
                accel,
                omega,
                follow_src,
                follow_velocity,
                interp_color,
                interp_scale,
                emissive,
                ribbon,
            } => {
                self.handle_mcp_prim_set_particles(
                    local_id,
                    clear,
                    pattern.as_deref(),
                    texture_id,
                    start_color,
                    end_color,
                    start_scale,
                    end_scale,
                    particle_max_age,
                    burst_rate,
                    burst_part_count,
                    burst_radius,
                    burst_speed_min,
                    burst_speed_max,
                    accel,
                    omega,
                    follow_src,
                    follow_velocity,
                    interp_color,
                    interp_scale,
                    emissive,
                    ribbon,
                    reply_tx,
                );
            }
            ViewerRequest::ViewerLogin {
                username,
                password,
                location,
                mfa_token,
            } => {
                let resp =
                    self.handle_mcp_viewer_login(username.as_deref(), password.as_deref(), location.as_deref(), mfa_token.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ViewerShutdown => {
                let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                    "status": "shutting_down",
                    "message": "Viewer clean shutdown initiated."
                }))));
                if crate::cli::get().headless {
                    self.mcp_bridge.shutdown_requested = true;
                } else {
                    self.exit_prompt.request();
                    self.confirm_exit(crate::ui::exit::Action::Quit);
                }
            }
            // ---- Phase 7: Physics Flags, Metadata, Animations & Economy ----
            ViewerRequest::PrimSetPhysicsProperties {
                local_id,
                physics,
                temporary,
                phantom,
                shape_type,
                density,
                friction,
                restitution,
                gravity_multiplier,
                animated_mesh,
            } => {
                self.handle_mcp_prim_set_physics_properties(
                    local_id,
                    physics,
                    temporary,
                    phantom,
                    shape_type.as_deref(),
                    density,
                    friction,
                    restitution,
                    gravity_multiplier,
                    animated_mesh,
                    reply_tx,
                );
            }
            ViewerRequest::PrimSetMetadata {
                local_id,
                name,
                description,
            } => {
                let resp = self.handle_mcp_prim_set_metadata(local_id, name.as_deref(), description.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::AvatarAnimationPlay { animation, loop_anim } => {
                let resp = self.handle_mcp_avatar_animation_play(&animation, loop_anim.unwrap_or(true));
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::AvatarAnimationStop { animation } => {
                let resp = self.handle_mcp_avatar_animation_stop(&animation);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::AvatarAnimationsList => {
                let resp = self.handle_mcp_avatar_animations_list();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EconomyGetBalance => {
                let resp = self.handle_mcp_economy_get_balance();
                let _ = reply_tx.send(resp);
            }
            // ---- Phase 8: Land, Parcel & Estate Suite ----
            ViewerRequest::ParcelInfoQuery => {
                let resp = self.handle_mcp_parcel_info();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ParcelSetMusic { music_url } => {
                let resp = self.handle_mcp_parcel_set_music(&music_url);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ParcelSetProperties { name, description, flags } => {
                let resp = self.handle_mcp_parcel_set_properties(name.as_deref(), description.as_deref(), flags);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ParcelAccessListModify { action, list, avatar_uuid } => {
                let resp = self.handle_mcp_parcel_access_list_modify(&action, &list, &avatar_uuid);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ParcelEject { target_uuid, ban } => {
                let resp = self.handle_mcp_parcel_eject(&target_uuid, ban);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EconomyPayAvatar {
                target_uuid,
                amount,
                message,
            } => {
                let resp = self.handle_mcp_economy_pay_avatar(&target_uuid, amount, message);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EconomyPayObject {
                target_local_id,
                amount,
                description,
            } => {
                let resp = self.handle_mcp_economy_pay_object(target_local_id, amount, description);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::GroupsList => {
                let resp = self.handle_mcp_groups_list();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::GroupsActivate { group_uuid } => {
                let resp = self.handle_mcp_groups_activate(&group_uuid);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::FriendsList { online_only } => {
                let resp = self.handle_mcp_friends_list(online_only);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EnvironmentGet => {
                let resp = self.handle_mcp_environment_get();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EnvironmentSetTime { preset, time_of_day } => {
                let resp = self.handle_mcp_environment_set_time(preset.as_deref(), time_of_day);
                self.mcp_bridge.last_offscreen_render = None;
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::EnvironmentApplyPreset {
                preset,
                sky_uuid,
                water_uuid,
            } => {
                let resp = self.handle_mcp_environment_apply_preset(preset.as_deref(), sky_uuid.as_deref(), water_uuid.as_deref());
                self.mcp_bridge.last_offscreen_render = None;
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::VoiceStatus => {
                let resp = self.handle_mcp_voice_status();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::VoiceParticipantsList => {
                let resp = self.handle_mcp_voice_participants_list();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::VoiceSetUserVolume { avatar_uuid, volume } => {
                let resp = self.handle_mcp_voice_set_user_volume(&avatar_uuid, volume);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::VoiceSetUserMute { avatar_uuid, mute } => {
                let resp = self.handle_mcp_voice_set_user_mute(&avatar_uuid, mute);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::VoiceTransmit { transmitting } => {
                let resp = self.handle_mcp_voice_transmit(transmitting, lease_id.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::Raycast {
                mode,
                origin,
                target,
                direction,
                max_distance,
                include_avatars,
                include_terrain,
                include_phantom,
            } => {
                let resp = self.handle_mcp_raycast(
                    &mode,
                    origin,
                    target,
                    direction,
                    max_distance,
                    include_avatars,
                    include_terrain,
                    include_phantom,
                );
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ObjectInspect {
                local_id,
                object_uuid,
                fetch,
                timeout_ms,
            } => {
                self.start_mcp_object_inspect(local_id, object_uuid, fetch, timeout_ms, reply_tx);
            }
            ViewerRequest::RegionInfo { x, y } => {
                let resp = self.handle_mcp_region_info(x, y);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::MapLookup {
                name,
                grid_x,
                grid_y,
                timeout_ms,
            } => {
                self.start_mcp_map_lookup(name, grid_x, grid_y, timeout_ms, reply_tx);
            }
            ViewerRequest::SearchPeople {
                query,
                resolve_uuids,
                timeout_ms,
            } => {
                self.start_mcp_search_people(query, resolve_uuids, timeout_ms, reply_tx);
            }
            ViewerRequest::SearchPlaces {
                query,
                category,
                pg,
                mature,
                adult,
                timeout_ms,
            } => {
                self.start_mcp_search_places(query, category, pg, mature, adult, timeout_ms, reply_tx);
            }
            ViewerRequest::AvatarProfile {
                agent_id,
                refresh,
                timeout_ms,
            } => {
                self.start_mcp_avatar_profile(agent_id, refresh, timeout_ms, reply_tx);
            }
            ViewerRequest::MediaInfo {
                local_id,
                object_uuid,
                timeout_ms,
            } => {
                self.start_mcp_media_info(local_id, object_uuid, timeout_ms, reply_tx);
            }
            ViewerRequest::ImSessionsList => {
                let _ = reply_tx.send(Ok(self.handle_mcp_im_sessions_list()));
            }
            ViewerRequest::ImSessionRead { session_id, limit } => {
                let resp = self.handle_mcp_im_session_read(session_id, limit);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ImSessionSend {
                session_id,
                group_id,
                target_uuid,
                participants,
                message,
                action,
            } => {
                let resp = self.handle_mcp_im_session_send(session_id, group_id, target_uuid, participants, message, &action);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ImTyping {
                target_uuid,
                session_id,
                typing,
            } => {
                let resp = self.handle_mcp_im_typing(target_uuid, session_id, typing);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::SocialOffersList => {
                let _ = reply_tx.send(Ok(self.handle_mcp_social_offers_list()));
            }
            ViewerRequest::SocialOfferRespond { notification_id, accept } => {
                let resp = self.handle_mcp_social_offer_respond(notification_id, accept);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::TeleportOffer {
                target_uuids,
                message,
                mode,
            } => {
                let resp = self.handle_mcp_teleport_offer(target_uuids, message, &mode);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LandmarkCreate {
                name,
                folder_id,
                folder_path,
                timeout_ms,
            } => {
                self.start_mcp_landmark_create(name, folder_id, folder_path, timeout_ms, reply_tx);
            }
            ViewerRequest::TeleportLandmark { item_id, op_id } => {
                let resp = self.handle_mcp_teleport_landmark(item_id);
                if resp.is_ok() {
                    self.mcp_bridge.active_teleport_op = (op_id != 0).then_some(op_id);
                }
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::SetHome => {
                let resp = self.handle_mcp_set_home();
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::TeleportHome { op_id } => {
                let resp = self.handle_mcp_teleport_home();
                if resp.is_ok() {
                    self.mcp_bridge.active_teleport_op = (op_id != 0).then_some(op_id);
                }
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimDuplicate {
                local_ids,
                offset,
                select_copy,
                timeout_ms,
            } => {
                self.start_mcp_prim_duplicate(local_ids, offset, select_copy, timeout_ms, reply_tx);
            }
            ViewerRequest::PrimSelect { action, local_ids, extend } => {
                let resp = self.handle_mcp_prim_select(&action, local_ids, extend);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::LinksetTransform {
                root_local_id,
                local_ids,
                translate,
                rotate_deg,
                pivot,
                scale_factor,
            } => {
                let resp = self.handle_mcp_linkset_transform(root_local_id, local_ids, translate, rotate_deg, pivot, scale_factor);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::BuildTransaction { ops, dry_run } => {
                let resp = self.handle_mcp_build_transaction(ops, dry_run);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ScriptReset {
                local_id,
                object_uuid,
                item_id,
                script_name,
            } => {
                let resp = self.handle_mcp_script_reset(local_id, object_uuid, item_id, script_name.as_deref());
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::ScriptSetRunning {
                local_id,
                object_uuid,
                item_id,
                script_name,
                running,
            } => {
                let resp = self.handle_mcp_script_set_running(local_id, object_uuid, item_id, script_name.as_deref(), running);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimSetGltfMaterial {
                local_id,
                face,
                asset_id,
                clear_override,
                spec,
            } => {
                let resp = self.handle_mcp_prim_set_gltf_material(local_id, face, asset_id, clear_override, &spec);
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::PrimSetMedia {
                local_id,
                face,
                clear,
                spec,
            } => {
                self.start_mcp_prim_set_media(local_id, face, clear, spec, reply_tx);
            }
            ViewerRequest::PrimSetSculpt {
                local_id,
                sculpt_texture,
                sculpt_type,
                invert,
                mirror,
                clear_sculpt,
                flexible,
                light,
            } => {
                let resp = self.handle_mcp_prim_set_sculpt(
                    local_id,
                    sculpt_texture,
                    sculpt_type.as_deref(),
                    invert,
                    mirror,
                    clear_sculpt,
                    flexible,
                    light,
                );
                let _ = reply_tx.send(resp);
            }
            ViewerRequest::InventoryCreateFolder {
                name,
                parent_id,
                parent_path,
                timeout_ms,
            } => {
                self.start_mcp_inventory_create_folder(name, parent_id, parent_path, timeout_ms, reply_tx);
            }
            ViewerRequest::InventoryMove {
                ids,
                target_folder_id,
                target_folder_path,
                timeout_ms,
            } => {
                self.start_mcp_inventory_move(ids, target_folder_id, target_folder_path, timeout_ms, reply_tx);
            }
            ViewerRequest::InventoryRename {
                id,
                name,
                description,
                timeout_ms,
            } => {
                self.start_mcp_inventory_rename(id, name, description, timeout_ms, reply_tx);
            }
            ViewerRequest::InventoryCopy {
                ids,
                target_folder_id,
                target_folder_path,
                as_links,
            } => {
                let resp = self.handle_mcp_inventory_copy(ids, target_folder_id, target_folder_path, as_links);
                let _ = reply_tx.send(resp);
            }
        }
    }

    fn handle_mcp_settings_query(&self, search: &str, modified_only: bool, limit: usize) -> ViewerResponse {
        let defaults = crate::settings::registry::defaults();
        let entries = crate::settings::registry::entries(&self.settings, &defaults);
        let needle = search.to_ascii_lowercase();
        let matched: Vec<Value> = entries
            .into_iter()
            .filter(|e| !modified_only || e.changed())
            .filter(|e| needle.is_empty() || e.key.to_ascii_lowercase().contains(&needle))
            .take(limit)
            .map(|e| {
                let modified = e.changed();
                let group = e.key.split('.').next().unwrap_or("general").to_string();
                json!({
                    "key": e.key,
                    "group": group,
                    "kind": format!("{:?}", e.kind),
                    "value": e.value,
                    "default": e.default,
                    "modified": modified,
                    "locked": false,
                })
            })
            .collect();
        ViewerResponse::Json(json!({
            "count": matched.len(),
            "settings": matched,
        }))
    }

    fn handle_mcp_setting_get(&self, key: &str) -> Result<ViewerResponse, McpError> {
        let defaults = crate::settings::registry::defaults();
        let entries = crate::settings::registry::entries(&self.settings, &defaults);
        let found = entries
            .into_iter()
            .find(|e| e.key.eq_ignore_ascii_case(key) || e.key.rsplit('.').next().is_some_and(|leaf| leaf.eq_ignore_ascii_case(key)));
        match found {
            Some(e) => {
                let modified = e.changed();
                let group = e.key.split('.').next().unwrap_or("general").to_string();
                Ok(ViewerResponse::Json(json!({
                    "key": e.key,
                    "group": group,
                    "kind": format!("{:?}", e.kind),
                    "value": e.value,
                    "default": e.default,
                    "modified": modified,
                    "locked": false,
                })))
            }
            None => Err(McpError::InvalidParams(format!("Unknown viewer setting '{key}'"))),
        }
    }

    fn handle_mcp_setting_set(&mut self, key: &str, value: Value) -> Result<ViewerResponse, McpError> {
        let defaults = crate::settings::registry::defaults();
        let previous = crate::settings::registry::entries(&self.settings, &defaults)
            .into_iter()
            .find(|e| e.key.eq_ignore_ascii_case(key) || e.key.rsplit('.').next().is_some_and(|leaf| leaf.eq_ignore_ascii_case(key)))
            .map(|e| (e.key, e.value));
        let Some((canonical_key, prev_val)) = previous else {
            return Err(McpError::InvalidParams(format!("Unknown viewer setting '{key}'")));
        };
        let extra = self.mcp_bridge.effective_policy().settings_allow_csv();
        if mcp_setting_protected(&canonical_key, &extra) {
            return Err(McpError::PermissionDenied(format!(
                "Setting '{canonical_key}' is security-sensitive (login, updates, network, payments, RLVa, filters, \
                 external programs) and cannot be changed via MCP unless listed in AURORA_MCP_SETTINGS_ALLOW"
            )));
        }
        // the same RLVa locks as Preferences and the Debug Settings window
        let locks = crate::settings::registry::Locks {
            camera_preset: self.world.rlva.camera_preset_locked(Uuid::nil()),
            camera_fov: false,
            sendim: self.world.rlva.has("sendim"),
            restricted: !self.world.rlva.restrictions().is_empty(),
        };
        if locks.locked(&canonical_key) {
            return Err(McpError::PermissionDenied(format!(
                "Setting '{canonical_key}' is locked by an RLVa restriction"
            )));
        }
        match crate::settings::registry::set(&mut self.settings, &canonical_key, value.clone()) {
            Ok(()) => {
                // applied and saved by the frame's settings pass, as a
                // change made in Preferences or Debug Settings
                self.folders.settings_changed = true;
                Ok(ViewerResponse::SettingMutated {
                    key: canonical_key,
                    previous_value: prev_val,
                    current_value: value,
                })
            }
            Err(err) => Err(McpError::InvalidParams(format!("Failed to set '{canonical_key}': {err}"))),
        }
    }

    fn handle_legacy_viewer_call(&mut self, api: &str, operation: &str, arguments: &Value) -> Result<ViewerResponse, McpError> {
        let op = operation.to_ascii_lowercase();
        match (api, op.as_str()) {
            ("LLAppViewer", "getstatus") => {
                let pos = self.world.agent.position;
                let region_name = if self.in_world() { self.world.region_name() } else { String::new() };
                Ok(ViewerResponse::Json(json!({
                    "connected": self.in_world(),
                    "agent_id": self.world.agent_id.to_string(),
                    "region_name": region_name,
                    "position": [pos.x, pos.y, pos.z],
                })))
            }
            ("LLAppViewer", "getversion") => Ok(ViewerResponse::Json(json!({
                "name": "Aurora Viewer",
                "version": aurora_version::version(),
            }))),
            ("LLViewerControl", "get") => {
                let key = arguments
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpError::InvalidParams("missing 'key'".into()))?;
                self.handle_mcp_setting_get(key)
            }
            ("LLViewerControl", "list") => {
                let search = arguments.get("search").and_then(Value::as_str).unwrap_or("");
                let modified_only = arguments.get("modified_only").and_then(Value::as_bool).unwrap_or(false);
                let limit = arguments.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 500) as usize;
                Ok(self.handle_mcp_settings_query(search, modified_only, limit))
            }
            ("LLViewerControl", "set") => {
                let key = arguments
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpError::InvalidParams("missing 'key'".into()))?;
                let value = arguments
                    .get("value")
                    .cloned()
                    .ok_or_else(|| McpError::InvalidParams("missing 'value'".into()))?;
                self.handle_mcp_setting_set(key, value)
            }
            ("LLAgent", "getposition") => {
                let pos = self.world.agent.position;
                Ok(ViewerResponse::Json(json!({
                    "connected": self.in_world(),
                    "agent_id": self.world.agent_id.to_string(),
                    "position": [pos.x, pos.y, pos.z],
                })))
            }
            ("LLFloaterReg", "list") => Ok(ViewerResponse::Json(json!({
                "floaters": self.collect_floater_list(),
            }))),
            ("LLFloaterReg", "open") => {
                let name = arguments.get("name").and_then(Value::as_str).unwrap_or("inventory");
                let open = arguments.get("open").and_then(Value::as_bool).unwrap_or(true);
                self.set_floater_open(name, open)
            }
            ("Aurora.Build", "set_animated_mesh" | "setanimatedmesh") => {
                let raw_id = arguments
                    .get("local_id")
                    .and_then(|v| v.as_u64())
                    .ok_or_else(|| McpError::InvalidParams("missing 'local_id'".into()))?;
                let local_id = u32::try_from(raw_id).map_err(|_| McpError::InvalidParams(format!("local_id out of range: {raw_id}")))?;
                let enabled = arguments
                    .get("enabled")
                    .or_else(|| arguments.get("animated_mesh"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                self.handle_mcp_set_animated_mesh(local_id, enabled)
            }
            ("Aurora.Imports", "set_mesh_options" | "setmeshoptions") => {
                let raw_ids: Vec<String> = match arguments.get("entry_ids") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(arr)) => {
                        let mut ids = Vec::with_capacity(arr.len());
                        for item in arr {
                            let s = item
                                .as_str()
                                .ok_or_else(|| McpError::InvalidParams("entry_ids must be an array of UUID strings".into()))?;
                            ids.push(s.to_owned());
                        }
                        ids
                    }
                    Some(_) => {
                        return Err(McpError::InvalidParams("entry_ids must be an array of UUID strings".into()));
                    }
                };
                let ids = self.parse_import_entry_ids(&raw_ids)?;
                self.apply_mesh_upload_options(
                    &ids,
                    arguments.get("include_textures").and_then(|v| v.as_bool()),
                    arguments.get("include_skin_weights").and_then(|v| v.as_bool()),
                    arguments.get("include_joint_positions").and_then(|v| v.as_bool()),
                    arguments.get("lock_scale").and_then(|v| v.as_bool()),
                );
                self.handle_mcp_mesh_upload_status()
            }
            _ => Err(McpError::InvalidParams(format!(
                "Unknown viewer_call '{api}.{operation}'. Call viewer_api_inspect to list supported operations."
            ))),
        }
    }

    fn handle_mcp_rlva_execute(&mut self, commands: Vec<String>) -> Result<ViewerResponse, McpError> {
        if !self.settings.rlva_enabled {
            return Err(McpError::PermissionDenied(
                "RLVa is disabled in viewer settings; enable RLVa manually before using rlva_execute".into(),
            ));
        }
        let source_id = Uuid::from_u128(0x726c7661);
        let mut executed = Vec::new();
        for cmd_str in commands {
            let normalized = if cmd_str.starts_with('@') { cmd_str } else { format!("@{cmd_str}") };
            self.world.apply(NetEvent::Chat(aurora_net::ChatMessage {
                from_name: "MCP RLVa Controller".to_owned(),
                source_id,
                owner_id: self.world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: self.world.agent.position,
                message: normalized.clone(),
            }));
            executed.push(normalized);
        }
        self.rlva_camera_commands();

        let mut replies = Vec::new();
        for cmd in &self.world.rlva.out {
            match cmd {
                NetCommand::ChatReply { channel, message } => {
                    replies.push(json!({
                        "channel": channel,
                        "reply": message,
                    }));
                }
                NetCommand::ImReply { to, message, .. } => {
                    replies.push(json!({
                        "to": to.to_string(),
                        "reply": message,
                    }));
                }
                _ => {}
            }
        }

        let active_restrictions: Vec<Value> = self
            .world
            .rlva
            .restrictions()
            .into_iter()
            .map(|(obj, rules)| {
                json!({
                    "source_id": obj.to_string(),
                    "rules": rules,
                })
            })
            .collect();

        Ok(ViewerResponse::Json(json!({
            "executed": executed,
            "source_id": source_id.to_string(),
            "replies": replies,
            "active_restrictions": active_restrictions,
        })))
    }

    fn handle_mcp_poser_inspect(&self, subject_id: Uuid) -> Result<ViewerResponse, McpError> {
        let rig = &self.world.avatar_lib.rig;
        let pose = if let Some(override_pose) = self.mcp_bridge.mcp_poses.get(&subject_id) {
            (**override_pose).clone()
        } else if let Some(scene_pose) = self.scene.poser.get(&subject_id) {
            (**scene_pose).clone()
        } else {
            crate::ik_edit::Frame::subject(&self.world, subject_id)
                .and_then(|frame| crate::ik_edit::poser::SubjectPose::capture(rig, &frame))
                .ok_or_else(|| McpError::InvalidParams("Subject skeleton not available".into()))?
        };

        let mut pairs: Vec<(&String, &usize)> = rig.names.iter().collect();
        pairs.sort_by_key(|(_, idx)| **idx);
        let mut joints = Vec::new();
        for (name, &idx) in pairs {
            let rot = pose.rotations.get(idx).copied().unwrap_or(Quat::IDENTITY);
            let (rx, ry, rz) = rot.to_euler(EulerRot::XYZ);
            let pos = pose.positions.get(idx).copied().unwrap_or(Vec3::ZERO);
            let scale = pose.scales.get(idx).copied().unwrap_or(Vec3::ONE);
            joints.push(json!({
                "index": idx,
                "name": name,
                "rotation_euler_deg": [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()],
                "rotation_quat": [rot.x, rot.y, rot.z, rot.w],
                "position_offset": [pos.x, pos.y, pos.z],
                "scale": [scale.x, scale.y, scale.z],
            }));
        }

        Ok(ViewerResponse::Json(json!({
            "subject_id": subject_id.to_string(),
            "joint_count": joints.len(),
            "joints": joints,
        })))
    }

    fn handle_mcp_poser_set_bones(&mut self, subject_id: Uuid, transforms: Vec<BoneTransform>) -> Result<ViewerResponse, McpError> {
        let rig = &self.world.avatar_lib.rig;
        let mut pose = if let Some(existing) = self.mcp_bridge.mcp_poses.get(&subject_id) {
            (**existing).clone()
        } else if let Some(scene_pose) = self.scene.poser.get(&subject_id) {
            (**scene_pose).clone()
        } else {
            crate::ik_edit::Frame::subject(&self.world, subject_id)
                .and_then(|frame| crate::ik_edit::poser::SubjectPose::capture(rig, &frame))
                .ok_or_else(|| McpError::InvalidParams("Subject skeleton not available".into()))?
        };

        let mut modified_bones = Vec::new();

        for transform in transforms {
            let Some(&joint_idx) = rig.names.get(&transform.bone_name) else {
                return Err(McpError::InvalidParams(format!(
                    "Unknown avatar skeleton joint '{}'",
                    transform.bone_name
                )));
            };
            if let Some(quat) = transform.rotation_quat
                && let Some(slot) = pose.rotations.get_mut(joint_idx)
            {
                *slot = Quat::from_array(quat).normalize();
            } else if let Some(euler_deg) = transform.rotation_euler_deg
                && let Some(slot) = pose.rotations.get_mut(joint_idx)
            {
                *slot = Quat::from_euler(
                    EulerRot::XYZ,
                    euler_deg[0].to_radians(),
                    euler_deg[1].to_radians(),
                    euler_deg[2].to_radians(),
                );
            }
            if let Some(pos) = transform.position_offset
                && let Some(slot) = pose.positions.get_mut(joint_idx)
            {
                *slot = Vec3::from_array(pos);
            }
            if let Some(scale) = transform.scale
                && let Some(slot) = pose.scales.get_mut(joint_idx)
            {
                *slot = Vec3::from_array(scale);
            }
            pose.locks.remove(&joint_idx);
            modified_bones.push(transform.bone_name);
        }

        self.mcp_bridge.mcp_poses.insert(subject_id, Arc::new(pose));

        Ok(ViewerResponse::PoserMutated {
            state: json!({
                "subject_id": subject_id.to_string(),
                "modified_bones": modified_bones,
            }),
        })
    }

    fn spawn_normalized_depth_frame(
        &self,
        width: u32,
        height: u32,
        renderer: Option<&Renderer>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let Some(slot) = DepthCaptureSlot::try_acquire() else {
            let _ = reply_tx.send(Err(McpError::RateLimited {
                category: "viewport_capture".into(),
                retry_after_ms: 250,
                detail: format!("depth capture busy ({MAX_CONCURRENT_DEPTH_CAPTURES} in flight)"),
            }));
            return;
        };
        let w = width.clamp(32, 1024);
        let h = height.clamp(32, 1024);
        let (win_w, win_h) = renderer.map_or((1280, 720), |r| r.size());
        let aspect = win_w.max(1) as f32 / win_h.max(1) as f32;
        let view_proj = self.camera.proj(aspect) * self.camera.view();
        let inv_vp = view_proj.inverse();
        let cam_pos = self.camera.position;
        let cam_target = self.camera.target;
        let near = self.camera.near.max(0.1);
        let far = self.settings.draw_distance.max(near + 1.0);
        let ground_z = self.world.ground_height(cam_pos).unwrap_or(20.0);
        let in_demo_mode = self.demo;

        let spheres: Vec<(Vec3, f32)> = self
            .world
            .objects
            .iter()
            .filter(|(_, o)| o.attachment_point() == 0)
            .filter_map(|(idx, o)| {
                let pos = crate::build::replace::region_transform(&self.world, idx)
                    .map(|(p, _)| p)
                    .unwrap_or(o.position);
                let radius = (o.scale.length() * 0.5).max(0.25);
                if pos.distance(cam_pos) <= far + radius {
                    Some((pos, radius))
                } else {
                    None
                }
            })
            .collect();

        let spawned = std::thread::Builder::new().name("mcp-depth-capture".into()).spawn(move || {
            let _slot = slot;
            let mut rgba = vec![255u8; (w * h * 4) as usize];
            for py in 0..h {
                let ndc_y = 1.0 - 2.0 * ((py as f32 + 0.5) / h as f32);
                for px in 0..w {
                    let ndc_x = 2.0 * ((px as f32 + 0.5) / w as f32) - 1.0;
                    let far_clip = inv_vp * glam::Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
                    let far_world = far_clip.truncate() / far_clip.w.max(1e-6);
                    let ray_dir = (far_world - cam_pos).normalize_or_zero();

                    let mut best_t = far;
                    for &(center, radius) in &spheres {
                        let oc = cam_pos - center;
                        let b = oc.dot(ray_dir);
                        let c = oc.dot(oc) - radius * radius;
                        let disc = b * b - c;
                        if disc >= 0.0 {
                            let t = -b - disc.sqrt();
                            if t >= near && t < best_t {
                                best_t = t;
                            }
                        }
                    }

                    if ray_dir.z.abs() > 1e-4 {
                        let t_ground = (ground_z - cam_pos.z) / ray_dir.z;
                        if t_ground >= near && t_ground < best_t {
                            best_t = t_ground;
                        }
                    }

                    let norm = ((best_t - near) / (far - near)).clamp(0.0, 1.0);
                    let val = ((1.0 - norm) * 255.0).round() as u8;
                    let idx = ((py * w + px) * 4) as usize;
                    rgba[idx] = val;
                    rgba[idx + 1] = val;
                    rgba[idx + 2] = val;
                    rgba[idx + 3] = 255;
                }
            }

            let frame = RawCapturedFrame {
                width: w,
                height: h,
                buffer_type: CaptureBufferType::DepthApprox,
                rgba_bytes: rgba,
                near_clip: near,
                far_clip: far,
                camera_position: [cam_pos.x, cam_pos.y, cam_pos.z],
                camera_focus: [cam_target.x, cam_target.y, cam_target.z],
                in_demo_mode,
            };
            let _ = reply_tx.send(Ok(ViewerResponse::FrameCaptured(frame)));
        });
        if let Err(err) = spawned {
            log::warn!("failed to spawn mcp-depth-capture thread: {err}");
        }
    }

    fn inventory_item_type_str(asset_type: i32, inv_type: i32) -> &'static str {
        match inv_type {
            10 => "script",
            6 => "object",
            7 => "notecard",
            0 => "texture",
            1 => "sound",
            2 => "calling_card",
            3 => "landmark",
            18 => "wearable",
            19 => "animation",
            20 => "gesture",
            22 => "mesh",
            25 => "settings",
            26 => "material",
            _ => match asset_type {
                0 | 12 => "texture",
                1 | 17 => "sound",
                2 => "calling_card",
                3 => "landmark",
                4 | 10 | 11 => "script",
                5 => "clothing",
                6 => "object",
                7 => "notecard",
                13 => "bodypart",
                20 => "animation",
                21 => "gesture",
                24 => "link",
                25 => "link_folder",
                49 => "mesh",
                56 => "settings",
                57 => "material",
                _ => "unknown",
            },
        }
    }

    /// radar_scan_objects' rows, and the UUIDs of objects in range that still
    /// have no properties (their names are asked for).
    fn mcp_radar_objects(&mut self, max_radius_m: f32, root_only: bool, name_filter: Option<String>, limit: usize) -> (Value, Vec<Uuid>) {
        self.mcp_radar_objects_ask(max_radius_m, root_only, name_filter, limit, true)
    }

    /// The same, without asking for names again (while waiting for them).
    fn mcp_radar_objects_quiet(
        &mut self,
        max_radius_m: f32,
        root_only: bool,
        name_filter: Option<String>,
        limit: usize,
    ) -> (Value, Vec<Uuid>) {
        self.mcp_radar_objects_ask(max_radius_m, root_only, name_filter, limit, false)
    }

    fn mcp_radar_objects_ask(
        &mut self,
        max_radius_m: f32,
        root_only: bool,
        name_filter: Option<String>,
        limit: usize,
        ask: bool,
    ) -> (Value, Vec<Uuid>) {
        let me = self.world.agent.position;
        let needle = name_filter.unwrap_or_default().to_ascii_lowercase();
        let mut missing_props = Vec::new();
        let mut candidates: Vec<(f32, usize, Vec3)> = Vec::new();
        for (idx, o) in self.world.objects.iter() {
            if o.is_avatar() || (root_only && o.parent_id != 0) {
                continue;
            }
            let world_pos = crate::build::replace::region_transform(&self.world, idx)
                .map(|(p, _)| p)
                .unwrap_or(o.position);
            let dist = world_pos.distance(me);
            if dist > max_radius_m {
                continue;
            }
            let props = self.build.props.get(&o.full_id);
            if props.is_none() {
                missing_props.push((dist, o.key.region, o.full_id));
            }
            let name_known = props.is_some_and(|p| !p.name.is_empty());
            // an object not named yet is kept (name_known: false) so the scan waits for
            // its name instead of filtering it out under "Prim <id>"
            if name_known && !needle.is_empty() {
                let Some(p) = props else { continue };
                if !contains_ascii_case_insensitive(&p.name, &needle) {
                    continue;
                }
            }
            candidates.push((dist, idx, world_pos));
        }
        missing_props.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, handle, object) in missing_props.into_iter().take(if ask { 64 } else { 0 }) {
            self.send(NetCommand::RequestObjectProperties { handle, object });
        }
        if limit == 0 {
            candidates.clear();
        } else if candidates.len() > limit {
            candidates.select_nth_unstable_by(limit, |a, b| a.0.total_cmp(&b.0));
            candidates.truncate(limit);
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut objects = Vec::with_capacity(candidates.len());
        let mut unknown_uuids = Vec::new();
        for (dist, idx, world_pos) in candidates {
            let Some(o) = self.world.objects.get(idx) else {
                continue;
            };
            let props = self.build.props.get(&o.full_id);
            let obj_name = props
                .map(|p| p.name.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let t = o.text.lines().next().unwrap_or("").trim();
                    (!t.is_empty()).then(|| t.to_owned())
                })
                .unwrap_or_else(|| format!("Prim {}", o.key.local_id));
            let name_known = props.is_some_and(|p| !p.name.is_empty());
            if !name_known {
                unknown_uuids.push(o.full_id);
            }
            let desc = props.map(|p| p.description.clone()).unwrap_or_default();
            let owner_id = if !o.owner_id.is_nil() {
                o.owner_id
            } else {
                props.map(|p| p.owner_id).unwrap_or(Uuid::nil())
            };
            let attach_pt = o.attachment_point();
            let attach_name = (attach_pt != 0).then(|| {
                self.world
                    .avatar_lib
                    .attach_names
                    .get(&attach_pt)
                    .cloned()
                    .unwrap_or_else(|| format!("Point {attach_pt}"))
            });
            objects.push(json!({
                "local_id": o.key.local_id,
                "uuid": o.full_id.to_string(),
                "parent_id": o.parent_id,
                "name": obj_name,
                // false: "Prim <local_id>" stands in until the simulator names it
                "name_known": name_known,
                "description": desc,
                "position": [world_pos.x, world_pos.y, world_pos.z],
                "local_position": [o.position.x, o.position.y, o.position.z],
                "rotation_quat": [o.rotation.x, o.rotation.y, o.rotation.z, o.rotation.w],
                "scale": [o.scale.x, o.scale.y, o.scale.z],
                "distance_m": (dist * 100.0).round() / 100.0,
                "attachment_point": attach_pt,
                "attachment_point_name": attach_name,
                "is_mesh": o.volume.is_mesh(),
                "animated_mesh": object_is_animated_mesh(o),
                "owner_id": owner_id.to_string(),
            }));
        }
        (
            json!({
                "count": objects.len(),
                "objects": objects,
                "names_pending": unknown_uuids.len(),
            }),
            unknown_uuids,
        )
    }

    fn handle_mcp_inventory_browse(
        &self,
        folder_uuid: Option<Uuid>,
        search_query: Option<String>,
        asset_type_filter: Option<String>,
        worn_only: bool,
        depth: usize,
        limit: usize,
    ) -> Result<ViewerResponse, McpError> {
        let inv = &self.world.inventory;
        let query = search_query.unwrap_or_default().to_ascii_lowercase();
        let type_filter = asset_type_filter.unwrap_or_default().to_ascii_lowercase();
        let worn_set: Option<HashSet<Uuid>> =
            worn_only.then(|| crate::ui::appearance::items::worn_labels(&self.world).into_keys().collect());
        let asset_ids = crate::world::inventory::asset_ids::AssetIds::of(&self.world);

        let matches_type = |asset_type: i32| -> bool {
            if type_filter.is_empty() || type_filter == "all" {
                return true;
            }
            match type_filter.as_str() {
                "texture" => asset_type == 0,
                "sound" => asset_type == 1,
                "landmark" => asset_type == 3,
                "clothing" => asset_type == 5,
                "object" => asset_type == 6,
                "notecard" => asset_type == 7,
                "lsl" | "script" => asset_type == 10,
                "bodypart" => asset_type == 13,
                "animation" => asset_type == 20,
                "gesture" => asset_type == 21,
                "mesh" => asset_type == 49,
                "settings" => asset_type == 56,
                "material" => asset_type == 57,
                _ => true,
            }
        };

        let scope_folders: Option<HashSet<Uuid>> = (worn_only || !query.is_empty()).then_some(folder_uuid).flatten().map(|root| {
            let mut allowed = HashSet::new();
            let mut stack = vec![root];
            while let Some(fid) = stack.pop() {
                if allowed.insert(fid)
                    && let Some(f) = inv.folders.get(&fid)
                {
                    for &child in &f.children {
                        stack.push(child);
                    }
                }
            }
            // Include folders whose parent chain points into `allowed` even if `children` wasn't hydrated.
            let mut grew = true;
            while grew {
                grew = false;
                for f in inv.folders.values() {
                    if allowed.contains(&f.info.parent) && allowed.insert(f.info.id) {
                        grew = true;
                    }
                }
            }
            allowed
        });

        let mut folders_out = Vec::new();
        let mut items_out = Vec::new();

        if worn_only && query.is_empty() {
            if let Some(worn) = &worn_set {
                for id in worn {
                    if let Some(item) = inv.items.get(id)
                        && scope_folders.as_ref().is_none_or(|scope| scope.contains(&item.parent))
                        && matches_type(item.asset_type)
                    {
                        items_out.push(self.serialize_inventory_item(item, &asset_ids));
                        if items_out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        } else if !query.is_empty() {
            for folder in inv.folders.values() {
                if scope_folders
                    .as_ref()
                    .is_some_and(|scope| !scope.contains(&folder.info.id) || Some(folder.info.id) == folder_uuid)
                {
                    continue;
                }
                if contains_ascii_case_insensitive(&folder.info.name, &query) {
                    folders_out.push(json!({
                        "uuid": folder.info.id.to_string(),
                        "parent_id": folder.info.parent.to_string(),
                        "path": self.inventory_folder_path(folder.info.id),
                        "name": folder.info.name,
                        "type_default": folder.info.type_default,
                        "library": folder.library,
                    }));
                    if folders_out.len() >= limit {
                        break;
                    }
                }
            }
            for item in inv.items.values() {
                if scope_folders.as_ref().is_some_and(|scope| !scope.contains(&item.parent)) {
                    continue;
                }
                if worn_set.as_ref().is_some_and(|ws| !ws.contains(&item.id)) {
                    continue;
                }
                if !matches_type(item.asset_type) {
                    continue;
                }
                if contains_ascii_case_insensitive(&item.name, &query) || contains_ascii_case_insensitive(&item.desc, &query) {
                    items_out.push(self.serialize_inventory_item(item, &asset_ids));
                    if items_out.len() >= limit {
                        break;
                    }
                }
            }
        } else {
            let max_depth = depth.clamp(1, 5);
            let root_id = folder_uuid.unwrap_or(inv.root);
            let mut visited = HashSet::new();
            let mut queue = VecDeque::new();
            if visited.insert(root_id) {
                queue.push_back((root_id, 1usize));
            }
            while let Some((cur_id, level)) = queue.pop_front() {
                let Some(folder) = inv.folders.get(&cur_id) else {
                    continue;
                };
                for &child_id in &folder.children {
                    if let Some(child) = inv.folders.get(&child_id) {
                        if folders_out.len() < limit {
                            folders_out.push(json!({
                                "uuid": child.info.id.to_string(),
                                "parent_id": child.info.parent.to_string(),
                                "path": self.inventory_folder_path(child.info.id),
                                "name": child.info.name,
                                "type_default": child.info.type_default,
                                "library": child.library,
                            }));
                        }
                        if level < max_depth && visited.insert(child_id) {
                            queue.push_back((child_id, level + 1));
                        }
                    }
                }
                if items_out.len() < limit {
                    for item_id in &folder.items {
                        if let Some(item) = inv.items.get(item_id)
                            && matches_type(item.asset_type)
                        {
                            items_out.push(self.serialize_inventory_item(item, &asset_ids));
                            if items_out.len() >= limit {
                                break;
                            }
                        }
                    }
                }
            }
        }

        Ok(ViewerResponse::Json(json!({
            "folder_count": folders_out.len(),
            "item_count": items_out.len(),
            "folders": folders_out,
            "items": items_out,
        })))
    }

    fn serialize_inventory_item(
        &self,
        item: &aurora_net::inventory::InvItem,
        asset_ids: &crate::world::inventory::asset_ids::AssetIds,
    ) -> Value {
        // Enforce AGENTS.md §2 Creator Permissions before exposing asset_id
        let show_asset_uuid = asset_ids.shown(&item.asset_id);
        let mask = crate::world::inventory::actions::agent_mask(item, self.world.agent_id);
        let can_copy = (mask & perm::COPY) != 0;
        let can_modify = (mask & perm::MODIFY) != 0;
        let can_transfer = (mask & perm::TRANSFER) != 0;
        let type_name = Self::inventory_item_type_str(item.asset_type, item.inv_type);
        let is_object = item.asset_type == 6 || item.inv_type == 6;
        let is_script = item.asset_type == 10 || item.asset_type == 4 || item.inv_type == 10;
        let is_notecard = item.asset_type == 7 || item.inv_type == 7;

        json!({
            "item_id": item.id.to_string(),
            "parent_id": item.parent.to_string(),
            "parent_path": self.inventory_folder_path(item.parent),
            "name": item.name,
            "description": item.desc,
            "type": type_name,
            "asset_type": item.asset_type,
            "inv_type": item.inv_type,
            "is_object": is_object,
            "is_script": is_script,
            "is_notecard": is_notecard,
            "creator_id": item.creator.to_string(),
            "owner_id": item.owner.to_string(),
            "is_link": item.asset_type == 24 || item.asset_type == 25,
            "asset_id": if show_asset_uuid { Some(item.asset_id.to_string()) } else { None },
            "is_no_copy": !can_copy,
            "is_no_modify": !can_modify,
            "is_no_transfer": !can_transfer,
            "permissions": {
                "copy": can_copy,
                "modify": can_modify,
                "transfer": can_transfer,
            }
        })
    }

    fn collect_worn_appearance(&self) -> Value {
        let inv = &self.world.inventory;
        let cof_id = crate::world::inventory::actions::system(inv, crate::world::outfit::FT_CURRENT_OUTFIT);
        let mut cof_links = Vec::new();
        if let Some(cof) = cof_id.and_then(|id| inv.folders.get(&id)) {
            for item_id in &cof.items {
                if let Some(link) = inv.items.get(item_id) {
                    let target = inv.items.get(&link.asset_id).unwrap_or(link);
                    cof_links.push(json!({
                        "link_id": link.id.to_string(),
                        "target_item_id": target.id.to_string(),
                        "name": target.name,
                        "type": Self::inventory_item_type_str(target.asset_type, target.inv_type),
                        "asset_type": target.asset_type,
                    }));
                }
            }
        }

        let my_local_id = self
            .world
            .objects
            .index_of_uuid(&self.world.agent_id)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| o.key.local_id);
        let mut attachments = Vec::new();
        for (_, obj) in self.world.objects.iter() {
            let pt = obj.attachment_point();
            if pt != 0 && my_local_id.is_some_and(|me| obj.parent_id == me) {
                let point_name = self
                    .world
                    .avatar_lib
                    .attach_names
                    .get(&pt)
                    .cloned()
                    .unwrap_or_else(|| format!("Point {pt}"));
                let obj_name = self.build.props.get(&obj.full_id).map(|p| p.name.clone()).unwrap_or_default();
                attachments.push(json!({
                    "object_uuid": obj.full_id.to_string(),
                    "local_id": obj.key.local_id,
                    "item_id": obj.attachment_item_id().map(|id| id.to_string()),
                    "point_id": pt,
                    "point_name": point_name,
                    "name": obj_name,
                }));
            }
        }

        json!({
            "cof_folder_id": cof_id.map(|id| id.to_string()),
            "cof_items": cof_links,
            "attachments": attachments,
        })
    }

    fn dispatch_cof_operation(&mut self, operation: &AppearanceOperation) -> Result<bool, McpError> {
        match operation {
            AppearanceOperation::Attach {
                item_id,
                attach_point,
                replace_existing,
            } => {
                if !self.world.inventory.items.contains_key(item_id) {
                    return Err(McpError::InvalidParams(format!("Inventory item '{item_id}' not found")));
                }
                let action = crate::world::appearance::Action::WearItem {
                    item: *item_id,
                    replace: *replace_existing,
                    point: attach_point.unwrap_or(0),
                };
                self.apply_appearance_action(action);
                Ok(false)
            }
            AppearanceOperation::Detach { item_id } => {
                self.apply_appearance_action(crate::world::appearance::Action::Remove(*item_id));
                Ok(false)
            }
            AppearanceOperation::WearFolder { folder_id, append } => {
                if !self.world.inventory.folders.contains_key(folder_id) {
                    return Err(McpError::InvalidParams(format!("Outfit folder '{folder_id}' not found")));
                }
                let action = crate::world::appearance::Action::WearOutfits {
                    folders: vec![*folder_id],
                    append: *append,
                };
                self.apply_appearance_action(action);
                Ok(false)
            }
            AppearanceOperation::RemoveFolder { folder_id } => {
                let Some(folder) = self.world.inventory.folders.get(folder_id) else {
                    return Err(McpError::InvalidParams(format!("Folder '{folder_id}' not found")));
                };
                let items: Vec<Uuid> = folder.items.clone();
                self.apply_appearance_action(crate::world::appearance::Action::RemoveItems(items));
                Ok(false)
            }
        }
    }

    fn resolve_prim_index(&self, id_str: &str) -> Option<usize> {
        if let Ok(local_id) = id_str.trim().parse::<u32>()
            && let Some(handle) = self.world.main_region
        {
            return self
                .world
                .objects
                .index_of(&crate::world::objects::ObjKey { region: handle, local_id });
        }
        if let Ok(uuid) = Uuid::parse_str(id_str.trim()) {
            return self.world.objects.index_of_uuid(&uuid);
        }
        None
    }

    fn resolve_prim_by_local_id(&self, local_id: u32) -> Result<(usize, Uuid), McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let Some(idx) = self
            .world
            .objects
            .index_of(&crate::world::objects::ObjKey { region: handle, local_id })
        else {
            return Err(McpError::InvalidParams(format!(
                "Object with local_id {local_id} not found in region"
            )));
        };
        let obj = self.world.objects.get(idx).unwrap();
        let root_idx = if obj.parent_id == 0 {
            idx
        } else {
            self.world
                .objects
                .index_of(&crate::world::objects::ObjKey {
                    region: handle,
                    local_id: obj.parent_id,
                })
                .unwrap_or(idx)
        };
        let root_uuid = self.world.objects.get(root_idx).map(|r| r.full_id).unwrap_or(obj.full_id);
        Ok((idx, root_uuid))
    }

    /// Who owns a prim. A linkset has one owner, and the simulator sends
    /// ObjectProperties for the root it was asked about, not for every
    /// child: a child link with no owner of its own takes its root's.
    fn linkset_owner(&self, idx: usize) -> Uuid {
        let own = |i: usize| {
            self.world.objects.get(i).map_or(Uuid::nil(), |o| {
                if !o.owner_id.is_nil() {
                    o.owner_id
                } else {
                    self.build.props.get(&o.full_id).map_or(Uuid::nil(), |p| p.owner_id)
                }
            })
        };
        let mine = own(idx);
        if !mine.is_nil() {
            return mine;
        }
        let Some(o) = self.world.objects.get(idx) else { return mine };
        if o.parent_id == 0 {
            return mine;
        }
        self.world
            .objects
            .index_of(&crate::world::objects::ObjKey {
                region: o.key.region,
                local_id: o.parent_id,
            })
            .map_or(mine, own)
    }

    fn check_object_modify_permission(&self, obj_idx: usize) -> Result<(), McpError> {
        let Some(obj) = self.world.objects.get(obj_idx) else {
            return Err(McpError::InvalidParams("Object not found".into()));
        };
        if !self.world.rlva_can_edit(obj_idx) {
            return Err(McpError::PermissionDenied("RLVa prevents editing this object".into()));
        }
        if self.world.god_level < crate::world::inventory::actions::GOD_MAINTENANCE {
            let props = self.build.props.get(&obj.full_id);
            let owner_id = self.linkset_owner(obj_idx);
            if owner_id.is_nil() {
                return Err(McpError::PermissionDenied(
                    "object ownership is unknown: fetch its root's properties first (radar_scan_objects near it, or object_contents on the root), then retry".into(),
                ));
            }
            if owner_id != self.world.agent_id {
                return Err(McpError::PermissionDenied("you do not have Modify rights on this object".into()));
            }
            match props {
                Some(props) if !crate::world::inventory::actions::can_modify_object(owner_id, props.owner_mask, self.world.agent_id) => {
                    return Err(McpError::PermissionDenied("object lacks Modify permission".into()));
                }
                None if !self.demo => {
                    return Err(McpError::PermissionDenied(
                        "object permissions are not loaded yet; inspect or select the object first to verify Modify rights".into(),
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn handle_mcp_prim_transform(&mut self, transforms: Vec<PrimTransformSpec>) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let mut updates = Vec::new();
        for spec in &transforms {
            let (idx, _) = self.resolve_prim_by_local_id(spec.local_id)?;
            self.check_object_modify_permission(idx)?;
            // UPD_LINKED_SETS: without it a root's move left every child where
            // it was (an Incubator's lamp and eggs stayed 23 cm up when its root
            // was lowered, 15 Nov)
            let is_root = self.world.objects.get(idx).is_some_and(|o| o.parent_id == 0);
            let new_pos = spec.position.map(Vec3::from_array);
            let new_rot = if let Some(q) = spec.rotation_quat {
                Some(Quat::from_array(q).normalize())
            } else {
                spec.rotation_euler_deg
                    .map(|r| Quat::from_euler(EulerRot::XYZ, r[0].to_radians(), r[1].to_radians(), r[2].to_radians()))
            };
            let new_scale = spec.scale.map(Vec3::from_array);
            if new_pos.is_some() || new_rot.is_some() || new_scale.is_some() {
                updates.push(TransformUpdate {
                    local_id: spec.local_id,
                    position: new_pos,
                    rotation: new_rot,
                    scale: new_scale,
                    linked: is_root && !spec.root_only,
                    uniform: false,
                });
            }
            if let Some(name) = &spec.name {
                self.send(NetCommand::Build(BuildCmd::SetName {
                    handle,
                    local_ids: vec![spec.local_id],
                    name: name.clone(),
                }));
            }
            if let Some(desc) = &spec.description {
                self.send(NetCommand::Build(BuildCmd::SetDescription {
                    handle,
                    local_ids: vec![spec.local_id],
                    description: desc.clone(),
                }));
            }
        }
        if !updates.is_empty() {
            self.mcp_send(NetCommand::Build(BuildCmd::Transform { handle, updates }))?;
        }
        Ok(ViewerResponse::Json(json!({
            "transformed_count": transforms.len(),
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_prim_set_shape(
        &mut self,
        local_id: u32,
        path_cut: Option<[f32; 2]>,
        profile_cut: Option<[f32; 2]>,
        hollow: Option<f32>,
        twist: Option<[f32; 2]>,
        color: Option<[f32; 4]>,
        texture_id: Option<Uuid>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let (idx, _) = self.resolve_prim_by_local_id(local_id)?;
        self.check_object_modify_permission(idx)?;
        let resolved_texture = texture_id
            .map(|tex| self.resolve_and_admit_prim_asset(idx, tex, 0, "texture"))
            .transpose()?;

        if path_cut.is_some() || profile_cut.is_some() || hollow.is_some() || twist.is_some() {
            let mut vol = self.world.objects.get(idx).unwrap().volume;
            if let Some([begin, end]) = path_cut {
                vol.path.begin = begin.clamp(0.0, 0.95);
                vol.path.end = end.clamp(vol.path.begin + 0.05, 1.0);
            }
            if let Some([begin, end]) = profile_cut {
                vol.profile.begin = begin.clamp(0.0, 0.95);
                vol.profile.end = end.clamp(vol.profile.begin + 0.05, 1.0);
            }
            if let Some(h) = hollow {
                vol.profile.hollow = h.clamp(0.0, 0.95);
            }
            if let Some([tb, te]) = twist {
                vol.path.twist_begin = tb.clamp(-1.0, 1.0);
                vol.path.twist_end = te.clamp(-1.0, 1.0);
            }
            self.build.set_shape(&mut self.world, idx, vol);
            self.flush_build();
        }

        if color.is_some() || resolved_texture.is_some() {
            let num_faces = self.build.num_faces(&self.world, idx);
            let obj = self.world.objects.get_mut(idx).unwrap();
            let mut te = obj.te.as_deref().cloned().unwrap_or_default();
            if let Some(rgba) = color {
                for face in &mut te.faces {
                    face.color = rgba;
                }
            }
            if let Some(tex) = resolved_texture {
                for face in &mut te.faces {
                    face.texture = tex;
                }
            }
            let packed = aurora_prim::te::pack_texture_entry(&te, num_faces);
            let media_url = obj.media_url.clone();
            obj.te = Some(Arc::new(te));
            obj.material_dirty = true;
            self.send(NetCommand::Build(BuildCmd::SetTextures {
                handle,
                local_id,
                media_url,
                texture_entry: packed,
            }));
        }

        Ok(ViewerResponse::Json(json!({
            "updated": true,
            "local_id": local_id,
        })))
    }

    fn handle_mcp_prim_link(&mut self, local_ids: Vec<u32>, delink: bool) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        for &lid in &local_ids {
            let (idx, _) = self.resolve_prim_by_local_id(lid)?;
            self.check_object_modify_permission(idx)?;
        }
        if delink {
            self.mcp_send(NetCommand::Build(BuildCmd::Delink {
                handle,
                local_ids: local_ids.clone(),
            }))?;
        } else {
            self.mcp_send(NetCommand::Build(BuildCmd::Link {
                handle,
                local_ids: local_ids.clone(),
            }))?;
        }
        Ok(ViewerResponse::Json(json!({
            "action": if delink { "delinked" } else { "linked" },
            "local_ids": local_ids,
        })))
    }

    fn handle_mcp_prim_delete(&mut self, local_ids: Vec<u32>) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        for &lid in &local_ids {
            let (idx, _) = self.resolve_prim_by_local_id(lid)?;
            self.check_object_modify_permission(idx)?;
        }
        let trash_id = crate::world::inventory::actions::system(
            &self.world.inventory,
            14, // FT_TRASH
        )
        .unwrap_or_default();
        self.mcp_send(NetCommand::Build(BuildCmd::DeRez {
            handle,
            local_ids: local_ids.clone(),
            destination: aurora_net::build::derez::TRASH,
            destination_id: trash_id,
            group_id: self.world.groups.active,
        }))?;
        Ok(ViewerResponse::Json(json!({
            "deleted_local_ids": local_ids,
        })))
    }

    fn handle_mcp_lsl_inspect(&mut self, object_local_id: u32, reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>) {
        let (idx, _) = match self.resolve_prim_by_local_id(object_local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        let (handle, object_uuid) = {
            let obj = self.world.objects.get(idx).unwrap();
            (obj.key.region, obj.full_id)
        };
        if !self.build.props.contains_key(&object_uuid) {
            self.send(NetCommand::RequestObjectProperties {
                handle,
                object: object_uuid,
            });
        }
        self.build.request_contents(&self.world, idx, true);
        self.flush_build();

        let loaded = self.build.contents.objects.get(&object_uuid).is_some_and(|inv| !inv.loading);
        if loaded {
            let _ = reply_tx.send(self.build_script_inspect_json(object_local_id, object_uuid));
        } else {
            self.mcp_bridge.pending_script_inspects.push_back(PendingScriptInspect {
                local_id: object_local_id,
                object_uuid,
                started_at: Instant::now(),
                reply_tx,
            });
        }
    }

    fn build_script_inspect_json(&self, local_id: u32, object_uuid: Uuid) -> Result<ViewerResponse, McpError> {
        let scripts: Vec<Value> = self
            .build
            .contents
            .objects
            .get(&object_uuid)
            .map(|inv| {
                inv.items
                    .iter()
                    .filter(|it| it.asset_type == 10 || it.inv_type == 10)
                    .map(|it| {
                        let mask = crate::world::inventory::actions::task_agent_mask(it, self.world.agent_id);
                        // the simulator's answer, or null while it has not come:
                        // defaulting to true reported 76 of 76 running in a prim
                        // whose conductor stops its payload
                        let known = self.build.contents.running.get(&(object_uuid, it.item_id)).copied();
                        let running = known.map(|(r, _)| r);
                        let compile_target = known.and_then(|(_, t)| t);
                        let compile_target_name = compile_target.map(|t| match t {
                            aurora_net::scripts::CompileTarget::Lsl2 => "lsl2",
                            aurora_net::scripts::CompileTarget::Mono => "mono",
                            aurora_net::scripts::CompileTarget::Luau => "luau",
                            aurora_net::scripts::CompileTarget::LslLuau => "lsl_luau",
                        });
                        let is_mono = matches!(compile_target, Some(aurora_net::scripts::CompileTarget::Mono) | None);
                        json!({
                            "item_id": it.item_id.to_string(),
                            "name": it.name,
                            "description": it.description,
                            "running": running,
                            "mono": is_mono,
                            "compile_target": compile_target_name,
                            "permissions": {
                                "copy": (mask & perm::COPY) != 0,
                                "modify": (mask & perm::MODIFY) != 0,
                                "transfer": (mask & perm::TRANSFER) != 0,
                            }
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(ViewerResponse::Json(json!({
            "local_id": local_id,
            "object_uuid": object_uuid.to_string(),
            "script_count": scripts.len(),
            "scripts": scripts,
        })))
    }

    fn handle_mcp_lsl_read(
        &mut self,
        object_local_id: u32,
        script_item_id: Uuid,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        if self.world.rlva.has("viewscript") {
            let _ = reply_tx.send(Err(McpError::PermissionDenied(
                "RLVa @viewscript restriction forbids reading LSL scripts".into(),
            )));
            return;
        }
        let Some(handle) = self.world.main_region else {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        };
        let (idx, _) = match self.resolve_prim_by_local_id(object_local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        let object_uuid = self.world.objects.get(idx).unwrap().full_id;
        self.build.request_contents(&self.world, idx, false);
        self.flush_build();

        let item = self
            .build
            .contents
            .objects
            .get(&object_uuid)
            .and_then(|inv| inv.items.iter().find(|it| it.item_id == script_item_id))
            .cloned();
        let Some(item) = item else {
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                "Script item '{script_item_id}' not found inside object {object_local_id}"
            ))));
            return;
        };

        // Enforce AGENTS.md §2 Creator Permissions (requires both MODIFY and COPY to read source)
        let mask = crate::world::inventory::actions::task_agent_mask(&item, self.world.agent_id);
        if (mask & (perm::MODIFY | perm::COPY)) != (perm::MODIFY | perm::COPY) && self.world.god_level == 0 {
            let _ = reply_tx.send(Err(McpError::PermissionDenied(format!(
                "reading LSL script '{}' requires both Copy and Modify permissions",
                item.name
            ))));
            return;
        }

        let request = Uuid::new_v4();
        let target = ScriptTarget {
            object: object_uuid,
            item: item.item_id,
        };
        self.mcp_bridge.pending_script_reads.insert(
            request,
            PendingScriptRead {
                local_id: object_local_id,
                object_uuid,
                item_id: item.item_id,
                script_name: item.name,
                started_at: Instant::now(),
                reply_tx,
            },
        );
        self.send(NetCommand::LoadScript {
            request,
            target,
            handle,
            owner: item.owner_id,
            asset: item.asset_id,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_mcp_lsl_write(
        &mut self,
        object_local_id: u32,
        expected_identity: Option<(aurora_net::RegionHandle, Uuid)>,
        script_item_id: Option<Uuid>,
        script_name: String,
        source_code: String,
        mono: bool,
        compile_target: Option<String>,
        running: bool,
        if_exists: Option<String>,
        experience_id: Option<String>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let fail_if_exists = match if_exists.as_deref().map(str::trim) {
            None | Some("") | Some("replace") => false,
            Some("fail") => true,
            Some(other) => {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "if_exists '{other}': use 'replace' or 'fail'"
                ))));
                return;
            }
        };
        let compile = match compile_target.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") => {
                if mono {
                    aurora_net::scripts::CompileTarget::Mono
                } else {
                    aurora_net::scripts::CompileTarget::Lsl2
                }
            }
            Some("lsl2") => aurora_net::scripts::CompileTarget::Lsl2,
            Some("mono") => aurora_net::scripts::CompileTarget::Mono,
            Some("luau" | "slua") => aurora_net::scripts::CompileTarget::Luau,
            Some("lsl_luau" | "lslluau") => aurora_net::scripts::CompileTarget::LslLuau,
            Some(other) => {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "Unknown compile_target '{other}'. Expected 'lsl2', 'mono', 'luau', or 'lsl_luau'."
                ))));
                return;
            }
        };
        let explicit_experience = match experience_id.as_deref().map(str::trim) {
            None | Some("") => None,
            Some("none") => Some(Uuid::nil()),
            Some(id) => match Uuid::parse_str(id) {
                Ok(id) => Some(id),
                Err(_) => {
                    let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                        "experience_id '{id}' is not a UUID (or \"none\")"
                    ))));
                    return;
                }
            },
        };
        let experience = if let Some(id) = explicit_experience {
            id
        } else if source_code.contains("llRequestExperiencePermissions")
            || source_code.contains("experience_permissions")
            || source_code.contains("llSitOnLink")
            || source_code.contains("llAgentInExperience")
            || script_name.starts_with("SLC_Ball_Seat")
        {
            uuid::uuid!("c464cb46-f477-11e8-9486-fa4c4c716c89")
        } else {
            Uuid::nil()
        };

        let is_lua = matches!(compile, aurora_net::scripts::CompileTarget::Luau);
        if self.world.rlva.has("viewscript") {
            let _ = reply_tx.send(Err(McpError::PermissionDenied(
                "RLVa @viewscript restriction forbids editing LSL scripts".into(),
            )));
            return;
        }
        let Some(handle) = self.world.main_region else {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        };
        let (idx, object_uuid) = if let Some((expected_handle, expected_uuid)) = expected_identity {
            if handle != expected_handle {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "target object {expected_uuid} (local_id {object_local_id}) is no longer in the current main region"
                ))));
                return;
            }
            let Some(idx) = self.world.objects.index_of_uuid(&expected_uuid) else {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "target object {expected_uuid} (local_id {object_local_id}) is no longer present"
                ))));
                return;
            };
            let matches = self
                .world
                .objects
                .get(idx)
                .is_some_and(|o| o.key.region == expected_handle && o.key.local_id == object_local_id && o.full_id == expected_uuid);
            if !matches {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "target object {expected_uuid} (local_id {object_local_id}) no longer matches its fetched region/local_id"
                ))));
                return;
            }
            (idx, expected_uuid)
        } else {
            let (idx, _) = match self.resolve_prim_by_local_id(object_local_id) {
                Ok(v) => v,
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return;
                }
            };
            let Some(uuid) = self.world.objects.get(idx).map(|o| o.full_id) else {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "prim with local_id {object_local_id} not found"
                ))));
                return;
            };
            (idx, uuid)
        };
        if let Err(e) = self.check_object_modify_permission(idx) {
            let _ = reply_tx.send(Err(e));
            return;
        }
        let _ = object_uuid;
        let object_uuid = self.world.objects.get(idx).unwrap().full_id;
        self.build.request_contents(&self.world, idx, false);
        self.flush_build();

        let existing = self.build.contents.objects.get(&object_uuid).and_then(|inv| {
            if let Some(id) = script_item_id {
                inv.items.iter().find(|it| it.item_id == id).cloned()
            } else if script_name.is_empty() {
                None
            } else {
                // the exact name: "Skep" and "skep" are two items in a prim
                inv.items
                    .iter()
                    .find(|it| (it.asset_type == 10 || it.inv_type == 10) && it.name == script_name)
                    .cloned()
            }
        });
        if fail_if_exists && let Some(item) = existing.as_ref() {
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                "a script named '{}' is already in this prim (item {}): pass if_exists: \"replace\" to replace it",
                item.name, item.item_id
            ))));
            return;
        }
        // no name given: an existing script keeps its own; a new one is New Script
        let script_name = if !script_name.is_empty() {
            script_name
        } else if let Some(item) = existing.as_ref() {
            item.name.clone()
        } else {
            "New Script".to_owned()
        };

        let known_script_ids: HashSet<Uuid> = self
            .build
            .contents
            .objects
            .get(&object_uuid)
            .map(|inv| {
                inv.items
                    .iter()
                    .filter(|it| it.asset_type == 10 || it.inv_type == 10)
                    .map(|it| it.item_id)
                    .collect()
            })
            .unwrap_or_default();

        let (resolved_item_id, source_bytes, source_sha256) = if let Some(item) = existing {
            let mask = crate::world::inventory::actions::task_agent_mask(&item, self.world.agent_id);
            if (mask & perm::MODIFY) == 0 && self.world.god_level == 0 {
                let _ = reply_tx.send(Err(McpError::PermissionDenied(format!("script '{}' is no-modify", item.name))));
                return;
            }
            let (bytes, sha) = script_source_fingerprint(&source_code);
            (item.item_id, bytes, sha)
        } else if let Some(id) = script_item_id {
            // An item named by id is never a reason to make a new script. Its
            // object's contents may simply not be fetched yet (straight after a
            // login they are not): save to it, and let the simulator refuse an
            // id the object does not hold. If the contents ARE known and lack
            // it, say so instead.
            let known = self
                .build
                .contents
                .objects
                .get(&object_uuid)
                .is_some_and(|inv| !inv.loading && !inv.items.is_empty());
            if known {
                let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                    "script_item_id {id} is not in object {object_local_id}: lsl_inspect_object_scripts lists its scripts"
                ))));
                return;
            }
            let (bytes, sha) = script_source_fingerprint(&source_code);
            (id, bytes, sha)
        } else {
            let (source_bytes, source_sha256) = script_source_fingerprint(&source_code);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i32);
            let wanted_name: String = if script_name.trim().is_empty() {
                if is_lua { "New Luau Script" } else { "New Script" }.to_string()
            } else {
                script_name.trim().chars().take(63).collect()
            };
            let new_task_item = aurora_net::build::TaskItem {
                item_id: Uuid::nil(),
                parent_id: object_uuid,
                creator_id: self.world.agent_id,
                owner_id: self.world.agent_id,
                base_mask: 0x7fff_ffff,
                owner_mask: 0x7fff_ffff,
                group_mask: 0,
                everyone_mask: 0,
                next_owner_mask: perm::MOVE | perm::TRANSFER,
                asset_type: 10,
                inv_type: 10,
                flags: u32::from(is_lua),
                sale_price: 10,
                name: wanted_name.clone(),
                creation_date: now,
                ..Default::default()
            };
            self.send(NetCommand::Build(BuildCmd::RezScript {
                handle,
                local_id: object_local_id,
                enabled: false,
                group_id: self.world.groups.active,
                item: Box::new(new_task_item),
            }));
            self.build.contents_changed(object_uuid);
            self.build.request_contents(&self.world, idx, true);
            self.flush_build();
            let me = self.world.agent_id;
            let immediate_candidates: Vec<Uuid> = self
                .build
                .contents
                .objects
                .get(&object_uuid)
                .filter(|inv| !inv.loading)
                .map(|inv| {
                    inv.items
                        .iter()
                        .filter(|it| {
                            matches_created_script(it, me, &wanted_name)
                                && !known_script_ids.contains(&it.item_id)
                                && !self.mcp_bridge.claimed_script_ids.contains(&it.item_id)
                                && !self
                                    .mcp_bridge
                                    .pending_script_compiles
                                    .values()
                                    .any(|c| c.object_uuid == object_uuid && c.item_id == it.item_id)
                        })
                        .map(|it| it.item_id)
                        .collect()
                })
                .unwrap_or_default();
            if immediate_candidates.len() > 1 {
                let _ = reply_tx.send(Err(McpError::Internal(format!(
                    "ambiguous script creation: {} newly listed scripts matched '{}'; inspect object scripts and retry with script_item_id",
                    immediate_candidates.len(),
                    wanted_name
                ))));
                return;
            }
            let Some(&new_id) = immediate_candidates.first() else {
                self.mcp_bridge.pending_script_creations.push_back(PendingScriptCreation {
                    handle,
                    local_id: object_local_id,
                    object_uuid,
                    known_script_ids,
                    wanted_name,
                    script_name,
                    source_code,
                    source_bytes,
                    source_sha256,
                    compile,
                    running,
                    experience,
                    started_at: Instant::now(),
                    last_requested: Instant::now(),
                    reply_tx,
                });
                return;
            };
            self.mcp_bridge.claimed_script_ids.insert(new_id);
            (new_id, source_bytes, source_sha256)
        };

        let request = Uuid::new_v4();
        let target = ScriptTarget {
            object: object_uuid,
            item: resolved_item_id,
        };
        self.mcp_bridge.pending_script_compiles.insert(
            request,
            PendingScriptCompile {
                local_id: object_local_id,
                object_uuid,
                item_id: resolved_item_id,
                script_name,
                source_bytes,
                source_sha256,
                running,
                started_at: Instant::now(),
                reply_tx,
            },
        );
        self.send(NetCommand::SaveScript {
            request,
            target,
            handle,
            options: ScriptOptions {
                compile,
                running,
                experience,
            },
            source: source_code,
        });
    }

    /// The open script prompts (script_prompts): llDialog, llTextBox and
    /// permission / experience requests, as their cards show them.
    fn mcp_script_prompts(&self) -> ViewerResponse {
        use crate::world::notifications::Data;
        let prompts: Vec<Value> = self
            .world
            .notifications
            .list
            .iter()
            .filter_map(|n| match &n.data {
                Data::Dialog {
                    object,
                    object_name,
                    channel,
                    buttons,
                    ..
                } => Some(json!({
                    "prompt_id": n.id,
                    "kind": "dialog",
                    "object_id": object.to_string(),
                    "object_name": object_name,
                    "channel": channel,
                    "message": n.body,
                    "buttons": buttons,
                })),
                Data::TextBox { object, channel, .. } => Some(json!({
                    "prompt_id": n.id,
                    "kind": "text_box",
                    "object_id": object.to_string(),
                    "channel": channel,
                    "title": n.title,
                    "message": n.body,
                })),
                Data::Permissions {
                    task,
                    questions,
                    experience,
                    caution,
                    ..
                } => Some(json!({
                    "prompt_id": n.id,
                    "kind": if experience.is_some() { "experience" } else { "permissions" },
                    "object_id": task.to_string(),
                    "title": n.title,
                    "message": n.body,
                    "questions": questions,
                    "permissions": crate::world::notifications::permission_lines(*questions),
                    "takes_money": questions & PERMISSION_DEBIT != 0,
                    "debit_allowed": (questions & PERMISSION_DEBIT != 0)
                        .then(|| self.mcp_debit_allowed(*task, caution.as_ref().map(|c| c.owner_name.as_str()))),
                    "experience": experience.as_ref().map(|e| json!({ "id": e.id.to_string(), "name": e.name })),
                    "caution": caution.is_some(),
                })),
                _ => None,
            })
            .collect();
        ViewerResponse::Json(json!({ "count": prompts.len(), "prompts": prompts }))
    }

    /// The owner of the object behind a permission request is allowed to take
    /// L$ through MCP (AURORA_MCP_DEBIT_ALLOW).
    fn mcp_debit_allowed(&self, task: Uuid, owner_name: Option<&str>) -> bool {
        let owner_id = self
            .world
            .objects
            .index_of_uuid(&task)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| o.owner_id)
            .filter(|id| !id.is_nil());
        let policy = self.mcp_bridge.effective_policy();
        debit_allowed(
            &policy.debit_allow,
            self.world.agent_id,
            &self.world.notifications.own_name,
            owner_id,
            owner_name,
        )
    }

    /// Answer one prompt the way its card's buttons do (`respond_notification`).
    fn mcp_script_prompt_respond(
        &mut self,
        id: u64,
        button: Option<String>,
        text: Option<String>,
        grant: Option<bool>,
        ignore: bool,
    ) -> Result<ViewerResponse, McpError> {
        use crate::world::notifications::{Data, Response};
        // Granting PERMISSION_DEBIT lets a script take any amount of L$, past
        // every MCP payment cap: only for objects the debit policy allows.
        if grant == Some(true)
            && !ignore
            && let Some((task, questions, owner_name)) =
                self.world
                    .notifications
                    .list
                    .iter()
                    .find(|n| n.id == id)
                    .and_then(|n| match &n.data {
                        Data::Permissions {
                            task, questions, caution, ..
                        } => Some((*task, *questions, caution.as_ref().map(|c| c.owner_name.clone()))),
                        _ => None,
                    })
            && questions & PERMISSION_DEBIT != 0
            && !self.mcp_debit_allowed(task, owner_name.as_deref())
        {
            return Err(McpError::PermissionDenied(format!(
                "prompt {id} asks to take L$ from your account (PERMISSION_DEBIT) and its object{} is not on the MCP debit allowlist; \
                 answer it with grant:false, or add its owner to AURORA_MCP_DEBIT_ALLOW (UUIDs or names, 'self' by default)",
                owner_name.map(|o| format!(" (owned by {o})")).unwrap_or_default()
            )));
        }
        let Some(n) = self.world.notifications.list.iter_mut().find(|n| n.id == id) else {
            return Err(McpError::InvalidParams(format!(
                "no open script prompt {id} (answered, ignored or expired?): list them with script_prompts"
            )));
        };
        let response = if ignore {
            Response::Dismiss
        } else {
            match &n.data {
                Data::Dialog { buttons, .. } => {
                    let Some(label) = button else {
                        return Err(McpError::InvalidParams(format!("a menu takes `button`, one of {buttons:?}")));
                    };
                    let Some(i) = buttons.iter().position(|b| b == &label) else {
                        return Err(McpError::InvalidParams(format!("no button '{label}' on this menu: {buttons:?}")));
                    };
                    Response::Button(i)
                }
                Data::TextBox { .. } => {
                    let Some(t) = text else {
                        return Err(McpError::InvalidParams("a text box takes `text`".into()));
                    };
                    n.text = t;
                    Response::SendText
                }
                Data::Permissions { .. } => match grant {
                    Some(true) => Response::Accept,
                    Some(false) => Response::Decline,
                    None => {
                        return Err(McpError::InvalidParams("a permission request takes `grant`: true or false".into()));
                    }
                },
                _ => return Err(McpError::InvalidParams(format!("notification {id} is not a script prompt"))),
            }
        };
        let answer = format!("{response:?}");
        let (commands, _) = self.world.respond_notification(id, response);
        let sent = commands.len();
        for command in commands {
            self.send(command);
        }
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "prompt_id": id,
            "answer": answer,
            "messages_sent": sent,
        })))
    }

    /// Undo a lease's temporary overrides (camera, settings, poser, time of
    /// day): on release, on expiry, and when the person takes the viewer back.
    pub(crate) fn mcp_apply_rollbacks(&mut self, actions: Vec<RollbackAction>) -> usize {
        let mut restored = 0usize;
        for action in actions {
            match action {
                RollbackAction::RestoreSetting { key, value } => {
                    if crate::settings::registry::set(&mut self.settings, &key, value).is_ok() {
                        self.folders.settings_changed = true;
                        restored += 1;
                    }
                }
                RollbackAction::RestoreCamera {
                    mode: _,
                    position,
                    focus,
                    fov,
                } => {
                    if let Some(slot_id) = self.mcp_bridge.camera_free_slot.take() {
                        // Release only the matching agent-owned slot; restores a
                        // saved user-owned free camera if one was active before.
                        self.camera.end_agent_free(slot_id, &self.settings.camera);
                    } else if self.camera.free().is_none() {
                        self.camera.set_view(
                            Vec3::from_array(position),
                            Vec3::from_array(focus),
                            &mut self.world.agent,
                            &self.settings.camera,
                        );
                    }
                    self.settings.camera.fov = fov;
                    self.camera.fov_y = fov;
                    restored += 1;
                }
                RollbackAction::ResetPoser => {
                    self.mcp_bridge.mcp_poses.clear();
                    restored += 1;
                }
                RollbackAction::RestoreEnvironment { time_of_day } => {
                    let saved_local = self.mcp_bridge.pre_lease_local_env.take();
                    if self.world.eep.rlva_locked {
                        self.mcp_bridge.pending_env_rollback = Some((saved_local, time_of_day));
                    } else if self.apply_env_rollback_snapshot(saved_local, time_of_day) {
                        self.mcp_bridge.pending_env_rollback = None;
                        restored += 1;
                    }
                }
                RollbackAction::StopVoiceTransmit => {
                    self.mcp_bridge.voice_transmit_lease = None;
                    self.voice.set_transmit(self.talking());
                    restored += 1;
                }
            }
        }
        restored
    }

    fn apply_env_rollback_snapshot(&mut self, saved_local: Option<crate::world::eep_env::LocalEnvSnapshot>, time_of_day: u8) -> bool {
        if let Some(saved_local) = saved_local {
            if self.world.eep.restore_local_snapshot(saved_local) {
                self.panels.time_of_day = time_of_day;
                self.settings.time_of_day = time_of_day;
                return true;
            }
            return false;
        }
        if self.world.eep.rlva_locked {
            return false;
        }
        if time_of_day == 0 {
            self.world.eep.clear_local();
        } else {
            self.world.eep.set_time_of_day(time_of_day);
        }
        self.panels.time_of_day = time_of_day;
        self.settings.time_of_day = time_of_day;
        true
    }

    /// The agents' control bar: who has the viewer, Allow / Not now / Take back,
    /// and how it is shared (ui/agent_control.rs).
    pub(crate) fn draw_agent_control(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let Some(h) = self.mcp_bridge.server_handle.as_ref() else {
            return;
        };
        let pending_hint = h.policy.mode == aurora_mcp::PolicyMode::Supervised && h.approvals.has_pending();
        if !h.leases.has_ui_activity() && !pending_hint {
            return;
        }
        let leases = h.leases.clone();
        let events = h.events.clone();
        let approvals = h.approvals.clone();
        let view = leases.view();
        let pending_approval = if pending_hint { approvals.next_pending() } else { None };
        if view.active.is_some() || view.asking.is_some() || pending_approval.is_some() {
            // the countdowns move: draw again within a second
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        match crate::ui::agent_control::show(ctx, p, &view, pending_approval.as_ref()) {
            Some(crate::ui::agent_control::AgentControlAction::Allow(owner)) => leases.human_allow(&owner),
            Some(crate::ui::agent_control::AgentControlAction::NotNow(owner)) => leases.human_not_now(&owner),
            Some(crate::ui::agent_control::AgentControlAction::ApproveAction(id)) => {
                approvals.approve(&id);
                events.publish("audit", "ActionApproved", json!({ "id": id }));
            }
            Some(crate::ui::agent_control::AgentControlAction::DenyAction(id)) => {
                approvals.deny(&id);
                events.publish("audit", "ActionDenied", json!({ "id": id }));
            }
            Some(crate::ui::agent_control::AgentControlAction::TakeBack) => {
                let previous_owner = view.active.as_ref().map(|a| a.owner.clone());
                self.mcp_bridge.voice_transmit_lease = None;
                self.voice.set_transmit(self.talking());
                let rollbacks = leases.human_take_back();
                self.mcp_apply_rollbacks(rollbacks);
                events.publish(
                    "lease",
                    "LeaseTakenBack",
                    json!({ "previous_owner": previous_owner, "mode": "hold" }),
                );
            }
            Some(crate::ui::agent_control::AgentControlAction::Mode(mode)) => {
                leases.set_mode(mode);
                events.publish("lease", "HumanModeChanged", json!({ "mode": mode }));
            }
            None => {}
        }
    }

    fn handle_mcp_lsl_listen_output(&self, object_id: Option<Uuid>, local_id: Option<u32>) -> Result<ViewerResponse, McpError> {
        let resolved_object_id = if object_id.is_some() {
            object_id
        } else if let Some(lid) = local_id {
            let (_, uuid) = self.resolve_prim_by_local_id(lid)?;
            Some(uuid)
        } else {
            None
        };
        let mut lines = Vec::new();
        for line in self.world.script_debug.lines.iter().rev() {
            if let Some(filter_id) = resolved_object_id
                && line.source != filter_id
            {
                continue;
            }
            lines.push(json!({
                "channel": "script_debug",
                "from": line.from,
                "source_id": line.source.to_string(),
                "text": line.text,
            }));
            if lines.len() >= 50 {
                break;
            }
        }
        for line in self.world.chat.iter().rev() {
            if !matches!(line.kind, crate::world::ChatKind::Object(_) | crate::world::ChatKind::ObjectIm) {
                continue;
            }
            if let Some(filter_id) = resolved_object_id
                && line.source != filter_id
            {
                continue;
            }
            lines.push(json!({
                "channel": "object_chat",
                "from": line.from,
                "source_id": line.source.to_string(),
                "text": line.text,
            }));
            if lines.len() >= 100 {
                break;
            }
        }
        Ok(ViewerResponse::Json(json!({
            "count": lines.len(),
            "output": lines,
        })))
    }

    fn handle_mcp_lsd_inspect(
        &mut self,
        object_local_id: u32,
        filter_regex: Option<String>,
        include_protected: bool,
        passphrase: Option<String>,
        limit: usize,
    ) -> Result<ViewerResponse, McpError> {
        let (idx, root_uuid) = self.resolve_prim_by_local_id(object_local_id)?;
        self.check_object_modify_permission(idx)?;
        let store = self.mcp_bridge.lsd_store_mut(root_uuid);
        let mut val = store.inspect(filter_regex.as_deref(), include_protected, passphrase.as_deref(), limit)?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("local_id".into(), json!(object_local_id));
            obj.insert("root_uuid".into(), json!(root_uuid.to_string()));
        }
        Ok(ViewerResponse::Json(val))
    }

    fn handle_mcp_lsd_mutate(&mut self, object_local_id: u32, operations: Vec<LsdOperation>) -> Result<ViewerResponse, McpError> {
        let (idx, root_uuid) = self.resolve_prim_by_local_id(object_local_id)?;
        self.check_object_modify_permission(idx)?;
        let store = self.mcp_bridge.lsd_store_mut(root_uuid);
        let mut results = Vec::new();

        for op in operations {
            match op {
                LsdOperation::Write { key, value, passphrase } => {
                    let code = store.write(&key, &value, passphrase.as_deref());
                    results.push(json!({
                        "op": "write",
                        "key": key,
                        "status_code": code,
                        "status_name": aurora_mcp::lsd::lsd_status_name(code),
                    }));
                }
                LsdOperation::Delete { key, passphrase } => {
                    let code = store.delete(&key, passphrase.as_deref());
                    results.push(json!({
                        "op": "delete",
                        "key": key,
                        "status_code": code,
                        "status_name": aurora_mcp::lsd::lsd_status_name(code),
                    }));
                }
                LsdOperation::Reset => {
                    store.reset();
                    results.push(json!({
                        "op": "reset",
                        "status_code": aurora_mcp::lsd::LINKSETDATA_OK,
                        "status_name": aurora_mcp::lsd::lsd_status_name(aurora_mcp::lsd::LINKSETDATA_OK),
                    }));
                }
                LsdOperation::ImportJson { entries, passphrase } => {
                    let mut written = 0usize;
                    let mut last_code = aurora_mcp::lsd::LINKSETDATA_OK;
                    for (k, v) in entries {
                        let code = store.write(&k, &v, passphrase.as_deref());
                        if matches!(code, aurora_mcp::lsd::LINKSETDATA_OK | aurora_mcp::lsd::LINKSETDATA_NOUPDATE) {
                            written += 1;
                        } else {
                            last_code = code;
                            break;
                        }
                    }
                    results.push(json!({
                        "op": "import_json",
                        "written_keys": written,
                        "status_code": last_code,
                        "status_name": aurora_mcp::lsd::lsd_status_name(last_code),
                    }));
                }
            }
        }

        Ok(ViewerResponse::Json(json!({
            "local_id": object_local_id,
            "root_uuid": root_uuid.to_string(),
            "used_bytes": store.used_bytes(),
            "available_bytes": store.available_bytes(),
            "results": results,
        })))
    }

    fn collect_floater_list(&self) -> Vec<Value> {
        let p = &self.panels;
        let entries = [
            ("chat", p.chat),
            ("inventory", p.inventory),
            ("appearance", p.appearance),
            ("people", p.people),
            ("minimap", p.minimap),
            ("world_map", p.world_map),
            ("settings", p.settings),
            ("snapshot", p.snapshot),
            ("places", p.places),
            ("search", p.search),
            ("area_search", p.area_search),
            ("about_land", p.about_land),
            ("region_estate", p.region_estate),
            ("environment", p.environment),
            ("personal_lighting", p.personal_lighting),
            ("ao", p.ao),
            ("gestures", p.gestures),
            ("perf", p.perf),
            ("debug_settings", p.debug_settings),
            ("dev_toolbox", p.dev_toolbox),
            ("camera_controls", p.camera_controls),
            ("movement_controls", p.movement_controls),
            ("build", self.build.open),
            ("local_mesh", self.imports.open),
            ("blender_live", self.blender_live.open),
            ("poser", self.ik_editor.open),
        ];
        entries
            .into_iter()
            .map(|(name, open)| json!({ "name": name, "open": open }))
            .collect()
    }

    fn set_floater_open(&mut self, name: &str, open: bool) -> Result<ViewerResponse, McpError> {
        let key = name.trim().to_ascii_lowercase();
        match key.as_str() {
            "chat" | "conversations" => self.panels.chat = open,
            "inventory" => self.panels.inventory = open,
            "appearance" | "outfits" => self.panels.appearance = open,
            "people" | "radar" => self.panels.people = open,
            "minimap" => self.panels.minimap = open,
            "world_map" | "worldmap" | "map" => self.panels.world_map = open,
            "settings" | "preferences" => self.panels.settings = open,
            "snapshot" | "photo" => self.panels.snapshot = open,
            "places" => self.panels.places = open,
            "search" => self.panels.search = open,
            "area_search" => self.panels.area_search = open,
            "about_land" => self.panels.about_land = open,
            "region_estate" => self.panels.region_estate = open,
            "environment" => self.panels.environment = open,
            "personal_lighting" => self.panels.personal_lighting = open,
            "ao" => self.panels.ao = open,
            "gestures" => self.panels.gestures = open,
            "perf" | "performance" => self.panels.perf = open,
            "debug_settings" => self.panels.debug_settings = open,
            "dev_toolbox" => self.panels.dev_toolbox = open,
            "camera_controls" => self.panels.camera_controls = open,
            "movement_controls" => self.panels.movement_controls = open,
            "build" => self.build.open = open,
            "local_mesh" | "imports" => self.imports.open = open,
            "blender_live" => self.blender_live.open = open,
            "poser" => self.ik_editor.open = open,
            other => {
                return Err(McpError::InvalidParams(format!(
                    "Unknown floater '{other}'. Call floater_list to inspect valid names."
                )));
            }
        }
        Ok(ViewerResponse::Json(json!({
            "name": key,
            "open": open,
        })))
    }

    // ---- Phase 6: Suite 1 — Direct Asset Upload, LiveMesh, Inventory Rez & Materials ----

    fn handle_mcp_livemesh_control(&mut self, action: &str, source_id: Option<Uuid>) -> Result<ViewerResponse, McpError> {
        let act = action.trim().to_ascii_lowercase();
        match act.as_str() {
            "start" => {
                self.blender_live.open = true;
                self.blender_live.start_requested = true;
            }
            "stop" => {
                self.blender_live.stop();
                self.clear_blender_preview();
            }
            "remove_meshes" | "clear" => {
                if let Some(snapshot) = &self.blender_live.snapshot {
                    let ids: Vec<Uuid> = snapshot.sources.iter().map(|s| s.id).collect();
                    for id in ids {
                        self.blender_live.set_state(id, crate::blender_live::SourceState::Removed);
                    }
                }
                self.clear_blender_preview();
            }
            "import_to_uploader" | "import" => {
                let target_id = source_id.or_else(|| {
                    self.blender_live
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.sources.first().map(|src| src.id))
                });
                let Some(id) = target_id else {
                    return Err(McpError::InvalidParams(
                        "No synced Blender LiveMesh source available to import".into(),
                    ));
                };
                self.blender_live.upload_requested = Some(id);
            }
            "status" => {}
            other => {
                return Err(McpError::InvalidParams(format!(
                    "Unknown livemesh_control action '{other}'. Use status, start, stop, import_to_uploader, or remove_meshes."
                )));
            }
        }

        let sources: Vec<Value> = self
            .blender_live
            .snapshot
            .as_ref()
            .map(|snap| {
                snap.sources
                    .iter()
                    .map(|s| {
                        json!({
                            "id": s.id.to_string(),
                            "name": s.name,
                            "state": format!("{:?}", self.blender_live.state(s.id)),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(ViewerResponse::Json(json!({
            "action": act,
            "open": self.blender_live.open,
            "running": self.blender_live.running(),
            "port": self.blender_live.port,
            "revision": self.blender_live.revision,
            "triangles": self.blender_live.triangles,
            "preview_objects_count": self.blender_live.objects.len(),
            "sources": sources,
            "import_message": self.blender_live.import.message,
        })))
    }

    fn parse_import_entry_ids(&self, entry_ids: &[String]) -> Result<Vec<Uuid>, McpError> {
        validate_import_entry_ids(&self.imports, entry_ids)
    }

    fn apply_mesh_upload_options(
        &mut self,
        entry_ids: &[Uuid],
        include_textures: Option<bool>,
        include_skin_weights: Option<bool>,
        include_joint_positions: Option<bool>,
        lock_scale: Option<bool>,
    ) {
        let picked = |id: Uuid| entry_ids.is_empty() || entry_ids.contains(&id);
        for entry in &mut self.imports.entries {
            if !picked(entry.id) {
                continue;
            }
            if let Some(crate::imports::Source::Mesh(draft)) = &mut entry.source {
                let prev = draft.options.clone();
                if let Some(v) = include_textures {
                    draft.options.textures = v;
                    if !self.mcp_bridge.mesh_textures_configured.contains(&entry.id)
                        && self.mcp_bridge.mesh_textures_configured.len() >= MAX_MESH_TEXTURES_CONFIGURED
                    {
                        self.mcp_bridge.mesh_textures_configured.clear();
                    }
                    self.mcp_bridge.mesh_textures_configured.insert(entry.id);
                }
                if let Some(v) = include_skin_weights {
                    draft.options.skin = v && draft.inspector.avatar.valid();
                }
                if let Some(v) = include_joint_positions {
                    draft.options.joints = v && draft.options.skin;
                }
                if let Some(v) = lock_scale {
                    draft.options.lock_scale = v && draft.options.joints;
                }
                if !draft.options.skin {
                    draft.options.joints = false;
                    draft.options.lock_scale = false;
                }
                if !draft.options.joints {
                    draft.options.lock_scale = false;
                }
                draft.preview_weights = draft.options.skin;
                draft.show_overrides = draft.options.joints;
                draft.finish_edit(&prev, false);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_asset_upload(
        &mut self,
        action: &str,
        paths: Vec<String>,
        choice_str: Option<&str>,
        include_textures: Option<bool>,
        include_skin_weights: Option<bool>,
        include_joint_positions: Option<bool>,
        lock_scale: Option<bool>,
        entry_ids: Vec<String>,
    ) -> Result<ViewerResponse, McpError> {
        let act = action.trim().to_ascii_lowercase();
        let wanted = self.parse_import_entry_ids(&entry_ids)?;
        let picked = |id: Uuid| wanted.is_empty() || wanted.contains(&id);
        let parse_choice = |s: Option<&str>, first_path: Option<&str>| -> crate::imports::Choice {
            match s.unwrap_or("").trim().to_ascii_lowercase().as_str() {
                "mesh" => crate::imports::Choice::Mesh,
                "texture" | "image" => crate::imports::Choice::Texture,
                "sound" | "audio" => crate::imports::Choice::Sound,
                "animation" | "anim" | "bvh" => crate::imports::Choice::Animation,
                "material" | "pbr" => crate::imports::Choice::Material,
                "local" => crate::imports::Choice::Local,
                "bulk" => crate::imports::Choice::Bulk,
                _ => {
                    let ext = first_path
                        .and_then(|p| std::path::Path::new(p).extension())
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    match ext.as_str() {
                        "dae" | "glb" | "gltf" => crate::imports::Choice::Mesh,
                        "png" | "jpg" | "jpeg" | "tga" | "bmp" | "j2c" | "jp2" => crate::imports::Choice::Texture,
                        "wav" => crate::imports::Choice::Sound,
                        "bvh" | "anim" => crate::imports::Choice::Animation,
                        _ => crate::imports::Choice::Bulk,
                    }
                }
            }
        };

        match act.as_str() {
            "stage" | "load" => {
                if paths.is_empty() {
                    return Err(McpError::InvalidParams(
                        "Provide at least one file path in 'paths' or 'path'".into(),
                    ));
                }
                let mut path_bufs = Vec::with_capacity(paths.len());
                for raw in &paths {
                    let validated = aurora_mcp::asset_inspect::validate_local_file_path(
                        raw,
                        aurora_mcp::asset_inspect::ALLOWED_UPLOAD_EXTENSIONS,
                        Some(aurora_mcp::asset_inspect::MAX_UPLOAD_ASSET_BYTES),
                    )?;
                    path_bufs.push(validated);
                }
                let choice = parse_choice(choice_str, paths.first().map(String::as_str));
                let local = choice == crate::imports::Choice::Local;
                self.imports.open(choice);
                self.imports.open = true;
                if !self.imports.load_paths(
                    &self.scene.jobs,
                    &self.egui_ctx,
                    self.settings.imports.texture(),
                    choice,
                    local,
                    path_bufs,
                ) {
                    return Err(McpError::Internal(
                        "importer is busy with another file load or dialog; retry shortly".into(),
                    ));
                }
            }
            "quote" | "calculate_fees" => {
                if include_textures.is_some() {
                    self.apply_mesh_upload_options(&wanted, include_textures, include_skin_weights, include_joint_positions, lock_scale);
                } else {
                    let default_tex_ids: Vec<Uuid> = self
                        .imports
                        .entries
                        .iter()
                        .filter(|e| {
                            picked(e.id)
                                && matches!(&e.source, Some(crate::imports::Source::Mesh(_)))
                                && !self.mcp_bridge.mesh_textures_configured.contains(&e.id)
                        })
                        .map(|e| e.id)
                        .collect();
                    if !default_tex_ids.is_empty() {
                        self.apply_mesh_upload_options(&default_tex_ids, Some(true), None, None, None);
                    }
                    if include_skin_weights.is_some() || include_joint_positions.is_some() || lock_scale.is_some() {
                        self.apply_mesh_upload_options(&wanted, None, include_skin_weights, include_joint_positions, lock_scale);
                    }
                }
                let mut ids = Vec::new();
                for entry in &self.imports.entries {
                    if !picked(entry.id) {
                        continue;
                    }
                    if matches!(&entry.source, Some(crate::imports::Source::Mesh(_))) {
                        ids.push(entry.id);
                    }
                }
                let rights = self.settings.imports.permissions_for(aurora_net::inventory::upload::Kind::Mesh);
                for id in ids {
                    self.imports
                        .quote_mesh(id, &self.egui_ctx, &self.scene.jobs, &self.world, &self.settings.inventory, rights);
                }
            }
            "upload" | "start" => {
                if !wanted.is_empty() {
                    for entry in &mut self.imports.entries {
                        entry.selected = wanted.contains(&entry.id);
                    }
                }
                if include_textures.is_some() || include_skin_weights.is_some() || include_joint_positions.is_some() || lock_scale.is_some()
                {
                    self.apply_mesh_upload_options(&wanted, include_textures, include_skin_weights, include_joint_positions, lock_scale);
                }
                // the builder's rule: nothing is sent before its fee and land
                // impact have been read
                if let Some(e) = self.imports.entries.iter().find(|e| {
                    e.selected
                        && matches!(e.status, crate::imports::Status::Ready)
                        && matches!(&e.source, Some(crate::imports::Source::Mesh(d)) if d.quote.is_none())
                }) {
                    return Err(McpError::InvalidParams(format!(
                        "'{}' has no quote yet: run asset_upload quote, read upload_price_l$ and land_impact in status, then upload",
                        e.name
                    )));
                }
                let prices = if self.demo {
                    aurora_net::inventory::upload::Prices {
                        texture: Some(10),
                        large_texture: Some(40),
                        sound: Some(10),
                        animation: Some(10),
                    }
                } else {
                    self.world
                        .login
                        .as_ref()
                        .map(|l| aurora_net::inventory::upload::Prices::from_login(&l.raw))
                        .unwrap_or_default()
                }
                .with_fallback(self.world.upload_cost);
                // upload fees have their own MCP budget (AURORA_MCP_UPLOAD_BUDGET),
                // apart from the payment caps
                let Some(cost) = self.imports.total(&prices) else {
                    return Err(McpError::InvalidParams(
                        "the upload's fee is not known (an entry has an error or no quote): fix it, run quote, then upload".into(),
                    ));
                };
                let budget = self.mcp_bridge.effective_policy().upload_budget.max(0);
                let reserved = self.mcp_bridge.pending_upload_reservation.map_or(0, |r| r.reserved);
                let effective_spent = self.mcp_bridge.session_upload_spent.saturating_add(reserved);
                let next = effective_spent.saturating_add(cost.max(0));
                if next > budget {
                    return Err(McpError::PermissionDenied(format!(
                        "this upload costs L${cost}, past the MCP upload budget of L${budget} for this session \
                         (L${effective_spent} already spent or reserved; raise AURORA_MCP_UPLOAD_BUDGET to allow more)"
                    )));
                }
                if !self
                    .imports
                    .start_confirmed(&self.world, &self.settings.inventory, &self.settings.imports, &prices)
                {
                    return Err(McpError::Internal(if self.imports.message.is_empty() {
                        "importer did not start upload".into()
                    } else {
                        self.imports.message.clone()
                    }));
                }
                self.mcp_bridge.pending_upload_reservation = Some(UploadReservation {
                    reserved: cost.max(0),
                    imports_spent_baseline: self.imports.spent,
                });
            }
            "clear" | "remove" => {
                if self.imports.busy() {
                    return Err(McpError::InvalidParams("the importer is uploading: wait, then clear".into()));
                }
                for index in (0..self.imports.entries.len()).rev() {
                    if picked(self.imports.entries[index].id) && !self.imports.entries[index].local {
                        let entry = self.imports.entries.remove(index);
                        self.mcp_bridge.mesh_textures_configured.remove(&entry.id);
                        self.scene.jobs.discard(entry);
                    }
                }
                if self
                    .imports
                    .active
                    .is_some_and(|id| self.imports.entries.iter().all(|e| e.id != id))
                {
                    self.imports.active = self.imports.entries.first().map(|e| e.id);
                }
            }
            "status" => {}
            other => {
                return Err(McpError::InvalidParams(format!(
                    "Unknown asset_upload action '{other}'. Use status, stage, quote, upload, or clear."
                )));
            }
        }

        self.handle_mcp_mesh_upload_status()
    }

    fn handle_mcp_inventory_rez_object(
        &mut self,
        item_id: Uuid,
        position: [f32; 3],
        select: bool,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
        renderer: Option<&mut Renderer>,
    ) {
        let Some(handle) = self.world.main_region else {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        };
        let Some(item) = self.world.inventory.items.get(&item_id).cloned() else {
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!("Inventory item {item_id} not found"))));
            return;
        };
        if item.asset_type != 6 && item.inv_type != 6 {
            let type_str = Self::inventory_item_type_str(item.asset_type, item.inv_type);
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                "Cannot rez inventory item '{}': item is a '{}' (asset_type {}), only 'object' items can be rezzed into the world",
                item.name, type_str, item.asset_type
            ))));
            return;
        }
        let known_local_ids: HashSet<u32> = self.world.objects.iter().map(|(_, o)| o.key.local_id).collect();
        let pos_vec = Vec3::from_array(position);
        let item_name = item.name.clone();
        let remove =
            (crate::world::inventory::actions::agent_mask(&item, self.world.agent_id) & crate::world::inventory::actions::COPY) == 0;
        let source_folder = if crate::world::inventory::actions::library(&self.world.inventory, item.id)
            || self.world.inventory.in_folder_type(item.id, 14)
        {
            Uuid::nil()
        } else {
            item.parent
        };

        self.mcp_bridge
            .build_tx_mgr
            .register_rez(position, Some(item_name), known_local_ids, reply_tx);

        self.send(NetCommand::Build(BuildCmd::RezInventory(Box::new(
            aurora_net::inventory::rez::RezInventory {
                handle,
                group: self.world.group_for_rez(self.settings.build.rez_under_land_group),
                item,
                ray_start: pos_vec,
                ray_end: pos_vec,
                target: Uuid::nil(),
                selected: select,
                remove,
                source_folder,
                from_task: Uuid::nil(),
                notecard: None,
            },
        ))));
        self.progress_mcp_state_machines(renderer);
    }

    fn handle_mcp_object_take_or_derez(
        &mut self,
        local_id: u32,
        action: &str,
        folder_id: Option<Uuid>,
        folder_name: Option<String>,
        destination_object_id: Option<Uuid>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let outcome = self.mcp_take_or_derez(local_id, action, folder_id, folder_name, destination_object_id);
        dispatch_take_or_derez_outcome(
            &mut self.mcp_bridge.pending_takes,
            &mut self.mcp_bridge.pending_saves,
            outcome,
            reply_tx,
        );
    }

    /// Sends the DeRez. A take or take_copy waits as a PendingTake for its
    /// inventory item; save_to_object_contents resolves from_task_id (fetching
    /// full ObjectProperties if needed) and sends SAVE_INTO_TASK_INVENTORY;
    /// delete and return answer immediately.
    fn mcp_take_or_derez(
        &mut self,
        local_id: u32,
        action: &str,
        folder_id: Option<Uuid>,
        folder_name: Option<String>,
        destination_object_id: Option<Uuid>,
    ) -> Result<TakeOrDerezOutcome, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let (idx, object_uuid) = self.resolve_prim_by_local_id(local_id)?;
        let act = action.trim().to_ascii_lowercase();
        if matches!(act.as_str(), "save_to_object_contents" | "save_back") {
            let root_idx = crate::build::root_of(&self.world, idx);
            let root = self
                .world
                .objects
                .get(root_idx)
                .ok_or_else(|| McpError::InvalidParams(format!("Object {local_id} not found")))?;
            if root.parent_id != 0 {
                return Err(McpError::InvalidParams("cannot save an attachment back to object contents".into()));
            }
            let root_handle = root.key.region;
            let root_local_id = root.key.local_id;
            let root_uuid = root.full_id;
            let dest = if let Some(explicit) = destination_object_id {
                if explicit.is_nil() {
                    return Err(McpError::InvalidParams("destination_object_id cannot be nil".into()));
                }
                explicit
            } else if let Some(props) = self.build.props.get(&root_uuid).filter(|p| p.full) {
                if props.from_task_id.is_nil() {
                    return Err(McpError::InvalidParams(
                        "object was not rezzed from another object's contents (from_task_id is nil)".into(),
                    ));
                }
                props.from_task_id
            } else {
                // Full ObjectProperties (carrying from_task_id) are not cached yet:
                // request them via ObjectSelect and dispatch the DeRez once they arrive.
                self.mcp_send(NetCommand::Build(BuildCmd::Select {
                    handle: root_handle,
                    local_ids: vec![root_local_id],
                }))?;
                return Ok(TakeOrDerezOutcome::PendingSave(PendingSaveToContentsSpec {
                    handle: root_handle,
                    local_id: root_local_id,
                    object_uuid: root_uuid,
                    started: Instant::now(),
                }));
            };
            self.mcp_send(NetCommand::Build(BuildCmd::DeRez {
                handle: root_handle,
                local_ids: vec![root_local_id],
                destination: aurora_net::build::derez::SAVE_INTO_TASK_INVENTORY,
                destination_id: dest,
                group_id: self.world.groups.active,
            }))?;
            self.build.contents_changed(dest);
            return Ok(TakeOrDerezOutcome::Immediate(ViewerResponse::Json(json!({
                "ok": true,
                "local_id": root_local_id,
                "action": "save_to_object_contents",
                "destination_object_id": dest.to_string(),
            }))));
        }
        let destination = match act.as_str() {
            "take" => aurora_net::build::derez::TAKE_INTO_AGENT_INVENTORY,
            "take_copy" | "copy" => aurora_net::build::derez::ACQUIRE_TO_AGENT_INVENTORY,
            "delete" | "trash" => aurora_net::build::derez::TRASH,
            "return" => aurora_net::build::derez::RETURN_TO_OWNER,
            other => {
                return Err(McpError::InvalidParams(format!(
                    "Unknown object_take_or_derez action '{other}'. Use take, take_copy, delete, return, or save_to_object_contents."
                )));
            }
        };
        let named = match folder_name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            None => None,
            Some(name) => {
                let found: Vec<Uuid> = self
                    .world
                    .inventory
                    .folders
                    .values()
                    .filter(|f| !f.library && f.info.name == name)
                    .map(|f| f.info.id)
                    .collect();
                match found[..] {
                    [one] => Some(one),
                    [] => return Err(McpError::InvalidParams(format!("no inventory folder named '{name}'"))),
                    _ => {
                        return Err(McpError::InvalidParams(format!(
                            "{} inventory folders are named '{name}': give folder_id",
                            found.len()
                        )));
                    }
                }
            }
        };
        // the agent's own system folder, never the Library's of the same type
        // (a take once went to a Library folder)
        let system = |kind: i32| {
            self.world
                .inventory
                .folders
                .values()
                .find(|f| !f.library && f.info.type_default == kind)
                .map(|f| f.info.id)
                .unwrap_or(self.world.inventory.root)
        };
        let destination_id = folder_id.or(named).unwrap_or_else(|| {
            if destination == aurora_net::build::derez::TRASH {
                system(14)
            } else {
                system(6)
            }
        });
        let group_id = self.world.group_for_rez(self.settings.build.rez_under_land_group);
        let is_take = matches!(
            destination,
            aurora_net::build::derez::TAKE_INTO_AGENT_INVENTORY | aurora_net::build::derez::ACQUIRE_TO_AGENT_INVENTORY
        );
        let (take_name, before) = if is_take {
            let name = self.build.props.get(&object_uuid).map(|p| p.name.clone()).filter(|n| !n.is_empty());
            if name.is_none() {
                // the new item is recognised by the object's name: fetch it first
                self.send(NetCommand::RequestObjectProperties {
                    handle,
                    object: object_uuid,
                });
                return Err(McpError::InvalidParams(
                    "the object's name is not known yet: call again in a moment".into(),
                ));
            }
            let inv = &self.world.inventory;
            let before: HashSet<Uuid> = if let Some(folder) = inv
                .folders
                .get(&destination_id)
                .filter(|f| f.state == crate::world::inventory::FetchState::Fetched)
            {
                folder.items.iter().copied().collect()
            } else {
                inv.items
                    .values()
                    .filter(|it| it.parent == destination_id)
                    .map(|it| it.id)
                    .collect()
            };
            (name.unwrap_or_default(), before)
        } else {
            (String::new(), HashSet::new())
        };
        self.mcp_send(NetCommand::Build(BuildCmd::DeRez {
            handle,
            local_ids: vec![local_id],
            destination,
            destination_id,
            group_id,
        }))?;
        if is_take {
            return Ok(TakeOrDerezOutcome::Pending(PendingTakeSpec {
                local_id,
                action: act,
                name: take_name,
                folder: destination_id,
                before,
                started: Instant::now(),
            }));
        }
        Ok(TakeOrDerezOutcome::Immediate(ViewerResponse::Json(json!({
            "ok": true,
            "local_id": local_id,
            "action": act,
            "destination_folder": destination_id.to_string(),
        }))))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_prim_set_material(
        &mut self,
        local_id: u32,
        face: Option<i32>,
        texture_id: Option<Uuid>,
        material_id: Option<Uuid>,
        color: Option<[f32; 4]>,
        repeats: Option<[f32; 2]>,
        offsets: Option<[f32; 2]>,
        rotation_rad: Option<f32>,
        glow: Option<f32>,
        fullbright: Option<bool>,
        alpha_mode: Option<u8>,
        bump_shiny: Option<u8>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let (idx, _) = self.resolve_prim_by_local_id(local_id)?;
        self.check_object_modify_permission(idx)?;

        let num_faces = self.build.num_faces(&self.world, idx);
        let mut te = self.world.objects.get(idx).unwrap().te.as_deref().cloned().unwrap_or_default();

        // the object's own faces (a 2-face mesh has 2, though its texture
        // entry may carry 8)
        let faces_here = num_faces.clamp(1, te.faces.len().max(1));
        let target_indices: Vec<usize> = match face {
            Some(f) if f >= 0 && (f as usize) < faces_here => vec![f as usize],
            Some(f) if f >= 0 => {
                return Err(McpError::InvalidParams(format!(
                    "face {f} does not exist: this prim has {faces_here} faces (0..{})",
                    faces_here - 1
                )));
            }
            _ => (0..faces_here).collect(),
        };

        let resolved_texture = texture_id
            .map(|tex| self.resolve_and_admit_prim_asset(idx, tex, 0, "texture"))
            .transpose()?;
        let material_asset = material_id
            .map(|mat| self.resolve_and_admit_prim_asset(idx, mat, 57, "material"))
            .transpose()?;

        for &fi in &target_indices {
            if let Some(tf) = te.faces.get_mut(fi) {
                if let Some(tex) = resolved_texture {
                    tf.texture = tex;
                }
                if let Some(rgba) = color {
                    tf.color = rgba;
                }
                if let Some([sx, sy]) = repeats {
                    tf.scale_s = sx;
                    tf.scale_t = sy;
                }
                if let Some([ox, oy]) = offsets {
                    tf.offset_s = ox;
                    tf.offset_t = oy;
                }
                if let Some(rot) = rotation_rad {
                    tf.rotation = rot;
                }
                if let Some(g) = glow {
                    tf.glow = g.clamp(0.0, 1.0);
                }
                if let Some(bs) = bump_shiny {
                    let fb_bit = tf.bump_shiny_fullbright & 0x20;
                    tf.bump_shiny_fullbright = (bs & !0x20) | fb_bit;
                }
                if let Some(fb) = fullbright {
                    if fb {
                        tf.bump_shiny_fullbright |= 0x20;
                    } else {
                        tf.bump_shiny_fullbright &= !0x20;
                    }
                }
            }
        }

        // Resolve existing legacy materials BEFORE mutating textures so an
        // uncached face material is fetched without overwriting unrelated
        // normal/specular maps with defaults.
        let mut resolved_legacy_puts: Option<Vec<(usize, u8, Uuid, crate::scene::legacy_mat::LegacyMaterial)>> = None;
        if let Some(am) = alpha_mode {
            let clamped_mode = am.min(3);
            let obj_uuid = self.world.objects.get(idx).map(|o| o.full_id).unwrap_or_default();
            let region_cap = self.world.regions.get(&handle).and_then(|r| {
                r.caps.get("RenderMaterials").map(|url| crate::scene::legacy_mat::RegionCap {
                    url,
                    limits: r.materials_limits,
                })
            });
            let mut puts = Vec::with_capacity(target_indices.len());
            let mut any_loading = false;
            for &fi in &target_indices {
                let face_u8 = fi as u8;
                let tf_mat_id = self
                    .world
                    .objects
                    .get(idx)
                    .and_then(|o| o.te.as_ref())
                    .and_then(|t| t.faces.get(fi))
                    .map(|tf| tf.material_id)
                    .unwrap_or_default();
                let pending = self
                    .build
                    .ui
                    .legacy_pending
                    .get(&(obj_uuid, face_u8))
                    .filter(|(old, _)| *old == tf_mat_id)
                    .and_then(|(_, m)| m.clone());
                let legacy = if let Some(m) = pending {
                    Some(m)
                } else if tf_mat_id.is_nil() {
                    Some(crate::scene::legacy_mat::LegacyMaterial::default())
                } else {
                    self.scene.legacy_mats.get(&tf_mat_id, region_cap).map(|m| (*m).clone())
                };
                if let Some(mut mat) = legacy {
                    mat.diffuse_alpha_mode = clamped_mode;
                    puts.push((idx, face_u8, tf_mat_id, mat));
                } else {
                    any_loading = true;
                }
            }
            if any_loading {
                return Err(McpError::Internal(
                    "existing face material is still loading; requested fetch from region — retry shortly".into(),
                ));
            }
            resolved_legacy_puts = Some(puts);
        }

        let te_changed = resolved_texture.is_some()
            || color.is_some()
            || repeats.is_some()
            || offsets.is_some()
            || rotation_rad.is_some()
            || glow.is_some()
            || bump_shiny.is_some()
            || fullbright.is_some();
        if te_changed {
            let packed = aurora_prim::te::pack_texture_entry(&te, num_faces);
            let obj = self.world.objects.get_mut(idx).unwrap();
            let media_url = obj.media_url.clone();
            obj.te = Some(Arc::new(te));
            obj.material_dirty = true;
            self.send(NetCommand::Build(BuildCmd::SetTextures {
                handle,
                local_id,
                media_url,
                texture_entry: packed,
            }));
        }

        if let Some(resolved_puts) = resolved_legacy_puts {
            let obj_uuid = self.world.objects.get(idx).map(|o| o.full_id).unwrap_or_default();
            let mut puts = Vec::with_capacity(resolved_puts.len());
            for (obj_idx, face_u8, tf_mat_id, legacy) in resolved_puts {
                self.build
                    .ui
                    .legacy_pending
                    .insert((obj_uuid, face_u8), (tf_mat_id, Some(legacy.clone())));
                puts.push((obj_idx, face_u8, Some(legacy)));
            }
            self.build.legacy_put(&self.world, puts);
            self.flush_build();
        }

        // material_id is the PBR (glTF) material, PRIM_RENDER_MATERIAL: it goes
        // by ModifyMaterialParams, as dropping a material on a face does, not
        // into the texture entry (whose material id is the old Blinn-Phong
        // one, and which the simulator ignored: the face read back NULL_KEY).
        // An inventory item's id is taken to its asset; NULL_KEY removes.
        if let Some(asset) = material_asset {
            let updates = target_indices
                .iter()
                .map(|&fi| crate::build::materials::GltfUpdate {
                    object: idx,
                    face: fi as u8,
                    asset: Some(asset),
                    over: None,
                })
                .collect();
            self.build.gltf_update(&mut self.world, updates);
            self.flush_build();
        }

        let ids = crate::world::inventory::asset_ids::AssetIds::of(&self.world);
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "local_id": local_id,
            "face": face.unwrap_or(-1),
            "num_faces": faces_here,
            "faces_set": target_indices,
            "render_material": material_asset.map(|a| ids.id(a).to_string()),
            "note": material_asset.map(|_| "sent by ModifyMaterialParams: read it back with PRIM_RENDER_MATERIAL, or radar/object properties, after a moment"),
        })))
    }

    // ---- Phase 6: Suite 2 — Remaining 13 Legacy Viewer MCP Tools (43/43 Parity) ----

    fn handle_mcp_mesh_upload_status(&self) -> Result<ViewerResponse, McpError> {
        const LEVEL_NAMES: [&str; 4] = ["lowest", "low", "medium", "high"];
        let mut entries_json = Vec::new();
        for entry in &self.imports.entries {
            let mut item = json!({
                "id": entry.id.to_string(),
                "name": entry.name,
                "path": entry.path.display().to_string(),
                "local": entry.local,
                "selected": entry.selected,
                "status": format!("{:?}", entry.status),
                "error": match &entry.status {
                    crate::imports::Status::Error(e) => Some(e.as_str()),
                    _ => None,
                },
            });
            if let Some(crate::imports::Source::Mesh(draft)) = &entry.source
                && let Some(obj) = item.as_object_mut()
            {
                let lod_counts: Vec<Value> = draft
                    .lods
                    .iter()
                    .enumerate()
                    .map(|(level, lod)| {
                        let tris = |s: &aurora_assets::import_mesh::Scene| {
                            s.models.iter().map(aurora_assets::import_mesh::Model::triangles).sum::<usize>()
                        };
                        // a level from a file reports that file's triangles; a
                        // generated one reports its target
                        let file = match (&lod.file, level) {
                            (Some(scene), _) => Some(tris(scene)),
                            (None, 3) if matches!(lod.source, crate::imports::mesh::LodSource::File) => Some(tris(&draft.scene)),
                            _ => None,
                        };
                        json!({
                            "level": level,
                            "name": LEVEL_NAMES[level],
                            "source": format!("{:?}", lod.source),
                            "triangles": file.unwrap_or(lod.triangles),
                            "from_file": file.is_some(),
                            "path": lod.path.as_ref().map(|p| p.display().to_string()),
                            "error": lod.error,
                        })
                    })
                    .collect();
                obj.insert("lods".into(), json!(lod_counts));
                obj.insert(
                    "links".into(),
                    json!(draft.scene.models.iter().map(|m| m.name.clone()).collect::<Vec<_>>()),
                );
                obj.insert(
                    "physics".into(),
                    json!({
                        "path": draft.physics_path.as_ref().filter(|_| draft.physics_file.is_some()).map(|p| p.display().to_string()),
                        "source": draft.options.physics_source,
                    }),
                );
                if draft.quote.is_none() {
                    obj.insert("quote".into(), json!(null));
                }
                obj.insert("scale".into(), json!(draft.options.scale));
                obj.insert("include_textures".into(), json!(draft.options.textures));
                obj.insert("include_skin_weights".into(), json!(draft.options.skin));
                obj.insert("include_joint_positions".into(), json!(draft.options.joints));
                obj.insert("lock_scale".into(), json!(draft.options.lock_scale));
                obj.insert("has_skin".into(), json!(draft.inspector.avatar.has_skin));
                obj.insert("skin_valid".into(), json!(draft.inspector.avatar.valid()));
                obj.insert("skin_unknown_joints".into(), json!(draft.inspector.avatar.unknown));
                obj.insert("skin_too_many_joints".into(), json!(draft.inspector.avatar.too_many));
                obj.insert("skin_joint_count".into(), json!(draft.inspector.avatar.joints.len()));
                obj.insert("warnings".into(), json!(draft.scene.warnings));
                if let Some(quote) = &draft.quote {
                    obj.insert(
                        "quote".into(),
                        json!({
                            "upload_price_l$": quote.cost,
                            "land_impact": quote.data.get("resource_cost").as_f64(),
                            "download_weight": quote.data.get("model_streaming_cost").as_f64(),
                            "physics_weight": quote.data.get("physics_cost").as_f64(),
                            "server_weight": quote.data.get("simulation_cost").as_f64(),
                        }),
                    );
                }
            }
            entries_json.push(item);
        }

        Ok(ViewerResponse::Json(json!({
            "open": self.imports.open,
            "busy": self.imports.busy(),
            "choice": format!("{:?}", self.imports.choice),
            "pending_files": self.imports.pending_files.is_some(),
            "entries_count": entries_json.len(),
            "entries": entries_json,
        })))
    }

    fn handle_mcp_native_file_dialogs(&self) -> Value {
        let mut dialogs = Vec::new();
        if self.imports.open || self.imports.pending_files.is_some() {
            dialogs.push(json!({
                "dialog_id": 1,
                "title": "Import",
                "choice": format!("{:?}", self.imports.choice),
                "ready_for_path": !self.imports.busy() && self.imports.pending_files.is_none(),
            }));
        }
        json!({
            "count": dialogs.len(),
            "dialogs": dialogs,
        })
    }

    fn handle_mcp_native_file_choose(&mut self, dialog_id: i64, filename: &str) -> Result<ViewerResponse, McpError> {
        let path = aurora_mcp::asset_inspect::validate_local_file_path(
            filename,
            &["gltf", "glb", "dae", "png", "jpg", "jpeg", "tga", "bmp", "webp", "gif"],
            Some(128 * 1024 * 1024),
        )?;
        let choice = self.imports.choice;
        let local = choice == crate::imports::Choice::Local;
        self.imports.open = true;
        if !self.imports.load_paths(
            &self.scene.jobs,
            &self.egui_ctx,
            self.settings.imports.texture(),
            choice,
            local,
            vec![path.clone()],
        ) {
            return Err(McpError::Internal(
                "importer is busy with another file load or dialog; retry shortly".into(),
            ));
        }
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "dialog_id": dialog_id,
            "filename": path.display().to_string(),
            "choice": format!("{choice:?}"),
        })))
    }

    fn collect_virtual_ui_nodes(&self) -> Vec<(String, String, bool, bool, Value)> {
        let mut nodes = vec![("/main_view".to_string(), "main_view".to_string(), true, true, Value::Null)];
        for f in self.collect_floater_list() {
            let name = f["name"].as_str().unwrap_or("");
            let open = f["open"].as_bool().unwrap_or(false);
            nodes.push((format!("/main_view/floaters/{name}"), name.to_string(), open, true, json!(open)));
        }
        // Blender Live controls
        let bl_open = self.blender_live.open;
        for (ctrl, enabled, val) in [
            ("start", !self.blender_live.running(), json!(self.blender_live.running())),
            ("stop", self.blender_live.running(), json!(self.blender_live.running())),
            (
                "remove_meshes",
                !self.blender_live.objects.is_empty(),
                json!(self.blender_live.objects.len()),
            ),
            ("import", self.blender_live.snapshot.is_some(), json!(self.blender_live.triangles)),
        ] {
            nodes.push((
                format!("/main_view/floaters/blender_live/{ctrl}"),
                ctrl.to_string(),
                bl_open,
                enabled,
                val,
            ));
        }
        // Importer controls
        let imp_open = self.imports.open;
        for (ctrl, enabled) in [
            ("add_files", !self.imports.busy()),
            ("calculate_fees", !self.imports.entries.is_empty() && !self.imports.busy()),
            ("import", !self.imports.entries.is_empty() && !self.imports.busy()),
            ("cancel", true),
        ] {
            nodes.push((
                format!("/main_view/floaters/local_mesh/{ctrl}"),
                ctrl.to_string(),
                imp_open,
                enabled,
                json!(self.imports.entries.len()),
            ));
        }
        nodes
    }

    fn handle_mcp_ui_inspect(&self, path: &str) -> Result<ViewerResponse, McpError> {
        let norm = path.trim().trim_end_matches('/');
        let target = if norm.is_empty() { "/main_view" } else { norm };
        let nodes = self.collect_virtual_ui_nodes();
        if let Some((p, name, visible, enabled, val)) = nodes.iter().find(|(p, ..)| p.eq_ignore_ascii_case(target)) {
            let children: Vec<String> = nodes
                .iter()
                .filter(|(cp, ..)| {
                    cp.len() > p.len() && cp.starts_with(p.as_str()) && cp[p.len()..].starts_with('/') && !cp[p.len() + 1..].contains('/')
                })
                .map(|(cp, ..)| cp.clone())
                .collect();
            return Ok(ViewerResponse::Json(json!({
                "path": p,
                "name": name,
                "visible": visible,
                "enabled": enabled,
                "value": val,
                "children": children,
            })));
        }
        Err(McpError::InvalidParams(format!(
            "UI path '{target}' not found. Use ui_find to discover available paths."
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_ui_find(
        &self,
        query: &str,
        under: &str,
        search_in: &str,
        match_mode: &str,
        max_depth: Option<usize>,
        include_info: bool,
        offset: usize,
        limit: usize,
    ) -> Result<ViewerResponse, McpError> {
        let q = query.trim().to_ascii_lowercase();
        let prefix = under.trim().trim_end_matches('/').to_ascii_lowercase();
        let nodes = self.collect_virtual_ui_nodes();
        let mut matches = Vec::new();
        for (p, name, visible, enabled, val) in nodes {
            let p_low = p.to_ascii_lowercase();
            if !prefix.is_empty() && !p_low.starts_with(&prefix) {
                continue;
            }
            if let Some(md) = max_depth {
                let rel = if prefix.is_empty() {
                    p_low.as_str()
                } else {
                    &p_low[prefix.len()..]
                };
                let depth = rel.matches('/').count();
                if depth > md {
                    continue;
                }
            }
            let hay = if search_in.eq_ignore_ascii_case("name") {
                name.to_ascii_lowercase()
            } else {
                p_low
            };
            let matched = match match_mode {
                "exact" => hay == q,
                "prefix" => hay.starts_with(&q),
                _ => q.is_empty() || hay.contains(&q),
            };
            if matched {
                if include_info {
                    matches.push(json!({
                        "path": p,
                        "name": name,
                        "visible": visible,
                        "enabled": enabled,
                        "value": val,
                    }));
                } else {
                    matches.push(json!(p));
                }
            }
        }
        let total = matches.len();
        let paged: Vec<Value> = matches.into_iter().skip(offset).take(limit).collect();
        Ok(ViewerResponse::Json(json!({
            "total": total,
            "offset": offset,
            "count": paged.len(),
            "results": paged,
        })))
    }

    fn handle_mcp_ui_click(
        &mut self,
        path: &str,
        button: &str,
        floater: Option<&str>,
        observe_path: Option<&str>,
    ) -> Result<ViewerResponse, McpError> {
        if let Some(f) = floater {
            let _ = self.set_floater_open(f, true);
        }
        let p = path.trim().to_ascii_lowercase();
        if p.is_empty() && floater.is_some() {
            // only opening the floater was asked
        } else if p.ends_with("/blender_live/remove_meshes") || p == "remove_meshes" {
            let _ = self.handle_mcp_livemesh_control("remove_meshes", None)?;
        } else if p.ends_with("/blender_live/import") {
            let _ = self.handle_mcp_livemesh_control("import_to_uploader", None)?;
        } else if p.ends_with("/blender_live/start") {
            let _ = self.handle_mcp_livemesh_control("start", None)?;
        } else if p.ends_with("/blender_live/stop") {
            let _ = self.handle_mcp_livemesh_control("stop", None)?;
        } else if p.ends_with("/calculate_fees") {
            let _ = self.handle_mcp_asset_upload("quote", Vec::new(), None, None, None, None, None, Vec::new())?;
        } else if p.ends_with("/local_mesh/import") {
            let _ = self.handle_mcp_asset_upload("upload", Vec::new(), None, None, None, None, None, Vec::new())?;
        } else if p.ends_with("/local_mesh/cancel") {
            self.imports.cancel_remaining();
        } else if let Some(floater_name) = p.strip_prefix("/main_view/floaters/")
            && !floater_name.contains('/')
        {
            let _ = self.set_floater_open(floater_name, true)?;
        } else {
            return Err(McpError::NotImplemented(format!(
                "ui_click cannot press '{path}': only floaters (/main_view/floaters/<name>) and the Blender Live / mesh import \
                 buttons are wired. Use the dedicated tool instead (e.g. prim_*, asset_upload, nav_move_and_teleport)"
            )));
        }

        let observed = observe_path.and_then(|op| self.handle_mcp_ui_inspect(op).ok()).map(|r| match r {
            ViewerResponse::Json(v) => v,
            _ => Value::Null,
        });
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "clicked": path,
            "button": button,
            "observed": observed,
        })))
    }

    fn handle_mcp_ui_get_value(&self, path: &str) -> Result<ViewerResponse, McpError> {
        self.handle_mcp_ui_inspect(path)
    }

    fn handle_mcp_ui_set_text(&mut self, path: &str, text: &str) -> Result<ViewerResponse, McpError> {
        let p = path.trim().to_ascii_lowercase();
        if p.contains("chat") {
            self.chat_ui.input = text.to_owned();
        } else {
            return Err(McpError::NotImplemented(format!(
                "ui_set_text can only fill the chat input bar, not '{path}'; to speak use comms_send"
            )));
        }
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "path": path,
            "text": text,
        })))
    }

    fn handle_mcp_ui_select(&mut self, path: &str, value: Value) -> Result<ViewerResponse, McpError> {
        let selected = if (path.contains("local_mesh") || path.contains("import"))
            && let Some(choice_str) = value.as_str()
        {
            let normalized = choice_str.trim().to_ascii_lowercase();
            let choice = match normalized.as_str() {
                "mesh" => crate::imports::Choice::Mesh,
                "texture" => crate::imports::Choice::Texture,
                "sound" => crate::imports::Choice::Sound,
                "animation" => crate::imports::Choice::Animation,
                "material" => crate::imports::Choice::Material,
                "local" => crate::imports::Choice::Local,
                other => {
                    return Err(McpError::InvalidParams(format!(
                        "Unknown importer kind '{other}'. Use mesh, texture, sound, animation, material, or local."
                    )));
                }
            };
            self.imports.select_type(choice);
            normalized
        } else {
            return Err(McpError::NotImplemented(format!(
                "ui_select only picks the importer's kind (path containing 'import', value e.g. \"mesh\"), not '{path}'"
            )));
        };
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "path": path,
            "selected": selected,
        })))
    }

    fn handle_mcp_ui_press_key(
        &mut self,
        path: &str,
        keysym: &str,
        modifiers: &[String],
        observe_path: Option<&str>,
    ) -> Result<ViewerResponse, McpError> {
        let _ = (modifiers, observe_path);
        Err(McpError::NotImplemented(format!(
            "ui_press_key does not inject key presses yet (asked: '{keysym}' on '{path}'); use the dedicated tool for the action"
        )))
    }

    fn handle_mcp_ui_list_menus(&self, query: &str) -> Result<ViewerResponse, McpError> {
        let q = query.trim().to_ascii_lowercase();
        let all_menus = [
            "world.login",
            "world.sit_down",
            "world.stand_up",
            "world.teleport_home",
            "build.open",
            "build.edit_particles",
            "file.import_mesh",
            "file.import_texture",
            "file.import_sound",
            "file.import_animation",
            "file.blender_live",
            "file.snapshot",
            "avatar.poser",
            "avatar.ao",
            "avatar.appearance",
            "avatar.reset_skeleton",
        ];
        let matched: Vec<&str> = all_menus.into_iter().filter(|m| q.is_empty() || m.contains(&q)).collect();
        Ok(ViewerResponse::Json(json!({
            "count": matched.len(),
            "menus": matched,
        })))
    }

    fn handle_mcp_ui_invoke_menu(&mut self, name: &str) -> Result<ViewerResponse, McpError> {
        let key = name.trim().to_ascii_lowercase();
        match key.as_str() {
            "file.import_mesh" => {
                self.imports.open(crate::imports::Choice::Mesh);
                self.imports.open = true;
            }
            "file.import_texture" => {
                self.imports.open(crate::imports::Choice::Texture);
                self.imports.open = true;
            }
            "file.import_sound" => {
                self.imports.open(crate::imports::Choice::Sound);
                self.imports.open = true;
            }
            "file.import_animation" => {
                self.imports.open(crate::imports::Choice::Animation);
                self.imports.open = true;
            }
            "file.blender_live" => {
                self.blender_live.open = true;
            }
            "file.snapshot" => {
                self.panels.snapshot = true;
            }
            "build.open" => {
                self.build.open = true;
            }
            "build.edit_particles" => {
                self.open_particle_editor();
            }
            "avatar.poser" => {
                self.ik_editor.open = true;
            }
            "avatar.ao" => {
                self.panels.ao = true;
            }
            "avatar.appearance" => {
                self.panels.appearance = true;
            }
            "avatar.reset_skeleton" => {
                self.scene.reset_skeleton(self.world.agent_id, false);
            }
            "world.sit_down" => {
                self.mcp_send(NetCommand::OneShotControl(aurora_net::control::SIT_ON_GROUND))?;
                self.world.agent.ground_sit = true;
            }
            "world.stand_up" => {
                self.mcp_send(NetCommand::OneShotControl(aurora_net::control::STAND_UP))?;
                self.world.agent.ground_sit = false;
            }
            "world.teleport_home" => {
                self.mcp_send(NetCommand::TeleportHome)?;
            }
            "world.login" | "viewer.login" | "login" => {
                return self.handle_mcp_viewer_login(None, None, None, None);
            }
            "world.new_prim" | "build.link" | "build.unlink" | "world.set_home" => {
                return Err(McpError::NotImplemented(format!(
                    "menu '{key}' is not wired; use prim_rez_new / prim_link (delink: true) instead"
                )));
            }
            other => {
                return Err(McpError::InvalidParams(format!(
                    "Unknown menu '{other}'. Call ui_list_menus to inspect valid menu entries."
                )));
            }
        }
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "invoked": key,
        })))
    }

    // ---- Phase 6: Suite 3 — In-World Object Interaction, Notecards & Particles ----

    pub(super) fn flush_mcp_object_releases(&mut self) {
        while let Some(rel) = self.mcp_bridge.pending_object_releases.pop_front() {
            let _ = self.mcp_send(NetCommand::ObjectRelease {
                handle: rel.handle,
                local_id: rel.local_id,
                surface: rel.surface,
            });
            let _ = rel.reply_tx.send(Err(McpError::NotInWorld));
        }
    }

    fn handle_mcp_object_touch(
        &mut self,
        local_id: u32,
        face: i32,
        uv: [f32; 2],
        st: [f32; 2],
        hold_ms: u64,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let Some(handle) = self.world.main_region else {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        };
        let (idx, _) = match self.resolve_prim_by_local_id(local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        let obj = self.world.objects.get(idx).unwrap();
        let pos = obj.position;
        let surface = aurora_net::TouchSurface {
            uv: Vec3::new(uv[0], uv[1], 0.0),
            st: Vec3::new(st[0], st[1], 0.0),
            face,
            position: pos,
            normal: Vec3::Z,
            binormal: Vec3::Y,
        };
        if let Err(e) = self.mcp_send(NetCommand::ObjectGrab {
            handle,
            local_id,
            offset: Vec3::ZERO,
            surface,
        }) {
            let _ = reply_tx.send(Err(e));
            return;
        }
        if hold_ms == 0 {
            if let Err(e) = self.mcp_send(NetCommand::ObjectRelease { handle, local_id, surface }) {
                let _ = reply_tx.send(Err(e));
                return;
            }
            let _ = reply_tx.send(Ok(ViewerResponse::Json(json!({
                "ok": true,
                "local_id": local_id,
                "face": face,
                "uv": uv,
                "st": st,
                "hold_ms": hold_ms,
            }))));
        } else {
            self.mcp_bridge.pending_object_releases.push_back(PendingObjectRelease {
                handle,
                local_id,
                face,
                uv,
                st,
                hold_ms,
                surface,
                release_at: Instant::now() + Duration::from_millis(hold_ms),
                reply_tx,
            });
        }
    }

    fn handle_mcp_avatar_sit(
        &mut self,
        action: &str,
        target_local_id: Option<u32>,
        target_uuid: Option<Uuid>,
        offset: Option<[f32; 3]>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let act = action.trim().to_ascii_lowercase();
        if act == "stand" || act == "stand_up" {
            self.world.agent.seated = false;
            self.world.agent.ground_sit = false;
            self.send(NetCommand::OneShotControl(aurora_net::control::STAND_UP));
            return Ok(ViewerResponse::Json(json!({
                "ok": true,
                "action": "stand",
            })));
        }
        let target = if let Some(uuid) = target_uuid {
            uuid
        } else if let Some(lid) = target_local_id {
            let (idx, _) = self.resolve_prim_by_local_id(lid)?;
            self.world.objects.get(idx).unwrap().full_id
        } else {
            return Err(McpError::InvalidParams(
                "Provide 'target_local_id' or 'target_uuid' when action is 'sit'".into(),
            ));
        };
        let off = offset.map(Vec3::from_array).unwrap_or(Vec3::ZERO);
        self.send(NetCommand::RequestSit {
            handle,
            target,
            offset: off,
        });
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "action": "sit",
            "target_uuid": target.to_string(),
        })))
    }

    fn handle_mcp_notecard_read(&mut self, item_id: Uuid, object_local_id: Option<u32>) -> Result<ViewerResponse, McpError> {
        if self.world.rlva.has("viewnote") {
            return Err(McpError::PermissionDenied(
                "RLVa @viewnote restriction prevents reading notecards".into(),
            ));
        }
        if let Some(lid) = object_local_id {
            let (idx, _) = self.resolve_prim_by_local_id(lid)?;
            let obj_uuid = self.world.objects.get(idx).unwrap().full_id;
            let Some(meta) = self.task_notecard_item(obj_uuid, item_id) else {
                return Err(McpError::InvalidParams(format!(
                    "Task notecard {item_id} not found on object {lid}"
                )));
            };
            let mask = crate::world::inventory::actions::agent_mask(&meta, self.world.agent_id);
            if (mask & crate::world::inventory::actions::COPY) == 0 && self.world.god_level == 0 {
                return Err(McpError::PermissionDenied(
                    "Creator permissions forbid reading this task notecard (no Copy)".into(),
                ));
            }
            self.open_task_notecard(obj_uuid, item_id);
            let Some(doc) = self.task_notecards.get(&(obj_uuid, item_id)) else {
                return Err(McpError::PermissionDenied(format!(
                    "task notecard {item_id} on object {lid} could not be opened"
                )));
            };
            return match doc.state.preview_text.as_ref() {
                None => Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "item_id": item_id.to_string(),
                    "object_local_id": lid,
                    "name": meta.name,
                    "loading": true,
                    "text": null,
                    "note": "fetching the task notecard: call notecard_read again in a moment",
                }))),
                Some(Err(e)) => Err(McpError::InvalidParams(format!(
                    "task notecard {item_id} on object {lid} could not be read: {e}"
                ))),
                Some(Ok(text)) => Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "item_id": item_id.to_string(),
                    "object_local_id": lid,
                    "name": meta.name,
                    "text": text,
                }))),
            };
        }

        let Some(item) = self.world.inventory.items.get(&item_id) else {
            return Err(McpError::InvalidParams(format!("Inventory notecard {item_id} not found")));
        };
        let item_mask = crate::world::inventory::actions::agent_mask(item, self.world.agent_id);
        if (item_mask & crate::world::inventory::actions::COPY) == 0 && self.world.god_level == 0 {
            return Err(McpError::PermissionDenied(
                "Creator permissions forbid reading this notecard (no Copy)".into(),
            ));
        }
        let name = item.name.clone();
        // The text is only held while the notecard is the inventory preview. If it
        // is not, start fetching it (as opening it in inventory does) and say so,
        // rather than answer "" as if the notecard were empty.
        if self.inventory_ui.preview != Some(item_id) {
            let item = item.clone();
            self.inventory_ui.preview = Some(item_id);
            self.inventory_ui.preview_text = None;
            self.send(NetCommand::PreviewInventoryItem(item));
            return Ok(ViewerResponse::Json(json!({
                "ok": true,
                "item_id": item_id.to_string(),
                "name": name,
                "loading": true,
                "text": null,
                "note": "fetching the notecard: call notecard_read again in a moment",
            })));
        }
        match self.inventory_ui.preview_text.as_ref() {
            None => Ok(ViewerResponse::Json(json!({
                "ok": true,
                "item_id": item_id.to_string(),
                "name": name,
                "loading": true,
                "text": null,
                "note": "still fetching: call notecard_read again in a moment",
            }))),
            Some(Err(e)) => Err(McpError::InvalidParams(format!("notecard {item_id} could not be read: {e}"))),
            Some(Ok(text)) => Ok(ViewerResponse::Json(json!({
                "ok": true,
                "item_id": item_id.to_string(),
                "name": name,
                "text": text,
            }))),
        }
    }

    fn resolve_notecard_parent_folder(&self, folder_id: Option<Uuid>) -> Result<Uuid, McpError> {
        if let Some(fid) = folder_id {
            if fid.is_nil() {
                return Err(McpError::InvalidParams("folder_id cannot be nil UUID".into()));
            }
            if !self.world.inventory.folders.is_empty() && !self.world.inventory.folders.contains_key(&fid) {
                return Err(McpError::InvalidParams(format!("Inventory folder {fid} not found")));
            }
            return Ok(fid);
        }
        let parent = crate::world::inventory::actions::system(&self.world.inventory, 7).unwrap_or(self.world.inventory.root);
        if parent.is_nil() {
            return Err(McpError::Internal("Inventory Notecards/root folder is not loaded yet".into()));
        }
        Ok(parent)
    }

    fn handle_mcp_notecard_write(
        &mut self,
        item_id: Option<Uuid>,
        object_local_id: Option<u32>,
        name: Option<String>,
        folder_id: Option<Uuid>,
        body: &str,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let encoded = match aurora_net::inventory::notecard::Notecard::default().encode(body) {
            Ok(data) => data,
            Err(err) => {
                let _ = reply_tx.send(Err(McpError::InvalidParams(err)));
                return;
            }
        };
        let note_name: String = name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("New Note")
            .chars()
            .take(63)
            .collect();

        if let Some(lid) = object_local_id {
            let Some(handle) = self.world.main_region else {
                let _ = reply_tx.send(Err(McpError::NotInWorld));
                return;
            };
            let (idx, _) = match self.resolve_prim_by_local_id(lid) {
                Ok(v) => v,
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return;
                }
            };
            if let Err(e) = self.check_object_modify_permission(idx) {
                let _ = reply_tx.send(Err(e));
                return;
            }
            let obj_uuid = self.world.objects.get(idx).unwrap().full_id;
            if let Some(item_uuid) = item_id {
                let Some(meta) = self.task_notecard_item(obj_uuid, item_uuid) else {
                    let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                        "Task notecard {item_uuid} not found on object {lid}"
                    ))));
                    return;
                };
                let req_mask = crate::world::inventory::actions::COPY | crate::world::inventory::actions::MODIFY;
                if (crate::world::inventory::actions::agent_mask(&meta, self.world.agent_id) & req_mask) != req_mask {
                    let _ = reply_tx.send(Err(McpError::PermissionDenied(
                        "Task notecard requires both Copy and Modify permissions to edit".into(),
                    )));
                    return;
                }
                let request = Uuid::new_v4();
                let bytes = encoded.len();
                self.mcp_bridge.pending_notecard_saves.insert(
                    request,
                    PendingNotecardSave {
                        object_local_id: Some(lid),
                        item_id: item_uuid,
                        name: None,
                        bytes,
                        started_at: Instant::now(),
                        reply_tx,
                    },
                );
                self.send(NetCommand::SaveTaskNotecard {
                    request,
                    handle,
                    object: obj_uuid,
                    item: item_uuid,
                    data: encoded,
                });
                return;
            }

            let parent = match self.resolve_notecard_parent_folder(folder_id) {
                Ok(p) => p,
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return;
                }
            };
            self.build.request_contents(&self.world, idx, false);
            self.flush_build();
            let known_notecard_ids: HashSet<Uuid> = self
                .build
                .contents
                .objects
                .get(&obj_uuid)
                .map(|inv| {
                    inv.items
                        .iter()
                        .filter(|it| it.asset_type == 7 || it.inv_type == 7)
                        .map(|it| it.item_id)
                        .collect()
                })
                .unwrap_or_default();
            let request = Uuid::new_v4();
            let bytes = encoded.len();
            self.mcp_bridge.pending_notecard_creates.insert(
                request,
                PendingNotecardCreate {
                    note_name: note_name.clone(),
                    bytes,
                    started_at: Instant::now(),
                    target_object: Some(PendingNotecardTaskTarget {
                        local_id: lid,
                        object_uuid: obj_uuid,
                        known_notecard_ids,
                    }),
                    reply_tx,
                },
            );
            self.send(NetCommand::CreateNotecardItem {
                request,
                parent,
                name: note_name,
                data: encoded,
                permissions: None,
            });
            return;
        }

        if let Some(item_uuid) = item_id {
            if !crate::world::inventory::preview::can_edit(&self.world.inventory, item_uuid, self.world.god_level) {
                let _ = reply_tx.send(Err(McpError::PermissionDenied(
                    "Notecard is not modifiable or is in the Library".into(),
                )));
                return;
            }
            let request = Uuid::new_v4();
            let bytes = encoded.len();
            self.mcp_bridge.pending_notecard_saves.insert(
                request,
                PendingNotecardSave {
                    object_local_id: None,
                    item_id: item_uuid,
                    name,
                    bytes,
                    started_at: Instant::now(),
                    reply_tx,
                },
            );
            self.send(NetCommand::SaveInventoryContent {
                request,
                item: item_uuid,
                asset_type: 7, // LLAssetType::AT_NOTECARD
                lua: false,
                data: encoded,
            });
            return;
        }

        if !self.in_world() && !self.demo {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        }
        let parent = match self.resolve_notecard_parent_folder(folder_id) {
            Ok(p) => p,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        let request = Uuid::new_v4();
        let bytes = encoded.len();
        self.mcp_bridge.pending_notecard_creates.insert(
            request,
            PendingNotecardCreate {
                note_name: note_name.clone(),
                bytes,
                started_at: Instant::now(),
                target_object: None,
                reply_tx,
            },
        );
        self.send(NetCommand::CreateNotecardItem {
            request,
            parent,
            name: note_name,
            data: encoded,
            permissions: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_prim_set_particles(
        &mut self,
        local_id: u32,
        clear: bool,
        pattern: Option<&str>,
        texture_id: Option<Uuid>,
        start_color: Option<[f32; 4]>,
        end_color: Option<[f32; 4]>,
        start_scale: Option<[f32; 2]>,
        end_scale: Option<[f32; 2]>,
        particle_max_age: Option<f32>,
        burst_rate: Option<f32>,
        burst_part_count: Option<u32>,
        burst_radius: Option<f32>,
        burst_speed_min: Option<f32>,
        burst_speed_max: Option<f32>,
        accel: Option<[f32; 3]>,
        omega: Option<[f32; 3]>,
        follow_src: Option<bool>,
        follow_velocity: Option<bool>,
        interp_color: Option<bool>,
        interp_scale: Option<bool>,
        emissive: Option<bool>,
        ribbon: Option<bool>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let (idx, _) = match self.resolve_prim_by_local_id(local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        if let Err(e) = self.check_object_modify_permission(idx) {
            let _ = reply_tx.send(Err(e));
            return;
        }
        let obj_uuid = self.world.objects.get(idx).unwrap().full_id;

        if clear {
            if let Some(obj) = self.world.objects.get_mut(idx) {
                obj.particles = None;
            }
            let clear_lsl = "default {\n    state_entry() {\n        llParticleSystem([]);\n    }\n}\n".to_string();
            self.handle_mcp_lsl_write(
                local_id,
                None,
                None,
                "New Particle Script".to_string(),
                clear_lsl,
                true,
                None,
                true,
                None,
                None,
                reply_tx,
            );
            return;
        }

        let mut params = crate::build::particle_editor::Params::default();
        if let Some(pat) = pattern {
            params.pattern = match pat.trim().to_ascii_lowercase().as_str() {
                "drop" => crate::build::particle_editor::Pattern::Drop,
                "angle" => crate::build::particle_editor::Pattern::Angle,
                "angle_cone" | "cone" => crate::build::particle_editor::Pattern::AngleCone,
                _ => crate::build::particle_editor::Pattern::Explode,
            };
        }
        if let Some(tex) = texture_id {
            params.texture = tex;
        }
        if let Some([r, g, b, a]) = start_color {
            params.start_color = [r, g, b];
            params.start_alpha = a;
        }
        if let Some([r, g, b, a]) = end_color {
            params.end_color = [r, g, b];
            params.end_alpha = a;
            params.set(aurora_prim::particles::LL_PART_INTERP_COLOR_MASK, true);
        }
        if let Some([sx, sy]) = start_scale {
            params.start_scale = glam::Vec2::new(sx, sy);
        }
        if let Some([ex, ey]) = end_scale {
            params.end_scale = glam::Vec2::new(ex, ey);
            params.set(aurora_prim::particles::LL_PART_INTERP_SCALE_MASK, true);
        }
        if let Some(age) = particle_max_age {
            params.part_max_age = age;
        }
        if let Some(rate) = burst_rate {
            params.burst_rate = rate;
        }
        if let Some(cnt) = burst_part_count {
            params.burst_count = cnt;
        }
        if let Some(rad) = burst_radius {
            params.burst_radius = rad;
        }
        if let Some(smin) = burst_speed_min {
            params.speed_min = smin;
        }
        if let Some(smax) = burst_speed_max {
            params.speed_max = smax;
        }
        if let Some(a) = accel {
            params.acceleration = Vec3::from_array(a);
        }
        if let Some(w) = omega {
            params.omega = Vec3::from_array(w);
        }
        if let Some(v) = follow_src {
            params.set(aurora_prim::particles::LL_PART_FOLLOW_SRC_MASK, v);
        }
        if let Some(v) = follow_velocity {
            params.set(aurora_prim::particles::LL_PART_FOLLOW_VELOCITY_MASK, v);
        }
        if let Some(v) = interp_color {
            params.set(aurora_prim::particles::LL_PART_INTERP_COLOR_MASK, v);
        }
        if let Some(v) = interp_scale {
            params.set(aurora_prim::particles::LL_PART_INTERP_SCALE_MASK, v);
        }
        if let Some(v) = emissive {
            params.set(aurora_prim::particles::LL_PART_EMISSIVE_MASK, v);
        }
        if let Some(v) = ribbon {
            params.set(aurora_prim::particles::LL_PART_RIBBON_MASK, v);
        }

        let include_texture =
            params.texture.is_nil() || crate::world::inventory::asset_ids::AssetIds::of(&self.world).shown(&params.texture);
        let script_source = params.script(obj_uuid, include_texture);
        self.handle_mcp_lsl_write(
            local_id,
            None,
            None,
            "New Particle Script".to_string(),
            script_source,
            true,
            None,
            true,
            None,
            None,
            reply_tx,
        );
    }

    fn handle_mcp_viewer_login(
        &mut self,
        username: Option<&str>,
        password: Option<&str>,
        location: Option<&str>,
        mfa_token: Option<&str>,
    ) -> Result<ViewerResponse, McpError> {
        if !matches!(self.screen, Screen::Login) {
            return Ok(ViewerResponse::Json(json!({
                "ok": true,
                "status": "already_logged_in",
                "screen": format!("{:?}", self.screen),
                "agent_id": self.world.agent_id.to_string(),
            })));
        }

        let allow_creds = std::env::var("AURORA_MCP_ALLOW_CREDENTIALS").as_deref() == Ok("1");
        if (password.is_some() || mfa_token.is_some()) && !allow_creds {
            return Err(McpError::PermissionDenied(
                "Passing raw passwords or MFA tokens over MCP is disabled (set AURORA_MCP_ALLOW_CREDENTIALS=1 only for local test harnesses)".into(),
            ));
        }

        if let Some(user) = username {
            self.settings.username = user.to_string();
        }
        if let Some(pwd) = password {
            self.login_form.password = pwd.to_string();
        }
        if let Some(mfa) = mfa_token {
            self.login_form.mfa_token = mfa.trim().to_string();
            self.login_form.remember_mfa = true;
        }
        if let Some(loc) = location {
            match loc.trim().to_ascii_lowercase().as_str() {
                "home" => self.settings.start_location = "home".to_string(),
                "last" => self.settings.start_location = "last".to_string(),
                region => {
                    self.settings.start_location = "region".to_string();
                    self.settings.start_region = region.to_string();
                }
            }
        }

        self.sync_remembered_password();
        let key = (self.settings.login_uri(), self.settings.username.trim().to_lowercase());
        self.login_form.editing = false;
        self.login_form.show_mfa = false;
        self.login_form.error = None;
        if self.login_form.password.is_empty() && self.login_form.stored.is_none() {
            self.login_form.auto_login = Some(key);
            self.login_form.auto_login_refused = false;
            self.sync_remembered_password();
            self.command_line_login();
        } else {
            self.start_login();
        }
        log::info!(
            "MCP viewer_login: initiating login for user '{}' on '{}' (stored pwd: {}, stored mfa: {}, awaiting store: {})",
            self.settings.username,
            self.settings.login_uri(),
            self.login_form.stored.is_some() || !self.login_form.password.is_empty(),
            self.login_form.mfa_authorization.is_some(),
            self.login_form.auto_login.is_some()
        );

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "status": "login_initiated",
            "username": self.settings.username,
            "grid": self.settings.login_uri(),
        })))
    }

    // ---- Phase 7: Physics Flags, Metadata, Animations & Economy ----

    fn handle_mcp_set_animated_mesh(&mut self, local_id: u32, enabled: bool) -> Result<ViewerResponse, McpError> {
        let (idx, _) = self.resolve_prim_by_local_id(local_id)?;
        self.check_object_modify_permission(idx)?;
        let (region_handle, new_flags) = toggle_animated_mesh_in_world(&mut self.world, local_id, enabled)?;
        self.send(NetCommand::Build(BuildCmd::SetExtraParam {
            handle: region_handle,
            local_id,
            param_type: aurora_prim::extra::PARAMS_EXTENDED_MESH,
            in_use: true,
            data: aurora_prim::extra::pack_extended_mesh(new_flags),
        }));
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "local_id": local_id,
            "animated_mesh": enabled,
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mcp_prim_set_physics_properties(
        &mut self,
        local_id: u32,
        physics: Option<bool>,
        temporary: Option<bool>,
        phantom: Option<bool>,
        shape_type: Option<&str>,
        density: Option<f32>,
        friction: Option<f32>,
        restitution: Option<f32>,
        gravity_multiplier: Option<f32>,
        animated_mesh: Option<bool>,
        reply_tx: oneshot::Sender<Result<ViewerResponse, McpError>>,
    ) {
        let Some(handle) = self.world.main_region else {
            let _ = reply_tx.send(Err(McpError::NotInWorld));
            return;
        };
        let (idx, _) = match self.resolve_prim_by_local_id(local_id) {
            Ok(v) => v,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
        if let Err(e) = self.check_object_modify_permission(idx) {
            let _ = reply_tx.send(Err(e));
            return;
        }
        let Some(object_uuid) = self.world.objects.get(idx).map(|o| o.full_id) else {
            let _ = reply_tx.send(Err(McpError::InvalidParams(format!("prim with local_id {local_id} not found"))));
            return;
        };
        let shape_type_u8 = match shape_type {
            Some(st) => match st.trim().to_ascii_lowercase().as_str() {
                "prim" => Some(0),
                "none" => Some(1),
                "convex_hull" | "convexhull" | "hull" => Some(2),
                other => {
                    let _ = reply_tx.send(Err(McpError::InvalidParams(format!(
                        "Unknown physics shape_type '{other}'. Use prim, none, or convex_hull."
                    ))));
                    return;
                }
            },
            None => None,
        };
        let has_physics_params =
            shape_type_u8.is_some() || density.is_some() || friction.is_some() || restitution.is_some() || gravity_multiplier.is_some();
        if has_physics_params {
            let all_five =
                shape_type_u8.is_some() && density.is_some() && friction.is_some() && restitution.is_some() && gravity_multiplier.is_some();
            let all_materials = density.is_some() && friction.is_some() && restitution.is_some() && gravity_multiplier.is_some();
            let cached = self.build.physics.get(&object_uuid).copied();
            let materials_ok = all_materials || self.build.physics_materials_known.contains(&object_uuid);
            if !all_five && !(cached.is_some() && materials_ok) {
                self.build.request_physics_data(handle, object_uuid);
                self.flush_build();
                self.mcp_bridge.pending_physics_edits.push_back(PendingPhysicsEdit {
                    handle,
                    local_id,
                    object_uuid,
                    physics,
                    temporary,
                    phantom,
                    shape_type: shape_type_u8,
                    density,
                    friction,
                    restitution,
                    gravity_multiplier,
                    animated_mesh,
                    started_at: Instant::now(),
                    reply_tx,
                });
                return;
            }
            let res = self.apply_mcp_physics_edit(
                handle,
                local_id,
                physics,
                temporary,
                phantom,
                shape_type_u8,
                density,
                friction,
                restitution,
                gravity_multiplier,
                animated_mesh,
                cached,
            );
            let _ = reply_tx.send(res);
            return;
        }
        let res = self.apply_mcp_physics_edit(
            handle,
            local_id,
            physics,
            temporary,
            phantom,
            None,
            None,
            None,
            None,
            None,
            animated_mesh,
            None,
        );
        let _ = reply_tx.send(res);
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_mcp_physics_edit(
        &mut self,
        handle: aurora_net::RegionHandle,
        local_id: u32,
        physics: Option<bool>,
        temporary: Option<bool>,
        phantom: Option<bool>,
        shape_type: Option<u8>,
        density: Option<f32>,
        friction: Option<f32>,
        restitution: Option<f32>,
        gravity_multiplier: Option<f32>,
        animated_mesh: Option<bool>,
        baseline: Option<aurora_net::build::PhysicsParams>,
    ) -> Result<ViewerResponse, McpError> {
        let (idx, _) = self.resolve_prim_by_local_id(local_id)?;
        self.check_object_modify_permission(idx)?;
        let obj = self
            .world
            .objects
            .get(idx)
            .ok_or_else(|| McpError::InvalidParams(format!("prim with local_id {local_id} not found")))?;
        let object_uuid = obj.full_id;

        let f = obj.update_flags;
        let phys_flag = physics.unwrap_or(f & crate::build::edits::FLAGS_USE_PHYSICS != 0);
        let temp_flag = temporary.unwrap_or(f & crate::build::edits::FLAGS_TEMPORARY_ON_REZ != 0);
        let phan_flag = phantom.unwrap_or(f & crate::build::edits::FLAGS_PHANTOM != 0);

        let has_physics_params =
            shape_type.is_some() || density.is_some() || friction.is_some() || restitution.is_some() || gravity_multiplier.is_some();
        let any_phys_or_flag = physics.is_some() || temporary.is_some() || phantom.is_some() || has_physics_params;

        if let Some(enabled) = animated_mesh {
            let _ = self.handle_mcp_set_animated_mesh(local_id, enabled)?;
            if !any_phys_or_flag {
                return Ok(ViewerResponse::Json(json!({
                    "ok": true,
                    "local_id": local_id,
                    "animated_mesh": enabled,
                })));
            }
        }

        // Update local object representation
        if let Some(obj_mut) = self.world.objects.get_mut(idx) {
            let mut updated_flags = obj_mut.update_flags;
            if phys_flag {
                updated_flags |= crate::build::edits::FLAGS_USE_PHYSICS;
            } else {
                updated_flags &= !crate::build::edits::FLAGS_USE_PHYSICS;
            }
            if temp_flag {
                updated_flags |= crate::build::edits::FLAGS_TEMPORARY_ON_REZ;
            } else {
                updated_flags &= !crate::build::edits::FLAGS_TEMPORARY_ON_REZ;
            }
            if phan_flag {
                updated_flags |= crate::build::edits::FLAGS_PHANTOM;
            } else {
                updated_flags &= !crate::build::edits::FLAGS_PHANTOM;
            }
            obj_mut.update_flags = updated_flags;
        }

        let final_shape_opt = if has_physics_params {
            let base = baseline.unwrap_or_default();
            let params = aurora_net::build::PhysicsParams {
                shape_type: shape_type.unwrap_or(base.shape_type),
                density: density.unwrap_or(base.density),
                friction: friction.unwrap_or(base.friction),
                restitution: restitution.unwrap_or(base.restitution),
                gravity_multiplier: gravity_multiplier.unwrap_or(base.gravity_multiplier),
            };
            self.build.physics.insert(object_uuid, params);
            if density.is_some() && friction.is_some() && restitution.is_some() && gravity_multiplier.is_some() {
                self.build.physics_materials_known.insert(object_uuid);
            }
            self.send(NetCommand::Build(BuildCmd::SetPhysicsParams {
                handle,
                local_id,
                physics: phys_flag,
                temporary: temp_flag,
                phantom: phan_flag,
                params,
            }));
            Some(params.shape_type)
        } else {
            self.send(NetCommand::Build(BuildCmd::SetFlags {
                handle,
                local_id,
                physics: phys_flag,
                temporary: temp_flag,
                phantom: phan_flag,
            }));
            baseline
                .or_else(|| self.build.physics.get(&object_uuid).copied())
                .map(|b| b.shape_type)
        };

        let animated_flag = self.world.objects.get(idx).is_some_and(object_is_animated_mesh);
        let shape_label = match final_shape_opt {
            Some(0) => "prim",
            Some(1) => "none",
            Some(2) => "convex_hull",
            _ => "unknown",
        };

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "local_id": local_id,
            "physics": phys_flag,
            "temporary": temp_flag,
            "phantom": phan_flag,
            "shape_type": shape_label,
            "animated_mesh": animated_flag,
        })))
    }

    fn handle_mcp_prim_set_metadata(
        &mut self,
        local_id: u32,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let (idx, _uuid) = self.resolve_prim_by_local_id(local_id)?;
        self.check_object_modify_permission(idx)?;

        if let Some(new_name) = name {
            self.send(NetCommand::Build(BuildCmd::SetName {
                handle,
                local_ids: vec![local_id],
                name: new_name.to_string(),
            }));
        }

        if let Some(new_desc) = description {
            self.send(NetCommand::Build(BuildCmd::SetDescription {
                handle,
                local_ids: vec![local_id],
                description: new_desc.to_string(),
            }));
        }

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "local_id": local_id,
            "name": name,
            "description": description,
        })))
    }

    fn resolve_animation_uuid(&self, name_or_uuid: &str) -> Result<Uuid, McpError> {
        if let Ok(id) = Uuid::parse_str(name_or_uuid) {
            return Ok(id);
        }
        match name_or_uuid.trim().to_ascii_lowercase().as_str() {
            "stand" => Ok(crate::own_motion::ANIM_STAND),
            "walk" => Ok(crate::own_motion::ANIM_WALK),
            "run" => Ok(crate::own_motion::ANIM_RUN),
            "fly" => Ok(crate::own_motion::ANIM_FLY),
            "hover" => Ok(crate::own_motion::ANIM_HOVER),
            "hover_up" => Ok(crate::own_motion::ANIM_HOVER_UP),
            "hover_down" => Ok(crate::own_motion::ANIM_HOVER_DOWN),
            "crouch" | "crouchwalk" => Ok(crate::own_motion::ANIM_CROUCHWALK),
            "wave" => Ok(uuid::uuid!("25680455-83e9-74e3-3b48-18e3845ff8f2")),
            "bow" => Ok(uuid::uuid!("02061033-0c4a-688a-9238-d06900f3408a")),
            "clap" => Ok(uuid::uuid!("9b0c1c4e-8ac7-2996-6924-2c67b140637f")),
            "cheer" => Ok(uuid::uuid!("0092c431-fe6c-5900-520b-04424683058a")),
            "dance" | "dance1" => Ok(uuid::uuid!("b68a3d7c-deaa-21d1-6fc5-20e718092e78")),
            "dance2" => Ok(uuid::uuid!("9286e616-1802-0e46-6440-9c114d335a20")),
            "dance3" => Ok(uuid::uuid!("3004677b-0609-da32-f703-4923b4726a78")),
            "dance4" => Ok(uuid::uuid!("992b0a10-ff9d-fc40-4217-19416550974b")),
            "point" => Ok(uuid::uuid!("073dd57d-a2a6-932d-222e-1402a30de3e4")),
            "shrug" => Ok(uuid::uuid!("7db00ced-350f-4524-7439-f9c3fb477215")),
            "laugh" => Ok(uuid::uuid!("0370f5a1-79f4-aa44-965b-46fa8091e0a3")),
            "cry" => Ok(uuid::uuid!("9204271c-a002-d60f-4bfb-6ecde737e29f")),
            "kiss" => Ok(uuid::uuid!("1e8d9095-a24e-44d3-ab14-46accd63cb17")),
            "type" | "typing" => Ok(uuid::uuid!("c541c4db-7e65-ced4-00c7-ff204e8f7d63")),
            other => Err(McpError::InvalidParams(format!(
                "unknown animation name or invalid UUID: '{other}'"
            ))),
        }
    }

    fn handle_mcp_avatar_animation_play(&mut self, animation: &str, _loop_anim: bool) -> Result<ViewerResponse, McpError> {
        let anim_uuid = self.resolve_animation_uuid(animation)?;
        self.own_animation(anim_uuid, true);
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "animation": animation,
            "uuid": anim_uuid.to_string(),
            "status": "playing",
        })))
    }

    fn handle_mcp_avatar_animation_stop(&mut self, animation: &str) -> Result<ViewerResponse, McpError> {
        let anim_uuid = self.resolve_animation_uuid(animation)?;
        self.own_animation(anim_uuid, false);
        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "animation": animation,
            "uuid": anim_uuid.to_string(),
            "status": "stopped",
        })))
    }

    fn handle_mcp_avatar_animations_list(&self) -> Result<ViewerResponse, McpError> {
        let agent_id = self.world.agent_id;
        let anims = self.world.animations_of(&agent_id);
        let ids = crate::world::inventory::asset_ids::AssetIds::of(&self.world);
        let now = Instant::now();
        let list: Vec<Value> = anims
            .iter()
            .map(|a| {
                let elapsed = now.saturating_duration_since(a.sequence_start).as_secs_f32();
                json!({
                    "uuid": ids.id(a.id).to_string(),
                    "sequence": a.sequence,
                    "elapsed_seconds": elapsed,
                })
            })
            .collect();

        Ok(ViewerResponse::Json(json!({
            "agent_id": agent_id.to_string(),
            "count": list.len(),
            "animations": list,
        })))
    }

    fn handle_mcp_economy_get_balance(&self) -> Result<ViewerResponse, McpError> {
        Ok(ViewerResponse::Json(json!({
            "agent_id": self.world.agent_id.to_string(),
            "balance_l$": self.world.balance,
            "currency": "L$",
        })))
    }

    // ---- Phase 8: Land, Parcel & Estate Suite ----

    fn mcp_parcel_rights(&self, owner_id: Uuid, group_id: Uuid, flags: u32) -> (bool, bool, bool, bool, bool, bool) {
        let region_info = self
            .world
            .main_region
            .and_then(|h| self.world.regions.get(&h))
            .and_then(|r| r.info.as_ref());
        let is_estate_manager =
            region_info.is_some_and(|i| i.is_estate_manager || i.owner == self.world.agent_id) || self.world.god_level > 0;
        let is_region_owner = region_info.is_some_and(|i| i.owner == self.world.agent_id);
        let is_parcel_owner = owner_id == self.world.agent_id;
        let is_parcel_group_member = (group_id != Uuid::nil()) && (self.world.groups.active == group_id);

        let can_build = is_estate_manager
            || is_parcel_owner
            || (flags & aurora_net::parcel_flags::CREATE_OBJECTS != 0)
            || (is_parcel_group_member && (flags & aurora_net::parcel_flags::CREATE_GROUP_OBJECTS != 0));

        let can_run_scripts = is_estate_manager
            || is_parcel_owner
            || (flags & aurora_net::parcel_flags::ALLOW_OTHER_SCRIPTS != 0)
            || (is_parcel_group_member && (flags & aurora_net::parcel_flags::ALLOW_GROUP_SCRIPTS != 0));

        (
            is_estate_manager,
            is_region_owner,
            is_parcel_owner,
            is_parcel_group_member,
            can_build,
            can_run_scripts,
        )
    }

    fn mcp_capabilities_parcel_summary(&self) -> Value {
        let Some(p) = self
            .world
            .parcel
            .as_ref()
            .or_else(|| self.world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()))
        else {
            return Value::Null;
        };
        let (is_estate_manager, _, is_parcel_owner, _, can_build, can_run_scripts) =
            self.mcp_parcel_rights(p.owner_id, p.group_id, p.flags);
        json!({
            "local_id": p.local_id,
            "name": p.name,
            "can_build": can_build,
            "can_run_scripts": can_run_scripts,
            "can_manage_parcel": is_estate_manager || is_parcel_owner,
            "can_manage_estate": is_estate_manager,
            "parcel_prim_capacity": p.max_prims,
            "parcel_prims_used": p.total_prims,
        })
    }

    fn handle_mcp_parcel_info(&self) -> Result<ViewerResponse, McpError> {
        let parcel_opt = self
            .world
            .parcel
            .as_ref()
            .or_else(|| self.world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()));
        let Some(p) = parcel_opt else {
            return Err(McpError::NotInWorld);
        };

        let (is_estate_manager, is_region_owner, is_parcel_owner, is_parcel_group_member, can_build, can_run_scripts) =
            self.mcp_parcel_rights(p.owner_id, p.group_id, p.flags);

        let ground_height_at_avatar = self.world.ground_height(self.world.agent.position);

        Ok(ViewerResponse::Json(json!({
            "local_id": p.local_id,
            "name": p.name,
            "description": p.desc,
            "owner_id": p.owner_id.to_string(),
            "group_id": p.group_id.to_string(),
            "is_group_owned": p.is_group_owned,
            "is_parcel_owner": is_parcel_owner,
            "is_parcel_group_member": is_parcel_group_member,
            "is_estate_manager": is_estate_manager,
            "is_region_owner": is_region_owner,
            "can_manage_estate": is_estate_manager,
            "can_manage_parcel": is_estate_manager || is_parcel_owner,
            "area_m2": p.area,
            "max_prims": p.max_prims,
            "total_prims": p.total_prims,
            "parcel_prim_capacity": p.max_prims,
            "parcel_prims_used": p.total_prims,
            "can_build": can_build,
            "can_run_scripts": can_run_scripts,
            "ground_height_at_avatar": ground_height_at_avatar,
            "owner_prims": p.owner_prims,
            "group_prims": p.group_prims,
            "other_prims": p.other_prims,
            "claim_price": p.claim_price,
            "sale_price": p.sale_price,
            "flags": p.flags,
            "flag_names": decode_parcel_flags(p.flags),
            "music_url": p.music_url,
            "media_url": p.media_url,
            "landing_type": p.landing_type,
            "landing_type_name": landing_type_name(p.landing_type),
            "see_avatars": p.see_avatars,
            "user_location": [p.user_location.x, p.user_location.y, p.user_location.z],
            "aabb_min": [p.aabb_min.x, p.aabb_min.y, p.aabb_min.z],
            "aabb_max": [p.aabb_max.x, p.aabb_max.y, p.aabb_max.z],
        })))
    }

    fn handle_mcp_parcel_set_music(&mut self, music_url: &str) -> Result<ViewerResponse, McpError> {
        let music_url = validate_mcp_url(music_url, &["http://", "https://", "icy://"], "music_url")?;
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let parcel_opt = self
            .world
            .parcel
            .as_ref()
            .or_else(|| self.world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()));
        let Some(p) = parcel_opt else {
            return Err(McpError::NotInWorld);
        };

        let mut update = ParcelUpdate::from_parcel(p);
        update.music_url = music_url.clone();

        self.mcp_send(NetCommand::Land(LandCommand::Update {
            handle,
            update: Box::new(update),
        }))?;

        if let Some(parcel) = self.world.parcel.as_mut() {
            Arc::make_mut(parcel).music_url = music_url.clone();
        }
        self.parcel_music.enter(true);

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "music_url": music_url,
            "status": "updated_and_playing",
        })))
    }

    fn handle_mcp_parcel_set_properties(
        &mut self,
        name: Option<&str>,
        description: Option<&str>,
        flags: Option<u32>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let parcel_opt = self
            .world
            .parcel
            .as_ref()
            .or_else(|| self.world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()));
        let Some(p) = parcel_opt else {
            return Err(McpError::NotInWorld);
        };

        let mut update = ParcelUpdate::from_parcel(p);
        if let Some(new_name) = name {
            update.name = new_name.to_string();
        }
        if let Some(new_desc) = description {
            update.desc = new_desc.to_string();
        }
        if let Some(new_flags) = flags {
            update.flags = new_flags;
        }

        self.mcp_send(NetCommand::Land(LandCommand::Update {
            handle,
            update: Box::new(update),
        }))?;

        if let Some(parcel) = self.world.parcel.as_mut() {
            let m = Arc::make_mut(parcel);
            if let Some(new_name) = name {
                m.name = new_name.to_string();
            }
            if let Some(new_desc) = description {
                m.desc = new_desc.to_string();
            }
            if let Some(new_flags) = flags {
                m.flags = new_flags;
            }
        }

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "name": name,
            "description": description,
            "flags": flags,
        })))
    }

    fn handle_mcp_parcel_access_list_modify(
        &mut self,
        action: &str,
        list: &str,
        avatar_uuid_str: &str,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let target = Uuid::parse_str(avatar_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid avatar UUID: {e}")))?;
        let is_add = if action.eq_ignore_ascii_case("add") {
            true
        } else if action.eq_ignore_ascii_case("remove") {
            false
        } else {
            return Err(McpError::InvalidParams(format!(
                "invalid action '{action}'; expected 'add' or 'remove'"
            )));
        };
        let is_ban = if list.eq_ignore_ascii_case("ban") || list.eq_ignore_ascii_case("blacklist") {
            true
        } else if list.eq_ignore_ascii_case("allow") || list.eq_ignore_ascii_case("access") {
            false
        } else {
            return Err(McpError::InvalidParams(format!("invalid list '{list}'; expected 'allow' or 'ban'")));
        };

        let Some(local_id) = self.world.parcel.as_ref().map(|p| p.local_id) else {
            return Err(McpError::Internal(
                "current parcel information is not loaded yet; retry shortly".into(),
            ));
        };
        let flags = if is_ban { AL_BAN } else { AL_ACCESS };

        let selected_matches = self
            .world
            .land
            .sel
            .as_ref()
            .is_some_and(|s| s.handle == handle && s.local_id() == Some(local_id));
        if !selected_matches {
            let region_size = self
                .world
                .main()
                .map_or((256.0, 256.0), |r| (r.heightmap.size_x as f32, r.heightmap.size_y as f32));
            self.world.land.select_at(handle, self.world.agent.position, region_size);
            for cmd in self.world.land.take_commands() {
                self.mcp_send(cmd)?;
            }
            return Err(McpError::Internal(
                "parcel access/ban list is not loaded yet; requested parcel selection and access lists — retry shortly".into(),
            ));
        }
        let list_loaded = self
            .world
            .land
            .sel
            .as_ref()
            .is_some_and(|s| if is_ban { s.bans_loaded } else { s.access_loaded });
        if !list_loaded {
            self.mcp_send(NetCommand::Land(LandCommand::AccessListRequest { handle, local_id, flags }))?;
            return Err(McpError::Internal("parcel access/ban list is loading; retry shortly".into()));
        }

        // Preserve all existing entries on the parcel list while applying only
        // the requested add or remove mutation.
        let entries = {
            let sel = self.world.land.sel.as_mut().expect("checked parcel selection above");
            let current = if is_ban { &mut sel.bans } else { &mut sel.access };
            if is_add {
                if !current.iter().any(|e| e.id == target) {
                    current.push(AccessEntry {
                        id: target,
                        time: 0,
                        flags: 0,
                    });
                }
            } else {
                current.retain(|e| e.id != target);
            }
            current.clone()
        };

        self.mcp_send(NetCommand::Land(LandCommand::AccessListUpdate {
            handle,
            local_id,
            flags,
            entries: entries.clone(),
        }))?;

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "action": if is_add { "add" } else { "remove" },
            "list": if is_ban { "ban" } else { "allow" },
            "avatar_uuid": target.to_string(),
            "entry_count": entries.len(),
        })))
    }

    fn handle_mcp_parcel_eject(&mut self, target_uuid_str: &str, ban: Option<bool>) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let target = Uuid::parse_str(target_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid resident UUID: {e}")))?;

        let ban_flag = ban.unwrap_or(false);
        self.mcp_send(NetCommand::Land(LandCommand::EjectUser {
            handle,
            target,
            ban: ban_flag,
        }))?;

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "target_uuid": target.to_string(),
            "banned": ban_flag,
            "status": "eject_command_dispatched",
        })))
    }

    fn check_and_record_economy_spend(&mut self, amount: i32) -> Result<i32, McpError> {
        if amount <= 0 {
            return Err(McpError::InvalidParams("amount must be greater than 0".into()));
        }
        let policy = self.mcp_bridge.effective_policy();
        let max_per_tx = policy.max_pay_lindens;
        if max_per_tx <= 0 {
            return Err(McpError::PermissionDenied(
                "MCP L$ payments are disabled (AURORA_MCP_MAX_PAY_LINDENS <= 0)".into(),
            ));
        }
        if amount > max_per_tx {
            return Err(McpError::PermissionDenied(format!(
                "payment of L${amount} exceeds per-transaction MCP cap of L${max_per_tx} (AURORA_MCP_MAX_PAY_LINDENS)"
            )));
        }
        let session_cap = policy.session_pay_limit;
        let next_total = self.mcp_bridge.session_lindens_spent.saturating_add(amount);
        if next_total > session_cap {
            return Err(McpError::PermissionDenied(format!(
                "payment of L${amount} would exceed session MCP cap of L${session_cap} (already spent L${})",
                self.mcp_bridge.session_lindens_spent
            )));
        }
        let balance = self.world.balance.unwrap_or(0);
        if balance < amount {
            return Err(McpError::InvalidParams(format!(
                "insufficient funds: balance is L${balance}, required L${amount}"
            )));
        }
        self.mcp_bridge.session_lindens_spent = next_total;
        Ok(balance)
    }

    fn handle_mcp_economy_pay_avatar(
        &mut self,
        target_uuid_str: &str,
        amount: i32,
        message: Option<String>,
    ) -> Result<ViewerResponse, McpError> {
        let target = Uuid::parse_str(target_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid avatar UUID: {e}")))?;
        let balance = self.check_and_record_economy_spend(amount)?;

        let msg = message.unwrap_or_default();
        if let Err(e) = self.mcp_send(NetCommand::PayResident {
            to: target,
            group: false,
            amount,
            message: msg.clone(),
        }) {
            // not paid (@pay): not counted against the session cap
            self.mcp_bridge.session_lindens_spent -= amount;
            return Err(e);
        }

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "target_uuid": target.to_string(),
            "amount": amount,
            "message": msg,
            "balance_before": balance,
            "session_spent": self.mcp_bridge.session_lindens_spent,
            "status": "payment_dispatched",
        })))
    }

    fn handle_mcp_economy_pay_object(
        &mut self,
        target_local_id: u32,
        amount: i32,
        description: Option<String>,
    ) -> Result<ViewerResponse, McpError> {
        let Some(handle) = self.world.main_region else {
            return Err(McpError::NotInWorld);
        };
        let (_idx, target_uuid) = self.resolve_prim_by_local_id(target_local_id)?;
        let balance = self.check_and_record_economy_spend(amount)?;

        let desc = description.unwrap_or_else(|| format!("Object {target_local_id}"));
        if let Err(e) = self.mcp_send(NetCommand::PayObject {
            handle,
            object: target_uuid,
            amount,
            description: desc.clone(),
        }) {
            // not paid (@buy): not counted against the session cap
            self.mcp_bridge.session_lindens_spent -= amount;
            return Err(e);
        }

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "target_local_id": target_local_id,
            "target_uuid": target_uuid.to_string(),
            "amount": amount,
            "description": desc,
            "balance_before": balance,
            "session_spent": self.mcp_bridge.session_lindens_spent,
            "status": "payment_dispatched",
        })))
    }

    fn handle_mcp_groups_list(&self) -> Result<ViewerResponse, McpError> {
        let active_id = self.world.groups.active;
        let active_title = self.world.groups.active_title.clone();
        let groups: Vec<Value> = self
            .world
            .groups
            .groups
            .iter()
            .map(|g| {
                json!({
                    "group_id": g.id.to_string(),
                    "name": g.name.clone(),
                    "insignia": g.insignia.to_string(),
                    "powers": g.powers,
                    "accept_notices": g.accept_notices,
                    "list_in_profile": g.list_in_profile,
                    "contribution": g.contribution,
                    "is_active": g.id == active_id,
                })
            })
            .collect();

        Ok(ViewerResponse::Json(json!({
            "active_group_id": active_id.to_string(),
            "active_group_title": active_title,
            "count": groups.len(),
            "groups": groups,
        })))
    }

    fn handle_mcp_groups_activate(&mut self, group_uuid_str: &str) -> Result<ViewerResponse, McpError> {
        let group_id = Uuid::parse_str(group_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid group UUID: {e}")))?;

        if group_id != Uuid::nil() && !self.world.groups.groups.iter().any(|g| g.id == group_id) {
            return Err(McpError::InvalidParams(format!("avatar is not a member of group '{group_id}'")));
        }

        self.mcp_send(NetCommand::ActivateGroup(group_id))?;
        self.world.groups.active = group_id;

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "active_group_id": group_id.to_string(),
            "status": "group_activated",
        })))
    }

    fn handle_mcp_friends_list(&self, online_only: Option<bool>) -> Result<ViewerResponse, McpError> {
        use crate::world::social::rights;

        let filter_online = online_only.unwrap_or(false);
        let mut friends_vec = Vec::new();

        for friend in &self.world.social.friends {
            if filter_online && !friend.online {
                continue;
            }
            let name = self
                .world
                .social
                .names
                .get(&friend.id)
                .cloned()
                .or_else(|| self.world.social.avatar_names.complete(&friend.id))
                .unwrap_or_else(|| friend.id.to_string());

            friends_vec.push(json!({
                "avatar_uuid": friend.id.to_string(),
                "name": name,
                "online": friend.online,
                "rights_given": friend.rights_given,
                "given_see_online": (friend.rights_given & rights::ONLINE_STATUS) != 0,
                "given_see_on_map": (friend.rights_given & rights::MAP_LOCATION) != 0,
                "given_modify_objects": (friend.rights_given & rights::MODIFY_OBJECTS) != 0,
                "rights_has": friend.rights_has,
                "can_see_online": (friend.rights_has & rights::ONLINE_STATUS) != 0,
                "can_see_on_map": (friend.rights_has & rights::MAP_LOCATION) != 0,
                "can_modify_objects": (friend.rights_has & rights::MODIFY_OBJECTS) != 0,
            }));
        }

        Ok(ViewerResponse::Json(json!({
            "count": friends_vec.len(),
            "online_only": filter_online,
            "friends": friends_vec,
        })))
    }

    // ---- Phase 10: Environment / EEP Suite ----

    fn handle_mcp_environment_get(&mut self) -> Result<ViewerResponse, McpError> {
        let (sky, water) = self.world.environment_frames(&mut self.panels.time_of_day);
        let state = environment_state_json(
            self.panels.time_of_day,
            self.world.eep.has_local(),
            self.world.eep.rlva_locked,
            &sky,
            &water,
        );
        Ok(ViewerResponse::Json(state))
    }

    fn handle_mcp_environment_set_time(
        &mut self,
        preset_str: Option<&str>,
        time_of_day_val: Option<f32>,
    ) -> Result<ViewerResponse, McpError> {
        if self.world.eep.rlva_locked {
            return Err(McpError::InvalidParams("Environment is locked by RLVa @setenv".into()));
        }

        let target_preset: u8 = if let Some(p) = preset_str {
            match p.trim().to_ascii_lowercase().as_str() {
                "shared" | "default" | "region" | "clear" | "reset" | "0" => 0,
                "sunrise" | "dawn" | "1" => 1,
                "midday" | "noon" | "2" => 2,
                "sunset" | "dusk" | "3" => 3,
                "midnight" | "night" | "4" => 4,
                "midday_legacy" | "legacy_midday" | "5" => 5,
                other => {
                    return Err(McpError::InvalidParams(format!(
                        "unknown time_of_day preset '{other}'. Valid: shared, sunrise, midday, sunset, midnight, midday_legacy"
                    )));
                }
            }
        } else if let Some(t) = time_of_day_val {
            if t <= 0.0 {
                0
            } else if t <= 5.0 && t.fract() == 0.0 {
                t as u8
            } else if t <= 24.0 {
                if (5.0..=8.5).contains(&t) {
                    1
                } else if (8.5..=15.5).contains(&t) {
                    2
                } else if (15.5..=20.5).contains(&t) {
                    3
                } else {
                    4
                }
            } else {
                return Err(McpError::InvalidParams(format!(
                    "invalid time_of_day value: {t}. Expected preset index (0-5) or 24-hour time (0.0-24.0)"
                )));
            }
        } else {
            return Err(McpError::InvalidParams(
                "either 'preset' string or 'time_of_day' numeric value must be provided".into(),
            ));
        };

        let previous_time_of_day = self.panels.time_of_day;
        self.mcp_bridge
            .pre_lease_local_env
            .get_or_insert_with(|| self.world.eep.snapshot_local());

        if target_preset == 0 {
            self.world.eep.clear_local();
        } else {
            self.world.eep.set_time_of_day(target_preset);
        }
        self.panels.time_of_day = target_preset;
        self.settings.time_of_day = target_preset;

        let (sky, water) = self.world.environment_frames(&mut self.panels.time_of_day);
        let state = environment_state_json(
            self.panels.time_of_day,
            self.world.eep.has_local(),
            self.world.eep.rlva_locked,
            &sky,
            &water,
        );

        Ok(ViewerResponse::EnvironmentMutated {
            previous_time_of_day,
            state,
        })
    }

    fn handle_mcp_environment_apply_preset(
        &mut self,
        preset_str: Option<&str>,
        sky_uuid_str: Option<&str>,
        water_uuid_str: Option<&str>,
    ) -> Result<ViewerResponse, McpError> {
        use crate::world::env_select::SettingsKind;

        if self.world.eep.rlva_locked {
            return Err(McpError::InvalidParams("Environment is locked by RLVa @setenv".into()));
        }

        // Validate all parameters before capturing a pre-lease snapshot or mutating environment state.
        let parsed_preset: Option<u8> = match preset_str {
            None => None,
            Some(preset) => Some(match preset.trim().to_ascii_lowercase().as_str() {
                "shared" | "default" | "clear" | "reset" | "0" => 0,
                "sunrise" | "dawn" | "1" => 1,
                "midday" | "noon" | "2" => 2,
                "sunset" | "dusk" | "3" => 3,
                "midnight" | "night" | "4" => 4,
                "midday_legacy" | "legacy_midday" | "5" => 5,
                other => {
                    return Err(McpError::InvalidParams(format!("unknown environment preset '{other}'")));
                }
            }),
        };
        let parsed_sky = match sky_uuid_str {
            None => None,
            Some(sky_uuid) => {
                Some(Uuid::parse_str(sky_uuid.trim()).map_err(|e| McpError::InvalidParams(format!("invalid sky UUID: {e}")))?)
            }
        };
        let parsed_water = match water_uuid_str {
            None => None,
            Some(water_uuid) => {
                Some(Uuid::parse_str(water_uuid.trim()).map_err(|e| McpError::InvalidParams(format!("invalid water UUID: {e}")))?)
            }
        };

        let previous_time_of_day = self.panels.time_of_day;
        self.mcp_bridge
            .pre_lease_local_env
            .get_or_insert_with(|| self.world.eep.snapshot_local());

        if let Some(tod) = parsed_preset {
            if tod == 0 {
                self.world.eep.clear_local();
            } else {
                self.world.eep.set_time_of_day(tod);
            }
            self.panels.time_of_day = tod;
            self.settings.time_of_day = tod;
        }
        if let Some(sky_id) = parsed_sky {
            self.world.eep.request_local(sky_id, SettingsKind::Sky);
        }
        if let Some(water_id) = parsed_water {
            self.world.eep.request_local(water_id, SettingsKind::Water);
        }

        let (sky, water) = self.world.environment_frames(&mut self.panels.time_of_day);
        let state = environment_state_json(
            self.panels.time_of_day,
            self.world.eep.has_local(),
            self.world.eep.rlva_locked,
            &sky,
            &water,
        );

        Ok(ViewerResponse::EnvironmentMutated {
            previous_time_of_day,
            state,
        })
    }

    // ---- Phase 11: Spatial Voice Suite ----

    fn handle_mcp_voice_status(&self) -> Result<ViewerResponse, McpError> {
        let light_str = match self.voice.light {
            crate::voice::VoiceLight::Off => "Off",
            crate::voice::VoiceLight::Connecting => "Connecting",
            crate::voice::VoiceLight::Connected => "Connected",
            crate::voice::VoiceLight::Down => "Down",
        };
        let ear_str = match self.settings.audio.voice_ear {
            crate::settings::VoiceEar::Avatar => "Avatar",
            crate::settings::VoiceEar::Camera => "Camera",
        };
        let is_transmitting = self.talking();
        let in_call = self.world.calls.active.is_some();
        let channel_type = if in_call { "Call" } else { "Spatial" };

        Ok(ViewerResponse::Json(json!({
            "voice_enabled": self.settings.audio.voice_enabled,
            "connected": self.voice.connected,
            "status": self.voice.status,
            "light": light_str,
            "channel_type": channel_type,
            "ear": ear_str,
            "own_speaking": self.voice.own_level > aurora_voice::SPEAKING_AUDIO_LEVEL,
            "own_level": self.voice.own_level,
            "mic_level": self.voice.mic_level,
            "mic_meter": self.voice.mic_meter,
            "is_transmitting": is_transmitting,
            "in_call": in_call,
        })))
    }

    fn handle_mcp_voice_participants_list(&self) -> Result<ViewerResponse, McpError> {
        let participants = self.voice.participants();
        let mut list = Vec::new();

        for p in participants {
            let name = self
                .world
                .social
                .names
                .get(&p.agent_id)
                .cloned()
                .or_else(|| self.world.social.avatar_names.complete(&p.agent_id))
                .unwrap_or_else(|| p.agent_id.to_string());

            let user_volume = self.world.calls.volume(&p.agent_id);
            let user_muted = self.voice.is_muted(&p.agent_id);

            list.push(json!({
                "avatar_uuid": p.agent_id.to_string(),
                "name": name,
                "speaking": p.speaking,
                "level": p.level,
                "moderator_muted": p.moderator_muted,
                "user_muted": user_muted,
                "user_volume": user_volume,
            }));
        }

        Ok(ViewerResponse::Json(json!({
            "count": list.len(),
            "connected": self.voice.connected,
            "participants": list,
        })))
    }

    pub(super) fn clear_mcp_camera_free_slot(&mut self) {
        self.mcp_bridge.camera_free_slot = None;
    }

    fn handle_mcp_voice_set_user_volume(&mut self, avatar_uuid_str: &str, volume: f32) -> Result<ViewerResponse, McpError> {
        let id = Uuid::parse_str(avatar_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid avatar UUID: {e}")))?;
        let clamped = volume.clamp(0.0, 1.0);

        self.world.calls.set_volume(id, clamped);
        self.volumes_save_at = Some(Instant::now() + std::time::Duration::from_millis(500));
        let p2p_peer = self.world.calls.active.as_ref().and_then(|c| match c.kind {
            crate::world::calls::CallKind::P2p { other } => Some(other),
            _ => None,
        });
        self.voice.apply_volumes(&self.world.calls.volumes, p2p_peer);

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "avatar_uuid": id.to_string(),
            "volume": clamped,
            "status": "volume_updated",
        })))
    }

    fn handle_mcp_voice_set_user_mute(&mut self, avatar_uuid_str: &str, mute: bool) -> Result<ViewerResponse, McpError> {
        let id = Uuid::parse_str(avatar_uuid_str.trim()).map_err(|e| McpError::InvalidParams(format!("invalid avatar UUID: {e}")))?;
        let blocked = self.world.voice_blocked(&id);

        self.voice.set_user_mute(id, mute, blocked);

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "avatar_uuid": id.to_string(),
            "muted": mute || blocked,
            "voice_blocked": blocked,
            "status": if mute || blocked { "user_muted" } else { "user_unmuted" },
        })))
    }

    fn handle_mcp_voice_transmit(&mut self, transmitting: bool, lease_id: Option<&str>) -> Result<ViewerResponse, McpError> {
        if transmitting {
            let Some(lid) = lease_id.filter(|s| !s.is_empty()) else {
                return Err(McpError::NoActiveLease);
            };
            if let Some(reason) = self.speak_denied() {
                return Err(McpError::PermissionDenied(format!("Voice transmission is denied: {reason}")));
            }
            self.mcp_bridge.voice_transmit_lease = Some(lid.to_owned());
        } else {
            self.mcp_bridge.voice_transmit_lease = None;
        }
        let active = self.talking();
        self.voice.set_transmit(active);

        Ok(ViewerResponse::Json(json!({
            "ok": true,
            "transmitting": active,
            "status": if active { "transmitting_started" } else { "transmitting_stopped" },
        })))
    }
}

fn environment_state_json(
    time_of_day: u8,
    has_local: bool,
    rlva_locked: bool,
    sky: &crate::world::eep::SkyFrame,
    water: &crate::world::eep::WaterFrame,
) -> Value {
    let preset_name = match time_of_day {
        0 => "shared",
        1 => "sunrise",
        2 => "midday",
        3 => "sunset",
        4 => "midnight",
        5 => "midday_legacy",
        _ => "custom",
    };
    json!({
        "time_of_day_preset": time_of_day,
        "preset_name": preset_name,
        "has_local_override": has_local,
        "rlva_locked": rlva_locked,
        "sky": {
            "sun_direction": [sky.sun_direction().x, sky.sun_direction().y, sky.sun_direction().z],
            "moon_direction": [sky.moon_direction().x, sky.moon_direction().y, sky.moon_direction().z],
            "sunlight": [sky.sunlight.x, sky.sunlight.y, sky.sunlight.z],
            "ambient": [sky.ambient.x, sky.ambient.y, sky.ambient.z],
            "blue_horizon": [sky.blue_horizon.x, sky.blue_horizon.y, sky.blue_horizon.z],
            "blue_density": [sky.blue_density.x, sky.blue_density.y, sky.blue_density.z],
            "haze_density": sky.haze_density,
            "haze_horizon": sky.haze_horizon,
            "cloud_color": [sky.cloud_color.x, sky.cloud_color.y, sky.cloud_color.z],
            "cloud_scale": sky.cloud_scale,
            "cloud_shadow": sky.cloud_shadow,
            "gamma": sky.gamma,
        },
        "water": {
            "fog_color": [water.fog_color.x, water.fog_color.y, water.fog_color.z],
            "fog_density": water.fog_density,
            "underwater_fog_mod": water.underwater_fog_mod,
            "fresnel_scale": water.fresnel_scale,
            "fresnel_offset": water.fresnel_offset,
            "blur_multiplier": water.blur_multiplier,
            "normal_scale": [water.normal_scale.x, water.normal_scale.y, water.normal_scale.z],
        }
    })
}

fn decode_parcel_flags(flags: u32) -> Vec<&'static str> {
    use aurora_net::parcel_flags as pf;
    const TABLE: &[(u32, &str)] = &[
        (pf::ALLOW_FLY, "allow_fly"),
        (pf::ALLOW_OTHER_SCRIPTS, "allow_other_scripts"),
        (pf::FOR_SALE, "for_sale"),
        (pf::ALLOW_LANDMARK, "allow_landmark"),
        (pf::ALLOW_TERRAFORM, "allow_terraform"),
        (pf::ALLOW_DAMAGE, "allow_damage"),
        (pf::CREATE_OBJECTS, "create_objects"),
        (pf::USE_ACCESS_GROUP, "use_access_group"),
        (pf::USE_ACCESS_LIST, "use_access_list"),
        (pf::USE_BAN_LIST, "use_ban_list"),
        (pf::USE_PASS_LIST, "use_pass_list"),
        (pf::SHOW_DIRECTORY, "show_directory"),
        (pf::ALLOW_DEED_TO_GROUP, "allow_deed_to_group"),
        (pf::CONTRIBUTE_WITH_DEED, "contribute_with_deed"),
        (pf::SOUND_LOCAL, "sound_local"),
        (pf::SELL_PARCEL_OBJECTS, "sell_parcel_objects"),
        (pf::ALLOW_PUBLISH, "allow_publish"),
        (pf::MATURE_PUBLISH, "mature_publish"),
        (pf::RESTRICT_PUSHOBJECT, "restrict_pushobject"),
        (pf::DENY_ANONYMOUS, "deny_anonymous"),
        (pf::ALLOW_GROUP_SCRIPTS, "allow_group_scripts"),
        (pf::CREATE_GROUP_OBJECTS, "create_group_objects"),
        (pf::ALLOW_ALL_OBJECT_ENTRY, "allow_all_object_entry"),
        (pf::ALLOW_GROUP_OBJECT_ENTRY, "allow_group_object_entry"),
        (pf::ALLOW_VOICE_CHAT, "allow_voice_chat"),
        (pf::USE_ESTATE_VOICE_CHAN, "use_estate_voice_chan"),
        (pf::DENY_AGEUNVERIFIED, "deny_age_unverified"),
    ];
    TABLE.iter().filter_map(|&(bit, name)| (flags & bit != 0).then_some(name)).collect()
}

fn landing_type_name(landing_type: i32) -> &'static str {
    match landing_type {
        0 => "blocked",
        1 => "landing_point",
        2 => "anywhere",
        _ => "unknown",
    }
}

fn object_is_animated_mesh(obj: &crate::world::objects::Object) -> bool {
    obj.extra.extended_mesh_flags.unwrap_or(0) & aurora_prim::extra::EXTENDED_MESH_ANIMATED != 0
}

fn toggle_animated_mesh_in_world(world: &mut crate::world::World, local_id: u32, enabled: bool) -> Result<(u64, u32), McpError> {
    let Some(handle) = world.main_region else {
        return Err(McpError::NotInWorld);
    };
    let Some(idx) = world.objects.index_of(&crate::world::objects::ObjKey { region: handle, local_id }) else {
        return Err(McpError::InvalidParams(format!(
            "Object with local_id {local_id} not found in region"
        )));
    };
    let (is_root_mesh, region_handle, cur_flags) = {
        let obj = world
            .objects
            .get(idx)
            .ok_or_else(|| McpError::InvalidParams(format!("prim with local_id {local_id} not found")))?;
        (
            obj.parent_id == 0 && obj.volume.is_mesh(),
            obj.key.region,
            obj.extra.extended_mesh_flags.unwrap_or(0),
        )
    };
    if !is_root_mesh {
        return Err(McpError::InvalidParams(format!(
            "prim {local_id} must be a linkset root mesh to toggle Animated Mesh"
        )));
    }
    let new_flags = if enabled {
        cur_flags | aurora_prim::extra::EXTENDED_MESH_ANIMATED
    } else {
        cur_flags & !aurora_prim::extra::EXTENDED_MESH_ANIMATED
    };
    if let Some(obj_mut) = world.objects.get_mut(idx) {
        obj_mut.extra.extended_mesh_flags = Some(new_flags);
        obj_mut.material_dirty = true;
        obj_mut.render.needs_records = true;
    }
    Ok((region_handle, new_flags))
}

fn validate_import_entry_ids(imports: &crate::imports::Imports, entry_ids: &[String]) -> Result<Vec<Uuid>, McpError> {
    let wanted: Vec<Uuid> = entry_ids.iter().filter_map(|s| Uuid::parse_str(s.trim()).ok()).collect();
    if wanted.len() != entry_ids.len() {
        return Err(McpError::InvalidParams(
            "entry_ids must be entry ids from asset_upload status".into(),
        ));
    }
    if let Some(missing) = wanted.iter().find(|id| imports.entries.iter().all(|e| e.id != **id)) {
        return Err(McpError::InvalidParams(format!("no staged entry {missing}")));
    }
    Ok(wanted)
}

/// Settings an agent may not change through `setting_set`: the login and
/// account, updates and crash reports, the network (proxy, grids), payment
/// confirmations, RLVa, the spam / block filters, auto-accepting inventory,
/// trusted sites, and programs the viewer launches. Prefix match on the
/// setting's key; `extra` (AURORA_MCP_SETTINGS_ALLOW, comma-separated keys or
/// prefixes) opens some of them deliberately.
const MCP_PROTECTED_SETTINGS: &[&str] = &[
    "update_",
    "ignored_update",
    "crash_reports",
    "username",
    "remember_username",
    "last_login",
    "remember_password",
    "grid",
    "grids",
    "custom_login_uri",
    "start_location",
    "start_region",
    "mfa_hash",
    "proxy",
    "bandwidth_kbps",
    "trusted_sites",
    "warn_external_links",
    "browser_",
    "auto_accept_inventory",
    "confirm_payments",
    "payment_confirm_threshold",
    "confirm_no_transfer_settings",
    "revoke_permissions",
    "rlva_enabled",
    "rlva",
    "bridge",
    "use_bridge",
    "anti_spam",
    "object_im_filter",
    "omnifilter",
    "blocked_chat",
    "script_editor",
    "dev_toolbox",
    "cache_location",
    "chat_log_location",
    "keybinds",
];

fn mcp_setting_protected(key: &str, extra: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let matches = |prefix: &str| {
        let prefix = prefix.trim().to_ascii_lowercase();
        !prefix.is_empty()
            && (key == prefix
                || key.starts_with(&format!("{prefix}."))
                || ((prefix.ends_with('_') || prefix.ends_with('.')) && key.starts_with(&prefix)))
    };
    MCP_PROTECTED_SETTINGS.iter().any(|p| matches(p)) && !extra.split(',').any(matches)
}

/// LSL PERMISSION_DEBIT.
const PERMISSION_DEBIT: i32 = 1 << 1;

/// A resident's name as compared for the debit allowlist: "First Last",
/// "first.last" and "First Resident" alike.
fn debit_name_key(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase().replace('.', " ");
    n.strip_suffix(" resident").unwrap_or(&n).trim().to_owned()
}

/// AURORA_MCP_DEBIT_ALLOW: comma-separated `self`, owner UUIDs or resident
/// names, `*` for anyone, `none` for no one. `self` (the default) allows the
/// agent's own objects and attachments.
fn debit_allowed(spec: &str, agent_id: Uuid, own_name: &str, owner_id: Option<Uuid>, owner_name: Option<&str>) -> bool {
    let owner_key = owner_name.map(debit_name_key).filter(|k| !k.is_empty());
    spec.split(',').map(str::trim).filter(|e| !e.is_empty()).any(|entry| {
        let lower = entry.to_ascii_lowercase();
        match lower.as_str() {
            "none" => false,
            "*" | "all" | "any" => true,
            "self" => {
                owner_id == Some(agent_id)
                    || (!own_name.trim().is_empty() && owner_key.as_deref() == Some(debit_name_key(own_name).as_str()))
            }
            _ => match Uuid::parse_str(entry) {
                Ok(id) => owner_id == Some(id),
                Err(_) => owner_key.as_deref() == Some(debit_name_key(entry).as_str()),
            },
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn mcp_bridge_push_event_delivers_to_event_bus() {
        let bus = std::sync::Arc::new(aurora_mcp::EventBus::new());
        bus.subscribe_session("agent-1", "region").unwrap();
        let mut bridge = super::McpBridge {
            events: Some(std::sync::Arc::clone(&bus)),
            ..Default::default()
        };
        bridge.push_event("region", "RegionRestart", serde_json::json!({ "seconds": 120 }));
        let (evs, _, last_seq, _) = bus.read_for_session("agent-1", None, None, 10).unwrap();
        assert_eq!(last_seq, 1);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].source, "region");
        assert_eq!(evs[0].event_type, "RegionRestart");
        assert_eq!(evs[0].data["seconds"], serde_json::json!(120));
    }

    #[test]
    fn protected_settings_stay_out_of_agents_reach() {
        for key in [
            "proxy.enabled",
            "custom_login_uri",
            "rlva_enabled",
            "rlva.no_set_env",
            "update_channel",
            "auto_accept_inventory",
            "script_editor.command",
            "grids",
        ] {
            assert!(super::mcp_setting_protected(key, ""), "{key} must be protected");
        }
        for key in ["draw_distance", "camera.fov", "shadows", "audio.master", "show_chat", "grid_snap"] {
            assert!(!super::mcp_setting_protected(key, ""), "{key} stays open to agents");
        }
        assert!(!super::mcp_setting_protected("auto_accept_inventory", "auto_accept_inventory"));
        assert!(!super::mcp_setting_protected("rlva.no_set_env", "rlva."));
        assert!(super::mcp_setting_protected("rlva_enabled", "rlva."));
    }

    #[test]
    fn debit_allowlist_defaults_to_own_objects_only() {
        let me = Uuid::new_v4();
        let other = Uuid::new_v4();
        // default "self": own objects by owner id or by name
        assert!(super::debit_allowed("self", me, "Ada Lovelace", Some(me), None));
        assert!(super::debit_allowed("self", me, "Ada Lovelace", None, Some("ada.lovelace")));
        assert!(super::debit_allowed("self", me, "Ada Resident", None, Some("Ada")));
        assert!(!super::debit_allowed(
            "self",
            me,
            "Ada Lovelace",
            Some(other),
            Some("Mallory Vendor")
        ));
        assert!(!super::debit_allowed("self", me, "Ada Lovelace", None, None));
        // explicit allowlist entries
        let spec = format!("self, {other}, Trusted Creator");
        assert!(super::debit_allowed(&spec, me, "Ada Lovelace", Some(other), None));
        assert!(super::debit_allowed(&spec, me, "Ada Lovelace", None, Some("trusted.creator")));
        assert!(!super::debit_allowed(&spec, me, "Ada Lovelace", None, Some("Someone Else")));
        assert!(!super::debit_allowed("none", me, "Ada Lovelace", Some(me), None));
        assert!(super::debit_allowed("*", me, "Ada Lovelace", None, None));
    }
    use super::*;

    #[test]
    fn cof_mutation_queue_serializes_requests() {
        let mut q = CofMutationQueue::default();
        let (tx1, _rx1) = oneshot::channel();
        let (tx2, _rx2) = oneshot::channel();
        q.enqueue(
            AppearanceOperation::Attach {
                item_id: Uuid::new_v4(),
                attach_point: None,
                replace_existing: false,
            },
            None,
            tx1,
        );
        q.enqueue(
            AppearanceOperation::WearFolder {
                folder_id: Uuid::new_v4(),
                append: false,
            },
            None,
            tx2,
        );
        assert_eq!(q.pending_len(), 2);
        assert!(!q.is_busy());
    }

    #[test]
    fn build_transaction_manager_matches_spatial_candidate() {
        let mut mgr = BuildTransactionManager::default();
        let (tx, _rx) = oneshot::channel();
        let mut known = HashSet::new();
        known.insert(10);

        mgr.register_rez([128.0, 128.0, 25.0], Some("MCP Cube".into()), known, tx);

        // Known local_id 10 should not match even at the exact position
        assert!(mgr.try_match_candidate(10, Uuid::new_v4(), [128.0, 128.0, 25.0]).is_none());
        // Far away new prim should not match
        assert!(mgr.try_match_candidate(11, Uuid::new_v4(), [135.0, 128.0, 25.0]).is_none());
        // Nearby new prim within 0.5m should match
        let matched = mgr.try_match_candidate(12, Uuid::new_v4(), [128.1, 127.9, 25.0]);
        assert!(matched.is_some());
        assert_eq!(matched.unwrap().0.as_deref(), Some("MCP Cube"));
    }

    #[test]
    fn animation_uuid_resolution_and_defaults() {
        let wave = uuid::uuid!("25680455-83e9-74e3-3b48-18e3845ff8f2");
        let stand = crate::own_motion::ANIM_STAND;
        let walk = crate::own_motion::ANIM_WALK;
        assert_eq!(walk, uuid::uuid!("6ed24bd8-91aa-4b12-ccc7-c97c857ab4e0"));
        assert_eq!(stand, uuid::uuid!("2408fe9e-df1d-1d7d-f4ff-1384fa7b350f"));
        assert_ne!(wave, stand);
    }

    #[test]
    fn animesh_toggle_and_validation_on_demo_world() {
        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::animesh_events()) {
            world.apply(ev);
        }

        fn lookup(w: &crate::world::World, local_id: u32) -> &crate::world::objects::Object {
            let idx = w
                .objects
                .index_of(&crate::world::objects::ObjKey {
                    region: crate::demo::HANDLE,
                    local_id,
                })
                .expect("demo object present");
            w.objects.get(idx).expect("object slot")
        }

        assert!(object_is_animated_mesh(lookup(&world, 9200)));
        assert!(!object_is_animated_mesh(lookup(&world, 9204)));
        assert!(!object_is_animated_mesh(lookup(&world, 9202)));

        assert_eq!(
            toggle_animated_mesh_in_world(&mut world, 9200, false).expect("disable animesh"),
            (crate::demo::HANDLE, 0)
        );
        assert!(!object_is_animated_mesh(lookup(&world, 9200)));

        assert_eq!(
            toggle_animated_mesh_in_world(&mut world, 9200, true).expect("enable animesh"),
            (crate::demo::HANDLE, aurora_prim::extra::EXTENDED_MESH_ANIMATED)
        );
        assert!(object_is_animated_mesh(lookup(&world, 9200)));

        for non_root_mesh in [9204_u32, 9202_u32] {
            match toggle_animated_mesh_in_world(&mut world, non_root_mesh, true) {
                Err(McpError::InvalidParams(msg)) => {
                    assert!(msg.contains("must be a linkset root mesh"), "unexpected message: {msg}");
                }
                other => panic!("expected InvalidParams for {non_root_mesh}, got {other:?}"),
            }
        }

        assert!(matches!(
            toggle_animated_mesh_in_world(&mut world, 999_999, true),
            Err(McpError::InvalidParams(_))
        ));
    }

    #[test]
    fn validate_import_entry_ids_rejects_malformed_and_missing() {
        let mut imports = crate::imports::Imports::default();
        let entry = crate::imports::Entry::new("test.glb".into(), Err("stub".into()), Default::default());
        let entry_id = entry.id;
        imports.entries.push(entry);

        assert_eq!(validate_import_entry_ids(&imports, &[]).unwrap(), Vec::<Uuid>::new());
        assert_eq!(
            validate_import_entry_ids(&imports, &[entry_id.to_string()]).unwrap(),
            vec![entry_id]
        );
        assert!(matches!(
            validate_import_entry_ids(&imports, &["not-a-uuid".into()]),
            Err(McpError::InvalidParams(_))
        ));
        match validate_import_entry_ids(&imports, &[Uuid::new_v4().to_string()]) {
            Err(McpError::InvalidParams(msg)) => {
                assert!(msg.contains("no staged entry"), "unexpected message: {msg}");
            }
            other => panic!("expected no staged entry error, got {other:?}"),
        }
    }

    #[test]
    fn mcp_bridge_effective_policy_uses_configured_policy() {
        let policy = aurora_mcp::McpPolicy {
            upload_budget: 250,
            max_pay_lindens: 25,
            session_pay_limit: 75,
            debit_allow: "alice,bob".to_owned(),
            settings_allow: vec!["rlva.".to_owned(), "auto_accept_inventory".to_owned()],
            ..Default::default()
        };

        let bridge = super::McpBridge {
            policy: Some(std::sync::Arc::new(policy)),
            ..Default::default()
        };
        let eff = bridge.effective_policy();
        assert_eq!(eff.upload_budget, 250);
        assert_eq!(eff.max_pay_lindens, 25);
        assert_eq!(eff.session_pay_limit, 75);
        assert_eq!(eff.debit_allow, "alice,bob");
        assert_eq!(eff.settings_allow_csv(), "rlva.,auto_accept_inventory");
    }

    #[test]
    fn phase5_ray_box_hit_and_serialize_object_inspect_work_on_demo_world() {
        // Ray-box intersection: front face hit & normal check, plus miss.
        let hit = super::perception::ray_box_hit(
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(1.0),
        )
        .expect("expected OBB hit");
        assert!((hit.0 - 4.0).abs() < 1e-4, "unexpected distance {}", hit.0);
        assert!((hit.1 - Vec3::Z).length() < 1e-4, "unexpected normal {:?}", hit.1);
        assert!(super::perception::ray_box_hit(Vec3::new(5.0, 5.0, 5.0), Vec3::Z, Vec3::ZERO, Quat::IDENTITY, Vec3::splat(1.0)).is_none());

        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let idx = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar())
            .map(|(i, _)| i)
            .expect("demo object present");
        let build = crate::build::BuildTool::default();
        let media = crate::media::MediaManager::default();
        let inspected = super::perception::serialize_object_inspect(&world, &build, &media, idx).expect("object inspect json");
        assert!(inspected.get("local_id").and_then(Value::as_u64).is_some());
        assert!(inspected.get("object_uuid").and_then(Value::as_str).is_some());
        assert!(inspected.get("faces").and_then(Value::as_array).is_some_and(|f| !f.is_empty()));
    }

    #[test]
    fn object_inspect_hides_non_full_perm_assets_and_shows_builtin_or_full_perm() {
        use crate::world::inventory::actions::FULL;
        use aurora_net::inventory::InvItem;

        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let idx = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar())
            .map(|(i, _)| i)
            .expect("demo object present");

        let restricted_tex = Uuid::from_u128(0xdead_0001);
        let full_tex = Uuid::from_u128(0xdead_0002);
        let restricted_legacy_mat = Uuid::from_u128(0xdead_0003);
        let restricted_gltf_mat = Uuid::from_u128(0xdead_0004);
        let restricted_sculpt = Uuid::from_u128(0xdead_0005);

        world.inventory.items.clear();
        world.inventory.generation += 1;
        let agent = world.agent_id;
        world.inventory.items.insert(
            Uuid::from_u128(0xfeed_0001),
            InvItem {
                id: Uuid::from_u128(0xfeed_0001),
                asset_id: restricted_tex,
                owner: agent,
                owner_mask: crate::world::inventory::actions::COPY,
                ..Default::default()
            },
        );
        world.inventory.items.insert(
            Uuid::from_u128(0xfeed_0002),
            InvItem {
                id: Uuid::from_u128(0xfeed_0002),
                asset_id: full_tex,
                owner: agent,
                owner_mask: FULL,
                ..Default::default()
            },
        );

        let obj = world.objects.get_mut(idx).expect("object");
        let mut te = obj.te.as_deref().cloned().unwrap_or_default();
        while te.faces.len() < 3 {
            te.faces.push(Default::default());
        }
        te.faces[0].texture = restricted_tex;
        te.faces[0].material_id = restricted_legacy_mat;
        te.faces[1].texture = full_tex;
        te.faces[2].texture = aurora_prim::te::BLANK_TEXTURE;
        obj.te = Some(Arc::new(te));
        obj.extra.render_materials = vec![(0, restricted_gltf_mat)];
        obj.extra.sculpt = Some(aurora_prim::params::SculptParams {
            texture: restricted_sculpt,
            sculpt_type: 1,
        });

        let build = crate::build::BuildTool::default();
        let media = crate::media::MediaManager::default();
        let inspected = super::perception::serialize_object_inspect(&world, &build, &media, idx).expect("object inspect json");
        let faces = inspected["faces"].as_array().expect("faces array");
        assert!(
            faces[0]["texture_id"].as_str().unwrap().starts_with("hidden-"),
            "expected hidden face 0 texture, got {}",
            faces[0]["texture_id"]
        );
        assert!(
            faces[0]["legacy_material_id"].as_str().unwrap().starts_with("hidden-"),
            "expected hidden legacy material, got {}",
            faces[0]["legacy_material_id"]
        );
        assert!(
            faces[0]["gltf_material_id"].as_str().unwrap().starts_with("hidden-"),
            "expected hidden glTF material, got {}",
            faces[0]["gltf_material_id"]
        );
        assert_eq!(faces[1]["texture_id"].as_str().unwrap(), full_tex.to_string());
        assert_eq!(faces[2]["texture_id"].as_str().unwrap(), aurora_prim::te::BLANK_TEXTURE.to_string());
        assert!(
            inspected["sculpt"]["texture_id"].as_str().unwrap().starts_with("hidden-"),
            "expected hidden sculpt texture, got {}",
            inspected["sculpt"]["texture_id"]
        );
    }

    #[test]
    fn radar_avatar_animations_hides_non_full_perm_and_shows_builtin_or_full_perm() {
        use crate::world::PlayingAnimation;
        use crate::world::inventory::actions::FULL;
        use aurora_net::inventory::InvItem;

        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let agent = Uuid::from_u128(0xaaaa_0001);
        let other = Uuid::from_u128(0xbbbb_0001);
        world.agent_id = agent;
        world.inventory.owner = agent;
        world.inventory.items.clear();
        world.inventory.generation += 1;

        let restricted_anim = Uuid::from_u128(0xdead_a001);
        let full_anim = Uuid::from_u128(0xdead_a002);
        let builtin_anim = crate::gestures::builtins::ANIMATIONS[0].1;

        world.inventory.items.insert(
            Uuid::from_u128(0xfeed_a001),
            InvItem {
                id: Uuid::from_u128(0xfeed_a001),
                asset_id: restricted_anim,
                owner: agent,
                owner_mask: crate::world::inventory::actions::COPY,
                ..Default::default()
            },
        );
        world.inventory.items.insert(
            Uuid::from_u128(0xfeed_a002),
            InvItem {
                id: Uuid::from_u128(0xfeed_a002),
                asset_id: full_anim,
                owner: agent,
                owner_mask: FULL,
                ..Default::default()
            },
        );

        let now = Instant::now();
        let entry = |id, sequence| PlayingAnimation {
            id,
            sequence,
            sequence_start: now,
            continuous_start: now,
        };
        world
            .animations
            .insert(other, vec![entry(restricted_anim, 1), entry(full_anim, 2), entry(builtin_anim, 3)]);

        let ids = crate::world::inventory::asset_ids::AssetIds::of(&world);
        let anims = radar_avatar_animations(&world, &ids, &other);
        assert_eq!(anims.len(), 3);
        assert!(
            anims[0].starts_with("hidden-"),
            "expected hidden non-full-perm animation id, got {}",
            anims[0]
        );
        assert_ne!(anims[0], restricted_anim.to_string());
        assert_eq!(anims[1], full_anim.to_string());
        assert_eq!(anims[2], builtin_anim.to_string());
    }

    #[test]
    fn phase5_compute_group_transforms_rotates_around_pivot_and_clamps_scale() {
        let targets = vec![
            super::building::GroupTransformTarget {
                local_id: 1,
                is_root: true,
                parent_local_id: 0,
                parent_world_pos: Vec3::ZERO,
                parent_world_rot: Quat::IDENTITY,
                position: Vec3::new(10.0, 10.0, 25.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
            super::building::GroupTransformTarget {
                local_id: 2,
                is_root: false,
                parent_local_id: 0,
                parent_world_pos: Vec3::ZERO,
                parent_world_rot: Quat::IDENTITY,
                position: Vec3::new(11.0, 10.0, 25.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        ];
        let out = super::building::compute_group_transforms(
            &targets,
            Some([0.0, 0.0, 2.0]),
            Some([0.0, 0.0, 90.0]),
            None,
            Some([100.0, 2.0, 0.5]),
        );
        assert_eq!(out.len(), 2);
        let (_, root_pos, _, root_scale) = &out[0];
        assert!((*root_pos - Vec3::new(10.0, 10.0, 27.0)).length() < 1e-3);
        assert_eq!(*root_scale, Vec3::new(64.0, 2.0, 0.5));

        // Unlinked member relative to root [1, 0, 0] scaled by [100, 2, 0.5] => [100, 0, 0], rotated +90 deg Z => [0, 100, 0], + [10, 10, 27]
        let (child_upd, child_pos, _, child_scale) = &out[1];
        assert_eq!(child_upd.local_id, 2);
        assert!((*child_pos - Vec3::new(10.0, 110.0, 27.0)).length() < 1e-2);
        assert_eq!(*child_scale, Vec3::new(64.0, 2.0, 0.5));

        // Linked child (stored root-relative at x=+1 under root at x=100) translated by +10
        // keeps root-relative offset x=+1 (world x=111, not x=121).
        let linked_targets = vec![
            super::building::GroupTransformTarget {
                local_id: 10,
                is_root: true,
                parent_local_id: 0,
                parent_world_pos: Vec3::ZERO,
                parent_world_rot: Quat::IDENTITY,
                position: Vec3::new(100.0, 0.0, 20.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
            super::building::GroupTransformTarget {
                local_id: 11,
                is_root: false,
                parent_local_id: 10,
                parent_world_pos: Vec3::new(100.0, 0.0, 20.0),
                parent_world_rot: Quat::IDENTITY,
                position: Vec3::new(1.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        ];
        let linked_out = super::building::compute_group_transforms(&linked_targets, Some([10.0, 0.0, 0.0]), None, None, None);
        assert!((linked_out[0].1 - Vec3::new(110.0, 0.0, 20.0)).length() < 1e-4);
        assert!(
            (linked_out[1].1 - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4,
            "linked child local offset should stay (1,0,0), got {:?}",
            linked_out[1].1
        );

        // Rotating linkset 90 deg around root pivot keeps rigid child local offset (1,0,0).
        let rot_out = super::building::compute_group_transforms(&linked_targets, None, Some([0.0, 0.0, 90.0]), None, None);
        assert!((rot_out[1].1 - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4);
        let child_world_after_rot = rot_out[0].1 + rot_out[0].2 * rot_out[1].1;
        assert!((child_world_after_rot - Vec3::new(100.0, 1.0, 20.0)).length() < 1e-3);
    }

    #[test]
    fn object_take_or_derez_outcome_replies_immediately_for_non_takes() {
        let mut pending = VecDeque::new();
        let mut pending_saves = VecDeque::new();
        let (tx, rx) = oneshot::channel();
        let folder = Uuid::new_v4();
        super::dispatch_take_or_derez_outcome(
            &mut pending,
            &mut pending_saves,
            Ok(super::TakeOrDerezOutcome::Immediate(ViewerResponse::Json(json!({
                "ok": true,
                "local_id": 42,
                "action": "delete",
                "destination_folder": folder.to_string(),
            })))),
            tx,
        );
        assert!(pending.is_empty());
        assert!(pending_saves.is_empty());
        let reply = rx.blocking_recv().expect("reply_tx must not be dropped").expect("ok response");
        match reply {
            ViewerResponse::Json(v) => {
                assert_eq!(v["ok"], json!(true));
                assert_eq!(v["local_id"], json!(42));
                assert_eq!(v["action"], json!("delete"));
                assert_eq!(v["destination_folder"], json!(folder.to_string()));
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let (tx_take, mut rx_take) = oneshot::channel();
        super::dispatch_take_or_derez_outcome(
            &mut pending,
            &mut pending_saves,
            Ok(super::TakeOrDerezOutcome::Pending(super::PendingTakeSpec {
                local_id: 77,
                action: "take".into(),
                name: "TestObj".into(),
                folder,
                before: HashSet::new(),
                started: Instant::now(),
            })),
            tx_take,
        );
        assert_eq!(pending.len(), 1);
        assert!(pending_saves.is_empty());
        assert!(matches!(rx_take.try_recv(), Err(oneshot::error::TryRecvError::Empty)));

        let (tx_save, mut rx_save) = oneshot::channel();
        super::dispatch_take_or_derez_outcome(
            &mut pending,
            &mut pending_saves,
            Ok(super::TakeOrDerezOutcome::PendingSave(super::PendingSaveToContentsSpec {
                handle: 1,
                local_id: 88,
                object_uuid: Uuid::new_v4(),
                started: Instant::now(),
            })),
            tx_save,
        );
        assert_eq!(pending_saves.len(), 1);
        assert!(matches!(rx_save.try_recv(), Err(oneshot::error::TryRecvError::Empty)));

        let (tx_err, rx_err) = oneshot::channel();
        super::dispatch_take_or_derez_outcome(&mut pending, &mut pending_saves, Err(McpError::NotInWorld), tx_err);
        let err = rx_err.blocking_recv().expect("reply_tx must deliver error").unwrap_err();
        assert!(matches!(err, McpError::NotInWorld));
    }

    #[test]
    fn contains_ascii_case_insensitive_matches_expected_cases() {
        assert!(super::contains_ascii_case_insensitive("Hello World", ""));
        assert!(super::contains_ascii_case_insensitive("Hello World", "hello"));
        assert!(super::contains_ascii_case_insensitive("Hello World", "world"));
        assert!(super::contains_ascii_case_insensitive("MiXeD_CaSe_123", "xed_case"));
        assert!(!super::contains_ascii_case_insensitive("hi", "hello"));
        assert!(!super::contains_ascii_case_insensitive("Hello World", "planet"));
    }

    #[test]
    fn mcp_bridge_inactive_by_default_and_active_when_wired() {
        let mut bridge = super::McpBridge::default();
        assert!(!bridge.is_active());
        assert!(!bridge.init_checked);
        assert!(!bridge.has_pending_capture());

        bridge.events = Some(std::sync::Arc::new(aurora_mcp::EventBus::new()));
        assert!(bridge.is_active());
    }

    #[test]
    fn mcp_url_validation_allows_http_https_icy_and_blocks_dangerous_schemes() {
        assert_eq!(super::validate_mcp_url("", &["http://", "https://"], "url").unwrap(), "");
        assert_eq!(
            super::validate_mcp_url("https://example.com/stream.mp3", &["http://", "https://"], "url").unwrap(),
            "https://example.com/stream.mp3"
        );
        assert_eq!(
            super::validate_mcp_url("icy://radio.example.com:8000", &["http://", "https://", "icy://"], "music_url").unwrap(),
            "icy://radio.example.com:8000"
        );
        assert!(matches!(
            super::validate_mcp_url("file:///etc/passwd", &["http://", "https://"], "url"),
            Err(McpError::PermissionDenied(_))
        ));
        assert!(matches!(
            super::validate_mcp_url("javascript:alert(1)", &["http://", "https://"], "url"),
            Err(McpError::PermissionDenied(_))
        ));
        assert!(matches!(
            super::validate_mcp_url("https://example.com/a\nb", &["http://", "https://"], "url"),
            Err(McpError::InvalidParams(_))
        ));
    }

    #[test]
    fn mcp_settings_allow_does_not_over_match_short_prefixes() {
        // Short entry "p" must NOT unlock proxy or payment_confirm_threshold.
        assert!(super::mcp_setting_protected("proxy.host", "p"));
        assert!(super::mcp_setting_protected("payment_confirm_threshold", "p"));
        // Exact match, dot-namespace, and trailing-underscore prefix work as intended.
        assert!(!super::mcp_setting_protected("proxy.host", "proxy"));
        assert!(!super::mcp_setting_protected("update_channel", "update_"));
        assert!(!super::mcp_setting_protected(
            "payment_confirm_threshold",
            "payment_confirm_threshold"
        ));
    }

    #[test]
    fn mcp_pending_queue_capacity_caps_inflight_requests() {
        let mut bridge = super::McpBridge::default();
        let req = ViewerRequest::RadarScanObjects {
            max_radius_m: 64.0,
            root_only: true,
            name_filter: None,
            limit: 20,
        };
        assert!(bridge.check_queue_capacity_for(&req).is_ok());
        for _ in 0..super::MAX_PENDING_PER_QUEUE {
            let (tx, _rx) = oneshot::channel();
            bridge.pending_radar.push_back(super::PendingRadar {
                max_radius_m: 64.0,
                root_only: true,
                name_filter: None,
                limit: 20,
                missing_uuids: Vec::new(),
                started: Instant::now(),
                reply_tx: tx,
            });
        }
        assert!(matches!(bridge.check_queue_capacity_for(&req), Err(McpError::RateLimited { .. })));
    }

    #[test]
    fn build_tx_mgr_claims_distinct_local_ids_for_overlapping_rez() {
        let mut mgr = super::BuildTransactionManager::default();
        let (tx1, _rx1) = oneshot::channel();
        let (tx2, _rx2) = oneshot::channel();
        mgr.register_rez([10.0, 20.0, 25.0], Some("A".into()), HashSet::new(), tx1);
        mgr.register_rez([10.0, 20.0, 25.0], Some("B".into()), HashSet::new(), tx2);

        let first = mgr.try_match_candidate(101, Uuid::new_v4(), [10.0, 20.0, 25.0]);
        assert!(first.is_some());
        assert_eq!(first.unwrap().0.as_deref(), Some("A"));

        // Same local_id must NOT satisfy the second overlapping rez request.
        assert!(mgr.try_match_candidate(101, Uuid::new_v4(), [10.0, 20.0, 25.0]).is_none());

        let second = mgr.try_match_candidate(102, Uuid::new_v4(), [10.0, 20.0, 25.0]);
        assert!(second.is_some());
        assert_eq!(second.unwrap().0.as_deref(), Some("B"));
        assert!(mgr.claimed_local_ids.is_empty(), "claims clear once pending_rez drains");
    }

    #[test]
    fn contents_copy_callbacks_only_buffer_mcp_owned_requests() {
        let mut bridge = super::McpBridge::default();
        let ui_req = Uuid::new_v4();
        let ui_folder = Uuid::new_v4();
        bridge.record_contents_copy_created(ui_req, ui_folder);
        bridge.record_contents_copy_failed(Uuid::new_v4(), "ui err".into());
        assert!(
            bridge.early_copied_folders.is_empty(),
            "ordinary UI copy callbacks must not leak into early_copied_folders"
        );

        let mcp_req = Uuid::new_v4();
        let mcp_folder = Uuid::new_v4();
        bridge.mcp_owned_copy_requests.insert(mcp_req);
        bridge.record_contents_copy_created(mcp_req, mcp_folder);
        assert_eq!(bridge.early_copied_folders.remove(&mcp_req), Some(Ok(mcp_folder)));
        assert!(!bridge.mcp_owned_copy_requests.contains(&mcp_req));
    }

    #[test]
    fn notecard_save_callbacks_only_buffer_mcp_owned_requests() {
        let mut bridge = super::McpBridge::default();
        let other_req = Uuid::new_v4();
        assert!(!bridge.record_contents_notecard_saved(other_req, Ok(Uuid::new_v4())));
        assert!(bridge.early_notecard_saves.is_empty());

        let owned_req = Uuid::new_v4();
        let created_item = Uuid::new_v4();
        bridge.mcp_owned_notecard_requests.insert(owned_req);
        assert!(bridge.record_contents_notecard_saved(owned_req, Ok(created_item)));
        assert_eq!(bridge.early_notecard_saves.remove(&owned_req), Some(Ok(created_item)));
        assert!(!bridge.mcp_owned_notecard_requests.contains(&owned_req));
    }

    #[test]
    fn pending_capture_hud_override_applies_only_while_dispatched() {
        let mut bridge = super::McpBridge::default();
        assert_eq!(bridge.mcp_capture_hud_override(), None);
        let (tx, _rx) = oneshot::channel();
        bridge.pending_captures.push_back(super::PendingCapture {
            include_ui: false,
            include_hud: false,
            dispatched_to_renderer: false,
            reply_tx: tx,
        });
        assert_eq!(bridge.mcp_capture_hud_override(), None);
        bridge.pending_captures.front_mut().unwrap().dispatched_to_renderer = true;
        assert_eq!(bridge.mcp_capture_hud_override(), Some(false));
        bridge.pending_captures.front_mut().unwrap().include_hud = true;
        assert_eq!(bridge.mcp_capture_hud_override(), Some(true));
    }
}
