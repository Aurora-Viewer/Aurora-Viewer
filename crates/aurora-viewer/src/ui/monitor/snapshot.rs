// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterperformance.cpp, newview/fsfloaterperformance.h,
//   newview/llfloaterperformance.cpp, newview/llfloaterperformance.h
//     Copyright (C) 2021, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What the resource monitor draws, gathered by the app every half second
//! (`app/monitor.rs`) and kept for a minute: the latest snapshot whole,
//! the history as the few numbers the graphs need.

use super::model::{Attribution, Column, RowId, Vram};
use crate::deep_profile::ProbeTotals;
use crate::disk_io::Origin;
use crate::sys_probe::{CpuSnapshot, ProcessMemory};
use std::collections::VecDeque;
use std::time::SystemTime;

/// Samples kept: a minute at one every half second.
pub const HISTORY: usize = 120;

/// The frame's parts as the compact view draws them (`perf.rs`): CPU and,
/// when the GPU times them, GPU (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameParts {
    pub cpu: [f32; 7],
    pub gpu: Option<[f32; aurora_render::GpuElement::ALL.len()]>,
    /// The frame's whole GPU time (ms): with `gpu`, its sum; without (Apple
    /// GPUs), the frame's own timing.
    pub gpu_total: Option<f32>,
    /// `gpu` is timed pass by pass (Apple GPUs): some elements are in others.
    pub gpu_by_pass: bool,
    /// The render thread's time per frame (ms); None without one.
    pub render_thread: Option<f32>,
    /// The rate the frame limit or the vertical sync holds the loop to
    /// (frames a second); 0 when neither holds it.
    pub held_fps: f32,
    /// The rate the frame rate's colour is read against
    /// (`bars::fps_target`); None when nothing holds the frames.
    pub fps_target: Option<f32>,
}

/// The texture streamer (scene/textures.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextureInfo {
    pub loaded: usize,
    pub total: usize,
    pub fetching: usize,
    pub decoding: usize,
    pub pending_upload: usize,
    pub uploads_frame: usize,
    pub upload_bytes_frame: u64,
    pub failing: usize,
    /// What the pages may hold, and the pressure step (texture_budget.rs).
    pub target: u64,
    pub pressure: u8,
    pub max_pressure: u8,
    /// The highest step held because the window stepped back, not because
    /// the memory is short (texture_budget::stepped_back).
    pub stepped_back: Option<crate::scene::texture_budget::SteppedBack>,
    /// Textures lowered on the GPU this session.
    pub reduced: u64,
    /// The budget follows the video memory (the setting).
    pub budget_auto: bool,
    /// Background jobs queued or running (decodes, geometry), meshes
    /// downloading.
    pub jobs: usize,
    pub meshes_fetching: usize,
}

/// The geometry arena and the GPU buffers written each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeometryInfo {
    pub allocated: u64,
    pub used: u64,
    pub pending: usize,
    pub records: usize,
    /// Bytes written per frame: draw records, skeleton palettes, culling
    /// tables, the render thread's journal.
    pub records_frame: u64,
    pub palettes_frame: u64,
    pub cull_frame: u64,
    pub journal_frame: u64,
}

/// Simulator UDP link and the latest monitored HTTP sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetInfo {
    pub in_kbps: f32,
    pub out_kbps: f32,
    pub ping_ms: u32,
    pub loss: f32,
    pub packets_in: f32,
    pub packets_out: f32,
    pub resent: u64,
    pub given_up: u64,
    pub unacked: u32,
    pub input_delay_ms: Option<f32>,
    pub loop_ms: f32,
    /// In-flight requests in the same HTTP sample as the by-kind rows.
    pub http_active: Option<u64>,
    pub assets_queued: u32,
    /// Corrections of the agent's position this session, and the largest
    /// (m); the longest an event waited over the last second (ms).
    pub corrections: (u64, f32),
    pub event_wait_ms: f32,
    /// Asset fetcher session totals (body bytes and failed requests).
    pub assets_downloaded: u64,
    pub assets_failed: u64,
    /// Asked of the simulator (kb/s) and the setting.
    pub throttle_asked: u32,
    pub throttle_setting: u32,
}

impl NetInfo {
    /// Add the same HTTP sample as the by-kind rows, once, to the UDP rate.
    pub fn with_http(mut self, probes: Option<&ProbeTotals>) -> Self {
        if let Some(p) = probes {
            self.in_kbps += p.http.kinds.iter().map(|kind| kind.received_kbps(p.secs)).sum::<f64>() as f32;
            self.http_active = Some(p.http.kinds.iter().map(|kind| u64::from(kind.in_flight)).sum());
        }
        self
    }
}

/// One simulator the viewer has a circuit with.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionLink {
    pub name: String,
    pub main: bool,
    pub dilation: f32,
    /// Seconds since its last packet.
    pub packet_age: f32,
}

