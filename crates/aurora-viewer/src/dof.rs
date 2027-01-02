// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm, Alchemy and Black Dragon sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cofF.glsl,
//   newview/llviewercamera.cpp, newview/llviewercamera.h, newview/pipeline.cpp
//     Copyright (C) 2007-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, focus lock and focus point), NiranV
//     Dean (the focus lock feature Beq's follows) and Hecklezz (crosshair
//     hidden without depth of field)
//   [Alchemy] newview/app_settings/settings_alchemy.xml, the bokeh's options
//     no copyright line in its header
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Zanibar (the bokeh's settings and their defaults)
//   [Black Dragon] newview/skins/default/xui/en/panel_machinima.xml (its
//   release 5.6.4), the range of the photo's aperture
//     no copyright line in its header: by NiranV Dean, after its history
//     no licence in its header: originally Black Dragon's LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Depth of field in the viewer (LLPipeline::renderDoF, newview/pipeline.cpp,
//! with Firestorm's focus lock and free focus, FIRE-16728, originally LGPL
//! 2.1): the settings of Preferences › Graphics, the point the lens focuses
//! on and its smooth transition, and the lens the renderer gets for a frame
//! (`aurora_render::DepthOfField`).

use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Firestorm's focus distance when nothing is focused (renderDoF).
const DEFAULT_DISTANCE: f32 = 16.0;

/// The photo's apertures: the F-Number slider of Black Dragon's machinima
/// sidebar (panel_machinima.xml, CameraFNumber, 0.5 to 128). Firestorm's
/// Phototools stop at f/22 and Alchemy's lightbox at f/32, where a long
/// lens still blurs a far background; under f/0.5 (Firestorm goes to 0.01)
/// the largest blur is reached everywhere but at the focus.
pub const PHOTO_F_NUMBER: RangeInclusive<f32> = 0.5..=128.0;
/// The largest blur (CameraMaxCoF), in pixels at the window's height.
pub const MAX_COC: RangeInclusive<f32> = 1.0..=64.0;
/// The blur's quality (CameraDoFResScale).
pub const QUALITY: RangeInclusive<f32> = 0.25..=1.0;

/// Where the lens focuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FocusMode {
    /// The camera's focus point (Firestorm's default: the alt-zoom focus).
    Camera,
    /// The point under the pointer (FSFocusPointFollowsPointer); the
    /// crosshair in mouselook.
    Pointer,
    /// The point last clicked in the world.
    Click,
    /// The point focused when it was locked (FSFocusPointLocked).
    Locked,
}

/// Preferences › Graphics › Depth of field (RenderDepthOfField and the
/// Camera* settings, Firestorm's defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// RenderDepthOfField (off).
    pub enabled: bool,
    /// RenderDepthOfFieldInEditMode (off).
    pub in_edit: bool,
    /// FSFocusPointRender (off): a small crosshair on the focus point,
    /// yellow when free and red when locked.
    pub show_focus_point: bool,
    pub focus: FocusMode,
    /// CameraFNumber (9, 1..64).
    pub f_number: f32,
    /// CameraFocalLength (50 mm, 1..1000) at CameraFieldOfView.
    pub focal_length: f32,
    /// CameraFieldOfView (60°, 10..200): the field of view the focal length
    /// is given for; a wider view is a shorter lens.
    pub reference_fov: f32,
    /// CameraMaxCoF (10 pixels at the window's height).
    pub max_coc: f32,
    /// CameraFocusTransitionTime (0.5 s, 0.1..10).
    pub transition: f32,
    /// CameraDoFResScale (0.7, 0.25..1): here the number of samples of the
    /// blur, which is always drawn at half resolution.
    pub quality: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            in_edit: false,
            show_focus_point: false,
            focus: FocusMode::Camera,
            f_number: 9.0,
            focal_length: 50.0,
            reference_fov: 60.0,
            max_coc: 10.0,
            transition: 0.5,
            quality: 0.7,
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let d = Settings::default();
        self.f_number = fix(self.f_number, 1.0, 64.0, d.f_number);
        self.focal_length = fix(self.focal_length, 1.0, 1000.0, d.focal_length);
        self.reference_fov = fix(self.reference_fov, 10.0, 200.0, d.reference_fov);
        self.max_coc = fix(self.max_coc, *MAX_COC.start(), *MAX_COC.end(), d.max_coc);
        self.transition = fix(self.transition, 0.1, 10.0, d.transition);
        self.quality = fix(self.quality, *QUALITY.start(), *QUALITY.end(), d.quality);
    }

    /// Samples of the blur's gather for the quality.
    pub fn samples(&self) -> u32 {
        (16.0 + 64.0 * self.quality.clamp(0.25, 1.0)).round() as u32
    }
}

