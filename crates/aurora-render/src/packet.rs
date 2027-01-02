//! What crosses from the main thread to the render thread, and back.
//!
//! A [`FramePacket`] is everything one frame needs, owned: the render
//! thread never reads the scene's stores, which the main thread is already
//! changing for the next frame. It holds
//!
//! - the frame's write journal (writes.rs): dirty ranges of the draw
//!   records, face and object tables, joint palettes, skin bindings,
//!   geometry and texel writes, texture locations; and the streamed copies
//!   recorded for it (upload.rs), with the staging chunks they free;
//! - the scene's GPU buffers and bind group as they are for this frame
//!   ([`SceneGpu`]): the main thread may replace them (a table that grows,
//!   a new texture page) while the frame is still being drawn;
//! - camera, environment, lights and probes ([`FrameParams`]), the draw
//!   lists still built on the CPU ([`DrawLists`]: terrain, water, blended
//!   faces, glow, debug, selection, impostors, particles) and the view of
//!   the GPU culling;
//! - the interface: egui shapes, still to tessellate, and texture changes
//!   (ui_frame.rs);
//! - the window surface state and the render settings to apply;
//! - the readbacks asked for: the pixel under the cursor, the pixels
//!   clicked on (their depth, the faces drawn there), a capture.
//!
//! A [`FrameResult`] comes back once the frame is presented: its
//! statistics, the readbacks that arrived, and the packet's buffers to
//! fill again.

use crate::drawn_pick::{DrawnAnswer, DrawnRequest};
use crate::gpu_cull::CullCounts;
use crate::pick::{ClickAnswer, ClickRequest};
use crate::types::{DrawLists, FrameParams, RenderSettings, RenderStats};
use crate::ui_frame::EguiFrame;
use crate::upload::FrameUploads;
use crate::writes::GpuWrites;
use glam::Vec3;
use std::time::{Duration, Instant};

/// Capture of the presented image asked with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capture {
    /// The 3D view, before the interface is drawn over it.
    Scene,
    /// The whole frame.
    Full,
    /// The whole frame, drawn offscreen at the photo's size.
    Snapshot(crate::SnapshotSpec),
    /// A film's frame, read back without waiting (film_readback.rs): the 3D
    /// view of the window's frame, or (`Some`) the frame drawn offscreen at
    /// the film's size, as a photo is.
    Film(u64, Option<crate::SnapshotSpec>, Option<crate::Shutter>),
}

impl Capture {
    /// Drawn offscreen when the window gives no image (minimised, or hidden
    /// by the compositor), instead of skipped: a live film's frame, or the
    /// film would repeat one picture until the window is back.
    pub fn needs_no_window(&self) -> bool {
        matches!(self, Capture::Film(_, None, _))
    }
}

/// How long the image of a live film without the window is kept unused. The
/// film asks for one 24 times a second or more, with frames between that
/// draw nothing, so this long without one means the film is over.
const FILM_IMAGE_KEPT: Duration = Duration::from_secs(2);

/// Whether a live film's own image goes, at a frame that does not draw to
/// it: the window gives images again, or no film frame came for a while.
pub(crate) fn film_image_goes(window_is_back: bool, unused: Duration) -> bool {
    window_is_back || unused > FILM_IMAGE_KEPT
}

/// The image a live film's frames are drawn to while the window gives none,
/// kept from one to the next, and when it is asked for again after the video
/// memory refused it.
pub(crate) struct FilmImage<T> {
    image: Option<T>,
    /// When a frame last wanted it, refused or not.
    asked: Option<Instant>,
    retry: crate::gpu_alloc::Backoff,
}

impl<T> Default for FilmImage<T> {
    fn default() -> Self {
        FilmImage {
            image: None,
            asked: None,
            retry: Default::default(),
        }
    }
}

impl<T: Clone> FilmImage<T> {
    /// The image for a film's frame: the last one if it still `fits` the
    /// window, or the one `make` gives. `None` while the video memory refuses
    /// it: that frame of the film is left out.
    pub fn get(&mut self, now: Instant, fits: impl Fn(&T) -> bool, make: impl FnOnce() -> Result<T, String>) -> Option<T> {
        self.asked = Some(now);
        self.image = self.image.take().filter(fits);
        if self.image.is_none() && self.retry.ready(now) {
            match make() {
                Ok(image) => {
                    self.retry.succeeded();
                    self.image = Some(image);
                }
                Err(e) => {
                    log::warn!("film without a window: its image was refused, the film gets no picture for now: {e}");
                    self.retry.failed(now);
                }
            }
        }
        self.image.clone()
    }

