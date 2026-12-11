//! The pictures of the parcel wall, which `layout.rs` places: white, their
//! shape in the alpha, colored by the piece that shows them. They are
//! drawn here by code, on a thread.
//!
//! The shared ones are 256 pixels square, with all their levels, as most
//! small textures of the grid are: they take layers of a page the texture
//! table already has. Each ends clear at its four edges: the sampler
//! repeats a picture past them.

use super::layout::{Art, GLOW_TALL, GLOW_UNDER, PLATEAU_MARGIN, RIBBON_TALL, RING_AT, Reason, bell};
use resvg::{tiny_skia, usvg};

/// A picture with its smaller levels: width, height and RGBA of each.
pub type Mips = Vec<(u32, u32, Vec<u8>)>;

/// The side of the shared pictures.
pub const SIZE: u32 = 256;
/// The shared pictures, in the order `shared` draws them.
pub const SHARED: [Art; 6] = [Art::Bubble, Art::Line, Art::Plateau, Art::Ring, Art::Node, Art::Glow];

/// The label's picture: the ribbon's height on its own, as wide as the
/// words need.
pub const LABEL_SIZE: (u32, u32) = (1024, 256);
/// The label, in metres on the wall: the letters' size, the icon's, the
/// room at both ends and where the words start.
const FONT: f32 = 0.25;
const ICON: f32 = 0.38;
const PAD: f32 = 0.06;
const WORDS_AT: f32 = PAD + ICON + 0.15;
/// Pixels kept clear at the right of the label's picture.
const LABEL_CLEAR: u32 = 16;

