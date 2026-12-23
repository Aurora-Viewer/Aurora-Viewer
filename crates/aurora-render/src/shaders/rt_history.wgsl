// Where a pixel's surface was last frame, for the traced passes that keep a
// history (rt_gi.wgsl, rt_lights.wgsl). A still surface goes back through
// the camera alone; one that moved on its own (an avatar, a moving object)
// through the depth prepass's motion, as taa.wgsl reprojects them.
//
// Expects `params.prev_clip_from_world`, `params.camera` (w: 1 when
// `motion_tex` is the prepass's and not a black stand-in),
// `params.prev_camera`, `params.screen`, `params.changed` and
// `params.changes` (`light_changed`), and `motion_tex` (the prepass's
// normals and motion target: xy the mesh's smooth normal, object.wgsl
// `depth_normal`; zw the pixel's screen motion since last frame, in uv, 0
// where nothing moved or no motion was drawn).

struct Back {
    // last frame's pixel (full resolution), negative off its screen
    at: vec2<f32>,
    // the distance from last frame's eye its history should have, and how
    // far from it the history may be and still be the same surface
    expected: f32,
    tolerance: f32,
    // the surface moved on its own, further than half a pixel's jitter
    moving: bool,
    // or at all: a body that sways, a pixel a frame or less
    rides: bool,
};

// What the motion and the view's own move may differ by on a surface that
// stands (pixels).
const SURFACE_STANDS: f32 = 0.05;

// A clip-space place of last frame as its screen's pixel (full resolution),
// or negative off it.
fn screen_place(clip: vec4<f32>) -> vec2<f32> {
    if (clip.w <= 0.0) {
        return vec2<f32>(-1.0);
    }
    let ndc = clip.xy / clip.w;
    if (any(abs(ndc) >= vec2<f32>(1.0))) {
        return vec2<f32>(-1.0);
    }
    return (ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.screen.xy;
}

// Where `p` was on last frame's screen (full resolution pixels), or
// negative off it.
fn prev_pixel(p: vec3<f32>) -> vec2<f32> {
    return screen_place(params.prev_clip_from_world * vec4<f32>(p, 1.0));
}

// Where the surface `pixel` shows at `depth` was on last frame's screen by
// the camera's move alone, through `reproj`: this frame's clip space to
// last frame's (rt_shadows.rs `prev_clip_from_clip`), which never names a
// place of the region. One told in the region's coordinates is rounded to a
// float's steps there, 0.12 mm at 2,000 m up, which is a pixel's width on a
// surface 30 cm from the eye: a still view then read its history up to
// pixels from its own pixel, another way at each, and a skin that barely
// moves counted as one that crossed the screen. Its shadow kept
// `HISTORY_MOVING` frames, in rings that followed the float's steps over the
// body (2026-12-06, grid report: specks on an avatar seen close on a
// platform at 2,019 m, none of them at 22 m).
fn prev_pixel_through(reproj: mat4x4<f32>, pixel: vec2<i32>, depth: f32) -> vec2<f32> {
    let ndc = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0)
        + vec2<f32>(-1.0, 1.0);
    return screen_place(reproj * vec4<f32>(ndc, depth, 1.0));
}

// A float's step at the eye's place in the region, in pixels on a surface
// `dist` from the eye: how coarse the prepass's motion is there. It is drawn
// through each frame's eye, both rounded to that step.
fn motion_coarse(dist: f32) -> f32 {
    let eye = abs(params.camera.xyz);
    return 1.2e-7 * max(eye.x, max(eye.y, eye.z)) * params.screen.y / max(dist, 1e-3);
}

// Where the surface at `pixel` (`world`, `dist` from the eye) was last
// frame, `still` being where the camera's move alone puts it on last
// frame's screen (`prev_pixel_through`).
fn back_from(pixel: vec2<i32>, still: vec2<f32>, world: vec3<f32>, dist: f32) -> Back {
    let expected = distance(world, params.prev_camera.xyz);
    var b = Back(still, expected, 0.02 + 0.03 * expected, false, false);
    let m = textureLoad(motion_tex, pixel, 0).zw;
    // (camera.w 2: a photo's round, nothing moved since the one before)
    if (params.camera.w < 1.5 && any(m != vec2<f32>(0.0))) {
        let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw - m;
        let at = uv * params.screen.xy;
        // the motion has no jitter and this pixel does: half a pixel each
        // way still counts as the camera's own move, and so does what the
        // motion cannot tell from none (`motion_coarse`)
        if (still.x < 0.0 || distance(at, still) > 1.5 + motion_coarse(dist)) {
            b.moving = true;
            b.at = select(vec2<f32>(-1.0), at, all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)));
            // where it stood then is unknown: about as far as now, give or
            // take the eye's own move
            b.expected = dist;
            b.tolerance = 0.05 + 0.03 * dist + distance(params.camera.xyz, params.prev_camera.xyz);
            b.rides = true;
        } else if (distance(at, still) > SURFACE_STANDS + motion_coarse(dist)) {
            // A slower one's history is where it was all the same. Read
            // where the camera's move alone puts it, a pixel beside at each
            // frame, the light slid over the skin for as many frames as the
            // history holds: patches on a body that sways (2026-12-22, grid
            // report).
            b.at = at;
            b.rides = true;
        }
    }
    return b;
}

