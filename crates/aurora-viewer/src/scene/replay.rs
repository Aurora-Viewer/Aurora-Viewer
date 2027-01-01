//! A moment of a recording put back in the frozen world (`snapshot::strobe`,
//! AV-5562): the avatars recorded stand where they stood, their joints and their
//! flexible prims as they were, and all they wear follows, as it follows a pose
//! that is played. Or they are not there at all, for the picture the poses are
//! compared with. Aurora's own.
//!
//! Only what this viewer draws changes. The objects, their motions and the
//! network's reports are let be: taken away, everything is as the world has it.

use super::*;
use crate::snapshot::strobe::{Figure, Moment, Skeleton};
use aurora_prim::flexible::FlexiblePoint;

/// What the avatars recorded look like.
#[derive(Debug, Clone)]
pub struct Replay {
    pub subjects: Arc<[Uuid]>,
    /// As they were at this moment; none, they are not there.
    pub moment: Option<Arc<Moment>>,
    /// Where its places are measured from in this frame: the Avatar Studio's
    /// podium, and how it is turned. None in the world.
    pub stage: Option<(Vec3, Quat)>,
}

impl Replay {
    pub fn gone(&self) -> bool {
        self.moment.is_none()
    }

    /// `id` is one of the avatars recorded, and is not in this picture: none of them is,
    /// or it was not there yet at that moment.
    pub fn leaves_out(&self, id: &Uuid) -> bool {
        self.subjects.contains(id) && !self.figures().any(|(there, _)| there == id)
    }

    fn figures(&self) -> impl Iterator<Item = &(Uuid, Figure)> {
        self.moment.iter().flat_map(|m| &m.figures)
    }

    /// The skeleton `owner` as it was: an avatar's, or an animated object's it
    /// wears.
    pub(super) fn skeleton(&self, owner: &Uuid) -> Option<&Skeleton> {
        let mut all = self.figures().flat_map(|(_, f)| &f.skeletons);
        all.find(|(id, _)| id == owner).map(|(_, s)| s)
    }

    /// The bend of the flexible prim `id`; none when it came later.
    pub(super) fn bend(&self, id: &Uuid) -> Option<[FlexiblePoint; 9]> {
        let mut all = self.figures().flat_map(|(_, f)| &f.flexible);
        all.find(|(flexible, _)| flexible == id).map(|(_, path)| *path)
    }
}

/// Whether `idx` is one of the avatars `who`, or worn by one.
pub(super) fn among(world: &World, who: &[Uuid], idx: usize) -> bool {
    !who.is_empty() && Scene::wearer_avatar(world, idx).is_some_and(|(id, _)| who.contains(&id))
}

/// The avatars `who` that are there, and all they wear.
pub(super) fn families<'a>(world: &World, who: impl Iterator<Item = &'a Uuid>) -> Vec<usize> {
    let mut all = Vec::new();
    let mut stack: Vec<usize> = who.filter_map(|id| world.objects.index_of_uuid(id)).collect();
    while let Some(idx) = stack.pop() {
        // (a prim's place in the list is its only one: a link has one parent)
        if let Some(o) = world.objects.get(idx).filter(|_| !all.contains(&idx)) {
            all.push(idx);
            stack.extend(world.objects.children_of(&o.key));
        }
    }
    all
}

impl Scene {
    /// What `subjects` look like as this frame drew them, after the sync; `now`,
    /// its instant. An avatar that is not there, or was never posed, is left out.
    pub fn figures(&self, world: &World, subjects: &[Uuid], now: Instant) -> Vec<(Uuid, Figure)> {
        // (as the sync placed it, where it did)
        let place = |idx: usize| self.xf_cache.get(idx).or_else(|| Self::object_transform(world, idx, now, 0));
        let figure = |id: &Uuid| {
            let (p, r, _) = place(world.objects.index_of_uuid(id)?)?;
            let block = |slot: u32, from: usize, to: usize| {
                let base = slot as usize * anim::PALETTE_JOINTS;
                self.palettes.get(base + from..base + to).map(Box::from)
            };
            let skeletons: Vec<_> = self
                .palette_slots
                .iter()
                .filter(|(owner, _)| *owner == id || animesh::wearer(&world.objects, owner) == Some(*id))
                .filter(|(owner, _)| world.avatar_poses.contains_key(*owner))
                .filter_map(|(owner, &slot)| {
                    let weights = live_morphs::WEIGHTS;
                    let skeleton = Skeleton {
                        joints: block(slot, 0, anim::ANCHOR_BASE)?,
                        weights: block(slot, weights, weights + live_morphs::WEIGHT_MATRICES)?,
                    };
                    Some((*owner, skeleton))
                })
                .collect();
            let posed = skeletons.iter().any(|(owner, _)| owner == id);
            let flexible = self
                .flexibles
                .iter()
                .filter(|(idx, _)| among(world, std::slice::from_ref(id), **idx))
                .filter_map(|(&idx, state)| {
                    let (p, r, hud) = place(idx)?;
                    let prim = world.objects.get(idx)?.full_id;
                    (!hud).then(|| (prim, state.sim.render_path(p, r)))
                })
                .collect();
            posed.then_some(Figure {
                place: (p, r),
                skeletons,
                flexible,
            })
        };
        subjects.iter().filter_map(|id| Some((*id, figure(id)?))).collect()
    }

