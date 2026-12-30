//! Measurement: what `mesh_lod::simplify` costs and how far its levels are
//! from the source, next to the meshoptimizer library on the same meshes
//! and the same triangle counts. The meshes are generated here (a smooth
//! sphere, a dense knot, an open terrain, a box with hard edges and two
//! materials, double-sided hair cards, a flat-shaded sphere, a body with
//! detached rivets), or read from a folder of mesh assets.
//!
//! Usage: lod_bench [--runs N] [--samples N] [--only <name>] [--uv <weight>]
//!        [--border <weight>] [--normal <weight>] [--detail <width>]
//!        [<folder of .mesh files>]
//!        lod_bench --model <file.glb|.gltf|.dae> [--errors e1,e2,...]
//!        [--relief <widths>] [--only <model name>]
//!        lod_bench --lighten [--workers N] [--errors e1,e2,...] [--runs N]
//!        [--only <name>] [--model <file> | <folder>]
//!
//! `--lighten` times the viewer's dense mesh setting with its own weights
//! and normal smoothing, including the decision to keep the original.
//! `--workers` (1 to 4) includes the owner and assumes the others are idle.
//! Times cover elapsed work on decoded faces after one warm-up per error,
//! excluding disk, GPU work and deallocation of the returned level.
//!
//! With `--model`: each model of the file as the viewer gets it once
//! uploaded (16-bit positions), against versions of its high level within
//! each error (fractions of its largest dimension; the normals averaged
//! over `--relief` times the error, as `repair` does): triangles kept,
//! time, distance between the surfaces, slide of the texture
//! (`deviation::measure`) and turn of the shading normals.
//!
//! Prints, per mesh and per level (1/4, 1/16 and 1/64 of the triangles):
//! the triangles reached, the time of the whole chain, and the distance
//! between the two surfaces (root mean square and largest, both ways, as a
//! fraction of the mesh's largest dimension). Build with `--release`.
use std::time::Instant;

use aurora_assets::MeshFace;
use aurora_assets::mesh_lod::{LodOptions, LodTarget, simplify};

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 { mul(a, 1.0 / l) } else { a }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / (1u64 << 24) as f32
    }
}

