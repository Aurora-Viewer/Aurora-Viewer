//! The trial of pnj2k (TASKS.md, task `pnj2k-trial`): where pnj2k's pixels
//! differ from OpenJPEG's, and whether it shows.
//!
//! Usage:
//!   pnj2k_diff scan [<folder>...] [--firestorm <texturecache>] [--sample N]
//!   pnj2k_diff show <name> <out.png> [--firestorm <texturecache>] [<folder>...] [--zoom Z] [--crop S]
//!
//! - `scan`: every whole texture at full resolution, decoded by OpenJPEG
//!   (`decode_j2k_openjpeg`, the viewer's pixels) and by pnj2k with its
//!   defaults (what the Alchemy viewer asks for): the samples that differ in
//!   colour and in alpha, the alpha that crosses 128, and the textures whose
//!   alpha the viewer would class otherwise (`scene::jobs::classify_alpha`,
//!   copied below: opaque, mask or blend), then the textures that differ
//!   most;
//! - `show`: one texture as a picture: the S x S window (32 by default)
//!   where the two differ most, OpenJPEG's, pnj2k's and their difference
//!   side by side, each pixel drawn Z x Z (12 by default), then the
//!   difference over the whole texture (black: the same; one value lighter
//!   in pnj2k: green; one darker: magenta; more: white). Written to
//!   `<out.png>`; nothing else is written.

#[path = "../../aurora-j2k/tests/corpus/mod.rs"]
mod corpus;

use std::path::PathBuf;

use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlphaKind {
    Opaque,
    Mask,
    Blend,
}

/// `crate::scene::jobs::classify_alpha` of the viewer, as it stands.
fn classify_alpha(rgba: &[u8]) -> AlphaKind {
    let mut transparent = 0usize;
    let mut partial = 0usize;
    let mut n = 0usize;
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3];
        if a < 250 {
            transparent += 1;
            if a > 12 && a < 243 {
                partial += 1;
            }
        }
        n += 1;
    }
    if transparent == 0 || n == 0 {
        AlphaKind::Opaque
    } else if partial * 20 < transparent.max(1) && partial * 50 < n {
        AlphaKind::Mask
    } else {
        AlphaKind::Blend
    }
}

fn rgba(components: usize, data: &[u8]) -> Vec<u8> {
    data.chunks_exact(components)
        .flat_map(|s| match s {
            [l] => [*l, *l, *l, 255],
            [l, a] => [*l, *l, *l, *a],
            [r, g, b] => [*r, *g, *b, 255],
            [r, g, b, a, ..] => [*r, *g, *b, *a],
            _ => [128, 128, 128, 255],
        })
        .collect()
}

/// OpenJPEG's and pnj2k's pixels of a whole texture: width, height,
/// components, then both as RGBA8.
fn both(cs: &[u8]) -> Option<(u32, u32, usize, Vec<u8>, Vec<u8>)> {
    let oj = aurora_assets::j2k::decode_j2k_openjpeg(cs, 0).ok()?;
    let parsed = pnj2k::Codestream::parse(cs, pnj2k::Mode::Lenient).ok()?;
    let k = usize::from(oj.components);
    let format = match k {
        1 => pnj2k::decode::PixelFormat::Gray8,
        2 => pnj2k::decode::PixelFormat::GrayAlpha8,
        3 => pnj2k::decode::PixelFormat::Rgb8,
        _ => pnj2k::decode::PixelFormat::Rgba8,
    };
    let req = pnj2k::DecodeRequest::new().components(0..k as u16).format(format);
    let img = pnj2k::Decoder::new().decode(&parsed, cs, &req).ok()?;
    if (img.width(), img.height()) != (oj.width, oj.height) {
        return None;
    }
    let pn = img.as_u8()?;
    Some((oj.width, oj.height, k, rgba(k, &oj.data), rgba(k, pn)))
}

#[derive(Default)]
struct Scan {
    textures: usize,
    differing: usize,
    with_alpha: usize,
    alpha_differing: usize,
    colour_samples: u64,
    colour_diff: u64,
    alpha_samples: u64,
    alpha_diff: u64,
    max: u8,
    cross_128: u64,
    kind_changed: Vec<String>,
    top: Vec<(f64, String, u32, u32)>,
}

