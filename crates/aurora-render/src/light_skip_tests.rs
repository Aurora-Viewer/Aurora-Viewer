//! The lighting's shortcuts (common.wgsl `light_skip`, `read_skip`) leave the
//! image as it is: the production lighting functions, run on the GPU with
//! and without what the shortcuts leave out. Nor does one walk of the lamps
//! for a legacy face's colour and highlights (object.wgsl `legacy_local`)
//! in the place of one for each.
use crate::blend_tests::{evaluate, frame_accessors, shader_function};

/// Once the highest tap fails to clear the bias, none of the seven
/// shorter taps can contribute either. Check both sides of the boundary.
#[test]
fn normal_map_occlusion_skips_only_zero_angles_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let fast = shader_function(&common, "normal_map_occlusion_of", &["PI"]);
    assert!(fast.contains("scale * rise < 0.04999"));
    let full = shader_function(&common, "normal_map_occlusion_of", &[])
        .replace("normal_map_occlusion_of", "full")
        .replace("scale * rise < 0.04999", "rise < 1e-7");
    let source = fast
        + &full
        + "
fn rule(v: vec4<f32>) -> f32 {
    let n = vec3<f32>(0, 0, 1);
    let m = vec3<f32>(1, 0, 0);
    let dx = vec3<f32>(v.x, 0, 0);
    let dy = vec3<f32>(0, v.x, 0);
    let a = normal_map_occlusion_of(n, m, dx, dy, v.y);
    let b = full(n, m, dx, dy, v.y);
    return select(-1.0, a, abs(a - b) <= 1e-6);
}";
    let mut cases = Vec::new();
    for z in [0.01_f32, 1.0, 2.5, 5.0, 25.0, 128.0, 512.0] {
        let scale = (500.0 / z).min(200.0);
        for height in [0.0, 1e-8, 0.01, 0.04998, 0.04999, 0.05, 0.05001, 0.08, 1.0, 4.0] {
            cases.push([height / scale, z, height, 0.0]);
        }
    }
    let Some(results) = evaluate(&source, &cases) else { return };
    for (case, value) in cases.iter().zip(results) {
        assert!((0.0..=1.0).contains(&value), "{case:?} disagrees with all taps");
        if case[2] < 0.04999 {
            assert_eq!(value, 0.0, "{case:?}");
        } else if case[2] > 0.06 {
            assert!(value > 0.0, "{case:?}");
        }
    }
}

/// The source of the shader struct `name`.
pub(crate) fn shader_struct(shader: &str, name: &str) -> String {
    let start = shader
        .find(&format!("struct {name} {{"))
        .unwrap_or_else(|| panic!("production struct {name}"));
    let end = start + shader[start..].find("\n}").expect("struct end") + 2;
    format!("{}\n", &shader[start..end])
}

/// What stands for the frame and its lookups around the production
/// lighting functions: one point light, one projector with an ambiance (the
/// `lamps` lit, of the four of `frame.lights`), a probe's ambiance (and its
/// reflection once `reflection_probe` is set), and counts of the screen and
/// probe lookups, of the sky's reflections and of the reflected rays'
/// occlusions made.
pub(crate) fn surroundings(common: &str) -> String {
    let mut source = String::from(
        "struct Frame {
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ground_color: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
    soft: vec4<f32>,
    curvature: vec4<f32>,
    light_mode: vec4<u32>,
    lights: array<Light, 4>,
    projectors: array<ProjectorLight, 4>,
}
var<private> frame: Frame = Frame(
    vec4<f32>(), vec4<f32>(), vec4<f32>(), vec4<f32>(), vec4<f32>(), vec4<f32>(), vec4<f32>(), vec4<u32>(),
    array<Light, 4>(
        Light(vec4<f32>(1.0, 2.0, 3.0, 10.0), vec4<f32>(3.0, 2.0, 1.0, 0.5)),
        Light(vec4<f32>(-1.0, 0.5, 1.0, 10.0), vec4<f32>(1.0, 0.5, 2.0, 0.5)),
        Light(), Light(),
    ),
    array<ProjectorLight, 4>(),
);
// the bits of the point lights lit, and of the projectors, and what the
// traced shadows leave of the point lights
var<private> lamps: vec2<u32> = vec2<u32>(1u, 2u);
var<private> lamps_share: vec3<f32> = vec3<f32>(1.0);
var<private> sun_glass: vec3<f32> = vec3<f32>(1.0);
var<private> shade_pbr_local: vec3<f32> = vec3<f32>(0.0);
var<private> lamps_taken: vec3<f32> = vec3<f32>(0.0);
var<private> lamps_left: f32 = 1.0;
var<private> legacy_probe_want: u32 = 0u;
var<private> legacy_probe_lod: f32 = 0.0;
var<private> legacy_probe_gloss: vec4<f32> = vec4<f32>(0.0);
var<private> legacy_probe_env: vec4<f32> = vec4<f32>(0.0);
var<private> classic_mode: bool = true;
const BLEND_DIFFUSE: bool = false;
const FOLD_BLEND_POINTS: bool = false;
var<private> lookups: u32 = 0u;
var<private> sky_reads: u32 = 0u;
var<private> ray_reads: u32 = 0u;
var<private> reflection_probe: bool = false;
const PI: f32 = 3.14159265359;
",
    );
    for name in [
        "Light",
        "ProjectorLight",
        "LightWalk",
        "LightAt",
        "ProbeLookup",
        "ProbePair",
        "LLAtmos",
    ] {
        source += &shader_struct(common, name);
    }
    source += "
