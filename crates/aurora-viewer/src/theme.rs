// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/lllineeditor.cpp, llui/lllineeditor.h, newview/llmaniptranslate.cpp,
//   newview/llmaniptranslate.h, llui/lltextbox.cpp, llui/lltextbox.h,
//   llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerwindow.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Armin Weatherwax (from the Kokua viewer, the god mode
//     colour on every grid but Second Life's beta grid) imported by Arrehn
//     Oberlander, and Tankmaster Finesmith (FS:TM, the same check in the
//     function's 2013 version)
//   [Firestorm] newview/skins/default/colors.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Customisable egui theme. Defaults follow the Aurora brand palette
//! (subtle glass, violet/indigo accents on navy). Users can override any color in
//! `theme.json` in the config directory.

use egui::{Color32, CornerRadius, Stroke, Visuals};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub violet: String,
    pub indigo: String,
    pub teal: String,
    pub navy: String,
    pub panel: String,
    pub bar: String,
    pub field: String,
    pub raised: String,
    pub violet_light: String,
    pub violet_pale: String,
    pub ink: String,
    pub muted: String,
    pub muted_dim: String,
    pub amber: String,
    pub rose: String,
    pub danger: String,
    pub success: String,
    pub warn: String,
    pub danger_dim: String,
    pub indigo_light: String,
    pub on_accent: String,
    pub panel_alpha: u8,
    pub button_radius: u8,
    pub window_radius: u8,
    pub font_scale: f32,
}

impl Default for Theme {
    /// Brand colors from `scripts/aurora/brand.psd1`; window surfaces follow
    /// the shared hierarchy documented in `docs/BRANDING.md`.
    fn default() -> Self {
        Theme {
            violet: "#8B5CF6".into(),
            indigo: "#4F46E5".into(),
            teal: "#5EEAD4".into(),
            navy: "#070B1F".into(),
            panel: "#252830".into(),
            bar: "#1B1E26".into(),
            field: "#181B23".into(),
            raised: "#363B47".into(),
            violet_light: "#A78BFA".into(),
            violet_pale: "#C4B5FD".into(),
            ink: "#E8EDFB".into(),
            muted: "#9AA6C6".into(),
            muted_dim: "#6F7BA0".into(),
            amber: "#FCD34D".into(),
            rose: "#F472B6".into(),
            danger: "#F87171".into(),
            success: "#4ADE80".into(),
            warn: "#FB923C".into(),
            danger_dim: "#A85252".into(),
            indigo_light: "#818CF8".into(),
            on_accent: "#FFFFFF".into(),
            panel_alpha: 230,
            button_radius: 5,
            window_radius: 3,
            font_scale: 1.0,
        }
    }
}

pub fn hex(s: &str) -> Color32 {
    let t = s.trim().trim_start_matches('#');
    let p = |i: usize| t.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(255);
    if t.len() >= 8 {
        Color32::from_rgba_unmultiplied(p(0), p(2), p(4), p(6))
    } else {
        Color32::from_rgb(p(0), p(2), p(4))
    }
}

/// Resolved colors for direct use in UI code.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub violet: Color32,
    pub indigo: Color32,
    pub teal: Color32,
    pub navy: Color32,
    pub panel: Color32,
    pub bar: Color32,
    pub field: Color32,
    pub raised: Color32,
    pub violet_light: Color32,
    pub violet_pale: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub muted_dim: Color32,
    pub amber: Color32,
    pub rose: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger_dim: Color32,
    pub indigo_light: Color32,
    /// The Z axis of the build tools: the skin's light indigo, which the
    /// interface accent does not recolour (X and Y are `danger`, `success`).
    /// The Legacy Viewer keeps red, green and blue whatever the skin
    /// (LLManipTranslate::renderArrow, indra/newview/llmaniptranslate.cpp).
    pub axis_z: Color32,
    /// The skin's accent and navy where they carry a meaning (`Marks`).
    pub marks: Marks,
    /// Text and icons on a face filled with the accent (primary button,
    /// selected tool, checked box): `ink` belongs to the panels, and a skin
    /// may give them a dark one.
    pub on_accent: Color32,
    pub panel_alpha: u8,
    /// The high contrast palette of Preferences › Accessibility
    /// (`crate::high_contrast`): buttons, fields, windows, islands and
    /// dividers then get a light border (`muted_dim`), which the usual look
    /// leaves out.
    pub high_contrast: bool,
    /// The region gives us a god level (Request Admin Status): the top bar
    /// changes colour (`top_bar`). Set for the frame's interface, from
    /// `World::god_level`.
    pub god: GodBar,
}

