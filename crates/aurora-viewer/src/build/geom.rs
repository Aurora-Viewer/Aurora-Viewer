// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llglsandbox.cpp, llmath/llmath.h, llmath/llquaternion.cpp,
//   newview/llmanip.cpp, newview/llmanip.h,
//   newview/llmaniprotate.cpp, newview/llmaniprotate.h,
//   newview/llpanelobject.cpp,
//   newview/llmanipscale.cpp, newview/llmanipscale.h,
//   newview/llmaniptranslate.cpp, newview/llmaniptranslate.h,
//   newview/lltoolselectrect.cpp, newview/lltoolselectrect.h, llui/llui.cpp,
//   llui/llui.h, llui/llspinctrl.cpp, newview/llviewercamera.cpp,
//   newview/llviewercamera.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_tools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Camera and geometry helpers of the build tools (LLManip / LLViewerCamera
//! math: screen-size scaling, mouse rays, line / plane intersections,
//! grid subdivision levels) and the Euler angles of the rotation fields.

use egui::Pos2;
use glam::{Mat4, Quat, Vec3, Vec4};

/// What the manipulators need to know about the camera this frame.
#[derive(Debug, Clone, Copy)]
pub struct Cam {
    pub hud: Option<aurora_render::HudView>,
    pub eye: Vec3,
    pub at: Vec3,
    pub left: Vec3,
    pub up: Vec3,
    /// Origin subtracted before applying the clip matrix. The world renderer
    /// uses the eye so that nearby vertices keep their submillimetre offsets.
    pub clip_origin: Vec3,
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    /// Vertical field of view (radians).
    pub fov_y: f32,
    /// Viewport in physical pixels and egui points per pixel.
    pub width: f32,
    pub height: f32,
    pub ppp: f32,
}

impl Default for Cam {
    fn default() -> Self {
        Cam {
            hud: None,
            eye: Vec3::ZERO,
            at: Vec3::X,
            left: Vec3::Y,
            up: Vec3::Z,
            clip_origin: Vec3::ZERO,
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            fov_y: 1.0,
            width: 1.0,
            height: 1.0,
            ppp: 1.0,
        }
    }
}

impl Cam {
    pub fn new(eye: Vec3, target: Vec3, view_proj: Mat4, fov_y: f32, width: f32, height: f32, ppp: f32) -> Cam {
        let at = (target - eye).try_normalize().unwrap_or(Vec3::X);
        let left = Vec3::Z.cross(at).try_normalize().unwrap_or(Vec3::Y);
        let up = at.cross(left);
        Cam {
            hud: None,
            eye,
            at,
            left,
            up,
            clip_origin: Vec3::ZERO,
            view_proj,
            inv_view_proj: view_proj.inverse(),
            fov_y,
            width: width.max(1.0),
            height: height.max(1.0),
            ppp: ppp.max(0.1),
        }
    }

    pub fn for_world(eye: Vec3, target: Vec3, view: Mat4, proj: Mat4, fov_y: f32, viewport: [f32; 2], ppp: f32) -> Self {
        let vp = aurora_render::eye_view_proj(proj, view, eye, true);
        Self {
            clip_origin: eye,
            ..Self::new(eye, target, vp, fov_y, viewport[0], viewport[1], ppp)
        }
    }

    /// Project geometry expressed as offsets from `origin` without first
    /// adding the region coordinates back to each vertex.
    pub fn relative_to(&self, origin: glam::DVec3) -> Self {
        Self {
            eye: (self.eye.as_dvec3() - origin).as_vec3(),
            clip_origin: (self.clip_origin.as_dvec3() - origin).as_vec3(),
            ..*self
        }
    }

    /// LLManip's SELECT_TYPE_HUD projection: orthographic, with the same
    /// zoom and viewport as the HUD renderer and triangle picking.
    pub fn for_hud(view: aurora_render::HudView, ppp: f32) -> Self {
        let view_proj = view.matrix();
        Self {
            hud: Some(view),
            eye: Vec3::new(view.min_x - 1.0, 0.0, 0.0),
            view_proj,
            inv_view_proj: view_proj.inverse(),
            width: view.width,
            height: view.height,
            ppp: ppp.max(0.1),
            ..Self::default()
        }
    }

    pub fn direction_to(&self, p: Vec3) -> Vec3 {
        if self.hud.is_some() {
            self.at
        } else {
            (p - self.eye).normalize_or_zero()
        }
    }

