//! Counts clipping on points the solver never looks at: triangle centres and the middle of hair pieces.
use crate::grid::Grid;
use crate::math::*;
use crate::{Capsule, Engine, Layer, nearest, side};

/// Only what is deeper than this counts.
const DEEP: f32 = 0.001;

#[derive(Default, Clone, Copy, Debug)]
#[repr(C)]
pub struct Clipping {
    pub cloth_body: f32,
    pub layers: f32,
    pub hair_body: f32,
    pub hair_cloth: f32,
    pub hair_hair: f32,
    /// Deepest one, metres: cloth, then hair.
    pub deepest_cloth: f32,
    pub deepest_hair: f32,
    /// Longest edge against its length at rest or in the pose, less 1.
    pub stretch: f32,
    /// Mean height of the hair tips above the skinned pose: hair that flies up clips nothing.
    pub lift: f32,
    /// Hair points that rest on the body (not the head) or on a garment.
    pub touch: f32,
    pub of_cloth: f32,
    pub of_hair: f32,
}

fn depth(body: &[Capsule], mask: u32, p: V3) -> f32 {
    let caps = body.iter().enumerate().filter(|(c, _)| mask >> c & 1 == 1);
    caps.map(|(_, c)| c.r - len(sub(p, lerp(c.a, c.b, c.along(p))))).fold(0.0, f32::max)
}

fn signed(l: &Layer, g: &Grid, p: V3) -> Option<f32> {
    let [t] = nearest::<1>(l, g, p, crate::REACH)?;
    side(&l.x, l.tris[t as usize], p).filter(|s| s.off2 <= 0.004 * 0.004).map(|s| s.d)
}

fn tell(count: &mut f32, deepest: &mut f32, d: f32) -> bool {
    if d > DEEP {
        *count += 1.0;
        *deepest = deepest.max(d);
    }
    d > DEEP
}

/// `head`: the capsules of the head, which hair always touches.
pub fn clipping(e: &Engine, head: u32) -> Clipping {
    clipping_at(e, head, &mut Vec::new())
}

/// [`clipping`] that also lists where the counted points are.
pub fn clipping_at(e: &Engine, head: u32, at: &mut Vec<V3>) -> Clipping {
    at.clear();
    let mut r = Clipping::default();
    let centres = |l: &Layer| -> Vec<V3> {
        l.tris
            .iter()
            .map(|t| mul(t.iter().fold([0.0; 3], |s, &i| add(s, l.x[i as usize])), 1.0 / 3.0))
            .collect()
    };
    let all: Vec<_> = e.layers.iter().map(centres).collect();
    let grids: Vec<_> = e
        .layers
        .iter()
        .map(|l| {
            let mut g = Grid::default();
            g.triangles(&l.x, &l.tris, crate::REACH);
            g
        })
        .collect();
    for (i, l) in e.layers.iter().enumerate() {
        if l.skin {
            continue;
        }
        r.stretch = r.stretch.max(stretch(l).0);
        // a layer apart from the others is never tested against them or the capsules: counting its points
        // would only shrink the shares
        if l.apart {
            continue;
        }
        r.of_cloth += all[i].len() as f32;
        for &p in &all[i] {
            if tell(&mut r.cloth_body, &mut r.deepest_cloth, depth(&e.body, l.body_mask, p)) {
                at.push(p);
            }
        }
        for j in (0..i).filter(|&j| !e.layers[j].apart) {
            for (p, d) in all[i].iter().filter_map(|&p| signed(&e.layers[j], &grids[j], p).map(|d| (p, d))) {
                if tell(&mut r.layers, &mut r.deepest_cloth, -d) {
                    at.push(p);
                }
            }
            for (p, d) in all[j].iter().filter_map(|&p| signed(l, &grids[i], p).map(|d| (p, d))) {
                if tell(&mut r.layers, &mut r.deepest_cloth, d) {
                    at.push(p);
                }
            }
        }
    }
    let h = &e.hair;
    let under: Vec<usize> = (0..e.layers.len()).filter(|&i| e.layers[i].under_hair).collect();
    let (mut mids, mut strand) = (Vec::new(), Vec::new());
    for i in 0..h.x.len() {
        let k = i % h.pts;
        if k == h.pts - 1 {
            r.lift += (h.x[i][2] - h.goal[i][2]) / (h.x.len() / h.pts) as f32;
        }
        if k < 3 {
            continue;
        }
        r.of_hair += 1.0;
        let p = lerp(h.x[i], h.x[i - 1], 0.5);
        // inside her: the capsules that hair touches, or her surface
        let mut inside = depth(&e.body, h.body_mask, p);
        for &l in &under {
            if let Some(d) = signed(&e.layers[l], &grids[l], p) {
                if e.layers[l].skin {
                    inside = inside.max(-d);
                } else if tell(&mut r.hair_cloth, &mut r.deepest_hair, -d) {
                    at.push(p);
                }
            }
        }
        if tell(&mut r.hair_body, &mut r.deepest_hair, inside) {
            at.push(p);
        }
        let near = |d: Option<f32>| d.is_some_and(|d| d.abs() < 0.008);
        if depth(&grown(&e.body), !head, h.x[i]) > 0.0 || under.iter().any(|&l| near(signed(&e.layers[l], &grids[l], h.x[i]))) {
            r.touch += 1.0;
        }
        mids.push(p);
        strand.push(i / h.pts);
    }
    let mut g = Grid::default();
    g.points(&mids, 0.004);
    for i in 0..mids.len() {
        let mut hit = false;
        g.near(mids[i], |j| {
            let j = j as usize;
            hit |= j < i && strand[j] != strand[i] && dist2(mids[i], mids[j]) < 0.002 * 0.002;
        });
        r.hair_hair += hit as u32 as f32;
    }
    r
}