/// Where the photo window's lens focuses (the mockup's Click / Pointer /
/// Manual).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhotoFocus {
    /// The point last clicked in the world.
    Click,
    /// The point under the pointer.
    Pointer,
    /// A distance set by hand.
    Manual,
}

/// What the photo's lens makes of the small lights out of focus: Alchemy's
/// options (RenderBokehHighlightGain, RenderBokehApertureBlades,
/// RenderBokehSphericalAberration), as there neutral by default, which is the
/// lens of the Second Life viewer and Firestorm. Its other ones (the cat's eye,
/// the anamorphic squeeze, the colour fringes...) are not here. In whole steps,
/// what the sliders show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bokeh {
    /// How strongly small bright points become discs of light (%).
    pub highlights: u32,
    /// The sides of the lens's opening ([`Bokeh::SIDES`]); 0, round.
    pub sides: u32,
    /// The discs' rim (%): under 0 a soft edge, over it a bright ring.
    pub rim: i32,
}

impl Bokeh {
    pub const HIGHLIGHTS: RangeInclusive<u32> = 0..=100;
    pub const SIDES: RangeInclusive<u32> = 5..=9;
    pub const RIM: RangeInclusive<i32> = -100..=100;

    pub fn sanitize(&mut self) {
        self.highlights = self.highlights.min(*Self::HIGHLIGHTS.end());
        if !Self::SIDES.contains(&self.sides) {
            self.sides = 0;
        }
        self.rim = self.rim.clamp(*Self::RIM.start(), *Self::RIM.end());
    }

    /// `lens` with this opening and these discs.
    pub fn on(&self, lens: aurora_render::DepthOfField) -> aurora_render::DepthOfField {
        aurora_render::DepthOfField {
            highlights: self.highlights as f32 / 100.0,
            blades: self.sides,
            rim: self.rim as f32 / 100.0,
            ..lens
        }
    }
}

/// The photo window's depth of field: its own aperture and focus, applied
/// to the view only while the window is open, so the preview, the photos
/// and the view agree. Its switch off ("All sharp") is sharp: the
/// Preferences' blur does not come back under it (#1162). The Preferences'
/// setting is never changed: the window closed, the view follows it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotoDof {
    pub enabled: bool,
    /// f-number (f/2.8, a photographer's portrait aperture).
    pub f_number: f32,
    pub focus: PhotoFocus,
    /// Manual focus distance (m).
    pub distance: f32,
    /// The largest blur (`Settings::max_coc`) of the photo; None: the
    /// Preferences' own, until one is chosen here.
    pub max_coc: Option<f32>,
    /// The blur's quality (`Settings::quality`) of the photo; None: the
    /// Preferences' own.
    pub quality: Option<f32>,
    pub bokeh: Bokeh,
    /// A true lens (`snapshot::true_lens`): the photo is seen from all over it, not
    /// blurred afterwards.
    pub true_lens: bool,
}

impl Default for PhotoDof {
    fn default() -> Self {
        PhotoDof {
            // on: the blur that follows the focus is what makes the photo
            // mode a camera (the Preferences' own stays off)
            enabled: true,
            f_number: 2.8,
            focus: PhotoFocus::Click,
            distance: 5.0,
            max_coc: None,
            quality: None,
            bokeh: Bokeh::default(),
            true_lens: false,
        }
    }
}

impl PhotoDof {
    pub fn sanitize(&mut self) {
        let d = PhotoDof::default();
        self.f_number = if self.f_number.is_finite() {
            self.f_number.clamp(*PHOTO_F_NUMBER.start(), *PHOTO_F_NUMBER.end())
        } else {
            d.f_number
        };
        self.distance = if self.distance.is_finite() {
            self.distance
                .clamp(crate::snapshot::viewfinder::MIN_FOCUS, crate::snapshot::viewfinder::MANUAL_FAR)
        } else {
            d.distance
        };
        let own = |v: Option<f32>, range: RangeInclusive<f32>| v.filter(|v| v.is_finite()).map(|v| v.clamp(*range.start(), *range.end()));
        self.max_coc = own(self.max_coc, MAX_COC);
        self.quality = own(self.quality, QUALITY);
        self.bokeh.sanitize();
    }

