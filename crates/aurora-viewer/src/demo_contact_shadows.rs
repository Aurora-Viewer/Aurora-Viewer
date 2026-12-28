//! AURORA_DEMO_CONTACT_SHADOWS=paws|fur|thin|round|cape|arm[:near]: what the
//! sun's contact shadows have to get right, close up (aurora-render
//! `contact_shadows.rs`), on a pale level plate at (100, 100), away from the plaza.
//!
//! - `paws` (or `1`): two paws on the ground, their toes and claws 1 to 2 cm
//!   over it. From above, the ground right under a toe lies further from the
//!   camera than the toe itself: a ray from there goes behind the toe's
//!   visible face by more than its own height. The shadow must reach the
//!   toes, with no lit gap between them and a band in the shape of their
//!   outline, and its edge must be soft.
//! - `fur`: the same paws with a fringe of fur tips round the toes, thin and
//!   just over the ground: no lit specks between the tips and the shadow.
//! - `thin`: a post 3 cm wide and a panel 2 cm thick beside each other. What
//!   is thin must not darken the ground behind it as a thick body does: the
//!   shadow at their feet stays about as wide as they are.
//! - `round`: a ball with a belt standing a little off it, and a cap on top.
//!   The belt's and the cap's shadows fade out where the ball turns from the
//!   light, with no steps along its faces.
//! - `cape`: the inside of a half round sheet, one face that is double-sided,
//!   with a rod and two balls a little off it. They cast on it as they do on
//!   the front of a face.
//! - `arm`: hips and an arm hanging a few centimetres in front of them, on the
//!   light's side. The arm's shadow on the hip is the shadow map's, soft: no
//!   dark patch cut out of it where the march reaches the arm.
//!
//! `:near` looks from three times nearer: the march, 60 pixels long, is then
//! 3 cm of ground, less than the soft edge of the shadow map. No outline of the
//! toes may show in it.
//!
//! AURORA_DEMO_SUN="<azimuth>,<elevation>" turns the sun: the view looks
//! east, so 0 is ahead of the camera and 180 behind it. An automated capture
//! holds the view; AURORA_DEMO_CAM replaces it.

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::{
    LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE,
};
use glam::{Quat, Vec3};
use uuid::Uuid;

const FIRST_ID: u32 = 85_900;
/// The double-sided material of the `cape`.
const SHEET: Uuid = Uuid::from_u128(0xc0a7_ac75_0000_4000_8000_0000_0000_0001);
/// The plate: its sides and its thickness (m).
const PLATE: Vec3 = Vec3::new(9.0, 9.0, 0.4);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Paws,
    Fur,
    Thin,
    Round,
    Cape,
    Arm,
}

/// The scene a value names, and whether it is seen from near.
fn mode_named(value: &str) -> Option<(Mode, bool)> {
    let (name, near) = match value.trim().split_once(':') {
        Some((name, "near")) => (name, true),
        Some(_) => return None,
        None => (value.trim(), false),
    };
    let mode = match name {
        "1" | "paws" => Some(Mode::Paws),
        "fur" => Some(Mode::Fur),
        "thin" => Some(Mode::Thin),
        "round" => Some(Mode::Round),
        "cape" => Some(Mode::Cape),
        "arm" => Some(Mode::Arm),
        _ => None,
    };
    mode.map(|mode| (mode, near))
}

fn mode() -> Option<(Mode, bool)> {
    mode_named(std::env::var("AURORA_DEMO_CONTACT_SHADOWS").ok()?.as_str())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Ball,
    Cylinder,
    Box,
    /// The round side alone of half a cylinder, the half away from the camera.
    Sheet,
}

/// A part of the scene: its middle over the plate's (x away from the camera,
/// y to its left, z up), its turn, its size, its form and its colour.
#[derive(Clone, Copy, Debug)]
struct Part {
    at: Vec3,
    turn: Quat,
    size: Vec3,
    form: Form,
    color: [f32; 4],
}

const FUR: [f32; 4] = [0.12, 0.12, 0.14, 1.0];
const CLAW: [f32; 4] = [0.3, 0.15, 0.7, 1.0];
const PALE: [f32; 4] = [0.85, 0.8, 0.74, 1.0];
const CLOTH: [f32; 4] = [0.25, 0.3, 0.45, 1.0];

