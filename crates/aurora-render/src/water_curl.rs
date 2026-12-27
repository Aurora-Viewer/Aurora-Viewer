//! Where the swell curls over, and the crests that do (water_barrel.rs is
//! their shape).
//!
//! A wave breaks when it stands about as high as the water is deep. How it
//! breaks is the bottom's doing (its surf similarity, `Sea::surf`): over a
//! gentle slope it spills, foam rolling down its front (the sea's own
//! breakers); where a long swell comes out of deep water onto a reef, a bar
//! or a steep beach its foot is held back at once and its top goes on: it
//! plunges, its lip thrown over a tube. A swell alone does not: nothing here
//! curls in open water, nor over a flat bottom.
//!
//! So: the sea round the camera is searched, a little each frame, for lines
//! where the main swell stands too high for the depth over a bottom that
//! begins to rise fast enough (`Site`). A storm's swell is too high for the
//! depth of a whole region: held down by it, it breaks again at each step up
//! of the bottom, as high as the water there lets it. A line must be long
//! enough to make a wave: a few metres of one ran over the sea as a lump.
//! Each crest of that swell that comes to one is followed (`Wave`): where it
//! is at each of its nodes is the swell's own phase, refraction and lean
//! included, so that the curl is that very crest; its
//! stage goes on by itself once it breaks, and the break runs along it from
//! where it started. What is left of it is the white water the sea's own
//! breakers carry to the beach.
//!
//! Aurora's own: the reference viewers' water has no waves of this kind.

use crate::water_barrel::{CRESTS, Curls, LAST_STAGE, NODES, spans};
use crate::water_sea::{Sea, SeaPoint, smoothstep, wave_set};
use glam::Vec2;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// How far apart a crest's nodes are (m): it is some 60 m long.
const SPACING: f32 = 2.6;
const HALF: f32 = SPACING * (NODES - 1) as f32 * 0.5;
/// The height a wave breaks at, over the depth.
const BREAKS_AT: f32 = 0.9;
/// Waves lower than this break without a curl to be seen (m).
const LEAST: f32 = 0.45;
/// The highest wave that curls (m): a higher one tumbles on, white, until
/// the depth holds it down to this.
const MOST: f32 = 5.0;
/// The least a wave plunges to curl (`plunge`), and the fewest nodes in a
/// row, their breaks no farther apart than so (m), that make one.
const PLUNGES: f32 = 0.3;
const FEWEST: usize = 9;
const STEP: f32 = 5.0;
/// How many nodes past those it slopes away over, and how many its shoulders
/// take at most on each side.
const PAST: usize = 4;
const SHOULDER: f32 = 9.0;
/// How far the swell may turn from a site's way before it is given up (the
/// cosine: some 18 degrees).
const TURNED: f32 = 0.95;
/// The search: this far round the camera (m), this far apart (m), this many
/// places a frame.
const REACH: f32 = 128.0;
const GRID: f32 = 8.0;
const PER_FRAME: usize = 24;
/// Curls past this far from the camera run out, over the last of it (m).
/// (The water's mesh is kept fine where one stands, scene/water.rs `Fine`;
/// run out from 90 m on, they were shapeless lumps out there: the human,
/// 2026-12-26.)
const SEEN: f32 = 240.0;
/// A wave rises over this many times its height, on its way to where it
/// breaks, at least and at most so far (m): some eight seconds of a swell's
/// way, a broad low swell at first (water_barrel.rs `wide`). (Over the last
/// few metres it popped up in place, and in half of this it still grew out of
/// the sea too fast: the human, 2026-12-25 and 26.)
const APPROACH: f32 = 36.0;
const APPROACH_LEAST: f32 = 36.0;
const APPROACH_MOST: f32 = 80.0;
/// How long a wave lasts at most (s), running out over the last of it.
const LASTS: f32 = 36.0;
/// Once it has fallen (this stage), its white water lasts: its stage goes on
/// at this share of its rate.
const FALLEN: f32 = 4.4;
const RUNS_IN: f32 = 0.38;
/// How many sites are kept.
const SITES: usize = 3;
/// How often the log says what the search found (s).
const TOLD: f32 = 15.0;

/// Where and how the swell breaks on one line along its way.
#[derive(Debug, Clone, Copy, Default)]
struct Break {
    /// How far ahead of the site's middle (m).
    ahead: f32,
    /// The mean wave's height there, and the depth (m).
    height: f32,
    depth: f32,
    /// How fast the bottom rises to it.
    slope: f32,
    /// How much of it plunges (0: it spills, or does not break).
    plunge: f32,
    /// How far ahead of the swell's phase its top is drawn past there (rad:
    /// `Sea::crest_lead`).
    lead: f32,
}

/// A line the swell breaks on.
#[derive(Debug, Clone)]
struct Site {
    middle: Vec2,
    way: Vec2,
    breaks: [Break; NODES],
    /// The node the waves are watched for at, and how far the last crest was
    /// from coming to it (rad).
    lead: usize,
    due: Option<f32>,
    refresh: usize,
}

/// A crest that came to a site.
#[derive(Debug, Clone)]
struct Wave {
    middle: Vec2,
    way: Vec2,
    breaks: [Break; NODES],
    ahead: [f32; NODES],
    stage: [f32; NODES],
    /// What is left of it past what stands in its way (0 to 1).
    left: [f32; NODES],
    /// How far before it breaks each node begins to rise (m): its highest's,
    /// all of it rising together.
    rise: f32,
    age: f32,
}

/// What the places searched were: no swell, not breaking, too low, over a
/// bottom that rises too little or too fast, a break; and the breaks tried
/// that were too short.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Seen {
    calm: u32,
    deep: u32,
    low: u32,
    gentle: u32,
    steep: u32,
    breaks: u32,
    short: u32,
}

