// How far Ray Reconstruction follows this frame at each pixel, over what it
// remembers (dlss.rs `Follow`): its responsivity mask (NVIDIA's RR guide,
// 3.4.14), one pass at the render size, drawn only in a frame where
// something moves near the view.
//
// What goes by lights the ground beside it and hides the sky from it, and
// Ray Reconstruction, which moves its memory with each surface, kept what
// the ground showed before: at 3 m/s the road came out dark behind a
// vehicle that had just stood over it, though the picture it was given was
// right. The mask is the rule of the traced light's own history
// (rt_gi.wgsl `movers_fresh`).
struct U {
    // this frame's unjittered clip space to world space
    inv_view_proj: mat4x4<f32>,
    // and to last frame's (main.motion_reproj)
    reproj: mat4x4<f32>,
    // where the jitter moved the image, in uv
    jitter_uv: vec2<f32>,
    // the things that move, and their table (rt_movers.rs `Movers::table`)
    count: f32,
    pad: f32,
    movers: array<vec4<f32>, 24>,
};
@group(0) @binding(0) var depth_tex: texture_depth_2d;
// zw: the pixel's screen motion since the last frame, in uv
@group(0) @binding(1) var motion_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: U;

// The mask where the light is all new. The guide's own range ends at 1,
// which took a tenth of the dark road away; 3 took a third, 6 nearly all,
// with no more grain.
const FOLLOW: f32 = 6.0;
// rt_gi.wgsl `movers_fresh`
const MOVER_LAG: f32 = 0.05;
const MOVER_NEAR: f32 = 0.25;
// How far outside the box of a thing its own surface may be, and how far
// over the box's foot the ground under it may reach (m).
const ON_MOVER: f32 = 0.02;
const FOOT: f32 = 0.1;

// The mask at `p`; `moving` where the surface moves by itself.
fn follow(p: vec3<f32>, moving: bool) -> f32 {
    if (moving) {
        return 0.0;
    }
    var fresh = 0.0;
    for (var i = 0u; i < u32(u.count); i++) {
        let at = u.movers[3u * i];
        let size = u.movers[3u * i + 1u];
        let way = u.movers[3u * i + 2u].xy;
        let d = p - at.xyz;
        let q = vec3<f32>(dot(way, d.xy), way.x * d.y - way.y * d.x, d.z);
        // on the thing itself, where the view goes along with it and its
        // motion on the screen tells nothing: its light goes along too
        if (all(abs(q) <= size.xyz + vec3<f32>(ON_MOVER)) && q.z > FOOT - size.z) {
            return 0.0;
        }
        let near = length(max(abs(q) - size.xyz, vec3<f32>(0.0)));
        let share = size.w / (size.w + near);
        fresh += share * share * at.w / (MOVER_LAG * max(near, MOVER_NEAR));
    }
    return FOLLOW * min(fresh, 1.0);
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Out(vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(p.x, 1.0 - p.y));
}

@fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.pos.xy);
    let depth = textureLoad(depth_tex, pixel, 0);
    // the sky (reversed Z: nothing drawn is 0)
    if (depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = in.uv - u.jitter_uv;
    let clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let world = u.inv_view_proj * clip;
    // what moves by itself is where the camera's own move does not put it,
    // past a pixel and a half (rt_history.wgsl `back_from`)
    let motion = textureLoad(motion_tex, pixel, 0).zw;
    var moving = false;
    if (any(motion != vec2<f32>(0.0))) {
        let then = u.reproj * clip;
        let still = vec2<f32>(then.x / then.w * 0.5 + 0.5, 0.5 - then.y / then.w * 0.5);
        let size = vec2<f32>(textureDimensions(depth_tex));
        moving = then.w <= 0.0 || length((still - (uv - motion)) * size) > 1.5;
    }
    return vec4<f32>(follow(world.xyz / world.w, moving), 0.0, 0.0, 0.0);
}
