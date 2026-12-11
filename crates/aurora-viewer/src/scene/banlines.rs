// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llglsandbox.cpp, llinventory/llparcel.h,
//   newview/llviewerparcelmgr.cpp, newview/llviewerparcelmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Ban lines (LLViewerParcelMgr::renderCollisionSegments): the wall on the
//! borders of the parcel the agent may not enter, 5000 m high when banned
//! (or when the region blocks fly-over), 50 m otherwise, shown when
//! ShowBanLines says so.
//!
//! When it shows, where it stands and how high are Firestorm's
//! (llglsandbox.cpp / llviewerparcelmgr.cpp, originally LGPL 2.1, Linden
//! Research, Inc.). Its look is Aurora's own, a deliberate difference
//! (the human, 2026-12-11): Firestorm draws yellow stripes
//! (world/NoEntryLines.png), green ones for a parcel that sells passes
//! (NoEntryPassLines.png), over the whole wall within 13 m. Aurora draws a
//! grid lit around the avatar, a ribbon at its waist that names the reason
//! (banned, group, access list, pass for sale, each with its color and its
//! icon) and a line of light on the ground, which keeps the 13 m
//! (`banlines/layout.rs`). The pictures are drawn by code
//! (`banlines/art.rs`).

mod art;
mod layout;

use crate::world::World;
use aurora_render::types::flags;
use aurora_render::{DrawCmd, DrawRecord, MeshAlloc, MipLevel, Renderer, Vertex};
use crossbeam_channel::{Receiver, TryRecvError};
use glam::{Mat4, Vec3};
use layout::{Art, Reason, Tint};
use std::time::{Duration, Instant};

const REGION_FLAGS_BLOCK_FLYOVER: u32 = 1 << 27;
/// How long the pictures wait when their layers were refused for good (the
/// page table full) before they are made again.
const REFUSED_RETRY: Duration = Duration::from_secs(2);

/// Pictures drawn on a thread, then held until the GPU has them (crossbeam's
/// receiver: the scene is shared with the threads that read it).
struct Drawn<T> {
    job: Option<Receiver<T>>,
    ready: Option<T>,
    /// The thread ended without them: not started again.
    failed: bool,
}

impl<T> Default for Drawn<T> {
    fn default() -> Self {
        Self {
            job: None,
            ready: None,
            failed: false,
        }
    }
}

impl<T: Send + 'static> Drawn<T> {
    fn start(&mut self, draw: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(draw());
        });
        *self = Self {
            job: Some(rx),
            ready: None,
            failed: false,
        };
    }

    fn idle(&self) -> bool {
        self.job.is_none() && self.ready.is_none() && !self.failed
    }

    /// What the thread drew, once it has.
    fn poll(&mut self) -> Option<&T> {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(drawn) => {
                    self.ready = Some(drawn);
                    self.job = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.job = None;
                    self.failed = true;
                }
            }
        }
        self.ready.as_ref()
    }
}