/// The disk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskInfo {
    /// Bytes per second read and written over the last seconds, by
    /// [`Origin::ALL`].
    pub rates: [[f64; 2]; Origin::ALL.len()],
    /// Bytes of each cache folder (cache.rs `DIRS`).
    pub by_dir: Vec<(&'static str, u64)>,
    pub used: u64,
    pub limit: u64,
    pub last_trim: Option<(SystemTime, usize, u64)>,
    /// Found in the cache, as a share of the reads (%), with the reads:
    /// textures (JPEG 2000), textures made from their record, meshes, region
    /// objects.
    pub hits: [Option<(f32, u64)>; 4],
}

/// How an avatar is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarMode {
    Full,
    Impostor,
    Silhouette,
    Loading,
    /// Beyond the draw distance.
    Hidden,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AvatarRow {
    pub id: uuid::Uuid,
    pub name: String,
    pub distance: f32,
    pub complexity: Option<u32>,
    pub triangles: u64,
    pub attachments: usize,
    /// Video memory of its textures at the size they are shown (bytes).
    pub vram: u64,
    pub mode: AvatarMode,
}

/// What makes an object cost more than its triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Particles,
    Light,
    Media,
    Sound,
    Animation,
    Transparent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectRow {
    /// The root prim's full id (Inspect).
    pub id: uuid::Uuid,
    /// None until its properties have arrived.
    pub name: Option<String>,
    pub prims: usize,
    pub distance: f32,
    pub triangles: u64,
    pub faces: usize,
    /// Texture memory at full size (Inspect's TMem) and in video memory
    /// at the size shown (bytes).
    pub tmem: u64,
    pub vram: u64,
    pub features: Vec<Feature>,
}

/// One object the agent wears, a body attachment or a HUD: the Legacy
/// Viewer's Performance window lists them with Detach
/// (panel_performance_complexity, panel_performance_huds).
#[derive(Clone, Debug, PartialEq)]
pub struct WornRow {
    /// The root prim (Detach).
    pub key: crate::world::objects::ObjKey,
    /// Its full id (Inspect).
    pub id: uuid::Uuid,
    /// Its inventory item's name (getAttachmentItemName), else the
    /// object's; None until one is known.
    pub name: Option<String>,
    /// Where it is worn, as the attachment menus name it.
    pub point: String,
    /// Its share of the avatar's complexity; None on a HUD, which does
    /// not count.
    pub complexity: Option<u32>,
    pub prims: usize,
    pub triangles: u64,
    /// Video memory of its textures at the size shown (bytes).
    pub vram: u64,
    /// It can be taken off: worn from an inventory item that no RLVa
    /// restriction keeps on (the object menu's enable_detach).
    pub detachable: bool,
}

/// The scene around.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneInfo {
    pub avatars: Vec<AvatarRow>,
    pub objects: Vec<ObjectRow>,
    /// What the agent wears on the body, and on the screen.
    pub worn: Vec<WornRow>,
    pub huds: Vec<WornRow>,
    pub avatar_count: usize,
    pub full: usize,
    pub impostors: usize,
    pub silhouettes: usize,
    pub rigged_triangles: u64,
    pub attachments: usize,
    pub object_count: usize,
    pub visible: usize,
    pub triangles: u64,
    pub draws: usize,
    pub shadow_draws: usize,
    pub particles: usize,
    pub lights: usize,
    /// Objects hidden by the occlusion test (None without it), culled on
    /// the graphics card or not.
    pub occluded: Option<u32>,
    pub gpu_cull: bool,
    /// Reflection probes: known, ready.
    pub probes: (usize, usize),
    pub sounds: usize,
    /// The agent's own complexity.
    pub own_complexity: Option<u32>,
    /// Planar reflections drawn: water, mirror.
    pub reflections: (bool, bool),
}

/// The simulator of the agent's region (SimStats).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionHealth {
    pub name: String,
    pub dilation: Option<f32>,
    pub fps: Option<f32>,
    pub physics_fps: Option<f32>,
    pub frame_ms: Option<f32>,
    pub physics_ms: Option<f32>,
    pub script_ms: Option<f32>,
    pub net_ms: Option<f32>,
    pub agent_ms: Option<f32>,
    pub images_ms: Option<f32>,
    pub other_ms: Option<f32>,
    pub spare_ms: Option<f32>,
    pub scripts: Option<f32>,
    pub agents: Option<f32>,
    pub child_agents: Option<f32>,
    pub objects: Option<f32>,
    pub capacity: u32,
}

/// Everything of one half second.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub attribution: Attribution,
    pub cpu: Option<CpuSnapshot>,
    pub probes: Option<ProbeTotals>,
    pub fps: f32,
    /// The frames shown a second while DLSS frame generation shows frames;
    /// `fps` stays the frames drawn.
    pub fg_shown_fps: Option<f32>,
    pub frame_ms: f32,
    pub parts: FrameParts,
    pub memory: Option<ProcessMemory>,
    pub page_faults_per_s: Option<f32>,
    pub vram: Vram,
    pub texture: TextureInfo,
    pub geometry: GeometryInfo,
    pub net: NetInfo,
    pub regions: Vec<RegionLink>,
    pub disk: DiskInfo,
    pub scene: SceneInfo,
    pub region: Option<RegionHealth>,
}