fn light_walk(world_pos: vec3<f32>, frag: vec2<f32>) -> LightWalk {
    return LightWalk(vec2<u32>(lamps.x, 0u), vec2<u32>(lamps.y, 0u), 0u, 0u, 0u, 0u);
}
// (the frame uniform's lights: no long list, light_list.rs)
const LIGHTS_PATH: bool = false;
const WALK_PROJECTORS: u32 = 0x10000000u;
fn lights_listed() -> bool { return false; }
fn next_listed(walk: ptr<function, LightWalk>) -> i32 { return -1; }
fn first_lights(walk: ptr<function, LightWalk>) {}
fn walk_first(walk: LightWalk, i: i32) -> bool { return true; }
fn highlight_most(i: i32, color: vec3<f32>) -> f32 { return 1.0; }
fn strongest_of(i: i32) -> f32 { return 1.0; }
fn beam_counts(at: u32, beam: u32) -> u32 { return 0u; }
fn frame_light(i: i32) -> Light { return frame.lights[i]; }
fn frame_projector(i: i32) -> ProjectorLight { return frame.projectors[i]; }
fn local_share(frag: vec2<f32>) -> vec3<f32> { return lamps_share; }
fn shared_light(i: i32, share: vec3<f32>) -> Light {
    var lt = frame.lights[i];
    lt.color_falloff = vec4<f32>(lt.color_falloff.rgb * share, lt.color_falloff.w);
    return lt;
}
fn projector_at(i: i32, world_pos: vec3<f32>, n: vec3<f32>, frag: vec2<f32>) -> LightAt {
    let lt = frame.lights[i];
    var at: LightAt;
    at.atten = lt.color_falloff.w;
    at.l = normalize(lt.pos_radius.xyz - world_pos);
    at.color = lt.color_falloff.rgb;
    at.shadow = 0.7;
    at.projector = true;
    return at;
}
fn projector_ambiance(at: LightAt, nl: f32, lit: f32) -> vec3<f32> { return vec3<f32>(0.3, 0.2, 0.1); }
fn ll_classic_mode() -> bool { return classic_mode; }
fn colored_sky_ambient() -> bool { return true; }
fn screen_ao(frag: vec2<f32>) -> f32 { lookups += 1u; return 0.8; }
fn screen_sky(frag: vec2<f32>) -> f32 { lookups += 1u; return 0.9; }
fn screen_indirect(frag: vec2<f32>) -> vec3<f32> { lookups += 1u; return vec3<f32>(0.02, 0.03, 0.05); }
fn specular_occlusion(frag: vec2<f32>, r: vec3<f32>, roughness: f32, otherwise: f32) -> f32 {
    ray_reads += 1u;
    return otherwise * 0.7;
}
fn sky_color(dir: vec3<f32>) -> vec3<f32> { sky_reads += 1u; return vec3<f32>(0.3, 0.5, 0.9); }
fn probes_on() -> bool { return true; }
fn probe_point(world_pos: vec3<f32>, n: vec3<f32>) -> vec3<f32> { return world_pos; }
fn probe_max_lod() -> f32 { return 5.0; }
fn probe_pass_ambiance() -> f32 { return 1.0; }
fn traced_ambient() -> f32 { return 1.0; }
fn traced_bounced() -> f32 { return 1.0; }
fn larger_bounce() -> bool { return true; }
var<private> capture_sky: vec3<f32> = vec3<f32>(0.0);
fn probe_pass_radiance() -> f32 { return 1.0; }
fn sample_probes_pair(pos: vec3<f32>, frag: vec2<f32>, a: ProbeLookup, b: ProbeLookup, want_b: bool, automatic: bool,
                      amblit: vec3<f32>) -> ProbePair {
    lookups += 1u;
    // an ambiance, and no reflection probe unless asked for: the sky's
    // reflection, which the sun's shadow dims
    return ProbePair(vec4<f32>(0.2, 0.3, 0.4, 1.0), select(vec4<f32>(0.0), vec4<f32>(0.6, 0.5, 0.4, 1.0), reflection_probe),
                     vec3<f32>(0.1));
}
fn mirror_tap(world_pos: vec3<f32>, r: vec3<f32>, gloss: f32) -> vec4<f32> { return vec4<f32>(0.0); }
// a normal `angle` away from the sun's direction
fn normal_at(angle: f32) -> vec3<f32> {
    let sun = normalize(frame.sun_dir.xyz);
    return cos(angle) * sun + sin(angle) * normalize(cross(sun, vec3<f32>(0.0, 0.0, 1.0)));
}
// the same light, to the rounding: Metal's compiler may contract the
// products and sums of two copies of one function differently (a face in a
// penumbra differed by that on an Apple GPU, its neighbour in full shadow
// did not), where Vulkan gives the same bits
fn same(a: vec3<f32>, b: vec3<f32>) -> bool {
    return all(abs(a - b) <= 1e-5 * max(abs(a), abs(b)) + vec3<f32>(1e-6));
}
";
    for name in [
        "grey_of",
        "larger_of",
        "ambient_with_bounce",
        "projector_walk",
        "next_light",
        "ll_light_atten",
        "d_ggx",
        "v_smith",
        "f_schlick",
        "env_brdf",
        "lamp_glint",
        "lamp_given",
        "lamps_leave",
        "darkened",
        "pbr_local_light",
        "ll_diffuse_light",
        "srgb_to_linear",
        "ll_linear_to_srgb",
        "ll_ambient_lighting",
        "ll_ssao",
        "ll_local_scale",
        "classic_shadowed",
    ] {
        source += &shader_function(common, name, &[]);
    }
    source
        + &shader_function(common, "light_skip", &["LIGHT_SKIP_OFF"])
        + &shader_function(common, "read_skip", &["READ_SKIP_OFF"])
        + &frame_accessors(common, &["frame_soft", "frame_light_mode_w"])
}

/// (angle of the normal from the sun, shadow, third value, grey of the
/// colour): normals from facing the sun to facing away, the right angle and
/// its neighbours included, in full shadow, in penumbra and in the light,
/// black and coloured.
fn faces(third: &[f32]) -> Vec<[f32; 4]> {
    let quarter = std::f32::consts::FRAC_PI_2;
    let angles = [
        0.0,
        0.6,
        1.2,
        quarter - 1e-3,
        quarter - 1e-6,
        quarter,
        quarter + 1e-6,
        quarter + 1e-3,
        2.0,
        2.6,
        std::f32::consts::PI,
    ];
    let mut faces = Vec::new();
    for angle in angles {
        for shadow in [0.0, 0.37, 1.0] {
            for &third in third {
                for grey in [0.0, 0.5] {
                    faces.push([angle, shadow, third, grey]);
                }
            }
        }
    }
    faces
}

