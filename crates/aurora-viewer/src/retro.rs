//! The retro style, Aurora's own: the 3D view drawn as a late 1990s console
//! would, in large pixels of few colours laid in an ordered pattern, its
//! shapes trembling as the view moves and its textures bending with the
//! angle (`aurora_render::looks::LookOp::Retro`). A choice of style, off by
//! default: off, the frame is drawn as it is without this module.
//!
//! It is drawn like one more look, over the filters of whatever picture the
//! frame shows: the 3D view, the photo window's or the Director's picture,
//! a photo, a film. The world filters are kept out of the photos
//! (`snapshot::looks::world_stack`); this has a switch of its own because it
//! shows there too. The HUDs, the names and the interface are drawn after
//! the looks and stay sharp.
//!
//! A 360° snapshot does not take it: like the other looks that depend on a
//! pixel's place, it would leave seams between the faces
//! (`LookOp::is_pointwise`). Nor does a VR headset: its two eyes would
//! tremble apart (`PhotoLook::without_retro`).

use crate::snapshot::looks::Placement;
use aurora_render::looks::{LookLayer, LookOp, PhotoLook};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::{Arc, OnceLock};

/// Rows of pixels the setting offers.
pub const LINES: RangeInclusive<u32> = 120..=480;
/// How far the shapes may tremble, in the style's pixels.
pub const WOBBLE: RangeInclusive<f32> = 0.0..=4.0;
/// Levels of red, green and blue the setting offers (256: all of them).
pub const LEVELS: [u32; 6] = [4, 8, 16, 32, 64, 256];

/// Preferences › Just for fun › Retro style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Off by default.
    pub on: bool,
    /// About how many rows of pixels the picture is made of (each pixel is
    /// a whole number of the screen's).
    pub lines: u32,
    /// Levels of each of red, green and blue (32: the 15-bit colour of
    /// those consoles).
    pub levels: u32,
    /// The levels between two of them drawn as a pattern of both.
    pub dither: bool,
    /// The grid the shapes' vertices snap to, in the style's pixels (1: as
    /// those consoles did; 0: none).
    pub wobble: f32,
    /// How far the textures lose their perspective, in percent (100: as on
    /// the consoles that had none; 0: not at all).
    pub warp: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: false,
            lines: 240,
            levels: 32,
            dither: true,
            wobble: 1.0,
            warp: 40,
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        self.lines = self.lines.clamp(*LINES.start(), *LINES.end());
        // the closest the list offers, so that it shows the one in use
        let wanted = self.levels;
        self.levels = LEVELS.into_iter().min_by_key(|l| l.abs_diff(wanted)).unwrap_or(32);
        self.wobble = if self.wobble.is_finite() {
            self.wobble.clamp(*WOBBLE.start(), *WOBBLE.end())
        } else {
            Settings::default().wobble
        };
        self.warp = self.warp.min(100);
    }

    fn op(&self) -> Option<LookOp> {
        self.on.then_some(LookOp::Retro {
            lines: self.lines as f32,
            levels: self.levels as f32,
            dither: self.dither,
            wobble: self.wobble,
            warp: self.warp as f32 / 100.0,
        })
    }
}

/// `AURORA_RETRO=<lines>[:<levels>][:plain][:wobble=<pixels>][:warp=<%>]`:
/// the retro style with those values for this launch, whatever the setting
/// says (`0`: none); unset, the setting.
fn forced() -> Option<&'static Settings> {
    static FORCED: OnceLock<Option<Settings>> = OnceLock::new();
    FORCED
        .get_or_init(|| {
            let v = std::env::var("AURORA_RETRO").ok()?;
            let asked = parse_forced(&v);
            if asked.is_none() {
                log::warn!("AURORA_RETRO={v}: not read, the setting is used");
            }
            asked
        })
        .as_ref()
}

fn parse_forced(v: &str) -> Option<Settings> {
    let mut parts = v.trim().split(':');
    let lines: u32 = parts.next()?.parse().ok()?;
    let mut s = Settings {
        on: lines > 0,
        lines,
        ..Default::default()
    };
    for part in parts {
        match part.split_once('=') {
            Some(("wobble", v)) => s.wobble = v.parse().ok()?,
            Some(("warp", v)) => s.warp = v.parse().ok()?,
            Some(_) => return None,
            None if part == "plain" => s.dither = false,
            None => s.levels = part.parse().ok()?,
        }
    }
    s.sanitize();
    Some(s)
}

/// The style the frame draws with: the setting's, or the launch's.
pub fn drawn(s: &Settings) -> Option<LookOp> {
    forced().unwrap_or(s).op()
}

