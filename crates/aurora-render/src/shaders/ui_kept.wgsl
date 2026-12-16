// A mesh of the interface kept on the GPU between frames (ui_kept.rs):
// egui's vertices as they are, without a texture, each drawn where `place`
// puts it on the screen.
//
// The colour is what egui-wgpu makes of an untextured vertex: its colour,
// premultiplied and gamma-encoded, written as it is on a surface that is
// not sRGB and decoded first on one that is. Its dithering is left out: it
// leaves a flat colour as it is, and these meshes have nothing else but the
// one point of their soft sides.

struct Locals {
    // where the mesh's origin goes on the screen, in points, and where a
    // step of one along its x and along its y takes it
    at: vec2<f32>,
    x: vec2<f32>,
    y: vec2<f32>,
    // the surface, in points
    screen: vec2<f32>,
    // what the painter's opacity makes of a colour
    fade: vec4<f32>,
}
@group(0) @binding(0) var<uniform> locals: Locals;

struct Shaded {
    @builtin(position) position: vec4<f32>,
    // premultiplied, gamma-encoded
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) color: u32) -> Shaded {
    let on_screen = locals.at + pos.x * locals.x + pos.y * locals.y;
    // the four bytes of the colour, red first
    let bytes = vec4<u32>(color, color >> 8u, color >> 16u, color >> 24u) & vec4<u32>(255u);
    var out: Shaded;
    out.position = vec4<f32>(
        2.0 * on_screen.x / locals.screen.x - 1.0,
        1.0 - 2.0 * on_screen.y / locals.screen.y,
        0.0,
        1.0,
    );
    out.color = vec4<f32>(bytes) / 255.0 * locals.fade;
    return out;
}

@fragment
fn fs_gamma(in: Shaded) -> @location(0) vec4<f32> {
    return in.color;
}

@fragment
fn fs_linear(in: Shaded) -> @location(0) vec4<f32> {
    // the sRGB transfer function, which the surface applies back
    let encoded = in.color.rgb;
    let low = encoded / 12.92;
    let high = pow((encoded + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, encoded < vec3<f32>(0.04045)), in.color.a);
}
