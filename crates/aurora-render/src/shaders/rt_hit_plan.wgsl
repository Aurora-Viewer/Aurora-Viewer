// Shared by hit_direct and gi_trace_pixel (rt_shadows.rs, source).
// Inputs: lit, s, hit, offset, reach and lamps. The caller tests the rays
// from start in order, then adds the visible contributions to d.
    var d = Direct(0.0, 0.0, vec3<f32>(0.0), vec3<f32>(0.0));
    let pbr = hit_uses_pbr(s.record, record_vec(s.record, RECORD_FLAGS).x);
    // the shadow rays (xyz the direction, w how far), and what each brings
    // if nothing stops it: one loop traces them all, for a pass pays for
    // each ray query its shader holds. The sun's is the first.
    var to: array<vec4<f32>, 5>;
    var brings: array<vec3<f32>, 5>;
    var rays = 0u;
    let nl = dot(s.normal, lit.light.xyz);
    let sun = lit.light.w > 0.5 && nl > 0.0;
    if (sun) {
        d.nl = nl;
        to[0] = vec4<f32>(lit.light.xyz, reach);
        brings[0] = vec3<f32>(0.0);
        rays = 1u;
    }
    let start = hit + s.normal * offset;
    let count = min(lamps.count, HIT_LIGHTS);
    var all = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let l = lamp_light(i, hit, s.normal, pbr);
        // a light below zero takes its light unshadowed and weighs nothing in
        // which lamp the ray goes to: among the others, it hid all of them
        // from the draw where it took more than they give
        if (dot(l.beam + l.ambiance, LUMA) < 0.0) {
            d.taken -= l.beam + l.ambiance;
            continue;
        }
        all += l.beam;
        d.lamps += l.ambiance;
    }
    let total = dot(all, LUMA);
    if (!lamps.shadowed || total <= 0.0) {
        d.lamps += all;
    } else if (lamps.chance >= 0.0) {
        let goal = lamps.chance * total;
        var reached = 0.0;
        for (var i = 0u; i < count; i++) {
            let c = lamp_light(i, hit, s.normal, pbr).beam;
            let l = dot(c, LUMA);
            if (l < 0.0) { continue; }
            reached += l;
            if (l > 0.0 && goal < reached) {
                to[rays] = lamp_ray(i, start);
                brings[rays] = c * (total / l);
                rays += 1u;
                break;
            }
        }
    } else {
        // a lamp counts from a fiftieth of the lamps' light here, wholly
        // from a tenth: its shadow comes in by degrees, so no line shows
        // where it starts to count
        let first = rays;
        for (var i = 0u; i < count; i++) {
            let c = lamp_light(i, hit, s.normal, pbr).beam;
            if (dot(c, LUMA) < 0.0) { continue; }
            let counts = smoothstep(0.02, 0.1, dot(c, LUMA) / total);
            if (counts > 0.0 && rays < first + LAMP_RAYS) {
                d.lamps += c * (1.0 - counts);
                to[rays] = lamp_ray(i, start);
                brings[rays] = c * counts;
                rays += 1u;
            } else {
                d.lamps += c;
            }
        }
    }
