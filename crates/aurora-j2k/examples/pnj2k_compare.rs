//! The trial of pnj2k (TASKS.md, task `pnj2k-trial`): the JPEG 2000 codec
//! of the Alchemy viewer, measured against OpenJPEG and this decoder on the
//! same textures. Read-only: nothing is written.
//!
//! Usage: pnj2k_compare [<folder or file>...] [--firestorm <texturecache>] [--sample N] [--cuts N] [--bench | --bench-only] [--rounds N] [--threads T]
//!
//! - whole files: every whole texture at every reduce level up to 5,
//!   decoded by OpenJPEG, by `aurora-j2k` and by pnj2k twice (its default,
//!   where the 9/7 wavelet may run in 16-bit fixed point, and with
//!   `fixed_point(false)`), each compared with OpenJPEG sample for sample:
//!   identical decodes, refusals, and how far the samples that differ are;
//! - `--cuts N`: N prefixes of every whole texture (what a download that
//!   stopped there holds) at reduce 0, 1, 2, 3 and 5: the refusals of each
//!   decoder, and how close each decode is to the whole file's (RMS);
//! - `--bench`: whole decodes timed on one thread, by size class and reduce
//!   level (`--rounds N` of each, the best kept): OpenJPEG (its planes, as
//!   `j2k_compare` times it), `aurora-j2k` (the viewer's 8-bit pixels) and
//!   pnj2k into a buffer of the same pixels, its `Decoder` kept between
//!   decodes and each file parsed afresh, as the viewer would. With
//!   `--threads T`, `aurora-j2k` is also lent T threads and pnj2k given T
//!   scoped threads (the viewer shares one pool, `aurora-assets` j2k/pool.rs).
//!   Build with the default profile (dependencies at
//!   opt-level 3, like this crate) on a quiet machine;
//! - `--bench-only`: the bench alone, without the comparisons (a run
//!   held to one core);
//! - `--firestorm <dir>`: the textures of a Firestorm texture cache (its
//!   `texturecache` folder), read where they are (`tests/corpus`).

#[path = "../tests/corpus/mod.rs"]
mod corpus;
#[path = "../tests/oracle/mod.rs"]
mod oracle;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use aurora_j2k::{Decoder, Limits, Options, Threads};
use oracle::Plane;
use rayon::prelude::*;

struct Args {
    paths: Vec<PathBuf>,
    firestorm: Option<PathBuf>,
    sample: usize,
    cuts: usize,
    bench: bool,
    compare: bool,
    rounds: usize,
    threads: usize,
}

fn args() -> Option<Args> {
    let mut out = Args {
        paths: Vec::new(),
        firestorm: None,
        sample: usize::MAX,
        cuts: 0,
        bench: false,
        compare: true,
        rounds: 3,
        threads: 1,
    };
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        match k.as_str() {
            "--firestorm" => out.firestorm = Some(PathBuf::from(a.next()?)),
            "--sample" => out.sample = a.next()?.parse().ok()?,
            "--cuts" => out.cuts = a.next()?.parse().ok()?,
            "--rounds" => out.rounds = a.next()?.parse().ok()?,
            "--threads" => out.threads = a.next()?.parse().ok()?,
            "--bench" => out.bench = true,
            "--bench-only" => (out.bench, out.compare) = (true, false),
            _ => out.paths.push(PathBuf::from(k)),
        }
    }
    (!out.paths.is_empty() || out.firestorm.is_some()).then_some(out)
}

/// The lent threads of `aurora-j2k` are the idle ones of rayon's pool, as
/// in `j2k_compare`.
fn pool_spawn(task: Box<dyn FnOnce() + Send + 'static>) {
    rayon::spawn(task);
}

fn ours(dec: &mut Decoder, cs: &[u8], reduce: u8, threads: usize) -> Result<aurora_j2k::Image, aurora_j2k::Error> {
    dec.decode(
        cs,
        &Options {
            reduce,
            components: 0,
            limits: Limits::NONE,
            threads: Threads {
                count: threads,
                spawn: Some(pool_spawn),
            },
        },
    )
}

