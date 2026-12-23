//! Offline custom ground sits that float or sink (AURORA_DEMO_GROUND_SIT):
//! an AO-style sit over the simulator's sit_ground_constrained, its pelvis
//! baked for another body size.
use super::*;
use crate::scene::{
    Scene,
    anim::{BoundAnim, SkeletonBase},
};
use aurora_assets::anim::{JointMotion, PosKey, RotKey};

const CUSTOM_SIT: Uuid = Uuid::from_u128(0x6670_0000_0000_0000_0000_0000_0000_0051);

/// Local Y bends of each pose, and how far its baked pelvis misses the
/// ground (positive: floating).
fn pose(mode: &str) -> (&'static [(&'static str, f32)], f32) {
    use std::f32::consts::FRAC_PI_2;
    if mode.starts_with("kneel") {
        (&[("mKneeLeft", FRAC_PI_2), ("mKneeRight", FRAC_PI_2)], 0.1)
    } else if mode.starts_with("squat") {
        (
            &[
                ("mHipLeft", -1.1),
                ("mHipRight", -1.1),
                ("mKneeLeft", 1.9),
                ("mKneeRight", 1.9),
                ("mAnkleLeft", -0.8),
                ("mAnkleRight", -0.8),
            ],
            0.1,
        )
    } else if mode.starts_with("sink") {
        (&[("mHipLeft", -FRAC_PI_2), ("mHipRight", -FRAC_PI_2)], -0.08)
    } else {
        (&[("mHipLeft", -FRAC_PI_2), ("mHipRight", -FRAC_PI_2)], 0.12)
    }
}

/// Aurora foot placement with the correction, unless the mode ends in `-off`.
pub fn correction(mode: &str) -> bool {
    !mode.ends_with("-off")
}

pub fn tick(world: &mut crate::world::World, scene: &mut Scene, frame: u64, mode: &str) {
    if frame != 600 {
        return;
    }
    let rig = scene.avatar_lib.rig.clone();
    let shape = scene
        .avatar_lib
        .shape_params
        .shape(world.visual_params(&world.agent_id).unwrap_or(&[]), &rig);
    let base = SkeletonBase {
        local_pos: shape.local_pos,
        scale: shape.scale,
    };
    let (bends, error) = pose(mode);
    let mut rotations = rig.local_rot.clone();
    let mut joints = Vec::new();
    for &(name, angle) in bends {
        let Some(&j) = rig.names.get(name) else { continue };
        rotations[j] = Quat::from_rotation_y(angle) * rotations[j];
        joints.push(JointMotion {
            joint_name: name.into(),
            priority: -1,
            rot_keys: vec![RotKey {
                time: 0.0,
                rotation: rotations[j],
            }],
            pos_keys: Vec::new(),
        });
    }
    // The plaza floor in the skeleton's model space (Scene::support_frame).
    let agent = world.objects.index_of_uuid(&world.agent_id);
    let Some((position, _, _)) = agent.and_then(|idx| Scene::object_transform(world, idx, std::time::Instant::now(), 0)) else {
        log::warn!("demo ground sit: our avatar is not in the scene");
        return;
    };
    let floor = super::floor_at(position.x, position.y) - position.z + scene.avatar_lib.pelvis.z;
    let Some(lowest) = crate::scene::anim::lowest_contact(&rig, &base, &rotations) else {
        log::warn!("demo ground sit: no humanoid contacts");
        return;
    };
    let drop = floor - lowest;
    // Pelvis keys are offsets from the default skeleton, not this shape.
    let shape_delta = base.local_pos[rig.pelvis] - rig.local_pos[rig.pelvis];
    joints.push(JointMotion {
        joint_name: "mPelvis".into(),
        priority: -1,
        rot_keys: Vec::new(),
        pos_keys: vec![PosKey {
            time: 0.0,
            position: shape_delta + Vec3::Z * (drop + error),
        }],
    });
    let sit = aurora_assets::Animation {
        base_priority: 4,
        duration: 1.0,
        loop_out: 1.0,
        ease_in: 0.5,
        joints,
        ..super::idle_animation()
    };
    // The system sit only carries the simulator's state, as under an AO.
    let system = aurora_assets::Animation {
        base_priority: 0,
        joints: Vec::new(),
        ..super::idle_animation()
    };
    scene.anims.insert(CUSTOM_SIT, Arc::new(BoundAnim::bind(sit, &rig)));
    scene.anims.insert(
        crate::world::body::ANIM_SIT_GROUND_CONSTRAINED,
        Arc::new(BoundAnim::bind(system, &rig)),
    );
    // Face +X like the terrain fixture, so captures share one side view.
    world.agent.yaw = 0.0;
    world.bodies.insert(world.agent_id, crate::world::body::Body::new(Vec3::X));
    log::info!("demo ground sit {mode}: drop {drop:.3} m, baked error {error:+.3} m");
    world.apply(NetEvent::AvatarAnimations {
        avatar: world.agent_id,
        anims: vec![
            (crate::world::body::ANIM_SIT_GROUND_CONSTRAINED, frame as i32),
            (CUSTOM_SIT, frame as i32 + 1),
        ],
        sources: Vec::new(),
    });
}
