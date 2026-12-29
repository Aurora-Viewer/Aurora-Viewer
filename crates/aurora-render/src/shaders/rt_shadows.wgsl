// Ray-traced sun shadows of the main view (rt_shadows.rs): one ray per
// pixel of the single-sample depth prepass, towards the sun or the moon,
// through the scene's acceleration structures. The ray starts where
// rt_view.wgsl `ray_origin` puts it.
//
// Soft (`soft.x`, the tangent of the disc's radius): the ray goes to a
// point of the sun's disc, another each frame, so a shadow has a penumbra
// that widens with the distance to what casts it. This frame's ray is then
// written as it is, `.g` (1 in shadow) beside the contact shadows' `.r`,
// for rt_lights.wgsl to average over the frames and rt_denoise.wgsl to
// filter, which write the mask; `.b` is how wide the penumbra of what
// stopped it is on the screen (rt_sun_ray.wgsl `pack_penumbra`, 0 for a ray
// nothing stopped), `.a` how fast the shadow of what stopped it moves
// (rt_sun_ray.wgsl `shadow_haste`, 0 for one that stands).
// Sharp (`soft.x` 0): the ray goes to the disc's centre and the result is
// the mask the frame binds in the contact shadows' place (binding 13 of
// the frame group): `.r` is 0 lit, 1 in shadow, the darker of the traced
// shadow and the contact shadow, so `sun_shadow` (common.wgsl) needs
// nothing more than that mask.
//
// Glass: a ray that nothing stops goes on through the blended faces (the
// `GLASS` instances, rt_common.wgsl `glass_passes`), and what they leave of
// the sun's red, green and blue is `out_glass`: 1 where it meets none, 0
// where the ray was stopped. Its ray goes to another point of the sun's
// disc each frame, as the shadow's: the lights' passes average it as they
// do the shadow (rt_lights.wgsl `glass_history`), over the rays that
// arrived, into the frame's binding 31 (common.wgsl `sun_glass`).

// After rt_common.wgsl, rt_view.wgsl and wgpu_ray_query's enable
// (rt_shadows.rs `source`).