/// `look` with the style over it; without a look, the style alone on the
/// picture at `place`. `hold`: a photo's tile (`PhotoLook::hold`).
pub fn over(look: Option<PhotoLook>, style: Option<LookOp>, place: Placement, hold: bool) -> Option<PhotoLook> {
    let Some(op) = style else {
        return look;
    };
    let mut look = look.unwrap_or(PhotoLook {
        layers: Vec::new(),
        compare: None,
        image: [place.origin[0], place.origin[1], place.photo.0 as f32, place.photo.1 as f32],
        scale: place.scale,
        hold,
        focus: None,
    });
    look.layers.push(LookLayer {
        ops: Arc::from([op]),
        intensity: 1.0,
        lut: None,
    });
    Some(look)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Placement = Placement {
        origin: [-64.0, 12.0],
        photo: (1920, 1080),
        scale: 0.5,
    };

    #[test]
    fn off_by_default_and_then_the_frame_keeps_its_look() {
        assert_eq!(Settings::default().op(), None);
        assert_eq!(over(None, None, PLACE, false), None);
        let look = over(None, Some(LookOp::Sepia), PLACE, true).expect("a look");
        assert_eq!(over(Some(look.clone()), None, PLACE, false), Some(look));
    }

    #[test]
    fn alone_it_covers_the_picture_and_over_filters_it_comes_last() {
        let style = Settings {
            on: true,
            ..Default::default()
        }
        .op();
        let alone = over(None, style, PLACE, true).expect("a look");
        assert_eq!((alone.image, alone.scale, alone.hold), ([-64.0, 12.0, 1920.0, 1080.0], 0.5, true));
        assert_eq!(alone.layers.len(), 1);
        let mut filtered = over(None, Some(LookOp::Sepia), PLACE, false).expect("a look");
        filtered.compare = Some(0.4);
        let both = over(Some(filtered), style, PLACE, false).expect("a look");
        assert_eq!(both.compare, Some(0.4), "the filters' own frame is kept");
        assert_eq!(*both.layers[0].ops, [LookOp::Sepia]);
        assert_eq!(
            *both.layers[1].ops,
            [LookOp::Retro {
                lines: 240.0,
                levels: 32.0,
                dither: true,
                wobble: 1.0,
                warp: 0.4,
            }]
        );
        assert_eq!(both.layers[1].intensity, 1.0);
    }

    #[test]
    fn an_edited_file_comes_back_within_what_the_page_offers() {
        let read = |json: &str| {
            let mut s: Settings = serde_json::from_str(json).expect("reads");
            s.sanitize();
            (s.on, s.lines, s.levels, s.dither)
        };
        assert_eq!(read("{}"), (false, 240, 32, true));
        assert_eq!(read(r#"{"on":true,"lines":0,"levels":0,"dither":false}"#), (true, 120, 4, false));
        assert_eq!(read(r#"{"lines":9000,"levels":9000}"#), (false, 480, 256, true));
        assert_eq!(read(r#"{"levels":30}"#).2, 32);
        let shapes = |wobble, warp| {
            let mut s = Settings {
                wobble,
                warp,
                ..Default::default()
            };
            s.sanitize();
            (s.wobble, s.warp)
        };
        assert_eq!(shapes(2.5, 100), (2.5, 100));
        assert_eq!(shapes(-1.0, 101), (0.0, 100));
        assert_eq!(shapes(f32::INFINITY, 0), (1.0, 0));
    }

    #[test]
    fn a_launch_can_ask_for_it() {
        let asked = |v: &str| parse_forced(v).map(|s| (s.on, s.lines, s.levels, s.dither));
        assert_eq!(asked("240"), Some((true, 240, 32, true)));
        assert_eq!(asked(" 160:8:plain "), Some((true, 160, 8, false)));
        assert_eq!(asked("200:plain"), Some((true, 200, 32, false)));
        assert_eq!(asked("0").map(|s| s.0), Some(false), "none, whatever the setting says");
        assert_eq!(asked("lots"), None);
        assert_eq!(asked("240:many"), None);
        let shapes = |v: &str| parse_forced(v).map(|s| (s.levels, s.wobble, s.warp));
        assert_eq!(shapes("240"), Some((32, 1.0, 40)));
        assert_eq!(shapes("240:16:wobble=2.5:warp=100"), Some((16, 2.5, 100)));
        assert_eq!(shapes("240:wobble=0:warp=0"), Some((32, 0.0, 0)));
        assert_eq!(shapes("240:warp=lots"), None);
        assert_eq!(shapes("240:tilt=3"), None);
    }
}
