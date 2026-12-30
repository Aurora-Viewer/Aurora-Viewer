//! When a frame lights each pixel once (object.wgsl `fs_once`) instead of
//! each face (the forward pass).
//!
//! A card shades by groups of two by two pixels: a triangle a pixel or two
//! wide pays for pixels it does not cover, so a crowd of detailed avatars is
//! lit about twice for each pixel seen. The shade-once pass lights them once,
//! for a price that follows the size of the picture (its targets are written,
//! then read back whole): it wins with many triangles for each pixel and
//! loses with few. The choice therefore follows the solid triangles in view
//! for each pixel of the world. Both passes draw the same picture but for
//! rounding (docs/TESTING.md, `AURORA_SHADE_ONCE`), so that the change does
//! not show.

use std::time::{Duration, Instant};

/// Solid triangles in view for each pixel of the world from which the
/// shade-once pass is taken, and under which it is left. Apart, so that a
/// camera that turns around the limit does not change the pass each second.
/// Set for the old cards, which have the most to win: on a GTX 660 the pass
/// won 2.8 ms of 20 at 0.4, 8.5 of 31 at 0.8, 16 of 50 at 2, 35 of 97 at
/// 4.5, and lost about 1 of 10 in a scene without a crowd (0.04). On an RTX
/// 3090 the two were even at 0.8 with every effect off, at 1.4 with them; it
/// lost 0.1 to 0.15 ms under that, and won 0.2 ms at 1.8, 0.5 ms at 3.1.
const TAKEN_FROM: f64 = 0.6;
const LEFT_UNDER: f64 = 0.4;

/// How long the scene has to stay on the other side before the pass changes.
const HOLD: Duration = Duration::from_secs(1);

/// How long the targets are kept unused before their video memory is given
/// back: an avatar walking in and out does not make them anew each time.
const KEPT_UNUSED: Duration = Duration::from_secs(60);

/// The draw records `ThinOut::b` can name (object.wgsl `ONCE_RECORD`).
pub(crate) const RECORDS: u64 = 0x1f_ffff + 1;

/// `AURORA_SHADE_ONCE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// By the scene (default).
    Scene,
    /// `0`: the forward pass.
    Off,
    /// `1`: wherever it can.
    On,
    /// `alt`: every other so many seconds (`AURORA_ALT_SECONDS`, 5).
    Alternate(u64),
}

impl Mode {
    fn parse(value: Option<&str>, seconds: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("0") => Self::Off,
            Some("1") => Self::On,
            Some("alt") => Self::Alternate(seconds.and_then(|v| v.trim().parse().ok()).unwrap_or(5).max(1)),
            _ => Self::Scene,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| {
            let read = |name| std::env::var(name).ok();
            Self::parse(read("AURORA_SHADE_ONCE").as_deref(), read("AURORA_ALT_SECONDS").as_deref())
        })
    }
}

/// What a frame has that the shade-once pass does not light, or not as
/// closely as the forward pass.
#[derive(Clone, Copy, Default)]
pub(crate) struct Limits {
    /// More than one sample.
    pub multisampled: bool,
    /// The sun's shadows without the prepass's normals, which the faces'
    /// planes go with (`set_shadow_surface`).
    pub shadows_alone: bool,
    /// The prepass cuts the faces at a portal.
    pub portal: bool,
    /// Water or snow on some avatar (`eval_material`), its faces not drawn
    /// apart from the others (gpu_cull.rs `BIN_WEATHER`).
    pub wet_avatars: bool,
    /// Terrain drawn through a mask.
    pub terrain_mask: bool,
    /// The world is drawn smaller than the window: its textures are read
    /// with a bias (`fsr::mip_bias`), which a card applies to the steps it
    /// takes itself and not as closely to those it is given.
    pub mip_bias: bool,
    /// `AURORA_TANGENTS=derivative`: the frame of a normal map keeps the
    /// lengths of its axes, which the pass does not carry.
    pub derived_tangents: bool,
    /// A photo, or a tile of one: drawn once, at a size of its own, where
    /// time does not count.
    pub still: bool,
    /// The draw records of the scene.
    pub records: u64,
}

impl Limits {
    pub(crate) fn fits(self) -> bool {
        let refused = self.multisampled
            || self.shadows_alone
            || self.portal
            || self.wet_avatars
            || self.terrain_mask
            || self.mip_bias
            || self.derived_tangents
            || self.still;
        !refused && self.records <= RECORDS
    }
}

/// The pass of the frames, from one to the next.
#[derive(Default)]
pub(crate) struct Choice {
    /// The scene has the triangles for it.
    dense: bool,
    /// Since when it is on the other side.
    changing: Option<Instant>,
    /// The last frame was one it can light (`Limits`), so that its targets
    /// are not made for nothing.
    fits: bool,
    /// The last frame took the pass.
    taken: bool,
    /// Since when the targets have gone unused.
    unused: Option<Instant>,
}

