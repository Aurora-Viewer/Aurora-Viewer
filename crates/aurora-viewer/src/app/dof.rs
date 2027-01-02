// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, focus lock, free aim, focal point),
//     after a feature by NiranV Dean (Black Dragon viewer)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The depth of field of a frame (LLPipeline::renderDoF's focus point:
//! the camera's focus, the point under the pointer or the crosshair, a
//! clicked or locked point), and its demo (`AURORA_DEMO_DOF`).

use super::App;
use crate::dof::{self, FocusMode};
use aurora_render::{DepthOfField, Renderer};

/// AURORA_DEMO_DOF=<f-number>:<focus distance m>[:<largest blur>]
/// [:bokeh=<highlights %>[,<sides>[,<rim %>]]][:debug]: the effect on, at that
/// aperture, focused at that distance (no transition), its largest blur (pixels
/// of the window) Preferences' unless given, and within what Preferences allow;
/// with the photo's bokeh if given.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DemoLens {
    f_number: f32,
    distance: f32,
    largest: Option<f32>,
    bokeh: dof::Bokeh,
    debug: bool,
}

impl DemoLens {
    fn parse(v: &str) -> Option<DemoLens> {
        let mut parts = v.split(':');
        let f_number = parts.next()?.parse().ok()?;
        let distance = parts.next()?.parse().ok()?;
        let rest: Vec<&str> = parts.collect();
        Some(DemoLens {
            f_number,
            distance,
            largest: rest.first().and_then(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()),
            bokeh: rest
                .iter()
                .find_map(|v| v.strip_prefix("bokeh="))
                .map_or_else(Default::default, parse_bokeh),
            debug: rest.last() == Some(&"debug"),
        })
    }

    /// The user's settings `s` with this lens.
    fn applied(&self, s: &dof::Settings) -> dof::Settings {
        dof::Settings {
            enabled: true,
            f_number: self.f_number,
            max_coc: self
                .largest
                .map_or(s.max_coc, |v| v.clamp(*dof::MAX_COC.start(), *dof::MAX_COC.end())),
            ..s.clone()
        }
    }
}

/// `<highlights %>[,<sides>[,<rim %>]]`, what is missing or no number neutral.
pub(super) fn parse_bokeh(v: &str) -> dof::Bokeh {
    let mut parts = v.split(',').map(str::trim);
    let mut bokeh = dof::Bokeh {
        highlights: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0),
        sides: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0),
        rim: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0),
    };
    bokeh.sanitize();
    bokeh
}

fn demo_lens() -> Option<DemoLens> {
    static DEMO: std::sync::OnceLock<Option<DemoLens>> = std::sync::OnceLock::new();
    *DEMO.get_or_init(|| DemoLens::parse(&std::env::var("AURORA_DEMO_DOF").ok()?))
}

