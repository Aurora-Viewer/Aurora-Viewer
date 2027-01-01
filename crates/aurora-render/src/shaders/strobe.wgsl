// The passes of strobe.rs, Aurora's own: the poses of an avatar joined into one
// picture. In linear light, the values past white kept as they are. The depth
// is reversed: 0 is the farthest.

struct Rule {
    // How strong the pose is laid over those before it (Ghosts).
    strength: f32,
    // The share of its light a pixel must change by to count: not at all
    // under the first, whole from the second.
    least: f32,
    whole: f32,
    // 1: no pose is joined yet.
    first: f32,
}

// The frame of the pose, with its depth, and the depth of what is solid in it: a
// see-through face stands in the first or not, as its order is drawn.
@group(0) @binding(0) var pose: texture_2d<f32>;
@group(0) @binding(1) var pose_depth: texture_depth_2d;
@group(0) @binding(2) var pose_solid: texture_depth_2d;
// The scene without the avatars.
@group(0) @binding(3) var empty: texture_2d<f32>;
@group(0) @binding(4) var empty_solid: texture_depth_2d;
// The poses joined before it; how much of the pixel the body in it covers, 0 without
// one, and how far that body is.
@group(0) @binding(5) var before: texture_2d<f32>;
@group(0) @binding(6) var before_depth: texture_depth_2d;
@group(0) @binding(7) var before_cover: texture_2d<f32>;
// The scene under the ghosts, as their light and their shadows change it.
@group(0) @binding(8) var before_floor: texture_2d<f32>;
@group(0) @binding(9) var<uniform> rule: Rule;

struct Joined {
    @location(0) color: vec4<f32>,
    @location(1) cover: vec2<f32>,
    @builtin(frag_depth) depth: f32,
}

// The most a half float holds.
const MOST: f32 = 65504.0;

@vertex
fn vs_strobe(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

fn light(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(MOST)), c.a);
}

fn most(v: vec3<f32>) -> f32 {
    return max(v.x, max(v.y, v.z));
}

// The depths of the frame at a pixel of the picture, which can be larger than the
// frame its scene is drawn at.
fn depth_at(px: vec2<i32>) -> f32 {
    let own = vec2<i32>(textureDimensions(pose_depth));
    return textureLoad(pose_depth, px * own / vec2<i32>(textureDimensions(pose)), 0);
}

fn solid_at(px: vec2<i32>) -> f32 {
    let own = vec2<i32>(textureDimensions(pose_solid));
    return textureLoad(pose_solid, px * own / vec2<i32>(textureDimensions(pose)), 0);
}

// Something of the pose stands there, nearer than the scene without it. (A few
// millimetres at ten metres: a sole on the floor is the floor's.)
fn nearer(d: f32, scene: f32) -> bool {
    return d > scene * 1.0005 + 1e-7;
}

fn body_at(px: vec2<i32>) -> bool {
    let at = clamp(px, vec2<i32>(0), vec2<i32>(textureDimensions(pose)) - 1);
    return nearer(solid_at(at), textureLoad(empty_solid, at, 0));
}

// How much of a pixel a body covers, and its colour there without the scene.
struct Outline {
    own: f32,
    body: vec4<f32>,
}

// 1 but on the outline of the body, where the anti-aliasing mixed it with the scene
// behind it. There, from its colour, between the scene's and the body's beside it.
// (A pixel nearly all of it keeps its own colour.)
fn cover(px: vec2<i32>, p: vec4<f32>, e: vec3<f32>) -> Outline {
    var inside = vec4<f32>(0.0);
    var found = 0.0;
    var outline = false;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = px + vec2<i32>(x, y);
            if (x == 0 && y == 0) {
                continue;
            }
            if (!body_at(at)) {
                outline = true;
                continue;
            }
            // (one that is on the outline too says nothing)
            if (body_at(at + vec2<i32>(1, 0)) && body_at(at - vec2<i32>(1, 0))
                && body_at(at + vec2<i32>(0, 1)) && body_at(at - vec2<i32>(0, 1))) {
                let own = clamp(at, vec2<i32>(0), vec2<i32>(textureDimensions(pose)) - 1);
                inside += light(textureLoad(pose, own, 0));
                found += 1.0;
            }
        }
    }
    if (!outline || found == 0.0) {
        return Outline(1.0, p);
    }
    let way = inside.rgb / found - e;
    let far = dot(way, way);
    let clear = 1e-3 * (most(e) + 1e-3);
    if (far <= clear * clear) {
        return Outline(1.0, p);
    }
    // (never 0, which is no body)
    let own = clamp(dot(p.rgb - e, way) / far, 0.01, 1.0);
    return Outline(own, mix(inside / found, p, smoothstep(0.75, 1.0, own)));
}