impl Choice {
    /// Follows the solid triangles in view of the last frame, for each of
    /// the `pixels` of the world.
    pub(crate) fn follow(&mut self, triangles: u64, pixels: u64, now: Instant) {
        let density = triangles as f64 / pixels.max(1) as f64;
        let dense = density >= if self.dense { LEFT_UNDER } else { TAKEN_FROM };
        if dense == self.dense {
            self.changing = None;
        } else if now.saturating_duration_since(*self.changing.get_or_insert(now)) >= HOLD {
            self.dense = dense;
            self.changing = None;
        }
    }

    /// Whether the frame asks for the pass, if it can light it.
    pub(crate) fn wanted(&self, mode: Mode) -> bool {
        match mode {
            Mode::Scene => self.dense,
            Mode::Off => false,
            Mode::On => true,
            Mode::Alternate(seconds) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                now.map_or(0, |t| t.as_secs()) / seconds % 2 == 1
            }
        }
    }

    /// Whether to make its targets, when they are missing.
    pub(crate) fn makes_targets(&self, mode: Mode) -> bool {
        self.fits && self.wanted(mode)
    }

    /// The pass of this frame, noted for the next one.
    pub(crate) fn takes(&mut self, mode: Mode, limits: Limits) -> bool {
        let takes = limits.fits() && self.wanted(mode);
        // (a photo says nothing of the view's next frame)
        if !limits.still {
            self.fits = limits.fits();
            self.taken = takes;
        }
        takes
    }

    /// Whether the targets, used by the last frame or not, are to be let go.
    pub(crate) fn lets_go(&mut self, now: Instant) -> bool {
        if self.taken {
            self.unused = None;
            return false;
        }
        let since = *self.unused.get_or_insert(now);
        let over = now.saturating_duration_since(since) >= KEPT_UNUSED;
        if over {
            self.unused = None;
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXELS: u64 = 1920 * 1080;

    fn triangles(density: f64) -> u64 {
        (density * PIXELS as f64) as u64
    }

    #[test]
    fn the_modes_are_read_from_their_names() {
        let mode = |value| Mode::parse(value, None);
        assert_eq!(mode(None), Mode::Scene);
        assert_eq!(mode(Some("")), Mode::Scene);
        assert_eq!(mode(Some("auto")), Mode::Scene);
        assert_eq!(mode(Some(" 0 ")), Mode::Off);
        assert_eq!(mode(Some("1")), Mode::On);
        assert_eq!(mode(Some("alt")), Mode::Alternate(5));
        assert_eq!(Mode::parse(Some("alt"), Some("30")), Mode::Alternate(30));
        // (never a division by zero)
        assert_eq!(Mode::parse(Some("alt"), Some("0")), Mode::Alternate(1));
    }

    #[test]
    fn a_dense_scene_takes_the_pass_after_a_moment() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut choice = Choice::default();
        choice.follow(triangles(12.0), PIXELS, at(0));
        assert!(!choice.wanted(Mode::Scene), "not at the first frame");
        choice.follow(triangles(12.0), PIXELS, at(990));
        assert!(!choice.wanted(Mode::Scene));
        choice.follow(triangles(12.0), PIXELS, at(1000));
        assert!(choice.wanted(Mode::Scene));
        // a glance at the sky does not leave it, an empty scene does
        choice.follow(0, PIXELS, at(1100));
        choice.follow(triangles(12.0), PIXELS, at(1900));
        choice.follow(0, PIXELS, at(2200));
        assert!(choice.wanted(Mode::Scene));
        choice.follow(0, PIXELS, at(3200));
        assert!(!choice.wanted(Mode::Scene));
    }

    #[test]
    fn between_the_two_limits_the_pass_stays_as_it_is() {
        let start = Instant::now();
        let between = triangles((TAKEN_FROM + LEFT_UNDER) / 2.0);
        for (first, dense) in [(0, false), (triangles(12.0), true)] {
            let mut choice = Choice::default();
            for s in 0..3 {
                choice.follow(first, PIXELS, start + Duration::from_secs(s));
            }
            for s in 3..60 {
                choice.follow(between, PIXELS, start + Duration::from_secs(s));
                assert_eq!(choice.wanted(Mode::Scene), dense);
            }
        }
    }

    #[test]
    fn a_picture_without_pixels_is_no_division_by_zero() {
        let mut choice = Choice::default();
        let start = Instant::now();
        choice.follow(0, 0, start);
        choice.follow(0, 0, start + HOLD);
        assert!(!choice.wanted(Mode::Scene));
    }

    #[test]
    fn a_frame_the_pass_cannot_light_keeps_the_forward_pass() {
        let plain = Limits {
            records: 40_000,
            ..Default::default()
        };
        assert!(plain.fits());
        let refusals: [fn(&mut Limits); 9] = [
            |l| l.multisampled = true,
            |l| l.shadows_alone = true,
            |l| l.portal = true,
            |l| l.wet_avatars = true,
            |l| l.terrain_mask = true,
            |l| l.mip_bias = true,
            |l| l.derived_tangents = true,
            |l| l.still = true,
            |l| l.records = RECORDS + 1,
        ];
        for refuse in refusals {
            let mut limits = plain;
            refuse(&mut limits);
            assert!(!limits.fits());
            assert!(!Choice::default().takes(Mode::On, limits));
        }
        assert!(Choice::default().takes(Mode::On, plain));
        assert!(!Choice::default().takes(Mode::Off, plain));
        // the word of a pixel holds them all, and no lit pixel reads as an
        // empty one: its hand is never ONCE_HAND_PIXEL
        let object = include_str!("shaders/object.wgsl");
        assert!(object.contains(&format!("const ONCE_RECORD: u32 = {:#x}u;", RECORDS - 1)));
        assert!(object.contains(&format!("const ONCE_FRONT: u32 = {RECORDS:#x}u;")));
    }

    /// The G-buffer the traced reflections read is the forward pass's: the
    /// roughness of a grainy map, and the depth a polished face is seen from.
    #[test]
    fn the_lit_pixels_keep_what_the_reflections_read() {
        let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
        let body = |name: &str| crate::blend_tests::shader_function(&object, name, &[]);
        for name in ["eval_material_base", "once_material"] {
            assert!(
                body(name).contains("m.own_roughness = grain_roughness(rec, m.roughness, in.uv_n,"),
                "{name}"
            );
        }
        assert!(body("eye_clip").contains("f32(rank) * LAYER_DEPTH_STEP"));
        let shade = body("once_shade");
        assert!(shade.contains("(1.0 + rank * LAYER_DEPTH_STEP)"));
        assert!(shade.contains("vec4<f32>(in.clip.xy, depth, bitcast<f32>(b.w))"));
        assert!(body("fs_once_g").contains("o.gbuf = gbuffer(s);"));
    }

    /// The normal the prepass stores for a pixel, read back by the lighting
    /// pass, both through their production functions: exact along the axes,
    /// a hair away elsewhere. In a compute pass, where a Mac was right with
    /// `pack2x16snorm` too: only a drawn frame shows the fault it had in the
    /// prepass.
    #[test]
    fn a_stored_normal_comes_back_as_it_was_gpu() {
        let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
        let functions: String = ["oct_encode", "once_oct_decode", "once_normal_bits", "once_normal"]
            .map(|name| crate::blend_tests::shader_function(&object, name, &[]))
            .concat();
        let source = format!("{functions}fn rule(v: vec4<f32>) -> f32 {{ return once_normal(once_normal_bits(v.xyz))[u32(v.w)]; }}");
        let mut normals = Vec::new();
        for x in -4..=4 {
            for y in -4..=4 {
                for z in -4..=4 {
                    if (x, y, z) != (0, 0, 0) {
                        normals.push(glam::Vec3::new(x as f32, y as f32, z as f32).normalize());
                    }
                }
            }
        }
        let inputs: Vec<[f32; 4]> = normals
            .iter()
            .flat_map(|n| [0.0, 1.0, 2.0].map(|axis| [n.x, n.y, n.z, axis]))
            .collect();
        let Some(values) = crate::blend_tests::evaluate(&source, &inputs) else {
            return;
        };
        for (n, back) in normals.iter().zip(values.as_chunks::<3>().0) {
            let back = glam::Vec3::from_array(*back);
            let along_an_axis = n.abs().max_element() == 1.0;
            let allowed = if along_an_axis { 0.0 } else { 1e-4 };
            assert!((back - *n).length() <= allowed, "{n} came back as {back}");
        }
    }

    #[test]
    fn the_targets_are_made_only_where_the_pass_can_light() {
        let fits = Limits::default();
        let msaa = Limits {
            multisampled: true,
            ..fits
        };
        let photo = Limits { still: true, ..fits };
        let mut choice = Choice::default();
        assert!(!choice.makes_targets(Mode::On), "not before a frame said it fits");
        choice.takes(Mode::On, fits);
        assert!(choice.makes_targets(Mode::On));
        assert!(!choice.makes_targets(Mode::Off));
        choice.takes(Mode::On, photo);
        assert!(choice.makes_targets(Mode::On), "a photo changes nothing");
        choice.takes(Mode::On, msaa);
        assert!(!choice.makes_targets(Mode::On));
    }

    #[test]
    fn unused_targets_are_let_go_after_a_while() {
        let start = Instant::now();
        let mut choice = Choice::default();
        assert!(!choice.lets_go(start));
        assert!(!choice.lets_go(start + KEPT_UNUSED / 2));
        choice.takes(Mode::On, Limits::default());
        assert!(!choice.lets_go(start + KEPT_UNUSED));
        choice.takes(Mode::Off, Limits::default());
        assert!(!choice.lets_go(start + KEPT_UNUSED));
        assert!(choice.lets_go(start + KEPT_UNUSED * 2));
        assert!(!choice.lets_go(start + KEPT_UNUSED * 2));
    }
}
