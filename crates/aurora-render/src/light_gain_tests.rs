//! Light balance's gains, line by line. The sunlight's gain is in the sun's
//! colour (`sun_color`); what reads the sky's own sun instead (the sea's
//! glint, the glitter on snow, the haze, the sky) keeps the sky's. The
//! ambient and the reflection gain are applied where a shader takes light from
//! the sky or the probes: a new line that does so without them merges without a
//! conflict, and the two sliders then change less than they say. The test
//! reads every shader for those two.

use std::collections::BTreeMap;
use std::path::Path;

/// The calls that give light from the sky or the probes with no gain on it.
const CALLS: &[&str] = &[
    "sample_probes",
    "sample_probes_pair",
    "sample_probes_water",
    "probe_radiance",
    "probes_along",
    "irradiance_lit",
    "hemisphere",
    "sky_along",
    "sky_mirrored",
    "ambient_as_captured",
    "mirrored_at",
    "env_brdf",
    "sky_color",
    "studio_sky_color",
    "fog_sky_light",
    "ll_classic_sun_ambient",
    "ll_classic_diffuse",
    "ll_classic_pbr",
];

/// The uniforms that are such light themselves.
const NAMES: &[&str] = &["sky_zenith.rgb", "sky_horizon.rgb", "ground_color.rgb", ".amblit"];

/// Where the two gains stand: the frame's uniforms, and the traced passes'
/// (rt_light.wgsl `HitLight`).
const SLOTS: &[&str] = &["frame.ground_color.w", "frame.sky_horizon.w", "lit.sky_horizon.w", "lit.clouds.z"];

const APPLIES: &str = "applies the gain";
const LOOKUP: &str = "a lookup: who calls it applies the gain";
const MIRRORED: &str = "the gain is on what the result is multiplied by, or composed with";
// (such a sky has no post, and with no post the viewer draws every gain at 1:
// aurora-viewer light_balance.rs `drawn_gains`)
const CLASSIC: &str = "classic and linear skies alone reach it, where the gains are held at 1";
const WATER: &str = "water keeps its own sky and reflections";
const FALLING: &str = "rain, snow, sand and debris follow the sunlight's gain alone";
const AIR: &str = "the sky, and the haze and fog in the air, keep their own light";
const NO_LIGHT: &str = "sends no light: a measure of the sky alone";

/// Every function that reads such light or a gain: its shader, its name, the
/// lines that read light, the lines that name a gain, and why that is right.
const READERS: &[(&str, &str, usize, usize, &str)] = &[
    ("common.wgsl", "sample_probes", 1, 0, LOOKUP),
    ("common.wgsl", "sample_probes_water", 1, 0, LOOKUP),
    ("common.wgsl", "sample_probes_ex", 1, 0, LOOKUP),
    ("common.wgsl", "probe_tap", 1, 0, LOOKUP),
    ("common.wgsl", "probe_radiance", 4, 0, LOOKUP),
    ("common.wgsl", "sky_color", 1, 0, LOOKUP),
    ("common.wgsl", "water_fog_segment", 1, 0, WATER),
    ("common.wgsl", "fog_sky_light", 1, 0, AIR),
    ("common.wgsl", "fog_light", 1, 0, AIR),
    ("common.wgsl", "shade_pbr", 6, 3, APPLIES),
    ("common.wgsl", "ll_atmos_core", 1, 0, CLASSIC),
    ("common.wgsl", "ll_classic_sun_ambient", 2, 0, CLASSIC),
    ("common.wgsl", "ll_classic_diffuse", 1, 0, CLASSIC),
    ("common.wgsl", "ll_classic_pbr", 3, 0, CLASSIC),
    ("debris.wgsl", "fs_debris", 2, 0, FALLING),
    ("env.wgsl", "sky_full_at", 1, 0, AIR),
    ("env.wgsl", "sky_pixel", 1, 0, AIR),
    // (its other reading is the sky in the water on wet ground)
    ("env.wgsl", "terrain_color", 2, 0, WATER),
    ("env.wgsl", "terrain_pbr_shaded", 2, 0, CLASSIC),
    ("env.wgsl", "water_meniscus", 1, 0, WATER),
    ("env.wgsl", "water_mirror", 1, 0, WATER),
    ("env.wgsl", "water_pixel", 7, 0, WATER),
    ("env.wgsl", "water_crash_lit", 3, 0, WATER),
    ("env.wgsl", "water_crash_sheet_lit", 2, 0, WATER),
    ("env.wgsl", "water_drip_lit", 3, 0, WATER),
    ("env.wgsl", "water_particle_lit", 5, 0, WATER),
    ("env.wgsl", "snow_flake", 1, 0, FALLING),
    ("env.wgsl", "rain_streak", 3, 0, FALLING),
    ("env.wgsl", "rain_dull", 1, 0, WATER),
    ("env.wgsl", "rain_puddle_reflection", 1, 0, WATER),
    ("env.wgsl", "rain_wet_surface", 3, 0, WATER),
    ("env.wgsl", "sand_snakes", 1, 0, FALLING),
    // (lying snow on an HDR sky is shaded by `shade_pbr`)
    ("env.wgsl", "snow_cover_unfogged", 1, 0, CLASSIC),
    ("env.wgsl", "rain_far_colour", 1, 0, AIR),
    ("far_terrain.wgsl", "far_lit", 1, 0, CLASSIC),
    ("fog.wgsl", "inject", 1, 0, AIR),
    ("gi_hit.wgsl", "gi_shade_hit", 2, 5, APPLIES),
    ("gi_hit.wgsl", "sky_sent", 1, 3, APPLIES),
    // (water on a wet avatar)
    ("object.wgsl", "avatar_wet_env", 2, 0, WATER),
    ("object.wgsl", "legacy_light", 2, 5, APPLIES),
    ("object.wgsl", "env_covers", 0, 1, APPLIES),
    ("object.wgsl", "shade_material", 2, 0, CLASSIC),
    ("object.wgsl", "fs_particle", 1, 1, APPLIES),
    ("rt_gi.wgsl", "lamps_fresh", 1, 0, NO_LIGHT),
    ("rt_light.wgsl", "hemisphere", 2, 0, LOOKUP),
    ("rt_light.wgsl", "sky_along", 1, 0, LOOKUP),
    ("rt_light.wgsl", "sky_mirrored", 1, 0, LOOKUP),
    // (its HDR branch takes the ambient it is handed, which has the gain)
    ("rt_light.wgsl", "hit_diffuse", 2, 0, CLASSIC),
    ("rt_probes.wgsl", "ambient_at", 1, 2, APPLIES),
    ("rt_probes.wgsl", "ambient_as_captured", 2, 0, LOOKUP),
    ("rt_probes.wgsl", "mirrored_at", 2, 0, LOOKUP),
    ("rt_reflect.wgsl", "mirroring_left", 1, 0, MIRRORED),
    ("rt_reflect.wgsl", "hit_sent", 1, 6, APPLIES),
    ("rt_reflect.wgsl", "traced", 2, 0, MIRRORED),
    // (ssr.wgsl `fs_ssr_rt` composes it)
    ("rt_reflect.wgsl", "cs_reflect", 1, 0, MIRRORED),
    ("ssr.wgsl", "fs_ssr", 0, 2, APPLIES),
    ("ssr.wgsl", "fs_ssr_rt", 5, 2, APPLIES),
];