/// The top bar's part of a palette (`Palette::top_bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GodBar {
    /// No god level: the bar's usual colour.
    #[default]
    Off,
    /// The top bar is drawn green.
    On,
    /// The palette is the green bar's own; what it replaced, in the order of
    /// `Palette::on_bar`, for the menus opened from the bar.
    Tinted([Color32; 11]),
}

/// How far the top bar's colour goes to `success` in god mode: enough to be
/// seen at once, with the bar's `muted` text still at 4.5:1 on it.
const GOD_TINT: f32 = 0.18;

/// The skin's violets and navy where they carry a meaning: a region's
/// rating, a legend, a beacon, a role. The interface accent and background
/// of the preferences (`crate::interface_colors`) leave them as the skin
/// writes them, so that they never take the colour of another meaning (a
/// red accent made the General badge Adult's red, #6124); the colour-blind
/// and high-contrast palettes still apply to them, as to `axis_z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marks {
    pub violet: Color32,
    pub violet_light: Color32,
    pub violet_pale: Color32,
    pub indigo_light: Color32,
    pub navy: Color32,
}

/// `c`, written on `was` until now, as readable on `ground`, up to the text's
/// minimum.
fn as_readable(c: Color32, was: Color32, ground: Color32) -> Color32 {
    let need = crate::interface_colors::contrast(c, was).min(crate::interface_colors::TEXT);
    crate::interface_colors::readable(c, ground, need)
}

impl Palette {
    /// The palette of the top bar: `bar` turns green in god mode, as
    /// Firestorm's menu bar does on every grid but Second Life's beta grid
    /// (LLViewerWindow::setMenuBackgroundColor, indra/newview/
    /// llviewerwindow.cpp, originally LGPL 2.1; MenuBarGodBgColor, the
    /// FrogGreen of colors.xml). The Second Life viewer and Alchemy keep that
    /// green for the main grid: elsewhere, OpenSim included, theirs is a slate
    /// grey (MenuNonProductionGodBgColor). Aurora has no menu bar: the whole
    /// top bar takes the green, in the skin's own colours, so that a dark, a
    /// light or a high contrast skin keeps its text readable. The beta grid's
    /// own tints are not followed.
    pub fn top_bar(&self) -> Self {
        // (what is drawn in the bar is handed this palette: tinted once)
        if self.god != GodBar::On {
            return *self;
        }
        let mut p = *self;
        let usual = p.on_bar().map(|c| *c);
        p.bar = self.bar.lerp_to_gamma(self.success, GOD_TINT);
        let ground = p.bar;
        // what is written on it reads as well as before, up to the text's
        // minimum: the interface's own colours can leave no margin
        for c in p.on_bar().into_iter().skip(1) {
            *c = as_readable(*c, self.bar, ground);
        }
        p.god = GodBar::Tinted(usual);
        p
    }

    /// The palette of the menus, panels and lists opened from the top bar:
    /// they keep the windows' colours, whatever the bar's.
    pub fn window(&self) -> Self {
        let mut p = *self;
        if let GodBar::Tinted(usual) = self.god {
            for (c, was) in p.on_bar().into_iter().zip(usual) {
                *c = was;
            }
            p.god = GodBar::On;
        }
        p
    }

