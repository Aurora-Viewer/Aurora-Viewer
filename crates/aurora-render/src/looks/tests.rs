// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llimage/llimagefilter.cpp, llimage/llimagefilter.h
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::looks::parse::AuroraSection;

/// LLImageFilter as it is (indra/llimage/llimagefilter.cpp), on an RGBA
/// image whose rows go up like LLImageRaw's: the reference the shader is
/// compared with.
struct Reference {
    w: usize,
    h: usize,
    data: Vec<u8>,
    shape: StencilShape,
    mode: StencilMode,
    min: f32,
    max: f32,
    center: (i32, i32),
    width: i32,
    gamma: f32,
    wavelength: f32,
    sin: f32,
    cos: f32,
    start: (f32, f32),
    grad: (f32, f32),
    grad_n: f32,
    histogram: Option<[u32; 256]>,
}

impl Reference {
    fn new(w: usize, h: usize, data: Vec<u8>) -> Reference {
        Reference {
            w,
            h,
            data,
            shape: StencilShape::Uniform,
            mode: StencilMode::Blend,
            min: 0.0,
            max: 1.0,
            center: (0, 0),
            width: 0,
            gamma: 1.0,
            wavelength: 10.0,
            sin: 0.0,
            cos: 1.0,
            start: (0.0, 0.0),
            grad: (0.0, 0.0),
            grad_n: 0.0,
            histogram: None,
        }
    }

    fn run(&mut self, ops: &[LookOp]) {
        for op in ops {
            match *op {
                LookOp::Stencil {
                    shape,
                    mode,
                    min,
                    max,
                    params,
                } => self.set_stencil(shape, mode, min, max, params),
                LookOp::Gamma { gamma, alpha } => {
                    let lut = |a: f32| {
                        let mut t = [0u8; 256];
                        for (i, v) in t.iter_mut().enumerate() {
                            let g = (i as f32 / 255.0).powf(1.0 / gamma).clamp(0.0, 1.0);
                            *v = ((1.0 - a) * i as f32 + a * 255.0 * g) as u8;
                        }
                        t
                    };
                    self.color_correct(&lut(alpha[0]), &lut(alpha[1]), &lut(alpha[2]));
                }
                LookOp::Colorize { color, alpha } => {
                    let lut = |c: f32, a: f32| {
                        let mut t = [0u8; 256];
                        for (i, v) in t.iter_mut().enumerate() {
                            *v = (((1.0 - a) * i as f32 + 255.0 * a * c) as i32).clamp(0, 255) as u8;
                        }
                        t
                    };
                    self.color_correct(&lut(color[0], alpha[0]), &lut(color[1], alpha[1]), &lut(color[2], alpha[2]));
                }
                LookOp::Contrast { slope, alpha } => {
                    let translate = 128.0 * (1.0 - slope);
                    self.blend_luts(alpha, |i| ((slope * i as f32 + translate) as i32).clamp(0, 255) as u8);
                }
                LookOp::Brightness { step, alpha } => {
                    let add = (step * 255.0) as i32;
                    self.blend_luts(alpha, |i| (i as i32 + add).clamp(0, 255) as u8);
                }
                LookOp::Linearize { tail, alpha } => self.linearize(tail, alpha),
                LookOp::Posterize { classes, alpha } => self.equalize(classes as i32, alpha),
                LookOp::Screen { mode, wavelength, angle } => self.screen(mode, wavelength, angle),
                LookOp::Convolve { kernel, normalize, abs } => self.convolve(&kernel, normalize, abs),
                _ => self.color_transform(&color_rows(op).expect("a colour operation")),
            }
        }
    }

    fn px(&self, i: usize, j: usize) -> usize {
        (j * self.w + i) * 4
    }

    fn set_stencil(&mut self, shape: StencilShape, mode: StencilMode, min: f32, max: f32, p: [f32; 4]) {
        let (w, h) = (self.w as f32, self.h as f32);
        self.shape = shape;
        self.mode = mode;
        self.min = min.clamp(-1.0, 1.0);
        self.max = max.clamp(-1.0, 1.0);
        self.center = ((w + p[0] * h) as i32 / 2, (h + p[1] * h) as i32 / 2);
        self.width = (p[2] * h) as i32 / 2;
        self.gamma = if p[3] <= 0.0 { 1.0 } else { p[3] };
        self.wavelength = if p[0] <= 0.0 { 10.0 } else { p[0] * h / 2.0 };
        self.sin = p[1].to_radians().sin();
        self.cos = p[1].to_radians().cos();
        self.start = ((w + p[0] * h) / 2.0, (h + p[1] * h) / 2.0);
        let end = ((w + p[2] * h) / 2.0, (h + p[3] * h) / 2.0);
        self.grad = (end.0 - self.start.0, end.1 - self.start.1);
        self.grad_n = self.grad.0 * self.grad.0 + self.grad.1 * self.grad.1;
    }

