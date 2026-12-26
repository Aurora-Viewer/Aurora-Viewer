// Volumetric clouds, a sky-attached layer (clouds.rs). Nubis-style modelling
// (Schneider & Vos, "The Real-time Volumetric Cloudscapes of Horizon Zero
// Dawn", SIGGRAPH 2015): a weather map, a height profile per cloud type and a
// Perlin-Worley base noise eroded by a Worley detail noise; Hillaire-style
// energy conserving integration (Frostbite, SIGGRAPH 2016) with multiple
// scattering octaves (Wrenninge 2013).
//
// Standalone module (its own bindings, no scene shader): the compute entry
// points generate the noise (`gen_*`, a slice per frame), trace the sky
// pixels at half resolution, a quarter of them per frame (`trace`), and
// rebuild the half resolution image from the trace and the history
// (`recon`); the render entry points composite that image into the sky
// (`vs_clouds`, `fs_clouds`, `fs_clouds_g`). The weather map is drawn by the
// scene shader (env.wgsl `fs_cloud_weather`), which holds the cloud texture.
//
// The marching works in a y-up frame (`yup`); the viewer's world is z-up.

struct U {
    inv_vp: mat4x4f,       // clip (ndc, 0.5, 1) to a direction (rotation only, z-up)
    prev_vp: mat4x4f,      // last frame's rotation-only view-projection
    sun: vec4f,            // xyz: direction of the light (z-up)
    sun_col: vec4f,        // linear radiance of the light on a cloud
    amb_col: vec4f,        // linear radiance of the sky light on a cloud
    haze: vec4f,           // rgb: haze colour (linear), w: distance of 1/e (km)
    cam: vec4f,            // xy: camera position in the cloud map's frame (km, z-up horizontal), zw: the view axis's x and y (z-up)
    delta: vec4f,          // xyz: camera move since the last frame (km, z-up), w: 1 = reproject it
    drift: vec4f,          // xy: offset of the pattern (km), z: map tile (km), w: extinction scale
    layer: vec4f,          // x: bottom, y: top (km above the sea when pinned, else above the camera), z: type (0 St .. 1 Cu)
    sizes: vec4u,          // full w, h, half w, h
    misc: vec4u,           // frame, steps, light steps, history valid
    gen: vec4u,            // x: z of the first noise layer of this frame's slice; a still: yz: its first pixel in the whole image, w: sub-samples
    planet: vec4f,         // x: the planet's radius (km), y: the camera's height above the sea (km), z: 1 = the world is drawn curved (curvature.rs)
    scene: vec4f,          // x: the projection's near plane (m), y: 1 = every pixel traced up to the depth, drawn over the ground, z: the camera's height in the layers' frame (km), w: the view axis's z
    wind: vec4f,           // xy: the wind at the low clouds (km/s, z-up horizontal), z: the reforming clock (s), w: the heaps' lean (s of wind per km of height)
    layers: vec4f,         // x: the low clouds' variety of type, y: towers, z: the mid layer's cover, w: the cirrus's
    seed: vec4f,           // xy: the place in the fields (km), z: the low shell's top (km, the towers' when any), w: the cirrus streaks' heading (rad)
    aloft: vec4f,          // the extra drift of the mid layer (xy) and of the cirrus (zw), km, wrapped
    low: vec4f,            // x: 1 = the Clouds card's own low clouds, y: its cover against the region's, z: the sheet's share kept, w: 1 = trimmed (low cloud quality)
    front: vec4f,          // weather fronts: xy: their heading (whole numbers), z: the system's phase (0..1), w: their strength (< 0: placed against the camera, demo)
    ground: vec4f,         // the ground map: xy: its centre against the camera (km, z-up horizontal), z: its side (km), w: 1 = known
}

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var base_w: texture_storage_3d<rgba8unorm, write>;
@group(0) @binding(2) var detail_w: texture_storage_3d<rgba8unorm, write>;
@group(0) @binding(3) var curl_w: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var base_t: texture_3d<f32>;
@group(0) @binding(6) var detail_t: texture_3d<f32>;
@group(0) @binding(7) var curl_t: texture_2d<f32>;
@group(0) @binding(8) var weather_t: texture_2d<f32>;
@group(0) @binding(9) var samp: sampler;
@group(0) @binding(10) var trace_w: texture_storage_2d<rgba16float, write>;
@group(0) @binding(11) var tdepth_w: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var trace_t: texture_2d<f32>;
@group(0) @binding(14) var tdepth_t: texture_2d<f32>;
@group(0) @binding(15) var hist_t: texture_2d<f32>;
@group(0) @binding(16) var hist_w: texture_storage_2d<rgba16float, write>;
@group(0) @binding(19) var depth_t: texture_depth_2d;
@group(0) @binding(20) var shadow_w: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(21) var ground_t: texture_2d<f32>;
@group(0) @binding(22) var full_w: texture_storage_2d<rgba16float, write>;

const PI: f32 = 3.14159265;
// The layer is a shell around the planet: the Earth's, or planet
// curvature's (Params::planet_km), so that the clouds bend as the sea under
// them does. Pinned (Preferences › Aurora › Clouds at fixed heights), the
// layers lie at their heights over the sea and the camera at its own
// (`cam_h`), so it can fly into them and above them.
fn r_planet() -> f32 { return u.planet.x; }
// The camera's height in the layers' frame: its own over the sea when
// they are pinned, 0 (at their foot, the Legacy layer's way)
// when they follow it.
fn cam_h() -> f32 { return u.scene.z; }
fn origin() -> vec3f { return vec3f(0.0, cam_h(), 0.0); }
fn over_geometry() -> bool { return u.scene.y > 0.5; }
const FAR_KM: f32 = 45.0;
// The base noise is stretched sideways: a heap is wider than tall (width to
// height 1 to 2 for fair-weather cumulus), and its tile covers 10.5 km across
// but 5 km up (one period of the pattern holds ten of them).
const BASE_KM: f32 = 10.5;
const BASE_Y: f32 = 2.1;
const DETAIL_KM: f32 = 0.5;
const CURL_KM: f32 = 3.0;
const STEP_WARP: f32 = 1.6;
const STEP_MAX_KM: f32 = 0.3;
const SIGMA: f32 = 110.0;    // extinction per km at density 1
// Brightness of the lit side and of the sky light on a cloud against the
// Legacy layer's for the same sky: the thick cloud of a demo sky stays at
// the Legacy layer's mean luminance, and the lit tops reach the white of a
// real cumulus (the bench reference); fitted on the demo skies side by side.
const SUN_GAIN: f32 = 4.5;
const AMB_GAIN: f32 = 0.9;

fn yup(v: vec3f) -> vec3f { return vec3f(v.x, v.z, v.y); }

// ---------------------------------------------------------------- hashing and periodic noise
// The octaves and weights of the noise generators below follow
// sebh/TileableVolumeNoise, Copyright(c) 2017 Sébastien Hillaire, MIT License
// (its permission notice is in NOTICE.md).
fn hash_u(x: u32) -> u32 {
    let v = x * 747796405u + 2891336453u;
    let w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    return (w >> 22u) ^ w;
}
fn hash3(c: vec3i) -> u32 {
    return hash_u(bitcast<u32>(c.x) ^ hash_u(bitcast<u32>(c.y) ^ hash_u(bitcast<u32>(c.z) + 0x9e3779b9u)));
}
fn rand3(c: vec3i) -> vec3f {
    let h = hash3(c);
    return vec3f(f32(h & 1023u), f32((h >> 10u) & 1023u), f32((h >> 20u) & 1023u)) / 1023.0;
}
fn wrap3(c: vec3i, p: i32) -> vec3i { return ((c % p) + p) % p; }
fn remap(v: f32, lo: f32, hi: f32, nlo: f32, nhi: f32) -> f32 { return nlo + (v - lo) * (nhi - nlo) / (hi - lo); }