    /// A colour of its own (the balance's, a link's) as the top bar writes
    /// it, by the rule of `top_bar`.
    pub fn written_on_bar(&self, c: Color32) -> Color32 {
        match self.god {
            GodBar::Tinted([usual, ..]) => as_readable(c, usual, self.bar),
            GodBar::Off | GodBar::On => c,
        }
    }

    /// What `top_bar` changes: the bar, then the text, the icons and the
    /// states drawn on it.
    fn on_bar(&mut self) -> [&mut Color32; 11] {
        [
            &mut self.bar,
            &mut self.ink,
            &mut self.muted,
            &mut self.muted_dim,
            &mut self.danger,
            &mut self.success,
            &mut self.warn,
            &mut self.amber,
            &mut self.rose,
            &mut self.teal,
            &mut self.violet_light,
        ]
    }

    /// The brand gradient in the world (docs/BRANDING.md: gradients are for
    /// brand elements), from its bright end to its deep one: teal, light
    /// indigo, violet, the colors of the aurora of the login screen. The
    /// rez effect runs along it (scene/rez.rs).
    pub fn aurora_gradient(&self) -> [Color32; 3] {
        [self.teal, self.indigo_light, self.violet]
    }

    /// A northern light, from the green of its foot to the violet of its
    /// top: the Aurora team's marks (`world::staff`) run along it.
    pub fn borealis(&self) -> [Color32; 4] {
        [self.success, self.teal, self.indigo_light, self.violet]
    }

    /// The color `t` along `borealis` (0 the green foot, 1 the violet top).
    pub fn borealis_at(&self, t: f32) -> Color32 {
        let stops = self.borealis();
        let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let i = (x as usize).min(stops.len() - 2);
        stops[i].lerp_to_gamma(stops[i + 1], x - i as f32)
    }
}

impl Theme {
    /// The colors, those of the high contrast palette instead of the skin's
    /// when it is chosen (`crate::high_contrast`), else the skin's with the
    /// interface colours of the preferences (`crate::interface_colors`),
    /// adapted to the colour blindness chosen in the preferences
    /// (`crate::colorblind`).
    pub fn palette(&self) -> Palette {
        self.palette_for(crate::colorblind::current())
    }

    pub fn palette_for(&self, vision: crate::colorblind::Vision) -> Palette {
        let mut base = if crate::high_contrast::current() {
            crate::high_contrast::palette()
        } else {
            crate::interface_colors::apply(self.skin_palette(), &crate::interface_colors::current())
        };
        // Disable glass (Preferences › Accessibility): keep the skin's
        // colours, drop the frosted pass, the world never shows through.
        if crate::disable_glass::current() {
            base.panel_alpha = 255;
        }
        crate::colorblind::palette(base, vision)
    }

    /// The colors as the skin writes them.
    pub fn skin_palette(&self) -> Palette {
        Palette {
            violet: hex(&self.violet),
            indigo: hex(&self.indigo),
            teal: hex(&self.teal),
            navy: hex(&self.navy),
            panel: hex(&self.panel),
            bar: hex(&self.bar),
            field: hex(&self.field),
            raised: hex(&self.raised),
            violet_light: hex(&self.violet_light),
            violet_pale: hex(&self.violet_pale),
            ink: hex(&self.ink),
            muted: hex(&self.muted),
            muted_dim: hex(&self.muted_dim),
            amber: hex(&self.amber),
            rose: hex(&self.rose),
            danger: hex(&self.danger),
            success: hex(&self.success),
            warn: hex(&self.warn),
            danger_dim: hex(&self.danger_dim),
            indigo_light: hex(&self.indigo_light),
            axis_z: hex(&self.indigo_light),
            marks: Marks {
                violet: hex(&self.violet),
                violet_light: hex(&self.violet_light),
                violet_pale: hex(&self.violet_pale),
                indigo_light: hex(&self.indigo_light),
                navy: hex(&self.navy),
            },
            on_accent: hex(&self.on_accent),
            panel_alpha: self.panel_alpha,
            high_contrast: false,
            god: GodBar::Off,
        }
    }

