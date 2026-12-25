//! Requests cross to the rendering worker without moving graphics/session ownership.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum VrState {
    Unavailable,
    Off,
    Starting,
    Active,
    Stopping,
    Failed,
}
impl VrState {
    pub fn engaged(self) -> bool {
        matches!(self, Self::Starting | Self::Active | Self::Stopping)
    }
}
#[derive(Debug, Clone, Copy)]
pub struct TrackedHand {
    pub position: glam::Vec3,
    pub rotation: glam::Quat,
    pub aim_origin: glam::Vec3,
    pub aim_dir: glam::Vec3,
    pub trigger: f32,
    pub squeeze: f32,
    /// Finger curl values `[thumb, index, middle, ring, pinky]` in `0.0..=1.0`.
    pub fingers: [f32; 5],
}

/// One coherent predicted VIEW-space sample, with its coordinate/reference identity.
#[derive(Debug, Clone, Copy)]
pub struct HeadPose {
    pub rotation: glam::Quat,
    pub world_rotation: glam::Quat,
    pub position: glam::Vec3,
    pub rig_position: glam::Vec3,
    pub hands: [Option<TrackedHand>; 2],
    pub generation: u64,
    pub origin: Option<u64>,
    pub revision: u64,
    pub sampled: std::time::Instant,
    pub mode: crate::stereo_view::RigMode,
}
impl HeadPose {
    pub fn fresh(&self) -> bool {
        self.sampled.elapsed() <= std::time::Duration::from_millis(250)
    }
    pub fn matches(&self, origin: Option<u64>, revision: u64) -> bool {
        self.fresh() && self.origin == origin && self.revision == revision
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VrUiInput {
    pub ui_visible: bool,
    pub pointer_uv: Option<[f32; 2]>,
    pub primary_down: bool,
    pub secondary_down: bool,
    pub world_primary_down: bool,
    pub world_secondary_down: bool,
    pub world_ray_origin: Option<[f32; 3]>,
    pub world_ray_dir: Option<[f32; 3]>,
    pub scroll_delta: [f32; 2],
    pub move_stick: [f32; 2],
    pub turn_stick: f32,
    pub grab_active: bool,
    pub active_hand: u8,
    pub seq: u64,
    /// Independent per-hand curved-UI UV positions (`[left, right]`) for dual-pointer VR typing.
    pub hand_uvs: [Option<[f32; 2]>; 2],
    /// Independent per-hand trigger-held states (`[left, right]`).
    pub hand_primary_down: [bool; 2],
    /// Monotonic per-hand rising-edge trigger counters on the UI cylinder (`[left, right]`).
    pub hand_press_seq: [u64; 2],
    /// UV captured at each hand's most recent rising trigger edge on the UI cylinder.
    pub hand_press_uv: [Option<[f32; 2]>; 2],
}

impl VrUiInput {
    fn reset_visible() -> Self {
        Self {
            ui_visible: true,
            ..Default::default()
        }
    }
}

/// Maximum number of world-space triangles submitted for VR overlays.
pub const MAX_WORLD_OVERLAY_VERTS: usize = 16384;
/// Maximum number of stereo billboarded avatar name tags drawn in VR.
pub const MAX_VR_NAME_TAGS: usize = 32;

/// One camera-facing avatar name tag billboard anchored in SL world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VrNameTagQuad {
    /// World-space anchor right above the avatar's head (meters).
    pub head_pos: [f32; 3],
    /// Pixel aspect ratio (`width / height`) of the rendered label cell in the atlas.
    pub aspect: f32,
    /// Relative height multiplier (1.0 = single line, ~1.4 = with subtitle).
    pub height_mult: f32,
    /// Normalized UV minimum inside the packed VR name tag atlas texture.
    pub uv_min: [f32; 2],
    /// Normalized UV maximum inside the packed VR name tag atlas texture.
    pub uv_max: [f32; 2],
}

/// Offscreen egui-tessellated label atlas and corresponding world-space anchors
/// for rendering crisp stereo VR avatar name tags above residents' heads.
#[derive(Clone, Default)]
pub struct VrNameTagBatch {
    pub atlas_size: [u32; 2],
    pub quads: Vec<VrNameTagQuad>,
    pub primitives: Vec<egui::epaint::ClippedPrimitive>,
}

/// Horizontal and vertical multipliers expanding the VR UI texture into a
/// wrap-around curved cylinder while keeping the center screen at 1x native layout.
pub const VR_UI_CYL_WIDTH_MULT: f32 = 3.5;
pub const VR_UI_CYL_HEIGHT_MULT: f32 = 1.5;

/// Expanded egui canvas bounds `(min, max)` around the native screen rect so
/// floating windows can be dragged freely across the curved VR cylinder.
pub fn vr_cylinder_rect(native_min: [f32; 2], native_max: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let w = (native_max[0] - native_min[0]).max(1.0);
    let h = (native_max[1] - native_min[1]).max(1.0);
    let pad_x = w * (VR_UI_CYL_WIDTH_MULT - 1.0) * 0.5;
    let pad_y = h * (VR_UI_CYL_HEIGHT_MULT - 1.0) * 0.5;
    (
        [native_min[0] - pad_x, native_min[1] - pad_y],
        [native_max[0] + pad_x, native_max[1] + pad_y],
    )
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct VrWorldVert {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VrWorldTarget {
    pub ui_owns_pointer: bool,
    pub hit_distance: Option<f32>,
    pub interactive: bool,
}

pub(crate) struct Control {
    wanted: AtomicBool,
    state: AtomicU8,
    focused: AtomicBool,
    head_pose: Mutex<Option<HeadPose>>,
    reference: AtomicU64,
    default_resolution: AtomicU64,
    /// The runtime announced it is going away (`xr_frame::runtime_leaving`):
    /// VR is over for this renderer, which the viewer replaces by one
    /// without the runtime.
    runtime_lost: AtomicBool,
    ui_input: Mutex<VrUiInput>,
    world_target: Mutex<VrWorldTarget>,
    world_overlay: Mutex<Vec<VrWorldVert>>,
    name_tags: Mutex<Option<VrNameTagBatch>>,
    hand_press_seq: [AtomicU64; 2],
    ui_visible: AtomicBool,
    ui_toggle_req: AtomicBool,
    ui_show_req: AtomicBool,
    ui_recenter_req: AtomicBool,
}
impl Control {
    pub fn new(available: bool) -> Self {
        Self {
            wanted: AtomicBool::new(false),
            focused: AtomicBool::new(false),
            head_pose: Mutex::new(None),
            reference: AtomicU64::new(0),
            default_resolution: AtomicU64::new(0),
            runtime_lost: AtomicBool::new(false),
            state: AtomicU8::new(if available { VrState::Off } else { VrState::Unavailable } as u8),
            ui_input: Mutex::new(VrUiInput::reset_visible()),
            world_target: Mutex::new(VrWorldTarget::default()),
            world_overlay: Mutex::new(Vec::new()),
            name_tags: Mutex::new(None),
            hand_press_seq: [AtomicU64::new(0), AtomicU64::new(0)],
            ui_visible: AtomicBool::new(true),
            ui_toggle_req: AtomicBool::new(false),
            ui_show_req: AtomicBool::new(false),
            ui_recenter_req: AtomicBool::new(false),
        }
    }
    pub fn ui_input(&self) -> VrUiInput {
        self.ui_input.try_lock().map(|guard| *guard).unwrap_or_else(|_| VrUiInput {
            ui_visible: self.ui_visible(),
            hand_press_seq: [
                self.hand_press_seq[0].load(Ordering::Acquire),
                self.hand_press_seq[1].load(Ordering::Acquire),
            ],
            ..Default::default()
        })
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn set_ui_input(&self, input: VrUiInput) {
        self.ui_visible.store(input.ui_visible, Ordering::Release);
        self.hand_press_seq[0].store(input.hand_press_seq[0], Ordering::Release);
        self.hand_press_seq[1].store(input.hand_press_seq[1], Ordering::Release);
        if let Ok(mut guard) = self.ui_input.try_lock() {
            *guard = input;
        }
    }
    pub fn set_world_target(&self, mut target: VrWorldTarget) {
        target.hit_distance = target.hit_distance.filter(|d| d.is_finite() && *d > 0.0);
        if let Ok(mut guard) = self.world_target.try_lock() {
            *guard = target;
        }
    }
    pub fn world_target(&self) -> VrWorldTarget {
        self.world_target.try_lock().map(|guard| *guard).unwrap_or_default()
    }
    pub fn set_world_overlay(&self, mut verts: Vec<VrWorldVert>) {
        if verts.len() > MAX_WORLD_OVERLAY_VERTS {
            verts.truncate(MAX_WORLD_OVERLAY_VERTS - (MAX_WORLD_OVERLAY_VERTS % 3));
        }
        if let Ok(mut guard) = self.world_overlay.try_lock() {
            *guard = verts;
        }
    }
    pub fn world_overlay(&self) -> Vec<VrWorldVert> {
        self.world_overlay.try_lock().map(|guard| guard.clone()).unwrap_or_default()
    }
    pub fn set_name_tags(&self, mut batch: Option<VrNameTagBatch>) {
        if let Some(ref mut b) = batch {
            if b.quads.len() > MAX_VR_NAME_TAGS {
                b.quads.truncate(MAX_VR_NAME_TAGS);
            }
            if b.quads.is_empty() || b.primitives.is_empty() || b.atlas_size[0] == 0 || b.atlas_size[1] == 0 {
                batch = None;
            }
        }
        if let Ok(mut guard) = self.name_tags.try_lock() {
            *guard = batch;
        }
    }
    pub fn name_tags(&self) -> Option<VrNameTagBatch> {
        self.name_tags.try_lock().ok().and_then(|guard| guard.clone())
    }
    pub fn ui_visible(&self) -> bool {
        self.ui_visible.load(Ordering::Acquire)
    }
    pub fn request_ui_toggle(&self) {
        self.ui_toggle_req.store(true, Ordering::Release);
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn take_ui_toggle(&self) -> bool {
        self.ui_toggle_req.swap(false, Ordering::AcqRel)
    }
    pub fn request_ui_show(&self) {
        self.ui_show_req.store(true, Ordering::Release);
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn take_ui_show(&self) -> bool {
        self.ui_show_req.swap(false, Ordering::AcqRel)
    }
    pub fn request_ui_recenter(&self) {
        self.ui_recenter_req.store(true, Ordering::Release);
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn take_ui_recenter(&self) -> bool {
        self.ui_recenter_req.swap(false, Ordering::AcqRel)
    }
    pub fn default_resolution(&self) -> Option<[u32; 2]> {
        let packed = self.default_resolution.load(Ordering::Acquire);
        let size = [(packed >> 32) as u32, packed as u32];
        (size[0] != 0 && size[1] != 0).then_some(size)
    }

    pub fn set_default_resolution(&self, size: Option<[u32; 2]>) {
        let packed = size.map_or(0, |[w, h]| (u64::from(w) << 32) | u64::from(h));
        self.default_resolution.store(packed, Ordering::Release);
    }

    pub fn head_pose(&self) -> Option<HeadPose> {
        if !self.focused() {
            return None;
        }
        self.head_pose.try_lock().ok().and_then(|pose| *pose).filter(HeadPose::fresh)
    }
    pub fn reference(&self, changed: bool) -> u64 {
        if changed {
            self.reference.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            self.reference.load(Ordering::Acquire)
        }
    }
    pub fn set_head_pose(&self, mut pose: HeadPose) {
        let length = pose.rotation.length_squared();
        if !pose.rotation.is_finite()
            || !length.is_finite()
            || length < 1e-8
            || !pose.position.is_finite()
            || !pose.rig_position.is_finite()
        {
            return;
        }
        pose.rotation = pose.rotation.normalize();
        if let Ok(mut head) = self.head_pose.try_lock() {
            *head = Some(pose);
        }
    }
    pub fn runtime_lost(&self) -> bool {
        self.runtime_lost.load(Ordering::Acquire)
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn lose_runtime(&self) {
        self.runtime_lost.store(true, Ordering::Release);
        self.finish(false);
        self.state.store(VrState::Unavailable as u8, Ordering::Release);
    }
    pub fn focused(&self) -> bool {
        self.focused.load(Ordering::Acquire)
    }
    pub fn set_focused(&self, focused: bool) {
        self.focused.store(focused, Ordering::Release);
        if !focused && let Ok(mut guard) = self.ui_input.try_lock() {
            *guard = VrUiInput {
                ui_visible: self.ui_visible(),
                hand_press_seq: [
                    self.hand_press_seq[0].load(Ordering::Acquire),
                    self.hand_press_seq[1].load(Ordering::Acquire),
                ],
                ..Default::default()
            };
        }
    }
    pub fn state(&self) -> VrState {
        match self.state.load(Ordering::Acquire) {
            1 => VrState::Off,
            2 => VrState::Starting,
            3 => VrState::Active,
            4 => VrState::Stopping,
            5 => VrState::Failed,
            _ => VrState::Unavailable,
        }
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }
    pub fn request(&self, on: bool) -> bool {
        if self.state() == VrState::Unavailable {
            return false;
        }
        self.wanted.store(on, Ordering::Release);
        if let Ok(mut head) = self.head_pose.try_lock() {
            *head = None;
        }
        self.focused.store(false, Ordering::Release);
        self.ui_visible.store(true, Ordering::Release);
        self.ui_toggle_req.store(false, Ordering::Release);
        self.ui_show_req.store(false, Ordering::Release);
        self.ui_recenter_req.store(false, Ordering::Release);
        if let Ok(mut guard) = self.ui_input.try_lock() {
            *guard = VrUiInput::reset_visible();
        }
        if let Ok(mut guard) = self.world_target.try_lock() {
            *guard = VrWorldTarget::default();
        }
        if let Ok(mut guard) = self.world_overlay.try_lock() {
            guard.clear();
        }
        if let Ok(mut guard) = self.name_tags.try_lock() {
            *guard = None;
        }
        self.state.store(
            if on {
                VrState::Starting
            } else if self.state().engaged() {
                VrState::Stopping
            } else {
                VrState::Off
            } as u8,
            Ordering::Release,
        );
        true
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn started(&self) {
        self.state.store(
            if self.wanted() { VrState::Active } else { VrState::Stopping } as u8,
            Ordering::Release,
        );
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
    pub fn finish(&self, failed: bool) {
        self.wanted.store(false, Ordering::Release);
        self.focused.store(false, Ordering::Release);
        if let Ok(mut head) = self.head_pose.try_lock() {
            *head = None;
        }
        self.ui_visible.store(true, Ordering::Release);
        self.ui_toggle_req.store(false, Ordering::Release);
        self.ui_show_req.store(false, Ordering::Release);
        self.ui_recenter_req.store(false, Ordering::Release);
        if let Ok(mut guard) = self.ui_input.try_lock() {
            *guard = VrUiInput::reset_visible();
        }
        if let Ok(mut guard) = self.world_target.try_lock() {
            *guard = VrWorldTarget::default();
        }
        if let Ok(mut guard) = self.world_overlay.try_lock() {
            guard.clear();
        }
        if let Ok(mut guard) = self.name_tags.try_lock() {
            *guard = None;
        }
        self.state
            .store(if failed { VrState::Failed } else { VrState::Off } as u8, Ordering::Release);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(rotation: glam::Quat) -> HeadPose {
        HeadPose {
            rotation,
            world_rotation: glam::Quat::IDENTITY,
            position: glam::Vec3::ZERO,
            rig_position: glam::Vec3::ZERO,
            hands: [None, None],
            generation: 1,
            mode: crate::stereo_view::RigMode::FirstPerson,
            origin: Some(42),
            revision: 0,
            sampled: std::time::Instant::now(),
        }
    }
    #[test]
    fn resolution_metadata_is_available_before_headset_focus() {
        let control = Control::new(true);
        assert_eq!(control.default_resolution(), None);
        control.set_default_resolution(Some([1440, 1600]));
        assert_eq!(control.default_resolution(), Some([1440, 1600]));
        assert!(!control.focused());
        control.set_default_resolution(None);
        assert_eq!(control.default_resolution(), None);
    }

    #[test]
    fn vr_feedback_rejects_invalid_positions_quaternions_and_stale_samples() {
        let control = Control::new(true);
        control.set_focused(true);
        control.set_head_pose(sample(glam::Quat::from_xyzw(f32::MAX, 0.0, 0.0, 1.0)));
        assert!(control.head_pose().is_none());
        let mut pose = sample(glam::Quat::IDENTITY);
        pose.position.x = f32::NAN;
        control.set_head_pose(pose);
        assert!(control.head_pose().is_none());
        let mut pose = sample(glam::Quat::IDENTITY);
        pose.sampled -= std::time::Duration::from_secs(1);
        control.set_head_pose(pose);
        assert!(control.head_pose().is_none());
    }
    #[test]
    fn vr_head_pose_is_coherent_and_clears_across_sessions_and_focus_loss() {
        let control = Control::new(true);
        control.request(true);
        let mut pose = sample(glam::Quat::from_rotation_y(1.2));
        pose.position = glam::Vec3::new(2.0, 3.0, 4.0);
        control.set_head_pose(pose);
        control.set_focused(true);
        let received = control.head_pose().expect("pose");
        assert_eq!(
            (received.rotation, received.position, received.generation, received.origin),
            (pose.rotation, pose.position, 1, Some(42))
        );
        control.set_focused(false);
        assert!(control.head_pose().is_none());
        control.finish(false);
        control.request(true);
        control.set_focused(true);
        assert!(control.head_pose().is_none());
        assert_eq!(control.reference(true), 1);
        assert_eq!(control.reference(true), 2);
    }
    #[test]
    fn vr_same_region_short_teleport_rejects_fresh_in_flight_old_revision() {
        let mut before = sample(glam::Quat::IDENTITY);
        before.position = glam::Vec3::new(0.5, 0.0, 1.6);
        assert!(before.matches(Some(42), 0));
        assert!(
            !before.matches(Some(42), 1),
            "a fresh sample at the same region is still stale after teleport"
        );
        before.revision = 1;
        assert!(before.matches(Some(42), 1));
    }
    #[test]
    fn vr_control_repeated_start_stop_and_retry() {
        let c = Control::new(true);
        for _ in 0..3 {
            assert!(c.request(true));
            assert!(c.wanted());
            assert_eq!(c.state(), VrState::Starting);
            c.started();
            assert_eq!(c.state(), VrState::Active);
            assert!(c.request(false));
            assert_eq!(c.state(), VrState::Stopping);
            c.finish(false);
            assert_eq!(c.state(), VrState::Off);
        }
        c.request(true);
        c.finish(true);
        assert_eq!(c.state(), VrState::Failed);
        assert!(c.request(true));
        assert_eq!(c.state(), VrState::Starting);
    }
    #[test]
    fn vr_control_unavailable_and_cancelled_start() {
        let unavailable = Control::new(false);
        assert!(!unavailable.request(true));
        assert!(!unavailable.wanted());
        let c = Control::new(true);
        c.request(true);
        c.request(false);
        c.started();
        assert_eq!(c.state(), VrState::Stopping);
        assert!(!c.wanted());
        c.finish(false);
        assert!(!c.state().engaged());
    }

    #[test]
    fn a_runtime_that_goes_away_ends_vr_and_refuses_new_requests() {
        let c = Control::new(true);
        assert!(!c.runtime_lost());
        c.request(true);
        c.started();
        c.lose_runtime();
        assert!(c.runtime_lost());
        assert_eq!(c.state(), VrState::Unavailable);
        assert!(!c.wanted());
        assert!(!c.request(true));
    }

    #[test]
    fn vr_ui_input_and_requests_round_trip() {
        let c = Control::new(true);
        assert!(c.ui_visible());
        assert!(c.ui_input().ui_visible);
        assert!(!c.take_ui_toggle());
        assert!(!c.take_ui_show());
        assert!(!c.take_ui_recenter());
        c.request_ui_toggle();
        c.request_ui_show();
        c.request_ui_recenter();
        assert!(c.take_ui_toggle());
        assert!(!c.take_ui_toggle());
        assert!(c.take_ui_show());
        assert!(!c.take_ui_show());
        assert!(c.take_ui_recenter());
        assert!(!c.take_ui_recenter());
        c.set_ui_input(VrUiInput {
            ui_visible: false,
            pointer_uv: Some([0.25, 0.75]),
            primary_down: true,
            secondary_down: false,
            world_primary_down: true,
            world_secondary_down: true,
            world_ray_origin: Some([1.0, 2.0, 3.0]),
            world_ray_dir: Some([1.0, 0.0, 0.0]),
            scroll_delta: [0.0, 1.0],
            move_stick: [-0.5, 0.8],
            turn_stick: 0.65,
            grab_active: true,
            active_hand: 1,
            seq: 7,
            hand_uvs: [Some([0.2, 0.4]), Some([0.8, 0.6])],
            hand_primary_down: [true, false],
            hand_press_seq: [3, 4],
            hand_press_uv: [Some([0.2, 0.4]), Some([0.8, 0.6])],
        });
        assert!(!c.ui_visible());
        assert_eq!(c.ui_input().pointer_uv, Some([0.25, 0.75]));
        assert!(c.ui_input().world_primary_down);
        assert!(c.ui_input().world_secondary_down);
        assert_eq!(c.ui_input().world_ray_origin, Some([1.0, 2.0, 3.0]));
        assert_eq!(c.ui_input().move_stick, [-0.5, 0.8]);
        assert!((c.ui_input().turn_stick - 0.65).abs() < 1e-6);
        assert!(c.ui_input().grab_active);
        // Losing focus clears transient buttons/sticks while preserving ui_visible and press counters.
        c.set_focused(false);
        assert!(!c.ui_visible());
        assert!(!c.ui_input().primary_down);
        assert!(!c.ui_input().world_primary_down);
        assert_eq!(c.ui_input().hand_press_seq, [3, 4]);
        c.finish(false);
        assert!(c.ui_visible());
        assert_eq!(c.ui_input().pointer_uv, None);
        assert!(!c.ui_input().world_primary_down);
        assert!(!c.ui_input().world_secondary_down);
        assert_eq!(c.ui_input().world_ray_origin, None);
        assert_eq!(c.ui_input().move_stick, [0.0, 0.0]);
        assert_eq!(c.ui_input().turn_stick, 0.0);
        assert!(!c.ui_input().grab_active);

        c.set_world_target(VrWorldTarget {
            ui_owns_pointer: true,
            hit_distance: Some(4.25),
            interactive: true,
        });
        assert_eq!(
            c.world_target(),
            VrWorldTarget {
                ui_owns_pointer: true,
                hit_distance: Some(4.25),
                interactive: true,
            }
        );
        c.set_world_target(VrWorldTarget {
            ui_owns_pointer: false,
            hit_distance: Some(f32::NAN),
            interactive: false,
        });
        assert_eq!(c.world_target().hit_distance, None);
        c.set_world_target(VrWorldTarget {
            ui_owns_pointer: false,
            hit_distance: Some(-1.0),
            interactive: true,
        });
        assert_eq!(c.world_target().hit_distance, None);
        assert!(c.world_target().interactive);
        c.set_world_overlay(vec![VrWorldVert::default(); MAX_WORLD_OVERLAY_VERTS + 7]);
        let ov = c.world_overlay();
        assert!(ov.len() <= MAX_WORLD_OVERLAY_VERTS);
        assert_eq!(ov.len() % 3, 0);
        c.finish(false);
        assert_eq!(c.world_target(), VrWorldTarget::default());
        assert!(c.world_overlay().is_empty());
    }
}