/// pnj2k's components, as OpenJPEG gives them (no conversion to pixels).
fn pn_planes(dec: &mut pnj2k::Decoder, cs: &[u8], reduce: u8, fixed: bool) -> Option<Vec<Plane>> {
    let parsed = pnj2k::Codestream::parse(cs, pnj2k::Mode::Lenient).ok()?;
    let req = pnj2k::DecodeRequest::new().reduce(reduce).fixed_point(fixed);
    let planes = dec.decode_planes(&parsed, cs, &req).ok()?;
    planes
        .planes()
        .iter()
        .map(|p| {
            Some(Plane {
                w: p.width(),
                h: p.height(),
                prec: u32::from(p.precision()),
                signed: p.signed(),
                data: p.as_i32()?.to_vec(),
            })
        })
        .collect()
}

/// The pixels the viewer takes (four components at most, 8 bits), into a
/// buffer kept between decodes.
fn pn_pixels(
    dec: &mut pnj2k::Decoder,
    cs: &[u8],
    reduce: u8,
    fixed: bool,
    buf: &mut Vec<u8>,
    pool: Option<&pnj2k::decode::ScopedThreads>,
) -> bool {
    let Ok(parsed) = pnj2k::Codestream::parse(cs, pnj2k::Mode::Lenient) else {
        return false;
    };
    let components = parsed.info().components.min(4);
    let format = match components {
        1 => pnj2k::decode::PixelFormat::Gray8,
        2 => pnj2k::decode::PixelFormat::GrayAlpha8,
        3 => pnj2k::decode::PixelFormat::Rgb8,
        _ => pnj2k::decode::PixelFormat::Rgba8,
    };
    let mut req = pnj2k::DecodeRequest::new()
        .reduce(reduce)
        .fixed_point(fixed)
        .components(0..components)
        .format(format);
    if let Some(pool) = pool {
        req = req.executor(pool);
    }
    let Ok(shape) = parsed.decoded_shape(&req) else {
        return false;
    };
    let stride = shape.width as usize * usize::from(components);
    let len = stride * shape.height as usize;
    if buf.len() < len {
        buf.resize(len, 0);
    }
    dec.decode_into(
        &parsed,
        cs,
        &req,
        pnj2k::decode::ImageMut::new(&mut buf[..len], shape.width, shape.height, stride),
    )
    .is_ok()
}

/// How one decoder's decodes compare with OpenJPEG's.
#[derive(Default, Clone)]
struct Diff {
    decodes: usize,
    identical: usize,
    both_refused: usize,
    refused_here_only: usize,
    refused_by_openjpeg_only: usize,
    other_shape: usize,
    samples: u64,
    differing: u64,
    off_by_one: u64,
    off_by_two: u64,
    off_by_more: u64,
    max_abs: i64,
    sum_sq: f64,
    /// Decodes with a sample off by more than one, the first few.
    worst: Vec<String>,
}

impl Diff {
    fn add(&mut self, name: &str, reduce: u8, openjpeg: &Option<Vec<Plane>>, here: &Option<Vec<Plane>>) {
        self.decodes += 1;
        let (a, b) = match (openjpeg, here) {
            (None, None) => return self.both_refused += 1,
            (Some(_), None) => return self.refused_here_only += 1,
            (None, Some(_)) => return self.refused_by_openjpeg_only += 1,
            (Some(a), Some(b)) => (a, b),
        };
        if a.len() != b.len() || a.iter().zip(b).any(|(x, y)| (x.w, x.h) != (y.w, y.h)) {
            return self.other_shape += 1;
        }
        let mut same = true;
        let mut worst = 0i64;
        for (pa, pb) in a.iter().zip(b) {
            for (x, y) in pa.data.iter().zip(&pb.data) {
                self.samples += 1;
                let d = (i64::from(*x) - i64::from(*y)).abs();
                if d == 0 {
                    continue;
                }
                same = false;
                self.differing += 1;
                match d {
                    1 => self.off_by_one += 1,
                    2 => self.off_by_two += 1,
                    _ => self.off_by_more += 1,
                }
                worst = worst.max(d);
                self.sum_sq += (d * d) as f64;
            }
        }
        self.max_abs = self.max_abs.max(worst);
        if same {
            self.identical += 1;
        } else if worst > 1 && self.worst.len() < 8 {
            self.worst.push(format!("{name} reduce {reduce}: off by up to {worst}"));
        }
    }