fn grad3(c: vec3i, f: vec3f) -> f32 {
    let g = rand3(c) * 2.0 - 1.0;
    return dot(normalize(g + vec3f(1e-4)), f);
}
// Periodic gradient noise, about [0, 1].
fn perlin3(p: vec3f, period: i32) -> f32 {
    let i = vec3i(floor(p));
    let f = fract(p);
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let n000 = grad3(wrap3(i + vec3i(0, 0, 0), period), f - vec3f(0.0, 0.0, 0.0));
    let n100 = grad3(wrap3(i + vec3i(1, 0, 0), period), f - vec3f(1.0, 0.0, 0.0));
    let n010 = grad3(wrap3(i + vec3i(0, 1, 0), period), f - vec3f(0.0, 1.0, 0.0));
    let n110 = grad3(wrap3(i + vec3i(1, 1, 0), period), f - vec3f(1.0, 1.0, 0.0));
    let n001 = grad3(wrap3(i + vec3i(0, 0, 1), period), f - vec3f(0.0, 0.0, 1.0));
    let n101 = grad3(wrap3(i + vec3i(1, 0, 1), period), f - vec3f(1.0, 0.0, 1.0));
    let n011 = grad3(wrap3(i + vec3i(0, 1, 1), period), f - vec3f(0.0, 1.0, 1.0));
    let n111 = grad3(wrap3(i + vec3i(1, 1, 1), period), f - vec3f(1.0, 1.0, 1.0));
    let x0 = mix(mix(n000, n100, w.x), mix(n010, n110, w.x), w.y);
    let x1 = mix(mix(n001, n101, w.x), mix(n011, n111, w.x), w.y);
    return mix(x0, x1, w.z) * 0.6 + 0.5;
}
// Periodic cellular noise: 1 at the feature points.
fn worley3(p: vec3f, period: i32) -> f32 {
    let i = vec3i(floor(p));
    let f = fract(p);
    var d = 1e9;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let o = vec3i(x, y, z);
                let fp = vec3f(o) + rand3(wrap3(i + o, period)) - f;
                d = min(d, dot(fp, fp));
            }
        }
    }
    return 1.0 - saturate(sqrt(d));
}
fn worley_fbm(p: vec3f, f: i32) -> f32 {
    return worley3(p * f32(f), f) * 0.625 + worley3(p * f32(2 * f), 2 * f) * 0.25 + worley3(p * f32(4 * f), 4 * f) * 0.125;
}

// ---------------------------------------------------------------- noise generation, a slice a frame
@compute @workgroup_size(4, 4, 4)
fn gen_base(@builtin(global_invocation_id) gid: vec3u) {
    let n = textureDimensions(base_w);
    let id = vec3u(gid.x, gid.y, gid.z + u.gen.x);
    if any(id >= n) { return; }
    let p = (vec3f(id) + 0.5) / f32(n.x);
    var pf = 0.0;
    var amp = 1.0;
    var tot = 0.0;
    var fr = 4;
    for (var o = 0; o < 4; o++) {
        pf += amp * perlin3(p * f32(fr), fr);
        tot += amp;
        amp *= 0.5;
        fr *= 2;
    }
    pf = saturate((pf / tot - 0.5) * 1.8 + 0.5);
    let w0 = worley_fbm(p, 4);
    let w1 = worley_fbm(p, 8);
    let w2 = worley_fbm(p, 16);
    // Perlin-Worley (Schneider 2015): Perlin dilated by the Worley cells,
    // billowy and connected.
    let pw = saturate(remap(pf, w0 - 1.0, 1.0, 0.0, 1.0));
    textureStore(base_w, id, vec4f(pw, w0, w1, w2));
}

@compute @workgroup_size(4, 4, 4)
fn gen_detail(@builtin(global_invocation_id) id: vec3u) {
    let n = textureDimensions(detail_w);
    if any(id >= n) { return; }
    let p = (vec3f(id) + 0.5) / f32(n.x);
    textureStore(detail_w, id, vec4f(worley_fbm(p, 2), worley_fbm(p, 4), worley_fbm(p, 8), 1.0));
}

@compute @workgroup_size(8, 8)
fn gen_curl(@builtin(global_invocation_id) id: vec3u) {
    let n = textureDimensions(curl_w);
    if any(id.xy >= n) { return; }
    let p = (vec2f(id.xy) + 0.5) / f32(n.x) * 8.0;
    let e = 0.05;
    let dx = perlin3(vec3f(p + vec2f(e, 0.0), 0.5), 8) - perlin3(vec3f(p - vec2f(e, 0.0), 0.5), 8);
    let dy = perlin3(vec3f(p + vec2f(0.0, e), 0.5), 8) - perlin3(vec3f(p - vec2f(0.0, e), 0.5), 8);
    let c = vec2f(dy, -dx) / (2.0 * e);
    textureStore(curl_w, id.xy, vec4f(saturate(c * 0.5 + 0.5), 0.0, 1.0));
}

// ---------------------------------------------------------------- density
fn height_of(p: vec3f) -> f32 { return length(p + vec3f(0.0, r_planet(), 0.0)) - r_planet(); }
fn top_km() -> f32 { return u.layer.y; }

// The weather map, laid over the layer: one tile is `u.drift.z` km. `off` is
// the camera's position and the drift of the pattern (km, horizontal).
fn weather_at(p: vec3f, off: vec2f) -> vec4f {
    return textureSampleLevel(weather_t, samp, (p.xz + off) / u.drift.z, 0.0);
}

fn height_grad(hf: f32, t: f32, top: f32) -> f32 {
    // Rounded bottoms and tops for every type: stratus a slab, stratocumulus
    // a lumpy sheet, cumulus a dome whose top varies with `top`.
    let top_end = mix(1.0, mix(0.45, 1.0, top), t);
    let base_ramp = smoothstep(0.0, mix(0.35, 0.08, t), hf);
    let top_fall = 1.0 - smoothstep(mix(0.55, 0.15, t) * top_end, top_end, hf);
    return base_ramp * top_fall;
}

// ---------------------------------------------------------------- cloud types
// One sky holds several kinds of cloud: the low layer's type varies from
// place to place around the sky's (`u.layers.x`), storm cells among the
// heaps grow into towers whose tops spread into anvils (`u.layers.y`), a
// mid layer of altocumulus thickening into altostratus (`u.layers.z`) and
// cirrus streaks high up (`u.layers.w`). A slow field forms and dissolves
// the clouds over minutes (`u.wind.z`, the clock), the detail boils, and
// the heaps lean with the wind. Heights against the thin air's base (3 km
// by default): the Met Office's low, mid and high levels, squeezed.
const MID_LO: f32 = 2.2;
const MID_HI: f32 = 2.55;
const HIGH_H: f32 = 2.9;
const TOWER_TOP: f32 = 2.9;
// (the tallest heap's top, under the mid layer: clouds.rs `low_shell_top`)
const HEAP_MAX: f32 = 2.15;
const TYPE_KM: f32 = 23.0;
const TOWER_KM: f32 = 9.0;
// how far downwind an anvil spreads from its tower (km)
const ANVIL_KM: f32 = 3.0;
const EVO_KM: f32 = 31.0;
const EVO_S: f32 = 900.0;
// The detail's slow churn: how far it moves in a UTC day (km), on a slant
// so it does not scroll up through the clouds as a wave (some 21 km a day,
// 0.25 m/s). Whole tiles of the detail noise (0.5 km) and of the mid
// layer's (0.35 km) on every axis: the clock's wrap at midnight shows
// nothing.
const BOIL_DAY_KM: vec3f = vec3f(14.0, 7.0, 14.0);
fn boil() -> vec3f { return BOIL_DAY_KM * (u.wind.z / 86400.0); }

// A smooth field of the base noise over the sky (0..1), `scale` km to a
// tile, `z` choosing its slice (or the clock running through it).
fn field(xz: vec2f, scale: f32, z: f32) -> f32 {
    return textureSampleLevel(base_t, samp, vec3f(xz.x / scale, z, xz.y / scale), 0.0).r;
}
fn low_top() -> f32 { return u.seed.z; }
fn lay_bot(l: u32) -> f32 {
    if l == 2u { return HIGH_H - CIRRUS_SLAB * 0.5; }
    return select(u.layer.x, MID_LO, l == 1u);
}
fn lay_top(l: u32) -> f32 {
    if l == 2u { return HIGH_H + CIRRUS_SLAB * 0.5; }
    return select(low_top(), MID_HI, l == 1u);
}

// The low cloud quality's trims: one type of cloud over the
// sky (no type field) and no land and sea (no ground map, no light from
// below), two of the reads a sample makes, 0.2 ms of the low layer's 1 ms
// on an RTX 3090.
fn trimmed() -> bool { return u.low.w > 0.5; }

