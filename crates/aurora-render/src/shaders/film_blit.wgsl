// GPU crop, bilinear downscale, and optional opaque-alpha blit for film readback.
// Avoids reading back full 4K/8K viewports to the CPU when recording at a smaller
// target resolution or cropped aspect ratio.

struct Params {
    // Source UV rectangle: (min_u, min_v, span_u, span_v)
    uv_rect: vec4<f32>,
    // 1.0 to force opaque alpha (standard video), 0.0 to preserve alpha (cutout).
    opaque: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    // Fullscreen triangle covering [-1, 1] x [-1, 1] with UV in [0, 1]^2 (top-left origin).
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    var out: VsOut;
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = params.uv_rect.xy + in.uv * params.uv_rect.zw;
    let c = textureSampleLevel(src_tex, src_sampler, uv, 0.0);
    let a = max(c.a, params.opaque);
    return vec4<f32>(c.rgb, a);
}