    /// The Preferences' lens with the photo's aperture and focus, and its
    /// largest blur and quality once chosen: on or off as the window's
    /// switch says, also while editing (the window says so), and a manual
    /// distance when asked.
    pub fn applied(&self, global: &Settings) -> (Settings, Option<f32>) {
        let s = Settings {
            enabled: self.enabled,
            in_edit: true,
            f_number: self.f_number,
            focus: match self.focus {
                PhotoFocus::Click => FocusMode::Click,
                PhotoFocus::Pointer => FocusMode::Pointer,
                PhotoFocus::Manual => FocusMode::Locked,
            },
            max_coc: self.max_coc.unwrap_or(global.max_coc),
            quality: self.quality.unwrap_or(global.quality),
            ..global.clone()
        };
        (s, (self.focus == PhotoFocus::Manual).then_some(self.distance))
    }
}

/// Half the length of the focus point's axes (m): FSFocusPointRender's
/// `size` (LLPipeline::renderFocusPoint).
pub const FOCUS_MARK_HALF: f32 = 0.02;

/// What decides whether the focus point's mark shows and where.
pub struct FocusMarkInput {
    /// The setting (FSFocusPointRender).
    pub show: bool,
    /// The effect is on, outside the conditions that turn it off (edit
    /// mode, the poser, not in the world).
    pub lens_on: bool,
    /// The lens is the Director's, the picture a 360° one, or the viewfinder
    /// focuses by itself: no point of this lens to mark.
    pub blocked: bool,
    /// Manual focus: a distance, no point.
    pub manual: bool,
    pub focus: FocusMode,
    /// The point the lens last focused (`Focus::point`).
    pub point: Option<glam::Vec3>,
    /// The camera's focus point, where a lens in Click or Locked mode that
    /// has none focuses.
    pub target: glam::Vec3,
}

/// The point to mark and its colour (RGBA bytes), None when nothing shows:
/// yellow (1, 1, 0, 0.5) while the focus is free, red (1, 0, 0, 0.5) when it
/// is locked (FSFocusPointLocked), as renderFocusPoint draws them. In Click
/// mode before a click the lens focuses the camera's point, so that is the
/// one marked.
pub fn focus_mark(m: &FocusMarkInput) -> Option<(glam::Vec3, [u8; 4])> {
    if !m.show || !m.lens_on || m.blocked || m.manual {
        return None;
    }
    let point = match m.focus {
        FocusMode::Click | FocusMode::Locked => m.point.unwrap_or(m.target),
        FocusMode::Camera | FocusMode::Pointer => m.point?,
    };
    let color = if m.focus == FocusMode::Locked {
        [255, 0, 0, 128]
    } else {
        [255, 255, 0, 128]
    };
    Some((point, color))
}

/// The lens's focal length (mm) at the vertical field of view `fov_y`
/// (radians): renderDoF keeps the image's height of the reference lens
/// (dv = 2 f tan(fov0 / 2)), so a wider view is a shorter lens.
pub fn focal_length_at(s: &Settings, fov_y: f32) -> f32 {
    let reference = (s.reference_fov.to_radians() * 0.5).tan();
    s.focal_length * reference / (fov_y * 0.5).tan().max(1e-4)
}

/// The circle of confusion, in pixels of an image `height` pixels high,
/// for (s - z) / z (cofF.glsl's calc_cof with renderDoF's uniforms: the blur
/// disk f / N |s - z| / z at the focus distance, over a pixel's size there,
/// times the shader's 1.414).
pub fn coc_scale(focal_mm: f32, f_number: f32, focus: f32, fov_y: f32, height: u32) -> f32 {
    let pixel_angle = (fov_y / height.max(1) as f32).tan();
    (focal_mm / 1000.0) / f_number.max(0.1) / (focus.max(0.01) * pixel_angle.max(1e-7)) * 1.414
}

/// The circle at distance `z` (pixels, positive in front of the focus),
/// as the shader works it out.
#[cfg(test)]
pub fn coc(scale: f32, focus: f32, z: f32, max_coc: f32) -> f32 {
    (scale * (focus - z) / z.max(1e-3)).clamp(-max_coc, max_coc)
}

