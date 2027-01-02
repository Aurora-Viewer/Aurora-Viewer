//! The 3D view of Inspect and Area Search: the inspected objects alone, made
//! from what the viewer already holds of them (meshes, prims, sculpts and
//! textures), turned by the user, one taken out alone by a click.
//! Aurora's own: the Legacy Viewer has no such view.
//!
//! The appearance and the worn geometry are resolved as the Shape editor
//! resolves them (`shape_editor`). Nothing is asked of the network. The view
//! draws only: it shows no asset id, saves and exports nothing, and is closed
//! wherever RLVa limits what may be seen (`RlvaState::second_camera_blocked`).
//!
//! Every prim owns its bones, rigid ones included, so that moving and hiding
//! are a new palette (`StageModel::pose`): the geometry is uploaded once.

mod build;
pub mod layout;
pub mod own;
#[cfg(test)]
mod tests;
pub use build::{Extra, Frame, Input, Prepared, StageModel, Standing, Steady, mixed};

use crate::scene::Scene;
use crate::world::World;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The joints of an avatar as it was last drawn, in its own space; None while
/// it has no pose (out of range, not loaded).
pub fn live_joints(world: &World, avatar: &Uuid) -> Option<Vec<glam::Mat4>> {
    let rig = &world.avatar_lib.rig;
    let pose = world.avatar_poses.get(avatar)?;
    // (a palette matrix maps the default rig's rest to the posed joint)
    let joints: Vec<glam::Mat4> = pose
        .iter()
        .zip(&rig.default_world_inv)
        .map(|(m, rest)| *m * rest.inverse())
        .collect();
    (joints.len() == rig.len() && joints.iter().all(|m| m.is_finite())).then_some(joints)
}

/// The joints `StageModel::bones` takes: those of the wearer, then those of the
/// animesh of `model`.
pub fn shown_joints(world: &World, wearer: &Uuid, model: Option<&StageModel>) -> Option<Vec<glam::Mat4>> {
    let mut joints = live_joints(world, wearer)?;
    for (root, still) in model.into_iter().flat_map(StageModel::own) {
        joints.extend(live_joints(world, root).unwrap_or_else(|| still.to_vec()));
    }
    Some(joints)
}

/// An object to show: its root prim, and its prims by index, the root first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub root: Uuid,
    pub prims: Vec<usize>,
}

/// Where the objects are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Worn by the avatar of that index: shown on a neutral stance.
    Worn(usize),
    /// In the world: side by side.
    World,
}

/// How often what is held of the objects is looked at again (textures and
/// meshes that arrive).
const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// How long after the disk could not give a mesh back it is asked again: it may only
/// have been slow to answer.
const ASK_AGAIN: Duration = Duration::from_secs(10);

/// Objects shown at most.
const MOST_OBJECTS: usize = 64;

/// Why there is no 3D view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absent {
    /// The first model is being made.
    Loading,
    /// Nothing of the objects can be drawn (nothing held, or HUDs).
    Nothing,
    /// RLVa limits what may be seen.
    Refused,
}

/// The models of one window: asked for, made on the background pool, kept.
pub struct Stage {
    tx: mpsc::Sender<(u64, Prepared)>,
    rx: mpsc::Receiver<(u64, Prepared)>,
    /// What the shown model was made from, and the one under way.
    key: u64,
    asked: Option<u64>,
    looked: Option<Instant>,
    /// The groups last asked for: other objects never show the old model.
    groups: Vec<Uuid>,
    model: Option<Arc<StageModel>>,
    /// Counts the models: what was made for one is not used for the next.
    serial: u64,
    absent: Absent,
    /// The meshes that the model was made without ([`Prepared::gone`]), and when they
    /// were last asked for.
    gone: Vec<Uuid>,
    tried: Option<Instant>,
    /// A rigged mesh worn after the objects (`build::Extra`), set by the
    /// caller before `update`.
    pub extra: Option<Extra>,
    /// The model of `extra` last taken: another is not made to wait.
    extra_taken: usize,
    /// The `extra` the shown model carries, and that of the one under way.
    extra_shown: Option<Uuid>,
    extra_asked: Option<Uuid>,
}

impl Default for Stage {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Stage {
            tx,
            rx,
            key: 0,
            asked: None,
            looked: None,
            groups: Vec::new(),
            model: None,
            serial: 0,
            absent: Absent::Loading,
            gone: Vec::new(),
            tried: None,
            extra: None,
            extra_taken: 0,
            extra_shown: None,
            extra_asked: None,
        }
    }
}

impl Stage {
    /// The model to draw, or why there is none.
    pub fn model(&self) -> Result<&Arc<StageModel>, Absent> {
        self.model.as_ref().ok_or(self.absent)
    }

