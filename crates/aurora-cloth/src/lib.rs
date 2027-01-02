//! Layered cloth and hair, physics only. Metres, seconds, z up.
//!
//! The caller gives the skinned pose of every frame ([`Engine::layers`]`.to`, [`Engine::hair`]`.to`,
//! [`Engine::body_to`]) and calls [`Engine::advance`]. The engine takes fixed steps between the last pose
//! and the new one. Garments are solved from the inside out, so each one stays outside the ones under it;
//! hair comes last and rests on whatever is outermost.
//!
//! Points are moved directly and speed follows from where they were (position based dynamics, a widely
//! published method). Positions are `f32`: keep the figure near the origin and use [`Engine::shift`].

pub mod classify;
pub mod figure;
pub mod grid;
pub mod math;
pub mod probe;
pub mod wrap;

use grid::Grid;
use math::*;

/// Longest step; a frame is cut into equal steps no longer than this, so it ends exactly on the given pose.
pub const STEP: f32 = 1.0 / 240.0;
const GRAVITY: f32 = -9.81 * 0.8;
/// How far off a surface a point is kept.
const GAP_BODY: f32 = 0.007;
const GAP_CLOTH: f32 = 0.006;
const GAP_HAIR: f32 = 0.007;
const GAP_STRAND: f32 = 0.005;
/// Surfaces farther away than this are not looked at.
const REACH: f32 = 0.05;
/// Contacts are only looked up this close: the gap and what a point moves before the next search.
const LOOK: f32 = 0.025;
/// Most a layer contact moves a point in one go.
const MAX_PUSH: f32 = 0.012;
/// The first points of a strand follow the head.
pub const ROOT_POINTS: usize = 2;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    pub a: V3,
    pub b: V3,
    pub r: f32,
}

impl Capsule {
    fn mix(&self, to: &Capsule, f: f32) -> Capsule {
        Capsule {
            a: lerp(self.a, to.a, f),
            b: lerp(self.b, to.b, f),
            r: to.r,
        }
    }
    /// Nearest point of the axis, as a share of the way from `a` to `b`.
    pub fn along(&self, p: V3) -> f32 {
        let d = sub(self.b, self.a);
        (dot(sub(p, self.a), d) / dot(d, d).max(1e-12)).clamp(0.0, 1.0)
    }
}

/// What trades speed against stiffness.
#[derive(Clone, Copy, Debug)]
pub struct Tune {
    /// Rounds of links and contacts in a step.
    pub rounds: usize,
    /// Passes over the links in a round.
    pub passes: usize,
    /// Every other pass goes backwards.
    pub both_ways: bool,
    /// No point gets farther from the held edge than the cloth is long.
    pub tether: bool,
    /// Contacts are looked up again after this many steps.
    pub search_every: u32,
    /// Friction, against the usual.
    pub rub: f32,
    /// No edge gets longer than this share beyond rest (or the pose); 0 = no limit.
    pub limit: f32,
    /// Apply the limit once more after the contacts.
    pub limit_last: bool,
}