const SAME: u32 = 1;
const UNSHADOWED: u32 = 2;
const NOTHING: u32 = 4;
const AWAY: u32 = 8;

/// Under a classic sky, a legacy face turned away from the sun takes the
/// same sun and sky light whatever its shadow, and a black one takes no
/// light at all, local lights included: `shade_material` looks the shadow
/// up for neither and leaves the black one's lighting out. A face in the
/// sun still takes its shadow.
#[test]
fn a_classic_sky_lights_a_face_away_from_the_sun_or_black_the_same_without_its_shadow_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = surroundings(&common)
        + &shader_function(&common, "ll_classic_sun_ambient", &[])
        + &shader_function(&common, "ll_local_diffuse", &[])
        + "
// v: the normal's angle from the sun, the shadow, the mode (0 classic, 1
// linear) plus the share of the light a shadow lets through, the grey
fn rule(v: vec4<f32>) -> f32 {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    frame.soft = vec4<f32>(0.0, fract(v.z), 0.0, 0.0);
    classic_mode = v.z < 1.0;
    sun_glass = vec3<f32>(0.9, 0.8, 0.7);
    let a = LLAtmos(vec3<f32>(1.2, 1.1, 0.9), vec3<f32>(0.3, 0.35, 0.5), vec3<f32>(0.01), vec3<f32>(0.9));
    let n = normal_at(v.x);
    let base = vec3<f32>(v.w, v.w * 0.5, v.w * 0.25);
    let shadowed = ll_classic_sun_ambient(base, n, v.y, vec2<f32>(0.0), a);
    let lit = ll_classic_sun_ambient(base, n, 1.0, vec2<f32>(0.0), a);
    let local = ll_local_diffuse(base, n, vec3<f32>(0.0), vec2<f32>(0.0));
    var out = 0u;
    if (same(shadowed, lit)) { out |= 2u; }
    if (all(shadowed == vec3<f32>(0.0)) && all(local == vec3<f32>(0.0))) { out |= 4u; }
    // (as shade_material asks it under a classic sky)
    if (dot(n, frame.sun_dir.xyz) <= 0.0) { out |= 8u; }
    return f32(out);
}";
    assert!(
        object.contains("if (!(black || (plain && dot(m.n, frame.sun_dir.xyz) <= 0.0))) {"),
        "shade_material asks the question the rule above answers"
    );
    let faces = faces(&[0.0, 0.4, 1.0, 1.4]);
    let Some(results) = evaluate(&source, &faces) else {
        return;
    };
    let mut away = 0;
    for (face, result) in faces.iter().zip(&results) {
        let result = *result as u32;
        let black = face[3] == 0.0;
        if result & AWAY != 0 {
            away += 1;
            assert_ne!(result & UNSHADOWED, 0, "away from the sun, the shadow changes nothing: {face:?}");
        }
        assert_eq!(result & NOTHING != 0, black, "a black face alone takes no light: {face:?}");
        if black {
            assert_ne!(result & UNSHADOWED, 0, "black, the shadow changes nothing: {face:?}");
        }
    }
    assert!(away >= faces.len() / 3, "faces turned away are among them: {away}");
    // the face in the sun, coloured: its full shadow shows unless the
    // shadow intensity is zero (frame.soft.y 1 would lift it away)
    for (face, result) in faces.iter().zip(&results) {
        if face[0] == 0.0 && face[1] == 0.0 && face[3] > 0.0 {
            assert_eq!(*result as u32 & UNSHADOWED, 0, "in the sun, the shadow dims: {face:?}");
        }
    }
}

/// Under a sky with a probe ambiance (`shade_pbr`, a legacy face): turned
/// away from the sun, the same light whatever its shadow; black, the same
/// light with and without the shortcut, which makes none of the screen and
/// probe lookups; and the shortcut never changes a result.
#[test]
fn a_probe_sky_lights_a_legacy_face_away_from_the_sun_or_black_the_same_with_less_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = surroundings(&common)
        + &shader_function(&common, "shade_pbr", &[])
        + "
// v: the normal's angle from the sun, the shadow, 1 for a PBR face, the grey
fn rule(v: vec4<f32>) -> f32 {
    frame.sun_dir = vec4<f32>(0.3, -0.5, 0.8, 1.0);
    frame.sun_color = vec4<f32>(2.0, 1.8, 1.5, 1.0);
    frame.ground_color = vec4<f32>(0.1, 0.09, 0.08, 1.0);
    frame.sky_horizon = vec4<f32>(0.5, 0.6, 0.7, 1.0);
    frame.sky_zenith = vec4<f32>(0.2, 0.3, 0.6, 1.0);
    sun_glass = vec3<f32>(0.9, 0.8, 0.7);
    let n = normal_at(v.x);
    let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
    let base = vec3<f32>(v.w, v.w * 0.5, v.w * 0.25);
    let legacy = v.z < 0.5;
    frame.light_mode = vec4<u32>(0u, 0u, 0u, LIGHT_SKIP_OFF);
    let whole = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, view, vec3<f32>(0.0), v.y, vec2<f32>(0.0), legacy);
    let whole_local = shade_pbr_local;
    let lit = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, view, vec3<f32>(0.0), 1.0, vec2<f32>(0.0), legacy);
    frame.light_mode = vec4<u32>(0u);
    lookups = 0u;
    let skipped = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, view, vec3<f32>(0.0), v.y, vec2<f32>(0.0), legacy);
    var out = 0u;
    if (same(whole, skipped) && same(whole_local, shade_pbr_local)) { out |= 1u; }
    if (same(whole, lit)) { out |= 2u; }
    if (lookups == 0u) { out |= 4u; }
    // (as shade_material asks it under such a sky)
    if (dot(n, normalize(frame.sun_dir.xyz)) <= 0.0) { out |= 8u; }
    return f32(out);
}";
    assert!(
        object.contains("if (!(black || (plain && dot(m.n, normalize(frame.sun_dir.xyz)) <= 0.0))) {"),
        "shade_material asks the question the rule above answers"
    );
    let faces = faces(&[0.0, 1.0]);
    let Some(results) = evaluate(&source, &faces) else {
        return;
    };
    for (face, result) in faces.iter().zip(&results) {
        let result = *result as u32;
        let (legacy, black) = (face[2] == 0.0, face[3] == 0.0);
        assert_ne!(result & SAME, 0, "the shortcut changes no result: {face:?}");
        if legacy && (black || result & AWAY != 0) {
            assert_ne!(result & UNSHADOWED, 0, "the shadow changes nothing: {face:?}");
        }
        assert_eq!(
            result & NOTHING != 0,
            legacy && black,
            "a black legacy face alone skips the lookups: {face:?}"
        );
        if face[0] == 0.0 && face[1] == 0.0 && !black {
            assert_eq!(result & UNSHADOWED, 0, "in the sun, the shadow dims: {face:?}");
        }
    }
    // a PBR face reads its shadow for its reflection too, turned away or
    // black: it is not `plain` and keeps its lookup
    let reflecting = faces
        .iter()
        .zip(&results)
        .any(|(face, result)| face[2] == 1.0 && face[1] == 0.0 && *result as u32 & (AWAY | UNSHADOWED) == AWAY);
    assert!(reflecting, "the shadow dims what a PBR face turned away reflects");
}