/// The sites and the crests now.
#[derive(Debug, Default)]
pub struct CurlDriver {
    sites: Vec<Site>,
    waves: Vec<Wave>,
    cell: usize,
    /// The places found this time round, and those of the last to try as
    /// sites, the best last.
    found: Vec<(f32, Vec2, Vec2)>,
    tries: Vec<(f32, Vec2, Vec2)>,
    /// What the search came across this time round, for the log (`Seen`).
    seen: Seen,
    told: Option<(f32, String)>,
    last: Option<f32>,
    home: [f32; 4],
    count: u32,
    turn: usize,
}

/// The mean height (m, trough to crest) the open sea's swell stands to
/// where the sea is read as `at`, grown by the shallows (as `Sea::local`,
/// before the depth holds it down), and the way it goes. None where it does
/// not reach.
fn swell(sea: &Sea, at: &SeaPoint) -> Option<(f32, Vec2)> {
    let swell = at.swell.filter(|s| s.lake <= 0.5 && s.seam < 0.5)?;
    let depth = at.depth.min(at.bed);
    let grown = (20.0 / depth.max(0.05)).powf(0.25).clamp(1.0, 2.0);
    let height = 2.0 * sea.trains[0][3] * swell.shadow * at.shelter.clamp(0.0, 1.0) * grown;
    Some((height, swell.wave.try_normalize()?))
}

/// The surf similarity of a wave `height` high over a bottom rising by
/// `slope`.
fn surf(sea: &Sea, slope: f32, height: f32) -> f32 {
    let length = sea.deep_length();
    slope.max(0.0) / (height / length).max(1e-4).sqrt()
}

/// How much such a wave plunges. (Too steep a bottom, it only surges up: by
/// its length there, in water as deep as it breaks in, not the open sea's. A
/// storm's swell, hundreds of metres long out there, took every beach for a
/// wall.)
fn plunge(sea: &Sea, slope: f32, height: f32) -> f32 {
    let open = surf(sea, slope, height);
    let length = sea.deep_length();
    let there = (TAU / sea.omega[0].max(1e-3) * (9.81 * height / BREAKS_AT).max(0.01).sqrt()).min(length);
    let steep = open * (there / length).sqrt();
    smoothstep(0.35, 0.7, open) * (1.0 - smoothstep(3.5, 5.0, steep)) * smoothstep(LEAST, LEAST * 1.5, height)
}

/// Where along `way` through `from` the swell begins to plunge, between
/// `span` (m): it stands too high for the depth, or was held down by it
/// already, no higher than `MOST`, and the bottom rises fast enough.
fn find_break(sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, from: Vec2, way: Vec2, span: (f32, f32)) -> Option<Break> {
    const EVERY: f32 = 2.0;
    // (the bottom's rise is over 8 m, from 6 before a place to 2 past it)
    let depth = |x: f32| {
        let at = probe(from + way * x);
        (at.depth.min(at.bed), at)
    };
    let mut depths = [-6.0, -4.0, -2.0].map(|x| depth(span.0 + x).0);
    let (mut here, mut at) = depth(span.0);
    let mut before: Option<f32> = None;
    let mut found: Option<Break> = None;
    let mut x = span.0;
    while x <= span.1 {
        let (next, after) = depth(x + EVERY);
        let height = swell(sea, &at).filter(|_| here > 0.05).map(|(h, _)| h);
        let slope = (depths[0] - next) / 8.0;
        let held = height.map(|h| h.min(BREAKS_AT * here));
        if let Some(b) = &mut found {
            // (how it plunges is read over the next metres: here it begins)
            b.plunge = b.plunge.max(held.map_or(0.0, |h| plunge(sea, slope, h)));
            if x > b.ahead + 6.0 {
                break;
            }
        } else {
            // how well within the bounds it is (under 0: out of them)
            let within = height.zip(held).map(|(height, held)| {
                (height / (BREAKS_AT * here) - 1.0)
                    .min(MOST / (BREAKS_AT * here) - 1.0)
                    .min(plunge(sea, slope, held) - PLUNGES)
            });
            if let (Some(now), Some(was), Some(held)) = (within, before, held)
                && now >= 0.0
                && was < 0.0
            {
                let ahead = x - EVERY * (now / (now - was)).clamp(0.0, 1.0);
                let past = from + way * (ahead + 3.0);
                found = Some(Break {
                    ahead,
                    height: held,
                    depth: (held / BREAKS_AT).max(0.3),
                    slope,
                    plunge: plunge(sea, slope, held),
                    lead: sea.crest_lead(past, &probe(past)),
                });
            }
            before = within;
        }
        depths = [depths[1], depths[2], here];
        (here, at) = (next, after);
        x += EVERY;
    }
    found
}

/// How much a break at `middle` is worth drawing seen from `eye`.
fn worth(b: &Break, middle: Vec2, eye: Vec2) -> f32 {
    b.plunge * b.height.sqrt() / (1.0 + middle.distance(eye) / 60.0)
}

fn across(i: usize) -> f32 {
    i as f32 * SPACING - HALF
}

/// How far before it breaks a curl `height` high begins to stand up (m).
fn approach(height: f32) -> f32 {
    (APPROACH * height).clamp(APPROACH_LEAST, APPROACH_MOST)
}

impl Site {
    fn new(sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, middle: Vec2, way: Vec2) -> Self {
        let mut site = Self {
            middle,
            way,
            breaks: Default::default(),
            lead: NODES / 2,
            due: None,
            refresh: 0,
        };
        for i in 0..NODES {
            site.read(sea, probe, i);
        }
        site.choose();
        site
    }