/// How high the toes' undersides and the claws' tips are over the ground (m).
const TOE_LIFT: f32 = 0.018;

/// One paw, its toes towards the camera, turned by `turn` about its leg, with
/// the fringe of its fur round the toes or without.
fn paw(at: Vec3, turn: f32, fur: bool) -> Vec<Part> {
    let q = Quat::from_rotation_z(turn);
    let part = |local: Vec3, tilt: Quat, size: Vec3, form: Form, color: [f32; 4]| Part {
        at: at + q * local,
        turn: q * tilt,
        size,
        form,
        color,
    };
    let mut parts = vec![
        // the foot, off the ground, on a pad that touches it
        part(
            Vec3::new(0.0, 0.0, 0.075),
            Quat::IDENTITY,
            Vec3::new(0.26, 0.15, 0.11),
            Form::Ball,
            FUR,
        ),
        part(
            Vec3::new(0.05, 0.0, 0.03),
            Quat::IDENTITY,
            Vec3::new(0.14, 0.11, 0.06),
            Form::Ball,
            FUR,
        ),
        part(
            Vec3::new(0.06, 0.0, 0.33),
            Quat::from_rotation_y(0.12),
            Vec3::new(0.09, 0.09, 0.5),
            Form::Cylinder,
            FUR,
        ),
    ];
    for side in [-1.0, 0.0, 1.0f32] {
        let front = -0.11 + 0.012 * side.abs();
        let toe = Vec3::new(0.1, 0.056, 0.066);
        parts.push(part(
            Vec3::new(front, side * 0.05, TOE_LIFT + toe.z * 0.5),
            Quat::IDENTITY,
            toe,
            Form::Ball,
            FUR,
        ));
        parts.push(part(
            Vec3::new(front - 0.05, side * 0.05, TOE_LIFT + 0.015),
            Quat::from_rotation_y(-0.7),
            Vec3::new(0.05, 0.014, 0.022),
            Form::Ball,
            CLAW,
        ));
        if fur {
            // five tips fanned round the toe's front, down to the ground
            for i in -2..=2 {
                let round = i as f32 * 0.45;
                let out = Vec3::new(-round.cos(), round.sin() * 0.55, 0.0);
                parts.push(part(
                    Vec3::new(front, side * 0.05, TOE_LIFT + 0.012) + out * 0.048,
                    Quat::from_rotation_z(-round) * Quat::from_rotation_y(-0.5),
                    Vec3::new(0.026, 0.006, 0.004),
                    Form::Ball,
                    PALE,
                ));
            }
        }
    }
    parts
}

