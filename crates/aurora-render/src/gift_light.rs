//! What a gift does as it reaches a resident, us or who we give to: its light
//! opens where it touched them, winds around them in a few bands as thin as
//! silk, then loosens at their feet and disperses over the ground, while a
//! soft wave in the air bends the view around them. An Aurora addition, drawn on this
//! viewer only; nothing of it is sent.
//!
//! Three passes draw that one light, on one way (shaders/gift_wrap.wgsl):
//! the bands in the scene (shaders/gift_light.wgsl), before and behind the
//! resident; the light they lay on the resident and the ground, with the
//! gift's pulse, from the scene's depth ([`crate::ui_pulse::Pulse::wrap`]);
//! and the wave in the final picture ([`GiftLight::ripple`]), under the
//! interface. The VR headset shows none of it.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// How long it lasts (s): `WRAP_LASTS` in gift_wrap.wgsl.
pub const LASTS: f32 = 4.4;

/// The bands, and the vertices of one: `WRAP_BANDS` in gift_wrap.wgsl,
/// `WRAP_STEPS` in gift_light.wgsl.
pub(crate) const BANDS: u32 = 3;
/// What is drawn for a gift: its bands, then the flash they come out of.
const PARTS: usize = BANDS as usize + 1;
pub(crate) const VERTICES: u32 = 96 * 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiftLight {
    /// The feet of the resident, in the world, and how tall they are (m).
    pub feet: Vec3,
    pub height: f32,
    /// The middle of their chest: where the light touches them, and what it
    /// leaves from.
    pub chest: Vec3,
    /// The side of them it came from: along the ground, one long.
    pub toward: Vec3,
    /// Seconds since.
    pub time: f32,
    /// The light's two colours (linear).
    pub colours: [[f32; 3]; 2],
    /// Something of them is in sight: the wave bends the final picture,
    /// where the walls in front of them no longer hide anything.
    pub in_sight: bool,
}

/// How far before the middle of the chest that is, against how tall they
/// are: `WRAP_PUSH` in gift_wrap.wgsl.
const PUSH: f32 = 0.08;

/// The gifts whose bands are drawn at once: the oldest go first.
const MOST: usize = 4;

/// The bands of `lights`, the latest first.
pub(crate) fn bands(lights: &[GiftLight]) -> Vec<Band> {
    lights.iter().filter_map(GiftLight::bands).take(MOST).flatten().collect()
}

/// The bytes of the most there can be.
pub(crate) const BYTES: u64 = (MOST * PARTS * std::mem::size_of::<Band>()) as u64;

/// A band as `vs_wrap` takes it: the debris' instances, four vec4.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Band {
    feet: [f32; 4],
    touch: [f32; 4],
    first: [f32; 4],
    second: [f32; 4],
}

/// The wave in the air that leaves with the light: how long (s) and how far
/// (m) it goes, its width and how much it bends the view at its strongest
/// (m, where the resident stands).
pub const WAVE_LASTS: f32 = 1.7;
const WAVE_FAR: f32 = 2.3;
const WAVE_WIDE: f32 = 0.34;
const WAVE_BEND: f32 = 0.075;
/// The most it bends, from right beside them (heights of the image).
const WAVE_MOST: f32 = 0.03;

impl GiftLight {
    /// The side of them the light came from (radians around them).
    pub fn side(&self) -> f32 {
        self.toward.y.atan2(self.toward.x)
    }

    /// Where it touches them: in front of the chest.
    fn from(&self) -> Vec3 {
        self.chest + self.toward * PUSH * self.height
    }

    fn bands(&self) -> Option<[Band; PARTS]> {
        let [first, second] = self.colours;
        let drawn = (0.0..LASTS).contains(&self.time) && self.feet.is_finite() && self.from().is_finite() && self.height > 0.0;
        drawn.then(|| {
            std::array::from_fn(|k| Band {
                feet: self.feet.extend(self.height).to_array(),
                touch: self.from().extend(self.time).to_array(),
                first: [first[0], first[1], first[2], k as f32],
                second: [second[0], second[1], second[2], self.side()],
            })
        })
    }