    fn merge(mut self, o: Diff) -> Diff {
        self.decodes += o.decodes;
        self.identical += o.identical;
        self.both_refused += o.both_refused;
        self.refused_here_only += o.refused_here_only;
        self.refused_by_openjpeg_only += o.refused_by_openjpeg_only;
        self.other_shape += o.other_shape;
        self.samples += o.samples;
        self.differing += o.differing;
        self.off_by_one += o.off_by_one;
        self.off_by_two += o.off_by_two;
        self.off_by_more += o.off_by_more;
        self.max_abs = self.max_abs.max(o.max_abs);
        self.sum_sq += o.sum_sq;
        self.worst.extend(o.worst);
        self.worst.truncate(8);
        self
    }

    fn show(&self, title: &str) {
        println!("  {title}: {} decodes", self.decodes);
        println!("    identical to OpenJPEG ........ {}", self.identical);
        println!("    refused by both .............. {}", self.both_refused);
        println!("    refused here only ............ {}", self.refused_here_only);
        println!("    decoded where OpenJPEG refuses {}", self.refused_by_openjpeg_only);
        println!("    other size ................... {}", self.other_shape);
        if self.differing > 0 {
            println!(
                "    samples differing ............ {} of {} ({:.4} %): off by 1 {}, by 2 {}, by more {}; max {}; RMS over all samples {:.4}",
                self.differing,
                self.samples,
                self.differing as f64 * 100.0 / self.samples.max(1) as f64,
                self.off_by_one,
                self.off_by_two,
                self.off_by_more,
                self.max_abs,
                (self.sum_sq / self.samples.max(1) as f64).sqrt()
            );
        }
        for w in &self.worst {
            println!("      {w}");
        }
    }
}

/// Sum of squared differences between two decodes of the same size.
fn distance(a: &[Plane], b: &[Plane]) -> Option<(f64, u64)> {
    let mut sum = 0f64;
    let mut n = 0u64;
    if a.len() != b.len() {
        return None;
    }
    for (pa, pb) in a.iter().zip(b) {
        if (pa.w, pa.h) != (pb.w, pb.h) {
            return None;
        }
        for (x, y) in pa.data.iter().zip(&pb.data) {
            let d = f64::from(*x) - f64::from(*y);
            sum += d * d;
            n += 1;
        }
    }
    Some((sum, n))
}

/// Cut decodes: [OpenJPEG, aurora-j2k, pnj2k].
#[derive(Default, Clone)]
struct Cuts {
    decodes: usize,
    refused: [usize; 3],
    /// Summed squared distance to the whole file's decode, and samples, of
    /// the decodes all three gave.
    sum_sq: [f64; 3],
    samples: u64,
    pn_vs_ours: [usize; 3], // closer, as close, further
    pn_same_as_ours: usize,
}

impl Cuts {
    fn merge(mut self, o: Cuts) -> Cuts {
        self.decodes += o.decodes;
        self.samples += o.samples;
        for i in 0..3 {
            self.refused[i] += o.refused[i];
            self.sum_sq[i] += o.sum_sq[i];
            self.pn_vs_ours[i] += o.pn_vs_ours[i];
        }
        self.pn_same_as_ours += o.pn_same_as_ours;
        self
    }
}

#[derive(Default, Clone)]
struct Whole {
    ours: Diff,
    pn: Diff,
    pn_float: Diff,
    cuts: Cuts,
    files: usize,
    cut_files: usize,
}

impl Whole {
    fn merge(self, o: Whole) -> Whole {
        Whole {
            ours: self.ours.merge(o.ours),
            pn: self.pn.merge(o.pn),
            pn_float: self.pn_float.merge(o.pn_float),
            cuts: self.cuts.merge(o.cuts),
            files: self.files + o.files,
            cut_files: self.cut_files + o.cut_files,
        }
    }
}