struct Params {
    // This frame's clip-from-world inverted, with the jitter the depth
    // prepass was drawn with.
    world_from_clip: mat4x4<f32>,
    // xyz the eye.
    camera: vec4<f32>,
    // xyz towards the sun or moon (unit).
    light: vec4<f32>,
    // width, height, 1 / width, 1 / height
    screen: vec4<f32>,
    // x: 1 when `normal_tex` holds the depth prepass's smooth mesh normals,
    // y: 1 when the contact mask is read, z: the rays' reach (m), w: 1 when
    // the avatars' top level is traced.
    mode: vec4<f32>,
    // x: the tangent of the disc's radius (0: sharp), y: the frame's number,
    // z: 1 when the glass has a traversal of its own on the sun's rays
    // (rt_sun_ray.wgsl `sun_ray`), -1 to skip glass transmittance (Low RT),
    // w: the frame's number for the tiles that count what their rays meet
    // (`glass_tile_counts`).
    soft: vec4<f32>,
    // Previous frame's clip-from-world for 2-frame checkerboard temporal reuse
    // (`cs_reproject_sharp_half`).
    prev_clip_from_world: mat4x4<f32>,
    // x: 1 when checkerboard half-res reuse is active, y: active parity (0/1),
    // z: 1 when `normal_tex.zw` carries valid screen motion, w: unused.
    checker: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var contact_tex: texture_2d<f32>;
@group(0) @binding(3) var scene_tlas: acceleration_structure;
@group(0) @binding(4) var out_tex: texture_storage_2d<rgba16float, write>;
// The avatars and what they wear, posed (rt_pose.wgsl).
@group(0) @binding(5) var posed_tlas: acceleration_structure;
@group(0) @binding(6) var out_glass: texture_storage_2d<rgba16float, write>;
// What the rays of the counted tiles met (rt_sun_ray.wgsl
// `glass_tile_counts`), for rt_shadows.rs `GlassRays`
// to choose how the glass is traced: `GLASS_SLOTS` times the rays whose
// glass rode along, those of them that nothing stopped, and the panes
// they weighed on their way. Over several words, so that the
// threads that count do not all wait on the same ones. (The lamps' rays'
// counts follow, then the sun's further rays': rt_lights.wgsl `glass_tally`.)
@group(0) @binding(7) var<storage, read_write> glass_tally: array<atomic<u32>>;
// Optional depth-prepass smooth mesh normals + motion (xy octahedral smooth
// normal, object.wgsl `depth_normal`), bound when `params.mode.x > 0.5`.
@group(0) @binding(8) var normal_tex: texture_2d<f32>;
// Previous and current half-res sharp-sun metadata:
// `(depth, oct_x, oct_y, signed_age)` where `oct_xy` is the [0, 1] octahedral
// smooth normal from `normal_tex` (avoiding `bitcast<f32>` subnormal flush)
// and `signed_age = (age + 1.0) * select(-1.0, 1.0, shadow > 0.5)`.
@group(0) @binding(9) var prev_meta_tex: texture_2d<f32>;
@group(0) @binding(10) var meta_out: texture_storage_2d<rgba32float, write>;
// Read-only indirect miss worklist written by `rt_shadows_reproject.wgsl`
// (`cs_reproject_sharp_half`) for `cs_trace_sharp_misses`.
@group(0) @binding(11) var<storage, read> miss_ctrl: array<u32, 4>;
@group(0) @binding(12) var<storage, read> miss_list: array<u32>;
const GLASS_SLOTS: u32 = 8u;

// Smooth-normal thresholds for back-facing early-out and curved terminator rays.
// `object.wgsl` `depth_normal` flips vertex normals on back-facing double-sided
// faces so `smooth_n` always faces the camera. When both `smooth_n` and `flat_n`
// face firmly away from the sun (>110 deg / >104 deg), neither normal maps nor
// curved terminators can catch unshadowed direct sun, skipping ray traversal.
const BACK_SMOOTH_DOT: f32 = -0.35;
const BACK_FLAT_DOT: f32 = -0.25;
// Margin past `dot(smooth_n, dir) == 0` where terminator sorting (`curved`)
// still runs so normal-mapped curved silhouettes stay seamless without forcing
// `RAY_FLAG_FORCE_NO_OPAQUE` on back-facing pixels firmly past the terminator.
const CURVED_SMOOTH_DOT: f32 = -0.05;

// Decodes the prepass's smooth mesh normal at `pixel` when bound (`params.mode.x`)
// and consistent with the geometric depth normal `flat_n` (matching rt_history.wgsl
// `smooth_normal`). Returns `vec4(smooth_n, 1.0)` when valid, else `vec4(flat_n, 0.0)`.
fn smooth_normal_valid(pixel: vec2<i32>, flat_n: vec3<f32>) -> vec4<f32> {
    if (params.mode.x <= 0.5) {
        return vec4<f32>(flat_n, 0.0);
    }
    let sn = mesh_normal(textureLoad(normal_tex, pixel, 0).xy);
    if (dot(sn, flat_n) > 0.7) {
        return vec4<f32>(sn, 1.0);
    }
    return vec4<f32>(flat_n, 0.0);
}

@compute @workgroup_size(8, 8)
fn cs_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    // reversed depth: 0 is the sky
    if (depth <= 0.0 || params.light.w < 0.5) {
        var contact = 0.0;
        if (params.mode.y > 0.5) {
            contact = textureLoad(contact_tex, pixel, 0).r;
        }
        textureStore(out_tex, pixel, vec4<f32>(contact, 0.0, 0.0, 0.0));
        textureStore(out_glass, pixel, vec4<f32>(1.0));
        return;
    }
    let n = normal_at(pixel, depth);
    let sm = smooth_normal_valid(pixel, n);
    let soft = params.soft.x > 0.0;
    let dir = sun_direction(params.light.xyz, params.soft.x, disc_point(id.xy, u32(params.soft.y)));
    let nl_flat = dot(n, dir);
    let nl_smooth = dot(sm.xyz, dir);
    if (sm.w > 0.5 && nl_smooth <= BACK_SMOOTH_DOT && nl_flat <= BACK_FLAT_DOT) {
        var contact = 0.0;
        if (soft && params.mode.y > 0.5) {
            contact = textureLoad(contact_tex, pixel, 0).r;
        }
        textureStore(out_glass, pixel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(
            out_tex,
            pixel,
            vec4<f32>(select(1.0, contact, soft), 1.0, select(0.0, pack_penumbra(0.0), soft), 0.0),
        );
        return;
    }
    let curved = nl_flat <= 0.0 && (sm.w < 0.5 || nl_smooth > CURVED_SMOOTH_DOT);
    var world = unproject(pixel, depth);
    let dist = distance(world, params.camera.xyz);
    // The ray starts from another point of the pixel's footprint each frame
    // (R2's sequence, Roberts 2018, from a start of the pixel's own), and
    // the history's average is the share of the footprint in shadow. From
    // the pixel's centre on every frame, the shadow of a part thinner than
    // a pixel showed only where it passed a centre, in dashes that crawled
    // as the view moved. Under a temporal anti-aliasing as well, whose
    // jitter moves the pixel's place too, but over the same few points
    // again and again: a still view's rays then said the same thing every
    // few frames, and rt_lights.wgsl `cs_lights_reuse`, which weighs a run
    // of frames as so many separate tries, took a line of sunlight a
    // twentieth of a pixel wide for one that had left.
    if (soft) {
        let p = vec2<f32>(id.xy);
        let start = vec2<f32>(ign(p + vec2<f32>(71.0, 3.0)), ign(p.yx + vec2<f32>(19.0, 59.0)));
        let index = f32(u32(params.soft.y) % 4096u);
        let at = fract(start + index * vec2<f32>(0.7548776662, 0.5698402910)) - vec2<f32>(0.5);
        world = params.camera.xyz + footprint_point(footprint(pixel, depth), at);
    }
    let origin = ray_origin(world, n, dist);
    var far = 0.0;
    var shift = 0.0;
    // (a counted tile's glass rides along whatever the choice, to say what
    // the rays meet: the light is the same either way)
    let counted = glass_tile_counts(id.xy, u32(params.soft.w));
    glass_weighed = 0u;
    let sun = sun_ray_curved(origin, n, dir, dist, params.mode.z, params.mode.w > 0.5, curved, params.soft.z > 0.5 && !counted, &far, &shift);
    if (counted && glass_rode) {
        let slot = 3u * (((id.x / 8u) * 7u + (id.y / 8u) * 13u) % GLASS_SLOTS);
        atomicAdd(&glass_tally[slot], 1u);
        if (sun.w > 0.5) {
            atomicAdd(&glass_tally[slot + 1u], 1u);
        }
        if (glass_weighed > 0u) {
            atomicAdd(&glass_tally[slot + 2u], glass_weighed);
        }
    }
    let shadow = 1.0 - sun.w;
    var contact = 0.0;
    if (params.mode.y > 0.5 && (soft || shadow < 0.5)) {
        contact = textureLoad(contact_tex, pixel, 0).r;
    }
    // how wide the penumbra of what stopped the ray is here, for
    // rt_lights.wgsl to tell a sharp shadow from a soft one, and in alpha
    // how fast that shadow moves (`shadow_haste`, 0 for one that stands):
    // it is averaged over no more frames than it stays true for
    let across = pixel_width(pixel, depth);
    let penumbra = penumbra_pixels(far, params.soft.x, across);
    let wide = pack_penumbra(penumbra);
    textureStore(out_glass, pixel, vec4<f32>(sun.rgb, ray_noted(counted, sun, contact)));
    textureStore(
        out_tex,
        pixel,
        vec4<f32>(
            select(max(shadow, contact), contact, soft),
            shadow,
            select(0.0, wide, soft && shadow > 0.5),
            select(0.0, shadow_haste(shift, penumbra * across, across), soft),
        ),
    );
}

// Sharp sun shadow (`soft.x == 0`): traces directly to the sun's centre
// without footprint jitter, disc sampling, penumbra packing or caster-shift
// tracking, trimming register pressure on Apple Silicon.
@compute @workgroup_size(8, 8)
fn cs_trace_sharp(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    if (depth <= 0.0 || params.light.w < 0.5) {
        var contact = 0.0;
        if (params.mode.y > 0.5) {
            contact = textureLoad(contact_tex, pixel, 0).r;
        }
        textureStore(out_tex, pixel, vec4<f32>(contact, 0.0, 0.0, 0.0));
        textureStore(out_glass, pixel, vec4<f32>(1.0));
        return;
    }
    let n = normal_at(pixel, depth);
    let sm = smooth_normal_valid(pixel, n);
    let dir = params.light.xyz;
    let nl_flat = dot(n, dir);
    let nl_smooth = dot(sm.xyz, dir);
    if (sm.w > 0.5 && nl_smooth <= BACK_SMOOTH_DOT && nl_flat <= BACK_FLAT_DOT) {
        textureStore(out_glass, pixel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(out_tex, pixel, vec4<f32>(1.0, 1.0, 0.0, 0.0));
        return;
    }
    let curved = nl_flat <= 0.0 && (sm.w < 0.5 || nl_smooth > CURVED_SMOOTH_DOT);
    let world = unproject(pixel, depth);
    let dist = distance(world, params.camera.xyz);
    let origin = ray_origin(world, n, dist);
    let skip_glass = params.soft.z < -0.5;
    let counted = !skip_glass && glass_tile_counts(id.xy, u32(params.soft.w));
    glass_weighed = 0u;
    let sun = sun_ray_sharp(origin, n, dir, dist, params.mode.z, params.mode.w > 0.5, curved, params.soft.z > 0.5 && !counted, skip_glass);
    if (counted && glass_rode) {
        let slot = 3u * (((id.x / 8u) * 7u + (id.y / 8u) * 13u) % GLASS_SLOTS);
        atomicAdd(&glass_tally[slot], 1u);
        if (sun.w > 0.5) {
            atomicAdd(&glass_tally[slot + 1u], 1u);
        }
        if (glass_weighed > 0u) {
            atomicAdd(&glass_tally[slot + 2u], glass_weighed);
        }
    }
    let shadow = 1.0 - sun.w;
    var mask = shadow;
    if (shadow < 0.5 && params.mode.y > 0.5) {
        mask = max(mask, textureLoad(contact_tex, pixel, 0).r);
    }
    textureStore(out_glass, pixel, vec4<f32>(select(sun.rgb, vec3<f32>(1.0), skip_glass), 1.0));
    textureStore(out_tex, pixel, vec4<f32>(mask, shadow, 0.0, 0.0));
}

// Strips the composition offset (+2.0 on x) from `normal_tex.xy`, returning
// the raw [0, 1] octahedral normal for `meta_out`.
fn normal_tex_oct(pixel: vec2<i32>) -> vec2<f32> {
    let raw = textureLoad(normal_tex, pixel, 0).xy;
    return vec2<f32>(raw.x - select(0.0, 2.0, raw.x > 1.5), raw.y);
}

// Picks the representative pixel `(ox, oy)` and depth inside a 2x2 block:
// prefers (0, 0) on solid surfaces and falls back to any non-sky pixel at
// silhouettes. Returns `vec3(depth, f32(ox), f32(oy))` with depth <= 0 for sky.
fn pick_half_block(base: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    var ox = 0;
    var oy = 0;
    var depth = textureLoad(depth_tex, base, 0);
    if (depth <= 0.0) {
        let p10 = min(base + vec2<i32>(1, 0), size - 1);
        let d10 = textureLoad(depth_tex, p10, 0);
        if (d10 > 0.0) {
            ox = p10.x - base.x;
            depth = d10;
        } else {
            let p01 = min(base + vec2<i32>(0, 1), size - 1);
            let d01 = textureLoad(depth_tex, p01, 0);
            if (d01 > 0.0) {
                oy = p01.y - base.y;
                depth = d01;
            } else {
                let p11 = min(base + vec2<i32>(1, 1), size - 1);
                let d11 = textureLoad(depth_tex, p11, 0);
                if (d11 > 0.0) {
                    ox = p11.x - base.x;
                    oy = p11.y - base.y;
                    depth = d11;
                }
            }
        }
    }
    return vec3<f32>(depth, f32(ox), f32(oy));
}

// Traces one half-res block `hp` for sharp Low RT sun shadows and writes both
// `out_tex` and `meta_out` (`age = 0.0`, signed by shadow). Reloads `normal_tex`
// after `sun_ray_sharp_solid` rather than keeping extra live registers across
// ray traversal.
fn trace_sharp_half_at(hp: vec2<i32>, size: vec2<i32>) {
    let base = hp * 2;
    if (any(base >= size)) {
        return;
    }
    let picked = pick_half_block(base, size);
    let depth = picked.x;
    if (depth <= 0.0) {
        textureStore(out_tex, hp, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        textureStore(meta_out, hp, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        return;
    }
    let ox = i32(picked.y + 0.5);
    let oy = i32(picked.z + 0.5);
    if (params.light.w < 0.5) {
        textureStore(out_tex, hp, vec4<f32>(0.0, picked.y, picked.z, 1.0));
        textureStore(meta_out, hp, vec4<f32>(depth, 0.0, 0.0, -1.0));
        return;
    }
    let pixel = base + vec2<i32>(ox, oy);
    let n = normal_at(pixel, depth);
    let sm = smooth_normal_valid(pixel, n);
    let dir = params.light.xyz;
    let nl_flat = dot(n, dir);
    let nl_smooth = dot(sm.xyz, dir);
    var shadow = 1.0;
    if (!(sm.w > 0.5 && nl_smooth <= BACK_SMOOTH_DOT && nl_flat <= BACK_FLAT_DOT)) {
        let curved = nl_flat <= 0.0 && (sm.w < 0.5 || nl_smooth > CURVED_SMOOTH_DOT);
        let world = unproject(pixel, depth);
        let dist = distance(world, params.camera.xyz);
        let origin = ray_origin(world, n, dist);
        shadow = sun_ray_sharp_solid(origin, n, dir, dist, params.mode.z, params.mode.w > 0.5, curved);
    }
    textureStore(out_tex, hp, vec4<f32>(shadow, picked.y, picked.z, 1.0));
    if (params.checker.z > 0.5) {
        let oct = normal_tex_oct(pixel);
        textureStore(meta_out, hp, vec4<f32>(depth, oct.x, oct.y, select(-1.0, 1.0, shadow > 0.5)));
    }
}

// Half-resolution sharp sun shadow trace (Low RT quality, sharp sun, no traced
// lights): when `params.checker.x > 0.5`, dispatches only the active parity
// columns (`half_w / 2` x `half_h`) so every 32-wide SIMD group is 100% dense;
// otherwise traces the full half-res grid.
@compute @workgroup_size(8, 8)
fn cs_trace_sharp_half(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.screen.xy);
    let checker_on = params.checker.x > 0.5;
    let parity = i32(params.checker.y + 0.5);
    let hp = select(
        vec2<i32>(id.xy),
        vec2<i32>(i32(id.x) * 2 + ((i32(id.y) + parity) & 1), i32(id.y)),
        checker_on,
    );
    trace_sharp_half_at(hp, size);
}

// Indirect miss-only trace dispatched from `miss_ctrl` after
// `cs_reproject_sharp_half` (`rt_shadows_reproject.wgsl`) compacts disoccluded
// and moving inactive-parity pixels into `miss_list`.
@compute @workgroup_size(64, 1, 1)
fn cs_trace_sharp_misses(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = min(miss_ctrl[3], arrayLength(&miss_list));
    if (id.x >= count) {
        return;
    }
    let packed = miss_list[id.x];
    let hp = vec2<i32>(i32(packed & 0xffffu), i32(packed >> 16u));
    trace_sharp_half_at(hp, vec2<i32>(params.screen.xy));
}