    /// A film begins: the wait after a refusal was the last film's, and may
    /// have up to 30 s left. Its image stays, if it is still there.
    pub fn begin(&mut self) {
        self.retry.succeeded();
    }

    /// A frame that does not draw to it: the image goes once it is of no
    /// use ([`film_image_goes`]), and the wait after a refusal with it.
    pub fn rest(&mut self, now: Instant, window_is_back: bool) {
        if self
            .asked
            .is_some_and(|asked| film_image_goes(window_is_back, now.saturating_duration_since(asked)))
        {
            *self = Self::default();
        }
    }
}

/// Which capture a frame carries: the scene alone wins over the whole
/// frame (one answer resets both requests), none when the surface cannot be
/// read back.
pub(crate) fn capture_for(scene: bool, full: bool, can_capture: bool) -> Option<Capture> {
    match (can_capture, scene, full) {
        (false, _, _) | (_, false, false) => None,
        (_, true, _) => Some(Capture::Scene),
        (_, false, true) => Some(Capture::Full),
    }
}

/// The frame belongs to a photo drawn in parts (`FrameParams::photo_job`).
pub(crate) fn in_parts(params: &FrameParams) -> bool {
    params.photo_job.is_some() || params.photo_context != crate::types::PhotoContext::None
}

/// The frame is one of those a picture is made of: the lights of a painting, the poses
/// of a strobe, the points of a lens.
pub(crate) fn of_several(params: &FrameParams) -> bool {
    params.sum.is_some() || params.strobe.is_some() || params.lens.is_some()
}

/// A frame drawn offscreen at a photo's or a film's own size, or one of a
/// photo drawn in parts (`in_parts`), the frames between its parts included.
pub(crate) fn draws_capture(wanted: Option<&Capture>, in_parts: bool) -> bool {
    in_parts || matches!(wanted, Some(Capture::Snapshot(s) | Capture::Film(_, Some(s), _)) if s.width > 0 && s.height > 0)
}

/// Window surface as the main thread wants it for a frame; the render
/// thread reconfigures the swapchain when it differs from what it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfaceState {
    pub width: u32,
    pub height: u32,
    pub presentation: crate::present::Presentation,
    /// DLSS frame generation may run: the window is in front, or a timed
    /// run (`MainThread::set_frame_generation_allowed`).
    pub fg_allowed: bool,
    /// What the rate its frames are shown at is held to
    /// (`MainThread::set_frame_generation_rate`).
    pub fg_rate: crate::fg_count::FgRate,
    /// The window is minimised (0 x 0): no image is asked of the swapchain,
    /// which cannot be created at that size (Vulkan: `imageExtent` must be
    /// the window's current extent, (0, 0) once minimised).
    pub minimised: bool,
}

/// What the avatars of a scene may show, from the marks in their palettes
/// (types.rs `AVATAR_SNOW_MARK`): the code of each effect is left out of
/// what draws a scene without it.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub(crate) struct AvatarMarks {
    /// Enhanced water: a water line, or a wet memory.
    pub water: bool,
    pub snow: bool,
}

impl AvatarMarks {
    pub const DRY: Self = Self { water: false, snow: false };
    pub const BOTH: Self = Self { water: true, snow: true };

    pub fn any(self) -> bool {
        self.water || self.snow
    }
}

