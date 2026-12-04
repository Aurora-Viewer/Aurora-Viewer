//! Vulpex's display face: Roboto Condensed ExtraBold, for the large condensed
//! capitals of the login stage (`login_stage.rs`), as on the KRS viewer's login
//! screen. It sits in a family of its own, followed by the semi-bold family's
//! faces for the glyphs it lacks (Japanese, symbols), so no other text changes.

use std::sync::Arc;

static ROBOTO_CONDENSED_EXTRABOLD_TTF: &[u8] = include_bytes!("../../assets/fonts/RobotoCondensed-ExtraBold.ttf");

/// Name of the display family and of its face.
const DISPLAY: &str = "vulpex-display";

fn family() -> egui::FontFamily {
    egui::FontFamily::Name(DISPLAY.into())
}

/// Whether `family` is the display family, which takes the semi-bold faces
/// as its fallback (the font tests of `ui::fonts`).
#[cfg(test)]
pub(crate) fn is_display(family: &egui::FontFamily) -> bool {
    *family == self::family()
}

/// Adds the display family to the viewer's fonts, once the semi-bold family
/// is complete (`ui::fonts::definitions_for`).
pub(crate) fn install(defs: &mut egui::FontDefinitions, semibold: &egui::FontFamily) {
    defs.font_data.insert(
        DISPLAY.into(),
        Arc::new(egui::FontData::from_static(ROBOTO_CONDENSED_EXTRABOLD_TTF)),
    );
    let mut faces = defs.families.get(semibold).cloned().unwrap_or_default();
    faces.insert(0, DISPLAY.into());
    defs.families.insert(family(), faces);
}

/// A display text of `size` points. A context without the viewer's fonts
/// (tests) gets the semi-bold family, which itself falls back to the
/// proportional one there.
pub(crate) fn display(ctx: &egui::Context, size: f32) -> egui::FontId {
    let known = ctx.fonts(|f| f.definitions().families.contains_key(&family()));
    let family = if known { family() } else { crate::ui::fonts::semibold(ctx) };
    egui::FontId::new(size, family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_family_falls_back_to_the_semibold_faces() {
        let mut defs = egui::FontDefinitions::default();
        let semibold = egui::FontFamily::Name("semibold".into());
        defs.families.insert(semibold.clone(), vec!["a".into(), "b".into()]);
        install(&mut defs, &semibold);
        assert_eq!(defs.families[&family()], [DISPLAY.to_owned(), "a".to_owned(), "b".to_owned()]);
        assert!(ttf_parser::Face::parse(ROBOTO_CONDENSED_EXTRABOLD_TTF, 0).is_ok());
    }
}
