// The bands of light a gift winds around who receives it (gift_light.rs),
// part of the scene module, after gift_wrap.wgsl: sheets as thin as silk that
// follow the body down and lie down over the ground, where they thin out.
// They are made here, from nothing but the time.

struct WrapOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // along the band from its head (0 to 1), across it (-1 to 1), its place
    // on the way, how much of it lies on the ground
    @location(1) at: vec4<f32>,
    // the band, the time
    @location(2) @interpolate(flat) own: vec2<f32>,
    @location(3) @interpolate(flat) first: vec3<f32>,
    @location(4) @interpolate(flat) second: vec3<f32>,
    @location(5) normal: vec3<f32>,
}

const WRAP_STEPS: f32 = 96.0;

// The middle of a band at `u`, from their feet.
// `chest`: the middle of theirs, from their feet.
fn wrap_over(u: f32, band: f32, side: f32, time: f32, tall: f32, chest: vec3<f32>) -> vec3<f32> {
    let h = wrap_start(band, chest.z / tall) * wrap_height(u);
    let lying = smoothstep(0.65, 1.2, u);
    let angle = wrap_angle(u, band, side);
    // it floats a little off them, as silk does in the air it moves
    let float_ = 0.05 + 0.028 * sin(u * 8.0 + band * 2.1 - time * 1.9);
    let round = wrap_round(h) * tall + float_ + wrap_beyond(u);
    let axis = wrap_axis(h * tall, chest.xy, chest.z);
    return vec3<f32>(axis + vec2<f32>(cos(angle), sin(angle)) * round, h * tall + 0.05 + 0.05 * lying * (1.0 + sin(u * 9.0 + band * 2.0)));
}

@vertex
fn vs_wrap(
    @builtin(vertex_index) vertex: u32,
    // their feet, how tall they are
    @location(0) feet: vec4<f32>,
    // where the gift touched them, the time
    @location(1) touch: vec4<f32>,
    // the two colours, the band, the side it came from
    @location(2) first: vec4<f32>,
    @location(3) second: vec4<f32>,
) -> WrapOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    let c = corners[vertex % 6u];
    let s = (f32(vertex / 6u) + c.x) / WRAP_STEPS;
    let band = first.w;
    let time = touch.w;
    let tall = feet.w;
    if (first.w >= f32(WRAP_BANDS)) {
        // the flash: a soft glow that faces the eye, a little before them
        let to_eye = normalize(frame.camera_pos.xyz - touch.xyz);
        let aside = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), to_eye) + vec3<f32>(1e-5, 0.0, 0.0));
        let above = cross(to_eye, aside);
        let q = vec2<f32>(c.x * 2.0 - 1.0, c.y);
        let far = tall * (0.16 + 0.2 * smoothstep(0.0, 0.5, time));
        var flash: WrapOut;
        // (six vertices of them all; the others make nothing)
        flash.world = touch.xyz + to_eye * 0.3 + (aside * q.x + above * q.y) * select(0.0, far, vertex < 6u);
        flash.clip = world_clip(flash.world);
        flash.at = vec4<f32>(q, 0.0, 0.0);
        flash.normal = to_eye;
        flash.own = vec2<f32>(first.w, time);
        flash.first = first.rgb;
        flash.second = second.rgb;
        return flash;
    }
    let u = max(wrap_head(time, band) - s * WRAP_LONG, 0.0);
    let lying = smoothstep(0.65, 1.2, u);
    let angle = wrap_angle(u, band, second.w);
    let way = vec3<f32>(cos(angle), sin(angle), 0.0);
    let chest = touch.xyz - vec3<f32>(cos(second.w), sin(second.w), 0.0) * WRAP_PUSH * tall - feet.xyz;
    let over = wrap_over(u, band, second.w, time, tall, chest);
    let wide = mix(0.105, 0.3, lying) * tall * 0.55 * smoothstep(0.0, 0.3, s) * (1.0 - 0.45 * s);
    let up = normalize(mix(vec3<f32>(0.0, 0.0, 1.0), way + vec3<f32>(0.0, 0.0, 0.12), lying));
    // all of it leaves the place the gift touched
    let open = smoothstep(0.0, 0.5, time);
    let world = mix(touch.xyz, feet.xyz + over, open) + up * (c.y * wide * (0.25 + 0.75 * open));
    var out: WrapOut;
    out.clip = world_clip(world);
    out.world = world;
    out.at = vec4<f32>(s, c.y, u, lying);
    out.own = vec2<f32>(band, time);
    out.normal = normalize(cross(wrap_over(u + 0.01, band, second.w, time, tall, chest) - over, up));
    out.first = first.rgb;
    out.second = second.rgb;
    return out;
}