/// The scene's data on the GPU for one frame: handles (reference counted)
/// taken when the frame is handed over.
#[derive(Clone)]
pub(crate) struct SceneGpu {
    /// Draw records, joint palettes and skin bindings (one bind group).
    pub records: wgpu::Buffer,
    pub palettes: wgpu::Buffer,
    /// What some skeleton of these palettes is marked with.
    pub avatar_marks: AvatarMarks,
    pub skin_binds: wgpu::Buffer,
    pub skin_products: crate::skin_products::Frame,
    /// What the records' model matrices and the palettes were when the last
    /// frame was drawn (motion vectors; `motion_history.rs` keeps them).
    pub prev_models: wgpu::Buffer,
    pub prev_palettes: wgpu::Buffer,
    /// Changes when any of the buffers above was reallocated.
    pub records_key: (u64, u64),
    /// Face table (indexed by record id) and object table of the GPU
    /// culling, with their uploaded lengths.
    pub faces: wgpu::Buffer,
    pub face_count: usize,
    pub objects: wgpu::Buffer,
    pub object_count: usize,
    /// Joint boxes of the rigged geometries the culling poses.
    pub joint_boxes: wgpu::Buffer,
    /// Record slots that fit this frame, including those without a culling entry.
    pub record_slots: usize,
    /// Texture pages, sampler and locations.
    pub textures: wgpu::BindGroup,
    pub vertices: wgpu::Buffer,
    pub skin: wgpu::Buffer,
    pub skin_installed: u64,
    pub skin_slots: Option<std::sync::Arc<Vec<crate::skin_slots::Face>>>,
    pub indices: wgpu::Buffer,
}

/// Buffers of a packet that keep their memory from frame to frame.
#[derive(Default)]
pub(crate) struct Spent {
    pub writes: GpuWrites,
    pub lists: DrawLists,
}

pub(crate) struct FramePacket {
    /// Optional caller-owned output, retained through GPU submission. None
    /// acquires the desktop swapchain (or the existing snapshot target).
    pub output: Option<wgpu::Texture>,
    /// Frames handed over before this one.
    pub index: u64,
    pub writes: GpuWrites,
    pub uploads: FrameUploads,
    pub scene: SceneGpu,
    pub params: FrameParams,
    pub lists: DrawLists,
    pub ui: Option<EguiFrame>,
    /// The windows of the interface outside the viewer's (outside.rs):
    /// opened, closed, and those to draw after this frame.
    pub outside: crate::outside::Packet,
    pub surface: SurfaceState,
    pub settings: RenderSettings,
    /// Pixel whose depth to read back (hover; answered a few frames later).
    pub hover: Option<(u32, u32)>,
    /// Clicks made on the frame before this one: their depth is copied
    /// before this frame is encoded, and answered with a later result.
    pub picks: Vec<ClickRequest>,
    /// Pixels whose drawn faces to read back: drawn again in this frame,
    /// answered with a later result (drawn_pick.rs).
    pub drawn: Vec<DrawnRequest>,
    /// Requests of earlier frames given up since the frame before: not
    /// drawn for if they still wait.
    pub drawn_forgotten: Vec<u64>,
    pub capture: Option<Capture>,
    /// A photo or a film is under way, the frames between its parts
    /// included. The second camera's and the headset's packets keep it:
    /// their own `capture`, `photo_job` and `film_job` are cleared, but they
    /// share the card with it.
    pub capture_under_way: bool,
    /// Its `capture` is the first frame of a live film (`FilmRequest::first`).
    pub film_begins: bool,
    /// The video memory free, in bytes, negative past the budget, and when
    /// it was read, with a capture or a photo under way (none without a
    /// reading): what a Ray
    /// Reconstruction refused for one is tried again by (dlss.rs
    /// `snapshot_begins`).
    pub memory_free: Option<(i64, std::time::Instant)>,
    /// The same by the budget the driver reports now
    /// (`VideoMemoryProbe::free_reported`), with ray tracing asked: put aside,
    /// it comes back by it (rt_aside.rs).
    pub memory_reported: Option<(i64, std::time::Instant)>,
    /// The user made room for ray tracing (`Renderer::ray_tracing_sooner`).
    pub rt_sooner: bool,
    /// Ray tracing put aside stays so (`Renderer::ray_tracing_held`).
    pub rt_held: bool,
    /// What changed among the casters that stand still since the packet
    /// before, for the projectors' kept shadow maps (held_projectors.rs).
    pub still: crate::held_projectors::StillChanges,
    /// The panorama to project from the cube of the six faces, before the
    /// frame is drawn (equirect.rs); answered by a later result.
    pub equirect: Option<Box<crate::EquirectJob>>,
    /// Count the luminance histogram of this frame shown at that exposure
    /// (the photo viewfinder; answered a few frames later).
    pub histogram: Option<f32>,
    /// A small picture of this frame's 3D view, tagged (thumbnail.rs;
    /// answered a few frames later, never waited for).
    pub thumbnail: Option<u64>,
    /// The second camera's view, drawn after this frame (second_view.rs).
    pub second_view: Option<crate::second_view::SecondViewJob>,
    /// The window's present gate, sent once (present_gate.rs).
    pub present_gate: Option<Box<dyn crate::present_gate::PresentGate>>,
    /// Start the motion history again (`Renderer::cut_motion_history`).
    pub motion_cut: bool,
    /// How far every position moved since the last frame (m, x and y): a
    /// border crossing made them relative to another region
    /// (`Renderer::shift_world`). The weather's memories move with them.
    pub world_shift: [f32; 2],
    /// The faces the ray-traced shadows trace this frame (rt_shadows.rs;
    /// None when the device does not trace).
    pub rt: Option<std::sync::Arc<crate::rt_shadows::Faces>>,
    /// When the frame began reading its input (`Renderer::mark_input`):
    /// the time to its presentation is the latency the frame pacing cuts.
    pub input_at: Option<Instant>,
}