/// Whether `code` calls `name`, and not a longer name that ends in it.
fn calls(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && code[at + name.len()..].starts_with('(')
    })
}

/// The functions of `source` that read light or a gain: name, lines that read
/// light, lines that name a gain.
fn readers(source: &str) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    let mut inside: Option<(String, usize, usize, bool)> = None;
    let (mut depth, mut opened) = (0i32, false);
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or_default();
        let (function, body) = match &mut inside {
            Some(function) => (function, code),
            None => {
                let start = code.trim_start();
                let named = if start.starts_with("fn ") || start.starts_with('@') {
                    start.split_once("fn ").map(|(_, rest)| rest)
                } else {
                    None
                };
                let Some(rest) = named else { continue };
                let name = rest.split('(').next().unwrap_or_default().trim();
                (depth, opened) = (0, false);
                let body = code.split_once('{').map_or("", |(_, body)| body);
                (inside.insert((name.to_owned(), 0, 0, false)), body)
            }
        };
        let (_, reads, gains, slot) = function;
        let stands = SLOTS.iter().any(|s| body.contains(s));
        *reads += usize::from(CALLS.iter().any(|c| calls(body, c)) || NAMES.iter().any(|n| body.contains(n)));
        *gains += usize::from(stands || body.contains("gain"));
        *slot |= stands;
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        opened |= code.contains('{');
        if opened && depth <= 0 {
            let (name, reads, gains, slot) = inside.take().expect("inside a function");
            if reads > 0 || slot {
                found.push((name, reads, gains));
            }
        }
    }
    found
}

/// Every `.wgsl` under `dir`, by its path from there.
fn shaders(root: &Path, dir: &Path, into: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(dir).expect("the shader directory") {
        let path = entry.expect("a shader entry").path();
        if path.is_dir() {
            shaders(root, &path, into);
        } else if path.extension().is_some_and(|e| e == "wgsl") {
            let name = path
                .strip_prefix(root)
                .expect("under the root")
                .to_string_lossy()
                .replace('\\', "/");
            let source = std::fs::read_to_string(&path).expect("a shader");
            into.insert(name, source);
        }
    }
}

#[test]
fn light_from_the_sky_and_the_probes_takes_its_gain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
    let mut sources = BTreeMap::new();
    shaders(&root, &root, &mut sources);
    let mut found = BTreeMap::new();
    for (shader, source) in &sources {
        for (name, reads, gains) in readers(source) {
            found.insert((shader.clone(), name), (reads, gains));
        }
    }
    let mut listed: BTreeMap<_, _> = READERS
        .iter()
        .map(|&(shader, name, reads, gains, why)| ((shader.to_owned(), name.to_owned()), (reads, gains, why)))
        .collect();
    assert_eq!(listed.len(), READERS.len(), "a function is listed twice");
    let mut wrong = String::new();
    for ((shader, name), (reads, gains)) in &found {
        match listed.remove(&(shader.clone(), name.clone())) {
            Some((r, g, _)) if (r, g) == (*reads, *gains) => {}
            Some((r, g, why)) => wrong.push_str(&format!(
                "\n{shader} `{name}`: {reads} lines read light and {gains} name a gain, \
                 listed {r} and {g} ({why})"
            )),
            None => wrong.push_str(&format!(
                "\n{shader} `{name}`: not listed ({reads} lines read light, {gains} name a gain)"
            )),
        }
    }
    for (shader, name) in listed.keys() {
        wrong.push_str(&format!("\n{shader} `{name}`: listed, reads nothing now"));
    }
    assert!(
        wrong.is_empty(),
        "light from the sky or the probes is read in another way than listed. \
         Give a new line its Light balance gain, or count it in READERS with \
         why it keeps its own light:{wrong}"
    );
}