impl Default for Tune {
    fn default() -> Tune {
        Tune {
            rounds: 2,
            passes: 1,
            both_ways: false,
            tether: true,
            search_every: 4,
            rub: 0.3,
            limit: 0.1,
            limit_last: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Link {
    a: u32,
    b: u32,
    len: f32,
    stiff: f32,
}

/// One garment. Give them to the engine from the inside out.
pub struct Layer {
    pub name: &'static str,
    pub tris: Vec<[u32; 3]>,
    /// 1 = follows the skinned pose, 0 = free, between = pulled back to it.
    pub hold: Vec<f32>,
    /// Bit `i`: collides with body capsule `i`.
    pub body_mask: u32,
    /// Hair rests on it.
    pub under_hair: bool,
    /// Not one of the garments over one another: no layer contacts with the others.
    pub apart: bool,
    /// The surface of the body itself, fully skinned: not solved, not counted as cloth.
    pub skin: bool,
    /// No point gets farther than this from the skinned pose: for what is worn close.
    pub leash: f32,
    /// Share of gravity it feels. A mesh is modelled as it hangs: the full pull on top would drag curls and flares
    /// straight.
    pub weight: f32,
    /// The skinned pose this frame has to reach.
    pub to: Vec<V3>,
    pub x: Vec<V3>,
    from: Vec<V3>,
    goal: Vec<V3>,
    old: Vec<V3>,
    links: Vec<Link>,
    near: Vec<u32>,
    /// Nearest held point along the cloth, and how far that is.
    tether: Vec<(u32, f32)>,
    /// The point each one is welded to (itself, unless the mesh has two points in one place).
    twin: Vec<u32>,
}

impl Layer {
    pub fn new(name: &'static str, rest: Vec<V3>, tris: Vec<[u32; 3]>, hold: Vec<f32>) -> Layer {
        Layer::with_edges(name, rest, tris, &[], hold)
    }
    /// Also links `edges` that no triangle covers: a hair card narrower than the net has no triangle of its own.
    /// A point that no chain of links ties to a held one, even partly, is held, so that nothing ever falls out of the figure.
    pub fn with_edges(name: &'static str, rest: Vec<V3>, tris: Vec<[u32; 3]>, edges: &[[u32; 2]], mut hold: Vec<f32>) -> Layer {
        assert_eq!(rest.len(), hold.len());
        let n = rest.len();
        // UV and material seams double their points: weld those in one place, or the seam opens
        let mut places = std::collections::HashMap::new();
        let twin: Vec<u32> = (0..n)
            .map(|i| *places.entry(rest[i].map(|c| (c * 1e4).round() as i32)).or_insert(i as u32))
            .collect();
        for (i, &m) in twin.iter().enumerate() {
            let m = m as usize;
            hold[m] = hold[m].max(hold[i]);
        }
        let tris: Vec<[u32; 3]> = tris.iter().map(|t| t.map(|i| twin[i as usize])).collect();
        let mut links = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut across = std::collections::HashMap::new();
        let mut link = |a: u32, b: u32, stiff: f32| {
            if a != b && seen.insert((a.min(b), a.max(b))) {
                links.push(Link {
                    a,
                    b,
                    len: len(sub(rest[a as usize], rest[b as usize])),
                    stiff,
                });
            }
        };
        for t in &tris {
            for k in 0..3 {
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                link(a, b, 1.0);
                // the two corners across a shared edge: a weak link against folding
                if let Some(other) = across.insert((a.min(b), a.max(b)), c) {
                    link(other, c, 0.12);
                }
            }
        }
        for e in edges {
            link(twin[e[0] as usize], twin[e[1] as usize], 1.0);
        }
        // a loose part with nothing held would fall for ever: it follows the pose instead
        let anchored: Vec<f32> = hold.iter().map(|&h| if h > 0.0 { 1.0 } else { 0.0 }).collect();
        for (h, (to, _)) in hold.iter_mut().zip(tethers(n, &links, &anchored)) {
            if to == NONE {
                *h = 1.0;
            }
        }
        let tether = tethers(n, &links, &hold);
        Layer {
            tether,
            twin,
            name,
            tris,
            hold,
            body_mask: !0,
            under_hair: true,
            apart: false,
            skin: false,
            leash: f32::MAX,
            weight: 1.0,
            links,
            to: rest.clone(),
            x: rest.clone(),
            from: rest.clone(),
            goal: rest.clone(),
            old: rest,
            near: vec![0; n],
        }
    }
    /// The pose the last step was taken towards: what `x` belongs to. It lags `to` while too little time has
    /// passed to step, so whatever is carried along by `x - posed` stays put on such a frame.
    pub fn posed(&self) -> &[V3] {
        &self.from
    }
    fn free(&self, i: usize) -> bool {
        self.hold[i] < 1.0
    }
    fn weld(&mut self) {
        for i in 0..self.x.len() {
            let m = self.twin[i] as usize;
            if m != i {
                (self.x[i], self.old[i]) = (self.x[m], self.old[m]);
            }
        }
    }
}

/// Shortest way along the links from every point to a held one.
fn tethers(n: usize, links: &[Link], hold: &[f32]) -> Vec<(u32, f32)> {
    let mut best: Vec<(u32, f32)> = (0..n)
        .map(|i| if hold[i] >= 1.0 { (i as u32, 0.0) } else { (NONE, f32::MAX) })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (a, b, len) in links.iter().flat_map(|l| [(l.a, l.b, l.len), (l.b, l.a, l.len)]) {
            let (from, d) = best[a as usize];
            if from != NONE && d + len < best[b as usize].1 - 1e-6 {
                best[b as usize] = (from, d + len);
                changed = true;
            }
        }
    }
    best
}

/// Strands of `pts` points each, root first.
pub struct Hair {
    pub pts: usize,
    pub to: Vec<V3>,
    pub x: Vec<V3>,
    pub body_mask: u32,
    from: Vec<V3>,
    goal: Vec<V3>,
    old: Vec<V3>,
    len1: Vec<f32>,
    len2: Vec<f32>,
    reach: Vec<f32>,
    near: Vec<u32>,
}

impl Hair {
    pub fn new(pts: usize, rest: Vec<V3>) -> Hair {
        assert!(pts > ROOT_POINTS && rest.len().is_multiple_of(pts));
        let n = rest.len();
        let (mut len1, mut len2, mut reach) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let k = i % pts;
            if k > 0 {
                len1[i] = len(sub(rest[i], rest[i - 1]));
            }
            if k > 1 {
                len2[i] = len(sub(rest[i], rest[i - 2]));
                reach[i] = reach[i - 1] + len1[i];
            }
        }
        Hair {
            pts,
            body_mask: !0,
            len1,
            len2,
            reach,
            near: vec![0; n],
            to: rest.clone(),
            x: rest.clone(),
            from: rest.clone(),
            goal: rest.clone(),
            old: rest,
        }
    }
}

/// A point and the triangles of another layer close to it.
struct Near<const N: usize> {
    point: u32,
    tris: [u32; N],
}

struct Pair {
    inner: usize,
    outer: usize,
    outer_points: Vec<Near<3>>,
    inner_points: Vec<Near<2>>,
}

pub struct Engine {
    pub layers: Vec<Layer>,
    pub hair: Hair,
    pub body_to: Vec<Capsule>,
    /// Air speed against the figure, as an acceleration.
    pub wind: V3,
    pub tune: Tune,
    pub layer_contact: bool,
    pub hair_contact: bool,
    /// Most steps in one call of [`Engine::advance`]: a slow frame takes longer steps instead of making itself slower.
    pub most_steps: u32,
    /// Times the cloth was put back to the skinned pose (first frame, jumps, bad numbers).
    pub resets: u32,
    body: Vec<Capsule>,
    body_old: Vec<Capsule>,
    body_from: Vec<Capsule>,
    pairs: Vec<Pair>,
    hair_cloth: Vec<(u32, Near<2>)>,
    strand_pairs: Vec<(u32, u32)>,
    grids: Vec<Grid>,
    strand_grid: Grid,
    /// Time too short to step yet.
    left: f32,
    /// Length of the last step, which the stored speeds belong to.
    h: f32,
    steps: u32,
}

impl Engine {
    pub fn new(layers: Vec<Layer>, hair: Hair, body: Vec<Capsule>) -> Engine {
        assert!(body.len() <= 32);
        let grids = layers.iter().map(|_| Grid::default()).collect();
        let mut e = Engine {
            layers,
            hair,
            body: body.clone(),
            body_old: body.clone(),
            body_from: body.clone(),
            body_to: body,
            wind: [0.0; 3],
            tune: Tune::default(),
            layer_contact: true,
            hair_contact: true,
            most_steps: u32::MAX,
            resets: 0,
            pairs: Vec::new(),
            hair_cloth: Vec::new(),
            strand_pairs: Vec::new(),
            grids,
            strand_grid: Grid::default(),
            left: 0.0,
            h: STEP,
            steps: 0,
        };
        e.reset();
        e.resets = 0;
        e
    }

