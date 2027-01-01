// The colour and dithering code is egui-wgpu's, MIT OR Apache-2.0, used here
// under MIT (https://github.com/emilk/egui):
//
// Copyright (c) Emil Ernerfeldt and the egui contributors
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

// What the interface paints for the world (avatar name tags, floating
// texts), hidden where the scene is in front of it (label_depth.rs).
//
// The colour is egui-wgpu's (egui.wgsl of egui-wgpu 0.36, MIT OR
// Apache-2.0): vertex colour times texture in gamma space, dithered. Added
// here: the depth each mesh stands at, its comparison with the scene's,
// under temporal anti-aliasing that comparison steadied over the frames
// (`steady`), and the labels drawn again on frame generation's frame where
// that frame has them (`vs_moved`, `fs_moved_*`).

struct Locals {
    // the surface in points, then in pixels
    screen_size: vec2<f32>,
    screen_px: vec2<f32>,
    // from a pixel of the surface to where the scene's depth has it (the
    // jitter of temporal anti-aliasing), in pixels
    jitter: vec2<f32>,
    dithering: u32,
    // 1: `history_tex` holds the last frame's parts (read by the steady
    // entry points only)
    history: u32,
    // this frame's clip space, without the jitter, to the last frame's
    // (renderer.rs `camera_reproj`)
    reproj: mat4x4<f32>,
    // 1: `scene_motion` tells what the prepass drew by its normal, not by
    // its motion (renderer.rs `drawn_by_normal`)
    motion_by_normal: u32,
}

@group(0) @binding(0) var<uniform> locals: Locals;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
// The prepass's normals (xy) and screen motion (zw, from the last frame's
// place to this one's, in uv, without the jitter), at the depth's size; a
// single texel of zeros when nothing drew it. Read by `fs_moved_*` only.
@group(0) @binding(2) var scene_motion: texture_2d<f32>;
@group(1) @binding(0) var tex_color: texture_2d<f32>;
@group(1) @binding(1) var tex_sampler: sampler;
// The part of each pixel the labels showed in the last frame, at the
// surface's size (label_depth.rs `History`): 0 where none was drawn, else
// `encode_part`'s.
@group(2) @binding(0) var history_tex: texture_2d<f32>;

struct VertexOutput {
    @location(0) tex_coord: vec2<f32>,
    // gamma 0-1
    @location(1) color: vec4<f32>,
    // Labels keep a constant depth; world guides interpolate depth along
    // their projected segment. Their screen-space vertices all have w=1.
    @location(2) @interpolate(linear) depth: f32,
    // In pixels (y down), how far `vs_moved` drew the vertex from where
    // this frame's own pass drew it (0 there)
    @location(3) @interpolate(linear) shift: vec2<f32>,
    // The part of the way back to the last frame that `vs_moved`'s frame
    // stands at: a half with one frame generated between the two
    @location(4) @interpolate(flat) back: f32,
    @builtin(position) position: vec4<f32>,
}

// Jimenez 2014, "Next Generation Post-Processing in Call of Duty"
fn interleaved_gradient_noise(n: vec2<f32>) -> f32 {
    let f = 0.06711056 * n.x + 0.00583715 * n.y;
    return fract(52.9829189 * fract(f));
}

fn dither_interleaved(rgb: vec3<f32>, levels: f32, frag_coord: vec4<f32>) -> vec3<f32> {
    var noise = interleaved_gradient_noise(frag_coord.xy);
    // scaled down slightly so that flat colours are not dithered
    noise = (noise - 0.5) * 0.95;
    return rgb + noise / (levels - 1.0);
}