fn density(p: vec3f, w: vec4f, off: vec2f, full: bool, kind: f32, towers: f32) -> f32 {
    let h = height_of(p);
    // (clear sky with no towers, or under the base: nothing, before any of
    // the fields below is read; most of the samples are there, and reading
    // them all made the low clouds twice the stock clouds' cost)
    if h <= u.layer.x || (w.r < 0.01 && towers <= 0.001) { return 0.0; }
    let xz = p.xz + off + u.seed.xy;
    // the type here: the sky's, varied by the type field
    var t = kind;
    if !trimmed() {
        t = clamp(kind + u.layers.x * (field(xz, TYPE_KM, 0.37) - 0.5) * 1.6, 0.0, 1.0);
    }
    // storm cells: where the cover is thick and the heaps tall, a tower up
    // to TOWER_TOP, its footprint widening near the top into an anvil
    let hf0 = saturate((h - u.layer.x) / (TOWER_TOP - u.layer.x));
    var tw = 0.0;
    // the anvil: the top tenth or so of a tower, where the rising air meets
    // the stable air above (the tropopause, squeezed to TOWER_TOP) and
    // spreads out sideways as a flat plate, carried downwind by the wind
    // aloft
    // (its underside uneven, sagging in lumps: a flat underside over the
    // tower's straight walls framed the sky seen under the overhang as a
    // rectangle)
    // (and its top edge rounded: the plate pulls in again near its top, so
    // that its rim is a rounded lip, not a step)
    var anvil = 0.0;
    if towers > 0.001 {
        let sag = textureSampleLevel(base_t, samp, vec3f(xz.x / 3.0, 0.63, xz.y / 3.0), 0.0).r;
        anvil = smoothstep(0.68 + 0.2 * sag, 0.9, hf0) * (1.0 - 0.6 * smoothstep(0.92, 1.0, hf0));
        // the footprint is warped with height by 3D noise, so that a
        // tower's sides billow instead of rising as straight walls, and
        // narrows towards its top until the anvil spreads it
        // (the smooth Perlin-Worley channel, at two places: the cellular
        // ones have creases, and their warp stacked the towers in shelves)
        let wa = textureSampleLevel(base_t, samp, vec3f(xz.x / 5.0, h * 0.45, xz.y / 5.0), 0.0).r;
        let wb = textureSampleLevel(base_t, samp, vec3f(xz.y / 5.0 + 0.37, h * 0.45 + 0.21, xz.x / 5.0 + 0.61), 0.0).r;
        let warp = (vec2f(wa, wb) - 0.5) * 2.0;
        // (the trunk narrows as it rises: one width all the way up stood
        // the towers as straight-walled columns)
        let th = 0.8 - 0.32 * towers + 0.1 * hf0 - 0.22 * anvil;
        let down = select(vec2f(0.8, 0.6), normalize(u.wind.xy), dot(u.wind.xy, u.wind.xy) > 1e-12);
        let at = xz + warp * (1.0 - 0.6 * anvil) - down * (ANVIL_KM * anvil);
        tw = min(towers, 1.0) * smoothstep(th, th + 0.16, field(at, TOWER_KM, 0.71)) * smoothstep(0.45, 0.8, t) * smoothstep(0.2, 0.5, w.r);
    }
    // heaps of every size on one flat base: each one's top from a field of
    // cells a couple of km across, from under half the layer's depth to
    // twice it (cumulus humilis to congestus), under the mid layer (all at
    // one height, the field's tops were as flat as its base)
    let size = smoothstep(0.25, 0.8, field(xz, 7.5, 0.17));
    // (the tallest ones slow as they near HEAP_MAX instead of stopping at
    // it: cut there, all the tall heaps' tops stood at one height, a flat
    // ceiling seen from above)
    let want = (top_km() - u.layer.x) * mix(1.0, mix(0.45, 2.0, size), t);
    // (the heaps under 60 % of the room left as they are)
    let room = max(HEAP_MAX - u.layer.x, 0.05);
    let knee = 0.6 * room;
    let over = max(want - knee, 0.0);
    let heap_top = u.layer.x + min(want, knee) + (room - knee) * (1.0 - exp(-over / (room - knee)));
    // (each storm's top at its own height, up to a few hundred metres under
    // the others': all at one height, their flat tops lined up)
    var top = heap_top;
    if tw > 0.0 {
        top = mix(heap_top, TOWER_TOP - 0.3 * field(xz, 13.0, 0.44), tw);
    }
    let hf = (h - u.layer.x) / (top - u.layer.x);
    if hf <= 0.0 || hf >= 1.0 || (w.r < 0.01 && tw < 0.01) { return 0.0; }
    // the slow field that makes and unmakes clouds
    let evo = mix(0.55, 1.3, field(xz, EVO_KM, u.wind.z / EVO_S));
    let q = vec3f(xz.x, h, xz.y);
    // (a tower's noise turns over faster with height: the slow vertical
    // period of the heaps' drew it in streaks)
    let n = textureSampleLevel(base_t, samp, vec3f(q.x, q.y * BASE_Y * mix(1.0, 3.0, tw), q.z) / BASE_KM, 0.0);
    let low = n.g * 0.625 + n.b * 0.25 + n.a * 0.125;
    var base = saturate(remap(n.r, low - 1.0, 1.0, 0.0, 1.0));
    // A sheet is thicker and thinner from place to place (slow light and
    // dark), a heap's top follows the weather map's detail tap.
    let thick = mix(mix(0.25, 1.0, saturate(n.g * 1.5)), 1.0, t);
    // The base and the top of a heap rise and sink with the cells of the
    // noise (up to 12% of the layer, the heap is squeezed between them): a
    // ray at a grazing angle would otherwise meet the layer's two planes as
    // flat ledges, terraces.
    let lift = 0.12 * t;
    let hv = (hf - lift * saturate(n.b * 1.6 - 0.2)) / (1.0 - lift);
    // (a tower is a column ending in the anvil's flat top, not a dome)
    let column = smoothstep(0.0, 0.08, hv) * (1.0 - smoothstep(0.8, 1.0, hv));
    base *= mix(height_grad(hv / thick, t, mix(w.b, 1.0, tw)), column, tw);
    base *= mix(mix(0.45, 1.0, saturate(n.g * 1.8)), 1.0, t);
    // Cumulus: coverage shrinks with height, so domes rather than columns.
    // A sheet (the weather map's G, an overcast sky) has no gaps: its cut
    // closes as it takes over, and its thin places stay thin instead of
    // opening on the clear sky (seen across kilometres of the layer near
    // the horizon, where the Legacy layer is a full cover).
    // (a tower keeps its girth up to the anvil: the heaps' cover thinning
    // with height drew towers as spikes)
    let cov = clamp(max(mix(w.r * 0.85 * mix(1.0, mix(1.0, 0.55, hf), t * (1.0 - tw)) * evo, 1.0, w.g), tw * 0.9), 0.0, 1.0);
    base = saturate(remap(base, 1.0 - cov, 1.0, 0.0, 1.0));
    // A shape that only just passes the cut is a speck, not a cloud: the
    // soft edge starts a little above it (heaps only).
    base *= mix(smoothstep(0.04, 0.24, base), 1.0, w.g) * mix(0.55, 1.0, cov);
    if !full || base <= 0.0 { return base; }
    let c = textureSampleLevel(curl_t, samp, q.xz / CURL_KM, 0.0).xy * 2.0 - 1.0;
    let qd = q + vec3f(c.x, 0.0, c.y) * 0.12 * (1.0 - hf) + boil();
    let d = textureSampleLevel(detail_t, samp, qd / DETAIL_KM, 0.0);
    let df = d.r * 0.625 + d.g * 0.25 + d.b * 0.125;
    // Wispy at the base, billowy towards the top (Schneider 2015): the
    // detail eats the thin edges of the shape and leaves its core.
    let m = mix(df, 1.0 - df, saturate(hf * 4.0));
    // (the anvil's ice is smooth and fibrous, not boiling)
    // (and the trunk's sides billow more than a heap's)
    let er = mix(0.3, 0.45, t) * (1.0 - 0.35 * anvil * tw) * (1.0 + 0.35 * tw * (1.0 - anvil));
    return saturate(remap(base, m * er, 1.0, 0.0, 1.0));
}

// The mid layer: altocumulus, small lumpy cells, closing into a grey
// altostratus sheet as its cover grows; thinner than the low clouds.
fn mid_density(p: vec3f, off: vec2f, full: bool) -> f32 {
    let h = height_of(p);
    let hf = (h - MID_LO) / (MID_HI - MID_LO);
    if hf <= 0.0 || hf >= 1.0 { return 0.0; }
    let mid = mid_cover(p.xz + off);
    if mid < 0.01 { return 0.0; }
    let xz = p.xz + off + u.aloft.xy + u.seed.yx * 1.7;
    let sheet = smoothstep(0.55, 0.95, mid);
    // banks with clear sky between them, on two scales (17 and 53 km)
    let banks = mix(0.25, 1.6, smoothstep(0.25, 0.75, field(xz, 17.0, 0.53 + u.wind.z / (EVO_S * 1.6))))
        * mix(0.35, 1.3, smoothstep(0.3, 0.7, field(xz, 53.0, 0.29)));
    let cov = saturate(mid * banks);
    // the cells on two scales turned against each other, so that the
    // small ones do not repeat in rows across the sky (one 3.5 km tile
    // did, seen over tens of km)
    let ra = vec2f(xz.x * 0.8 - xz.y * 0.6, xz.x * 0.6 + xz.y * 0.8);
    let n = textureSampleLevel(base_t, samp, vec3f(ra.x, h * 2.0, ra.y) / 6.3, 0.0);
    let n2 = textureSampleLevel(base_t, samp, vec3f(xz.x, h * 4.0 + 0.31, xz.y) / 2.7, 0.0);
    let cells = n.r * 0.5 + n2.r * 0.35 + n.g * 0.15;
    var base = mix(cells, 0.65 + 0.35 * n.g, sheet);
    base *= smoothstep(0.0, 0.3, hf) * (1.0 - smoothstep(0.6, 1.0, hf));
    base = saturate(remap(base, 1.0 - cov, 1.0, 0.0, 1.0));
    if !full || base <= 0.0 { return base * 0.6; }
    let d = textureSampleLevel(detail_t, samp, (vec3f(xz.x, h, xz.y) + boil()) / (DETAIL_KM * 0.7), 0.0);
    let df = d.r * 0.625 + d.g * 0.25 + d.b * 0.125;
    return saturate(remap(base, df * mix(0.4, 0.15, sheet), 1.0, 0.0, 1.0)) * 0.6;
}

