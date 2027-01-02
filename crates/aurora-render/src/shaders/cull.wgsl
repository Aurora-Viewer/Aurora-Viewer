// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llvoavatarself.cpp,
//   newview/llvoavatarself.h, newview/pipeline.cpp, newview/pipeline.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// GPU-driven draw lists (gpu_cull.rs). The world sphere of every object is
// computed first (cs_spheres): what an avatar wears follows it, and a rigged
// mesh is enclosed as its skeleton poses it, without the scene sending new
// bounds. Every drawable face (one per draw record, table kept up to date by
// the scene) is then tested against each view of the frame and appended to
// the bins it belongs to:
//   0..3    main view: opaque, opaque two-sided, masked, masked two-sided
//   4..6    shadow cascades, casters drawn depth only (opaque faces)
//   7..9    water reflection, mirror, reflection probe face
//   10..12  shadow cascades, casters drawn with the alpha test
//   13..28  projector shadow maps (up to the configured budget)
//   29      water exclusion surfaces (no scene colour, shadow or reflection)
//   30      shadow casters of the probe being captured
//   31..34  main view again (as 0..3): the faces that show water or snow on
//           an avatar, which alone are drawn with the code for it
// Bins keep the record order (no atomics on the slots): coplanar faces drawn
// in the same pass keep the same winner from one frame to the next.
//   cs_classify: bin mask of each face, face count of each bin per workgroup;
//   cs_scan:     offset of each workgroup in each bin, bin sizes;
//   cs_scatter:  indirect draw arguments at their slot, and the occlusion's
//                phase 1 prepass list (what was visible last frame);
//   cs_occlude:  after the Hi-Z pyramid, the occlusion test of the main bins
//                (instance_count 0 when hidden) and the phase 2 prepass list.
// The prepass lists are depth only: their order does not matter, they are
// appended with atomics and hold only the draws to make.
// The tests mirror Scene::build_lists (CPU path) and `gpu_cull::face_bins`.
// The Hi-Z sphere test (hiz_test.wgsl) is prepended to this module.

// Bins counted: those drawn, each with its region of arguments, then the
// kept cascades' (BIN_KEPT), which only count.
const BINS: u32 = 41u;
const DRAWN_BINS: u32 = 35u;
const BIN_WATER_EXCLUSION: u32 = 29u;
const BIN_PROBE_SHADOW: u32 = 30u;
// Radius of the smallest caster of that map (m, probes.rs).
const PROBE_CASTER_MIN: f32 = 0.0625;
const MAIN_BINS: u32 = 4u;
const BIN_SHADOW: u32 = 4u;
const BIN_REFL_WATER: u32 = 7u;
const BIN_REFL_MIRROR: u32 = 8u;
const BIN_PROBE: u32 = 9u;
const BIN_SHADOW_ALPHA: u32 = 10u;
const BIN_SPOT: u32 = 13u;
// the main bins of the faces with water or snow on them: in the masks, their
// main bin with MASK_WEATHER beside it (`in_bin`)
const BIN_WEATHER: u32 = 31u;
const MASK_WEATHER: u32 = 0x80000000u;
// What a kept cascade draws again into its layer (held_cascades.rs): the
// still casters of its bin that touch a part of the layer to make again.
// They come first in the region of that bin, before what moves, and these
// bins only count them (depth only, then alpha tested): in `counts` from
// COUNT_KEPT.
const BIN_KEPT: u32 = 35u;
const BIN_KEPT_ALPHA: u32 = 38u;
const COUNT_KEPT: u32 = 68u;
// Parts of its layer a cascade makes again in a frame (CullFrame.kept_rects).
const KEPT_RECTS: u32 = 8u;
// Casters drawn as what moves for having just changed (CullFrame.unsettled).
const UNSETTLED: u32 = 64u;
// Still casters that keep changing where they stand (CullFrame.restless).
const RESTLESS: u32 = 64u;
// argument regions after the bins: occlusion phase 1 and phase 2 prepass
// lists of each main bin (own counts)
const REGION_PRE1: u32 = 35u;
const REGION_PRE2: u32 = 39u;

// counts: bin sizes, then statistics
const COUNT_VISIBLE: u32 = 35u;
const COUNT_TRIANGLES: u32 = 36u;
const COUNT_HIDDEN: u32 = 37u;
const COUNT_PRE1: u32 = 38u;
const COUNT_PRE2: u32 = 42u;
const COUNT_CLAMPED: u32 = 55u;
// profile (F_SHADOW_STATS): triangles drawn into the probe capture
const COUNT_PROBE_TRIS: u32 = 56u;
// triangles of the main draws the occlusion hides
const COUNT_HIDDEN_TRIS: u32 = 63u;
// triangles of the main draws of BIN_WEATHER, those hidden taken off
const COUNT_WEATHER_TRIS: u32 = 64u;
// profile (F_SHADOW_STATS), per cascade: triangles of its casters, then its
// rigged casters (avatars and rigged meshes), then their triangles
const COUNT_SHADOW: u32 = 46u;
const SHADOW_STATS: u32 = 9u;

// planes of a cascade's caster volume (CullFrame.shadow_planes)
const SHADOW_PLANES: u32 = 12u;
// texels of a cascade kept between a caster it leaves to the cascade before
// and the edge of that cascade's square (shadow_cull::MERGE_TEXELS)
const MERGE_TEXELS: f32 = 2.0;

// CullFace.bits
const PASS_BITS: u32 = 7u;
const PASS_HIDDEN: u32 = 0u;
const PASS_OPAQUE: u32 = 1u;
const PASS_OPAQUE_2S: u32 = 2u;
const PASS_MASK_2S: u32 = 4u;
const PASS_BLEND: u32 = 5u;
const PASS_WATER_EXCLUSION: u32 = 6u;
const FACE_FIRST: u32 = 8u;

// CullObject.avatar when this is neither an avatar nor worn.
const NO_OBJECT: u32 = 0xffffffffu;

// CullObject.flags
const OBJ_ACTIVE: u32 = 1u;
const OBJ_AVATAR: u32 = 2u;
const OBJ_RIGGED: u32 = 4u;
const OBJ_HUD: u32 = 8u;
const OBJ_NO_PROBE: u32 = 16u;
const OBJ_POSED: u32 = 32u;
const OBJ_FIRST_PERSON_HIDDEN: u32 = 64u;
const OBJ_HIDDEN: u32 = 128u;
// physical (moves on its own): not in the rain's shelter map
const OBJ_PHYSICAL: u32 = 256u;
// left out of the photo's picture only (snapshot::isolate::View::Unseen):
// out of the main view, still casting and in the reflections (#2316)
const OBJ_UNSEEN: u32 = 512u;
// its bounds hold every vertex drawn
const OBJ_BOUNDED: u32 = 1024u;
const FACE_FIRST_PERSON_HIDDEN: u32 = 16u;
// a masked or blended face whose texture animation moves what its shadow
// lets through (`stands_still`)
const FACE_ANIMATED: u32 = 64u;

// a skeleton's own anchor, from the first joint of its palette (common.wgsl)
const SKELETON_ANCHOR: u32 = 208u;
// a posed sphere beyond these comes from a palette that is not a pose
const POSED_RADIUS_MAX: f32 = 64.0;
const POSED_COORD_MAX: f32 = 1.0e6;

// CullObject.state (avatars)
const AV_FULL: u32 = 1u;
const AV_TOO_COMPLEX: u32 = 2u;
const AV_LOADING: u32 = 4u;

