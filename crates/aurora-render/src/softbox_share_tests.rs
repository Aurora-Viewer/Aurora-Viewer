//! What a pixel pays for a softbox (common.wgsl `softbox_prepare`): its shadow
//! filter runs once for the pixel however many of the lighting functions take
//! the light, and not at all where that light is multiplied by zero. The
//! production functions run on the GPU, and what the scene's modules hold.

use crate::blend_tests::{evaluate, shader_function};
use crate::light_skip_tests::shader_struct;
use glam::{Mat4, Quat, Vec3};

fn common() -> String {
    crate::common_wgsl().replace("\r\n", "\n")
}

fn object() -> String {
    crate::object_wgsl().replace("\r\n", "\n")
}

/// The studio softbox of the tests as the viewer makes it: its face 10 cm deep,
/// its beam 90 degrees wide, a metre from the origin and shining at it.
fn softbox() -> crate::Projector {
    let turn = Quat::from_rotation_arc(Vec3::NEG_Z, Vec3::NEG_X);
    let params = Vec3::new(std::f32::consts::FRAC_PI_2, 1e6, 0.4);
    crate::Projector::new(Vec3::X, turn, Vec3::splat(0.1), 10.0, params, 0)
}

/// The declarations that the production functions below are read with: a frame of
/// one light, [`softbox`], its first map drawn, and `softbox_prepare` around a
/// filter that counts its `runs` and lets 0.7 of the light through.
fn around() -> String {
    let (common, softbox) = (common(), softbox());
    let vector = |v: Vec3, w: f32| format!("vec4<f32>({:?}, {:?}, {:?}, {w:?})", v.x, v.y, v.z);
    let matrix = |m: Mat4| {
        let numbers: Vec<String> = m.to_cols_array().iter().map(|x| format!("{x:?}")).collect();
        format!("mat4x4<f32>({})", numbers.join(", "))
    };
    let taken = common.lines().find(|line| line.starts_with("var<private> softbox_taken:"));
    let mut source = format!(
        "struct Frame {{
    lights: array<Light, 1>,
    projectors: array<ProjectorLight, 1>,
    spot_vp: array<mat4x4<f32>, 1>,
    camera_pos: vec4<f32>,
    cascade_splits: vec4<f32>,
}}
var<private> frame: Frame;
const FOLD_BLEND_POINTS: bool = false;
const LAMP: vec3<f32> = vec3<f32>(1.0, 0.0, 0.0);
fn set_frame() {{
    frame.lights[0] = Light(vec4<f32>(LAMP, 10.0), vec4<f32>(3.0, 2.0, 1.0, 0.5));
    // (its size in params.z, its map in tex.y)
    frame.projectors[0] = ProjectorLight({}, {}, {}, {}, vec4<u32>(0u, 1u, 0u, 0u));
    frame.spot_vp[0] = {};
    frame.cascade_splits = vec4<f32>(0.0, 0.0, 100.0, 0.0);
}}
{}
var<private> runs: u32 = 0u;
var<private> lamps_traced: bool = false;
const PI: f32 = 3.14159265359;
const PROJECTORS_TRACED: u32 = 1u;
fn frame_params_z() -> f32 {{ return 1.0; }}
fn frame_light_mode_z() -> u32 {{ return PROJECTORS_TRACED; }}
fn local_traced(frag: vec2<f32>) -> bool {{ return lamps_traced; }}
fn light_cast(i: i32) -> f32 {{ return 1.0; }}
fn photo_pixel(frag: vec2<f32>) -> vec2<f32> {{ return frag; }}
fn fog_ign(p: vec2<f32>) -> f32 {{ return p.x; }}
fn projector_square(k: u32) -> vec3<f32> {{ return vec3<f32>(0.0); }}
fn softbox_share(i: i32, k: u32, world_pos: vec3<f32>, n: vec3<f32>, square: vec3<f32>, light: f32, turn: f32) -> f32 {{
    runs += 1u;
    return 0.7;
}}
fn light_walk(world_pos: vec3<f32>, frag: vec2<f32>) -> LightWalk {{ return LightWalk(vec2<u32>(0u), vec2<u32>(1u, 0u), 0u, 0u, 0u, 0u); }}
// (the frame uniform's lights: no long list, light_list.rs)
const LIGHTS_PATH: bool = false;
const WALK_PROJECTORS: u32 = 0x10000000u;
fn lights_listed() -> bool {{ return false; }}
fn next_listed(walk: ptr<function, LightWalk>) -> i32 {{ return -1; }}
fn first_lights(walk: ptr<function, LightWalk>) {{}}
fn walk_first(walk: LightWalk, i: i32) -> bool {{ return true; }}
fn highlight_most(i: i32, color: vec3<f32>) -> f32 {{ return 1.0; }}
fn strongest_of(i: i32) -> f32 {{ return 1.0; }}
fn beam_counts(at: u32, beam: u32) -> u32 {{ return 0u; }}
fn beam_at(i: i32, world_pos: vec3<f32>) -> u32 {{ return 0u; }}
fn frame_light(i: i32) -> Light {{ return frame.lights[i]; }}
fn frame_projector(i: i32) -> ProjectorLight {{ return frame.projectors[i]; }}
fn frame_projector_map(i: i32) -> u32 {{ return frame.projectors[i].tex.y; }}
",
        matrix(softbox.matrix),
        vector(softbox.origin, softbox.focus),
        vector(softbox.direction, softbox.range),
        vector(Vec3::new(softbox.near, softbox.ambiance, 0.5), 0.0),
        matrix(softbox.shadow_matrix),
        taken.expect("what the shadows take at a fragment"),
    );
    for name in ["Light", "ProjectorLight", "LightWalk"] {
        source += &shader_struct(&common, name);
    }
    for name in ["projector_walk", "next_light", "projector_image_at", "softbox_prepare"] {
        source += &shader_function(&common, name, &[]);
    }
    source
}

