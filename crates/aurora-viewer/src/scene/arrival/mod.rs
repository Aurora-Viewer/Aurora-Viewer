//! The drawers of the teleport arrival effects (`crate::arrival`): each
//! effect's frame (`arrival::Show`) goes to its own drawer, which makes what
//! it draws the first time its effect plays (nothing with the effects off).
//! Also what the scene tells an effect when it is placed: where our avatar
//! stands (`Scene::arrival_site`) and whether a roof is over a path
//! (`SceneProbe`, `Scene::segment_roofed`).

pub mod drop_pod;

use super::Scene;
use crate::arrival::{self, Probe, Show, Site};
use crate::world::World;
use aurora_render::{DrawLists, ParticleInstance, Renderer};
use glam::Vec3;

/// One drawer per effect.
#[derive(Default)]
pub struct Arrivals {
    drop_pod: drop_pod::DropPod,
}

impl Arrivals {
    /// Frees everything (the scene is cleared).
    pub fn clear(&mut self, renderer: &mut Renderer) {
        self.drop_pod.clear(renderer);
    }

    /// The draws of this frame: `show` the effect's frame, if one plays;
    /// `accent` the theme's (linear).
    pub fn update(&mut self, renderer: &mut Renderer, show: Option<&Show>, accent: [f32; 3]) {
        let pod = show.map(|s| match s {
            Show::DropPod(f) => f,
        });
        self.drop_pod.update(renderer, pod, accent);
    }

    /// Adds this frame's draws to the lists, once the world's are built.
    pub fn append(&self, lists: &mut DrawLists) {
        self.drop_pod.append(lists);
    }
}

/// The effect's particles this frame, at most `limit`; `accent` the
/// theme's (sRGB).
pub fn particles(out: &mut Vec<ParticleInstance>, show: &Show, accent: [u8; 3], limit: usize) {
    match show {
        Show::DropPod(f) => drop_pod::particles(out, f, accent, limit),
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
