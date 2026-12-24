// The flakes a gift lifts off what a resident wears (flakes.rs; placed by
// flakes_place.wgsl), drawn: part of the scene module, as the debris is
// (debris.wgsl). Each is a small slip of the surface under it, in that
// surface's own colours, that takes on the gift's light as it lifts and
// catches it as it turns.

struct FlakeOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) at: vec2<f32>,
    @location(3) @interpolate(flat) uv: vec2<f32>,
    @location(4) @interpolate(flat) record: u32,
    // how lifted it is, how much of it shows, its own number
    @location(5) @interpolate(flat) state: vec3<f32>,
    @location(6) @interpolate(flat) light: vec3<f32>,
}

@vertex
fn vs_flake(
    @builtin(vertex_index) vertex: u32,
    @location(0) place: vec4<f32>,
    @location(1) turn: vec4<f32>,
    @location(2) surface: vec4<f32>,
    @location(3) light: vec4<f32>,
) -> FlakeOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vertex];
    // never thinner than about a pixel, fainter by as much (as the debris)
    let pixel = distance(frame.camera_pos.xyz, place.xyz) * 0.9 * frame.screen.w;
    let long = max(place.w, pixel);
    let world = place.xyz + dd_rotate(turn, vec3<f32>(c.x, c.y * 0.62, 0.0)) * long;
    let rec = records[bitcast<u32>(surface.z)];
    var out: FlakeOut;
    out.clip = world_clip(world);
    out.world = world;
    out.normal = dd_rotate(turn, vec3<f32>(0.0, 0.0, 1.0));
    out.at = c;
    out.uv = te_uv(surface.xy, rec);
    out.record = bitcast<u32>(surface.z);
    out.state = vec3<f32>(surface.w, min(place.w / long, 1.0), light.w);
    out.light = light.rgb;
    return out;
}

@fragment
fn fs_flake(in: FlakeOut) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let under = sample_tex_level(rec.tex.x, in.uv, 3.0);
    let clear = (rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) != 0u;
    let seen = select(1.0, under.a, clear) * rec.base_color.a;
    // a petal: pointed at both ends
    let edge = 1.0 - abs(in.at.x) - abs(in.at.y) * (0.75 + 0.25 * abs(in.at.x));
    let shape = clamp(edge / max(fwidth(edge), 1e-4) + 0.5, 0.0, 1.0);
    let lifted = in.state.x;
    let cover = shape * seen * in.state.y;
    if (cover < 0.01) { discard; }

    let view = normalize(frame.camera_pos.xyz - in.world);
    var n = normalize(in.normal);
    if (dot(n, view) < 0.0) { n = -n; }
    let sun = frame.sun_color.rgb * frame.sun_dir.w * max(dot(n, frame.sun_dir.xyz), 0.0);
    let ambient = frame.sky_zenith.rgb * 0.55 + frame.sky_horizon.rgb * 0.45;
    let base = srgb_to_linear(under.rgb) * rec.base_color.rgb;
    let lit = base * (ambient * 0.9 + sun);
    // the gift's light in it: faint through and through, bright at its rim,
    // and a glint each time it turns its face to the eye
    let rim = 1.0 - smoothstep(0.0, 0.5, edge);
    let glint = pow(max(dot(n, view), 0.0), 60.0) * step(0.72, in.state.z);
    let glow = in.light * (0.38 + 0.6 * rim + 2.4 * glint) * (0.6 + 0.9 * in.state.z);
    let color = lit * mix(0.6, 0.12, lifted) + glow;
    return vec4<f32>(apply_fog(color, in.world) * cover, cover * mix(0.7, 0.55, lifted));
}
