//! Which worn items may move, and which parts of them are held.
//!
//! A worn mesh says nothing about what it is: bodies, heads and hands are attachments like hair and skirts. The
//! rule is one-sided on purpose: a wrong "still" costs the wearer one click, a wrong "moves" shakes a face.
//! So anything with face or finger weights is never moved by itself, and geometry has to agree before anything
//! moves without the wearer saying so. Names are written by creators and only ever tip a case that the
//! geometry already allows.
use crate::Capsule;
use crate::grid::Grid;
use crate::math::*;
use std::collections::HashSet;

/// What a joint belongs to, for the weight shares of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// Skull and neck.
    Head,
    /// Face bones: eyes, lids, lips, jaw, brows.
    Face,
    Torso,
    Hips,
    Legs,
    /// Shoulder to wrist.
    Arms,
    /// Fingers.
    Hands,
    Feet,
    /// Tail, wings, hind limbs and anything else.
    Other,
}

pub const REGIONS: usize = 9;

/// Region of a Second Life skeleton joint or collision volume, by name.
pub fn region_of(joint: &str) -> Region {
    use Region::*;
    let has = |parts: &[&str]| parts.iter().any(|p| joint.contains(p));
    if has(&["HandThumb", "HandIndex", "HandMiddle", "HandRing", "HandPinky"]) {
        Hands
    } else if has(&["mFace", "mEye"]) {
        Face
    } else if has(&["mHead", "HEAD", "mNeck", "NECK", "mSkull"]) {
        Head
    } else if has(&["Tail", "Wing", "Groin", "HindLimb"]) {
        Other
    } else if has(&["Foot", "FOOT", "Toe", "Ankle"]) {
        Feet
    } else if has(&["Hip", "Knee", "_LEG"]) {
        Legs
    } else if has(&["HANDLE"]) {
        Torso
    } else if has(&["Collar", "Shoulder", "Elbow", "Wrist", "CLAVICLE", "_ARM", "HAND"]) {
        Arms
    } else if has(&["mPelvis", "PELVIS", "BUTT"]) {
        Hips
    } else if has(&["mTorso", "mChest", "mSpine", "CHEST", "UPPER_BACK", "LOWER_BACK", "BELLY", "PEC"]) {
        Torso
    } else {
        Other
    }
}

/// Where the parts of the body are, in the space of the vertices (metres, z up).
#[derive(Clone, Copy, Debug)]
pub struct Landmarks {
    /// Middle of the head.
    pub head: V3,
    pub neck_z: f32,
    pub waist_z: f32,
    pub hip_z: f32,
    pub knee_z: f32,
}

/// What an item is like, measured on its vertices at rest.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Share of all skin weight per [`Region`].
    pub share: [f32; REGIONS],
    pub vertices: usize,
    /// Highest point above the middle of the head.
    pub above_head: f32,
    /// How far the lowest point is below the neck.
    pub below_neck: f32,
    /// Share of the vertices below the hips that stand clear of the body.
    pub clear_below_hips: f32,
    /// Share of all vertices that stand clear of the body.
    pub clear: f32,
    /// Share of the vertices that lie below the hips.
    pub below_hips: f32,
    /// Share of the vertices well below the hips that span the gap between the legs, in front of or behind them.
    /// A skirt has such cloth; trousers and a body never do.
    pub bridge: f32,
}

impl Stats {
    pub fn share(&self, r: Region) -> f32 {
        self.share[r as usize]
    }
}

/// A surface this far off the body hangs rather than clings.
const CLEAR: f32 = 0.035;

/// Distance from `p` to the surface of the nearest capsule, negative inside one.
pub fn off_body(body: &[Capsule], p: V3) -> f32 {
    body.iter()
        .map(|c| len(sub(p, lerp(c.a, c.b, c.along(p)))) - c.r)
        .fold(f32::MAX, f32::min)
}