    /// LLViewerCamera::getPixelMeterRatio: pixels per meter at 1 m.
    pub fn pixel_meter_ratio(&self) -> f32 {
        if let Some(view) = self.hud {
            return view.unit();
        }
        self.height / (2.0 * (self.fov_y * 0.5).tan())
    }

    /// World size of `px` screen pixels at `p` (LLManip: range * tan(px / view
    /// height * fov)).
    pub fn meters_for_pixels(&self, p: Vec3, px: f32) -> f32 {
        if self.hud.is_some() {
            return px / self.pixel_meter_ratio();
        }
        let range = (p - self.eye).length();
        if range < 0.001 {
            return 1.0;
        }
        range * (px / self.height * self.fov_y).tan()
    }

    /// World size of `points` interface points at `p`: the pixels of a
    /// handle at 100 % display scale, grown with it. LLManipTranslate,
    /// LLManipRotate, LLManipScale and QToolAlign multiply their pixel sizes
    /// by LLUI::getScaleFactor() for the same reason: at 200 % scaling, a
    /// 50 px arrow covers 100 window pixels.
    pub fn meters_for_points(&self, p: Vec3, points: f32) -> f32 {
        self.meters_for_pixels(p, points * self.ppp)
    }

    /// Distance along the view direction (z depth).
    pub fn depth(&self, p: Vec3) -> f32 {
        (p - self.eye).dot(self.at)
    }

    /// Mouse ray through a cursor position in physical pixels.
    pub fn ray(&self, x: f32, y: f32) -> (Vec3, Vec3) {
        if let Some(view) = self.hud {
            let (origin, dir) = view.ray(x, y);
            return (origin - Vec3::X + self.clip_origin, dir);
        }
        let ndc = |z: f32| Vec4::new(x / self.width * 2.0 - 1.0, 1.0 - y / self.height * 2.0, z, 1.0);
        let un = |v: Vec4| {
            let p = self.inv_view_proj * v;
            p.truncate() / p.w
        };
        // reverse-Z: 1 is the near plane
        let near = un(ndc(1.0));
        let far = un(ndc(0.001));
        let dir = (far - near).try_normalize().unwrap_or(self.at);
        (self.eye, dir)
    }

    /// Clip-space position.
    pub fn clip(&self, p: Vec3) -> Vec4 {
        self.view_proj * (p - self.clip_origin).extend(1.0)
    }

    /// Clip space -> egui points.
    pub fn clip_to_screen(&self, c: Vec4) -> Pos2 {
        let ndc = c.truncate() / c.w;
        Pos2::new(
            (ndc.x * 0.5 + 0.5) * self.width / self.ppp,
            (0.5 - ndc.y * 0.5) * self.height / self.ppp,
        )
    }

    /// World -> egui points (None behind the camera).
    pub fn project(&self, p: Vec3) -> Option<Pos2> {
        let c = self.clip(p);
        (c.w > 0.01).then(|| self.clip_to_screen(c))
    }

    /// World -> physical pixels (None behind the camera).
    pub fn project_px(&self, p: Vec3) -> Option<(f32, f32)> {
        self.project(p).map(|q| (q.x * self.ppp, q.y * self.ppp))
    }

    /// Whether `p` projects inside the pixel rectangle `r` (never behind the
    /// camera).
    pub fn in_rect(&self, p: Vec3, r: egui::Rect) -> bool {
        self.project_px(p).is_some_and(|(x, y)| r.contains(Pos2::new(x, y)))
    }

    /// Where the box `min..max` placed by `model` falls against the pixel
    /// rectangle `r`: the role of sphereInFrustum in
    /// LLToolSelectRect::handleRectangleSelection, with the tighter box.
    /// What it covers is convex, so all of its corners inside put every
    /// vertex inside; a box partly behind the camera counts as `Across`.
    pub fn box_in_rect(&self, model: Mat4, min: Vec3, max: Vec3, r: egui::Rect) -> RectCover {
        let (mut inside, mut behind) = (0, 0);
        let mut seen = egui::Rect::NOTHING;
        for i in 0..8 {
            let corner = Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            );
            match self.project_px(model.transform_point3(corner)) {
                Some((x, y)) => {
                    let p = Pos2::new(x, y);
                    inside += usize::from(r.contains(p));
                    seen.extend_with(p);
                }
                None => behind += 1,
            }
        }
        if inside == 8 {
            RectCover::Inside
        } else if behind == 8 || (behind == 0 && !seen.intersects(r)) {
            RectCover::Outside
        } else {
            RectCover::Across
        }
    }
}