    /// The avatars recorded look like `replay` from the next poses and sync on;
    /// none, as the world has them.
    pub fn set_replay(&mut self, world: &mut World, replay: Option<Replay>) {
        world.replayed.clear();
        if let Some(replay) = &replay {
            let place = |(p, r): (Vec3, Quat)| match replay.stage {
                Some((at, turn)) => (at + turn * p, turn * r),
                None => (p, r),
            };
            world
                .replayed
                .extend(replay.figures().map(|(id, figure)| (*id, place(figure.place))));
        }
        self.replay = replay;
    }

    /// `idx` is one of the avatars recorded or shown, or worn by one: posed at
    /// each frame, however far.
    pub(super) fn recorded(&self, world: &World, idx: usize) -> bool {
        among(world, &self.strobe_subjects, idx)
    }

    /// Where they are among the objects of this frame.
    pub(super) fn find_recorded(&mut self, world: &World) {
        self.strobe_slots.clear();
        let slots = self.strobe_subjects.iter().filter_map(|id| world.objects.index_of_uuid(id));
        self.strobe_slots.extend(slots);
        self.replay_crowd.clear();
        if self.replay.is_some() {
            let avatars = world.objects.iter().filter(|(_, o)| o.is_avatar());
            self.replay_crowd.extend(avatars.map(|(idx, o)| (idx, o.full_id)));
        }
    }

    /// Which avatars are drawn in full (`full`, by object): those recorded are,
    /// and nobody else changes between the frames of one picture, whose poses
    /// stand nearer or farther.
    pub(super) fn replay_full_avatars(&mut self, full: &mut [bool]) {
        for &idx in &self.strobe_slots {
            if let Some(full) = full.get_mut(idx) {
                *full = true;
            }
        }
        match &self.replay {
            Some(replay) if replay.gone() => {
                self.replay_full.clear();
                let crowd = self.replay_crowd.iter();
                self.replay_full
                    .extend(crowd.filter_map(|&(idx, id)| Some((idx, id, *full.get(idx)?))));
            }
            // (who came since has its own, in the place of one who left too)
            Some(_) => {
                for &(idx, id, was) in &self.replay_full {
                    if let Some(full) = full.get_mut(idx).filter(|_| self.replay_crowd.contains(&(idx, id))) {
                        *full = was;
                    }
                }
            }
            None => self.replay_full.clear(),
        }
    }