    fn alpha(&self, i: usize, j: usize) -> f32 {
        let (i32_, j32) = (i as i32, j as i32);
        let alpha = match self.shape {
            StencilShape::Uniform => 1.0,
            StencilShape::Vignette => {
                let d = ((i32_ - self.center.0) * (i32_ - self.center.0) + (j32 - self.center.1) * (j32 - self.center.1)) as f32;
                std::f32::consts::E.powf(-((d / (self.width * self.width) as f32).powf(self.gamma) / 2.0))
            }
            StencilShape::ScanLines => {
                let d = self.sin * i as f32 - self.cos * j as f32;
                if (2.0 * std::f32::consts::PI * d / self.wavelength).sin() > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            StencilShape::Gradient => {
                (((i as f32 - self.start.0) * self.grad.0 + (j as f32 - self.start.1) * self.grad.1) / self.grad_n).clamp(0.0, 1.0)
            }
        };
        self.min + alpha * (self.max - self.min)
    }

    fn blend(&mut self, at: usize, alpha: f32, c: [u8; 3]) {
        let inv = 1.0 - alpha;
        for k in 0..3 {
            let p = self.data[at + k] as f32;
            let c = c[k] as f32;
            self.data[at + k] = match self.mode {
                StencilMode::Blend => (inv * p + alpha * c) as u8,
                StencilMode::Add => (p + alpha * c).clamp(0.0, 255.0) as u8,
                StencilMode::AddBack => (inv * p + c).clamp(0.0, 255.0) as u8,
                StencilMode::Fade => (alpha * c) as u8,
            };
        }
    }

    fn color_correct(&mut self, r: &[u8; 256], g: &[u8; 256], b: &[u8; 256]) {
        for j in 0..self.h {
            for i in 0..self.w {
                let at = self.px(i, j);
                let c = [
                    r[self.data[at] as usize],
                    g[self.data[at + 1] as usize],
                    b[self.data[at + 2] as usize],
                ];
                self.blend(at, self.alpha(i, j), c);
            }
        }
    }

    /// A curve of values blended with the level by the channel's alpha.
    fn blend_luts(&mut self, alpha: [f32; 3], value: impl Fn(usize) -> u8) {
        let lut = |a: f32| {
            let mut t = [0u8; 256];
            for (i, v) in t.iter_mut().enumerate() {
                *v = ((1.0 - a) * i as f32 + a * value(i) as f32) as u8;
            }
            t
        };
        self.color_correct(&lut(alpha[0]), &lut(alpha[1]), &lut(alpha[2]));
    }

    fn color_transform(&mut self, rows: &M3) {
        for j in 0..self.h {
            for i in 0..self.w {
                let at = self.px(i, j);
                let s = [self.data[at] as f32, self.data[at + 1] as f32, self.data[at + 2] as f32];
                let c = rows.map(|r| (s[0] * r[0] + s[1] * r[1] + s[2] * r[2]).clamp(0.0, 255.0) as u8);
                self.blend(at, self.alpha(i, j), c);
            }
        }
    }

    fn convolve(&mut self, kernel: &M3, normalize: bool, abs: bool) {
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for &v in kernel.iter().flatten() {
            if v >= 0.0 {
                hi += v;
            } else {
                lo += v;
            }
        }
        if abs {
            hi = hi.abs().max(lo.abs());
            lo = 0.0;
        }
        let range = hi - lo;
        let src = self.data.clone();
        for j in 0..self.h {
            for i in 0..self.w {
                let at = self.px(i, j);
                if j == 0 || j == self.h - 1 || i == 0 || i == self.w - 1 {
                    // the last line takes the first one's stencil
                    let aj = if j == self.h - 1 { 0 } else { j };
                    self.blend(at, self.alpha(i, aj), [0; 3]);
                    continue;
                }
                let mut c = [0u8; 3];
                for (k, out) in c.iter_mut().enumerate() {
                    let mut v = 0.0f32;
                    for (r, row) in kernel.iter().enumerate() {
                        for (col, weight) in row.iter().enumerate() {
                            v += weight * src[self.px(i + col - 1, j + r - 1) + k] as f32;
                        }
                    }
                    if abs {
                        v = v.abs();
                    }
                    if normalize {
                        v = (v - lo) / range;
                    }
                    *out = v.clamp(0.0, 255.0) as u8;
                }
                self.blend(at, self.alpha(i, j), c);
            }
        }
    }

    fn screen(&mut self, mode: ScreenMode, wavelength: f32, angle: f32) {
        let wl = wavelength * self.h as f32 / 2.0;
        let (sin, cos) = angle.to_radians().sin_cos();
        let mut gamma = [0u8; 256];
        for (i, g) in gamma.iter_mut().enumerate() {
            *g = (255.0 * (i as f32 / 255.0).powf(0.25).clamp(0.0, 1.0)) as u8;
        }
        let tau = 2.0 * std::f32::consts::PI;
        for j in 0..self.h {
            for i in 0..self.w {
                let (fi, fj) = (i as f32, j as f32);
                let value = match mode {
                    ScreenMode::Sine2d => {
                        let di = cos * fi + sin * fj;
                        let dj = -sin * fi + cos * fj;
                        ((tau * di / wl).sin() * (tau * dj / wl).sin() + 1.0) * 255.0 / 2.0
                    }
                    ScreenMode::Line => ((tau * (sin * fi - cos * fj) / wl).sin() + 1.0) * 255.0 / 2.0,
                } as u8;
                let at = self.px(i, j);
                let red = self.data[at];
                let v = if red >= value { gamma[(red - value) as usize] } else { 0 };
                self.blend(at, self.alpha(i, j), [v; 3]);
            }
        }
    }

    fn cumulated(&mut self) -> [u32; 256] {
        if self.histogram.is_none() {
            let mut bins = [0u32; 256];
            for p in self.data.as_chunks::<4>().0 {
                bins[(p[0] as usize + p[1] as usize + p[2] as usize) / 3] += 1;
            }
            self.histogram = Some(bins);
        }
        let bins = self.histogram.expect("counted");
        let mut sum = 0;
        bins.map(|n| {
            sum += n;
            sum
        })
    }

    fn linearize(&mut self, tail: f32, alpha: [f32; 3]) {
        let cumulated = self.cumulated();
        let tail = tail.clamp(0.0, 1.0);
        let total = cumulated[255];
        let min_c = (total as f32 * tail) as u32;
        let max_c = (total as f32 * (1.0 - tail)) as u32;
        let mut min_v = 0usize;
        while min_v < 255 && cumulated[min_v] < min_c {
            min_v += 1;
        }
        let mut max_v = 255usize;
        while max_v > 0 && cumulated[max_v] > max_c {
            max_v -= 1;
        }
        if max_v == min_v {
            self.blend_luts(alpha, |i| if i < min_v { 0 } else { 255 });
        } else {
            let slope = 255.0 / (max_v as f32 - min_v as f32);
            let translate = -(min_v as f32) * slope;
            self.blend_luts(alpha, |i| ((slope * i as f32 + translate) as i32).clamp(0, 255) as u8);
        }
    }

    fn equalize(&mut self, classes: i32, alpha: [f32; 3]) {
        let classes = classes.clamp(2, 255) as u32;
        let cumulated = self.cumulated();
        let total = cumulated[255];
        let delta_count = total / classes;
        let delta_value = 256 / (classes - 1);
        let mut values = [0u8; 256];
        let (mut count, mut value) = (delta_count, 0u32);
        for (i, v) in values.iter_mut().enumerate() {
            *v = value as u8;
            if cumulated[i] >= count {
                count += delta_count;
                value = (value + delta_value).min(255);
            }
        }
        self.blend_luts(alpha, |i| values[i]);
    }
}

#[test]
fn every_legacy_look_reads() {
    let looks = legacy_looks();
    assert_eq!(looks.len(), 30);
    for (name, ops) in looks {
        assert!(!ops.is_empty(), "{name}");
        assert!(plan(ops).passes.len() < MAX_PASSES, "{name}");
    }
    let miniature = legacy_look("Miniature").expect("Miniature");
    assert_eq!(miniature.len(), 27);
    assert_eq!(miniature.iter().filter(|op| matches!(op, LookOp::Convolve { .. })).count(), 21);
    assert_eq!(
        legacy_look("Negative").as_deref(),
        Some(
            &[LookOp::Linearize {
                tail: 0.9,
                alpha: [1.0; 3]
            }][..]
        )
    );
}

#[test]
fn a_filter_file_reads_like_the_legacy_viewer() {
    let xml = br#"<llsd><array>
        <array><string>stencil</string><string>vignette</string><string>fade</string><real>0.5</real><real>1.0</real><real>0.1</real></array>
        <array><string>darken</string><real>0.2</real><real>1.0</real><real>0.5</real><real>0.0</real></array>
        <array><string>posterize</string><real>4.7</real></array>
        <array><string>sparkle</string></array>
        <array><string>screen</string><string>dots</string><real>0.02</real></array>
    </array></llsd>"#;
    let ops = parse_look(xml).expect("reads");
    assert_eq!(
        ops,
        [
            LookOp::Stencil {
                shape: StencilShape::Vignette,
                mode: StencilMode::Fade,
                min: 0.5,
                max: 1.0,
                params: [0.1, 0.0, 0.0, 0.0]
            },
            LookOp::Brightness {
                step: -0.2,
                alpha: [1.0, 0.5, 0.0]
            },
            LookOp::Posterize {
                classes: 4.0,
                alpha: [0.0; 3]
            },
            // the unknown operation is left out, the unknown screen is the first
            LookOp::Screen {
                mode: ScreenMode::Sine2d,
                wavelength: 0.02,
                angle: 0.0
            },
        ]
    );
    assert!(parse_look(b"<llsd><map></map></llsd>").is_err());
}

#[test]
fn passes_split_at_convolutions_and_before_the_first_histogram_curve() {
    let curve = LookOp::Linearize {
        tail: 0.1,
        alpha: [1.0; 3],
    };
    let stencil = LookOp::Stencil {
        shape: StencilShape::Vignette,
        mode: StencilMode::Blend,
        min: 0.0,
        max: 1.0,
        params: [0.0, 0.0, 1.0, 2.0],
    };
    // Posterize: blur darken contrast linearize posterize
    let p = plan(&[
        LookOp::blur(),
        LookOp::Brightness {
            step: -0.1,
            alpha: [1.0; 3],
        },
        curve,
        LookOp::Posterize {
            classes: 5.0,
            alpha: [1.0; 3],
        },
    ]);
    assert_eq!(p.passes, [(0, 2), (2, 4)]);
    assert_eq!(p.histogram_pass, Some(1));
    assert_eq!(p.curves, [[2, 0], [3, 1]]);
    // a stencil alone changes nothing: no pass for it
    let p = plan(&[stencil, curve, LookOp::GrayScale, stencil, LookOp::blur(), LookOp::blur()]);
    assert_eq!(p.passes, [(0, 4), (4, 5), (5, 6)]);
    assert_eq!(p.histogram_pass, Some(0));
}

#[test]
fn colour_rows_follow_the_legacy_matrices() {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for op in [LookOp::Saturate(1.0), LookOp::Rotate(0.0), LookOp::Rotate(360.0)] {
        let rows = color_rows(&op).expect("colour");
        for (r, i) in rows.iter().zip(identity) {
            for (a, b) in r.iter().zip(i) {
                assert!((a - b).abs() < 1e-5, "{op:?}: {rows:?}");
            }
        }
    }
    // no saturation: every channel the mean of the three
    let grey = color_rows(&LookOp::Saturate(0.0)).expect("colour");
    for row in grey {
        for v in row {
            assert!((v - 1.0 / 3.0).abs() < 1e-5, "{grey:?}");
        }
    }
    // a half turn of the hues keeps the greys
    let half = color_rows(&LookOp::Rotate(180.0)).expect("colour");
    for row in half {
        assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{half:?}");
    }
}

/// A test photo: soft gradients with a few hard edges and some noise.
fn test_image(w: usize, h: usize) -> Vec<u8> {
    let mut seed = 0x2545_f491u32;
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed % 23) as i32 - 11;
            let edge = if (x / 9 + y / 7) % 3 == 0 { 70 } else { 0 };
            let r = (x * 255 / w) as i32 + noise;
            let g = (y * 255 / h) as i32 + edge - noise / 2;
            let b = 255 - ((x + y) * 255 / (w + h)) as i32 + noise;
            out.extend([r, g, b].map(|v| v.clamp(0, 255) as u8));
            out.push(255);
        }
    }
    out
}