// CullFrame.sizes.w
const F_SHADOWS: u32 = 1u;
const F_REFLECTIONS: u32 = 2u;
const F_WATER: u32 = 4u;
const F_MIRROR: u32 = 8u;
const F_PROBE: u32 = 16u;
const F_OCCLUSION: u32 = 32u;
const F_SHADOW_STATS: u32 = 64u;
// every caster drawn with the alpha test (AURORA_SHADOW_LEGACY)
const F_SHADOW_ALPHA_ALL: u32 = 128u;
// the shadow map of the probe being captured is drawn this frame
const F_PROBE_SHADOW: u32 = 256u;
// one-sided faces cast from their lit side only (shadow_cull::path::SIDES)
const F_SHADOW_SIDES: u32 = 512u;
// projector shadow map k is drawn
const F_SPOT: u32 = 65536u;
const F_WATER_AIR: u32 = 1024u;
// blended faces that are not rigged cast too (off: AURORA_BLEND_SHADOWS=0)
const F_BLEND_CASTS: u32 = 2048u;
const F_FIRST_PERSON: u32 = 4096u;
const F_SHOW_SELF: u32 = 8192u;
// projector map groups.w is the rain's shelter map: what moves is left out
// of it
const F_SPOT_SHELTER: u32 = 16384u;

struct CullFace {
    index_count: u32,
    first_index: u32,
    base_vertex: i32,
    object: u32,
    bits: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
}

struct CullObject {
    // bounding sphere (avatars: their posed body), in the world or in the
    // space of `anchor`
    sphere: vec4<f32>,
    flags: u32,
    // avatar whose state applies (itself, or the wearer), or none
    avatar: u32,
    state: u32,
    // worn object placed by the GPU: index + 1 of its anchor matrix in
    // `palettes` (0: none); a posed object's is its skeleton's
    anchor: u32,
    // posed objects: joint boxes of the geometry, skin bindings of the mesh
    // (`binds` of an avatar: the first entry of its palette, plus one)
    boxes: u32,
    box_count: u32,
    binds: u32,
    // just arrived: how much of it is still to come (EDGE_GONE: none shown)
    arrive: u32,
}

// bind-space box of the vertices a mesh joint influences
struct JointBox {
    min: vec3<f32>,
    joint: u32,
    max: vec3<f32>,
    _p: u32,
}

struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
}

struct CullFrame {
    // main view (6th plane accepts all: reverse-Z infinite projection)
    planes: array<vec4<f32>, 6>,
    water: array<vec4<f32>, 6>,
    water_air: array<vec4<f32>, 6>,
    mirror: array<vec4<f32>, 6>,
    probe: array<vec4<f32>, 6>,
    // xyz the probe capture's origin, w how far it draws objects
    probe_eye: vec4<f32>,
    // frustums of the projector shadow maps
    spots: array<vec4<f32>, 96>,
    cascades: array<mat4x4<f32>, 3>,
    // shadow map of the probe being captured (F_PROBE_SHADOW)
    probe_shadow: mat4x4<f32>,
    // per cascade, SHADOW_PLANES planes (inside: positive) around what can
    // cast a shadow the main view samples in that cascade
    // (gpu_cull::caster_planes)
    shadow_planes: array<vec4<f32>, 36>,
    // xyz camera, w draw distance
    eye: vec4<f32>,
    // x shadow distance, y reflection distance,
    // z pixel scale (screen height / tan(fov / 2)),
    // w side of a cascade in texels when a cascade takes its opaque casters
    // from the map of the cascade before (0: each draws its own)
    dist: vec4<f32>,
    // x faces, y objects, z slots per bin, w flags
    sizes: vec4<u32>,
    // x classify workgroups, y first-person avatar + 1, z index buffer length,
    // w the projector map of the rain's shelter (F_SPOT_SHELTER)
    groups: vec4<u32>,
    // the fade at the draw distance (edge_fade): x how far inside it an object
    // starts to go (m; 0: none fades), y how much of one this frame adds or
    // takes (of EDGE_GONE); z: some avatar is marked with water or snow
    // (`weathered`)
    edge: vec4<f32>,
    // Inward normals of the widened camera frustum's side planes.
    shadow_cone: array<vec4<f32>, 4>,
    // Minimum receiver distances for cascades 1 and 2 (zero disables
    // the extra rejection), then their lookup margins in metres.
    shadow_reach: vec4<f32>,
    // the projectors' kept shadow maps (held_projectors.rs), a bit per map:
    // x those that take only what stands still this frame, y those that take
    // only the rest; z: 1 while the maps can be kept; w: how many of
    // `restless` count
    held: vec4<u32>,
    // the sun's kept cascades (held_cascades.rs): x a bit per cascade whose
    // layer holds its still casters this frame, y how many of `unsettled`
    // count
    kept: vec4<u32>,
    // per cascade: xyz the way the light goes, as its layer was made
    kept_light: array<vec4<f32>, 3>,
    // per cascade: xyz the eye its layer was made for, w how far from it the
    // eye may be by now (`kept_near`)
    kept_eye: array<vec4<f32>, 3>,
    // per cascade, what its layer was made with: x how far a caster may be,
    // y the pixel scale (`dist.z`), z how far along the light from that eye
    // its depths reach
    kept_rule: array<vec4<f32>, 3>,
    // per cascade, KEPT_RECTS parts of its layer to make again, in its clip
    // space (x0, y0, x1, y1; x0 > x1: none)
    kept_rects: array<vec4<f32>, 24>,
    // per cascade, how its layer is being made, a share of its still
    // casters a frame (kept_share): x the share drawn into it this frame
    // (0xffffffff: none), y how many shares there are, z how many it holds
    // after this frame; a caster of a later share is drawn by the rules of
    // a frame without layers
    // w: 1 while the layer of the cascade serves as it stands and another
    // is made beside it (`kept_beside`), which takes its place once it holds
    // every share: x is then the share drawn into that one, and kept_rects
    // are the parts the serving layer no longer holds, whose casters are
    // drawn by the rules of a frame without layers
    kept_share: array<vec4<u32>, 3>,
    // the matrix of the layer made beside (one at a time)
    kept_beside: mat4x4<f32>,
    // kept_light, kept_eye and kept_rule of the layer made beside
    kept_beside_near: array<vec4<f32>, 3>,
    // the spheres (`CullObject.sphere`) of the still casters that changed a
    // moment ago: no layer holds them yet
    unsettled: array<vec4<f32>, 64>,
    // the spheres of the still casters that keep changing where they stand
    // (held_projectors.rs `Restless`): binned with what moves in a
    // projector's map
    restless: array<vec4<f32>, 64>,
}

struct OcclParams {
    view_proj: mat4x4<f32>,
    screen: vec2<f32>,
    levels: u32,
    count: u32,
}

@group(0) @binding(0) var<uniform> frame: CullFrame;
@group(0) @binding(1) var<storage, read> faces: array<CullFace>;
@group(0) @binding(2) var<storage, read> objects: array<CullObject>;
// visible last frame, by record (occlusion.rs)
@group(0) @binding(3) var<storage, read_write> visibility: array<u32>;
// x: the bins of each face, y: its fade at the draw distance, kept from frame
// to frame (edge_fade) and read by the fragment shaders (object.wgsl
// edge_fades)
@group(0) @binding(4) var<storage, read_write> masks: array<vec2<u32>>;
// per workgroup and bin: face count, then (after cs_scan) offset
@group(0) @binding(5) var<storage, read_write> group_data: array<u32>;
@group(0) @binding(6) var<storage, read_write> counts: array<atomic<u32>, 74>;
// DrawIndexedIndirect: index_count, instance_count, first_index, base_vertex, first_instance
@group(0) @binding(7) var<storage, read_write> args: array<u32>;
@group(0) @binding(8) var<uniform> occl: OcclParams;
@group(0) @binding(9) var hiz: texture_2d<f32>;
// joint palettes, with the anchors of what the skeletons wear
@group(0) @binding(10) var<storage, read> palettes: array<mat4x4<f32>>;
@group(0) @binding(11) var<storage, read> skin_binds: array<SkinBind>;
@group(0) @binding(12) var<storage, read> joint_boxes: array<JointBox>;
// world sphere of each object this frame, its radius negative on one that
// shows water or snow (cs_spheres)
@group(0) @binding(13) var<storage, read_write> spheres: array<vec4<f32>>;
// the avatars' wet memory (common.wgsl AvatarData.wet)
@group(0) @binding(14) var<storage, read> wet_memory: array<vec4<u32>>;