/// One point of the history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    pub fps: f32,
    /// The viewer's processor (% of the machine), its media processes',
    /// the machine's.
    pub cpu: Option<f32>,
    pub media_cpu: Option<f32>,
    pub machine: Option<f32>,
    pub gpu_ms: Option<f32>,
    pub ram: Option<f64>,
    pub vram: Option<f64>,
    pub net_in: f32,
    pub net_out: f32,
    pub disk_read: f64,
    pub disk_write: f64,
    pub dilation: Option<f32>,
    /// The processor of each part (% of the machine), by [`RowId::ALL`].
    pub rows: Vec<f32>,
}

impl Point {
    pub fn of(s: &Snapshot) -> Point {
        let a = &s.attribution;
        let media = a.get(RowId::Media).get(Column::Cpu);
        Point {
            fps: s.fps,
            cpu: s.cpu.as_ref().map(|c| c.process),
            media_cpu: media.map(|v| v as f32),
            machine: s.cpu.as_ref().and_then(|c| c.machine),
            gpu_ms: s.parts.gpu_total,
            ram: s.memory.map(|m| m.working_set as f64),
            vram: s.vram.usage.map(|v| v as f64),
            net_in: s.net.in_kbps,
            net_out: s.net.out_kbps,
            disk_read: s.disk.rates.iter().map(|r| r[0]).sum(),
            disk_write: s.disk.rates.iter().map(|r| r[1]).sum(),
            dilation: s.region.as_ref().and_then(|r| r.dilation),
            rows: RowId::ALL.iter().map(|r| a.get(*r).or_zero(Column::Cpu) as f32).collect(),
        }
    }
}

/// The latest snapshot and a minute of points.
#[derive(Default)]
pub struct History {
    pub last: Option<Snapshot>,
    pub points: VecDeque<Point>,
}

impl History {
    pub fn push(&mut self, s: Snapshot) {
        if self.points.len() >= HISTORY {
            self.points.pop_front();
        }
        self.points.push_back(Point::of(&s));
        self.last = Some(s);
    }

    pub fn clear(&mut self) {
        self.last = None;
        self.points.clear();
    }

    /// One value over the minute (oldest first), `None` points as 0.
    pub fn series(&self, f: impl Fn(&Point) -> Option<f64>) -> Vec<f64> {
        self.points.iter().map(|p| f(p).unwrap_or(0.0)).collect()
    }

    /// The processor of a part over the minute.
    pub fn row_series(&self, id: RowId) -> Vec<f64> {
        let i = RowId::ALL.iter().position(|r| *r == id).unwrap_or(0);
        self.series(|p| p.rows.get(i).map(|v| f64::from(*v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incoming_and_active_include_every_http_kind_in_the_displayed_sample() {
        use aurora_net::probe::HttpKind;

        let mut sample = ProbeTotals::default();
        let inventory = &mut sample.http.kinds[HttpKind::Inventory as usize];
        inventory.bytes = 8_687_500;
        inventory.in_flight = 5;
        let texture = &mut sample.http.kinds[HttpKind::Texture as usize];
        texture.bytes = 156_250;
        texture.in_flight = 2;
        let cap = &mut sample.http.kinds[HttpKind::Cap as usize];
        cap.bytes = 31_250;
        cap.in_flight = 1;
        sample.secs = 1.25;

        let udp = NetInfo {
            in_kbps: 852.0,
            out_kbps: 4.0,
            assets_queued: 3,
            ..NetInfo::default()
        };
        let net = udp.with_http(Some(&sample));
        assert_eq!(net.in_kbps, 57_652.0);
        assert_eq!(net.http_active, Some(8));
        assert_eq!(net.out_kbps, 4.0);
        assert_eq!(net.assets_queued, 3);
        assert_eq!(udp.with_http(None), udp);

        sample.http = Default::default();
        let net = udp.with_http(Some(&sample));
        assert_eq!(net.in_kbps, udp.in_kbps);
        assert_eq!(net.http_active, Some(0));
    }

    #[test]
    fn the_history_keeps_a_minute() {
        let mut h = History::default();
        let snap = |fps: f32| Snapshot {
            attribution: Attribution::default(),
            cpu: None,
            probes: None,
            fps,
            fg_shown_fps: None,
            frame_ms: 1000.0 / fps,
            parts: FrameParts::default(),
            memory: None,
            page_faults_per_s: None,
            vram: Vram::default(),
            texture: TextureInfo::default(),
            geometry: GeometryInfo::default(),
            net: NetInfo::default(),
            regions: Vec::new(),
            disk: DiskInfo::default(),
            scene: SceneInfo::default(),
            region: None,
        };
        for i in 0..HISTORY + 5 {
            h.push(snap(i as f32 + 1.0));
        }
        assert_eq!(h.points.len(), HISTORY);
        let fps = h.series(|p| Some(f64::from(p.fps)));
        assert_eq!((fps[0], fps[HISTORY - 1]), (6.0, (HISTORY + 5) as f64));
        assert_eq!(h.last.as_ref().map(|s| s.fps), Some((HISTORY + 5) as f32));
        assert_eq!(h.row_series(RowId::Textures).len(), HISTORY);
    }
}