    fn read(&mut self, sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, i: usize) {
        let from = self.middle + self.way.perp() * across(i);
        self.breaks[i] = find_break(sea, probe, from, self.way, (-36.0, 30.0)).unwrap_or(Break {
            plunge: 0.0,
            ..self.breaks[i]
        });
    }

    /// The nodes round the one watched where the swell plunges on one line
    /// (first and past the last; none: 0, 0).
    fn run(&self) -> (usize, usize) {
        let on = |i: usize| self.breaks[i].plunge >= PLUNGES;
        let near = |i: usize, j: usize| (self.breaks[i].ahead - self.breaks[j].ahead).abs() < STEP;
        if !on(self.lead) {
            return (0, 0);
        }
        let (mut first, mut last) = (self.lead, self.lead);
        while first > 0 && on(first - 1) && near(first, first - 1) {
            first -= 1;
        }
        while last + 1 < NODES && on(last + 1) && near(last, last + 1) {
            last += 1;
        }
        (first, last + 1)
    }

    /// How far before it breaks a wave of it begins to rise (m).
    fn rise(&self) -> f32 {
        let (first, past) = self.run();
        approach((first..past).map(|i| self.breaks[i].height * 0.85).fold(0.0, f32::max))
    }

    /// How far ahead a crest is followed from (m): before any of it begins
    /// to rise. (On a bottom the swell meets at an angle it breaks at one end
    /// long before the other: from where the watched node began, that end was
    /// half way up already, and popped out of the sea.)
    fn from(&self) -> f32 {
        let (first, past) = self.run();
        (first..past)
            .map(|i| self.breaks[i].ahead - self.rise())
            .fold(f32::MAX, f32::min)
            .max(self.breaks[self.lead].ahead - 1.5 * APPROACH_MOST)
            - 4.0
    }

    /// Whether it is long enough to make a wave.
    fn holds(&self) -> bool {
        let (first, past) = self.run();
        past - first >= FEWEST
    }

    /// Waves are watched for where they plunge best.
    fn choose(&mut self) {
        let best = (0..NODES).fold(self.lead, |best, i| {
            if self.breaks[i].plunge > self.breaks[best].plunge + 0.1 {
                i
            } else {
                best
            }
        });
        if best != self.lead {
            (self.lead, self.due) = (best, None);
        }
    }

    /// The breaks of its run (`run`) and of its shoulders: the wave stands
    /// highest toward its middle and slopes away along its crest to both ends,
    /// a little past where the bottom makes it plunge. (As high all along,
    /// with ends of a few metres, it lay on the sea as a loaf: the human,
    /// 2026-12-26.)
    fn whole(&self) -> [Break; NODES] {
        let (first, past) = self.run();
        let (from, to) = (first.saturating_sub(PAST), (past + PAST).min(NODES));
        let side = SHOULDER.min((to - from) as f32 * 0.5).max(1.0);
        std::array::from_fn(|i| {
            if past <= first {
                return Break {
                    plunge: 0.0,
                    ..self.breaks[i]
                };
            }
            let near = i.clamp(first, past - 1);
            let edge = i.saturating_sub(from).min((to - 1).saturating_sub(i)) as f32;
            Break {
                plunge: self.breaks[near].plunge.max(0.65) * smoothstep(0.0, 3.0, edge),
                height: self.breaks[near].height * (0.25 + 0.75 * smoothstep(0.0, side, edge)),
                ..self.breaks[near]
            }
        })
    }
}

fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

/// How far the swell's crest, `lead` (rad) ahead of its phase, is from
/// coming to `p` (rad: over 0 before it, 0 as it stands there), and how
/// fast it goes along `way`: metres a radian, and metres a second.
fn crest_at(sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, p: Vec2, way: Vec2, time: f32, lead: f32) -> (f32, f32, f32, SeaPoint) {
    let at = probe(p);
    // (its phase falls at a place as time goes on, and is a quarter turn at
    // the crest)
    let due = wrap(sea.crest_phase(p, time, &at) - FRAC_PI_2 - lead);
    let k0 = sea.trains[0][2].max(1e-4);
    let k = at.swell.map_or(k0, |s| s.wave.dot(way)).clamp(k0 * 0.5, k0 * 6.0);
    (due, 1.0 / k, (sea.omega[0] / k).clamp(1.0, 18.0), at)
}

impl Wave {
    fn new(sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, site: &Site, from: f32, time: f32, count: u32) -> Self {
        let mut wave = Self {
            middle: site.middle,
            way: site.way,
            breaks: site.whole(),
            ahead: [from; NODES],
            stage: [0.0; NODES],
            left: [1.0; NODES],
            rise: site.rise(),
            age: 0.0,
        };
        let way0 = Vec2::new(sea.trains[0][0], sea.trains[0][1]);
        let mut near = from;
        for i in site.lead..NODES {
            near = wave.fit(sea, probe, i, near, time);
        }
        near = wave.ahead[site.lead];
        for i in (0..site.lead).rev() {
            near = wave.fit(sea, probe, i, near, time);
        }
        // the swell's sets make no two waves alike, nor one all along its
        // crest: the higher it stands, the farther out it breaks
        for i in 0..NODES {
            let p = wave.at(i, wave.ahead[i]);
            let at = probe(p);
            let set = at.swell.map_or(1.0, |s| {
                let theta = s.phase - (sea.foam[3] + sea.omega[0] * (time - sea.frame[2]));
                wave_set(way0, sea.at_home(p), s.along, s.seam, theta)
            });
            let b = &mut wave.breaks[i];
            let ragged = 0.9 * (i as f32 * 0.55 + count as f32 * 2.4).sin() + 0.6 * (i as f32 * 1.3 + count as f32 * 4.1).sin();
            b.ahead += ragged - ((set - 1.0) * b.depth / b.slope.max(0.1)).clamp(-5.0, 5.0);
            // (and its top is no straight line)
            let uneven = 1.0 + 0.08 * (i as f32 * 0.42 + count as f32 * 1.7).sin() + 0.05 * (i as f32 * 0.9 + count as f32 * 3.3).sin();
            b.height *= set * uneven;
        }
        wave
    }

