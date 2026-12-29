//! The studio lights in the app (`snapshot::placed_lights`): when they shine
//! and the frame's lights they give.
//!
//! They shine while the viewfinder, their own window or the Avatar Studio is
//! open: closing them puts them out, opening them again brings them back, and
//! the logout ends them. Those that are kept on shine at any time, and are
//! back after the next login (`snapshot::kept_lights`).
//! RLVa's @setenv and @setsphere put them all out: they own the scene's
//! light, and a lamp of one's own would light an imposed darkness.
//! "Only studio lights" holds in the photo mode and the Avatar Studio, no
//! longer: the lamps of the place are back as soon as the studio lights would
//! be out.
//! With the Director open on a track that has light changes, its lights shine
//! alone (`director::lights`), as they are at the playhead, and their window
//! edits those: they are laid in the place of the user's own for as long as it
//! works on them ([`App::placed_desk`]).

use super::App;
use crate::director::lights::MAX_CHANGES;
use crate::director::lights::desk::{clear_away, lay};
use crate::ik_edit::gizmo::{DEFAULT_SENSITIVITY, Geometry, Pose, Tool};
use crate::snapshot::gobos;
use crate::snapshot::kept_lights::KeptFile;
use crate::snapshot::placed_lights::cloud::{Cloud, Glow};
use crate::snapshot::placed_lights::{FrameLight, Kind, LightTexture, Orbit, PlacedLight, Stage, Stays, Tint, harden};
use crate::theme::Palette;
use crate::ui::hud::Projector;
use crate::ui::viewfinder::placed_lights::{HANDLES, Lens, OnTrack, PlacedView, ShownTexture, Textures, TrackAsk, WINDOW, window};
use crate::world::World;
use crate::world::inventory::actions;
use aurora_render::Renderer;
use glam::{Quat, Vec3};
use std::time::Instant;
use uuid::Uuid;

/// How much larger the handles of a light get before its subject, at most
/// (`Geometry::larger_before`).
const HANDLES_LARGER: f32 = 2.0;

/// What a spot's texture stands for now, with the rights of now: a texture of
/// the inventory by the shared rule (`actions::light_texture`), an image of
/// this PC while it is on the list, a gobo of the viewer always. None: the
/// round beam.
fn texture_now(world: &World, texture: LightTexture) -> Option<Uuid> {
    match texture {
        LightTexture::Item(item) => actions::light_texture(&world.inventory, item),
        LightTexture::Local(id) => world.local_assets.get(&id).is_some_and(|(_, material)| !material).then_some(id),
        LightTexture::Gobo(gobo) => Some(gobo.asset()),
    }
}

/// The lights that shine now (`lit`) with those that did `before` and were
/// `left` on in another place: the probes there still hold their light, for
/// when they are turned off. And whether another one went out.
fn lit_since(before: Vec<u32>, mut lit: Vec<u32>, left: impl Fn(u32) -> bool) -> (Vec<u32>, bool) {
    let mut went_out = false;
    for id in before {
        if lit.contains(&id) {
            continue;
        }
        if left(id) {
            lit.push(id);
        } else {
            went_out = true;
        }
    }
    (lit, went_out)
}

/// Which of the studio lights around shine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shine {
    All,
    /// Those kept on alone.
    Kept,
    /// None of them: those of the Director's track.
    Track,
}

/// Which lights shine: with the photo mode, the Avatar Studio or their window
/// `open`, all of those around, else those kept on. The Director's track and
/// films (`directed`) show the world as it is: what is open beside them does
/// not count, and a light put there for a photo stays out. A track with lights
/// of its own (`track`, [`track_shines`]) has these and no others.
fn shine(open: bool, directed: bool, track: bool) -> Shine {
    if track {
        Shine::Track
    } else if open && !directed {
        Shine::All
    } else {
        Shine::Kept
    }
}

/// Whether the lights of the Director's track are the ones that shine: the
/// Director is `open`, its track `has_lights`, and nothing keeps the track from
/// the view (`restricted`). What is seen then is the film, at rest too. Not
/// behind the photo mode nor in the Avatar Studio, where a picture is made with
/// the user's own; but a film made meanwhile (`directed`) is the track's.
fn track_shines(open: bool, restricted: bool, has_lights: bool, studio: bool, photo: bool, directed: bool) -> bool {
    open && !restricted && has_lights && !studio && (directed || !photo)
}

/// What the page and the handles edit: None, the user's own lights; else the
/// track's, for the light change selected if there is one.
type Desk = Option<Option<usize>>;

/// `now` is what they edit; whether it is what they did.
fn same_desk(last: &mut Desk, now: Desk) -> bool {
    std::mem::replace(last, now) == now
}

impl App {
    /// RLVa holds the scene's light: no studio light.
    pub(super) fn placed_locked(&self) -> bool {
        self.world.rlva.has("setenv") || self.world.rlva.has("setsphere")
    }

    /// The photo mode or the Avatar Studio is on screen: a picture is being
    /// made. Elsewhere the lights are a part of the world like another.
    fn placed_staged(&self) -> bool {
        self.viewfinder_on() || self.avatar_studio.active
    }

    /// The Director plays its track, or a film is being made.
    fn placed_directed(&self) -> bool {
        self.director_playing() || self.director_filming()
    }

    /// The studio lights that shine now, of those around ([`shine`]).
    fn placed_shine(&self) -> Option<Shine> {
        if !self.in_world() || self.placed_locked() {
            return None;
        }
        let open = self.placed_staged() || self.panels.studio_lights;
        Some(shine(open, self.placed_directed(), self.track_lights_on()))
    }