fn parts(mode: Mode) -> Vec<Part> {
    match mode {
        Mode::Paws | Mode::Fur => {
            let fur = mode == Mode::Fur;
            let mut parts = paw(Vec3::new(0.06, 0.12, 0.0), 0.1, fur);
            parts.extend(paw(Vec3::new(-0.05, -0.12, 0.0), -0.15, fur));
            parts
        }
        Mode::Thin => vec![
            Part {
                at: Vec3::new(0.0, 0.25, 0.4),
                turn: Quat::IDENTITY,
                size: Vec3::new(0.03, 0.03, 0.8),
                form: Form::Cylinder,
                color: CLOTH,
            },
            Part {
                at: Vec3::new(0.0, -0.2, 0.2),
                turn: Quat::from_rotation_z(0.35),
                size: Vec3::new(0.02, 0.4, 0.4),
                form: Form::Box,
                color: CLOTH,
            },
        ],
        Mode::Arm => {
            let part = |at: Vec3, turn: f32, size: Vec3, form: Form, color: [f32; 4]| Part {
                at,
                turn: Quat::from_rotation_x(turn),
                size,
                form,
                color,
            };
            vec![
                // the hips, the waist and a leg
                part(Vec3::new(0.0, 0.0, 0.55), 0.0, Vec3::new(0.26, 0.38, 0.36), Form::Ball, CLOTH),
                part(Vec3::new(0.0, 0.0, 0.8), 0.0, Vec3::new(0.2, 0.26, 0.4), Form::Ball, PALE),
                part(Vec3::new(0.0, 0.0, 0.25), 0.0, Vec3::new(0.18, 0.2, 0.5), Form::Cylinder, PALE),
                // the arm, from the shoulder down to the hand
                part(Vec3::new(-0.2, 0.17, 0.74), 0.18, Vec3::new(0.075, 0.075, 0.6), Form::Ball, PALE),
                part(Vec3::new(-0.22, 0.22, 0.44), 0.1, Vec3::new(0.05, 0.08, 0.14), Form::Ball, PALE),
            ]
        }
        Mode::Cape => {
            let sheet = Vec3::new(0.1, 0.0, 0.3);
            // `round` along the sheet, `off` its middle line
            let part = |round: f32, off: f32, z: f32, size: Vec3, form: Form| Part {
                at: sheet + Vec3::new(round.cos() * off, round.sin() * off, z),
                turn: Quat::IDENTITY,
                size,
                form,
                color: CLOTH,
            };
            vec![
                Part {
                    at: sheet,
                    turn: Quat::IDENTITY,
                    size: Vec3::splat(0.6),
                    form: Form::Sheet,
                    color: PALE,
                },
                part(0.5, 0.275, 0.0, Vec3::new(0.02, 0.02, 0.5), Form::Cylinder),
                part(0.0, 0.265, 0.08, Vec3::splat(0.05), Form::Ball),
                part(-0.6, 0.265, 0.0, Vec3::splat(0.05), Form::Ball),
            ]
        }
        Mode::Round => vec![
            Part {
                at: Vec3::new(0.0, 0.0, 0.3),
                turn: Quat::IDENTITY,
                size: Vec3::splat(0.6),
                form: Form::Ball,
                color: PALE,
            },
            // the belt, 1 cm off the ball at its waist
            Part {
                at: Vec3::new(0.0, 0.0, 0.34),
                turn: Quat::from_rotation_y(0.2),
                size: Vec3::new(0.615, 0.615, 0.05),
                form: Form::Cylinder,
                color: CLOTH,
            },
            Part {
                at: Vec3::new(-0.05, 0.0, 0.57),
                turn: Quat::from_rotation_y(-0.15),
                size: Vec3::new(0.3, 0.3, 0.03),
                form: Form::Cylinder,
                color: CLOTH,
            },
        ],
    }
}

/// The middle of the plate's top.
fn centre() -> Vec3 {
    Vec3::new(100.0, 100.0, height(100.0, 100.0) + 0.9)
}

/// The capture's view, eye and target: down at the parts, from as near as a
/// resident looks at their own feet.
fn view_of(mode: Mode, near: bool) -> (Vec3, Vec3) {
    let c = centre();
    let (back, up, look) = match mode {
        Mode::Paws | Mode::Fur => (0.95, 0.7, 0.04),
        Mode::Thin => (1.5, 1.0, 0.12),
        Mode::Round => (1.5, 0.75, 0.3),
        Mode::Cape => (1.1, 0.7, 0.3),
        Mode::Arm => (1.3, 0.85, 0.58),
    };
    let (eye, target) = (c + Vec3::new(-back, 0.0, up), c + Vec3::Z * look);
    if near {
        // at the toes of the nearer paw, or at what the scene is about
        let target = match mode {
            Mode::Paws | Mode::Fur => c + Vec3::new(-0.17, -0.1, 0.02),
            Mode::Thin | Mode::Round | Mode::Cape | Mode::Arm => target,
        };
        (target + (eye - c - Vec3::Z * look) / 3.0, target)
    } else {
        (eye, target)
    }
}

pub fn view() -> Option<(Vec3, Vec3)> {
    mode().map(|(mode, near)| view_of(mode, near))
}

pub fn materials() -> [(Uuid, aurora_assets::PbrMaterial); 1] {
    [(
        SHEET,
        aurora_assets::PbrMaterial {
            base_color_factor: PALE,
            metallic_factor: 0.0,
            roughness_factor: 0.9,
            double_sided: true,
            ..Default::default()
        },
    )]
}