/// The shortcuts make no value that is not a finite number. They add no sum,
/// no division and no power: a normal, a sun direction, a shadow or a colour
/// that is not a number, or infinite, only reaches their comparisons, and
/// what they put in place of a lookup is a constant. Injected here in a
/// plain face under both skies: where the whole lighting gave a finite
/// colour the shortcuts give the same, and where they differ it is the whole
/// lighting that was not finite (zero times a shadow that is not a number).
#[test]
fn the_shortcuts_make_no_value_that_is_not_finite_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = surroundings(&common)
        + &shader_function(&common, "ll_classic_sun_ambient", &[])
        + &shader_function(&common, "ll_local_diffuse", &[])
        + &shader_function(&common, "shade_pbr", &[])
        + &shader_function(&object, "not_finite", &[])
        + "
// v: the normal's angle from the sun, the shadow read, the case (1 a sky
// with a probe ambiance, 2 no sun direction, LIGHT_SKIP_OFF as the frame
// holds it for the whole lighting; from 4 on, what is read back: the whole
// lighting's three components, the shortcuts' three, whether something not
// finite was injected), the grey. Judged on the CPU: with both colours'
// tests in it, NVIDIA's compiler took every value for a finite one
fn rule(v: vec4<f32>) -> f32 {
    let which = u32(v.z);
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    let n = normal_at(v.x);
    if ((which & 2u) != 0u) {
        frame.sun_dir = vec4<f32>(0.0);
    }
    frame.sun_color = vec4<f32>(2.0, 1.8, 1.5, 1.0);
    frame.ground_color = vec4<f32>(0.1, 0.09, 0.08, 1.0);
    frame.sky_horizon = vec4<f32>(0.5, 0.6, 0.7, 1.0);
    frame.sky_zenith = vec4<f32>(0.2, 0.3, 0.6, 1.0);
    frame.soft = vec4<f32>(0.0, 0.5, 0.0, 0.0);
    sun_glass = vec3<f32>(0.9, 0.8, 0.7);
    let base = vec3<f32>(v.w, v.w * 0.5, v.w * 0.25);
    // (shade_material: `black`, and the shadow it hands on, max(shadow, unlit))
    let black = all(base == vec3<f32>(0.0));
    var before: vec3<f32>;
    var after = vec3<f32>(0.0);
    if ((which & 1u) == 0u) {
        let a = LLAtmos(vec3<f32>(1.2, 1.1, 0.9), vec3<f32>(0.3, 0.35, 0.5), vec3<f32>(0.01), vec3<f32>(0.9));
        var shadow = 1.0;
        if (!(black || dot(n, frame.sun_dir.xyz) <= 0.0)) {
            shadow = v.y;
        }
        before = ll_classic_sun_ambient(base, n, max(v.y, 0.0), vec2<f32>(0.0), a)
            + ll_local_diffuse(base, n, vec3<f32>(0.0), vec2<f32>(0.0));
        if (!black) {
            after = ll_classic_sun_ambient(base, n, max(shadow, 0.0), vec2<f32>(0.0), a)
                + ll_local_diffuse(base, n, vec3<f32>(0.0), vec2<f32>(0.0));
        }
    } else {
        let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
        var shadow = 1.0;
        if (!(black || dot(n, normalize(frame.sun_dir.xyz)) <= 0.0)) {
            shadow = v.y;
        }
        // (the switch read from the input, both times: one copy of
        // shade_pbr, not one compiled for each state)
        frame.light_mode = vec4<u32>(0u, 0u, 0u, which & LIGHT_SKIP_OFF);
        before = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, view, vec3<f32>(0.0), max(v.y, 0.0), vec2<f32>(0.0), true);
        frame.light_mode = vec4<u32>(0u, 0u, 0u, which & (LIGHT_SKIP_OFF << 1u));
        after = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, view, vec3<f32>(0.0), max(shadow, 0.0), vec2<f32>(0.0), true);
    }
    let read = (which >> 2u) & 7u;
    if (read == 6u) { return f32(not_finite(v.x) || not_finite(v.y) || not_finite(v.w)); }
    if (read >= 3u) { return after[read - 3u]; }
    return before[read];
}";
    const LIGHT_SKIP_OFF: f32 = 2048.0;
    assert!(common.contains("const LIGHT_SKIP_OFF: u32 = 0x800u;"), "the switch the cases carry");
    let mut cases = Vec::new();
    for angle in [0.0, 1.2, 2.0, f32::NAN] {
        for shadow in [0.37, f32::NAN, f32::INFINITY] {
            for case in [0.0, 1.0, 2.0, 3.0] {
                for grey in [0.0, 0.5, f32::NAN, f32::INFINITY] {
                    cases.push([angle, shadow, case + LIGHT_SKIP_OFF, grey]);
                }
            }
        }
    }
    let reads: Vec<[f32; 4]> = cases
        .iter()
        .flat_map(|c| (0..7u8).map(|read| [c[0], c[1], c[2] + 4.0 * f32::from(read), c[3]]))
        .collect();
    let Some(results) = evaluate(&source, &reads) else {
        return;
    };
    for (case, read) in cases.iter().zip(results.as_chunks::<7>().0) {
        let [before, after, injected] = [&read[..3], &read[3..6], &read[6..]];
        assert_eq!(
            injected[0] != 0.0,
            !(case[0].is_finite() && case[1].is_finite() && case[3].is_finite()),
            "what is injected reaches the shader and is seen there: {case:?}"
        );
        if before.iter().all(|c| c.is_finite()) {
            assert!(
                after.iter().all(|c| c.is_finite()),
                "the shortcuts make no value that is not finite: {case:?}, {after:?}"
            );
            // (`same`, in `surroundings`)
            let same = before
                .iter()
                .zip(after)
                .all(|(a, b)| (a - b).abs() <= 1e-5 * a.abs().max(b.abs()) + 1e-6);
            assert!(same, "nor change a finite one: {case:?}, {before:?}, {after:?}");
        }
    }
    let finite = results
        .as_chunks::<7>()
        .0
        .iter()
        .filter(|r| r[..3].iter().all(|c| c.is_finite()))
        .count();
    assert!((1..cases.len()).contains(&finite), "both kinds are met: {finite}");
}