fn flip_rows(data: &[u8], w: usize) -> Vec<u8> {
    data.chunks_exact(w * 4).rev().flatten().copied().collect()
}

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

/// The adapter is the virtual GPU of the macOS runners (macos.yml, "Apple
/// Paravirtual device"), whose Metal arithmetic rounds further than a real
/// Apple GPU's.
fn virtual_apple_gpu() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&Default::default())).is_ok_and(|a| a.get_info().name.contains("Paravirtual"))
}

/// The look drawn by the GPU over `pixels` (rows going down) in `format`.
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    look: &PhotoLook,
    size: (u32, u32),
    pixels: &[u8],
) -> Vec<u8> {
    let mut looks = Looks::new(device);
    looks.prepare(device, format, size);
    let input = looks.targets.as_ref().map(|t| t.input.texture().clone()).expect("prepared");
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let row = size.0 * 4;
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(row),
        rows_per_image: Some(size.1),
    };
    queue.write_texture(input.as_image_copy(), pixels, layout, extent);
    // a read back's rows are aligned
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photo look test"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("photo look test"),
        size: crate::readback::readback_size((padded * size.1) as u64),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    looks.encode(device, queue, &mut encoder, look, &target.create_view(&Default::default()), None);
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                bytes_per_row: Some(padded),
                ..layout
            },
        },
        extent,
    );
    queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mapped = read.get_mapped_range(..).expect("mapped");
    mapped
        .chunks_exact(padded as usize)
        .flat_map(|r| &r[..row as usize])
        .copied()
        .collect()
}

