//! What has just grown on screen.
//!
//! A texture is asked for at the level its size on screen calls for, and the
//! draw lists note those sizes for a thirtieth of the objects each frame
//! (`Scene::build_lists`). After a turn of the camera or a zoom, an object
//! that came into view waited for its turn before its textures were asked
//! for: up to 30 frames, half a second at 60 frames a second and a second
//! and a half at 20.
//!
//! While the camera moves, this looks at a part of the objects each frame,
//! only at their culling spheres (`CullObject`, one small table instead of
//! the objects themselves), and gives those that came into view, or grew by
//! half a level, to the notes of the same frame (`Scene::fresh_usage`). The
//! thirtieths go on as before, and they alone lower a size.

use super::{CullView, FastSet};
use aurora_render::gpu_cull::{CullObject, object_flags};
use glam::{Vec3, Vec4};

/// The objects looked at in one frame: this share of them, or this many if
/// that is more.
const SHARE: usize = 8;
const AT_LEAST: usize = 4096;
/// Objects given to the notes in one frame at most, as reading their faces
/// costs far more than looking at their spheres. The next frame goes on from
/// there.
const AT_ONCE: usize = 256;
/// Growth of the squared size on screen that is worth a note: half a level.
const GROWN: f32 = 2.0;

/// `GrowthWatch::sizes` of a slot that was never looked at, or that holds
/// nothing to look at.
const UNKNOWN: f32 = -1.0;
const OUT_OF_VIEW: f32 = 0.0;

/// The side planes of a view, and those of the second camera with its
/// picture's height: a window enlarged at the same shape shows everything
/// larger through the same planes.
type Planes = ([Vec4; 6], Option<([Vec4; 6], f32)>);

#[derive(Default)]
pub struct GrowthWatch {
    /// Squared size on screen of each object slot when it was last given to
    /// the notes, or a smaller one seen since.
    sizes: Vec<f32>,
    /// The view of the last look.
    planes: Option<Planes>,
    /// The camera was moving too fast for `importance_to_camera` then.
    fast: bool,
    /// The next slot to look at, and how many are left before each was
    /// looked at since the view last changed.
    next: usize,
    left: usize,
}

impl GrowthWatch {
    /// Looks at this frame's part of the objects, if the view changed since
    /// all were looked at, and adds those that grew to `grown`. `wearer`
    /// gives the sphere of an avatar, which stands for all it wears.
    pub fn look(
        &mut self,
        objects: &[CullObject],
        view: &CullView,
        wearer: impl Fn(usize) -> Option<(Vec3, f32)>,
        grown: &mut FastSet<usize>,
    ) {
        let count = objects.len();
        let planes = (view.planes, view.second.map(|s| (s.planes, s.screen_height)));
        if self.planes != Some(planes) {
            self.planes = Some(planes);
            self.left = count;
        }
        if self.fast && !view.camera_fast {
            // the textures near the camera and in the middle of the view are
            // sized finer again (texture_importance.rs): noted once more
            for size in self.sizes.iter_mut().filter(|size| **size > OUT_OF_VIEW) {
                *size = OUT_OF_VIEW;
            }
            self.left = count;
        }
        self.fast = view.camera_fast;
        self.sizes.resize(count, UNKNOWN);
        self.left = self.left.min(count);
        let mut looks = self.left.min((count / SHARE).max(AT_LEAST));
        let mut given = 0;
        while looks > 0 && given < AT_ONCE {
            looks -= 1;
            self.left -= 1;
            if self.next >= count {
                self.next = 0;
            }
            let i = self.next;
            self.next += 1;
            let size = squared_size(&objects[i], view, &wearer).unwrap_or(UNKNOWN);
            let last = &mut self.sizes[i];
            if *last >= OUT_OF_VIEW && size > GROWN * *last {
                *last = size;
                grown.insert(i);
                given += 1;
            } else if *last < OUT_OF_VIEW || size < *last {
                *last = size;
            }
        }
    }
}

