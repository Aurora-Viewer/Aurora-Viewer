//! Frame profile (AURORA_PROFILE=1): where the time of each frame goes, as
//! one summary line in the log every second. The laps of the frame loop
//! cover the whole time between two frames; the renderer adds its own
//! steps, the GPU time by element and counters (draws, synced objects,
//! posed avatars, bytes sent to the GPU). Besides the averages, the line
//! gives the longest time of each step over the second (`max:`), so that a
//! slow frame among fast ones can be pinned on the step that caused it,
//! and the longest time a step spent off the processor (`off_cpu:`,
//! aurora-render's thread_cpu.rs): a slow step that waited (a lock, a core)
//! rather than worked. Off without the variable.
//!
//! Two threads: the laps are the main thread's; the renderer's steps
//! (`r_*`) and their total (`rt_frame`) are the render thread's when there
//! is one (aurora-render's render_thread.rs), running beside the laps of
//! the next frame. The `thread` segment says how the two meet: what the
//! main thread spent on the frame packet (`packet`), how long it waited
//! for the render thread (`wait_render`, both inside the `render` lap) and
//! how long the render thread waited for a packet (`rt_idle`).

use aurora_net::NetEvent;
use aurora_render::gpu_outside::GpuOutside;
use aurora_render::light_tiles::LightCulling;
use aurora_render::{BlendDiscard, GpuElement, MemoryWork, RENDER_PHASES, RenderStats, thread_cpu};
use std::fmt::Write;
use std::io::Write as _;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Optional per-item profiler targets, each a timer per item (an
/// object synced, an avatar posed): their cost is why they are off
/// unless named in `AURORA_PROFILE_EXTRA` (comma list: `objects`,
/// `avatars`, `all` for both). Their marks ride the trace only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Extra {
    pub objects: bool,
    pub avatars: bool,
}

fn parse_extra(value: Option<&str>) -> Extra {
    let mut extra = Extra::default();
    for token in value.unwrap_or("").split(',').map(str::trim) {
        match token {
            "objects" => extra.objects = true,
            "avatars" => extra.avatars = true,
            "all" => {
                extra.objects = true;
                extra.avatars = true;
            }
            _ => {}
        }
    }
    extra
}

/// The optional targets named for this run.
pub(crate) fn extra() -> Extra {
    static EXTRA: OnceLock<Extra> = OnceLock::new();
    *EXTRA.get_or_init(|| parse_extra(std::env::var("AURORA_PROFILE_EXTRA").ok().as_deref()))
}

/// Whether the timeline is recording right now: per-item timers run
/// only then (their marks would go nowhere else), so an env-named
/// target costs nothing while no recording is active.
static RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_recording(on: bool) {
    RECORDING.store(on, std::sync::atomic::Ordering::Relaxed);
    // pipeline makes are noted only while recording (at the producer),
    // and so are finished packets queued for the timeline
    aurora_render::set_pipeline_compile_collect(on);
    aurora_render::set_ready_collect(on);
}

/// Whether object-sync timing runs (named and recording).
pub(crate) fn objects_active() -> bool {
    extra().objects && RECORDING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether avatar-pose timing runs (named and recording).
pub(crate) fn avatars_active() -> bool {
    extra().avatars && RECORDING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Note a timed item, with the cost already measured by its own
/// branch (or a pose worker, whose result is gathered after the
/// fact), in a top-3-by-cost list: (when it started, its name, ms
/// it took). The cheapest kept entry is replaced only by a
/// costlier one, so the list stays at three however many were timed.
pub(crate) fn note_slow_ms(list: &mut Vec<(Instant, String, f32)>, name: String, started: Instant, ms: f32) {
    if ms <= 0.0 {
        return;
    }
    if list.len() < 3 {
        list.push((started, name, ms));
    } else if let Some((slot, &(_, _, cheapest))) = list.iter().enumerate().min_by(|a, b| a.1.2.total_cmp(&b.1.2))
        && ms > cheapest
    {
        list[slot] = (started, name, ms);
    }
}

/// Steps of `App::frame`, in order. Each lap ends one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lap {
    /// Window events and anything else outside `App::frame`.
    Between,
    /// Quit check, logo, skin reload.
    Start,
    /// Network events applied to the world.
    Events,
    /// Names, outfit, groups, inventory requests (twice a second).
    Social,
    /// Inputs, audio, sounds, agent, camera, voice.
    AgentCamera,
    /// Finished background jobs (geometry, textures, meshes).
    Results,
    /// Avatar and animesh poses.
    Poses,
    Complexity,
    /// Local build drags, edited focus camera, then `Scene::sync` to GPU records.
    Sync,
    Media,
    /// Loading clouds, particles, ban lines.
    Extras,
    /// Culling and draw lists.
    Lists,
    /// Texture and mesh streaming, diagnostics.
    Stream,
    /// Loading transition, lights, environment, frame parameters.
    Params,
    /// Interface input and build floater preparation.
    UiPrep,
    /// The egui windows (`run_ui`).
    Ui,
    /// What is under the cursor: hover cursor, touch / sit targets.
    Hover,
    /// Interface actions, avatar pictures, maps.
    Actions,
    /// `Renderer::render`: the frame packet and the wait for the render
    /// thread to take it; without a render thread, the whole frame's
    /// encoding, swapchain wait included.
    Render,
    /// Frame limiter.
    Limiter,
    /// Captures and the performance window statistics.
    Tail,
}

/// One frame of a `click frames` line: its time, the main thread steps
/// over 1 ms, the render thread and the GPU (with its largest element).
fn click_frame(frame: &[f32; LAPS], render: &RenderStats) -> String {
    let mut line = format!("{:.1}", frame.iter().sum::<f32>());
    for (lap, ms) in Lap::ALL.iter().zip(frame) {
        if *ms >= 1.0 {
            line += &format!(" {}={ms:.1}", lap.key());
        }
    }
    line += &format!(" rt={:.1}", render.thread_ms);
    if let Some(g) = render.gpu_elements {
        let (top, ms) = GpuElement::ALL
            .iter()
            .zip(g)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(("", 0.0), |(e, ms)| (e.key(), ms));
        line += &format!(" gpu={:.1} g_{top}={ms:.1}", g.iter().sum::<f32>());
    } else if let Some(ms) = render.gpu_ms {
        line += &format!(" gpu={ms:.1}");
    }
    line
}

impl Lap {
    pub(crate) const ALL: [Lap; 21] = [
        Lap::Between,
        Lap::Start,
        Lap::Events,
        Lap::Social,
        Lap::AgentCamera,
        Lap::Results,
        Lap::Poses,
        Lap::Complexity,
        Lap::Sync,
        Lap::Media,
        Lap::Extras,
        Lap::Lists,
        Lap::Stream,
        Lap::Params,
        Lap::UiPrep,
        Lap::Ui,
        Lap::Hover,
        Lap::Actions,
        Lap::Render,
        Lap::Limiter,
        Lap::Tail,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Lap::Between => "between",
            Lap::Start => "start",
            Lap::Events => "events",
            Lap::Social => "social",
            Lap::AgentCamera => "agent_camera",
            Lap::Results => "results",
            Lap::Poses => "poses",
            Lap::Complexity => "complexity",
            Lap::Sync => "sync",
            Lap::Media => "media",
            Lap::Extras => "extras",
            Lap::Lists => "lists",
            Lap::Stream => "stream",
            Lap::Params => "params",
            Lap::UiPrep => "ui_prep",
            Lap::Ui => "ui",
            Lap::Hover => "hover",
            Lap::Actions => "actions",
            Lap::Render => "render",
            Lap::Limiter => "limiter",
            Lap::Tail => "tail",
        }
    }
}

/// Sub-steps of the main thread's laps. Streaming (`s_*` in the summary):
/// what `Results`, `Stream` and `Sync` spend their time on, so that a slow
/// frame while content loads names its cause. Frame parameters (`p_*`):
/// what the `Params` lap spends its time on. Interface (`u_*`): what the
/// `Ui` lap spends its time on, by group of windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Downloads handed to the streamers (`Results`).
    Fetched,
    /// Finished geometry put in the arena (`Results`).
    Geometry,
    /// Other finished jobs: decoded textures queued, cache reads (`Results`).
    Decoded,
    /// `TextureStreamer::update`: the recovered cache records merged,
    /// the legacy bump textures brought up to date, the dropped and
    /// moved fetches told apart.
    TexBump,
    /// `TextureStreamer::update`: the periodic check that walks every
    /// texture (every thirtieth frame in check mode).
    TexVerify,
    /// `TextureStreamer::update`: the walk over the textures to
    /// visit, starting their fetches and decodes.
    TexWalk,
    /// `TextureStreamer::update`: the decode slots handed out after
    /// the walk, the cache reads and cache removals queued, and the
    /// loading-episode report logged.
    TexQueue,
    /// Mesh, animation, sound, material and settings streamers.
    Assets,
    /// Skin bind matrices sent to the GPU.
    Skin,
    /// Decoded textures sent to the GPU, texture pages included.
    Upload,
    /// Texture pages created during the uploads (part of `Upload`).
    Pages,
    /// Texture eviction, cache writes, memory budget.
    Maintain,
    /// Streaming diagnostics in the log.
    Diag,
    /// `Scene::sync`: before the frame's list: garbage, origin,
    /// terrain, the touched objects and their parcel crossings.
    SyncPrep,
    /// `Scene::sync`: the faces using a new material generation
    /// marked to be rebuilt.
    SyncMaterials,
    /// `Scene::sync`: the detail-level advance and the HUD changes,
    /// just before the frame's list.
    SyncLod,
    /// `Scene::sync`: the frame's list itself.
    SyncList,
    /// `Scene::sync`: placement of the listed objects (in parallel).
    SyncPlan,
    /// `Scene::sync`: the bake slots the attachments of the avatars synced
    /// in full show, looked at again where needed (in parallel).
    SyncMasks,
    /// `Scene::sync`: moves applied in the plan loop (and the interim
    /// moves of the full syncs that wait).
    SyncMoves,
    /// `Scene::sync`: full syncs in the plan loop, within the time
    /// budget or of avatars.
    SyncFulls,
    /// `Scene::sync`: the new objects synchronized on arrival (both
    /// passes, accumulated).
    SyncArrivals,
    /// `Scene::sync`: the waiting full syncs served from the backlog
    /// (accumulated).
    SyncBacklog,
    /// `Scene::sync`: the second arrival pass, after the backlog
    /// (kept apart so the trace keeps the measured order).
    SyncArrivalsAfter,
    /// `Scene::sync`: the sync checker sweep (accumulated).
    SyncCheck,
    /// `Scene::sync`: the avatars' full syncs (part of `SyncFulls`).
    SyncAvatars,
    /// `Scene::sync`: anchors of the worn objects the GPU places, palettes
    /// uploaded, centres of the anchored objects.
    SyncAnchors,
    /// `Scene::sync`: flexible prims simulated, the meshes of those a view
    /// shows swept again and their vertices queued; grass on new terrain.
    SyncFlexibles,
    /// `Scene::sync`: photo isolation, the GPU object table and pick
    /// lists updated, the arrivals faded in.
    SyncTables,
    /// `Scene::sync`: geometries no longer used collected.
    SyncGeomGc,
    /// `Scene::sync`: faces classified again after a texture changed alpha
    /// class.
    SyncAlpha,
    /// Loading to world transition, teleport screen, arrival diagnostics.
    ParamsScreen,
    /// Sky and water of the frame, their textures.
    ParamsEnv,
    /// `Scene::find_mirror`: the nearest visible mirror.
    ParamsMirror,
    /// Water effects before the update itself: the sea panel setup
    /// and the wind choice (`Params`).
    ParamsWater,
    /// Floating objects: the periodic scan for candidates, a walk
    /// over every object of the scene (`scene/water_ride.rs`).
    ParamsWaterScan,
    /// Floating objects: the candidates carried afloat this frame,
    /// the sea under their hulls (`scene/water_ride.rs`).
    ParamsWaterRide,
    /// The sea following the eye's region, its tune set (`Params`,
    /// measured inside `Scene::update_water_effects`).
    ParamsWaterFollow,
    /// The sea advanced (or rested) and listed for the renderer
    /// (`Params`, inside `Scene::update_water_effects`).
    ParamsWaterAdvance,
    /// Waves crashing on walls and rocks: the spray scan and its
    /// events (`Params`, inside `Scene::update_water_effects`).
    ParamsWaterCrash,
    /// Water dripping off the wet avatars (`Params`, inside
    /// `Scene::update_water_effects`).
    ParamsWaterDrip,
    /// The rest of the effects' update before `WaterEffects::update`
    /// proper: the sea log lines and shore maps taken, measured to
    /// its start (`Params`, inside `Scene::update_water_effects`).
    /// It runs first, so it stands first in the lap.
    ParamsWaterUpdate,
    /// Water effects: the contact ground resampled (the periodic
    /// ground grid walk, `WaterEffects::update`).
    ParamsWaterGround,
    /// Water effects: shelter candidates gathered and change
    /// detection (the scan, the movers held out, the signature).
    ParamsWaterShelter,
    /// Water effects: shore-map preparation (the sea grid's ground
    /// sampled and its shore map asked for).
    ParamsWaterShore,
    /// Water effects: the first sea grid baked synchronously on the
    /// main thread, so the sea never starts flat.
    ParamsWaterBake,
    /// Water effects: asynchronous bakes handed to worker threads
    /// (the spawn itself, accumulated).
    ParamsWaterSubmit,
    /// Water effects: a shore map waited for, a finished bake taken
    /// and installed (the main thread's share; the worker's own time
    /// is `ParamsWaterBakeWorker`).
    ParamsWaterCollect,
    /// Water effects: a worker bake's own elapsed time, reported
    /// aggregated on the frame that took its result (not main time).
    ParamsWaterBakeWorker,
    /// Water effects: contacts and splashes processed (the candidate
    /// scan, the body samples, the events emitted).
    ParamsWaterContacts,
    /// The linksets held for the water and the wetness settings
    /// (`Params`).
    ParamsWaterHeld,
    /// Particles: systems set or stopped by object updates.
    ParamsPartSources,
    /// Particles: simulation of every source.
    ParamsPartSim,
    /// Particles: the frame's instances, sorted back to front.
    ParamsPartList,
    /// After the particles' list: the lightning's bolts, and the list
    /// cleared when particles are hidden.
    ParamsParticlesTail,
    /// Local lights nearest to the camera.
    ParamsLights,
    /// Reflection probes (candidate scan, slots, face to capture), then
    /// the frame parameters put together.
    ParamsProbes,
    /// `Scene::update_loading`: avatars still loading, their clouds and
    /// progress bars (`Extras`).
    ExtrasLoading,
    /// `Scene::update_rez`: the rez effect (`Extras`).
    ExtrasRez,
    /// `Scene::update_lod_fades`: smooth changes of level of detail
    /// (`Extras`).
    ExtrasLodFades,
    /// The loading clouds' particles and the rez effect's clouds dropped
    /// (`Extras`).
    ExtrasClouds,
    /// Textures lost by the GPU sent again (`Extras`).
    ExtrasLostTextures,
    /// Ban lines, portals and the other animated markers (`Extras`).
    ExtrasLines,
    /// Land overlays, first-person choice, portal clipping (`Lists`).
    ListsOverlays,
    /// `Scene::build_lists`: the terrain lists (`Lists`).
    ListsTerrain,
    /// `Scene::build_lists`: avatar visibility and impostor selection.
    ListsAvatars,
    /// `Scene::build_lists`: object candidates gathered for the walk.
    ListsCandidates,
    /// `Scene::build_lists`: the parallel face-list construction.
    ListsFaces,
    /// `Scene::build_lists`: the per-thread lists merged and sorted.
    ListsMerge,
    /// `Scene::build_lists`: the texture usage noted from the lists
    /// and, every thirtieth frame, the wants recomputed.
    ListsUsage,
    /// What the build tools and the weather add to the lists:
    /// creation preview, holograms, physics-shape selection (`Lists`).
    ListsPreview,
    /// Aurora Weather's tumbleweeds, rolled and listed (`Lists`).
    ListsWeeds,
    /// Mesh physics applied, the build HUDs rebuilt (`Lists`).
    ListsHuds,
    /// The lists cleared while the scene is paused, and the paused
    /// texture wants (`Lists`).
    ListsPaused,
    /// The frame's setup before the agent moves: pipettes, VR pose,
    /// local imports and bakes, the worn/photo frame helpers
    /// (`AgentCamera`).
    AgentSetup,
    /// The agent's movement and the small per-frame updates around
    /// it: input, autopilot, weather choice, voice, radar (`AgentCamera`).
    AgentMove,
    /// Studio view, the view and projection matrices, texture motion
    /// (`AgentCamera`).
    AgentMatrices,
    /// The culling view (and the second camera's planes, the frozen
    /// debug view) (`AgentCamera`).
    AgentCull,
    /// The still-frame check (`AgentCamera`).
    AgentStill,
    /// Top and bottom bars.
    UiBars,
    /// Avatar name tags and hover text of the prims.
    UiTags,
    /// Beacon, HUD text, build overlay and window, debug overlay, chat
    /// toasts.
    UiOverlays,
    /// Conversations and contacts.
    UiChat,
    /// People window and its map.
    UiPeople,
    /// Inventory, appearance, animation overrider.
    UiInventory,
    /// Context menu, confirmations, media, object windows, notecards,
    /// scripts, notifications.
    UiMenus,
    /// About land, profiles, places.
    UiPlaces,
    /// Minimap and world map.
    UiMaps,
    /// Performance window.
    UiPerf,
    /// Environment and preferences.
    UiOptions,
    /// Teleport screen, bug report, exit prompt; the whole screen outside
    /// the world (login, loading).
    UiRest,
    /// egui around the windows: start and end of the pass (shapes gathered
    /// from the layers), interface sounds.
    UiPass,
    /// Main thread before the packet leaves: rain/fog ground updates
    /// and the rest of the pre-render work (`Render`).
    RenderPre,
    /// Building the frame packet for the render thread (the render
    /// call's own measured share, laid on the frame that built it).
    RenderPacket,
    /// Waiting for the render thread at the handoff.
    RenderWait,
    /// The render call's own drawing when there is no render
    /// thread (`AURORA_RENDER_THREAD=0`): the call time beyond the
    /// packet build and the wait, which its own parts carry.
    RenderInline,
    /// After the render call: capture and photo draws, the window's
    /// first showing (`Render`).
    RenderPost,
    /// `Scene::update_poses`: palette upkeep, the owners gathered,
    /// skeletons rebuilt, foot support (`Poses`).
    PoseSetup,
    /// `Scene::update_poses`: the pose jobs prepared (palettes split
    /// into chunks, editor and studio pose prepared).
    PosePrep,
    /// `Scene::update_poses`: the parallel evaluation on the workers
    /// (wall time on the main thread).
    PoseEval,
    /// `Scene::update_poses`: palettes restored, controllers and
    /// physics state put back, poses published.
    PosePublish,
    /// Network events: received off the channel and classified
    /// (`Events`).
    EventsDrain,
    /// Network events: applied to the world (`Events`).
    EventsApply,
    /// Network follow-up: inventory offers, the trash and cache
    /// polls, received items (`Events`).
    EventsInventory,
    /// Network follow-up: skeleton resets applied (`Events`).
    EventsSkeleton,
    /// The frame's work after its `Tail` lap was taken: the recorder
    /// and summary bookkeeping, the deep profile, monitor and crash
    /// checks of the previous frame, carried into this frame's
    /// `Between` lap (the parts are taken at the frame's end, so this
    /// cost rides the next frame's parts, as its lap time rides the
    /// next frame's `Between` lap).
    AfterTail,
    /// The polls before the `Between` lap: updater, notices,
    /// credentials, render info, media pack, inventory images, outfit
    /// HD and the click check (`Between`).
    BetweenPolls,
    /// Parcel music, wind and thunder on the main thread
    /// (`AgentCamera`).
    AgentAudio,
    /// World sounds placed for the listener: their updates, occlusion
    /// and reverb (part of the sound routing call, inside
    /// `update_sounds`) (`AgentCamera`).
    AgentSounds,
    /// Labelled-object refresh before the interface (`UiPrep`).
    UiPrepLabels,
    /// Map footprints refreshed before the interface, jobs run inline
    /// included (`UiPrep`).
    UiPrepFootprints,
    /// What is under the cursor: the hover pick and its GPU readback
    /// (`Hover`).
    HoverPick,
    /// The wait for the GPU to finish the last frame, inside the
    /// limiter's pacing (`Limiter`); recorded only above a threshold.
    GpuWait,
    /// Movement input and the small updates around it, before the
    /// audio calls (`AgentCamera`).
    AgentInput,
    /// The sound routing before the placement (the interface sound
    /// lists in `update_sounds`) (`AgentCamera`).
    AgentRoute,
}

impl Part {
    pub const ALL: [Part; 115] = [
        Part::Fetched,
        Part::Geometry,
        Part::Decoded,
        Part::TexBump,
        Part::TexVerify,
        Part::TexWalk,
        Part::TexQueue,
        Part::Assets,
        Part::Skin,
        Part::Upload,
        Part::Pages,
        Part::Maintain,
        Part::Diag,
        Part::SyncPrep,
        Part::SyncMaterials,
        Part::SyncLod,
        Part::SyncList,
        Part::SyncPlan,
        Part::SyncMasks,
        Part::SyncMoves,
        Part::SyncFulls,
        Part::SyncArrivals,
        Part::SyncBacklog,
        Part::SyncArrivalsAfter,
        Part::SyncCheck,
        Part::SyncAvatars,
        Part::SyncAnchors,
        Part::SyncFlexibles,
        Part::SyncTables,
        Part::SyncGeomGc,
        Part::SyncAlpha,
        Part::ParamsScreen,
        Part::ParamsEnv,
        Part::ParamsMirror,
        // (the effects run before the ride: execution order, so the
        // trace lays the slices where the work happens)
        Part::ParamsWater,
        Part::ParamsWaterFollow,
        Part::ParamsWaterAdvance,
        Part::ParamsWaterCrash,
        Part::ParamsWaterDrip,
        Part::ParamsWaterUpdate,
        Part::ParamsWaterGround,
        Part::ParamsWaterShelter,
        Part::ParamsWaterShore,
        Part::ParamsWaterBake,
        Part::ParamsWaterSubmit,
        Part::ParamsWaterCollect,
        Part::ParamsWaterBakeWorker,
        Part::ParamsWaterContacts,
        Part::ParamsWaterHeld,
        Part::ParamsWaterScan,
        Part::ParamsWaterRide,
        Part::ParamsPartSources,
        Part::ParamsPartSim,
        Part::ParamsPartList,
        Part::ParamsParticlesTail,
        Part::ParamsLights,
        Part::ParamsProbes,
        Part::ExtrasLoading,
        Part::ExtrasRez,
        Part::ExtrasLodFades,
        Part::ExtrasClouds,
        Part::ExtrasLostTextures,
        Part::ExtrasLines,
        Part::ListsOverlays,
        Part::ListsTerrain,
        Part::ListsAvatars,
        Part::ListsCandidates,
        Part::ListsFaces,
        Part::ListsMerge,
        Part::ListsUsage,
        Part::ListsPreview,
        Part::ListsWeeds,
        // (paused before the HUDs, as measured: the paused path laps
        // the cleared lists first, then the HUDs are rebuilt anyway)
        Part::ListsPaused,
        Part::ListsHuds,
        Part::AgentSetup,
        Part::AgentInput,
        Part::AgentAudio,
        Part::AgentRoute,
        Part::AgentSounds,
        Part::AgentMove,
        Part::AgentMatrices,
        Part::AgentCull,
        Part::AgentStill,
        Part::UiBars,
        Part::UiTags,
        Part::UiOverlays,
        Part::UiChat,
        Part::UiPeople,
        Part::UiInventory,
        Part::UiMenus,
        Part::UiPlaces,
        Part::UiMaps,
        Part::UiPerf,
        Part::UiOptions,
        Part::UiRest,
        Part::UiPass,
        Part::RenderPre,
        Part::RenderPacket,
        Part::RenderWait,
        Part::RenderInline,
        Part::RenderPost,
        Part::PoseSetup,
        Part::PosePrep,
        Part::PoseEval,
        Part::PosePublish,
        Part::EventsDrain,
        Part::EventsApply,
        Part::EventsInventory,
        Part::EventsSkeleton,
        Part::AfterTail,
        Part::BetweenPolls,
        Part::UiPrepLabels,
        Part::UiPrepFootprints,
        Part::HoverPick,
        Part::GpuWait,
    ];

