
// Keep a one-pixel strip inside each real triangle edge. Screen-linear
// barycentrics change at a constant rate perpendicular to each edge.
// The fill rasterizer supplies exactly the surface depth at that sample.
@fragment
fn fs_selection_wire(in: VsOut, @builtin(barycentric_no_perspective) bary: vec3<f32>) -> @location(0) vec4<f32> {
    let dx = dpdx(bary);
    let dy = dpdy(bary);
    if (all(bary * bary > dx * dx + dy * dy)) {
        discard;
    }
    return debug_flat_color(in);
}