// ---------------------------------------------------------------- weather fronts
// Clouds gather along fronts, not evenly over the sky. One frontal system
// across the pattern, along the heading `u.front.xy` (whole numbers, so that
// it repeats with the pattern: one system per 105 km / |heading|), moving
// ahead with the clock (`u.front.z`). Its clouds, from the cold front (x = 0)
// forward: the cold front's line of towers, the warm sector's lumpy
// stratocumulus, the warm front's nimbostratus under altostratus, cirrus far
// ahead of it; then, behind the system before it, the cold air's scattered
// heaps with scattered shower towers, and the clearing just behind the next
// cold front. Sized for the horizon: on a small planet a cloud's top sinks
// under it some 30 km away, so one system (~47 km with the heading 2, -1)
// shows its storm line, the clear strip and the next zone from the ground.
// Keyframes on one period of 105 (along the heading as it stands: a unit is
// 1 / |heading| km, 0.45 km): a: low cover, sheet share, type (0 St .. 1 Cu),
// mid cover; b: towers, cirrus.
struct Front {
    a: vec4f,
    b: vec2f,
}
const FX: array<f32, 10> = array<f32, 10>(0.0, 6.0, 22.0, 30.0, 42.0, 55.0, 66.0, 80.0, 93.0, 99.0);
const FA: array<vec4f, 10> = array<vec4f, 10>(
    vec4f(0.75, 0.0, 1.0, 0.0),   // cold front: a wall of storm towers
    vec4f(0.4, 0.1, 0.6, 0.05),   // warm sector: patchy stratocumulus, some heaps
    vec4f(0.4, 0.35, 0.4, 0.25),
    vec4f(0.95, 1.0, 0.05, 0.9),  // warm front: nimbostratus, altostratus over it
    vec4f(0.3, 0.6, 0.15, 0.7),   // altostratus thinning ahead
    vec4f(0.05, 0.0, 0.5, 0.1),   // cirrus, the low sky clear
    vec4f(0.2, 0.0, 0.9, 0.0),
    vec4f(0.4, 0.0, 1.0, 0.0),    // the cold air behind the last front: heaps and showers
    vec4f(0.05, 0.0, 1.0, 0.0),   // clearing behind the next cold front
    vec4f(0.45, 0.0, 1.0, 0.0),
);
const FB: array<vec2f, 10> = array<vec2f, 10>(
    vec2f(1.0, 0.5), vec2f(0.2, 0.4), vec2f(0.1, 0.4), vec2f(0.0, 0.5), vec2f(0.0, 0.7),
    vec2f(0.0, 0.8), vec2f(0.05, 0.3), vec2f(0.4, 0.15), vec2f(0.0, 0.05), vec2f(0.6, 0.15),
);
// The fronts wave across the sky (a few km to either side over tens of km).
fn front_wave(xz: vec2f) -> f32 {
    let k = u.front.xy;
    return (field(vec2f(dot(xz, vec2f(-k.y, k.x)), 0.0), 52.5, 0.83) - 0.5) * 12.0;
}
fn front_at(xz: vec2f) -> Front {
    let k = u.front.xy;
    var s = dot(xz, k) + front_wave(xz);
    if u.front.w < 0.0 { s -= front_wave(u.cam.xy); }
    let x = fract(s / 105.0 - u.front.z) * 105.0;
    var i = 0u;
    for (var j = 1u; j < 10u; j++) {
        if x >= FX[j] { i = j; }
    }
    let n = (i + 1u) % 10u;
    let x1 = select(FX[n], 105.0, n == 0u);
    let t = smoothstep(FX[i], x1, x);
    var f: Front;
    f.a = mix(FA[i], FA[n], t);
    f.b = mix(FB[i], FB[n], t);
    // the cover gathers in clumps, and the cold front's storms come and go
    // along its line
    f.a.x *= mix(0.65, 1.25, field(xz, 15.0, 0.61));
    f.b.x *= mix(0.4, 1.3, field(vec2f(dot(xz, vec2f(-k.y, k.x)), 7.0), 35.0, 0.19));
    return f;
}
fn mid_cover(xz: vec2f) -> f32 {
    if u.front.w == 0.0 { return u.layers.z; }
    return mix(u.layers.z, front_at(xz).a.w, abs(u.front.w));
}

// The heaps lean downwind: their tops ride the faster wind aloft.
fn lean_of(h: f32) -> vec3f {
    let l = u.wind.xy * u.wind.w * max(h - u.layer.x, 0.0);
    return vec3f(l.x, 0.0, l.y);
}

// ---------------------------------------------------------------- the ground
// What lies under the clouds shapes them (`CloudGround`, from the regions
// around): by day the land warms and heaps bubble up over it, while the
// cooler sea keeps fewer and flatter ones (by night the difference fades);
// air pushed up over high ground makes caps of cloud on it. x: the land's
// bias (-1 sea .. 1 land, 0 where unknown), y: the height over the water
// (km), z: how much of it is known.
fn ground_at(xz: vec2f) -> vec3f {
    if u.ground.w < 0.5 { return vec3f(0.0); }
    let uv = (xz - u.ground.xy) / u.ground.z + 0.5;
    // (faded out toward the map's edge over a wide ring, nothing past it:
    // a square's straight edges, a few km wide, showed from high up as
    // clear-cut holes in the clouds over a known sea)
    let edge = length(uv - 0.5);
    let fade = 1.0 - smoothstep(0.22, 0.49, edge);
    if fade <= 0.0 { return vec3f(0.0); }
    let g = textureSampleLevel(ground_t, samp, clamp(uv, vec2f(0.0), vec2f(1.0)), 0.0);
    let known = g.b * fade;
    return vec3f((g.r * 2.0 - 1.0) * known, g.g * known, known);
}

// The light the ground sends back up to a cloud's underside
// (radiance, before the cloud's own shading): what the ground under `p`
// reflects of the sun and the sky. Sunlit land is warm and bright, the sea
// dark and a little blue, so that bases over the land are lighter than
// over the sea; where the ground map knows nothing, half of each.
const LAND_ALBEDO: vec3f = vec3f(0.26, 0.22, 0.16);
const SEA_ALBEDO: vec3f = vec3f(0.05, 0.065, 0.085);
const BOUNCE_GAIN: f32 = 0.5;
fn ground_bounce(p: vec3f, sun: vec3f) -> vec3f {
    let g = ground_at(p.xz);
    let land = saturate(0.5 + 0.5 * g.x);
    let albedo = mix(SEA_ALBEDO, LAND_ALBEDO, land);
    let lit = u.sun_col.rgb * SUN_GAIN * max(sun.y, 0.0) + u.amb_col.rgb * AMB_GAIN;
    return albedo * lit * BOUNCE_GAIN;
}

// The density of layer `l` (0 low, 1 mid, 2 cirrus) at `p`.
fn dens_l(p: vec3f, off: vec2f, full: bool, l: u32) -> f32 {
    if l == 1u { return mid_density(p, off, full); }
    if l == 2u { return cirrus_density(p, off, full); }
    let q = p - lean_of(height_of(p));
    var w = weather_at(q, off);
    // the Clouds card's own cover (a shift of the region's) and shape (no
    // closed sheet for heaps)
    if u.low.x > 0.5 {
        w.r = saturate(w.r + u.low.y);
        w.g *= u.low.z;
    }
    var kind = u.layer.z;
    var towers = u.layers.y;
    if u.front.w != 0.0 {
        // the front's clouds here take over the sky's
        let f = front_at(q.xz + off);
        let s = abs(u.front.w);
        w.r = mix(w.r, f.a.x, s);
        w.g = mix(w.g, f.a.y, s);
        kind = mix(kind, f.a.z, s);
        towers = mix(towers, f.b.x, s);
    }
    var g = vec3f(0.0);
    if !trimmed() {
        g = ground_at(q.xz);
    }
    if g.z > 0.0 {
        let day = smoothstep(0.05, 0.5, yup(u.sun.xyz).y);
        // heaps over the warm land by day, fewer and flatter over the sea;
        // by night the sea is the warmer one and the land clears a little.
        // The land changes the clouds' kind more than their amount: taller,
        // heaped clouds with gaps between them (a stronger cover merged
        // them into one lid over a continent, cut at its coast)
        let own = w.r;
        let warm = g.x * mix(-0.35, 1.0, day);
        w.r = saturate(w.r + 0.18 * warm);
        kind = saturate(kind + 0.55 * warm);
        // caps on high ground (from a hundred metres up), heaped by day
        let high = smoothstep(0.1, 0.6, g.y);
        w.r = saturate(w.r + 0.3 * high);
        kind = saturate(kind + 0.3 * high * day);
        // (never more than 70 % cover from the land alone: a sky that is
        // overcast already stays so)
        w.r = min(w.r, max(own, 0.7));
    }
    return density(q, w, off, full, kind, towers);
}