impl App {
    /// How far, in pixels, the depth of field of a photo of `size` taken now
    /// from a `window` (pixels) reads around each of its own: 0 when none may be
    /// drawn (the lens `dof_frame` gives, without its conditions of the moment).
    pub(super) fn photo_dof_reach(&self, size: (u32, u32), window: (u32, u32)) -> u32 {
        let (s, bokeh) = if let Some(demo) = self.demo.then(demo_lens).flatten() {
            (demo.applied(&self.settings.dof), demo.bokeh)
        } else if self.panels.snapshot {
            let photo = &self.settings.snapshot.dof;
            (photo.applied(&self.settings.dof).0, photo.bokeh)
        } else {
            (self.settings.dof.clone(), dof::Bokeh::default())
        };
        if !s.enabled {
            return 0;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view = dof::View::photo(self.camera.fov_y, window, aspect, size.1);
        let lens = bokeh.on(dof::lens(&s, 1.0, view, false));
        if self.true_lens_on() {
            return crate::snapshot::true_lens::reach(&lens);
        }
        aurora_render::dof_tile_reach(lens.max_coc, lens.pixel, lens.highlights > 0.0)
    }

    /// Whether this frame's lens may draw discs: the scene then lists its lights
    /// for it (`Scene::lens_lights`).
    pub(super) fn lens_draws_discs(&self) -> bool {
        if let Some(demo) = self.demo.then(demo_lens).flatten() {
            return demo.bokeh.highlights > 0;
        }
        let photo = &self.settings.snapshot.dof;
        let drawn = self.in_world() && !self.pano_open() && !self.capture_360.drawing_face();
        self.panels.snapshot && photo.enabled && photo.bokeh.highlights > 0 && drawn
    }

    /// The lens of this frame, None when the effect is off (or in edit mode
    /// without RenderDepthOfFieldInEditMode), for the image `view` (the
    /// window's, or a photo's).
    pub(super) fn dof_frame(&mut self, renderer: &mut Renderer, dt: f32, view: dof::View) -> Option<DepthOfField> {
        let demo = self.demo.then(demo_lens).flatten();
        if let Some(demo) = demo {
            let s = demo.applied(&self.settings.dof);
            let (n, d) = (demo.f_number, demo.distance);
            self.dof_focus.set(d);
            if self.frame_count == 600 {
                // the scene's distances along the view axis, to read the captures
                let (eye, at) = (self.camera.position, self.camera.target - self.camera.position);
                let avatar = dof::distance_along(eye, at, self.world.agent.position);
                let others: Vec<String> = self
                    .world
                    .objects
                    .avatars()
                    .filter(|(_, a)| a.full_id != self.world.agent_id)
                    .map(|(_, a)| format!("{:.1}", dof::distance_along(eye, at, a.position)))
                    .collect();
                log::info!(
                    "dof demo: f/{n}, focus {d} m, largest blur {} px; own avatar at {avatar:.1} m, other avatars at {} m",
                    s.max_coc,
                    others.join(", ")
                );
            }
            return Some(demo.bokeh.on(dof::lens(&s, d, view, demo.debug)));
        }
        // the Director's lens while its window is open with its depth of
        // field on: at its own aperture, focused on the lock's target or at
        // the distance set there
        if let Some((f_number, distance)) = self.director_dof() {
            let s = dof::Settings {
                enabled: true,
                f_number,
                ..self.settings.dof.clone()
            };
            let focus = self.dof_focus.update(distance, dt, s.transition);
            return Some(dof::lens(&s, focus, view, false));
        }
        // the photo window's lens while it is open, off included (its All
        // sharp is sharp, not the Preferences' blur), else the Preferences'
        // (never changed by the window)
        // a 360° picture has no depth of field (the blur would differ from
        // face to face and show at their edges): the live view shows what
        // the picture will, with none
        if self.pano_open() || self.capture_360.drawing_face() {
            return None;
        }
        let photo = &self.settings.snapshot.dof;
        let (s, manual) = if self.panels.snapshot {
            photo.applied(&self.settings.dof)
        } else {
            (self.settings.dof.clone(), None)
        };
        if !s.enabled
            || super::photo_edit::tools_turn_lens_off(self.build.open, s.in_edit, self.photo_full_frame())
            || posing_turns_dof_off(self.ik_editor.posing(), self.ik_editor.poser_dof(), self.panels.snapshot)
            || !self.in_world()
        {
            return None;
        }
        // the viewfinder's AF-S: the lens where its hunt has it (the image
        // pumps through the focus like a camera's), no transition of its own;
        // a group focus keeps its zone sharp, from its nearest face to its
        // farthest (`snapshot::viewfinder::Zone`)
        let viewfinder = self.viewfinder_on() && photo.enabled;
        if viewfinder && photo.focus == crate::dof::PhotoFocus::Click {
            let d = self.snapshots.vf.af.distance();
            self.dof_focus.set(d);
            let (near, far) = self.snapshots.vf.zone.map_or((d, d), |z| z.at(d));
            let mut lens = photo.bokeh.on(dof::lens(&s, near, view, false));
            lens.focus_far = far;
            return Some(lens);
        }
        let eye = self.camera.position;
        let at = self.camera.target - self.camera.position;
        let (w, h) = renderer.size();
        let pointer = if self.camera.mouselook() {
            // the crosshair
            renderer.hover_pick(w as f32 * 0.5, h as f32 * 0.5)
        } else if self.interface_under_cursor() {
            None
        } else {
            renderer.hover_pick(self.cursor_pos.0, self.cursor_pos.1)
        };
        let point = match s.focus {
            FocusMode::Camera if !self.camera.mouselook() => Some(self.camera.target),
            FocusMode::Camera | FocusMode::Pointer => pointer.or(self.dof_focus.point),
            FocusMode::Click => {
                let clicked = self.egui_ctx.input(|i| i.pointer.primary_pressed()) && !self.egui_ctx.is_pointer_over_egui();
                if clicked && pointer.is_some() {
                    self.dof_focus.point = pointer;
                }
                self.dof_focus.point.or(Some(self.camera.target))
            }
            // the point focused when it was locked
            FocusMode::Locked => self.dof_focus.point.or(pointer).or(Some(self.camera.target)),
        };
        if s.focus != FocusMode::Click && s.focus != FocusMode::Locked {
            // what a lock keeps
            self.dof_focus.point = point;
        }
        let target = manual.unwrap_or_else(|| point.map_or(f32::NAN, |p| dof::distance_along(eye, at, p)));
        let transition = s.transition;
        let focus = self.dof_focus.update(target, dt, transition);
        let mut lens = dof::lens(&s, focus, view, false);
        if self.panels.snapshot {
            lens = photo.bokeh.on(lens);
        }
        // focus peaking in manual focus, on the view only (never a photo)
        if viewfinder && photo.focus == crate::dof::PhotoFocus::Manual && self.snapshots.capturing.is_none() {
            lens.peaking = crate::ui::viewfinder::peaking_color(&self.palette, self.settings.snapshot.viewfinder.peaking).map(|c| {
                let l = egui::Rgba::from(c);
                [l.r(), l.g(), l.b()]
            });
        }
        Some(lens)
    }

    /// "Show focus point" (FSFocusPointRender, LLPipeline::renderFocusPoint,
    /// pipeline.cpp, originally LGPL 2.1): the Legacy Viewer's triad, three
    /// segments of 4 cm along the world's axes centred on the point the
    /// lens focuses on, one colour (yellow when the focus is free, red when
    /// it is locked), over everything (no depth test), on the screen only,
    /// never in a photo. It shows under the conditions that the effect
    /// itself does (`dof_frame`).
    pub(super) fn draw_focus_point(&self, ctx: &egui::Context, proj: &crate::ui::hud::Projector) {
        if !self.settings.dof.show_focus_point {
            return;
        }
        let photo = &self.settings.snapshot.dof;
        let (s, manual) = if self.panels.snapshot {
            photo.applied(&self.settings.dof)
        } else {
            (self.settings.dof.clone(), None)
        };
        let lens_on = s.enabled
            && !super::photo_edit::tools_turn_lens_off(self.build.open, s.in_edit, self.photo_full_frame())
            && !posing_turns_dof_off(self.ik_editor.posing(), self.ik_editor.poser_dof(), self.panels.snapshot)
            && self.in_world();
        // the Director's lens, a 360° picture (no depth of field), and the
        // viewfinder's AF-S (its own mark, no point of ours)
        let blocked = self.director_dof().is_some()
            || self.pano_open()
            || self.capture_360.drawing_face()
            || (self.viewfinder_on() && photo.enabled && photo.focus == crate::dof::PhotoFocus::Click);
        let input = dof::FocusMarkInput {
            show: true,
            lens_on,
            blocked,
            manual: manual.is_some(),
            focus: s.focus,
            point: self.dof_focus.point,
            target: self.camera.target,
        };
        let Some((point, [r, g, b, a])) = dof::focus_mark(&input) else {
            return;
        };
        // theme-guard: content: the Legacy Viewer's own colours of the mark
        let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        let painter = crate::ui::hud::world_painter(ctx);
        for axis in [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z] {
            let end = |sign: f32| proj.project(point + axis * (sign * dof::FOCUS_MARK_HALF)).map(|(at, _)| at);
            if let (Some(from), Some(to)) = (end(-1.0), end(1.0)) {
                painter.line_segment([from, to], egui::Stroke::new(1.0, color));
            }
        }
    }
}

/// Whether the poser turns the depth of field off: only outside the photo
/// window, while its "Depth of field while posing" is off. The photo
/// window's lens is the user's choice for the shot (off included, its All
/// sharp), so posing in it keeps that lens. An Aurora rule: the Legacy
/// Viewer's poser leaves the depth of field alone.
fn posing_turns_dof_off(posing: bool, poser_dof: bool, photo_open: bool) -> bool {
    posing && !poser_dof && !photo_open
}

#[cfg(test)]
mod tests {
    use super::{DemoLens, posing_turns_dof_off};
    use crate::dof::Bokeh;

