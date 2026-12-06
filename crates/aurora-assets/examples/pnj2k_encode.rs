//! The trial of pnj2k's encoder (TASKS.md, task `pnj2k-trial`): its Second
//! Life upload preset (`EncodeParams::second_life`, what the Alchemy viewer
//! uploads with) against our upload encoder (`encode_texture_j2k`,
//! OpenJPEG with the layers of `LLImageJ2COJ::encodeImpl`). Read-only:
//! nothing is written.
//!
//! Usage: pnj2k_encode [<folder or file>...] [--firestorm <texturecache>] [--sample N] [--lossless]
//!
//! Each whole texture of 3 or 4 components and a power-of-two size the
//! upload encoder takes is decoded (`aurora-j2k`), and those pixels are the
//! source both encoders upload. For each: the size and the time of both
//! codestreams (one thread, one after the other), and the PSNR against the
//! source of what a download that stopped at 600, 2,000, 8,000 and 32,000
//! bytes, and of the whole codestream, decodes to at full resolution
//! (colour, and alpha apart where the source has some that is not opaque).
//! `--lossless` also encodes both reversibly and compares the sizes.

#[path = "../../aurora-j2k/tests/corpus/mod.rs"]
mod corpus;

use std::path::PathBuf;
use std::time::Instant;

use aurora_j2k::{Decoder, Limits, Options, Samples, Threads};

const BUDGETS: [usize; 4] = [600, 2000, 8000, 32000];
const CLASSES: [u32; 6] = [64, 128, 256, 512, 1024, 2048];

struct Args {
    paths: Vec<PathBuf>,
    firestorm: Option<PathBuf>,
    sample: usize,
    lossless: bool,
}

fn args() -> Option<Args> {
    let mut out = Args {
        paths: Vec::new(),
        firestorm: None,
        sample: usize::MAX,
        lossless: false,
    };
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        match k.as_str() {
            "--firestorm" => out.firestorm = Some(PathBuf::from(a.next()?)),
            "--sample" => out.sample = a.next()?.parse().ok()?,
            "--lossless" => out.lossless = true,
            _ => out.paths.push(PathBuf::from(k)),
        }
    }
    (!out.paths.is_empty() || out.firestorm.is_some()).then_some(out)
}

/// 8-bit pixels of a whole or cut codestream at full resolution.
fn decode(dec: &mut Decoder, cs: &[u8]) -> Option<(u32, u32, u16, Vec<u8>)> {
    let img = dec
        .decode(
            cs,
            &Options {
                reduce: 0,
                components: 0,
                limits: Limits::NONE,
                threads: Threads { count: 1, spawn: None },
            },
        )
        .ok()?;
    match img.samples {
        Samples::Packed(data) => Some((img.width, img.height, img.components, data)),
        Samples::Planes(_) => None,
    }
}

/// PSNR of the colour (the first three channels) and of the alpha of
/// `got` against `source`. A decode without alpha is opaque.
fn psnr(source: &[u8], sc: usize, got: &[u8], gc: usize) -> (f64, Option<f64>) {
    let (mut colour, mut alpha) = (0f64, 0f64);
    let pixels = source.len() / sc;
    for i in 0..pixels {
        for c in 0..3 {
            let d = f64::from(source[i * sc + c]) - f64::from(got[i * gc + c]);
            colour += d * d;
        }
        if sc == 4 {
            let a = if gc == 4 { got[i * gc + 3] } else { 255 };
            let d = f64::from(source[i * sc + 3]) - f64::from(a);
            alpha += d * d;
        }
    }
    let db = |sum: f64, n: usize| {
        let mse = sum / n.max(1) as f64;
        if mse == 0.0 { 99.0 } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    };
    let has_alpha = sc == 4 && source.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    (db(colour, pixels * 3), has_alpha.then(|| db(alpha, pixels)))
}

#[derive(Default, Clone)]
struct Side {
    bytes: u64,
    ms: f64,
    /// Summed PSNR at each budget then the whole codestream, and how many.
    colour: [f64; 5],
    alpha: [f64; 5],
    lossless_bytes: u64,
}

#[derive(Default, Clone)]
struct Row {
    textures: usize,
    with_alpha: usize,
    lossless: usize,
    sides: [Side; 2], // OpenJPEG, pnj2k
}