fn look_over(ops: Arc<[LookOp]>, size: (u32, u32)) -> PhotoLook {
    PhotoLook {
        layers: vec![LookLayer {
            ops,
            intensity: 1.0,
            lut: None,
        }],
        compare: None,
        image: [0.0, 0.0, size.0 as f32, size.1 as f32],
        scale: 1.0,
        hold: false,
        focus: None,
    }
}

/// The mean difference of the levels, and how many are further apart than
/// the GPU's arithmetic explains: its pow, exp and sin are a little off, so
/// a truncation falls the other side of a level now and then, carried by
/// the next operations, most where posterize's classes and a screen's
/// edges amplify them (on 2026-10-26: at most 0.07 level on average and 33
/// of 18,432 levels by more than 2 on an RTX 4090; 0.18 and 225, The
/// Matrix, on the CI runner's software adapter). A wrong operation is
/// levels off everywhere.
fn differences(a: &[u8], b: &[u8]) -> (f64, usize) {
    let mut sum = 0u64;
    let mut far = 0;
    for (x, y) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for k in 0..3 {
            let d = (x[k] as i32 - y[k] as i32).unsigned_abs();
            sum += d as u64;
            far += usize::from(d > 2);
        }
    }
    (sum as f64 / (a.len() / 4 * 3) as f64, far)
}

#[test]
fn the_gpu_draws_every_legacy_look_like_the_legacy_viewer() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let (w, h) = (96usize, 64usize);
    let image = test_image(w, h);
    // the bounds of `differences`: a mean under 0.35 level and fewer than 1
    // level in 50 further than 2; on the macOS runners' virtual GPU, 0.6 and
    // 1 in 16 (The Matrix measured 0.42 and 738 of 18,432 there on
    // 2026-10-29, every other look within the usual bounds; a real Apple
    // GPU passes the usual ones)
    let (mean_max, far_share) = if virtual_apple_gpu() { (0.6, 16) } else { (0.35, 50) };
    let mut failed = Vec::new();
    for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb] {
        for (name, ops) in legacy_looks() {
            let mut reference = Reference::new(w, h, flip_rows(&image, w));
            reference.run(ops);
            let expected = flip_rows(&reference.data, w);
            let got = draw(
                &device,
                &queue,
                format,
                &look_over(ops.clone(), (w as u32, h as u32)),
                (w as u32, h as u32),
                &image,
            );
            let (mean, far) = differences(&expected, &got);
            if mean >= mean_max || far * far_share >= w * h * 3 {
                failed.push(format!("{name} ({format:?}): mean {mean:.3}, {far} levels further than 2"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn intensity_and_comparison_keep_the_original() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let (w, h) = (64u32, 32u32);
    let image = test_image(w as usize, h as usize);
    let negative = legacy_look("Negative").expect("Negative");
    let mut look = look_over(negative, (w, h));
    let full = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, (w, h), &image);
    look.layers[0].intensity = 0.0;
    let none = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, (w, h), &image);
    assert_eq!(none, image);
    look.layers[0].intensity = 0.5;
    let half = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, (w, h), &image);
    for ((a, b), c) in image.iter().zip(&full).zip(&half) {
        assert!((*a as f32 * 0.5 + *b as f32 * 0.5 - *c as f32).abs() <= 1.0);
    }
    // the left quarter as it is, the rest negative
    look.layers[0].intensity = 1.0;
    look.compare = Some(0.25);
    let compared = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, (w, h), &image);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = (y * w as usize + x) * 4;
            let expected = if x < w as usize / 4 { &image } else { &full };
            assert_eq!(compared[at..at + 4], expected[at..at + 4], "{x}, {y}");
        }
    }
}

#[test]
fn the_photo_inside_a_larger_view_keeps_its_own_coordinates() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    // a 48 x 32 photo drawn at the middle of an 80 x 48 view: the view's
    // pixels around it untouched, the vignette centred on the photo
    let (w, h) = (80u32, 48u32);
    let view = test_image(w as usize, h as usize);
    let ops: Arc<[LookOp]> = legacy_look("Toycamera").expect("Toycamera");
    let mut look = look_over(ops.clone(), (48, 32));
    look.image = [16.0, 8.0, 48.0, 32.0];
    let got = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, (w, h), &view);
    let photo: Vec<u8> = (8..40usize)
        .flat_map(|y| view[(y * 80 + 16) * 4..(y * 80 + 64) * 4].to_vec())
        .collect();
    let alone = draw(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &look_over(ops, (48, 32)),
        (48, 32),
        &photo,
    );
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = (y * 80 + x) * 4;
            if (16..64).contains(&x) && (8..40).contains(&y) {
                let inner = ((y - 8) * 48 + x - 16) * 4;
                assert_eq!(got[at..at + 4], alone[inner..inner + 4], "{x}, {y}");
            } else {
                assert_eq!(got[at..at + 4], view[at..at + 4], "{x}, {y}");
            }
        }
    }
}

#[test]
fn looks_shader_is_valid() {
    let module = naga::front::wgsl::parse_str(include_str!("../shaders/looks.wgsl")).expect("parses");
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .expect("valid");
}

/// The viewer stacks up to `MAX_LAYERS` looks, the same one as often as
/// wanted, and lays the retro style over them: that many of the heaviest and
/// it still fit in a frame's passes and histogram curves, so no layer is
/// ever left out of the picture.
#[test]
fn eight_of_the_heaviest_look_fit_in_a_frame() {
    assert_eq!(MAX_LAYERS, 8);
    let plans: Vec<(&str, Plan)> = legacy_looks()
        .iter()
        .map(|(name, ops)| (*name, plan(ops)))
        .chain(aurora_looks().iter().map(|look| (look.id, plan(&look.ops))))
        .collect();
    let (name, passes) = plans
        .iter()
        .map(|(n, p)| (*n, p.passes.len()))
        .max_by_key(|(_, n)| *n)
        .expect("looks");
    let retro = plan(&[RETRO]);
    assert_eq!((retro.passes.len(), retro.curves.len()), (1, 0));
    assert_eq!(FRAME_LAYERS, MAX_LAYERS + 1);
    assert!(
        MAX_LAYERS * passes < MAX_PASSES,
        "{MAX_LAYERS} x {name}: {passes} passes each, and the retro style's"
    );
    let (name, curves) = plans
        .iter()
        .map(|(n, p)| (*n, p.curves.len()))
        .max_by_key(|(_, n)| *n)
        .expect("looks");
    assert!(MAX_LAYERS * curves <= MAX_SLOTS, "{MAX_LAYERS} x {name}: {curves} curves each");
}