    /// Prefix of the part's key in the summary: its segment.
    fn prefix(self) -> &'static str {
        // the parts appended after `EventsSkeleton` sit in segments
        // their discriminant order does not name
        match self {
            Part::AfterTail | Part::BetweenPolls => return "b_",
            Part::AgentAudio | Part::AgentSounds | Part::AgentInput | Part::AgentRoute => return "a_",
            Part::UiPrepLabels | Part::UiPrepFootprints => return "u_",
            Part::HoverPick => return "h_",
            Part::GpuWait => return "m_",
            _ => {}
        }
        match self as usize {
            i if i < Part::ParamsScreen as usize => "s_",
            i if i < Part::ExtrasLoading as usize => "p_",
            i if i < Part::ListsOverlays as usize => "e_",
            i if i < Part::AgentSetup as usize => "l_",
            i if i < Part::UiBars as usize => "a_",
            i if i < Part::RenderPre as usize => "u_",
            // `m_` (main thread), not `r_`: the render thread's own
            // `post` phase already prints as `r_post` in the summary
            i if i < Part::PoseSetup as usize => "m_",
            i if i < Part::EventsDrain as usize => "v_",
            _ => "n_",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Part::Fetched => "fetched",
            Part::Geometry => "geometry",
            Part::Decoded => "decoded",
            Part::TexBump => "tex_bump",
            Part::TexVerify => "tex_verify",
            Part::TexWalk => "tex_walk",
            Part::TexQueue => "tex_queue",
            Part::Assets => "assets",
            Part::Skin => "skin",
            Part::Upload => "upload",
            Part::Pages => "pages",
            Part::Maintain => "maintain",
            Part::Diag => "diag",
            Part::SyncPrep => "sync_prep",
            Part::SyncMaterials => "sync_materials",
            Part::SyncLod => "sync_lod",
            Part::SyncList => "sync_list",
            Part::SyncPlan => "sync_plan",
            Part::SyncMasks => "sync_masks",
            Part::SyncMoves => "sync_moves",
            Part::SyncFulls => "sync_fulls",
            Part::SyncArrivals => "sync_arrivals",
            Part::SyncBacklog => "sync_backlog",
            Part::SyncArrivalsAfter => "sync_arrivals_after",
            Part::SyncCheck => "sync_check",
            Part::SyncAvatars => "sync_avatars",
            Part::SyncAnchors => "sync_anchors",
            Part::SyncFlexibles => "sync_flexibles",
            Part::SyncTables => "sync_tables",
            Part::SyncGeomGc => "sync_geom_gc",
            Part::SyncAlpha => "sync_alpha",
            Part::ParamsScreen => "screen",
            Part::ParamsEnv => "env",
            Part::ParamsMirror => "mirror",
            Part::ParamsWater => "water",
            Part::ParamsWaterScan => "water_scan",
            Part::ParamsWaterRide => "water_ride",
            Part::ParamsWaterFollow => "water_follow",
            Part::ParamsWaterAdvance => "water_advance",
            Part::ParamsWaterCrash => "water_crash",
            Part::ParamsWaterDrip => "water_drip",
            Part::ParamsWaterGround => "water_ground",
            Part::ParamsWaterShelter => "water_shelter",
            Part::ParamsWaterShore => "water_shore",
            Part::ParamsWaterBake => "water_bake",
            Part::ParamsWaterSubmit => "water_submit",
            Part::ParamsWaterCollect => "water_collect",
            Part::ParamsWaterBakeWorker => "water_bake_worker",
            Part::ParamsWaterContacts => "water_contacts",
            Part::ParamsWaterUpdate => "water_update",
            Part::ParamsWaterHeld => "water_held",
            Part::ParamsPartSources => "part_sources",
            Part::ParamsPartSim => "part_sim",
            Part::ParamsPartList => "part_list",
            Part::ParamsParticlesTail => "part_tail",
            Part::ParamsLights => "lights",
            Part::ParamsProbes => "probes",
            Part::ExtrasLoading => "loading",
            Part::ExtrasRez => "rez",
            Part::ExtrasLodFades => "lod_fades",
            Part::ExtrasClouds => "clouds",
            Part::ExtrasLostTextures => "lost_textures",
            Part::ExtrasLines => "lines",
            Part::ListsOverlays => "overlays",
            Part::ListsTerrain => "terrain",
            Part::ListsAvatars => "avatars",
            Part::ListsCandidates => "candidates",
            Part::ListsFaces => "faces",
            Part::ListsMerge => "merge",
            Part::ListsUsage => "usage",
            Part::ListsPreview => "preview",
            Part::ListsWeeds => "weeds",
            Part::ListsHuds => "huds",
            Part::ListsPaused => "paused",
            Part::AgentSetup => "setup",
            Part::AgentMove => "move",
            Part::AgentMatrices => "matrices",
            Part::AgentCull => "cull",
            Part::AgentStill => "still",
            Part::UiBars => "bars",
            Part::UiTags => "tags",
            Part::UiOverlays => "overlays",
            Part::UiChat => "chat",
            Part::UiPeople => "people",
            Part::UiInventory => "inventory",
            Part::UiMenus => "menus",
            Part::UiPlaces => "places",
            Part::UiMaps => "maps",
            Part::UiPerf => "perf",
            Part::UiOptions => "options",
            Part::UiRest => "rest",
            Part::UiPass => "pass",
            Part::RenderPre => "pre",
            Part::RenderPacket => "packet",
            Part::RenderWait => "wait",
            Part::RenderInline => "inline",
            Part::RenderPost => "post",
            Part::PoseSetup => "pose_setup",
            Part::PosePrep => "pose_prep",
            Part::PoseEval => "pose_eval",
            Part::PosePublish => "pose_publish",
            Part::EventsDrain => "drain",
            Part::EventsApply => "apply",
            Part::EventsInventory => "inventory",
            Part::EventsSkeleton => "skeleton",
            Part::AfterTail => "after_tail",
            Part::BetweenPolls => "polls",
            Part::AgentAudio => "audio",
            Part::AgentSounds => "sounds",
            Part::UiPrepLabels => "prep_labels",
            Part::UiPrepFootprints => "prep_footprints",
            Part::HoverPick => "hover_pick",
            Part::GpuWait => "gpu_wait",
            Part::AgentInput => "input",
            Part::AgentRoute => "route",
        }
    }
}

impl Part {
    /// Key with its segment prefix (`s_`, `p_`, `u_`): the profile
    /// timeline's name for the part.
    pub(crate) fn trace_name(self) -> &'static str {
        match self {
            Part::Fetched => "s_fetched",
            Part::Geometry => "s_geometry",
            Part::Decoded => "s_decoded",
            Part::TexBump => "s_tex_bump",
            Part::TexVerify => "s_tex_verify",
            Part::TexWalk => "s_tex_walk",
            Part::TexQueue => "s_tex_queue",
            Part::Assets => "s_assets",
            Part::Skin => "s_skin",
            Part::Upload => "s_upload",
            Part::Pages => "s_pages",
            Part::Maintain => "s_maintain",
            Part::Diag => "s_diag",
            Part::SyncPrep => "s_sync_prep",
            Part::SyncMaterials => "s_sync_materials",
            Part::SyncLod => "s_sync_lod",
            Part::SyncList => "s_sync_list",
            Part::SyncPlan => "s_sync_plan",
            Part::SyncMasks => "s_sync_masks",
            Part::SyncMoves => "s_sync_moves",
            Part::SyncFulls => "s_sync_fulls",
            Part::SyncArrivals => "s_sync_arrivals",
            Part::SyncBacklog => "s_sync_backlog",
            Part::SyncArrivalsAfter => "s_sync_arrivals_after",
            Part::SyncCheck => "s_sync_check",
            Part::SyncAvatars => "s_sync_avatars",
            Part::SyncAnchors => "s_sync_anchors",
            Part::SyncFlexibles => "s_sync_flexibles",
            Part::SyncTables => "s_sync_tables",
            Part::SyncGeomGc => "s_sync_geom_gc",
            Part::SyncAlpha => "s_sync_alpha",
            Part::ParamsScreen => "p_screen",
            Part::ParamsEnv => "p_env",
            Part::ParamsMirror => "p_mirror",
            Part::ParamsWater => "p_water",
            Part::ParamsWaterScan => "p_water_scan",
            Part::ParamsWaterRide => "p_water_ride",
            Part::ParamsWaterFollow => "p_water_follow",
            Part::ParamsWaterAdvance => "p_water_advance",
            Part::ParamsWaterCrash => "p_water_crash",
            Part::ParamsWaterDrip => "p_water_drip",
            Part::ParamsWaterGround => "p_water_ground",
            Part::ParamsWaterShelter => "p_water_shelter",
            Part::ParamsWaterShore => "p_water_shore",
            Part::ParamsWaterBake => "p_water_bake",
            Part::ParamsWaterSubmit => "p_water_submit",
            Part::ParamsWaterCollect => "p_water_collect",
            Part::ParamsWaterBakeWorker => "p_water_bake_worker",
            Part::ParamsWaterContacts => "p_water_contacts",
            Part::ParamsWaterUpdate => "p_water_update",
            Part::ParamsWaterHeld => "p_water_held",
            Part::ParamsPartSources => "p_part_sources",
            Part::ParamsPartSim => "p_part_sim",
            Part::ParamsPartList => "p_part_list",
            Part::ParamsParticlesTail => "p_part_tail",
            Part::ParamsLights => "p_lights",
            Part::ParamsProbes => "p_probes",
            Part::ExtrasLoading => "e_loading",
            Part::ExtrasRez => "e_rez",
            Part::ExtrasLodFades => "e_lod_fades",
            Part::ExtrasClouds => "e_clouds",
            Part::ExtrasLostTextures => "e_lost_textures",
            Part::ExtrasLines => "e_lines",
            Part::ListsOverlays => "l_overlays",
            Part::ListsTerrain => "l_terrain",
            Part::ListsAvatars => "l_avatars",
            Part::ListsCandidates => "l_candidates",
            Part::ListsFaces => "l_faces",
            Part::ListsMerge => "l_merge",
            Part::ListsUsage => "l_usage",
            Part::ListsPreview => "l_preview",
            Part::ListsWeeds => "l_weeds",
            Part::ListsHuds => "l_huds",
            Part::ListsPaused => "l_paused",
            Part::AgentSetup => "a_setup",
            Part::AgentMove => "a_move",
            Part::AgentMatrices => "a_matrices",
            Part::AgentCull => "a_cull",
            Part::AgentStill => "a_still",
            Part::UiBars => "u_bars",
            Part::UiTags => "u_tags",
            Part::UiOverlays => "u_overlays",
            Part::UiChat => "u_chat",
            Part::UiPeople => "u_people",
            Part::UiInventory => "u_inventory",
            Part::UiMenus => "u_menus",
            Part::UiPlaces => "u_places",
            Part::UiMaps => "u_maps",
            Part::UiPerf => "u_perf",
            Part::UiOptions => "u_options",
            Part::UiRest => "u_rest",
            Part::UiPass => "u_pass",
            Part::RenderPre => "m_pre",
            Part::RenderPacket => "m_packet",
            Part::RenderWait => "m_wait",
            Part::RenderInline => "m_inline",
            Part::RenderPost => "m_post",
            Part::PoseSetup => "v_pose_setup",
            Part::PosePrep => "v_pose_prep",
            Part::PoseEval => "v_pose_eval",
            Part::PosePublish => "v_pose_publish",
            Part::EventsDrain => "n_drain",
            Part::EventsApply => "n_apply",
            Part::EventsInventory => "n_inventory",
            Part::EventsSkeleton => "n_skeleton",
            Part::AfterTail => "b_after_tail",
            Part::BetweenPolls => "b_polls",
            Part::AgentAudio => "a_audio",
            Part::AgentSounds => "a_sounds",
            Part::UiPrepLabels => "u_prep_labels",
            Part::UiPrepFootprints => "u_prep_footprints",
            Part::HoverPick => "h_hover_pick",
            Part::GpuWait => "m_gpu_wait",
            Part::AgentInput => "a_input",
            Part::AgentRoute => "a_route",
        }
    }

    /// The lap this part is spent in (the timeline nests it there).
    pub(crate) fn parent_lap(self) -> Lap {
        match self {
            Part::Fetched | Part::Geometry | Part::Decoded => Lap::Results,
            Part::TexBump
            | Part::TexVerify
            | Part::TexWalk
            | Part::TexQueue
            | Part::Assets
            | Part::Skin
            | Part::Upload
            | Part::Pages
            | Part::Maintain
            | Part::Diag => Lap::Stream,
            Part::SyncPrep
            | Part::SyncMaterials
            | Part::SyncLod
            | Part::SyncList
            | Part::SyncPlan
            | Part::SyncMasks
            | Part::SyncMoves
            | Part::SyncFulls
            | Part::SyncArrivals
            | Part::SyncBacklog
            | Part::SyncArrivalsAfter
            | Part::SyncCheck
            | Part::SyncAvatars
            | Part::SyncAnchors
            | Part::SyncFlexibles
            | Part::SyncTables
            | Part::SyncGeomGc
            | Part::SyncAlpha => Lap::Sync,
            Part::ParamsScreen
            | Part::ParamsEnv
            | Part::ParamsMirror
            | Part::ParamsWater
            | Part::ParamsWaterScan
            | Part::ParamsWaterRide
            | Part::ParamsWaterFollow
            | Part::ParamsWaterAdvance
            | Part::ParamsWaterCrash
            | Part::ParamsWaterDrip
            | Part::ParamsWaterGround
            | Part::ParamsWaterShelter
            | Part::ParamsWaterShore
            | Part::ParamsWaterBake
            | Part::ParamsWaterSubmit
            | Part::ParamsWaterCollect
            | Part::ParamsWaterBakeWorker
            | Part::ParamsWaterContacts
            | Part::ParamsWaterUpdate
            | Part::ParamsWaterHeld
            | Part::ParamsPartSources
            | Part::ParamsPartSim
            | Part::ParamsPartList
            | Part::ParamsParticlesTail
            | Part::ParamsLights
            | Part::ParamsProbes => Lap::Params,
            Part::ExtrasLoading
            | Part::ExtrasRez
            | Part::ExtrasLodFades
            | Part::ExtrasClouds
            | Part::ExtrasLostTextures
            | Part::ExtrasLines => Lap::Extras,
            Part::ListsOverlays
            | Part::ListsTerrain
            | Part::ListsAvatars
            | Part::ListsCandidates
            | Part::ListsFaces
            | Part::ListsMerge
            | Part::ListsUsage
            | Part::ListsPreview
            | Part::ListsWeeds
            | Part::ListsHuds
            | Part::ListsPaused => Lap::Lists,
            Part::AgentSetup | Part::AgentMove | Part::AgentMatrices | Part::AgentCull | Part::AgentStill => Lap::AgentCamera,
            Part::UiBars
            | Part::UiTags
            | Part::UiOverlays
            | Part::UiChat
            | Part::UiPeople
            | Part::UiInventory
            | Part::UiMenus
            | Part::UiPlaces
            | Part::UiMaps
            | Part::UiPerf
            | Part::UiOptions
            | Part::UiRest
            | Part::UiPass => Lap::Ui,
            Part::RenderPre | Part::RenderPacket | Part::RenderWait | Part::RenderInline | Part::RenderPost => Lap::Render,
            Part::PoseSetup | Part::PosePrep | Part::PoseEval | Part::PosePublish => Lap::Poses,
            Part::EventsDrain | Part::EventsApply | Part::EventsInventory | Part::EventsSkeleton => Lap::Events,
            Part::AfterTail | Part::BetweenPolls => Lap::Between,
            Part::AgentAudio | Part::AgentSounds | Part::AgentInput | Part::AgentRoute => Lap::AgentCamera,
            Part::UiPrepLabels | Part::UiPrepFootprints => Lap::UiPrep,
            Part::HoverPick => Lap::Hover,
            Part::GpuWait => Lap::Limiter,
        }
    }

    /// Another thread's elapsed time, reported as a duration total
    /// on this frame (the bake worker's): the trace labels it
    /// aggregated instead of laying it as main-thread time, and it
    /// does not consume the collecting lap's time.
    pub(crate) fn aggregated(self) -> bool {
        matches!(self, Part::ParamsWaterBakeWorker)
    }

    /// Main-thread time measured as accumulated totals over a loop
    /// whose iterations interleave (the sync plan loop's moves and
    /// full syncs per object, the network pump's per-event drain,
    /// apply and inventory times, the results queue's fetched,
    /// geometry and decoded batches): the totals are real lap
    /// time, so they still consume the lap, but no running order
    /// exists to lay them as sequential slices. The trace puts
    /// them on the aggregated lane as totals.
    pub(crate) fn interleaved(self) -> bool {
        matches!(
            self,
            Part::SyncMoves
                | Part::SyncFulls
                | Part::EventsDrain
                | Part::EventsApply
                | Part::EventsInventory
                | Part::Fetched
                | Part::Geometry
                | Part::Decoded
        )
    }

    /// The part whose slice this one is spent inside, if any: its
    /// measured time is already in that part's, so the trace lays it
    /// inside the parent's slice instead of after it (the summary
    /// keeps the inclusive values).
    pub(crate) fn nested_in(self) -> Option<Part> {
        match self {
            // avatar full syncs are part of the full syncs' time
            Part::SyncAvatars => Some(Part::SyncFulls),
            // pages made on the main thread are part of the uploads'
            // time (the page worker's share is not measured apart)
            Part::Pages => Some(Part::Upload),
            _ => None,
        }
    }
}

const PARTS: usize = Part::ALL.len();

/// Time of each [`Part`] in the current frame (ms), filled by the scene and
/// by the interface and taken by [`FrameProfile::end_frame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts([f32; PARTS]);

// by hand: the standard library stops at arrays of 32
impl Default for Parts {
    fn default() -> Self {
        Parts([0.0; PARTS])
    }
}

impl Parts {
    pub fn add(&mut self, part: Part, ms: f32) {
        self.0[part as usize] += ms;
    }

    /// The time `part` took this frame (ms).
    pub fn ms(&self, part: Part) -> f32 {
        self.0[part as usize]
    }

    /// Add the time since `since` to `part`; returns now (for the next one).
    pub fn lap(&mut self, part: Part, since: Instant) -> Instant {
        let now = Instant::now();
        self.add(part, (now - since).as_secs_f32() * 1000.0);
        now
    }

    /// Add the times of `other`, filled apart for the same frame.
    pub fn merge(&mut self, other: &Parts) {
        add(&mut self.0, &other.0);
    }
}

/// The `thread` segment of the summary: `packet` and `wait_render` on the
/// main thread (inside the `render` lap), `rt_frame` and `rt_idle` on the
/// render thread.
/// `pace`: the frame pacing's sleep before the next frame (pacing.rs);
/// `input`: from the frame's input to its presentation.
const THREAD_KEYS: [&str; 6] = ["packet", "wait_render", "rt_frame", "rt_idle", "pace", "input"];

const LAPS: usize = Lap::ALL.len();
const GPU: usize = GpuElement::ALL.len();
const PHASES: usize = RENDER_PHASES.len();
/// Time covered by one summary line.
const PERIOD: Duration = Duration::from_secs(1);
/// Steps whose longest time over the period reaches this (ms) are listed
/// in the `max:` segment.
const MAX_SHOWN_MS: f32 = 1.0;

/// Scene counts of a frame, summed over the period.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneCounts {
    pub objects: usize,
    pub visible: usize,
    pub synced: usize,
    pub rebuilt: usize,
    pub posed: usize,
    pub blend: usize,
    /// Blended faces with glow: each one splits the blended multi-draw.
    pub blend_glow: usize,
    /// Alpha-pool glow faces: two single draws each.
    pub glow_alpha: usize,
    pub jobs: usize,
    pub geom_pending: usize,
    /// Objects whose full sync waits for a frame with time left.
    pub sync_backlog: usize,
    /// Worn objects placed by the GPU: not visited by the sync.
    pub anchored: usize,
    /// Flexible prims swept again, and simulated with their mesh held.
    pub flexies: usize,
    pub flexies_held: usize,
    /// Objects that move by themselves placed by the GPU from an anchor of
    /// their own (anchors.rs).
    pub movers: usize,
    /// Candidates visited by the last list build, and draws emitted.
    pub list_candidates: usize,
    pub list_draws: usize,
    /// Network events still queued, the oldest applied age (ms), and
    /// the events applied this frame.
    pub net_queue: usize,
    pub net_oldest_ms: usize,
    pub net_processed: usize,
}