// ---------------------------------------------------------------- lighting
fn hg(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(1.0 + g2 - 2.0 * g * c, 1.5));
}
// Draine's phase function (1 + alpha c^2 over an HG lobe).
fn draine(c: f32, g: f32, a: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * (1.0 + a * (1.0 + 2.0 * g2) / 3.0)) * (1.0 + a * c * c) / pow(1.0 + g2 - 2.0 * g * c, 1.5);
}
// Approximate Mie phase of cloud droplets (Jendersie & d'Eon, "An
// Approximate Mie Scattering Function for Fog and Cloud Rendering", SIGGRAPH
// 2023 talk, https://research.nvidia.com/labs/rtr/approximate-mie/): a blend
// of a very narrow HG lobe, the glory round the sun that silvers the thin
// edges, and a Draine lobe for the wide scatter. The parameters are the
// paper's fog fit (equations 4 to 7) at a droplet diameter d = 20 micrometres:
//   g_HG = exp(-0.0990567 / (d - 1.67154))                  = 0.9946
//   g_D  = exp(-2.20679 / (d + 3.91029) - 0.428934)         = 0.5938
//   alpha = exp(3.62489 - 8.29288 / (d + 5.52825))          = 27.11
//   w_D  = exp(-0.599085 / (d - 0.641583) - 0.665888)       = 0.4982
const MIE_G_HG: f32 = 0.9946;
const MIE_G_D: f32 = 0.5938;
const MIE_ALPHA: f32 = 27.11;
const MIE_W: f32 = 0.4982;
fn mie(c: f32) -> f32 {
    return mix(hg(c, MIE_G_HG), draine(c, MIE_G_D, MIE_ALPHA), MIE_W);
}

// Where a y-up ray from the camera crosses the sphere `h` km over the sea:
// x the near crossing, y the far one; x > y when it misses. The quadratic's
// roots are taken without cancellation (q, then c / q).
fn shell_hits(d: vec3f, h: f32) -> vec2f {
    let rc = r_planet() + cam_h();
    let b = rc * d.y;
    // rc² - r², written so that it does not cancel on a large planet
    let c = (cam_h() - h) * (rc + r_planet() + h);
    let disc = b * b - c;
    if disc < 0.0 { return vec2f(1.0, -1.0); }
    let q = -b - select(1.0, -1.0, b < 0.0) * sqrt(disc);
    if abs(q) < 1e-9 { return vec2f(0.0, 0.0); }
    let r0 = q;
    let r1 = c / q;
    return vec2f(min(r0, r1), max(r0, r1));
}

// Distance of the sea along a y-up ray, or far away when it misses it.
fn sea_t(d: vec3f) -> f32 {
    // (the sea `u.planet.y` under the camera, in the layers' frame)
    let s = shell_hits(d, cam_h() - u.planet.y);
    if s.x > s.y || s.x <= 0.0 { return 1e9; }
    return s.x;
}

// Distance (km) along the z-up view ray of what the depth prepass holds at
// a full-resolution pixel (reverse-Z, infinite: depth = near / view z, z
// along the camera's axis, which a photo's tile or a VR eye does not have
// at its centre), or far away for the sky.
fn scene_km(px: vec2u, dir: vec3f) -> f32 {
    let z = textureLoad(depth_t, min(px, u.sizes.xy - 1u), 0);
    if z <= 0.0 { return 1e9; }
    let fwd = vec3f(u.cam.z, u.cam.w, u.scene.w);
    return u.scene.x / z / max(dot(dir, fwd), 1e-3) / 1000.0;
}

struct Res {
    col: vec3f,
    t: f32,
    depth: f32,
}

// `dir` is a y-up direction. Radiance and transmittance of the layer along
// it, and the transmittance-weighted distance of the clouds met.
fn march(dir: vec3f, steps: u32, lsteps: u32, jitter: f32, off: vec2f, tmax: f32, l: u32) -> Res {
    var r: Res;
    r.col = vec3f(0.0);
    r.t = 1.0;
    r.depth = FAR_KM;
    // No clouds below the horizon (as Legacy Viewer SL-11589). A curved
    // world has sky under eye level, down to the sea's horizon: a ray there
    // that misses the sea goes on to the layer.
    // (a ray that meets the sea ends there: `sea_t` below)
    if dir.y <= 0.0 && u.planet.z < 0.5 && !over_geometry() { return r; }
    let h = cam_h();
    let bot = lay_bot(l);
    let top = lay_top(l);
    // (the cirrus is seen further: its slab is high and thin)
    let far = select(FAR_KM, 80.0, l == 2u);
    // (the cirrus's faint veil is thinner than a heap's edge)
    let thr = select(0.002, 0.0001, l == 2u);
    let hb = shell_hits(dir, bot);
    let ht = shell_hits(dir, top);
    let meets_base = hb.x <= hb.y && hb.x > 0.0;
    var t0 = 0.0;
    var t1 = 0.0;
    if h < bot {
        // under the layer: from its base to its top, going out
        t0 = hb.y;
        t1 = min(ht.y, far);
    } else if h <= top {
        // in it: from here to its top, or down to its base
        t1 = select(ht.y, hb.x, meets_base);
        t1 = min(t1, far);
    } else {
        // above it: from its top, in, to its base or out through the top
        if ht.x > ht.y || ht.y <= 0.0 { return r; }
        t0 = max(ht.x, 0.0);
        t1 = min(select(ht.y, hb.x, meets_base), t0 + far);
    }
    t1 = min(t1, min(sea_t(dir), tmax));
    if t0 >= t1 { return r; }
    let len = t1 - t0;
    let sun = yup(u.sun.xyz);
    let ct = dot(dir, sun);
    var wsum = 0.0;
    // Steps grow with the distance, but a grazing ray crosses tens of km of
    // layer: the warp is eased so that no step is longer than STEP_MAX_KM
    // (steps this long sampled a cloud's edge in slabs, terraces). Past what
    // the warp can ease, the count grows with the length, up to 96 on top of
    // `steps`: the cap holds while the layer interval is under 96 x
    // STEP_MAX_KM (28.8 km, not reached with FAR_KM and the layer heights);
    // past that the steps stretch. A caller's own count (stills: 128) is never
    // cut. Mirrored by `march_steps` in clouds.rs (a test pins this line).
    let n = max(steps, min(u32(ceil(len / STEP_MAX_KM)), 96u));
    // (the cirrus's slab: a few steps, its strands are 2D)
    let nn = select(n, min(n, 12u), l == 2u);
    let warp = clamp(STEP_MAX_KM * f32(nn) / len, 1.0, STEP_WARP);
    var prev_t = t0;
    var prev_in = false;
    for (var i = 0u; i < nn; i++) {
        let x = (f32(i) + max(jitter, 0.02)) / f32(nn);
        var tt = t0 + len * pow(x, warp);
        var ds = len * warp * pow(x, warp - 1.0) / f32(nn);
        var p = origin() + dir * tt;
        var dens = dens_l(p, off, true, l);
        // The step that enters a cloud: the edge is found by bisection
        // between the last empty sample and this one, so that it does not
        // sit on the step grid, and the step only counts from the edge.
        if dens > thr && !prev_in && i > 0u {
            var lo = prev_t;
            var hi = tt;
            for (var k = 0; k < 4; k++) {
                let mid = 0.5 * (lo + hi);
                let pm = origin() + dir * mid;
                if dens_l(pm, off, false, l) > thr { hi = mid; } else { lo = mid; }
            }
            ds = min(ds, tt - hi + 0.5 * (hi - lo));
            tt = 0.5 * (hi + tt);
            p = origin() + dir * tt;
            dens = dens_l(p, off, true, l);
        }
        prev_t = t0 + len * pow(x, warp);
        prev_in = dens > thr;
        if dens > thr {
            let sigma = dens * SIGMA * u.drift.w;
            // Light march: a cone of growing taps on the cheap density, and
            // one far tap.
            var od = 0.0;
            var ls = 0.05;
            var lp = p;
            for (var j = 0u; j < lsteps; j++) {
                lp += sun * ls;
                od += dens_l(lp, off, false, l) * ls;
                ls *= 1.7;
            }
            if l != 2u {
                od += dens_l(lp + sun * 1.2, off, false, l);
            }
            od *= SIGMA * u.drift.w;
            var s = 0.0;
            var a = 1.0;
            var b = 1.0;
            var cc = 1.0;
            for (var o = 0u; o < 3u; o++) {
                // each octave scatters more evenly (multiple scattering)
                s += a * exp(-od * b) * mix(0.25 / PI, min(mie(ct), 1.2), cc);
                a *= 0.5;
                b *= 0.5;
                cc *= 0.5;
            }
            let powder = 1.0 - 0.6 * exp(-sigma * 0.15);
            let hf = saturate((height_of(p) - bot) / (top - bot));
            // The sky light reaches a point through the cloud above it: one
            // tap straight up darkens the undersides and the cores.
            // (nothing over the cirrus's thin slab)
            var sky_vis = 1.0;
            if l != 2u {
                let up = normalize(p + vec3f(0.0, r_planet(), 0.0));
                let ap = p + up * 0.3;
                let bp = p + up * 0.6;
                let cp = p + up * 1.0;
                let sky_od = (dens_l(ap, off, false, l) * 0.3 + dens_l(bp, off, false, l) * 0.4
                    + dens_l(cp, off, false, l) * 0.4) * SIGMA * u.drift.w;
                sky_vis = mix(0.25, 1.0, exp(-sky_od * 0.012));
            }
            var ls_rad = u.sun_col.rgb * SUN_GAIN * s * 4.0 * PI * powder + u.amb_col.rgb * AMB_GAIN * mix(0.5, 1.0, hf) * sky_vis;
            if l != 2u {
                if !trimmed() {
                    ls_rad += ground_bounce(p, sun) * pow(1.0 - hf, 3.0);
                }
            }
            // A sheet is lit unevenly where it is thick or thin (the base
            // noise's cells, as in `density`): slow light and dark patches.
            let nb = textureSampleLevel(base_t, samp, vec3f(p.x + off.x, height_of(p) * BASE_Y, p.z + off.y) / BASE_KM, 0.0).g;
            let sheet_shade = select(mix(mix(0.55, 1.0, saturate(nb * 1.8)), 1.0, u.layer.z), 1.0, l == 2u);
            let ext = exp(-sigma * ds);
            let absorbed = r.t * (1.0 - ext);
            r.col += ls_rad * sheet_shade * absorbed;
            wsum += tt * absorbed;
            r.t *= ext;
            if r.t < 0.01 { break; }
        }
    }
    if r.t < 0.999 {
        r.depth = wsum / (1.0 - r.t);
        // Aerial perspective: far clouds melt into the haze.
        let f = exp(-r.depth / u.haze.w);
        r.col = r.col * f + (1.0 - r.t) * (1.0 - f) * u.haze.rgb;
    }
    return r;
}