/// `weights`: per vertex, the region and weight of up to four joints.
pub fn measure(rest: &[V3], weights: &[[(Region, f32); 4]], body: &[Capsule], marks: &Landmarks) -> Stats {
    let mut s = Stats {
        vertices: rest.len(),
        ..Stats::default()
    };
    if rest.is_empty() {
        return s;
    }
    let mut total = 0.0;
    for v in weights {
        for &(r, w) in v {
            s.share[r as usize] += w.max(0.0);
            total += w.max(0.0);
        }
    }
    if total > 0.0 {
        s.share.iter_mut().for_each(|v| *v /= total);
    }
    let (mut top, mut bottom) = (f32::MIN, f32::MAX);
    let (mut clear, mut low, mut low_clear) = (0usize, 0usize, 0usize);
    let (mut deep, mut across) = (0usize, 0usize);
    // one in eight of a dense mesh says the same
    let step = (rest.len() / 4000).max(1);
    let mut sampled = 0usize;
    for (i, &p) in rest.iter().enumerate() {
        top = top.max(p[2]);
        bottom = bottom.min(p[2]);
        if i % step != 0 {
            continue;
        }
        sampled += 1;
        let free = off_body(body, p) > CLEAR;
        clear += free as usize;
        if p[2] < marks.hip_z {
            low += 1;
            low_clear += free as usize;
        }
        if p[2] < marks.hip_z - 0.12 {
            deep += 1;
            // x is ahead, y to the side, and the head is over the middle
            across += ((p[1] - marks.head[1]).abs() < 0.04 && (p[0] - marks.head[0]).abs() > 0.11) as usize;
        }
    }
    s.above_head = top - marks.head[2];
    s.below_neck = marks.neck_z - bottom;
    s.clear = clear as f32 / sampled as f32;
    s.below_hips = low as f32 / sampled as f32;
    s.clear_below_hips = if low > 0 { low_clear as f32 / low as f32 } else { 0.0 };
    s.bridge = if deep > 0 { across as f32 / deep as f32 } else { 0.0 };
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hair,
    Skirt,
    /// Something else that hangs: only the wearer can turn it on.
    Loose,
    Head,
    Hands,
    Body,
    /// Clings, or is not a thing that hangs.
    Rigid,
}

/// The wearer's say on one item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    Auto,
    Moves,
    Still,
}

#[derive(Clone, Debug)]
pub struct Verdict {
    pub kind: Kind,
    /// Moves without the wearer asking.
    pub confident: bool,
    /// Why, for the per-item list.
    pub why: Why,
}

/// The reason of a [`Verdict`]; a viewer words it in its own language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No rigged vertices.
    Empty,
    /// Face bone weights.
    Face,
    /// Finger weights.
    Fingers,
    /// Covers most of the body and clings to it.
    WholeBody,
    /// Weighted to the head, over the crown, hanging below the neck.
    LongHair,
    /// Weighted to the head and hangs a little.
    ShortHang,
    /// Weighted to the head and does not hang.
    OnHead,
    /// Hangs clear of the legs below the hips.
    Hangs,
    /// Stands off the legs a little.
    StandsOffLegs,
    /// Parts stand clear of the body.
    StandsOff,
    Clings,
}

/// Where an item that moves hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hang {
    Head,
    Waist,
    /// Its own top edge: a cape, or something the wearer ticked.
    Top,
}

impl Verdict {
    /// Whether the item moves, given the wearer's choice.
    pub fn moves(&self, choice: Choice) -> bool {
        match choice {
            Choice::Auto => self.confident,
            Choice::Moves => true,
            Choice::Still => false,
        }
    }
    /// `all`: the whole item.
    pub fn hangs_from(&self, all: &Stats, name: &str) -> Hang {
        let head = all.share(Region::Head);
        // long hair is often weighted to the neck and chest as much as to the head
        let hair = self.kind == Kind::Hair
            || (named_as(name) == Named::Hair && all.on_head())
            || head > 0.6
            || (all.above_head > 0.03 && all.below_hips < 0.3 && head > 0.1);
        if hair {
            Hang::Head
        } else if self.kind == Kind::Skirt && !is_cape(name) {
            Hang::Waist
        } else {
            Hang::Top
        }
    }
}

