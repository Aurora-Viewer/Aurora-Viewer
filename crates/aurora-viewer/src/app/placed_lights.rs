//! The studio lights in the app (`snapshot::placed_lights`): when they shine
//! and the frame's lights they give.
//!
//! They shine while the viewfinder is open, and in the Avatar Studio, which
//! has a set of its own, all the time it is: closing them puts them out,
//! opening them again brings them back, and the logout ends them.
//! RLVa's @setenv and @setsphere put them out too: they own the scene's
//! light, and a lamp of one's own would light an imposed darkness.
//! "Only studio lights" holds then and there too, no longer: the lamps of
//! the place are back as soon as the studio lights would be out.

use super::App;
use crate::ik_edit::gizmo::{DEFAULT_SENSITIVITY, Geometry, Pose, Tool};
use crate::snapshot::gobos;
use crate::snapshot::placed_lights::{FrameLight, Kind, LightTexture, Orbit, PlacedLight, Space, Tint};
use crate::theme::Palette;
use crate::ui::hud::Projector;
use crate::ui::viewfinder::placed_lights::{PlacedView, ShownTexture, Textures, window};
use crate::world::World;
use crate::world::inventory::actions;
use aurora_render::Renderer;
use glam::{Quat, Vec3};
use std::time::Instant;
use uuid::Uuid;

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

impl App {
    /// RLVa holds the scene's light: no studio light.
    pub(super) fn placed_locked(&self) -> bool {
        self.world.rlva.has("setenv") || self.world.rlva.has("setsphere")
    }

    /// The studio lights shine: those of the stage on screen. Not in the
    /// Director's track and films.
    fn placed_shine(&self) -> bool {
        let open = self.viewfinder_on() || self.avatar_studio.active;
        let directed = self.director_playing() || self.director_filming();
        open && self.in_world() && !directed && !self.placed_locked()
    }

    /// "Only studio lights" holds: the world's lights, prims' and worn, are
    /// left out of the frame, with a studio light placed or without. In the
    /// Avatar Studio, the stage's own lamps and its daylight
    /// (`avatar_studio::sky`).
    pub(super) fn placed_only(&self) -> bool {
        self.snapshots.ui.placed.only && self.placed_shine()
    }

    /// Their page is shown: the photo mode's, or the Avatar Studio's window.
    fn placed_page(&self) -> bool {
        if self.viewfinder_on() {
            self.snapshots.vf.light && self.snapshots.vf.studio
        } else {
            self.avatar_studio.active && self.avatar_studio.lights
        }
    }

    /// None of the lights on screen is left, nor a handle held.
    pub(super) fn placed_reset(&mut self) {
        self.snapshots.ui.placed = Default::default();
        self.placed_let_go();
    }

    /// The logout: no light is left, in the world nor in the Avatar Studio.
    pub(super) fn placed_end_session(&mut self) {
        self.placed_reset();
        self.snapshots.ui.placed_away.clear();
    }

    /// The Avatar Studio opened or closed: the lights shown are its own, or
    /// the world's again.
    pub(super) fn placed_stage(&mut self) {
        let ui = &mut self.snapshots.ui;
        if ui.placed_away.show(self.avatar_studio.active, &mut ui.placed) {
            self.placed_let_go();
            // what was in focus stayed on the other stage: a light aimed at it
            // would miss this one
            self.snapshots.vf.subjects.clear();
            self.snapshots.vf.last_point = None;
        }
        self.scene.light_stage(self.avatar_studio.active);
    }

    /// The choice of a texture and the handles let go of their light.
    fn placed_let_go(&mut self) {
        self.snapshots.ui.placed_texture.close();
        self.snapshots.placed_gizmo.cancel();
        self.snapshots.placed_from = None;
    }

    /// What the positions of the lights on screen are measured in.
    pub(super) fn placed_space(&self) -> Option<Space> {
        let origin = self.world.main_origin()?;
        Some(match self.studio_view(1.0) {
            Some(view) => Space::Podium {
                origin,
                floor: view.floor,
                facing: self.avatar_studio.facing,
            },
            None => Space::World { origin },
        })
    }

    /// What a light is aimed at: the avatar or the point in focus (the first
    /// of a group), else our avatar's head, else what the camera looks at.
    /// In the Avatar Studio outside its photo mode nothing is in focus.
    fn placed_subject(&self) -> Vec3 {
        let now = Instant::now();
        let stage = self.studio_view(1.0);
        let head = || {
            let (world, id) = (&self.world, &self.world.agent_id);
            // (on the stage, as its Hover menu lifts it)
            let shown = stage.and_then(|_| self.scene.joint_world(world, id, "mHead", now));
            shown.or_else(|| self.scene.head_world(world, id, now))
        };
        if let Some(view) = stage.filter(|_| !self.viewfinder_on()) {
            return head().unwrap_or(view.target);
        }
        let v = &self.snapshots.vf;
        // (not a point left behind by a teleport, of a group or not: the
        // light would shine out of sight)
        let near = |p: &Vec3| p.distance(self.camera.position) < self.settings.draw_distance;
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
        let space = self.placed_space().filter(|_| self.in_world())?;
        let eye = self.studio_view(1.0).map_or(self.camera.position, |v| v.eye);
        Some(PlacedView {
            eye: space.store(eye),
            subject: space.store(self.placed_subject()),
            locked: self.placed_locked(),
            shadows: self.photo_shadow_quality() > 0,
            world_out: !self.avatar_studio.active && self.placed_only(),
            stage: self.avatar_studio.active,
            photo: self.viewfinder_on(),
        })
    }

