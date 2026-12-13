//! The side rule of the flat snow's facing beside deep snow (env.wgsl
//! `rain_depth_side` and `rain_depth_normal`), twinned here so its cases are
//! tested.

type V = [f32; 3];

fn len2(v: V) -> f32 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// env.wgsl `rain_depth_side`: the side whose neighbour is not deep snow,
/// else the nearer.
fn side(ahead: V, back: V, ahead_deep: bool, back_deep: bool) -> V {
    if ahead_deep != back_deep {
        return if ahead_deep { back } else { ahead };
    }
    if len2(ahead) < len2(back) { ahead } else { back }
}

/// env.wgsl `rain_depth_normal` past the depth reads: up between deep
/// snow's pixels, else the cross of the two sides, facing up.
fn facing(r: V, l: V, d: V, u: V, deep: [bool; 4]) -> V {
    if (deep[0] && deep[1]) || (deep[2] && deep[3]) {
        return [0.0, 0.0, 1.0];
    }
    let n = cross(side(r, l, deep[0], deep[1]), side(d, u, deep[2], deep[3]));
    let s = len2(n).sqrt();
    let n = [n[0] / s, n[1] / s, n[2] / s];
    if n[2] < 0.0 { [-n[0], -n[1], -n[2]] } else { n }
}

// level ground, 1 cm a pixel; deep snow's surface 25 cm over it
const FLAT_R: V = [0.01, 0.0, 0.0];
const FLAT_D: V = [0.0, 0.01, 0.0];
const STEP_R: V = [0.01, 0.0, 0.25];

#[test]
fn beside_the_layer_the_side_away_from_it_is_taken() {
    // the neighbour ahead is on the layer: its step is skipped though nearer
    let near_step: V = [0.001, 0.0, 0.002];
    assert_eq!(side(near_step, FLAT_R, true, false), FLAT_R);
    assert_eq!(side(FLAT_R, near_step, false, true), FLAT_R);
}

#[test]
fn away_from_the_layer_the_nearer_side_is_taken() {
    let far: V = [0.01, 0.0, 0.3];
    assert_eq!(side(FLAT_R, far, false, false), FLAT_R);
    assert_eq!(side(far, FLAT_R, false, false), FLAT_R);
}

#[test]
fn flat_snow_by_the_layer_faces_up() {
    // the layer's step on the right is nearer than a kerb on the left
    let kerb: V = [0.01, 0.0, 0.4];
    let n = facing(STEP_R, kerb, FLAT_D, FLAT_D, [true, false, false, false]);
    assert!(n[2] < 0.99, "the kerb side, not the layer's: {n:?}");
    let n = facing(STEP_R, FLAT_R, FLAT_D, FLAT_D, [true, false, false, false]);
    assert!(n[2] > 0.999, "level ground faces up beside the layer: {n:?}");
}

#[test]
fn a_sliver_between_layer_pixels_faces_up() {
    assert_eq!(facing(STEP_R, STEP_R, FLAT_D, FLAT_D, [true, true, false, false]), [0.0, 0.0, 1.0]);
    assert_eq!(facing(FLAT_R, FLAT_R, STEP_R, STEP_R, [false, false, true, true]), [0.0, 0.0, 1.0]);
}