#[derive(Default)]
pub struct BanLines {
    quad: Option<MeshAlloc>,
    /// The shared pictures (`art::SHARED`), drawn once, and their textures.
    pictures: Drawn<Vec<art::Mips>>,
    art: Option<[u32; art::SHARED.len()]>,
    /// The ribbon's label: the reason and the language it is drawn for,
    /// then its texture, its width in metres and the share of its picture
    /// it takes.
    label_for: Option<(Reason, &'static str)>,
    label_drawn: Drawn<Option<art::Label>>,
    label: Option<(u32, f32, [f32; 2])>,
    /// Layers refused (video memory or the page table full): not asked
    /// again before then, rather than every frame.
    retry_at: Option<Instant>,
    records: Vec<u32>,
    /// Blended draws with the point they are sorted by among the other
    /// alpha faces.
    pub cmds: Vec<(Vec3, DrawCmd)>,
}

fn create(renderer: &mut Renderer, mips: &art::Mips) -> Option<u32> {
    let levels: Vec<MipLevel> = mips
        .iter()
        .map(|(w, h, d)| MipLevel {
            width: *w,
            height: *h,
            data: d,
        })
        .collect();
    renderer.create_texture(&levels)
}

/// The colors of a reason (sRGB): its own, a lighter one for the bright
/// strokes, white, and the dark ink of the label. They are the wall's own,
/// as Firestorm's yellow and green are its images': told apart over any
/// scenery, whatever the interface's theme.
fn color(reason: Reason, tint: Tint) -> [f32; 3] {
    let main: [u8; 3] = match reason {
        Reason::Banned => [255, 86, 110],
        Reason::List => [255, 180, 70],
        Reason::Group => [110, 160, 255],
        Reason::Pass => [60, 220, 150],
    };
    let rgb = match tint {
        Tint::Main => main,
        // 45 % of the way to white
        Tint::Light => main.map(|c| c + ((u16::from(255 - c) * 9) / 20) as u8),
        Tint::White => [255; 3],
        Tint::Ink => [18, 14, 32],
    };
    rgb.map(|c| f32::from(c) / 255.0)
}

impl BanLines {
    pub fn clear(&mut self, renderer: &mut Renderer) {
        for r in self.records.drain(..) {
            renderer.records.free(r);
        }
        self.cmds.clear();
        if let Some(q) = self.quad.take() {
            renderer.free_mesh(q);
        }
        for s in self.art.take().into_iter().flatten() {
            renderer.free_texture(s);
        }
        if let Some((s, ..)) = self.label.take() {
            renderer.free_texture(s);
        }
        self.pictures = Drawn::default();
        self.label_drawn = Drawn::default();
        self.label_for = None;
        self.retry_at = None;
    }

    /// The renderer could not stage the texels of these slots: the wall's
    /// own leave `lost`, and are drawn and made again at the next update
    /// (the shared pictures together).
    pub fn texture_lost(&mut self, lost: &mut Vec<u32>, renderer: &mut Renderer) {
        if let Some(t) = self.art.filter(|t| t.iter().any(|s| lost.contains(s))) {
            self.art = None;
            lost.retain(|s| !t.contains(s));
            for s in t {
                renderer.free_texture(s);
            }
        }
        if let Some((slot, ..)) = self.label.filter(|(slot, ..)| lost.contains(slot)) {
            self.label = None;
            self.label_for = None;
            lost.retain(|s| *s != slot);
            renderer.free_texture(slot);
        }
    }

    /// Rebuild the wall's draws for this frame. `mode`: ShowBanLines;
    /// `time`: seconds, for the pulse and the labels' drift, which
    /// `animate` (no reduced motion) lets run.
    pub fn update(&mut self, renderer: &mut Renderer, world: &World, mode: u8, eye: Vec3, time: f32, animate: bool) {
        self.cmds.clear();
        let mut used = 0;
        if world.map.ban_lines_visible(mode) {
            used = self.build(renderer, world, eye, animate.then_some(time));
        }
        for r in self.records.drain(used..) {
            renderer.records.free(r);
        }
    }

    /// The shared pictures' textures, once drawn and accepted.
    fn shared(&mut self, renderer: &mut Renderer, now: Instant) -> Option<[u32; art::SHARED.len()]> {
        if self.art.is_some() {
            return self.art;
        }
        if self.pictures.idle() {
            self.pictures.start(art::shared);
        }
        if let Some(drawn) = self.pictures.poll()
            && self.retry_at.is_none_or(|at| now >= at)
        {
            let made: Vec<u32> = drawn.iter().map_while(|mips| create(renderer, mips)).collect();
            match <[u32; art::SHARED.len()]>::try_from(made) {
                Ok(slots) => {
                    self.art = Some(slots);
                    self.retry_at = None;
                }
                Err(made) => {
                    // (the ones made are not kept alone; all again when
                    // video memory may hold their page, or a little later)
                    for s in made {
                        renderer.free_texture(s);
                    }
                    let at = renderer.textures.retry_after_refusal().filter(|&at| at > now);
                    self.retry_at = Some(at.unwrap_or(now + REFUSED_RETRY));
                }
            }
        }
        if self.art.is_some() {
            // (their texels are on the GPU)
            self.pictures = Drawn::default();
        }
        self.art
    }