    /// The texture of the spot that the light panel shows, and its name.
    pub(super) fn placed_texture_shown(&self) -> Option<ShownTexture> {
        let placed = &self.snapshots.ui.placed;
        let light = placed.lights.iter().find(|l| placed.selected == Some(l.slot))?;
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

    /// The picker of a spot's texture, over the viewfinder or the Avatar
    /// Studio.
    pub(super) fn placed_texture_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let page = self.placed_page() && self.placed_shine();
        let ui = &mut self.snapshots.ui;
        ui.placed_texture
            .show(ctx, p, &mut self.world, &self.ui_images, &mut ui.placed, page);
    }

    /// The Avatar Studio's window of its lights, their handles over the stage
    /// and the choice of a texture. In its photo mode, the viewfinder has all
    /// three.
    pub(super) fn studio_lights(&mut self, ctx: &egui::Context, projector: &Projector) {
        let p = self.palette;
        self.placed_handles(ctx, &p, projector);
        // a press that came with the pointer, before a frame had the handle
        // under it, was taken for the stage's too: it moves the light alone
        if self.snapshots.placed_gizmo.dragging() {
            self.avatar_studio.rotating = false;
        }
        if let Some(view) = self.placed_view().filter(|_| self.avatar_studio.lights) {
            let shown = self.placed_texture_shown();
            let ui = &mut self.snapshots.ui;
            let mut textures = Textures {
                shown: shown.as_ref(),
                images: &self.ui_images,
                pick: &mut ui.placed_texture,
            };
            window(ctx, &p, &mut self.avatar_studio.lights, &mut ui.placed, &view, &mut textures);
        }
        self.placed_texture_window(ctx, &p);
    }