/// The filter runs for a lamp whose light counts at the point, and for no other.
#[test]
fn the_softbox_filter_runs_only_where_its_light_counts_gpu() {
    // what each case changes of a face turned to the lamp, the runs of the
    // filter, and what is left of the light
    let cases = [
        ("a face turned to the lamp", "", 1, 0.7),
        ("turned from it", "n = -LAMP;", 0, 1.0),
        ("turned from it, other normals lit", "n = -LAMP; everywhere = true;", 1, 0.7),
        ("turned from it, the lamp seen in it", "n = -LAMP; mirrored = LAMP;", 1, 0.7),
        (
            "turned from it, seen beside the lamp",
            "n = -LAMP; mirrored = normalize(vec3<f32>(1.0, 0.2, 0.0));",
            0,
            1.0,
        ),
        ("beside the beam", "at = vec3<f32>(0.0, 1.2, 0.0);", 0, 1.0),
        ("behind the lamp", "at = vec3<f32>(2.0, 0.0, 0.0); n = -LAMP;", 0, 1.0),
        ("out of its reach", "frame.lights[0].pos_radius.w = 0.5;", 0, 1.0),
        ("a lamp without a size", "frame.projectors[0].params.z = 0.0;", 0, 1.0),
        ("without a map", "frame.projectors[0].tex.y = 0u;", 0, 1.0),
        ("traced", "lamps_traced = true;", 0, 1.0),
        (
            "past the shadows",
            "frame.cascade_splits.z = 0.5; frame.camera_pos.z = 1.0;",
            0,
            1.0,
        ),
    ];
    let changes: String = cases
        .iter()
        .enumerate()
        .map(|(k, (_, change, ..))| format!("        case {k}u: {{ {change} }}\n"))
        .collect();
    let source = format!(
        "const SHADOW_PATH: bool = true;
{}
// v.x: the case; v.y: 0 for the runs, 1 for the light left, in thousandths
fn rule(v: vec4<f32>) -> f32 {{
    set_frame();
    var at = vec3<f32>(0.0);
    var n = LAMP;
    var mirrored = vec3<f32>(0.0);
    var everywhere = false;
    switch (u32(v.x)) {{
{changes}        default: {{}}
    }}
    softbox_prepare(at, n, vec2<f32>(0.5), mirrored, everywhere);
    return select(f32(runs), round(1000.0 * (1.0 - softbox_taken[0])), v.y > 0.0);
}}",
        around()
    );
    let inputs: Vec<[f32; 4]> = (0..cases.len())
        .flat_map(|case| [0.0, 1.0].map(|asked| [case as f32, asked, 0.0, 0.0]))
        .collect();
    let Some(got) = evaluate(&source, &inputs) else { return };
    let wrong: Vec<String> = cases
        .iter()
        .zip(got.chunks(2))
        .filter(|((_, _, runs, left), got)| got[0] != *runs as f32 || got[1] != (left * 1000.0f32).round())
        .map(|((name, _, runs, left), got)| format!("{name}: {} runs for {runs}, {} left for {left}", got[0], got[1] / 1000.0))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The production functions that give a surface the light of the lamp of
/// [`around`], as `softbox_taken` leaves it.
fn lighting() -> String {
    let (common, object) = (common(), object());
    let mut source = String::from(
        "const SHADOW_PATH: bool = true;
var<private> legacy_nan: bool = false;
var<private> legacy_glare: f32 = 0.0;
var<private> lamps_taken: vec3<f32> = vec3<f32>(0.0);
var<private> wet_lobes: WetLobes;
fn local_share(frag: vec2<f32>) -> vec3<f32> { return vec3<f32>(1.0); }
fn shared_light(i: i32, share: vec3<f32>) -> Light { return frame.lights[i]; }
fn projector_specular(slot: u32, tc: vec2<f32>, blur: f32) -> vec4<f32> { return vec4<f32>(1.0); }
fn legacy_finite(x: f32) -> f32 { return x; }
fn ll_local_scale() -> f32 { return 0.9; }
fn projector_at(i: i32, world_pos: vec3<f32>, n: vec3<f32>, frag: vec2<f32>) -> LightAt {
    var at: LightAt;
    at.projector = true;
    at.atten = 0.5;
    at.l = normalize(frame.projectors[i].origin.xyz - world_pos);
    at.shadow = 1.0 - softbox_taken[0];
    at.color = vec3<f32>(3.0, 2.0, 1.0) * at.shadow;
    at.ambiance = frame.projectors[i].params.y;
    at.amb_color = vec3<f32>(0.3, 0.2, 0.1);
    return at;
}
",
    );
    source += &around();
    source += &shader_struct(&common, "LightAt");
    source += &shader_struct(&object, "WetLobes");
    source += &shader_struct(&object, "Material");
    for name in [
        "ll_light_atten",
        "d_ggx",
        "v_smith",
        "f_schlick",
        "projector_ambiance",
        "lamp_glint",
        "lamp_given",
        "pbr_local_light",
        "ll_diffuse_light",
        "ll_pbr_light",
    ] {
        source += &shader_function(&common, name, &[]);
    }
    source += &shader_function(&object, "avatar_wet_lobes", &["WET_SHEEN", "WET_GLINT"]);
    for name in [
        "ll_light_func",
        "ll_spec",
        "add_light_glare",
        "add_local_highlight",
        "add_projector_highlight",
        "legacy_local_spec",
        "legacy_local",
        "avatar_wet_sheen_lobe",
        "avatar_wet_bead_lobe",
        "avatar_wet_meniscus_lobe",
        "avatar_wet_local",
        "material_softboxes",
    ] {
        source += &shader_function(&object, name, &[]);
    }
    source
}

/// What the filter leaves out changes no light: every lighting function gives
/// what it gives with the shadow worked out everywhere, on a face turned from the
/// lamp and just past where the light ends too. The light is multiplied by zero
/// there, but for the ambiance, which is not shadowed, and for the two things that
/// object.wgsl asks the shadow for: the image of the lamp in a shiny face, as wide
/// as the lamp's face, and the drops and the water line of a wet avatar, whose
/// normals are their own. The film too, once snow has turned the face under it.
#[test]
fn a_face_turned_from_a_softbox_loses_no_light_without_its_shadow_gpu() {
    let mut source = lighting();
    let names = [
        "a PBR face",
        "a classic face",
        "a PBR face under a classic sky",
        "a specular map",
        "an environment",
        "both",
        "a wet film",
        "a wet film under snow",
        "a drop",
        "the water's line",
        "both, with the colour",
    ];
    source += "
// what the function `which` gives of the lamp's light to the material `m`
fn light(which: u32, m: Material, eye: vec3<f32>) -> vec3<f32> {
    let base = vec3<f32>(0.6, 0.5, 0.4);
    let frag = vec2<f32>(0.0);
    let here = vec3<f32>(0.0);
    let at = projector_at(0, here, m.n, frag);
    let nv = max(dot(m.n, eye), 1e-4);
    switch (which) {
        case 0u: { return pbr_local_light(at, m.n, eye, vec3<f32>(0.04), 0.3, nv, base); }
        case 1u: { return ll_diffuse_light(at, m.n, base); }
        case 2u: { return ll_pbr_light(at, m.n, eye, vec3<f32>(0.04), 0.3, nv, base); }
        case 3u, 4u, 5u: { return legacy_local_spec(m.legacy_spec, m.legacy_env, m.n, eye, here, frag); }
        case 10u: { return legacy_local(base, m.legacy_spec, m.legacy_env, m.n, eye, here, frag); }
        default: { return avatar_wet_local(here, eye, frag, wet_lobes); }
    }
}
// v.x: the normal's angle from the lamp; v.y: the place in the lamp's face that
// the surface sends to the eye (m from its middle); v.z: the function
fn rule(v: vec4<f32>) -> f32 {
    set_frame();
    let which = u32(v.z);
    var m: Material;
    m.n = vec3<f32>(cos(v.x), sin(v.x), 0.0);
    let eye = reflect(-normalize(LAMP + vec3<f32>(0.0, v.y, 0.0)), m.n);
    frame.camera_pos = vec4<f32>(2.0 * eye, 0.0);
    if (which == 3u || which == 5u || which == 10u) { m.legacy_spec = vec4<f32>(1.0, 1.0, 1.0, 0.5); }
    if (which == 4u || which == 5u || which == 10u) { m.legacy_env = 0.5; }
    // the drop and the water's line are turned to send the lamp to the eye, the
    // film under the snow to the lamp
    wet_lobes.sheen_n = m.n;
    if (which == 7u) { wet_lobes.sheen_n = normalize(LAMP + eye); }
    wet_lobes.sheen_amount = 0.5;
    wet_lobes.sheen = 0.5 * f32(which == 6u || which == 7u);
    wet_lobes.dome = normalize(LAMP + eye);
    wet_lobes.curve = wet_lobes.dome;
    wet_lobes.bead = f32(which == 8u);
    wet_lobes.meniscus = f32(which == 9u);
    material_softboxes(m, vec3<f32>(0.0), vec2<f32>(0.0));
    let found = light(which, m, eye);
    softbox_taken[0] = 0.3;
    let whole = light(which, m, eye);
    let same = all(abs(found - whole) <= 1e-6 * abs(whole));
    return f32(same) + 2.0 * f32(any(whole > vec3<f32>(1e-6))) + 4.0 * f32(dot(m.n, LAMP) <= 0.0);
}
";
    let quarter = std::f32::consts::FRAC_PI_2;
    let angles = [
        0.0,
        0.8,
        quarter - 0.03,
        quarter - 1e-3,
        quarter + 1e-3,
        quarter + 0.01,
        quarter + 0.03,
        1.8,
        2.5,
        3.1,
    ];
    let inputs: Vec<[f32; 4]> = (0..names.len())
        .flat_map(|which| angles.map(|angle| (which, angle)))
        .flat_map(|(which, angle)| [-0.05, 0.0, 0.02, 0.05].map(|place| [angle, place, which as f32, 0.0]))
        .collect();
    let Some(got) = evaluate(&source, &inputs) else { return };
    let mut lit_behind = [false; 11];
    let mut changed = Vec::new();
    for (input, got) in inputs.iter().zip(&got) {
        let (got, which) = (*got as u32, input[2] as usize);
        lit_behind[which] |= got & 6 == 6;
        if got & 1 == 0 {
            changed.push(format!("{}, turned by {}, {} m off", names[which], input[0], input[1]));
        }
    }
    assert!(changed.is_empty(), "another light without the shadow:\n{}", changed.join("\n"));
    // the cases are not idle: these are lit on a face turned from the lamp
    let lit: Vec<&str> = names
        .iter()
        .zip(lit_behind)
        .filter(|(_, lit)| *lit)
        .map(|(name, _)| *name)
        .collect();
    let expected = [
        "a classic face",
        "an environment",
        "both",
        "a wet film under snow",
        "a drop",
        "the water's line",
        "both, with the colour",
    ];
    assert_eq!(lit, expected);
}

/// The filter is left out for the faces whose light it would not change, and for
/// no other: a fullbright face, which no lamp lights, and a black one under a
/// classic sky, where the lamp's light is multiplied by the face's colour. Under
/// any other sky a black face takes the lamp's highlight, shadowed as on any
/// other; and the wet look's highlights are over all of them.
#[test]
fn a_softbox_counts_where_its_shadow_changes_the_light_gpu() {
    let (common, object) = (common(), object());
    assert!(
        object.contains(
            "    if (SOFTBOX_PATH && softbox_counts(black, (rec.flags.x & FLAG_FULLBRIGHT) != 0u)) {\n        material_softboxes("
        ),
        "shade_material asks the function run here"
    );
    let mut source = lighting();
    source += "var<private> classic: bool;
fn frame_sky_ll() -> vec4<f32> { return vec4<f32>(f32(classic), 0.0, 0.0, 0.0); }
";
    source += &shader_function(&common, "is_classic_sky", &[]);
    for name in ["wet_lit", "softbox_counts"] {
        source += &shader_function(&object, name, &[]);
    }
    source += "
// what a face without shine takes of the lamp's light (shade_material)
fn light(black: bool, fullbright: bool, n: vec3<f32>, eye: vec3<f32>) -> vec3<f32> {
    let frag = vec2<f32>(0.0);
    let here = vec3<f32>(0.0);
    let wet = avatar_wet_local(here, eye, frag, wet_lobes);
    if (fullbright) { return wet; }
    let base = select(vec3<f32>(0.6, 0.5, 0.4), vec3<f32>(0.0), black);
    let at = projector_at(0, here, n, frag);
    if (classic) { return wet + ll_diffuse_light(at, n, base); }
    return wet + pbr_local_light(at, n, eye, vec3<f32>(0.04), 0.3, max(dot(n, eye), 1e-4), base);
}
// v.x: the face, 1 black, 2 fullbright; v.y: 1 under a classic sky; v.z: what is
// wet on it, 1 a film, 2 a drop, 3 the water's line
fn rule(v: vec4<f32>) -> f32 {
    set_frame();
    let black = v.x == 1.0;
    let fullbright = v.x == 2.0;
    classic = v.y == 1.0;
    let n = normalize(LAMP + vec3<f32>(0.0, 0.3, 0.0));
    let eye = reflect(-LAMP, n);
    wet_lobes.sheen_n = n;
    wet_lobes.sheen_amount = 0.5;
    wet_lobes.sheen = f32(v.z == 1.0);
    wet_lobes.dome = n;
    wet_lobes.bead = f32(v.z == 2.0);
    wet_lobes.curve = n;
    wet_lobes.meniscus = f32(v.z == 3.0);
    let whole = light(black, fullbright, n, eye);
    softbox_taken[0] = 0.3;
    let changes = any(light(black, fullbright, n, eye) != whole);
    return f32(changes) + 2.0 * f32(softbox_counts(black, fullbright));
}
";
    let (faces, skies) = (["a coloured", "a black", "a fullbright"], ["another", "a classic"]);
    let wets = ["dry", "under a wet film", "under a drop", "at the water's line"];
    let inputs: Vec<[f32; 4]> = (0..faces.len())
        .flat_map(|face| (0..skies.len()).map(move |sky| (face, sky)))
        .flat_map(|(face, sky)| (0..wets.len()).map(move |wet| [face as f32, sky as f32, wet as f32, 0.0]))
        .collect();
    let Some(got) = evaluate(&source, &inputs) else { return };
    let mut wrong = Vec::new();
    for (input, got) in inputs.iter().zip(&got) {
        let [face, sky, wet] = [0, 1, 2].map(|k| input[k] as usize);
        let (changes, counts) = (*got as u32 & 1 != 0, *got as u32 & 2 != 0);
        let wanted = wet > 0 || face == 0 || (face == 1 && sky == 0);
        if (changes, counts) != (wanted, wanted) {
            wrong.push(format!(
                "{} face under {} sky, {}: its light changes: {changes}, the filter runs: {counts}, wanted: {wanted}",
                faces[face], skies[sky], wets[wet]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every surface that takes the projectors' shadows works out the softboxes'
/// first, or it would have none; the filter is in its shader once; and a scene
/// without a softbox has nothing of them.
#[test]
fn a_surface_with_projector_shadows_has_the_softbox_filter_once() {
    use crate::shader_paths::ShaderPaths;
    use crate::shader_prune::{kept_of, prune};
    let calls = |source: &str, name: &str| source.matches(&format!("{name}(")).count() - source.matches(&format!("fn {name}(")).count();
    let ground = format!("{}\n{}", crate::env_wgsl(), include_str!("shaders/far_terrain.wgsl"));
    let whole = format!("{}\n{}\n{ground}", common(), object());
    assert_eq!((calls(&whole, "softbox_light"), calls(&whole, "softbox_share")), (1, 1));
    assert!(!ground.contains("SOFTBOX_PATH"), "shader_paths.rs does not go over these");
    for (paths, with) in [(ShaderPaths::ALL, true), (ShaderPaths::ALL.without(ShaderPaths::SOFTBOX), false)] {
        // (the scene's shaders, and behind them the far ground's)
        let source = crate::far_terrain::shader_source(wgpu::Features::empty(), paths);
        let mut module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        prune(&mut module);
        let mut shadowed = Vec::new();
        for entry in &module.entry_points {
            let (functions, globals) = kept_of(&module, entry.stage, &entry.name, &[]);
            let has = |name: &str| functions.iter().chain(&globals).any(|n| n == name);
            if has("projector_shadow") {
                shadowed.push(entry.name.as_str());
            }
            let softbox = functions.iter().chain(&globals).any(|n| n.starts_with("softbox_"));
            assert_eq!(softbox, with && has("projector_shadow"), "{}", entry.name);
            assert_eq!(has("softbox_prepare"), softbox, "{}", entry.name);
        }
        for entry in ["fs_opaque", "fs_blend", "fs_terrain", "fs_terrain_pbr", "fs_far"] {
            assert!(shadowed.contains(&entry), "{entry} is not in {shadowed:?}");
        }
    }
}
