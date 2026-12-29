// Sun visibility and transmission for both the primary surface and a fading layer.
fn sun_direction(light: vec3<f32>, radius: f32, u: vec2<f32>) -> vec3<f32> {
    var dir = light;
    if (radius > 0.0) {
        let side = normalize(cross(dir, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(dir.z) > 0.9)));
        let up = cross(dir, side);
        let r = radius * sqrt(u.x);
        let phi = 6.2831853 * u.y;
        dir = normalize(dir + (side * cos(phi) + up * sin(phi)) * r);
    }
    return dir;
}

// The width on the screen (pixels) of the penumbra of a shadow cast from
// `far` along the ray (m), under a sun whose disc's radius has the tangent
// `radius`, where a pixel is `pixel` wide (m).
fn penumbra_pixels(far: f32, radius: f32, pixel: f32) -> f32 {
    return 2.0 * far * radius / max(pixel, 1e-6);
}

// That width as the sun's ray image keeps it (rt_shadows.wgsl, 8 bits): 0
// is a ray nothing stopped, so the sharpest shadow is the least above it.
const PENUMBRA_SPAN: f32 = 32.0;

fn pack_penumbra(pixels: f32) -> f32 {
    return clamp(pixels / PENUMBRA_SPAN, 1.0 / 255.0, 1.0);
}

fn unpack_penumbra(kept: f32) -> f32 {
    return kept * PENUMBRA_SPAN;
}

// How fast a shadow goes over a surface that stands still: the part of its
// own softness it crosses in a frame, from how far what casts it moved
// since last frame (`shift`, m), how wide its penumbra is there
// (`penumbra`, m) and how wide a pixel (`pixel`, m: an edge sharper than
// that is a pixel soft on the screen). 0 for the shadow of what stands:
// most shadows. The history of one that moves is true for as many frames
// as it takes to cross that width, 1 over this: averaged over more, the
// shadow trails behind what casts it; over fewer than a still shadow's, its
// rays' noise shows (an avatar that stands and breathes, whose every shadow
// counted as moving: grain under its hair and between its limbs whenever
// the view moved, 2026-12-04, grid report).
const HASTE_MOST: f32 = 64.0;

fn shadow_haste(shift: f32, penumbra: f32, pixel: f32) -> f32 {
    return min(shift / max(max(penumbra, pixel), 1e-6), HASTE_MOST);
}

// `stopped_at`: how far along the ray what stopped it stands (m), left as it
// is where nothing did. The first face met, not the nearest
// (`RAY_FLAG_TERMINATE_ON_FIRST_HIT`): enough to tell a shadow cast from
// close by, whose edge is sharp, from one cast from afar
// (`penumbra_pixels`). `shift`: raised to how far what stopped it moved
// since last frame where the ray met it (m, rt_common.wgsl `caster_shift`),
// where it is one of the posed level's (an avatar, what it wears, a part
// that moves); left as it is otherwise. `apart`: the glass has a traversal
// of its own (rt_shadows.rs `GlassRays`).
fn sun_ray(
    origin: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    reach: f32,
    posed: bool,
    apart: bool,
    stopped_at: ptr<function, f32>,
    shift: ptr<function, f32>,
) -> vec4<f32> {
    return sun_ray_curved(origin, n, dir, dist, reach, posed, dot(n, dir) <= 0.0, apart, stopped_at, shift);
}

// Sun visibility with caller-supplied `curved` flag (rt_shadows.wgsl narrows
// `curved` using smooth mesh normals so back-facing pixels do not force
// RAY_FLAG_FORCE_NO_OPAQUE).
fn sun_ray_curved(
    origin: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    reach: f32,
    posed: bool,
    curved: bool,
    apart: bool,
    stopped_at: ptr<function, f32>,
    shift: ptr<function, f32>,
) -> vec4<f32> {
    return sun_ray_impl(origin, n, dir, dist, reach, posed, curved, apart, stopped_at, shift);
}