    pub fn apply(&self, ctx: &egui::Context, extra_font_scale: f32) {
        let p = self.palette();
        // `v.text_options` stays at epaint's dark-theme defaults on purpose
        // (compared live in demo and chosen by the human on 2026-10-16):
        // coverage → alpha 2c − c² suits light text on the dark glass, where
        // lighter curves (gamma 0.75, linear) wash out the small grey labels
        // and heavier ones (gamma 0.4) clog them; hinting on (off is
        // blurrier); sub-pixel binning on, which keeps the letter spacing
        // even at 11–12 points. The hinting target changes nothing for Inter
        // and Roboto, which ship their own TrueType hinting.
        let mut v = Visuals::dark();
        let br = CornerRadius::same(self.button_radius);
        let panel = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), p.panel_alpha);
        v.override_text_color = Some(p.ink);
        v.hyperlink_color = p.teal;
        v.faint_bg_color = p.field;
        v.extreme_bg_color = p.field;
        v.code_bg_color = p.field;
        v.warn_fg_color = p.amber;
        v.error_fg_color = p.danger;
        v.window_fill = panel;
        v.panel_fill = panel;
        v.window_stroke = Stroke::new(1.0, p.raised);
        v.window_corner_radius = CornerRadius::same(self.window_radius);
        v.menu_corner_radius = CornerRadius::same(self.window_radius);
        v.window_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: p.bar.gamma_multiply(0.35),
        };
        v.popup_shadow = v.window_shadow;
        v.selection.bg_fill = p.violet;
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        // The text cursor takes the text's colour, as in Firestorm's
        // LLLineEditor::draw (indra/llui/lllineeditor.cpp); its multi-line
        // editors take the skin's TextCursorColor
        // (indra/newview/skins/default/colors.xml), black for near-black text.
        // egui's own is a pale blue made for dark grounds, lost on a light
        // field (#7491).
        v.text_cursor.stroke.color = p.ink;
        // LLLineEditor::draw (indra/llui/lllineeditor.cpp) and
        // LLTextEditor::drawPreeditMarker (indra/llui/lltexteditor.cpp)
        // underline the composition and distinguish its active segment.
        // egui's Windows default instead selects the whole preedit (#2608).
        v.ime_composition.legacy_visuals = false;
        v.ime_composition.active_underline_stroke = Stroke::new(2.0, p.ink);
        v.ime_composition.inactive_underline_stroke = Stroke::new(1.0, p.muted);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = panel;
        w.noninteractive.weak_bg_fill = panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.raised);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.muted);
        w.noninteractive.corner_radius = br;

        // Buttons and combo boxes are plain filled faces (the human's
        // choice): their border has the color of the face, so only text
        // fields and check boxes, drawn on a darker ground, show it.
        // bg_fill is also the slider rail / checkbox background.
        let hot = p.raised.lerp_to_gamma(p.ink, 0.16);
        w.inactive.bg_fill = p.raised;
        w.inactive.weak_bg_fill = p.raised;
        w.inactive.bg_stroke = Stroke::new(1.0, p.raised);
        w.inactive.fg_stroke = Stroke::new(1.0, p.ink);
        w.inactive.corner_radius = br;

        w.hovered.bg_fill = hot;
        w.hovered.weak_bg_fill = hot;
        w.hovered.bg_stroke = Stroke::new(1.0, hot);
        w.hovered.fg_stroke = Stroke::new(1.0, p.ink);
        w.hovered.corner_radius = br;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = p.indigo;
        w.active.weak_bg_fill = p.indigo;
        w.active.bg_stroke = Stroke::new(1.0, p.violet_light);
        w.active.fg_stroke = Stroke::new(1.0, p.ink);
        w.active.corner_radius = br;
        w.active.expansion = 0.0;

        // High contrast (#906): every button, field and window shows a light
        // border (3:1 at least against the black panels), the hovered and
        // pressed ones a white one, and the pressed face is the light accent,
        // so its text takes `on_accent`.
        if p.high_contrast {
            let border = Stroke::new(1.0, p.muted_dim);
            w.noninteractive.bg_stroke = border;
            w.inactive.bg_stroke = border;
            w.hovered.bg_stroke = Stroke::new(1.0, p.ink);
            w.active.bg_stroke = Stroke::new(1.0, p.ink);
            w.active.fg_stroke = Stroke::new(1.0, p.on_accent);
        }

        w.open = w.hovered;
        if p.high_contrast {
            v.window_stroke = Stroke::new(1.0, p.muted_dim);
            v.window_shadow = egui::Shadow::NONE;
            v.popup_shadow = egui::Shadow::NONE;
        }

        let mut style = egui::Style {
            visuals: v,
            number_formatter: egui::style::NumberFormatter::new(|value, decimals| {
                aurora_i18n::number_text(&egui::emath::format_with_decimals_in_range(value, decimals))
            }),
            ..Default::default()
        };
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.text_edit_width = 280.0;
        // never egui's floating bar, drawn over the content's right edge
        style.spacing.scroll = crate::ui::widgets::reserved_scroll_style();
        // egui makes every label selectable by default; like Firestorm's
        // LLTextBox, UI text (window titles, captions) is not. Text meant to be
        // copied (chat and IM messages, notification bodies, profile texts,
        // UUIDs, covenant) opts back in with `Label::selectable(true)`.
        style.interaction.selectable_labels = false;
        if let Some(h) = style.text_styles.get_mut(&egui::TextStyle::Heading) {
            h.size = 15.0;
        }
        crate::ui::fonts::set_scale(ctx, self.font_scale.clamp(0.6, 2.0) * extra_font_scale.clamp(0.5, 2.0));
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.all_styles_mut(|s| *s = style.clone());
        ctx.replace_widget_theme::<egui::widget_style::TextEditStyle>(FieldSize);
        // every interface context goes through here
        crate::ui::click_away_focus::install(ctx);
        crate::ui::keyboard_focus::install(ctx, &p);
        crate::ui::scroll_area::install(ctx, crate::scroll_bars::config(&crate::scroll_bars::current(), &p));
    }
}

