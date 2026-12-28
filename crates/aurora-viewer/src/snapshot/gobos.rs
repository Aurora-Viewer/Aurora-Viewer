//! The gobos built into the viewer: pictures that a studio spot of the photo
//! mode projects in place of its round beam (`snapshot::placed_lights`), a
//! window or a sharp circle at a click, without looking for a texture. They
//! are shown in the Gobos tab of the texture picker under their maker's name,
//! as the creators' LUT packs (`snapshot::lut_packs`); their origin and their
//! credit are in `assets/gobos/README.md` and NOTICE.md.
//!
//! A gobo has a texture id of its own, for this viewer alone: the texture
//! streamer makes the picture from the file built in and never asks the grid
//! for it (`scene::textures`). The id is another at each start of the viewer,
//! as that of an image of this PC, and is written nowhere: a camera preset
//! keeps the gobo by its name ([`Gobo`]).

use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use uuid::Uuid;

/// A gobo. Its name here is the one that the camera presets keep: it does not
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gobo {
    SharpCircle,
    SoftCircle,
    Window,
    WindowBlinds,
    SixteenPanes,
    GeorgianWindow,
    DappledLeaves,
    BareBranches,
    Clouds,
    WaterRipples,
    Flames,
    Bark,
    Dots,
    Grain,
    ArtDeco,
    MoroccanTiles,
    Honeycomb,
    Star,
    BeautyDish,
    StripLight,
}

/// The gobos of one maker.
pub struct Set {
    /// The maker, as they ask to be credited (never translated).
    pub creator: &'static str,
    pub gobos: &'static [Gobo],
}

/// Every set, in the order of the tab.
pub const SETS: &[Set] = &[
    Set {
        creator: "Kissmy Spicoli",
        gobos: &[Gobo::SharpCircle, Gobo::SoftCircle, Gobo::Window],
    },
    Set {
        creator: "Sable Sunset",
        gobos: &[
            Gobo::WindowBlinds,
            Gobo::SixteenPanes,
            Gobo::GeorgianWindow,
            Gobo::DappledLeaves,
            Gobo::BareBranches,
            Gobo::Clouds,
            Gobo::WaterRipples,
            Gobo::Flames,
            Gobo::Bark,
            Gobo::Dots,
            Gobo::Grain,
            Gobo::ArtDeco,
            Gobo::MoroccanTiles,
            Gobo::Honeycomb,
            Gobo::Star,
            Gobo::BeautyDish,
            Gobo::StripLight,
        ],
    },
];

/// The texture id of the first gobo; the others follow. Drawn at random: the
/// streamer serves an id to whoever asks for it, and an object of the world
/// with an id the same for everyone would show the gobo on its face, to the
/// users of this viewer alone.
static FIRST: LazyLock<u128> = LazyLock::new(|| Uuid::new_v4().as_u128() & !0xFF);

/// In the order of [`Gobo`].
const ALL: [Gobo; 20] = [
    Gobo::SharpCircle,
    Gobo::SoftCircle,
    Gobo::Window,
    Gobo::WindowBlinds,
    Gobo::SixteenPanes,
    Gobo::GeorgianWindow,
    Gobo::DappledLeaves,
    Gobo::BareBranches,
    Gobo::Clouds,
    Gobo::WaterRipples,
    Gobo::Flames,
    Gobo::Bark,
    Gobo::Dots,
    Gobo::Grain,
    Gobo::ArtDeco,
    Gobo::MoroccanTiles,
    Gobo::Honeycomb,
    Gobo::Star,
    Gobo::BeautyDish,
    Gobo::StripLight,
];

/// The gobo whose texture is `id`.
pub fn find(id: &Uuid) -> Option<Gobo> {
    let index = id.as_u128().checked_sub(*FIRST)?;
    ALL.get(usize::try_from(index).ok()?).copied()
}

/// The pixels (RGBA) and the size of the gobo whose texture is `id`.
pub fn picture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    let gobo = find(id)?;
    match image::load_from_memory_with_format(gobo.file(), image::ImageFormat::Png) {
        Ok(image) => {
            let image = image.into_rgba8();
            let (width, height) = image.dimensions();
            Some((image.into_raw(), width, height))
        }
        Err(error) => {
            log::warn!("gobo {gobo:?}: not read ({error})");
            None
        }
    }
}

