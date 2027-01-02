// Partition single-instance PRE1 opaque draws into up to 32 pairs of
// ordinary and shared-weight ranges, in their original order. Dispatch
// the same kernel three times, (2 * spare regions,1,1), (1,1,1) and (1,32,1).
// The original list is untouched for picks, occlusion and later passes.
//
// Buffer layout is shared with skin_depth.rs and gpu_cull.rs.
// The last PRE2 region is scratch until phase two. Its first 96 words are
// the draw triples. 96 stores the borrowed region count, 97..128 hold packed bases and 129 the unsplit tail.
// 160..2207 hold eligibility and 2304..2304+2*count hold candidate details.
// For cap >= 4096 this is strictly less than a region of 5*cap words.
@group(0) @binding(0) var<storage, read_write> words: array<u32>;
@group(0) @binding(1) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read> records: array<u32>;
@group(0) @binding(3) var<storage, read_write> weights: array<u32>;
@group(0) @binding(4) var<storage, read_write> bakes: array<u32>;
@group(0) @binding(5) var<storage, read> poses: array<mat4x4<f32>>;
const PRE1: u32 = 35u;
const PRE2: u32 = 39u;
const COUNT1: u32 = 38u;
const REGIONS: u32 = 43u;
const WIDTH: u32 = 5u;
const RECORD_WORDS: u32 = 80u;
const HAIR: u32 = 76u;
const AVATAR_SOFT_DEFORM: u32 = 277u;
const AVATAR_SOFT_MARK: f32 = -3.0;
const FLAGS: u32 = 36u;
const RIG: u32 = 4224u;
const TEST: u32 = 13536u;
const MIN_INDICES: u32 = 24576u;

const COUNT_KEYS: u32 = 65u;
const COUNT_JOBS: u32 = 66u;
const COUNT_TRIS: u32 = 67u;
const MASK_AT: u32 = 160u;
const CAND_AT: u32 = 2304u;
// Separate dispatches reuse these arrays. 9216 bytes per workgroup.
var<workgroup> bins: array<atomic<u32>, 128>;
var<workgroup> scratch: array<u32, 2048>;
var<workgroup> ranges: array<vec4<u32>, 32>;

// Equal skin weights only imply equal transforms before physics. Hair
// cards and contact offsets depend on each vertex's position. Keep them
// in the ordinary depth pass without changing draw order.
fn shareable_pose(rec: u32) -> bool {
    let base = rec * RECORD_WORDS;
    if (records[base + HAIR] != 0u || records[base + HAIR + 3u] != 0u) {
        return false;
    }
    let soft = records[base + FLAGS + 1u] + AVATAR_SOFT_DEFORM;
    return soft < arrayLength(&poses) && poses[soft][3][3] != AVATAR_SOFT_MARK;
}

fn candidate(at: u32, dest: u32) -> bool {
    var a = 0u;
    var b = weights[0];
    let key = words[at+3u];
    while (a < b) {
        let c = (a + b) / 2u;
        let off = weights[1] + 8u*c;
        if (key < weights[off]) { b = c; }
        else if (key > weights[off]) { a = c+1u; }
        else {
            if (weights[off+1u] != words[at+2u] || weights[off+2u] != words[at]) { return false; }
            let n = weights[off+6u];
            if (weights[off+3u] != weights[off+7u] || n == 0u) { return false; }
            // Addressed by command rank, never by allocation order.
            words[dest] = n;
            words[dest+1u] = off;
            return true;
        }
    }
    return false;
}