#[test]
fn every_aurora_look_reads_into_its_section() {
    let looks = aurora_looks();
    assert_eq!(looks.len(), 36);
    for look in looks {
        assert!(!look.ops.is_empty(), "{}", look.id);
        assert!(plan(&look.ops).passes.len() < MAX_PASSES, "{}", look.id);
    }
    let instant = aurora_look("instant").expect("instant");
    assert_eq!(instant.section, AuroraSection::Film);
    assert!(matches!(instant.ops.last(), Some(LookOp::Frame { .. })));
    assert!(plan(&aurora_look("subject").expect("subject").ops).focus);
}

#[test]
fn operations_that_read_around_start_a_pass() {
    let p = plan(&[LookOp::Saturate(1.2), LookOp::Chroma(0.01), LookOp::GrayScale, LookOp::Distort(0.2)]);
    assert_eq!(p.passes, [(0, 1), (1, 3), (3, 4)]);
    assert!(!p.focus);
}

fn draw_ops(ops: Vec<LookOp>, size: (u32, u32), image: &[u8], lut: Option<Arc<Lut>>) -> Option<Vec<u8>> {
    let _gpu = crate::test_gpu::lock();
    let (device, queue) = gpu()?;
    let mut look = look_over(ops.into(), size);
    look.layers[0].lut = lut;
    Some(draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, size, image))
}

#[test]
fn selective_colour_keeps_one_hue() {
    // a red pixel, a blue one, a grey one
    let image = [230u8, 20, 30, 255, 30, 40, 220, 255, 120, 120, 120, 255, 200, 30, 20, 255];
    let Some(out) = draw_ops(
        vec![LookOp::Selective {
            hue: 0.0,
            width: 22.0,
            soft: 14.0,
        }],
        (2, 2),
        &image,
        None,
    ) else {
        return;
    };
    assert_eq!(out[0..3], image[0..3]);
    // the blue one in grey
    assert!(out[4].abs_diff(out[6]) <= 1 && out[5].abs_diff(out[6]) <= 1, "{:?}", &out[4..8]);
    assert_eq!(out[8..11], image[8..11]);
}

#[test]
fn bars_leave_the_frame_of_their_ratio() {
    let (w, h) = (64u32, 36u32);
    let image = test_image(w as usize, h as usize);
    let Some(out) = draw_ops(
        vec![LookOp::Bars {
            ratio: 2.39,
            color: [0.0; 3],
        }],
        (w, h),
        &image,
        None,
    ) else {
        return;
    };
    // 64 / 2.39 = 26.8 rows kept: about 4.6 rows of bar at the top and bottom
    let row = |y: usize| &out[y * w as usize * 4..(y + 1) * w as usize * 4];
    assert!(row(0).chunks(4).all(|p| p[..3] == [0, 0, 0]));
    assert!(row(35).chunks(4).all(|p| p[..3] == [0, 0, 0]));
    assert_eq!(row(18), &image[18 * w as usize * 4..19 * w as usize * 4]);
}

#[test]
fn an_identity_table_changes_nothing() {
    let (w, h) = (32u32, 16u32);
    let image = test_image(w as usize, h as usize);
    let Some(out) = draw_ops(vec![LookOp::Lut], (w, h), &image, Some(Arc::new(Lut::identity(33)))) else {
        return;
    };
    let (mean, far) = differences(&image, &out);
    assert!(mean < 0.6 && far == 0, "mean {mean}, {far} far");
}

#[test]
fn every_aurora_look_draws() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let (w, h) = (96u32, 64u32);
    let image = test_image(w as usize, h as usize);
    for look in aurora_looks() {
        eprintln!("drawing {}", look.id);
        let out = draw(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8Unorm,
            &look_over(look.ops.clone(), (w, h)),
            (w, h),
            &image,
        );
        // without the scene's depth, the depth looks leave it as it is
        if !matches!(look.id, "subject" | "background-blur" | "miniature-3d") {
            assert_ne!(out, image, "{} changes nothing", look.id);
        }
    }
}

#[test]
fn stacked_layers_draw_one_after_the_other() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let (w, h) = (64u32, 48u32);
    let image = test_image(w as usize, h as usize);
    let sepia = legacy_look("Sepia").expect("Sepia");
    let toy = legacy_look("Toycamera").expect("Toycamera");
    let both: Arc<[LookOp]> = sepia.iter().chain(toy.iter()).copied().collect();
    let one = draw(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &look_over(both, (w, h)),
        (w, h),
        &image,
    );
    let mut stacked = look_over(sepia.clone(), (w, h));
    stacked.layers.push(LookLayer {
        ops: toy.clone(),
        intensity: 1.0,
        lut: None,
    });
    let two = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &stacked, (w, h), &image);
    assert_eq!(one, two);
    // a layer at 0 % leaves the one below as it is
    stacked.layers[1].intensity = 0.0;
    let first = draw(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &look_over(sepia, (w, h)),
        (w, h),
        &image,
    );
    let under = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &stacked, (w, h), &image);
    assert_eq!(first, under);
}