// The scene without the avatars, kept.
struct Kept {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_empty(@builtin(position) at: vec4<f32>) -> Kept {
    let px = vec2<i32>(at.xy);
    return Kept(light(textureLoad(pose, px, 0)), solid_at(px));
}

// A frame shown as it is.
@fragment
fn fs_frame(@builtin(position) at: vec4<f32>) -> Kept {
    let px = vec2<i32>(at.xy);
    return Kept(textureLoad(pose, px, 0), depth_at(px));
}

// As if several of them stood there: the nearest body, and where there is none
// the pose that changes the pixel the most, which gives the shadows.
@fragment
fn fs_solid(@builtin(position) at: vec4<f32>) -> Joined {
    let px = vec2<i32>(at.xy);
    let p = light(textureLoad(pose, px, 0));
    let e = textureLoad(empty, px, 0);
    let pd = depth_at(px);
    var k = e;
    var kc = 0.0;
    var kd = pd;
    // (how far the bodies are: a window before both is the depth of either picture)
    var ks = 0.0;
    let ps = solid_at(px);
    if (rule.first < 0.5) {
        k = textureLoad(before, px, 0);
        let there = textureLoad(before_cover, px, 0);
        kc = there.x;
        ks = there.y;
        kd = textureLoad(before_depth, px, 0);
    }
    if (!body_at(px)) {
        if (kc > 0.0) {
            return Joined(k, vec2<f32>(kc, ks), kd);
        }
        let share = most(abs(p.rgb - e.rgb)) / (most(e.rgb) + 0.01);
        let q = mix(e, p, smoothstep(rule.least, rule.whole, share));
        if (most(abs(q.rgb - e.rgb)) > most(abs(k.rgb - e.rgb))) {
            return Joined(q, vec2<f32>(0.0), pd);
        }
        return Joined(k, vec2<f32>(0.0), kd);
    }
    let pc = cover(px, p, e.rgb).own;
    if (kc == 0.0) {
        return Joined(p, vec2<f32>(pc, ps), pd);
    }
    // the nearer one over the other: what its outline took of the scene is the
    // other's, and never a colour out of the two
    var a = k;
    var b = p;
    var ac = kc;
    var bc = pc;
    if (ps > ks) {
        a = p;
        b = k;
        ac = pc;
        bc = kc;
    }
    let over = a.rgb + (1.0 - ac) * (b.rgb - e.rgb);
    let color = clamp(over, min(a.rgb, b.rgb), max(a.rgb, b.rgb));
    return Joined(vec4<f32>(color, mix(b.a, a.a, ac)), vec2<f32>(ac + (1.0 - ac) * bc, max(ps, ks)), max(pd, kd));
}

struct Laid {
    @location(0) color: vec4<f32>,
    // How much of the pixel the ghosts hide of the scene.
    @location(1) cover: vec2<f32>,
    @location(2) floor: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// See-through: a body is laid over those before it. What else a pose changes, its
// shadow, the light of what it wears, is the floor's: it goes under the ghosts,
// which a lamp in the last one's hand would wipe out.
@fragment
fn fs_ghosts(@builtin(position) at: vec4<f32>) -> Laid {
    let px = vec2<i32>(at.xy);
    let p = light(textureLoad(pose, px, 0));
    let e = textureLoad(empty, px, 0);
    var k = e;
    var hidden = 0.0;
    var floor = e;
    // (what shows through a ghost is as far as it is without it: RLVa's spheres
    // hide it by that)
    var depth = textureLoad(empty_solid, px, 0);
    if (rule.first < 0.5) {
        k = textureLoad(before, px, 0);
        hidden = textureLoad(before_cover, px, 0).x;
        floor = textureLoad(before_floor, px, 0);
        depth = textureLoad(before_depth, px, 0);
    }
    if (body_at(px)) {
        if (rule.strength > 0.999) {
            depth = depth_at(px);
        }
        // (on its outline the pixel has a part of the empty scene, which is not the
        // ghost's: the colour beside it is laid there, by as much as it covers)
        let edge = cover(px, p, e.rgb);
        let share = rule.strength * edge.own;
        return Laid(mix(k, edge.body, share), vec2<f32>(mix(hidden, 1.0, share), 0.0), floor, depth);
    }
    let share = most(abs(p.rgb - e.rgb)) / (most(e.rgb) + 0.01);
    let changed = mix(floor, p, rule.strength * smoothstep(rule.least, rule.whole, share));
    return Laid(max(k + (1.0 - hidden) * (changed - floor), vec4<f32>(0.0)), vec2<f32>(hidden, 0.0), changed, depth);
}