/// A grid of `nu` by `nv` quads over `f(u, v) -> (position, normal)`.
fn grid(nu: usize, nv: usize, f: impl Fn(f32, f32) -> (V3, V3)) -> MeshFace {
    let mut face = MeshFace::default();
    for j in 0..=nv {
        for i in 0..=nu {
            let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
            let (p, n) = f(u, v);
            face.positions.push(p);
            face.normals.push(n);
            face.uvs.push([u, v]);
        }
    }
    let row = nu + 1;
    for j in 0..nv {
        for i in 0..nu {
            let a = (j * row + i) as u16;
            let (b, c, d) = (a + 1, a + row as u16, a + row as u16 + 1);
            face.indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    face
}

fn append(into: &mut MeshFace, other: &MeshFace) {
    let base = into.positions.len() as u16;
    into.positions.extend_from_slice(&other.positions);
    into.normals.extend_from_slice(&other.normals);
    into.uvs.extend_from_slice(&other.uvs);
    into.indices.extend(other.indices.iter().map(|i| i + base));
}

fn sphere_at(center: V3, radius: f32, nu: usize, nv: usize) -> MeshFace {
    grid(nu, nv, |u, v| {
        let (a, b) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
        let n = [a.cos() * b.sin(), a.sin() * b.sin(), b.cos()];
        (add(center, mul(n, radius)), n)
    })
}

fn knot(nu: usize, nv: usize) -> MeshFace {
    let curve = |t: f32| -> V3 {
        let (p, q) = (2.0, 3.0);
        let r = 1.0 + 0.45 * (q * t).cos();
        [r * (p * t).cos(), r * (p * t).sin(), 0.45 * (q * t).sin()]
    };
    grid(nu, nv, |u, v| {
        let t = u * std::f32::consts::TAU;
        let c = curve(t);
        let tangent = normalize(sub(curve(t + 1e-3), c));
        let side = normalize(cross(tangent, [0.0, 0.0, 1.0]));
        let up = cross(side, tangent);
        let a = v * std::f32::consts::TAU;
        let n = add(mul(side, a.cos()), mul(up, a.sin()));
        (add(c, mul(n, 0.16)), n)
    })
}

fn terrain(n: usize) -> MeshFace {
    let height = |x: f32, y: f32| {
        let mut h = 0.0;
        let mut amp = 0.12;
        let mut freq = 3.0;
        for k in 0..5 {
            h += amp * ((x * freq + k as f32).sin() * (y * freq * 1.3 - k as f32).cos());
            amp *= 0.5;
            freq *= 2.1;
        }
        h
    };
    grid(n, n, |u, v| {
        let e = 1e-3;
        let p = [u, v, height(u, v)];
        let dx = [e, 0.0, height(u + e, v) - p[2]];
        let dy = [0.0, e, height(u, v + e) - p[2]];
        (p, normalize(cross(dx, dy)))
    })
}

/// A box whose sides are separate, bumpy grids: hard edges, one texture
/// island per side, the top and bottom on a second material.
fn hard_box(n: usize) -> Vec<MeshFace> {
    let mut faces = vec![MeshFace::default(), MeshFace::default()];
    let axes: [(V3, V3, V3); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    for (k, (normal, a, b)) in axes.into_iter().enumerate() {
        let side = grid(n, n, |u, v| {
            let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
            // bumps that fade out towards the edges, so the sides still meet
            let bump = 0.05 * (x * 9.0).sin() * (y * 7.0).cos() * (1.0 - x * x) * (1.0 - y * y);
            (add(mul(normal, 1.0 + bump), add(mul(a, x), mul(b, y))), normal)
        });
        append(&mut faces[usize::from(k >= 4)], &side);
    }
    faces
}

/// Curved strips, each drawn a second time from behind.
fn cards(count: usize, segments: usize) -> MeshFace {
    let mut face = MeshFace::default();
    let mut rng = Rng(7);
    for _ in 0..count {
        let root = [rng.next() - 0.5, rng.next() - 0.5, 0.5];
        let lean = [rng.next() - 0.5, rng.next() - 0.5, 0.0];
        let width = normalize([rng.next() - 0.5, rng.next() - 0.5, 0.0]);
        let strip = grid(1, segments, |u, v| {
            let down = add(root, add(mul(lean, v * v * 0.6), [0.0, 0.0, -v]));
            (add(down, mul(width, (u - 0.5) * 0.06)), normalize(cross(width, [0.0, 0.0, -1.0])))
        });
        append(&mut face, &strip);
        let mut back = strip.clone();
        for n in &mut back.normals {
            *n = mul(*n, -1.0);
        }
        for t in back.indices.chunks_mut(3) {
            t.swap(1, 2);
        }
        append(&mut face, &back);
    }
    face
}

/// Every triangle with its own three vertices and its own normal.
fn faceted(source: &MeshFace) -> MeshFace {
    let mut face = MeshFace::default();
    for t in source.indices.chunks(3) {
        let p: [V3; 3] = std::array::from_fn(|k| source.positions[usize::from(t[k])]);
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        if dot(n, n) == 0.0 {
            continue;
        }
        for (k, corner) in p.iter().enumerate() {
            face.indices.push(face.positions.len() as u16);
            face.positions.push(*corner);
            face.normals.push(n);
            face.uvs.push(source.uvs[usize::from(t[k])]);
        }
    }
    face
}

fn riveted() -> MeshFace {
    let mut face = sphere_at([0.0; 3], 1.0, 96, 64);
    let mut rng = Rng(3);
    for _ in 0..150 {
        let n = normalize([rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5]);
        append(&mut face, &sphere_at(mul(n, 1.01), 0.02, 8, 6));
    }
    face
}

struct Soup {
    positions: Vec<V3>,
    /// One a position, or none when a face has none.
    normals: Vec<V3>,
    triangles: Vec<[u32; 3]>,
}

fn soup(faces: &[MeshFace]) -> Soup {
    let scale = faces.iter().find_map(|f| f.normalized_scale).unwrap_or([1.0; 3]);
    let mut s = Soup {
        positions: Vec::new(),
        normals: Vec::new(),
        triangles: Vec::new(),
    };
    let with_normals = faces.iter().all(|f| f.normals.len() == f.positions.len());
    for f in faces {
        let base = s.positions.len() as u32;
        s.positions
            .extend(f.positions.iter().map(|p| [p[0] * scale[0], p[1] * scale[1], p[2] * scale[2]]));
        if with_normals {
            // (a normal goes through the inverse of the scale)
            s.normals.extend(
                f.normals
                    .iter()
                    .map(|n| normalize([n[0] / scale[0], n[1] / scale[1], n[2] / scale[2]])),
            );
        }
        s.triangles.extend(
            f.indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| [base + u32::from(t[0]), base + u32::from(t[1]), base + u32::from(t[2])]),
        );
    }
    s
}

fn closest_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    // Ericson, Real-Time Collision Detection, 5.1.5
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return add(b, mul(sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let denom = 1.0 / (va + vb + vc);
    add(a, add(mul(ab, vb * denom), mul(ac, vc * denom)))
}

/// Triangles in a uniform grid, for the distance from a point to a surface.
struct Finder<'a> {
    soup: &'a Soup,
    lo: V3,
    cell: f32,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl<'a> Finder<'a> {
    fn new(soup: &'a Soup) -> Self {
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for t in &soup.triangles {
            for &i in t {
                let p = soup.positions[i as usize];
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        let extent = (0..3).map(|k| hi[k] - lo[k]).fold(1e-6f32, f32::max);
        let cell = extent / 48.0;
        let dims: [usize; 3] = std::array::from_fn(|k| ((hi[k] - lo[k]) / cell) as usize + 1);
        let mut cells = vec![Vec::new(); dims[0] * dims[1] * dims[2]];
        for (t, tri) in soup.triangles.iter().enumerate() {
            let (mut a, mut b) = ([usize::MAX; 3], [0usize; 3]);
            for &i in tri {
                let p = soup.positions[i as usize];
                for k in 0..3 {
                    let c = (((p[k] - lo[k]) / cell) as usize).min(dims[k] - 1);
                    a[k] = a[k].min(c);
                    b[k] = b[k].max(c);
                }
            }
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        cells[(z * dims[1] + y) * dims[0] + x].push(t as u32);
                    }
                }
            }
        }
        Finder {
            soup,
            lo,
            cell,
            dims,
            cells,
        }
    }

    fn distance(&self, p: V3) -> f32 {
        self.nearest(p).0
    }

    /// The distance to the surface, the triangle nearest and the point on it.
    fn nearest(&self, p: V3) -> (f32, u32, V3) {
        let home: [i64; 3] = std::array::from_fn(|k| ((p[k] - self.lo[k]) / self.cell).floor() as i64);
        let mut best = f32::INFINITY;
        let mut found = (0u32, p);
        let reach = *self.dims.iter().max().unwrap_or(&1) as i64 + 1;
        for ring in 0..=reach + home.iter().map(|h| h.unsigned_abs() as i64).max().unwrap_or(0) {
            // every cell nearer than this ring has been searched
            if best.sqrt() <= (ring - 1).max(0) as f32 * self.cell {
                break;
            }
            for dz in -ring..=ring {
                for dy in -ring..=ring {
                    for dx in -ring..=ring {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != ring {
                            continue;
                        }
                        let c = [home[0] + dx, home[1] + dy, home[2] + dz];
                        if (0..3).any(|k| c[k] < 0 || c[k] >= self.dims[k] as i64) {
                            continue;
                        }
                        let index = (c[2] as usize * self.dims[1] + c[1] as usize) * self.dims[0] + c[0] as usize;
                        for &t in &self.cells[index] {
                            let [a, b, c] = self.soup.triangles[t as usize].map(|i| self.soup.positions[i as usize]);
                            let q = closest_on_triangle(p, a, b, c);
                            let d = sub(p, q);
                            if dot(d, d) < best {
                                best = dot(d, d);
                                found = (t, q);
                            }
                        }
                    }
                }
            }
        }
        (best.sqrt(), found.0, found.1)
    }
}

/// The normal of `soup` at point `q` of triangle `t`, interpolated from its
/// corners as the shading does (the face normal without normals).
fn normal_at(soup: &Soup, t: u32, q: V3) -> V3 {
    let tri = soup.triangles[t as usize];
    let [a, b, c] = tri.map(|i| soup.positions[i as usize]);
    if soup.normals.len() != soup.positions.len() {
        return normalize(cross(sub(b, a), sub(c, a)));
    }
    let n = cross(sub(b, a), sub(c, a));
    let area = dot(n, n).max(1e-30);
    let wa = dot(cross(sub(b, q), sub(c, q)), n) / area;
    let wb = dot(cross(sub(c, q), sub(a, q)), n) / area;
    let wc = 1.0 - wa - wb;
    let [na, nb, nc] = tri.map(|i| soup.normals[i as usize]);
    normalize(add(add(mul(na, wa), mul(nb, wb)), mul(nc, wc)))
}

/// How far the shading normals of `level` turn from those of `source`, in
/// degrees, at points spread over the source matched to the nearest point
/// of the level: the mean, the 99th percentile and the largest.
fn normal_turn(source: &Soup, level: &Soup, count: usize) -> (f32, f32, f32) {
    if source.triangles.is_empty() || level.triangles.is_empty() {
        return (f32::NAN, f32::NAN, f32::NAN);
    }
    let finder = Finder::new(level);
    let mut angles: Vec<f32> = samples_on(source, count)
        .into_iter()
        .map(|(t, p)| {
            let own = normal_at(source, t, p);
            let (_, lt, q) = finder.nearest(p);
            dot(own, normal_at(level, lt, q)).clamp(-1.0, 1.0).acos().to_degrees()
        })
        .collect();
    angles.sort_by(f32::total_cmp);
    let mean = angles.iter().sum::<f32>() / angles.len().max(1) as f32;
    let p99 = angles[(angles.len() * 99 / 100).min(angles.len() - 1)];
    (mean, p99, *angles.last().unwrap_or(&0.0))
}

/// Points spread over the surface, in proportion to the triangles' areas.
fn samples(soup: &Soup, count: usize) -> Vec<V3> {
    samples_on(soup, count).into_iter().map(|(_, p)| p).collect()
}

/// The same points, each with its triangle.
fn samples_on(soup: &Soup, count: usize) -> Vec<(u32, V3)> {
    let mut total = 0.0f64;
    let cumulative: Vec<f64> = soup
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| soup.positions[i as usize]);
            let n = cross(sub(b, a), sub(c, a));
            total += f64::from(dot(n, n).sqrt());
            total
        })
        .collect();
    let mut rng = Rng(11);
    (0..count)
        .map(|_| {
            let pick = f64::from(rng.next()) * total;
            let t = cumulative.partition_point(|&c| c < pick).min(soup.triangles.len() - 1);
            let [a, b, c] = soup.triangles[t].map(|i| soup.positions[i as usize]);
            let (mut u, mut v) = (rng.next(), rng.next());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            (t as u32, add(a, add(mul(sub(b, a), u), mul(sub(c, a), v))))
        })
        .collect()
}