    fn at(&self, i: usize, ahead: f32) -> Vec2 {
        self.middle + self.way * ahead + self.way.perp() * across(i)
    }

    /// Put node `i` on the swell's crest nearest to `near`.
    fn fit(&mut self, sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, i: usize, near: f32, time: f32) -> f32 {
        let mut ahead = near;
        for _ in 0..4 {
            let (due, metres, ..) = crest_at(sea, probe, self.at(i, ahead), self.way, time, self.lead(i, ahead));
            ahead = (ahead - due * metres).clamp(near - SPACING, near + SPACING);
        }
        self.ahead[i] = ahead;
        ahead
    }

    /// How far node `i` is on its way to where it breaks, `ahead` along it
    /// (0 to 1).
    fn risen(&self, i: usize, ahead: f32) -> f32 {
        ((ahead - self.breaks[i].ahead) / self.rise + 1.0).clamp(0.0, 1.0)
    }

    /// How far ahead of the swell's phase node `i` goes there (rad). The
    /// drawn swell leans over within a few metres as it comes to break, its
    /// top thrown forward by some 5 m; the curl gains them all along its
    /// approach, or it lunged and then stood still.
    fn lead(&self, i: usize, ahead: f32) -> f32 {
        self.breaks[i].lead * smoothstep(0.0, 1.0, self.risen(i, ahead))
    }

    /// The curl's height at node `i` (m): the wave's, less what the swell
    /// under it stands already.
    fn height(&self, i: usize) -> f32 {
        (self.breaks[i].height * 0.85).clamp(0.3, MOST)
    }

    fn step(&mut self, sea: &Sea, probe: &dyn Fn(Vec2) -> SeaPoint, time: f32, dt: f32) {
        self.age += dt;
        let mut rate = [0.0; NODES];
        // (stages a metre of its way: how far a neighbour that breaks later
        // is behind)
        let mut later = [0.0; NODES];
        for (i, rate) in rate.iter_mut().enumerate() {
            // (past its ends there is none of it: nothing to follow there)
            if !self.drawn(i) {
                continue;
            }
            let lead = self.lead(i, self.ahead[i]);
            let (due, metres, speed, at) = crest_at(sea, probe, self.at(i, self.ahead[i]), self.way, time, lead);
            let depth = at.depth.min(at.bed);
            // (a pier, a wall or a deck low over the water takes it down as
            // it gets there, as it does the sea's waves; it stands up again
            // behind it only where it was yet to break)
            let open = smoothstep(0.15, 0.85, at.shelter * at.cap);
            let quick = if open < self.left[i] {
                5.0
            } else if self.stage[i] < 1.5 {
                0.4
            } else {
                0.0
            };
            self.left[i] += (open - self.left[i]) * (1.0 - (-quick * dt).exp());
            // (run up on land, it goes no farther and is soon gone)
            let afloat = smoothstep(0.05, 0.6, depth);
            let ease = 1.0 - (-4.0 * dt).exp();
            self.ahead[i] += (speed * dt + (-due * metres).clamp(-2.0, 2.0) * ease) * afloat;
            // (falling takes a higher wave longer)
            let fallen = 1.0 - (1.0 - RUNS_IN) * smoothstep(FALLEN - 0.3, FALLEN + 0.3, self.stage[i]);
            *rate = 1.15 * (3.0 / self.height(i)).sqrt() * fallen * (3.0 - 2.0 * afloat);
            later[i] = *rate / speed;
        }
        for i in 0..NODES {
            if self.stage[i] >= 2.0 {
                self.stage[i] = (self.stage[i] + rate[i] * dt).min(LAST_STAGE);
            } else {
                // standing up as it comes to where it breaks
                let risen = self.risen(i, self.ahead[i]);
                self.stage[i] = self.stage[i].max(2.0 * risen.powf(1.5));
            }
        }
        // the break runs along the crest from where it started: quickly on a
        // bottom it meets head on, and no faster than it gets there on one it
        // meets at an angle (pulled along at the same quick pace, such a wave
        // ran along its crest in fast forward)
        let peel = |wave: &Self, i: usize, from: usize| {
            let behind = (wave.breaks[i].ahead - wave.ahead[i]) - (wave.breaks[from].ahead - wave.ahead[from]);
            (0.42 / wave.height(i) * SPACING + later[i] * behind.clamp(0.0, STEP)).min(0.6)
        };
        // (what lies past its ends keeps up with them: the crest's curve
        // runs on into it)
        let on: Vec<usize> = (0..NODES).filter(|&i| self.drawn(i)).collect();
        if let (Some(&first), Some(&last)) = (on.first(), on.last()) {
            for i in (0..first).chain(last + 1..NODES) {
                let near = i.clamp(first, last);
                (self.ahead[i], self.stage[i]) = (self.ahead[near], self.stage[near]);
            }
        }
        for i in 1..NODES {
            self.follow(i, i - 1, peel(self, i, i - 1));
        }
        for i in (0..NODES - 1).rev() {
            self.follow(i, i + 1, peel(self, i, i + 1));
        }
    }

    /// Whether node `i` has a share in what is drawn: it or one beside it
    /// plunges.
    fn drawn(&self, i: usize) -> bool {
        (i.saturating_sub(1)..=(i + 1).min(NODES - 1)).any(|j| self.breaks[j].plunge > 0.0)
    }