/// What makes a face `plain` in `shade_material`: without highlights nor
/// environment, the legacy lighting returns before it reads the shadow, the
/// lights or the probes, and the local highlights before the lights. (In one
/// walk with the colour, `legacy_local`, they add nothing to such a face:
/// `one_walk_of_the_lamps_lights_a_legacy_face_as_two_gpu`.)
#[test]
fn a_face_without_shine_leaves_the_legacy_lighting_before_any_lookup() {
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let body = |name: &str| {
        let function = shader_function(&object, name, &[]);
        function[function.find(") -> vec3<f32> {\n").expect("the function's body")..].to_owned()
    };
    let light = body("legacy_light");
    let leaves = light
        .find("if (spec.a <= 0.0 && env <= 0.0) {\n        return mix(col, base, unlit);\n    }")
        .expect("legacy_light's early return");
    for lookup in ["shadow", "sky_color", "sample_probes_pair", "mirror_tap", "legacy_glare"] {
        assert!(light.find(lookup).expect(lookup) > leaves, "{lookup} comes after the return");
    }
    let spec = body("legacy_local_spec");
    let leaves = spec
        .find("if (spec.a <= 0.0 && env <= 0.0) {\n        return col;\n    }")
        .expect("legacy_local_spec's early return");
    for lookup in ["light_walk", "add_light_glare"] {
        assert!(spec.find(lookup).expect(lookup) > leaves, "{lookup} comes after the return");
    }
    // and `plain` is those two conditions, on a legacy face that is lit
    assert!(object.contains(
        "let pbr_lit = !BLEND_DIFFUSE && (kind == FLAG_PBR || (kind == 0u && (rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0));"
    ));
    assert!(object.contains(
        "let plain = light_skip() && !pbr_lit && (rec.flags.x & FLAG_FULLBRIGHT) == 0u && m.legacy_spec.a <= 0.0 && m.legacy_env <= 0.0;"
    ));
    assert!(object.contains("if (pbr_lit) {"));
    assert!(object.contains("let legacy = !pbr_lit;"));
}

/// Snow adds gloss even to a PBR face. Under a sky with probe ambiance
/// shade_pbr used its radiance lookup for the PBR material itself. Only a
/// legacy face can reuse it for the gloss, including a cached miss.
#[test]
fn snow_on_a_pbr_face_samples_its_own_glossy_probe_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let shade = shader_function(&object, "shade_material", &[]);
    let start = shade.find("col = legacy_light(col - m.emissive,").expect("probe sky lighting");
    let call = &shade[start..=start + shade[start..].find(';').expect("end of call")];
    let mut source = surroundings(&common) + &shader_struct(&object, "Material");
    source += &shader_function(
        &common,
        "frame_light_mode_z",
        &["FOLD_MORE", "MORE_MODES", "FOLD_LIGHT_MODE_Z", "DEBUG_PATH"],
    );
    source += &shader_function(&object, "legacy_light", &["LEGACY_NAN_CHECK"]);
    for name in ["ll_light_func", "ll_spec"] {
        source += &shader_function(&object, name, &[]);
    }
    source += "
var<private> legacy_glare: f32 = 0.0;
fn legacy_finite(x: f32) -> f32 { return x; }
fn legacy_finite3(c: vec3<f32>) -> vec3<f32> { return c; }
struct Input { world_pos: vec3<f32>, clip: vec4<f32> }
fn rule(data: vec4<f32>) -> f32 {
    let legacy = data.x > 0.0;
    // The same reflection as a direct lookup in surroundings, or no hit.
    legacy_probe_gloss = vec4<f32>(0.2, 0.3, 0.4, data.y);
    var in: Input;
    var m: Material;
    m.legacy_spec = vec4<f32>(0.04, 0.04, 0.045, 0.35);
    m.n = vec3<f32>(0.0, 0.0, 1.0);
    frame.sun_dir = vec4<f32>(m.n, 1.0);
    let v = vec3<f32>(1.0, 0.0, 0.0);
    let sh = 1.0;
    var col = vec3<f32>(0.0);
";
    source += call;
    source += "
    // A cached hit needs no reads. A cached miss needs the sky, and
    // snow on PBR needs a separate probe walk that succeeds here.
    if (lookups != select(1u, 0u, legacy && data.y > 0.0)) { return -1.0; }
    return col.r;
}";
    let Some(light) = evaluate(&source, &[[0.0; 4], [1.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]]) else {
        return;
    };
    let [snow, hit, miss] = light[..] else { unreachable!() };
    assert!(snow > 0.0 && hit > 0.0 && miss > 0.0, "wrong number of lookups: {light:?}");
    assert!((snow - hit).abs() < 1e-6 && (snow - miss).abs() > 1e-5, "{light:?}");
}