/// For a drawn mesh around layer `inner`: share of its triangle centres inside that layer, inside the body, and the deepest.
pub fn drawn_clipping(e: &Engine, inner: usize, x: &[V3], tris: &[[u32; 3]]) -> [f32; 3] {
    let l = &e.layers[inner];
    let mut g = Grid::default();
    g.triangles(&l.x, &l.tris, crate::REACH);
    let (mut layer, mut body, mut deepest) = (0.0, 0.0, 0.0);
    for t in tris {
        let p = mul(t.iter().fold([0.0; 3], |s, &i| add(s, x[i as usize])), 1.0 / 3.0);
        tell(&mut layer, &mut deepest, -signed(l, &g, p).unwrap_or(0.0));
        tell(&mut body, &mut deepest, depth(&e.body, !0, p));
    }
    [layer / tris.len() as f32, body / tris.len() as f32, deepest]
}

/// Triangle centres of layer `inner` that lie outside layer `outer`, where they can be seen: how many, and the
/// deepest.
pub fn showing_through(e: &Engine, inner: usize, outer: usize) -> (f32, f32) {
    let (a, b) = (&e.layers[inner], &e.layers[outer]);
    let mut g = Grid::default();
    g.triangles(&b.x, &b.tris, crate::REACH);
    let (mut count, mut deepest) = (0.0, 0.0);
    for t in &a.tris {
        let p = mul(t.iter().fold([0.0; 3], |s, &i| add(s, a.x[i as usize])), 1.0 / 3.0);
        tell(&mut count, &mut deepest, signed(b, &g, p).unwrap_or(0.0));
    }
    (count, deepest)
}

fn grown(body: &[Capsule]) -> Vec<Capsule> {
    body.iter().map(|c| Capsule { r: c.r + 0.008, ..*c }).collect()
}

/// The edge pulled most beyond what the cloth has at rest and what the pose itself asks for (a bent knee), and where.
fn stretch(l: &Layer) -> (f32, V3) {
    let all = l.links.iter().filter(|k| k.stiff == 1.0).map(|k| {
        let (i, j) = (k.a as usize, k.b as usize);
        let asked = k.len.max(len(sub(l.goal[i], l.goal[j])));
        (len(sub(l.x[i], l.x[j])) / asked - 1.0, lerp(l.x[i], l.x[j], 0.5))
    });
    all.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default()
}

/// [`stretch`] of every layer.
pub fn stretched(e: &Engine) -> Vec<(f32, V3)> {
    e.layers.iter().map(stretch).collect()
}