    fn follow(&mut self, i: usize, from: usize, less: f32) {
        if self.stage[from] >= 2.0 {
            self.stage[i] = self.stage[i].max(self.stage[from] - less).min(LAST_STAGE);
        }
    }

    fn over(&self) -> bool {
        self.age > LASTS || (0..NODES).all(|i| self.breaks[i].plunge <= 0.01 || self.stage[i] >= LAST_STAGE)
    }
}

impl CurlDriver {
    /// No crest curls, and none is looked for.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// One frame at `time` (s) round `eye`, the sea read by `probe`
    /// (`WaterGround::sea_point` over the real bed): the crests that curl.
    pub fn update(&mut self, probe: &dyn Fn(Vec2) -> SeaPoint, sea: &Sea, eye: Vec2, time: f32) -> Curls {
        let dt = self.last.map_or(0.0, |last| time - last);
        // (the clock set back or stopped a while, or the region changed under
        // the coordinates: they start again)
        if !(0.0..1.0).contains(&dt) || self.home != sea.home || !eye.is_finite() {
            *self = Self {
                home: sea.home,
                count: self.count,
                ..Self::default()
            };
        }
        self.last = Some(time);
        // (at most the swell doubles in the shallows: too low then, none)
        if 4.0 * sea.trains[0][3] < LEAST {
            self.sites.clear();
            self.waves.clear();
            return Curls::default();
        }
        self.search(probe, sea, eye, time);
        self.try_one(probe, sea, eye);
        // (one line of one site a frame)
        self.turn = self.turn.wrapping_add(1);
        let (turn, sites) = (self.turn, self.sites.len().max(1));
        for (s, site) in self.sites.iter_mut().enumerate() {
            if turn % sites == s {
                site.refresh = (site.refresh + 1) % NODES;
                site.read(sea, probe, site.refresh);
                site.choose();
            }
            if !site.holds() {
                site.due = None;
                continue;
            }
            let from = site.from();
            let p = site.middle + site.way * from + site.way.perp() * across(site.lead);
            let (due, ..) = crest_at(sea, probe, p, site.way, time, 0.0);
            let came = site
                .due
                .is_some_and(|before| (0.0..1.5).contains(&before) && due <= 0.0 && due > -1.5);
            site.due = Some(due);
            if came && self.waves.len() < CRESTS {
                self.count = self.count.wrapping_add(1);
                self.waves.push(Wave::new(sea, probe, site, from, time, self.count % 1000));
            }
        }
        for wave in &mut self.waves {
            wave.step(sea, probe, time, dt.clamp(0.0, 0.1));
        }
        self.waves.retain(|w| !w.over());
        self.curls(eye)
    }

    fn search(&mut self, probe: &dyn Fn(Vec2) -> SeaPoint, sea: &Sea, eye: Vec2, time: f32) {
        let side = (2.0 * REACH / GRID) as usize + 1;
        for _ in 0..PER_FRAME {
            let (x, y) = (self.cell % side, self.cell / side);
            let p = ((eye / GRID).round() + Vec2::new(x as f32, y as f32)) * GRID - Vec2::splat(REACH);
            self.cell += 1;
            let at = probe(p);
            let depth = at.depth.min(at.bed);
            if depth > 0.2 {
                self.look(probe, sea, eye, p, &at, depth);
            }
            if self.cell >= side * side {
                self.cell = 0;
                self.settle(probe, sea, eye);
                self.tell(time);
                break;
            }
        }
    }

    /// Whether the swell curls in the cell of the search at `p`.
    fn look(&mut self, probe: &dyn Fn(Vec2) -> SeaPoint, sea: &Sea, eye: Vec2, p: Vec2, at: &SeaPoint, depth: f32) {
        let Some((height, way)) = swell(sea, at) else {
            self.seen.calm += 1;
            return;
        };
        if let Some(b) = find_break(sea, probe, p, way, (-2.0, GRID)) {
            self.seen.breaks += 1;
            let middle = p + way * b.ahead;
            self.found.push((worth(&b, middle, eye), middle, way));
            return;
        }
        let past = probe(p + way * GRID);
        let held = height.min(BREAKS_AT * depth);
        let surf = surf(sea, (depth - past.depth.min(past.bed)) / GRID, held);
        *(if height < BREAKS_AT * depth * 0.8 {
            &mut self.seen.deep
        } else if held < LEAST {
            &mut self.seen.low
        } else if surf < 0.5 {
            &mut self.seen.gentle
        } else {
            &mut self.seen.steep
        }) += 1;
    }

