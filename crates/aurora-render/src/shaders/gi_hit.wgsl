// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

// The light a traced hit sends back, with the traced global illumination's
// volume for the light around it (gi.rs `bound_sample_source`, after
// rt_light.wgsl and gi_sample.wgsl): rt_light.wgsl `hit_diffuse` of its
// base colour, plus its emission. Its sky ambient is the lighting model's
// (the sky's hemisphere on a sky with a probe ambiance, a classic sky's
// own), by the share of the sky the probes see there, so a hit in a closed
// room does not take the open sky's, and without the ambient a face keeps
// whatever stands over it (`hit_reach`); the light the faces around bounce is
// the volume's (`gi_bounced`), so the indirect light that reads it has more
// than one bounce. `energy`: what the hit takes of the volume's light: the
// probes' own hits less than all of it, so that their bounces converge
// (gi_trace.wgsl `GI_ENERGY`); the indirect light's the strength the view's
// pixels take that light at (Indirect light intensity, rt_gi.wgsl
// `half.z`), as the hits the view sees have it in the screen's colour.
//
// A face that mirrors sends what it mirrors too, without a ray: a metal has
// no diffuse (rt_common.wgsl `pbr_packed`), and lit as a matte face of its
// colour a polished floor in the sun lit the walls above it as a white one,
// where the view shows the sky in it. The hits the view sees take the
// screen's colour, which has the mirrored sky (rt_gi.wgsl `seen_before`):
// one the view does not see must send as much, or the indirect light of a
// wall changes as the floor before it leaves the screen. What it mirrors is
// the sky along the mirrored ray (rt_light.wgsl `sky_mirrored`), by the
// share of the sky the volume sees there, and the light the faces around
// bounce: a PBR face by its Fresnel
// share (common.wgsl `shade_pbr`), a legacy one by its glossy environment
// (rt_common.wgsl `legacy_mirror`). Light balance's reflection gain is on
// the sky mirrored here as on the faces the view sees. The light the faces
// around bounce takes it below 1 only: it is read from the volume these
// hits fill, and above 1 a bright metal's bounces would grow each time
// round instead of converging.
// `ray`: from the ray's origin to the hit. `snow`: how much of it lying
// snow covers (rt_snow.wgsl `snow_on_hit`; `base` has its colour already):
// no mirror, no metal and no glow under it, as the view draws the snow over
// them. What the lights below zero take dims all it sends but its glow
// (rt_light.wgsl `hit_left`), as the view's.
fn gi_hit_radiance(lit: HitLight, s: Surface, hit: vec3<f32>, ray: vec3<f32>, base: vec3<f32>, snow: f32, energy: f32, offset: f32, reach: f32, posed: bool, lamps: Lamps) -> vec3<f32> {
    let r = gi_read(hit, s.normal, -ray, 0.0);
    let open = gi_sky_share(r);
    let ambient = sky_sent(lit, s.normal) * hit_reach(lit, open);
    let direct = hit_direct(lit, s, hit, offset, reach, posed, lamps);
    return gi_shade_hit(lit, s, ray, base, snow, energy, r, open, ambient, direct);
}

// Finish a hit after both the volume read and the direct shadows.
fn gi_shade_hit(lit: HitLight, s: Surface, ray: vec3<f32>, base: vec3<f32>, snow: f32,
                energy: f32, r: GiRead, open: f32, ambient: vec3<f32>, direct: Direct) -> vec3<f32> {
    let around = gi_bounced(r) * energy;
    let bounced = around * bounced_share(lit);
    // (the classic models' ambient)
    let reach = hit_reach(lit, open);
    let lod = 2.0 + log2(1.0 + length(ray));
    let glow = emissive_color(s.record, s.uv, lod, lit.ground_color.w > 0.5) * (1.0 - snow);
    let flags = record_vec(s.record, RECORD_FLAGS).x;
    let v = -normalize(ray);
    let grazing = 1.0 - max(dot(s.normal, v), 0.0);
    let along = reflect(-v, s.normal);
    // Light balance's reflection gain: on the mirrored sky, and on the bounced
    // light no higher than 1 (above)
    let gain = lit.clouds.z;
    let less = min(gain, 1.0);
    if (hit_uses_pbr(s.record, flags)) {
        let packed = pbr_packed(s.record, s.uv, lod);
        let metallic = packed.z * (1.0 - snow);
        let mirrored = sky_mirrored(lit, along, packed.y) * open * gain + around * less;
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let fresnel = (f0 + (vec3<f32>(1.0) - f0) * pow(grazing, 5.0)) * (1.0 - snow);
        let sent = hit_diffuse(lit, base, metallic, true, s.normal, v, direct, ambient, reach, bounced)
            + fresnel * mirrored;
        return sent * hit_left(sent) + glow;
    }
    var diffuse = hit_diffuse(lit, base, 0.0, false, s.normal, v, direct, ambient, reach, bounced);
    if ((flags & FLAG_LEGACY_MAT) != 0u && snow < 1.0) {
        let m = legacy_mirror(s.record, grazing, diffuse);
        let sky = sky_along(lit, along) * open;
        let mirrored = sky * gain + around * less;
        // (the environment covers the gloss as it does the face's colour)
        let gloss = m.gloss * mix(1.0, m.kept, less);
        // (where the gloss takes light from the face, a high gain takes no
        // more of it, as object.wgsl `legacy_light`; nothing up to a gain of 1)
        let spared = min(gloss, vec3<f32>(0.0)) * sky * (less - gain);
        let kept = mix(mix(1.0, m.kept, less), 1.0, snow);
        diffuse = diffuse * kept + ((gloss + m.env) * mirrored + spared) * (1.0 - snow);
        // (by the share that a lamp gives it)
        hit_taken *= kept;
    }
    return diffuse * hit_left(diffuse) + glow;
}