    /// The label of this reason in the interface's language, once drawn
    /// and accepted: drawn again when either changes.
    fn label(&mut self, renderer: &mut Renderer, reason: Reason, now: Instant) -> Option<(u32, f32, [f32; 2])> {
        let wanted = (reason, aurora_i18n::language());
        if self.label_for != Some(wanted) {
            self.label_for = Some(wanted);
            if let Some((slot, ..)) = self.label.take() {
                renderer.free_texture(slot);
            }
            let words = art::words(reason);
            self.label_drawn.start(move || art::label(art::icon(reason), words));
        }
        if self.label.is_none()
            && let Some(Some(drawn)) = self.label_drawn.poll()
            && self.retry_at.is_none_or(|at| now >= at)
        {
            match create(renderer, &drawn.mips) {
                Some(slot) => self.label = Some((slot, drawn.width, drawn.share)),
                None => {
                    let at = renderer.textures.retry_after_refusal().filter(|&at| at > now);
                    self.retry_at = Some(at.unwrap_or(now + REFUSED_RETRY));
                }
            }
        }
        if self.label.is_some() {
            self.label_drawn = Drawn::default();
        }
        self.label
    }

    fn build(&mut self, renderer: &mut Renderer, world: &World, eye: Vec3, time: Option<f32>) -> usize {
        let Some(c) = world.map.collision.as_ref() else {
            return 0;
        };
        let (Some(region), Some(offset)) = (world.regions.get(&c.handle), world.region_offset(c.handle)) else {
            return 0;
        };
        if self.quad.is_none() {
            // unit quad (s along x, t along z), both windings
            let v = [
                Vertex::new([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0]),
                Vertex::new([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0]),
                Vertex::new([0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 1.0]),
                Vertex::new([1.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 1.0]),
            ];
            self.quad = renderer.upload_mesh(&v, &[0, 1, 3, 0, 3, 2, 0, 3, 1, 0, 2, 3]);
        }
        let now = Instant::now();
        let reason = Reason::of(c.kind, c.use_pass);
        let shared = self.shared(renderer, now);
        // (the wall shows without its label until the label is drawn)
        let label = self.label(renderer, reason, now);
        let (Some(quad), Some(shared)) = (self.quad, shared) else {
            return 0;
        };
        let hm = &region.heightmap;
        let per_edge = hm.size_x / layout::STEP as u32;
        let border = hm.size_x as f32 - 0.1;
        let flyover = region
            .info
            .as_ref()
            .is_some_and(|i| i.region_flags & REGION_FLAGS_BLOCK_FLYOVER != 0);
        let view = layout::View {
            cell: &|x, y| c.cell(x as u32, y as u32, per_edge),
            per_edge: per_edge as i32,
            ground: &|x, y| hm.sample(x.min(border), y.min(border)),
            height: if c.kind == 1 || flyover {
                layout::BAN_HEIGHT
            } else {
                layout::PARCEL_HEIGHT
            },
            me: world.agent.position - offset,
            eye: eye - offset,
            time,
            label: label.map(|(_, width, _)| width),
        };
        let mut used = 0;
        for piece in layout::pieces(&view) {
            let (slot, st) = match (art::SHARED.iter().position(|a| *a == piece.art), label) {
                (Some(i), _) => (shared[i], piece.st),
                // the label's coordinates are shares of what it takes of
                // its picture
                (None, Some((slot, _, share))) if piece.art == Art::Label => {
                    let [s0, t0, s1, t1] = piece.st;
                    (slot, [s0 * share[0], t0 * share[1], s1 * share[0], t1 * share[1]])
                }
                _ => continue,
            };
            let [first, second] = piece.edges;
            let model = Mat4::from_cols(
                first.extend(0.0),
                first.cross(second).normalize_or_zero().extend(0.0),
                second.extend(0.0),
                (offset + piece.origin).extend(1.0),
            );
            let [r, g, b] = color(reason, piece.tint);
            // The picture's s goes from st[0] to st[2] along the quad's x,
            // its rows from st[1] to st[3] along the quad's z. ll_uv gives
            // uv * scale + offset once its scaling around 0.5 is undone
            // (the last two terms), then reads the rows from the top: 1 - t.
            let (su, sv) = (st[2] - st[0], st[1] - st[3]);
            let (ou, ov) = (st[0], 1.0 - st[1]);
            let rec = DrawRecord {
                model: model.to_cols_array_2d(),
                base_color: [r, g, b, piece.alpha],
                uv_st: [su, sv, ou + 0.5 * su - 0.5, ov + 0.5 * sv - 0.5],
                tex: [
                    slot,
                    aurora_render::textures::FLAT_NORMAL,
                    aurora_render::textures::WHITE,
                    aurora_render::textures::WHITE,
                ],
                flags: [flags::FULLBRIGHT | flags::ALPHA_BLEND, 0, 0, 0],
                // the OIT tie-break: a namespace of their own and the
                // piece's place on the wall (not its rank among the visible
                // ones, which changes as you walk)
                identity: [aurora_render::oit_tie(*b"aurora-ban-line!", piece.tie), 0, 0, 0],
                ..Default::default()
            };
            let record = match self.records.get(used) {
                Some(&r) => {
                    renderer.records.set_if_changed(r, rec);
                    r
                }
                None => {
                    let r = renderer.records.alloc(rec);
                    self.records.push(r);
                    r
                }
            };
            used += 1;
            self.cmds.push((
                offset + piece.sort,
                DrawCmd {
                    index_count: quad.index_count,
                    first_index: quad.index_offset,
                    base_vertex: quad.vertex_offset as i32,
                    record,
                    bounds: [0.0; 4],
                },
            ));
        }
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_has_colors_of_its_own() {
        let reasons = [Reason::Banned, Reason::Group, Reason::List, Reason::Pass];
        for (i, a) in reasons.iter().enumerate() {
            for b in &reasons[i + 1..] {
                assert_ne!(color(*a, Tint::Main), color(*b, Tint::Main));
            }
            let (main, light) = (color(*a, Tint::Main), color(*a, Tint::Light));
            // the light one is the same hue nearer white, never past it
            assert!(main.iter().zip(light).all(|(m, l)| l >= *m && l <= 1.0));
            assert!(light.iter().sum::<f32>() > main.iter().sum::<f32>());
            // the label is dark on its ribbon
            assert!(color(*a, Tint::Ink).iter().sum::<f32>() < 0.4);
            assert_eq!(color(*a, Tint::White), [1.0; 3]);
        }
    }

    #[test]
    fn pictures_drawn_on_a_thread_come_once_they_are_done() {
        let mut drawn: Drawn<u32> = Drawn::default();
        assert!(drawn.idle());
        assert_eq!(drawn.poll(), None);
        drawn.start(|| 7);
        assert!(!drawn.idle());
        let end = Instant::now() + Duration::from_secs(10);
        while drawn.poll().is_none() && Instant::now() < end {
            std::thread::yield_now();
        }
        assert_eq!(drawn.poll(), Some(&7));
        // a thread that ends without them is not started again
        let mut lost: Drawn<u32> = Drawn::default();
        let (tx, rx) = crossbeam_channel::bounded(1);
        drop(tx);
        lost.job = Some(rx);
        assert_eq!(lost.poll(), None);
        assert!(!lost.idle());
    }
}
