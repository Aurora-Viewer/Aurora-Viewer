//! A made-up figure to test on: capsules for a body, tubes for trousers, skirt and jacket, and hair.
use crate::math::*;
use crate::wrap::Wrap;
use crate::{Capsule, Engine, Hair, Layer};
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    Walk,
    Run,
    Spin,
    Kick,
    Head,
}
pub const MOTIONS: [(&str, Motion); 5] = [
    ("walk", Motion::Walk),
    ("run", Motion::Run),
    ("spin", Motion::Spin),
    ("kick", Motion::Kick),
    ("head", Motion::Head),
];

#[derive(Clone, Copy, PartialEq)]
enum Bone {
    Root,
    ThighL,
    ShinL,
    ThighR,
    ShinR,
    ArmL,
    ForeL,
    ArmR,
    ForeR,
    Head,
}
use Bone::*;

#[rustfmt::skip]
const BODY: [(Bone, V3, V3, f32); 14] = [
    (Root, [0.0, -0.085, 0.97], [0.0, 0.085, 0.97], 0.10), (Root, [0.0, 0.0, 1.02], [0.0, 0.0, 1.30], 0.105),
    (Root, [0.0, -0.07, 1.31], [0.0, 0.07, 1.31], 0.105), (Root, [0.0, -0.17, 1.415], [0.0, 0.17, 1.415], 0.05),
    (Root, [0.0, 0.0, 1.40], [0.0, 0.0, 1.55], 0.05), (Head, [0.0, 0.0, 1.62], [0.0, 0.0, 1.68], 0.095),
    (ThighL, [0.0, 0.085, 0.93], [0.0, 0.085, 0.52], 0.068), (ShinL, [0.0, 0.085, 0.52], [0.0, 0.085, 0.08], 0.048),
    (ThighR, [0.0, -0.085, 0.93], [0.0, -0.085, 0.52], 0.068), (ShinR, [0.0, -0.085, 0.52], [0.0, -0.085, 0.08], 0.048),
    (ArmL, [0.0, 0.235, 1.40], [0.0, 0.235, 1.12], 0.042), (ForeL, [0.0, 0.235, 1.12], [0.0, 0.235, 0.86], 0.036),
    (ArmR, [0.0, -0.235, 1.40], [0.0, -0.235, 1.12], 0.042), (ForeR, [0.0, -0.235, 1.12], [0.0, -0.235, 0.86], 0.036),
];
pub const HEAD_BIT: u32 = 1 << 5;
const ARM_BITS: u32 = 0b1111 << 10;

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Turns of the joints, and where the figure stands.
#[derive(Default, Clone, Copy)]
struct Joints {
    at: V3,
    yaw: f32,
    thigh: [f32; 2],
    shin: [f32; 2],
    arm: [f32; 2],
    head: f32,
}

fn joints(kind: Motion, t: f32) -> Joints {
    let on = smooth(t / 0.8);
    let mut j = Joints::default();
    match kind {
        Motion::Walk | Motion::Run => {
            let (r, f, speed) = if kind == Motion::Run { (1.6, 1.45, 2.6) } else { (1.0, 0.95, 1.25) };
            let (s, c) = (2.0 * PI * t * f).sin_cos();
            j.at = [speed * (t - 0.4).max(0.0) * on, 0.0, 0.02 * r * c.abs() * on];
            j.thigh = [-0.42 * r * s * on, 0.42 * r * s * on];
            j.shin = [0.55 * r * c.max(0.0) * on, 0.55 * r * (-c).max(0.0) * on];
            j.arm = [0.35 * r * s * on, -0.35 * r * s * on];
        }
        Motion::Spin => j.yaw = on * (t - 0.4) * 5.0,
        Motion::Kick => {
            let k = smooth(((2.0 * PI * t * 0.5 - 1.57).sin() + 1.0) / 2.0) * on;
            j.thigh[0] = -1.25 * k;
            j.shin[0] = 1.2 * k;
        }
        Motion::Head => {
            j.yaw = 0.35 * (2.0 * PI * t * 0.95).sin() * on;
            j.head = 0.55 * (2.0 * PI * t * 0.7).sin() * on;
        }
    }
    j
}