/// A 360° snapshot's faces are looked at one by one, so only an operation
/// that depends on a pixel's colour alone is applied to them. This match has
/// no wildcard: a new operation must be classified here, and with it the
/// answer of `is_pointwise` is checked for every operation of every look.
#[test]
fn only_pointwise_operations_are_applied_to_the_faces_of_a_360_snapshot() {
    fn pointwise(op: &LookOp) -> bool {
        match op {
            LookOp::Sepia
            | LookOp::GrayScale
            | LookOp::Saturate(_)
            | LookOp::Rotate(_)
            | LookOp::Gamma { .. }
            | LookOp::Colorize { .. }
            | LookOp::Contrast { .. }
            | LookOp::Brightness { .. }
            | LookOp::ColorTransform(_)
            | LookOp::Selective { .. }
            | LookOp::GradientMap(_)
            | LookOp::Split { .. }
            | LookOp::Lut => true,
            // a place in the frame, the neighbours, the depth or the histogram
            LookOp::Stencil { .. }
            | LookOp::Linearize { .. }
            | LookOp::Posterize { .. }
            | LookOp::Screen { .. }
            | LookOp::Convolve { .. }
            | LookOp::Grain { .. }
            | LookOp::Chroma(_)
            | LookOp::Distort(_)
            | LookOp::Bars { .. }
            | LookOp::Frame { .. }
            | LookOp::Pixelate(_)
            | LookOp::Retro { .. }
            | LookOp::Glitch { .. }
            | LookOp::Paint(_)
            | LookOp::Clarity { .. }
            | LookOp::Glow { .. }
            | LookOp::Fog { .. }
            | LookOp::DepthBlur { .. }
            | LookOp::Subject { .. } => false,
        }
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    let legacy = parse::legacy_looks().iter().map(|(name, ops)| (name.to_string(), ops.clone()));
    let aurora = parse::aurora_looks().iter().map(|look| (look.id.to_string(), look.ops.clone()));
    for (name, ops) in legacy.chain(aurora) {
        let layer = LookLayer {
            ops: ops.clone(),
            intensity: 1.0,
            lut: None,
        };
        let expected = ops.iter().all(pointwise);
        assert_eq!(layer.is_pointwise(), expected, "{name}");
        for op in ops.iter() {
            assert_eq!(op.is_pointwise(), pointwise(op), "{name}: {op:?}");
        }
        if expected { kept.push(name) } else { dropped.push(name) }
    }
    for name in ["Sepia", "BlackAndWhite", "Intense", "keep-red"] {
        assert!(kept.iter().any(|k| k == name), "{name} is a colour look: {kept:?}");
    }
    for name in ["Sharpen", "Spotlight", "Posterize", "fine-grain", "fisheye", "pixel", "haze"] {
        assert!(dropped.iter().any(|k| k == name), "{name} is not: {dropped:?}");
    }
}

/// The retro style as Preferences first gives it, over a small photo.
const RETRO: LookOp = LookOp::Retro {
    lines: 12.0,
    levels: 32.0,
    dither: true,
    wobble: 0.0,
    warp: 0.0,
};

/// What the retro style makes of `image`, worked out apart from the shader:
/// blocks of `block` pixels, the level each takes from its middle texel
/// (an odd block) and the 4 x 4 Bayer matrix as it is usually written.
fn retro_by_hand(image: &[u8], (w, h): (usize, usize), block: usize, levels: usize, dither: bool) -> Vec<u8> {
    const BAYER: [[f64; 4]; 4] = [
        [0.0, 8.0, 2.0, 10.0],
        [12.0, 4.0, 14.0, 6.0],
        [3.0, 11.0, 1.0, 9.0],
        [15.0, 7.0, 13.0, 5.0],
    ];
    let steps = (levels - 1) as f64;
    let mut out = Vec::with_capacity(image.len());
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x / block, y / block);
            // (the last block may be cut: its middle stays in the photo)
            let mx = (cx * block + block / 2).min(w - 1);
            let my = (cy * block + block / 2).min(h - 1);
            let threshold = if dither { (BAYER[cy % 4][cx % 4] + 0.5) / 16.0 } else { 0.5 };
            for k in 0..3 {
                let v = f64::from(image[(my * w + mx) * 4 + k]);
                let level = (v * steps / 255.0 + threshold).floor().min(steps);
                out.push((level * 255.0 / steps).round() as u8);
            }
            out.push(255);
        }
    }
    out
}

/// The share of the levels that differ: a level on the edge of a threshold
/// may fall on its other side.
fn off(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(x, y)| x != y).count() as f64 / a.len() as f64
}

#[test]
fn the_retro_style_draws_blocks_of_few_dithered_colours() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    // 63 rows for 12 lines: blocks of 5, the last ones cut
    let size = (97u32, 63u32);
    let image = test_image(97, 63);
    for (levels, dither) in [(32.0, true), (32.0, false), (8.0, true), (256.0, true), (2.0, true)] {
        let op = LookOp::Retro {
            lines: 12.0,
            levels,
            dither,
            wobble: 0.0,
            warp: 0.0,
        };
        let got = draw(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8Unorm,
            &look_over(Arc::from([op]), size),
            size,
            &image,
        );
        let by_hand = retro_by_hand(&image, (97, 63), 5, levels as usize, dither);
        let wrong = off(&got, &by_hand);
        assert!(wrong < 0.01, "{levels} levels, dither {dither}: {:.1} % off", wrong * 100.0);
    }
}

#[test]
fn the_retro_style_keeps_black_white_and_every_colour_of_256_levels() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let size = (64u32, 64u32);
    // one line a pixel: only the colours change
    let look = |levels| {
        let op = LookOp::Retro {
            lines: 64.0,
            levels,
            dither: true,
            wobble: 0.0,
            warp: 0.0,
        };
        look_over(Arc::from([op]), size)
    };
    for v in [0u8, 255] {
        let flat: Vec<u8> = std::iter::repeat_n([v, v, v, 255], 64 * 64).flatten().collect();
        for levels in [2.0, 32.0, 256.0] {
            let got = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look(levels), size, &flat);
            assert_eq!(got, flat, "{v} on {levels} levels");
        }
    }
    let image = test_image(64, 64);
    let got = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look(256.0), size, &image);
    assert!(off(&got, &image) < 0.01, "256 levels change nothing");
}