/// A prim's box against the selection rectangle (`Cam::box_in_rect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RectCover {
    Inside,
    Outside,
    /// Across an edge: its vertices decide.
    Across,
}

/// LLViewerCamera::areVertsVisible over the selection rectangle: with
/// `all` (RectangleSelectInclusive, "Select by surrounding") every vertex
/// must be inside, otherwise one is enough. `inside` tells for each vertex.
pub fn verts_in_rect(inside: impl IntoIterator<Item = bool>, all: bool) -> bool {
    let mut inside = inside.into_iter();
    if all { inside.all(|v| v) } else { inside.any(|v| v) }
}

/// Intersection of a ray with a plane.
pub fn ray_plane(o: Vec3, d: Vec3, p0: Vec3, n: Vec3) -> Option<Vec3> {
    let den = d.dot(n);
    if den.abs() < 1e-6 {
        return None;
    }
    let t = (p0 - o).dot(n) / den;
    (t > 0.0).then(|| o + d * t)
}

/// LLManip::nearestPointOnLineFromMouse: parameter along the line `a + s (b -
/// a)` of its point nearest to the mouse ray (None when parallel).
pub fn nearest_on_line(o: Vec3, d: Vec3, a: Vec3, b: Vec3) -> Option<f32> {
    let u = b - a;
    let w = o - a;
    let (aa, bb, cc, dd, ee) = (d.dot(d), d.dot(u), u.dot(u), d.dot(w), u.dot(w));
    let den = aa * cc - bb * bb;
    if den.abs() < 1e-9 {
        return None;
    }
    Some((aa * ee - bb * dd) / den)
}

/// LLManip::getSubdivisionLevel: how finely to snap along `axis` at `p` so
/// that a step is at least `min_px` pixels on screen (powers of two, from
/// 1/32 up to `max_sub`).
pub fn subdivision_level(cam: &Cam, p: Vec3, axis: Vec3, grid_scale: f32, min_px: f32, max_sub: f32) -> f32 {
    if cam.hud.is_some() {
        let sub = axis.cross(cam.at).length() * grid_scale * cam.pixel_meter_ratio() / min_px.max(1.0);
        return 2f32.powf(sub.max(f32::MIN_POSITIVE).log2().floor()).clamp(1.0 / 32.0, max_sub);
    }
    let d = p - cam.eye;
    let range = d.length();
    if range < 1e-4 {
        return max_sub;
    }
    let dn = d / range;
    let sub = axis.cross(dn).length() * grid_scale / (range / cam.pixel_meter_ratio() * min_px.max(1.0));
    if sub.is_nan() || sub <= 0.0 {
        return 1.0 / 32.0;
    }
    2f32.powf(sub.log2().floor()).clamp(1.0 / 32.0, max_sub)
}

/// Round `v` to the nearest multiple of `unit`.
pub fn round_to(v: f32, unit: f32) -> f32 {
    if unit <= 0.0 { v } else { (v / unit).round() * unit }
}

/// Sine of the pitch past which the Euler angles are in gimbal lock, 0.025°
/// away from ±90° (`GIMBAL_THRESHOLD`, indra/llmath/llmath.h).
const GIMBAL_THRESHOLD: f32 = 0.000436;

/// The Euler angles (radians: roll about X, pitch about Y, yaw about Z) the
/// build floater shows for a rotation. Port of LLQuaternion::getEulerAngles
/// (indra/llmath/llquaternion.cpp, originally LGPL 2.1), the conversion of
/// LLPanelObject::getState and LLManipRotate::render: the rotation is
/// X·Y·Z, glam's intrinsic `EulerRot::XYZ`, with the same gimbal-lock
/// answer (roll 0) so that both viewers show the same numbers (#4890).
/// The quaternion does not need to be normalised.
pub fn euler_from_rotation(q: Quat) -> Vec3 {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let sx = 2.0 * (x * w - y * z);
    let sy = 2.0 * (y * w + x * z);
    let ys = w * w - y * y;
    let xz = x * x - z * z;
    let cx = ys - xz;
    let cy = (sx * sx + cx * cx).sqrt();
    if cy > GIMBAL_THRESHOLD {
        Vec3::new(sx.atan2(cx), sy.atan2(cy), (2.0 * (z * w - x * y)).atan2(ys + xz))
    } else if sy > 0.0 {
        Vec3::new(0.0, std::f32::consts::FRAC_PI_2, 2.0 * (z + x).atan2(w + y))
    } else {
        Vec3::new(0.0, -std::f32::consts::FRAC_PI_2, 2.0 * (z - x).atan2(w - y))
    }
}