@compute @workgroup_size(128)
fn runs(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) id: vec3<u32>,
        @builtin(num_workgroups) size: vec3<u32>) {
    let cap = arrayLength(&words) / (REGIONS * WIDTH);
    let src = PRE1 * cap;
    let dst = PRE2 * cap;
    let head = (PRE2 + 3u) * cap * WIDTH;
    let available = min(atomicLoad(&counts[COUNT1]), cap);
    let count = min(available, 65536u);

    // Dispatch 1. Each workgroup owns every Pth 128-command block. Produce
    // all live mask words, including zeros, without a clear or global atomics.
    if (size.x > 1u) {
        if (id.x == 0u && lane == 0u) { words[head+96u] = size.x / 2u; words[head+129u] = available-count; }
        var k = lane >> 5u;
        for (var i = 128u*id.x + lane; i < count; i += 128u*size.x) {
            let at = (src + i)*WIDTH;
            if (words[at] >= MIN_INDICES && words[at+1u] == 1u) {
                let rec = words[at+4u];
                if (rec < 262144u
                    && rec < arrayLength(&records)/RECORD_WORDS
                    && (records[rec*RECORD_WORDS+FLAGS] & TEST) == RIG
                    && shareable_pose(rec)
                    && candidate(at, head + CAND_AT + i*2u)) {
                    atomicOr(&bins[k], 1u << (lane & 31u));
                }
            }
            k += 4u;
        }
        workgroupBarrier();
        let q = (lane >> 2u)*size.x*4u + id.x*4u + (lane & 3u);
        if (q*32u < count) {
            words[head+MASK_AT+q] = atomicLoad(&bins[lane]);
        }
        return;
    }

    // Dispatch 3. Every workgroup copies its ranges and emits the associated
    // point draws and links. The first ordinary prefix is always read in place.
    if (size.y > 1u) {
        let step = min(4096u, (2u * cap)/size.y) & ~31u;
        let pair = id.y;
        let pos = head + 3u * pair;
        let first = words[pos];
        let normal = words[pos + 1u];
        let fast = words[pos + 2u];
        // Pair zero reads the entire ordinary prefix directly from PRE1.
        let skip = select(0u, normal * WIDTH, pair == 0u);
        for (var i = skip + lane; i < normal * WIDTH; i += 128u) {
            words[(dst + pair * step) * WIDTH + i] = words[(src + first) * WIDTH + i];
        }
        let i = first + normal + lane;
        let pos15 = head + CAND_AT + 2u*i;
        if (lane < fast) {
            scratch[lane] = words[pos15];
        }
        workgroupBarrier();
        if (lane < fast) {
            let bases = words[head + 97u + pair];
            let job = (bases >> 16u) + lane;
            let j = job*WIDTH;
            var m = bases & 65535u;
            for (var k = 0u; k < lane; k++) { m += scratch[k]; }
            let at = (src + i)*WIDTH;
            let rec = words[at+4u];
            let off = words[pos15+1u];
            // Only our two private single-instance draws carry the job index.
            // At most 18 bits of record and eight bits of job, no instance VBs.
            let instance = (rec << 8u) | job;
            let copy_at = (dst + 2u*cap + pair*32u + lane)*WIDTH;
            for (var k = 0u; k < 4u; k++) { words[copy_at+k] = words[at+k]; }
            words[copy_at+4u] = instance;
            bakes[j] = scratch[lane];
            bakes[j+1u] = 1u;
            bakes[j+2u] = weights[off+5u];
            bakes[j+3u] = words[at+3u];
            bakes[j+4u] = instance;
            // vs_key_depth only uses the rank, the normal-map sentinel
            // and FLAG_PBR after the model has been computed. Bit 31 is zero.
            let base = rec * RECORD_WORDS;
            let rank = records[base+FLAGS+3u] & 0x07000000u;
            let pbr = (records[base+FLAGS] & 8u) << 16u;
            let mapped = select(0u, 65536u, records[base+33u] != 1u);
            weights[4u+job*2u] = (m+1u) | rank | pbr | mapped | select(0u, 1048576u, scratch[lane] > 256u);
            weights[5u+job*2u] = weights[off+4u];
            atomicAdd(&counts[COUNT_TRIS], words[at]/3u);
        }
        return;
    }

    // Dispatch 2. A single workgroup visits one word per 32 commands.
    // Count run starts within each 32-bit word.
    let limit = 32u;
    let step = min(4096u, (2u * cap)/limit) & ~31u;
    let groups = (count + step - 1u) / step;
    for (var q = lane; q*32u < count; q += 128u) {
        let b = words[head+MASK_AT+q];
        scratch[q] = b;
        if (b != 0u) {
            atomicAdd(&bins[q*32u/step], countOneBits(b & ~(b << 1u)));
        }
    }
    workgroupBarrier();
    let first = lane * step;
    let end = min(first + step, count);
    var skip_groups = 0u;
    while (skip_groups < groups && atomicLoad(&bins[skip_groups]) == 0u) {
        skip_groups++;
    }
    if (skip_groups == groups && lane == 0u) {
        ranges[0] = vec4<u32>(0u, count, 0u, 0u);
    }
    if (lane >= skip_groups && lane < groups) {
        // Reserve one ordinary tail per active interval. Only accepted runs
        // spend the remaining pairs. Each fast range is at most 32 commands.
        let row = lane - skip_groups;
        let budget = limit - (groups - skip_groups);
        var prior = 0u;
        for (var j = skip_groups; j < lane; j++) { prior += atomicLoad(&bins[j]); }
        var taken = min(prior, budget);
        var start = select(first, 0u, row == 0u);
        for (var i = first; i < end && taken < budget; i += 32u) {
            var b = scratch[i >> 5u];
            while (b != 0u && taken < budget) {
                let lo = countTrailingZeros(b);
                let len = countTrailingZeros(~(b >> lo));
                let at = i + lo;
                ranges[row + taken] = vec4<u32>(start, at - start, len, 0u);
                start = at + len;
                taken++;
                if (lo + len >= 32u) { break; }
                b &= 0xffffffffu << (lo + len);
            }
        }
        ranges[row + taken] = vec4<u32>(start, end - start, 0u, 0u);
    }
    workgroupBarrier();

    // The eligibility bitset is dead. Reuse it for parallel cost gathering.
    for (var k = lane; k < limit*32u; k += 128u) {
        let p = k >> 5u;
        let i = k & 31u;
        let r = ranges[p];
        if (i < r.z) {
            let nkeys = words[head + CAND_AT + 2u*(r.x+r.y+i)];
            scratch[k] = nkeys;
            atomicAdd(&bins[p+32u], nkeys);
        }
    }
    workgroupBarrier();
    if (lane == 0u) {
        let matrix_limit = min(65535u, words[head+96u] * cap * 5u / 16u);
        let job_limit = min(256u, arrayLength(&bakes) / WIDTH);
        var matrices = 0u;
        var jobs = 0u;
        for (var p = 0u; p < limit; p++) {
            let r = ranges[p];
            let total = atomicLoad(&bins[p+32u]);
            let bases = matrices | (jobs << 16u);
            var kept = 0u;
            if (r.z <= job_limit-jobs && total <= matrix_limit-matrices) {
                kept = r.z;
                matrices += total;
                jobs += kept;
            } else {
                // In a saturated interval admit exactly a suffix.
                while (kept < r.z && jobs < job_limit) {
                    let cost = scratch[p*32u + r.z - 1u - kept];
                    if (cost > matrix_limit-matrices) { break; }
                    matrices += cost;
                    jobs++;
                    kept++;
                }
            }
            ranges[p] = vec4<u32>(r.x, r.y + r.z - kept, kept, bases);
        }
        atomicStore(&counts[COUNT_KEYS], matrices);
        atomicStore(&counts[COUNT_JOBS], jobs);
    }
    workgroupBarrier();
    if (lane < limit) {
        let r = ranges[lane];
        let pos = head + 3u * lane;
        words[pos] = r.x;
        words[pos+1u] = r.y;
        words[pos+2u] = r.z;
        words[head+97u+lane] = r.w;
    }
}
