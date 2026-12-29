// Enhanced water's finer wind-sea maps, on the GPU (water_ocean_gpu.rs):
// the short cascade's waves again on a grid four times finer, and a finest
// cascade of the ripples past them (some 4 cm to 0.43 m), from the initial
// spectrum the CPU lays out (water_fft.rs `FineSpectrum`), evolved to the
// frame's time, brought back by inverse FFTs in workgroup memory, unpacked
// into the maps the surface's normals and folds read (common.wgsl
// `water_fx_fine`), and their mips.
// The fields and their packing are the CPU's (water_fft.rs `field`).

struct OceanParams {
    // time (s, modulo the loop), chop, scale, unused
    time: vec4<f32>,
    // wind toward xy (unit), the cascades' tiles (m)
    wind: vec4<f32>,
};

const N: u32 = 256u;
const G: f32 = 9.81;
const TAU: f32 = 6.283185307;
// water_fft.rs OCEAN_LOOP
const LOOP: f32 = 1024.0;

@group(0) @binding(0) var<uniform> params: OceanParams;
@group(0) @binding(1) var h0: texture_2d_array<f32>;
@group(0) @binding(2) var<storage, read_write> fields: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> spare: array<vec2<f32>>;
@group(0) @binding(4) var maps: texture_storage_2d_array<rgba16float, write>;

fn at(cascade: u32, field: u32, x: u32, y: u32) -> u32 {
    return ((cascade * 4u + field) * N + y) * N + x;
}

fn frequency(i: u32) -> f32 {
    return select(f32(i), f32(i) - f32(N), i >= N / 2u);
}

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

fn times_i(a: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(-a.y, a.x);
}

// water_fft.rs `omega`: with surface tension (TENSION_L2), on the loop's
// lattice
fn omega(len: f32) -> f32 {
    let step = TAU / LOOP;
    return floor(sqrt(G * len * (1.0 + len * len * 7.42e-6)) / step) * step;
}

// The four packed fields of each cascade at the frame's time:
// 0 (Dx, Dy), 1 (h, ∂Dx/∂y), 2 (∂h/∂x, ∂h/∂y), 3 (∂Dx/∂x, ∂Dy/∂y).
@compute @workgroup_size(16, 16, 1)
fn cs_spectrum(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = id.z;
    let tile = select(params.wind.z, params.wind.w, c == 1u);
    let k = vec2<f32>(frequency(id.x), frequency(id.y)) * (TAU / tile);
    let len = length(k);
    var out = array<vec2<f32>, 4>(vec2<f32>(0.0), vec2<f32>(0.0), vec2<f32>(0.0), vec2<f32>(0.0));
    if (len > 1e-6) {
        let pair = textureLoad(h0, vec2<i32>(id.xy), i32(c), 0);
        // (the phase in turns first: the time is already within the loop)
        let turns = fract(omega(len) * params.time.x / TAU);
        let phase = turns * TAU;
        let e = vec2<f32>(cos(phase), sin(phase));
        let scale = params.time.z;
        let chop = params.time.y;
        // (h0(k) e^{-iωt} + conj(h0(-k)) e^{iωt}: the waves travel along
        // k, downwind, as water_fft.rs `field`)
        let h = (cmul(pair.xy, vec2<f32>(e.x, -e.y)) + cmul(pair.zw, e)) * scale;
        let ih = times_i(h) * (chop / len);
        out[0] = ih * k.x + times_i(ih * k.y);
        out[1] = h + times_i(h * (-k.x * k.y * chop / len));
        out[2] = times_i(h) * k.x + times_i(times_i(h) * k.y);
        out[3] = h * (-k.x * k.x * chop / len) + times_i(h * (-k.y * k.y * chop / len));
    }
    for (var f = 0u; f < 4u; f++) {
        fields[at(c, f, id.x, id.y)] = out[f];
    }
}

var<workgroup> line: array<vec2<f32>, 256>;

fn reverse8(i: u32) -> u32 {
    return reverseBits(i) >> 24u;
}

// --- line_fft ---
// One inverse FFT of 256 in workgroup memory (water_fft.rs inverse_fft:
// e^{+i}, no 1/n), 128 threads a butterfly each per stage.
fn line_fft(t: u32) {
    for (var len = 2u; len <= N; len = len << 1u) {
        let half = len >> 1u;
        let j = t % half;
        let i0 = (t / half) * len + j;
        let i1 = i0 + half;
        let angle = TAU * f32(j) / f32(len);
        let w = vec2<f32>(cos(angle), sin(angle));
        let a = line[i0];
        let b = cmul(line[i1], w);
        line[i0] = a + b;
        line[i1] = a - b;
        workgroupBarrier();
    }
}

// Rows: `fields` into `spare`. One workgroup per row of each field.
@compute @workgroup_size(128, 1, 1)
fn cs_rows(@builtin(local_invocation_id) local: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let t = local.x;
    let y = group.x;
    let slot = group.y;
    let base = (slot * N + y) * N;
    line[reverse8(t)] = fields[base + t];
    line[reverse8(t + 128u)] = fields[base + t + 128u];
    workgroupBarrier();
    line_fft(t);
    spare[base + t] = line[t];
    spare[base + t + 128u] = line[t + 128u];
}

// Columns: `spare` back into `fields`.
@compute @workgroup_size(128, 1, 1)
fn cs_columns(@builtin(local_invocation_id) local: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let t = local.x;
    let x = group.x;
    let slot = group.y;
    let base = slot * N * N + x;
    line[reverse8(t)] = spare[base + t * N];
    line[reverse8(t + 128u)] = spare[base + (t + 128u) * N];
    workgroupBarrier();
    line_fft(t);
    fields[base + t * N] = line[t];
    fields[base + (t + 128u) * N] = line[t + 128u];
}
// --- line_fft end ---

// The maps (layers: per cascade its displacement then its slopes). (The
// foam the folds leave, which a fifth layer held, is the CPU's alone:
// water_fft.rs `Ocean::linger`; the surface never read the GPU's.)
@compute @workgroup_size(16, 16, 1)
fn cs_unpack(@builtin(global_invocation_id) id: vec3<u32>) {
    for (var c = 0u; c < 2u; c++) {
        let f0 = fields[at(c, 0u, id.x, id.y)];
        let f1 = fields[at(c, 1u, id.x, id.y)];
        let f2 = fields[at(c, 2u, id.x, id.y)];
        let f3 = fields[at(c, 3u, id.x, id.y)];
        textureStore(maps, vec2<i32>(id.xy), i32(2u * c), vec4<f32>(f0, f1));
        textureStore(maps, vec2<i32>(id.xy), i32(2u * c + 1u), vec4<f32>(f2, f3));
    }
}