/// The face of `volume` that goes round: of those that stand upright, the one
/// of the most points.
fn round_face(volume: &aurora_prim::VolumeParams) -> Option<u8> {
    let mesh = aurora_prim::generate_volume(volume, 2.0);
    let upright = mesh
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f.normals.iter().all(|n| n[2].abs() < 0.5));
    upright.max_by_key(|(_, f)| f.normals.len()).map(|(i, _)| i as u8)
}

pub fn events() -> Vec<NetEvent> {
    let Some((mode, _)) = mode() else {
        return Vec::new();
    };
    let top = centre();
    let mut objects = vec![prim(
        FIRST_ID,
        top - Vec3::Z * (PLATE.z * 0.5),
        Quat::IDENTITY,
        PLATE,
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.72, 0.72, 0.78, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )];
    for (i, part) in parts(mode).into_iter().enumerate() {
        let form = match part.form {
            Form::Ball => shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0),
            Form::Cylinder => shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0),
            Form::Box => shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
            // (the cut, in 50,000ths: the half at y > 0)
            Form::Sheet => shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 25_000),
        };
        let (turn, color, render_materials) = if part.form == Form::Sheet {
            // the other faces are clear
            (
                Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
                [1.0, 1.0, 1.0, 0.0],
                round_face(&form).map(|face| (face, SHEET)).into_iter().collect(),
            )
        } else {
            (part.turn, part.color, Vec::new())
        };
        objects.push(prim(
            FIRST_ID + 1 + i as u32,
            top + part.at,
            turn,
            part.size,
            form,
            te(color, 0, false, 0.0),
            ExtraParams {
                render_materials,
                ..Default::default()
            },
            "",
        ));
    }
    log::info!("demo contact shadows: {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_comes_from_its_name() {
        assert_eq!(mode_named("1"), Some((Mode::Paws, false)));
        assert_eq!(mode_named(" paws "), Some((Mode::Paws, false)));
        assert_eq!(mode_named("thin"), Some((Mode::Thin, false)));
        assert_eq!(mode_named("round"), Some((Mode::Round, false)));
        assert_eq!(mode_named("cape"), Some((Mode::Cape, false)));
        assert_eq!(mode_named("arm"), Some((Mode::Arm, false)));
        assert_eq!(mode_named("fur"), Some((Mode::Fur, false)));
        assert_eq!(mode_named("paws:near"), Some((Mode::Paws, true)));
        assert_eq!(mode_named("paws:far"), None);
        assert_eq!(mode_named("0"), None);
    }

    /// The face of the sheet that is drawn is its round side, not an end nor
    /// the cut: its normals turn half a round.
    #[test]
    fn the_sheet_is_the_round_side_of_half_a_cylinder() {
        let volume = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 25_000);
        let face = round_face(&volume).expect("a round side");
        let normals = &aurora_prim::generate_volume(&volume, 2.0).faces[usize::from(face)].normals;
        let along = |sign: f32| normals.iter().any(|n| n[0] * sign > 0.9);
        assert!(along(1.0) && along(-1.0) && normals.iter().any(|n| n[1] > 0.9), "{normals:?}");
        assert!(normals.iter().all(|n| n[1] > -0.2), "the half at y > 0: {normals:?}");
    }

    #[test]
    fn the_parts_stand_on_the_plate_and_the_toes_over_it() {
        for mode in [Mode::Paws, Mode::Fur, Mode::Thin, Mode::Round, Mode::Cape, Mode::Arm] {
            for p in parts(mode) {
                assert!(p.at.truncate().length() + p.size.max_element() * 0.5 < PLATE.x * 0.5, "{p:?}");
                assert!(p.at.z > 0.0, "{p:?}");
            }
            // the view looks down at them from in front
            for near in [false, true] {
                let (eye, target) = view_of(mode, near);
                assert!(eye.x < target.x && eye.z > target.z && eye.distance(target) < 2.5);
            }
        }
        let claws: Vec<Part> = parts(Mode::Paws).into_iter().filter(|p| p.color == CLAW).collect();
        assert_eq!(claws.len(), 6);
        // a claw's tip is off the ground, and lower than the toe is high
        for c in claws {
            let low = c.at.z - (c.turn * Vec3::X * c.size.x * 0.5).z.abs() - c.size.z * 0.5;
            assert!(low > 0.0 && low < TOE_LIFT, "{low}");
        }
    }
}