// Sharp sun ray specialization (`cs_trace_sharp`): omits `stopped_at`,
// `caster_shift`, and `sun_met_mask` bookkeeping while preserving curved-surface
// `facet_rule` and `layer_passes` glass parity.
fn sun_ray_sharp(
    origin: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    reach: f32,
    posed: bool,
    curved: bool,
    apart: bool,
    skip_glass: bool,
) -> vec4<f32> {
    let flags = select(SHADOW_CULL, RAY_FLAG_NONE, curved) | RAY_FLAG_TERMINATE_ON_FIRST_HIT
        | select(RAY_FLAG_NONE, RAY_FLAG_FORCE_NO_OPAQUE, curved);
    let own_ray = curved || apart;
    let ride_glass = !skip_glass && !own_ray;
    glass_rode = ride_glass;
    let ray = RayDesc(flags, select(SOLID, SOLID | GLASS, ride_glass) | STRANDS, 0.0, reach, origin, dir);
    let lying = lying_on(n, dir, dist);
    lain = 0.0;
    var shadow = 0.0;
    var glass = vec3<f32>(1.0);
    if (curved) {
        turned_ray_starts();
    }
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, ray);
    while (rayQueryProceed(&rq)) {
        if (sun_meets_sharp(rayQueryGetCandidateIntersection(&rq), false, dir, n, lying, curved, &glass)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    var met = rayQueryGetCommittedIntersection(&rq);
    if (met.kind == RAY_QUERY_INTERSECTION_NONE && lain > 0.0) {
        rayQueryInitialize(
            &rq,
            scene_tlas,
            RayDesc(RAY_FLAG_CULL_BACK_FACING | RAY_FLAG_FORCE_NO_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, SOLID, 0.0, lain, origin, dir),
        );
        while (rayQueryProceed(&rq)) {
            if (way_in(rayQueryGetCandidateIntersection(&rq), dir)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        met = rayQueryGetCommittedIntersection(&rq);
    }
    if (met.kind != RAY_QUERY_INTERSECTION_NONE) {
        shadow = 1.0;
    } else if (posed) {
        let glass_before = glass;
        let weighed_before = glass_weighed;
        let way_before = way;
        rayQueryInitialize(&rq, posed_tlas, ray);
        while (rayQueryProceed(&rq)) {
            if (sun_meets_sharp(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved, &glass)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        var worn = rayQueryGetCommittedIntersection(&rq);
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(worn.instance_custom_data, worn.t)) {
            let body = caster_body(worn.instance_custom_data);
            // As in sun_ray_impl, retry only on the same body, with no floor or wall in front.
            rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -n));
            while (rayQueryProceed(&rq)) {
            }
            let under = rayQueryGetCommittedIntersection(&rq);
            var own = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
            if (own) {
                rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(dist), origin, -n));
                while (rayQueryProceed(&rq)) {
                }
                own = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
            }
            if (own) {
                glass = glass_before;
                glass_weighed = weighed_before;
                way = way_before;
                late_own = body;
                rayQueryInitialize(&rq, posed_tlas, RayDesc(flags | RAY_FLAG_FORCE_NO_OPAQUE, ray.cull_mask, 0.0, reach, origin, dir));
                while (rayQueryProceed(&rq)) {
                    if (sun_meets_sharp(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved, &glass)) {
                        rayQueryConfirmIntersection(&rq);
                    }
                }
                late_own = 0u;
                worn = rayQueryGetCommittedIntersection(&rq);
            }
        }
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE) {
            shadow = 1.0;
        }
    }
    if (!skip_glass && shadow < 0.5 && own_ray) {
        let pane = RayDesc(SHADOW_CULL, GLASS, 0.0, reach, origin, dir);
        rayQueryInitialize(&rq, scene_tlas, pane);
        while (rayQueryProceed(&rq)) {
            let c = rayQueryGetCandidateIntersection(&rq);
            glass *= layer_passes(c, false, dir, n, lying).rgb;
        }
        if (posed) {
            rayQueryInitialize(&rq, posed_tlas, pane);
            while (rayQueryProceed(&rq)) {
                let c = rayQueryGetCandidateIntersection(&rq);
                glass *= layer_passes(c, true, dir, n, lying).rgb;
            }
        }
    }
    turned_ray_ends();
    return vec4<f32>(select(glass, vec3<f32>(0.0), shadow > 0.5), 1.0 - shadow);
}