// World bounding sphere of an object (kept line for line with
// CullObject::world_sphere). A worn object's follows its anchor (a rigid
// matrix: the radius is kept). A posed object's encloses its joint boxes as
// its skeleton poses them, or is the anchored sphere when that gives
// nothing sane.
fn world_sphere(o: CullObject) -> vec4<f32> {
    if (o.anchor == 0u || o.anchor > arrayLength(&palettes)) {
        return o.sphere;
    }
    let anchor = palettes[o.anchor - 1u];
    let rest = vec4<f32>((anchor * vec4<f32>(o.sphere.xyz, 1.0)).xyz, o.sphere.w);
    if ((o.flags & OBJ_POSED) == 0u || o.anchor - 1u < SKELETON_ANCHOR || o.box_count == 0u) {
        return rest;
    }
    let base = o.anchor - 1u - SKELETON_ANCHOR;
    var lo = vec3<f32>(3.4e38);
    var hi = vec3<f32>(-3.4e38);
    var sane = true;
    for (var k = 0u; k < o.box_count; k++) {
        if (o.boxes + k >= arrayLength(&joint_boxes)) {
            return rest;
        }
        let b = joint_boxes[o.boxes + k];
        if (o.binds + b.joint >= arrayLength(&skin_binds)) {
            return rest;
        }
        let bind = skin_binds[o.binds + b.joint];
        if (base + bind.joint.x >= arrayLength(&palettes)) {
            return rest;
        }
        let m = anchor * palettes[base + bind.joint.x] * bind.inverse_bind;
        for (var corner = 0u; corner < 8u; corner++) {
            let local = vec3<f32>(
                select(b.min.x, b.max.x, (corner & 1u) != 0u),
                select(b.min.y, b.max.y, (corner & 2u) != 0u),
                select(b.min.z, b.max.z, (corner & 4u) != 0u),
            );
            let p = (m * vec4<f32>(local, 1.0)).xyz;
            // (a NaN fails the comparison)
            sane = sane && all(abs(p) < vec3<f32>(POSED_COORD_MAX));
            lo = min(lo, p);
            hi = max(hi, p);
        }
    }
    if (!sane) {
        return rest;
    }
    let center = (lo + hi) * 0.5;
    let radius = max(length((hi - lo) * 0.5), 0.05);
    if (radius < POSED_RADIUS_MAX && distance(center, rest.xyz) < POSED_RADIUS_MAX) {
        return vec4<f32>(center, radius);
    }
    return rest;
}

// ---- which objects show water or snow (enhanced water's wet avatars, Aurora
// Weather's snow on them): the others are drawn without the code for either.
// Said by the sign of the object's radius in `spheres`, which every reader
// takes the size of (`sphere_of`). Kept in step with object.wgsl
// (avatar_water, avatar_wet_joint, avatar_wet_memory, avatar_wet_on,
// avatar_snowed) and gpu_cull.rs (`weathered`). It may only err by keeping an
// object that shows none.
const WEATHER_SIGN: u32 = 0x80000000u;
const PALETTE_STRIDE: u32 = 277u;
const AVATAR_SNOW: u32 = 260u;
const AVATAR_WATER: u32 = 276u;
const AVATAR_SNOW_MARK: f32 = -2.0;
const AVATAR_WET_JOINTS: u32 = 256u;
// What a vertex may stand below its object's bounds (m): a moving mouth, the
// place's rounding far from the origin. Then the same for an avatar's own
// body, whose sphere the scene measures itself, a pose behind.
const WATER_MARGIN: f32 = 0.05;
const BODY_MARGIN: f32 = 0.25;

// The lowest point of a sphere is above the water line `line` and its ramp
// (object.wgsl avatar_wet_on; a value that is no number is not).
fn above_water(line: vec4<f32>, c: vec3<f32>, r: f32) -> bool {
    let low = c.z - line.x - dot(line.yz, c.xy) - r * sqrt(1.0 + dot(line.yz, line.yz));
    return low > line.w + WATER_MARGIN;
}

// A wet joint's memory `d` holds water between `lo` and `hi`, metres along its
// cells from the joint. A cell more on either side than the shader reads.
fn cells_wet(d: vec4<u32>, lo: f32, hi: f32) -> bool {
    if (!(abs(lo) < POSED_COORD_MAX && abs(hi) < POSED_COORD_MAX)) {
        return true;
    }
    let reach = max(unpack2x16snorm(d.w).y * 2.0, 0.05);
    let first = floor(clamp(lo / (2.0 * reach) + 0.5, 0.0, 1.0) * 8.0 - 0.5) - 1.0;
    let last = floor(clamp(hi / (2.0 * reach) + 0.5, 0.0, 1.0) * 8.0 - 0.5) + 2.0;
    for (var i = u32(clamp(first, 0.0, 7.0)); i <= u32(clamp(last, 0.0, 7.0)); i++) {
        if (((select(d.x, d.y, i >= 4u) >> ((i & 3u) * 8u)) & 0xffu) != 0u) {
            return true;
        }
    }
    return false;
}

// The way a wet joint's cells lie in the skeleton's frame.
fn cells_along(d: vec4<u32>, linear: mat3x3<f32>) -> vec3<f32> {
    let along = linear * vec3<f32>(unpack2x16snorm(d.z), unpack2x16snorm(d.w).x);
    return along / max(length(along), 1e-6);
}

fn wet_joint(block: u32, joint: u32) -> vec4<u32> {
    let i = block * AVATAR_WET_JOINTS + min(joint, AVATAR_WET_JOINTS - 1u);
    if (i >= arrayLength(&wet_memory)) {
        return vec4<u32>(0u);
    }
    return wet_memory[i];
}

fn mat3_of(m: mat4x4<f32>) -> mat3x3<f32> {
    return mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz);
}

// A rigged mesh posed from its joint boxes: every vertex is a mean of points
// of the boxes of its joints, so none is below the lowest corner.
fn posed_wet(o: CullObject, first: u32, line: vec4<f32>, block: u32) -> bool {
    let anchor = palettes[o.anchor - 1u];
    for (var k = 0u; k < o.box_count; k++) {
        if (o.boxes + k >= arrayLength(&joint_boxes)) {
            return true;
        }
        let b = joint_boxes[o.boxes + k];
        if (o.binds + b.joint >= arrayLength(&skin_binds)) {
            return true;
        }
        let bind = skin_binds[o.binds + b.joint];
        if (first + bind.joint.x >= arrayLength(&palettes)) {
            return true;
        }
        let joint = palettes[first + bind.joint.x];
        let linear = mat3_of(joint);
        var memory = vec4<u32>(0u);
        if (block > 0u) {
            memory = wet_joint(block - 1u, bind.joint.x);
        }
        let along = cells_along(memory, linear);
        var lo = 3.4e38;
        var hi = -3.4e38;
        for (var corner = 0u; corner < 8u; corner++) {
            let at = bind.inverse_bind * vec4<f32>(
                select(b.min.x, b.max.x, (corner & 1u) != 0u),
                select(b.min.y, b.max.y, (corner & 2u) != 0u),
                select(b.min.z, b.max.z, (corner & 4u) != 0u),
                1.0,
            );
            if (line.w > 0.0 && !above_water(line, (anchor * (joint * at)).xyz, 0.0)) {
                return true;
            }
            let d = dot(linear * at.xyz, along);
            if (!(abs(d) < POSED_COORD_MAX)) {
                return true;
            }
            lo = min(lo, d);
            hi = max(hi, d);
        }
        if ((memory.x | memory.y) != 0u && cells_wet(memory, lo, hi)) {
            return true;
        }
    }
    return false;
}