    /// The studio lights over the scene while their page is open: a bulb
    /// where each one in view stands, and the build tools' move handles on
    /// the one the panel shows. Drawn with the viewfinder or the Avatar
    /// Studio's bar, so in no photo.
    /// The Poser's handles come first while it poses.
    pub(super) fn placed_handles(&mut self, ctx: &egui::Context, p: &Palette, projector: &Projector) {
        let posing = self.ik_editor.open && self.ik_editor.posing();
        let page = self.placed_page() && self.placed_shine() && !posing;
        let Some(space) = self.placed_space().filter(|_| page) else {
            self.snapshots.placed_gizmo.cancel();
            self.snapshots.placed_from = None;
            return;
        };
        let snapshots = &mut self.snapshots;
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("vf_placed_lights")));
        for l in &snapshots.ui.placed.lights {
            if let Some((at, _)) = projector.project(space.render(l.position)) {
                let glyph = egui::Rect::from_center_size(at, egui::Vec2::splat(18.0));
                let tint = if l.on { p.ink } else { p.muted };
                crate::ui::viewfinder::icon(&painter, "bulb-filled", glyph.translate(egui::vec2(0.0, 1.0)), p.navy);
                crate::ui::viewfinder::icon(&painter, "bulb-filled", glyph, tint);
            }
        }
        let Some(light) = snapshots.ui.placed.current() else {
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
            let id = egui::Id::unique("vf_placed_handles");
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
        let Some((slot, from)) = self.snapshots.placed_from.take() else {
            return false;
        };
        self.snapshots.placed_gizmo.cancel();
        if let Some(light) = self.snapshots.ui.placed.lights.iter_mut().find(|l| l.slot == slot) {
            light.position = from;
        }
        true
    }

    /// Every frame, before the renderer's settings: how many spots and
    /// softboxes ask for a shadow map, and the reflections drawn again once
    /// the lights go out, or the world's do or come back (a probe keeps the
    /// light it was captured in until its next turn).
    pub(super) fn placed_update(&mut self) {
        self.placed_demo();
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
        // (the Avatar Studio draws no probe: none holds the light of its stage)
        let world = !self.avatar_studio.active;
        let lit = world && !lights.is_empty();
        self.snapshots.ui.light.placed_spots = lights.iter().filter(|l| l.light.projector.is_some()).count() as u8;
        let went_out = std::mem::replace(&mut self.snapshots.placed_lit, lit) && !lit;
        let only = world && self.placed_only();
        let switched = std::mem::replace(&mut self.snapshots.world_out, only) != only;
        if went_out || switched {
            self.probes.refresh();
        }
    }

    /// `AURORA_DEMO_PLACED_LIGHTS=<scenario>[:panel|:folded|:picker|:only]`, with the
    /// viewfinder open (`AURORA_DEMO_SNAPSHOT=viewfinder`), at frame 605, or in
    /// the Avatar Studio (`AURORA_DEMO_AVATAR_STUDIO`), at frame 720, a
    /// front light on our avatar (`bulb`, `spot`, `angled`, `softbox`), a
    /// softbox far from it over a wide floor (`softbox-far`), a spot through a
    /// texture (`texture`, `texture-turned`: turned and a little blurred,
    /// `texture-blurred`: as blurred as it gets) or a gobo of the viewer
    /// (`gobo`: the window, `gobo-<name>`: another, `gobo-dappled-leaves`),
    /// four lights (`four`: two
    /// spots and two bulbs, `spots`: spots alone), eight spots, the most
    /// lights there can be (`eight`), or no light (`none`); `panel` opens
    /// their page of the light panel or the Studio's window, `folded` with
    /// every row closed, `picker` the choice of the first one's texture too,
    /// `only` with "Only studio lights" on. With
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
        let now = self.frame_count == add_at || matches!(self.frame_count, 650 | 700 | 780);
        if !self.demo || !now || !(self.viewfinder_on() || studio) {
            return;
        }
        let Ok(asked) = std::env::var("AURORA_DEMO_PLACED_LIGHTS") else {
            return;
        };
        match self.frame_count {
            650 if std::env::var_os("AURORA_DEMO_CAMERA_PRESETS").is_some() => self.placed_reset(),
            frame if frame == add_at => self.placed_demo_add(&asked),
            // "Aim at subject", once the `focus` of frame 700 has locked
            780 if let Some(view) = self.placed_view() => {
                let lights = self.snapshots.ui.placed.lights.iter_mut();
                lights.for_each(|l| l.aim_at(view.subject));
            }
            _ => {}
        }
        let places: Vec<_> = self
            .snapshots
            .ui
            .placed
            .lights
            .iter()
            .map(|l| (l.slot, l.position, l.target, l.texture))
            .collect();
        let only = self.snapshots.ui.placed.only;
        log::info!("studio lights demo: frame {}, only {only}, {places:.2?}", self.frame_count);
    }

    /// The lights `asked` for, added (`placed_demo`).
    fn placed_demo_add(&mut self, asked: &str) {
        let (scenario, word) = asked.split_once(':').unwrap_or((asked, ""));
        let picker = word == "picker";
        let folded = word == "folded";
        let only = word == "only";
        let panel = picker || folded || only || word == "panel";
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
        let set: &[(PlacedLight, [f32; 3])] = &match scenario {
            "none" => Vec::new(),
            "bulb" => vec![(front, [25.0, 15.0, 2.5])],
            "spot" => vec![(spot, [40.0, 25.0, 3.0])],
            "softbox" => vec![(softbox, [40.0, 25.0, 3.0])],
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
            // a ring of weak spots, from warm to cool, each with its shadow
            "eight" => (0..8u8)
                .map(|i| {
                    let i = f32::from(i);
                    let light = PlacedLight {
                        brightness: 0.35,
                        tint: Tint::Kelvin(2500.0 + 900.0 * i),
                        ..spot
                    };
                    (light, [22.5 + 45.0 * i, 30.0, 3.0])
                })
                .collect(),
            _ => {
                log::warn!(
                    "AURORA_DEMO_PLACED_LIGHTS={asked}: expected none, bulb, spot, angled, softbox, softbox-far, texture, texture-turned, texture-blurred, gobo, gobo-<name>, four, spots or eight, then :panel, :folded, :picker or :only"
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
            self.avatar_studio.lights |= panel;
        }
        crate::demo::light_texture::seed(&mut self.world.inventory, self.world.agent_id);
        let placed = &mut self.snapshots.ui.placed;
        for &(like, [around, height, distance]) in set {
            if placed.add(view.eye, view.subject).is_some()
                && let Some(light) = placed.current()
            {
                let PlacedLight {
                    slot, position, target, ..
                } = *light;
                *light = PlacedLight {
                    slot,
                    position,
                    target,
                    ..like
                };
                light.set_orbit(Orbit { around, height, distance }, view.eye);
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
        let Some(space) = self.placed_space().filter(|_| self.placed_shine()) else {
            return Vec::new();
        };
        // (the Avatar Studio's are all on its stage, wherever the world's
        // camera was left)
        let (eye, range) = match space {
            Space::World { .. } => (self.camera.position, self.settings.draw_distance),
            Space::Podium { floor, .. } => (floor, f32::INFINITY),
        };
        let placed = &self.snapshots.ui.placed;
        placed.frame_lights(&space, beam, eye, range, &|texture| texture_now(&self.world, texture))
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