fn about(p: V3, o: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    let d = sub(p, o);
    add(o, [c * d[0] + s * d[2], d[1], -s * d[0] + c * d[2]])
}

impl Joints {
    fn place(&self, bone: Bone, p: V3) -> V3 {
        let two = |p, side: usize, y: f32, top: f32, mid: f32, upper: f32, lower: Option<f32>| {
            let p = lower.map_or(p, |a| about(p, [0.0, y, mid], a));
            let _ = side;
            about(p, [0.0, y, top], upper)
        };
        let q = match bone {
            Root => p,
            ThighL => two(p, 0, 0.085, 0.95, 0.52, self.thigh[0], None),
            ShinL => two(p, 0, 0.085, 0.95, 0.52, self.thigh[0], Some(self.shin[0])),
            ThighR => two(p, 1, -0.085, 0.95, 0.52, self.thigh[1], None),
            ShinR => two(p, 1, -0.085, 0.95, 0.52, self.thigh[1], Some(self.shin[1])),
            ArmL => two(p, 0, 0.235, 1.40, 1.12, self.arm[0], None),
            ForeL => two(p, 0, 0.235, 1.40, 1.12, self.arm[0], Some(-0.25)),
            ArmR => two(p, 1, -0.235, 1.40, 1.12, self.arm[1], None),
            ForeR => two(p, 1, -0.235, 1.40, 1.12, self.arm[1], Some(-0.25)),
            Head => about(p, [0.0, 0.0, 1.52], self.head),
        };
        let (s, c) = self.yaw.sin_cos();
        add([c * q[0] - s * q[1], s * q[0] + c * q[1], q[2]], self.at)
    }
}

type Binding = [(Bone, f32); 2];

struct Tube {
    cols: usize,
    rows: usize,
    z: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
    centre: f32,
}

#[derive(Default)]
struct Mesh {
    rest: Vec<V3>,
    tris: Vec<[u32; 3]>,
    hold: Vec<f32>,
    bind: Vec<Binding>,
}

impl Mesh {
    fn tube(mut self, t: Tube, hold: impl Fn(f32) -> f32, bind: impl Fn(V3) -> Binding) -> Mesh {
        let first = self.rest.len();
        for r in 0..t.rows {
            let v = r as f32 / (t.rows - 1) as f32;
            let at = |k: [f32; 2]| k[0] + (k[1] - k[0]) * v;
            for c in 0..t.cols {
                let (sin, cos) = (2.0 * PI * c as f32 / t.cols as f32).sin_cos();
                let p = [at(t.x) * cos, t.centre + at(t.y) * sin, at(t.z)];
                self.rest.push(p);
                self.hold.push(hold(v));
                self.bind.push(bind(p));
            }
        }
        for r in 0..t.rows - 1 {
            for c in 0..t.cols {
                let a = first + r * t.cols + c;
                let b = first + r * t.cols + (c + 1) % t.cols;
                let (d, e) = (a + t.cols, b + t.cols);
                self.tris.push([a, d, b].map(|i| i as u32));
                self.tris.push([b, d, e].map(|i| i as u32));
            }
        }
        self
    }
}