/// `ll_round(val, nearest)` (indra/llmath/llmath.h): halves go up, -0.5
/// to 0, where `round_to` takes them away from zero.
fn ll_round(v: f32, nearest: f32) -> f32 {
    (v * (1.0 / nearest) + 0.5).floor() * nearest
}

/// The build floater's rotation fields, in degrees: each angle rounded to
/// 0.05° then put on [0, 360), as LLPanelObject::getState does
/// (`fmod(ll_round(deg, OBJECT_ROTATION_PRECISION) + 360, 360)`).
pub fn euler_degrees_shown(q: Quat) -> [f32; 3] {
    euler_from_rotation(q)
        .to_array()
        .map(|a| (ll_round(a.to_degrees(), 0.05) + 360.0).rem_euclid(360.0))
}

/// The angles the rotation fields show, keeping the ones last typed while
/// the object still has the rotation they make.
///
/// LLPanelObject::sendRotation (Second Life viewer, Firestorm and Alchemy,
/// indra/newview/llpanelobject.cpp) keeps the typed angles in
/// `mCurEulerDegrees`, but getState overwrites them from
/// LLQuaternion::getEulerAngles at the next refresh. One rotation has several
/// Euler triples, and that read picks one: at Y = 90° (gimbal lock) it always
/// reads X = 0 and folds the typed X into Z, and Y = 180° reads back as
/// <X + 180, 0, Z + 180>. A typed X then seems to be refused, and every later
/// edit starts from angles the user never typed (#6659). A deliberate Aurora
/// difference: the typed triple stays while it still makes the object's
/// rotation, to within the quantisation of a terse update. Any other change
/// of the rotation (the Rotate tool, a script, another resident) shows the
/// reference viewers' angles again. The rotation sent is the same as theirs.
///
/// `parent` is the rotation the object is stored relative to: the linkset
/// root's for a linked part, else the identity. A part's rotation is sent and
/// stored relative to the root (`rotation * ~mRootObject->getRotationRegion()`
/// in sendRotation), so that is where w is rebuilt ([`same_rotation`]): turned
/// by the root, its error would spread over x, y and z.
pub fn euler_degrees_kept(q: Quat, parent: Quat, kept: Option<[f32; 3]>) -> [f32; 3] {
    let sent = |q: Quat| parent.inverse() * q;
    match kept {
        Some(degrees) if same_rotation(sent(q), sent(rotation_from_typed_degrees(Vec3::from_array(degrees)))) => degrees,
        _ => euler_degrees_shown(q),
    }
}

/// The angles to keep after typing `degrees`: rounded to 0.05° as
/// LLPanelObject::sendRotation rounds them, then on [0, 360) as
/// LLPanelObject::getState shows them.
pub fn euler_degrees_typed(degrees: Vec3) -> [f32; 3] {
    degrees
        .to_array()
        .map(|a| (ll_round(a.clamp(-9999.0, 9999.0), 0.05) + 360.0).rem_euclid(360.0))
}

/// Whether two unit quaternions are the same rotation (`q` and `-q` are),
/// within about 0.025°, half the fields' 0.05° step. A terse object update
/// quantises each component to 16 bits (about 3e-5).
///
/// The edits sent and the full updates carry x, y and z alone, and the
/// receiver rebuilds w from them (LLQuaternion::unpackFromVector3,
/// indra/llmath/llquaternion.cpp). In a half turn w is near 0 and the rounding
/// of `1 - x² - y² - z²` alone moves it by up to 4e-4, so w² is what is
/// compared there, to that rounding. The sign of w still counts: 90° and
/// 270° about one axis differ by it alone. Only a w that this rounding can
/// carry across 0 may differ in sign.
fn same_rotation(a: Quat, b: Quat) -> bool {
    const TOLERANCE: f32 = 2.2e-4; // |a - b| is about half the angle between them
    const W_SQUARED: f32 = 2.4e-7; // four steps of an f32 just below 1
    let same_w = |a: f32, b: f32| (a * a - b * b).abs() < W_SQUARED && (a * b >= 0.0 || (a - b).powi(2) < W_SQUARED);
    [b, -b]
        .into_iter()
        .any(|b| (a - b).length() < TOLERANCE || a.xyz().distance(b.xyz()) < TOLERANCE && same_w(a.w, b.w))
}