// Sharp sun ray without glass transmittance (`cs_trace_sharp_half`, Low RT
// quality): skips `GLASS` instances in the BVH mask and omits glass loops and
// `layer_passes` to minimize register pressure and thread-local stack spill.
// Kept flat (no outer loop around `ray_query`) so Apple Metal does not spill
// duplicate intersection query state to thread-private memory.
// Returns 1.0 in shadow, 0.0 lit.
fn sun_ray_sharp_solid(
    origin: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    reach: f32,
    posed: bool,
    curved: bool,
) -> f32 {
    let flags = select(SHADOW_CULL, RAY_FLAG_NONE, curved) | RAY_FLAG_TERMINATE_ON_FIRST_HIT
        | select(RAY_FLAG_NONE, RAY_FLAG_FORCE_NO_OPAQUE, curved);
    let lying = lying_on(n, dir, dist);
    lain = 0.0;
    var shadow = 0.0;
    if (curved) {
        turned_ray_starts();
    }
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, RayDesc(flags, SOLID, 0.0, reach, origin, dir));
    while (rayQueryProceed(&rq)) {
        if (sun_meets_solid(rayQueryGetCandidateIntersection(&rq), false, dir, n, lying, curved)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    var met = rayQueryGetCommittedIntersection(&rq);
    if (met.kind == RAY_QUERY_INTERSECTION_NONE && lain > 0.0) {
        rayQueryInitialize(
            &rq,
            scene_tlas,
            RayDesc(RAY_FLAG_CULL_BACK_FACING | RAY_FLAG_FORCE_NO_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, SOLID, 0.0, lain, origin, dir),
        );
        while (rayQueryProceed(&rq)) {
            if (way_in(rayQueryGetCandidateIntersection(&rq), dir)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        met = rayQueryGetCommittedIntersection(&rq);
    }
    if (met.kind != RAY_QUERY_INTERSECTION_NONE) {
        shadow = 1.0;
    } else if (posed) {
        let way_before = way;
        rayQueryInitialize(&rq, posed_tlas, RayDesc(flags, SOLID | STRANDS, 0.0, reach, origin, dir));
        while (rayQueryProceed(&rq)) {
            if (sun_meets_solid(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        var worn = rayQueryGetCommittedIntersection(&rq);
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(worn.instance_custom_data, worn.t)) {
            let body = caster_body(worn.instance_custom_data);
            // As in sun_ray_impl, retry only on the same body, with no floor or wall in front.
            rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -n));
            while (rayQueryProceed(&rq)) {
            }
            let under = rayQueryGetCommittedIntersection(&rq);
            var own = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
            if (own) {
                rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(dist), origin, -n));
                while (rayQueryProceed(&rq)) {
                }
                own = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
            }
            if (own) {
                way = way_before;
                late_own = body;
                rayQueryInitialize(&rq, posed_tlas, RayDesc(flags | RAY_FLAG_FORCE_NO_OPAQUE, SOLID | STRANDS, 0.0, reach, origin, dir));
                while (rayQueryProceed(&rq)) {
                    if (sun_meets_solid(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved)) {
                        rayQueryConfirmIntersection(&rq);
                    }
                }
                late_own = 0u;
                worn = rayQueryGetCommittedIntersection(&rq);
            }
        }
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE) {
            shadow = 1.0;
        }
    }
    turned_ray_ends();
    return shadow;
}

