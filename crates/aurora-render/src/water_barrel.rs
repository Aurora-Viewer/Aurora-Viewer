//! Waves that curl over: a swell that meets a reef or a steep bank stands
//! up, throws its lip and falls round a tube, breaking along its crest.
//! Which crests do, and where, is water_curl.rs's; here is their shape,
//! for the drawing and for what floats.
//!
//! The water's own mesh is drawn onto cross sections of the wave (the
//! `KEYS`, blended by its stage, as Disney's "Moana: Crashing Waves",
//! SIGGRAPH 2017, blends an artist's profile curves), so the curl is one
//! sheet with the sea round it. common.wgsl `water_barrel` draws the same
//! from the same table (`sections`).
//!
//! Under a thrown lip the sea has three heights over one place. What
//! floats takes one of them: the tube's floor until the wave's face reaches
//! it, then up through the face and out over the back: it only ever goes up
//! and down.
//!
//! Aurora's own: the reference viewers' water has no waves of this kind.

use crate::water_sea::Sea;
use glam::Vec2;

/// How many crests may curl at once, and the points each is known at.
pub const CRESTS: usize = 8;
pub const NODES: usize = 24;

/// The crests that curl now, as the shaders read them (`WaterFxControls`'
/// `curls`), the live ones first.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Curls {
    /// Per crest: the way it goes xy (unit), and where its nodes are
    /// measured from along that way and across it (m, region coordinates);
    /// then how far apart its nodes lie across it (m), its greatest height
    /// (m; 0: no crest, nor any after it), and the least and the greatest
    /// it reaches ahead (m, `spans`).
    pub crests: [[[f32; 4]; 2]; CRESTS],
    /// Per node of a crest: how far ahead it is (m), its height (m), its
    /// stage (0 flat, 1 a swell, 2 a standing face, 3 its lip thrown, 4 a
    /// tube, 5 fallen, 6 flat) and its share (0: none of it here).
    pub nodes: [[[f32; 4]; NODES]; CRESTS],
}

impl Default for Curls {
    fn default() -> Self {
        bytemuck::Zeroable::zeroed()
    }
}

impl Curls {
    /// How many crests there are.
    pub fn count(&self) -> usize {
        self.crests.iter().take_while(|c| c[1][1] > 0.0).count()
    }

    /// The highest of them (m).
    pub fn top(&self) -> f32 {
        self.crests.iter().fold(0.0, |top, c| c[1][1].max(top))
    }

    /// Crest `c` `along` metres from its first node: its nodes run through a
    /// quadratic B-spline (no corner in the crest). None where it has none.
    fn node(&self, c: usize, along: f32) -> Option<[f32; 4]> {
        let f = along / self.crests[c][1][0];
        if !(f > 0.0 && f < (NODES - 1) as f32) {
            return None;
        }
        let i = (f + 0.5).floor();
        let s = f - i;
        let i = i as usize;
        let of = |i: usize, w: f32| self.nodes[c][i].map(|v| v * w);
        let (a, b, d) = (
            of(i.saturating_sub(1), 0.5 * (0.5 - s) * (0.5 - s)),
            of(i, 0.75 - s * s),
            of((i + 1).min(NODES - 1), 0.5 * (0.5 + s) * (0.5 + s)),
        );
        let node: [f32; 4] = std::array::from_fn(|k| a[k] + b[k] + d[k]);
        let [_, height, stage, share] = node;
        (share > 0.001 && stage > 0.0 && stage < LAST_STAGE && height > 0.0).then_some(node)
    }

    /// `p` along crest `c`'s way and along its crest (m).
    fn place(&self, c: usize, p: Vec2) -> (f32, f32) {
        let [x, y, ahead, along] = self.crests[c][0];
        let way = Vec2::new(x, y);
        (p.dot(way) - ahead, p.dot(way.perp()) - along)
    }
}

