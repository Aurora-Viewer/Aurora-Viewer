// Aurora Weather's lying snow on what the traced rays hit (rt_gi.wgsl,
// gi_trace.wgsl, rt_reflect.wgsl). The snow is drawn over the view's pixels
// (env.wgsl `snow_lying`), not traced: a hit the view does not show (off
// the screen, behind something, or the ground deep snow buries) took the
// bare surface under it, and the snow's light, the brightest of the place,
// was missing from the indirect light and from the mirrors. Here a hit
// takes the snow the weather's memory keeps where it is, as the view does,
// whether the view shows the place or not.
//
// Each shader that takes it declares `snow_memory` (the weather memory,
// renderer.rs `RainWet`: x the height the fall reaches, z the snow lying,
// w the topmost surface the shelter map last showed, -1e9 where it never
// has) and comes after rt_light.wgsl (`HitLight`'s snow rows).

// On only in the passes' snow pipelines (rt_hit_light.rs `SnowPipeline`):
// off, the driver leaves the snow's code out, and the rays cost what they
// did before it (skipped, it still took registers: 1.3% of the rays' time).
override RT_SNOW: bool = false;

// Fresh snow's albedo: the mean of env.wgsl `snow_cover_lit`'s base
// (`SNOW_MEAN_BASE`, snow-color-roughness.png's mean times `SNOW_ALBEDO`).
const SNOW_HIT_ALBEDO: vec3<f32> = vec3<f32>(0.784, 0.794, 0.804);
// Snow's roughness, for a hit with a material: no mirror under it (the
// texture's mean).
const SNOW_HIT_ROUGHNESS: f32 = 0.715;

// How much of a hit at `at` metres above the topmost surface the snow
// lands on takes it (env.wgsl `snow_gate_sloped`): all on that surface,
// none well below it (under a roof, indoors) nor well above it (what stands
// there and is not in the shelter map). `rise`: how much the surface rises
// within a cell of the memory.
fn snow_hit_gate(at: f32, rise: f32) -> f32 {
    let e = clamp(rise, 0.0, 0.6);
    return smoothstep(-0.3 - e, -0.05 - e, at) * (1.0 - smoothstep(0.06 + e, 0.16 + e, at));
}

// How deep the snow lies on the hit at `p`, facing `n` (its geometric
// facing), as the memory keeps it (0..1, 1 a full cover).
fn snow_lying_on_hit(lit: HitLight, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let side = lit.snow.z;
    // (it slides off past about 55°, env.wgsl `snow_lies`)
    if (!RT_SNOW || side <= 0.0 || n.z <= 0.55) {
        return 0.0;
    }
    let size = textureDimensions(snow_memory).x;
    let pos = (p.xy - lit.snow.xy) / side * f32(size) - 0.5;
    if (any(pos < vec2<f32>(0.0)) || any(pos > vec2<f32>(f32(size - 1u)))) {
        return 0.0;
    }
    let i = vec2<i32>(floor(pos));
    let f = fract(pos);
    // the memory keeps one height a cell (25 cm): on a slope the surface
    // rises within it, as much as the hit's own facing says
    let rise = 0.25 * sqrt(max(1.0 - n.z * n.z, 0.0)) / n.z;
    let weights = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    let offs = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));
    var lying = 0.0;
    for (var k = 0; k < 4; k++) {
        let c = textureLoad(snow_memory, i + offs[k], 0);
        // the topmost surface the shelter map showed, else the height the
        // fall reaches (the cell came in beyond the map's reach); neither
        // known: open, as the view takes it (env.wgsl `snow_lying`)
        var top = c.w;
        if (top < -1e8) {
            top = c.x;
        }
        var gate = 1.0;
        if (top > -1e8) {
            gate = snow_hit_gate(p.z - top, rise);
        }
        lying += weights[k] * c.z * gate;
    }
    return lying * smoothstep(0.55, 0.85, n.z);
}

// How much of the hit at `p`, facing `n`, the snow covers (0..1). Zero at
// once without snow (`lit.snow.z` 0): the rays cost nothing more then.
fn snow_on_hit(lit: HitLight, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let lying = snow_lying_on_hit(lit, p, n);
    if (lying <= 0.0) {
        return 0.0;
    }
    // its share of the surface, as env.wgsl `snow_covers` on average: a
    // dusting in patches, settled snow from about half its depth whole
    let cover = max(smoothstep(0.2, 0.6, lying * 1.3), smoothstep(0.4, 0.65, lying));
    let far = lit.snow.w;
    return cover * (1.0 - smoothstep(far * 0.8, far, distance(p, lit.snow_eye.xyz)));
}

// The snow's colour on a hit (its tint).
fn snow_hit_albedo(lit: HitLight) -> vec3<f32> {
    return SNOW_HIT_ALBEDO * lit.snow_tint.rgb;
}
