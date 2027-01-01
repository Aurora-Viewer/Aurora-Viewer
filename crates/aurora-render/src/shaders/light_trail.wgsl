// The trail of a light moved through the photo (light_trail.rs), Aurora's
// own: each segment of it a line with round ends, as wide on screen as it is
// in the world and as blurred as the lens makes it there. The segments are
// drawn into an image of their own, the brightest kept at each pixel, so that
// two that meet make one line and no bead; then that light is laid over the
// picture.

struct Dof {
    inv_proj: mat4x4<f32>,
    // coc scale (pixels for (s - z) / z; 0: all sharp), focus distance (m),
    // largest blur (pixels)
    lens: vec4<f32>,
    // width and height of the image, pixels for a metre at a metre
    sizes: vec4<f32>,
    // x: the far end of the sharp zone (m), lens.y its near end
    band: vec4<f32>,
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> dof: Dof;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_trail: texture_2d<f32>;
@group(0) @binding(3) var t_picture: texture_2d<f32>;

// A segment nearer than this to the camera is cut there (m).
const NEAR: f32 = 0.05;

struct Segment {
    @builtin(vertex_index) vi: u32,
    // xyz: an end, w: the trail's width (m)
    @location(0) a: vec4<f32>,
    @location(1) b: vec4<f32>,
    @location(2) color: vec4<f32>,
};

struct Out {
    @builtin(position) clip: vec4<f32>,
    // the ends in pixels
    @location(0) @interpolate(flat) ends: vec4<f32>,
    // half the drawn width at each end (pixels), how far away each end is (m)
    @location(1) @interpolate(flat) wide: vec4<f32>,
    // what the drawn width leaves of the brightness at each end, how soft the
    // edge is there (0: sharp, 1: all of the half width)
    @location(2) @interpolate(flat) soft: vec4<f32>,
    // rgb, w: the width (m)
    @location(3) @interpolate(flat) color: vec4<f32>,
};

// Distance along the view axis of a depth value (reverse-Z, any projection).
fn view_depth(d: f32, uv: vec2<f32>) -> f32 {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let p = dof.inv_proj * ndc;
    if (abs(p.w) < 1e-9) {
        return 1e9;
    }
    return max(-p.z / p.w, 1e-3);
}

// The lens's circle at a distance (the depth of field's own, dof.wgsl).
fn coc(z: f32) -> f32 {
    return lens_circle(z, dof.lens.x, dof.lens.y, dof.band.x, dof.lens.z);
}

// The most a trail glows: a lamp that is plainly lit.
const GLOW: f32 = 0.6;

// A line `width` pixels wide under a circle of `circle`: as wide as the two
// together, a pixel at least, and what is left of its brightness for as much
// light. light_trail.rs `blurred`.
fn blurred(width: f32, circle: f32) -> vec2<f32> {
    let drawn = length(vec2<f32>(max(width, 1.0), circle));
    return vec2<f32>(drawn, width / drawn);
}

fn pixel(p: vec4<f32>) -> vec2<f32> {
    let clip = dof.proj * p;
    let ndc = clip.xy / clip.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * dof.sizes.xy;
}

@vertex
fn vs_trail(in: Segment) -> Out {
    var o: Out;
    o.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    o.color = vec4<f32>(in.color.rgb, in.a.w);
    var a = dof.view * vec4<f32>(in.a.xyz, 1.0);
    var b = dof.view * vec4<f32>(in.b.xyz, 1.0);
    if (a.z > -NEAR && b.z > -NEAR) {
        return o;
    }
    // (an end behind the camera is brought before it, along the segment)
    if (a.z > -NEAR) {
        a = mix(a, b, (a.z + NEAR) / (a.z - b.z));
    } else if (b.z > -NEAR) {
        b = mix(b, a, (b.z + NEAR) / (b.z - a.z));
    }
    let far = max(vec2<f32>(-a.z, -b.z), vec2<f32>(NEAR));
    let circle = vec2<f32>(abs(coc(far.x)), abs(coc(far.y)));
    let at_a = blurred(in.a.w * dof.sizes.z / far.x, circle.x);
    let at_b = blurred(in.a.w * dof.sizes.z / far.y, circle.y);
    o.ends = vec4<f32>(pixel(a), pixel(b));
    o.wide = vec4<f32>(at_a.x * 0.5, at_b.x * 0.5, far);
    o.soft = vec4<f32>(at_a.y, at_b.y, circle.x / at_a.x, circle.y / at_b.x);
    // the box of the line and its round ends, a pixel around for its edge
    let along = o.ends.zw - o.ends.xy;
    let long = length(along);
    let d = select(vec2<f32>(1.0, 0.0), along / max(long, 1e-6), long > 1e-3);
    let n = vec2<f32>(-d.y, d.x);
    let r = max(o.wide.x, o.wide.y) + 1.5;
    let cx = array<f32, 6>(0.0, 1.0, 1.0, 0.0, 1.0, 0.0);
    let cy = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let c = vec2<f32>(cx[in.vi % 6u], cy[in.vi % 6u]);
    let p = mix(o.ends.xy - d * r, o.ends.zw + d * r, c.x) + n * c.y * r;
    o.clip = vec4<f32>(p.x / dof.sizes.x * 2.0 - 1.0, 1.0 - p.y / dof.sizes.y * 2.0, 0.5, 1.0);
    return o;
}

@fragment
fn fs_trail(in: Out) -> @location(0) vec4<f32> {
    let along = in.ends.zw - in.ends.xy;
    let start = in.clip.xy - in.ends.xy;
    let t = clamp(dot(start, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
    let away = length(start - along * t);
    let half_width = mix(in.wide.x, in.wide.y, t);
    let soft = mix(in.soft.z, in.soft.w, t);
    let cover = 1.0 - smoothstep(half_width * (1.0 - soft) - 0.5, half_width + 0.5, away);
    // how far that point of the line is, against what is drawn there: it
    // sinks into a surface over its own thickness
    let distance = 1.0 / mix(1.0 / in.wide.z, 1.0 / in.wide.w, t);
    let px = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), vec2<i32>(dof.sizes.xy) - vec2<i32>(1));
    let scene = view_depth(textureLoad(t_depth, px, 0), in.clip.xy / dof.sizes.xy);
    let seen = clamp((scene - distance) / max(in.color.w * 0.5, 1e-3) + 0.5, 0.0, 1.0);
    let light = in.color.rgb * mix(in.soft.x, in.soft.y, t) * cover * seen;
    // (its glow amount, as an object's: by its light, for a trail turned down
    // to leave what is behind it as it is)
    let most = max(light.r, max(light.g, light.b));
    return vec4<f32>(light, GLOW * most / (1.0 + most));
}

@vertex
fn vs_lay(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

// The trails' light over the picture (blended One + One).
@fragment
fn fs_lay(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(t_trail, vec2<i32>(at.xy), 0);
}

// The same in a picture of its own: the one under it is shown again.
@fragment
fn fs_with(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let picture = textureLoad(t_picture, vec2<i32>(at.xy), 0);
    return picture + textureLoad(t_trail, vec2<i32>(at.xy), 0);
}