    /// The search went all round: the sites that no longer are go, and the
    /// places found are to be tried, the best first.
    fn settle(&mut self, probe: &dyn Fn(Vec2) -> SeaPoint, sea: &Sea, eye: Vec2) {
        self.sites.retain(|s| {
            // (the swell turned: its crests no longer lie along it)
            let along = swell(sea, &probe(s.middle)).is_none_or(|(_, way)| way.dot(s.way) > TURNED);
            along && s.holds() && s.middle.distance(eye) < SEEN
        });
        self.tries = std::mem::take(&mut self.found);
        self.tries.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    /// Try the best place left to try (one a frame: a site is read all along
    /// its line): it takes the room left, or a much poorer site's.
    fn try_one(&mut self, probe: &dyn Fn(Vec2) -> SeaPoint, sea: &Sea, eye: Vec2) {
        while let Some((worth_it, middle, way)) = self.tries.pop() {
            // (two sites never share a stretch of the sea, nor does one lie on
            // the other's waves' way as they rise)
            let shared = |s: &Site| {
                let to = middle - s.middle;
                to.dot(s.way).abs() <= APPROACH_MOST && to.dot(s.way.perp()).abs() <= 2.0 * HALF
            };
            if self.sites.iter().any(shared) {
                continue;
            }
            let poorest = (0..self.sites.len())
                .map(|i| (i, worth(&self.sites[i].breaks[self.sites[i].lead], self.sites[i].middle, eye)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|_| self.sites.len() >= SITES);
            if poorest.is_some_and(|(_, w)| worth_it < 2.0 * w) {
                self.tries.clear();
                return;
            }
            let site = Site::new(sea, probe, middle, way);
            if site.holds() {
                if let Some((i, _)) = poorest {
                    self.sites.swap_remove(i);
                }
                self.sites.push(site);
            } else {
                self.seen.short += 1;
            }
            return;
        }
    }

    /// Say in the log, now and then, what the sea round the camera is to it.
    fn tell(&mut self, time: f32) {
        let s = std::mem::take(&mut self.seen);
        if self.told.as_ref().is_some_and(|(at, _)| (0.0..TOLD).contains(&(time - at))) {
            return;
        }
        let line = format!(
            "{} lines where it curls, {} waves; round the camera: {} breaks ({} too short), {} too gentle, {} too steep, {} too low, {} too deep, {} no swell",
            self.sites.len(),
            self.waves.len(),
            s.breaks,
            s.short,
            s.gentle,
            s.steep,
            s.low,
            s.deep,
            s.calm
        );
        if self.told.as_ref().is_none_or(|(_, was)| *was != line) {
            log::info!("water curls: {line}");
        }
        self.told = Some((time, line));
    }

    fn curls(&self, eye: Vec2) -> Curls {
        let mut out = Curls::default();
        for (c, wave) in self.waves.iter().take(CRESTS).enumerate() {
            let fade = smoothstep(0.0, 0.8, wave.age) * (1.0 - smoothstep(LASTS - 4.0, LASTS, wave.age));
            let mut top: f32 = 0.01;
            let (mut first, mut last) = (f32::MAX, f32::MIN);
            for i in 0..NODES {
                let height = wave.height(i);
                let ahead = wave.ahead[i];
                let far = wave.at(i, ahead).distance(eye);
                let share = (wave.breaks[i].plunge * 1.6).min(1.0) * wave.left[i] * fade * (1.0 - smoothstep(0.7 * SEEN, SEEN, far));
                out.nodes[c][i] = [ahead, height, wave.stage[i], share];
                top = top.max(height);
                if wave.drawn(i) {
                    let [back, front] = spans(height, wave.stage[i]);
                    (first, last) = (first.min(ahead + back), last.max(ahead + front));
                }
            }
            out.crests[c] = [
                [
                    wave.way.x,
                    wave.way.y,
                    wave.middle.dot(wave.way),
                    wave.middle.dot(wave.way.perp()) - HALF,
                ],
                [SPACING, top, first, last],
            ];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::water_barrel::heights;
    use crate::water_sea::SwellPoint;

    /// A swell 1.6 m high and 60 m long going east.
    fn sea(time: f32) -> Sea {
        let mut sea = Sea::default();
        let k = TAU / 60.0;
        let omega = (9.81 * k).sqrt();
        sea.trains[0] = [1.0, 0.0, k, 0.8];
        sea.omega[0] = omega;
        sea.phase[0] = (omega * time).rem_euclid(TAU);
        sea.foam[3] = omega * time;
        sea.frame = [0.0, 0.0, time, 0.4];
        sea
    }

    /// The sea over a bottom `depth(x)` deep, the swell a plane wave.
    fn over(depth: impl Fn(f32) -> f32) -> impl Fn(Vec2) -> SeaPoint {
        move |p: Vec2| {
            let k = TAU / 60.0;
            SeaPoint {
                swell: Some(SwellPoint {
                    phase: p.x * k,
                    wave: Vec2::X * k,
                    shadow: 1.0,
                    chop: 1.0,
                    lake: 0.0,
                    turn: 0.0,
                    fade: 1.0,
                    along: 0.0,
                    seam: 0.0,
                }),
                ..SeaPoint::open(depth(p.x))
            }
        }
    }

    fn reef(x: f32) -> f32 {
        10.0 - 7.6 * smoothstep(-10.0, 10.0, x)
    }

    /// Runs `seconds` of it and gives, over the time, the crests there were
    /// at most and the highest stage seen where it counts.
    fn run(depth: impl Fn(f32) -> f32, seconds: f32) -> (usize, f32) {
        let probe = over(depth);
        let mut driver = CurlDriver::default();
        let (mut most, mut stage) = (0, 0.0f32);
        for i in 0..(seconds * 30.0) as usize {
            let time = 100.0 + i as f32 / 30.0;
            let curls = driver.update(&probe, &sea(time), Vec2::new(20.0, 0.0), time);
            most = most.max(curls.count());
            for n in curls.nodes.iter().flatten().filter(|n| n[3] > 0.5) {
                stage = stage.max(n[2]);
            }
        }
        (most, stage)
    }

    #[test]
    fn a_swell_curls_over_a_reef_and_nowhere_else() {
        let (most, stage) = run(reef, 30.0);
        assert!((1..=CRESTS).contains(&most) && stage >= 5.0, "a reef: {most}, {stage}");
        assert_eq!(run(|_| 20.0, 12.0), (0, 0.0), "the open sea");
        assert_eq!(run(|_| 2.6, 12.0), (0, 0.0), "a flat bottom");
        assert_eq!(run(|x| 3.0 - x * 0.01, 12.0).0, 0, "a gentle beach spills");
        assert_eq!(run(|x| if x > 0.0 { -5.0 } else { 15.0 }, 12.0).0, 0, "a cliff");
    }

    /// The fastest the curls' top goes up at one place of a crest before it
    /// throws its lip, in its heights a second, over a reef whose edge is
    /// `askew` (metres farther on a metre along it).
    fn rise(askew: f32) -> f32 {
        let flat = over(|_| 9.0);
        let probe = |p: Vec2| SeaPoint {
            depth: reef(p.x - askew * p.y),
            bed: reef(p.x - askew * p.y),
            ..flat(p)
        };
        let mut driver = CurlDriver::default();
        let mut fastest = 0.0f32;
        let mut before: Option<Curls> = None;
        for i in 0..1500 {
            let time = 100.0 + i as f32 / 30.0;
            let curls = driver.update(&probe, &sea(time), Vec2::new(20.0, 0.0), time);
            if let Some(before) = before.filter(|b| b.count() == curls.count()) {
                for c in 0..curls.count() {
                    // (the same crest still: it went on a little)
                    if (curls.nodes[c][NODES / 2][0] - before.nodes[c][NODES / 2][0]).abs() > 1.0 {
                        continue;
                    }
                    for (now, was) in curls.nodes[c].iter().zip(&before.nodes[c]).filter(|(n, _)| n[2] < 2.0) {
                        let top = |n: &[f32; 4]| n[2].min(1.0) * n[3];
                        fastest = fastest.max((top(now) - top(was)) * 30.0);
                    }
                }
            }
            before = Some(curls);
        }
        assert!(fastest > 0.05, "no wave: {askew}");
        fastest
    }

    /// A wave takes its time to rise, on a reef it meets head on and all
    /// along one it meets at an angle (one end of it popped up there).
    #[test]
    fn it_does_not_pop_up_out_of_the_sea() {
        for askew in [0.0, 0.3, 0.8] {
            let fastest = rise(askew);
            assert!(fastest < 0.6, "{fastest} heights a second at {askew}");
        }
    }

    /// Seconds of `sea` over a probe: the most crests at once, the highest
    /// curl that turns over, and how many nodes wide the narrowest was.
    fn watch(sea: impl Fn(f32) -> Sea, probe: impl Fn(Vec2) -> SeaPoint) -> (usize, f32, usize) {
        let mut driver = CurlDriver::default();
        let (mut most, mut high, mut narrow) = (0, 0.0f32, NODES);
        for i in 0..1200 {
            let time = 100.0 + i as f32 / 30.0;
            let curls = driver.update(&probe, &sea(time), Vec2::new(20.0, 0.0), time);
            most = most.max(curls.count());
            for nodes in curls.nodes.iter().take(curls.count()) {
                let on = nodes.iter().filter(|n| n[3] > 0.3 && n[2] > 0.5);
                high = on.clone().map(|n| n[1]).fold(high, f32::max);
                let wide = on.count();
                if wide > 0 && nodes.iter().all(|n| n[2] > 0.5 && n[2] < 4.0) {
                    narrow = narrow.min(wide);
                }
            }
        }
        (most, high, narrow)
    }

    /// A storm's swell, too high for the depth all over a region, is held
    /// down by it and breaks again where the bottom steps up, no higher than
    /// `MOST`.
    #[test]
    fn a_storm_curls_where_the_bottom_steps_up() {
        let storm = |time: f32| {
            let mut sea = sea(time);
            sea.trains[0][3] = 9.0;
            sea
        };
        let (most, high, _) = watch(storm, over(reef));
        assert!(most >= 1 && high > 1.5 && high <= MOST, "a reef: {most}, {high}");
        // a region's beach, from 18 m deep up to dry land
        let (most, high, _) = watch(storm, over(|x| (18.0 - 0.3 * (x + 60.0)).min(18.0)));
        assert!(most >= 1 && high > 1.5 && high <= MOST, "a beach: {most}, {high}");
        assert_eq!(watch(storm, over(|_| 12.0)).0, 0, "a flat bottom");
    }

    /// A shoal a few metres wide makes none: its wave ran over the sea as a
    /// lump (the human, 2026-12-26).
    #[test]
    fn a_narrow_shoal_makes_no_lump() {
        let shoal = |half: f32| {
            let (deep, shallow) = (over(|_| 10.0), over(reef));
            move |p: Vec2| if p.y.abs() < half { shallow(p) } else { deep(p) }
        };
        assert_eq!(watch(sea, shoal(7.0)).0, 0);
        let (most, _, narrow) = watch(sea, shoal(20.0));
        assert!(most >= 1 && narrow >= 6, "{most}, {narrow} nodes wide");
    }

    /// A high swell that meets a reef at an angle throws its lip where each
    /// part of it breaks, not all along at once ahead of the reef.
    #[test]
    fn an_angled_break_runs_along_at_its_own_pace() {
        let storm = |time: f32| {
            let mut sea = sea(time);
            sea.trains[0][3] = 9.0;
            sea
        };
        let probe = |p: Vec2| over(reef)(Vec2::new(p.x - 0.7 * p.y, p.y));
        let mut driver = CurlDriver::default();
        let (mut thrown, mut early) = (0, 0.0f32);
        let mut was: Vec<[f32; NODES]> = Vec::new();
        for i in 0..1200 {
            let time = 100.0 + i as f32 / 30.0;
            driver.update(&probe, &storm(time), Vec2::new(20.0, 0.0), time);
            for (w, before) in driver.waves.iter().zip(&was) {
                for n in (0..NODES).filter(|&n| before[n] < 2.0 && before[n] > 0.0 && w.stage[n] >= 2.0 && w.breaks[n].plunge > 0.3) {
                    thrown += 1;
                    early = early.max(w.breaks[n].ahead - w.ahead[n]);
                }
            }
            was = driver.waves.iter().map(|w| w.stage).collect();
        }
        assert!(thrown > 20 && early < 6.0, "{thrown} thrown, {early} m early");
    }

    /// A swell that turns away leaves the lines it broke on.
    #[test]
    fn a_swell_that_turned_gives_up_its_lines() {
        let probe = over(reef);
        let mut driver = CurlDriver::default();
        for i in 0..90 {
            let time = i as f32 / 30.0;
            driver.update(&probe, &sea(time), Vec2::ZERO, time);
        }
        assert!(!driver.sites.is_empty());
        let turned = |p: Vec2| {
            let mut at = probe(p);
            let k = TAU / 60.0;
            at.swell = at.swell.map(|s| SwellPoint {
                phase: p.y * k,
                wave: Vec2::Y * k,
                ..s
            });
            at
        };
        for i in 90..180 {
            let time = i as f32 / 30.0;
            driver.update(&turned, &sea(time), Vec2::ZERO, time);
        }
        assert!(driver.sites.is_empty());
    }

    #[test]
    fn a_low_swell_makes_none() {
        let probe = over(reef);
        let mut driver = CurlDriver::default();
        for i in 0..600 {
            let time = i as f32 / 30.0;
            let mut sea = sea(time);
            sea.trains[0][3] = 0.1;
            assert_eq!(driver.update(&probe, &sea, Vec2::ZERO, time).count(), 0);
        }
    }

    /// The curl is one wave from far out to the beach: it goes at the
    /// swell's speed all the way, never lunging nor standing still, and
    /// stands up over seconds, never in place.
    #[test]
    fn a_curl_comes_in_steadily() {
        let probe = over(reef);
        let mut driver = CurlDriver::default();
        let speed = {
            let s = sea(0.0);
            s.omega[0] / s.trains[0][2]
        };
        // the place, the time and the stage last seen, and where it began
        let mut before: Option<(f32, f32, f32, f32)> = None;
        let (mut seen, mut farthest) = (0, 0.0f32);
        for i in 0..1200 {
            let time = i as f32 / 30.0;
            let curls = driver.update(&probe, &sea(time), Vec2::new(20.0, 0.0), time);
            if curls.count() == 0 {
                before = None;
                continue;
            }
            let [ahead, _, stage, _] = curls.nodes[0][12];
            let x = curls.crests[0][0][2] + ahead;
            // (another wave takes the first place when one is over)
            let Some((last, t, was, from)) = before.filter(|b| x > b.0 - 1.0) else {
                before = Some((x, time, stage, x));
                continue;
            };
            let pace = (x - last) / (time - t) / speed;
            assert!((0.6..1.7).contains(&pace), "{pace} of the swell's speed at {x}");
            assert!(stage - was < 0.06, "from stage {was} to {stage} at {x}");
            farthest = farthest.max(x - from);
            seen += 1;
            before = Some((x, time, stage, from));
        }
        assert!(seen > 300 && farthest > 30.0, "{seen}, {farthest} m");
    }

    /// What stands in its way takes it down there, and leaves the rest.
    #[test]
    fn a_pier_takes_it_down() {
        let open = over(reef);
        let probe = |p: Vec2| SeaPoint {
            shelter: if (-6.0..4.0).contains(&p.x) && p.y > 8.0 { 0.0 } else { 1.0 },
            ..open(p)
        };
        let share = |probe: &dyn Fn(Vec2) -> SeaPoint| {
            let mut driver = CurlDriver::default();
            let (mut near, mut far) = (0.0f32, 0.0f32);
            for i in 0..1200 {
                let time = i as f32 / 30.0;
                let curls = driver.update(probe, &sea(time), Vec2::new(20.0, 0.0), time);
                for c in 0..curls.count() {
                    let [_, _, from, across] = curls.crests[c][0];
                    for (n, node) in curls.nodes[c].iter().enumerate() {
                        let (x, y) = (from + node[0], across + n as f32 * SPACING);
                        if x > 5.0 && node[2] > 2.0 && node[2] < 5.0 {
                            if y > 13.0 {
                                near = near.max(node[3]);
                            } else if y < 0.0 {
                                far = far.max(node[3]);
                            }
                        }
                    }
                }
            }
            (near, far)
        };
        let (near, far) = share(&probe);
        assert!(near < 0.35 && far > 0.9, "behind it {near}, beside it {far}");
        let (near, _) = share(&open);
        assert!(near > 0.9, "without it {near}");
    }

    /// A buoy that keeps its place rides every wave that comes over the
    /// reef: up and down, never faster than a body is let go.
    #[test]
    fn a_float_rides_the_reefs_waves() {
        let probe = over(reef);
        let mut driver = CurlDriver::default();
        let mut last = 0.0f32;
        let (mut top, mut fast) = (0.0f32, 0.0f32);
        for i in 0..1800 {
            let time = i as f32 / 60.0;
            let mut sea = sea(time);
            sea.curls = driver.update(&probe, &sea, Vec2::new(20.0, 0.0), time);
            let z = heights(&sea, Vec2::new(12.0, 0.0)).map_or(0.0, |h| h.float);
            top = top.max(z);
            fast = fast.max((z - last).abs() * 60.0);
            last = z;
        }
        assert!(top > 0.8, "{top}");
        assert!(fast < 2.5 * crate::water_barrel::MAX_FLOAT_SPEED, "{fast} m/s");
    }

    #[test]
    fn a_changed_region_or_clock_starts_again() {
        let probe = over(reef);
        let mut driver = CurlDriver::default();
        for i in 0..600 {
            let time = i as f32 / 30.0;
            driver.update(&probe, &sea(time), Vec2::ZERO, time);
        }
        assert!(!driver.sites.is_empty());
        let mut moved = sea(20.0);
        moved.home = [256.0, 0.0, 0.0, 0.0];
        assert_eq!(driver.update(&probe, &moved, Vec2::ZERO, 20.0).count(), 0);
        assert!(driver.waves.is_empty());
    }
}