/// The Rotate manipulator's readout, in degrees: LLManipRotate::render puts
/// each angle on [0, 360) first and rounds it after
/// (`ll_round(fmodf(deg + 360, 360), 0.05)`), so it may read 360.
pub fn euler_degrees_readout(q: Quat) -> [f32; 3] {
    euler_from_rotation(q)
        .to_array()
        .map(|a| ll_round((a.to_degrees() + 360.0).rem_euclid(360.0), 0.05))
}

/// Whether two Euler angles (radians) differ, a whole turn apart counting as
/// the same angle: the gimbal-lock answer of [`euler_from_rotation`] spans
/// two turns, so a rotation and its negated quaternion can read 70° and -290°.
pub fn angles_differ(a: f32, b: f32) -> bool {
    let d = (a - b).rem_euclid(std::f32::consts::TAU);
    d.min(std::f32::consts::TAU - d) > 0.0001
}

/// The rotation of Euler angles typed in the build floater (radians, X Y Z).
/// Port of LLQuaternion::setQuat(roll, pitch, yaw)
/// (indra/llmath/llquaternion.cpp, originally LGPL 2.1), called by
/// LLPanelObject::sendRotation; it equals glam's intrinsic `EulerRot::XYZ`.
pub fn rotation_from_euler(e: Vec3) -> Quat {
    let (sx, cx) = (e.x * 0.5).sin_cos();
    let (sy, cy) = (e.y * 0.5).sin_cos();
    let (sz, cz) = (e.z * 0.5).sin_cos();
    Quat::from_xyzw(
        sx * cy * cz + cx * sy * sz,
        cx * sy * cz - sx * cy * sz,
        cx * cy * sz + sx * sy * cz,
        cx * cy * cz - sx * sy * sz,
    )
}

/// The rotation of angles typed or pasted in the build floater (degrees,
/// X Y Z): LLPanelObject::sendRotation rounds each to 0.05°
/// (`ll_round(…, OBJECT_ROTATION_PRECISION)`) before `setQuat`. Each angle is
/// first held to the fields' -9999..9999 (floater_tools.xml "Rot X/Y/Z"), as
/// LLSpinCtrl::onEditorCommit holds typed text: a pasted <1e38, 0, 0> would
/// otherwise round (×20) to infinity and make a NaN rotation, which
/// Firestorm's onPasteRotClip lets through (LLSpinCtrl::setValue does not
/// clamp). Stricter than Firestorm, on purpose.
pub fn rotation_from_typed_degrees(d: Vec3) -> Quat {
    rotation_from_euler(d.map(|a| ll_round(a.clamp(-9999.0, 9999.0), 0.05).to_radians()))
}

