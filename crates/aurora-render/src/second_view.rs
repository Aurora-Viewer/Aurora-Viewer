//! The second camera: a small window that keeps our avatar in view (the
//! face, the whole body, the back) while the main camera looks elsewhere.
//! Aurora's own: the Legacy Viewer has no such view. The idea comes from
//! SnowPastel's multi-view-viewer (an experimental viewer built on the
//! Second Life viewer, LGPL 2.1); none of its code is used here.
//!
//! The view is drawn by a second, external `Backend`, as an eye of VR is
//! (`render_xr`): it shares the scene's buffers and textures and the frame's
//! uploads, and owns its depth, shadow cascades, exposure and temporal
//! history, so its shadows and its anti-aliasing are those of its own
//! camera. It draws right after the window's frame, from a copy of the
//! frame's draw lists: the GPU culling gets the second camera's frustum, the
//! blended faces are put back to front from that camera (`resort_blend`),
//! and what belongs to the window alone is left out (HUDs, selection,
//! debug shapes, depth of field, the impostor cards of the window's own
//! atlas). The picture lands in a texture of its own that egui shows
//! through a paint callback (`paint`), with no readback and no wait: the
//! window shows the picture drawn after the frame before.
//!
//! That renderer is made on a worker ([`Making`]) the first time the window
//! asks for a picture: with ray tracing on, its pipelines are not the
//! window's (it traces nothing), and compiling them held the render thread
//! for 10 s and more, the graphics card taken for stuck (#6856, #7076).

use crate::packet::{FramePacket, SurfaceState};
use crate::types::{DrawCmd, DrawLists};
use glam::{Mat4, Vec3};
use std::sync::mpsc::{Receiver, SendError, TryRecvError, sync_channel};
use std::sync::{Arc, Weak};
use std::time::Instant;

/// What the viewer asks the second camera to draw this frame: where it
/// looks from, its projection (reverse-Z infinite, as the window's) and
/// the size of the picture in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SecondViewJob {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub fov_y: f32,
    pub size: [u32; 2],
    /// How much of what falls this camera sees (`RainLook::fall_seen`,
    /// from its own eye): the main camera's, flown far off, took the rain
    /// and snow from a second camera still near my avatar.
    pub fall_seen: f32,
    /// Read the picture back too (`Renderer::second_pictures`), for a caller
    /// that hands it to another program (VTuber mode's camera for OBS). Never
    /// waited for: it comes a few frames later, or not at all while the ones
    /// before it are still on their way.
    pub read_back: bool,
}

/// Most pixels the picture is drawn with (2560 x 1440): up to that, the
/// picture has one pixel per pixel of the window and stays sharp however
/// large the window is made; past it (a window larger than a 1440p screen,
/// or a high display scale), both sides shrink together and egui stretches
/// the picture, which keeps the cost of the second view bounded. It was
/// 1024 pixels on the longest side, which blurred a window stretched wide.
pub const MAX_PIXELS: f32 = 2560.0 * 1440.0;

/// Longest side of the picture, in pixels, whatever its area: a long,
/// thin window stays within what every device takes for a texture.
pub const MAX_SIDE: u32 = 4096;

/// The pixel size of a picture shown over `size` points at `scale` pixels
/// per point: both sides shrink together past `MAX_PIXELS` or `MAX_SIDE`,
/// so the picture keeps the shape of its rectangle.
pub fn target_size(size: egui::Vec2, scale: f32) -> [u32; 2] {
    fit(size * scale, MAX_PIXELS)
}

/// `pixels` shrunk to at most `max_pixels` pixels and `MAX_SIDE` on a side,
/// in its own shape.
fn fit(pixels: egui::Vec2, max_pixels: f32) -> [u32; 2] {
    let max = MAX_SIDE as f32;
    let area = (max_pixels / (pixels.x * pixels.y).max(1.0)).sqrt();
    let fit = area.min(max / pixels.max_elem().max(1.0)).min(1.0);
    [
        (pixels.x * fit).round().clamp(1.0, max) as u32,
        (pixels.y * fit).round().clamp(1.0, max) as u32,
    ]
}