fn scan(list: &[corpus::Texture]) {
    let per: Vec<Scan> = list
        .par_iter()
        .filter_map(|tex| {
            let (cs, true) = tex.read()? else { return None };
            let (w, h, k, a, b) = both(&cs)?;
            let mut s = Scan {
                textures: 1,
                ..Default::default()
            };
            let has_alpha = k == 2 || k == 4;
            for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
                for c in 0..3 {
                    s.colour_samples += 1;
                    let d = pa[c].abs_diff(pb[c]);
                    s.colour_diff += u64::from(d > 0);
                    s.max = s.max.max(d);
                }
                if has_alpha {
                    s.alpha_samples += 1;
                    let d = pa[3].abs_diff(pb[3]);
                    s.alpha_diff += u64::from(d > 0);
                    s.max = s.max.max(d);
                    s.cross_128 += u64::from((pa[3] >= 128) != (pb[3] >= 128));
                }
            }
            s.with_alpha = usize::from(has_alpha);
            s.alpha_differing = usize::from(s.alpha_diff > 0);
            s.differing = usize::from(s.colour_diff + s.alpha_diff > 0);
            let (ka, kb) = (classify_alpha(&a), classify_alpha(&b));
            if ka != kb {
                s.kind_changed.push(format!("{} {w}x{h}: OpenJPEG {ka:?}, pnj2k {kb:?}", tex.name));
            }
            let frac = (s.colour_diff + s.alpha_diff) as f64 / (s.colour_samples + s.alpha_samples).max(1) as f64;
            s.top.push((frac, tex.name.clone(), w, h));
            Some(s)
        })
        .collect();
    let mut t = Scan::default();
    for s in per {
        t.textures += s.textures;
        t.differing += s.differing;
        t.with_alpha += s.with_alpha;
        t.alpha_differing += s.alpha_differing;
        t.colour_samples += s.colour_samples;
        t.colour_diff += s.colour_diff;
        t.alpha_samples += s.alpha_samples;
        t.alpha_diff += s.alpha_diff;
        t.max = t.max.max(s.max);
        t.cross_128 += s.cross_128;
        t.kind_changed.extend(s.kind_changed);
        t.top.extend(s.top);
    }
    let pct = |a: u64, b: u64| a as f64 * 100.0 / b.max(1) as f64;
    println!("whole textures at full resolution: {}", t.textures);
    println!("  differing from OpenJPEG at all: {}", t.differing);
    println!(
        "  colour samples off: {} of {} ({:.3} %)",
        t.colour_diff,
        t.colour_samples,
        pct(t.colour_diff, t.colour_samples)
    );
    println!(
        "  textures with alpha: {}, of which alpha differs: {}; alpha samples off: {} of {} ({:.4} %)",
        t.with_alpha,
        t.alpha_differing,
        t.alpha_diff,
        t.alpha_samples,
        pct(t.alpha_diff, t.alpha_samples)
    );
    println!("  alpha crossing 128 (a mask cutoff in the middle): {}", t.cross_128);
    println!("  largest difference: {}", t.max);
    println!("  alpha classed otherwise (opaque / mask / blend): {}", t.kind_changed.len());
    for k in &t.kind_changed {
        println!("    {k}");
    }
    t.top.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("  differing most:");
    for (f, name, w, h) in t.top.iter().take(8) {
        println!("    {name} {w}x{h}: {:.2} % of samples", f * 100.0);
    }
    let median = t.top.get(t.top.len() / 2).map_or(0.0, |x| x.0);
    println!("  median texture: {:.3} % of samples", median * 100.0);
}