/// One walk of the lamps everywhere but on a Mac, whose compiler has not
/// been tried with it, unless AURORA_LAMP_WALKS says otherwise; the source
/// with two walks is the source with that one line changed.
#[test]
fn a_mac_keeps_the_two_walks_of_the_lamps() {
    for (asked, mac, one) in [
        (None, false, true),
        (None, true, false),
        (Some("1"), true, true),
        (Some(" 2 "), false, false),
        (Some("else"), false, true),
        (Some("else"), true, false),
    ] {
        assert_eq!(crate::one_lamp_walk(asked, mac), one, "{asked:?}, on a Mac: {mac}");
    }
    let object = crate::object_wgsl();
    let two = crate::two_lamp_walks(object);
    assert_eq!(two.matches(crate::TWO_LAMP_WALKS).count(), 1);
    assert!(!two.contains(crate::ONE_LAMP_WALK));
    assert_eq!(two.replace(crate::TWO_LAMP_WALKS, crate::ONE_LAMP_WALK), object);
}

/// A point light and a projector, with both walks of the local lights.
pub(crate) fn legacy_surroundings() -> String {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let mut source =
        surroundings(&common) + &shader_function(&common, "ll_local_diffuse", &[]) + &shader_function(&common, "projector_image_at", &[]);
    for name in [
        "not_finite",
        "ll_light_func",
        "ll_spec",
        "add_light_glare",
        "add_local_highlight",
        "add_projector_highlight",
        "legacy_local_spec",
        "legacy_local",
    ] {
        source += &shader_function(&object, name, &[]);
    }
    source += &shader_function(&object, "legacy_finite", &["LEGACY_NAN_OFF"]);
    source += "
fn frame_light_mode_z() -> u32 { return frame.light_mode.z; }
var<private> legacy_glare: f32 = 0.0;
var<private> legacy_nan: bool = false;
var<private> images: u32 = 0u;
fn projector_specular(slot: u32, tc: vec2<f32>, blur: f32) -> vec4<f32> {
    images += 1u;
    return vec4<f32>(tc, blur, 1.0);
}
";
    source
}