fn weathered(o: CullObject) -> bool {
    // (edge.z: 0, no skeleton of the scene is marked; 2, all of them taken
    // as if they were, to compare)
    if (frame.edge.z == 0.0) {
        return false;
    }
    if (frame.edge.z > 1.5) {
        return true;
    }
    let body = (o.flags & OBJ_AVATAR) != 0u;
    let rigged = (o.flags & OBJ_RIGGED) != 0u;
    if (o.anchor == 0u && !body && !rigged) {
        return false;
    }
    // an entry of its skeleton's palette, plus one: its anchor, or, for an
    // avatar's own body, the first (CullObject.binds)
    let entry = select(o.anchor, o.binds, body);
    let size = arrayLength(&palettes);
    if (entry == 0u || entry > size) {
        return true;
    }
    let first = (entry - 1u) - (entry - 1u) % PALETTE_STRIDE;
    if (first + AVATAR_WATER >= size) {
        return true;
    }
    let snow = palettes[first + AVATAR_SNOW];
    if (snow[3][3] == AVATAR_SNOW_MARK && snow[0][3] > 0.0) {
        return true;
    }
    let water = palettes[first + AVATAR_WATER];
    if (water[3][3] != AVATAR_SNOW_MARK) {
        return false;
    }
    let line = water[1];
    let block = u32(max(water[2].x, 0.0) + 0.5);
    if (body) {
        if (line.w > 0.0 && !above_water(line, o.sphere.xyz, o.sphere.w + BODY_MARGIN)) {
            return true;
        }
        if (block > 0u) {
            for (var j = 0u; j < AVATAR_WET_JOINTS; j++) {
                let d = wet_joint(block - 1u, j);
                if ((d.x | d.y) != 0u) {
                    return true;
                }
            }
        }
        return false;
    }
    if (rigged) {
        // (without boxes, nothing says where its vertices are)
        if ((o.flags & OBJ_POSED) == 0u || o.box_count == 0u) {
            return line.w > 0.0 || block > 0u;
        }
        return posed_wet(o, first, line, block);
    }
    if ((o.flags & OBJ_BOUNDED) == 0u) {
        return line.w > 0.0 || block > 0u;
    }
    let point = palettes[o.anchor - 1u];
    if (line.w > 0.0 && !above_water(line, (point * vec4<f32>(o.sphere.xyz, 1.0)).xyz, o.sphere.w)) {
        return true;
    }
    if (block > 0u) {
        let d = wet_joint(block - 1u, (o.anchor - 1u) % PALETTE_STRIDE);
        if ((d.x | d.y) != 0u) {
            let linear = mat3_of(point);
            let along = cells_along(d, linear);
            let at = dot(linear * o.sphere.xyz, along);
            let r = length(transpose(linear) * along) * o.sphere.w + WATER_MARGIN;
            return cells_wet(d, at - r, at + r);
        }
    }
    return false;
}

fn sphere_of(i: u32) -> vec4<f32> {
    let s = spheres[i];
    return vec4<f32>(s.xyz, abs(s.w));
}

fn shows_weather(i: u32) -> bool {
    return (bitcast<u32>(spheres[i].w) & WEATHER_SIGN) != 0u;
}

@compute @workgroup_size(64)
fn cs_spheres(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i < frame.sizes.y && i < arrayLength(&spheres)) {
        let o = objects[i];
        var s = world_sphere(o);
        if ((o.flags & OBJ_ACTIVE) != 0u && weathered(o)) {
            s.w = bitcast<f32>(bitcast<u32>(s.w) | WEATHER_SIGN);
        }
        spheres[i] = s;
    }
}

fn sphere_in(planes: array<vec4<f32>, 6>, c: vec3<f32>, r: f32) -> bool {
    var p = planes;
    for (var k = 0u; k < 6u; k++) {
        if (dot(p[k].xyz, c) + p[k].w < -r) {
            return false;
        }
    }
    return true;
}

// Sphere against the frustum of projector shadow map `k`.
fn spot_in(k: u32, c: vec3<f32>, r: f32) -> bool {
    for (var j = 0u; j < 6u; j++) {
        let p = frame.spots[k * 6u + j];
        if (dot(p.xyz, c) + p.w < -r) {
            return false;
        }
    }
    return true;
}

// Renderer cascade test: orthographic, radius in clip units (`cascade_scale`:
// the first column of the matrix is that long only under a light with no
// part along the world's x, and shorter otherwise, which left out of a
// cascade what reached into it from its sides).
fn in_cascade(m: mat4x4<f32>, c: vec3<f32>, r: f32) -> bool {
    let p = m * vec4<f32>(c, 1.0);
    let rr = r * cascade_scale(m);
    return !(p.x + rr < -1.0 || p.x - rr > 1.0 || p.y + rr < -1.0 || p.y - rr > 1.0 || p.z - rr > 1.0);
}

// A caster outside one of the cascade's planes casts no shadow that the main
// view samples in it (gpu_cull::casts_into).
fn casts_into(k: u32, c: vec3<f32>, r: f32) -> bool {
    for (var j = 0u; j < SHADOW_PLANES; j++) {
        let p = frame.shadow_planes[k * SHADOW_PLANES + j];
        if (dot(p.xyz, c) + p.w < -r) {
            return false;
        }
    }
    return true;
}

// The caster planes start each slice at the depth of its nearest corner.
// In the middle of the view a pixel must be farther away to read that map.
// All possible receivers are within R of the light line through the sphere
// centre, accounting for the filter and the normal offset. In the plane
// perpendicular to the light, a receiver is within R of 'closest'. Its
// distance along the light must make up the rest of the split distance.
// Test both ends of the infinite line, independent of the depth bias.
fn misses_receivers(k: u32, c: vec3<f32>, r: f32, depth_only: bool) -> bool {
    // A coarser map may also read this map's opaque depths (shadow_merge).
    if (k == 0u || (k == 1u && depth_only && frame.dist.w > 0.0)) {
        return false;
    }
    let radius = r + frame.shadow_reach[k + 1u];
    let reach = frame.shadow_reach[k - 1u];
    if (reach <= radius) {
        return false;
    }
    let m = frame.cascades[k];
    let axis = normalize(vec3<f32>(m[0].z, m[1].z, m[2].z));
    let v = c - frame.eye.xyz;
    let closest = v - axis * dot(v, axis);
    let across = length(closest) + radius;
    let span2 = reach * reach - across * across;
    if (span2 <= 0.0) {
        return false;
    }
    let span = sqrt(span2);
    var before = false;
    var after = false;
    for (var j = 0u; j < 4u; j++) {
        let n = frame.shadow_cone[j].xyz;
        let slope = dot(n, axis);
        // Even the edge of the disk at the endpoint is outside a side
        // plane and moving farther out: that half-cylinder misses the view.
        if (dot(n, closest) + radius * length(n - axis * slope) < abs(slope) * span) {
            before = before || slope > 0.0001;
            after = after || slope < -0.0001;
        }
    }
    return before && after;
}

// Scale of a cascade: clip units per metre across the light (orthographic:
// the first row of its matrix is the light's right axis over its half extent).
fn cascade_scale(m: mat4x4<f32>) -> f32 {
    return length(vec3<f32>(m[0].x, m[1].x, m[2].x));
}

// Cascade `k` need not draw the opaque caster: the cascade before holds it,
// inside its square, and its map fills that part of `k`
// (shadow_cull::merged_from_finer, kept line for line).
fn merged_from_finer(k: u32, c: vec3<f32>, r: f32) -> bool {
    if (frame.dist.w <= 0.0 || k == 0u) {
        return false;
    }
    let fine = frame.cascades[k - 1u];
    if (!in_cascade(fine, c, r) || !casts_into(k - 1u, c, r)) {
        return false;
    }
    let reach = r + MERGE_TEXELS * (2.0 / (cascade_scale(frame.cascades[k]) * frame.dist.w));
    let q = fine * vec4<f32>(c, 1.0);
    let rho = reach * cascade_scale(fine);
    return abs(q.x) + rho <= 1.0 && abs(q.y) + rho <= 1.0;
}

