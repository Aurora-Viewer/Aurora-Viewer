// Clothing-only WGSL adaptation of the NeDO optimizer by Jingyu Zhou, Chenyang
// Zhou, Junjie Cao, Miles Macklin and Anka He Chen (Apache-2.0, see NOTICE.md).
// The checkpoint is unchanged apart from layout. The energy, constraints,
// moving guides and time integration are specific to Aurora's worn garments.
struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
}
struct Particle {
    rest: vec4f,       // neutral position, connected to fabric
    guide: vec4f,      // coarse position, freedom
    position: vec4f,   // candidate, local edge spacing
    inertia: vec4f,    // target, maximum deviation
    offset: vec4f,     // previous offset
    velocity: vec4f,   // velocity relative to guide
    gradient: vec4f,
    previous: vec4f,
    update: vec4f,
    direction: vec4f,
    support: vec4f,    // local contact half-space
    separation: vec4f, // nearest nonadjacent cloth surface
}
struct ClothState {
    scale: vec4f,      // xyz step sizes, w gradient RMS
    nodes: array<Particle, 800>,
}
struct Features {
    hidden: array<vec4f, 24>,
    normalized: array<vec4f, 24>,
    pooled: array<vec4f, 24>,
}
struct Inputs {
    timing: vec4f,     // dt, garment length, activity, reset
    grid: vec4u,       // coarse skin block, rows, active sector mask, output base
    down: vec4f,       // gravity in pelvis space, frame slot
    coarse: array<vec4f, 288>, // neutral then animated
}
@group(0) @binding(0) var<storage, read> weights: array<vec4f>;
@group(0) @binding(1) var<storage, read> params: Inputs;
@group(0) @binding(2) var<storage, read> skin_binds: array<SkinBind>;
@group(0) @binding(3) var<storage, read_write> cloth: ClothState;
@group(0) @binding(4) var<storage, read_write> features: array<Features, 800>;
@group(0) @binding(5) var<storage, read_write> fine: array<vec4f>;

// CONTACT_FUNCTIONS

fn count() -> u32 { return 32u * params.grid.y; }
fn adjacent(i: u32, k: u32) -> u32 {
    // Consistent one-ring of the triangulated, periodic surface.
    let dx = array<u32, 6>(31u, 1u, 0u, 0u, 31u, 1u);
    let dy = array<i32, 6>(0, 0, -1, 1, -1, 1);
    let row = i32(i / 32u) + dy[k];
    if (row < 0 || row >= i32(params.grid.y)) { return i; }
    let j = u32(row) * 32u + ((i + dx[k]) & 31u);
    return select(i, j, cloth.nodes[j].rest.w > 0.0);
}

// One workgroup reduction per 96-channel layer. All invocations reach
// both barriers, including outputs for the pinned waistband.
var<workgroup> hidden: array<f32, 384>;
var<workgroup> scratch: array<vec2f, 96>;
var<workgroup> moments: vec2f;

fn norm(lane: u32, value: f32, at: u32) -> f32 {
    scratch[lane] = vec2f(value, value * value);
    workgroupBarrier();
    if (lane < 32u) {
        scratch[lane] += scratch[lane + 32u] + scratch[lane + 64u];
    }
    workgroupBarrier();
    if (lane == 0u) {
        var sum = vec2f(0.0);
        for (var n = 0u; n < 32u; n++) { sum += scratch[n]; }
        let m = sum / 96.0;
        moments = vec2f(m.x, inverseSqrt(max(m.y - m.x*m.x, 0.0) + 1e-5));
    }
    workgroupBarrier();
    return (value - moments.x) * moments.y * weights[at + lane/4u][lane%4u] + weights[at+24u+lane/4u][lane%4u];
}

fn put(lane: u32, x: f32) {
    workgroupBarrier();
    hidden[lane] = x;
    workgroupBarrier();
}
fn four(i: u32) -> vec4f {
    return vec4f(hidden[i], hidden[i+1u], hidden[i+2u], hidden[i+3u]);
}
fn linear(lane: u32, at: u32, inputs: u32, outputs: u32) -> f32 {
    var sum = weights[at + outputs * inputs + lane / 4u][lane%4u];
    for (var j = 0u; j < inputs; j++) {
        sum += dot(four(j * 4u), weights[at + j*outputs + lane]);
    }
    return sum;
}
fn silu(x: f32) -> f32 { return x / (1.0 + exp(-x)); }
fn gelu(x: f32) -> f32 {
    return 0.5 * x * (1.0 + tanh(0.79788456 * x * (1.0 + 0.044715*x*x)));
}