// The light the faces around bounce onto the face of the volume's read `r`
// (irradiance over pi), nothing where the volume does not cover it. The
// sky's own light is not in it (gi_trace.wgsl): the caller takes the sky's
// ambient from its lighting model and scales it by `gi_sky_share`, as the
// screen does (common.wgsl `screen_sky`, `screen_indirect`).
fn gi_bounced(r: GiRead) -> vec3<f32> {
    return r.light.rgb * r.weight;
}

// gi_sample.wgsl's visibility of a probe from a point: one shadow ray
// against the scene's faces (`gi_probe_ray`, the includer's: rt_light.wgsl
// `unblocked`, or the same ray counted, shaders/gi_count.wgsl; the posed
// faces, avatars that move, hide no probe). It ends at the first face met,
// and the probes are less than two cells' diagonal from the point.
// `gi_probe_rays` false: every probe is taken for seen, with no ray (the
// diagnosis `AURORA_RT_GI_DIAG` of the indirect light's passes alone).
var<private> gi_probe_rays: bool = true;

fn gi_probe_seen(probe: vec3<f32>, point: vec3<f32>) -> bool {
    if (!gi_probe_rays) {
        return true;
    }
    let d = point - probe;
    let r = length(d);
    if (r < 1e-3) {
        return true;
    }
    return gi_probe_ray(probe, d / r, r);
}

// The share of the sky's ambient a hit of the indirect light, or of the
// probes, sends back, where the probes see `open` of the sky from it: the
// light that arrives there alone, so `open` of the ambient and none of what
// the face keeps whatever stands over it (rt_light.wgsl `sky_reach`), which
// the Second Life viewer adds as an even fill and no sky lights (gi.rs
// `traced_shares`). Without the probes nothing tells what stands over the
// face: the share of the ambient that is the traced light's
// (`traced_share`: none, the viewer keeping all of the ambient without the
// probes; under a sky without an ambiance a room was lit 2.6 times as
// bright as that viewer's by its own fill). `sky_reach` where the kept
// ambient bounces too (the diagnosis `AURORA_RT_AB=bounce` taken out).
fn hit_reach(lit: HitLight, open: f32) -> f32 {
    if (!bounce_of_arriving(lit)) {
        return sky_reach(lit, open);
    }
    return select(traced_share(lit), open, gi.frame.y != 0u);
}

// The sky's ambient a hit of the indirect light, or of the probes, sends
// back. The reflection probes' captures hold the bounce of the clouds' share
// of it already (common.wgsl `shade_pbr`, the irradiance capture), so the
// hits leave out what a face takes of it from them: that share is bounced
// once.
fn sky_sent(lit: HitLight, n: vec3<f32>) -> vec3<f32> {
    // the ambient gain over the sky's colour and its cloud share alike
    let gain = lit.sky_horizon.w;
    let sky = hemisphere(lit, n);
    if (lit.clouds.y <= 0.0) {
        return sky * gain;
    }
    // common.wgsl `ll_ambient_lighting`
    let a = min(abs(dot(n, lit.light.xyz)), 1.0) * 0.5;
    return max(sky - srgb_to_linear(vec3<f32>(lit.clouds.x * (1.0 - a * a))) * lit.clouds.y, vec3<f32>(0.0)) * gain;
}
