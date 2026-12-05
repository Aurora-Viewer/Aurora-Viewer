//! Vulpex's default skin colours: Aurora's theme (`crate::theme::Theme`)
//! recoloured in the brand palette (`vulpex_brand::colors`), following the
//! brand guide and the wide login stage (`login_stage.rs`):
//!
//! - Graphite for the application chrome: the bars are Graphite, and the
//!   panels, fields and raised faces are neutral tones of it, one step
//!   lighter or darker each, so the surfaces keep Aurora's hierarchy
//!   (field < bar < panel < raised);
//! - Chalk for the text, and greys of Chalk for the secondary text, about
//!   as readable on the panels as Aurora's (6:1 and 3.5:1);
//! - Copper for the active control (the accent), Apricot for its light
//!   shades;
//! - Graphite text on a filled Copper face: Chalk or white on Copper reads
//!   about 2.5:1, Graphite about 7:1 (WCAG AA asks 4.5:1).
//!
//! Danger (Quit, Delete, errors) stays a red, so it still reads as a
//! warning beside the Copper accent, but an ember red of the Copper family
//! instead of Aurora's pink salmon, with Graphite text on its buttons. The
//! other status colours (success, warn, amber, rose) keep Aurora's values.
//!
//! A `theme.json` of a skin still overrides any of these, and the
//! high-contrast and colour-blind palettes are applied on top as before.

use crate::theme::Theme;
use vulpex_brand::colors::{APRICOT, CHALK, COPPER, GRAPHITE};

/// Aurora's default theme in Vulpex's colours (`Theme::default`).
pub(crate) fn brand(aurora: Theme) -> Theme {
    Theme {
        violet: COPPER.into(),
        violet_light: APRICOT.into(),
        violet_pale: APRICOT.into(),
        indigo: GRAPHITE.into(),
        indigo_light: APRICOT.into(),
        teal: COPPER.into(),
        navy: GRAPHITE.into(),
        ink: CHALK.into(),
        on_accent: GRAPHITE.into(),
        bar: GRAPHITE.into(),
        // neutral steps of Graphite around the bars (Aurora: #181B23,
        // #252830, #363B47, a blue grey)
        field: "#131518".into(),
        panel: "#22252A".into(),
        raised: "#33373D".into(),
        // Chalk dimmed, for the secondary text (Aurora: #9AA6C6, #6F7BA0)
        muted: "#A8A39C".into(),
        muted_dim: "#7E7973".into(),
        // ember red (Aurora: #F87171, #A85252)
        danger: "#EF5B45".into(),
        danger_dim: "#A8473A".into(),
        ..aurora
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::{Theme, hex};
    use egui::Color32;

    fn luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn the_default_theme_wears_the_brand_colours() {
        let p = Theme::default().skin_palette();
        assert_eq!(p.violet, hex(vulpex_brand::colors::COPPER));
        assert_eq!(p.ink, hex(vulpex_brand::colors::CHALK));
        assert_eq!(p.on_accent, hex(vulpex_brand::colors::GRAPHITE));
        assert_eq!(p.bar, hex(vulpex_brand::colors::GRAPHITE));
    }

    #[test]
    fn text_reads_on_the_accent_and_the_panels() {
        let p = Theme::default().skin_palette();
        assert!(contrast(p.on_accent, p.violet) >= 4.5, "text on a Copper face");
        assert!(contrast(p.ink, p.panel) >= 4.5, "text on a panel");
        assert!(contrast(p.ink, p.indigo) >= 4.5, "text on a pressed button");
        assert!(contrast(p.teal, p.panel) >= 4.5, "links on a panel");
        assert!(contrast(p.muted, p.panel) >= 4.5, "secondary text on a panel");
        assert!(contrast(p.ink, p.raised) >= 4.5, "text on a button");
        assert!(contrast(p.ink, p.field) >= 4.5, "text in a field");
        // a danger button (Quit) writes `navy` on `danger`
        assert!(contrast(p.navy, p.danger) >= 4.5, "text on a danger button");
        assert!(contrast(p.danger, p.panel) >= 4.5, "an error on a panel");
    }
}
