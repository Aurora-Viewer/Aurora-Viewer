// The interface on a generated frame (fg_interface.rs): NGX's or AMD's frame,
// with what the renderer drew between the world and the windows (HUD
// attachments, vision overlays) taken from the real frame where it drew, then
// the windows over it with their own transparency, a dragged one where this
// frame has it. Every input holds the window's 8-bit values as they are.

struct Shown {
    // how far the dragged window still is from where the real frame has it
    // (pixels, to the real frame's place)
    shift: vec2<i32>,
    // 1 with a dragged window
    moving: u32,
    pad: u32,
    // where the real frame has it (left, top, right, bottom), outside the
    // image too
    at: vec4<i32>,
};

@group(0) @binding(0) var<uniform> shown: Shown;
// the real frame's window image right before the windows, and before what is
// drawn between the world (with its labels) and them: they differ where a HUD
// attachment or an overlay is
@group(0) @binding(1) var before_windows: texture_2d<f32>;
@group(0) @binding(2) var world: texture_2d<f32>;
@group(0) @binding(3) var between: texture_2d<f32>;
// the windows alone, premultiplied: those that stay, then the dragged one
@group(0) @binding(4) var still_layer: texture_2d<f32>;
@group(0) @binding(5) var moving_layer: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    let real = textureLoad(before_windows, at, 0).rgb;
    var c = textureLoad(between, at, 0).rgb;
    if any(real != textureLoad(world, at, 0).rgb) {
        c = real;
    }
    let still = textureLoad(still_layer, at, 0);
    c = still.rgb + c * (1.0 - still.a);
    if shown.moving != 0u {
        let source = at + shown.shift;
        // (the part of the window beyond the viewer's edge was not drawn: its
        // pixels at the edge stand for it, a few on the way across)
        let inside = clamp(source, vec2<i32>(0), vec2<i32>(textureDimensions(moving_layer)) - 1);
        if all(source == inside) || (all(source >= shown.at.xy) && all(source < shown.at.zw)) {
            let moved = textureLoad(moving_layer, inside, 0);
            c = moved.rgb + c * (1.0 - moved.a);
        }
    }
    return vec4<f32>(c, 1.0);
}