fn wardrobe() -> Vec<(&'static str, Mesh)> {
    let leg = |upper, lower| {
        move |p: V3| {
            let k = smooth((0.58 - p[2]) / 0.12);
            [(upper, 1.0 - k), (lower, k)]
        }
    };
    let trouser = |centre| Tube {
        cols: 22,
        rows: 18,
        z: [0.86, 0.12],
        x: [0.080, 0.088],
        y: [0.078, 0.080],
        centre,
    };
    let trouser_hold = |v: f32| if v < 0.06 { 1.0 } else { 0.10 * (1.0 - v) + 0.02 };
    let root = |_| [(Root, 1.0), (Root, 0.0)];
    vec![
        (
            "trousers",
            Mesh::default()
                .tube(trouser(0.085), trouser_hold, leg(ThighL, ShinL))
                .tube(trouser(-0.085), trouser_hold, leg(ThighR, ShinR)),
        ),
        (
            "skirt",
            Mesh::default().tube(
                Tube {
                    cols: 48,
                    rows: 17,
                    z: [1.03, 0.50],
                    x: [0.122, 0.29],
                    y: [0.200, 0.33],
                    centre: 0.0,
                },
                |v| if v < 0.07 { 1.0 } else { 0.012 * (1.0 - v) * (1.0 - v) },
                root,
            ),
        ),
        (
            "jacket",
            Mesh::default().tube(
                Tube {
                    cols: 44,
                    rows: 15,
                    z: [1.39, 0.84],
                    x: [0.128, 0.185],
                    y: [0.212, 0.268],
                    centre: 0.0,
                },
                |v| if v < 0.45 { 1.0 } else { 0.05 * (1.0 - v) },
                root,
            ),
        ),
    ]
}

/// Roots on the crown, the back and the sides, none on the face.
fn strands(count: usize, pts: usize) -> Vec<V3> {
    let mut seed: u64 = 7;
    let mut out = Vec::with_capacity(count * pts);
    for i in 0..count {
        let a = (0.32 + 1.36 * ((i as f32 + 0.5) / count as f32)) * PI;
        let up = 0.15 + 0.75 * (i as f32 * 0.618034).fract();
        let flat = (1.0 - up * up).sqrt();
        let d = [flat * a.cos(), flat * a.sin(), up];
        seed = seed * 16807 % 2147483647;
        let piece = (0.46 + 0.10 * (seed as f32 / 2147483647.0)) / (pts - 1) as f32;
        let away = 0.101 + 0.026 * (i as f32 * 0.381966).fract();
        let mut p = add([0.0, 0.0, 1.68], mul(d, away));
        let mut dir = [d[0], d[1], 0.15];
        for _ in 0..pts {
            out.push(p);
            dir = add(mul(dir, 0.45), [0.0, 0.0, -0.55]);
            dir = mul(dir, 1.0 / len(dir));
            p = add(p, mul(dir, piece));
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            if p[2] > 1.55 && r < away {
                p = [p[0] * away / r, p[1] * away / r, p[2]];
            }
        }
    }
    out
}

/// A skirt as awkward as a bought one: dense, split seams, a lining, loose bits, uneven, too narrow for the trousers.
fn awkward_skirt() -> Mesh {
    let tube = |cols, rows, grow: f32| Tube {
        cols,
        rows,
        z: [1.03, 0.50],
        x: [0.112 + grow, 0.20 + grow],
        y: [0.180 + grow, 0.25 + grow],
        centre: 0.0,
    };
    let hold = |v: f32| if v < 0.07 { 1.0 } else { 0.012 * (1.0 - v) * (1.0 - v) };
    let root = |_| [(Root, 1.0), (Root, 0.0)];
    let whole = Mesh::default()
        .tube(tube(150, 60, 0.0), hold, root)
        .tube(tube(150, 60, -0.002), hold, root);
    let mut m = Mesh::default();
    for (n, t) in whole.tris.iter().enumerate() {
        // no triangle shares a vertex with another; every 40th one floats 4 mm in front
        let loose = if n.is_multiple_of(40) { 0.004 } else { 0.0 };
        let first = m.rest.len() as u32;
        for &i in t {
            let p = whole.rest[i as usize];
            let bump = 0.002 * ((p[2] * 90.0).sin() + (p[1] * 70.0).cos());
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            m.rest
                .push([p[0] * (1.0 + (bump + loose) / r), p[1] * (1.0 + (bump + loose) / r), p[2]]);
            m.hold.push(whole.hold[i as usize]);
            m.bind.push(whole.bind[i as usize]);
        }
        m.tris.push([first, first + 1, first + 2]);
    }
    m
}

