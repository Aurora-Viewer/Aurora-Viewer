// The softened middle of a moment (ui_soft.rs): what is on the screen so
// far, in a pyramid of halved copies. The blur is sharp at the rim of the
// ellipse and widens toward its middle, so that no sharp copy ever shows
// through a blurred one.

struct Halve {
    // one texel of the level read, in its coordinates
    texel: vec4<f32>,
}
@group(0) @binding(0) var level: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var<uniform> halve: Halve;

struct Soft {
    // the ellipse: its middle and half its size, in pixels
    ellipse: vec4<f32>,
    // the surface's size, the widest level, the grain against banding
    screen: vec4<f32>,
}
@group(0) @binding(3) var<uniform> soft: Soft;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

// each texel from the 4 x 4 under it: 4 taps between texels
@fragment
fn fs_halve(v: Vertex) -> @location(0) vec4<f32> {
    let d = halve.texel.xy;
    return 0.25 * (textureSampleLevel(level, smooth_sampler, v.uv + d * vec2<f32>(-1.0, -1.0), 0.0)
        + textureSampleLevel(level, smooth_sampler, v.uv + d * vec2<f32>(1.0, -1.0), 0.0)
        + textureSampleLevel(level, smooth_sampler, v.uv + d * vec2<f32>(-1.0, 1.0), 0.0)
        + textureSampleLevel(level, smooth_sampler, v.uv + d * vec2<f32>(1.0, 1.0), 0.0));
}

// a level through a cubic B-spline, in 4 taps: no square of its texels
fn spline(uv: vec2<f32>, at: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(level, i32(at)));
    let p = uv * size - 0.5;
    let i = floor(p);
    let f = p - i;
    let g = 1.0 - f;
    let w0 = g * g * g / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let w2 = 1.0 - w0 - w1 - w3;
    let low = w0 + w1;
    let high = w2 + w3;
    let a = (i - 0.5 + w1 / low) / size;
    let b = (i + 1.5 + w3 / high) / size;
    return low.y * (low.x * textureSampleLevel(level, smooth_sampler, a, at).rgb
            + high.x * textureSampleLevel(level, smooth_sampler, vec2<f32>(b.x, a.y), at).rgb)
        + high.y * (low.x * textureSampleLevel(level, smooth_sampler, vec2<f32>(a.x, b.y), at).rgb
            + high.x * textureSampleLevel(level, smooth_sampler, b, at).rgb);
}

fn grain(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
}

@fragment
fn fs_soft(v: Vertex) -> @location(0) vec4<f32> {
    let out = length((v.position.xy - soft.ellipse.xy) / max(soft.ellipse.zw, vec2<f32>(1.0)));
    if out >= 1.0 {
        discard;
    }
    let t = clamp((1.0 - out) / 0.62, 0.0, 1.0);
    // the width of the blur grows evenly, and each level doubles it
    let wide = t * t * (3.0 - 2.0 * t) * (exp2(soft.screen.z) - 1.0);
    let at = log2(1.0 + wide);
    let uv = v.position.xy / soft.screen.xy;
    let below = floor(at);
    var fine: vec3<f32>;
    if below < 1.0 {
        fine = textureSampleLevel(level, smooth_sampler, uv, 0.0).rgb;
    } else {
        fine = spline(uv, below);
    }
    let color = mix(fine, spline(uv, below + 1.0), at - below);
    return vec4<f32>(color + grain(v.position.xy) * soft.screen.w, 1.0);
}