// Free-coordinate RMS shared by the whole garment. Gradients have been
// bounded in the force pass, so a single f32 reduction is sufficient.
var<workgroup> sums: array<vec2f, 128>;
@compute @workgroup_size(128)
fn rms(@builtin(local_invocation_index) lane: u32) {
    var pair = vec2f(0.0);
    for (var i = lane; i < count(); i += 128u) {
        let g = cloth.nodes[i].gradient.xyz;
        pair += vec2f(dot(g,g), select(0.0, 3.0, cloth.nodes[i].guide.w > 0.0));
    }
    sums[lane] = pair;
    for (var stride=64u; stride>0u; stride/=2u) {
        workgroupBarrier();
        if (lane < stride) { sums[lane] += sums[lane + stride]; }
    }
    if (lane == 0u) { cloth.scale.w = max(1e-10, sqrt(sums[0].x / max(1.0, sums[0].y))); }
}

@compute @workgroup_size(96)
fn encode_node(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let i = group.x;
    let s = cloth.scale;
    let x = cloth.nodes[i];
    let a = x.gradient.xyz / s.w;
    let b = x.previous.xyz / s.w;
    let c = x.update.xyz / max(s.xyz, vec3f(1e-9));
    var v = weights[288u + lane/4u][lane%4u];
    v += dot(weights[lane], 10.0 * tanh(0.1 * vec4f(a, b.x)));
    v += dot(weights[96u + lane], 10.0 * tanh(0.1 * vec4f(b.yz, c.xy)));
    v += weights[192u + lane].x * (10.0 * tanh(0.1*c.z));
    put(lane, silu(v));
    let h = linear(lane, 312u, 24u, 96u);
    put(lane, h);
    if (lane < 24u) { features[i].hidden[lane] = four(lane*4u); }
    put(lane, norm(lane, h, 2640u));
    if (lane < 24u) { features[i].normalized[lane] = four(lane*4u); }
}

@compute @workgroup_size(96)
fn graph_node(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let i = group.x;
    if (lane < 24u) {
        var sum = vec4f(0.0);
        var n = 0.0;
        for (var k=0u; k<6u; k++) {
            let j = adjacent(i,k);
            if (j != i) {
                sum += features[j].normalized[lane];
                n += 1.0;
            }
        }
        let mean = sum / max(1.0, n);
        for (var k=0u; k<4u; k++) { hidden[lane*4u+k] = mean[k]; }
    }
    workgroupBarrier();
    let h = features[i].hidden[lane / 4u][lane % 4u] + linear(lane, 2688u, 24u, 96u);
    put(lane, norm(lane, h, 5016u));
    var v = vec4f(0.0);
    for (var k=0u; k<4u; k++) { v[k] = gelu(linear(lane + 96u*k, 5064u, 24u, 384u)); }
    workgroupBarrier();
    for (var k=0u; k<4u; k++) { hidden[lane + 96u*k] = v[k]; }
    workgroupBarrier();
    put(lane, norm(lane, h + linear(lane, 14376u, 96u, 96u), 23616u));
    if (lane < 24u) { features[i].pooled[lane] = four(lane * 4u); }
    put(lane, silu(linear(lane, 23664u, 24u, 96u)));
    if (lane < 3u) { cloth.nodes[i].direction[lane] = tanh(linear(lane, 25992u, 24u, 4u)); }
}

