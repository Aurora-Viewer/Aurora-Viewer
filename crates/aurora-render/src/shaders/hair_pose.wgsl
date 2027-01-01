
// Appended to the production scene module so the compute pass calls the
// same solver as inline hair. Groups 0 and 1 here see only these buffers
// and records, palettes, skin_binds and prev_palettes from common.wgsl.
@group(0) @binding(50) var<storage, read> hair_vertices: array<u32>;
@group(0) @binding(51) var<storage, read> hair_skin: array<u32>;
@group(0) @binding(52) var<storage, read> hair_jobs: array<vec4<u32>>;
@group(0) @binding(53) var<storage, read_write> hair_output: array<vec4<u32>>;

@compute @workgroup_size(64)
fn cs_hair_pose(@builtin(global_invocation_id) id: vec3<u32>) {
    let header = hair_jobs[0];
    if (id.x >= header.z) { return; }
    var lo = 1u;
    var hi = header.x;
    while (lo < hi) {
        let mid = (lo + hi + 1u) / 2u;
        if (hair_jobs[mid].w <= id.x) { lo = mid; } else { hi = mid - 1u; }
    }
    let job = hair_jobs[lo];
    let rec = records[job.x];
    if (!has_hair_physics(rec, false)) { return; }
    let vertex = job.y + (id.x - job.w);
    let p = vertex * 6u;
    var input: VsIn;
    input.instance = job.x;
    input.vertex = vertex;
    input.pos = bitcast<vec3<f32>>(vec3<u32>(hair_vertices[p], hair_vertices[p+1u], hair_vertices[p+2u]));
    if (rec.hair.x == 1u) {
        let s = vertex * 3u;
        let j = hair_skin[s];
        input.joints = vec4<u32>(j, j >> 8u, j >> 16u, j >> 24u) & vec4<u32>(255u);
        input.weights = vec4<f32>(unpack2x16unorm(hair_skin[s+1u]), unpack2x16unorm(hair_skin[s+2u]));
    }
    let vp = vec4<f32>(vertex_position(rec, input), 1.0);
    let he = eval_hair_skel(rec, input, vp, rec.model, false, true);
    let out = header.y + 2u * id.x;
    hair_output[out] = bitcast<vec4<u32>>(vec4<f32>(he.pos, 1.0));
    hair_output[out + 1u] = bitcast<vec4<u32>>(vec4<f32>(he.rot, 0.0));
    if (vertex == job.y) {
        // Directory is indexed by instance, even when two wearers use
        // exactly the same range of vertices. Zero count means a miss.
        hair_output[job.x] = vec4<u32>(job.y, job.z, out, 0u);
    }
}