/// Root mean square and largest distance between two surfaces, both ways.
fn deviation(a: &Soup, b: &Soup, count: usize) -> (f32, f32) {
    if a.triangles.is_empty() || b.triangles.is_empty() {
        return (f32::NAN, f32::NAN);
    }
    let (mut sum, mut worst, mut n) = (0.0f64, 0.0f32, 0usize);
    for (from, to) in [(a, b), (b, a)] {
        let finder = Finder::new(to);
        for p in samples(from, count) {
            let d = finder.distance(p);
            sum += f64::from(d * d);
            worst = worst.max(d);
            n += 1;
        }
    }
    ((sum / n as f64).sqrt() as f32, worst)
}

fn extent(soup: &Soup) -> f32 {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &soup.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (0..3).map(|k| hi[k] - lo[k]).fold(1e-9f32, f32::max)
}

fn best_of<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::INFINITY;
    let mut out = None;
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        let value = f();
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
        out = Some(value);
    }
    (best, out.expect("at least one run"))
}

fn bench_lighten(name: &str, faces: &[MeshFace], errors: &[f32], runs: usize) {
    let triangles: usize = faces.iter().map(|f| f.indices.len() / 3).sum();
    let runs = runs.max(1);
    let workers = rayon::current_num_threads();
    println!("\n{name}: {triangles} triangles, {runs} runs per error, pool size {workers}");
    for &error in errors {
        let mut times = Vec::new();
        let run = || {
            aurora_assets::mesh_lod::repair::lighten_with_helpers(std::hint::black_box(faces), error, || {
                rayon::current_num_threads().saturating_sub(1)
            })
        };
        let result = run().map(|l| (l.triangles, l.error));
        for _ in 0..runs {
            let start = Instant::now();
            let level = std::hint::black_box(run());
            times.push(start.elapsed());
            assert_eq!(result, level.map(|l| (l.triangles, l.error)));
        }
        times.sort_unstable();
        let millis = |i: usize| times[i].as_secs_f64() * 1e3;
        let median = (millis((runs - 1) / 2) + millis(runs / 2)) * 0.5;
        let p90 = millis(runs - runs / 10 - 1);
        let drawn = match result {
            Some((count, bound)) => format!("{count} triangles, estimated error {bound:.6}"),
            None => "kept as uploaded".to_owned(),
        };
        println!("  error {error:.6}: {drawn}, median {median:.3} ms, p90 {p90:.3} ms");
    }
}