// Cirrus: a thin slab (CIRRUS_SLAB) at HIGH_H, marched and lit as the other
// layers (`march`, layer 2): its strands shade themselves and silver toward
// the sun as the heaps do (drawn as a flat sheet, it looked painted over
// them). Fibrous streaks along one steady heading, translucent.
const CIRRUS_SLAB: f32 = 0.15;
fn cirrus_density(p: vec3f, off: vec2f, full: bool) -> f32 {
    let dh = abs(height_of(p) - HIGH_H);
    let prof = 1.0 - smoothstep(0.0, CIRRUS_SLAB * 0.5, dh);
    if prof <= 0.0 { return 0.0; }
    let xz = p.xz + off + u.aloft.zw + u.seed.yx * 1.3;
    // patches of cirrus with clear sky between them, on two scales: most
    // of the sky stays clear even when there is cirrus about
    var high = u.layers.w;
    if u.front.w != 0.0 { high = mix(high, front_at(p.xz + off).b.y, abs(u.front.w)); }
    let patches = smoothstep(0.48, 0.75, field(xz, 35.0, 0.11)) * smoothstep(0.38, 0.66, field(xz, 15.0, 0.27 + u.wind.z / (EVO_S * 3.0)));
    let cov = high * 1.15 * patches;
    if cov < 0.001 { return 0.0; }
    // the streaks' heading is a fixed one (u.seed.w): turned with the
    // wind, about a point tens of km away, they swung across the sky
    let wd = vec2f(cos(u.seed.w), sin(u.seed.w));
    let along = dot(xz, wd);
    // (bent a few km to either side over tens of km: all parallel across
    // the whole sky, they read as brush strokes)
    let across = dot(xz, vec2f(-wd.y, wd.x)) + (field(xz, 35.0, 0.47) - 0.5) * 4.0;
    // the strands bend gently and hook at their ends: the streak frame is
    // warped a little by the curl noise (warped hard, the strands swirled
    // like spilt oil)
    let w1 = textureSampleLevel(curl_t, samp, vec2f(along, across) / 9.0, 0.0).xy * 2.0 - 1.0;
    let w2 = textureSampleLevel(curl_t, samp, vec2f(along + 3.7, across) / 2.5, 0.0).xy * 2.0 - 1.0;
    let al = along + w1.x * 0.35 + w2.x * 0.12;
    let ac = across + w1.y * 0.35 + w2.y * 0.12;
    // long thin strands, some seven times longer than wide
    let n = textureSampleLevel(base_t, samp, vec3f(al / 7.0, 0.41 + u.wind.z / (EVO_S * 2.0), ac / 1.0), 0.0);
    // strands end: a shorter noise along them breaks each into tufts with
    // their trailing wisps, a brighter head on each
    let tn = textureSampleLevel(base_t, samp, vec3f(al / 2.5, 0.63, ac / 0.9), 0.0).r;
    let tuft = smoothstep(0.3, 0.7, tn);
    let head = smoothstep(0.62, 0.8, tn);
    let core = smoothstep(1.0 - cov - 0.1, 1.0 - cov + 0.35, n.r * 0.6 + n.g * 0.4);
    // fine fibres along them, everywhere in the strand: cirrus is combed
    // ice, seen through (the cheap density, for the light, leaves them out)
    var fib = 1.0;
    if full { fib = textureSampleLevel(detail_t, samp, vec3f(al / 1.4, 0.2, ac / 0.18), 0.0).r; }
    // thin: a strand lets most of the sky through, its head a little less,
    // and a faint milky veil (cirrostratus) lies where the cirrus is thick
    let a = core * tuft * mix(0.35, 1.0, fib) * mix(0.28, 0.5, head) + cov * patches * 0.05;
    if a <= 0.0 { return 0.0; }
    // as much as `a` of the sky hidden straight through the slab: an
    // optical depth of -ln(1 - a), over the profile's depth (half the slab)
    return -log(1.0 - min(a, 0.9)) / (CIRRUS_SLAB * 0.5) * prof / (SIGMA * max(u.drift.w, 1e-3));
}

// `back` seen through `front`.
fn over(front: Res, back: Res) -> Res {
    var r: Res;
    r.col = front.col + front.t * back.col;
    r.t = front.t * back.t;
    let wf = 1.0 - front.t;
    let wb = front.t * (1.0 - back.t);
    r.depth = select(FAR_KM, (front.depth * wf + back.depth * wb) / max(wf + wb, 1e-6), wf + wb > 1e-4);
    return r;
}

// Every layer along the ray, nearest first.
fn march_all(dir: vec3f, steps: u32, lsteps: u32, jitter: f32, off: vec2f, tmax: f32) -> Res {
    var a = march(dir, steps, lsteps, jitter, off, tmax, 0u);
    var b: Res;
    b.col = vec3f(0.0);
    b.t = 1.0;
    b.depth = FAR_KM;
    if u.layers.w >= 0.01 || u.front.w != 0.0 {
        b = march(dir, 8u, min(lsteps, 3u), jitter, off, tmax, 2u);
    }
    var c = b;
    if u.layers.z > 0.01 || u.front.w != 0.0 {
        c = march(dir, max(steps / 2u, 16u), min(lsteps, 3u), jitter, off, tmax, 1u);
    } else {
        c.col = vec3f(0.0);
        c.t = 1.0;
        c.depth = FAR_KM;
    }
    // sort the three by distance (a, c, b → nearest first)
    if c.depth < a.depth { let x = a; a = c; c = x; }
    if b.depth < c.depth { let x = c; c = b; b = x; }
    if c.depth < a.depth { let x = a; a = c; c = x; }
    return over(over(a, c), b);
}