/// The circle at `z` with a zone kept sharp from `focus` to `far` (the
/// group focus), as dof.wgsl's `coc` works it out.
#[cfg(test)]
pub fn coc_in_zone(scale: f32, focus: f32, far: f32, z: f32, max_coc: f32) -> f32 {
    let z = z.max(1e-3);
    let s = z.clamp(focus, far.max(focus));
    (scale * focus * (s - z) / (z * s)).clamp(-max_coc, max_coc)
}

/// The focus distance moving to its target (renderDoF: a change of more
/// than 1 % starts a cosine transition of CameraFocusTransitionTime).
#[derive(Debug, Clone)]
pub struct Focus {
    current: f32,
    start: f32,
    /// 0..=1 through a transition, 1 at rest.
    t: f32,
    /// The point clicked or locked (Click, Locked).
    pub point: Option<glam::Vec3>,
}

impl Default for Focus {
    fn default() -> Self {
        Focus {
            current: DEFAULT_DISTANCE,
            start: DEFAULT_DISTANCE,
            t: 1.0,
            point: None,
        }
    }
}

impl Focus {
    #[cfg(test)]
    pub fn distance(&self) -> f32 {
        self.current
    }

    /// One frame of `dt` seconds towards `target` (m).
    pub fn update(&mut self, target: f32, dt: f32, transition: f32) -> f32 {
        let target = if target.is_finite() && target > 0.01 {
            target
        } else {
            DEFAULT_DISTANCE
        };
        if self.t >= 1.0 && (self.current - target).abs() / self.current.max(1e-3) > 0.01 {
            self.t = 0.0;
            self.start = self.current;
        } else if self.t < 1.0 {
            self.t = (self.t + dt / transition.max(0.01)).min(1.0);
            let k = (self.t * std::f32::consts::PI + std::f32::consts::PI).cos() * 0.5 + 0.5;
            self.current = self.start + (target - self.start) * k;
        } else {
            self.current = target;
        }
        self.current
    }

    /// Jump to `distance` (a photo, a demo), without transition.
    pub fn set(&mut self, distance: f32) {
        self.current = distance;
        self.start = distance;
        self.t = 1.0;
    }
}

/// The distance of `point` along the camera's view axis
/// (LLViewerCamera::getAtAxis * (focus_point - eye)).
pub fn distance_along(eye: glam::Vec3, at: glam::Vec3, point: glam::Vec3) -> f32 {
    at.normalize_or_zero().dot(point - eye)
}

/// The image a lens is worked out for: the window's frame, or a photo,
/// which is the part of the window's view its proportions frame
/// (`Camera::photo_proj`), drawn at its own size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The camera's vertical field of view (radians): its zoom, which the
    /// focal length follows.
    pub camera_fov_y: f32,
    /// The angle the image spans from top to bottom (radians), as renderDoF
    /// measures a pixel (the field of view over the height: the same angle
    /// for every row), and its height (pixels).
    pub fov_y: f32,
    pub height: u32,
    /// How many of the window's rows the image covers: what the largest
    /// circle, set in window pixels, scales by.
    pub window_rows: f32,
}

impl View {
    /// The window's own frame, `height` pixels high.
    pub fn window(camera_fov_y: f32, height: u32) -> View {
        View {
            camera_fov_y,
            fov_y: camera_fov_y,
            height,
            window_rows: height.max(1) as f32,
        }
    }

    /// A photo of `aspect`, `height` pixels high, taken from a `window`
    /// (pixels): narrower than the window it keeps the window's height of
    /// view, wider its width, so it covers fewer of its rows
    /// (`Camera::photo_proj`, `snapshot::viewfinder_scale`). Its rows span
    /// the window's angle per row: each of its pixels is the share of a
    /// window pixel it covers, the blur the same in both.
    pub fn photo(camera_fov_y: f32, window: (u32, u32), aspect: f32, height: u32) -> View {
        let (ww, wh) = (window.0.max(1) as f32, window.1.max(1) as f32);
        let (aspect, window_aspect) = (aspect.max(0.1), (ww / wh).max(0.1));
        let crop = (window_aspect / aspect).min(1.0);
        View {
            camera_fov_y,
            fov_y: camera_fov_y * crop,
            height,
            window_rows: wh * crop,
        }
    }
}