    pub fn body(&self) -> &[Capsule] {
        &self.body
    }

    /// Put everything on the skinned pose, at rest.
    pub fn reset(&mut self) {
        for l in &mut self.layers {
            for v in [&mut l.from, &mut l.goal, &mut l.old, &mut l.x] {
                v.copy_from_slice(&l.to);
            }
        }
        let h = &mut self.hair;
        for v in [&mut h.from, &mut h.goal, &mut h.old, &mut h.x] {
            v.copy_from_slice(&h.to);
        }
        for b in [&mut self.body, &mut self.body_old, &mut self.body_from] {
            b.copy_from_slice(&self.body_to);
        }
        self.resets += 1;
        self.steps = 0;
        self.left = 0.0;
        self.h = STEP;
    }

    /// Where every point of a layer is against its pose, and its speed (m/s).
    pub fn state(&self, layer: usize) -> Vec<(V3, V3)> {
        let l = &self.layers[layer];
        let points = l.x.iter().zip(&l.old).zip(&l.from);
        points
            .map(|((&x, &old), &from)| (sub(x, from), mul(sub(x, old), 1.0 / self.h)))
            .collect()
    }

    /// Give a layer such a state, right after [`Engine::reset`].
    pub fn set_state(&mut self, layer: usize, state: &[(V3, V3)]) {
        let l = &mut self.layers[layer];
        for (i, &(off, speed)) in state.iter().enumerate().take(l.x.len()) {
            if l.hold[i] < 1.0 {
                l.x[i] = add(l.to[i], off);
                l.old[i] = sub(l.x[i], mul(speed, self.h));
            }
        }
    }