/// Under a classic sky a legacy face takes its colour and its highlights
/// from one walk of the lamps (`legacy_local`): the light and the glare of
/// the two walks, one for each (`ll_local_diffuse`, `legacy_local_spec`),
/// whether the face shines, shows the projectors' images, does both or
/// neither. Where what is injected is not a finite number, one walk makes
/// no such value the two did not.
#[test]
fn one_walk_of_the_lamps_lights_a_legacy_face_as_two_gpu() {
    let object = crate::object_wgsl();
    let mut source = legacy_surroundings();
    source += "
fn bad(c: vec3<f32>) -> bool {
    return not_finite(c.x) || not_finite(c.y) || not_finite(c.z);
}
// `same`, for the sharpest highlight: a cosine to the power 368, which one
// step of rounding on the cosine moves by more than `same` allows
fn close(a: vec3<f32>, b: vec3<f32>) -> bool {
    return all(abs(a - b) <= 1e-4 * max(abs(a), abs(b)) + vec3<f32>(1e-6));
}
// v: the normal's angle from the first lamp, that lamp's distance over its
// radius, the gloss plus 2 with an environment, the grey
fn rule(v: vec4<f32>) -> f32 {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    let place = vec3<f32>(12.0, -7.0, 30.0);
    // two point lights then two projectors, the first of which does not
    // reach the point; of the point lights the traced shadows leave a part
    lamps = vec2<u32>(3u, 12u);
    lamps_share = vec3<f32>(0.9, 0.8, 0.7);
    frame.lights[0] = Light(vec4<f32>(place + frame.sun_dir.xyz * v.y * 10.0, 10.0), vec4<f32>(3.0, 2.0, 1.0, 0.5));
    frame.lights[1] = Light(vec4<f32>(place + vec3<f32>(1.0, 2.0, 3.0), 10.0), vec4<f32>(0.6, 0.9, 1.2, 1.0));
    frame.lights[2] = Light(vec4<f32>(place + vec3<f32>(1.0, 0.0, 1.0), 10.0), vec4<f32>(5.0, 5.0, 5.0, 0.0));
    frame.lights[3] = Light(vec4<f32>(place + vec3<f32>(-1.0, 0.5, 1.0), 10.0), vec4<f32>(1.0, 0.5, 2.0, 0.5));
    let scale = 0.005;
    for (var i = 2; i < 4; i++) {
        frame.projectors[i].dir = vec4<f32>(normalize(vec3<f32>(1.0, -0.5, -1.0)), 0.0);
        frame.projectors[i].origin = vec4<f32>(place + vec3<f32>(-4.0, 2.0, 4.0), 1.0);
        frame.projectors[i].params = vec4<f32>(0.5, 0.0, 0.0, 0.0);
        frame.projectors[i].matrix = mat4x4<f32>(
            vec4<f32>(scale, 0.0, 0.0, 0.0), vec4<f32>(0.0, scale, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, scale, 0.0), vec4<f32>(vec3<f32>(0.5) - scale * place, 1.0));
    }
    let n = normal_at(v.x);
    let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
    let base = vec3<f32>(v.w, v.w * 0.5, v.w * 0.25);
    let env = select(0.0, 0.6, v.z >= 2.0);
    let spec = vec4<f32>(0.9, 0.7, 0.5, v.z - select(0.0, 2.0, v.z >= 2.0));
    let before = ll_local_diffuse(base, n, place, vec2<f32>(0.0))
        + legacy_local_spec(spec, env, n, view, place, vec2<f32>(0.0)) * ll_local_scale();
    let glare = legacy_glare;
    let shown = images;
    legacy_glare = 0.0;
    images = 0u;
    let after = legacy_local(base, spec, env, n, view, place, vec2<f32>(0.0));
    var out = 0u;
    if (close(before, after)) { out |= 1u; }
    if (close(vec3<f32>(glare), vec3<f32>(legacy_glare))) { out |= 2u; }
    if (shown == images) { out |= 4u; }
    if (bad(before)) { out |= 8u; }
    if (bad(after)) { out |= 16u; }
    if (not_finite(glare)) { out |= 32u; }
    if (not_finite(legacy_glare)) { out |= 64u; }
    if (any(before > vec3<f32>(0.0))) { out |= 128u; }
    if (glare > 0.0) { out |= 256u; }
    if (shown > 0u) { out |= 512u; }
    return f32(out);
}";
    assert_eq!(
        object.matches(crate::ONE_LAMP_WALK).count(),
        1,
        "shade_material takes the lamps in one walk"
    );
    let quarter = std::f32::consts::FRAC_PI_2;
    let mut cases = Vec::new();
    // (at pi the face is turned from the projector that reaches it, whose
    // ambiance alone lights it)
    let angles = [0.0, 0.6, 1.2, quarter - 1e-3, quarter, quarter + 1e-3, 2.6, 2.0 * quarter, f32::NAN];
    for angle in angles {
        for reach in [0.0, 1e-6, 0.3, 0.999, 1.0, 1.001, 4.0, f32::NAN, f32::INFINITY] {
            for gloss in [0.0, 0.1, 1.0, 2.0, 2.1, 3.0] {
                for grey in [0.0, 0.5, f32::NAN, f32::INFINITY] {
                    cases.push([angle, reach, gloss, grey]);
                }
            }
        }
    }
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    let (mut lit, mut glares, mut images) = (0, 0, 0);
    for (case, result) in cases.iter().zip(&results) {
        let result = *result as u32;
        // (only a light made from finite inputs is compared, as in
        // `a_face_works_its_reflection_out_only_where_it_shows_gpu`: #5793)
        if case.iter().all(|v| v.is_finite()) {
            assert_eq!(result & 120, 0, "what is made from finite inputs is finite, both ways: {case:?}");
            assert_ne!(result & 1, 0, "one walk gives the light of two: {case:?}");
            assert_ne!(result & 2, 0, "one walk gives the glare of two: {case:?}");
            assert_ne!(result & 4, 0, "one walk reads the projectors' images of two: {case:?}");
            if case[2] == 0.0 {
                assert_eq!(result & 768, 0, "a face without shine takes its colour alone: {case:?}");
            }
            lit += u32::from(result & 128 != 0);
            glares += u32::from(result & 256 != 0);
            images += u32::from(result & 512 != 0);
        } else {
            for (two, one) in [(8, 16), (32, 64)] {
                assert!(
                    result & two != 0 || result & one == 0,
                    "one walk makes no value that is not finite: {case:?}"
                );
            }
        }
    }
    assert!(
        lit > 200 && glares > 100 && images > 100,
        "lit and shining faces and projected images are among them: {lit}, {glares}, {images}"
    );
}

/// `shade_pbr` works its reflection out only where it shows (`read_skip`):
/// a legacy face, which has none, looks up neither the sky along the
/// reflected ray nor that ray's occlusion; a PBR face under a reflection
/// probe takes the probe's and leaves the sky's out; one that no reflection
/// probe reaches looks both up, as before. The light is the same either
/// way, and where what is injected is not a finite number the shortcut
/// makes no such value of its own.
#[test]
fn a_face_works_its_reflection_out_only_where_it_shows_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = surroundings(&common)
        + &shader_function(&common, "shade_pbr", &[])
        + &shader_function(&object, "not_finite", &[])
        + "