    #[test]
    fn the_demo_lens_takes_a_largest_blur() {
        let lens = |largest, debug| {
            Some(DemoLens {
                f_number: 1.4,
                distance: 7.9,
                largest,
                bokeh: Bokeh::default(),
                debug,
            })
        };
        assert_eq!(DemoLens::parse("1.4:7.9"), lens(None, false));
        assert_eq!(DemoLens::parse("1.4:7.9:debug"), lens(None, true));
        assert_eq!(DemoLens::parse("1.4:7.9:48"), lens(Some(48.0), false));
        assert_eq!(DemoLens::parse("1.4:7.9:48:debug"), lens(Some(48.0), true));
        assert_eq!(DemoLens::parse("1.4"), None);
        let with = |highlights, sides, rim| Bokeh { highlights, sides, rim };
        for (asked, largest, bokeh) in [
            ("1.4:7.9:bokeh=60", None, with(60, 0, 0)),
            ("1.4:7.9:48:bokeh=60,6", Some(48.0), with(60, 6, 0)),
            ("1.4:7.9:48:bokeh=100,5,-30", Some(48.0), with(100, 5, -30)),
            ("1.4:7.9:48:bokeh=900,4,x", Some(48.0), with(100, 0, 0)),
        ] {
            let parsed = DemoLens::parse(asked).expect("a lens");
            assert_eq!((parsed.largest, parsed.bokeh, parsed.debug), (largest, bokeh, false), "{asked}");
        }
    }