    /// Follow a pose that has jumped: everything keeps its place against it, at rest.
    pub fn follow(&mut self) {
        let still = |s: Vec<(V3, V3)>| s.into_iter().map(|(off, _)| (off, [0.0; 3])).collect::<Vec<_>>();
        let states: Vec<_> = (0..self.layers.len()).map(|l| still(self.state(l))).collect();
        self.reset();
        for (l, s) in states.iter().enumerate() {
            self.set_state(l, s);
        }
    }

    /// Move the origin by `-d`: every stored position changes, no speed does.
    pub fn shift(&mut self, d: V3) {
        let h = &mut self.hair;
        let mut all: Vec<&mut Vec<V3>> = vec![&mut h.to, &mut h.x, &mut h.from, &mut h.goal, &mut h.old];
        for l in &mut self.layers {
            all.extend([&mut l.to, &mut l.x, &mut l.from, &mut l.goal, &mut l.old]);
        }
        for v in all {
            v.iter_mut().for_each(|p| *p = sub(*p, d));
        }
        for b in [&mut self.body, &mut self.body_old, &mut self.body_from, &mut self.body_to] {
            for c in b.iter_mut() {
                c.a = sub(c.a, d);
                c.b = sub(c.b, d);
            }
        }
    }

    /// Run up to the pose in `to` / `body_to`. Time beyond 0.1 s is dropped. Returns the steps taken: with none
    /// (a frame shorter than a step), `x` still belongs to the pose before.
    pub fn advance(&mut self, dt: f32) -> u32 {
        self.left = (self.left + dt.max(0.0)).min(0.1);
        if self.left < 0.5 * STEP {
            return 0;
        }
        let time = std::mem::take(&mut self.left);
        let steps = ((time / STEP - 1e-3).ceil() as u32).clamp(1, self.most_steps.max(1));
        let h = time / steps as f32;
        let jump = self
            .body_from
            .iter()
            .zip(&self.body_to)
            .map(|(a, b)| len(sub(a.a, b.a)))
            .fold(0.0, f32::max);
        if jump.is_nan() || jump > 60.0 * time.max(STEP) {
            self.reset();
            return steps;
        }
        for s in 1..=steps {
            let f = s as f32 / steps as f32;
            for l in &mut self.layers {
                mix(&mut l.goal, &l.from, &l.to, f);
            }
            mix(&mut self.hair.goal, &self.hair.from, &self.hair.to, f);
            std::mem::swap(&mut self.body, &mut self.body_old);
            for (i, c) in self.body.iter_mut().enumerate() {
                *c = self.body_from[i].mix(&self.body_to[i], f);
            }
            if self.steps.is_multiple_of(self.tune.search_every) {
                self.search();
            }
            self.steps += 1;
            self.step(h);
        }
        for l in &mut self.layers {
            l.from.copy_from_slice(&l.to);
        }
        self.hair.from.copy_from_slice(&self.hair.to);
        self.body_from.copy_from_slice(&self.body_to);
        let ok = |v: &[V3]| v.iter().flatten().all(|c| c.is_finite());
        if !(ok(&self.hair.x) && self.layers.iter().all(|l| ok(&l.x))) {
            self.reset();
        }
        steps
    }