/// Sums over the current period.
#[derive(Default)]
struct Period {
    frames: u32,
    /// Laps of the main thread whose core kind was read, those that ended
    /// on an efficiency core, and the frames with at least one of them
    /// (sys_probe/cores.rs).
    core_laps: u32,
    core_laps_efficient: u32,
    core_frames_efficient: u32,
    /// Laps checked against the cores kept for the frame
    /// (sys_probe/cores.rs), and those that ended on one.
    core_reserve_laps: u32,
    core_reserved_laps: u32,
    /// Draw lists culled on the GPU in the last frame (gpu_cull.rs).
    gpu_cull: bool,
    /// Frames drawn by the render thread (last frame).
    threaded: bool,
    /// Main thread and render thread meeting: sums and longest of
    /// [packet, wait_render, rt_frame, rt_idle, pace, input] (ms).
    thread: [f32; THREAD_KEYS.len()],
    thread_max: [f32; THREAD_KEYS.len()],
    journal_bytes: u64,
    /// Video memory work of the frames besides their passes, summed, and
    /// the frames that made the textures' bind group again.
    memory: MemoryWork,
    rebuilds: u32,
    /// The GPU's time outside the passes (gpu_outside.rs).
    outside: GpuOutside,
    /// Frame times (ms), for the 95th percentile and the maximum.
    frame_ms: Vec<f32>,
    laps: [f32; LAPS],
    phases: [f32; PHASES],
    /// Longest time of each step in a single frame.
    laps_max: [f32; LAPS],
    /// Longest time of each step off the processor in a single frame.
    laps_off_max: [f32; LAPS],
    phases_off_max: [f32; PHASES],
    phases_max: [f32; PHASES],
    parts: Parts,
    parts_max: Parts,
    gpu: [f32; GPU],
    /// Depth prepasses alone: single-sample, multisampled.
    gpu_depth: [f32; 2],
    /// The ambient occlusion alone (inside g_effects).
    gpu_ssao: f32,
    /// The contact shadows alone (inside g_effects).
    gpu_contact: f32,
    /// The ray-traced passes alone (inside g_effects; 0 while off).
    gpu_traced: f32,
    /// The volumetric clouds' compute alone (inside g_terrain_sky).
    gpu_clouds: f32,
    /// The far terrain's draws alone (inside g_objects).
    gpu_far: f32,
    far_terrain: (u32, u32, u64),
    gpu_soft: f32,
    /// The bloom levels alone (inside g_post).
    gpu_bloom: f32,
    gpu_fg: f32,
    /// Packets that brought an FG harvest into `gpu_fg`: the sum's
    /// own divisor (a packet with no new harvest adds nothing to
    /// either, unlike the `g_*` elements, which repeat their last
    /// readback).
    gpu_fg_frames: u32,
    /// The rest of g_effects: planar reflections, probe, scene copy, SSR.
    gpu_effects: [f32; 4],
    /// g_weather in parts: shelter map, memories, wet ground, drops, fog,
    /// debris, deep snow's surface.
    gpu_weather: [f32; 7],
    /// g_probe in parts: the probe's shadow map, the radiance face, the
    /// irradiance face, the filtering.
    gpu_probe: [f32; 4],
    /// What the local probes' captures drew: draws, shadow map draws,
    /// triangles; and the captures counted.
    probe_counts: [u64; 3],
    probe_captures: u32,
    gpu_frames: u32,
    /// The frames' whole GPU time, for the GPUs that time a frame but not
    /// its elements (Apple GPUs: renderer.rs `GpuTimer::marks`).
    gpu_total: f32,
    gpu_total_frames: u32,
    /// Parts of the shadows and depth GPU time (`ShadowStats::gpu_ms`).
    gpu_shadow: [f32; 5],
    gpu_shadow_frames: u32,
    /// Shadow casters by cascade: draws, those of the CPU lists, triangles
    /// of the GPU casters, rigged casters and their triangles.
    shadow: [[u64; 3]; 5],
    /// Shadow path of the period's frames (`shadow_cull::path`).
    shadow_path: u32,
    draws: u64,
    blend_triangles: u64,
    /// Frames whose blended faces dropped their invisible fragments before
    /// the lighting.
    blend_early: u32,
    lights: u64,
    probes: u64,
    /// Frames whose fragments walked the lights of their screen tile and
    /// depth only.
    light_tiles: u32,
    calls: u64,
    triangles: u64,
    shadow_draws: u64,
    particles: u64,
    occluded: u64,
    records_bytes: u64,
    palette_bytes: u64,
    cull_bytes: u64,
    vertex_bytes: u64,
    textures: u32,
    /// GPU memory of the textures and the geometry at the end (bytes).
    texture_bytes: u64,
    /// Texture pages and their allocated memory (free layers included).
    texture_pages: u32,
    texture_page_bytes: u64,
    geometry_bytes: u64,
    scene: [u64; 15],
    /// Interface: egui shapes, meshes and vertices, and the most vertices
    /// in a single frame.
    ui: [u64; 3],
    ui_vertices_max: u32,
    /// The interface's windows outside the viewer's (aurora-render's
    /// outside.rs): their draws, the render thread's time on them and the
    /// longest it spent on them after one frame.
    outside_draws: u64,
    outside_ms: f32,
    outside_ms_max: f32,
    /// The named steps of the main thread (`step`), totals.
    steps: Vec<(&'static str, f32)>,
}

/// The windows outside in a summary, when one was drawn: draws per frame
/// of the viewer, the render thread's time on one draw, and the longest it
/// spent on them after one frame (ms).
fn outside_text(draws: u64, ms: f32, ms_max: f32, frames: f32) -> String {
    if draws == 0 {
        return String::new();
    }
    format!(
        " out_draws={:.2} out_ms={:.3} out_ms_max={:.2}",
        draws as f32 / frames,
        ms / draws as f32,
        ms_max
    )
}

pub struct FrameProfile {
    enabled: bool,
    /// Measured without a log line: the resource monitor is open and
    /// reads [`FrameProfile::averages`].
    live: bool,
    /// Averages per frame of the last period measured.
    averages: Option<Averages>,
    last: Option<Instant>,
    /// Laps of the frame being measured (ms).
    frame: [f32; LAPS],
    /// Cycles the thread ran in each lap of the frame being measured.
    frame_cycles: [u64; LAPS],
    last_cycles: u64,
    started: Option<Instant>,
    period: Period,
    /// Summaries written so far.
    periods: u64,
    /// Settings line last logged (logged again when they change).
    settings: String,
    /// Added to the summary lines: the variant an A/B run was on during
    /// the line's second (`xmode=`).
    mark: &'static str,
    /// The frames that follow a click on the world (`click frames`).
    click: Option<ClickFrames>,
    /// The last period's median frame (ms), what a `slow frame` is
    /// measured against.
    median: Option<f32>,
    /// `slow frame` lines written this period.
    slow_logged: u32,
    /// Laps of the frame whose core kind was read (bit `Lap as usize`),
    /// on a hybrid processor (sys_probe/cores.rs).
    frame_sampled: u32,
    /// Those of them that ended on an efficiency core.
    frame_efficient: u32,
    /// Laps of the frame checked against the cores kept for the frame
    /// (sys_probe/cores.rs), and those that ended off them.
    frame_reserve_sampled: u32,
    frame_off_reserved: u32,
    /// The profile timeline's ring (`AURORA_PROFILE_TRACE`, Dev Toolbox
    /// P7), while it records; the frames' first lap boundary.
    trace: Option<crate::profile_trace::Recorder>,
    frame_began: Option<Instant>,
    /// This frame's per-item marks (`AURORA_PROFILE_EXTRA`), handed
    /// over by the app before the frame ends.
    frame_extras: Vec<(Instant, String, f32)>,
    /// Where a dump goes (the env path; none is the timestamped
    /// default in the logs folder).
    trace_path: Option<std::path::PathBuf>,
    trace_dumped: bool,
    /// The dump's worker thread, while it builds the JSON and writes
    /// it off the main thread; its result is (frames, path). The exit
    /// dump joins it at once (a detached thread can be cut mid-write
    /// at exit); a manual dump is collected by `take_finished_trace`
    /// so the toggle can show where the trace went.
    trace_writer: Option<
        std::thread::JoinHandle<(
            u64,
            Result<(usize, std::path::PathBuf), String>,
            Option<crate::profile_trace::Recorder>,
        )>,
    >,
    /// Writers left detached at an exit bound, still tracked: their
    /// results settle like the current writer's once they finish,
    /// and a later join attempt can still join them. A detached
    /// writer whose handle dropped would be lost untracked.
    trace_detached_writers: Vec<
        std::thread::JoinHandle<(
            u64,
            Result<(usize, std::path::PathBuf), String>,
            Option<crate::profile_trace::Recorder>,
        )>,
    >,
    /// Finished dumps whose results the frame-end poll has not shown
    /// yet, oldest first: starting a new dump queues a finished
    /// dump's result here instead of consuming it. A failed write's
    /// recorder rides along, back into `trace_snapshot` on poll.
    /// The flag says the entry's retry state (kept recording kept,
    /// success superseding) has already been applied, so a new dump
    /// or the exit dump can settle the state in order without
    /// consuming the result the poll has yet to show.
    trace_results: std::collections::VecDeque<(
        u64,
        Result<(usize, std::path::PathBuf), String>,
        Option<crate::profile_trace::Recorder>,
        bool,
    )>,
    /// Capture sequence: each capture stamps its dump outcomes
    /// with its number, and a retry of a kept capture reuses it. A
    /// writer left detached at the exit bound can finish after a
    /// newer capture's outcome already settled the retry state;
    /// only an outcome of a capture at least as new as everything
    /// settled may replace or clear `trace_snapshot`, so neither
    /// the older writer's late success nor its retry can discard
    /// the newer capture's retry.
    trace_dump_seq: u64,
    trace_settled_seq: u64,
    /// The sequence of the capture `trace_snapshot` keeps (0 when it
    /// keeps none): a retry dump reuses it, so the retry's outcome
    /// settles as that capture's, not as a newer capture's.
    trace_snapshot_seq: u64,
    /// A recording whose write failed, kept whole for a retry (the
    /// next dump, manual or at exit, writes it instead of refusing
    /// "not recording"). A new recording supersedes it.
    trace_snapshot: Option<crate::profile_trace::Recorder>,
    /// The exit dump's shared deadline, fixed by the first call during one
    /// exit so a second call (the quit frame, then shutdown) waits only for
    /// what is left of it.
    exit_deadline: Option<Instant>,
    /// Where a default-path dump goes: tests point it at a temporary folder
    /// so they never prune the user's own profiles; None is `traces_dir()`.
    trace_default_dir: Option<std::path::PathBuf>,
    /// Login / network milestones observed while no recording was
    /// on (or since the last frame drained them): drained into the
    /// recorder at the next recorded frame or dump, so turning the
    /// timeline on after a failed arrival still exports its login.
    /// Bounded (the recorder's cap), oldest dropped first; a
    /// milestone is a handful per arrival, so always queuing them
    /// costs nothing measurable without a recording.
    net_pending: std::collections::VecDeque<(Instant, String, String)>,
    /// Milestones dropped from the front of `net_pending` at its
    /// bound, handed to the next recording so its lane can mark the
    /// older entries as truncated rather than absent.
    net_pending_evicted: u64,
    /// Which firsts of the current arrival the timeline has
    /// reported (see `profile_trace::NetArrivalSeen`).
    net_seen: crate::profile_trace::NetArrivalSeen,
}

// (the laps of a frame are bits of a u32)
const _: () = assert!(LAPS <= 32);

/// AURORA_PROFILE: the frames from a click on the world to a few frames
/// after it is answered, one line for them all, so that a spike in the
/// frame graph at each click names its side (main thread step, render
/// thread, GPU element). The GPU times come back two or three frames
/// late: the line covers them.
struct ClickFrames {
    frames: Vec<String>,
}

/// Frames a click trace covers: the press, the two or three frames of the
/// pick, the click run again, and the GPU times of those frames.
const CLICK_FRAMES: usize = 9;

impl Default for FrameProfile {
    fn default() -> Self {
        let mut profile = FrameProfile::new(std::env::var_os("AURORA_PROFILE").is_some());
        if let Some(path) = trace_path_from_env() {
            profile.trace_path = Some(path);
            profile.set_trace(true);
        }
        profile
    }
}

/// `AURORA_PROFILE_TRACE_SECONDS`: the timeline ring's length in
/// seconds (default 20; the recorder clamps it to 1..=3600).
fn trace_window_from_env() -> u64 {
    std::env::var("AURORA_PROFILE_TRACE_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20)
}

/// `AURORA_PROFILE_TRACE_EVENTS`: the timeline ring's cap in exported
/// events, beside its length in seconds (default
/// `profile_trace::EVENT_CAP`; the recorder clamps it).
fn trace_events_from_env() -> u64 {
    std::env::var("AURORA_PROFILE_TRACE_EVENTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(crate::profile_trace::EVENT_CAP)
}

/// `AURORA_PROFILE_TRACE`: a file path, or `1` for `aurora-trace.json` in
/// the logs folder.
fn trace_path_from_env() -> Option<std::path::PathBuf> {
    let value = std::env::var_os("AURORA_PROFILE_TRACE")?;
    if value.is_empty() || value == "1" {
        Some(crate::logging::logs_dir().join("aurora-trace.json"))
    } else {
        Some(std::path::PathBuf::from(value))
    }
}

/// The folder holding the viewer's own timestamped traces: a
/// reserved name in the logs folder, so pruning them (which scans
/// only this folder) can never delete an explicit capture that was
/// given a generated-looking name elsewhere.
pub(crate) fn traces_dir() -> std::path::PathBuf {
    crate::logging::logs_dir().join("profiles")
}

/// The default dump path: a timestamped file in the profiles
/// folder, so a dump never overwrites an earlier profile. Two
/// dumps in the same second take a `-2`, `-3`, ... suffix.
fn default_trace_path_in(dir: &std::path::Path, stamp: &str) -> std::path::PathBuf {
    let mut path = dir.join(format!("aurora-trace-{stamp}.json.gz"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("aurora-trace-{stamp}-{n}.json.gz"));
        n += 1;
    }
    path
}

/// Where a dump goes, and whether it is the default path (the only one
/// that opens its folder afterwards): an explicit env path is exact;
/// with none, the timestamped default in `dir` (the profiles folder).
fn resolve_trace_path(explicit: Option<&std::path::Path>, dir: &std::path::Path, stamp: &str) -> (std::path::PathBuf, bool) {
    match explicit {
        Some(path) => (path.to_path_buf(), false),
        None => (default_trace_path_in(dir, stamp), true),
    }
}

/// Timestamped traces kept in the profiles folder; older ones are
/// deleted after a default-path dump, so profiles do not fill it.
/// The just-written trace counts toward the ten and is always kept,
/// even when its stamp sorts older than the cutoff (a clock move,
/// or a long write under a stamp taken at dump start): the ten kept
/// can then differ from the ten newest names by that trace.
const DEFAULT_TRACES_KEPT: usize = 10;

/// How long the exit dump may wait for its writer before shutdown
/// continues without it (a normal JSON write takes well under a
/// second; this bound only bites on a stopped filesystem).
const EXIT_DUMP_WAIT: Duration = Duration::from_secs(10);

/// The sort key of a generated trace name (`aurora-trace-<stamp>.json`
/// or `.json.gz`, stamp `YYYY-MM-DD_HHMMSS` with an optional `-n`
/// same-second suffix): (stamp, suffix). Anything else — a user's own
/// `aurora-trace-notes.json`, the fixed env name — is never pruned.
fn generated_trace_key(name: &str) -> Option<(String, u64)> {
    let stem = name
        .strip_suffix(".json.gz")
        .or_else(|| name.strip_suffix(".json"))?
        .strip_prefix("aurora-trace-")?;
    let (stamp, suffix) = match stem.rsplit_once('-') {
        Some((stamp, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && stamp.len() == 17 => (stamp, n.parse().ok()?),
        _ => (stem, 0),
    };
    let valid = stamp.len() == 17
        && stamp.as_bytes()[4] == b'-'
        && stamp.as_bytes()[7] == b'-'
        && stamp.as_bytes()[10] == b'_'
        && stamp
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7 | 10) || b.is_ascii_digit());
    valid.then_some((stamp.to_owned(), suffix))
}

/// Deletes all but the newest `keep` generated traces in `dir`
/// (newest first by (stamp, same-second suffix); other files, and
/// `protect` (the trace just written, whose name can sort old if the
/// clock moved), are left alone. Returns how many were deleted.
fn prune_old_traces(dir: &std::path::Path, keep: usize, protect: Option<&std::path::Path>) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let protect_name = protect.and_then(|path| path.file_name());
    // the protected trace counts toward the limit: `keep` traces in
    // the folder in all, not `keep` besides the one just written
    let keep = if protect_name.is_some() { keep.saturating_sub(1) } else { keep };
    let mut names: Vec<((String, u64), std::ffi::OsString)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name())
        .filter(|name| protect_name.as_ref().is_none_or(|keep_name| keep_name != name))
        .filter_map(|name| {
            let key = name.to_str().and_then(generated_trace_key)?;
            Some((key, name))
        })
        .collect();
    names.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let mut deleted = 0;
    for (_, name) in names.into_iter().skip(keep) {
        match std::fs::remove_file(dir.join(&name)) {
            Ok(()) => deleted += 1,
            Err(e) => log::warn!("profile trace: cannot delete old trace {}: {e}", name.to_string_lossy()),
        }
    }
    deleted
}

/// Writes the trace JSON to `tmp`, gzipped at fast compression when
/// `gzip` (the `.json.gz` names; Perfetto opens them directly).
fn write_trace_json(tmp: &std::path::Path, rec: &crate::profile_trace::Recorder, gzip: bool) -> std::io::Result<()> {
    // streamed through a buffer: the JSON is never held whole; the
    // final flush is checked either way, so a filesystem rejecting
    // the last bytes fails the write instead of publishing a
    // truncated trace (a BufWriter's drop ignores flush errors)
    let file = std::io::BufWriter::new(std::fs::File::create(tmp)?);
    if gzip {
        let mut z = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        rec.write_to(&mut z)?;
        let mut file = z.finish()?;
        file.flush()?;
    } else {
        let mut file = file;
        rec.write_to(&mut file)?;
        file.flush()?;
    }
    Ok(())
}

/// Build the trace JSON and write it to `path` (creating its folder).
/// Runs on the dump worker thread (interactive toggle and exit
/// alike); the error is the message to log, never a panic. The JSON
/// goes to a sibling temp file first, so a cut write never leaves
/// truncated JSON at `path`; with `no_replace` (the default path) the
/// temp file is hard-linked into place, failing instead of
/// overwriting a trace another viewer wrote in the same second.
/// Returns the path actually written.
/// Each writer's temp file is its own: a dump detached at the exit
/// bound can still be writing while the next dump starts, and the
/// two must not truncate one another's temp file.
static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write_trace_file(
    rec: &crate::profile_trace::Recorder,
    path: &std::path::Path,
    frames: usize,
    no_replace: bool,
) -> Result<std::path::PathBuf, String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(format!("creating {}: {e}", parent.display()));
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = path.with_file_name(tmp_name);
    // a final name ending in .gz is written gzipped (Perfetto opens
    // .json.gz directly); a plain .json name stays plain JSON: the
    // default names are .json.gz, an explicit env path is as given
    let written = write_trace_json(&tmp, rec, path.extension().is_some_and(|e| e == "gz"));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {e}", path.display()));
    }
    let committed = if no_replace {
        std::fs::hard_link(&tmp, path)
    } else {
        std::fs::rename(&tmp, path)
    };
    let _ = std::fs::remove_file(&tmp);
    committed.map_err(|e| {
        if no_replace && e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{} already exists (another viewer dumped in the same second)", path.display())
        } else {
            format!("writing {}: {e}", path.display())
        }
    })?;
    log::info!("profile trace: wrote {frames} frames to {}", path.display());
    Ok(path.to_path_buf())
}

impl FrameProfile {
    pub fn new(enabled: bool) -> Self {
        // the named steps follow the summaries; a profile turned off and on
        // again (Dev Toolbox P6) starts without the steps of the frames in
        // between
        COLLECTING.store(enabled, std::sync::atomic::Ordering::Relaxed);
        STEPS.with_borrow_mut(Vec::clear);
        Self::blank(enabled)
    }

    /// Like [`Self::new`] without forgetting the named steps gathered
    /// so far in the frame being measured: a replacement profile
    /// whose recording carries over (Dev Toolbox P6 during P7) keeps
    /// the steps the frame already took.
    pub(crate) fn new_keep_steps(enabled: bool) -> Self {
        COLLECTING.store(enabled, std::sync::atomic::Ordering::Relaxed);
        Self::blank(enabled)
    }

    fn blank(enabled: bool) -> Self {
        FrameProfile {
            enabled,
            live: false,
            averages: None,
            last: None,
            frame: [0.0; LAPS],
            frame_cycles: [0; LAPS],
            last_cycles: 0,
            started: None,
            period: Period::default(),
            periods: 0,
            settings: String::new(),
            mark: "",
            click: None,
            median: None,
            slow_logged: 0,
            frame_sampled: 0,
            frame_efficient: 0,
            frame_reserve_sampled: 0,
            frame_off_reserved: 0,
            trace: None,
            frame_began: None,
            frame_extras: Vec::new(),
            trace_path: None,
            trace_dumped: false,
            trace_writer: None,
            trace_detached_writers: Vec::new(),
            trace_results: std::collections::VecDeque::new(),
            trace_dump_seq: 0,
            trace_settled_seq: 0,
            trace_snapshot_seq: 0,
            trace_snapshot: None,
            exit_deadline: None,
            trace_default_dir: None,
            net_pending: std::collections::VecDeque::new(),
            net_pending_evicted: 0,
            net_seen: crate::profile_trace::NetArrivalSeen::default(),
        }
    }

    /// A click on the world asked for the depth under the cursor: the
    /// frames from this one on are written in a `click frames` line. A
    /// click during a trace starts it again.
    pub fn trace_click(&mut self) {
        if self.enabled {
            self.click = Some(ClickFrames { frames: Vec::new() });
        }
    }