// Pool only connected panel vertices. Pinned vertices remain in the graph.
@compute @workgroup_size(96)
fn step_scale(@builtin(local_invocation_index) lane: u32) {
    var v = 0.0;
    var n = 0.0;
    for (var i = 0u; i < count(); i++) {
        if (cloth.nodes[i].rest.w > 0.0) {
            v += features[i].pooled[lane / 4u][lane % 4u];
            n += 1.0;
        }
    }
    put(lane, v / max(1.0, n));
    put(lane, silu(linear(lane, 26089u, 24u, 96u)));
    if (lane < 3u) {
        let control = 2.0 * tanh(0.5 * linear(lane, 28417u, 24u, 4u)) - 1.0;
        cloth.scale[lane] = clamp(cloth.scale[lane] * exp(control), 2.0611536e-9, 0.005);
    }
}


// Aurora-specific mechanics. The original coarse solve carries the large
// folds, gravity, avatar acceleration and the seat. Solve smaller folds
// in this moving frame. The avatar is a prescribed, read-only boundary.
fn bounded(v: vec3f, radius: f32) -> vec3f {
    let l = dot(v,v);
    if (!(l >= 0.0 && l < 1e8)) { return vec3f(0.0); }
    return v * min(1.0, radius * inverseSqrt(max(1e-14, l)));
}

fn coarse_at(i: u32, start: u32) -> vec3f {
    let t = f32(i / 32u) * 8.0 / f32(params.grid.y - 1u);
    let x = (i / 2u) & 15u;
    let y = u32(t);
    let a = start + y * 16u;
    let b = start + min(8u,y+1u) * 16u;
    let u = f32(i & 1u) * 0.5;
    let next = (x + 1u) & 15u;
    return mix(mix(params.coarse[a+x].xyz, params.coarse[a+next].xyz, u),
               mix(params.coarse[b+x].xyz, params.coarse[b+next].xyz, u), fract(t));
}

@compute @workgroup_size(64)
fn predict(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if (i >= count()) { return; }
    let reset = params.timing.w > 0.5;
    if (i == 0u && reset) { cloth.scale = vec4f(0.0001); }
    let col = (i / 2u) & 15u;
    // A half-column on the lip of a slit has no crossing spring.
    let mask = (1u << col) | (1u << ((col + (i & 1u)) & 15u));
    let live = (mask & params.grid.z) == mask;
    let rest = coarse_at(i,0u);
    let guide = coarse_at(i,144u);
    let t = f32(i/32u) / f32(params.grid.y-1u);
    let freedom = select(0.0, smoothstep(0.09,0.70,t), live);
    let span = params.timing.y;
    let pitch = span / f32(params.grid.y - 1u);
    let limit = freedom * min(0.058, 0.075*span);
    let dt = params.timing.x;
    let activity = params.timing.z;
    let old = cloth.nodes[i];
    let clear = reset || freedom == 0.0;
    let displacement = select(bounded(old.offset.xyz, limit), vec3f(0.0), clear);
    var velocity = select(bounded(old.velocity.xyz, 1.2), vec3f(0.0), clear);
    let carry = select(bounded(guide-old.guide.xyz, dt*2.2), vec3f(0.0), clear);
    let drag = 7.5 + 13.0*(1.0-activity);
    // The large-scale guides already account for gravity. A small share
    // of its work on the extra degrees of freedom lets a loose fold sag.
    let acceleration = params.down.xyz * (1.4 * freedom) - displacement * (85.0 + 95.0*(1.0-t));
    let target_move = velocity*dt*exp(-drag*dt) + acceleration*dt*dt - 0.19*carry*freedom;
    let start = guide + displacement;
    cloth.nodes[i].rest = vec4f(rest, select(0.0,1.0,live));
    cloth.nodes[i].guide = vec4f(guide, freedom);
    cloth.nodes[i].position = vec4f(start, pitch);
    cloth.nodes[i].inertia = vec4f(start + bounded(target_move, 1.5*dt), limit);
    cloth.nodes[i].offset = vec4f(displacement, 0.0);
    if (clear) {
        cloth.nodes[i].previous = vec4f(0.0);
        cloth.nodes[i].update = vec4f(0.0);
    }
}