    fn search(&mut self) {
        for l in &mut self.layers {
            near_body(&self.body, l.body_mask, &l.x, &mut l.near);
        }
        near_body(&self.body, self.hair.body_mask, &self.hair.x, &mut self.hair.near);
        self.pairs.clear();
        self.hair_cloth.clear();
        self.strand_pairs.clear();
        for (l, g) in self.layers.iter().zip(&mut self.grids) {
            g.triangles(&l.x, &l.tris, LOOK);
        }
        if self.layer_contact {
            for inner in 0..self.layers.len() {
                for outer in inner + 1..self.layers.len() {
                    let (a, b) = (&self.layers[inner], &self.layers[outer]);
                    if a.apart || b.apart {
                        continue;
                    }
                    self.pairs.push(Pair {
                        inner,
                        outer,
                        outer_points: nearest_all(a, &self.grids[inner], &b.x, LOOK, |i| b.free(i)),
                        inner_points: nearest_all(b, &self.grids[outer], &a.x, LOOK, |i| a.twin[i] == i as u32),
                    });
                }
            }
        }
        if !self.hair_contact {
            return;
        }
        let h = &self.hair;
        for (li, l) in self.layers.iter().enumerate().filter(|(_, l)| l.under_hair) {
            let found = nearest_all(l, &self.grids[li], &h.x, LOOK, |i| i % h.pts >= ROOT_POINTS);
            self.hair_cloth.extend(found.into_iter().map(|n| (li as u32, n)));
        }
        let look = 0.011;
        self.strand_grid.points(&h.x, look);
        for i in (0..h.x.len()).filter(|i| i % h.pts >= ROOT_POINTS) {
            let mut count = 0;
            self.strand_grid.near(h.x[i], |j| {
                let j = j as usize;
                if count < 8 && j < i && j % h.pts >= ROOT_POINTS && j / h.pts != i / h.pts && dist2(h.x[i], h.x[j]) < look * look {
                    self.strand_pairs.push((j as u32, i as u32));
                    count += 1;
                }
            });
        }
    }

    fn step(&mut self, time: f32) {
        let pull = [
            self.wind[0] * time * time,
            self.wind[1] * time * time,
            (self.wind[2] + GRAVITY) * time * time,
        ];
        // damping works against how the figure as a whole moves, not against the world:
        // walking, flying or riding must not feel like a gale
        let mut carry = [0.0; 3];
        for (now, was) in self.body.iter().zip(&self.body_old) {
            carry = add(carry, mul(sub(add(now.a, now.b), add(was.a, was.b)), 0.5));
        }
        let carry = mul(carry, 1.0 / self.body.len().max(1) as f32);
        let scale = time / std::mem::replace(&mut self.h, time);
        let [cloth, hair] = [0.992f32, 0.990].map(|k| k.powf(time / STEP));
        for l in &mut self.layers {
            let pull = [pull[0], pull[1], pull[2] - (1.0 - l.weight) * GRAVITY * time * time];
            for i in 0..l.x.len() {
                let fixed = l.hold[i] >= 1.0;
                fall(&mut l.x[i], &mut l.old[i], l.goal[i], fixed, (scale, cloth), carry, pull);
            }
        }
        let h = &mut self.hair;
        for i in 0..h.x.len() {
            fall(
                &mut h.x[i],
                &mut h.old[i],
                h.goal[i],
                i % h.pts < ROOT_POINTS,
                (scale, hair),
                carry,
                pull,
            );
        }
        let tune = self.tune;
        // a longer step is pulled back as far as the short ones together
        let longer = (time / STEP).powi(2);
        for turn in 0..tune.rounds {
            for l in self.layers.iter_mut().filter(|l| !l.skin) {
                for pass in 0..tune.passes {
                    let one = |k: &Link| {
                        let (a, b) = (k.a as usize, k.b as usize);
                        pull_link(&mut l.x, a, b, k.len, k.stiff, l.hold[a] < 1.0, l.hold[b] < 1.0);
                    };
                    if !tune.both_ways || (turn + pass).is_multiple_of(2) {
                        l.links.iter().for_each(one);
                    } else {
                        l.links.iter().rev().for_each(one);
                    }
                }
                if tune.limit > 0.0 {
                    limit_stretch(l, tune.limit);
                }
                if tune.tether {
                    for i in 0..l.x.len() {
                        let (to, reach) = l.tether[i];
                        if to != NONE && reach > 0.0 {
                            let d = sub(l.x[i], l.x[to as usize]);
                            let far = len(d);
                            // a bent knee needs more length than the cloth has at rest
                            let most = (reach * 1.02).max(len(sub(l.goal[i], l.goal[to as usize])));
                            if far > most {
                                l.x[i] = add(l.x[to as usize], mul(d, most / far));
                            }
                        }
                    }
                }
                if l.leash < f32::MAX {
                    for i in 0..l.x.len() {
                        let d = sub(l.x[i], l.goal[i]);
                        let far2 = dot(d, d);
                        if far2 > l.leash * l.leash {
                            l.x[i] = add(l.goal[i], mul(d, l.leash / far2.sqrt()));
                        }
                    }
                }
                if turn == 0 {
                    for i in 0..l.x.len() {
                        if l.hold[i] > 0.0 && l.hold[i] < 1.0 {
                            l.x[i] = lerp(l.x[i], l.goal[i], (l.hold[i] * longer).min(1.0));
                        }
                    }
                }
            }
            self.strands(turn == 0);
            // contacts last and from the inside out, so that an outer layer has the final word on itself
            for i in 0..self.layers.len() {
                on_body(&self.body, &self.body_old, GAP_BODY, &mut self.layers[i], tune.rub);
                for p in self.pairs.iter().filter(|p| p.outer == i) {
                    let (inner, outer) = self.layers.split_at_mut(i);
                    on_layer(p, &inner[p.inner], &mut outer[0], tune.rub);
                }
            }
            if tune.limit_last && turn + 1 == tune.rounds {
                for l in self.layers.iter_mut().filter(|l| !l.skin) {
                    limit_stretch(l, tune.limit);
                }
            }
            let h = &mut self.hair;
            for (li, n) in &self.hair_cloth {
                let i = n.point as usize;
                push_out(&mut h.x[i], &mut h.old[i], &self.layers[*li as usize], &n.tris, GAP_HAIR, tune.rub);
            }
            for i in 0..h.x.len() {
                if h.near[i] != 0 && i % h.pts >= ROOT_POINTS {
                    off_body(
                        &self.body,
                        &self.body_old,
                        h.near[i],
                        GAP_HAIR,
                        &mut h.x[i],
                        &mut h.old[i],
                        tune.rub,
                    );
                }
            }
        }
        self.layers.iter_mut().for_each(Layer::weld);
    }