fn sun_ray_impl(
    origin: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    reach: f32,
    posed: bool,
    curved: bool,
    apart: bool,
    stopped_at: ptr<function, f32>,
    shift: ptr<function, f32>,
) -> vec4<f32> {
    // the faces turned from the sun let it through (#3895, rt_common.wgsl
    // `SHADOW_CULL`), but on a curved pixel, whose own mesh `shadows` sorts
    // (and lets those faces through itself: `shadows_at`)
    let flags = select(SHADOW_CULL, RAY_FLAG_NONE, curved) | RAY_FLAG_TERMINATE_ON_FIRST_HIT
        | select(RAY_FLAG_NONE, RAY_FLAG_FORCE_NO_OPAQUE, curved);
    // The glass rides along (`sun_meets`): its panes are candidates the
    // ray weighs and never commits, so what stops the ray is the same as
    // with the opaque faces alone, and a ray that nothing stops has met
    // every pane on its way. One traversal of each level instead of two.
    // Not for a curved pixel, whose ray meets the faces from both sides
    // where the panes are met from their front (`SHADOW_CULL`): its glass
    // keeps a ray of its own. Nor where the rays weigh many panes on their
    // way (`apart`, chosen from what the counted rays met: rt_shadows.rs
    // `GlassRays`): a pane costs less to a ray that meets nothing else, so
    // the glass's own ray is traced where nothing stopped the first, and
    // meets the same panes.
    let own_ray = curved || apart;
    glass_rode = !own_ray;
    let ray = RayDesc(flags, select(SOLID | GLASS, SOLID, own_ray) | STRANDS, 0.0, reach, origin, dir);
    // the masked and blended layers lying on the pixel's surface cast
    // nothing on it, as in the shadow maps (rt_view.wgsl `lies_on`); none
    // for a curved pixel, turned from the sun
    let lying = lying_on(n, dir, dist);
    lain = 0.0;
    var shadow = 0.0;
    var glass = vec3<f32>(1.0);
    if (curved) {
        turned_ray_starts();
    }
    // (one query for both levels: a pass pays for each query it holds)
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, ray);
    while (rayQueryProceed(&rq)) {
        if (sun_meets(rayQueryGetCandidateIntersection(&rq), false, dir, n, lying, curved, &glass)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    var met = rayQueryGetCommittedIntersection(&rq);
    // This level's faces turned from the sun are culled (`SHADOW_CULL`): of
    // what a ray crosses, it is shown the far side it leaves by and never
    // the front it entered by, and the far side of a masked swell of the
    // pixel's own mesh, near and turned like the pixel, passed for a layer
    // lying on it (rt_view.wgsl `lies_on`: the posed level, which is not
    // culled, stops at the front by itself). So a ray that let a layer by
    // and that nothing stopped asks for those fronts up to that layer, with
    // the same query: no ray pays for it but those.
    if (met.kind == RAY_QUERY_INTERSECTION_NONE && lain > 0.0) {
        rayQueryInitialize(
            &rq,
            scene_tlas,
            RayDesc(RAY_FLAG_CULL_BACK_FACING | RAY_FLAG_FORCE_NO_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, SOLID, 0.0, lain, origin, dir),
        );
        while (rayQueryProceed(&rq)) {
            if (way_in(rayQueryGetCandidateIntersection(&rq), dir)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        met = rayQueryGetCommittedIntersection(&rq);
    }
    if (met.kind != RAY_QUERY_INTERSECTION_NONE) {
        shadow = 1.0;
        *stopped_at = met.t;
        sun_ray_noted(met, false, curved, dist);
    } else if (posed) {
        // (what this level's traversal changes, should it be run again)
        let glass_before = glass;
        let weighed_before = glass_weighed;
        let way_before = way;
        rayQueryInitialize(&rq, posed_tlas, ray);
        while (rayQueryProceed(&rq)) {
            if (sun_meets(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved, &glass)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        var worn = rayQueryGetCommittedIntersection(&rq);
        // The old pose of an avatar left waiting stopped the ray near its
        // start (rt_common.wgsl `late_lets_by`): where the pixel is of
        // that avatar, its skin or what it wears, the level is traced
        // again without that pose. No ray pays for it but those.
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(worn.instance_custom_data, worn.t)) {
            let body = caster_body(worn.instance_custom_data);
            // the pixel's own body: the nearest face of the posed level
            // under where its rays start, any kind, either side
            rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -n));
            while (rayQueryProceed(&rq)) {
            }
            let under = rayQueryGetCommittedIntersection(&rq);
            var own = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
            if (own) {
                // and no face of what stands before it: a floor over the
                // room an avatar is in, a wall it stands behind. As far
                // as the ray's own lift past it, under which the pixel's
                // surface is: a floor whose ray starts over a sole of the
                // old pose is the floor's.
                rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(dist), origin, -n));
                while (rayQueryProceed(&rq)) {
                }
                own = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
            }
            if (own) {
                // every face a candidate, which `sun_meets` lets by or not
                glass = glass_before;
                glass_weighed = weighed_before;
                way = way_before;
                late_own = body;
                rayQueryInitialize(&rq, posed_tlas, RayDesc(flags | RAY_FLAG_FORCE_NO_OPAQUE, ray.cull_mask, 0.0, reach, origin, dir));
                while (rayQueryProceed(&rq)) {
                    if (sun_meets(rayQueryGetCandidateIntersection(&rq), true, dir, n, lying, curved, &glass)) {
                        rayQueryConfirmIntersection(&rq);
                    }
                }
                late_own = 0u;
                worn = rayQueryGetCommittedIntersection(&rq);
            }
        }
        if (worn.kind != RAY_QUERY_INTERSECTION_NONE) {
            shadow = 1.0;
            *stopped_at = worn.t;
            sun_ray_noted(worn, true, curved, dist);
            *shift = max(*shift, caster_shift(worn.instance_custom_data, origin + dir * worn.t));
        }
    }
    // the glass's own ray (a curved pixel, `apart`), where nothing stopped
    // the first: every pane is a candidate, none is committed
    if (shadow < 0.5 && own_ray) {
        let pane = RayDesc(SHADOW_CULL, GLASS, 0.0, reach, origin, dir);
        rayQueryInitialize(&rq, scene_tlas, pane);
        while (rayQueryProceed(&rq)) {
            let c = rayQueryGetCandidateIntersection(&rq);
            glass *= layer_passes(c, false, dir, n, lying).rgb;
        }
        // the moving faces are the posed level's (a pane being carried)
        if (posed) {
            rayQueryInitialize(&rq, posed_tlas, pane);
            while (rayQueryProceed(&rq)) {
                let c = rayQueryGetCandidateIntersection(&rq);
                glass *= layer_passes(c, true, dir, n, lying).rgb;
            }
        }
    }
    turned_ray_ends();
    return vec4<f32>(select(glass, vec3<f32>(0.0), shadow > 0.5), 1.0 - shadow);
}