// Where `counts` holds the count of bin `b`.
fn count_of(b: u32) -> u32 {
    return select(b, COUNT_KEPT + b - BIN_KEPT, b >= BIN_KEPT);
}

// The bin that counts the kept casters of a cascade's bin `b`.
fn kept_bin(b: u32) -> u32 {
    return select(BIN_KEPT + b - BIN_SHADOW, BIN_KEPT_ALPHA + b - BIN_SHADOW_ALPHA, b >= BIN_SHADOW_ALPHA);
}

// Bin `b` holds a face of mask `m`; `kept`: the cascades whose layer takes it
// this frame (`face_kept`).
fn in_bin(m: u32, kept: u32, b: u32) -> bool {
    if (b >= BIN_KEPT) {
        let alpha = b >= BIN_KEPT_ALPHA;
        let k = b - select(BIN_KEPT, BIN_KEPT_ALPHA, alpha);
        return ((m >> (select(BIN_SHADOW, BIN_SHADOW_ALPHA, alpha) + k)) & (kept >> k) & 1u) != 0u;
    }
    let weather = (m & MASK_WEATHER) != 0u;
    if (b >= BIN_WEATHER) {
        return weather && ((m >> (b - BIN_WEATHER)) & 1u) != 0u;
    }
    return ((m >> b) & 1u) != 0u && !(weather && b < MAIN_BINS);
}

var<workgroup> wg_bins: array<atomic<u32>, BINS>;
// faces seen, their triangles, the probe capture's triangles
var<workgroup> wg_stats: array<atomic<u32>, 4>;
var<workgroup> wg_shadow: array<atomic<u32>, SHADOW_STATS>;

// The face's index range fits in the index buffer (frame.groups.z). A face
// past it is drawn with no index (write_args), counted once per frame in
// COUNT_CLAMPED (cs_classify) and left out of the triangle statistics.
fn index_range_fits(f: CullFace) -> bool {
    let index_limit = frame.groups.z;
    return f.first_index <= index_limit && f.index_count <= index_limit - f.first_index;
}

// The fade of an object at the draw distance, a face at a time: how much of
// it is gone (0 to EDGE_GONE), whether it is on its way in (EDGE_IN) and
// whether the face is blended (EDGE_BLEND: it thins out, the others are
// dithered). From `was`, the last frame's (kept line for line with
// `gpu_cull::edge_fade`). `reach`: how far its sphere's nearest point is. It
// comes in a little nearer than it goes, so that one at the edge does neither
// again and again; once it has come or gone nothing of the fade is left.
const EDGE_GONE: u32 = 0xffffu;
const EDGE_BLEND: u32 = 0x10000u;
const EDGE_IN: u32 = 0x20000u;
// The high bits: the face's object, low bits of its index (`edge_kept`).
const EDGE_TAG_SHIFT: u32 = 18u;
const EDGE_TAG_MASK: u32 = 0x3fffu;

// Last frame's fade of face `i`, if it was this object's: a record freed and
// handed to another face before a cull ran in between (`RecordStore::alloc`
// takes the last freed first) would else come in or go as the old one did.
fn edge_kept(kept: u32, object: u32) -> u32 {
    return select(0u, kept, (kept >> EDGE_TAG_SHIFT) == (object & EDGE_TAG_MASK));
}

fn edge_fade(was: u32, reach: f32) -> u32 {
    let out_at = frame.eye.w - frame.edge.x;
    // nothing known of it (just made, or the fade just turned on): as it
    // would be by now, without a fade
    if ((was & (EDGE_GONE | EDGE_IN)) == 0u) {
        return select(EDGE_GONE, EDGE_IN, reach <= out_at);
    }
    let inside = reach <= select(out_at - frame.edge.x, out_at, (was & EDGE_IN) != 0u);
    let gone = was & EDGE_GONE;
    let step = u32(frame.edge.y);
    if (inside) {
        return (gone - min(gone, step)) | EDGE_IN;
    }
    return min(gone + step, EDGE_GONE);
}

// What `face_mask` found besides the bins: the face's fade, and the cascades
// whose layer takes it this frame (a bit each).
var<private> face_edge: u32 = 0u;
var<private> face_kept: u32 = 0u;

// Whether a caster is one a kept projector map holds from frame to frame
// (gpu_cull.rs `stands_still`): it keeps its shape and its place until its
// entry changes. `bits`: its face's; `n`: how many objects there are.
fn stands_still(o: CullObject, bits: u32, n: u32) -> bool {
    return (o.flags & (OBJ_AVATAR | OBJ_RIGGED | OBJ_PHYSICAL | OBJ_POSED | OBJ_BOUNDED)) == OBJ_BOUNDED
        && o.avatar >= n && o.anchor == 0u && (bits & FACE_ANIMATED) == 0u;
}

// Whether a projector's map takes `o` with what moves although it stands
// still: it keeps changing where it stands (gpu_cull.rs `face_bins`).
fn restless(o: CullObject) -> bool {
    for (var j = 0u; j < min(frame.held.w, RESTLESS); j++) {
        if (all(frame.restless[j] == o.sphere)) {
            return true;
        }
    }
    return false;
}

// Whether a caster is of those the sun's kept layers hold from frame to
// frame (gpu_cull.rs `kept_kind`, kept line for line): one that stands still,
// has come in, casts, and did not change a moment ago.
fn kept_kind(o: CullObject, f: CullFace) -> bool {
    if (!stands_still(o, f.bits, frame.sizes.y) || o.arrive >= EDGE_GONE) {
        return false;
    }
    if ((f.bits & PASS_BITS) == PASS_BLEND && (frame.sizes.w & F_BLEND_CASTS) == 0u) {
        return false;
    }
    for (var j = 0u; j < min(frame.kept.y, UNSETTLED); j++) {
        if (all(frame.unsettled[j] == o.sphere)) {
            return false;
        }
    }
    return true;
}

// Whether the layer of cascade `k` holds such a caster (gpu_cull.rs
// `kept_near`, kept line for line): near enough the eye the layer was made
// for to cast and to be large from wherever the eye has gone since, and
// within the depths of the layer. held_cascades.rs keeps `kept_rule` within
// this frame's shadow distance, fade and pixel scale, so that a kept caster
// is one the rules of a caster drawn every frame take. The layer outlives
// the view's turns: the planes of what the view samples and the merge from
// the finer cascade are not asked.
fn kept_near(k: u32, c: vec3<f32>, r: f32) -> bool {
    if (((frame.kept.x >> k) & 1u) == 0u) {
        return false;
    }
    return kept_near_of(frame.kept_eye[k], frame.kept_rule[k], frame.kept_light[k].xyz, c, r);
}

fn kept_near_of(eye: vec4<f32>, rule: vec4<f32>, light: vec3<f32>, c: vec3<f32>, r: f32) -> bool {
    let away = c - eye.xyz;
    let far = length(away) + eye.w;
    return far - r < rule.x && r * rule.y / max(far, 0.1) >= 1.5 && abs(dot(away, light)) + r <= rule.z;
}

// Whether a kept caster whose own sphere is `own` is drawn this frame into
// the layer made beside the one that serves cascade `k` (gpu_cull.rs
// `kept_beside`, kept line for line): of the share drawn into it, and of
// those that layer holds.
fn kept_beside(k: u32, own: vec4<f32>, c: vec3<f32>, r: f32) -> bool {
    let making = frame.kept_share[k];
    if (making.w == 0u || kept_share(own, making.y) != making.x) {
        return false;
    }
    let near = frame.kept_beside_near;
    return kept_near_of(near[1], near[2], near[0].xyz, c, r) && in_cascade(frame.kept_beside, c, r);
}