    #[test]
    fn the_demo_lens_blurs_no_more_than_preferences_can() {
        let user = crate::dof::Settings::default();
        let largest = |v: &str| DemoLens::parse(v).expect("a lens").applied(&user).max_coc;
        assert_eq!(largest("1.4:7.9:48"), 48.0);
        // (each more tiles looked in for every one of the image)
        assert_eq!(largest("1.4:7.9:1000000"), 64.0);
        assert_eq!(largest("1.4:7.9:0"), 1.0);
        for v in ["1.4:7.9", "1.4:7.9:inf", "1.4:7.9:NaN", "1.4:7.9:debug"] {
            assert_eq!(largest(v), user.max_coc, "{v}");
        }
    }

    #[test]
    fn the_photo_window_keeps_its_depth_of_field_while_posing() {
        // posing outside the photo window: the poser's setting decides
        assert!(posing_turns_dof_off(true, false, false));
        assert!(!posing_turns_dof_off(true, true, false));
        // in the photo window: its lens stays, whatever the poser's setting
        assert!(!posing_turns_dof_off(true, false, true));
        assert!(!posing_turns_dof_off(true, true, true));
        // not posing: nothing changes
        assert!(!posing_turns_dof_off(false, false, false));
        assert!(!posing_turns_dof_off(false, false, true));
    }
}
