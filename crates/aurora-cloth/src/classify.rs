//! Which worn items may move, and which parts of them are held.
//!
//! A worn mesh says nothing about what it is: bodies, heads and hands are attachments like hair and skirts. The
//! rule is one-sided on purpose: a wrong "still" costs the wearer one click, a wrong "moves" shakes a face.
//! So anything with face or finger weights is never moved by itself, and geometry has to agree before anything
//! moves without the wearer saying so. Names are written by creators and only ever tip a case that the
//! geometry already allows.
use crate::Capsule;
use crate::math::*;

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

impl Verdict {
    /// Whether the item moves, given the wearer's choice.
    pub fn moves(&self, choice: Choice) -> bool {
        match choice {
            Choice::Auto => self.confident,
            Choice::Moves => true,
            Choice::Still => false,
        }
    }
    /// How a marked item is treated: hair hangs from the head, everything else from its top or where it clings.
    pub fn as_hair(&self, stats: &Stats) -> bool {
        let head = stats.share(Region::Head);
        // long hair is often weighted to the neck and chest as much as to the head
        self.kind == Kind::Hair || head > 0.6 || (head > 0.3 && stats.above_head > 0.03)
    }
}

fn named(name: &str, words: &[&str]) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .any(|w| words.iter().any(|x| w.eq_ignore_ascii_case(x)))
}

/// `name`: the item's name, a weak hint.
pub fn classify(s: &Stats, name: &str) -> Verdict {
    use Region::*;
    let say = |kind, confident, why| Verdict { kind, confident, why };
    if s.vertices == 0 {
        return say(Kind::Rigid, false, Why::Empty);
    }
    if s.share(Face) > 0.02 {
        return say(Kind::Head, false, Why::Face);
    }
    if s.share(Hands) > 0.08 {
        return say(Kind::Hands, false, Why::Fingers);
    }
    let spread = [Head, Torso, Hips, Legs, Arms, Feet].iter().filter(|&&r| s.share(r) > 0.04).count();
    if spread >= 4 && s.clear < 0.15 {
        return say(Kind::Body, false, Why::WholeBody);
    }
    let excluded = named(
        name,
        &["body", "head", "hand", "hands", "feet", "shoes", "boots", "armor", "armour"],
    );
    let head = s.share(Head);
    if head > 0.75 && s.above_head > 0.03 {
        let hair = named(name, &["hair", "hairstyle", "ponytail", "braid", "braids", "bangs"]);
        if s.below_neck > 0.02 && s.clear > 0.15 && !excluded {
            if hair || s.below_neck > 0.12 {
                return say(Kind::Hair, true, Why::LongHair);
            }
            return say(Kind::Hair, false, Why::ShortHang);
        }
        return say(Kind::Rigid, false, Why::OnHead);
    }
    let lower = s.share(Hips) + s.share(Legs) + s.share(Torso);
    if lower > 0.7 && s.share(Arms) < 0.1 && s.below_hips > 0.25 && s.clear_below_hips > 0.3 && !excluded {
        let skirt = named(name, &["skirt", "dress", "gown", "kilt", "sarong"]);
        if s.bridge > 0.01 && (skirt || s.clear_below_hips > 0.6) {
            return say(Kind::Skirt, true, Why::Hangs);
        }
        return say(Kind::Skirt, false, Why::StandsOffLegs);
    }
    if s.clear > 0.2 && !excluded {
        return say(Kind::Loose, false, Why::StandsOff);
    }
    say(Kind::Rigid, false, Why::Clings)
}

/// How firmly each vertex follows the skinned pose, for the engine: 1 = follows it, about 0 = free.
pub fn hold(rest: &[V3], as_hair: bool, body: &[Capsule], marks: &Landmarks) -> Vec<f32> {
    let lowest = rest.iter().fold(f32::MAX, |m, p| m.min(p[2]));
    let from = if as_hair { marks.head[2] - 0.02 } else { marks.waist_z - 0.04 };
    let long = (from - lowest).max(0.05);
    rest.iter()
        .map(|&p| {
            if p[2] >= from {
                return 1.0;
            }
            let down = ((from - p[2]) / long).clamp(0.0, 1.0);
            let off = off_body(body, p);
            if as_hair {
                // what lies on the skull stays with it; further down it only leans back to its styled shape
                if off < 0.015 && p[2] > marks.neck_z {
                    return 1.0;
                }
                0.004 + 0.03 * (1.0 - down) * (1.0 - down)
            } else {
                // clinging cloth keeps to the skinned pose, hanging cloth is nearly free
                if off < 0.008 {
                    return 1.0;
                }
                0.0005 + 0.012 * (1.0 - down) * (1.0 - down)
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
        let v = classify(&measure(&rest, &w, &body(), &marks()), "skirt");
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
        let h = hold(&rest, false, &body(), &marks());
        assert!(rest.iter().zip(&h).all(|(p, &h)| (p[2] > 1.0) == (h >= 1.0)), "waistband only");
        let (rest, _) = tube([1.2, 1.75], 0.14, Region::Head);
        let h = hold(&rest, true, &body(), &marks());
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