// The kept caster touches a part of the layer of cascade `k` to make again.
fn in_kept_rects(k: u32, c: vec3<f32>, r: f32) -> bool {
    let m = frame.cascades[k];
    let p = m * vec4<f32>(c, 1.0);
    let rr = r * cascade_scale(m);
    for (var j = 0u; j < KEPT_RECTS; j++) {
        let rect = frame.kept_rects[k * KEPT_RECTS + j];
        if (p.x + rr >= rect.x && p.x - rr <= rect.z && p.y + rr >= rect.y && p.y - rr <= rect.w) {
            return true;
        }
    }
    return false;
}

// The share of a layer's still casters one stands in, of `shares`, by the
// bits of its sphere, which it keeps while it stands (gpu_cull.rs
// `kept_share`, kept line for line): a layer is made a share a frame.
fn kept_share(sphere: vec4<f32>, shares: u32) -> u32 {
    let b = bitcast<vec4<u32>>(sphere);
    var h = (b.x * 0x9E3779B1u) ^ (b.y * 0x85EBCA77u) ^ (b.z * 0xC2B2AE3Du) ^ (b.w * 0x27D4EB2Fu);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    return h % max(shares, 1u);
}

// `face_kept` of a face whose bins are `m`, for the passes after the one that
// found it: a kept caster in a cascade's bin is drawn into its layer where
// it touches a part made again, or with its share of a layer being made (it
// may be there for a share the layer does not hold yet instead, and is then
// drawn as the rest).
fn kept_of(i: u32, m: u32) -> u32 {
    let shadow = ((m >> BIN_SHADOW) | (m >> BIN_SHADOW_ALPHA)) & 7u;
    if (frame.kept.x == 0u || shadow == 0u) {
        return 0u;
    }
    let f = faces[i];
    let o = objects[f.object];
    if (!kept_kind(o, f)) {
        return 0u;
    }
    let sphere = sphere_of(f.object);
    var kept = 0u;
    for (var k = 0u; k < 3u; k++) {
        if (((shadow >> k) & 1u) == 0u) {
            continue;
        }
        if (frame.kept_share[k].w != 0u) {
            if (kept_beside(k, o.sphere, sphere.xyz, sphere.w)) {
                kept |= 1u << k;
            }
        } else if (kept_near(k, sphere.xyz, sphere.w)
            && (in_kept_rects(k, sphere.xyz, sphere.w) || kept_share(o.sphere, frame.kept_share[k].y) == frame.kept_share[k].x)) {
            kept |= 1u << k;
        }
    }
    return kept;
}