/// The cut points of a file, as `j2k_compare` takes them.
fn cut_points(len: usize, n: usize, seed: u64) -> Vec<usize> {
    let mut cuts: Vec<usize> = [600, 1024, len / 64, len / 16, len / 8, len / 4, len / 2, len * 3 / 4, len - 1]
        .into_iter()
        .filter(|&c| c > 0 && c < len)
        .collect();
    let mut s = seed | 1;
    while cuts.len() < n && len > 2 {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        cuts.push(1 + (s >> 33) as usize % (len - 1));
    }
    cuts.truncate(n);
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

fn compare(list: &[corpus::Texture], cuts: usize) -> Whole {
    list.par_iter()
        .map_init(
            || (Decoder::new(), pnj2k::Decoder::new()),
            |(dec, pn), tex| {
                let mut w = Whole::default();
                let Some((cs, whole)) = tex.read() else { return w };
                let Ok(header) = aurora_j2k::read_header(&cs, &Limits::NONE) else {
                    return w;
                };
                if !whole {
                    w.cut_files += 1;
                    return w;
                }
                w.files += 1;
                let levels = header.max_reduce().min(5);
                let mut full = Vec::new();
                for reduce in 0..=levels {
                    let a = oracle::decode(&cs, u32::from(reduce));
                    let b = ours(dec, &cs, reduce, 1).ok().map(|i| oracle::planes_of(&i));
                    w.ours.add(&tex.name, reduce, &a, &b);
                    w.pn.add(&tex.name, reduce, &a, &pn_planes(pn, &cs, reduce, true));
                    w.pn_float.add(&tex.name, reduce, &a, &pn_planes(pn, &cs, reduce, false));
                    full.push(a);
                }
                if cuts == 0 {
                    return w;
                }
                let seed = cs.len() as u64 * 2654435761 + u64::from(cs.get(cs.len() / 2).copied().unwrap_or(0));
                for at in cut_points(cs.len(), cuts, seed) {
                    let part = &cs[..at];
                    for reduce in [0u8, 1, 2, 3, 5] {
                        if reduce > levels {
                            continue;
                        }
                        let c = &mut w.cuts;
                        c.decodes += 1;
                        let got = [
                            oracle::decode(part, u32::from(reduce)),
                            ours(dec, part, reduce, 1).ok().map(|i| oracle::planes_of(&i)),
                            pn_planes(pn, part, reduce, true),
                        ];
                        for (i, g) in got.iter().enumerate() {
                            if g.is_none() {
                                c.refused[i] += 1;
                            }
                        }
                        let (Some(reference), [Some(a), Some(b), Some(p)]) = (full.get(usize::from(reduce)).and_then(|f| f.as_ref()), &got)
                        else {
                            continue;
                        };
                        let d: Vec<_> = [a, b, p].iter().map(|x| distance(x, reference)).collect();
                        let [Some(da), Some(db), Some(dp)] = [d[0], d[1], d[2]] else {
                            continue;
                        };
                        c.sum_sq[0] += da.0;
                        c.sum_sq[1] += db.0;
                        c.sum_sq[2] += dp.0;
                        c.samples += da.1;
                        c.pn_vs_ours[if dp.0 < db.0 {
                            0
                        } else if dp.0 == db.0 {
                            1
                        } else {
                            2
                        }] += 1;
                        if distance(p, b).is_some_and(|(s, _)| s == 0.0) {
                            c.pn_same_as_ours += 1;
                        }
                    }
                }
                w
            },
        )
        .reduce(Whole::default, Whole::merge)
}

fn bench(list: &[corpus::Texture], rounds: usize, threads: usize) {
    const CLASSES: [u32; 6] = [64, 128, 256, 512, 1024, 2048];
    const NAMES: [&str; 6] = ["OpenJPEG", "aurora-j2k", "pnj2k", "pnj2k-float", "aurora-j2k T", "pnj2k T"];
    // [class][reduce] -> (files, pixels, time of each decoder)
    let mut table = vec![[(0usize, 0u64, [Duration::ZERO; 6]); 6]; CLASSES.len() + 1];
    let pool = (threads > 1).then(|| pnj2k::decode::ScopedThreads::new(threads));
    let mut dec = Decoder::new();
    let mut pn = pnj2k::Decoder::new();
    let mut pn_t = pnj2k::Decoder::new();
    let mut buf = Vec::new();
    for tex in list {
        let Some((cs, true)) = tex.read() else { continue };
        let Ok(header) = aurora_j2k::read_header(&cs, &Limits::NONE) else {
            continue;
        };
        let (w, h) = (header.x1 - header.x0, header.y1 - header.y0);
        let class = CLASSES.iter().position(|&c| w.max(h) <= c).unwrap_or(CLASSES.len());
        for reduce in 0..=header.max_reduce().min(5) {
            let mut best: [Option<Duration>; 6] = [None; 6];
            let mut ok = true;
            'rounds: for _ in 0..rounds.max(1) {
                // each decoder in turn in a round, so that what else the machine
                // does weighs on all of them alike; the best of each is kept
                for (i, b) in best.iter_mut().enumerate() {
                    if i >= 4 && pool.is_none() {
                        continue;
                    }
                    let t = Instant::now();
                    let done = match i {
                        0 => oracle::decode(&cs, u32::from(reduce)).is_some(),
                        1 => ours(&mut dec, &cs, reduce, 1).is_ok(),
                        2 => pn_pixels(&mut pn, &cs, reduce, true, &mut buf, None),
                        3 => pn_pixels(&mut pn, &cs, reduce, false, &mut buf, None),
                        4 => ours(&mut dec, &cs, reduce, threads).is_ok(),
                        _ => pn_pixels(&mut pn_t, &cs, reduce, true, &mut buf, pool.as_ref()),
                    };
                    let d = t.elapsed();
                    if !done {
                        ok = false;
                        break 'rounds;
                    }
                    *b = Some(b.map_or(d, |x| x.min(d)));
                }
            }
            if !ok {
                continue;
            }
            let e = &mut table[class][usize::from(reduce)];
            e.0 += 1;
            e.1 += u64::from(w.div_ceil(1 << reduce)) * u64::from(h.div_ceil(1 << reduce));
            for (t, b) in e.2.iter_mut().zip(best) {
                *t += b.unwrap_or_default();
            }
        }
    }
    let shown = if pool.is_some() { 6 } else { 4 };
    println!("\nmean ms a decode, whole files (T = {threads} threads):");
    for reduce in 0..6 {
        println!("reduce {reduce}:");
        println!(
            "  {:>7} {:>6} | {}",
            "class",
            "files",
            NAMES[..shown].iter().map(|n| format!("{n:>12}")).collect::<Vec<_>>().join("")
        );
        for (i, row) in table.iter().enumerate() {
            let e = &row[reduce];
            if e.0 == 0 {
                continue;
            }
            let class = CLASSES.get(i).map_or(">2048".to_string(), |c| format!("<={c}"));
            let cells: String = e.2[..shown]
                .iter()
                .map(|t| format!("{:>12.3}", t.as_secs_f64() * 1e3 / e.0 as f64))
                .collect();
            println!("  {class:>7} {:>6} | {cells}", e.0);
        }
    }
    println!("\nMpx/s by reduce level (all classes):");
    println!(
        "  {:>6} | {}",
        "reduce",
        NAMES[..shown].iter().map(|n| format!("{n:>12}")).collect::<Vec<_>>().join("")
    );
    for reduce in 0..6 {
        let px: u64 = table.iter().map(|row| row[reduce].1).sum();
        if px == 0 {
            continue;
        }
        let cells: String = (0..shown)
            .map(|k| {
                let t: f64 = table.iter().map(|row| row[reduce].2[k].as_secs_f64()).sum();
                format!("{:>12.1}", px as f64 / 1e6 / t.max(1e-9))
            })
            .collect();
        println!("  {reduce:>6} | {cells}");
    }
}