    fn strands(&mut self, first: bool) {
        let h = &mut self.hair;
        for i in 0..h.x.len() {
            let k = i % h.pts;
            if k < ROOT_POINTS {
                continue;
            }
            if k > 2 {
                pull_link(&mut h.x, i - 2, i, h.len2[i], 0.25, k > 3, true);
            }
            // both ends share the correction: uneven shares add energy and the hair flies up
            pull_link(&mut h.x, i - 1, i, h.len1[i], 1.0, k > 2, true);
            let root = h.x[i - k + 1];
            let d = sub(h.x[i], root);
            let l = len(d);
            if l > h.reach[i] {
                h.x[i] = add(root, mul(d, h.reach[i] / l));
            }
        }
        if first {
            for i in 0..h.x.len() {
                let k = i % h.pts;
                if (ROOT_POINTS..6).contains(&k) {
                    let f = 1.0 - k as f32 / 6.0;
                    h.x[i] = lerp(h.x[i], h.goal[i], 0.06 * f * f);
                }
            }
        }
        for &(a, b) in &self.strand_pairs {
            let (a, b) = (a as usize, b as usize);
            let d = sub(h.x[b], h.x[a]);
            let l2 = dot(d, d);
            if l2 < GAP_STRAND * GAP_STRAND && l2 > 1e-14 {
                let l = l2.sqrt();
                let s = mul(d, 0.5 * (GAP_STRAND - l) / l);
                h.x[a] = sub(h.x[a], s);
                h.x[b] = add(h.x[b], s);
            }
        }
    }
}

/// Shortens the edges that are longer than the cloth allows, both ways through them.
fn limit_stretch(l: &mut Layer, most: f32) {
    for forward in [true, false] {
        let n = l.links.len();
        for j in 0..n {
            let k = l.links[if forward { j } else { n - 1 - j }];
            if k.stiff < 1.0 {
                continue;
            }
            let (a, b) = (k.a as usize, k.b as usize);
            let allowed = k.len.max(len(sub(l.goal[a], l.goal[b]))) * (1.0 + most);
            if dist2(l.x[a], l.x[b]) > allowed * allowed {
                pull_link(&mut l.x, a, b, allowed, 1.0, l.hold[a] < 1.0, l.hold[b] < 1.0);
            }
        }
    }
}

fn mix(out: &mut [V3], from: &[V3], to: &[V3], f: f32) {
    for ((o, &a), &b) in out.iter_mut().zip(from).zip(to) {
        *o = lerp(a, b, f);
    }
}

/// `scale`: this step against the last one. `keep`: share of the speed relative to `carry` that stays.
fn fall(x: &mut V3, old: &mut V3, goal: V3, fixed: bool, (scale, keep): (f32, f32), carry: V3, pull: V3) {
    let now = *x;
    *x = if fixed {
        goal
    } else {
        let speed = mul(sub(now, *old), scale);
        add(add(now, add(carry, mul(sub(speed, carry), keep))), pull)
    };
    *old = now;
}

fn pull_link(x: &mut [V3], a: usize, b: usize, rest: f32, stiff: f32, move_a: bool, move_b: bool) {
    let w = move_a as u32 as f32 + move_b as u32 as f32;
    if w == 0.0 {
        return;
    }
    let d = sub(x[b], x[a]);
    let l = len(d);
    if l < 1e-9 {
        return;
    }
    let s = mul(d, stiff * (l - rest) / (l * w));
    if move_a {
        x[a] = add(x[a], s);
    }
    if move_b {
        x[b] = sub(x[b], s);
    }
}

/// Which capsules each point could touch before the next search.
fn near_body(body: &[Capsule], mask: u32, x: &[V3], out: &mut [u32]) {
    out.fill(0);
    for (c, cap) in body.iter().enumerate().filter(|(c, _)| mask >> c & 1 == 1) {
        let far = cap.r + GAP_BODY + 0.06;
        for (p, o) in x.iter().zip(out.iter_mut()) {
            let q = lerp(cap.a, cap.b, cap.along(*p));
            if dist2(*p, q) < far * far {
                *o |= 1 << c;
            }
        }
    }
}

fn on_body(body: &[Capsule], old: &[Capsule], gap: f32, l: &mut Layer, rub: f32) {
    for i in 0..l.x.len() {
        if l.near[i] != 0 && l.hold[i] < 1.0 {
            off_body(body, old, l.near[i], gap, &mut l.x[i], &mut l.old[i], rub);
        }
    }
}

fn off_body(body: &[Capsule], before: &[Capsule], mut near: u32, gap: f32, x: &mut V3, old: &mut V3, rub: f32) {
    while near != 0 {
        let c = near.trailing_zeros() as usize;
        near &= near - 1;
        let u = body[c].along(*x);
        let q = lerp(body[c].a, body[c].b, u);
        let n = sub(*x, q);
        let (l2, r) = (dot(n, n), body[c].r + gap);
        if l2 < r * r && l2 > 1e-12 {
            let l = l2.sqrt();
            let moved = sub(q, lerp(before[c].a, before[c].b, u));
            contact(x, old, mul(n, 1.0 / l), r - l, moved, 0.25 * rub);
        }
    }
}

/// Move a point out by `depth` along `n`, with some friction against a surface that moved by `moved`.
fn contact(x: &mut V3, old: &mut V3, n: V3, depth: f32, moved: V3, rub: f32) {
    *x = add(*x, mul(n, depth));
    let v = sub(sub(*x, *old), moved);
    let vn = dot(v, n);
    *old = add(*old, mul(sub(v, mul(n, vn)), rub));
    if vn > 0.0 {
        *old = add(*old, mul(n, vn.min(depth)));
    }
}

/// Signed distance to a triangle, outside positive.
pub(crate) struct Side {
    pub d: f32,
    pub far2: f32,
    pub off2: f32,
    n: V3,
    w: V3,
    t: [u32; 3],
}

pub(crate) fn side(x: &[V3], t: [u32; 3], p: V3) -> Option<Side> {
    let [a, b, c] = t.map(|i| x[i as usize]);
    let n = cross(sub(b, a), sub(c, a));
    let l = len(n);
    if l < 1e-12 {
        return None;
    }
    let n = mul(n, 1.0 / l);
    let w = closest(p, a, b, c);
    let e = sub(p, add(add(mul(a, w[0]), mul(b, w[1])), mul(c, w[2])));
    let (d, far2) = (dot(e, n), dot(e, e));
    Some(Side {
        d,
        far2,
        off2: (far2 - d * d).max(0.0),
        n,
        w,
        t,
    })
}

/// The closest `N` triangles, nearest first. `None` if there is none in reach.
pub(crate) fn nearest<const N: usize>(l: &Layer, g: &Grid, p: V3, reach: f32) -> Option<[u32; N]> {
    let mut best = [(reach * reach, NONE); N];
    // the distance a triangle has to beat
    let mut limit = reach;
    g.closer(p, reach, |t| {
        // a triangle cannot be closer than its centre minus its size
        if g.beyond(t, p, limit) {
            return limit;
        }
        // nor closer than its plane
        let [a, b, c] = l.tris[t as usize].map(|i| l.x[i as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let height = dot(sub(p, a), n);
        if height * height >= best[N - 1].0 * dot(n, n) {
            return limit;
        }
        if let Some(s) = side(&l.x, l.tris[t as usize], p)
            && s.far2 < best[N - 1].0
            && best.iter().all(|b| b.1 != t)
        {
            best[N - 1] = (s.far2, t);
            let mut k = N - 1;
            while k > 0 && best[k].0 < best[k - 1].0 {
                best.swap(k, k - 1);
                k -= 1;
            }
            limit = best[N - 1].0.sqrt();
        }
        limit
    });
    (best[0].1 != NONE).then(|| best.map(|b| b.1))
}

fn nearest_all<const N: usize>(l: &Layer, g: &Grid, x: &[V3], reach: f32, take: impl Fn(usize) -> bool) -> Vec<Near<N>> {
    (0..x.len())
        .filter(|&i| take(i) && g.covers(x[i]))
        .filter_map(|i| nearest(l, g, x[i], reach).map(|tris| Near { point: i as u32, tris }))
        .collect()
}

fn closest_side(l: &Layer, tris: &[u32], p: V3) -> Option<Side> {
    let mut best: Option<Side> = None;
    for &t in tris.iter().filter(|&&t| t != NONE) {
        if let Some(s) = side(&l.x, l.tris[t as usize], p)
            && best.as_ref().is_none_or(|b| s.far2 < b.far2)
        {
            best = Some(s);
        }
    }
    // past an open edge there is no inside or outside
    best.filter(|s| s.off2 <= 0.012 * 0.012)
}

fn push_out(x: &mut V3, old: &mut V3, under: &Layer, tris: &[u32], gap: f32, rub: f32) {
    let Some(s) = closest_side(under, tris, *x) else { return };
    if s.d >= gap || s.d < -REACH {
        return;
    }
    let mut moved = [0.0; 3];
    for k in 0..3 {
        let v = s.t[k] as usize;
        moved = add(moved, mul(sub(under.x[v], under.old[v]), s.w[k]));
    }
    contact(x, old, s.n, (gap - s.d).min(MAX_PUSH), moved, 0.2 * rub);
}

/// Only the outer layer moves: its own points, and its triangles where an inner point pokes through.
fn on_layer(p: &Pair, inner: &Layer, outer: &mut Layer, rub: f32) {
    for n in &p.outer_points {
        let i = n.point as usize;
        push_out(&mut outer.x[i], &mut outer.old[i], inner, &n.tris, GAP_CLOTH, rub);
    }
    for n in &p.inner_points {
        let Some(s) = closest_side(outer, &n.tris, inner.x[n.point as usize]) else {
            continue;
        };
        if s.d <= -GAP_CLOTH || s.d > REACH {
            continue;
        }
        let mut w = s.w;
        for (w, &v) in w.iter_mut().zip(&s.t) {
            if !outer.free(v as usize) {
                *w = 0.0;
            }
        }
        let ww = dot(w, w);
        if ww < 0.05 {
            continue;
        }
        let m = (s.d + GAP_CLOTH).min(MAX_PUSH) / ww;
        for (&v, &wk) in s.t.iter().zip(&w) {
            let v = v as usize;
            let a = mul(s.n, m * wk);
            outer.x[v] = add(outer.x[v], a);
            outer.old[v] = add(outer.old[v], a);
        }
    }
}