    /// `idx` is one of the avatars recorded that the picture has not, or worn by one.
    pub(super) fn replay_gone(&self, world: &World, idx: usize) -> bool {
        let wearer = |replay: &Replay| Self::wearer_avatar(world, idx).is_some_and(|(id, _)| replay.leaves_out(&id));
        self.replay.as_ref().is_some_and(wearer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{CROWD_DANCE_ANIM, DEMO_AGENT, DEMO_LOUP};
    use std::time::Duration;

    /// The plaza, an avatar that dances with its hat on, and another one.
    struct Stage {
        world: World,
        scene: Scene,
        start: Instant,
        avatar: usize,
        hat: usize,
    }

    impl Stage {
        fn new() -> Stage {
            let lib = Arc::new(AvatarLibrary::load());
            let mut world = World::new(lib.clone());
            for ev in crate::demo::events() {
                world.apply(ev);
            }
            let mut scene = Scene::new(Default::default(), lib.clone());
            let dance = anim::BoundAnim::bind(crate::demo::crowd_dance_animation(), &lib.rig);
            scene.anims.insert(CROWD_DANCE_ANIM, Arc::new(dance));
            for id in [DEMO_LOUP, DEMO_AGENT] {
                world.apply(aurora_net::NetEvent::AvatarAnimations {
                    avatar: id,
                    anims: vec![(CROWD_DANCE_ANIM, 1)],
                    sources: Vec::new(),
                });
                scene.palette_base(id);
            }
            let of = |world: &World, id: &Uuid| world.objects.index_of_uuid(id).expect("in the plaza");
            let avatar = of(&world, &DEMO_LOUP);
            let hat = of(&world, &Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | 9100));
            Stage {
                world,
                scene,
                start: Instant::now(),
                avatar,
                hat,
            }
        }

        fn at(&self, seconds: f32) -> Instant {
            self.start + Duration::from_secs_f32(seconds)
        }

        /// The frame at `seconds`.
        fn pose(&mut self, seconds: f32) {
            let now = self.at(seconds);
            self.scene.update_poses(&mut self.world, Vec3::ZERO, now);
        }

        fn joints(&self, id: &Uuid) -> Vec<[[f32; 4]; 4]> {
            let base = self.scene.palette_of(id).expect("a palette") as usize;
            self.scene.palettes[base..base + anim::ANCHOR_BASE].to_vec()
        }

        fn place(&self, idx: usize, seconds: f32) -> (Vec3, Quat) {
            let (p, r, _) = Scene::object_transform(&self.world, idx, self.at(seconds), 0).expect("placed");
            (p, r)
        }

        fn figures(&self, seconds: f32) -> Vec<(Uuid, Figure)> {
            self.scene.figures(&self.world, &[DEMO_LOUP], self.at(seconds))
        }
    }

    fn moment(figures: Vec<(Uuid, Figure)>) -> Option<Replay> {
        let at = Duration::ZERO;
        Some(Replay {
            subjects: Arc::from([DEMO_LOUP]),
            moment: Some(Arc::new(Moment { at, figures })),
            stage: None,
        })
    }

    fn gone() -> Option<Replay> {
        Some(Replay {
            subjects: Arc::from([DEMO_LOUP]),
            moment: None,
            stage: None,
        })
    }

    #[test]
    fn a_moment_put_back_is_the_one_recorded() {
        let mut s = Stage::new();
        s.pose(0.5);
        let then = s.figures(0.5);
        let (joints, hat, place) = (s.joints(&DEMO_LOUP), s.place(s.hat, 0.5), s.place(s.avatar, 0.5));
        assert_eq!(then.len(), 1);
        assert_eq!((then[0].0, then[0].1.place), (DEMO_LOUP, place));
        // it dances on, and walks away
        s.pose(1.4);
        let o = s.world.objects.get_mut_untracked(s.avatar).expect("the avatar");
        o.position += Vec3::new(3.0, -2.0, 0.0);
        o.rotation *= Quat::from_rotation_z(1.0);
        s.pose(1.4);
        let (last, last_place, last_hat) = (s.joints(&DEMO_LOUP), s.place(s.avatar, 1.4), s.place(s.hat, 1.4));
        assert_ne!(last, joints);
        assert!(last_place.0.distance(place.0) > 3.0);
        let other = s.joints(&DEMO_AGENT);

        s.scene.set_replay(&mut s.world, moment(then));
        s.pose(1.4);
        assert_eq!(s.joints(&DEMO_LOUP), joints, "to the last bit");
        assert_eq!(s.place(s.avatar, 1.4), place);
        let (p, r) = s.place(s.hat, 1.4);
        assert!(
            p.distance(hat.0) < 1e-5 && r.angle_between(hat.1) < 1e-3,
            "what it wears follows: {p} {}",
            hat.0
        );
        assert_eq!(s.joints(&DEMO_AGENT), other, "nobody else moves");

        s.scene.set_replay(&mut s.world, None);
        s.pose(1.4);
        assert_eq!(s.joints(&DEMO_LOUP), last, "as the world has it");
        assert_eq!((s.place(s.avatar, 1.4), s.place(s.hat, 1.4)), (last_place, last_hat));
    }

    /// The Avatar Studio's podium is under our avatar: it would follow each pose.
    #[test]
    fn the_stage_stays_while_a_pose_is_put_back() {
        let mut s = Stage::new();
        s.pose(0.5);
        let then = s.figures(0.5);
        let o = s.world.objects.get_mut_untracked(s.avatar).expect("the avatar");
        o.position += Vec3::new(3.0, -2.0, 0.0);
        s.pose(1.4);
        let own = |s: &Stage| {
            let (p, r, _) = Scene::object_transform_own(&s.world, s.avatar, s.at(1.4)).expect("placed");
            (p, r)
        };
        let was = s.place(s.avatar, 1.4);
        assert_eq!(own(&s), was);
        for replay in [moment(then), gone()] {
            s.scene.set_replay(&mut s.world, replay);
            s.pose(1.4);
            assert_eq!(own(&s), was);
        }
        assert_eq!(s.place(s.avatar, 1.4), was);
    }

    /// A dance recorded on the Avatar Studio's podium is on it wherever it stands
    /// and however it is turned since.
    #[test]
    fn a_pose_goes_with_the_podium() {
        let mut s = Stage::new();
        s.pose(0.5);
        let (figures, joints) = (s.figures(0.5), s.joints(&DEMO_LOUP));
        let place = s.place(s.avatar, 0.5);
        let podium = (place.0 - Vec3::new(0.2, 0.1, 1.0), Quat::from_rotation_z(0.7));
        let at = Duration::ZERO;
        let kept = Arc::new(Moment { at, figures }.on(podium));
        let mut put = |stage: (Vec3, Quat)| {
            s.scene.set_replay(
                &mut s.world,
                Some(Replay {
                    subjects: Arc::from([DEMO_LOUP]),
                    moment: Some(kept.clone()),
                    stage: Some(stage),
                }),
            );
            s.pose(1.4);
            assert_eq!(s.joints(&DEMO_LOUP), joints);
            s.place(s.avatar, 1.4)
        };
        let (p, r) = put(podium);
        assert!(p.distance(place.0) < 1e-4 && r.angle_between(place.1) < 1e-3, "{p} {}", place.0);
        let other = (Vec3::new(40.0, 90.0, 30.0), Quat::from_rotation_z(-1.9));
        let (p, r) = put(other);
        let from = |(o, t): (Vec3, Quat), p: Vec3| t.inverse() * (p - o);
        assert!(from(other, p).distance(from(podium, place.0)) < 1e-4);
        let turned = (other.1.inverse() * r).angle_between(podium.1.inverse() * place.1);
        assert!(turned < 1e-3, "{turned}");
    }

    /// Without the avatars recorded: they, and what they wear, only.
    #[test]
    fn gone_leaves_out_the_avatar_and_what_it_wears() {
        let mut s = Stage::new();
        s.pose(0.5);
        let other = s.world.objects.index_of_uuid(&DEMO_AGENT).expect("another avatar");
        let ground = s
            .world
            .objects
            .iter()
            .find(|(_, o)| o.parent_id == 0 && !o.is_avatar())
            .expect("an object")
            .0;
        let out = |s: &Stage| [s.avatar, s.hat, other, ground].map(|idx| s.scene.replay_gone(&s.world, idx));
        assert_eq!(out(&s), [false; 4]);
        s.scene.set_replay(&mut s.world, gone());
        assert_eq!(out(&s), [true, true, false, false]);
        let then = s.figures(0.5);
        s.scene.set_replay(&mut s.world, moment(then));
        assert_eq!(out(&s), [false; 4], "a pose shows it");
        // (recorded with others, before it was posed: it was not there yet)
        s.scene.set_replay(&mut s.world, moment(Vec::new()));
        assert_eq!(out(&s), [true, true, false, false], "nor is it in the moments without it");
        s.scene.set_replay(&mut s.world, None);
        assert_eq!(out(&s), [false; 4]);
    }

    /// It left the region, or took the prim off, between the recording and the
    /// photo.
    #[test]
    fn who_left_since_is_left_out() {
        let mut s = Stage::new();
        s.pose(0.5);
        let mut then = s.figures(0.5);
        let nobody = Uuid::from_u128(77);
        assert!(s.scene.figures(&s.world, &[nobody], s.at(0.5)).is_empty());
        let ghost = Figure {
            skeletons: vec![(nobody, then[0].1.skeletons[0].1.clone())],
            ..then[0].1.clone()
        };
        then.push((nobody, ghost));
        s.scene.set_replay(&mut s.world, moment(then));
        s.pose(1.0);
        s.world.objects.remove_idx(s.avatar);
        s.pose(1.1);
        assert!(s.world.objects.get(s.avatar).is_none());
        // of another library, or cut short: what is there of it
        let short = Skeleton {
            joints: vec![Mat4::IDENTITY.to_cols_array_2d(); 3].into(),
            weights: Box::default(),
        };
        let long = Skeleton {
            joints: vec![Mat4::IDENTITY.to_cols_array_2d(); 5000].into(),
            weights: vec![[[0.0; 4]; 4]; 50].into(),
        };
        let mut s = Stage::new();
        for skeleton in [short, long] {
            let figure = Figure {
                place: (Vec3::ONE, Quat::IDENTITY),
                skeletons: vec![(DEMO_LOUP, skeleton)],
                flexible: Vec::new(),
            };
            s.scene.set_replay(&mut s.world, moment(vec![(DEMO_LOUP, figure)]));
            s.pose(0.2);
        }
    }

    #[test]
    fn a_flexible_prim_has_its_bend_back() {
        let mut s = Stage::new();
        s.pose(0.5);
        let hat = s.world.objects.get(s.hat).expect("the hat").full_id;
        let (p, r) = s.place(s.hat, 0.5);
        let mut sim = aurora_prim::flexible::Flexible::new(3, 1.0, p, r);
        let params = crate::build::edits::FLEX_DEFAULT;
        for k in 1..40 {
            let swing = Quat::from_rotation_x((k as f32 * 0.2).sin());
            sim.update(params, p, r * swing, 1.0 / 60.0, |_| Vec3::X * 3.0);
        }
        let path = sim.render_path(p, r);
        s.scene.flexibles.insert(s.hat, flexible::State::new(hat, sim, s.at(0.5)));
        let then = s.figures(0.5);
        assert_eq!(then[0].1.flexible, [(hat, path)]);
        let Some(replay) = moment(then) else { unreachable!() };
        assert_eq!(replay.bend(&hat), Some(path));
        assert_eq!(replay.bend(&Uuid::from_u128(5)), None, "worn since: as it hangs now");
        assert_eq!(gone().and_then(|r| r.bend(&hat)), None);
    }

    /// The pictures are compared: an impostor's old pose, or a place given to
    /// someone else while the avatar is not there, would be left on them.
    #[test]
    fn the_avatars_recorded_are_drawn_in_full() {
        let mut s = Stage::new();
        s.scene.far_avatars.insert(
            s.avatar,
            impostors::Far {
                idx: s.avatar,
                record: u32::MAX,
                center: Vec3::ZERO,
                distance: 50.0,
                in_view: false,
                silhouette: false,
            },
        );
        s.pose(0.0);
        let was = s.joints(&DEMO_LOUP);
        s.pose(0.02);
        assert_eq!(s.joints(&DEMO_LOUP), was, "an impostor keeps its pose");
        s.scene.strobe_subjects = Arc::from([DEMO_LOUP]);
        s.pose(0.04);
        assert_ne!(s.joints(&DEMO_LOUP), was, "recorded, it does not");
        // the places of the crowd: ours for sure, and the others' as they were
        // without us
        let count = s.world.objects.slots.len();
        let other = s.world.objects.index_of_uuid(&DEMO_AGENT).expect("another avatar");
        let full = |s: &mut Stage, others: bool| {
            let mut full = vec![false; count];
            full[other] = others;
            s.scene.find_recorded(&s.world);
            s.scene.replay_full_avatars(&mut full);
            (full[s.avatar], full[other])
        };
        assert_eq!(full(&mut s, false), (true, false));
        s.scene.set_replay(&mut s.world, gone());
        assert_eq!(full(&mut s, true), (true, true));
        let then = s.figures(0.04);
        s.scene.set_replay(&mut s.world, moment(then));
        assert_eq!(full(&mut s, false), (true, true), "it does not lose its place to a pose");
        // (something came since: there are more objects than there were)
        let mut more = vec![false; count + 3];
        s.scene.replay_full_avatars(&mut more);
        assert!(more[other] && !more[count], "nor to what came meanwhile");
        // (it left, and someone else has its place in the list)
        let id = |s: &mut Stage, id: Uuid| s.world.objects.get_mut(other).expect("there").full_id = id;
        id(&mut s, Uuid::from_u128(77));
        assert_eq!(full(&mut s, false), (true, false), "who takes its place has its own");
        id(&mut s, DEMO_AGENT);
        s.scene.set_replay(&mut s.world, None);
        assert_eq!(full(&mut s, false), (true, false));
    }
}