// The frames the history of a surface that moves on its own may average:
// `long`, a still surface's, while the mean of its last `short` frames
// (`fast`, a luminance) agrees with the long history's (`slow`) within that
// mean's own noise (`sigma`, its standard error), down to `short` once the
// two are twice that apart. Its light changes as it goes, and a long
// history trailed behind it: it kept `short` frames whatever they showed,
// and their noise with them, on a body that walks through even light as on
// one that steps out of a shadow. The anti-lag of NVIDIA's ReBLUR (Ray
// Tracing Gems II, chapter 49: the history's length follows how far the
// fast history is from the slow one). A light without noise: 2 % of it
// apart is no lag, which the two means' rounding alone could be.
fn settled_frames(slow: f32, fast: f32, sigma: f32, long: f32, short: f32) -> f32 {
    let lag = abs(slow - fast) / max(sigma, 1e-4 + 0.02 * max(slow, fast));
    return mix(long, min(short, long), smoothstep(1.0, 2.0, lag));
}

// The same as it was read until 2026-12-06, through the place's coordinates
// in the region (`prev_pixel`): what the diagnosis `AURORA_RT_AB` compares
// `back_from` with (its `height`, rt_shadows.rs `ab_off`).
fn back_of(pixel: vec2<i32>, world: vec3<f32>, dist: f32) -> Back {
    let still = prev_pixel(world);
    let expected = distance(world, params.prev_camera.xyz);
    var b = Back(still, expected, 0.02 + 0.03 * expected, false, false);
    let m = textureLoad(motion_tex, pixel, 0).zw;
    if (params.camera.w < 1.5 && any(m != vec2<f32>(0.0))) {
        let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw - m;
        let at = uv * params.screen.xy;
        if (still.x < 0.0 || distance(at, still) > 1.5) {
            b.moving = true;
            b.at = select(vec2<f32>(-1.0), at, all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)));
            b.expected = dist;
            b.tolerance = 0.05 + 0.03 * dist + distance(params.camera.xyz, params.prev_camera.xyz);
        }
    }
    return b;
}

// The mesh's smooth normal a pixel of the prepass's normals target holds
// (`packed`, its xy), the shading's without its normal map; `flat`, the
// triangle's from depth (rt_view.wgsl `normal_at`), where the prepass drew
// none: the target is cleared to 0, which no normal packs to (object.wgsl
// `oct_encode`; dlss_motion.wgsl `motion_of` tells a drawn pixel so too).
// `near`: `flat` as well where the two are more than 45° apart, for a pass
// whose depth is not the one the target's normals were drawn with
// (rt_reflect.wgsl `face_normal`).
fn drawn_normal(packed: vec2<f32>, flat: vec3<f32>, near: bool) -> vec3<f32> {
    if (all(packed == vec2<f32>(0.0))) {
        return flat;
    }
    let n = mesh_normal(packed);
    if (near && dot(n, flat) <= 0.7) {
        return flat;
    }
    return n;
}

// The mesh's smooth normal at `pixel` where the prepass drew one, else
// `flat` (`drawn_normal`). A low-poly mesh is lit by the first: what the
// lights are weighed by, and what tells a surface from the next, follow it,
// or each triangle shows (gtao.wgsl `oct_decode`, #993). However far it
// leans from the triangle's: in a fold a mesh's vertex normals lean more
// than 45° from their triangles', and one that far was taken for another
// surface's, the triangle's in its place, on one side of a straight line
// inside the triangle. With two lights or more the lamps' share counted
// the wrong light's shadow there (rt_lights.wgsl `light_target`), and the
// indirect light was weighed and shared about another normal (rt_gi.wgsl
// `gi_normal`): pale, saw-toothed slivers along the creases of a body.
// For the passes that read the target as the prepass and the receivers of
// their own depth left it, the lamps' and the indirect light's: there a
// drawn normal is the surface's (renderer.rs "occlusion depth"; the
// reflections read it later, `face_normal`). `AURORA_RT_AB=smooth` taken
// out is a quarter more in the mode (rt_shadows.rs `Round::normal_mode`).
fn smooth_normal(pixel: vec2<i32>, flat: vec3<f32>) -> vec3<f32> {
    if (params.camera.w < 0.5) {
        return flat;
    }
    return drawn_normal(textureLoad(motion_tex, pixel, 0).xy, flat, fract(params.camera.w) > 0.125);
}

// The denoiser's guide of a pixel (rt_denoise.wgsl): its normal in two
// numbers (octahedral, `unpack_normal` there), its distance from the eye,
// and the second moment of its luminance.
fn pack_normal(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    if (n.z >= 0.0) {
        return p;
    }
    return (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Whether the light that falls at `p` changed lately: a lamp there came,
// went, moved or changed its brightness, or the sun's or the sky's light
// jumped (rt_light_changes.rs). The pass's `params` keep the places
// (`changed`: xyz and a radius each) and `changes`: x how many, y 1 when
// the light changed everywhere, z the frames a history averages at most
// where it did.
fn light_changed(p: vec3<f32>) -> bool {
    if (params.changes.y > 0.5) {
        return true;
    }
    let count = u32(params.changes.x);
    for (var i = 0u; i < count; i++) {
        let c = params.changed[i];
        let d = p - c.xyz;
        if (dot(d, d) < c.w * c.w) {
            return true;
        }
    }
    return false;
}