/// Square of an object's radius on screen, for half the height of the view;
/// the larger of the two views when the second camera sees it, in the main
/// view's measure, as `texture_pixels` sizes its textures; 0 out of view. None for what the notes do not look at: an empty slot, a
/// HUD, an object left out of the picture, or one whose place only the GPU
/// knows (`anchors::MOVER`).
fn squared_size(o: &CullObject, view: &CullView, wearer: impl Fn(usize) -> Option<(Vec3, f32)>) -> Option<f32> {
    use object_flags::{ACTIVE, HIDDEN, HUD};
    if o.flags & (ACTIVE | HIDDEN | HUD) != ACTIVE {
        return None;
    }
    let [x, y, z, radius] = o.sphere;
    let (centre, radius) = if o.anchor == 0 {
        (Vec3::new(x, y, z), radius)
    } else {
        wearer(o.avatar as usize)?
    };
    if !view.sphere_visible(centre, radius) {
        return Some(OUT_OF_VIEW);
    }
    let size = |eye: Vec3, tan_half_fov: f32| radius / (centre.distance(eye).max(1e-3) * tan_half_fov);
    let main = size(view.eye, view.tan_half_fov);
    let larger = view.second_sees(centre, radius).map_or(main, |s| {
        main.max(size(s.eye, s.tan_half_fov) * s.screen_height / view.screen_height.max(1.0))
    });
    Some(larger.powi(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at the origin that looks along `towards` with a vertical
    /// field of `fov` degrees.
    fn camera(towards: Vec3, fov: f32) -> CullView {
        let fov = fov.to_radians();
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1.5, 0.1);
        let from = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, towards, Vec3::Z);
        let mut view = CullView::new(projection * from, Vec3::ZERO, 900.0, fov);
        view.camera_fast = false;
        view
    }

    fn object(centre: Vec3) -> CullObject {
        CullObject {
            sphere: centre.extend(1.0).to_array(),
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        }
    }

    /// The objects given to the notes by one look.
    fn grown(watch: &mut GrowthWatch, objects: &[CullObject], view: &CullView) -> Vec<usize> {
        let mut grown = FastSet::default();
        watch.look(objects, view, |_| None, &mut grown);
        let mut grown: Vec<_> = grown.into_iter().collect();
        grown.sort_unstable();
        grown
    }

    #[test]
    fn what_a_turn_brings_into_view_is_noted_at_once_and_only_once() {
        let objects = [object(Vec3::X * 20.0), object(Vec3::NEG_X * 20.0)];
        let (front, back) = (camera(Vec3::X, 60.0), camera(Vec3::NEG_X, 60.0));
        let mut watch = GrowthWatch::default();
        // an object has its sizes noted when its faces are built: nothing
        // to add the first time it is seen
        assert!(grown(&mut watch, &objects, &front).is_empty());
        assert_eq!(grown(&mut watch, &objects, &back), [1]);
        assert!(grown(&mut watch, &objects, &back).is_empty());
        assert_eq!(grown(&mut watch, &objects, &front), [0]);
        assert_eq!(grown(&mut watch, &objects, &back), [1]);
    }

    #[test]
    fn a_camera_at_rest_costs_nothing() {
        let mut objects = vec![object(Vec3::X * 20.0); 3];
        let view = camera(Vec3::X, 60.0);
        let mut watch = GrowthWatch::default();
        assert!(grown(&mut watch, &objects, &view).is_empty());
        assert_eq!(watch.left, 0);
        // what moves by itself is left to the thirtieths
        objects[1] = object(Vec3::X * 2.0);
        assert!(grown(&mut watch, &objects, &view).is_empty());
        assert_eq!(grown(&mut watch, &objects, &camera(Vec3::X, 59.0)), [1]);
    }

    #[test]
    fn a_zoom_notes_what_grew_by_half_a_level() {
        let objects = [object(Vec3::X * 20.0)];
        let mut watch = GrowthWatch::default();
        grown(&mut watch, &objects, &camera(Vec3::X, 60.0));
        assert!(grown(&mut watch, &objects, &camera(Vec3::X, 50.0)).is_empty());
        // (1.24 times larger, then 1.6 times, both from the first)
        assert_eq!(grown(&mut watch, &objects, &camera(Vec3::X, 40.0)), [0]);
        // back, then in again
        assert!(grown(&mut watch, &objects, &camera(Vec3::X, 60.0)).is_empty());
        assert_eq!(grown(&mut watch, &objects, &camera(Vec3::X, 40.0)), [0]);
    }

    #[test]
    fn what_the_second_camera_comes_close_to_is_noted_while_the_main_one_rests() {
        use glam::camera::rh::{proj::directx::perspective_infinite_reverse, view::look_to_mat4};
        let objects = [object(Vec3::X * 40.0)];
        let main = camera(Vec3::X, 60.0);
        let with_second = |x: f32, height: u32| {
            let (eye, fov) = (Vec3::X * x, 30f32.to_radians());
            let look = look_to_mat4(eye, Vec3::X, Vec3::Z);
            main.with_second(
                look,
                perspective_infinite_reverse(fov, 0.75, 0.05),
                eye,
                fov,
                [height * 3 / 4, height],
            )
        };
        let mut watch = GrowthWatch::default();
        assert!(grown(&mut watch, &objects, &main).is_empty());
        // (as large as in the main view, 900 pixels high)
        assert!(grown(&mut watch, &objects, &with_second(-40.0, 900)).is_empty());
        assert_eq!(grown(&mut watch, &objects, &with_second(30.0, 900)), [0]);
        // closed, then opened as small as a stamp: no larger than the main view's
        assert!(grown(&mut watch, &objects, &main).is_empty());
        assert!(grown(&mut watch, &objects, &with_second(30.0, 90)).is_empty());
        assert_eq!(grown(&mut watch, &objects, &with_second(37.0, 480)), [0]);
        // its window enlarged at the same shape: the same planes
        assert!(grown(&mut watch, &objects, &with_second(37.0, 480)).is_empty());
        assert_eq!(grown(&mut watch, &objects, &with_second(37.0, 960)), [0]);
    }

    #[test]
    fn a_large_scene_is_looked_at_in_parts_and_nothing_is_lost() {
        let objects: Vec<_> = (0..40_000)
            .map(|i| object(if i % 50 == 0 { Vec3::NEG_X } else { Vec3::X } * 20.0))
            .collect();
        let mut watch = GrowthWatch::default();
        for frame in 0..SHARE {
            assert!(grown(&mut watch, &objects, &camera(Vec3::X, 60.0)).is_empty(), "frame {frame}");
        }
        assert_eq!(watch.left, 0);
        let mut seen = vec![];
        for _ in 0..SHARE {
            let part = grown(&mut watch, &objects, &camera(Vec3::NEG_X, 60.0));
            assert_eq!(part.len(), 40_000 / 50 / SHARE);
            seen.extend(part);
        }
        assert_eq!(seen, (0..40_000).step_by(50).collect::<Vec<_>>());
        // more at once than a frame takes: the next ones go on
        let mut frames = 0;
        let mut seen = 0;
        while watch.left > 0 || frames == 0 {
            let part = grown(&mut watch, &objects, &camera(Vec3::X, 60.0));
            assert!(part.len() <= AT_ONCE);
            seen += part.len();
            frames += 1;
        }
        assert_eq!(seen, 40_000 - 800);
        assert!(frames >= seen / AT_ONCE);
    }

    #[test]
    fn a_camera_that_calms_down_notes_its_view_again() {
        let objects = [object(Vec3::X * 20.0), object(Vec3::NEG_X * 20.0)];
        let calm = camera(Vec3::X, 60.0);
        let mut fast = calm;
        fast.camera_fast = true;
        let mut watch = GrowthWatch::default();
        assert!(grown(&mut watch, &objects, &fast).is_empty());
        assert_eq!(grown(&mut watch, &objects, &calm), [0]);
        assert!(grown(&mut watch, &objects, &calm).is_empty());
    }

    #[test]
    fn what_is_worn_follows_its_wearer_and_the_rest_is_left_out() {
        let worn = |avatar| CullObject {
            anchor: 3,
            avatar,
            ..object(Vec3::ZERO)
        };
        let flagged = |flag| CullObject {
            flags: object_flags::ACTIVE | flag,
            ..object(Vec3::NEG_X * 20.0)
        };
        let objects = [
            worn(0),
            worn(1),
            // placed by the object that moves it: only the GPU knows where
            worn(aurora_render::gpu_cull::NO_OBJECT),
            flagged(object_flags::HUD),
            flagged(object_flags::HIDDEN),
            CullObject::NONE,
        ];
        let wearer = |a: usize| [Vec3::X, Vec3::NEG_X].get(a).map(|at| (*at * 10.0, 2.5));
        let mut watch = GrowthWatch::default();
        let mut grown = FastSet::default();
        watch.look(&objects, &camera(Vec3::X, 60.0), wearer, &mut grown);
        assert!(grown.is_empty());
        watch.look(&objects, &camera(Vec3::NEG_X, 60.0), wearer, &mut grown);
        assert_eq!(grown.into_iter().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn places_that_are_no_numbers_are_harmless() {
        let objects = [
            object(Vec3::splat(f32::NAN)),
            object(Vec3::splat(f32::INFINITY)),
            object(Vec3::ZERO),
        ];
        let mut watch = GrowthWatch::default();
        for towards in [Vec3::X, Vec3::NEG_X, Vec3::X] {
            grown(&mut watch, &objects, &camera(towards, 60.0));
        }
        assert!(grown(&mut watch, &[], &camera(Vec3::X, 50.0)).is_empty());
    }
}