// Closest point on a nondegenerate triangle, including edge contact.
fn segment(p: vec3f, a: vec3f, b: vec3f) -> vec3f {
    let e = b-a;
    return a + e * clamp(dot(p-a,e) / max(1e-12,dot(e,e)),0.0,1.0);
}
fn closest(p: vec3f, a: vec3f, b: vec3f, c: vec3f) -> vec3f {
    let n = cross(b-a,c-a);
    let area = dot(n,n);
    if (area > 1e-14 && dot(cross(b-a,p-a),n) >= 0.0 &&
        dot(cross(c-b,p-b),n) >= 0.0 && dot(cross(a-c,p-c),n) >= 0.0) {
        return p - n * (dot(p-a,n) / area);
    }
    var best = segment(p,a,b);
    let bc = segment(p,b,c);
    let ca = segment(p,c,a);
    if (dot(p-bc,p-bc) < dot(p-best,p-best)) { best = bc; }
    if (dot(p-ca,p-ca) < dot(p-best,p-best)) { best = ca; }
    return best;
}

fn cloth_plane(i: u32, p: vec3f, gap: f32) -> vec4f {
    let reach = 0.022 + gap;
    var r2 = reach * reach;
    var delta = vec3f(0.0);
    for (var j=0u; j<count()-32u; j++) {
        let dx = (i - j) & 31u;
        let dy = i32(i/32u) - i32(j/32u);
        if ((dx <= 2u || dx == 31u) && dy >= -1 && dy <= 2) { continue; }
        let k = (j & ~31u) | ((j+1u) & 31u);
        if (cloth.nodes[j].rest.w == 0.0 || cloth.nodes[k].rest.w == 0.0) { continue; }
        let a = cloth.nodes[j].position.xyz;
        let b = cloth.nodes[k].position.xyz;
        let c = cloth.nodes[j+32u].position.xyz;
        let d = cloth.nodes[k+32u].position.xyz;
        let lo = min(min(a,b),min(c,d));
        let hi = max(max(a,b),max(c,d));
        let box = p - clamp(p,lo,hi);
        if (dot(box,box) > r2) { continue; }
        for (var side=0u; side<2u; side++) {
            let diff = p - closest(p,a,select(b,c,side==1u),d);
            let d2 = dot(diff,diff);
            if (d2 < r2 && d2 > 1e-12) { delta = diff; r2 = d2; }
        }
    }
    if (r2 >= reach*reach) { return vec4f(0.0); }
    let normal = delta * inverseSqrt(r2);
    // Both sides can move. Share the initial overlap, and stop each
    // side at the midplane for two folds approaching each other.
    return vec4f(normal, dot(p,normal) + 0.5*(gap-sqrt(r2)));
}

@compute @workgroup_size(64)
fn contacts(@builtin(global_invocation_id) id: vec3u) {
    let i=id.x;
    if (i>=count()) { return; }
    let node=cloth.nodes[i];
    cloth.nodes[i].support = vec4f(0.0);
    cloth.nodes[i].separation = vec4f(0.0);
    if (node.guide.w == 0.0) { return; }
    let base = params.grid.x;
    let info = skin_binds[base].inverse_bind[0];
    let split = skin_binds[base].inverse_bind[1].x;
    let radial = cloth_unit(vec3f(node.rest.xy, 0.0), vec3f(1.0,0.0,0.0));
    let side = radial.x * (1.0 + split*2.0*smoothstep(0.14,0.24,-node.rest.z));
    let p = node.position.xyz;
    // Probe a short distance inside the expected contact so the constraint
    // can engage before the next iterate. Keep the rendered clearance.
    let probe = p - radial * 0.012;
    var q = probe;
    for (var k=0u; k<4u; k++) {
        let pair = skin_binds[base+37u+k].inverse_bind;
        q = cloth_contact(q,pair[0],pair[1],radial,0.0);
        q = cloth_contact(q,pair[2],pair[3],radial,0.0);
    }
    q = cloth_surface(probe,q,side,info).xyz;
    let contact = q-probe;
    let n = cloth_unit(contact,vec3f(0.0));
    if (dot(contact,contact)>1e-9 && dot(n,radial)>-0.1) {
        cloth.nodes[i].support = vec4f(n,dot(n,q));
    }
    cloth.nodes[i].separation = cloth_plane(i,p,min(0.006,0.4*node.position.w));
}