/// Fewest pixels the picture's budget goes down to after refusals of the
/// video memory (`Budget::refused`): about the old 1024-pixel side's
/// pictures, which fitted where the larger ones are refused.
pub(crate) const MIN_PIXELS: f32 = 1024.0 * 512.0;

/// What the video memory let the second view have: the most pixels its
/// picture is drawn with, and the size it last refused.
///
/// Each refusal at a new size (the picture's texture, or the second
/// renderer's targets) halves the budget, down to `MIN_PIXELS`: a full
/// card otherwise refused the same size at every try, and a large window
/// had no picture at all. A size already refused waits for its backoff; a
/// smaller one is tried at once. The renderer keeps it through a remake
/// (the memory was full), and starts again from `MAX_PIXELS` once the
/// second view has not been asked for during `IDLE_FRAMES` (its window
/// closed, or paused: mouselook, RLVa): the memory may have been given
/// back since, and a refusal then costs one try.
#[derive(Debug, Clone)]
pub(crate) struct Budget {
    pub max_pixels: f32,
    refused_at: Option<[u32; 2]>,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            max_pixels: MAX_PIXELS,
            refused_at: None,
        }
    }
}

impl Budget {
    /// The picture's size `size` within the budget.
    pub fn within(&self, size: [u32; 2]) -> [u32; 2] {
        fit(egui::vec2(size[0] as f32, size[1] as f32), self.max_pixels)
    }

    /// The video memory refused the second view at `size`; true when the
    /// budget went down (once per size: a refusal that lasts is not a new
    /// one at every frame).
    pub fn refused(&mut self, size: [u32; 2]) -> bool {
        if self.refused_at == Some(size) {
            return false;
        }
        self.refused_at = Some(size);
        // (half of what was refused, not of the budget: a window smaller
        // than the budget would otherwise keep its refused size)
        let asked = self.max_pixels.min(size[0] as f32 * size[1] as f32);
        let smaller = (asked * 0.5).max(MIN_PIXELS);
        let shrank = smaller < self.max_pixels;
        self.max_pixels = smaller;
        shrank
    }

    /// `size` was refused and nothing went through since.
    pub fn refused_size(&self, size: [u32; 2]) -> bool {
        self.refused_at == Some(size)
    }

    /// The second view was drawn.
    pub fn accepted(&mut self) {
        self.refused_at = None;
    }
}

/// The window's settings as the second view draws with them: at the size
/// of its picture, never smaller. The render scale and the upscaling modes
/// of FSR (and of DLSS, which takes FSR's mode) are the window's way to buy
/// frame rate on a large screen; on the second view's picture, already
/// small, they only blurred it. FSR keeps its anti-aliasing at the native
/// size (FSR native AA, or DLAA with DLSS), so the picture looks like the
/// 3D view. The paths kept for the photo window are the window's alone: no
/// photo is taken of the second view.
pub fn picture_settings(mut settings: crate::types::RenderSettings) -> crate::types::RenderSettings {
    settings.render_scale_percent = 100;
    if let crate::types::AntiAliasing::Fsr(_) = settings.aa {
        settings.aa = crate::types::AntiAliasing::Fsr(crate::types::FsrQuality::NativeAa);
    }
    settings.photo_paths = false;
    // The worker and every frame keep just the initial sky slot.
    // The window supplies both filtered arrays at draw time.
    settings.probe_slots = 1;
    settings
}

/// The paint callback's marker: the render thread replaces it with a mesh
/// of the second view's texture.
struct Region;

/// Show the second view's picture over `rect`. Before the first picture is
/// drawn (and while the view cannot be drawn) nothing is painted there.
pub fn paint(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(Region),
    }));
}

/// Whether `callback` is the second view's: a picture that changes at
/// every frame, whatever its shapes say.
pub(crate) fn is(callback: &egui::PaintCallback) -> bool {
    callback.callback.downcast_ref::<Region>().is_some()
}