fn ramp(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The bubble's bell, brought down to nothing at its edge.
fn window(rho: f32) -> f32 {
    let edge = bell(1.0);
    ((bell(rho) - edge) / (1.0 - edge)).max(0.0)
}

/// Solid between `margin` and its opposite, the two sides `soft` wide.
fn band(x: f32, margin: f32, soft: f32) -> f32 {
    ramp(margin - soft, margin + soft, x) * (1.0 - ramp(1.0 - margin - soft, 1.0 - margin + soft, x))
}

/// How opaque a shared picture is at (s, t), both from 0 to 1.
pub fn opacity(art: Art, s: f32, t: f32) -> f32 {
    let (x, y) = ((2.0 * s - 1.0).abs(), (2.0 * t - 1.0).abs());
    match art {
        Art::Bubble => window(x.hypot(y)),
        // a stroke over the middle half
        Art::Line => band(s, 0.25, 0.06) * window(y),
        Art::Plateau => band(s, PLATEAU_MARGIN, 0.03) * (1.0 - ramp(0.35, 1.0, y)),
        Art::Ring => {
            let d = (x.hypot(y) - RING_AT) / 0.035;
            (-d * d).exp()
        }
        Art::Node => {
            let arm = |along: f32, across: f32| (1.0 - ramp(0.8, 0.92, along)) * (1.0 - ramp(0.16, 0.28, across));
            arm(x, y).max(arm(y, x))
        }
        Art::Glow => {
            // s climbs from under the ground: the light comes up at the
            // ground and thins out to the top
            let ground = GLOW_UNDER / (GLOW_UNDER + GLOW_TALL);
            let fall = ((1.0 - s) / (1.0 - ground)).clamp(0.0, 1.0);
            ramp(0.0, ground, s) * fall * fall * window(y)
        }
        Art::Label => 0.0,
    }
}

/// A shared picture's pixels.
pub fn picture(art: Art) -> Vec<u8> {
    let mut pixels = vec![255u8; (SIZE * SIZE * 4) as usize];
    for row in 0..SIZE {
        for column in 0..SIZE {
            let (s, t) = ((column as f32 + 0.5) / SIZE as f32, (row as f32 + 0.5) / SIZE as f32);
            pixels[((row * SIZE + column) * 4 + 3) as usize] = (opacity(art, s, t).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    pixels
}

/// The shared pictures with their levels (`SHARED`).
pub fn shared() -> Vec<Mips> {
    SHARED
        .iter()
        .map(|art| aurora_render::build_mips(SIZE, SIZE, picture(*art), 16))
        .collect()
}

/// The icon of each reason: the ones the interface already has for a
/// block, a group, a lock and a pass (Tabler; the filled ones where they
/// exist).
pub fn icon(reason: Reason) -> &'static [u8] {
    match reason {
        Reason::Banned => include_bytes!("../../../assets/icons/tabler/outline/ban.svg"),
        Reason::Group => include_bytes!("../../../assets/icons/tabler/outline/users-group.svg"),
        Reason::List => include_bytes!("../../../assets/icons/tabler/filled/lock.svg"),
        Reason::Pass => include_bytes!("../../../assets/icons/tabler/filled/ticket.svg"),
    }
}

/// The words of each reason, in the interface's language.
pub fn words(reason: Reason) -> &'static str {
    match reason {
        Reason::Banned => aurora_i18n::tr!("world-ban-wall-banned"),
        Reason::Group => aurora_i18n::tr!("world-ban-wall-group"),
        Reason::List => aurora_i18n::tr!("world-ban-wall-list"),
        Reason::Pass => aurora_i18n::tr!("world-ban-wall-pass"),
    }
}

/// The ribbon's label, drawn.
pub struct Label {
    pub mips: Mips,
    /// Its width on the wall, in metres.
    pub width: f32,
    /// The share of the picture it takes, from the top left corner.
    pub share: [f32; 2],
}

/// Draw the label of a reason: its icon, then its words. `None` for words
/// that draw nothing.
pub fn label(icon: &[u8], words: &str) -> Option<Label> {
    let (wide, tall) = LABEL_SIZE;
    // pixels per metre when the ribbon's height fills the picture's
    let full = tall as f32 / RIBBON_TALL;
    let font = FONT * full;
    let options = usvg::Options {
        fontdb: crate::director_titles::fonts(),
        font_family: "Inter".to_owned(),
        ..Default::default()
    };
    let source = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><text x=\"0\" y=\"0\" \
         font-family=\"Inter, Noto Sans, sans-serif\" font-weight=\"600\" font-size=\"{font:.1}\" fill=\"#ffffff\">{}</text></svg>",
        crate::director_titles::escape(words)
    );
    let text = usvg::Tree::from_str(&source, &options).ok()?;
    let bounds = text.root().abs_stroke_bounding_box();
    if !bounds.width().is_finite() || bounds.width() < 1.0 {
        return None;
    }
    let width = WORDS_AT + bounds.width() / full + PAD;
    // long words: the whole label smaller in its picture, not on the wall
    let scale = ((wide - LABEL_CLEAR) as f32 / (width * full)).min(1.0);
    let per_metre = full * scale;
    let mut pixmap = tiny_skia::Pixmap::new(wide, tall)?;
    let middle = 0.5 * RIBBON_TALL * per_metre;
    let icon = std::str::from_utf8(icon).ok()?.replace("currentColor", "#ffffff");
    let icon = usvg::Tree::from_data(icon.as_bytes(), &usvg::Options::default()).ok()?;
    // (Tabler's icons are drawn on 24 units)
    let size = ICON * per_metre;
    resvg::render(
        &icon,
        tiny_skia::Transform::from_scale(size / 24.0, size / 24.0).post_translate(PAD * per_metre, middle - 0.5 * size),
        &mut pixmap.as_mut(),
    );
    // the baseline that centres capitals, kana and kanji on the ribbon
    let baseline = middle + 0.36 * font * scale;
    resvg::render(
        &text,
        tiny_skia::Transform::from_scale(scale, scale).post_translate(WORDS_AT * per_metre - bounds.x() * scale, baseline),
        &mut pixmap.as_mut(),
    );
    // white, the drawing's coverage in the alpha
    let pixels = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| [255, 255, 255, px[3]])
        .collect();
    Some(Label {
        mips: aurora_render::build_mips(wide, tall, pixels, 16),
        width,
        share: [width * per_metre / wide as f32, RIBBON_TALL * per_metre / tall as f32],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_pictures_end_clear_at_their_edges() {
        for art in SHARED {
            let pixels = picture(art);
            assert_eq!(pixels.len(), (SIZE * SIZE * 4) as usize);
            let alpha = |column: u32, row: u32| pixels[((row * SIZE + column) * 4 + 3) as usize];
            for i in 0..SIZE {
                for (column, row) in [(i, 0), (i, SIZE - 1), (0, i), (SIZE - 1, i)] {
                    assert_eq!(alpha(column, row), 0, "{art:?} at {column}, {row}");
                }
            }
            // white everywhere: the levels blend no dark edge in
            assert!(pixels.as_chunks::<4>().0.iter().all(|px| px[..3] == [255, 255, 255]));
            // and it shows something
            assert!(pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 200), "{art:?}");
        }
    }

    #[test]
    fn the_strokes_keep_the_share_of_their_quad_the_layout_counts_on() {
        // a line: the middle half, along its bright middle
        assert!(opacity(Art::Line, 0.5, 0.5) > 0.99);
        assert!(opacity(Art::Line, 0.15, 0.5) < 0.01);
        assert!((opacity(Art::Line, 0.25, 0.5) - 0.5).abs() < 0.02);
        // the ribbon: all but a sixteenth at each side
        assert!(opacity(Art::Plateau, 0.5, 0.5) > 0.99);
        assert!((opacity(Art::Plateau, PLATEAU_MARGIN, 0.5) - 0.5).abs() < 0.02);
        // the bubble and a line fade alike along their length
        for t in [0.5, 0.6, 0.8, 0.95] {
            assert!((opacity(Art::Bubble, 0.5, t) - opacity(Art::Line, 0.5, t)).abs() < 1e-6);
        }
        // the ring is where the layout sizes it
        assert!(opacity(Art::Ring, 0.5 + 0.5 * RING_AT, 0.5) > 0.99);
        // the glow is brightest at the ground
        let ground = GLOW_UNDER / (GLOW_UNDER + GLOW_TALL);
        assert!(opacity(Art::Glow, ground, 0.5) > opacity(Art::Glow, 0.5, 0.5));
        assert!(opacity(Art::Glow, ground, 0.5) > 0.99);
    }

    #[test]
    fn every_reason_has_its_label() {
        for reason in [Reason::Banned, Reason::Group, Reason::List, Reason::Pass] {
            let drawn = label(icon(reason), "Access denied").expect("a label");
            let (wide, tall, pixels) = &drawn.mips[0];
            assert_eq!((*wide, *tall), LABEL_SIZE);
            assert!(drawn.width > WORDS_AT + 0.5 && drawn.width < 4.0, "{}", drawn.width);
            assert!(drawn.share.iter().all(|s| *s > 0.1 && *s <= 1.0));
            // the icon at its left, and letters after it
            let covered = |from: f32, to: f32| {
                let per_metre = drawn.share[0] * *wide as f32 / drawn.width;
                let (a, b) = ((from * per_metre) as u32, (to * per_metre) as u32);
                (0..*tall).any(|row| (a..b).any(|column| pixels[((row * wide + column) * 4 + 3) as usize] > 128))
            };
            assert!(covered(PAD, PAD + ICON), "{reason:?}: no icon");
            assert!(covered(WORDS_AT, drawn.width - PAD), "{reason:?}: no words");
            // nothing in the room kept clear at the right
            assert!(!covered(drawn.width + 0.01, drawn.width + 0.03));
        }
        // words too long for the picture are drawn smaller, whole
        let long = label(icon(Reason::Group), &"Group members only ".repeat(4)).expect("a label");
        assert!(long.share[0] <= 1.0 && long.share[1] < 0.5);
        assert!(label(icon(Reason::Banned), "").is_none());
    }
}