// 0-1 linear from 0-1 sRGB gamma
fn linear_from_gamma_rgb(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

// [u8; 4] sRGB as u32 -> [r, g, b, a] in 0-1
fn unpack_color(color: u32) -> vec4<f32> {
    return vec4<f32>(
        f32(color & 255u),
        f32((color >> 8u) & 255u),
        f32((color >> 16u) & 255u),
        f32((color >> 24u) & 255u),
    ) / 255.0;
}

// A vertex `shift` pixels (y down) from where egui laid it.
fn vertex(pos: vec2<f32>, tex_coord: vec2<f32>, color: u32, depth: f32, shift: vec2<f32>, back: f32) -> VertexOutput {
    var out: VertexOutput;
    out.tex_coord = tex_coord;
    out.color = unpack_color(color);
    out.depth = depth;
    out.shift = shift;
    out.back = back;
    out.position = vec4<f32>(
        2.0 * pos.x / locals.screen_size.x - 1.0 + 2.0 * shift.x / locals.screen_px.x,
        1.0 - 2.0 * pos.y / locals.screen_size.y - 2.0 * shift.y / locals.screen_px.y,
        0.0,
        1.0,
    );
    return out;
}

@vertex
fn vs_main(
    @location(0) a_pos: vec2<f32>,
    @location(1) a_tex_coord: vec2<f32>,
    @location(2) a_color: u32,
    @location(3) a_depth: f32,
) -> VertexOutput {
    return vertex(a_pos, a_tex_coord, a_color, a_depth, vec2<f32>(0.0), 0.0);
}

// Where frame generation's frame has a vertex: `shift` pixels from its place
// in this frame. The instance says which generated frame it is, of how many
// between two drawn (label_depth.rs `instance_of`): 0, the only one.
struct Moved {
    @location(4) shift: vec2<f32>,
    @builtin(instance_index) instance: u32,
}

// Frame generation's frame (label_depth.rs `render_moved`): the vertex
// drawn where that frame has it.
@vertex
fn vs_moved(
    @location(0) a_pos: vec2<f32>,
    @location(1) a_tex_coord: vec2<f32>,
    @location(2) a_color: u32,
    @location(3) a_depth: f32,
    moved: Moved,
) -> VertexOutput {
    let nth = f32(moved.instance % 8u + 1u);
    let count = f32(moved.instance / 8u + 1u);
    return vertex(a_pos, a_tex_coord, a_color, a_depth, moved.shift, 1.0 - nth / (count + 1.0));
}

// The scene's depth around a pixel, compared with a label's.
struct Cover {
    // part of the pixel where nothing of the scene is in front (0 to 1)
    part: f32,
    // the least and the most of the answers of the texels that weigh in
    // the part (0 or 1 each)
    lo: f32,
    hi: f32,
    // the nearest of the four texels' depths (reverse-Z: the largest)
    near: f32,
}

// A label that stands nowhere in the world (the highlighted text, what is
// painted for the tracking beacon): never hidden.
fn stands_nowhere(depth: f32) -> bool {
    return depth > 1.5;
}

// Below this weight a texel changes the part by less than a step of an
// 8-bit colour: it does not bound the history either. With no jitter on an
// axis (the first phase of the Halton sequence, at the window's own size)
// two of the four texels weigh nothing, and a wall's edge between them would
// otherwise let the last frames' part through where this frame's is 0.
const TAP_WEIGHT_MIN: f32 = 1.0 / 256.0;

// The four texels of the scene's depth around the pixel at `frag`, against
// `depth`: their answers weighted like a bilinear lookup, so that a wall
// cuts a label along a smooth edge.
fn cover(frag: vec2<f32>, depth: f32) -> Cover {
    if stands_nowhere(depth) {
        return Cover(1.0, 1.0, 1.0, 0.0);
    }
    let size = vec2<f32>(textureDimensions(scene_depth));
    let at = (frag + locals.jitter) / locals.screen_px * size - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    let last = vec2<i32>(size) - 1;
    var c = Cover(0.0, 1.0, 0.0, 0.0);
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let weight = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let scene = textureLoad(scene_depth, clamp(base + o, vec2<i32>(0), last), 0);
        // reverse-Z: a surface in front of the label has a larger depth
        let behind = select(0.0, 1.0, scene <= depth);
        c.part += weight * behind;
        if weight >= TAP_WEIGHT_MIN {
            c.lo = min(c.lo, behind);
            c.hi = max(c.hi, behind);
        }
        c.near = max(c.near, scene);
    }
    return c;
}

// Part of the pixel at `frag` where nothing of the scene is in front of
// `depth` (0 to 1), from this frame's depth alone: without temporal
// anti-aliasing its depth does not move, nor does this answer.
fn shown(frag: vec2<f32>, depth: f32) -> f32 {
    return cover(frag, depth).part;
}

