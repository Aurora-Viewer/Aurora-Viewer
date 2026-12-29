// Zero-spill temporal reprojection pass for 2-frame checkerboard half-res
// sharp RT sun shadows (`rt_shadows.wgsl` `cs_trace_sharp_half`, Low RT
// quality). Kept free of `ray_query` and TLAS bindings so Metal compiles it
// with 0 B thread-local stack spill at full occupancy; disoccluded and moving
// pixels are compacted into `miss_list` for indirect ray tracing by
// `cs_trace_sharp_misses`.
//
// `prev_meta_tex` / `meta_out` hold `(depth, oct_x, oct_y, signed_age)` in
// plain `f32` (no `bitcast<f32>` packing, avoiding Metal subnormal flush on
// flat horizontal normals), where `signed_age = (age + 1.0) * select(-1.0, 1.0, shadow > 0.5)`.

struct Params {
    world_from_clip: mat4x4<f32>,
    camera: vec4<f32>,
    light: vec4<f32>,
    screen: vec4<f32>,
    mode: vec4<f32>,
    soft: vec4<f32>,
    prev_clip_from_world: mat4x4<f32>,
    checker: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
@group(0) @binding(3) var prev_meta_tex: texture_2d<f32>;
@group(0) @binding(4) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var meta_out: texture_storage_2d<rgba32float, write>;
// `[groups_x, groups_y, groups_z, count]` for `dispatch_workgroups_indirect`
// of `cs_trace_sharp_misses` (`@workgroup_size(64, 1, 1)`).
@group(0) @binding(6) var<storage, read_write> miss_ctrl: array<atomic<u32>, 4>;
@group(0) @binding(7) var<storage, read_write> miss_list: array<u32>;

fn unproject(pixel: vec2<i32>, depth: f32) -> vec3<f32> {
    let ndc = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0)
        + vec2<f32>(-1.0, 1.0);
    let world = params.world_from_clip * vec4<f32>(ndc, depth, 1.0);
    return world.xyz / world.w;
}

fn decode_oct(oct: vec2<f32>) -> vec3<f32> {
    let e = oct * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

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

// Every representative in a 2x2 block shares the same history, including
// fallback pixels and the partial blocks at an odd viewport edge.
fn history_block(uv: vec2<f32>, size: vec2<i32>) -> vec2<i32> {
    let pixel = min(vec2<i32>(uv * vec2<f32>(size)), size - 1);
    return pixel / 2;
}

// Only reuse a static surface. Out-of-range motion cannot establish a match.
fn motion_matches_camera(motion: vec2<f32>, camera_motion: vec2<f32>, size: vec2<f32>) -> bool {
    let delta_px = (motion - camera_motion) * size;
    return all(abs(motion) < vec2<f32>(2.0)) && dot(delta_px, delta_px) <= 0.75 * 0.75;
}

@compute @workgroup_size(8, 8)
fn cs_reproject_sharp_half(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.screen.xy);
    let parity = (i32(params.checker.y + 0.5) ^ 1) & 1;
    let hp = vec2<i32>(i32(id.x) * 2 + ((i32(id.y) + parity) & 1), i32(id.y));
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
    if (params.light.w < 0.5) {
        textureStore(out_tex, hp, vec4<f32>(0.0, picked.y, picked.z, 1.0));
        textureStore(meta_out, hp, vec4<f32>(depth, 0.0, 0.0, -1.0));
        return;
    }
    let pixel = base + vec2<i32>(i32(picked.y + 0.5), i32(picked.z + 0.5));
    let nm = textureLoad(normal_tex, pixel, 0);
    let oct = vec2<f32>(nm.x - select(0.0, 2.0, nm.x > 1.5), nm.y);
    let sn = decode_oct(oct);
    let world = unproject(pixel, depth);
    // `params.prev_clip_from_world` is built with `history_projection` so static
    // surfaces land on `cur_uv` regardless of TAA jitter.
    let prev_clip = params.prev_clip_from_world * vec4<f32>(world, 1.0);
    if (prev_clip.w > 1e-6) {
        let prev_ndc = prev_clip.xyz / prev_clip.w;
        let prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
        let expected_d = prev_ndc.z;
        let cur_uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw;
        let static_surface = motion_matches_camera(nm.zw, cur_uv - prev_uv, params.screen.xy);
        if (static_surface && expected_d > 0.0 && all(prev_uv >= vec2<f32>(0.0)) && all(prev_uv < vec2<f32>(1.0))) {
            let prev_hp = history_block(prev_uv, size);
            let pm = textureLoad(prev_meta_tex, prev_hp, 0);
            let pm_age = abs(pm.w) - 1.0;
            if (pm.x > 0.0 && pm.w != 0.0 && pm_age < 1.5) {
                let rel_d = abs(pm.x - expected_d) / max(pm.x, expected_d);
                if (rel_d < 0.015 && dot(decode_oct(pm.yz), sn) > 0.94) {
                    let sh = select(0.0, 1.0, pm.w > 0.0);
                    let next_signed = select(-(pm_age + 2.0), pm_age + 2.0, pm.w > 0.0);
                    textureStore(out_tex, hp, vec4<f32>(sh, picked.y, picked.z, 1.0));
                    textureStore(meta_out, hp, vec4<f32>(depth, oct.x, oct.y, next_signed));
                    return;
                }
            }
        }
    }
    let idx = atomicAdd(&miss_ctrl[3], 1u);
    if (idx < arrayLength(&miss_list)) {
        miss_list[idx] = u32(hp.x) | (u32(hp.y) << 16u);
        if ((idx & 63u) == 0u) {
            atomicAdd(&miss_ctrl[0], 1u);
            atomicStore(&miss_ctrl[1], 1u);
            atomicStore(&miss_ctrl[2], 1u);
        }
    }
}