fn show(list: &[corpus::Texture], name: &str, out: &str, zoom: u32, crop: u32) {
    let Some(tex) = list.iter().find(|t| t.name.starts_with(name)) else {
        eprintln!("{name}: not in the corpus");
        std::process::exit(1);
    };
    let Some((cs, _)) = tex.read() else { return };
    let Some((w, h, k, a, b)) = both(&cs) else {
        eprintln!("{name}: not decoded by both");
        std::process::exit(1);
    };
    let diff_at = |x: u32, y: u32| -> i16 {
        let i = (y * w + x) as usize * 4;
        // the channel off the most, signed (pnj2k - OpenJPEG)
        (0..4)
            .map(|c| i16::from(b[i + c]) - i16::from(a[i + c]))
            .max_by_key(|d| d.abs())
            .unwrap_or(0)
    };
    // the crop window with the most differing pixels
    let s = crop.min(w).min(h);
    let (mut best, mut bx, mut by) = (0, 0, 0);
    for y0 in (0..=h - s).step_by((s / 4).max(1) as usize) {
        for x0 in (0..=w - s).step_by((s / 4).max(1) as usize) {
            let n = (0..s)
                .flat_map(|y| (0..s).map(move |x| (x, y)))
                .filter(|&(x, y)| diff_at(x0 + x, y0 + y) != 0)
                .count();
            if n > best {
                (best, bx, by) = (n, x0, y0);
            }
        }
    }
    let pad = 16u32;
    let panel = s * zoom;
    // the whole-texture map below, scaled to the three panels' width
    let map_w = panel * 3 + pad * 2;
    let map_scale = (map_w as f64 / w as f64).min(4.0);
    let (mw, mh) = ((w as f64 * map_scale) as u32, (h as f64 * map_scale) as u32);
    let mut img = image::RgbImage::from_pixel(map_w + pad * 2, panel + mh + pad * 3, image::Rgb([40, 40, 40]));
    let colour = |d: i16| match d {
        0 => [0, 0, 0],
        1 => [60, 220, 120],
        -1 => [230, 80, 200],
        _ => [255, 255, 255],
    };
    // over a checkerboard where the texture is transparent
    let shade = |px: &[u8], x: u32, y: u32| {
        let al = f32::from(px[3]) / 255.0;
        let bg = if ((x / 6) + (y / 6)).is_multiple_of(2) { 200.0 } else { 150.0 };
        image::Rgb([0, 1, 2].map(|c| (f32::from(px[c]) * al + bg * (1.0 - al)).round() as u8))
    };
    for y in 0..s {
        for x in 0..s {
            let i = ((by + y) * w + (bx + x)) as usize * 4;
            let (pa, pb) = (&a[i..i + 4], &b[i..i + 4]);
            let pd = colour(diff_at(bx + x, by + y));
            for dy in 0..zoom {
                for dx in 0..zoom {
                    let (px, py) = (x * zoom + dx, y * zoom + dy);
                    img.put_pixel(pad + px, pad + py, shade(pa, px, py));
                    img.put_pixel(pad * 2 + panel + px, pad + py, shade(pb, px, py));
                    img.put_pixel(pad * 3 + panel * 2 + px, pad + py, image::Rgb(pd));
                }
            }
        }
    }
    for y in 0..mh {
        for x in 0..mw {
            let (sx, sy) = (((x as f64) / map_scale) as u32, ((y as f64) / map_scale) as u32);
            let mut c = colour(diff_at(sx.min(w - 1), sy.min(h - 1)));
            // the crop window outlined
            let inside = sx >= bx && sx < bx + s && sy >= by && sy < by + s;
            let edge = inside && (sx == bx || sx == bx + s - 1 || sy == by || sy == by + s - 1);
            if edge {
                c = [255, 200, 0];
            }
            img.put_pixel(pad + x, pad * 2 + panel + y, image::Rgb(c));
        }
    }
    if let Err(e) = img.save(out) {
        eprintln!("{out}: {e}");
        std::process::exit(1);
    }
    let n = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| diff_at(x, y) != 0)
        .count();
    let mut sq = 0f64;
    for (x, y) in a.iter().zip(&b) {
        let d = f64::from(*x) - f64::from(*y);
        sq += d * d;
    }
    let psnr = 10.0 * (255.0f64 * 255.0 / (sq / a.len() as f64).max(1e-12)).log10();
    println!(
        "{} {w}x{h}, {k} components: {n} of {} pixels differ ({:.2} %); PSNR between the two {psnr:.1} dB; window {s}x{s} at ({bx}, {by}) with {best} differing; written {out}",
        tex.name,
        w * h,
        n as f64 * 100.0 / f64::from(w * h)
    );
}

fn main() {
    let mut a = std::env::args().skip(1);
    let mode = a.next().unwrap_or_default();
    let mut paths = Vec::new();
    let mut firestorm = None;
    let mut sample = usize::MAX;
    let (mut zoom, mut crop) = (12u32, 32u32);
    let mut pos = Vec::new();
    while let Some(k) = a.next() {
        match k.as_str() {
            "--firestorm" => firestorm = a.next().map(PathBuf::from),
            "--sample" => sample = a.next().and_then(|v| v.parse().ok()).unwrap_or(sample),
            "--zoom" => zoom = a.next().and_then(|v| v.parse().ok()).unwrap_or(zoom),
            "--crop" => crop = a.next().and_then(|v| v.parse().ok()).unwrap_or(crop),
            _ if mode == "show" && pos.len() < 2 => pos.push(k),
            _ => paths.push(PathBuf::from(k)),
        }
    }
    let list = corpus::load(&paths, firestorm.as_deref(), sample);
    match (mode.as_str(), pos.as_slice()) {
        ("scan", _) => scan(&list),
        ("show", [name, out]) => show(&list, name, out, zoom.max(1), crop.max(4)),
        _ => {
            eprintln!(
                "usage: pnj2k_diff scan|show <name> <out.png> [<folder>...] [--firestorm <texturecache>] [--sample N] [--zoom Z] [--crop S]"
            );
            std::process::exit(2);
        }
    }
}