pub(crate) struct FrameResult {
    pub index: u64,
    /// When a speculative pair of targets gave way to an upload.
    pub released_for_uploads: Option<Instant>,
    /// The renderer's side of the statistics (the scene's stores add theirs).
    pub stats: RenderStats,
    /// Last hover answer: world position under the requested pixel.
    pub hover: Option<Vec3>,
    /// The clicks answered since the last result.
    pub picks: Vec<ClickAnswer>,
    /// What was drawn under the pixels asked, by ticket.
    pub drawn: Vec<DrawnAnswer>,
    /// The poser's part pick read back since the last result (part_pick.rs):
    /// the visible part class under the cursor, 0 for none of the subject.
    pub part_pick: Option<(u32, [u32; 2])>,
    /// Last GPU culling counts read back.
    pub cull: CullCounts,
    /// The capture asked with this frame (width, height, RGBA8); None when
    /// the frame could not be drawn (no swapchain image).
    pub captured: Option<(u32, u32, Vec<u8>)>,
    /// The frame was a photo (`Capture::Snapshot`): `captured` is its image,
    /// None when it could not be drawn.
    pub snapshot: bool,
    /// The scene was drawn and the device took it: false for a frame skipped,
    /// one without its targets, and one whose submit was rejected.
    pub drew: bool,
    /// The oldest panorama asked whose readback is over (width, height,
    /// RGBA8); Some(None) when it could not be made.
    pub equirect: Option<crate::equirect::Answer>,
    /// The luminance histogram counted lately (`FramePacket::histogram`).
    pub histogram: Option<Box<[u32; crate::HISTOGRAM_BINS]>>,
    /// The small pictures made since the last result (`FramePacket::thumbnail`).
    pub thumbnails: Vec<crate::Thumbnail>,
    /// The sea grid's shore maps made since the last result
    /// (`DrawLists::water_shore`).
    pub shore_maps: Vec<crate::water_shore::ShoreMap>,
    /// What became of the windows outside since the last result.
    pub outside: Vec<crate::OutsideEvent>,
    /// The film frames read back since the last result, in their order.
    pub films: Vec<crate::film_readback::FilmFrame>,
    /// The ray tracer that drew this frame (`RtShadows::made`), 0 without
    /// one: turned off, or still being made.
    pub rt: u32,
    /// The texture table's slots whose texture writes could not be made
    /// (no staging buffer for them, write_staging.rs): their textures are
    /// to be sent again.
    pub lost_textures: Vec<u32>,
    pub spent: Spent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_or_film_frame_of_its_own_size_is_a_capture() {
        let spec = |width, height| crate::SnapshotSpec {
            width,
            height,
            interface: false,
            huds: false,
            photo: (width, height),
            cube: None,
            more: false,
            id: 0,
            preview: false,
        };
        assert!(draws_capture(Some(&Capture::Snapshot(spec(64, 32))), false));
        assert!(draws_capture(Some(&Capture::Film(1, Some(spec(64, 32)), None)), false));
        // the window's own frame, read back or not
        assert!(!draws_capture(None, false));
        assert!(!draws_capture(Some(&Capture::Full), false));
        assert!(!draws_capture(Some(&Capture::Film(1, None, None)), false));
        assert!(!draws_capture(Some(&Capture::Snapshot(spec(0, 32))), false));
        // the frames between a photo's parts
        assert!(draws_capture(None, true));
    }