/// Points of a section, and where the first lies at rest and how far apart
/// they are, in wave heights along the way the wave goes (0: its crest).
const POINTS: usize = 25;
const FIRST: f32 = -3.5;
const STEP: f32 = 0.25;
/// The last stage: flat again, as stage 0.
pub const LAST_STAGE: f32 = 6.0;
/// What floats takes the wave's height averaged this far each way (wave
/// heights): it climbs a standing face over a moment, not in one frame.
const FLOAT_REACH: f32 = 0.5;
/// What a float's own speed limit is raised by while a wave curls (m/s): it
/// goes up its face faster than any other wave's.
pub const MAX_FLOAT_SPEED: f32 = 10.0;

/// The sections, in wave heights (ahead, up): flat, a swell, a standing
/// face, the lip thrown, the tube, the fallen wave, flat.
const KEYS: [[[f32; 2]; POINTS]; 7] = [
    [
        [-3.500, 0.000],
        [-3.250, 0.000],
        [-3.000, 0.000],
        [-2.750, 0.000],
        [-2.500, 0.000],
        [-2.250, 0.000],
        [-2.000, 0.000],
        [-1.750, 0.000],
        [-1.500, 0.000],
        [-1.250, 0.000],
        [-1.000, 0.000],
        [-0.750, 0.000],
        [-0.500, 0.000],
        [-0.250, 0.000],
        [0.000, 0.000],
        [0.250, 0.000],
        [0.500, 0.000],
        [0.750, 0.000],
        [1.000, 0.000],
        [1.250, 0.000],
        [1.500, 0.000],
        [1.750, 0.000],
        [2.000, 0.000],
        [2.250, 0.000],
        [2.500, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.250, 0.003],
        [-3.000, 0.011],
        [-2.750, 0.024],
        [-2.500, 0.039],
        [-2.250, 0.064],
        [-2.000, 0.103],
        [-1.750, 0.163],
        [-1.500, 0.253],
        [-1.250, 0.378],
        [-1.000, 0.537],
        [-0.750, 0.707],
        [-0.500, 0.846],
        [-0.250, 0.900],
        [0.000, 0.846],
        [0.250, 0.707],
        [0.500, 0.537],
        [0.750, 0.378],
        [1.000, 0.253],
        [1.250, 0.163],
        [1.500, 0.103],
        [1.750, 0.064],
        [2.000, 0.029],
        [2.250, 0.006],
        [2.500, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.220, 0.012],
        [-2.920, 0.045],
        [-2.600, 0.105],
        [-2.280, 0.190],
        [-1.960, 0.300],
        [-1.640, 0.430],
        [-1.320, 0.570],
        [-1.020, 0.700],
        [-0.740, 0.820],
        [-0.480, 0.915],
        [-0.240, 0.980],
        [-0.030, 1.000],
        [0.130, 0.950],
        [0.200, 0.820],
        [0.240, 0.650],
        [0.290, 0.470],
        [0.370, 0.290],
        [0.500, 0.120],
        [0.700, -0.010],
        [0.980, -0.080],
        [1.320, -0.095],
        [1.700, -0.065],
        [2.100, -0.020],
        [2.500, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.200, 0.014],
        [-2.860, 0.052],
        [-2.500, 0.120],
        [-2.140, 0.215],
        [-1.780, 0.335],
        [-1.420, 0.475],
        [-1.070, 0.620],
        [-0.730, 0.765],
        [-0.400, 0.890],
        [-0.070, 0.975],
        [0.270, 0.985],
        [0.580, 0.890],
        [0.760, 0.720],
        [0.560, 0.755],
        [0.300, 0.740],
        [0.090, 0.630],
        [-0.020, 0.440],
        [0.000, 0.230],
        [0.140, 0.040],
        [0.420, -0.090],
        [0.840, -0.130],
        [1.360, -0.095],
        [1.930, -0.030],
        [2.500, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.180, 0.014],
        [-2.820, 0.055],
        [-2.440, 0.125],
        [-2.050, 0.225],
        [-1.660, 0.350],
        [-1.270, 0.495],
        [-0.880, 0.645],
        [-0.500, 0.785],
        [-0.100, 0.890],
        [0.330, 0.915],
        [0.780, 0.780],
        [1.100, 0.450],
        [1.240, 0.040],
        [0.970, 0.420],
        [0.610, 0.655],
        [0.200, 0.690],
        [-0.130, 0.530],
        [-0.240, 0.270],
        [-0.100, 0.030],
        [0.230, -0.120],
        [0.680, -0.155],
        [1.260, -0.110],
        [1.880, -0.035],
        [2.500, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.250, 0.002],
        [-2.999, 0.008],
        [-2.747, 0.017],
        [-2.494, 0.025],
        [-2.236, 0.036],
        [-1.973, 0.053],
        [-1.701, 0.078],
        [-1.417, 0.116],
        [-1.121, 0.171],
        [-0.815, 0.245],
        [-0.506, 0.333],
        [-0.202, 0.420],
        [0.086, 0.480],
        [0.350, 0.500],
        [0.586, 0.418],
        [0.798, 0.274],
        [0.994, 0.160],
        [1.185, 0.088],
        [1.379, 0.045],
        [1.583, 0.022],
        [1.799, 0.010],
        [2.027, 0.003],
        [2.264, 0.000],
        [2.5, 0.000],
    ],
    [
        [-3.500, 0.000],
        [-3.250, 0.000],
        [-3.000, 0.000],
        [-2.750, 0.000],
        [-2.500, 0.000],
        [-2.250, 0.000],
        [-2.000, 0.000],
        [-1.750, 0.000],
        [-1.500, 0.000],
        [-1.250, 0.000],
        [-1.000, 0.000],
        [-0.750, 0.000],
        [-0.500, 0.000],
        [-0.250, 0.000],
        [0.000, 0.000],
        [0.250, 0.000],
        [0.500, 0.000],
        [0.750, 0.000],
        [1.000, 0.000],
        [1.250, 0.000],
        [1.500, 0.000],
        [1.750, 0.000],
        [2.000, 0.000],
        [2.250, 0.000],
        [2.500, 0.000],
    ],
];