    /// Whether there is a model to draw, and it carries `extra` (None: no
    /// extra): one made for another import row is not shown for this one.
    pub fn shows(&self, extra: Option<Uuid>) -> bool {
        self.model.is_some() && self.extra_shown == extra
    }

    /// Which model it is.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Forget everything (the window closed or its view hidden): the models
    /// are freed off the main thread.
    pub fn clear(&mut self, scene: &Scene) {
        if let Some(model) = self.model.take() {
            scene.jobs.discard(model);
        }
        // Nothing reads the channel until the view shows again: a model under
        // way or not taken yet would stay there, so it goes with the channel.
        let (tx, rx) = mpsc::channel();
        self.tx = tx;
        scene.jobs.discard(std::mem::replace(&mut self.rx, rx));
        self.key = 0;
        self.asked = None;
        self.looked = None;
        self.groups.clear();
        self.gone.clear();
        (self.extra_shown, self.extra_asked) = (None, None);
        self.absent = Absent::Loading;
    }

    /// Keep the model of the objects `roots` up to date while the window shows
    /// it; `group` tells their prims, asked only when they are looked at.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        world: &World,
        scene: &Scene,
        roots: &[Uuid],
        group: impl Fn(&Uuid) -> Option<Group>,
        place: Place,
        ctx: &egui::Context,
        now: Instant,
    ) {
        if world.rlva.second_camera_blocked() {
            if self.model.is_some() || self.absent != Absent::Refused {
                self.clear(scene);
                self.absent = Absent::Refused;
            }
            return;
        }
        if self.absent == Absent::Refused {
            self.absent = Absent::Loading;
        }
        while let Ok((key, made)) = self.rx.try_recv() {
            if self.asked != Some(key) {
                // other objects were asked for since
                if let Some(model) = made.model {
                    scene.jobs.discard(model);
                }
                continue;
            }
            self.asked = None;
            self.tried = Some(now);
            if key == self.key && made.gone == self.gone {
                // nothing is back: the same model
                if let Some(model) = made.model {
                    scene.jobs.discard(model);
                }
                continue;
            }
            self.key = key;
            self.gone = made.gone;
            self.absent = Absent::Nothing;
            self.serial += 1;
            self.extra_shown = self.extra_asked;
            if let Some(old) = std::mem::replace(&mut self.model, made.model.map(Arc::new)) {
                scene.jobs.discard(old);
            }
        }
        // (more than these would not be told apart)
        let roots = &roots[..roots.len().min(MOST_OBJECTS)];
        if self.groups != roots {
            // (what is put on or taken off leaves the rest in sight meanwhile)
            if self.groups.iter().any(|root| roots.contains(root)) {
                (self.key, self.asked, self.looked) = (0, None, None);
            } else {
                self.clear(scene);
            }
            self.groups = roots.to_vec();
        }
        if roots.is_empty() {
            self.absent = Absent::Nothing;
            return;
        }
        let worn = self.extra.as_ref().map_or(0, |extra| Arc::as_ptr(&extra.model) as usize);
        if self.asked.is_none() && worn != self.extra_taken {
            self.extra_taken = worn;
            self.looked = None;
        }
        if self.asked.is_some() || self.looked.is_some_and(|at| now.duration_since(at) < LOOK_AGAIN) {
            ctx.request_repaint_after(LOOK_AGAIN);
            return;
        }
        self.looked = Some(now);
        ctx.request_repaint_after(LOOK_AGAIN);
        let groups: Vec<Group> = roots.iter().filter_map(group).collect();
        let mut input = Input::capture(world, scene, &groups, place);
        if let Some(extra) = &self.extra {
            // (a model made again gives another key)
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (input.key, extra.id, Arc::as_ptr(&extra.model) as usize).hash(&mut hasher);
            input.key = hasher.finish().max(1);
            input.extra = Some(extra.clone());
        }
        // (a mesh that it was made without may be back, in the memory or on the disk)
        let is_time = self.tried.is_none_or(|at| now.duration_since(at) >= ASK_AGAIN);
        let may_be_back = !self.gone.is_empty() && (is_time || input.holds_any(&self.gone));
        if input.key == self.key && !may_be_back {
            return;
        }
        let (key, tx, ctx) = (input.key, self.tx.clone(), ctx.clone());
        let (lib, previous) = (world.avatar_lib.clone(), self.model.clone());
        self.asked = Some(key);
        self.extra_asked = self.extra.as_ref().map(|extra| extra.id);
        scene.jobs.run(move || {
            let made = crate::scene::jobs::caught(|| input.prepare(&lib, previous.as_deref()));
            let _ = tx.send((key, made.unwrap_or_default()));
            ctx.request_repaint();
        });
    }
}