fn bench(name: &str, faces: &[MeshFace], runs: usize, sample_count: usize, options: &LodOptions) {
    let source = soup(faces);
    let triangles = source.triangles.len();
    let size = extent(&source);
    let counts = [triangles / 4, triangles / 16, triangles / 64];
    let targets = counts.map(|max_triangles| LodTarget {
        max_triangles,
        max_error: f32::INFINITY,
    });
    let options = *options;
    let (ours_ms, levels) = best_of(runs, || simplify(faces, &targets, &options));
    println!(
        "\n{name}: {triangles} triangles, {} vertices, {} faces",
        source.positions.len(),
        faces.len()
    );
    println!(
        "  aurora chain        {ours_ms:8.2} ms  {:6.1} M tri/s",
        triangles as f64 / ours_ms / 1e3
    );
    // meshoptimizer, as the importer calls it: each level from the source.
    let indices: Vec<u32> = source.triangles.iter().flatten().copied().collect();
    let mut theirs = Vec::new();
    let mut theirs_ms = 0.0;
    for level in &levels {
        let target = level.triangles * 3;
        let (ms, out) = best_of(runs, || {
            meshopt::simplify_decoder(&indices, &source.positions, target, 1.0, meshopt::SimplifyOptions::None, None)
        });
        theirs_ms += ms;
        theirs.push(out);
    }
    println!(
        "  meshoptimizer x3    {theirs_ms:8.2} ms  {:6.1} M tri/s",
        triangles as f64 / theirs_ms / 1e3
    );
    // ... and its cheapest way to the same three levels: each from the one before.
    let (chained_ms, _) = best_of(runs, || {
        let mut current = indices.clone();
        for level in &levels {
            current = meshopt::simplify_decoder(
                &current,
                &source.positions,
                level.triangles * 3,
                1.0,
                meshopt::SimplifyOptions::None,
                None,
            );
        }
        current
    });
    println!(
        "  meshoptimizer chain {chained_ms:8.2} ms  {:6.1} M tri/s",
        triangles as f64 / chained_ms / 1e3
    );
    for (i, level) in levels.iter().enumerate() {
        let ours = soup(&level.faces);
        let (rms, worst) = deviation(&source, &ours, sample_count);
        let other = Soup {
            positions: source.positions.clone(),
            normals: Vec::new(),
            triangles: theirs[i].as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect(),
        };
        let (their_rms, their_worst) = deviation(&source, &other, sample_count);
        println!(
            "  1/{:<3} aurora {:7} tris  rms {:.5}  max {:.5}  (est {:.5}) | meshopt {:7} tris  rms {:.5}  max {:.5}",
            4usize.pow(i as u32 + 1),
            level.triangles,
            rms / size,
            worst / size,
            level.error,
            other.triangles.len(),
            their_rms / size,
            their_worst / size,
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut runs = 5;
    let mut sample_count = 20_000;
    let mut folder = None;
    let mut only: Option<String> = None;
    let mut options = LodOptions::default();
    let mut models = Vec::new();
    // the quantum of a position on 16 bits, then about the error of the
    // close views and of the lighter high level (`lod_error_budgets`)
    let mut errors = vec![0.000015f32, 0.00005, 0.0001, 0.0002, 0.0004, 0.0008];
    let mut relief = 10.0f32;
    let mut by_error = false;
    let mut lighten = false;
    let mut workers = 1usize;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lighten" => lighten = true,
            "--workers" => {
                i += 1;
                let Some(count) = args.get(i).and_then(|v| v.parse().ok()).filter(|n| (1..=4).contains(n)) else {
                    eprintln!("--workers expects a number from 1 to 4");
                    std::process::exit(1);
                };
                workers = count;
            }
            "--runs" => {
                i += 1;
                runs = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(runs);
            }
            "--samples" => {
                i += 1;
                sample_count = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(sample_count);
            }
            "--uv" => {
                i += 1;
                options.uv_weight = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(options.uv_weight);
            }
            "--border" => {
                i += 1;
                options.border_weight = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(options.border_weight);
            }
            "--normal" => {
                i += 1;
                options.normal_weight = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(options.normal_weight);
            }
            "--detail" => {
                i += 1;
                options.normal_detail = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(options.normal_detail);
            }
            "--only" => {
                i += 1;
                only = args.get(i).cloned();
            }
            "--model" => {
                i += 1;
                models.extend(args.get(i).map(std::path::PathBuf::from));
            }
            "--errors" => {
                i += 1;
                if let Some(list) = args.get(i) {
                    errors = list.split(',').filter_map(|e| e.trim().parse().ok()).collect();
                    by_error = true;
                }
            }
            "--relief" => {
                i += 1;
                relief = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(relief);
            }
            other => folder = Some(std::path::PathBuf::from(other)),
        }
        i += 1;
    }
    if lighten && !by_error {
        // Approximate high-level bands at 1080p and a coarser one for
        // objects farther away. Include both accepted and rejected levels.
        errors = vec![0.0002, 0.0004, 0.0008, 0.0016, 0.004];
    }
    let pool = if lighten {
        match rayon::ThreadPoolBuilder::new().num_threads(workers).build() {
            Ok(pool) => Some(pool),
            Err(error) => {
                eprintln!("Cannot start {workers} workers: {error}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };
    let measure = |name: &str, faces: &[MeshFace], by_error: bool| {
        if only.as_deref().is_some_and(|o| !name.contains(o)) {
            return;
        }
        if let Some(pool) = &pool {
            pool.install(|| bench_lighten(name, faces, &errors, runs));
        } else if by_error {
            bench_model(name, faces, &errors, runs, sample_count, &options, relief);
        } else {
            bench(name, faces, runs, sample_count, &options);
        }
    };
    if !models.is_empty() {
        for path in &models {
            for (name, faces) in load_model(path) {
                measure(&name, &faces, true);
            }
        }
        return;
    }
    if let Some(folder) = folder {
        bench_folder(&folder, |name, faces| measure(name, faces, false));
        return;
    }
    let sphere = sphere_at([0.0; 3], 1.0, 128, 64);
    let meshes: [(&str, Vec<MeshFace>); 7] = [
        ("sphere", vec![sphere]),
        ("knot", vec![knot(400, 160)]),
        ("terrain", vec![terrain(250)]),
        ("hard box", hard_box(60)),
        ("hair cards", vec![cards(600, 12)]),
        ("flat-shaded sphere", vec![faceted(&sphere_at([0.0; 3], 1.0, 100, 50))]),
        ("riveted body", vec![riveted()]),
    ];
    for (name, faces) in &meshes {
        measure(name, faces, by_error);
    }
}

/// The models of a glTF or COLLADA file as the viewer gets them once
/// uploaded: positions on 16 bits over the model's box, normals over -1 to
/// 1, texture coordinates over each face's range, at most 65,536 vertices
/// a face (`import_mesh::encode`). Each model in its own frame.
fn load_model(path: &std::path::Path) -> Vec<(String, Vec<MeshFace>)> {
    use aurora_assets::import_mesh::{Face, collada, gltf, split_face};
    let Ok(bytes) = std::fs::read(path) else {
        eprintln!("cannot read {}", path.display());
        return Vec::new();
    };
    let skeleton = aurora_assets::Skeleton::default();
    let dae = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dae"));
    let scene = if dae {
        collada::parse(&bytes, &skeleton)
    } else {
        let folder = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        aurora_assets::import_gltf::Document::parse_mesh(&bytes, |name| {
            std::fs::read(folder.join(name)).map_err(|e| aurora_assets::AssetError::invalid(e.to_string()))
        })
        .and_then(|doc| gltf::parse(&doc, &skeleton))
    };
    let scene = match scene {
        Ok(scene) => scene,
        Err(e) => {
            eprintln!("cannot parse {}: {e}", path.display());
            return Vec::new();
        }
    };
    let quantize = |v: f32, lo: f32, hi: f32| {
        if hi > lo {
            let q = ((v - lo) / (hi - lo) * 65535.0).round().clamp(0.0, 65535.0);
            lo + q / 65535.0 * (hi - lo)
        } else {
            lo
        }
    };
    scene
        .models
        .iter()
        .filter_map(|model| {
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for v in model.faces.iter().flat_map(|f| &f.vertices) {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.position[k]);
                    hi[k] = hi[k].max(v.position[k]);
                }
            }
            let rigged = model.skin.is_some();
            let mut faces = Vec::new();
            for face in &model.faces {
                let parts: Vec<Face> = if face.vertices.len() > 65536 {
                    split_face(face.vertices.clone(), face.indices.clone(), face.material).ok()?
                } else {
                    vec![face.clone()]
                };
                for part in parts {
                    let (mut uv_lo, mut uv_hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
                    for v in &part.vertices {
                        for k in 0..2 {
                            uv_lo[k] = uv_lo[k].min(v.uv[k]);
                            uv_hi[k] = uv_hi[k].max(v.uv[k]);
                        }
                    }
                    let mut out = MeshFace::default();
                    for v in &part.vertices {
                        out.positions.push(std::array::from_fn(|k| quantize(v.position[k], lo[k], hi[k])));
                        out.normals
                            .push(normalize(std::array::from_fn(|k| quantize(v.normal[k], -1.0, 1.0))));
                        out.uvs.push(std::array::from_fn(|k| quantize(v.uv[k], uv_lo[k], uv_hi[k])));
                        if rigged {
                            out.joints.push(v.joints.map(|j| j.min(254) as u8));
                            let sum: f32 = v.weights.iter().sum();
                            out.weights.push(v.weights.map(|w| if sum > 0.0 { w / sum } else { 0.0 }));
                        }
                    }
                    out.indices = part.indices.iter().map(|&i| i as u16).collect();
                    faces.push(out);
                }
            }
            let triangles: usize = faces.iter().map(|f| f.indices.len() / 3).sum();
            (triangles > 0).then(|| (format!("{} ({})", model.name, if rigged { "rigged" } else { "static" }), faces))
        })
        .collect()
}

/// The high level of a model against versions within each error: what the
/// viewer would draw instead of it, and how far that is from it.
fn bench_model(name: &str, faces: &[MeshFace], errors: &[f32], runs: usize, sample_count: usize, options: &LodOptions, relief: f32) {
    use aurora_assets::mesh_lod::deviation::measure;
    let source = soup(faces);
    let triangles = source.triangles.len();
    let size = extent(&source);
    println!(
        "\n{name}: {triangles} triangles, {} vertices, {} faces, {:.3} m",
        source.positions.len(),
        faces.len(),
        size
    );
    for &error in errors {
        let options = LodOptions {
            normal_detail: error * relief,
            ..*options
        };
        let target = [LodTarget {
            max_triangles: 0,
            max_error: error,
        }];
        let (ms, mut levels) = best_of(runs, || simplify(faces, &target, &options));
        let Some(level) = levels.pop() else { continue };
        let ours = soup(&level.faces);
        let (rms, worst) = deviation(&source, &ours, sample_count);
        let (mean, p99, max) = normal_turn(&source, &ours, sample_count);
        let measured = measure(&level.faces, faces);
        println!(
            "  error {error:.6}: {:7} tris ({:5.1} %)  {ms:8.2} ms  rms {:.6} max {:.6}  shape {:.6} uv {}  normals mean {mean:.2}° p99 {p99:.2}° max {max:.1}°",
            level.triangles,
            level.triangles as f64 * 100.0 / triangles.max(1) as f64,
            rms / size,
            worst / size,
            measured.map_or(f32::NAN, |m| m.shape),
            measured
                .and_then(|m| m.texture)
                .map_or_else(|| "-".to_owned(), |t| format!("{t:.6}")),
        );
        // meshoptimizer within the same error, on the welded positions
        // (no seam, texture nor normal held: what the shape alone allows)
        let indices: Vec<u32> = source.triangles.iter().flatten().copied().collect();
        let theirs = meshopt::simplify_decoder(&indices, &source.positions, 0, error, meshopt::SimplifyOptions::None, None);
        let other = Soup {
            positions: source.positions.clone(),
            normals: Vec::new(),
            triangles: theirs.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect(),
        };
        let (their_rms, their_worst) = deviation(&source, &other, sample_count);
        println!(
            "      meshopt shape only: {:7} tris ({:5.1} %)  rms {:.6} max {:.6}",
            other.triangles.len(),
            other.triangles.len() as f64 * 100.0 / triangles.max(1) as f64,
            their_rms / size,
            their_worst / size,
        );
    }
}

/// Mesh assets of a folder (whole files, as `mesh_scan` reads them): the
/// finest level each one holds.
fn bench_folder(folder: &std::path::Path, measure: impl Fn(&str, &[MeshFace])) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        eprintln!("cannot read {}", folder.display());
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Ok(header) = aurora_assets::parse_mesh_header(&bytes) else {
            continue;
        };
        let Some(range) = header.actual_lod(3).and_then(|lod| header.lods[lod]) else {
            continue;
        };
        let Some(section) = aurora_assets::mesh::section_bytes(&bytes, range) else {
            continue;
        };
        let Ok(faces) = aurora_assets::decode_mesh_lod(section) else {
            continue;
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        measure(&name, &faces);
    }
}