impl Stats {
    /// Weighted to the head, or reaching the crown: what is called hair must be on it.
    fn on_head(&self) -> bool {
        self.share(Region::Head) > 0.1 || self.above_head > -0.02
    }
}

fn named(name: &str, words: &[&str]) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .any(|w| words.iter().any(|x| w.eq_ignore_ascii_case(x)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Named {
    Hair,
    Garment,
    /// A thing that has no loose cloth or hair.
    Firm,
    Unknown,
}

fn is_cape(name: &str) -> bool {
    named(name, &["cape", "cloak", "poncho", "veil", "shawl", "scarf", "capelet"])
}

/// What the name says. Creators write words together ("MiniDress", "Hairstyle"), so the telling ones are looked for
/// inside others too.
fn named_as(name: &str) -> Named {
    let mut low = name.to_lowercase();
    // a mohair sweater, a braided belt and a dress shirt are neither hair nor dresses
    for other in [
        "mohair",
        "braided",
        "dress shirt",
        "dress vest",
        "dress jacket",
        "dress suit",
        "dress coat",
        "dress sock",
    ] {
        low = low.replace(other, "");
    }
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&[
        "hairbase",
        "hair base",
        "hairpin",
        "hair pin",
        "hairclip",
        "hair clip",
        "hairband",
        "headdress",
        "wheelchair",
    ]) {
        return Named::Firm;
    }
    let hair = has(&["hair", "ponytail", "pigtail", "braid", "dreadlock", "ヘア", "髪", "头发"]) && !low.contains("chair");
    if hair || named(name, &["wig", "bangs", "dreads"]) {
        return Named::Hair;
    }
    if has(&["pants", "trousers", "legging", "shoes", "boots", "heels", "body suit", "bodysuit"]) {
        return Named::Firm;
    }
    let garment = has(&[
        "dress",
        "skirt",
        "gown",
        "kimono",
        "sarong",
        "kaftan",
        "ドレス",
        "スカート",
        "连衣裙",
    ]);
    if garment || is_cape(name) || named(name, &["robe", "robes", "kilt", "tutu", "sari", "coat"]) {
        return Named::Garment;
    }
    if named(
        name,
        &[
            "body", "head", "hand", "hands", "feet", "armor", "armour", "helmet", "helm", "hat", "mask", "horns", "ears",
        ],
    ) {
        return Named::Firm;
    }
    Named::Unknown
}

/// The parts of one item as one thing. Weighted by their vertices.
pub fn together(parts: &[Stats]) -> Stats {
    let mut all = Stats {
        above_head: f32::MIN,
        below_neck: f32::MIN,
        ..Stats::default()
    };
    let count: usize = parts.iter().map(|s| s.vertices).sum();
    let (mut low, mut low_clear) = (0.0, 0.0);
    for s in parts.iter().filter(|s| s.vertices > 0) {
        let part = s.vertices as f32 / count as f32;
        for (a, b) in all.share.iter_mut().zip(&s.share) {
            *a += b * part;
        }
        all.above_head = all.above_head.max(s.above_head);
        all.below_neck = all.below_neck.max(s.below_neck);
        all.clear += s.clear * part;
        all.below_hips += s.below_hips * part;
        low += s.below_hips * part;
        low_clear += s.below_hips * s.clear_below_hips * part;
        all.bridge = all.bridge.max(s.bridge);
    }
    all.vertices = count;
    all.clear_below_hips = if low > 0.0 { low_clear / low } else { 0.0 };
    all
}

/// Judge the linked parts of one worn item together: hair and dresses come in several meshes, and a lower strand
/// says nothing by itself. `name`: the item's name. One verdict per part; parts of a face or hand stay still.
pub fn judge(parts: &[Stats], name: &str) -> Vec<Verdict> {
    let firm: Vec<Option<Verdict>> = parts.iter().map(never).collect();
    let loose: Vec<Stats> = parts.iter().zip(&firm).filter(|(_, f)| f.is_none()).map(|(s, _)| *s).collect();
    let all = judge_whole(&together(&loose), name);
    firm.into_iter().map(|f| f.unwrap_or_else(|| all.clone())).collect()
}

/// `name`: the item's name, a weak hint.
pub fn classify(s: &Stats, name: &str) -> Verdict {
    never(s).unwrap_or_else(|| judge_whole(s, name))
}

fn say(kind: Kind, confident: bool, why: Why) -> Verdict {
    Verdict { kind, confident, why }
}

/// What never moves by itself, whatever it is called.
fn never(s: &Stats) -> Option<Verdict> {
    if s.vertices == 0 {
        Some(say(Kind::Rigid, false, Why::Empty))
    } else if s.share(Region::Face) > 0.02 {
        Some(say(Kind::Head, false, Why::Face))
    } else if s.share(Region::Hands) > 0.08 {
        Some(say(Kind::Hands, false, Why::Fingers))
    } else {
        None
    }
}

fn judge_whole(s: &Stats, name: &str) -> Verdict {
    use Region::*;
    if s.vertices == 0 {
        return say(Kind::Rigid, false, Why::Empty);
    }
    let called = named_as(name);
    let (head, trunk) = (s.share(Head), s.share(Torso) + s.share(Arms));
    let lower = s.share(Hips) + s.share(Legs);
    // called hair, on the head, and hanging down past the neck: a cap that lies on the skull stays
    let hangs = s.below_neck > 0.0 && s.clear > 0.1;
    if called == Named::Hair && s.on_head() && head + trunk > 0.6 && hangs {
        return say(Kind::Hair, true, Why::LongHair);
    }
    let spread = [Head, Torso, Hips, Legs, Arms, Feet].iter().filter(|&&r| s.share(r) > 0.04).count();
    if spread >= 4 && s.clear < 0.15 && called != Named::Garment {
        return say(Kind::Body, false, Why::WholeBody);
    }
    if s.above_head > 0.03 && (head > 0.75 || (head > 0.3 && head + trunk > 0.85)) {
        if s.below_neck > 0.02 && s.clear > 0.15 && called != Named::Firm {
            if s.below_neck > 0.12 {
                return say(Kind::Hair, true, Why::LongHair);
            }
            return say(Kind::Hair, false, Why::ShortHang);
        }
        return say(Kind::Rigid, false, Why::OnHead);
    }
    // a dress is mostly bodice: called one, some loose cloth is enough, and what clings is held anyway
    if called == Named::Garment && s.share(Feet) < 0.3 && (s.clear > 0.05 || s.clear_below_hips > 0.15) {
        return say(Kind::Skirt, true, Why::Hangs);
    }
    if lower + s.share(Torso) > 0.7 && s.share(Arms) < 0.1 && s.below_hips > 0.25 && s.clear_below_hips > 0.3 && called != Named::Firm {
        // names may still be on their way: cloth across the gap between the legs says enough
        let bridged = s.bridge > 0.03 || (s.bridge > 0.01 && s.clear_below_hips > 0.6);
        return say(Kind::Skirt, bridged, if bridged { Why::Hangs } else { Why::StandsOffLegs });
    }
    if s.clear > 0.2 && called != Named::Firm {
        return say(Kind::Loose, false, Why::StandsOff);
    }
    say(Kind::Rigid, false, Why::Clings)
}

/// The surface of the body and of everything else worn that stays still, to tell cloth that clings to it from cloth
/// that hangs. Capsules alone cannot: a mesh body is thicker than they are.
pub struct Surface {
    points: Vec<V3>,
    grid: Grid,
}

/// Farther from the surface than this is simply clear of it.
const SEEN: f32 = 0.06;

impl Surface {
    pub fn new(still: impl Iterator<Item = V3>) -> Surface {
        let points = Surface::thin(still);
        let mut grid = Grid::default();
        grid.points(&points, SEEN);
        Surface { points, grid }
    }

    /// One point per 8 mm, which is enough.
    pub fn thin(all: impl Iterator<Item = V3>) -> Vec<V3> {
        let mut taken = HashSet::new();
        all.filter(|p| taken.insert(p.map(|c| (c / 0.008).floor() as i32))).collect()
    }

    /// Distance to the nearest point, if one is near.
    pub fn near(&self, p: V3) -> Option<f32> {
        let mut best = SEEN * SEEN;
        self.grid.near(p, |i| best = best.min(dist2(self.points[i as usize], p)));
        (best < SEEN * SEEN).then(|| best.sqrt())
    }

    /// How far `p` is from the body: its surface where there is a mesh, else the capsules.
    pub fn clear(&self, body: &[Capsule], p: V3) -> f32 {
        let off = off_body(body, p);
        self.near(p).map_or(off, |d| d.min(off))
    }

    /// The least distance to the capsules at which a point that rests at `p` is still outside the body.
    pub fn kept(&self, body: &[Capsule], p: V3) -> f32 {
        let off = off_body(body, p);
        match self.near(p) {
            Some(d) if d < off => (off - d + 0.008).min(off),
            // no mesh here: the capsules are thinner than most bodies
            _ => off.min(0.04),
        }
    }
}

/// How firmly each vertex follows the skinned pose, for the engine: 1 = follows it, about 0 = free. `clear`: how far
/// each is from the body ([`Surface::clear`]).
pub fn hold(rest: &[V3], clear: &[f32], from: Hang, marks: &Landmarks) -> Vec<f32> {
    let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
    for p in rest {
        (lowest, highest) = (lowest.min(p[2]), highest.max(p[2]));
    }
    let start = match from {
        Hang::Head => marks.head[2] - 0.02,
        Hang::Waist => marks.waist_z - 0.04,
        Hang::Top => marks.neck_z.min(highest) - 0.04,
    };
    let long = (start - lowest).max(0.05);
    rest.iter()
        .zip(clear)
        .map(|(&p, &clear)| {
            if p[2] >= start {
                return 1.0;
            }
            let down = ((start - p[2]) / long).clamp(0.0, 1.0);
            let near_top = (1.0 - down) * (1.0 - down);
            if from == Hang::Head {
                // what lies on the skull stays with it; further down it only leans back to its styled shape
                if clear < 0.015 && p[2] > marks.neck_z {
                    return 1.0;
                }
                0.0015 + 0.03 * near_top
            } else {
                // clinging cloth keeps to the skinned pose, and the nearer to the body the firmer
                if clear < 0.008 {
                    return 1.0;
                }
                let close = (1.0 - (clear - 0.008) / 0.03).max(0.0);
                0.0012 + 0.012 * near_top + 0.15 * close * close
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks() -> Landmarks {
        Landmarks {
            head: [0.0, 0.0, 1.65],
            neck_z: 1.5,
            waist_z: 1.05,
            hip_z: 0.93,
            knee_z: 0.52,
        }
    }

    fn body() -> Vec<Capsule> {
        let c = |a, b, r| Capsule { a, b, r };
        vec![
            c([0.0, 0.0, 1.0], [0.0, 0.0, 1.4], 0.11),
            c([0.0, 0.0, 1.62], [0.0, 0.0, 1.68], 0.095),
            c([0.0, 0.09, 0.93], [0.0, 0.09, 0.1], 0.06),
            c([0.0, -0.09, 0.93], [0.0, -0.09, 0.1], 0.06),
        ]
    }

    /// A ring of vertices per height, all weighted to one region.
    fn tube(z: [f32; 2], radius: f32, region: Region) -> (Vec<V3>, Vec<[(Region, f32); 4]>) {
        let mut rest = Vec::new();
        for r in 0..12 {
            let z = z[0] + (z[1] - z[0]) * r as f32 / 11.0;
            for c in 0..24 {
                let (s, co) = (c as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
                rest.push([radius * co, radius * s, z]);
            }
        }
        let w = vec![[(region, 1.0), (region, 0.0), (region, 0.0), (region, 0.0)]; rest.len()];
        (rest, w)
    }

    fn clear(rest: &[V3]) -> Vec<f32> {
        rest.iter().map(|&p| off_body(&body(), p)).collect()
    }

    /// Hair as creators rig it: a cap on the head, and strands weighted to the chest that never reach the crown.
    #[test]
    fn hair_in_parts_weighted_to_the_chest_moves_as_one() {
        let part = |z, radius, region| {
            let (rest, w) = tube(z, radius, region);
            measure(&rest, &w, &body(), &marks())
        };
        let parts = [part([1.6, 1.76], 0.11, Region::Head), part([1.2, 1.62], 0.14, Region::Torso)];
        for name in ["DOUX - Aura Hairstyle [M/Boobs]", "long hair"] {
            let v = judge(&parts, name);
            assert!(v.iter().all(|v| v.kind == Kind::Hair && v.confident), "{name}: {v:?}");
            assert_eq!(v[1].hangs_from(&together(&parts), name), Hang::Head);
        }
        // the strands are let go above the waist
        let (rest, _) = tube([1.2, 1.62], 0.14, Region::Torso);
        let h = hold(&rest, &clear(&rest), Hang::Head, &marks());
        assert!(h.iter().filter(|&&h| h < 0.02).count() > rest.len() / 2);
        // an eye among the parts still stays with the face
        let eyes = part([1.62, 1.66], 0.03, Region::Face);
        let v = judge(&[parts[0], parts[1], eyes], "hair with eyes");
        assert!(v[0].confident && !v[2].confident);
    }

    #[test]
    fn dresses_move_by_their_name_and_bodies_never() {
        // mostly a tight bodice, with a short flared skirt
        let (mut rest, mut w) = tube([1.0, 1.4], 0.115, Region::Torso);
        let (skirt, sw) = tube([0.72, 1.0], 0.24, Region::Hips);
        rest.extend(skirt);
        w.extend(sw);
        let s = measure(&rest, &w, &body(), &marks());
        for name in ["ROSE'S STYLE Anabel MiniDress - Standar Large", "neve dress - croissant Legacy"] {
            assert!(classify(&s, name).confident, "{name}");
        }
        let clear = clear(&rest);
        let h = hold(&rest, &clear, Hang::Waist, &marks());
        assert!(h[..288].iter().all(|&h| h >= 1.0) && h[288..].iter().any(|&h| h < 0.02));
        let (rest, w) = tube([1.0, 1.4], 0.115, Region::Torso);
        let tight = measure(&rest, &w, &body(), &marks());
        for name in ["[BODY] Legacy (f) (1.7.1)", "", "tight dress", "chest hair", "Mohair Sweater"] {
            assert!(!classify(&tight, name).confident, "{name}");
        }
    }

    #[test]
    fn names() {
        for (name, is) in [
            ("DOUX - Aura Hairstyle [M/Boobs]", Named::Hair),
            ("Throne chair", Named::Unknown),
            ("Hairbase dark", Named::Firm),
            ("- Hilda Mini Dress - Legacy", Named::Garment),
            ("Dress shoes", Named::Firm),
            ("Dress Shirt", Named::Unknown),
            ("Mohair Sweater", Named::Unknown),
            ("Braided Mini Dress", Named::Garment),
            ("Braided ponytail", Named::Hair),
            ("[BODY] Legacy (f)", Named::Firm),
            ("Pleated Skirt for Maitreya body", Named::Garment),
        ] {
            assert_eq!(named_as(name), is, "{name}");
        }
    }

    #[test]
    fn a_thick_body_is_seen_through_its_mesh() {
        // hips 5 cm thicker than the capsules, a skirt 1 cm over them
        let (hips, _) = tube([0.8, 1.0], 0.21, Region::Hips);
        let dense = hips.iter().flat_map(|&p| (0..8).map(move |k| add(p, [0.0, 0.0, k as f32 * 0.002])));
        let seen = Surface::new(dense);
        let p = [0.22, 0.0, 0.9];
        assert!(off_body(&body(), p) > 0.05 && seen.clear(&body(), p) < 0.02);
        // it may come nearer to the capsules by what it stands off, no more
        let (off, kept) = (off_body(&body(), p), seen.kept(&body(), p));
        assert!(kept <= off && kept > off - 0.02, "{kept} of {off}");
    }

    fn of(z: [f32; 2], radius: f32, region: Region, name: &str) -> Verdict {
        let (rest, w) = tube(z, radius, region);
        classify(&measure(&rest, &w, &body(), &marks()), name)
    }

    #[test]
    fn long_hair_and_a_wide_skirt_move_by_themselves() {
        let hair = of([1.25, 1.76], 0.14, Region::Head, "Long waves");
        assert_eq!((hair.kind, hair.confident), (Kind::Hair, true), "{hair:?}");
        let skirt = of([0.5, 1.05], 0.3, Region::Hips, "Object");
        assert_eq!((skirt.kind, skirt.confident), (Kind::Skirt, true), "{skirt:?}");
    }

    #[test]
    fn wide_trousers_are_not_a_skirt() {
        let (mut rest, mut w) = tube([0.15, 0.9], 0.08, Region::Legs);
        let (other, ow) = tube([0.15, 0.9], 0.08, Region::Legs);
        rest.iter_mut().for_each(|p| p[1] += 0.13);
        rest.extend(other.into_iter().map(|p| [p[0], p[1] - 0.13, p[2]]));
        w.extend(ow);
        let v = classify(&measure(&rest, &w, &body(), &marks()), "Object");
        assert!(!v.confident, "{v:?}");
    }

    #[test]
    fn faces_hands_and_tight_clothes_stay_still() {
        for (region, kind) in [(Region::Face, Kind::Head), (Region::Hands, Kind::Hands)] {
            let v = of([1.2, 1.7], 0.14, region, "hair");
            assert_eq!(v.kind, kind);
            assert!(!v.moves(Choice::Auto) && v.moves(Choice::Moves));
        }
        // trousers cling to the legs; a name alone turns nothing on
        let (mut rest, mut w) = tube([0.15, 0.9], 0.07, Region::Legs);
        let (other, ow) = tube([0.15, 0.9], 0.07, Region::Legs);
        rest.iter_mut().for_each(|p| p[1] += 0.09);
        rest.extend(other.into_iter().map(|p| [p[0], p[1] - 0.09, p[2]]));
        w.extend(ow);
        let tight = classify(&measure(&rest, &w, &body(), &marks()), "skirt");
        assert_eq!((tight.kind, tight.confident), (Kind::Rigid, false), "{tight:?}");
        assert!(!of([1.55, 1.75], 0.1, Region::Head, "hair").confident);
    }

    #[test]
    fn the_crown_and_the_waistband_are_held() {
        let (rest, _) = tube([0.5, 1.05], 0.3, Region::Hips);
        let h = hold(&rest, &clear(&rest), Hang::Waist, &marks());
        assert!(rest.iter().zip(&h).all(|(p, &h)| (p[2] > 1.0) == (h >= 1.0)), "waistband only");
        let (rest, _) = tube([1.2, 1.75], 0.14, Region::Head);
        let h = hold(&rest, &clear(&rest), Hang::Head, &marks());
        assert!(rest.iter().zip(&h).all(|(p, &h)| p[2] < 1.63 || h >= 1.0));
        assert!(h.iter().any(|&h| h < 0.02));
    }

    #[test]
    fn joint_names() {
        for (name, region) in [
            ("mFaceLipUpperLeft", Region::Face),
            ("mEyeLeft", Region::Face),
            ("mSkull", Region::Head),
            ("mHead", Region::Head),
            ("mHandIndex1Left", Region::Hands),
            ("mHipLeft", Region::Legs),
            ("L_UPPER_LEG", Region::Legs),
            ("L_LOWER_ARM", Region::Arms),
            ("mWristRight", Region::Arms),
            ("mPelvis", Region::Hips),
            ("BELLY", Region::Torso),
            ("mTail3", Region::Other),
            ("LEFT_HANDLE", Region::Torso),
        ] {
            assert_eq!(region_of(name), region, "{name}");
        }
    }
}