    /// The variant the next summary lines are measured on (` | xmode=…`,
    /// or nothing).
    pub fn set_mark(&mut self, mark: &'static str) {
        self.mark = mark;
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Whether the profile timeline is recording (`AURORA_PROFILE_TRACE`
    /// or Dev Toolbox P7).
    pub fn trace_on(&self) -> bool {
        self.trace.is_some()
    }

    /// Identify the active recorder even before it has a timeline origin.
    pub(crate) fn recording_id(&self) -> Option<u64> {
        self.trace.as_ref().map(crate::profile_trace::Recorder::id)
    }

    /// The cheap version of the snapshot `live_data` would lay now
    /// (`None` while not recording): the profile viewer compares it
    /// before laying, so an idle recording costs a counter read, not
    /// a full layout of the window, every refresh.
    pub fn live_version(&self) -> Option<crate::profile_trace::LiveVersion> {
        self.trace.as_ref().and_then(|rec| rec.live_version())
    }

    /// Clone the retained samples of the newest `window_us` for the
    /// profile viewer to lay off the frame thread (in the floater,
    /// laying the clone inline is the fallback if its worker ever
    /// stops answering).
    pub fn live_data(&self, window_us: u64) -> Option<crate::profile_trace::LiveData> {
        self.trace.as_ref().and_then(|rec| rec.live_data(window_us))
    }

    /// A recording whose write failed is kept for a retry (the next
    /// dump, by toggle or at exit, writes it).
    pub fn trace_snapshot_pending(&self) -> bool {
        self.trace_snapshot.is_some()
    }

    /// This frame's per-item marks (`AURORA_PROFILE_EXTRA`), timed by
    /// the scene and already cut to the costliest few: object syncs by
    /// their formatted name, avatar poses by owner (named here, for
    /// the retained entries only, by the first 8 of the id). They ride
    /// the trace as instant markers on the main lane.
    pub fn note_extras(&mut self, syncs: Vec<(Instant, String, f32)>, poses: Vec<(Instant, uuid::Uuid, f32)>) {
        // trace-only marks: dropped while no recording is on, so a
        // stopped stretch cannot pile them up undrained
        if self.trace.is_none() {
            return;
        }
        self.frame_extras.extend(syncs);
        self.frame_extras.extend(poses.into_iter().map(|(at, owner, ms)| {
            let short: String = owner.simple().to_string().chars().take(8).collect();
            (at, format!("pose {short}"), ms)
        }));
    }

    /// Reports the GPU's name and frame generation for the trace
    /// header marker (called per frame while recording; ignored when
    /// recording is off).
    pub fn set_trace_header(&mut self, gpu: &str, frame_generation: bool) {
        if let Some(rec) = &mut self.trace {
            rec.set_header(gpu, frame_generation);
        }
    }

    /// An instant mark in the trace (a teleport starting, a settings
    /// change); ignored while not recording.
    pub fn note_mark(&mut self, name: &str, detail: &str) {
        if let Some(rec) = &mut self.trace {
            rec.record_mark(name, detail);
        }
    }

    /// A login / network milestone for the timeline's
    /// `login / network` lane, queued whether or not a recording is
    /// on: the queue is bounded and drained into the next recording
    /// (see `net_pending`), so a login that happened before P7 was
    /// switched on is still in the trace dumped after it fails.
    pub fn note_network(&mut self, name: &str, detail: &str) {
        self.note_network_at(Instant::now(), name, detail);
    }

    fn note_network_at(&mut self, at: Instant, name: &str, detail: &str) {
        if self.net_pending.len() >= crate::profile_trace::NET_MILESTONE_CAP {
            self.net_pending.pop_front();
            self.net_pending_evicted = self.net_pending_evicted.saturating_add(1);
        }
        self.net_pending.push_back((at, name.to_string(), detail.to_string()));
    }

    /// The milestone a network event earns (`profile_trace` maps
    /// them), queued like [`Self::note_network`]. Called for every
    /// event the app receives: the mapping is a match, and only the
    /// firsts of an arrival queue anything.
    pub fn note_network_event(&mut self, ev: &NetEvent) {
        self.note_network_event_at(ev, Instant::now());
    }

    /// [`Self::note_network_event`] at the event's own timestamp
    /// (when the session read it, however long it then waited in
    /// the network queue): the lane shows the arrival's spacing as
    /// it happened, not compressed to when the pump applied it.
    pub fn note_network_event_at(&mut self, ev: &NetEvent, at: Instant) {
        if let Some((name, detail)) = crate::profile_trace::net_milestone_for(ev, &mut self.net_seen) {
            self.note_network_at(at, &name, &detail);
        }
    }

    /// Hand the queued milestones to the live recording. A kept
    /// failed capture awaiting its retry gets none of them: they
    /// were queued after its handoff and belong to the next
    /// recording, not to the older export (whose retry writes it
    /// as it was taken).
    fn drain_net_pending(&mut self) {
        if self.net_pending.is_empty() {
            return;
        }
        let Some(rec) = &mut self.trace else {
            return;
        };
        let pending: Vec<(Instant, String, String)> = self.net_pending.drain(..).collect();
        let dropped = std::mem::take(&mut self.net_pending_evicted);
        rec.record_net_milestones_evicted(dropped);
        rec.record_net_milestones(pending);
    }

    /// A window resize in the trace (its new size); ignored while
    /// not recording.
    /// A window resize worked on since `started`: the mark stands at
    /// the handler's start and its detail carries the rebuild's
    /// duration; ignored while not recording.
    pub fn note_resize_at(&mut self, started: Instant, width: u32, height: u32) {
        if let Some(rec) = &mut self.trace {
            rec.record_resize_at(started, width, height, started.elapsed().as_secs_f32() * 1000.0);
        }
    }

    /// One extra trace header field; ignored while not recording.
    pub fn set_trace_context(&mut self, key: &str, value: &str) {
        if let Some(rec) = &mut self.trace {
            rec.set_context(key, value);
        }
    }

    /// Forget the frame being measured: its start, its lap and cycle
    /// accumulators, the baseline the next lap is timed from, and its
    /// named steps. When the last measuring mode stops, the abandoned
    /// frame would otherwise lend its partial laps to the next frame
    /// measured, and its stale baseline would stretch the next lap
    /// over the whole stopped interval.
    fn abandon_frame(&mut self) {
        self.frame_began = None;
        self.frame_extras.clear();
        self.last = None;
        self.last_cycles = 0;
        self.frame = [0.0; LAPS];
        self.frame_cycles = [0; LAPS];
        self.frame_sampled = 0;
        self.frame_efficient = 0;
        self.frame_reserve_sampled = 0;
        self.frame_off_reserved = 0;
        // the measurement period ends with the abandoned frame too:
        // a retained `started` would stretch the monitor's next FPS
        // over the whole stopped interval
        self.averages = None;
        self.started = None;
        self.period = Period::default();
        STEPS.with_borrow_mut(Vec::clear);
    }

    /// Start or stop recording the timeline. Turning it on also turns
    /// measuring on (without the log summaries, unless they already run);
    /// turning it off forgets the ring, so dump first when it matters.
    pub fn set_trace(&mut self, on: bool) {
        if on {
            if self.trace.is_none() {
                // a failed write's kept recording stays pending
                // beside the new one: it is superseded only when a
                // later dump succeeds (see `take_finished_trace`),
                // so starting again cannot silently discard it
                let mut rec = crate::profile_trace::Recorder::default();
                rec.set_window(trace_window_from_env());
                rec.set_event_cap(trace_events_from_env());
                rec.start_workers(crate::sys_probe::current_thread_id());
                self.trace = Some(rec);
            }
            self.trace_dumped = false;
        } else {
            self.trace = None;
            if !self.measuring() {
                // the frame being measured is abandoned with the
                // recording, baseline and all (see `abandon_frame`)
                self.abandon_frame();
            }
        }
        // named steps follow measuring, from any of its three switches
        COLLECTING.store(
            self.enabled || self.live || self.trace.is_some(),
            std::sync::atomic::Ordering::Relaxed,
        );
        set_recording(self.trace.is_some());
    }

    /// Start recording from a user control, preserving captures that
    /// are still being written or need a retry through P7.
    pub fn start_trace_preserving_capture(&mut self) -> Result<(), String> {
        if self.trace_on() {
            return Ok(());
        }
        self.queue_finished_writer();
        self.apply_trace_results();
        if self.trace_writer.is_some() || !self.trace_detached_writers.is_empty() {
            return Err(aurora_i18n::tr!("profile-trace-start-writing").to_owned());
        }
        if self.trace_snapshot_pending() {
            return Err(aurora_i18n::tr!("profile-trace-start-retry").to_owned());
        }
        self.set_trace(true);
        Ok(())
    }

    /// Stop recording by dumping it (Dev Toolbox P7 off and the
    /// Profile Viewer's own switch alike, so a viewer toggle-off
    /// saves the capture instead of forgetting it): only a dump
    /// that handed its recorder over stops the recording; while a
    /// previous writer still runs (or nothing is recording) the
    /// error comes back and the caller keeps the switch on to retry.
    pub fn stop_trace_saving(&mut self) -> Result<std::path::PathBuf, String> {
        let path = self.dump_trace_async(true)?;
        self.set_trace(false);
        Ok(path)
    }

    /// Dump off the main thread (the Dev Toolbox toggle and the exit
    /// dump alike): take the
    /// recorder and let a worker build the JSON and write it, so the
    /// toggle frame pays no serialization or I/O. The recorder is
    /// moved, not copied, and recording stops with it, as a dump on
    /// toggle-off expects. A write error after the spawn is logged by
    /// the worker; the path is known at once. With `open_folder` (the
    /// manual toggle-off) and the default path, the worker reveals
    /// the file in the file manager once it is written and prunes the
    /// older timestamped traces; an env path and the exit dump reveal
    /// nothing (a default-path exit dump still prunes).
    pub fn dump_trace_async(&mut self, open_folder: bool) -> Result<std::path::PathBuf, String> {
        self.start_trace_dump(open_folder, false, false)
    }

    /// [`Self::dump_trace_async`] with the exit dump's options:
    /// `default_path` writes under a fresh default name even when
    /// `trace_path` names a file, and `side_by_side` allows starting
    /// this writer while an older dump still runs (the older handle
    /// moves to `trace_detached_writers`, so both can be waited for
    /// together).
    fn start_trace_dump(&mut self, open_folder: bool, default_path: bool, side_by_side: bool) -> Result<std::path::PathBuf, String> {
        // a dump still writing: refuse (the recorder stays, so the
        // caller can retry) rather than block this frame on its join;
        // the exit dump starts the active recording side by side or
        // joins first, so it is never refused
        if self.trace_writer.is_some() {
            // a finished dump's result is queued for the frame-end
            // poll, which shows it; starting this dump must not
            // swallow it (its success or its write error)
            self.queue_finished_writer();
            if self.trace_writer.is_some() {
                if !side_by_side {
                    return Err("profile trace is still writing".to_string());
                }
                // the older writer keeps running on its own path; its
                // handle stays tracked, so its result still settles
                if let Some(handle) = self.trace_writer.take() {
                    self.trace_detached_writers.push(handle);
                }
            }
        }
        // settle queued results before choosing what to write: a
        // dump that finished since the last poll has already kept
        // or superseded the retry snapshot
        self.apply_trace_results();
        // milestones queued since the last recorded frame ride
        // this dump (above, a still-writing refusal keeps them
        // queued for the retry)
        self.drain_net_pending();
        // a failed write's kept recording retries here when no live
        // recording is on
        let (rec, from_snapshot) = match self.trace.take() {
            Some(rec) => (rec, false),
            None => match self.trace_snapshot.take() {
                Some(rec) => (rec, true),
                None => return Err("profile trace is not recording".to_string()),
            },
        };
        // the final name is chosen on the worker: the default-name
        // lookup stats the folder per candidate, which must not
        // stall this frame; the returned path is the expected name
        // (an explicit path is exact, the default one gains a `-2`
        // suffix only when the base name is taken in the same second)
        let explicit = if default_path { None } else { self.trace_path.clone() };
        let stamp = crate::snapshot::local_stamp();
        let dir = self.trace_default_dir.clone().unwrap_or_else(traces_dir);
        let shown = match &explicit {
            Some(path) => path.clone(),
            None => dir.join(format!("aurora-trace-{stamp}.json.gz")),
        };
        let frames = rec.frame_count();
        // this capture's sequence stamp, carried by its outcome
        // back to the retry settlement (see `trace_dump_seq`): a
        // fresh capture takes the next number, a retry of the kept
        // capture reuses its own, so an older capture's retry can
        // never settle as newer than a capture taken after it
        let dump_seq = if from_snapshot && self.trace_snapshot_seq > 0 {
            self.trace_snapshot_seq
        } else {
            self.trace_dump_seq += 1;
            self.trace_dump_seq
        };
        // receiver first: the recorder crosses only once the thread
        // exists, so a spawn failure leaves it here for a retry (or
        // the exit dump) instead of dropping the ring
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name("profile-trace".to_string()).spawn(move || {
            let mut rec: crate::profile_trace::Recorder = match rx.recv() {
                Ok(rec) => rec,
                Err(_) => return (dump_seq, Err("profile trace recorder channel closed".to_string()), None),
            };
            // the probe belongs to the recording: stop it before the
            // write, so a recorder kept for a retry does not sample
            // on with tracing off
            rec.stop_workers();
            let (path, is_default) = resolve_trace_path(explicit.as_deref(), &dir, &stamp);
            let open_after = open_folder && is_default;
            let written = write_trace_file(&rec, &path, frames, is_default);
            if written.is_ok() {
                if is_default && let Some(parent) = path.parent() {
                    prune_old_traces(parent, DEFAULT_TRACES_KEPT, Some(&path));
                }
                if open_after && let Err(e) = crate::open_path::reveal(&path) {
                    log::warn!("profile trace: cannot reveal {}: {e}", path.display());
                }
            }
            // a failed write keeps its recorder for the retry
            let kept = (!written.is_ok()).then_some(rec);
            (dump_seq, written.map(|written_path| (frames, written_path)), kept)
        });
        let handle = match handle {
            Ok(handle) => handle,
            Err(e) => {
                if from_snapshot {
                    self.trace_snapshot = Some(rec);
                } else {
                    self.trace = Some(rec);
                    set_recording(true);
                }
                return Err(format!("starting profile trace writer: {e}"));
            }
        };
        if let Err(e) = tx.send(rec) {
            // the worker stopped before receiving: its recorder comes
            // back with the error and is ours again
            let _ = handle.join();
            if from_snapshot {
                self.trace_snapshot = Some(e.0);
            } else {
                self.trace = Some(e.0);
                set_recording(true);
            }
            return Err("profile trace writer stopped before receiving the recording".to_string());
        }
        self.trace_writer = Some(handle);
        self.trace_dumped = true;
        set_recording(false);
        if !self.measuring() {
            self.abandon_frame();
        }
        Ok(shown)
    }

    /// Join the dump worker, logging its error. At exit only: a new
    /// dump refuses while a writer runs instead of joining it here.
    /// (Tests only: production goes through `join_writer`'s bound.)
    #[cfg(test)]
    fn join_trace_writer(&mut self) {
        self.join_writer(None);
    }

    /// Join every dump worker (the current one first, then those
    /// left detached earlier), waiting at most until `deadline` when
    /// one is given: past it the worker is left detached but tracked
    /// (`trace_detached_writers`: its result settles when it
    /// finishes, and a later join attempt can still join it), and
    /// shutdown continues, so a stopped filesystem cannot hang the
    /// exit. The temp-file write keeps a cut write from leaving
    /// truncated JSON behind.
    /// Whether all writers were joined (or none was running): false
    /// when the deadline left one detached, still writing — its
    /// trace may already be renamed into place, unreturned.
    fn join_writer(&mut self, deadline: Option<Instant>) -> bool {
        self.queue_detached_finished();
        loop {
            let Some(handle) = self.trace_writer.take().or_else(|| self.trace_detached_writers.pop()) else {
                return true;
            };
            loop {
                if handle.is_finished() {
                    // queued like a polled result, then settled into
                    // the retry state at once: the exit dump decides
                    // its retry from it, so a joined success clears an
                    // older failed capture and a joined failure's
                    // recording stays eligible for the bounded retry
                    match handle.join() {
                        Ok((seq, result, kept)) => {
                            if let Err(e) = &result {
                                log::warn!("profile trace: {e}");
                            }
                            self.trace_results.push_back((seq, result, kept, false));
                        }
                        Err(_) => {
                            log::warn!("profile trace: writer panicked");
                            self.trace_results
                                .push_back((0, Err("profile trace writer panicked".to_string()), None, false));
                        }
                    }
                    self.apply_trace_results();
                    break;
                }
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    log::warn!("profile trace: dump writer still writing at the shutdown wait bound; leaving it behind");
                    // tracked, not dropped: a later join attempt (or the
                    // frame-end poll) still settles its result
                    self.trace_detached_writers.push(handle);
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// The manual dump's result, once its worker has finished — the
    /// app shows it in the viewer; `None` while it still writes, and
    /// after the exit dump has joined it.
    pub fn take_finished_trace(&mut self) -> Option<Result<(usize, std::path::PathBuf), String>> {
        self.queue_finished_writer();
        let (seq, result, mut kept, applied) = self.trace_results.pop_front()?;
        // a failed write's recording is kept for the retry; a
        // successful one supersedes any kept recording (already
        // settled by `apply_trace_results` when a dump or the exit
        // path got here first: then the kept recording is gone)
        if !applied {
            Self::settle_retry(
                &mut self.trace_snapshot,
                &mut self.trace_snapshot_seq,
                &mut self.trace_settled_seq,
                seq,
                &result,
                &mut kept,
            );
        }
        Some(result)
    }

    /// Settle queued dump results into the retry state, oldest
    /// first, without consuming them: the frame-end poll still
    /// shows each result, but a dump starting now (or the exit
    /// dump) chooses what to write from the settled state — a
    /// finished successful dump clears an older failed capture
    /// instead of being overwritten by its retry, and a finished
    /// failed write's recording becomes the retry candidate.
    fn apply_trace_results(&mut self) {
        for (seq, result, kept, applied) in &mut self.trace_results {
            if *applied {
                continue;
            }
            *applied = true;
            Self::settle_retry(
                &mut self.trace_snapshot,
                &mut self.trace_snapshot_seq,
                &mut self.trace_settled_seq,
                *seq,
                result,
                kept,
            );
        }
    }

    /// One dump outcome into the retry state, unless a newer
    /// capture already settled it: a detached older writer
    /// finishing late (its success, or its kept recording) must not
    /// clear or replace the newer capture's retry candidate, and
    /// neither may an older capture's later retry (it settles under
    /// its own capture sequence, below the newer one's). The
    /// result itself is still reported by the poll either way. An
    /// outcome of the capture already settled — its retry — does
    /// settle: refreshing or clearing its own candidate is its
    /// business, nobody else's. A panicked writer carries sequence
    /// 0 and, with nothing kept, changes nothing.
    fn settle_retry(
        snapshot: &mut Option<crate::profile_trace::Recorder>,
        snapshot_seq: &mut u64,
        settled: &mut u64,
        seq: u64,
        result: &Result<(usize, std::path::PathBuf), String>,
        kept: &mut Option<crate::profile_trace::Recorder>,
    ) {
        if seq < *settled {
            return;
        }
        *settled = (*settled).max(seq);
        if let Some(rec) = kept.take() {
            *snapshot = Some(rec);
            *snapshot_seq = seq;
        } else if result.is_ok() {
            *snapshot = None;
            *snapshot_seq = 0;
        }
    }

    /// A finished dump worker's result, queued for the frame-end poll
    /// instead of being consumed here, so starting the next dump
    /// cannot swallow the previous one's outcome.
    /// Queue one finished writer's result for the frame-end poll.
    fn queue_writer_result(
        &mut self,
        handle: std::thread::JoinHandle<(
            u64,
            Result<(usize, std::path::PathBuf), String>,
            Option<crate::profile_trace::Recorder>,
        )>,
    ) {
        let result = match handle.join() {
            Ok(outcome) => outcome,
            Err(_) => (0, Err("profile trace writer panicked".to_string()), None),
        };
        self.trace_results.push_back((result.0, result.1, result.2, false));
    }

    /// Settle detached writers that finished since the bound left
    /// them behind: their results queue (and apply) like the current
    /// writer's; the still-running ones stay tracked.
    fn queue_detached_finished(&mut self) {
        let detached = std::mem::take(&mut self.trace_detached_writers);
        let mut settled = false;
        for handle in detached {
            if handle.is_finished() {
                self.queue_writer_result(handle);
                settled = true;
            } else {
                self.trace_detached_writers.push(handle);
            }
        }
        if settled {
            self.apply_trace_results();
        }
    }

    fn queue_finished_writer(&mut self) {
        self.queue_detached_finished();
        if let Some(handle) = self.trace_writer.take() {
            if handle.is_finished() {
                let result = match handle.join() {
                    Ok(outcome) => outcome,
                    Err(_) => (0, Err("profile trace writer panicked".to_string()), None),
                };
                self.trace_results.push_back((result.0, result.1, result.2, false));
            } else {
                self.trace_writer = Some(handle);
            }
        }
    }

    /// Recording is on (`AURORA_PROFILE_TRACE` or the P7 switch): write
    /// it once, when the viewer is going out (the app calls this on its
    /// quit frames and in shutdown), so neither source loses its last
    /// frames. A recording already dumped (P7 switched off) is not
    /// written again. The JSON is built and written on the dump worker
    /// and joined here, so the process cannot go out mid-write; joining
    /// blocks only these shutdown frames, never a measured one.
    pub fn dump_trace_on_exit(&mut self) {
        self.dump_trace_on_exit_within(EXIT_DUMP_WAIT);
    }

    /// [`Self::dump_trace_on_exit`] with an explicit wait bound
    /// (tests): one shared deadline bounds every writer wait in the
    /// exit dump, so a pending writer and a newer active recording
    /// together cannot hold shutdown beyond it.
    fn dump_trace_on_exit_within(&mut self, wait: Duration) {
        // the first exit dump call fixes the deadline: a second call in the
        // same exit (the quit frame, then shutdown) waits only for what is
        // left of it, never a fresh bound
        let deadline = *self.exit_deadline.get_or_insert_with(|| Instant::now() + wait);
        // Settle finished dump results before choosing a retry, in
        // order: a manual dump that already succeeded clears an
        // older failed capture (its retry must not overwrite the
        // success), and one that just failed leaves its recording
        // as the retry candidate. Joining the still-writing dump
        // settles its result the same way.
        self.queue_finished_writer();
        self.apply_trace_results();
        let active_due = self.trace.is_some() && !self.trace_dumped;
        let older_writing = self.trace_writer.is_some() || !self.trace_detached_writers.is_empty();
        if active_due && older_writing {
            // The active recording is a newer capture than any writer
            // still running: start its own dump at once, under a
            // default name (so it cannot overwrite an explicit path the
            // older writer may have already renamed into place), before
            // waiting for the older writer. Waiting first could spend the
            // whole bound on the older one and leave the active capture
            // no time to be written. The shared deadline still bounds
            // the wait for every writer below.
            let explicit = self.trace_path.take();
            if let Err(e) = self.start_trace_dump(false, true, true) {
                log::warn!("profile trace: {e}");
            }
            self.trace_path = explicit;
            self.join_writer(Some(deadline));
            return;
        }
        let joined = self.join_writer(Some(deadline));
        let snapshot_due = self.trace.is_none() && self.trace_snapshot.is_some();
        // A writer left detached at the bound may already have
        // renamed its trace into place at an explicit path without
        // returning; the older kept capture must then not retry over
        // it. A writer that returned an error inside the wait was
        // joined above and settled, so its kept recording retries here
        // as usual.
        if active_due || (snapshot_due && (joined || self.trace_path.is_none())) {
            if let Err(e) = self.dump_trace_async(false) {
                log::warn!("profile trace: {e}");
            }
        } else if snapshot_due {
            log::warn!("profile trace: a dump is still writing at shutdown; the older kept capture is not retried over it");
        }
        self.join_writer(Some(deadline));
    }

    /// Measure the frames without AURORA_PROFILE (the resource monitor
    /// shows them); nothing is logged. Turned off, the averages are
    /// forgotten.
    pub fn set_live(&mut self, live: bool) {
        if live == self.live {
            return;
        }
        self.live = live;
        if !self.measuring() {
            self.abandon_frame();
        }
        // named steps follow measuring, from any of its three switches
        COLLECTING.store(
            self.enabled || self.live || self.trace.is_some(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Takes over another profile's timeline recording and live
    /// measuring (the Dev Toolbox P6 switch recreates the profile for
    /// the log summaries; the recording must not die with the old
    /// one). The other profile is left with neither.
    pub fn adopt_recording_from(&mut self, other: &mut FrameProfile) {
        self.trace = other.trace.take();
        self.trace_path = other.trace_path.take();
        self.trace_writer = other.trace_writer.take();
        self.trace_results = std::mem::take(&mut other.trace_results);
        // the dump sequence crosses too: outcomes still in flight
        // keep their stamps against the same settled mark
        self.trace_dump_seq = other.trace_dump_seq;
        self.trace_settled_seq = other.trace_settled_seq;
        self.trace_snapshot_seq = other.trace_snapshot_seq;
        self.trace_snapshot = other.trace_snapshot.take();
        // the queued network milestones and what the arrival
        // already reported cross with the recording
        self.net_pending = std::mem::take(&mut other.net_pending);
        self.net_pending_evicted = other.net_pending_evicted;
        other.net_pending_evicted = 0;
        self.net_seen = other.net_seen;
        self.trace_dumped = other.trace_dumped;
        self.exit_deadline = other.exit_deadline.take();
        self.live = other.live;
        self.frame_began = other.frame_began.take();
        self.frame_extras = std::mem::take(&mut other.frame_extras);
        if self.measuring() {
            // the frame being measured crosses with its accumulators
            // and its timing baseline: the toggle runs mid-frame, and
            // keeping only its start would export a frame shorter
            // than measured
            self.frame = other.frame;
            self.frame_cycles = other.frame_cycles;
            self.frame_sampled = other.frame_sampled;
            self.frame_efficient = other.frame_efficient;
            self.frame_reserve_sampled = other.frame_reserve_sampled;
            self.frame_off_reserved = other.frame_off_reserved;
            self.last = other.last.take();
            self.last_cycles = other.last_cycles;
        } else {
            // nothing will measure the rest of this frame: forget it
            // with its baseline instead of lending it to the next
            self.abandon_frame();
        }
        COLLECTING.store(
            self.enabled || self.live || self.trace.is_some(),
            std::sync::atomic::Ordering::Relaxed,
        );
        set_recording(self.trace.is_some());
    }

    fn measuring(&self) -> bool {
        self.enabled || self.live || self.trace.is_some()
    }

    /// Averages per frame of the last second measured (with
    /// AURORA_PROFILE or [`FrameProfile::set_live`]).
    pub fn averages(&self) -> Option<&Averages> {
        self.averages.as_ref()
    }

    /// AURORA_BLEND_EARLY_DISCARD=alt: the blended faces take the old path
    /// (invisible fragments lit, then dropped) during one summary in three,
    /// so that one run measures both paths on the same scene, second after
    /// second (`blend_early=` in the summary tells them apart). Three rather
    /// than two: work that comes back every other second would otherwise
    /// always fall on the same path.
    pub fn blend_late_discard(&self) -> bool {
        self.enabled && BlendDiscard::from_env() == BlendDiscard::Alternate && self.periods.is_multiple_of(3)
    }

    /// AURORA_LIGHT_TILES=alt: likewise, the fragments walk the whole light
    /// list during one summary in three (`light_tiles=` in the summary).
    pub fn all_lights(&self) -> bool {
        self.enabled && LightCulling::from_env() == LightCulling::Alternate && self.periods.is_multiple_of(3)
    }

    /// AURORA_PROBE_WALK=alt: likewise, the fragments walk the whole list
    /// of reflection probes during one summary in three (`xmode=old`).
    pub fn probe_walk_list(&self) -> bool {
        use aurora_render::probes::ProbeWalk;
        self.enabled && ProbeWalk::from_env() == ProbeWalk::Alternate && self.periods.is_multiple_of(3)
    }

    /// End a step of the frame now.
    pub fn lap(&mut self, lap: Lap) {
        if self.measuring() {
            self.lap_cpu_at(lap, Instant::now(), thread_cpu::cycles());
            if let Some(efficient) = crate::sys_probe::cores::on_efficient_core() {
                let bit = 1u32 << lap as u32;
                self.frame_sampled |= bit;
                if efficient {
                    self.frame_efficient |= bit;
                }
            }
            if let Some(reserved) = crate::sys_probe::cores::on_reserved_core() {
                let bit = 1u32 << lap as u32;
                self.frame_reserve_sampled |= bit;
                if !reserved {
                    self.frame_off_reserved |= bit;
                }
            }
        }
    }

    /// A lap that ran the whole of its time (tests).
    #[cfg(test)]
    fn lap_at(&mut self, lap: Lap, now: Instant) {
        let ms = self.last.map_or(0.0, |last| (now - last).as_secs_f64() * 1000.0);
        let cycles = self.last_cycles + (ms * thread_cpu::cycles_per_ms()) as u64;
        self.lap_cpu_at(lap, now, cycles);
    }

    /// `cycles`: what the thread has run so far ([`thread_cpu::cycles`]).
    fn lap_cpu_at(&mut self, lap: Lap, now: Instant, cycles: u64) {
        if self.frame_began.is_none() {
            self.frame_began = Some(self.last.unwrap_or(now));
        }
        if let Some(last) = self.last {
            self.frame[lap as usize] += (now - last).as_secs_f32() * 1000.0;
            self.frame_cycles[lap as usize] += cycles.wrapping_sub(self.last_cycles);
        }
        self.last = Some(now);
        self.last_cycles = cycles;
    }

    /// Log the settings that change the frame cost, when they change.
    pub fn settings(&mut self, line: impl FnOnce() -> String) {
        if !self.enabled {
            return;
        }
        let line = line();
        if line != self.settings {
            log::info!("perf settings: {line}");
            self.settings = line;
        }
    }

    /// End the frame (after the `Tail` lap); logs the summary once a
    /// second, and tells when it did.
    pub fn end_frame(&mut self, render: &RenderStats, scene: &SceneCounts, parts: &Parts) -> bool {
        if !self.measuring() {
            // keep the queues drained while unmeasured: compiles,
            // finished packets and per-item marks from this stretch
            // must not surface in a later recording
            let _ = aurora_render::drain_pipeline_compiles();
            let _ = aurora_render::drain_ready_packets();
            // render-thread marks too: one queued before recording
            // stopped must not be imported by the next capture
            let _ = aurora_render::drain_render_markers();
            self.frame_extras.clear();
            return false;
        }
        if let Some(line) = self.end_frame_at(render, scene, parts, Instant::now())
            && self.enabled
        {
            log::info!("perf summary: {line}{}", self.mark);
            return true;
        }
        false
    }

    fn end_frame_at(&mut self, render: &RenderStats, scene: &SceneCounts, parts: &Parts, now: Instant) -> Option<String> {
        let started = *self.started.get_or_insert(now);
        let frame = std::mem::replace(&mut self.frame, [0.0; LAPS]);
        let cycles = std::mem::replace(&mut self.frame_cycles, [0; LAPS]);
        let sampled = std::mem::take(&mut self.frame_sampled);
        let efficient = std::mem::take(&mut self.frame_efficient);
        let reserve_sampled = std::mem::take(&mut self.frame_reserve_sampled);
        let off_reserved = std::mem::take(&mut self.frame_off_reserved);
        if let Some(c) = &mut self.click {
            c.frames.push(click_frame(&frame, render));
            if c.frames.len() >= CLICK_FRAMES {
                log::info!("click frames: {}", c.frames.join(" | "));
                self.click = None;
            }
        }
        let total: f32 = frame.iter().sum();
        let began = self.frame_began.take().unwrap_or_else(|| {
            Duration::try_from_secs_f32(total / 1000.0)
                .ok()
                .and_then(|d| now.checked_sub(d))
                .unwrap_or(now)
        });
        let trace_steps: Vec<(&'static str, f32)> = if self.trace.is_some() {
            STEPS.with_borrow(|steps| {
                let mut top: Vec<(&'static str, f32)> = steps.iter().copied().filter(|&(_, ms)| ms >= 0.1).collect();
                top.sort_by(|a, b| b.1.total_cmp(&a.1));
                top.truncate(STEPS_SHOWN);
                top
            })
        } else {
            Vec::new()
        };
        // this frame's per-item marks, at their offsets from its start
        let marks: Vec<(u64, String, f32)> = std::mem::take(&mut self.frame_extras)
            .iter()
            .filter_map(|(at, name, ms)| at.checked_duration_since(began).map(|d| (d.as_micros() as u64, name.clone(), *ms)))
            .collect();
        // pipelines compiled since the last frame (drained even
        // while not recording, so a later recording starts clean)
        let compiles = aurora_render::drain_pipeline_compiles();
        // render-thread events noted since the last frame (a
        // texture page given back, the staging pool growing)
        let render_marks = aurora_render::drain_render_markers();
        // finished packets since the last frame, in finish order:
        // both results of a two-result call keep their samples
        let ready = aurora_render::drain_ready_packets();
        // login / network milestones queued since the last recorded
        // frame (reaching back to before this recording started)
        let (net_pending, net_dropped): (Vec<(Instant, String, String)>, u64) = if self.trace.is_some() {
            (self.net_pending.drain(..).collect(), std::mem::take(&mut self.net_pending_evicted))
        } else {
            (Vec::new(), 0)
        };
        if let Some(rec) = &mut self.trace {
            rec.record_net_milestones_evicted(net_dropped);
            rec.record_net_milestones(net_pending);
            if !compiles.is_empty() {
                rec.record_compiles(compiles);
            }
            for (at, label) in render_marks {
                rec.record_mark_at(at, &label, "");
            }
            rec.record_extras(marks);
            rec.record_main(
                began,
                &frame,
                &cycles,
                parts,
                crate::profile_trace::FrameCounts {
                    objects: scene.objects,
                    visible: scene.visible,
                    synced: scene.synced,
                    jobs: scene.jobs,
                    geom_pending: scene.geom_pending,
                    sync_backlog: scene.sync_backlog,
                    list_candidates: scene.list_candidates,
                    list_draws: scene.list_draws,
                    net_queue: scene.net_queue,
                    net_oldest_ms: scene.net_oldest_ms,
                    net_processed: scene.net_processed,
                },
                trace_steps,
            );
            // the packet build and wait in these statistics are this
            // frame's render call (the packet it just submitted, by
            // its stamped identity): they amend this frame's record
            rec.amend_render_parts(render.packet_ms, render.wait_render_ms);
            for packet in &ready {
                rec.record_render(&packet.stats);
                rec.record_gpu(&packet.stats, now);
            }
            // the merged stats' main-side scalars belong to the packet
            // this submission built, by its explicit key
            rec.record_scalars(render, now);
            // the cap applies after these final additions too, not only
            // to the frame record `record_main` just pruned for
            rec.enforce_event_cap();
        }
        if self.enabled
            && let Some(median) = self.median
            && slow_frame_due(total, median, self.slow_logged)
        {
            self.slow_logged += 1;
            let efficient = (sampled != 0).then_some(efficient);
            let off_reserved = (reserve_sampled != 0).then_some(off_reserved);
            let line = STEPS.with_borrow(|steps| slow_frame_text(&frame, &cycles, steps, median, efficient, off_reserved));
            log::info!("slow frame: {line}");
        }
        let p = &mut self.period;
        p.frames += 1;
        p.core_laps += sampled.count_ones();
        p.core_laps_efficient += efficient.count_ones();
        p.core_frames_efficient += u32::from(efficient != 0);
        p.core_reserve_laps += reserve_sampled.count_ones();
        p.core_reserved_laps += (reserve_sampled & !off_reserved).count_ones();
        STEPS.with_borrow_mut(|frame| {
            for (name, ms) in frame.drain(..) {
                add_step(&mut p.steps, name, ms);
            }
        });
        p.frame_ms.push(frame.iter().sum());
        add(&mut p.laps, &frame);
        add(&mut p.phases, &render.cpu_phases);
        keep_max(&mut p.laps_max, &frame);
        keep_max(
            &mut p.laps_off_max,
            &std::array::from_fn(|i| thread_cpu::waited_ms(frame[i], cycles[i])),
        );
        keep_max(&mut p.phases_off_max, &render.cpu_waits);
        keep_max(&mut p.phases_max, &render.cpu_phases);
        add(&mut p.parts.0, &parts.0);
        keep_max(&mut p.parts_max.0, &parts.0);
        let thread = [
            render.packet_ms,
            render.wait_render_ms,
            render.thread_ms,
            render.thread_idle_ms,
            render.pace_ms,
            render.input_ms.unwrap_or(0.0),
        ];
        add(&mut p.thread, &thread);
        keep_max(&mut p.thread_max, &thread);
        p.threaded = render.render_thread;
        p.journal_bytes += render.journal_bytes;
        p.memory.add(&render.memory_work);
        p.rebuilds += u32::from(render.memory_work.rebuilt);
        if let Some(o) = &render.gpu_outside {
            p.outside.merge(o);
        }
        if let Some(g) = render.gpu_elements {
            add(&mut p.gpu, &g);
            p.gpu_frames += 1;
        }
        if let Some(ms) = render.gpu_ms {
            p.gpu_total += ms;
            p.gpu_total_frames += 1;
        }
        if let Some(d) = render.gpu_depth {
            add(&mut p.gpu_depth, &d);
        }
        p.gpu_ssao += render.gpu_ssao.unwrap_or(0.0);
        p.gpu_contact += render.gpu_contact.unwrap_or(0.0);
        p.gpu_traced += render.gpu_traced.unwrap_or(0.0);
        p.gpu_clouds += render.gpu_clouds.unwrap_or(0.0);
        p.gpu_far += render.gpu_far.unwrap_or(0.0);
        p.far_terrain = render.far_terrain;
        p.gpu_soft += render.gpu_soft.unwrap_or(0.0);
        p.gpu_bloom += render.gpu_bloom.unwrap_or(0.0);
        if let Some(ms) = render.gpu_fg {
            p.gpu_fg += ms;
            p.gpu_fg_frames += render.gpu_fg_samples.max(1);
        }
        if let Some(e) = render.gpu_effects {
            add(&mut p.gpu_effects, &e);
        }
        if let Some(w) = render.gpu_weather {
            add(&mut p.gpu_weather, &w);
        }
        if let Some(t) = render.gpu_probe {
            add(&mut p.gpu_probe, &t.ms);
        }
        if let Some(c) = render.probe_counts {
            p.probe_counts[0] += u64::from(c.draws);
            p.probe_counts[1] += u64::from(c.shadow_draws);
            p.probe_counts[2] += u64::from(c.triangles);
            p.probe_captures += 1;
        }
        p.draws += render.draws as u64;
        p.blend_triangles += render.blend_triangles;
        p.blend_early += render.blend_early_discard as u32;
        p.lights += render.lights as u64;
        p.probes += render.probes as u64;
        p.light_tiles += render.light_tiles as u32;
        p.calls += render.draw_calls as u64;
        p.triangles += render.triangles;
        p.shadow_draws += render.shadow_draws as u64;
        let sh = &render.shadow;
        if let Some(g) = sh.gpu_ms {
            add(&mut p.gpu_shadow, &g);
            p.gpu_shadow_frames += 1;
        }
        for (sum, v) in p
            .shadow
            .iter_mut()
            .zip([sh.draws, sh.cpu_draws, sh.triangles, sh.rigged_draws, sh.rigged_triangles])
        {
            for k in 0..3 {
                sum[k] += v[k] as u64;
            }
        }
        p.particles += render.particles as u64;
        p.occluded += render.occluded.unwrap_or(0) as u64;
        p.records_bytes += render.records_uploaded;
        p.palette_bytes += render.palettes_uploaded;
        p.cull_bytes += render.cull_uploaded;
        p.vertex_bytes += render.vertices_uploaded;
        p.textures = render.textures;
        p.texture_bytes = render.texture_bytes;
        p.texture_pages = render.texture_pages;
        p.texture_page_bytes = render.texture_page_bytes;
        p.geometry_bytes = render.geometry_bytes;
        p.gpu_cull = render.gpu_cull;
        let s = scene;
        for (sum, v) in p.scene.iter_mut().zip([
            s.objects,
            s.visible,
            s.synced,
            s.rebuilt,
            s.posed,
            s.blend,
            s.blend_glow,
            s.glow_alpha,
            s.jobs,
            s.geom_pending,
            s.sync_backlog,
            s.anchored,
            s.flexies,
            s.flexies_held,
            s.movers,
        ]) {
            *sum += v as u64;
        }
        for (sum, v) in p.ui.iter_mut().zip([render.ui_shapes, render.ui_meshes, render.ui_vertices]) {
            *sum += v as u64;
        }
        p.ui_vertices_max = p.ui_vertices_max.max(render.ui_vertices);
        p.outside_draws += u64::from(render.outside_windows);
        p.outside_ms += render.outside_ms;
        p.outside_ms_max = p.outside_ms_max.max(render.outside_ms);
        let elapsed = now - started;
        if elapsed < PERIOD {
            return None;
        }
        self.started = Some(now);
        self.periods += 1;
        let mut p = std::mem::take(&mut self.period);
        self.median = median(&p.frame_ms);
        self.slow_logged = 0;
        self.averages = Some(Averages::of(&p, elapsed));
        if !self.enabled {
            return Some(String::new());
        }
        // (with AURORA_SHADOW_LEGACY=ab, the next period compares the other path)
        p.shadow_path = aurora_render::shadow_cull::next_path();
        let mut line = summary(&p, elapsed);
        line.push_str(&cores_text(
            p.core_laps,
            p.core_laps_efficient,
            p.core_frames_efficient,
            p.core_reserve_laps,
            p.core_reserved_laps,
        ));
        Some(line)
    }
}

/// Averages per frame of one period (ms), for the resource monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct Averages {
    pub fps: f32,
    pub frame_ms: f32,
    laps: [f32; LAPS],
    parts: [f32; PARTS],
    phases: [f32; PHASES],
    /// GPU elements, when the GPU timed them.
    pub gpu: Option<[f32; GPU]>,
    /// The main thread handing the frame's packet over (inside the
    /// `render` lap, whose rest waits for the render thread).
    pub packet_ms: f32,
}

impl Averages {
    fn of(p: &Period, elapsed: Duration) -> Averages {
        let n = p.frames.max(1) as f32;
        Averages {
            fps: p.frames as f32 / elapsed.as_secs_f32().max(1e-3),
            frame_ms: p.frame_ms.iter().sum::<f32>() / n,
            laps: p.laps.map(|v| v / n),
            parts: p.parts.0.map(|v| v / n),
            phases: p.phases.map(|v| v / n),
            gpu: (p.gpu_frames > 0).then(|| p.gpu.map(|v| v / p.gpu_frames as f32)),
            packet_ms: p.thread[0] / n,
        }
    }

    pub fn lap(&self, lap: Lap) -> f32 {
        self.laps[lap as usize]
    }

    pub fn part(&self, part: Part) -> f32 {
        self.parts[part as usize]
    }

    /// Averages made of the given steps (tests of their readers).
    #[cfg(test)]
    pub fn with(laps: &[(Lap, f32)], parts: &[(Part, f32)], phases: &[(&str, f32)], gpu: Option<[f32; GPU]>) -> Averages {
        let mut a = Averages {
            fps: 60.0,
            frame_ms: 1000.0 / 60.0,
            laps: [0.0; LAPS],
            parts: [0.0; PARTS],
            phases: [0.0; PHASES],
            gpu,
            packet_ms: 0.0,
        };
        for &(lap, ms) in laps {
            a.laps[lap as usize] = ms;
        }
        for &(part, ms) in parts {
            a.parts[part as usize] = ms;
        }
        for &(key, ms) in phases {
            if let Some(i) = RENDER_PHASES.iter().position(|k| *k == key) {
                a.phases[i] = ms;
            }
        }
        a
    }

    /// A step of the render thread, by its key in [`RENDER_PHASES`]
    /// (`shadows`, `scene_a`…); 0 for an unknown key.
    pub fn phase(&self, key: &str) -> f32 {
        RENDER_PHASES.iter().position(|k| *k == key).map_or(0.0, |i| self.phases[i])
    }
}

fn add<const N: usize>(sum: &mut [f32; N], v: &[f32; N]) {
    for (s, v) in sum.iter_mut().zip(v) {
        *s += v;
    }
}

fn keep_max<const N: usize>(max: &mut [f32; N], v: &[f32; N]) {
    for (m, v) in max.iter_mut().zip(v) {
        *m = m.max(*v);
    }
}

/// The value under which 95 % of the frame times fall.
fn p95(frames: &[f32]) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let mut v = frames.to_vec();
    v.sort_by(f32::total_cmp);
    v[((v.len() - 1) * 95).div_ceil(100)]
}

/// Frames slower than this many times the period's median count as slow
/// (`slow=` in the summary: the hitches the frame graph shows).
const SLOW_FACTOR: f32 = 1.5;

/// Number of frames over [`SLOW_FACTOR`] times the median frame time.
fn slow_frames(frames: &[f32]) -> usize {
    let Some(median) = median(frames) else {
        return 0;
    };
    frames.iter().filter(|&&f| f > median * SLOW_FACTOR).count()
}

/// The median frame time (ms), none without frames.
fn median(frames: &[f32]) -> Option<f32> {
    if frames.is_empty() {
        return None;
    }
    let mut v = frames.to_vec();
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// A frame this many times the last period's median or slower gets a
/// `slow frame` line of its own: the steps of that frame alone, which the
/// summary's averages over the second thin out.
const SLOW_FRAME_FACTOR: f32 = 2.0;

/// At most this many `slow frame` lines a period (a loading burst).
const SLOW_FRAMES_LOGGED: u32 = 4;

fn slow_frame_due(total: f32, median: f32, logged: u32) -> bool {
    logged < SLOW_FRAMES_LOGGED && median > 0.0 && total >= median * SLOW_FRAME_FACTOR
}

/// The `slow frame` line: the frame's time, its laps of 1 ms or more, the
/// time they spent off the processor (a lock, a file, a core taken:
/// `off_cpu:`), and the frame's own named steps from 0.1 ms, longest
/// first.
/// `efficient`: the laps that ended on an efficiency core, on a hybrid
/// processor (`e_laps:`); `off_reserved`: those that ended off the cores
/// kept for the frame (`off_r:`, sys_probe/cores.rs).
fn slow_frame_text(
    frame: &[f32; LAPS],
    cycles: &[u64; LAPS],
    steps: &[(&str, f32)],
    median: f32,
    efficient: Option<u32>,
    off_reserved: Option<u32>,
) -> String {
    let mut line = format!("{:.1} ms, median {median:.1} | laps:", frame.iter().sum::<f32>());
    for (lap, ms) in Lap::ALL.iter().zip(frame) {
        if *ms >= 1.0 {
            let _ = write!(line, " {}={ms:.1}", lap.key());
        }
    }
    let mut off = String::new();
    for ((lap, ms), c) in Lap::ALL.iter().zip(frame).zip(cycles) {
        let waited = thread_cpu::waited_ms(*ms, *c);
        if waited >= 1.0 {
            let _ = write!(off, " {}={waited:.1}", lap.key());
        }
    }
    if !off.is_empty() {
        let _ = write!(line, " | off_cpu:{off}");
    }
    for (name, laps) in [(" | e_laps:", efficient), (" | off_r:", off_reserved)] {
        let Some(laps) = laps else { continue };
        line.push_str(name);
        if laps == 0 {
            line.push_str(" -");
        }
        for (i, lap) in Lap::ALL.iter().enumerate() {
            if laps & (1 << i) != 0 {
                let _ = write!(line, " {}", lap.key());
            }
        }
    }
    let mut top: Vec<(&str, f32)> = steps.iter().copied().filter(|(_, ms)| *ms >= 0.1).collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    line.push_str(" | steps:");
    if top.is_empty() {
        line.push_str(" -");
    }
    for (name, ms) in top.into_iter().take(STEPS_SHOWN) {
        let _ = write!(line, " {name}={ms:.1}");
    }
    line
}

/// The main thread's laps on efficiency cores over the period, on a
/// hybrid processor (` | cores: main_e=12.5% frames_e=40`: the share of the
/// laps that ended on one, and the frames with at least one such lap), and
/// where cores are kept for the frame the share that ended on one of them
/// (`main_r=`); nothing elsewhere.
fn cores_text(laps: u32, efficient: u32, frames: u32, reserve_laps: u32, reserved: u32) -> String {
    let share = |n: u32, of: u32| f64::from(n) * 100.0 / f64::from(of);
    let mut out = String::new();
    if laps > 0 {
        let _ = write!(out, " main_e={:.1}% frames_e={frames}", share(efficient, laps));
    }
    if reserve_laps > 0 {
        let _ = write!(out, " main_r={:.1}%", share(reserved, reserve_laps));
    }
    if out.is_empty() { out } else { format!(" | cores:{out}") }
}

/// The frame times of the period by whole millisecond, the empty ones left
/// out (`ft=8:118,9:1,14:1`: 118 frames of 8 to 9 ms…; 99 holds everything
/// from 99 ms on). Unlike `p95` and `max`, they add up over a run: its
/// p99 and p99.9 and its frames over 10 ms come from the sum.
fn frame_histogram(frames: &[f32]) -> String {
    let mut counts = std::collections::BTreeMap::<u32, u32>::new();
    for &f in frames {
        *counts.entry((f.max(0.0) as u32).min(99)).or_default() += 1;
    }
    let mut out = String::new();
    for (ms, n) in counts {
        if !out.is_empty() {
            out.push(',');
        }
        let _ = write!(out, "{ms}:{n}");
    }
    if out.is_empty() {
        out.push('-');
    }
    out
}

/// One line: averages per frame over the period (times in ms); renderer
/// steps prefixed with `r_`, streaming parts with `s_`, the parts of the
/// frame parameters with `p_`, interface parts with `u_` (followed by the
/// interface's counts), GPU elements with `g_`. The `max:` segment lists
/// the steps (`r_*`, `s_*`, `p_*`, `u_*` and the
/// `thread` segment's included) whose longest single-frame time reached
/// [`MAX_SHOWN_MS`], longest first (`-` when none did); `off_cpu:` does
/// the same for the time the steps of the two threads spent off the
/// processor, those that wait by design left out (`render`, `limiter`,
/// `r_acquire`, `r_present`). The `thread` segment comes before the
/// renderer steps it totals.
fn summary(p: &Period, elapsed: Duration) -> String {
    let n = p.frames.max(1) as f32;
    let avg = |v: f32| v / n;
    let count = |v: u64| v as f32 / n;
    let frame_avg = p.frame_ms.iter().sum::<f32>() / n;
    let max = p.frame_ms.iter().copied().fold(0.0f32, f32::max);
    let mut out = format!(
        "fps={:.1} frame={frame_avg:.2} p95={:.2} max={max:.2} slow={} ft={} |",
        p.frames as f32 / elapsed.as_secs_f32().max(1e-3),
        p95(&p.frame_ms),
        slow_frames(&p.frame_ms),
        frame_histogram(&p.frame_ms)
    );
    for (lap, ms) in Lap::ALL.iter().zip(p.laps) {
        let _ = write!(out, " {}={:.2}", lap.key(), avg(ms));
    }
    out.push_str(" | max:");
    let mut slow: Vec<(&str, &str, f32)> = Lap::ALL
        .iter()
        .zip(p.laps_max)
        .map(|(lap, ms)| ("", lap.key(), ms))
        .chain(RENDER_PHASES.iter().zip(p.phases_max).map(|(key, ms)| ("r_", *key, ms)))
        .chain(
            // (read by part, not zipped: `ALL` is in execution order
            // for the trace, the arrays by discriminant)
            Part::ALL
                .iter()
                .map(|part| (part.prefix(), part.key(), p.parts_max.0[*part as usize])),
        )
        .chain(THREAD_KEYS.iter().zip(p.thread_max).map(|(key, ms)| ("", *key, ms)))
        .filter(|(_, _, ms)| *ms >= MAX_SHOWN_MS)
        .collect();
    slow.sort_by(|a, b| b.2.total_cmp(&a.2));
    if slow.is_empty() {
        out.push_str(" -");
    }
    for (prefix, key, ms) in slow {
        let _ = write!(out, " {prefix}{key}={ms:.2}");
    }
    out.push_str(" | off_cpu:");
    let mut waited: Vec<(&str, &str, f32)> = Lap::ALL
        .iter()
        .zip(p.laps_off_max)
        .filter(|(lap, _)| !matches!(lap, Lap::Render | Lap::Limiter))
        .map(|(lap, ms)| ("", lap.key(), ms))
        .chain(
            RENDER_PHASES
                .iter()
                .zip(p.phases_off_max)
                .filter(|(key, _)| !matches!(**key, "acquire" | "present"))
                .map(|(key, ms)| ("r_", *key, ms)),
        )
        .filter(|(_, _, ms)| *ms >= MAX_SHOWN_MS)
        .collect();
    waited.sort_by(|a, b| b.2.total_cmp(&a.2));
    if waited.is_empty() {
        out.push_str(" -");
    }
    for (prefix, key, ms) in waited {
        let _ = write!(out, " {prefix}{key}={ms:.2}");
    }
    let _ = write!(out, " | thread={}", if p.threaded { "on" } else { "off" });
    for (key, ms) in THREAD_KEYS.iter().zip(p.thread) {
        let _ = write!(out, " {key}={:.2}", avg(ms));
    }
    out.push_str(" |");
    for (key, ms) in RENDER_PHASES.iter().zip(p.phases) {
        let _ = write!(out, " r_{key}={:.2}", avg(ms));
    }
    let mut segment = "";
    // (read by part, not zipped with `ALL`: see above)
    for part in Part::ALL {
        if part.prefix() != segment {
            segment = part.prefix();
            out.push_str(" |");
        }
        let _ = write!(out, " {segment}{}={:.2}", part.key(), avg(p.parts.0[part as usize]));
    }
    let _ = write!(
        out,
        " ui_shapes={:.0} ui_meshes={:.0} ui_vertices={:.0} ui_vertices_max={}",
        count(p.ui[0]),
        count(p.ui[1]),
        count(p.ui[2]),
        p.ui_vertices_max
    );
    out.push_str(&outside_text(p.outside_draws, p.outside_ms, p.outside_ms_max, n));
    let gpu_n = p.gpu_frames.max(1) as f32;
    // without the elements, the frames' own time
    let gpu = if p.gpu_frames > 0 {
        p.gpu.iter().sum::<f32>() / gpu_n
    } else {
        p.gpu_total / p.gpu_total_frames.max(1) as f32
    };
    let _ = write!(out, " | gpu={gpu:.2}");
    for (el, ms) in GpuElement::ALL.iter().zip(p.gpu) {
        let _ = write!(out, " g_{}={:.3}", el.key(), ms / gpu_n);
    }
    // DLSS frame generation's work, after the frame's and not in
    // gpu: averaged over the packets that brought an FG harvest
    // (its sum's own sample set, not every timed frame)
    let _ = write!(out, " g_fg={:.3}", p.gpu_fg / p.gpu_fg_frames.max(1) as f32);
    // the GPU's time outside the passes, not in gpu either (gpu_outside.rs):
    // between two frames, the streamed copies before the passes, the
    // interface after them; average and longest
    for (i, key) in GpuOutside::KEYS.iter().enumerate() {
        let frames = p.outside.frames[i].max(1) as f32;
        let _ = write!(
            out,
            " g_{key}={:.3} g_{key}_max={:.2}",
            p.outside.sum_ms[i] / frames,
            p.outside.max_ms[i]
        );
    }
    // the ray-traced passes alone (inside g_effects; 0 while off)
    let _ = write!(out, " g_traced={:.3}", p.gpu_traced / gpu_n);
    // the rest of g_effects, beside g_ssao, g_contact, g_traced and g_soft
    for (key, ms) in ["planar", "probe", "copy", "ssr"].iter().zip(p.gpu_effects) {
        let _ = write!(out, " g_{key}={:.3}", ms / gpu_n);
    }
    // g_probe in parts; what a capture pass draws, on average
    for (key, ms) in ["probe_shadow", "probe_radiance", "probe_irradiance", "probe_filter"]
        .iter()
        .zip(p.gpu_probe)
    {
        let _ = write!(out, " g_{key}={:.3}", ms / gpu_n);
    }
    let captures = p.probe_captures.max(1) as f32;
    let _ = write!(
        out,
        " probe_draws={:.0} probe_shadow_draws={:.0} probe_tris_k={:.1}",
        p.probe_counts[0] as f32 / captures,
        p.probe_counts[1] as f32 / captures,
        p.probe_counts[2] as f32 / captures / 1000.0
    );
    // g_weather in parts
    for (key, ms) in ["shelter", "weather_memory", "wet_ground", "drops", "fog", "debris", "deep_snow"]
        .iter()
        .zip(p.gpu_weather)
    {
        let _ = write!(out, " g_{key}={:.3}", ms / gpu_n);
    }
    // shadows and depth in detail: culling, cascades, prepass; then the
    // casters of each cascade
    let shadow_n = p.gpu_shadow_frames.max(1) as f32;
    for (key, ms) in ["cull", "shadow0", "shadow1", "shadow2", "depth"].iter().zip(p.gpu_shadow) {
        let _ = write!(out, " g_{key}={:.3}", ms / shadow_n);
    }
    // with MSAA, the prepass of the multisampled depth (inside g_shadows_depth too)
    let _ = write!(out, " g_depth_msaa={:.3}", p.gpu_depth[1] / gpu_n);
    // the ambient occlusion alone (inside g_effects)
    let _ = write!(out, " g_ssao={:.3}", p.gpu_ssao / gpu_n);
    // the contact shadows alone (inside g_effects)
    let _ = write!(out, " g_contact={:.3}", p.gpu_contact / gpu_n);
    // the volumetric clouds' compute alone (inside g_terrain_sky; 0 while off)
    let _ = write!(out, " g_clouds={:.3}", p.gpu_clouds / gpu_n);
    // the soft sun shadows alone (inside g_effects)
    let _ = write!(out, " g_soft={:.3}", p.gpu_soft / gpu_n);
    // the bloom levels alone (inside g_post)
    let _ = write!(out, " g_bloom={:.3}", p.gpu_bloom / gpu_n);
    // the far terrain's draws alone (inside g_objects; 0 while off), its
    // patches and the video memory it holds
    let _ = write!(
        out,
        " g_far={:.3} far_patches={} far_tris={} far_vram_mb={:.1}",
        p.gpu_far / gpu_n,
        p.far_terrain.0,
        p.far_terrain.1,
        p.far_terrain.2 as f64 / 1e6
    );
    let _ = write!(out, " | shadow_path={}", aurora_render::shadow_cull::path_name(p.shadow_path));
    for (key, by_cascade, unit) in [
        ("sd", p.shadow[0], 1.0),
        ("sd_cpu", p.shadow[1], 1.0),
        ("st_k", p.shadow[2], 1000.0),
        ("sd_rig", p.shadow[3], 1.0),
        ("st_rig_k", p.shadow[4], 1000.0),
    ] {
        for (k, v) in by_cascade.iter().enumerate() {
            let _ = write!(out, " {key}{k}={:.0}", count(*v) / unit);
        }
    }
    let s = &p.scene;
    let _ = write!(
        out,
        " | draws={:.0} calls={:.0} tris_k={:.0} shadow_draws={:.0} particles={:.0} occluded={:.0} cull={} \
         blend={:.0} blend_tris_k={:.0} blend_early={:.2} blend_glow={:.0} glow_alpha={:.0} lights={:.0} light_tiles={:.2} probes={:.0} | objects={:.0} visible={:.0} synced={:.0} anchored={:.0} movers={:.0} flexies={:.0} flexies_held={:.0} rebuilt={:.1} posed={:.1} \
         records_kb={:.1} palettes_kb={:.1} cull_kb={:.1} vertices_kb={:.1} journal_kb={:.1} | textures={} texture_mb={} texture_pages={} pages_mb={} geometry_mb={} \
         jobs={:.0} geom_pending={:.0} sync_backlog={:.0}",
        count(p.draws),
        count(p.calls),
        count(p.triangles) / 1000.0,
        count(p.shadow_draws),
        count(p.particles),
        count(p.occluded),
        if p.gpu_cull { "gpu" } else { "cpu" },
        count(s[5]),
        count(p.blend_triangles) / 1000.0,
        p.blend_early as f32 / n,
        count(s[6]),
        count(s[7]),
        count(p.lights),
        p.light_tiles as f32 / n,
        count(p.probes),
        count(s[0]),
        count(s[1]),
        count(s[2]),
        count(s[11]),
        count(s[14]),
        count(s[12]),
        count(s[13]),
        count(s[3]),
        count(s[4]),
        count(p.records_bytes) / 1024.0,
        count(p.palette_bytes) / 1024.0,
        count(p.cull_bytes) / 1024.0,
        count(p.vertex_bytes) / 1024.0,
        count(p.journal_bytes) / 1024.0,
        p.textures,
        p.texture_bytes >> 20,
        p.texture_pages,
        p.texture_page_bytes >> 20,
        p.geometry_bytes >> 20,
        count(s[8]),
        count(s[9]),
        count(s[10]),
    );
    out.push_str(&memory_text(&p.memory, p.rebuilds));
    out.push_str(&steps_text(&p.steps, n));
    out
}

/// Named steps shown in a summary.
const STEPS_SHOWN: usize = 24;

/// The costliest named steps of the period (`step`), per frame, longest
/// first: ` | steps: name=ms …`, `-` when none took 0.01 ms a frame.
fn steps_text(steps: &[(&str, f32)], frames: f32) -> String {
    let mut top: Vec<(&str, f32)> = steps
        .iter()
        .map(|(name, ms)| (*name, ms / frames))
        .filter(|(_, ms)| *ms >= 0.01)
        .collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = String::from(" | steps:");
    if top.is_empty() {
        out.push_str(" -");
    }
    for (name, ms) in top.into_iter().take(STEPS_SHOWN) {
        let _ = write!(out, " {name}={ms:.2}");
    }
    out
}

/// The video memory work of the period, totals: what can keep the GPU or
/// its driver busy outside the passes (RenderStats::memory_work).
fn memory_text(m: &MemoryWork, rebuilds: u32) -> String {
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    format!(
        " | w_staged_mb={:.1} w_moved_mb={:.1} w_pages_new={} w_pages_new_mb={:.0} w_pages_freed={} w_pages_freed_mb={:.0} \
         w_rebuilds={rebuilds} w_grown_mb={:.0} w_ui_tex_kb={:.0}",
        mb(m.staged_bytes),
        mb(m.moved_bytes),
        m.pages_new,
        mb(m.pages_new_bytes),
        m.pages_freed,
        mb(m.pages_freed_bytes),
        mb(m.grown_bytes),
        m.ui_texture_bytes as f64 / 1024.0,
    )
}

/// AURORA_PROFILE is set.
fn profiling() -> bool {
    static PROFILING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PROFILING.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some())
}

/// Whether the named steps are collected (`step`): while a frame profile
/// logs its summaries, from AURORA_PROFILE or turned on later (Dev
/// Toolbox P6), so that a summary's `steps:` is never empty for want of
/// collecting them.
static COLLECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn collecting() -> bool {
    COLLECTING.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// The named steps of the frame so far (`step`).
    static STEPS: std::cell::RefCell<Vec<(&'static str, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Add the time since `started` to the step `name` of this frame, while
/// profiling: the summary lists the costliest steps of the main thread
/// (`steps:`), finer than its parts (the windows' `timed!` calls, the
/// pieces of the bars and of the name tags). Returns now, the start of
/// the next step.
pub fn step(name: &'static str, started: Instant) -> Instant {
    // (nothing to read while not collecting: `started` stands for now)
    if !collecting() {
        return started;
    }
    let now = Instant::now();
    let ms = (now - started).as_secs_f32() * 1000.0;
    STEPS.with_borrow_mut(|steps| add_step(steps, name, ms));
    now
}

/// The font atlas's fill at the last frame, while profiling (`f32` bits).
static ATLAS_FILL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The font atlas's height at the last frame, in pixels, while profiling.
static ATLAS_HEIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Notes in the log, while profiling, a font atlas egui emptied: at 80 %
/// full it forgets every glyph and every laid-out text (epaint's
/// `Fonts::begin_pass`), and the texts of that frame are laid out and
/// drawn again from nothing. Called once a frame, after the name tags.
pub fn font_atlas(ctx: &egui::Context) {
    use std::sync::atomic::Ordering;
    if !collecting() {
        return;
    }
    let (fill, height) = ctx.fonts(|f| (f.font_atlas_fill_ratio(), f.font_image_size()[1]));
    let was = f32::from_bits(ATLAS_FILL.swap(fill.to_bits(), Ordering::Relaxed));
    // egui makes a new atlas, 32 pixels tall, when it empties it
    // (GlyphAtlas::clear); otherwise the atlas only grows, and its fill can
    // fall then too (a square atlas doubling its height)
    if height < ATLAS_HEIGHT.swap(height, Ordering::Relaxed) {
        log::info!("font atlas emptied: {:.0} % full before, {:.0} % now", was * 100.0, fill * 100.0);
    }
}

/// A step timed until the end of its scope, while profiling: each turn of
/// a loop adds to its step, whichever way it leaves the turn.
pub struct Scope(Option<(&'static str, Instant)>);

impl Scope {
    pub fn new(name: &'static str) -> Self {
        Scope(collecting().then(|| (name, Instant::now())))
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some((name, started)) = self.0 {
            step(name, started);
        }
    }
}

fn add_step(steps: &mut Vec<(&'static str, f32)>, name: &'static str, ms: f32) {
    match steps.iter_mut().find(|(n, _)| *n == name) {
        Some((_, total)) => *total += ms,
        None => steps.push((name, ms)),
    }
}

/// A step of the frame that takes this long is named in the log while
/// profiling (AURORA_PROFILE): the laps say which part of the frame
/// stalled, this line says which call.
pub const SLOW_STEP: Duration = Duration::from_millis(20);

/// Log `name` when the step started at `started` took [`SLOW_STEP`] or
/// more, while profiling.
pub fn slow_step(name: &str, started: Instant) {
    if !profiling() {
        return;
    }
    let took = started.elapsed();
    if took >= SLOW_STEP {
        log::info!("slow step: {name} took {:.1} ms", took.as_secs_f64() * 1000.0);
    }
}

/// The start of a value's `Debug` text, at most `max` bytes, without
/// formatting the rest (an inventory reply can hold thousands of items).
pub fn debug_head(value: &dyn std::fmt::Debug, max: usize) -> String {
    struct Head(String, usize);
    impl Write for Head {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            let room = self.1.saturating_sub(self.0.len());
            if s.len() <= room {
                self.0.push_str(s);
                return Ok(());
            }
            let mut cut = room;
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.0.push_str(&s[..cut]);
            Err(std::fmt::Error)
        }
    }
    let mut head = Head(String::new(), max);
    let _ = write!(head, "{value:?}");
    head.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_head_stops_at_its_length() {
        let long: Vec<u32> = (0..100_000).collect();
        let head = debug_head(&long, 12);
        assert_eq!(head, "[0, 1, 2, 3,");
        assert_eq!(debug_head(&Some("é"), 7), "Some(\"");
        assert_eq!(debug_head(&3u8, 40), "3");
    }

    #[test]
    fn the_windows_outside_are_in_the_summary_only_when_one_was_drawn() {
        assert_eq!(outside_text(0, 0.0, 0.0, 240.0), "");
        // 120 draws in 240 frames, 0.3 ms each, 1.25 ms after the worst frame
        assert_eq!(outside_text(120, 36.0, 1.25, 240.0), " out_draws=0.50 out_ms=0.300 out_ms_max=1.25");
    }

    fn ms(m: u64) -> Duration {
        Duration::from_millis(m)
    }

    fn phase(key: &str) -> usize {
        RENDER_PHASES.iter().position(|k| *k == key).expect("a step of the renderer")
    }

    #[test]
    fn laps_cover_the_whole_frame() {
        let mut p = FrameProfile::new(true);
        let t = Instant::now();
        p.lap_at(Lap::Tail, t);
        p.lap_at(Lap::Between, t + ms(1));
        p.lap_at(Lap::Sync, t + ms(5));
        p.lap_at(Lap::Render, t + ms(12));
        p.lap_at(Lap::Tail, t + ms(20));
        assert_eq!(
            p.end_frame_at(&RenderStats::default(), &SceneCounts::default(), &Parts::default(), t + ms(20)),
            None
        );
        let f = &p.period.frame_ms;
        assert_eq!(f.len(), 1);
        assert!((f[0] - 20.0).abs() < 0.01, "{f:?}");
        assert!((p.period.laps[Lap::Sync as usize] - 4.0).abs() < 0.01);
        assert!((p.period.laps[Lap::Render as usize] - 7.0).abs() < 0.01);
    }

    #[test]
    fn summary_once_a_second_with_averages() {
        let mut p = FrameProfile::new(true);
        let t = Instant::now();
        let render = RenderStats {
            draws: 100,
            draw_calls: 40,
            records_uploaded: 2048,
            texture_bytes: 3 << 20,
            texture_pages: 12,
            texture_page_bytes: 5 << 20,
            ..Default::default()
        };
        let scene = SceneCounts {
            synced: 30,
            anchored: 7,
            flexies: 4,
            flexies_held: 9,
            movers: 5,
            posed: 2,
            ..Default::default()
        };
        let mut lines = Vec::new();
        for i in 0..=50u64 {
            p.lap_at(Lap::Sync, t + ms(i * 20));
            if let Some(l) = p.end_frame_at(&render, &scene, &Parts::default(), t + ms(i * 20)) {
                lines.push(l);
            }
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        assert!(l.starts_with("fps=51.0 frame=19.61"), "{l}");
        assert!(l.contains(" calls=40 "), "{l}");
        assert!(l.contains(" r_finish=0.00 ") && l.contains(" g_objects=0.000 "), "{l}");
        assert!(
            l.contains(
                " g_depth=0.000 g_depth_msaa=0.000 g_ssao=0.000 g_contact=0.000 g_clouds=0.000 g_soft=0.000 g_bloom=0.000 g_far=0.000 far_patches=0 far_tris=0 far_vram_mb=0.0 | shadow_path="
            ),
            "{l}"
        );
        assert!(
            l.contains(" synced=30 anchored=7 movers=5 flexies=4 flexies_held=9 rebuilt="),
            "{l}"
        );
        assert!(l.contains(" posed=2.0 "), "{l}");
        assert!(l.contains(" records_kb=2.0 "), "{l}");
        assert!(
            l.contains(" | thread=off packet=0.00 wait_render=0.00 rt_frame=0.00 rt_idle=0.00 pace=0.00 input=0.00 | r_acquire="),
            "{l}"
        );
        assert!(l.contains(" texture_mb=3 texture_pages=12 pages_mb=5 "), "{l}");
    }

    /// What the blended faces draw and what a lit fragment may walk, and
    /// which of the compared paths drew the frames.
    #[test]
    fn summary_counts_the_blended_faces_and_the_lights() {
        let mut p = FrameProfile::new(true);
        let t = Instant::now();
        let scene = SceneCounts {
            blend: 318,
            blend_glow: 21,
            ..Default::default()
        };
        let mut lines = Vec::new();
        for i in 0..=50u64 {
            let render = RenderStats {
                blend_triangles: 250_000,
                blend_early_discard: i % 2 == 0,
                lights: 64,
                light_tiles: true,
                probes: 16,
                ..Default::default()
            };
            if let Some(l) = p.end_frame_at(&render, &scene, &Parts::default(), t + ms(i * 20)) {
                lines.push(l);
            }
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        // (26 of the 51 frames dropped the invisible fragments early)
        assert!(
            lines[0].contains(
                " blend=318 blend_tris_k=250 blend_early=0.51 blend_glow=21 glow_alpha=0 lights=64 light_tiles=1.00 probes=16 | objects="
            ),
            "{}",
            lines[0]
        );
        // the paths compared by `alt` change with the summaries, one in three
        assert_eq!(p.periods, 1);
    }

    #[test]
    fn summary_names_the_step_of_a_slow_frame() {
        let mut p = FrameProfile::new(true);
        let t = Instant::now();
        let mut render = RenderStats::default();
        let mut lines = Vec::new();
        let mut at = t;
        for i in 0..=50u64 {
            // one frame in 50 spends 6 ms in the media step, the others 0.1
            let media = if i == 25 { 6 } else { 0 };
            p.lap_at(Lap::Sync, at);
            at += ms(media) + Duration::from_micros(100);
            p.lap_at(Lap::Media, at);
            at += ms(20);
            p.lap_at(Lap::Render, at);
            render.cpu_phases[1] = if i == 10 { 1.5 } else { 0.2 };
            let mut parts = Parts::default();
            parts.add(Part::Upload, if i == 30 { 1.25 } else { 0.1 });
            parts.add(Part::SyncMoves, 0.5);
            if let Some(l) = p.end_frame_at(&render, &SceneCounts::default(), &parts, at) {
                lines.push(l);
            }
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        let key = format!("r_{}", RENDER_PHASES[1]);
        let max = l.split(" | max: ").nth(1).and_then(|s| s.split(" |").next()).unwrap_or_default();
        assert!(max.starts_with("render=20.00 media=6.10 "), "{max}");
        assert!(max.ends_with(&format!(" {key}=1.50 s_upload=1.25")), "{max}");
        assert!(l.contains(" s_upload=0.12 "), "{l}");
        // the parts of the scene sync are listed with the streaming ones
        assert!(
            l.contains(
                " s_sync_prep=0.00 s_sync_materials=0.00 s_sync_lod=0.00 s_sync_list=0.00 s_sync_plan=0.00 s_sync_masks=0.00 s_sync_moves=0.50 s_sync_fulls=0.00 s_sync_arrivals=0.00 s_sync_backlog=0.00 s_sync_arrivals_after=0.00 s_sync_check=0.00 s_sync_avatars=0.00 s_sync_anchors=0.00 s_sync_flexibles=0.00 s_sync_tables=0.00 s_sync_geom_gc=0.00 s_sync_alpha=0.00 "
            ),
            "{l}"
        );
        assert!(l.contains(" sync_backlog=0 | w_staged_mb=0.0 "), "{l}");
        assert!(!max.contains("sync="), "{max}");
        // nothing over 1 ms
        let quiet = summary(&Period::default(), PERIOD);
        assert!(quiet.contains(" | max: - |"), "{quiet}");
    }

    /// The video memory work of the second is summed, and the GPU's time
    /// outside the passes averaged over the frames measured.
    #[test]
    fn summary_sums_the_memory_work_and_the_gpu_outside_the_passes() {
        let mut p = FrameProfile::new(true);
        let mut at = Instant::now();
        let mut lines = Vec::new();
        for i in 0..=50u64 {
            p.lap_at(Lap::Sync, at);
            at += ms(20);
            p.lap_at(Lap::Render, at);
            let mut render = RenderStats::default();
            if i == 10 || i == 30 {
                render.memory_work = MemoryWork {
                    staged_bytes: 3 << 20,
                    moved_bytes: 1 << 20,
                    pages_new: 1,
                    pages_new_bytes: 30 << 20,
                    pages_freed: 2,
                    pages_freed_bytes: 8 << 20,
                    rebuilt: true,
                    grown_bytes: 0,
                    ui_texture_bytes: 2048,
                };
            }
            if i == 20 {
                let mut o = GpuOutside::default();
                o.add([Some(2.0), Some(0.5), Some(0.25)]);
                o.add([Some(14.0), None, Some(0.25)]);
                render.gpu_outside = Some(o);
            }
            if let Some(l) = p.end_frame_at(&render, &SceneCounts::default(), &Parts::default(), at) {
                lines.push(l);
            }
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        assert!(
            l.contains(
                " | w_staged_mb=6.0 w_moved_mb=2.0 w_pages_new=2 w_pages_new_mb=60 w_pages_freed=4 w_pages_freed_mb=16 \
                 w_rebuilds=2 w_grown_mb=0 w_ui_tex_kb=4"
            ),
            "{l}"
        );
        assert!(
            l.contains(" g_between=8.000 g_between_max=14.00 g_copies=0.500 g_copies_max=0.50 g_interface=0.250 g_interface_max=0.25 "),
            "{l}"
        );
    }

    #[test]
    fn summary_tells_the_two_threads_apart() {
        let mut p = FrameProfile::new(true);
        let t = Instant::now();
        let finish = phase("finish");
        let mut lines = Vec::new();
        let mut at = t;
        for i in 0..1000u64 {
            // main thread: 3 ms of simulation, then `render` = 0.1 ms of
            // packet + 1 ms waiting for the render thread; one frame of the
            // second waits 4 ms behind a slow render thread frame
            let wait = if i == 20 { 4.0 } else { 1.0 };
            p.lap_at(Lap::Tail, at);
            at += ms(3);
            p.lap_at(Lap::Sync, at);
            at += Duration::from_micros(100 + (wait * 1000.0) as u64);
            p.lap_at(Lap::Render, at);
            let mut render = RenderStats {
                render_thread: true,
                packet_ms: 0.1,
                wait_render_ms: wait,
                // render thread: 4 ms a frame, of which 2.5 in finish; it
                // never waits for the main thread here
                thread_ms: if i == 20 { 7.0 } else { 4.0 },
                thread_idle_ms: 0.0,
                journal_bytes: 4096,
                ..Default::default()
            };
            render.cpu_phases[finish] = 2.5;
            if let Some(l) = p.end_frame_at(&render, &SceneCounts::default(), &Parts::default(), at) {
                lines.push(l);
                break;
            }
        }
        // 245 frames of 4.1 ms (one of 7.1) in the second
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        // the main thread laps: `render` holds the packet and the wait
        assert!(l.contains(" sync=3.00 "), "{l}");
        assert!(l.contains(" render=1.11 "), "{l}");
        // the meeting of the two threads, then the render thread steps
        assert!(
            l.contains(" | thread=on packet=0.10 wait_render=1.01 rt_frame=4.01 rt_idle=0.00 pace=0.00 input=0.00 | r_acquire=0.00 "),
            "{l}"
        );
        assert!(l.contains(" r_finish=2.50 "), "{l}");
        assert!(l.contains(" journal_kb=4.0 "), "{l}");
        // the slow frame is named on both sides
        let max = l.split(" | max: ").nth(1).and_then(|s| s.split(" |").next()).unwrap_or_default();
        assert!(max.contains("rt_frame=7.00") && max.contains("wait_render=4.00"), "{max}");
        assert!(max.contains("render=4.10"), "{max}");
    }

    #[test]
    fn summary_details_the_interface_and_names_the_steps_that_waited() {
        let mut p = FrameProfile::new(true);
        let rate = thread_cpu::cycles_per_ms();
        let mut lines = Vec::new();
        let (mut at, mut cycles) = (Instant::now(), 0u64);
        for i in 0..=50u64 {
            p.lap_cpu_at(Lap::Sync, at, cycles);
            // the interface works 1 ms a frame; in one frame it also waits
            // 5 ms (for a lock, for a core)
            at += ms(if i == 7 { 6 } else { 1 });
            cycles += rate as u64;
            p.lap_cpu_at(Lap::Ui, at, cycles);
            // the limiter sleeps: a wait by design, not reported
            at += ms(19);
            p.lap_cpu_at(Lap::Limiter, at, cycles);
            let mut parts = Parts::default();
            parts.add(Part::UiTags, 0.25);
            parts.add(Part::ParamsPartSim, if i == 5 { 1.5 } else { 0.5 });
            parts.add(Part::UiPass, if i == 7 { 5.75 } else { 0.75 });
            // nonzero on parts the trace lays out of discriminant
            // order: their summary labels must stay theirs
            parts.add(Part::ParamsWaterScan, 2.0);
            parts.add(Part::ListsHuds, 3.0);
            // render thread: one `finish` waited 2.5 ms; the swapchain wait
            // of `acquire` is by design too
            let mut render = RenderStats {
                ui_shapes: 600,
                ui_meshes: 40,
                ui_vertices: if i == 3 { 90_000 } else { 20_000 },
                ..Default::default()
            };
            render.cpu_waits[phase("finish")] = if i == 9 { 2.5 } else { 0.0 };
            render.cpu_waits[phase("acquire")] = 8.0;
            if let Some(l) = p.end_frame_at(&render, &SceneCounts::default(), &parts, at) {
                lines.push(l);
            }
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        // the parts of the interface have their own segment, with its counts
        // so have the parts of the frame parameters, before it
        assert!(
            l.contains(" s_sync_alpha=0.00 | p_screen=0.00 p_env=0.00 p_mirror=0.00 p_water=0.00 p_water_follow=0.00 p_water_advance=0.00 p_water_crash=0.00 p_water_drip=0.00 p_water_update=0.00 p_water_ground=0.00 p_water_shelter=0.00 p_water_shore=0.00 p_water_bake=0.00 p_water_submit=0.00 p_water_collect=0.00 p_water_bake_worker=0.00 p_water_contacts=0.00 p_water_held=0.00 p_water_scan=2.00 p_water_ride=0.00 p_part_sources=0.00 p_part_sim=0.52 "),
            "{l}"
        );
        assert!(l.contains(" p_part_tail=0.00 p_lights=0.00 p_probes=0.00 | e_loading=0.00 e_rez=0.00 e_lod_fades=0.00 e_clouds=0.00 e_lost_textures=0.00 e_lines=0.00 | l_overlays=0.00 l_terrain=0.00 l_avatars=0.00 l_candidates=0.00 l_faces=0.00 l_merge=0.00 l_usage=0.00 l_preview=0.00 l_weeds=0.00 l_paused=0.00 l_huds=3.00 | a_setup=0.00 a_input=0.00 a_audio=0.00 a_route=0.00 a_sounds=0.00 a_move=0.00 a_matrices=0.00 a_cull=0.00 a_still=0.00 | u_bars=0.00 u_tags=0.25 "), "{l}");
        // the reordered parts keep their own values (not their
        // neighbours' in the trace order)
        assert!(l.contains("p_water_scan=2.00"), "{l}");
        assert!(l.contains("l_huds=3.00"), "{l}");
        assert!(
            l.contains(" u_pass=0.85 | m_pre=0.00 m_packet=0.00 m_wait=0.00 m_inline=0.00 m_post=0.00 | v_pose_setup=0.00 v_pose_prep=0.00 v_pose_eval=0.00 v_pose_publish=0.00 | n_drain=0.00 n_apply=0.00 n_inventory=0.00 n_skeleton=0.00 | b_after_tail=0.00 b_polls=0.00 | u_prep_labels=0.00 u_prep_footprints=0.00 | h_hover_pick=0.00 | m_gpu_wait=0.00 ui_shapes=600 ui_meshes=40 ui_vertices=21373 ui_vertices_max=90000 | gpu="),
            "{l}"
        );
        let segment = |name: &str| l.split(name).nth(1).and_then(|s| s.split(" |").next()).unwrap_or_default();
        assert!(segment(" | max: ").contains(" u_pass=5.75"), "{l}");
        assert!(segment(" | max: ").contains(" p_part_sim=1.50"), "{l}");
        // where the thread's CPU time is unknown, only the render thread's
        // waits (given here) are listed
        let waited = if rate > 0.0 { "ui=5.00 r_finish=2.50" } else { "r_finish=2.50" };
        assert_eq!(segment(" | off_cpu: "), waited, "{l}");
        let quiet = summary(&Period::default(), PERIOD);
        assert!(quiet.contains(" | off_cpu: - | thread=off "), "{quiet}");
    }

    #[test]
    fn p95_ignores_the_rare_slow_frames() {
        let mut v = vec![10.0; 99];
        v.push(100.0);
        assert_eq!(p95(&v), 10.0);
        assert_eq!(p95(&[]), 0.0);
        assert_eq!(p95(&[3.0]), 3.0);
    }

    #[test]
    fn extra_targets_parse_from_the_env_list() {
        assert_eq!(parse_extra(None), Extra::default());
        assert_eq!(parse_extra(Some("")), Extra::default());
        assert_eq!(
            parse_extra(Some("objects")),
            Extra {
                objects: true,
                avatars: false
            }
        );
        assert_eq!(
            parse_extra(Some("avatars,objects")),
            Extra {
                objects: true,
                avatars: true
            }
        );
        assert_eq!(
            parse_extra(Some(" objects , shaders ")),
            Extra {
                objects: true,
                avatars: false
            }
        );
        assert_eq!(
            parse_extra(Some("all")),
            Extra {
                objects: true,
                avatars: true
            }
        );
    }

    #[test]
    fn note_slow_keeps_the_three_costliest() {
        let mut list: Vec<(Instant, String, f32)> = Vec::new();
        let at = Instant::now();
        for (name, ms) in [("a", 1.0), ("b", 5.0), ("c", 3.0), ("d", 2.0), ("e", 0.5)] {
            note_slow_ms(&mut list, name.to_string(), at, ms);
        }
        let mut kept: Vec<(&str, f32)> = list.iter().map(|(_, n, ms)| (n.as_str(), *ms)).collect();
        kept.sort_by(|x, y| x.0.cmp(y.0));
        assert_eq!(kept, vec![("b", 5.0), ("c", 3.0), ("d", 2.0)]);
    }

    #[test]
    fn slow_frames_count_the_hitches() {
        let mut v = vec![6.4; 98];
        v.extend([10.5, 10.0, 9.0]);
        assert_eq!(slow_frames(&v), 2);
        assert_eq!(slow_frames(&[6.4; 10]), 0);
        assert_eq!(slow_frames(&[]), 0);
    }

    #[test]
    fn frame_histogram_counts_by_whole_millisecond() {
        let mut v = vec![8.3; 118];
        v.extend([9.99, 14.2, 250.0, 120.0]);
        assert_eq!(frame_histogram(&v), "8:118,9:1,14:1,99:2");
        assert_eq!(frame_histogram(&[]), "-");
    }

    #[test]
    fn disabled_profile_records_nothing() {
        let mut p = FrameProfile::new(false);
        p.lap(Lap::Sync);
        p.end_frame(&RenderStats::default(), &SceneCounts::default(), &Parts::default());
        assert!(p.last.is_none());
        assert_eq!(p.period.frames, 0);
    }

    #[test]
    fn an_async_dump_writes_the_trace_off_thread() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-async-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.trace_path = Some(dir.join("nested").join("trace.json"));
        let path = p.dump_trace_async(false).expect("the dump starts");
        assert!(!p.trace_on(), "the recorder moved to the worker");
        p.join_trace_writer();
        let text = std::fs::read_to_string(&path).expect("the worker wrote the file");
        assert!(text.contains("\"traceEvents\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_trace_path_is_timestamped_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir");
        let stamp = "2026-12-16_164123";
        let first = default_trace_path_in(&dir, stamp);
        assert_eq!(first, dir.join("aurora-trace-2026-12-16_164123.json.gz"));
        std::fs::write(&first, "").expect("the first file");
        let second = default_trace_path_in(&dir, stamp);
        assert_eq!(second, dir.join("aurora-trace-2026-12-16_164123-2.json.gz"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_explicit_trace_path_is_exact_and_not_the_default() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-resolve-{}", std::process::id()));
        let explicit = dir.join("mine.json");
        let (path, is_default) = resolve_trace_path(Some(&explicit), &dir, "2026-12-16_164123");
        assert_eq!(path, explicit);
        assert!(!is_default);
        let (path, is_default) = resolve_trace_path(None, &dir, "2026-12-16_164123");
        assert_eq!(path, dir.join("aurora-trace-2026-12-16_164123.json.gz"));
        assert!(is_default);
    }

    #[test]
    fn pruning_keeps_only_the_newest_timestamped_traces() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir");
        for i in 1..=12 {
            std::fs::write(dir.join(format!("aurora-trace-2026-12-16_0000{i:02}.json")), "").expect("a trace file");
        }
        std::fs::write(dir.join("aurora-trace-2026-12-16_000013.json.gz"), "").expect("a gz trace file");
        std::fs::write(dir.join("aurora-trace-2026-12-16_000014.json.gz"), "").expect("a gz trace file");
        std::fs::write(dir.join("aurora-trace-2026-12-16_000014-2.json.gz"), "").expect("a same-second trace file");
        std::fs::write(dir.join("aurora-trace.json"), "").expect("the fixed file");
        std::fs::write(dir.join("aurora-trace-notes.json"), "").expect("the user's own file");
        std::fs::write(dir.join("aurora.log"), "").expect("the log file");
        // 15 generated traces, one protected and counted toward
        // the ten kept: 14 candidates, keep 9, so the five oldest
        // unprotected (.json.gz and the -2 suffix counted too) are
        // deleted
        assert_eq!(
            prune_old_traces(&dir, 10, Some(&dir.join("aurora-trace-2026-12-16_000001.json"))),
            5
        );
        assert!(
            dir.join("aurora-trace-2026-12-16_000001.json").exists(),
            "the just-written trace is protected even when its name sorts oldest"
        );
        assert!(!dir.join("aurora-trace-2026-12-16_000002.json").exists());
        assert!(!dir.join("aurora-trace-2026-12-16_000003.json").exists());
        assert!(!dir.join("aurora-trace-2026-12-16_000005.json").exists());
        assert!(!dir.join("aurora-trace-2026-12-16_000006.json").exists());
        assert!(
            dir.join("aurora-trace-2026-12-16_000014-2.json.gz").exists(),
            "the same-second suffix sorts after its base"
        );
        assert!(dir.join("aurora-trace-2026-12-16_000012.json").exists());
        assert!(dir.join("aurora-trace-2026-12-16_000013.json.gz").exists());
        assert!(dir.join("aurora-trace-2026-12-16_000014.json.gz").exists());
        assert!(
            dir.join("aurora-trace.json").exists(),
            "the fixed env file is not a timestamped trace"
        );
        assert!(
            dir.join("aurora-trace-notes.json").exists(),
            "a user's own aurora-trace- file is never pruned"
        );
        assert!(dir.join("aurora.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_gzipped_trace_round_trips() {
        use std::io::Read as _;
        let dir = std::env::temp_dir().join(format!("aurora-trace-gzip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("trace.json.gz");
        let rec = crate::profile_trace::Recorder::default();
        write_trace_file(&rec, &path, 0, false).expect("the gzipped write");
        let bytes = std::fs::read(&path).expect("the trace");
        assert_eq!(bytes[..2], [0x1f, 0x8b], "gzip magic");
        let mut text = String::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_string(&mut text)
            .expect("the round trip");
        assert_eq!(text, rec.to_json());
        // a plain .json name stays plain JSON
        let plain = dir.join("trace.json");
        write_trace_file(&rec, &plain, 0, false).expect("the plain write");
        assert_eq!(std::fs::read_to_string(&plain).expect("the plain trace"), rec.to_json());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_finished_manual_dump_is_collected_once_with_its_path() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.trace_path = Some(dir.join("trace.json"));
        let path = p.dump_trace_async(false).expect("the dump starts");
        let mut result = None;
        for _ in 0..500 {
            if let Some(done) = p.take_finished_trace() {
                result = Some(done);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (frames, written) = result.expect("the worker finishes").expect("the write succeeds");
        assert_eq!(written, path);
        assert_eq!(frames, 0, "no frame was recorded before the dump");
        assert!(p.take_finished_trace().is_none(), "collected once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replacement_profile_keeps_the_recording() {
        // the Dev Toolbox P6 switch recreates the profile; the P7
        // recording must carry over, not die with the old one
        let dir = std::env::temp_dir().join(format!("aurora-trace-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.trace_path = Some(dir.join("trace.json"));
        p.frame[Lap::Ui as usize] = 3.0;
        p.frame_cycles[Lap::Ui as usize] = 7;
        let mut replacement = FrameProfile::new(true);
        replacement.adopt_recording_from(&mut p);
        assert!(replacement.trace_on(), "the recording carried over");
        assert_eq!(replacement.frame[Lap::Ui as usize], 3.0, "the in-progress frame's laps cross too");
        assert_eq!(replacement.frame_cycles[Lap::Ui as usize], 7);
        assert!(!p.trace_on(), "the old profile no longer records");
        let path = replacement.dump_trace_async(false).expect("the dump starts");
        assert_eq!(path, dir.join("trace.json"));
        replacement.join_trace_writer();
        let text = std::fs::read_to_string(&path).expect("the carried recording wrote");
        assert!(text.contains("\"traceEvents\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn milestones_queued_before_recording_reach_its_trace() {
        // the login happened before P7 was switched on: its
        // milestones queue (bounded) and drain into the recording
        // when it starts, ahead of its first frame
        let mut p = FrameProfile::new(false);
        p.note_network_event(&NetEvent::Disconnected {
            reason: "connection lost".to_string(),
            lost: true,
        });
        p.note_network("login started", "");
        assert_eq!(p.net_pending.len(), 2);
        p.set_trace(true);
        p.drain_net_pending();
        let json = p.trace.as_ref().expect("recording").to_json();
        assert!(json.contains("\"name\":\"login / network\""), "{json}");
        assert!(json.contains("\"name\":\"disconnected\""), "{json}");
        assert!(json.contains("\"name\":\"login started\""), "{json}");
        let (gone, started) = (
            json.find("\"name\":\"disconnected\"").expect("disconnect"),
            json.find("\"name\":\"login started\"").expect("login"),
        );
        assert!(gone < started, "queue order kept: {json}");
        p.set_trace(false);
    }

    #[test]
    fn milestones_evicted_from_the_pending_queue_are_marked_in_the_trace() {
        // more arrivals than the pending queue keeps before recording:
        // the oldest are dropped and the recording's lane says how many
        let mut p = FrameProfile::new(false);
        let cap = crate::profile_trace::NET_MILESTONE_CAP;
        for i in 0..cap + 2 {
            p.note_network(&format!("m{i}"), "");
        }
        assert_eq!(p.net_pending.len(), cap);
        p.set_trace(true);
        p.drain_net_pending();
        let json = p.trace.as_ref().expect("recording").to_json();
        assert!(json.contains("\"name\":\"milestones truncated\""), "{json}");
        assert!(json.contains("\"dropped\":2"), "{json}");
        assert!(json.contains("\"name\":\"m2\""), "newest kept: {json}");
        assert!(!json.contains("\"name\":\"m0\""), "oldest dropped: {json}");
        p.set_trace(false);
    }

    #[test]
    fn exit_dump_waits_share_one_deadline() {
        // a pending writer detached at the bound does not reset the
        // deadline for the writer that follows it
        let mut p = FrameProfile::new(false);
        let deadline = Instant::now() + Duration::from_millis(60);
        let (tx1, rx1) = std::sync::mpsc::channel::<()>();
        let (tx2, rx2) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = rx1.recv();
            (1, Err("writing failed".to_string()), None)
        }));
        assert!(!p.join_writer(Some(deadline)), "the first writer is left at the bound");
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = rx2.recv();
            (2, Err("writing failed".to_string()), None)
        }));
        let after = Instant::now();
        assert!(!p.join_writer(Some(deadline)), "the second writer sees the same deadline");
        assert!(after.elapsed() < Duration::from_millis(50), "no second full wait");
        drop(tx1);
        drop(tx2);
    }

    #[test]
    fn the_exit_dump_starts_the_active_capture_before_waiting_for_an_older_writer() {
        // an older writer is still blocked at exit while a newer active
        // recording is due: the active capture's dump starts at once on
        // its own default path (never the explicit path the older writer
        // may have renamed into place), and is written once the older
        // writer releases inside the shared bound
        let dir = std::env::temp_dir().join(format!("aurora-trace-exit-side-by-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profiles = dir.join("profiles");
        std::fs::create_dir_all(&profiles).expect("temp profiles folder");
        let mut p = FrameProfile::new(false);
        p.trace_default_dir = Some(profiles.clone());
        p.trace_path = Some(dir.join("trace.json"));
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (1, Ok((1, std::path::PathBuf::from("older.json"))), None)
        }));
        p.set_trace(true);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(release_tx);
        });
        p.dump_trace_on_exit_within(Duration::from_secs(5));
        assert!(
            !dir.join("trace.json").exists(),
            "the active capture avoids the older writer's explicit path"
        );
        let created: Vec<_> = std::fs::read_dir(&profiles)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        assert_eq!(created.len(), 1, "the active capture was written under a default name: {created:?}");
        assert!(
            p.trace_writer.is_none() && p.trace_detached_writers.is_empty(),
            "every writer was joined inside the bound"
        );
        for path in created {
            let _ = std::fs::remove_file(path);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_exit_dump_call_shares_the_first_deadline() {
        // the quit frame fixes the exit deadline; the second call in
        // shutdown must not start a fresh bound on the same blocked writer
        let mut p = FrameProfile::new(false);
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (1, Ok((1, std::path::PathBuf::from("late.json"))), None)
        }));
        p.exit_deadline = Some(Instant::now() - Duration::from_millis(1));
        let started = Instant::now();
        p.dump_trace_on_exit_within(Duration::from_secs(30));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "the shared deadline is not restarted"
        );
        drop(release_tx);
        assert!(p.join_writer(None), "the released writer is joined");
    }

    #[test]
    fn an_older_writers_late_success_keeps_the_newer_retry() {
        // dump B (newer) failed and settled as the retry candidate;
        // dump A (older, detached at a bound) finishes afterwards
        // with a success: the result is still reported, but it must
        // not clear B's kept recording
        let mut p = FrameProfile::new(false);
        p.trace_dump_seq = 2;
        p.trace_settled_seq = 2;
        p.trace_snapshot = Some(crate::profile_trace::Recorder::default());
        p.trace_detached_writers
            .push(std::thread::spawn(|| (1, Ok((3, std::path::PathBuf::from("a.json"))), None)));
        while p.trace_detached_writers.first().is_some_and(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        p.queue_detached_finished();
        assert!(p.trace_snapshot.is_some(), "the newer failure's retry survives");
        assert_eq!(
            p.take_finished_trace(),
            Some(Ok((3, std::path::PathBuf::from("a.json")))),
            "the older success is still reported"
        );
        assert!(p.trace_snapshot.is_some(), "reporting it does not clear the retry either");
    }

    #[test]
    fn a_retried_captures_outcome_keeps_its_original_sequence() {
        // capture A (1) failed and is kept; capture B (2) failed
        // and settled after it; A's retry then succeeds under A's
        // reused sequence: B's candidate must survive. B's own
        // retry (same sequence) still settles its candidate.
        let mut snapshot: Option<crate::profile_trace::Recorder> = None;
        let mut snapshot_seq = 0u64;
        let mut settled = 0u64;
        let failed = Err("writing failed".to_string());
        let ok = Ok((0, std::path::PathBuf::new()));
        let rec = |snapshot: &mut Option<crate::profile_trace::Recorder>,
                   snapshot_seq: &mut u64,
                   settled: &mut u64,
                   seq: u64,
                   result: &Result<(usize, std::path::PathBuf), String>| {
            let mut kept = if result.is_ok() {
                None
            } else {
                Some(crate::profile_trace::Recorder::default())
            };
            FrameProfile::settle_retry(snapshot, snapshot_seq, settled, seq, result, &mut kept);
        };
        rec(&mut snapshot, &mut snapshot_seq, &mut settled, 1, &failed);
        assert_eq!((snapshot_seq, settled), (1, 1));
        rec(&mut snapshot, &mut snapshot_seq, &mut settled, 2, &failed);
        assert_eq!((snapshot_seq, settled), (2, 2));
        rec(&mut snapshot, &mut snapshot_seq, &mut settled, 1, &ok);
        assert!(snapshot.is_some(), "A's retry success leaves B eligible for retry");
        assert_eq!(snapshot_seq, 2);
        rec(&mut snapshot, &mut snapshot_seq, &mut settled, 2, &failed);
        assert!(snapshot.is_some(), "B's own retry refreshes its candidate");
        assert_eq!(snapshot_seq, 2);
        rec(&mut snapshot, &mut snapshot_seq, &mut settled, 2, &ok);
        assert!(snapshot.is_none(), "B's successful retry clears its candidate");
        assert_eq!(snapshot_seq, 0);
    }

    #[test]
    fn queued_milestones_are_not_drained_into_a_retry_snapshot() {
        // a login that happens while an older failed capture waits
        // for its retry: the retry writes that capture as taken;
        // the new login's milestones stay queued for the next
        // recording
        let mut p = FrameProfile::new(false);
        p.trace_snapshot = Some(crate::profile_trace::Recorder::default());
        p.note_network("login started", "");
        p.drain_net_pending();
        assert_eq!(p.net_pending.len(), 1, "still queued for the next recording");
        let snapshot = p.trace_snapshot.as_ref().expect("kept capture");
        assert!(!snapshot.to_json().contains("login started"), "not in the older capture");
        p.set_trace(true);
        p.drain_net_pending();
        let json = p.trace.as_ref().expect("recording").to_json();
        assert!(json.contains("\"name\":\"login started\""), "{json}");
        p.set_trace(false);
    }

    #[test]
    fn stopping_recording_clears_the_frame_start() {
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.lap(Lap::Ui);
        p.frame[Lap::Ui as usize] = 5.0;
        p.started = Some(Instant::now());
        assert!(p.frame_began.is_some());
        assert!(p.last.is_some());
        p.set_trace(false);
        assert!(p.started.is_none(), "the measurement period ends with the recording");
        assert!(p.frame_began.is_none(), "no stale began for the next recording");
        assert!(
            p.last.is_none(),
            "no stale baseline to stretch the next lap over the stopped interval"
        );
        assert!(
            p.frame.iter().all(|&ms| ms == 0.0),
            "the abandoned frame's laps do not lend themselves to the next frame"
        );
    }

    #[test]
    fn a_refused_dump_keeps_the_recording() {
        // a writer still running refuses the dump without taking the
        // recorder, so switching off again (or exiting) can retry
        let mut p = FrameProfile::new(false);
        // the fake writer stays open until the refusal is checked,
        // however long the test thread is descheduled for
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (1, Ok((0, std::path::PathBuf::new())), None)
        }));
        p.set_trace(true);
        let err = p.dump_trace_async(false).expect_err("the busy writer refuses");
        assert!(err.contains("still writing"), "{err}");
        assert!(p.trace_on(), "the recording is still on");
        drop(release_tx);
        p.join_trace_writer();
        let dir = std::env::temp_dir().join(format!("aurora-trace-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        p.trace_path = Some(dir.join("trace.json"));
        p.dump_trace_async(false).expect("the retry dumps");
        p.join_trace_writer();
        assert!(dir.join("trace.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_user_start_preserves_an_in_flight_dump_and_its_failed_capture() {
        let mut profile = FrameProfile::new(false);
        let (release, wait) = std::sync::mpsc::channel::<()>();
        profile.trace_writer = Some(std::thread::spawn(move || {
            let _ = wait.recv();
            (1, Err("write failed".to_owned()), Some(crate::profile_trace::Recorder::default()))
        }));

        assert!(profile.start_trace_preserving_capture().is_err());
        assert!(!profile.trace_on());
        drop(release);
        profile.join_trace_writer();
        assert!(profile.start_trace_preserving_capture().is_err());
        assert!(profile.trace_snapshot_pending());
        assert!(!profile.trace_on());
    }

    #[test]
    fn a_finished_dump_result_survives_the_next_dump_attempt() {
        // dump A finished but the frame-end poll has not shown it
        // yet; starting recording B and dumping must queue A's
        // result, not swallow it
        let mut p = FrameProfile::new(false);
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(|| (1, Ok((7, std::path::PathBuf::from("a.json"))), None)));
        while p.trace_writer.as_ref().is_some_and(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        p.set_trace(true);
        let dir = std::env::temp_dir().join(format!("aurora-trace-queued-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        p.trace_path = Some(dir.join("b.json"));
        p.dump_trace_async(false).expect("the dump of B starts");
        assert_eq!(
            p.take_finished_trace(),
            Some(Ok((7, std::path::PathBuf::from("a.json")))),
            "A's result is shown first"
        );
        let mut shown_b = None;
        for _ in 0..2000 {
            if let Some(result) = p.take_finished_trace() {
                shown_b = Some(result);
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(shown_b.expect("B's result follows").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_keeps_the_recording_for_a_retry() {
        // the parent is a file, so the write fails; the recording is
        // kept and a second dump (now writable) writes it instead of
        // refusing "not recording"
        let dir = std::env::temp_dir().join(format!("aurora-trace-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "").expect("the blocker file");
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.trace_path = Some(blocker.join("trace.json.gz"));
        let err_path = p.dump_trace_async(false).expect("the dump starts");
        assert!(err_path.starts_with(&blocker), "{}", err_path.display());
        let mut failed = None;
        for _ in 0..2000 {
            if let Some(result) = p.take_finished_trace() {
                failed = Some(result);
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(failed.expect("the failure is shown").is_err());
        p.trace_path = Some(dir.join("trace.json.gz"));
        p.dump_trace_async(false).expect("the retry starts from the kept recording");
        p.join_trace_writer();
        assert!(dir.join("trace.json.gz").exists(), "the retry wrote the kept recording");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blocked_failed_writer_is_joined_and_retried_on_exit() {
        // the writer is still blocked when the exit dump starts,
        // so its failure arrives through the join path rather than
        // the queue drain: the kept recording must survive that
        // path and become the exit retry
        let dir = std::env::temp_dir().join(format!("aurora-trace-exit-join-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.trace_path = Some(dir.join("trace.json"));
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (
                1,
                Err("writing failed".to_string()),
                Some(crate::profile_trace::Recorder::default()),
            )
        }));
        // released well after the join path has taken the writer's
        // handle and started waiting on it
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(release_tx);
        });
        p.dump_trace_on_exit();
        assert!(dir.join("trace.json").exists(), "the joined failure's recording was retried");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_successful_dump_settles_before_the_exit_retry() {
        // an older failed capture is kept while a newer dump
        // succeeds unpolled: at exit the success lands first and
        // clears the retry, instead of the retry overwriting it
        let dir = std::env::temp_dir().join(format!("aurora-trace-exit-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir");
        let mut p = FrameProfile::new(false);
        p.trace_path = Some(dir.join("trace.json"));
        p.trace_snapshot = Some(crate::profile_trace::Recorder::default());
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(|| (1, Ok((3, std::path::PathBuf::from("b.json"))), None)));
        while p.trace_writer.as_ref().is_some_and(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        p.dump_trace_on_exit();
        assert!(
            !dir.join("trace.json").exists(),
            "the older failure was not retried over the success"
        );
        assert!(!p.trace_snapshot_pending());
        // the poll still shows the successful dump afterwards
        assert_eq!(p.take_finished_trace(), Some(Ok((3, std::path::PathBuf::from("b.json")))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_joined_dump_keeps_its_recording_for_the_exit_retry() {
        // a manual dump still writing at exit fails: its kept
        // recording becomes the exit retry instead of being dropped
        let dir = std::env::temp_dir().join(format!("aurora-trace-exit-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.trace_path = Some(dir.join("trace.json"));
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(|| {
            (
                1,
                Err("writing failed".to_string()),
                Some(crate::profile_trace::Recorder::default()),
            )
        }));
        while p.trace_writer.as_ref().is_some_and(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        p.dump_trace_on_exit();
        assert!(dir.join("trace.json").exists(), "the exit retry wrote the kept recording");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_joined_failed_writer_keeps_its_recording_for_retry() {
        // the join path itself (not the queue drain): a writer still
        // blocked when `join_writer` takes its handle fails after
        // being released, and its kept recording must be available
        // as the retry candidate afterwards
        let mut p = FrameProfile::new(false);
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (
                1,
                Err("writing failed".to_string()),
                Some(crate::profile_trace::Recorder::default()),
            )
        }));
        // released well after the join path has taken the handle
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(release_tx);
        });
        assert!(p.join_writer(None), "the writer was joined");
        assert!(p.trace_snapshot.is_some(), "the failed recording is the retry candidate");
    }

    #[test]
    fn a_writer_left_at_the_bound_stays_tracked_until_joined() {
        // past the deadline the writer is detached but tracked: a
        // later join settles it instead of losing its result when
        // the handle dropped at the bound
        let mut p = FrameProfile::new(false);
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        p.trace_dump_seq = 1;
        p.trace_writer = Some(std::thread::spawn(move || {
            let _ = release_rx.recv();
            (
                1,
                Err("writing failed".to_string()),
                Some(crate::profile_trace::Recorder::default()),
            )
        }));
        assert!(!p.join_writer(Some(Instant::now())), "past the bound: left detached");
        assert!(p.trace_writer.is_none(), "the handle moved");
        assert_eq!(p.trace_detached_writers.len(), 1, "still tracked");
        drop(release_tx);
        for _ in 0..200 {
            if p.join_writer(None) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(p.trace_detached_writers.is_empty(), "settled");
        assert!(p.trace_snapshot.is_some(), "its failed recording is the retry candidate");
    }

    #[test]
    fn writing_never_replaces_a_default_trace_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir");
        let path = dir.join("aurora-trace-2026-12-16_000000.json");
        let rec = crate::profile_trace::Recorder::default();
        write_trace_file(&rec, &path, 0, true).expect("the first write commits");
        let first = std::fs::read(&path).expect("the trace");
        let err = write_trace_file(&rec, &path, 0, true).expect_err("the second write refuses");
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(std::fs::read(&path).expect("the trace again"), first, "the first trace is intact");
        write_trace_file(&rec, &path, 0, false).expect("an env path may replace");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("the dir")
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "no temp files left: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recording_from_the_switch_alone_dumps_on_exit() {
        let dir = std::env::temp_dir().join(format!("aurora-trace-exit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = FrameProfile::new(false);
        p.set_trace(true);
        p.trace_path = Some(dir.join("trace.json"));
        let t = Instant::now();
        p.lap_at(Lap::Between, t);
        p.lap_at(Lap::Ui, t + ms(1));
        p.lap_at(Lap::Tail, t + ms(2));
        let _ = p.end_frame_at(&RenderStats::default(), &SceneCounts::default(), &Parts::default(), t + ms(2));
        p.dump_trace_on_exit();
        let text = std::fs::read_to_string(dir.join("trace.json")).expect("the exit dump wrote the file");
        assert!(text.contains("\"name\":\"ui\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_profile_starts_without_the_steps_of_earlier_frames() {
        STEPS.with_borrow_mut(|steps| add_step(steps, "before", 1.0));
        let _profile = FrameProfile::new(true);
        assert!(STEPS.with_borrow(Vec::is_empty));
    }

    #[test]
    fn a_slow_frame_is_twice_the_median_a_few_times_a_period() {
        assert!(slow_frame_due(14.0, 7.0, 0));
        assert!(!slow_frame_due(13.9, 7.0, 0));
        assert!(!slow_frame_due(30.0, 7.0, SLOW_FRAMES_LOGGED));
        assert!(!slow_frame_due(30.0, 0.0, 0));
    }

    #[test]
    fn a_slow_frame_line_names_its_laps_and_its_steps_longest_first() {
        let mut frame = [0.0; LAPS];
        frame[Lap::Ui as usize] = 21.0;
        frame[Lap::Between as usize] = 0.5;
        let steps = [("options_count", 2.0), ("options_page", 17.5), ("tiny", 0.05)];
        let line = slow_frame_text(&frame, &[u64::MAX; LAPS], &steps, 6.9, None, None);
        assert!(line.starts_with("21.5 ms, median 6.9 | laps: "), "{line}");
        assert!(line.contains(&format!(" {}=21.0", Lap::Ui.key())), "{line}");
        assert!(!line.contains("off_cpu"), "no wait while the thread ran: {line}");
        assert!(line.ends_with(" | steps: options_page=17.5 options_count=2.0"), "{line}");
        assert!(slow_frame_text(&[0.0; LAPS], &[0; LAPS], &[], 1.0, None, None).ends_with(" | steps: -"));
    }

    #[test]
    fn a_slow_frame_line_names_the_laps_ended_on_an_efficiency_core() {
        let mut frame = [0.0; LAPS];
        frame[Lap::Sync as usize] = 9.0;
        frame[Lap::Ui as usize] = 4.0;
        let efficient = (1 << Lap::Sync as u32) | (1 << Lap::Ui as u32);
        let line = slow_frame_text(&frame, &[u64::MAX; LAPS], &[], 6.0, Some(efficient), None);
        let expected = format!(" | e_laps: {} {} | steps: -", Lap::Sync.key(), Lap::Ui.key());
        assert!(line.ends_with(&expected), "{line}");
        // read, and none on one; not read (one kind of core): nothing
        let line = slow_frame_text(&frame, &[u64::MAX; LAPS], &[], 6.0, Some(0), None);
        assert!(line.ends_with(" | e_laps: - | steps: -"), "{line}");
        let line = slow_frame_text(&frame, &[u64::MAX; LAPS], &[], 6.0, None, None);
        assert!(!line.contains("e_laps"), "{line}");
        // with cores kept for the frame, the laps that ended off them
        let line = slow_frame_text(&frame, &[u64::MAX; LAPS], &[], 6.0, Some(0), Some(1 << Lap::Sync as u32));
        let expected = format!(" | e_laps: - | off_r: {} | steps: -", Lap::Sync.key());
        assert!(line.ends_with(&expected), "{line}");
    }

    #[test]
    fn the_summary_tells_the_share_of_laps_on_efficiency_cores() {
        assert_eq!(cores_text(200, 25, 9, 0, 0), " | cores: main_e=12.5% frames_e=9");
        assert_eq!(cores_text(0, 0, 0, 0, 0), "", "not a hybrid processor");
        assert_eq!(cores_text(200, 0, 0, 200, 150), " | cores: main_e=0.0% frames_e=0 main_r=75.0%");
        assert_eq!(cores_text(0, 0, 0, 100, 100), " | cores: main_r=100.0%", "cores kept on one kind");
    }

    #[test]
    fn the_summary_lists_the_costliest_steps_per_frame() {
        let mut steps = Vec::new();
        for (name, ms) in [("a", 0.5), ("b", 2.0), ("a", 0.5), ("tiny", 0.01)] {
            add_step(&mut steps, name, ms);
        }
        assert_eq!(steps, [("a", 1.0), ("b", 2.0), ("tiny", 0.01)]);
        // over 2 frames, longest first, under 0.01 ms a frame left out
        assert_eq!(steps_text(&steps, 2.0), " | steps: b=1.00 a=0.50");
        assert_eq!(steps_text(&[], 2.0), " | steps: -");
        let many: Vec<(&str, f32)> = ["s"; STEPS_SHOWN + 6].iter().map(|n| (*n, 1.0)).collect();
        assert_eq!(steps_text(&many, 1.0).matches("s=").count(), STEPS_SHOWN);
    }
}