@fragment
fn fs_wrap(in: WrapOut) -> @location(0) vec4<f32> {
    if (in.own.x >= f32(WRAP_BANDS)) {
        let r = dot(in.at.xy, in.at.xy);
        let halo = pow(max(1.0 - r, 0.0), 3.0);
        let core = exp(-r * 26.0);
        let close = smoothstep(0.25, 0.9, distance(frame.camera_pos.xyz, in.world));
        let flash = mix(in.first, vec3<f32>(1.0), 0.2) * halo * 0.4 + mix(in.first, vec3<f32>(1.0), 0.75) * core * 0.9;
        return vec4<f32>(flash * wrap_flash(in.own.y) * close, 0.0);
    }
    let s = in.at.x;
    let x = in.at.y;
    let u = in.at.z;
    let lying = in.at.w;
    let time = in.own.y;
    // threads that run along it, drifting apart
    let bent = x + 0.16 * sin(u * 11.0 + in.own.x * 4.0 - time * 2.3);
    let fine = 0.5 + 0.5 * sin(bent * 15.0 + 2.2 * sin(u * 5.0 + time));
    let broad = 0.5 + 0.5 * sin(bent * 5.3 - u * 6.0 + in.own.x * 1.7);
    let soft = (1.0 - x * x) * (1.0 - x * x);
    let line = bent * 5.0;
    let heart = exp(-line * line) * (1.0 - lying);
    let tone = mix(in.first, in.second, smoothstep(0.1, 0.95, u * 0.62 + s * 0.35 + x * 0.12));
    // thinner and thinner over the ground, gone before it stops
    let left = wrap_shown(s) * (1.0 - smoothstep(1.05, 1.95, u)) * (1.0 - smoothstep(0.62, 0.95, time / WRAP_LASTS));
    let near = smoothstep(0.25, 0.9, distance(frame.camera_pos.xyz, in.world));
    // (faded where it meets what is solid, over a few centimetres: a wall
    // beside them does not cut it)
    let screen = screen_uv(in.clip.xy);
    let depth = scene_depth_at(screen);
    var clear = 1.0;
    if (depth > 0.0) {
        let solid = distance(world_from_depth(screen, depth), frame.camera_pos.xyz);
        clear = clamp((solid - distance(in.world, frame.camera_pos.xyz)) / 0.09, 0.0, 1.0);
    }
    let sheet = soft * (0.3 + 0.45 * broad + 0.25 * fine * broad);
    let glow = tone * (sheet * 1.15) + mix(tone, vec3<f32>(1.0), 0.25) * heart * 0.55;
    // where it turns to go behind them it is seen edge on: thinner and thinner
    // there, not cut
    let facing = abs(dot(normalize(in.normal), normalize(frame.camera_pos.xyz - in.world)));
    let turned = mix(smoothstep(0.05, 0.75, facing), smoothstep(0.03, 0.4, facing), lying * lying);
    let there = left * near * clear * turned * wrap_gathered(u) * wrap_dawn(time) * WRAP_BRIGHT;
    return vec4<f32>(glow * there, sheet * 0.3 * there);
}