    /// The lights of the Director's track are the ones that shine, unless RLVa
    /// holds them all, and the ones that their window edits ([`track_shines`]).
    pub(super) fn track_lights_on(&self) -> bool {
        track_shines(
            self.panels.director && self.in_world(),
            self.director_restricted(),
            !self.director.d.track.lights.is_empty(),
            self.avatar_studio.active,
            self.viewfinder_on(),
            self.placed_directed(),
        )
    }

    /// `f` with the lights it is about in `SnapshotUi::placed`: the user's own,
    /// or those of the Director's track for as long as it lasts. What it changed
    /// is then the track's, in the light change selected, and the user's own are
    /// as they were.
    fn placed_desk<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.placed_same_desk();
        if !self.track_lights_on() {
            return f(self);
        }
        let laid = lay(&self.director.d, self.director.light_open, &mut self.snapshots.ui.placed);
        let result = f(self);
        let director = &mut self.director;
        clear_away(laid, &mut director.d, &mut director.light_open, &mut self.snapshots.ui.placed);
        result
    }

    /// Other lights are edited than a moment ago: a handle held, or the choice
    /// of a texture, does not go on from the ones to the others.
    fn placed_same_desk(&mut self) {
        let now = self.track_lights_on().then(|| self.director.d.light_change());
        if !same_desk(&mut self.director.desk, now) {
            self.placed_let_go();
        }
    }

    /// What edits them over the scene, the handles and the choice of a
    /// texture, has its place: their page is shown and they shine. Not over
    /// the Director's track nor a film, which would have it in its picture. The
    /// track's own lights are edited in a light change, and only looked at
    /// without one.
    fn placed_editing(&self) -> bool {
        let change = !self.track_lights_on() || self.director.d.light_change().is_some();
        self.placed_page() && self.placed_shine().is_some() && !self.placed_directed() && change
    }

    /// "Only studio lights" holds: the world's lights, prims' and worn, are
    /// left out of the frame, with a studio light placed or without. In the
    /// Avatar Studio, the stage's own lamps and its daylight
    /// (`avatar_studio::sky`). The Director's track and films keep them.
    pub(super) fn placed_only(&self) -> bool {
        self.snapshots.ui.placed.only && self.placed_staged() && self.placed_shine().is_some() && !self.placed_directed()
    }

    /// The studio's spots and softboxes cast shadows: the photo's shadows in
    /// the photo mode and the Avatar Studio, whatever the projectors' setting.
    /// Elsewhere a light may stay on all day: Preferences' shadows, the
    /// projectors' and no more of them than for the lamps of the world.
    pub(super) fn placed_shadows(&self) -> bool {
        self.photo_shadow_quality() > 0 && (self.placed_staged() || self.settings.projector_shadows)
    }

    /// A softbox's shadow is as soft as its size makes it: in the photo mode and
    /// the Avatar Studio, and where the lamps' shadows are ray traced, which
    /// costs no more than a spot's. Elsewhere it casts a spot's plain shadow:
    /// the filter of its map takes 10 ms of a frame alone (RTX 5070,
    /// 2880 x 1620), too much for a light that stays on.
    fn placed_soft(&self) -> bool {
        let rt = self.settings.ray_tracing;
        let traced = rt.enabled && rt.lights && self.options_ui.ray_tracing == aurora_render::RayTracingSupport::Ready;
        self.placed_staged() || traced && self.photo_shadow_quality() > 0
    }

    /// Their page is shown: the photo mode's, or their window, the Avatar
    /// Studio's or the world's.
    fn placed_page(&self) -> bool {
        if self.viewfinder_on() {
            self.snapshots.vf.light && self.snapshots.vf.studio
        } else {
            self.panels.studio_lights
        }
    }

    /// None of the lights is left, nor a handle held.
    fn placed_reset(&mut self) {
        self.snapshots.ui.placed.clear();
        self.placed_let_go();
    }

    /// The login: the lights kept in the earlier sessions of the account on
    /// this grid, which are saved from now on in `file`. None: kept in memory
    /// (the demo).
    pub(super) fn placed_begin_session(&mut self, file: Option<std::path::PathBuf>) {
        self.placed_reset();
        self.snapshots.placed_kept = file
            .map(|file| KeptFile::open(file, &mut self.snapshots.ui.placed))
            .unwrap_or_default();
    }

    /// The logout: the lights kept are saved, and none is left for the next
    /// account, in the world nor in the Avatar Studio.
    pub(super) fn placed_end_session(&mut self) {
        self.placed_save();
        self.snapshots.placed_kept = KeptFile::default();
        self.placed_reset();
    }

    /// The session or the viewer ends: the lights kept, as they are now.
    pub(super) fn placed_save(&mut self) {
        let s = &mut self.snapshots;
        s.placed_kept.close(&mut s.ui.placed);
    }

    /// The Avatar Studio opened or closed: the lights shown are its own, or
    /// the world's again, and so is their window, closed as the Studio opens.
    pub(super) fn placed_stage(&mut self) {
        let studio = self.avatar_studio.active;
        if self.snapshots.ui.placed.show(studio) {
            self.placed_let_go();
            let world = std::mem::take(&mut self.snapshots.placed_window);
            let open = std::mem::replace(&mut self.panels.studio_lights, !studio && world);
            self.snapshots.placed_window = studio && open;
            // what was in focus stayed on the other stage: a light aimed at it
            // would miss this one
            self.snapshots.vf.subjects.clear();
            self.snapshots.vf.last_point = None;
        }
        self.scene.light_stage(studio);
    }

    /// The choice of a texture and the handles let go of their light.
    pub(super) fn placed_let_go(&mut self) {
        self.snapshots.ui.placed_texture.close();
        self.snapshots.placed_gizmo.cancel();
        self.snapshots.placed_from = None;
    }

    /// The stage the lights are on; None out of the world. In the Avatar
    /// Studio its own are all around, wherever the world's camera was left.
    pub(super) fn placed_on(&self) -> Option<Stage> {
        let podium = self.studio_view(1.0).map(|view| (view.floor, self.avatar_studio.facing));
        let (near, range) = match podium {
            Some((floor, _)) => (floor, f32::INFINITY),
            None => (self.camera.position, self.settings.draw_distance),
        };
        Some(Stage {
            origin: self.world.main_origin()?,
            avatar: self.camera.drawn_avatar(),
            podium,
            near,
            range,
        })
    }

    /// What a light is aimed at: the avatar or the point in focus (the first
    /// of a group), else our avatar's head, else what the camera looks at.
    /// Outside the photo mode nothing is in focus: what the camera was turned
    /// to in the world (Alt and a click), else our avatar's head.
    fn placed_subject(&self) -> Vec3 {
        let now = Instant::now();
        let stage = self.studio_view(1.0);
        let head = || {
            let (world, id) = (&self.world, &self.world.agent_id);
            // (on the stage, as its Hover menu lifts it)
            let shown = stage.and_then(|_| self.scene.joint_world(world, id, "mHead", now));
            shown.or_else(|| self.scene.head_world(world, id, now))
        };
        // (not a point left behind by a teleport, of a group or not: the
        // light would shine out of sight)
        let near = |p: &Vec3| p.distance(self.camera.position) < self.settings.draw_distance;
        if !self.viewfinder_on() {
            let turned_to = self.camera.focus_point().filter(|p| stage.is_none() && near(p));
            let ahead = stage.map_or(self.camera.target, |view| view.target);
            return turned_to.or_else(head).unwrap_or(ahead);
        }
        let v = &self.snapshots.vf;
        // a click on anything but an avatar leaves its point there
        let clicked = || v.last_point.filter(near);
        v.subjects
            .first()
            .and_then(|s| self.vf_subject_at(s, now))
            .filter(near)
            .or_else(clicked)
            .or_else(head)
            .unwrap_or(self.camera.target)
    }

    /// What their page places the studio lights with; None out of the world.
    pub(super) fn placed_view(&self) -> Option<PlacedView> {
        let stage = self.placed_on().filter(|_| self.in_world())?;
        Some(PlacedView {
            stage,
            eye: self.studio_view(1.0).map_or(self.camera.position, |v| v.eye),
            subject: self.placed_subject(),
            locked: self.placed_locked(),
            shadows: self.placed_shadows(),
            sun_shadows: self.photo_shadow_quality() > 0,
            soft: self.placed_soft(),
            world_out: stage.podium.is_none() && self.placed_only(),
            photo: self.viewfinder_on(),
            lens: self.placed_lens(),
            track: None,
        })
    }

    /// How many of the user's own lights are around.
    pub(super) fn placed_around(&self) -> usize {
        self.placed_on().map_or(0, |stage| self.snapshots.ui.placed.here(&stage).count())
    }

    /// What the page is told of the Director's track, when its lights are the
    /// ones it is about. (Asked before they are laid there: it counts the user's
    /// own.)
    fn placed_on_track(&self) -> Option<OnTrack> {
        let stage = self.placed_on().filter(|_| self.track_lights_on())?;
        let (d, own) = (&self.director.d, &self.snapshots.ui.placed);
        let lights = &d.track.lights;
        let change = d.light_change();
        Some(OnTrack {
            change: change.and_then(|i| Some((i, lights.changes().get(i)?.time))),
            marks: change.map(|i| lights.marks(i)).unwrap_or_default(),
            lights: lights.lights().len(),
            lacking: lights.lacking(own.here(&stage)),
            full: lights.changes().len() >= MAX_CHANGES,
        })
    }

    /// What the page asked of the track, once what it did to the lights is
    /// written there.
    fn placed_track_ask(&mut self, ask: TrackAsk) {
        match ask {
            TrackAsk::AddChange => self.director_light_change(),
            TrackAsk::TakeMine => {
                let Some(stage) = self.placed_on() else { return };
                let own = &self.snapshots.ui.placed;
                let lights = &mut self.director.d.track.lights;
                // (when there is no room for all, the nearest that shine first)
                lights.take(&own.picture(&stage));
                lights.take(&own.here(&stage).copied().collect::<Vec<_>>());
            }
            TrackAsk::Unset(slot, side) => {
                if let Some(i) = self.director.d.light_change() {
                    self.director.d.track.lights.unset(i, slot, side);
                }
            }
        }
    }

    /// "Light change" of the Director: one at the playhead, or the one there,
    /// selected and open in the Studio lights window. The first time, the
    /// track takes copies of the lights around.
    pub(super) fn director_light_change(&mut self) {
        let Some(stage) = self.placed_on().filter(|_| !self.director_restricted()) else {
            return;
        };
        let around = self.snapshots.ui.placed.picture(&stage);
        let d = &mut self.director.d;
        let Some(i) = d.add_light_change(&around) else {
            return;
        };
        let lights = &d.track.lights;
        log::info!(
            "director: light change {i} at {:.1} s, {} lights in the track",
            d.time,
            lights.lights().len()
        );
        // (one is open there from the first change on, to be set)
        if self.director.light_open.is_none() {
            self.director.light_open = lights.lights().first().map(|l| l.slot);
        }
        self.director_show_lights();
    }

    /// The Studio lights window, before the others.
    pub(super) fn director_show_lights(&mut self) {
        crate::ui::widgets::show_floater(&self.egui_ctx, WINDOW, &mut self.panels.studio_lights);
    }

    /// What the lens makes of the points of a bokeh light now.
    fn placed_lens(&self) -> Lens {
        if self.world.photo_isolation.empty_background() {
            Lens::CutOut
        } else if self.lens_draws_discs() {
            Lens::Discs
        } else if !self.viewfinder_on() || self.pano_open() {
            // (a 360° picture has no depth of field)
            Lens::Away
        } else if self.settings.snapshot.dof.enabled {
            Lens::Plain
        } else {
            Lens::Off
        }
    }

    /// The texture of the spot that the light panel shows, and its name.
    pub(super) fn placed_texture_shown(&self) -> Option<ShownTexture> {
        let stage = self.placed_on()?;
        let placed = &self.snapshots.ui.placed;
        let light = placed.here(&stage).find(|l| placed.selected == Some(l.slot))?;
        let texture = light.texture.filter(|_| light.kind == Kind::Spot)?;
        let asset = texture_now(&self.world, texture)?;
        let name = match texture {
            LightTexture::Item(item) => self.world.inventory.items.get(&item).map(|i| i.name.clone()),
            LightTexture::Local(id) => self.world.local_assets.get(&id).map(|(name, _)| name.clone()),
            LightTexture::Gobo(gobo) => Some(gobo.name().to_owned()),
        };
        Some(ShownTexture {
            asset,
            name: name.unwrap_or_default(),
        })
    }

    /// The picker of a spot's texture, over the viewfinder, the Avatar Studio
    /// or the world.
    pub(super) fn placed_texture_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let page = self.placed_editing();
        let ui = &mut self.snapshots.ui;
        ui.placed_texture
            .show(ctx, p, &mut self.world, &self.ui_images, &mut ui.placed, page);
    }

    /// The window of the lights in the world or in the Avatar Studio, their
    /// handles over the stage and the choice of a texture. In the photo mode,
    /// the viewfinder has all three.
    pub(super) fn studio_lights(&mut self, ctx: &egui::Context, projector: &Projector) {
        let track = self.placed_on_track();
        let asked = self.placed_desk(|app| app.studio_lights_on(ctx, projector, track));
        if let Some(ask) = asked {
            self.placed_track_ask(ask);
        }
    }

    /// The same, on the lights that are laid there: the `track`'s, or the
    /// user's own.
    fn studio_lights_on(&mut self, ctx: &egui::Context, projector: &Projector, track: Option<OnTrack>) -> Option<TrackAsk> {
        let mut asked_of_track = None;
        let p = self.palette;
        self.placed_handles(ctx, &p, projector);
        // a press that came with the pointer, before a frame had the handle
        // under it, was taken for the stage's too: it moves the light alone
        if self.snapshots.placed_gizmo.dragging() {
            self.avatar_studio.rotating = false;
        }
        if self.placed_page()
            && let Some(view) = self.placed_view()
        {
            let view = PlacedView { track, ..view };
            let shown = self.placed_texture_shown();
            let ui = &mut self.snapshots.ui;
            let mut textures = Textures {
                shown: shown.as_ref(),
                images: &self.ui_images,
                pick: &mut ui.placed_texture,
            };
            let asked = window(ctx, &p, &mut self.panels.studio_lights, &mut ui.placed, &view, &mut textures);
            if asked.settings {
                self.light_settings();
            }
            asked_of_track = asked.track;
        }
        self.placed_texture_window(ctx, &p);
        asked_of_track
    }

    /// The settings of the lights and of their shadows, asked for from the
    /// page: Preferences' own page. Over the photo mode, which shows no
    /// Preferences, Phototools', whose Light tab has the same rows. Open
    /// already, behind another window, it comes to the front.
    pub(super) fn light_settings(&mut self) {
        if self.photo_full_frame() {
            self.phototools_ui.show_light();
            crate::ui::widgets::show_floater(&self.egui_ctx, crate::ui::phototools::WINDOW, &mut self.panels.phototools);
        } else {
            self.options_ui.open_lights();
            crate::ui::widgets::show_floater(&self.egui_ctx, crate::ui::options::WINDOW, &mut self.panels.settings);
        }
    }

    /// The studio lights over the scene while their page is open: a bulb, or
    /// the mark of a cloud, where each one in view stands, and the build
    /// tools' move handles on the one the panel shows. Drawn with the
    /// viewfinder, the Avatar Studio's bar or the world's windows, so in no
    /// photo.
    /// The Poser's handles come first while it poses.
    pub(super) fn placed_handles(&mut self, ctx: &egui::Context, p: &Palette, projector: &Projector) {
        let posing = self.ik_editor.open && self.ik_editor.posing();
        let page = self.placed_editing() && !posing;
        let Some(stage) = self.placed_on().filter(|_| page) else {
            self.snapshots.placed_gizmo.cancel();
            self.snapshots.placed_from = None;
            return;
        };
        let snapshots = &mut self.snapshots;
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("vf_placed_lights")));
        for l in snapshots.ui.placed.here(&stage) {
            let place = stage.space(l.stays).map(|space| space.render(l.position));
            if let Some((at, _)) = place.and_then(|place| projector.project(place)) {
                let glyph = egui::Rect::from_center_size(at, egui::Vec2::splat(18.0));
                let tint = if l.on { p.ink } else { p.muted };
                let mark = if l.kind == Kind::Bokeh { "circles-filled" } else { "bulb-filled" };
                crate::ui::viewfinder::icon(&painter, mark, glyph.translate(egui::vec2(0.0, 1.0)), p.navy);
                crate::ui::viewfinder::icon(&painter, mark, glyph, tint);
            }
        }
        let light = snapshots.ui.placed.current().filter(|l| stage.has(l));
        let Some((light, space)) = light.and_then(|l| stage.space(l.stays).map(|space| (l, space))) else {
            snapshots.placed_gizmo.cancel();
            snapshots.placed_from = None;
            return;
        };
        let position = space.render(light.position);
        // none for a light at the camera or behind it: the sliders move it.
        // A drag that took it there ends: kept, it would go on from the
        // pointer once the light is in view again, and Escape would undo
        // what the sliders did since
        let Some(geometry) = Geometry::new(projector, position, Quat::IDENTITY, Tool::Move) else {
            snapshots.placed_gizmo.cancel();
            snapshots.placed_from = None;
            return;
        };
        // (a new one is before the camera, on the way to its subject: of the
        // usual size, they would seem to be on the subject)
        let geometry = geometry.larger_before(space.render(light.target), HANDLES_LARGER);
        let pose = Pose {
            position,
            rotation: Quat::IDENTITY,
        };
        let (owns, change) = snapshots.placed_gizmo.show(ctx, p, geometry, pose, true, DEFAULT_SENSITIVITY);
        if !snapshots.placed_gizmo.dragging() {
            snapshots.placed_from = None;
        } else if snapshots.placed_from.is_none() {
            snapshots.placed_from = Some((light.slot, light.position));
        }
        if let Some((moved, _)) = change {
            light.move_to(space.store(moved.position));
        }
        // the press is the handles', not the autofocus's nor a walk
        // (as `ui::director_drag::key_gizmo`)
        if owns && let Some(at) = ctx.input(|i| i.pointer.hover_pos()) {
            let id = egui::Id::unique(HANDLES);
            crate::ui::widgets::solid_background(ctx, id);
            egui::Area::new(id)
                .order(egui::Order::Background)
                .pivot(egui::Align2::CENTER_CENTER)
                .fixed_pos(at)
                .constrain(false)
                .show(ctx, |ui| {
                    ui.allocate_response(egui::Vec2::splat(24.0), egui::Sense::click_and_drag())
                });
        }
    }

    /// Escape while a handle is held: the light goes back where it was, the
    /// photo mode stays. True when taken.
    pub(super) fn placed_escape(&mut self) -> bool {
        self.placed_desk(|app| {
            let Some((slot, from)) = app.snapshots.placed_from.take() else {
                return false;
            };
            app.snapshots.placed_gizmo.cancel();
            if let Some(light) = app.snapshots.ui.placed.light_mut(slot) {
                light.position = from;
            }
            true
        })
    }

    /// Every frame, before the renderer's settings: how many spots and
    /// softboxes ask for a shadow map, the reflections drawn again once a
    /// light goes out, or the world's do or come back (a probe keeps the
    /// light it was captured in until its next turn), and the lights kept
    /// saved once they changed.
    pub(super) fn placed_update(&mut self) {
        self.placed_demo();
        self.placed_same_desk();
        // (a slider or a handle held changes them at every frame)
        if !self.egui_ctx.input(|i| i.pointer.any_down()) {
            let s = &mut self.snapshots;
            s.placed_kept.save(&mut s.ui.placed);
        }
        // closed with a handle held: Escape has nothing to put back. Nor may
        // a drag go on into another region: it counts in the metres of the
        // one it began in
        let crossed = self
            .world
            .main_origin()
            .is_some_and(|origin| self.snapshots.vf.follow_origin(origin));
        let page = self.placed_page();
        if crossed || !page {
            self.snapshots.placed_gizmo.cancel();
            self.snapshots.placed_from = None;
        }
        if !page {
            self.snapshots.ui.placed_texture.close();
        }
        let lights = self.placed_frame_lights(0);
        let beams = lights.iter().filter(|l| l.light.projector.is_some()).count();
        // (a light kept on in the world asks for no more than Preferences give)
        self.snapshots.ui.light.placed_spots = if self.placed_staged() { beams as u8 } else { 0 };
        // (the Avatar Studio draws no probe: none holds the light of its
        // stage, and those of the world wait for it to close)
        if self.avatar_studio.active {
            return;
        }
        let lit = lights.iter().map(|l| l.light.source_id).collect();
        let before = std::mem::take(&mut self.snapshots.placed_lit);
        let (lit, went_out) = lit_since(before, lit, |id| self.placed_left_behind(id));
        self.snapshots.placed_lit = lit;
        let only = self.placed_only();
        let switched = std::mem::replace(&mut self.snapshots.world_out, only) != only;
        if went_out || switched {
            self.probes.refresh();
        }
    }

    /// The light of the frame's `source_id` is still on, in another place: the
    /// camera went away from it, or eight nearer ones shine. The probes near
    /// it hold the light it still gives there. (Made a cloud, it gives none.)
    fn placed_left_behind(&self, source_id: u32) -> bool {
        let kept_only = match self.placed_shine() {
            Some(Shine::All) => false,
            Some(Shine::Kept) => true,
            // (a film shows no others, near or far)
            Some(Shine::Track) | None => return false,
        };
        let lights = self.snapshots.ui.placed.lights.iter();
        let mut same = lights.filter(|l| l.stays != Stays::Studio && l.source_id() == source_id);
        same.any(|l| l.gives_light() && (l.keep || !kept_only))
    }

    /// `AURORA_DEMO_PLACED_LIGHTS=<scenario>[:<word>…]`, in the world or with
    /// the viewfinder open (`AURORA_DEMO_SNAPSHOT=viewfinder`), at frame 605, or
    /// in the Avatar Studio (`AURORA_DEMO_AVATAR_STUDIO`), at frame 720, a
    /// front light on our avatar (`bulb`, `spot`, `angled`, `softbox`), a
    /// softbox far from it over a wide floor (`softbox-far`), bokeh lights behind
    /// it (`bokeh`, `bokeh-warm`, `bokeh-colors`, `bokeh-plain`, `bokeh-most`), a spot through a
    /// texture (`texture`, `texture-turned`: turned and a little blurred,
    /// `texture-blurred`: as blurred as it gets) or a gobo of the viewer
    /// (`gobo`: the window, `gobo-<name>`: another, `gobo-dappled-leaves`),
    /// four lights (`four`: two
    /// spots and two bulbs, `spots`: spots alone), eight spots, the most
    /// lights there can be (`eight`), or as many softboxes (`softboxes`), one
    /// as "Add light" gives it (`new`, `new-<metres>` with the camera that far
    /// from our avatar), or no
    /// light (`none`); `panel` opens
    /// their page of the light panel or their window, `settings` the light
    /// settings from there at 780, `folded` with
    /// every row closed, `picker` the choice of the first one's texture too,
    /// `only` with "Only studio lights" on; `kept` keeps them on, `follow` does
    /// too and has them stay with our avatar. With
    /// `AURORA_DEMO_CAMERA_PRESETS=save-apply` (or `save-object`), the presets
    /// saved at 610 keep them, they are taken away at 650 and the preset
    /// applied at 660 brings them back: the log gives where they are at 605 and
    /// 700. At 780 they are aimed at the subject: with
    /// `viewfinder-point-focus`, the point in focus.
    fn placed_demo(&mut self) {
        let studio = self.avatar_studio.active;
        // (the Studio opens at 640: its lights once it is uncovered)
        let add_at = if std::env::var_os("AURORA_DEMO_AVATAR_STUDIO").is_some() {
            720
        } else {
            605
        };
        // (the camera has the time to get there)
        let camera_at = add_at - 60;
        let now = self.frame_count == add_at || self.frame_count == camera_at || matches!(self.frame_count, 650 | 700 | 780);
        if !self.demo || !now || add_at == 720 && !(self.viewfinder_on() || studio) {
            return;
        }
        let Ok(asked) = std::env::var("AURORA_DEMO_PLACED_LIGHTS") else {
            return;
        };
        match self.frame_count {
            frame if frame == camera_at => {
                let away = asked
                    .strip_prefix("new-")
                    .and_then(|rest| rest.split(':').next()?.parse::<f32>().ok());
                let Some(away) = away.filter(|away| *away > 0.0) else {
                    return;
                };
                self.camera.demo_orbit(0.6, 0.15, Some(away), &self.settings.camera);
                // (the Avatar Studio has a camera of its own, moved by steps
                // of its wheel: `AvatarStudio::zoom`)
                if let Some(view) = self.studio_view(1.0) {
                    self.avatar_studio.zoom((view.eye.distance(view.target) / away).ln() / 0.15);
                }
                return;
            }
            650 if std::env::var_os("AURORA_DEMO_CAMERA_PRESETS").is_some() => self.placed_reset(),
            frame if frame == add_at => self.placed_demo_add(&asked),
            // "Aim at subject", once the `focus` of frame 700 has locked
            780 if let Some(view) = self.placed_view() => {
                for l in &mut self.snapshots.ui.placed.lights {
                    if let Some(space) = view.stage.space(l.stays) {
                        l.aim_at(space.store(view.subject));
                    }
                }
                // (the page has been on screen for a while, as at a click)
                if asked.split(':').skip(1).any(|word| word == "settings") {
                    self.light_settings();
                }
            }
            _ => {}
        }
        let places: Vec<_> = self
            .snapshots
            .ui
            .placed
            .lights
            .iter()
            .map(|l| (l.slot, l.stays, l.keep, l.position, l.target, l.texture))
            .collect();
        let only = self.snapshots.ui.placed.only;
        log::info!("studio lights demo: frame {}, only {only}, {places:.2?}", self.frame_count);
    }

    /// The lights `asked` for, added (`placed_demo`).
    fn placed_demo_add(&mut self, asked: &str) {
        let (scenario, words) = asked.split_once(':').unwrap_or((asked, ""));
        let said = |word: &str| words.split(':').any(|w| w == word);
        let (picker, folded, only) = (said("picker"), said("folded"), said("only"));
        let follow = said("follow");
        let keep = follow || said("kept");
        let panel = picker || folded || only || said("settings") || said("panel");
        let front = PlacedLight {
            brightness: 0.8,
            ..Default::default()
        };
        let spot = PlacedLight {
            kind: Kind::Spot,
            brightness: 1.0,
            beam: 40.0,
            ..front
        };
        let softbox = PlacedLight {
            kind: Kind::Softbox,
            brightness: 1.0,
            ..front
        };
        let cloud = PlacedLight {
            kind: Kind::Bokeh,
            ..Default::default()
        };
        let warm = |mix: f32| PlacedLight {
            tint: Tint::Kelvin(3000.0),
            cloud: Cloud { mix, ..cloud.cloud },
            ..cloud
        };
        // on the avatar and the wall behind it (demo.rs)
        let textured = PlacedLight {
            beam: 60.0,
            texture: Some(LightTexture::Item(crate::demo::light_texture::WINDOW_ITEM)),
            ..spot
        };
        let gobo = scenario.strip_prefix("gobo").and_then(|name| {
            let name = if name.is_empty() {
                "window".to_owned()
            } else {
                name.replace('-', "")
            };
            let mut all = gobos::SETS.iter().flat_map(|set| set.gobos);
            all.find(|gobo| format!("{gobo:?}").eq_ignore_ascii_case(&name)).copied()
        });
        let new = scenario == "new" || scenario.starts_with("new-");
        let set: &[(PlacedLight, [f32; 3])] = &match scenario {
            "none" => Vec::new(),
            _ if new => Vec::new(),
            "bulb" => vec![(front, [25.0, 15.0, 2.5])],
            "spot" => vec![(spot, [40.0, 25.0, 3.0])],
            "softbox" => vec![(softbox, [40.0, 25.0, 3.0])],
            // behind our avatar, as "Bokeh" makes one of a new light: then a
            // warm one, of colours about its own, of all, or of that one alone
            "bokeh" => vec![(cloud, [180.0, 4.0, 6.0])],
            "bokeh-warm" => vec![(warm(0.3), [180.0, 4.0, 6.0])],
            "bokeh-colors" => vec![(warm(1.0), [180.0, 4.0, 6.0])],
            "bokeh-plain" => vec![(warm(0.0), [180.0, 4.0, 6.0])],
            // the most there can be: eight clouds of all their points
            "bokeh-most" => (0..8u8)
                .map(|i| {
                    let i = f32::from(i);
                    let light = PlacedLight {
                        tint: Tint::Kelvin(2500.0 + 900.0 * i),
                        cloud: Cloud { count: 150, ..cloud.cloud },
                        ..cloud
                    };
                    (light, [150.0 + 8.0 * i, 6.0, 5.0 + i])
                })
                .collect(),
            // as far as it reaches, for a wide floor under it
            "softbox-far" => vec![(
                PlacedLight {
                    brightness: 2.0,
                    reach: 20.0,
                    ..softbox
                },
                [40.0, 45.0, 12.0],
            )],
            "angled" => vec![(
                PlacedLight {
                    tilt: -20.0,
                    turn: 25.0,
                    ..spot
                },
                [40.0, 25.0, 3.0],
            )],
            "texture" => vec![(textured, [25.0, 10.0, 3.0])],
            _ if let Some(gobo) = gobo => vec![(
                PlacedLight {
                    beam: 45.0,
                    texture: Some(LightTexture::Gobo(gobo)),
                    ..textured
                },
                [25.0, 10.0, 3.0],
            )],
            "texture-turned" => vec![(
                PlacedLight {
                    roll: 30.0,
                    blur: 0.4,
                    ..textured
                },
                [25.0, 10.0, 3.0],
            )],
            "texture-blurred" => vec![(PlacedLight { blur: 1.0, ..textured }, [25.0, 10.0, 3.0])],
            "spots" => [40.0, -50.0, 155.0, -130.0].map(|around| (spot, [around, 25.0, 3.0])).to_vec(),
            "four" => vec![
                (spot, [40.0, 25.0, 3.0]),
                (
                    PlacedLight {
                        brightness: 0.2,
                        tint: Tint::Kelvin(3200.0),
                        ..front
                    },
                    [-50.0, 5.0, 3.0],
                ),
                (
                    PlacedLight {
                        tint: Tint::Kelvin(9000.0),
                        ..spot
                    },
                    [155.0, 30.0, 3.0],
                ),
                (
                    PlacedLight {
                        tint: Tint::Rgb([150, 60, 255]),
                        ..front
                    },
                    [-130.0, -10.0, 2.0],
                ),
            ],
            // a ring of weak spots, from warm to cool, each with its shadow;
            // or of softboxes, the most that studio lights can cost
            "eight" | "softboxes" => (0..8u8)
                .map(|i| {
                    let i = f32::from(i);
                    let light = PlacedLight {
                        brightness: 0.35,
                        tint: Tint::Kelvin(2500.0 + 900.0 * i),
                        ..if scenario == "eight" { spot } else { softbox }
                    };
                    (light, [22.5 + 45.0 * i, 30.0, 3.0])
                })
                .collect(),
            _ => {
                log::warn!(
                    "AURORA_DEMO_PLACED_LIGHTS={asked}: expected none, new, new-<metres>, bulb, spot, angled, softbox, softbox-far, bokeh, bokeh-warm, bokeh-colors, bokeh-plain, bokeh-most, texture, texture-turned, texture-blurred, gobo, gobo-<name>, four, spots, eight or softboxes, then :panel, :settings, :folded, :picker, :only, :kept or :follow"
                );
                return;
            }
        };
        let Some(view) = self.placed_view() else {
            return;
        };
        if self.viewfinder_on() {
            self.snapshots.vf.light |= panel;
            self.snapshots.vf.studio |= panel;
        } else {
            self.panels.studio_lights |= panel;
        }
        crate::demo::light_texture::seed(&mut self.world.inventory, self.world.agent_id);
        let placed = &mut self.snapshots.ui.placed;
        for &(like, [around, height, distance]) in set {
            if placed.add(&view.stage, view.eye, view.subject).is_some()
                && let Some(light) = placed.current()
                && let Some(space) = view.stage.space(light.stays)
            {
                *light = PlacedLight {
                    slot: light.slot,
                    id: light.id,
                    stays: light.stays,
                    position: light.position,
                    target: light.target,
                    keep,
                    ..like
                };
                light.set_orbit(Orbit { around, height, distance }, space.store(view.eye));
                let slot = light.slot;
                if follow {
                    placed.stay(&view.stage, slot, Stays::Avatar);
                }
            }
        }
        if new
            && placed.add(&view.stage, view.eye, view.subject).is_some()
            && let Some(light) = placed.current()
        {
            light.keep = keep;
            log::info!("studio lights demo: a new light, reach {:.2} m", light.reach);
            let slot = light.slot;
            if follow {
                placed.stay(&view.stage, slot, Stays::Avatar);
            }
        }
        placed.only = only;
        log::info!("studio lights demo: {} placed", placed.lights.len());
        if folded {
            placed.selected = None;
        }
        if picker {
            placed.selected = Some(0);
            let shown = self.placed_texture_shown().map(|t| t.asset);
            let ui = &mut self.snapshots.ui;
            if let Some(light) = ui.placed.lights.first() {
                ui.placed_texture.demo_open(light, shown);
            }
        }
    }

    /// The studio lights that shine here, the spots and the softboxes through
    /// the image in slot `beam`, or a spot through its texture; none while
    /// they are out.
    fn placed_frame_lights(&self, beam: u32) -> Vec<FrameLight> {
        let (Some(shine), Some(stage)) = (self.placed_shine(), self.placed_on()) else {
            return Vec::new();
        };
        let placed = &self.snapshots.ui.placed;
        let texture = |texture| texture_now(&self.world, texture);
        let mut lights = match shine {
            Shine::Track => {
                let d = &self.director.d;
                d.track.lights.frame_lights(d.light_moment(), &stage, beam, &texture)
            }
            Shine::All | Shine::Kept => placed.frame_lights(&stage, beam, shine == Shine::Kept, &texture),
        };
        if !self.placed_soft() {
            lights.iter_mut().filter_map(|l| l.light.projector.as_mut()).for_each(harden);
        }
        lights
    }

    /// The points of the bokeh lights that shine here. None in a picture of its
    /// subject alone, cut out: they are a part of what is behind it.
    pub(super) fn placed_glows(&self) -> Vec<Glow> {
        if self.world.photo_isolation.empty_background() {
            return Vec::new();
        }
        match (self.placed_shine(), self.placed_on()) {
            (Some(Shine::Track), Some(stage)) => {
                let d = &self.director.d;
                d.track.lights.glows(d.light_moment(), &stage)
            }
            (Some(shine), Some(stage)) => self.snapshots.ui.placed.glows(&stage, shine == Shine::Kept),
            _ => Vec::new(),
        }
    }

    /// The frame's studio lights (the beam's image is made with the first
    /// spot or softbox).
    pub(super) fn placed_lights_frame(&mut self, renderer: &mut Renderer) -> Vec<FrameLight> {
        let lights = self.placed_frame_lights(0);
        if lights.iter().all(|l| l.light.projector.is_none()) {
            return lights;
        }
        let beam = self.scene.light_beam.slot(renderer);
        self.placed_frame_lights(beam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light kept on shines at any time, films included; another one while
    /// its page may be open, and never in a film.
    #[test]
    fn a_film_has_the_lights_kept_on_alone() {
        assert_eq!(shine(true, false, false), Shine::All);
        for (open, directed) in [(false, false), (false, true), (true, true)] {
            assert_eq!(shine(open, directed, false), Shine::Kept, "open {open}, directed {directed}");
        }
    }

    /// The table "What is seen" of the design (AV-5522).
    #[test]
    fn which_lights_shine() {
        #[derive(Clone, Copy)]
        struct Seen {
            director: bool,
            has_lights: bool,
            studio: bool,
            photo: bool,
            window: bool,
            directed: bool,
            restricted: bool,
        }
        const REST: Seen = Seen {
            director: true,
            has_lights: true,
            studio: false,
            photo: false,
            window: false,
            directed: false,
            restricted: false,
        };
        let shines = |s: Seen| {
            let track = track_shines(s.director, s.restricted, s.has_lights, s.studio, s.photo, s.directed);
            shine(s.studio || s.photo || s.window, s.directed, track)
        };
        let window = Seen { window: true, ..REST };
        let playing = Seen { directed: true, ..REST };
        // the Director open on a track with light changes: the film's lights,
        // at rest, their window open or not, playing or filmed
        for seen in [REST, window, playing] {
            assert_eq!(shines(seen), Shine::Track);
        }
        // a film goes on behind the photo mode
        let filmed = Seen {
            photo: true,
            directed: true,
            ..REST
        };
        assert_eq!(shines(filmed), Shine::Track);
        // a picture is made with one's own
        for (studio, photo) in [(true, false), (false, true)] {
            assert_eq!(shines(Seen { studio, photo, ..REST }), Shine::All);
        }
        // a track without light changes, a montage's shot too: as before
        let none = Seen { has_lights: false, ..REST };
        assert_eq!(shines(none), Shine::Kept);
        for (window, directed, expected) in [(true, false, Shine::All), (true, true, Shine::Kept), (false, true, Shine::Kept)] {
            let seen = Seen {
                has_lights: false,
                window,
                directed,
                ..REST
            };
            assert_eq!(shines(seen), expected);
        }
        // the Director closed, or kept from the view by RLVa: one's own
        let closed = Seen { director: false, ..REST };
        let restricted = Seen {
            restricted: true,
            ..window
        };
        assert_eq!((shines(closed), shines(restricted)), (Shine::Kept, Shine::All));
    }

    /// From one's own lights to the track's, from a change to another and back.
    #[test]
    fn a_drag_ends_when_the_desk_changes() {
        let mut desk = None;
        for (now, same) in [
            (None, true),
            (Some(None), false),
            (Some(Some(1)), false),
            (Some(Some(1)), true),
            (Some(Some(2)), false),
            (Some(None), false),
            (None, false),
            (None, true),
        ] {
            assert_eq!(same_desk(&mut desk, now), same, "{now:?}");
        }
    }

    /// A light left on in another place is no change to the reflections, and
    /// one when it is turned off from afar.
    #[test]
    fn a_light_left_on_elsewhere_goes_out_when_it_is_turned_off() {
        let (lit, out) = lit_since(vec![], vec![1, 2], |_| false);
        assert_eq!((lit.clone(), out), (vec![1, 2], false));
        let (lit, out) = lit_since(lit, vec![1], |id| id == 2);
        assert_eq!((lit.clone(), out), (vec![1, 2], false), "the camera went away from it");
        let (lit, out) = lit_since(lit, vec![1], |id| id == 2);
        assert_eq!((lit.clone(), out), (vec![1, 2], false), "once, not at every frame");
        let (lit, out) = lit_since(lit, vec![1], |_| false);
        assert_eq!((lit.clone(), out), (vec![1], true), "turned off");
        assert_eq!(lit_since(lit, vec![1], |_| false), (vec![1], false));
    }

    /// An image of this PC lights the scene while it is on the list, and a
    /// local material never does.
    #[test]
    fn a_local_image_is_projected_while_it_is_there() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(3);
        assert_eq!(texture_now(&world, LightTexture::Local(id)), None);
        world.local_assets.insert(id, ("window.png".into(), false));
        assert_eq!(texture_now(&world, LightTexture::Local(id)), Some(id));
        assert_eq!(texture_now(&world, LightTexture::Item(id)), None, "no item of the inventory");
        world.local_assets.insert(id, ("glass".into(), true));
        assert_eq!(texture_now(&world, LightTexture::Local(id)), None);
    }
}