/// Distance in pixels from point `m` to segment `a`-`b`, and the parameter.
pub fn seg_distance(m: Pos2, a: Pos2, b: Pos2) -> (f32, f32) {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 1e-6 {
        ((m - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((a + ab * t).distance(m), t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_handles_keep_pixel_size_and_parallel_rays_after_zoom_and_resize() {
        for size in [[1280, 720], [720, 1280]] {
            for zoom in [1.0, 0.5, 0.1] {
                let full = aurora_render::HudView::new(size, zoom, -3.0, 7.0);
                for view in [full, full.in_area([0.0, 29.0, size[0] as f32, size[1] as f32])] {
                    let cam = Cam::for_hud(view, 2.0);
                    for p in [Vec3::ZERO, Vec3::new(5.0, 0.3, -0.4)] {
                        let a = cam.project_px(p).unwrap();
                        let b = cam.project_px(p + Vec3::Y * cam.meters_for_pixels(p, 50.0)).unwrap();
                        assert!((a.0 - b.0 - 50.0).abs() < 1e-3);
                        let (o, d) = cam.ray(a.0, a.1);
                        assert_eq!(d, Vec3::X);
                        assert!((o.y - p.y).abs() < 1e-5 && (o.z - p.z).abs() < 1e-5);
                    }
                }
            }
        }
    }

    /// Degrees on 0..360, as the build floater shows them.
    fn shown(e: Vec3) -> [f32; 3] {
        e.to_array().map(|a| a.to_degrees().rem_euclid(360.0))
    }

    #[test]
    fn rotation_fields_show_firestorms_euler_angles() {
        // #4890: the object Aurora showed as <278.95, 10, 252.55> with its old
        // Z·Y·X conversion; Firestorm showed <64.6, 69.1, 214.05>.
        let old = Quat::from_euler(
            glam::EulerRot::ZYX,
            252.55f32.to_radians(),
            10f32.to_radians(),
            278.95f32.to_radians(),
        );
        let got = shown(euler_from_rotation(old));
        for (got, want) in got.iter().zip([64.6, 69.1, 214.05]) {
            assert!((got - want).abs() < 0.1, "{got} vs {want}");
        }
    }

    /// The same rotation by components, either sign: a dot product near 1
    /// cannot tell 0.01° apart in f32 (1 - cos(θ/2) is below its epsilon).
    fn same_rotation(a: Quat, b: Quat) -> bool {
        let b = if a.dot(b) < 0.0 { -b } else { b };
        a.abs_diff_eq(b, 1e-6)
    }

    /// LLPanelObject::sendRotation rounds each typed angle to 0.05° before
    /// setQuat, halves upward (`ll_round`).
    #[test]
    fn typed_angles_are_rounded_to_a_twentieth_of_a_degree_first() {
        let cases = [
            ([12.34, 0.0, 0.0], [12.35, 0.0, 0.0]),
            ([12.32, -0.01, 359.99], [12.3, 0.0, 360.0]),
            ([45.0, 90.0, 180.0], [45.0, 90.0, 180.0]),
            ([-30.024, 0.026, 7.474], [-30.0, 0.05, 7.45]),
        ];
        for (typed, rounded) in cases {
            let got = rotation_from_typed_degrees(Vec3::from_array(typed));
            let want = rotation_from_euler(Vec3::from_array(rounded).map(f32::to_radians));
            assert!(same_rotation(got, want), "{typed:?}: {got} vs {want}");
        }
    }

    /// A huge angle pasted from the clipboard parses finite, but its 0.05°
    /// rounding (×20) would overflow to infinity and the rotation to NaN: it
    /// is held to the fields' ±9999 first, as a typed one.
    #[test]
    fn a_huge_typed_angle_still_makes_a_finite_rotation() {
        for (d, held) in [(1e38, 9999.0), (-1e38, -9999.0), (f32::MAX, 9999.0), (f32::INFINITY, 9999.0)] {
            let q = rotation_from_typed_degrees(Vec3::new(d, 0.0, d));
            assert!(q.is_finite() && q.is_normalized(), "{d}: {q}");
            let want = rotation_from_typed_degrees(Vec3::new(held, 0.0, held));
            assert!(same_rotation(q, want), "{d}: {q} vs {want}");
        }
    }

    #[test]
    fn typed_euler_angles_make_the_same_rotation_as_firestorm_and_come_back() {
        for deg in [
            [0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0],
            [0.0, 45.0, 0.0],
            [0.0, 0.0, 60.0],
            [64.6, 69.1, 214.05],
            [-120.0, 33.0, 170.0],
            [10.0, -80.0, 300.0],
        ] {
            let e = Vec3::from_array(deg).map(f32::to_radians);
            let q = rotation_from_euler(e);
            let glam = Quat::from_euler(glam::EulerRot::XYZ, e.x, e.y, e.z);
            assert!(q.abs_diff_eq(glam, 1e-6), "{deg:?}");
            assert!((q.length() - 1.0).abs() < 1e-5);
            // the angles shown give back the same rotation
            let back = rotation_from_euler(euler_from_rotation(q));
            assert!(back.dot(q).abs() > 1.0 - 1e-6, "{deg:?}");
            let want = deg.map(|a: f32| a.rem_euclid(360.0));
            for (got, want) in shown(euler_from_rotation(q)).iter().zip(want) {
                let d = (got - want).rem_euclid(360.0);
                assert!(d.min(360.0 - d) < 0.01, "{deg:?}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn the_fields_and_the_readout_wrap_like_firestorm() {
        let old = Quat::from_euler(
            glam::EulerRot::ZYX,
            252.55f32.to_radians(),
            10f32.to_radians(),
            278.95f32.to_radians(),
        );
        for got in [euler_degrees_shown(old), euler_degrees_readout(old)] {
            for (got, want) in got.iter().zip([64.6, 69.1, 214.05]) {
                assert!((got - want).abs() < 0.1, "{got} vs {want}");
            }
        }
        // gimbal lock: the yaw comes back a whole turn away, as 0 in the
        // fields (round, then wrap) whatever the quaternion's sign
        let q = rotation_from_euler(Vec3::new(0.0, 90f32.to_radians(), -360f32.to_radians()));
        for q in [q, -q] {
            let [x, y, z] = euler_degrees_shown(q);
            assert!(x == 0.0 && (y - 90.0).abs() < 0.01 && !(0.03..359.97).contains(&z), "{x} {y} {z}");
            assert!(euler_degrees_shown(q).iter().all(|a| (0.0..360.0).contains(a)));
        }
    }

    #[test]
    fn halves_round_up_like_ll_round() {
        for (v, want) in [(-0.5, 0.0), (-1.5, -1.0), (0.5, 1.0), (1.5, 2.0), (-0.4, 0.0), (-0.6, -1.0)] {
            assert_eq!(ll_round(v, 1.0), want, "{v}");
        }
        // a hair under zero on X reads 0 in the fields
        let q = rotation_from_euler(Vec3::new((-0.02f32).to_radians(), 0.0, 0.0));
        assert_eq!(euler_degrees_shown(q), [0.0, 0.0, 0.0]);
        let q = rotation_from_euler(Vec3::new((-0.075f32).to_radians(), 0.0, 0.0));
        assert!((euler_degrees_shown(q)[0] - 359.95).abs() < 1e-3);
    }

    #[test]
    fn a_negated_quaternion_in_gimbal_lock_is_not_a_different_angle() {
        let q = rotation_from_euler(Vec3::new(20f32.to_radians(), 90f32.to_radians(), 50f32.to_radians()));
        let (a, b) = (euler_from_rotation(q), euler_from_rotation(-q));
        assert!(
            !angles_differ(a.z, b.z) && !angles_differ(a.x, b.x) && !angles_differ(a.y, b.y),
            "{a} {b}"
        );
        assert!(angles_differ(0.0, 0.01));
        assert!(!angles_differ(0.0, std::f32::consts::TAU));
    }

    #[test]
    fn gimbal_lock_puts_the_turn_on_z_like_firestorm() {
        for pitch in [90.0f32, -90.0] {
            let q = rotation_from_euler(Vec3::new(20f32.to_radians(), pitch.to_radians(), 50f32.to_radians()));
            let e = euler_from_rotation(q);
            assert_eq!(e.x, 0.0);
            assert!((e.y.to_degrees() - pitch).abs() < 1e-4);
            assert!(rotation_from_euler(e).dot(q).abs() > 1.0 - 1e-5, "{pitch}");
        }
    }

    /// For an object that is not a linked part.
    fn euler_degrees_kept(q: Quat, kept: Option<[f32; 3]>) -> [f32; 3] {
        super::euler_degrees_kept(q, Quat::IDENTITY, kept)
    }

    /// #6659: at Y = 90°, 180° or 270° the typed X and Z stay in their
    /// fields while the object keeps the rotation they make, also through a
    /// negated quaternion and the 16-bit quantisation of a terse update.
    #[test]
    fn typed_angles_stay_while_the_rotation_is_theirs() {
        for typed in [[30.0f32, 90.0, 10.0], [45.0, 180.0, 20.0], [15.0, 270.0, 300.0], [0.0, 90.0, 0.0]] {
            let kept = euler_degrees_typed(Vec3::from_array(typed));
            assert_eq!(kept, typed);
            let q = rotation_from_typed_degrees(Vec3::from_array(typed));
            assert_eq!(euler_degrees_kept(q, Some(kept)), typed, "{typed:?}");
            assert_eq!(euler_degrees_kept(-q, Some(kept)), typed, "{typed:?} negated");
            let quantised = Quat::from_array(q.to_array().map(|c| ((c + 1.0) * 32767.5).round() / 32767.5 - 1.0)).normalize();
            assert_eq!(euler_degrees_kept(quantised, Some(kept)), typed, "{typed:?} terse");
            // the reference viewers' read gives other angles for the same
            // rotation, except where the typed X is already 0
            assert_eq!(euler_degrees_shown(q) == typed, typed[0] == 0.0, "{typed:?}");
        }
        // typed angles are kept as the fields show them: rounded, on [0, 360)
        assert_eq!(euler_degrees_typed(Vec3::new(-30.0, 90.02, 370.0)), [330.0, 90.0, 10.0]);
    }

    /// #6659: the typed angles also survive the simulator's copy of the
    /// edit, whose w is rebuilt from x, y and z, then sent back in a full
    /// update or a terse one. Half turns (w near 0) are where it moves most.
    #[test]
    fn typed_angles_survive_a_rebuilt_w() {
        let typed = (0..72)
            .flat_map(|n| {
                let a = n as f32 * 5.0;
                [
                    [0.0, 180.0, a],
                    [a, 180.0, 0.05],
                    [180.0, a, 0.0],
                    [a, 90.0, 30.0],
                    [30.0, a, 180.0],
                ]
            })
            .chain([[0.0, 180.0, 30.0]]);
        for typed in typed {
            let q = rotation_from_typed_degrees(Vec3::from_array(typed));
            let sent = if q.w < 0.0 { -q } else { q };
            let rebuilt = Quat::from_vec4(sent.xyz().extend((1.0 - sent.xyz().length_squared()).max(0.0).sqrt()));
            assert_eq!(euler_degrees_kept(rebuilt, Some(typed)), typed, "{typed:?}: {q} vs {rebuilt}");
            let terse = Quat::from_array(rebuilt.to_array().map(|c| ((c + 1.0) * 32767.5).round() / 32767.5 - 1.0)).normalize();
            assert_eq!(euler_degrees_kept(terse, Some(typed)), typed, "{typed:?} terse");
        }
        // a real turn of a tenth of a degree is still another rotation there
        let turned = rotation_from_typed_degrees(Vec3::new(0.0, 180.1, 30.0));
        assert_eq!(euler_degrees_kept(turned, Some([0.0, 180.0, 30.0])), euler_degrees_shown(turned));
    }

    /// #6659: so do those of a linked part whose root is turned: its w is
    /// rebuilt relative to the root, near 0 when it is a half turn from it.
    #[test]
    fn typed_angles_of_a_linked_part_survive_a_rebuilt_w_under_a_turned_root() {
        for root in [[0.0, 0.0, 0.0], [0.0, 270.0, 0.0], [90.0, 45.0, 0.0], [10.0, 200.0, 30.0]] {
            let root = rotation_from_typed_degrees(Vec3::from_array(root));
            for typed in (0..72 * 72).map(|n| [(n / 72) as f32 * 5.0, 90.0, (n % 72) as f32 * 5.0]) {
                let q = (root.inverse() * rotation_from_typed_degrees(Vec3::from_array(typed))).normalize();
                let sent = if q.w < 0.0 { -q } else { q };
                let rebuilt = Quat::from_vec4(sent.xyz().extend((1.0 - sent.xyz().length_squared()).max(0.0).sqrt()));
                let shown = super::euler_degrees_kept(root * rebuilt, root, Some(typed));
                assert_eq!(shown, typed, "root {root}");
            }
            // a tenth of a degree is still another rotation
            let turned = rotation_from_typed_degrees(Vec3::new(20.0, 89.9, 30.0));
            assert_eq!(
                super::euler_degrees_kept(turned, root, Some([20.0, 90.0, 30.0])),
                euler_degrees_shown(turned),
                "root {root}"
            );
        }
    }

    /// #6659: a rotation changed another way (the Rotate tool, a script)
    /// reads the reference viewers' angles again, even by a tenth of a degree.
    #[test]
    fn another_rotation_drops_the_typed_angles() {
        let kept = Some([30.0, 90.0, 10.0]);
        let turned = rotation_from_typed_degrees(Vec3::new(30.0, 89.9, 10.0));
        assert_eq!(euler_degrees_kept(turned, kept), euler_degrees_shown(turned));
        let q = rotation_from_typed_degrees(Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(euler_degrees_kept(q, kept), [10.0, 20.0, 30.0]);
        assert_eq!(euler_degrees_kept(q, None), [10.0, 20.0, 30.0]);
        // the opposite turn has the same x, y, z and w², and another sign of w
        for (typed, other) in [
            ([0.0, 0.0, 90.0], [0.0, 0.0, 270.0]),
            ([270.0, 0.0, 0.0], [90.0, 0.0, 0.0]),
            ([0.0, 0.0, 179.0], [0.0, 0.0, 181.0]),
        ] {
            let q = rotation_from_typed_degrees(Vec3::from_array(other));
            for q in [q, -q] {
                assert_eq!(euler_degrees_kept(q, Some(typed)), euler_degrees_shown(q), "{typed:?} -> {other:?}");
            }
        }
    }

    #[test]
    fn nearest_point_on_axis() {
        // ray straight down at x = 3 onto the x axis
        let t = nearest_on_line(Vec3::new(3.0, 0.0, 10.0), -Vec3::Z, Vec3::ZERO, Vec3::X).unwrap();
        assert!((t - 3.0).abs() < 1e-5);
    }

    #[test]
    fn subdivision_is_power_of_two() {
        let cam = Cam::new(Vec3::ZERO, Vec3::X, Mat4::IDENTITY, 1.0, 1000.0, 1000.0, 1.0);
        let s = subdivision_level(&cam, Vec3::new(10.0, 0.0, 0.0), Vec3::Y, 0.5, 3.0, 32.0);
        assert_eq!(s.log2().fract(), 0.0);
        assert!(s <= 32.0);
    }
}