// How much this frame's answer weighs against the last frames' (the TAA
// pass's current weight, renderer.rs `taa_uniform`).
const STEADY_WEIGHT: f32 = 0.1;

// A part as `history_tex` keeps it: 0 stays for "nothing drawn here".
fn encode_part(part: f32) -> f32 {
    return (1.0 + round(clamp(part, 0.0, 1.0) * 254.0)) / 255.0;
}

// `shown`, steadied over the last frames. The jitter of temporal
// anti-aliasing samples the scene's depth at another place in each pixel at
// each frame: behind foliage, where most pixels hold the edge of a leaf,
// the four texels' answer changed from one frame to the next and the label
// shimmered (a wall has one edge, which moved by a fraction of a pixel).
// As for the scene's own colour, the answer is accumulated over the frames:
// the last frames' part at this point, moved with the camera through the
// nearest of the four texels, kept between the least and the most of this
// frame's answers, then mixed with this frame's. Where the four texels
// agree (inside a wall, the open sky, a label passing in front of a tree)
// their answer counts at once, so nothing trails behind.
fn steady(frag: vec2<f32>, depth: f32) -> f32 {
    let c = cover(frag, depth);
    if locals.history == 0u || c.lo == c.hi {
        return c.part;
    }
    // where the pixel's nearest surface was in the last frame (as taa.wgsl's
    // static path, without the jitter: the labels are drawn without it)
    let uv = frag / locals.screen_px;
    let was = locals.reproj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, max(c.near, 1e-7), 1.0);
    if was.w <= 0.0 {
        return c.part;
    }
    let at = vec2<f32>(was.x / was.w * 0.5 + 0.5, 0.5 - was.y / was.w * 0.5) * locals.screen_px - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    let size = vec2<i32>(textureDimensions(history_tex));
    var sum = 0.0;
    var weight = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = base + o;
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if all(q >= vec2<i32>(0)) && all(q < size) {
            let kept = textureLoad(history_tex, q, 0).r * 255.0;
            // (0: no label was drawn there)
            if kept > 0.5 {
                sum += w * (kept - 1.0) / 254.0;
                weight += w;
            }
        }
    }
    // mostly no label there in the last frame: this frame's answer alone
    if weight < 0.5 {
        return c.part;
    }
    return mix(clamp(sum / weight, c.lo, c.hi), c.part, STEADY_WEIGHT);
}

fn color_gamma(in: VertexOutput) -> vec4<f32> {
    var out = in.color * textureSample(tex_color, tex_sampler, in.tex_coord);
    if locals.dithering == 1u {
        out = vec4<f32>(dither_interleaved(out.rgb, 256.0, in.position), out.a);
    }
    return out;
}

@fragment
fn fs_main_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = shown(in.position.xy, in.depth);
    if part <= 0.0 {
        discard;
    }
    // premultiplied: the hidden part of the pixel takes its share of both
    return vec4<f32>(linear_from_gamma_rgb(gamma.rgb), gamma.a) * part;
}

@fragment
fn fs_main_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = shown(in.position.xy, in.depth);
    if part <= 0.0 {
        discard;
    }
    return gamma * part;
}

// Under temporal anti-aliasing: the colour, and the part shown for the next
// frame. Nothing is discarded: the history keeps where a label is hidden too.
struct SteadyOut {
    @location(0) color: vec4<f32>,
    // the part in red; the history target blends with the alpha
    // (label_depth.rs `HISTORY_BLEND`)
    @location(1) part: vec4<f32>,
}

// What a label leaves in the history: its part, over what is there. A label
// that stands nowhere is drawn after the others, over them (the highlighted
// text): its alpha 0 leaves the part of the label under it as it was, which
// would otherwise take the text's 1 into its next frames.
fn history_out(part: f32, depth: f32) -> vec4<f32> {
    return vec4<f32>(encode_part(part), 0.0, 0.0, select(1.0, 0.0, stands_nowhere(depth)));
}

@fragment
fn fs_steady_linear_framebuffer(in: VertexOutput) -> SteadyOut {
    let gamma = color_gamma(in);
    let part = steady(in.position.xy, in.depth);
    return SteadyOut(vec4<f32>(linear_from_gamma_rgb(gamma.rgb), gamma.a) * part, history_out(part, in.depth));
}

