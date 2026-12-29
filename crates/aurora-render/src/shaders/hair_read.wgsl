// The first rows hold the base vertex, vertex count and first output
// row of each worn face. A frame without jobs binds one zero row.
fn hair_row(record: u32, vertex: u32) -> u32 {
    if (record >= arrayLength(&hair_result)) { return 0u; }
    let face = hair_result[record];
    let local = vertex - face.x;
    if (local >= face.y) { return 0u; }
    return face.z + 2u * local;
}