// `AURORA_RT_LIGHTS_DIAG=rays` (rt_shadows.rs `RAYS_NOTED`): what stopped
// the sun's ray, how far and which object's face, and what `cs_trace`
// writes of it beside the glass's colour. Nothing without it.
var<private> ray_note: u32;
fn sun_ray_noted(met: RayIntersection, posed: bool, curved: bool, dist: f32) {}
fn ray_noted(counted: bool, sun: vec4<f32>, contact: f32) -> f32 { return 1.0; }

// Whether a candidate of the sun's ray stops it: an opaque or masked face
// as `shadows` says, but a layer lying on the pixel's surface
// (`lies_on`). A pane of glass (a blended face: the `GLASS` instances,
// none of them posed or merged, rt_shadows.rs `look`) never does: what it
// leaves of the light multiplies `glass`, as the ray of its own did.
// Whether `sun_meets` or `way_in` tested an alpha-masked candidate since
// this was last set false: what the sun's further rays count to choose the
// pass that traces them (rt_lights.wgsl `sun_more_tally`).
var<private> sun_met_mask: bool;

// How many panes of glass the sun's or a lamp's ray weighed since this was
// last set to 0 (`sun_meets`, rt_lights.wgsl `lamp_meets`), and whether
// the glass rode along with that ray's opaque faces: what the counted rays
// tell rt_shadows.rs `GlassRays`, which chooses between the two ways.
var<private> glass_weighed: u32;
var<private> glass_rode: bool;

// Whether the tile of 8 pixels that holds `id` counts what its rays meet
// this frame: one in sixty-four, others each frame, so that the counts
// are of the whole view within a few frames. Whole tiles: the threads of a
// group wait for the slowest, and a counted pixel among others would slow
// them all.
fn glass_tile_counts(id: vec2<u32>, frame: u32) -> bool {
    let tile = id / 8u;
    return (((tile.x * 0x9E3779B1u) ^ (tile.y * 0x85EBCA77u) ^ (frame * 0xC2B2AE3Du)) >> 26u) == 0u;
}

// How far along a sun ray the furthest layer it let by lies (m), on the
// level whose faces turned from the sun are culled: 0 for none (`sun_ray`).
var<private> lain: f32;