// Bins of face `i` this frame (0: not drawn anywhere).
fn face_mask(i: u32) -> u32 {
    face_edge = 0u;
    face_kept = 0u;
    let f = faces[i];
    let n = frame.sizes.y;
    if (f.object >= n) {
        return 0u;
    }
    let o = objects[f.object];
    if ((o.flags & OBJ_ACTIVE) == 0u || (o.flags & (OBJ_HUD | OBJ_HIDDEN)) != 0u) {
        return 0u;
    }
    let is_avatar = (o.flags & OBJ_AVATAR) != 0u;
    let own_first_person = (frame.sizes.w & F_FIRST_PERSON) != 0u && frame.groups.y != 0u && o.avatar == frame.groups.y - 1u;
    if (own_first_person && (frame.sizes.w & F_SHOW_SELF) == 0u) {
        return 0u;
    }
    // avatar limit (impostors are pictured by the CPU), too complex
    // (silhouette without attachments), still loading (cloud)
    if (o.avatar != NO_OBJECT) {
        // Its wearer may be beyond the current object buffer.
        if (o.avatar >= n) { return 0u; }
        let st = objects[o.avatar].state;
        if ((st & AV_FULL) == 0u || ((st & AV_TOO_COMPLEX) != 0u && !is_avatar) || (st & AV_LOADING) != 0u) {
            return 0u;
        }
    }
    let sphere = sphere_of(f.object);
    let c = sphere.xyz;
    let r = sphere.w;
    let d = length(c - frame.eye.xyz);
    // Avatars and what they wear or pose keep their whole shape: they are
    // not cut by the draw distance, or with their wearer.
    let world = (o.flags & (OBJ_AVATAR | OBJ_RIGGED)) == 0u && o.avatar >= n;
    let fp = f.bits & PASS_BITS;
    if (frame.edge.x > 0.0 && world) {
        let edge = edge_fade(edge_kept(masks[i].y, f.object), d - r);
        // (one just arrived comes in as one at the edge does)
        let arriving = max(edge & EDGE_GONE, min(o.arrive, EDGE_GONE));
        face_edge = arriving | (edge & EDGE_IN) | select(0u, EDGE_BLEND, fp == PASS_BLEND)
            | ((f.object & EDGE_TAG_MASK) << EDGE_TAG_SHIFT);
    }
    let gone = face_edge & EDGE_GONE;
    // past the draw distance only what has not faded out yet, and only in
    // the main view
    let past = d - r > frame.eye.w && !is_avatar;
    if (past && (face_edge == 0u || gone == EDGE_GONE)) {
        return 0u;
    }
    let fl = frame.sizes.w;
    // the cascades whose layer holds it (held_cascades.rs): its place in
    // them does not follow the fade at the draw distance, which it is well
    // inside of
    var layers = 0u;
    // the cascades beside whose layer another is made, which takes it this
    // frame
    var beside = 0u;
    if (frame.kept.x != 0u && (fl & F_SHADOWS) != 0u && kept_kind(o, f)) {
        for (var k = 0u; k < 3u; k++) {
            if (kept_near(k, c, r)) {
                layers |= 1u << k;
            }
            if (kept_beside(k, o.sphere, c, r)) {
                beside |= 1u << k;
            }
        }
    }
    // LLAgent::needsRenderHead / LLVOAvatarSelf::updateAttachmentVisibility.
    let viewed = (o.flags & OBJ_UNSEEN) == 0u && sphere_in(frame.planes, c, r) && !(own_first_person && ((o.flags & OBJ_FIRST_PERSON_HIDDEN) != 0u || (f.bits & FACE_FIRST_PERSON_HIDDEN) != 0u));
    // what has faded out, or not come in yet, is in no other view either:
    // no shadow nor reflection of an object one does not see
    let hidden = past || gone == EDGE_GONE;
    let shadow_reach = (fl & F_SHADOWS) != 0u && !hidden && d - r < frame.dist.x;
    let reflect_reach = (fl & F_REFLECTIONS) != 0u && !hidden && d - r < frame.dist.y;
    // a capture measures from its probe, not from the camera
    let captured = !hidden && (fl & F_REFLECTIONS) != 0u && (fl & F_PROBE) != 0u && (o.flags & OBJ_NO_PROBE) == 0u
        && length(c - frame.probe_eye.xyz) - r < frame.probe_eye.w && sphere_in(frame.probe, c, r);
    // the capture's shadow map too: what its sun meets on the way casts,
    // wherever the camera is, down to half a texel of the map
    let probe_caster = !hidden && (fl & F_REFLECTIONS) != 0u && (fl & F_PROBE_SHADOW) != 0u && (o.flags & OBJ_NO_PROBE) == 0u
        && r >= PROBE_CASTER_MIN && in_cascade(frame.probe_shadow, c, r);
    // the rain's shelter map takes all of its square, however far the
    // shadows reach (a roof beyond them would leave the floor under it
    // open to the rain, cut at the seams between a building's meshes)
    let shelter_map = min(frame.groups.w, 15u);
    let shelters = !hidden && (fl & F_SPOT_SHELTER) != 0u && (fl & (F_SPOT << shelter_map)) != 0u && spot_in(shelter_map, c, r);
    if (!viewed && !shadow_reach && !reflect_reach && !captured && !probe_caster && !shelters && (layers | beside) == 0u) {
        return 0u;
    }
    // tiny objects far away (small object culling)
    let large = r * frame.dist.z / max(d, 0.1) >= 1.5 || is_avatar;
    let sized = large || captured || probe_caster;
    // (not in a kept projector map, which outlives the camera's place)
    let still = frame.held.z != 0u && stands_still(o, f.bits, n) && !restless(o);
    if (!sized && !(still && shadow_reach) && (layers | beside) == 0u) {
        return 0u;
    }
    let in_view = viewed && large && gone < EDGE_GONE;
    let casts = shadow_reach && large;
    let reflects = reflect_reach && large;
    if (in_view && (f.bits & FACE_FIRST) != 0u) {
        atomicAdd(&wg_stats[0], 1u);
    }
    if (fp == PASS_HIDDEN) {
        return 0u;
    }
    if (fp == PASS_WATER_EXCLUSION) {
        let allowed = in_view && (o.flags & (OBJ_AVATAR | OBJ_RIGGED)) == 0u && o.avatar >= n;
        return select(0u, 1u << BIN_WATER_EXCLUSION, allowed);
    }
    var m = 0u;
    let tris = select(0u, f.index_count / 3u, index_range_fits(f));
    // LLPipeline::renderShadow: blended faces cast too, rigged or not
    // (renderAlphaObjects), with fs_shadow's alpha rules
    let rigged = (o.flags & (OBJ_RIGGED | OBJ_AVATAR)) != 0u;
    let caster = casts && (fp != PASS_BLEND || rigged || (fl & F_BLEND_CASTS) != 0u);
    if (caster || (layers | beside) != 0u) {
        // fs_shadow only tests the alpha of masked and blended faces: the
        // others are drawn without a fragment shader, which culls their
        // back faces (F_SHADOW_SIDES); a double-sided opaque face casts
        // from both its sides, through fs_shadow
        let depth_only = (fp == PASS_OPAQUE || (fp == PASS_OPAQUE_2S && (fl & F_SHADOW_SIDES) == 0u))
            && (fl & F_SHADOW_ALPHA_ALL) == 0u;
        let bin = select(BIN_SHADOW_ALPHA, BIN_SHADOW, depth_only);
        // Every fallback in world_sphere keeps the original radius. A
        // matching radius on a valid pose simply keeps that caster too.
        let flags = OBJ_RIGGED | OBJ_POSED;
        let posed = (o.flags & flags) == flags && r != o.sphere.w;
        for (var k = 0u; k < 3u; k++) {
            // in a layer: drawn where the layer is made again, or with its
            // share of a layer being made, and first in the bin; of a share
            // the layer does not hold yet, as the rest is, by the rules of
            // a frame without layers. While another layer is made beside
            // the cascade's, which serves as it stands: drawn with its share
            // of that one, and as the rest where the serving layer no
            // longer holds its part of the tile
            let layer = ((layers >> k) & 1u) != 0u;
            let making = frame.kept_share[k];
            var drawn = false;
            var plain = !layer;
            if (making.w != 0u) {
                drawn = ((beside >> k) & 1u) != 0u;
                plain = !layer || in_kept_rects(k, c, r);
            } else if (layer) {
                let share = kept_share(o.sphere, making.y);
                drawn = in_cascade(frame.cascades[k], c, r) && (in_kept_rects(k, c, r) || share == making.x);
                plain = !drawn && share >= making.z;
            }
            face_kept |= select(0u, 1u << k, drawn);
            if (plain && !drawn) {
                drawn = caster && in_cascade(frame.cascades[k], c, r) && casts_into(k, c, r)
                    && !(depth_only && merged_from_finer(k, c, r)) && !(posed && misses_receivers(k, c, r, depth_only));
            }
            if (drawn) {
                m |= 1u << (bin + k);
                if ((fl & F_SHADOW_STATS) != 0u) {
                    atomicAdd(&wg_shadow[k], tris);
                    if (rigged) {
                        atomicAdd(&wg_shadow[3u + k], 1u);
                        atomicAdd(&wg_shadow[6u + k], tris);
                    }
                }
            }
        }
    }
    if (probe_caster && (fp != PASS_BLEND || (fl & F_BLEND_CASTS) != 0u)) {
        m |= 1u << BIN_PROBE_SHADOW;
    }
    // casters of the projectors' shadow maps, all drawn with the alpha test
    // (the shelter map takes blended faces too: a glass roof keeps the rain
    // off as well as a tiled one)
    let spot_caster = caster || (still && shadow_reach && (fp != PASS_BLEND || (fl & F_BLEND_CASTS) != 0u));
    if (spot_caster || shelters) {
        // the rain's shelter map (projector map groups.w): what stands still
        // overhead only (an avatar, a rigged mesh, a rolling ball leave no
        // dry patch)
        // (an attachment too, rigged or not: horns, hair, a hat; the snow
        // would settle on it at once, as deep as on the ground)
        let moves = (o.flags & (OBJ_AVATAR | OBJ_RIGGED | OBJ_PHYSICAL)) != 0u || o.avatar < n;
        for (var k = 0u; k < 16u; k++) {
            let shelter = k == shelter_map && (fl & F_SPOT_SHELTER) != 0u;
            // (the shelter map takes what the camera's culling leaves, as
            // it did)
            let takes = select(spot_caster, sized, shelter);
            // a kept map: what stands still alone while it is drawn to be
            // kept, then the rest alone, over it
            let left_out = !shelter && ((((frame.held.x >> k) & 1u) != 0u && !still) || (((frame.held.y >> k) & 1u) != 0u && still));
            if (takes && (fl & (F_SPOT << k)) != 0u && spot_in(k, c, r) && !(shelter && moves) && !left_out) {
                m |= 1u << (BIN_SPOT + k);
            }
        }
    }
    let solid = fp >= PASS_OPAQUE && fp <= PASS_MASK_2S;
    if (reflects && solid) {
        if (((fl & F_WATER) != 0u && sphere_in(frame.water, c, r)) ||
            ((fl & F_WATER_AIR) != 0u && sphere_in(frame.water_air, c, r))) {
            m |= 1u << BIN_REFL_WATER;
        }
        if ((fl & F_MIRROR) != 0u && sphere_in(frame.mirror, c, r)) {
            m |= 1u << BIN_REFL_MIRROR;
        }
    }
    if (captured && solid) {
        m |= 1u << BIN_PROBE;
        if ((fl & F_SHADOW_STATS) != 0u) {
            atomicAdd(&wg_stats[2], tris);
        }
    }
    if (in_view && solid) {
        // an opaque face that fades is drawn with the masked ones, whose
        // shaders may leave pixels out (their alpha test passes it whole:
        // object.wgsl mask_cutoff)
        let dithered = gone > 0u && fp <= PASS_OPAQUE_2S;
        m |= 1u << (fp - PASS_OPAQUE + select(0u, 2u, dithered));
        if (shows_weather(f.object)) {
            m |= MASK_WEATHER;
        }
        atomicAdd(&wg_stats[1], tris);
        if ((m & MASK_WEATHER) != 0u) {
            atomicAdd(&wg_stats[3], tris);
        }
    }
    return m;
}

@compute @workgroup_size(128)
fn cs_classify(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
    @builtin(workgroup_id) wid: vec3<u32>,
) {
    if (lid < BINS) {
        atomicStore(&wg_bins[lid], 0u);
    }
    if (lid < 4u) {
        atomicStore(&wg_stats[lid], 0u);
    }
    if (lid < SHADOW_STATS) {
        atomicStore(&wg_shadow[lid], 0u);
    }
    workgroupBarrier();
    let i = gid.x;
    var m = 0u;
    if (i < frame.sizes.x) {
        m = face_mask(i);
        masks[i] = vec2<u32>(m, face_edge);
        if (m != 0u && !index_range_fits(faces[i])) {
            atomicAdd(&counts[COUNT_CLAMPED], 1u);
        }
    }
    let kept = face_kept;
    for (var b = 0u; b < BINS; b++) {
        if (in_bin(m, kept, b)) {
            atomicAdd(&wg_bins[b], 1u);
        }
    }
    workgroupBarrier();
    if (lid < BINS) {
        group_data[wid.x * BINS + lid] = atomicLoad(&wg_bins[lid]);
    }
    if (lid == 0u) {
        atomicAdd(&counts[COUNT_VISIBLE], atomicLoad(&wg_stats[0]));
        atomicAdd(&counts[COUNT_TRIANGLES], atomicLoad(&wg_stats[1]));
        atomicAdd(&counts[COUNT_WEATHER_TRIS], atomicLoad(&wg_stats[3]));
        if ((frame.sizes.w & F_SHADOW_STATS) != 0u) {
            atomicAdd(&counts[COUNT_PROBE_TRIS], atomicLoad(&wg_stats[2]));
        }
    }
    if (lid < SHADOW_STATS && (frame.sizes.w & F_SHADOW_STATS) != 0u) {
        atomicAdd(&counts[COUNT_SHADOW + lid], atomicLoad(&wg_shadow[lid]));
    }
}