/// The sections as the shaders read them (`WaterFxControls`' `sections`):
/// each point of a stage with the next stage's beside it.
pub const SECTIONS: usize = 6 * POINTS;
pub const fn sections() -> [[f32; 4]; SECTIONS] {
    let mut out = [[0.0; 4]; SECTIONS];
    let mut n = 0;
    while n < SECTIONS {
        let (a, b) = (KEYS[n / POINTS][n % POINTS], KEYS[n / POINTS + 1][n % POINTS]);
        out[n] = [a[0], a[1], b[0], b[1]];
        n += 1;
    }
    out
}

/// The wave's surface over one place, in metres over the water without it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Heights {
    /// The lowest of its sheets there: the tube's floor under the lip.
    pub low: f32,
    /// What a floating body rides.
    pub float: f32,
}

/// How many times as wide as its section a wave is: it comes as a broad low
/// swell and draws together as it stands up. (As narrow from the start, it
/// was a lump pushed up out of the sea.) common.wgsl `water_barrel_wide`.
fn wide(stage: f32) -> f32 {
    1.0 + 2.0 * (1.0 - crate::water_sea::smoothstep(0.2, 1.6, stage))
}

/// How far behind and ahead of its crest a wave reaches (m).
pub(crate) fn spans(height: f32, stage: f32) -> [f32; 2] {
    [-3.6, 2.6].map(|x| x * height * wide(stage))
}

fn key(stage: f32, i: isize) -> Vec2 {
    let k = (stage.max(0.0) as usize).min(KEYS.len() - 2);
    let i = i.clamp(0, POINTS as isize - 1) as usize;
    Vec2::from(KEYS[k][i]).lerp(Vec2::from(KEYS[k + 1][i]), stage - k as f32)
}

