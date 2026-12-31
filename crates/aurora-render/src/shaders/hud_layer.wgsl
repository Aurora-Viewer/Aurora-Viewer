// The HUDs of a cut-out photo (hud_layer.rs), laid over it. The photo holds
// straight alpha: a pixel's color is its own, whatever its coverage. The
// HUDs were drawn over nothing: their color is multiplied by theirs.

@group(0) @binding(0) var photo: texture_2d<f32>;
@group(0) @binding(1) var huds: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_over(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(at.xy);
    let over = textureLoad(huds, p, 0);
    // (the photo stays as it is, to the bit, where no HUD is)
    if (over.a <= 0.0) { discard; }
    let under = textureLoad(photo, p, 0);
    let rest = under.a * (1.0 - over.a);
    let alpha = over.a + rest;
    return vec4<f32>((over.rgb + under.rgb * rest) / alpha, alpha);
}