fn main() {
    let Some(args) = args() else {
        eprintln!(
            "usage: pnj2k_compare [<folder or file>...] [--firestorm <texturecache>] [--sample N] [--cuts N] [--bench | --bench-only] [--rounds N] [--threads T]"
        );
        std::process::exit(2);
    };
    let list = corpus::load(&args.paths, args.firestorm.as_deref(), args.sample);
    println!("{} textures", list.len());
    if args.compare {
        let w = compare(&list, args.cuts);
        println!("whole textures: {} (left out, incomplete in the cache: {})", w.files, w.cut_files);
        w.ours.show("aurora-j2k");
        w.pn.show("pnj2k (default)");
        w.pn_float.show("pnj2k (floating point)");
        if args.cuts > 0 {
            let c = &w.cuts;
            println!("cut textures: {} decodes", c.decodes);
            println!(
                "  refused: OpenJPEG {}, aurora-j2k {}, pnj2k {}",
                c.refused[0], c.refused[1], c.refused[2]
            );
            let rms = |i: usize| (c.sum_sq[i] / c.samples.max(1) as f64).sqrt();
            println!(
                "  RMS to the whole file's decode (where all three decode): OpenJPEG {:.3}, aurora-j2k {:.3}, pnj2k {:.3}",
                rms(0),
                rms(1),
                rms(2)
            );
            println!(
                "  pnj2k against aurora-j2k: closer {}, as close {} (identical {}), further {}",
                c.pn_vs_ours[0], c.pn_vs_ours[1], c.pn_same_as_ours, c.pn_vs_ours[2]
            );
        }
    }
    if args.bench {
        bench(&list, args.rounds, args.threads);
    }
}
