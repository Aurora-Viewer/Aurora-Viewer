// The way the light of a gift goes round who receives it (gift_light.rs):
// shared by the bands in the air (gift_light.wgsl) and by the light they lay
// on the resident and the ground (ui_pulse.wgsl), so that both are one light.
//
// A band winds down the body, then opens over the ground. Where a point of it
// is on that way is `u`: 0 where it starts, 1 at the feet, more beyond.

const WRAP_TAU: f32 = 6.2831853;
const WRAP_BANDS: u32 = 3u;
// how long it all lasts (s), and how much of the way a band covers
const WRAP_LASTS: f32 = 4.4;
const WRAP_LONG: f32 = 0.66;
// where the way ends, and how far from the feet that is (m)
const WRAP_END: f32 = 2.2;
const WRAP_OUT: f32 = 1.3;
// how far before the middle of the chest the light touches them, against how
// tall they are
const WRAP_PUSH: f32 = 0.08;
// how bright the bands are: a hint of the way the light takes, less than the
// flash and what it does on the ground
const WRAP_BRIGHT: f32 = 0.45;

// Where the head of a band is, `time` seconds in: it only ever slows down.
fn wrap_head(time: f32, band: f32) -> f32 {
    let t = clamp((time - 0.09 * band) / (WRAP_LASTS - 0.3), 0.0, 1.0);
    return WRAP_END * (1.0 - pow(1.0 - t, 1.3));
}

// How high it starts, for a chest `high` up: round it.
fn wrap_start(band: f32, high: f32) -> f32 {
    return high * (1.05 - 0.08 * band);
}

// Where the middle of the body is at a height, for a chest that is `lean`
// aside of the feet and `high` over them.
fn wrap_axis(up: f32, lean: vec2<f32>, high: f32) -> vec2<f32> {
    return lean * clamp(up / max(high, 0.1), 0.0, 1.2);
}

fn wrap_height(u: f32) -> f32 {
    return 1.0 - smoothstep(0.0, 1.05, u);
}

// The other way round: the `u` of a height (0 to 1).
fn wrap_at_height(h: f32) -> f32 {
    return 1.05 * (0.5 - sin(asin(clamp(2.0 * h - 1.0, -1.0, 1.0)) / 3.0));
}

// Around them, from the side the gift came from.
fn wrap_angle(u: f32, band: f32, side: f32) -> f32 {
    return side + WRAP_TAU * (band / f32(WRAP_BANDS) + 2.2 * (1.0 - exp(-1.1 * u)));
}

// How far from the middle of the body, against how tall they are, at a height
// (0 to 1): wider at the shoulders, the hips and the feet.
fn wrap_round(h: f32) -> f32 {
    let shoulders = (h - 0.78) / 0.13;
    let hips = (h - 0.5) / 0.12;
    return 0.15 + 0.045 * exp(-shoulders * shoulders) + 0.018 * exp(-hips * hips)
        + 0.05 * (1.0 - smoothstep(0.0, 0.25, h)) - 0.035 * smoothstep(0.86, 1.0, h);
}

// How far beyond the feet (m).
fn wrap_beyond(u: f32) -> f32 {
    return WRAP_OUT * pow(max(u - 0.75, 0.0) / (WRAP_END - 0.75), 1.3);
}

// The flash where the gift touches them, as the wave in the air leaves: there
// at once, gone in half a second.
fn wrap_flash(time: f32) -> f32 {
    return smoothstep(0.0, 0.1, time) * exp(-max(time - 0.1, 0.0) / 0.2);
}

// The bands come out of it: from nothing, while it dies.
fn wrap_dawn(time: f32) -> f32 {
    return smoothstep(0.12, 1.05, time);
}

// How strong the light is there: faint where it starts, it gathers on its way
// down and is whole as it reaches the ground.
fn wrap_gathered(u: f32) -> f32 {
    return mix(0.16, 1.0, smoothstep(0.05, 1.0, u));
}

// How much of a band there is `s` of the way from its head to its tail.
fn wrap_shown(s: f32) -> f32 {
    return smoothstep(0.0, 0.16, s) * (1.0 - smoothstep(0.35, 1.0, s));
}