/// "Reduce animations" (Preferences › Accessibility): egui's own
/// transitions (windows and menus fading in, sections unrolling, switches
/// sliding) end at once; egui's duration otherwise. Checked every frame,
/// since `Theme::apply` (a skin reload) restores egui's style.
pub fn apply_motion(ctx: &egui::Context, reduce: bool) {
    let wanted = if reduce { 0.0 } else { egui::Style::default().animation_time };
    // and a scroll to a row (a search hit, a reply's original) lands at once
    let scroll = if reduce {
        egui::style::ScrollAnimation::none()
    } else {
        egui::Style::default().scroll_animation
    };
    let style = ctx.global_style();
    if style.animation_time != wanted || style.scroll_animation != scroll {
        ctx.all_styles_mut(|s| {
            s.animation_time = wanted;
            s.scroll_animation = scroll;
        });
    }
}

/// The size of the text fields: egui 0.37 makes them as high as a button
/// (`interact_size`, 26 points here) with a button's padding; they keep egui
/// 0.36's, 4 × 2 points around their text (stroke included) and no minimum
/// height, so no window grows. Their capitals sit in the middle
/// (`widgets::field_text_margin`). The rest is egui's look.
struct FieldSize;

impl egui::theme::StyleProvider<egui::widget_style::TextEditStyle> for FieldSize {
    fn style(&mut self, args: &egui::widget_style::StyleArgs<'_>) -> egui::widget_style::TextEditStyle {
        let mut field: egui::widget_style::TextEditStyle = egui::theme::StyleProvider::style(&mut egui::theme::DefaultStyle, args);
        let frame = &mut field.atom_layout.frame;
        let centre = crate::ui::widgets::field_text_margin(args.ctx, &field.atom_layout.text_style.font_id);
        frame.inner_margin =
            frame.inner_margin - egui::Margin::from(args.style.spacing.button_padding) + egui::Margin::symmetric(4, 2) + centre;
        field.atom_layout.min_size = egui::Vec2::ZERO;
        field
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// setMenuBackgroundColor: another colour while the god level is above
    /// 0, the usual one again when it is left; readable in each palette.
    #[test]
    fn the_top_bar_turns_green_in_god_mode_only() {
        let skin = Theme::default().skin_palette();
        for usual in [skin, crate::high_contrast::palette()] {
            assert_eq!(usual.top_bar().bar, usual.bar, "no god level");
            let god = Palette { god: GodBar::On, ..usual };
            let bar = god.top_bar();
            assert!(bar.bar.g() > bar.bar.r().max(bar.bar.b()), "green: {:?}", bar.bar);
            assert!(bar.bar.g() >= usual.bar.g() + 30, "seen at once: {:?}", bar.bar);
            assert_eq!(bar.top_bar().bar, bar.bar, "tinted once");
            assert_eq!(bar.panel, usual.panel, "the windows keep their colour");
            assert_eq!(bar.window(), god, "its menus keep the windows' colours");
            assert_eq!(usual.window(), usual);
            for text in [bar.ink, bar.muted] {
                let contrast = crate::interface_colors::contrast(text, bar.bar);
                assert!(contrast >= 4.5, "{text:?} on {:?}: {contrast}", bar.bar);
            }
        }
    }

    /// Interface colours that leave the bar's text no margin: it reads as
    /// well on the green.
    #[test]
    fn the_green_bar_keeps_its_text_readable() {
        use crate::interface_colors::contrast;
        let hex = |r, g, b| Color32::from_rgb(r, g, b);
        for (bar, muted) in [
            (hex(0x60, 0x60, 0x60), hex(0xDD, 0xDD, 0xDD)),
            (hex(0xFF, 0xFF, 0xFF), hex(0x76, 0x76, 0x76)),
        ] {
            let usual = Palette {
                bar,
                muted,
                god: GodBar::On,
                ..Theme::default().skin_palette()
            };
            assert!(contrast(muted, bar) >= 4.5);
            let green = usual.top_bar();
            assert!(contrast(green.muted, green.bar) >= 4.5, "{:?} on {:?}", green.muted, green.bar);
            assert_eq!(green.window(), usual);
            assert_eq!(green.written_on_bar(muted), green.muted, "a colour of its own too");
            assert_eq!(green.window().written_on_bar(muted), muted);
        }
    }

    /// The text cursor reads as well as the text, on dark and light fields
    /// (#7491).
    #[test]
    fn the_text_cursor_follows_the_text() {
        let light = Theme {
            ink: "#000000".into(),
            panel: "#FFFFFF".into(),
            field: "#FFFFFF".into(),
            ..Theme::default()
        };
        for theme in [Theme::default(), light] {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let visuals = ctx.global_style().visuals.clone();
            let cursor = visuals.text_cursor.stroke.color;
            assert_eq!(Some(cursor), visuals.override_text_color);
            let contrast = crate::interface_colors::contrast(cursor, visuals.extreme_bg_color);
            assert!(contrast >= 4.5, "{cursor:?} on {:?}: {contrast}", visuals.extreme_bg_color);
        }
    }

    use egui::{
        Event, ImeEvent, Shape,
        text::{CCursor, CCursorRange},
    };

    fn ime_frame(
        ctx: &egui::Context,
        text: &mut String,
        events: Vec<Event>,
        multiline: bool,
    ) -> (egui::text_edit::TextEditOutput, egui::FullOutput) {
        let mut field = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let edit = if multiline {
                    egui::TextEdit::multiline(&mut *text)
                } else {
                    egui::TextEdit::singleline(&mut *text)
                };
                field = Some(edit.id(egui::Id::unique("ime-field")).desired_width(100.0).show(ui));
            },
        );
        output.textures_delta.clear();
        (field.expect("field shown"), output)
    }

    fn underlines(output: &egui::FullOutput, stroke: Stroke) -> Vec<[egui::Pos2; 2]> {
        fn collect(shape: &Shape, stroke: Stroke, lines: &mut Vec<[egui::Pos2; 2]>) {
            match shape {
                Shape::LineSegment { points, stroke: painted } if *painted == stroke && points[0].y == points[1].y => lines.push(*points),
                Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, stroke, lines)),
                _ => {}
            }
        }
        let mut lines = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, stroke, &mut lines);
        }
        lines
    }

    fn has_selection(field: &egui::text_edit::TextEditOutput, color: Color32) -> bool {
        field.galley.rows.iter().any(|row| {
            row.visuals
                .mesh
                .vertices
                .iter()
                .any(|v| v.color == color && v.uv == egui::epaint::WHITE_UV)
        })
    }

    /// Exercise TextEdit's painted output, not just the theme flag: the active
    /// Japanese segment moves, while preedit never receives selection quads.
    #[test]
    fn ime_composition_underlines_the_active_segment_without_a_selection_background() {
        let light = Theme {
            ink: "#151515".into(),
            muted: "#555555".into(),
            field: "#FAFAFA".into(),
            ..Theme::default()
        };
        for theme in [Theme::default(), light] {
            for multiline in [false, true] {
                let ctx = egui::Context::default();
                theme.apply(&ctx, 1.0);
                let visuals = ctx.global_style().visuals.clone();
                let mut text = String::new();
                let (field, _) = ime_frame(&ctx, &mut text, vec![], multiline);
                ctx.memory_mut(|m| m.request_focus(field.response.id));
                let preedit = "かなを変換して文章を入力します";
                let event = |range| {
                    Event::Ime(ImeEvent::Preedit {
                        text: preedit.into(),
                        active_range_chars: Some(range),
                    })
                };
                ctx.all_styles_mut(|s| s.visuals.ime_composition.legacy_visuals = true);
                let (old, _) = ime_frame(&ctx, &mut text, vec![event(0..2)], multiline);
                assert!(
                    has_selection(&old, visuals.selection.bg_fill),
                    "the previous rendering reproduces #2608"
                );
                theme.apply(&ctx, 1.0);
                let (field, output) = ime_frame(&ctx, &mut text, vec![event(0..2)], multiline);
                assert_eq!(text, preedit);
                assert!(!has_selection(&field, visuals.selection.bg_fill));
                let first = underlines(&output, visuals.ime_composition.active_underline_stroke);
                assert_eq!(first.len(), 1);
                assert!(!underlines(&output, visuals.ime_composition.inactive_underline_stroke).is_empty());
                let (field, output) = ime_frame(&ctx, &mut text, vec![event(3..5)], multiline);
                assert!(!has_selection(&field, visuals.selection.bg_fill));
                let next = underlines(&output, visuals.ime_composition.active_underline_stroke);
                assert_eq!(next.len(), 1);
                assert!(next[0][0].x > first[0][0].x, "the active segment must move with the IME range");
                if multiline {
                    assert!(field.galley.rows.len() > 1, "exercise wrapped composition");
                }
                theme.apply(&ctx, 1.0);
                let (_, output) = ime_frame(&ctx, &mut text, vec![Event::Ime(ImeEvent::Commit("漢字を変換".into()))], multiline);
                assert_eq!(text, "漢字を変換");
                assert!(underlines(&output, visuals.ime_composition.active_underline_stroke).is_empty());
                assert!(underlines(&output, visuals.ime_composition.inactive_underline_stroke).is_empty());
            }
        }
    }

    #[test]
    fn ime_composition_keeps_insertion_cancellation_and_ordinary_selection() {
        for multiline in [false, true] {
            let ctx = egui::Context::default();
            Theme::default().apply(&ctx, 1.0);
            let visuals = ctx.global_style().visuals.clone();
            let mut text = "before after".to_owned();
            let (mut field, _) = ime_frame(&ctx, &mut text, vec![], multiline);
            field.state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(7))));
            field.state.store(&ctx, field.response.id);
            ctx.memory_mut(|m| m.request_focus(field.response.id));
            // No active range (some IMEs), then a caret inside Korean preedit.
            for range in [None, Some(1..1)] {
                let (field, output) = ime_frame(
                    &ctx,
                    &mut text,
                    vec![Event::Ime(ImeEvent::Preedit {
                        text: "한글".into(),
                        active_range_chars: range,
                    })],
                    multiline,
                );
                assert_eq!(text, "before 한글after");
                assert!(!has_selection(&field, visuals.selection.bg_fill));
                assert!(!underlines(&output, visuals.ime_composition.inactive_underline_stroke).is_empty());
            }
            ime_frame(
                &ctx,
                &mut text,
                vec![Event::Ime(ImeEvent::Preedit {
                    text: String::new(),
                    active_range_chars: None,
                })],
                multiline,
            );
            assert_eq!(text, "before after", "cancellation removes only provisional text");
            let (mut field, _) = ime_frame(&ctx, &mut text, vec![], multiline);
            field
                .state
                .cursor
                .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(6))));
            field.state.store(&ctx, field.response.id);
            let (field, _) = ime_frame(&ctx, &mut text, vec![], multiline);
            assert!(
                has_selection(&field, visuals.selection.bg_fill),
                "ordinary selection must still have its accent background"
            );
        }
    }

    /// "Reduce animations" ends egui's transitions at once, and gives
    /// them back their duration when it is turned off, a skin reload in
    /// between included.
    #[test]
    fn reduced_motion_ends_egui_transitions() {
        let ctx = egui::Context::default();
        let normal = egui::Style::default().animation_time;
        assert!(normal > 0.0);
        apply_motion(&ctx, true);
        assert_eq!(ctx.global_style().animation_time, 0.0);
        Theme::default().apply(&ctx, 1.0);
        apply_motion(&ctx, true);
        assert_eq!(ctx.global_style().animation_time, 0.0, "again after a skin reload");
        assert_eq!(
            ctx.global_style().scroll_animation,
            egui::style::ScrollAnimation::none(),
            "a scroll to a row lands at once"
        );
        apply_motion(&ctx, false);
        assert_eq!(ctx.global_style().animation_time, normal);
        assert_eq!(ctx.global_style().scroll_animation, egui::Style::default().scroll_animation);
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(hex("#8B5CF6"), Color32::from_rgb(0x8b, 0x5c, 0xf6));
        assert_eq!(hex("070B1F"), Color32::from_rgb(7, 11, 31));
    }

    /// A text field is as high as its text and 2 points above and below
    /// (egui 0.36), not a button's 26 points (egui 0.37): no window grows.
    #[test]
    fn text_fields_keep_their_size() {
        let ctx = egui::Context::default();
        Theme::default().apply(&ctx, 1.0);
        let mut heights = (0.0, 0.0, 0.0);
        for _ in 0..2 {
            let (mut a, mut b) = (String::new(), String::new());
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let row = ui.fonts_mut(|f| f.row_height(&egui::TextStyle::Body.resolve(ui.style())));
                let framed = ui.add(egui::TextEdit::singleline(&mut a)).rect.height();
                let bare = ui.add(egui::TextEdit::singleline(&mut b).frame(egui::Frame::NONE)).rect.height();
                heights = (row, framed, bare);
            });
            out.textures_delta.clear();
        }
        let (row, framed, bare) = heights;
        assert!((framed - (row + 4.0)).abs() < 0.5, "framed field {framed} for a {row} row");
        assert!((bare - row).abs() < 0.5, "bare field {bare} for a {row} row");
    }
}