// Whether candidate `c`, a face turned from the sun on the culled level, is
// a way into what it closes: an alpha-masked face drawn from one side, where
// its texture leaves it. The opaque ones are let through as ever (#3895).
fn way_in(c: RayIntersection, dir: vec3<f32>) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    let h = hit_of(false, c.instance_custom_data, c.geometry_index, c.primitive_index);
    let flags = record_vec(h.record, RECORD_FLAGS).x;
    if ((flags & FLAG_ALPHA_MASK) == 0u || (flags & FLAG_ALPHA_BLEND) != 0u || two_sided(h.record)) {
        return false;
    }
    let s = surface_at(h.record, h.primitive, c.barycentrics, dir);
    sun_met_mask = true;
    return !masked_out(h.record, s.uv);
}

fn sun_meets(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32, curved: bool, glass: ptr<function, vec3<f32>>) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    // (the old pose of the pixel's own body, near the ray's start)
    if (posed && late_passes(c.instance_custom_data, c.t)) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    let blended = (record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_BLEND) != 0u;
    if (blended && is_strand(h)) {
        let stops = strand_stops_alpha(c, h, lying);
        if (stops) {
            stop_note(5u);
        }
        return stops;
    }
    if (blended) {
        // a pane near the pixel's surface casts a share of its shadow
        let pane = layer_passes(c, posed, dir, flat, lying);
        *glass *= pane.rgb;
        glass_weighed += u32(pane.a > 0.0);
        return false;
    }
    // (an opaque face of the level traced again: as the first time)
    if (posed && late_stops(record_vec(h.record, RECORD_FLAGS).x, curved)) {
        return true;
    }
    if (lies_on_at(c, h, dir, flat, lying)) {
        // (`sun_ray` asks for the front this ray entered by, which the
        // culling left out; not with `AURORA_RT_AB`'s `fold` taken out)
        if (!posed && cull_leaves_out(true) && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {
            lain = max(lain, c.t);
        }
        return false;
    }
    if ((record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_MASK) != 0u) {
        sun_met_mask = true;
    }
    return shadows_at(c, h, dir, curved, 0.0);
}

// Candidate test for `sun_ray_sharp` without writing `sun_met_mask`.
fn sun_meets_sharp(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32, curved: bool, glass: ptr<function, vec3<f32>>) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    // (the old pose of the pixel's own body, near the ray's start)
    if (posed && late_passes(c.instance_custom_data, c.t)) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    let blended = (record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_BLEND) != 0u;
    if (blended && is_strand(h)) {
        return strand_stops_alpha(c, h, lying);
    }
    if (blended) {
        let pane = layer_passes(c, posed, dir, flat, lying);
        *glass *= pane.rgb;
        glass_weighed += u32(pane.a > 0.0);
        return false;
    }
    if (posed && late_stops(record_vec(h.record, RECORD_FLAGS).x, curved)) {
        return true;
    }
    if (lies_on_at(c, h, dir, flat, lying)) {
        if (!posed && cull_leaves_out(true) && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {
            lain = max(lain, c.t);
        }
        return false;
    }
    return shadows_at(c, h, dir, curved, 0.0);
}

// Candidate test for `sun_ray_sharp_solid`: omits glass transmittance to keep
// register pressure minimal (`48 B` spill on Apple Silicon). Single function
// shared across `scene_tlas` (`SOLID` mask) and `posed_tlas` (`SOLID | STRANDS`)
// so Metal does not inline two copies of `shadows_at`.
fn sun_meets_solid(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32, curved: bool) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    // (the old pose of the pixel's own body, near the ray's start)
    if (posed && late_passes(c.instance_custom_data, c.t)) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    if (posed && (record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_BLEND) != 0u) {
        return is_strand(h) && strand_stops_alpha(c, h, lying);
    }
    if (posed && late_stops(record_vec(h.record, RECORD_FLAGS).x, curved)) {
        return true;
    }
    if (lies_on_at(c, h, dir, flat, lying)) {
        if (!posed && cull_leaves_out(true) && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {
            lain = max(lain, c.t);
        }
        return false;
    }
    return shadows_at(c, h, dir, curved, 0.0);
}