/// The dressed figure, moving.
pub struct Figure {
    pub engine: Engine,
    pub motion: Motion,
    pub time: f32,
    /// Where the figure stands, less what [`Engine::shift`] has taken out.
    pub offset: V3,
    meshes: Vec<Mesh>,
    wraps: Vec<Option<Wrap>>,
    skinned: Vec<Vec<V3>>,
    hair: Vec<V3>,
}

impl Figure {
    pub fn new(motion: Motion, strand_count: usize) -> Figure {
        Figure::dressed(motion, strand_count, false)
    }
    /// `awkward`: with a skirt that the engine only sees through [`Wrap`].
    pub fn dressed(motion: Motion, strand_count: usize, awkward: bool) -> Figure {
        let (mut layers, mut meshes, mut wraps) = (Vec::new(), Vec::new(), Vec::new());
        let body = BODY.map(|(_, a, b, r)| Capsule { a, b, r }).to_vec();
        for (name, mut m) in wardrobe() {
            let mut l = if awkward && name == "skirt" {
                m = awkward_skirt();
                let (w, l) = Wrap::new(name, &m.rest, &m.tris, &m.hold, &body, 0.035);
                wraps.push(Some(w));
                l
            } else {
                wraps.push(None);
                Layer::new(name, m.rest.clone(), m.tris.clone(), m.hold.clone())
            };
            match name {
                "trousers" => (l.body_mask, l.under_hair) = (!(ARM_BITS | HEAD_BIT), false),
                "jacket" => l.body_mask = !ARM_BITS,
                _ => {}
            }
            layers.push(l);
            meshes.push(m);
        }
        let hair = strands(strand_count, 14);
        let engine = Engine::new(layers, Hair::new(14, hair.clone()), body);
        let mut f = Figure {
            engine,
            motion,
            time: 0.0,
            offset: [0.0; 3],
            skinned: vec![Vec::new(); meshes.len()],
            meshes,
            wraps,
            hair,
        };
        f.pose();
        f.engine.reset();
        f.engine.resets = 0;
        f
    }
    fn pose(&mut self) {
        let mut j = joints(self.motion, self.time);
        j.at = add(j.at, self.offset);
        for (i, (l, m)) in self.engine.layers.iter_mut().zip(&self.meshes).enumerate() {
            let skin = |(&p, b): (&V3, &Binding)| {
                let second = if b[1].1 > 0.0 { mul(j.place(b[1].0, p), b[1].1) } else { [0.0; 3] };
                add(mul(j.place(b[0].0, p), b[0].1), second)
            };
            self.skinned[i].clear();
            self.skinned[i].extend(m.rest.iter().zip(&m.bind).map(skin));
            match &self.wraps[i] {
                Some(w) => w.pose(&self.skinned[i], &mut l.to),
                None => l.to.copy_from_slice(&self.skinned[i]),
            }
        }
        for (to, &p) in self.engine.hair.to.iter_mut().zip(&self.hair) {
            *to = j.place(Head, p);
        }
        for (c, &(bone, a, b, _)) in self.engine.body_to.iter_mut().zip(&BODY) {
            (c.a, c.b) = (j.place(bone, a), j.place(bone, b));
        }
    }
    /// Pose the figure for the next frame; not part of what a viewer would pay for the cloth.
    pub fn prepare(&mut self, dt: f32) {
        self.time += dt.min(0.1);
        let far = self.engine.body()[1].a;
        if far[0].abs() + far[1].abs() > 4.0 {
            let d = [far[0], far[1], 0.0];
            self.engine.shift(d);
            self.offset = sub(self.offset, d);
        }
        self.pose();
    }
    /// What would be drawn: vertices and triangles of layer `i`.
    pub fn drawn(&self, i: usize, out: &mut Vec<V3>) -> &[[u32; 3]] {
        match &self.wraps[i] {
            Some(w) => w.apply(&self.skinned[i], &self.engine.layers[i], out),
            None => out.clone_from(&self.engine.layers[i].x),
        }
        &self.meshes[i].tris
    }
    pub fn frame(&mut self, dt: f32) {
        self.prepare(dt);
        self.engine.advance(dt);
    }
}
