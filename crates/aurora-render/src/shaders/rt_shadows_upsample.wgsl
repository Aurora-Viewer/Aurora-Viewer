// Edge-aware depth/normal bilateral upsample for half-resolution sharp RT sun
// shadows (`rt_shadows.wgsl` `cs_trace_sharp_half`, Low RT quality).
// Uses f16 arithmetic when `Features::SHADER_F16` is supported (substituted by
// `rt_shadows.rs` `upsample_source`), keeping full-res reverse-Z depth
// comparisons in f32 to avoid precision loss at long range.

alias fh = f32;
alias fh2 = vec2<f32>;
alias fh3 = vec3<f32>;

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
@group(0) @binding(2) var contact_tex: texture_2d<f32>;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
@group(0) @binding(4) var half_tex: texture_2d<f32>;
@group(0) @binding(5) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_glass: texture_storage_2d<rgba16float, write>;

// Octahedral smooth normal decoder matching rt_view.wgsl `mesh_normal`.
fn upsample_mesh_normal(packed: vec2<f32>) -> fh3 {
    let e = fh2(fh(packed.x - select(0.0, 2.0, packed.x > 1.5)), fh(packed.y)) * fh(2.0) - fh2(fh(1.0));
    var n = fh3(e, fh(1.0) - abs(e.x) - abs(e.y));
    if (n.z < fh(0.0)) {
        let s = select(fh2(fh(-1.0)), fh2(fh(1.0)), n.xy >= fh2(fh(0.0)));
        n = fh3((fh2(fh(1.0)) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

@compute @workgroup_size(8, 8)
fn cs_upsample_sharp(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    let size = vec2<i32>(params.screen.xy);
    if (any(pixel >= size)) {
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
    let half_size = (size + vec2<i32>(1)) >> vec2<u32>(1u);
    let own_h = pixel >> vec2<u32>(1u);
    let own = textureLoad(half_tex, own_h, 0);
    let own_sp = own_h * 2 + vec2<i32>(i32(own.y + 0.5), i32(own.z + 0.5));
    var shadow = fh(own.x);
    if (!(own.w > 0.5 && all(own_sp == pixel))) {
        let sx = select(1, -1, pixel.x < own_sp.x);
        let sy = select(1, -1, pixel.y < own_sp.y);
        let hx1 = clamp(own_h.x + sx, 0, half_size.x - 1);
        let hy1 = clamp(own_h.y + sy, 0, half_size.y - 1);
        let h00 = own;
        let h10 = textureLoad(half_tex, vec2<i32>(hx1, own_h.y), 0);
        let h01 = textureLoad(half_tex, vec2<i32>(own_h.x, hy1), 0);
        let h11 = textureLoad(half_tex, vec2<i32>(hx1, hy1), 0);
        // Uniform-region shortcut: when all 4 bracketing half-res samples are
        // valid and agree (true on ~95% of pixels away from shadow edges), any
        // non-negative bilateral weighting yields the identical value — skip
        // all neighbor depth/normal fetches, oct decodes, and exponentials.
        let all_valid = h00.w > 0.5 && h10.w > 0.5 && h01.w > 0.5 && h11.w > 0.5;
        let uniform_sh = all_valid && h00.x == h10.x && h00.x == h01.x && h00.x == h11.x;
        if (!uniform_sh) {
            let has_n = params.mode.x > 0.5;
            var n_p = fh3(fh(0.0));
            if (has_n) {
                n_p = upsample_mesh_normal(textureLoad(normal_tex, pixel, 0).xy);
            }
            var sum = fh(0.0);
            var wsum = fh(0.0);
            for (var i = 0; i < 4; i++) {
                var hc: vec2<i32>;
                var h: vec4<f32>;
                if (i == 0) {
                    hc = own_h;
                    h = h00;
                } else if (i == 1) {
                    hc = vec2<i32>(hx1, own_h.y);
                    h = h10;
                } else if (i == 2) {
                    hc = vec2<i32>(own_h.x, hy1);
                    h = h01;
                } else {
                    hc = vec2<i32>(hx1, hy1);
                    h = h11;
                }
                if (h.w <= 0.5) {
                    continue;
                }
                let sp = hc * 2 + vec2<i32>(i32(h.y + 0.5), i32(h.z + 0.5));
                let sd = textureLoad(depth_tex, sp, 0);
                if (sd <= 0.0) {
                    continue;
                }
                // Infinite reverse-Z depth = near / z: relative difference is exact
                // linear view-distance ratio; sigma = 1.5% blocks shadow bleeding
                // across depth edges without fragmenting grazing surfaces.
                let s = min(abs(depth - sd) / max(depth, sd) * 66.6667, 8.0);
                let wd = fh(exp(-0.5 * s * s));
                var wn = fh(1.0);
                if (has_n) {
                    let n_s = upsample_mesh_normal(textureLoad(normal_tex, sp, 0).xy);
                    let nd = max(dot(n_p, n_s), fh(0.0));
                    let nd2 = nd * nd;
                    let nd4 = nd2 * nd2;
                    wn = nd4 * nd4;
                }
                let dist = abs(fh2(vec2<f32>(pixel - sp)));
                let wb = max(fh(0.0), fh(1.0) - fh(0.5) * dist.x) * max(fh(0.0), fh(1.0) - fh(0.5) * dist.y);
                let w = max(wb, fh(0.02)) * wd * wn;
                sum += fh(h.x) * w;
                wsum += w;
            }
            if (wsum > fh(1e-4)) {
                shadow = sum / wsum;
            }
        }
    }
    let sh = f32(shadow);
    var mask = sh;
    if (sh < 0.5 && params.mode.y > 0.5) {
        mask = max(mask, textureLoad(contact_tex, pixel, 0).r);
    }
    textureStore(out_glass, pixel, vec4<f32>(1.0));
    textureStore(out_tex, pixel, vec4<f32>(mask, sh, 0.0, 0.0));
}