/// A photo drawn in tiles: the blocks and their pattern are laid out on the
/// whole photo, so that a tile shows what the photo drawn whole does.
#[test]
fn a_tile_shows_the_retro_blocks_of_the_whole_photo() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let (w, h) = (96usize, 60usize);
    let image = test_image(w, h);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let whole_look = look_over(Arc::from([RETRO]), (w as u32, h as u32));
    let whole = draw(&device, &queue, format, &whole_look, (w as u32, h as u32), &image);
    // a tile that starts within a block, away from its borders' blocks
    let (x0, y0, tw, th) = (33usize, 17usize, 48usize, 36usize);
    let crop = |from: &[u8], x: usize, y: usize, cw: usize, ch: usize| -> Vec<u8> {
        (y..y + ch)
            .flat_map(|r| from[(r * w + x) * 4..(r * w + x + cw) * 4].to_vec())
            .collect()
    };
    let mut tile_look = whole_look.clone();
    tile_look.image[0] = -(x0 as f32);
    tile_look.image[1] = -(y0 as f32);
    let tile = draw(
        &device,
        &queue,
        format,
        &tile_look,
        (tw as u32, th as u32),
        &crop(&image, x0, y0, tw, th),
    );
    let guard = 5;
    let kept: Vec<u8> = (guard..th - guard)
        .flat_map(|r| tile[(r * tw + guard) * 4..(r * tw + tw - guard) * 4].to_vec())
        .collect();
    let same = crop(&whole, x0 + guard, y0 + guard, tw - 2 * guard, th - 2 * guard);
    assert!(off(&kept, &same) < 0.01, "{:.1} % off", off(&kept, &same) * 100.0);
}

/// The retro style is not one of the eight looks of a stack: over a full
/// one, it is still drawn.
#[test]
fn the_retro_style_is_drawn_over_a_full_stack() {
    let _gpu = crate::test_gpu::lock();
    let Some((device, queue)) = gpu() else {
        return;
    };
    let size = (97u32, 63u32);
    let image = test_image(97, 63);
    let mut look = look_over(legacy_look("Negative").expect("Negative"), size);
    // eight looks that leave the picture as it is
    look.layers[0].intensity = 0.0;
    look.layers = vec![look.layers[0].clone(); MAX_LAYERS];
    let full = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, size, &image);
    assert_eq!(full, image);
    look.layers.push(LookLayer {
        ops: Arc::from([RETRO]),
        intensity: 1.0,
        lut: None,
    });
    let got = draw(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, &look, size, &image);
    let by_hand = retro_by_hand(&image, (97, 63), 5, 32, true);
    assert!(off(&got, &by_hand) < 0.01, "{:.1} % off", off(&got, &by_hand) * 100.0);
}

fn shapes_look(lines: f32, wobble: f32, warp: f32, size: (u32, u32)) -> PhotoLook {
    let op = LookOp::Retro {
        lines,
        levels: 32.0,
        dither: true,
        wobble,
        warp,
    };
    look_over(Arc::from([op]), size)
}

#[test]
fn the_retro_shapes_snap_to_the_pixels_the_look_draws() {
    let size = (1600u32, 900u32);
    assert_eq!(look_over(legacy_look("Negative").expect("Negative"), size).shapes(size), None);
    assert_eq!(shapes_look(240.0, 0.0, 0.0, size).shapes(size), None, "neither asked for");
    // 900 rows for 240 lines: blocks of 4
    let shapes = shapes_look(240.0, 1.0, 0.4, size).shapes(size).expect("shapes");
    assert_eq!((shapes.origin, shapes.warp), (glam::Vec2::new(-1.0, 1.0), 0.4));
    assert!((shapes.cell - glam::Vec2::new(8.0 / 1600.0, 8.0 / 900.0)).length() < 1e-6);
    let twice = shapes_look(240.0, 2.0, 0.0, size).shapes(size).expect("shapes");
    assert!((twice.cell - shapes.cell * 2.0).length() < 1e-6);
    // 1080 rows: 4.5 goes to 4, as the shader's `round` does
    let hd = shapes_look(240.0, 1.0, 0.0, (1920, 1080)).shapes((1920, 1080)).expect("shapes");
    assert!((hd.cell.y - 8.0 / 1080.0).abs() < 1e-6);
}

/// The second camera's picture has its own size: the style's pixels are a
/// share of its height and cover it. The headset's eyes go without.
#[test]
fn the_retro_style_follows_the_second_cameras_size_and_leaves_the_headset() {
    let window = (2560u32, 1440u32);
    let filter = look_over(legacy_look("Negative").expect("Negative"), window);
    let mut both = shapes_look(240.0, 1.0, 0.4, window);
    both.layers.insert(0, filter.layers[0].clone());
    let small = both.clone().retro_placed_on([800, 480]);
    assert_eq!((small.image, small.scale), ([0.0, 0.0, 800.0, 480.0], 1.0));
    // 480 rows for 240 lines: blocks of 2
    let shapes = small.shapes((800, 480)).expect("shapes");
    assert!((shapes.cell - glam::Vec2::new(4.0 / 800.0, 4.0 / 480.0)).length() < 1e-6);
    assert_eq!(filter.clone().retro_placed_on([800, 480]), filter);

    assert_eq!(both.without_retro(), Some(filter));
    assert_eq!(shapes_look(240.0, 1.0, 0.4, window).without_retro(), None);
}

/// A photo's tile has the whole photo's grid: the same places, seen through
/// the tile's own coordinates.
#[test]
fn a_tile_has_the_retro_grid_of_the_whole_photo() {
    let photo = (4000u32, 2160u32);
    let whole = shapes_look(240.0, 1.0, 0.0, photo).shapes(photo).expect("shapes");
    let (at, tile) = (glam::Vec2::new(1300.0, 700.0), (1024u32, 768u32));
    let mut look = shapes_look(240.0, 1.0, 0.0, photo);
    look.image[0] = -at.x;
    look.image[1] = -at.y;
    let part = look.shapes(tile).expect("shapes");
    // in pixels of the photo, y down
    let pixels =
        |ndc: glam::Vec2, size: (u32, u32)| glam::Vec2::new((ndc.x + 1.0) * 0.5 * size.0 as f32, (1.0 - ndc.y) * 0.5 * size.1 as f32);
    let origin = pixels(part.origin, tile) + at;
    assert!((origin - pixels(whole.origin, photo)).length() < 1e-2, "{origin}");
    let side = |s: &Shapes, size: (u32, u32)| s.cell * 0.5 * glam::Vec2::new(size.0 as f32, size.1 as f32);
    assert!((side(&part, tile) - side(&whole, photo)).length() < 1e-3);
}