/// The section of `stage` at `u` (0 to 24, its points): a Catmull-Rom curve.
fn section(stage: f32, u: f32) -> Vec2 {
    let i = (u.max(0.0) as usize).min(POINTS - 2);
    let t = u - i as f32;
    let [a, b, c, d] = [-1, 0, 1, 2].map(|o| key(stage, i as isize + o));
    0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

/// The curling waves' heights at `p` (none: no such wave there).
pub fn heights(sea: &Sea, p: Vec2) -> Option<Heights> {
    let mut all: Option<Heights> = None;
    for c in 0..sea.curls.count() {
        let (ahead, along) = sea.curls.place(c, p);
        let [_, [_, top, first, last]] = sea.curls.crests[c];
        let past = 3.0 * FLOAT_REACH * top;
        if ahead < first - past || ahead > last + past {
            continue;
        }
        let Some([at, height, stage, share]) = sea.curls.node(c, along) else {
            continue;
        };
        if let Some(h) = over(ahead - at, height, stage, share) {
            let sum = all.get_or_insert_default();
            sum.low += h.low;
            sum.float += h.float;
        }
    }
    all
}

/// The heights `ahead` metres before the crest of a wave of this height,
/// stage and share.
fn over(ahead: f32, height: f32, stage: f32, share: f32) -> Option<Heights> {
    let x = ahead / (height * wide(stage));
    let end = FIRST + STEP * (POINTS - 1) as f32;
    if !(FIRST - FLOAT_REACH..=end + FLOAT_REACH).contains(&x) {
        return None;
    }
    // the section as drawn there, as a line of short steps
    const FINE: usize = 4;
    const LINE: usize = (POINTS - 1) * FINE + 1;
    let line: [Vec2; LINE] = std::array::from_fn(|j| {
        let u = j as f32 / FINE as f32;
        let rest = Vec2::new(FIRST + STEP * u, 0.0);
        rest + (section(stage, u) - rest) * share
    });
    // the tube's back wall: the farthest back the sheet comes again after
    // its lip (the line's end: it does not fold)
    let mut lip = f32::MIN;
    let mut wall = f32::MAX;
    for q in line {
        if q.x < lip - 1e-4 {
            wall = wall.min(q.x);
        }
        lip = lip.max(q.x);
    }
    let sheets = |x: f32| {
        let (mut low, mut top) = (f32::MAX, f32::MIN);
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if (a.x - x) * (b.x - x) <= 0.0 {
                let t = if (b.x - a.x).abs() > 1e-6 { (x - a.x) / (b.x - a.x) } else { 0.5 };
                let z = a.y + (b.y - a.y) * t;
                (low, top) = (low.min(z), top.max(z));
            }
        }
        if low > top { (0.0, 0.0) } else { (low, top) }
    };
    // (before the wall the floor, behind it the top: one height each side,
    // the step between them eased by the average)
    const SAMPLES: usize = 33;
    let float = (0..SAMPLES)
        .map(|i| {
            let at = x + FLOAT_REACH * (2.0 * i as f32 / (SAMPLES - 1) as f32 - 1.0);
            let (low, top) = sheets(at);
            if at < wall { top } else { low }
        })
        .sum::<f32>()
        / SAMPLES as f32;
    Some(Heights {
        low: sheets(x).0 * height,
        float: float * height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 m wave going east, its crest at x `at`, all of it at `stage`.
    fn wave(at: f32, stage: f32) -> Sea {
        let mut sea = Sea::default();
        sea.curls.crests[0] = [[1.0, 0.0, at, -30.0], [2.6, 3.0, -33.0, 24.0]];
        sea.curls.nodes[0] = [[0.0, 3.0, stage, 1.0]; NODES];
        sea
    }

    #[test]
    fn the_shader_reads_the_same_sections() {
        let wgsl = crate::common_wgsl();
        let curls = CRESTS * (2 + NODES);
        assert!(wgsl.contains(&format!("curls: array<vec4<f32>,{curls}>")), "crests");
        assert!(wgsl.contains(&format!("let first={}+c*{NODES};", 2 * CRESTS)), "nodes");
        assert!(wgsl.contains("return 3.0-2.0*smoothstep(0.2,1.6,stage);"), "width");
        assert!((wide(0.0), wide(1.6)) == (3.0, 1.0));
        assert!(wgsl.contains(&format!("sections: array<vec4<f32>,{SECTIONS}>")), "size");
        assert!(wgsl.contains("water_fx.sections[k*25+clamp(i,0,24)]"), "order");
        let table = sections();
        for (k, pair) in KEYS.windows(2).enumerate() {
            for j in 0..POINTS {
                let [x, y, next_x, next_y] = table[k * 25 + j];
                assert_eq!(([x, y], [next_x, next_y]), (pair[0][j], pair[1][j]));
            }
        }
    }

    /// The crest has nearly all its height before its lip goes, and gains
    /// little on its way there: still rising fast, it hopped up as it threw.
    #[test]
    fn the_crest_does_not_hop_as_it_throws() {
        let top = |stage: f32| (0..=96).map(|i| section(stage, i as f32 * 0.25).y).fold(0.0, f32::max);
        let most = (0..=60).map(|s| top(s as f32 * 0.1)).fold(0.0, f32::max);
        assert!(top(1.0) > 0.85 * most, "{} of {most}", top(1.0));
        for s in 10..30 {
            let rise = top((s + 1) as f32 * 0.1) - top(s as f32 * 0.1);
            assert!(rise < 0.03, "{rise} from stage {}", s as f32 * 0.1);
        }
    }

    #[test]
    fn it_begins_ends_and_borders_flat() {
        assert_eq!(heights(&Sea::default(), Vec2::ZERO), None, "none by default");
        assert_eq!(heights(&wave(0.0, 0.0), Vec2::ZERO), None);
        assert_eq!(heights(&wave(0.0, 6.0), Vec2::ZERO), None);
        for k in [0, 6] {
            assert!(KEYS[k].iter().all(|p| p[1] == 0.0));
        }
        for section in KEYS {
            assert_eq!((section[0], section[24]), ([-3.5, 0.0], [2.5, 0.0]));
        }
        for x in [-10.5, 7.5] {
            let h = heights(&wave(0.0, 4.0), Vec2::new(x, 0.0)).expect("its edge");
            assert!(h.float.abs() < 0.05 && h.low.abs() < 0.01, "{x}: {h:?}");
        }
    }

    /// In the tube the floor is under the lip and the float stays on it;
    /// behind the wall it is up on the wave's back.
    #[test]
    fn a_float_stays_on_the_tubes_floor_then_rides_the_back() {
        let sea = wave(0.0, 4.0);
        let tube = heights(&sea, Vec2::new(2.0, 0.0)).expect("in the tube");
        assert!(tube.low < 0.0 && (tube.float - tube.low).abs() < 0.2, "{tube:?}");
        let back = heights(&sea, Vec2::new(-2.4, 0.0)).expect("on the back");
        assert!(back.float > 1.5, "{back:?}");
    }

    /// The whole wave passes under a float that keeps its place: it rises
    /// and comes down without a jump, at a speed a body can be drawn at.
    #[test]
    fn a_float_is_never_thrown() {
        const SPEED: f32 = 5.0;
        const DT: f32 = 1.0 / 60.0;
        for start in [0.0, 1.0, 2.0, 3.0] {
            let mut last: Option<f32> = None;
            let mut most: f32 = 0.0;
            for i in 0..60 * 8 {
                let t = i as f32 * DT;
                let sea = wave(SPEED * t - 12.0, start + 1.1 * t);
                let z = heights(&sea, Vec2::ZERO).map_or(0.0, |h| h.float);
                if let Some(last) = last {
                    most = most.max((z - last).abs() / DT);
                }
                last = Some(z);
            }
            assert!(most < MAX_FLOAT_SPEED, "from stage {start}: {most} m/s");
        }
    }
}