// Implicit step energy, differentiated per vertex. Use spring lengths for
// the two grain directions and diagonal shear, plus a curvature penalty.
// Stepping on a coarser proxy than the display mesh keeps lace and folds.
fn correction(plane: vec4f, p: vec3f) -> vec3f {
    return plane.xyz * max(0.0,plane.w - dot(plane.xyz,p));
}
@compute @workgroup_size(64)
fn forces(@builtin(global_invocation_id) id: vec3u) {
    let i=id.x;
    if (i>=count()) { return; }
    let node=cloth.nodes[i];
    let p=node.position.xyz;
    var g = p - node.inertia.xyz;
    if (node.guide.w>0.0) {
        let dt=params.timing.x;
        for (var k=0u;k<6u;k++) {
            let j=adjacent(i,k);
            if (j==i) { continue; }
            let edge=p-cloth.nodes[j].position.xyz;
            let rest=node.rest.xyz-cloth.nodes[j].rest.xyz;
            let l=max(length(edge),1e-6);
            let r=max(length(rest),0.003);
            let stretch=clamp(l-r,-0.35*r,0.50*r);
            let stiffness=select(1600.0,480.0,k>=4u);
            g += (dt*dt*stiffness*stretch/l)*edge;
            if (k==0u || k==2u) {
                let other=adjacent(i,k+1u);
                if (other!=i) {
                    let curv = edge + (p-cloth.nodes[other].position.xyz);
                    let flat = rest + (node.rest.xyz-cloth.nodes[other].rest.xyz);
                    g += dt*dt*280.0*bounded(curv-flat,0.35*r);
                }
            }
        }
        g += (p-node.guide.xyz) * (dt*dt*140.0);
        g -= 0.65*bounded(correction(node.support,p) + correction(node.separation,p),0.009);
    } else { g = vec3f(0.0); }
    cloth.nodes[i].gradient = vec4f(bounded(g,0.035),0.0);
}

@compute @workgroup_size(64)
fn move_node(@builtin(global_invocation_id) id: vec3u) {
    let i=id.x;
    if (i>=count()) { return; }
    let node=cloth.nodes[i];
    let p=node.position.xyz;
    let g=node.gradient.xyz;
    let dt=params.timing.x;
    let predicted = node.direction.xyz * cloth.scale.xyz;
    // Restrict extrapolation under large frame gaps, and discard uphill
    // steps under conflicting contacts. The history sees the accepted
    // displacement, including the contact truncation.
    let trust = min(0.007, 0.85*length(g) + 0.08*cloth.scale.w);
    let descend = -g/(1.0+dt*dt*8400.0);
    let learned = bounded(predicted,trust);
    var d = select(0.4*descend, mix(descend,learned,0.86), dot(g,learned)<0.0);
    var trial = p + bounded(d, min(node.position.w*0.35,0.006));
    trial += bounded(correction(node.separation,trial),0.003);
    trial += bounded(correction(node.support,trial),0.004);
    let next = node.guide.xyz + bounded(trial-node.guide.xyz,node.inertia.w);
    cloth.nodes[i].position = vec4f(next,node.position.w);
    cloth.nodes[i].previous = node.gradient;
    cloth.nodes[i].update = vec4f(next-p,0.0);
}

@compute @workgroup_size(64)
fn finish(@builtin(global_invocation_id) id: vec3u) {
    let i=id.x;
    if (i>=count()) { return; }
    let node=cloth.nodes[i];
    let p=node.position.xyz;
    let delta = p-node.guide.xyz;
    var v=(delta-node.offset.xyz)/params.timing.x;
    if (dot(node.support.xyz,node.support.xyz)>0.5 && dot(node.support.xyz,p)-node.support.w<0.0015) {
        let normal=node.support.xyz;
        v = (v - normal * min(0.0,dot(v,normal))) * exp(-12.0*params.timing.x);
    }
    // A separating contact must not launch the hem. Keep the guide's
    // own motion separate from the learned local velocity.
    let speed = 0.40 + 0.65*params.timing.z;
    cloth.nodes[i].velocity = vec4f(bounded(v,speed*node.guide.w),0.0);
    cloth.nodes[i].offset = vec4f(delta,0.0);
    fine[i+i/4u] = vec4f(delta, node.rest.w);
}