    /// The wave as the final pass takes it (post.wgsl `PostParams::ripple`),
    /// on an image `aspect` times as wide as high; zeros: none.
    pub(crate) fn ripple(&self, view_proj: Mat4, aspect: f32) -> [[f32; 4]; 2] {
        let none = [[0.0; 4]; 2];
        let t = self.time / WAVE_LASTS;
        let clip = view_proj * self.from().extend(1.0);
        if !self.in_sight || !(0.0..1.0).contains(&t) || clip.w <= 0.2 {
            return none;
        }
        // (heights of the image a metre covers there)
        let metre = view_proj.row(1).truncate().length() * 0.5 / clip.w;
        // fast at first, then slower and fainter to nothing
        let far = WAVE_FAR * (1.0 - (1.0 - t).powi(2));
        let left = (t / 0.2).min(1.0) * (1.0 - t).powf(1.5);
        let look = [
            [
                0.5 + 0.5 * clip.x / clip.w,
                0.5 - 0.5 * clip.y / clip.w,
                far * metre,
                WAVE_WIDE * (0.6 + 0.8 * t) * metre,
            ],
            [(WAVE_BEND * metre).min(WAVE_MOST) * left, aspect, self.time, left],
        ];
        if look.as_flattened().iter().all(|v| v.is_finite()) {
            look
        } else {
            none
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(time: f32) -> GiftLight {
        GiftLight {
            feet: Vec3::new(0.0, 4.0, 0.0),
            height: 1.9,
            chest: Vec3::new(0.0, 4.0, 1.3),
            toward: Vec3::NEG_Y,
            time,
            colours: [[0.1, 0.8, 0.7], [0.4, 0.2, 1.0]],
            in_sight: true,
        }
    }

    #[test]
    fn the_bands_are_there_while_it_lasts_and_agree_with_the_shaders() {
        assert!(light(-0.1).bands().is_none() && light(LASTS).bands().is_none());
        assert!(light(1.0).bands().is_some_and(|b| b[2].first[3] == 2.0));
        assert_eq!(bands(&[light(0.5), light(-0.1), light(1.0)]).len(), 8);
        assert_eq!(std::mem::size_of_val(&bands(&[light(1.0); 9])[..]) as u64, BYTES);
        let wrap = include_str!("shaders/gift_wrap.wgsl");
        assert!(wrap.contains(&format!("const WRAP_LASTS: f32 = {LASTS:?};")));
        assert!(wrap.contains(&format!("const WRAP_PUSH: f32 = {PUSH:?};")));
        assert!(wrap.contains(&format!("const WRAP_BANDS: u32 = {BANDS}u;")));
        assert!(include_str!("shaders/gift_light.wgsl").contains(&format!("const WRAP_STEPS: f32 = {}.0;", VERTICES / 6)));
    }

    /// The Macs draw them too: every shader of the light goes to Metal's
    /// language, with what each graphics card has.
    #[test]
    fn its_shaders_are_valid_for_vulkan_and_metal() {
        let scene = [
            crate::common_shader().to_string(),
            crate::object_wgsl().to_string(),
            crate::env_wgsl().to_string(),
            include_str!("shaders/gift_wrap.wgsl").into(),
            include_str!("shaders/gift_light.wgsl").into(),
        ]
        .join("\n");
        let entries: [(&str, &[&str]); 2] = [
            (&scene, &["vs_wrap", "fs_wrap"]),
            (crate::ui_pulse::SOURCE, &["vs", "fs_gamma", "fs_linear"]),
        ];
        for (source, names) in entries {
            let mut module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            module.entry_points.retain(|ep| names.contains(&ep.name.as_str()));
            assert_eq!(module.entry_points.len(), names.len());
            naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{e:?}"));
            let options = naga::back::msl::Options {
                lang_version: (2, 4),
                ..Default::default()
            };
            naga::back::msl::write_string(&module, &info, &options, &Default::default()).unwrap_or_else(|e| panic!("{names:?}: {e:?}"));
            naga::back::spv::write_vec(&module, &info, &Default::default(), None).unwrap_or_else(|e| panic!("{names:?}: {e:?}"));
        }
    }

    #[test]
    fn the_wave_leaves_where_the_light_touched_and_dies_out() {
        use glam::camera::rh::{proj::directx::perspective_infinite_reverse, view::look_to_mat4};
        let vp = perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.1) * look_to_mat4(Vec3::Z * 1.3, Vec3::Y, Vec3::Z);
        let at = |time| light(time).ripple(vp, 16.0 / 9.0);
        assert_eq!(at(-0.1), [[0.0; 4]; 2]);
        assert_eq!(at(WAVE_LASTS), [[0.0; 4]; 2]);
        let (early, late) = (at(0.3), at(1.4));
        assert!((early[0][0] - 0.5).abs() < 1e-3 && (early[0][1] - 0.5).abs() < 1e-3);
        assert!(late[0][2] > early[0][2] && late[1][0] < early[1][0] && early[1][0] <= WAVE_MOST);
        // (behind the eye: none)
        let away = perspective_infinite_reverse(1.0, 1.0, 0.1) * look_to_mat4(Vec3::ZERO, -Vec3::Y, Vec3::Z);
        assert_eq!(light(0.3).ripple(away, 1.0), [[0.0; 4]; 2]);
        // behind a wall
        let hidden = GiftLight {
            in_sight: false,
            ..light(0.3)
        };
        assert_eq!(hidden.ripple(vp, 16.0 / 9.0), [[0.0; 4]; 2]);
    }
}
