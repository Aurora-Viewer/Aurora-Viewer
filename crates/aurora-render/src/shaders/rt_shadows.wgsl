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
// the sun's red, green and blue is `out_glass`: 1 where it meets none. The
// texel of a ray that was stopped holds no colour but where its shadow came
// from since last frame (rt_sun_ray.wgsl `shadow_came`), for a soft shadow
// whose history is to move with it (rt_lights.wgsl `followed`). Its ray goes to another point of the sun's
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
    // x: the ray flags, y: 1 when the contact mask is read, z: the rays'
    // reach (m), w: 1 when the avatars' top level is traced.
    mode: vec4<f32>,
    // x: the tangent of the disc's radius (0: sharp), y: the frame's number,
    // z: 1 when the glass has a traversal of its own on the sun's rays
    // (rt_sun_ray.wgsl `sun_ray`), w: the frame's number for the tiles
    // that count what their rays meet (`glass_tile_counts`).
    soft: vec4<f32>,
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
const GLASS_SLOTS: u32 = 8u;

@compute @workgroup_size(8, 8)
fn cs_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    var contact = 0.0;
    if (params.mode.y > 0.5) {
        contact = textureLoad(contact_tex, pixel, 0).r;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    // reversed depth: 0 is the sky
    if (depth <= 0.0 || params.light.w < 0.5) {
        textureStore(out_tex, pixel, vec4<f32>(contact, 0.0, 0.0, 0.0));
        textureStore(out_glass, pixel, vec4<f32>(1.0));
        return;
    }
    var world = unproject(pixel, depth);
    let n = normal_at(pixel, depth);
    let dist = distance(world, params.camera.xyz);
    let soft = params.soft.x > 0.0;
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
    let dir = sun_direction(params.light.xyz, params.soft.x, disc_point(id.xy, u32(params.soft.y)));
    var far = 0.0;
    var shift = 0.0;
    // (a counted tile's glass rides along whatever the choice, to say what
    // the rays meet: the light is the same either way)
    let counted = glass_tile_counts(id.xy, u32(params.soft.w));
    glass_weighed = 0u;
    let sun = sun_ray(origin, n, dir, dist, params.mode.z, params.mode.w > 0.5, params.soft.z > 0.5 && !counted, &far, &shift);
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
    // how wide the penumbra of what stopped the ray is here, for
    // rt_lights.wgsl to tell a sharp shadow from a soft one, and in alpha
    // how fast that shadow moves (`shadow_haste`, 0 for one that stands):
    // it is averaged over no more frames than it stays true for
    let across = pixel_width(pixel, depth);
    let penumbra = penumbra_pixels(far, params.soft.x, across);
    let wide = pack_penumbra(penumbra);
    // (a stopped ray has no colour: where its shadow came from instead,
    // rt_lights.wgsl `sun_glass_ray`, `followed`)
    let came = select(vec3<f32>(0.0), shadow_came(sun_came, n, dir), soft);
    textureStore(out_glass, pixel, vec4<f32>(select(sun.rgb, came, shadow > 0.5), ray_noted(counted, sun, contact)));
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
