
// Fitted finger pressure in skeleton space. One bound followed by up to
// five records per hand. Shared by raster, motion vectors and ray tracing.
// Keep the CPU collision surface in soft_surface.rs in step with this.
fn finger_offset(base: u32, counts: vec2<f32>, p: vec3<f32>, comp: vec4<f32>, use_prev: bool) -> vec3<f32> {
    var offset = vec3<f32>(0.0);
    var weight = 0.0;
    for (var hand = 0u; hand < 2u; hand++) {
        let count = min(u32(counts[hand]), 5u);
        if (count == 0u) { continue; }
        let start = base + AVATAR_FINGER_CONTACTS + hand * 4u;
        let bound = finger_word(start, 0u, use_prev);
        let delta = p - bound.xyz;
        if (dot(delta, delta) > bound.w * bound.w) { continue; }
        for (var i = 0u; i < count; i++) {
            let center = finger_word(start, 1u + i * 3u, use_prev);
            let d = p - center.xyz;
            if (dot(d, d) > 0.063 * 0.063) { continue; }
            let normal = finger_word(start, 2u + i * 3u, use_prev);
            let axis = finger_word(start, 3u + i * 3u, use_prev);
            let z = dot(d, normal.xyz);
            let tangent = d - normal.xyz * z;
            let along = dot(tangent, axis.xyz);
            let u = max(dot(tangent, tangent) - along * along, 0.0) * normal.w;
            if (u >= 1.0 || abs(z) >= 0.031) { continue; }
            let t = 1.0 - u;
            let bell = t * t * (1.0 - smoothstep(0.008, 0.031, abs(z)));
            let gain = comp[min(u32(axis.w), 3u)];
            offset -= normal.xyz * (center.w * gain * bell * (1.0 - 1.90 * u));
            // Vanishing pressure cannot dilute a neighbouring mark.
            weight += bell * smoothstep(0.0, 0.0015, center.w);
        }
    }
    // The same soft maximum used for broad contacts, independently.
    let h = max(0.25 - abs(weight - 1.0), 0.0) * 4.0;
    return offset / (max(weight, 1.0) + 0.0625 * h * h);
}