// ---------------------------------------------------------------- the clouds' shadow
// The sunlight left on the ground under the clouds, a map CLOUD_SHADOW_KM
// across centred on the camera (common.wgsl `cloud_sun` reads it): from the
// sea under each texel (bent with the planet) toward the sun, through the
// low layer and the mid layer, on the cheap density. A cloud lets some
// light through (scattered forward and down), so its shadow is never black.
// G holds the top of the layers traced, against the camera (km, -4..4 over
// 0..1): what stands above it is not under them (a skybox over clouds at
// fixed heights).
const CLOUD_SHADOW_KM: f32 = 24.0;
@compute @workgroup_size(8, 8)
fn gen_shadow(@builtin(global_invocation_id) id: vec3u) {
    let n = textureDimensions(shadow_w);
    if any(id.xy >= n) { return; }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(n);
    let xz = (uv - 0.5) * CLOUD_SHADOW_KM;
    let sun = yup(u.sun.xyz);
    var vis = 1.0;
    var top = low_top();
    if sun.y > 0.03 {
        let p0 = vec3f(xz.x, -dot(xz, xz) / (2.0 * r_planet()) - cam_h(), xz.y) + origin();
        let off = sky_off();
        var od = 0.0;
        // the low layer: 12 steps between its heights along the sun
        let t0 = max(u.layer.x, 0.0) / sun.y;
        let t1 = min(low_top() / sun.y, t0 + 20.0);
        let dt = (t1 - t0) / 12.0;
        for (var i = 0u; i < 12u; i++) {
            od += dens_l(p0 + sun * (t0 + (f32(i) + 0.5) * dt), off, false, 0u) * dt;
        }
        if u.layers.z > 0.01 || u.front.w != 0.0 {
            let m0 = MID_LO / sun.y;
            let md = (min(MID_HI / sun.y, m0 + 6.0) - m0) / 4.0;
            for (var i = 0u; i < 4u; i++) {
                od += dens_l(p0 + sun * (m0 + (f32(i) + 0.5) * md), off, false, 1u) * md;
            }
            top = max(top, MID_HI);
        }
        vis = mix(0.22, 1.0, exp(-od * SIGMA * u.drift.w * 0.5));
    }
    textureStore(shadow_w, id.xy, vec4f(vis, saturate((top - cam_h() + 4.0) / 8.0), 0.0, 1.0));
}

// ---------------------------------------------------------------- views
fn view_dir(px: vec2f) -> vec3f {
    let full = vec2f(u.sizes.xy);
    let ndc = vec2f(px.x / full.x * 2.0 - 1.0, 1.0 - px.y / full.y * 2.0);
    let w = u.inv_vp * vec4f(ndc, 0.5, 1.0);
    return normalize(w.xyz / w.w);
}
// The sky is what the depth prepass left at the far plane (reverse-Z: 0).
fn is_sky(px: vec2u) -> bool {
    return textureLoad(depth_t, min(px, u.sizes.xy - 1u), 0) == 0.0;
}
// A half-res pixel takes clouds when its centre is sky or when any pixel of
// the 4x4 full-res block around it is: the blocks on a silhouette (foliage,
// MSAA edges) hold the sky samples the full-res composite still reads.
fn near_sky(hp: vec2u) -> bool {
    if is_sky(vec2u((vec2f(hp) + 0.5) * 2.0)) { return true; }
    let lo = vec2i(hp) * 2 - 1;
    let hi = vec2i(u.sizes.xy) - 1;
    for (var dy = 0; dy < 4; dy++) {
        for (var dx = 0; dx < 4; dx++) {
            let q = clamp(lo + vec2i(dx, dy), vec2i(0), hi);
            if is_sky(vec2u(q)) { return true; }
        }
    }
    return false;
}
// Stills have no half-res composite, but the same silhouette fringe: a pixel
// takes clouds when it or any of its 3x3 neighbours (clamped to the viewport)
// is sky.
fn still_near_sky(px: vec2u) -> bool {
    let hi = vec2i(u.sizes.xy) - 1;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            if is_sky(vec2u(clamp(vec2i(px) + vec2i(dx, dy), vec2i(0), hi))) { return true; }
        }
    }
    return false;
}
fn checker(frame: u32) -> vec2u {
    switch frame % 4u {
        case 0u: { return vec2u(0u, 0u); }
        case 1u: { return vec2u(1u, 1u); }
        case 2u: { return vec2u(1u, 0u); }
        default: { return vec2u(0u, 1u); }
    }
}
fn jitter_of(p: vec2u) -> f32 {
    // Interleaved gradient noise, rotated each frame by the golden ratio.
    let ign = fract(52.9829189 * fract(0.06711056 * f32(p.x) + 0.00583715 * f32(p.y)));
    return fract(ign + f32(u.misc.x) * 0.618034);
}
fn sky_off() -> vec2f { return u.cam.xy + u.drift.xy; }

// A trace or history texel with no cloud sample: an object stands in front
// of the sky there. It is not "no cloud" (T = 1): taken as one, it widened
// the reconstruction's clamp and stayed in the history, and the sky beside a
// silhouette lost its clouds in 4x4 blocks that crawled with the camera.
const NO_SAMPLE: vec4f = vec4f(0.0, 0.0, 0.0, -1.0);
fn has_sample(s: vec4f) -> bool { return s.a >= 0.0; }

// Bilinear read at `p` (in texels, a texel's centre on an integer), weighted
// over the texels that hold a sample only. NO_SAMPLE when none of the four
// does.
fn bilinear_samples(img: texture_2d<f32>, p: vec2f) -> vec4f {
    let dim = vec2i(textureDimensions(img));
    let i = vec2i(floor(p));
    let f = p - floor(p);
    var sum = vec4f(0.0);
    var w = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1);
        let s = textureLoad(img, clamp(i + o, vec2i(0), dim - 1), 0);
        let wt = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        if has_sample(s) {
            sum += s * wt;
            w += wt;
        }
    }
    if w <= 1e-6 { return NO_SAMPLE; }
    return sum / w;
}

// The half-resolution image (or a still's) at a screen uv.
fn read_samples(uv: vec2f) -> vec4f {
    return bilinear_samples(hist_t, uv * vec2f(textureDimensions(hist_t)) - 0.5);
}

// ---------------------------------------------------------------- main-view trace (sky pixels, half res, a quarter a frame)
@compute @workgroup_size(8, 8)
fn trace(@builtin(global_invocation_id) id: vec3u) {
    let ts = textureDimensions(trace_w);
    if any(id.xy >= ts) { return; }
    let hp = id.xy * 2u + checker(u.misc.x);
    let fpx = (vec2f(hp) + 0.5) * 2.0;
    if any(hp >= u.sizes.zw) || !(over_geometry() || near_sky(hp)) {
        textureStore(trace_w, id.xy, NO_SAMPLE);
        textureStore(tdepth_w, id.xy, vec4f(FAR_KM));
        return;
    }
    if u.layer.w > 2.5 {
        // AURORA_CLOUDS_DEBUG=ground: the ground map under the
        // ray's entry into the layer
        let d = yup(view_dir(fpx));
        let p = d * (u.layer.x / max(d.y, 0.02));
        let g = ground_at(p.xz);
        let land = max(g.x, 0.0);
        let sea = max(-g.x, 0.0);
        textureStore(trace_w, id.xy, vec4f(land, g.y * 4.0, sea, 0.2));
        textureStore(tdepth_w, id.xy, vec4f(10.0));
        return;
    }
    if u.layer.w > 1.5 {
        // AURORA_CLOUDS_DEBUG=slice: vertical slices of the density, three
        // bands of the picture (100 px a km, the horizontal axis too, so the
        // aspect of a heap can be measured on the capture); red: density
        // above 0.02, green: above 0.15.
        let band = floor((fpx.y - 60.0) / 100.0);
        let hh = (160.0 + 100.0 * band - fpx.y) / 100.0;
        var o = vec3f(0.0);
        if band >= 0.0 && band < 3.0 && hh >= 0.0 && hh < top_km() - u.layer.x {
            let x = fpx.x / 100.0;
            let z = 2.0 + 5.0 * band;
            let ycorr = u.layer.x + hh - (x * x + z * z) / (2.0 * r_planet());
            let p = vec3f(x, ycorr, z);
            let d = dens_l(p, sky_off(), true, 0u);
            o = vec3f(select(0.0, 1.0, d > 0.02), select(0.0, 1.0, d > 0.15), 0.0);
        }
        textureStore(trace_w, id.xy, vec4f(o, 0.0));
        textureStore(tdepth_w, id.xy, vec4f(10.0));
        return;
    }
    if u.layer.w > 0.5 {
        // AURORA_CLOUDS_DEBUG=weather: the coverage under the ray's entry
        // into the layer, as light on the sky
        let d = yup(view_dir(fpx));
        let p = d * (u.layer.x / max(d.y, 0.02));
        let w = weather_at(p, sky_off());
        textureStore(trace_w, id.xy, vec4f(vec3f(w.r), 0.2));
        textureStore(tdepth_w, id.xy, vec4f(10.0));
        return;
    }
    let vd = view_dir(fpx);
    let tmax = select(1e9, scene_km(vec2u(fpx), vd), over_geometry());
    let r = march_all(yup(vd), u.misc.y, u.misc.z, jitter_of(hp), sky_off(), tmax);
    textureStore(trace_w, id.xy, vec4f(r.col, r.t));
    textureStore(tdepth_w, id.xy, vec4f(r.depth));
}