/// Replace the second view's callbacks with meshes of its texture, or with
/// nothing while it has none (egui-wgpu only knows meshes).
pub(crate) fn replace(primitives: &mut [egui::ClippedPrimitive], texture: Option<egui::TextureId>) {
    for primitive in primitives {
        let egui::epaint::Primitive::Callback(callback) = &primitive.primitive else {
            continue;
        };
        if callback.callback.downcast_ref::<Region>().is_none() {
            continue;
        }
        let rect = callback.rect;
        match texture {
            Some(texture) if primitive.clip_rect.intersects(rect) => {
                let mut mesh = egui::Mesh::with_texture(texture);
                mesh.add_rect_with_uv(
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                primitive.primitive = egui::epaint::Primitive::Mesh(mesh);
            }
            _ => {
                primitive.primitive = egui::epaint::Primitive::Mesh(egui::Mesh::default());
                // an empty mesh with an empty clip: egui-wgpu binds the
                // zero-length buffer of an empty mesh otherwise (preview.rs)
                primitive.clip_rect = egui::Rect::NOTHING;
            }
        }
    }
}

/// The blended faces back to front from `eye`, past the first
/// `lists.blend_depth` (the rigged runs, whose order is that of their
/// attachment points, not a distance), with the per-entry flags that go
/// with them. The window's lists are sorted from its own camera: a face
/// before our avatar for it is behind it for a camera that faces us. Equal
/// distances keep their order. For the exact order (`RiggedBlendDepth::Exact`)
/// nearest first, as the window's lists are: the renderer turns them where it
/// has no memory for that order (renderer.rs `blend_calls`).
pub(crate) fn resort_blend(lists: &mut DrawLists, eye: Vec3) {
    let start = lists.blend_depth.min(lists.blend.len());
    let n = lists.blend.len();
    if n - start < 2 {
        return;
    }
    let distance = |c: &DrawCmd| eye.distance_squared(Vec3::new(c.bounds[0], c.bounds[1], c.bounds[2]));
    let mut order: Vec<usize> = (start..n).collect();
    order.sort_by(|&a, &b| distance(&lists.blend[b]).total_cmp(&distance(&lists.blend[a])));
    if lists.blend_depth_mode == crate::RiggedBlendDepth::Exact {
        order.reverse();
    }
    let permute = |v: &mut Vec<bool>| {
        if v.len() == n {
            let sorted: Vec<bool> = order.iter().map(|&i| v[i]).collect();
            v[start..].copy_from_slice(&sorted);
        }
    };
    permute(&mut lists.blend_glow);
    permute(&mut lists.blend_double_sided);
    permute(&mut lists.blend_weather);
    let sorted: Vec<DrawCmd> = order.iter().map(|&i| lists.blend[i]).collect();
    lists.blend[start..].copy_from_slice(&sorted);
}

/// The window's packet made over for the second camera, before the window
/// draws it (the copy shares the scene; the window's packet keeps the
/// frame's writes and uploads, which it applies first).
pub(crate) fn packet(main: &FramePacket, job: &SecondViewJob) -> FramePacket {
    let mut lists = DrawLists::default();
    lists.copy_from(&main.lists);
    lists.strip_viewer_overlays();
    // the cards face the window's camera and come from its atlas
    lists.impostor_sprites.clear();
    lists.impostor_captures.clear();
    resort_blend(&mut lists, job.eye);
    // (what the window's renderer waits for is not made for this one too)
    lists.blend_exact_held = false;
    let [width, height] = job.size;
    if let Some(gpu) = &mut lists.gpu {
        gpu.planes = crate::gpu_cull::view_planes(job.proj * job.view);
        gpu.eye = job.eye;
        gpu.pixel_scale = height as f32 * job.proj.y_axis.y;
        // the whole avatar: the second camera is not in mouselook
        gpu.first_person = None;
    }
    let mut params = main.params.clone();
    params.view = job.view;
    params.proj = job.proj;
    params.camera_pos = job.eye;
    params.fov_y = job.fov_y;
    params.rain_look.fall_seen = job.fall_seen;
    params.photo_tile = Mat4::IDENTITY;
    params.photo_scale = 1.0;
    params.photo_reduced = 1;
    params.photo_context = crate::types::PhotoContext::None;
    params.photo_job = None;
    params.film_job = None;
    params.film_dt = None;
    // (the window's picture is the one that is painted in)
    params.sum = None;
    params.strobe = None;
    params.lens = None;
    params.trails = Default::default();
    params.part_pick = None;
    // focused for the window's camera
    params.dof = None;
    // (the window's alone: another copy of its pictures is not worth it)
    params.far_terrain = None;
    params.survey = None;
    params.surveying = false;
    // the probes are the window's (`Probes::share_cubes`): its renderer
    // captures them
    params.probes.capture = None;
    FramePacket {
        output: None,
        index: main.index,
        writes: Default::default(),
        uploads: main.uploads.empty_sibling(),
        scene: main.scene.clone(),
        params,
        lists,
        ui: None,
        outside: Default::default(),
        surface: SurfaceState {
            width,
            height,
            presentation: main.surface.presentation,
            fg_allowed: main.surface.fg_allowed,
            fg_rate: main.surface.fg_rate,
            // a texture shown in the interface, never a swapchain: never
            // minimised (and never 0 x 0 here, `second_view_packet`)
            minimised: false,
        },
        settings: picture_settings(main.settings),
        hover: None,
        picks: Vec::new(),
        drawn: Vec::new(),
        drawn_forgotten: Vec::new(),
        capture: None,
        capture_under_way: main.capture_under_way,
        film_begins: false,
        memory_free: None,
        memory_reported: None,
        rt_sooner: false,
        rt_held: false,
        equirect: None,
        histogram: None,
        thumbnail: None,
        second_view: None,
        present_gate: None,
        motion_cut: main.motion_cut,
        // (each renderer moves its weather memory once, the window's from
        // its own packet)
        world_shift: main.world_shift,
        // (traced by the window's renderer only: `rt_shadows::traced`)
        rt: None,
        input_at: None,
    }
}

/// The picture's texture and the egui id it is shown by.
pub(crate) struct Target {
    pub texture: wgpu::Texture,
    pub id: egui::TextureId,
    pub size: [u32; 2],
    /// It holds a picture of the view ([`holds_picture`]).
    pub drawn: bool,
}

/// Whether the picture's texture holds a picture after a frame, `held` one
/// before it: not when the renderer was without its targets (`cleared`: it
/// only cleared the texture), and one the device did not take (`drew` false)
/// left the texture as it was.
pub(crate) fn holds_picture(held: bool, cleared: bool, drew: bool) -> bool {
    !cleared && (held || drew)
}

/// Whether the second camera's window still waits for a picture: it asks
/// for one (`wanted`), its renderer is there or can be made (`possible`:
/// refused by the video memory, it is tried again), and the window's frame
/// had none to show (`shown`). True between two tries as well, and while the
/// renderer is there but the memory refuses the picture's own texture or
/// targets.
pub(crate) fn still_to_come(wanted: bool, possible: bool, shown: bool) -> bool {
    wanted && possible && !shown
}

impl Target {
    /// What egui shows of it: nothing until the view is drawn into it.
    pub fn shown(&self) -> Option<egui::TextureId> {
        self.drawn.then_some(self.id)
    }

    /// A texture of the renderer's output `format` that the second backend
    /// draws into, shown by egui through its plain view, as the previews
    /// are (preview.rs): the post pass writes display-encoded values, which
    /// egui puts on the window as they are. An sRGB view would decode them
    /// once more and darken the picture (a 0.35 grey shown as 0.10).
    ///
    /// Refused by a full video memory, none is made: an invalid texture
    /// given to egui voided every frame's submit after it, and the whole
    /// window stayed black.
    pub fn new(
        device: &wgpu::Device,
        egui: &mut egui_wgpu::Renderer,
        format: wgpu::TextureFormat,
        size: [u32; 2],
    ) -> Result<Target, String> {
        let desc = wgpu::TextureDescriptor {
            label: Some("second camera"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        };
        let bytes = u64::from(size[0]) * u64::from(size[1]) * u64::from(format.block_copy_size(None).unwrap_or(4));
        let (texture, view) = crate::gpu_alloc::try_texture(device, &desc, &Default::default(), bytes, false)?;
        let id = egui.register_native_texture(device, &view, wgpu::FilterMode::Linear);
        Ok(Target {
            texture,
            id,
            size,
            drawn: false,
        })
    }
}

/// Frames without a request after which the second backend is let go, or
/// given up while it is made
/// (its targets and shadow atlas): a window closed, not one that skipped a
/// frame (a photo, a minimised window).
pub(crate) const IDLE_FRAMES: u32 = 120;

/// The second view's renderer (`T`) while a worker makes it: the frames go
/// on, and each looks whether it is there ([`Making::take`]). One nobody
/// waits for any more is given up ([`Making::withdraw`]): what its worker
/// still hands over is dropped by the frame that takes it, on the thread
/// that draws.
pub(crate) struct Making<T> {
    /// The worker goes on as long as this is held: None once given up.
    ticket: Option<Arc<()>>,
    done: Receiver<T>,
    pub started: Instant,
}

/// What [`Making::take`] found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Made<T> {
    /// The worker is not through yet.
    NotYet,
    Ready(T),
    /// The worker ended with nothing: it panicked.
    Nothing,
}

impl<T: Send + 'static> Making<T> {
    /// Starts `make` on a worker with a stack of `stack` bytes. It is given
    /// what tells it that nobody waits for it any more (no strong count
    /// left). `unwanted` takes what it made when this is gone by then (the
    /// window's renderer went first, on a lost device).
    pub fn start(
        stack: usize,
        make: impl FnOnce(&Weak<()>) -> T + Send + 'static,
        unwanted: fn(T),
    ) -> std::io::Result<(Self, std::thread::JoinHandle<()>)> {
        let ticket = Arc::new(());
        let waiting = Arc::downgrade(&ticket);
        let (tx, done) = sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("aurora-second-view".into())
            .stack_size(stack)
            .spawn(move || {
                if let Err(SendError(made)) = tx.send(make(&waiting)) {
                    unwanted(made);
                }
            })?;
        let making = Self {
            ticket: Some(ticket),
            done,
            started: Instant::now(),
        };
        Ok((making, worker))
    }

    /// Nobody waits for it any more: the worker stops at the next pipeline
    /// (one the driver is compiling is not interrupted).
    pub fn withdraw(&mut self) {
        self.ticket = None;
    }

    pub fn withdrawn(&self) -> bool {
        self.ticket.is_none()
    }

    pub fn take(&mut self) -> Made<T> {
        match self.done.try_recv() {
            Ok(made) => Made::Ready(made),
            Err(TryRecvError::Empty) => Made::NotYet,
            Err(TryRecvError::Disconnected) => Made::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    /// Until the worker is through: what it handed over.
    fn waited<T: Send + 'static>(making: &mut Making<T>) -> Made<T> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match making.take() {
                Made::NotYet if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(1)),
                made => return made,
            }
        }
    }

    /// The frames find nothing while the worker is at it, and never wait for
    /// it; then what it made, once.
    #[test]
    fn a_frame_never_waits_for_the_renderer_being_made() {
        let (go, held) = sync_channel::<()>(1);
        let (mut making, worker) = Making::start(
            1 << 20,
            move |_| {
                let _ = held.recv();
                std::thread::current().id()
            },
            |_| {},
        )
        .expect("worker");
        // (a `take` that waited would never return: the worker is held)
        for _ in 0..3 {
            assert_eq!(making.take(), Made::NotYet);
        }
        assert!(!making.withdrawn());
        go.send(()).expect("worker held");
        let Made::Ready(made_on) = waited(&mut making) else {
            panic!("nothing made");
        };
        assert_ne!(made_on, std::thread::current().id(), "made on the thread that draws");
        worker.join().expect("worker");
        assert_eq!(making.take(), Made::Nothing);
    }

    /// Given up, the worker learns it and stops early, and what it had made
    /// all the same comes back to the thread that draws, not to `unwanted`.
    #[test]
    fn a_renderer_given_up_stops_its_worker_and_is_handed_back() {
        static UNWANTED: AtomicU32 = AtomicU32::new(0);
        let (mut making, worker) = Making::start(
            1 << 20,
            |waiting| {
                let deadline = Instant::now() + Duration::from_secs(10);
                while waiting.strong_count() > 0 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                waiting.strong_count()
            },
            |_| {
                UNWANTED.fetch_add(1, Ordering::Relaxed);
            },
        )
        .expect("worker");
        assert_eq!(making.take(), Made::NotYet);
        making.withdraw();
        assert!(making.withdrawn());
        assert_eq!(waited(&mut making), Made::Ready(0), "the worker went on");
        worker.join().expect("worker");
        assert_eq!(UNWANTED.load(Ordering::Relaxed), 0);
    }

    /// The window's renderer gone first (a lost device): the worker learns
    /// it as well, and `unwanted` takes what it made.
    #[test]
    fn a_renderer_nobody_takes_goes_to_unwanted() {
        static UNWANTED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let (go, held) = sync_channel::<()>(1);
        let (making, worker) = Making::start(
            1 << 20,
            move |waiting| {
                let _ = held.recv();
                waiting.strong_count()
            },
            |made| UNWANTED.lock().expect("lock").push(made),
        )
        .expect("worker");
        drop(making);
        go.send(()).expect("worker held");
        worker.join().expect("worker");
        assert_eq!(*UNWANTED.lock().expect("lock"), [0]);
    }

    /// A worker that panics leaves no renderer, and is told from one still
    /// at work: the window does not wait for ever.
    #[test]
    fn a_worker_that_panics_is_not_waited_for() {
        let (mut making, worker) = Making::<u32>::start(1 << 20, |_| std::panic::resume_unwind(Box::new("down")), |_| {}).expect("worker");
        assert!(worker.join().is_err());
        assert_eq!(making.take(), Made::Nothing);
    }

    /// #7076: the window waits from its first request until a picture is
    /// there, whatever holds it up: the worker, the time between two tries
    /// with the video memory full, the picture's own texture refused.
    #[test]
    fn a_picture_is_still_to_come_until_one_can_be_shown() {
        assert!(still_to_come(true, true, false));
        assert!(!still_to_come(true, true, true), "it is there");
        assert!(!still_to_come(true, false, false), "it never comes: the renderer cannot be made");
        assert!(!still_to_come(false, true, false), "the window is closed or paused");
    }

    /// A first draw the device rejects leaves the texture empty: the picture
    /// is still to come. A later one leaves the picture before it.
    #[test]
    fn a_rejected_draw_makes_no_picture_and_takes_none_away() {
        assert!(!holds_picture(false, false, false), "nothing was ever drawn into it");
        assert!(holds_picture(false, false, true));
        assert!(holds_picture(true, false, false), "the picture before is still there");
        assert!(!holds_picture(true, true, false), "the texture was cleared");
    }

    /// The picture's texture is there before anything is drawn into it: the
    /// window shows none of it until then.
    #[test]
    fn a_picture_not_drawn_yet_is_not_shown() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = crate::test_gpu::device() else {
            return;
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut egui = egui_wgpu::Renderer::new(&device, format, Default::default());
        let mut target = Target::new(&device, &mut egui, format, [8, 8]).expect("texture");
        assert_eq!(target.shown(), None);
        target.drawn = true;
        assert_eq!(target.shown(), Some(target.id));
    }

    fn cmd(record: u32, x: f32, radius: f32) -> DrawCmd {
        DrawCmd {
            index_count: 3,
            first_index: 0,
            base_vertex: 0,
            record,
            bounds: [x, 0.0, 0.0, radius],
        }
    }

    #[test]
    fn blended_faces_go_back_to_front_from_the_second_camera() {
        // two rigged runs first, then three faces sorted for a camera at
        // x = -10 (the far one first)
        let mut lists = DrawLists {
            blend: vec![
                cmd(1, 0.0, 1.0),
                cmd(2, 0.0, 1.0),
                cmd(3, 5.0, 1.0),
                cmd(4, 1.0, 1.0),
                cmd(5, -2.0, 1.0),
            ],
            blend_depth: 2,
            blend_coverage: vec![crate::RiggedCoverage::Half, crate::RiggedCoverage::Fringe],
            blend_glow: vec![false, false, true, false, false],
            blend_double_sided: vec![false, true, false, false, true],
            blend_weather: vec![true, false, true, false, false],
            ..Default::default()
        };
        // a camera at x = +10, facing the other way
        resort_blend(&mut lists, Vec3::new(10.0, 0.0, 0.0));
        let records: Vec<u32> = lists.blend.iter().map(|c| c.record).collect();
        assert_eq!(records, [1, 2, 5, 4, 3]);
        assert_eq!(lists.blend_coverage, [crate::RiggedCoverage::Half, crate::RiggedCoverage::Fringe]);
        // the flags follow their faces
        assert_eq!(lists.blend_glow, [false, false, false, false, true]);
        assert_eq!(lists.blend_double_sided, [false, true, true, false, false]);
        assert_eq!(lists.blend_weather, [true, false, false, false, true]);
    }

    /// #7166: given nearest first, as the window's lists for the exact order:
    /// drawn from the last where that order has no memory.
    #[test]
    fn blended_faces_go_nearest_first_from_the_second_camera_for_the_exact_order() {
        let faces = |mode| DrawLists {
            blend: vec![
                cmd(1, 0.0, 1.0),
                cmd(3, 5.0, 1.0),
                cmd(4, 1.0, 1.0),
                cmd(5, -2.0, 1.0),
                cmd(6, -2.0, 1.0),
            ],
            blend_depth: 1,
            blend_glow: vec![false, true, false, false, false],
            blend_depth_mode: mode,
            ..Default::default()
        };
        let resorted = |mode| {
            let mut lists = faces(mode);
            resort_blend(&mut lists, Vec3::new(10.0, 0.0, 0.0));
            (lists.blend.iter().map(|c| c.record).collect::<Vec<_>>(), lists.blend_glow)
        };
        assert_eq!(
            resorted(crate::RiggedBlendDepth::Layers),
            (vec![1, 5, 6, 4, 3], vec![false, false, false, false, true])
        );
        assert_eq!(
            resorted(crate::RiggedBlendDepth::Exact),
            (vec![1, 3, 4, 6, 5], vec![false, true, false, false, false])
        );
    }

    #[test]
    fn equal_distances_and_short_lists_keep_their_order() {
        let mut lists = DrawLists {
            blend: vec![cmd(1, 3.0, 1.0), cmd(2, -3.0, 1.0)],
            ..Default::default()
        };
        resort_blend(&mut lists, Vec3::ZERO);
        assert_eq!(lists.blend.iter().map(|c| c.record).collect::<Vec<_>>(), [1, 2]);
        lists.blend = vec![cmd(7, 1.0, 1.0)];
        resort_blend(&mut lists, Vec3::new(9.0, 0.0, 0.0));
        assert_eq!(lists.blend[0].record, 7);
        // every face rigged: nothing to sort
        lists.blend = vec![cmd(1, 1.0, 1.0), cmd(2, 9.0, 1.0)];
        lists.blend_depth = 5;
        resort_blend(&mut lists, Vec3::ZERO);
        assert_eq!(lists.blend.iter().map(|c| c.record).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn flags_of_another_length_are_left_alone() {
        let mut lists = DrawLists {
            blend: vec![cmd(1, 1.0, 1.0), cmd(2, 9.0, 1.0)],
            blend_glow: vec![true],
            ..Default::default()
        };
        resort_blend(&mut lists, Vec3::ZERO);
        assert_eq!(lists.blend.iter().map(|c| c.record).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(lists.blend_glow, [true]);
    }

    #[test]
    fn large_pictures_shrink_and_keep_their_shape() {
        assert_eq!(target_size(egui::vec2(300.0, 400.0), 1.0), [300, 400]);
        assert_eq!(target_size(egui::vec2(300.0, 400.0), 2.0), [600, 800]);
        // a window stretched wide stays one pixel per pixel up to 1440p
        assert_eq!(target_size(egui::vec2(1600.0, 900.0), 1.5), [2400, 1350]);
        assert_eq!(target_size(egui::vec2(2560.0, 1440.0), 1.0), [2560, 1440]);
        // larger: the same shape, within the budget
        let [w, h] = target_size(egui::vec2(1920.0, 1080.0), 2.0);
        assert!(w * h <= MAX_PIXELS as u32 + 4000, "{w}×{h}");
        assert!(((w as f32 / h as f32) - 16.0 / 9.0).abs() < 0.01, "{w}×{h}");
        // a long, thin window: its long side within MAX_SIDE
        let [w, h] = target_size(egui::vec2(8000.0, 200.0), 1.0);
        assert_eq!(w, MAX_SIDE);
        assert!(((w as f32 / h as f32) - 40.0).abs() < 0.5, "{w}×{h}");
        assert_eq!(target_size(egui::Vec2::ZERO, 1.0), [1, 1]);
    }

    #[test]
    fn each_refused_size_halves_the_budget_down_to_its_floor() {
        let mut budget = Budget::default();
        let window = [2560, 1440];
        assert_eq!(budget.within(window), window);
        // refused: half, in the window's shape
        assert!(budget.refused(window));
        let [w, h] = budget.within(window);
        assert!(w * h <= (MAX_PIXELS * 0.5) as u32 + 4000, "{w}×{h}");
        assert!(((w as f32 / h as f32) - 16.0 / 9.0).abs() < 0.01, "{w}×{h}");
        // the same size refused again (the refusal lasts): no new cut
        assert!(!budget.refused(window));
        assert!(budget.refused_size(window));
        // the smaller size refused too: half again
        assert!(!budget.refused_size([w, h]));
        assert!(budget.refused([w, h]));
        // within the budget: as it is
        assert_eq!(budget.within([800, 600]), [800, 600]);
        // a window smaller than the budget, refused: half of its own size
        let mut small = Budget::default();
        assert!(small.refused([1600, 900]));
        let [w, h] = small.within([1600, 900]);
        assert!(w * h <= 1600 * 900 / 2 + 2000 && w < 1600, "{w}×{h}");
        // down to the floor, which is not cut further
        for i in 0..20 {
            budget.refused([i, i]);
        }
        assert_eq!(budget.max_pixels, MIN_PIXELS);
        assert!(!budget.refused([99, 99]));
        // drawn: a refusal of that size counts again
        budget.accepted();
        assert!(!budget.refused_size([99, 99]));
    }

    #[test]
    fn the_picture_is_drawn_at_its_own_size() {
        use crate::types::{AntiAliasing, FsrQuality, RenderSettings};
        let mut main = RenderSettings {
            render_scale_percent: 67,
            aa: AntiAliasing::Fsr(FsrQuality::Performance),
            dlss: true,
            ..Default::default()
        };
        let second = picture_settings(main);
        assert_eq!(second.render_scale_percent, 100);
        assert_eq!(second.aa, AntiAliasing::Fsr(FsrQuality::NativeAa));
        // DLSS stays, at the native size (DLAA)
        assert!(second.dlss);
        // the other anti-aliasing modes are the window's
        for aa in [AntiAliasing::Taa, AntiAliasing::Smaa, AntiAliasing::Msaa(4), AntiAliasing::None] {
            main.aa = aa;
            assert_eq!(picture_settings(main).aa, aa);
        }
    }

    #[test]
    fn the_second_camera_keeps_one_probe_slot_when_the_window_grows() {
        for probe_slots in [1, 16, 40] {
            let main = crate::types::RenderSettings {
                probe_slots,
                ..Default::default()
            };
            assert_eq!(picture_settings(main).probe_slots, 1);
        }
    }

    #[test]
    fn the_photo_window_compiles_nothing_for_the_second_view() {
        let main = crate::types::RenderSettings {
            photo_paths: true,
            ..Default::default()
        };
        assert!(!picture_settings(main).photo_paths);
    }
}