var<workgroup> scan_tmp: array<u32, 256>;

// One workgroup per bin: exclusive prefix sum of the workgroup counts, in
// place, 256 at a time.
@compute @workgroup_size(256)
fn cs_scan(@builtin(local_invocation_index) lid: u32, @builtin(workgroup_id) wid: vec3<u32>) {
    let b = wid.x;
    let n = frame.groups.x;
    var carry = 0u;
    for (var base = 0u; base < n; base += 256u) {
        let g = base + lid;
        var v = 0u;
        if (g < n) {
            v = group_data[g * BINS + b];
        }
        scan_tmp[lid] = v;
        workgroupBarrier();
        for (var off = 1u; off < 256u; off <<= 1u) {
            var add = 0u;
            if (lid >= off) {
                add = scan_tmp[lid - off];
            }
            workgroupBarrier();
            scan_tmp[lid] += add;
            workgroupBarrier();
        }
        if (g < n) {
            group_data[g * BINS + b] = carry + scan_tmp[lid] - v;
        }
        carry += scan_tmp[255];
        workgroupBarrier();
    }
    if (lid == 0u) {
        atomicStore(&counts[count_of(b)], carry);
    }
}

// One 8-bit counter per bin, four bins per lane (128 threads: at most 128).
const PACK_LANES: u32 = 11u;

fn pack_bins(m: u32, kept: u32) -> array<u32, PACK_LANES> {
    var v: array<u32, PACK_LANES>;
    for (var b = 0u; b < BINS; b++) {
        if (in_bin(m, kept, b)) {
            v[b >> 2u] += 1u << ((b & 3u) * 8u);
        }
    }
    return v;
}

fn write_args(slot: u32, f: CullFace, rec: u32, instances: u32) {
    let a = slot * 5u;
    var first_index = f.first_index;
    var index_count = f.index_count;
    if (!index_range_fits(f)) {
        first_index = min(first_index, frame.groups.z);
        index_count = 0u;
    }
    args[a] = index_count;
    args[a + 1u] = instances;
    args[a + 2u] = first_index;
    args[a + 3u] = bitcast<u32>(f.base_vertex);
    args[a + 4u] = rec;
}

var<workgroup> ranks: array<array<u32, PACK_LANES>, 128>;

@compute @workgroup_size(128)
fn cs_scatter(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
    @builtin(workgroup_id) wid: vec3<u32>,
) {
    let i = gid.x;
    var m = 0u;
    var kept = 0u;
    if (i < frame.sizes.x) {
        m = masks[i].x;
        kept = kept_of(i, m);
    }
    let own = pack_bins(m, kept);
    ranks[lid] = own;
    workgroupBarrier();
    // inclusive prefix sum of the packed counters (no carry between fields)
    for (var off = 1u; off < 128u; off <<= 1u) {
        var add: array<u32, PACK_LANES>;
        if (lid >= off) {
            add = ranks[lid - off];
        }
        workgroupBarrier();
        for (var lane = 0u; lane < PACK_LANES; lane++) {
            ranks[lid][lane] += add[lane];
        }
        workgroupBarrier();
    }
    if (m == 0u) {
        return;
    }
    // faces of the workgroup before this one, in each bin
    var before = ranks[lid];
    for (var lane = 0u; lane < PACK_LANES; lane++) {
        before[lane] -= own[lane];
    }
    let f = faces[i];
    let cap = frame.sizes.z;
    let occlusion = (frame.sizes.w & F_OCCLUSION) != 0u;
    for (var b = 0u; b < DRAWN_BINS; b++) {
        if (!in_bin(m, kept, b)) {
            continue;
        }
        let rank = (before[b >> 2u] >> ((b & 3u) * 8u)) & 0xffu;
        var pos = group_data[wid.x * BINS + b] + rank;
        // a kept cascade's bin: what its layer takes first, then the rest
        let cascade = (b >= BIN_SHADOW && b < BIN_SHADOW + 3u) || (b >= BIN_SHADOW_ALPHA && b < BIN_SHADOW_ALPHA + 3u);
        if (cascade && frame.kept.x != 0u) {
            let kb = kept_bin(b);
            let kept_before = group_data[wid.x * BINS + kb] + ((before[kb >> 2u] >> ((kb & 3u) * 8u)) & 0xffu);
            if (in_bin(m, kept, kb)) {
                pos = kept_before;
            } else {
                pos = atomicLoad(&counts[count_of(kb)]) + pos - kept_before;
            }
        }
        write_args(b * cap + pos, f, i, 1u);
        if ((b < MAIN_BINS || b >= BIN_WEATHER) && occlusion) {
            // phase 1 prepass: what was visible last frame (depth only: the
            // faces with water or snow on them go with the others)
            let pre = select(b, b - BIN_WEATHER, b >= BIN_WEATHER);
            var was = 1u;
            if (i < arrayLength(&visibility)) {
                was = visibility[i];
            }
            if (was != 0u) {
                let k = atomicAdd(&counts[COUNT_PRE1 + pre], 1u);
                write_args((REGION_PRE1 + pre) * cap + k, f, i, 1u);
            }
        }
    }
}

// Occlusion of the main bins against the Hi-Z of the phase 1 depth. One
// row of workgroups per main bin, then one per bin of BIN_WEATHER.
@compute @workgroup_size(64)
fn cs_occlude(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    if (wid.y >= 2u * MAIN_BINS) {
        return;
    }
    let pre = wid.y % MAIN_BINS;
    let b = select(pre, BIN_WEATHER + pre, wid.y >= MAIN_BINS);
    let j = gid.x;
    if (j >= atomicLoad(&counts[b])) {
        return;
    }
    let cap = frame.sizes.z;
    let a = (b * cap + j) * 5u;
    let rec = args[a + 4u];
    let f = faces[rec];
    var vis = true;
    if (f.object < frame.sizes.y) {
        vis = hiz_sphere_visible(hiz, sphere_of(f.object), occl.view_proj, occl.screen, occl.levels);
    }
    args[a + 1u] = select(0u, 1u, vis);
    // drawn by phase 1 = visible last frame (cs_scatter)
    var was = 1u;
    if (rec < arrayLength(&visibility)) {
        was = visibility[rec];
        visibility[rec] = select(0u, 1u, vis);
    }
    // phase 2 prepass: visible now, not drawn by phase 1
    if (vis && was == 0u) {
        let k = atomicAdd(&counts[COUNT_PRE2 + pre], 1u);
        let p2 = ((REGION_PRE2 + pre) * cap + k) * 5u;
        for (var n = 0u; n < 5u; n++) {
            args[p2 + n] = args[a + n];
        }
    }
    if (!vis) {
        atomicAdd(&counts[COUNT_HIDDEN], 1u);
        atomicAdd(&counts[COUNT_HIDDEN_TRIS], args[a] / 3u);
        if (b >= BIN_WEATHER) {
            atomicSub(&counts[COUNT_WEATHER_TRIS], args[a] / 3u);
        }
    }
}