fn bad(c: vec3<f32>) -> bool {
    return not_finite(c.x) || not_finite(c.y) || not_finite(c.z);
}
// v: the normal's angle from the sun, the shadow, the case (1 a PBR face,
// 2 a reflection probe at the place, READ_SKIP_OFF as the frame holds it
// for the whole lighting), the grey
fn rule(v: vec4<f32>) -> f32 {
    let which = u32(v.z);
    frame.sun_dir = vec4<f32>(0.3, -0.5, 0.8, 1.0);
    frame.sun_color = vec4<f32>(2.0, 1.8, 1.5, 1.0);
    frame.ground_color = vec4<f32>(0.1, 0.09, 0.08, 1.0);
    frame.sky_horizon = vec4<f32>(0.5, 0.6, 0.7, 1.0);
    frame.sky_zenith = vec4<f32>(0.2, 0.3, 0.6, 1.0);
    sun_glass = vec3<f32>(0.9, 0.8, 0.7);
    let n = normal_at(v.x);
    let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
    let base = vec3<f32>(v.w, v.w * 0.5, v.w * 0.25);
    let legacy = (which & 1u) == 0u;
    reflection_probe = (which & 2u) != 0u;
    // (the switch read from the input, both times: one copy of shade_pbr,
    // not one compiled for each state)
    frame.light_mode = vec4<u32>(0u, 0u, 0u, which & READ_SKIP_OFF);
    let whole = shade_pbr(base, 0.3, 0.6, 0.6, 0.9, n, view, vec3<f32>(0.0), v.y, vec2<f32>(0.0), legacy);
    let whole_reads = vec2<u32>(sky_reads, ray_reads);
    frame.light_mode = vec4<u32>(0u, 0u, 0u, which & (READ_SKIP_OFF << 1u));
    sky_reads = 0u;
    ray_reads = 0u;
    let lazy = shade_pbr(base, 0.3, 0.6, 0.6, 0.9, n, view, vec3<f32>(0.0), v.y, vec2<f32>(0.0), legacy);
    var out = 0u;
    if (same(whole, lazy)) { out |= 1u; }
    if (sky_reads == 1u) { out |= 2u; }
    if (ray_reads == 1u) { out |= 4u; }
    if (all(whole_reads == vec2<u32>(1u))) { out |= 8u; }
    if (bad(whole)) { out |= 16u; }
    if (bad(lazy)) { out |= 32u; }
    if (sky_reads > 1u || ray_reads > 1u) { out |= 64u; }
    return f32(out);
}";
    const READ_SKIP_OFF: f32 = 8192.0;
    assert!(common.contains("const READ_SKIP_OFF: u32 = 0x2000u;"), "the switch the cases carry");
    let mut cases = Vec::new();
    for angle in [0.0, 1.2, 2.0, f32::NAN] {
        for shadow in [0.0, 0.37, 1.0, f32::NAN, f32::INFINITY] {
            for case in [0.0, 1.0, 2.0, 3.0] {
                for grey in [0.5, 1.0, f32::NAN, f32::INFINITY] {
                    cases.push([angle, shadow, case + READ_SKIP_OFF, grey]);
                }
            }
        }
    }
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    let mut compared = 0;
    for (case, result) in cases.iter().zip(&results) {
        let result = *result as u32;
        let which = case[2] as u32;
        let (pbr, probe) = (which & 1 != 0, which & 2 != 0);
        assert_ne!(result & 8, 0, "the whole lighting looks the sky and the ray up once each: {case:?}");
        assert_eq!(result & 64, 0, "and the shortcut never twice: {case:?}");
        assert_eq!(
            result & 2 != 0,
            pbr && !probe,
            "the sky along the ray, where it shows alone: {case:?}"
        );
        assert_eq!(
            result & 4 != 0,
            pbr,
            "the ray's occlusion, for a face that reflects alone: {case:?}"
        );
        // Only a light made from finite inputs is compared: WGSL lets the
        // driver assume a shader meets no NaN or infinity, so what one gives
        // at run time is indeterminate, and NVIDIA's Linux driver (620.85)
        // turns them into finite values that differ between the two calls
        // of `shade_pbr`, with and without the shortcut (#5793)
        if case[0].is_finite() && case[1].is_finite() && case[3].is_finite() {
            compared += 1;
            assert_eq!(result & 48, 0, "a light made from finite inputs is finite, both ways: {case:?}");
            assert_ne!(result & 1, 0, "and the shortcut does not change it: {case:?}");
        } else if result & 16 == 0 {
            assert_eq!(result & 32, 0, "the shortcut makes no value that is not finite: {case:?}");
        }
    }
    assert!(
        compared >= cases.len() / 8,
        "lights made from finite inputs are among the cases: {compared}"
    );
}

/// A face without a normal, a specular or an emissive map holds the reserved
/// slot of that map, whose texture is one texel: `eval_material_base` takes
/// that texel without reading it (`read_skip`). White reads as 1 in every
/// channel; the flat normal is never used, each use of the normal map's
/// texel being under the test of the face having one.
#[test]
fn a_map_a_face_does_not_have_is_its_reserved_texel_unread() {
    use crate::textures::{FLAT_NORMAL, WHITE, reserved_levels};
    assert_eq!((WHITE, FLAT_NORMAL), (0, 1), "the slots object.wgsl compares with");
    assert_eq!(reserved_levels(WHITE), Some(vec![(1, 1, vec![255; 4])]));
    assert_eq!(reserved_levels(FLAT_NORMAL), Some(vec![(1, 1, vec![128, 128, 255, 255])]));
    let slots = crate::types::DrawRecord::default().tex;
    assert_eq!(slots[1..], [FLAT_NORMAL, WHITE, WHITE], "a face without maps");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let body = shader_function(&object, "eval_material_base", &[]);
    for (texel, kept, read) in [
        (
            "var nrm_s = vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0);",
            "rec.tex.y != 1u",
            "nrm_s = sample_tex(rec.tex.y, in.uv_n);",
        ),
        (
            "var mr_s = vec4<f32>(1.0);",
            "rec.tex.z != 0u",
            "mr_s = sample_tex(rec.tex.z, in.uv_s);",
        ),
        (
            "var em_s = vec4<f32>(1.0);",
            "rec.tex.w != 0u",
            "em_s = sample_tex(rec.tex.w, in.uv_e);",
        ),
    ] {
        assert!(body.contains(&format!("    {texel}\n")), "{texel}");
        let guarded = format!("    if (!lean || {kept}) {{\n        {read}\n    }}\n");
        assert!(body.contains(&guarded), "{read}");
        assert_eq!(body.matches(read).count(), 1, "one read of the map: {read}");
    }
    assert!(body.contains("    let lean = read_skip() || ((rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w < 0.0);\n"));
    // the flat normal: perturb_normal is under the same test, and its result
    // kept, like the gloss and the variance, for a face with a normal map
    let uses: Vec<&str> = body.lines().filter(|line| line.contains("nrm_s")).map(str::trim).collect();
    assert_eq!(
        uses,
        [
            "var nrm_s = vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0);",
            "nrm_s = sample_tex(rec.tex.y, in.uv_n);",
            "let mapped = perturb_normal(n, in.world_pos, in.uv_t, in.tangent, in.tangent_sign, front, nrm_s.xyz);",
            "let gloss = rec.legacy.z * select(nrm_s.a, 1.0, rec.tex.y == 1u);",
            "n_var = normal_variance(m.n) + toksvig_variance(select(length(nrm_s.xyz * 2.0 - 1.0), 1.0, rec.tex.y == 1u));",
        ]
    );
    assert!(body.contains(
        "    m.n = n;\n    if (!lean || rec.tex.y != 1u) {\n        let mapped = perturb_normal(n, in.world_pos, in.uv_t, in.tangent, in.tangent_sign, front, nrm_s.xyz);\n        if (rec.tex.y != 1u) {\n            m.n = mapped;\n        }\n    }\n"
    ));
}
