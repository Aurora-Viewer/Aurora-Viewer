//! The drawers of the teleport arrival effects (`crate::arrival`): each
//! effect has a `Drawer` of its own in `DRAWERS`, which picks its effect's
//! frames (`arrival::Show`) and makes what it draws the first time its
//! effect plays (nothing with the effects off).
//! Also what the scene tells an effect when it is placed: where our avatar
//! stands (`Scene::arrival_site`) and whether a roof is over a path
//! (`SceneProbe`, `Scene::segment_roofed`).

pub mod drop_pod;

use super::Scene;
use crate::arrival::{self, Probe, Show, Site};
use crate::world::World;
use aurora_render::{DrawLists, ParticleInstance, Renderer};
use glam::Vec3;

/// What draws one effect (`arrival::Show`'s variant of its own): its
/// meshes and records on the GPU, made the first time it plays, and its
/// particles.
pub trait Drawer: Send + Sync {
    /// Whether `show` is this drawer's effect.
    fn draws(&self, show: &Show) -> bool;
    /// Frees everything (the scene is cleared).
    fn clear(&mut self, renderer: &mut Renderer);
    /// The draws of this frame; `show` is the frame of whatever effect
    /// plays, if one does (a drawer whose effect it is not draws nothing).
    /// `accent` is the theme's (linear).
    fn update(&mut self, renderer: &mut Renderer, show: Option<&Show>, accent: [f32; 3]);
    /// Adds this frame's draws to the lists, once the world's are built.
    fn append(&self, lists: &mut DrawLists);
    /// The effect's particles this frame, at most `limit`, if `show` is
    /// its; `accent` the theme's (sRGB).
    fn particles(&self, out: &mut Vec<ParticleInstance>, show: &Show, accent: [u8; 3], limit: usize);
}

/// Every effect's drawer (`arrival::EFFECTS`' order does not matter here:
/// each one picks its own frames).
pub static DRAWERS: &[fn() -> Box<dyn Drawer>] = &[|| Box::<drop_pod::DropPod>::default()];

/// The drawers, one per effect.
pub struct Arrivals {
    drawers: Vec<Box<dyn Drawer>>,
}

impl Default for Arrivals {
    fn default() -> Self {
        Arrivals {
            drawers: DRAWERS.iter().map(|make| make()).collect(),
        }
    }
}

impl Arrivals {
    /// Frees everything (the scene is cleared).
    pub fn clear(&mut self, renderer: &mut Renderer) {
        for d in &mut self.drawers {
            d.clear(renderer);
        }
    }

    /// The draws of this frame: `show` the effect's frame, if one plays;
    /// `accent` the theme's (linear).
    pub fn update(&mut self, renderer: &mut Renderer, show: Option<&Show>, accent: [f32; 3]) {
        for d in &mut self.drawers {
            d.update(renderer, show, accent);
        }
    }

    /// Adds this frame's draws to the lists, once the world's are built.
    pub fn append(&self, lists: &mut DrawLists) {
        for d in &self.drawers {
            d.append(lists);
        }
    }

    /// The effect's particles this frame, at most `limit`; `accent` the
    /// theme's (sRGB).
    pub fn particles(&self, out: &mut Vec<ParticleInstance>, show: &Show, accent: [u8; 3], limit: usize) {
        if let Some(d) = self.drawers.iter().find(|d| d.draws(show)) {
            d.particles(out, show, accent, limit);
        }
    }
}

/// The scene as an effect asks it (`arrival::Probe`), `eye` the camera.
pub struct SceneProbe<'a> {
    pub scene: &'a Scene,
    pub world: &'a World,
    pub eye: Vec3,
}

impl Probe for SceneProbe<'_> {
    fn site(&self) -> Option<Site> {
        let site = self.scene.arrival_site(self.world, self.eye);
        log::info!("arrival effect: site {site:?}");
        site
    }

    fn roofed(&self, from: Vec3, to: Vec3) -> bool {
        self.scene.segment_roofed(self.world, from, to)
    }
}

impl Scene {
    /// Where our avatar arrived (`arrival::Site`): the ground under its
    /// feet, the direction away from `eye` through it, and how high the
    /// feet are over that ground. `None` while our avatar is not in the
    /// world.
    pub fn arrival_site(&self, world: &World, eye: Vec3) -> Option<Site> {
        let idx = world.objects.index_of_uuid(&world.agent_id)?;
        // where the arrival put us (AgentMovementComplete, then our own
        // movement): our avatar's object may not have followed yet; an
        // avatar's position is the middle of its height
        let half = (world.objects.get(idx)?.scale.z * 0.5).clamp(0.5, 2.0);
        let feet = world.agent.position - Vec3::Z * half;
        let ground = self.ground_below(world, feet + Vec3::Z * 0.3, 3.0);
        let landing = Vec3::new(feet.x, feet.y, ground.unwrap_or(feet.z));
        Some(Site {
            landing,
            from: arrival::from_direction(eye, landing),
            ground_gap: ground.map(|g| (feet.z - g).max(0.0)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrival::EFFECTS;

    #[test]
    fn every_effect_has_exactly_one_drawer() {
        let drawers = Arrivals::default().drawers;
        let site = Site {
            landing: Vec3::new(128.0, 128.0, 22.0),
            from: Vec3::X,
            ground_gap: Some(0.0),
        };
        for e in EFFECTS {
            let show = e.script.show(&site, e.script.reveal_at());
            let n = drawers.iter().filter(|d| d.draws(&show)).count();
            assert_eq!(n, 1, "{}: {n} drawers", e.id);
        }
    }
}