@fragment
fn fs_steady_gamma_framebuffer(in: VertexOutput) -> SteadyOut {
    let gamma = color_gamma(in);
    let part = steady(in.position.xy, in.depth);
    return SteadyOut(gamma * part, history_out(part, in.depth));
}

// What the scene has nearest to the camera around a pixel.
struct Nearest {
    // reverse-Z: the largest
    depth: f32,
    // its texel of the scene's depth
    texel: vec2<i32>,
}

// The nearest of the texels `cover` weighs at `frag`.
fn nearest_at(frag: vec2<f32>) -> Nearest {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let at = (frag + locals.jitter) / locals.screen_px * size - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    let last = vec2<i32>(size) - 1;
    var n = Nearest(-1.0, vec2<i32>(0));
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let weight = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let texel = clamp(base + o, vec2<i32>(0), last);
        let depth = textureLoad(scene_depth, texel, 0);
        if weight >= TAP_WEIGHT_MIN && depth > n.depth {
            n = Nearest(depth, texel);
        }
    }
    return n;
}

// How far `n`, seen at `frag`, moved on the screen since the last frame, in
// pixels: its own motion where the prepass drew it (an avatar that walks, or
// that the camera follows), else the camera's through its depth, as frame
// generation has it (frame_gen.wgsl `input_motion`, dlss_motion.wgsl
// `motion_of`).
fn motion_of(frag: vec2<f32>, n: Nearest) -> vec2<f32> {
    let last = vec2<i32>(textureDimensions(scene_motion)) - 1;
    let m = textureLoad(scene_motion, min(n.texel, last), 0);
    let drawn = select(any(m.zw != vec2<f32>(0.0)), any(m.xy != vec2<f32>(0.0)), locals.motion_by_normal == 1u);
    if n.depth > 0.0 && drawn {
        return m.zw * locals.screen_px;
    }
    let uv = frag / locals.screen_px;
    let was = locals.reproj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, max(n.depth, 1e-7), 1.0);
    if was.w <= 1e-6 {
        return vec2<f32>(0.0);
    }
    return frag - vec2<f32>(was.x / was.w * 0.5 + 0.5, 0.5 - was.y / was.w * 0.5) * locals.screen_px;
}

// Where in this frame to look for what stands at a pixel of frame
// generation's frame.
struct Stood {
    at: vec2<f32>,
    // what stands there is at the pixel on the generated frame
    leads_back: bool,
    // it does, and it is nearer than the label
    hides: bool,
    // the farthest depth the search met on its way (reverse-Z: the smallest)
    farthest: f32,
}

// Frame generation's frame has everything a part (`back`) of the way back to
// its place in the last frame: what it shows at `frag` stands in this frame
// that part of its own motion further, which only this frame's depth and
// motion tell, at that very place. So look at `start`, go to where what is
// there would have to stand to be at `frag`, and look again, `steps` times. Where two things
// that move apart meet, the search can end on one that is somewhere else on
// the generated frame (just behind a head that moved away): it counts only
// when its own way back does end at `frag`.
fn stood(frag: vec2<f32>, start: vec2<f32>, depth: f32, steps: i32, back: f32) -> Stood {
    var at = start;
    var n = nearest_at(at);
    var farthest = n.depth;
    for (var k = 0; k < steps; k++) {
        at = frag + back * motion_of(at, n);
        n = nearest_at(at);
        farthest = min(farthest, n.depth);
    }
    // (within a texel of the depth, the motion's own step)
    let texel = locals.screen_px / vec2<f32>(textureDimensions(scene_depth));
    let miss = length(at - back * motion_of(at, n) - frag);
    let leads_back = miss <= max(1.0, max(texel.x, texel.y));
    return Stood(at, leads_back, leads_back && n.depth > depth, farthest);
}