/// object.wgsl `retro_snap` and `retro_warp` as they are, over clip
/// positions, with a frame whose `retro` is given.
fn shapes_on_gpu(retro: [[f32; 4]; 2], clips: &[[f32; 4]]) -> Option<Vec<[f32; 4]>> {
    use wgpu::util::DeviceExt;
    let _gpu = crate::test_gpu::lock();
    let (device, queue) = gpu()?;
    let object = crate::object_wgsl();
    let function = |name: &str| {
        let start = object.find(&format!("fn {name}(")).expect("the function");
        let end = start + object[start..].find("\n}").expect("its end");
        format!("{}\n}}\n", &object[start..end])
    };
    let source = format!(
        "const RETRO_PATH: bool = true;
        struct Frame {{ retro: array<vec4<f32>, 2> }};
        @group(0) @binding(0) var<uniform> frame: Frame;
        @group(0) @binding(1) var<storage, read_write> clips: array<vec4<f32>>;
        {}{}
        @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
            let clip = clips[id.x];
            clips[id.x] = vec4<f32>(retro_snap(clip, frame.retro[0].xy).xyw, retro_warp(clip.w));
        }}",
        function("retro_snap"),
        function("retro_warp"),
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("retro shapes test"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("retro shapes test"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let buffer = |contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let frame = buffer(bytemuck::cast_slice(&retro), wgpu::BufferUsages::UNIFORM);
    let data = buffer(
        bytemuck::cast_slice(clips),
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: crate::readback::readback_size(data.size()),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: data.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(clips.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&data, 0, &read, 0, data.size());
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("done");
    let view = read.slice(..).get_mapped_range().expect("mapped");
    Some(bytemuck::cast_slice(&view).to_vec())
}

#[test]
fn the_vertices_snap_to_the_nearest_retro_pixel_and_stay_there() {
    let size = (1600u32, 900u32);
    let shapes = shapes_look(240.0, 1.0, 0.0, size).shapes(size).expect("shapes");
    // (reverse z: 0.1 is well in front of the near plane)
    let at = |x: f32, y: f32, w: f32| [(x / 800.0 - 1.0) * w, (1.0 - y / 450.0) * w, 0.1, w];
    let behind = [3.0, 2.0, 0.1, -1.0];
    let nearer = [0.3, 0.2, 0.1, 0.05];
    let clips = [at(101.0, 203.0, 5.0), at(102.5, 201.0, 40.0), behind, nearer];
    let Some(still) = shapes_on_gpu(shapes.uniform(glam::Vec2::ZERO), &clips) else {
        return;
    };
    let pixels = |c: [f32; 4]| ((c[0] / c[2] + 1.0) * 800.0, (1.0 - c[1] / c[2]) * 450.0);
    for (got, want) in [(still[0], (100.0, 204.0)), (still[1], (104.0, 200.0))] {
        let (x, y) = pixels(got);
        assert!((x - want.0).abs() < 0.01 && (y - want.1).abs() < 0.01, "{x} {y} for {want:?}");
    }
    for (got, was) in [(still[2], behind), (still[3], nearer)] {
        assert_eq!([got[0], got[1], got[2]], [was[0], was[1], was[3]], "left where it is");
    }
    // the anti-aliasing's jitter moves the vertex and its grid alike: the
    // same cell, moved by the jitter
    let jitter = glam::Vec2::new(0.9 / 1600.0, -0.8 / 900.0);
    let moved = clips[0..2]
        .iter()
        .map(|c| [c[0] + jitter.x * c[3], c[1] + jitter.y * c[3], c[2], c[3]]);
    let moved = shapes_on_gpu(shapes.uniform(jitter), &moved.collect::<Vec<_>>()).expect("a GPU");
    for (a, b) in still.iter().zip(&moved) {
        let d = glam::Vec2::new(b[0] / b[2] - a[0] / a[2], b[1] / b[2] - a[1] / a[2]);
        assert!((d - jitter).length() < 1e-5, "{d}");
    }
    // without the style, every position is the very one given
    let off = shapes_on_gpu([[0.0; 4]; 2], &clips).expect("a GPU");
    for (got, was) in off.iter().zip(&clips) {
        assert_eq!(*got, [was[0], was[1], was[3], 1.0]);
    }
}

/// The coordinate halfway on screen between two vertices, one ten times as
/// far as the other, as the rasterizer interpolates it.
#[test]
fn the_textures_lose_their_perspective_with_the_warp() {
    let (near, far) = (2.0f32, 20.0f32);
    let middle = |warp: f32| {
        let g = shapes_on_gpu([[0.0; 4], [warp, 0.0, 0.0, 0.0]], &[[0.0, 0.0, 0.1, near], [0.0, 0.0, 0.1, far]])?;
        let (a, b) = (g[0][3] / near, g[1][3] / far);
        // 0 at the near vertex, 1 at the far one
        Some(b / (a + b))
    };
    let Some(none) = middle(0.0) else { return };
    assert!((none - near / (near + far)).abs() < 1e-5, "the true perspective: {none}");
    let whole = middle(1.0).expect("a GPU");
    assert!((whole - 0.5).abs() < 1e-3, "halfway on screen is halfway on the texture: {whole}");
    let part = middle(0.4).expect("a GPU");
    assert!(none < part && part < whole, "{none} {part} {whole}");
}

/// The pick's view is a few pixels of the main one: its grid is the same
/// places seen closer, or a click would land beside the shape drawn.
#[test]
fn the_pick_sees_the_main_views_grid() {
    let size = (1600u32, 900u32);
    let main = shapes_look(240.0, 1.0, 0.0, size)
        .shapes(size)
        .expect("shapes")
        .uniform(glam::Vec2::ZERO);
    let narrow = crate::drawn_pick::narrow(500, 300, size.0, size.1);
    let seen = Shapes::seen_through(main, narrow);
    for k in [0.0f32, 125.0, 130.0] {
        let place = glam::Vec2::new(main[0][0] + k * main[0][2], main[0][1] - k * main[0][3]);
        let through = narrow * place.extend(0.5).extend(1.0);
        let cell = glam::Vec2::new(seen[0][0] + k * seen[0][2], seen[0][1] - k * seen[0][3]);
        assert!((through.truncate().truncate() - cell).length() < 0.02, "{through} {cell}");
    }
}