impl Gobo {
    pub fn asset(self) -> Uuid {
        Uuid::from_u128(*FIRST + self as u128)
    }

    pub fn name(self) -> &'static str {
        match self {
            Gobo::SharpCircle => aurora_i18n::tr!("gobo-sharp-circle"),
            Gobo::SoftCircle => aurora_i18n::tr!("gobo-soft-circle"),
            Gobo::Window => aurora_i18n::tr!("gobo-window"),
            Gobo::WindowBlinds => aurora_i18n::tr!("gobo-window-blinds"),
            Gobo::SixteenPanes => aurora_i18n::tr!("gobo-sixteen-panes"),
            Gobo::GeorgianWindow => aurora_i18n::tr!("gobo-georgian-window"),
            Gobo::DappledLeaves => aurora_i18n::tr!("gobo-dappled-leaves"),
            Gobo::BareBranches => aurora_i18n::tr!("gobo-bare-branches"),
            Gobo::Clouds => aurora_i18n::tr!("gobo-clouds"),
            Gobo::WaterRipples => aurora_i18n::tr!("gobo-water-ripples"),
            Gobo::Flames => aurora_i18n::tr!("gobo-flames"),
            Gobo::Bark => aurora_i18n::tr!("gobo-bark"),
            Gobo::Dots => aurora_i18n::tr!("gobo-dots"),
            Gobo::Grain => aurora_i18n::tr!("gobo-grain"),
            Gobo::ArtDeco => aurora_i18n::tr!("gobo-art-deco"),
            Gobo::MoroccanTiles => aurora_i18n::tr!("gobo-moroccan-tiles"),
            Gobo::Honeycomb => aurora_i18n::tr!("gobo-honeycomb"),
            Gobo::Star => aurora_i18n::tr!("gobo-star"),
            Gobo::BeautyDish => aurora_i18n::tr!("gobo-beauty-dish"),
            Gobo::StripLight => aurora_i18n::tr!("gobo-strip-light"),
        }
    }

    fn file(self) -> &'static [u8] {
        match self {
            Gobo::SharpCircle => include_bytes!("../../../../assets/gobos/kissmy-spicoli/sharp-circle.png"),
            Gobo::SoftCircle => include_bytes!("../../../../assets/gobos/kissmy-spicoli/soft-circle.png"),
            Gobo::Window => include_bytes!("../../../../assets/gobos/kissmy-spicoli/window.png"),
            Gobo::WindowBlinds => include_bytes!("../../../../assets/gobos/sable-sunset/window-blinds.png"),
            Gobo::SixteenPanes => include_bytes!("../../../../assets/gobos/sable-sunset/sixteen-panes.png"),
            Gobo::GeorgianWindow => include_bytes!("../../../../assets/gobos/sable-sunset/georgian-window.png"),
            Gobo::DappledLeaves => include_bytes!("../../../../assets/gobos/sable-sunset/dappled-leaves.png"),
            Gobo::BareBranches => include_bytes!("../../../../assets/gobos/sable-sunset/bare-branches.png"),
            Gobo::Clouds => include_bytes!("../../../../assets/gobos/sable-sunset/clouds.png"),
            Gobo::WaterRipples => include_bytes!("../../../../assets/gobos/sable-sunset/water-ripples.png"),
            Gobo::Flames => include_bytes!("../../../../assets/gobos/sable-sunset/flames.png"),
            Gobo::Bark => include_bytes!("../../../../assets/gobos/sable-sunset/bark.png"),
            Gobo::Dots => include_bytes!("../../../../assets/gobos/sable-sunset/dots.png"),
            Gobo::Grain => include_bytes!("../../../../assets/gobos/sable-sunset/grain.png"),
            Gobo::ArtDeco => include_bytes!("../../../../assets/gobos/sable-sunset/art-deco.png"),
            Gobo::MoroccanTiles => include_bytes!("../../../../assets/gobos/sable-sunset/moroccan-tiles.png"),
            Gobo::Honeycomb => include_bytes!("../../../../assets/gobos/sable-sunset/honeycomb.png"),
            Gobo::Star => include_bytes!("../../../../assets/gobos/sable-sunset/star.png"),
            Gobo::BeautyDish => include_bytes!("../../../../assets/gobos/sable-sunset/beauty-dish.png"),
            Gobo::StripLight => include_bytes!("../../../../assets/gobos/sable-sunset/strip-light.png"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_gobo_is_in_one_set_and_found_by_its_texture() {
        let listed: Vec<Gobo> = SETS.iter().flat_map(|set| set.gobos).copied().collect();
        assert_eq!(listed.len(), ALL.len());
        for gobo in ALL {
            assert_eq!(listed.iter().filter(|g| **g == gobo).count(), 1, "{gobo:?}");
            assert_eq!(find(&gobo.asset()), Some(gobo));
        }
        for other in [
            Uuid::nil(),
            Uuid::max(),
            Uuid::from_u128(*FIRST + ALL.len() as u128),
            Uuid::from_u128(*FIRST - 1),
        ] {
            assert_eq!(find(&other), None);
            assert!(picture(&other).is_none());
        }
    }

    /// Nobody in the world can name a gobo: an object whose face, or whose
    /// light, had an id known beforehand would show a picture to the users of
    /// this viewer alone, from video memory that only the studio lights keep.
    #[test]
    fn an_id_known_beforehand_is_no_gobo() {
        // (the ids of the first version, the same for everyone)
        for index in 0..ALL.len() as u128 {
            let known = Uuid::from_u128(0xA0B0_605A_0000_4000_8000_0000_0000_0000 + index);
            assert_eq!(find(&known), None);
            assert!(picture(&known).is_none());
        }
    }

    /// A projector lights the square of its frustum: a picture that is not
    /// square is stretched over it, and one that is not dark at its border
    /// ends in a straight line.
    #[test]
    fn every_gobo_is_a_square_dark_at_its_border() {
        for gobo in ALL {
            let (pixels, w, h) = picture(&gobo.asset()).expect("read");
            assert_eq!(w, h, "{gobo:?}");
            assert!(w.is_power_of_two() && w >= 512, "{gobo:?}: {w}");
            let at = |x: u32, y: u32| &pixels[((y * w + x) * 4) as usize..][..4];
            for i in 0..w {
                for (x, y) in [(i, 0), (i, h - 1), (0, i), (w - 1, i)] {
                    let [r, g, b, a] = *at(x, y) else { unreachable!() };
                    assert!(r.max(g).max(b) <= 4 && a == 255, "{gobo:?} at {x},{y}: {r} {g} {b} {a}");
                }
            }
            let brightest = pixels.iter().step_by(4).max();
            assert!(brightest.is_some_and(|v| *v > 100), "{gobo:?}: light goes through");
        }
    }

    /// The panes of the window are about as wide as they are tall.
    #[test]
    fn the_window_keeps_its_proportions() {
        let (pixels, w, h) = picture(&Gobo::Window.asset()).expect("read");
        let light = |x: u32, y: u32| pixels[((y * w + x) * 4) as usize] > 127;
        let run = |cells: Vec<bool>| cells.into_iter().skip_while(|on| !on).take_while(|on| *on).count() as f32;
        let across = run((0..w).map(|x| light(x, 130)).collect());
        let down = run((0..h).map(|y| light(w / 2 - 100, y)).collect());
        assert!((across / down - 1.0).abs() < 0.1, "{across} x {down}");
    }

    /// The camera presets written before must still be read.
    #[test]
    fn the_names_that_presets_keep_do_not_change() {
        let names: Vec<String> = ALL.iter().map(|g| serde_json::to_string(g).unwrap()).collect();
        let kept = [
            "SharpCircle",
            "SoftCircle",
            "Window",
            "WindowBlinds",
            "SixteenPanes",
            "GeorgianWindow",
            "DappledLeaves",
            "BareBranches",
            "Clouds",
            "WaterRipples",
            "Flames",
            "Bark",
            "Dots",
            "Grain",
            "ArtDeco",
            "MoroccanTiles",
            "Honeycomb",
            "Star",
            "BeautyDish",
            "StripLight",
        ];
        assert_eq!(names, kept.map(|name| format!("\"{name}\"")));
    }
}