    #[test]
    fn a_live_film_goes_on_without_the_window() {
        assert!(Capture::Film(1, None, None).needs_no_window());
        // (the others wait for a frame of the window)
        assert!(!Capture::Scene.needs_no_window() && !Capture::Full.needs_no_window());
    }

    #[test]
    fn a_live_films_own_image_is_kept_until_it_is_over() {
        // between two film frames, at 24 a second and in a slow scene
        assert!(!film_image_goes(false, Duration::from_millis(42)));
        assert!(!film_image_goes(false, Duration::from_secs(1)));
        // the recording has ended, the window still minimised
        assert!(film_image_goes(false, Duration::from_millis(2001)));
        // the window is back
        assert!(film_image_goes(true, Duration::ZERO));
    }

    #[test]
    fn a_refused_film_image_is_asked_for_again_and_at_once_by_the_next_film() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let refused = || Err("full".to_owned());
        let not_asked = || -> Result<u32, String> { panic!("asked for too soon") };
        let mut film = FilmImage::default();
        assert_eq!(film.get(at(0), |_| true, refused), None);
        // the pictures go on being wanted: left out, the card not asked
        assert_eq!(film.get(at(42), |_| true, not_asked), None);
        film.rest(at(60), false);
        assert_eq!(film.get(at(1_999), |_| true, not_asked), None);
        // 2 s later it is asked for again; refused once more, 4 s later
        assert_eq!(film.get(at(2_000), |_| true, refused), None);
        assert_eq!(film.get(at(5_999), |_| true, not_asked), None);
        assert_eq!(film.get(at(6_000), |_| true, || Ok(7)), Some(7));
        // kept, until the window has another size
        assert_eq!(film.get(at(6_042), |_| true, not_asked), Some(7));
        assert_eq!(film.get(at(6_084), |_| false, || Ok(8)), Some(8));
        // refused at a new size, then the film ends, or the window is back:
        // the next film asks at once
        for (rest, back) in [(8_200, false), (6_130, true)] {
            assert_eq!(film.get(at(6_126), |_| false, refused), None);
            film.rest(at(rest), back);
            assert_eq!(film.get(at(rest + 1), |_| true, || Ok(9)), Some(9));
        }
    }

    #[test]
    fn a_film_begun_right_after_a_refused_one_does_not_wait_for_it() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let refused = || Err("full".to_owned());
        let not_asked = || -> Result<u32, String> { panic!("asked for too soon") };
        let mut film = FilmImage::default();
        assert_eq!(film.get(at(0), |_| true, refused), None);
        assert_eq!(film.get(at(2_000), |_| true, refused), None);
        // the film ends, another begins half a second later, still minimised
        film.rest(at(2_100), false);
        film.begin();
        // refused too: its own wait, from the first 2 s again
        assert_eq!(film.get(at(2_600), |_| true, refused), None);
        assert_eq!(film.get(at(4_599), |_| true, not_asked), None);
        assert_eq!(film.get(at(4_600), |_| true, || Ok(7)), Some(7));
        // the image itself is kept from one film to the next
        film.begin();
        assert_eq!(film.get(at(4_700), |_| true, not_asked), Some(7));
    }

    #[test]
    fn scene_capture_wins_and_needs_a_readable_surface() {
        assert_eq!(capture_for(false, false, true), None);
        assert_eq!(capture_for(true, false, true), Some(Capture::Scene));
        assert_eq!(capture_for(false, true, true), Some(Capture::Full));
        // both asked: the 3D view alone, as before (one answer for both)
        assert_eq!(capture_for(true, true, true), Some(Capture::Scene));
        // a surface without COPY_SRC never answers: no capture is carried,
        // so the frame is not made to wait for one
        assert_eq!(capture_for(true, true, false), None);
    }
}