fn main() {
    let Some(args) = args() else {
        eprintln!("usage: pnj2k_encode [<folder or file>...] [--firestorm <texturecache>] [--sample N] [--lossless]");
        std::process::exit(2);
    };
    let list = corpus::load(&args.paths, args.firestorm.as_deref(), args.sample);
    println!("{} textures", list.len());
    let mut rows = vec![Row::default(); CLASSES.len()];
    let mut dec = Decoder::new();
    let mut failed = [0usize; 2];
    let mut cs_refused = 0usize;
    for tex in &list {
        let Some((cs, true)) = tex.read() else { continue };
        let Some((w, h, comps, source)) = decode(&mut dec, &cs) else {
            continue;
        };
        if !matches!(comps, 3 | 4) || !w.is_power_of_two() || !h.is_power_of_two() || !(4..=2048).contains(&w) || !(4..=2048).contains(&h) {
            continue;
        }
        let sc = usize::from(comps);
        let class = CLASSES.iter().position(|&c| w.max(h) <= c).unwrap_or(CLASSES.len() - 1);
        let t = Instant::now();
        let oj = aurora_assets::j2k::encode_texture_j2k(w, h, comps as u8, &source, false);
        let oj_ms = t.elapsed().as_secs_f64() * 1e3;
        let image = pnj2k::ImageRef::new(&source, w, h, w as usize * sc, comps as u8);
        let t = Instant::now();
        let pn = pnj2k::Encoder::new(pnj2k::EncodeParams::second_life()).encode(&image);
        let pn_ms = t.elapsed().as_secs_f64() * 1e3;
        let (Ok(oj), Ok(pn)) = (oj, pn) else {
            failed[0] += 1;
            continue;
        };
        let has_alpha = sc == 4 && source.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        let mut scores = [[(0f64, None); 5]; 2];
        let mut ok = true;
        for (k, out) in [&oj, &pn].into_iter().enumerate() {
            for (b, at) in BUDGETS.iter().copied().chain([usize::MAX]).enumerate() {
                let part = &out[..at.min(out.len())];
                let Some((gw, gh, gc, got)) = decode(&mut dec, part) else {
                    ok = false;
                    break;
                };
                if (gw, gh) != (w, h) || gc < 3 {
                    ok = false;
                    break;
                }
                scores[k][b] = psnr(&source, sc, &got, usize::from(gc));
            }
        }
        if !ok {
            cs_refused += 1;
            continue;
        }
        let row = &mut rows[class];
        row.textures += 1;
        row.with_alpha += usize::from(has_alpha);
        for (k, (out, ms)) in [(&oj, oj_ms), (&pn, pn_ms)].into_iter().enumerate() {
            let s = &mut row.sides[k];
            s.bytes += out.len() as u64;
            s.ms += ms;
            for b in 0..5 {
                s.colour[b] += scores[k][b].0;
                s.alpha[b] += scores[k][b].1.unwrap_or(0.0);
            }
        }
        if args.lossless {
            let oj = aurora_assets::j2k::encode_texture_j2k(w, h, comps as u8, &source, true);
            let params = pnj2k::EncodeParams::second_life().into_builder().reversible(true).build();
            let pn = params.and_then(|p| pnj2k::Encoder::new(p).encode(&image));
            if let (Ok(oj), Ok(pn)) = (oj, pn) {
                row.lossless += 1;
                row.sides[0].lossless_bytes += oj.len() as u64;
                row.sides[1].lossless_bytes += pn.len() as u64;
            } else {
                failed[1] += 1;
            }
        }
    }
    println!(
        "left out: an encode failed {}, a codestream not decoded whole or cut {cs_refused}, a lossless encode failed {}",
        failed[0], failed[1]
    );
    println!("\nper texture, means (OpenJPEG / pnj2k):");
    println!(
        "{:>7} {:>5} {:>5} | {:>17} | {:>15} | colour PSNR dB at 600 / 2000 / 8000 / 32000 bytes / whole",
        "class", "tex", "alpha", "kB", "encode ms"
    );
    for (i, r) in rows.iter().enumerate() {
        if r.textures == 0 {
            continue;
        }
        let n = r.textures as f64;
        let [a, b] = &r.sides;
        let ps: Vec<String> = (0..5).map(|k| format!("{:.2}/{:.2}", a.colour[k] / n, b.colour[k] / n)).collect();
        println!(
            "{:>7} {:>5} {:>5} | {:>7.1} {:>7.1}  | {:>7.1} {:>7.1} | {}",
            format!("<={}", CLASSES[i]),
            r.textures,
            r.with_alpha,
            a.bytes as f64 / n / 1024.0,
            b.bytes as f64 / n / 1024.0,
            a.ms / n,
            b.ms / n,
            ps.join("  ")
        );
    }
    println!("\nalpha PSNR dB of the textures with a non-opaque alpha (OpenJPEG / pnj2k), at 600 / 2000 / 8000 / 32000 / whole:");
    for (i, r) in rows.iter().enumerate() {
        if r.with_alpha == 0 {
            continue;
        }
        let n = r.with_alpha as f64;
        let [a, b] = &r.sides;
        let ps: Vec<String> = (0..5).map(|k| format!("{:.2}/{:.2}", a.alpha[k] / n, b.alpha[k] / n)).collect();
        println!("{:>7} {:>5} | {}", format!("<={}", CLASSES[i]), r.with_alpha, ps.join("  "));
    }
    if args.lossless {
        println!("\nlossless, mean kB (OpenJPEG / pnj2k):");
        for (i, r) in rows.iter().enumerate() {
            if r.lossless == 0 {
                continue;
            }
            let n = r.lossless as f64 * 1024.0;
            println!(
                "{:>7} {:>5} | {:>8.1} {:>8.1}",
                format!("<={}", CLASSES[i]),
                r.lossless,
                r.sides[0].lossless_bytes as f64 / n,
                r.sides[1].lossless_bytes as f64 / n
            );
        }
    }
}