// ---------------------------------------------------------------- still trace (a photo, a tile, a cube face)
// One shot, no history: every pixel of the frame, `u.gen.w` sub-samples whose
// jitters are spread over the step grid. The jitter is keyed on the pixel's
// place in the whole image (`u.gen.yz` is the frame's first pixel in it), so
// that the tiles of a photo agree along their borders; the direction follows
// from the tile's own projection, which is the whole photo's.
fn jitter_still(p: vec2u, s: u32, n: u32) -> f32 {
    let ign = fract(52.9829189 * fract(0.06711056 * f32(p.x) + 0.00583715 * f32(p.y)));
    return fract(ign + f32(s) / f32(n));
}

@compute @workgroup_size(8, 8)
fn trace_still(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= u.sizes.xy) { return; }
    if !(over_geometry() || still_near_sky(id.xy)) {
        textureStore(hist_w, id.xy, vec4f(0.0, 0.0, 0.0, 1.0));
        return;
    }
    let vd = view_dir(vec2f(id.xy) + 0.5);
    let tmax = select(1e9, scene_km(id.xy, vd), over_geometry());
    let dir = yup(vd);
    let g = id.xy + u.gen.yz;
    let n = max(u.gen.w, 1u);
    var col = vec3f(0.0);
    var t = 0.0;
    for (var s = 0u; s < n; s++) {
        let r = march_all(dir, u.misc.y, u.misc.z, jitter_still(g, s, n), sky_off(), tmax);
        col += r.col;
        t += r.t;
    }
    textureStore(hist_w, id.xy, vec4f(col / f32(n), t / f32(n)));
}

// ---------------------------------------------------------------- temporal reconstruction (half res)
@compute @workgroup_size(8, 8)
fn recon(@builtin(global_invocation_id) id: vec3u) {
    let hp = id.xy;
    if any(hp >= u.sizes.zw) { return; }
    let fpx = (vec2f(hp) + 0.5) * 2.0;
    if !(over_geometry() || near_sky(hp)) {
        textureStore(hist_w, hp, NO_SAMPLE);
        return;
    }
    let c = vec2i(hp / 2u);
    let ts = vec2i(textureDimensions(trace_t)) - 1;
    // The clamp's range and the fallback mean, over the samples only.
    // (over the scene, over the samples that saw about this
    // pixel's depth only: a sample of the sky kilometres behind an avatar's
    // edge held the clamp open on the avatar, and the cloud of the sky
    // smeared over it as the camera moved)
    let z = scene_half_km(hp);
    var mn = vec4f(1e9);
    var mx = vec4f(-1e9);
    var sum = vec4f(0.0);
    var n = 0.0;
    var mn_all = vec4f(1e9);
    var mx_all = vec4f(-1e9);
    var sum_all = vec4f(0.0);
    var n_all = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let cc = clamp(c + vec2i(dx, dy), vec2i(0), ts);
            let s = textureLoad(trace_t, cc, 0);
            if has_sample(s) {
                mn_all = min(mn_all, s);
                mx_all = max(mx_all, s);
                sum_all += s;
                n_all += 1.0;
                let near = !over_geometry() || depth_gap(scene_half_km(vec2u(cc) * 2u + checker(u.misc.x)), z) < 0.5;
                if near {
                    mn = min(mn, s);
                    mx = max(mx, s);
                    sum += s;
                    n += 1.0;
                }
            }
        }
    }
    if n == 0.0 {
        mn = mn_all;
        mx = mx_all;
        sum = sum_all;
        n = n_all;
    }
    let fresh = textureLoad(trace_t, c, 0);
    // (the clouds met end at the scene: reprojected from beyond it, a pixel
    // of an object took the far clouds' slower parallax)
    let depth = min(textureLoad(tdepth_t, c, 0).r, z);
    let is_fresh = all(hp % 2u == checker(u.misc.x));
    // Reprojection: the rotation, and the camera's horizontal move (the
    // pattern is anchored to the world); time comes through the clamp.
    let dir = view_dir(fpx);
    var pd = dir;
    if u.delta.w > 0.5 {
        pd = normalize(dir * depth + u.delta.xyz);
    }
    let clip = u.prev_vp * vec4f(pd, 1.0);
    let ndc = clip.xy / clip.w;
    let puv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let valid = u.misc.w == 1u && clip.w > 0.0 && all(puv >= vec2f(0.0)) && all(puv <= vec2f(1.0));
    var h = NO_SAMPLE;
    if valid {
        h = read_samples(puv);
    }
    // The pixel is near the sky, so it always leaves with a sample: the
    // history, else (sky just uncovered by a moving object) the trace read
    // bilinearly at this pixel (this frame's samples sit at `checker`), else
    // its neighbours' mean, and "no cloud" only when an object hides the
    // whole neighbourhood.
    var o = vec4f(0.0, 0.0, 0.0, 1.0);
    if has_sample(h) {
        if n > 0.0 {
            h = clamp(h, mn, mx);
        }
        o = h;
        if is_fresh && has_sample(fresh) {
            o = mix(h, fresh, 0.25);
        }
    } else {
        let fill = bilinear_samples(trace_t, (vec2f(hp) - vec2f(checker(u.misc.x))) * 0.5);
        if has_sample(fill) {
            o = fill;
        } else if n > 0.0 {
            o = sum / n;
        }
    }
    textureStore(hist_w, hp, o);
}

// The scene's distance (km) at a half resolution pixel, and how
// far apart two distances are (in doublings: the sky is held at 10,000 km).
fn scene_half_km(hp: vec2u) -> f32 {
    let fpx = (vec2f(hp) + 0.5) * 2.0;
    return scene_km(vec2u(fpx), view_dir(fpx));
}
fn depth_gap(a: f32, b: f32) -> f32 {
    return abs(log2(clamp(a, 1e-4, 1e4)) - log2(clamp(b, 1e-4, 1e4)));
}

// ---------------------------------------------------------------- depth-aware upsampling (full res, over the scene)
// Over the scene, the half resolution image is blended over objects a few
// metres away and the sky kilometres behind them: read bilinearly, a texel
// on an avatar's edge mixed the two, and the cloud of the sky lay over the
// avatar as a shimmering fringe. Each full resolution pixel takes the
// texels around it by how close the depth they saw is to its own (a joint
// bilateral upsampling), the nearest one when none is close.
@compute @workgroup_size(8, 8)
fn upsample(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= u.sizes.xy) { return; }
    let fp = vec2f(id.xy) + 0.5;
    let z = scene_km(id.xy, view_dir(fp));
    let p = fp * 0.5 - 0.5;
    let i = vec2i(floor(p));
    let f = p - floor(p);
    let dim = vec2i(textureDimensions(hist_t));
    var sum = vec4f(0.0);
    var w = 0.0;
    var best = NO_SAMPLE;
    var best_gap = 1e9;
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1);
        let c = clamp(i + o, vec2i(0), dim - 1);
        let s = textureLoad(hist_t, c, 0);
        if !has_sample(s) { continue; }
        let gap = depth_gap(scene_half_km(vec2u(c)), z);
        let bw = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let wt = bw * exp2(-6.0 * gap);
        sum += s * wt;
        w += wt;
        if gap < best_gap {
            best_gap = gap;
            best = s;
        }
    }
    var o = best;
    if w > 1e-4 {
        o = sum / w;
    }
    textureStore(full_w, id.xy, o);
}

// ---------------------------------------------------------------- composite into the sky pass
// Drawn right after the sky, with the blend `dst * T + L`: the haze, the
// stars, the moon and the sun already in the target are seen through the
// clouds' transmittance.
@vertex
fn vs_clouds(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4f {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4f(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

fn clouds_pixel(pos: vec4f) -> vec4f {
    let s = read_samples(pos.xy / vec2f(u.sizes.xy));
    // A texel with no sample lies under an object, drawn over this later.
    return select(vec4f(0.0, 0.0, 0.0, 1.0), s, has_sample(s));
}

@fragment
fn fs_clouds(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return clouds_pixel(pos);
}

struct GOut {
    @location(0) color: vec4f,
    @location(1) gbuf: vec4f,
    @location(2) albedo: vec4f,
}

// With the G-buffer of the SSR: its target is not written (empty mask).
@fragment
fn fs_clouds_g(@builtin(position) pos: vec4f) -> GOut {
    var o: GOut;
    o.color = clouds_pixel(pos);
    o.gbuf = vec4f(0.0);
    o.albedo = vec4f(0.0);
    return o;
}