/// The lens of a frame. A photo cropped from the window keeps the
/// window's lens: the focal length follows the camera's zoom, not the
/// crop's narrower view (which read as a longer lens and blurred the photo
/// more than the view it was framed in), and the blur is measured in the
/// photo's own pixels.
pub fn lens(s: &Settings, focus: f32, view: View, debug: bool) -> aurora_render::DepthOfField {
    let focal = focal_length_at(s, view.camera_fov_y);
    let pixel = view.height as f32 / view.window_rows.max(1.0);
    aurora_render::DepthOfField {
        coc_scale: coc_scale(focal, s.f_number, focus, view.fov_y, view.height),
        focus,
        focus_far: focus,
        // FIRE-13989: the same blur in an image of any size (the largest
        // circle is in window pixels: as many times larger as the photo
        // has pixels for each of the window's rows it covers)
        max_coc: s.max_coc * pixel,
        // (a preview smaller than the window has no finer cutoff)
        pixel: pixel.max(1.0),
        samples: s.samples(),
        debug,
        peaking: None,
        // (the photo's own: `Bokeh::on`)
        highlights: 0.0,
        blades: 0,
        rim: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_focal_length_follows_the_field_of_view_like_firestorm() {
        let s = Settings::default();
        // at the reference view, the reference lens
        assert!((focal_length_at(&s, 60f32.to_radians()) - 50.0).abs() < 1e-3);
        // zooming in to half the tangent doubles the focal length
        let narrow = 2.0 * (30f32.to_radians().tan() * 0.5).atan();
        assert!((focal_length_at(&s, narrow) - 100.0).abs() < 1e-2);
    }

    #[test]
    fn the_circle_grows_with_the_aperture_and_away_from_the_focus() {
        let fov = 60f32.to_radians();
        let k = coc_scale(50.0, 2.8, 5.0, fov, 1080);
        // in focus: no blur; in front: positive, behind: negative
        assert_eq!(coc(k, 5.0, 5.0, 100.0), 0.0);
        assert!(coc(k, 5.0, 2.0, 100.0) > 0.0);
        assert!(coc(k, 5.0, 20.0, 100.0) < 0.0);
        // f/1.4 blurs twice as much as f/2.8, f/8 less
        let wide = coc_scale(50.0, 1.4, 5.0, fov, 1080);
        let closed = coc_scale(50.0, 8.0, 5.0, fov, 1080);
        assert!((wide / k - 2.0).abs() < 1e-4);
        assert!(closed < k);
        // a far background tends to f / N over a pixel's size at the focus
        let pixel = (fov / 1080.0).tan() * 5.0;
        let far = coc(k, 5.0, 1e6, 1e9);
        assert!((far.abs() - 0.05 / 2.8 / pixel * 1.414).abs() / far.abs() < 1e-3);
        // limited to the largest circle
        assert_eq!(coc(wide, 5.0, 0.5, 10.0), 10.0);
        // the same blur, in pixels per image height, at any resolution
        let k4 = coc_scale(50.0, 2.8, 5.0, fov, 2160);
        assert!((k4 / k - 2.0).abs() < 1e-3);
    }

    #[test]
    fn a_sharp_zone_blurs_beyond_each_end_like_a_lens_focused_there() {
        let fov = 60f32.to_radians();
        let (near, far) = (3.0, 7.0);
        let k = coc_scale(50.0, 2.8, near, fov, 1080);
        let k_far = coc_scale(50.0, 2.8, far, fov, 1080);
        // a zone of one plane is the plane
        for z in [1.0, 3.0, 5.0, 40.0] {
            assert!((coc_in_zone(k, near, near, z, 100.0) - coc(k, near, z, 100.0)).abs() < 1e-4);
        }
        // sharp all through the zone
        for z in [3.0, 4.2, 6.9, 7.0] {
            assert_eq!(coc_in_zone(k, near, far, z, 100.0), 0.0);
        }
        // in front: as focused at its near end; behind: as at its far end
        assert!((coc_in_zone(k, near, far, 1.5, 100.0) - coc(k, near, 1.5, 100.0)).abs() < 1e-4);
        assert!((coc_in_zone(k, near, far, 30.0, 100.0) - coc(k_far, far, 30.0, 100.0)).abs() < 1e-4);
        assert!(coc_in_zone(k, near, far, 30.0, 100.0) < 0.0);
    }

    #[test]
    fn the_largest_circle_scales_with_the_image() {
        let s = Settings::default();
        let fov = 60f32.to_radians();
        let window = View::window(fov, 1080);
        assert!((lens(&s, 5.0, window, false).max_coc - 10.0).abs() < 1e-4);
        let photo = View::photo(fov, (1920, 1080), 1920.0 / 1080.0, 4320);
        assert!((lens(&s, 5.0, photo, false).max_coc - 40.0).abs() < 1e-4);
        assert_eq!(lens(&s, 5.0, window, false).samples, 61);
    }

    #[test]
    fn the_smallest_blur_drawn_is_told_in_the_windows_pixels() {
        let s = Settings::default();
        let fov = 60f32.to_radians();
        assert_eq!(lens(&s, 5.0, View::window(fov, 1362), false).pixel, 1.0);
        // a 4K photo of a 2559 x 1362 window, drawn at twice its size
        let photo = View::photo(fov, (2559, 1362), 3840.0 / 2054.0, 4108);
        let pixel = lens(&s, 5.0, photo, false).pixel;
        assert!((pixel - 7680.0 / 2559.0).abs() < 0.02, "{pixel}");
        // the photo window's preview, smaller than the view
        let preview = View::photo(fov, (2559, 1362), 3840.0 / 2054.0, 342);
        assert_eq!(lens(&s, 5.0, preview, false).pixel, 1.0);
    }

    /// The blur of a point, as a share of the image's height.
    fn blur_share(s: &Settings, view: View, focus: f32, z: f32) -> f32 {
        let l = lens(s, focus, view, false);
        coc(l.coc_scale, focus, z, f32::MAX) / view.height as f32
    }

    #[test]
    fn a_photo_wider_than_the_window_blurs_like_the_view_it_was_framed_in() {
        // f/1.8 close up: the eyes at 0.78 m in focus, the nose 10 cm nearer
        let s = Settings {
            f_number: 1.8,
            ..Settings::default()
        };
        let fov = 60f32.to_radians();
        let (focus, nose) = (0.78, 0.68);
        // a 16:10 window and a wider photo (3840 x 2054): the photo is the
        // middle band of the window's view
        let window = View::window(fov, 1200);
        let photo = View::photo(fov, (1920, 1200), 3840.0 / 2054.0, 2054);
        assert!(photo.fov_y < fov);
        assert!((photo.window_rows - 1920.0 * 2054.0 / 3840.0).abs() < 1e-2);
        // the nose's blur, in pixels of the window's view, is the same in the
        // window and in the photo (each of the window's pixels is photo.height
        // / window_rows of the photo's)
        let live = blur_share(&s, window, focus, nose) * window.height as f32;
        let shot = blur_share(&s, photo, focus, nose) * photo.window_rows;
        assert!((shot / live - 1.0).abs() < 2e-3, "live {live} px, photo {shot} px");
        // the same focal length as the window's, not a longer one
        assert!((focal_length_at(&s, photo.camera_fov_y) - focal_length_at(&s, fov)).abs() < 1e-4);
        // the largest circle grows with the photo's pixels per window row
        let ratio = lens(&s, focus, photo, false).max_coc / lens(&s, focus, window, false).max_coc;
        assert!((ratio - photo.height as f32 / photo.window_rows).abs() < 1e-3);
    }

    #[test]
    fn a_photo_narrower_than_the_window_keeps_its_height_of_view() {
        let fov = 60f32.to_radians();
        let photo = View::photo(fov, (1920, 1080), 0.8, 2160);
        assert_eq!(photo.fov_y, fov);
        assert_eq!(photo.window_rows, 1080.0);
        let s = Settings::default();
        let window = View::window(fov, 1080);
        // twice the pixels, twice the blur in pixels: the same share
        let (a, b) = (blur_share(&s, window, 5.0, 2.0), blur_share(&s, photo, 5.0, 2.0));
        assert!((a / b - 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_focus_moves_smoothly_and_snaps_on_small_changes() {
        let mut f = Focus::default();
        f.set(4.0);
        // a small change snaps
        assert_eq!(f.update(4.02, 0.016, 0.5), 4.02);
        // a large one starts a transition: first frame stays, then eases
        assert_eq!(f.update(10.0, 0.016, 0.5), 4.02);
        let mid = (0..15).map(|_| f.update(10.0, 0.016, 0.5)).last().unwrap();
        assert!(mid > 4.02 && mid < 10.0);
        for _ in 0..40 {
            f.update(10.0, 0.016, 0.5);
        }
        assert!((f.distance() - 10.0).abs() < 1e-4);
        // nothing focused: Firestorm's 16 m
        let mut g = Focus::default();
        g.set(16.0);
        assert_eq!(g.update(f32::NAN, 0.016, 0.5), 16.0);
    }

    /// The plain lens until the bokeh is asked for, with the settings and the
    /// camera presets of before it too; a damaged value is brought back.
    #[test]
    fn the_bokeh_is_neutral_until_asked_for() {
        let old: PhotoDof = serde_json::from_str(r#"{ "enabled": true, "f_number": 1.4 }"#).expect("an older photo lens");
        assert_eq!(old.bokeh, Bokeh::default());
        let plain = lens(&Settings::default(), 5.0, View::window(1.0, 1080), false);
        assert_eq!(old.bokeh.on(plain), plain);
        let mut asked = Bokeh {
            highlights: 60,
            sides: 6,
            rim: -40,
        };
        asked.sanitize();
        let l = asked.on(plain);
        assert_eq!((l.highlights, l.blades, l.rim), (0.6, 6, -0.4));
        assert_eq!((l.max_coc, l.coc_scale), (plain.max_coc, plain.coc_scale));
        let mut damaged = PhotoDof {
            bokeh: Bokeh {
                highlights: 4_000_000_000,
                sides: 3,
                rim: i32::MIN,
            },
            ..PhotoDof::default()
        };
        damaged.sanitize();
        assert_eq!(
            damaged.bokeh,
            Bokeh {
                highlights: 100,
                sides: 0,
                rim: -100
            }
        );
        let kept: PhotoDof = serde_json::from_str(&serde_json::to_string(&damaged).unwrap()).unwrap();
        assert_eq!(kept, damaged);
    }

    #[test]
    fn distances_are_along_the_view_axis() {
        let eye = glam::Vec3::ZERO;
        let at = glam::Vec3::new(2.0, 0.0, 0.0);
        assert!((distance_along(eye, at, glam::Vec3::new(5.0, 3.0, 1.0)) - 5.0).abs() < 1e-6);
    }

    #[test]
    fn the_photo_lens_overrides_the_view_without_changing_the_preferences() {
        let global = Settings::default();
        let photo = PhotoDof {
            enabled: true,
            f_number: 1.4,
            focus: PhotoFocus::Manual,
            distance: 3.0,
            max_coc: None,
            quality: None,
            bokeh: Bokeh::default(),
            true_lens: false,
        };
        let (s, distance) = photo.applied(&global);
        assert!(s.enabled && s.in_edit);
        assert_eq!((s.f_number, distance), (1.4, Some(3.0)));
        // the rest of the lens is the Preferences'
        assert_eq!(
            (s.focal_length, s.max_coc, s.quality),
            (global.focal_length, global.max_coc, global.quality)
        );
        assert!(!global.enabled);
        // the window at All sharp keeps the view sharp, even with the
        // Preferences' own on: one depth of field, never two (#1162)
        let prefs_on = Settings {
            enabled: true,
            ..Settings::default()
        };
        let sharp = PhotoDof {
            enabled: false,
            ..photo.clone()
        };
        assert!(!sharp.applied(&prefs_on).0.enabled);
        assert!(photo.applied(&prefs_on).0.enabled);
        let click = PhotoDof {
            focus: PhotoFocus::Click,
            ..photo.clone()
        };
        assert_eq!(
            click.applied(&global),
            (
                Settings {
                    focus: FocusMode::Click,
                    ..s.clone()
                },
                None
            )
        );
        let mut wild = PhotoDof {
            f_number: 99.0,
            distance: f32::NAN,
            ..photo
        };
        wild.sanitize();
        assert_eq!((wild.f_number, wild.distance), (99.0, 5.0));
    }

    #[test]
    fn the_photo_lens_opens_to_f_0_5_and_closes_to_f_128() {
        for (asked, kept) in [
            (0.1, 0.5),
            (0.5, 0.5),
            (64.0, 64.0),
            (128.0, 128.0),
            (500.0, 128.0),
            (f32::NAN, 2.8),
        ] {
            let mut photo = PhotoDof {
                f_number: asked,
                ..PhotoDof::default()
            };
            photo.sanitize();
            assert_eq!(photo.f_number, kept, "f/{asked}");
        }
    }

    #[test]
    fn the_photo_keeps_its_own_largest_blur_and_quality_once_chosen() {
        let global = Settings {
            max_coc: 24.0,
            quality: 0.4,
            ..Settings::default()
        };
        // not chosen: the Preferences', as they are now
        let (s, _) = PhotoDof::default().applied(&global);
        assert_eq!((s.max_coc, s.quality), (24.0, 0.4));
        // chosen: the photo's own
        let chosen = PhotoDof {
            max_coc: Some(48.0),
            quality: Some(1.0),
            ..PhotoDof::default()
        };
        let (s, _) = chosen.applied(&global);
        assert_eq!((s.max_coc, s.quality), (48.0, 1.0));
        // a larger blur reaches the renderer
        let view = View::window(27f32.to_radians(), 1080);
        assert_eq!(lens(&s, 3.0, view, false).max_coc, 48.0);
        assert_eq!(lens(&s, 3.0, view, false).samples, 80);
    }

    #[test]
    fn a_loaded_photo_lens_is_brought_back_into_range() {
        let loaded = |max_coc, quality| {
            let mut photo = PhotoDof {
                max_coc,
                quality,
                ..PhotoDof::default()
            };
            photo.sanitize();
            (photo.max_coc, photo.quality)
        };
        assert_eq!(loaded(Some(500.0), Some(0.0)), (Some(64.0), Some(0.25)));
        assert_eq!(loaded(Some(0.0), Some(9.0)), (Some(1.0), Some(1.0)));
        // a broken value: the Preferences' own again
        assert_eq!(loaded(Some(f32::NAN), Some(f32::INFINITY)), (None, None));
        // a lens saved before they existed follows the Preferences
        let old: PhotoDof = serde_json::from_str(r#"{"enabled":true,"f_number":4.0,"focus":"Click","distance":5.0}"#).unwrap();
        assert_eq!((old.f_number, old.max_coc, old.quality), (4.0, None, None));
    }

    #[test]
    fn loaded_settings_are_brought_back_into_range() {
        let mut s = Settings {
            f_number: 0.0,
            quality: f32::NAN,
            transition: 100.0,
            ..Default::default()
        };
        s.sanitize();
        assert_eq!((s.f_number, s.quality, s.transition), (1.0, 0.7, 10.0));
    }

    fn mark_input() -> FocusMarkInput {
        FocusMarkInput {
            show: true,
            lens_on: true,
            blocked: false,
            manual: false,
            focus: FocusMode::Pointer,
            point: Some(glam::Vec3::new(1.0, 2.0, 3.0)),
            target: glam::Vec3::new(9.0, 9.0, 9.0),
        }
    }

    #[test]
    fn the_focus_point_is_marked_yellow_when_free_and_red_when_locked() {
        let (at, color) = focus_mark(&mark_input()).expect("shown");
        assert_eq!((at, color), (glam::Vec3::new(1.0, 2.0, 3.0), [255, 255, 0, 128]));
        let locked = FocusMarkInput {
            focus: FocusMode::Locked,
            ..mark_input()
        };
        assert_eq!(focus_mark(&locked).expect("shown").1, [255, 0, 0, 128]);
    }

    #[test]
    fn the_focus_point_is_marked_only_where_the_lens_has_one() {
        let off = |f: &dyn Fn(&mut FocusMarkInput)| {
            let mut m = mark_input();
            f(&mut m);
            focus_mark(&m)
        };
        assert!(off(&|m| m.show = false).is_none(), "the setting");
        assert!(
            off(&|m| m.lens_on = false).is_none(),
            "no effect: off, edit mode, posing, not in the world"
        );
        assert!(
            off(&|m| m.blocked = true).is_none(),
            "the Director's lens, a 360 picture, the viewfinder's AF"
        );
        assert!(off(&|m| m.manual = true).is_none(), "a distance has no point");
        assert!(off(&|m| m.point = None).is_none(), "the pointer is over nothing yet");
    }

    #[test]
    fn click_and_locked_focus_the_cameras_point_before_one_is_chosen() {
        for focus in [FocusMode::Click, FocusMode::Locked] {
            let m = FocusMarkInput {
                focus,
                point: None,
                ..mark_input()
            };
            assert_eq!(focus_mark(&m).expect("shown").0, m.target, "{focus:?}");
        }
        // Camera mode's point is the camera's, kept in `Focus::point`
        let m = FocusMarkInput {
            focus: FocusMode::Camera,
            ..mark_input()
        };
        assert_eq!(focus_mark(&m).expect("shown").0, glam::Vec3::new(1.0, 2.0, 3.0));
    }
}