// The part shown of a label that neither search found anything to hide with.
// When one leads back, the generated frame shows what it found, which is
// behind the label. When none does, the generated frame shows something this
// frame has covered, like the strip of a wall beside a head that moved on.
// The searches then went to and fro between the head and what is beside it:
// the farthest thing they met stands for what was uncovered, and hides the
// label too if it is nearer.
fn uncovered(near: Stood, along: Stood, depth: f32) -> f32 {
    let all_nearer = min(near.farthest, along.farthest) > depth;
    return select(1.0, 0.0, !near.leads_back && !along.leads_back && all_nearer);
}

// Around a pixel, in pixels of a 1080-line surface: close by and a step
// further, on the axes and across them.
const AROUND: array<vec2<f32>, 8> = array<vec2<f32>, 8>(
    vec2<f32>(4.0, 4.0), vec2<f32>(-4.0, 4.0), vec2<f32>(4.0, -4.0), vec2<f32>(-4.0, -4.0),
    vec2<f32>(12.0, 0.0), vec2<f32>(-12.0, 0.0), vec2<f32>(0.0, 12.0), vec2<f32>(0.0, -12.0),
);

// A first place for `stood`: that part of the motion of the nearest thing at
// `frag` or close to it. Along the side of a head it moves toward, the generated
// frame's head covers pixels this frame shows the background at, and the
// background alone would never lead to it.
fn start_around(frag: vec2<f32>, back: f32) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let last = vec2<i32>(size) - 1;
    let reach = max(1.0, locals.screen_px.y / 1080.0);
    var from_px = frag;
    var n = nearest_at(frag);
    for (var k = 0; k < 8; k++) {
        let at = frag + AROUND[k] * reach;
        let texel = clamp(vec2<i32>(floor((at + locals.jitter) / locals.screen_px * size)), vec2<i32>(0), last);
        let depth = textureLoad(scene_depth, texel, 0);
        if depth > n.depth {
            n = Nearest(depth, texel);
            from_px = at;
        }
    }
    return frag + back * motion_of(from_px, n);
}

// `shown` for a fragment of frame generation's frame (`vs_moved`): the part
// that frame's scene leaves of it. What hides a label has its own motion,
// not the label's: a head near the camera, turning with it, hardly moves
// while the tag far behind it crosses the screen. Two searches, the nearer
// answer kept: from what is around the pixel, and from the place this
// frame drew the fragment, which what moves with the label shares. Where
// neither finds what the generated frame shows: `uncovered`.
fn shown_moved(in: VertexOutput) -> f32 {
    if stands_nowhere(in.depth) {
        return 1.0;
    }
    let frag = in.position.xy;
    let near = stood(frag, start_around(frag, in.back), in.depth, 1, in.back);
    let along = stood(frag, frag - in.shift, in.depth, 2, in.back);
    var part = uncovered(near, along, in.depth);
    if near.hides {
        part = shown(near.at, in.depth);
    }
    if along.hides {
        part = min(part, shown(along.at, in.depth));
    }
    return part;
}

// `shown_moved` under temporal anti-aliasing: the part steadied as this
// frame's pass did at that place, from the same history (the last frame's).
// Nothing is written to it.
fn steady_moved(in: VertexOutput) -> f32 {
    if stands_nowhere(in.depth) {
        return 1.0;
    }
    let frag = in.position.xy;
    let near = stood(frag, start_around(frag, in.back), in.depth, 1, in.back);
    let along = stood(frag, frag - in.shift, in.depth, 2, in.back);
    var part = uncovered(near, along, in.depth);
    if near.hides {
        part = steady(near.at, in.depth);
    }
    if along.hides {
        part = min(part, steady(along.at, in.depth));
    }
    return part;
}

@fragment
fn fs_moved_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = shown_moved(in);
    if part <= 0.0 {
        discard;
    }
    return vec4<f32>(linear_from_gamma_rgb(gamma.rgb), gamma.a) * part;
}

@fragment
fn fs_moved_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = shown_moved(in);
    if part <= 0.0 {
        discard;
    }
    return gamma * part;
}

// Under temporal anti-aliasing (`steady_moved`).
@fragment
fn fs_moved_steady_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = steady_moved(in);
    return vec4<f32>(linear_from_gamma_rgb(gamma.rgb), gamma.a) * part;
}

@fragment
fn fs_moved_steady_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = color_gamma(in);
    let part = steady_moved(in);
    return gamma * part;
}
