// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/lltoastnotifypanel.cpp, llrender/llfontfreetype.cpp,
//   llcommon/llstring.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Henri Beauchamp (the text fonts before the emoji font,
//     Second Life viewer commit 2f452d06e6)
//   [Firestorm] llui/lltextbase.cpp
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llui/llemojidictionary.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/fonts.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Color emoji from Google's Noto Color Emoji font (2D, CBDT PNG bitmaps,
//! OFL — see NOTICE.md), built into the executable; glyphs are decoded
//! lazily into egui textures. Provides the emoji picker and inline emoji
//! rendering for chat text.

use crate::theme::Palette;
use std::collections::HashMap;
use std::path::Path;

/// Picker tabs: (label, Tabler icon, Unicode group).
fn categories() -> &'static Vec<(&'static str, &'static str, emojis::Group)> {
    static TABLE: aurora_i18n::Localized<Vec<(&'static str, &'static str, emojis::Group)>> = aurora_i18n::Localized::new();
    TABLE.get(|| {
        vec![
            (
                aurora_i18n::tr!("ui-emoji-smileys"),
                "mood-smile-filled",
                emojis::Group::SmileysAndEmotion,
            ),
            (aurora_i18n::tr!("common-people"), "user-filled", emojis::Group::PeopleAndBody),
            (
                aurora_i18n::tr!("ui-emoji-animals-and-nature"),
                "paw-filled",
                emojis::Group::AnimalsAndNature,
            ),
            (aurora_i18n::tr!("ui-emoji-food"), "apple-filled", emojis::Group::FoodAndDrink),
            (
                aurora_i18n::tr!("ui-emoji-travel"),
                "plane-tilt-filled",
                emojis::Group::TravelAndPlaces,
            ),
            (
                aurora_i18n::tr!("ui-emoji-activities"),
                "ball-bowling-filled",
                emojis::Group::Activities,
            ),
            (aurora_i18n::tr!("common-objects"), "bulb-filled", emojis::Group::Objects),
            (aurora_i18n::tr!("ui-emoji-symbols"), "at", emojis::Group::Symbols),
        ]
    })
}

/// The single code point an emoji is drawn with (variation selector ignored);
/// multi code point sequences (ZWJ, flags, skin tones) are not drawable yet.
fn single_char(s: &str) -> Option<char> {
    let mut it = s.chars().filter(|c| *c != '\u{FE0F}');
    let c = it.next()?;
    it.next().is_none().then_some(c)
}

pub mod codes;
pub mod recent;

/// Replace `:shortcode:` (GitHub / gemoji names, e.g. `:hearts:`, `:smile:`)
/// by the emoji, by the rules of the chat fields ([`codes::expand`]: not
/// inside a word, a time or a link).
pub fn expand_shortcodes(text: &str) -> String {
    codes::expand(text)
}

enum Glyph {
    Ready(egui::TextureHandle),
    Missing,
}

pub struct Emoji {
    face: Option<ttf_parser::Face<'static>>,
    /// By code point and full size (the font's bitmap) or not.
    glyphs: HashMap<(char, bool), Glyph>,
    /// Per-category list of code points that exist in the font.
    lists: Vec<Vec<char>>,
    pub tab: usize,
    /// Picker search text.
    pub query: String,
    /// The egui pass that last drew the picker: a picker not drawn in the
    /// pass before was just opened, and its search takes the keyboard.
    shown_pass: Option<u64>,
    /// The emoji list below U+1F000 that the font draws, sorted: what chat
    /// draws as pictures ([`Emoji::has`]).
    listed: Vec<char>,
    /// The part of `listed` a script's dialog draws as pictures, sorted
    /// ([`dialog_pictures`]).
    dialog_pictures: Vec<char>,
    /// A script's dialog is being drawn ([`Emoji::script_dialog`]).
    script: bool,
}

/// What the picker did this pass: an emoji chosen, or Escape pressed (the
/// caller closes it and gives the keyboard back to its field).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Picked {
    pub chosen: Option<char>,
    pub escape: bool,
    /// The emoji whose menu added it to the favourites, or removed it: the
    /// caller changes the list.
    pub favorite: Option<char>,
}

/// The favourites' tab, after the categories.
pub const FAVORITES_TAB: usize = 8;

/// The picker's search field.
const SEARCH_ID: &str = "emoji_picker_search";
/// Set to the pass number by every pass that draws a picker
/// ([`picker_open`]).
const OPEN_ID: &str = "emoji_picker_open";

/// Another picker of the Conversations field (the GIF picker) was drawn in
/// this pass: Escape is its own too ([`picker_open`]).
pub fn note_picker_shown(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(OPEN_ID), pass));
}

/// A picker was drawn in the last pass: Escape is its own, not the camera's
/// (the window events come before the pass that would consume the key).
pub fn picker_open(ctx: &egui::Context) -> bool {
    let shown: Option<u64> = ctx.data(|d| d.get_temp(egui::Id::unique(OPEN_ID)));
    shown.is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT))
}

/// The font is part of the executable (10.7 MB): no folder of the
/// installation to lose or to be refused.
static BUILT_IN: &[u8] = include_bytes!("../../../../assets/emoji/NotoColorEmoji.ttf");

/// Another font to try (`AURORA_EMOJI_FONT`), kept for the session.
fn read_font(path: &Path) -> Option<&'static [u8]> {
    std::fs::read(path)
        .map_err(|e| log::warn!("emoji font {}: {e}", path.display()))
        .ok()
        .map(|bytes| &*Box::leak(bytes.into_boxed_slice()))
}

/// Rows of text with pictures in them (emoji, link badges), as tall as the
/// rows of a label of that `size`: a wrapped layout's rows are at least
/// `interact_size.y` tall (26 in the theme), which made a line with an
/// emoji taller than one without.
pub fn text_rows<R>(ui: &mut egui::Ui, size: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    text_rows_in(ui, size, false, add)
}

thread_local! {
    /// The row `text_rows_continued` is filling, while it does.
    static CONTINUED: std::cell::Cell<Option<egui::Id>> = const { std::cell::Cell::new(None) };
}

/// `text_rows`, in which a text drawn after other widgets (a compact chat
/// row's name and tags, #3137) goes on after them on the same row: its wrapped
/// rows start at the row's left edge, not under the last widget. A
/// right-to-left text that is one run of text continues too, from the
/// row's right edge ([`Emoji::rich_text`], `select::label_from_right`); one
/// made of several pieces (pictures, links, a search match) keeps its own
/// rows after the widgets, which egui cannot shorten for the first row
/// alone.
pub fn text_rows_continued<R>(ui: &mut egui::Ui, size: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    text_rows(ui, size, |ui| {
        let outer = CONTINUED.replace(Some(ui.scope_id()));
        let out = add(ui);
        CONTINUED.set(outer);
        out
    })
}

/// Whether `ui` is the row `text_rows_continued` is filling.
pub fn continued(ui: &egui::Ui) -> bool {
    CONTINUED.get() == Some(ui.scope_id())
}

/// `text_rows` for a text that reads from right to left (`rtl`): its pieces
/// (runs of text, links, pictures) are placed from the right edge, so that
/// they come in reading order.
pub fn text_rows_in<R>(ui: &mut egui::Ui, size: f32, rtl: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let row = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
    let before = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = row;
    let rows = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
        add(ui)
    };
    let out = if !rtl && continued(ui) {
        // the rows of `text_rows_continued`: the text goes on after the
        // widgets before it, and its next rows start at the row's left edge
        // (a nested row would wrap at the cursor, under the last widget)
        let spacing = ui.spacing().item_spacing;
        let out = rows(ui);
        ui.spacing_mut().item_spacing = spacing;
        out
    } else if rtl {
        // (Ui::horizontal_wrapped's own size, the other way)
        let size = egui::vec2(ui.available_size_before_wrap().x, row);
        let layout = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true);
        ui.allocate_ui_with_layout(size, layout, rows).inner
    } else {
        ui.horizontal_wrapped(rows).inner
    };
    ui.spacing_mut().interact_size.y = before;
    out
}

/// A laid out text without the glyphs made transparent under a picture
/// (`Emoji::paint_galley_shadowed`): their vertices are folded into one
/// point, so a text colour override (a shadow) draws nothing there. egui's
/// override would otherwise bring their squares back.
fn without_cleared(galley: &std::sync::Arc<egui::Galley>) -> std::sync::Arc<egui::Galley> {
    let mut galley = galley.clone();
    let layout = std::sync::Arc::make_mut(&mut galley);
    for placed in &mut layout.rows {
        let row = std::sync::Arc::make_mut(&mut placed.row);
        let range = row.visuals.glyph_vertex_range.clone();
        for v in row.visuals.mesh.vertices.get_mut(range).unwrap_or_default() {
            if v.color == egui::Color32::TRANSPARENT {
                v.pos = egui::Pos2::ZERO;
            }
        }
    }
    galley
}

/// Side of an emoji picture in a text of `size`: a little larger than the
/// letters, as the color emoji fonts draw them.
pub fn emoji_side(size: f32) -> f32 {
    size * 1.25
}

/// Most emoji a message may hold alone and still be drawn large.
const JUMBO_MAX: usize = 27;
/// Text size of a message of emoji alone, against the other messages':
/// 13.5 gives pictures of 40 points.
const JUMBO_SCALE: f32 = 2.4;
/// Side the pictures are decoded at for the text; larger ones (a message of
/// emoji alone, a large text size, a dense screen) take the font's own
/// bitmap (136 × 128) instead of an enlarged blur.
const DECODED: u32 = 64;

/// The emoji below U+1F000 that no text font of Firestorm's chain has: its
/// script dialogs draw them with the emoji font, in colour ([`Emoji::has`]).
/// Read on 2026-12-23 from the text fonts its fonts.xml names (Inter, DejaVu
/// Sans, Arial) and the fallbacks every Windows has (MS Gothic, Microsoft
/// YaHei, Cambria, Malgun Gothic, Microsoft Sans Serif): every other emoji
/// below U+1F000 is text in its dialogs (▶ ◀ ✔ ♥ ☺ ⌚ ☕ ⚡ ❤ ©). The first
/// list came from Alchemy 7.1.9, whose symbol fonts left it fifteen of these;
/// the human chose Firestorm's on 2026-12-23, as the feedback board asked for
/// ⭐ and ⏱ in colour and Alchemy's newest release no longer has those fonts.
const SCRIPT_PICTURES: [char; 55] = [
    '⏩', '⏪', '⏫', '⏬', '⏭', '⏮', '⏯', '⏰', '⏱', '⏲', '⏳', '⏸', '⏹', '⏺', '⚽', '⚾', '⛄', '⛅', '⛈', '⛎', '⛏', '⛑', '⛓', '⛔',
    '⛩', '⛪', '⛰', '⛱', '⛲', '⛳', '⛴', '⛵', '⛷', '⛸', '⛹', '⛺', '⛽', '✅', '✊', '✋', '✨', '❌', '❎', '❓', '❔', '❕', '❗',
    '➕', '➖', '➗', '➰', '➿', '⬛', '⭐', '⭕',
];

/// The emoji of `listed` a script's dialog draws as pictures: those
/// Firestorm's text fonts leave to the emoji font
/// ([`SCRIPT_PICTURES`]), and those no text face of every Aurora install
/// has (Noto Sans and egui's own fonts: ⏯ ❣ ✍ ⛰…). Firestorm's
/// `LLFontFreetype::addGlyph` takes those from its emoji font as its last
/// resort, after every monochrome font, instead of an empty box. The
/// system's fallback faces are not asked (they differ from PC to PC): a
/// symbol only one of them has is a picture here, on every PC.
fn dialog_pictures(listed: &[char]) -> Vec<char> {
    let defaults = egui::FontDefinitions::default();
    let text_faces: Vec<ttf_parser::Face<'_>> = defaults
        .families
        .get(&egui::FontFamily::Proportional)
        .into_iter()
        .flatten()
        .filter_map(|name| defaults.font_data.get(name))
        .filter_map(|data| ttf_parser::Face::parse(data.bytes(), data.index).ok())
        .chain(ttf_parser::Face::parse(super::fonts::noto_regular(), 0).ok())
        .collect();
    listed
        .iter()
        .copied()
        .filter(|c| SCRIPT_PICTURES.contains(c) || text_faces.iter().all(|f| f.glyph_index(*c).is_none()))
        .collect()
}

/// Drawn by nothing: part of the emoji or the text before it (the variation
/// selectors U+FE0F and U+FE0E, the zero-width joiner of a sequence).
fn joins_previous(c: char) -> bool {
    matches!(c, '\u{FE0F}' | '\u{FE0E}' | '\u{200D}')
}

/// `end`, moved past the selectors and joiners that follow it: a picture
/// ending at `end` is copied with them, though nothing draws them (❤️, 😀︎,
/// the joiner of a sequence).
fn with_joiners(text: &str, end: usize) -> usize {
    end + text[end..]
        .chars()
        .take_while(|c| joins_previous(*c))
        .map(char::len_utf8)
        .sum::<usize>()
}

impl Emoji {
    pub fn load() -> Emoji {
        // The font asked for (to compare another one), else the built-in one.
        let asked = std::env::var_os("AURORA_EMOJI_FONT");
        let parse = |bytes: &'static [u8], name: &str| match ttf_parser::Face::parse(bytes, 0) {
            Ok(f) => {
                log::info!("emoji font: {name}");
                Some(f)
            }
            Err(e) => {
                log::warn!("emoji font {name}: {e}");
                None
            }
        };
        let face = asked
            .map(std::path::PathBuf::from)
            .and_then(|path| read_font(&path).and_then(|bytes| parse(bytes, &path.display().to_string())))
            .or_else(|| parse(BUILT_IN, "Noto Color Emoji, built into the executable"));
        if face.is_none() {
            log::warn!("no emoji font: emoji use the monochrome fallback");
        }
        let lists = categories()
            .iter()
            .map(|(_, _, group)| {
                group
                    .emojis()
                    .filter(|e| e.skin_tone().is_none_or(|t| t == emojis::SkinTone::Default))
                    .filter_map(|e| single_char(e.as_str()))
                    .filter(|c| face.as_ref().is_some_and(|f| f.glyph_index(*c).is_some()))
                    .collect()
            })
            .collect();
        // the reference viewers' emoji list (`LLEmojiDictionary`, from
        // emoji_characters.xml; the crate holds Unicode's): one character
        // each, below U+1F000, that the font draws
        let mut listed: Vec<char> = emojis::iter()
            .filter_map(|e| single_char(e.as_str()))
            .filter(|c| (*c as u32) < 0x1F000 && face.as_ref().is_some_and(|f| f.glyph_index(*c).is_some()))
            .collect();
        listed.sort_unstable();
        listed.dedup();
        let dialog_pictures = dialog_pictures(&listed);
        Emoji {
            face,
            glyphs: HashMap::new(),
            lists,
            tab: 0,
            query: String::new(),
            shown_pass: None,
            listed,
            dialog_pictures,
            script: false,
        }
    }

    pub fn available(&self) -> bool {
        self.face.is_some()
    }

    /// Is this character drawn as a color emoji (#6686)?
    ///
    /// Firestorm's two rules, which Alchemy 7.1.9.2516-beta shares (compared
    /// on the grid on 2026-12-17); both ignore the variation selectors U+FE0F
    /// and U+FE0E:
    /// - in chat and every other text, the characters of the emoji list are
    ///   pictures, ▶ ✔ ♥ © ™ included (`LLEmojiDictionary::isEmoji`,
    ///   indra/llui/llemojidictionary.cpp, as `LLTextBase` asks it,
    ///   indra/llui/lltextbase.cpp), and those from U+1F000 on;
    /// - a script's dialog, message and buttons ([`Emoji::script_dialog`]),
    ///   turns them off (`setUseEmoji(!mIsScriptDialog)`,
    ///   indra/newview/lltoastnotifypanel.cpp): each character comes from the
    ///   first font of the chain that has it (`LLFontFreetype::addGlyph`,
    ///   indra/llrender/llfontfreetype.cpp), the emoji font first from
    ///   U+1F000 (`LLStringOps::isEmoji`, indra/llcommon/llstring.cpp), the
    ///   text fonts first below it and the emoji font last, so that only
    ///   [`dialog_pictures`] are pictures there, and a script's ▶ is a
    ///   triangle.
    ///
    /// Alchemy's newest release (Quantum) has no rule of its own for a
    /// script's dialog: its font chain decides each glyph (Inter, DejaVu, then
    /// an emoji font gated by Unicode ranges). Not followed: Firestorm's rule
    /// keeps the triangles scripts put on their buttons (#6686).
    pub fn has(&self, c: char) -> bool {
        // most of a message: nothing ASCII is an emoji on its own (a keycap's
        // digit needs its sequence)
        if c.is_ascii() {
            return false;
        }
        if (c as u32) >= 0x1F000 {
            return self.in_font(c);
        }
        let pictures = if self.script { &self.dialog_pictures } else { &self.listed };
        pictures.binary_search(&c).is_ok()
    }

    /// Draw a script's dialog, its message and its buttons, with Firestorm's
    /// rule for them ([`Emoji::has`]).
    pub fn script_dialog<R>(&mut self, draw: impl FnOnce(&mut Emoji) -> R) -> R {
        let outer = std::mem::replace(&mut self.script, true);
        let out = draw(self);
        self.script = outer;
        out
    }

    /// Can the picker and the recent row draw it? Wider than [`Emoji::has`]
    /// in a script's dialog: the Symbols tab offers ™ and © as pictures.
    fn in_font(&self, c: char) -> bool {
        self.face.as_ref().is_some_and(|f| f.glyph_index(c).is_some())
    }

    /// Texture of an emoji (decoded on first use).
    pub fn texture(&mut self, ctx: &egui::Context, c: char) -> Option<egui::TextureHandle> {
        self.texture_sized(ctx, c, false)
    }

    /// Texture of an emoji, the font's own bitmap when `full`.
    fn texture_sized(&mut self, ctx: &egui::Context, c: char, full: bool) -> Option<egui::TextureHandle> {
        if let Some(g) = self.glyphs.get(&(c, full)) {
            return match g {
                Glyph::Ready(t) => Some(t.clone()),
                Glyph::Missing => None,
            };
        }
        let face = self.face.as_ref()?;
        let decoded = face
            .glyph_index(c)
            .and_then(|gid| face.glyph_raster_image(gid, 128))
            .filter(|img| img.format == ttf_parser::RasterImageFormat::PNG)
            .and_then(|img| image::load_from_memory(img.data).ok())
            .map(|img| {
                let img = if full {
                    img.to_rgba8()
                } else {
                    img.resize(DECODED, DECODED, image::imageops::FilterType::Triangle).to_rgba8()
                };
                let (w, h) = img.dimensions();
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw())
            });
        let name = format!("emoji-{:x}{}", c as u32, if full { "-full" } else { "" });
        let g = match decoded {
            Some(ci) => Glyph::Ready(ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)),
            None => Glyph::Missing,
        };
        let out = match &g {
            Glyph::Ready(t) => Some(t.clone()),
            Glyph::Missing => None,
        };
        self.glyphs.insert((c, full), g);
        out
    }

    /// A message of color emoji alone (spaces aside), at most `JUMBO_MAX`
    /// pictures: its emoji are drawn large. Counted as drawn: a sequence
    /// (joiner, skin tone) is still drawn as its pictures.
    pub fn only_emoji(&self, text: &str) -> bool {
        let mut pictures = 0;
        for c in text.chars() {
            if c.is_whitespace() || joins_previous(c) {
                continue;
            }
            if !self.has(c) {
                return false;
            }
            pictures += 1;
        }
        (1..=JUMBO_MAX).contains(&pictures)
    }

    /// The text size of a message of the conversation (issue #483): larger
    /// for emoji alone. The Aurora, Compact and Bubbles styles only: the
    /// Legacy lines, the History window and the chat lines at the bottom of
    /// the screen keep one size, as in the Legacy Viewer.
    pub fn message_size(&self, text: &str, size: f32) -> f32 {
        if self.only_emoji(text) { size * JUMBO_SCALE } else { size }
    }

    /// Text with color emoji inline (wraps like a label). The text stays
    /// selectable for copying, like Firestorm's read-only chat editors.
    pub fn rich_text(
        &mut self,
        ui: &mut egui::Ui,
        text: &str,
        size: f32,
        color: egui::Color32,
        emphasis: impl Into<super::fonts::TextEmphasis>,
    ) {
        let emphasis = emphasis.into();
        if !self.available() || !text.chars().any(|c| self.has(c)) {
            let rt = emphasis.rich_text(ui.ctx(), text, size, color);
            // (in a conversation, its selection is the conversation's; a
            // text read from the right starts at the right edge)
            if super::bidi::rtl_paragraph(text) {
                if continued(ui) {
                    // alone after the widgets of its row (a compact chat
                    // row's name): one text, read from the right edge, whose
                    // next rows come back under those widgets
                    super::chat::select::label_from_right(ui, rt);
                } else {
                    text_rows_in(ui, size, true, |ui| super::chat::select::label(ui, rt));
                }
            } else {
                super::chat::select::label(ui, rt);
            }
            return;
        }
        let rtl = super::bidi::rtl_paragraph(text);
        text_rows_in(ui, size, rtl, |ui| self.inline(ui, text, size, color, emphasis));
    }

    /// Text with color emoji added to the current (wrapping) layout.
    pub fn inline(
        &mut self,
        ui: &mut egui::Ui,
        text: &str,
        size: f32,
        color: egui::Color32,
        emphasis: impl Into<super::fonts::TextEmphasis>,
    ) {
        self.inline_marked(ui, text, size, color, emphasis, None);
    }

    /// `inline`, on a background when one is given (a search match).
    pub fn inline_marked(
        &mut self,
        ui: &mut egui::Ui,
        text: &str,
        size: f32,
        color: egui::Color32,
        emphasis: impl Into<super::fonts::TextEmphasis>,
        background: Option<egui::Color32>,
    ) {
        let emphasis = emphasis.into();
        let mut run = String::new();
        let flush = |ui: &mut egui::Ui, run: &mut String| {
            if !run.is_empty() {
                let mut rt = emphasis.rich_text(ui.ctx(), std::mem::take(run), size, color);
                if let Some(bg) = background {
                    rt = rt.background_color(bg);
                }
                super::chat::select::label(ui, rt);
            }
        };
        // where the text a picture took along ends (its selectors, joiners)
        let mut taken = 0;
        for (i, c) in text.char_indices() {
            if i < taken {
                continue;
            }
            // after a letter, the zero-width joiner stays in the run: egui
            // draws none, and the letters on each side keep their shaping
            if c == '\u{200D}' {
                run.push(c);
                continue;
            }
            // a variation selector after a letter: no text font has a glyph
            // for it, so nothing draws it; copied with the letter before it
            if joins_previous(c) {
                flush(ui, &mut run);
                super::chat::select::hidden(c.encode_utf8(&mut [0; 4]));
                continue;
            }
            // a little larger than the letters, the picture keeps the height
            // of a row of text: centered on it, it overflows the row instead
            // of making a line with an emoji taller
            let s = emoji_side(size) * super::fonts::scale(ui.ctx());
            let full = s * ui.ctx().pixels_per_point() > DECODED as f32;
            if self.has(c)
                && let Some(t) = self.texture_sized(ui.ctx(), c, full)
            {
                flush(ui, &mut run);
                let row = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
                let behind = super::chat::select::atom_begin(ui);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(s, row), egui::Sense::hover());
                egui::Image::new(&t).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(s, s)));
                taken = with_joiners(text, i + c.len_utf8());
                super::chat::select::atom_end(ui, behind, &text[i..taken], rect);
                continue;
            }
            run.push(c);
        }
        flush(ui, &mut run);
    }

    /// A one-line text with its colour emoji, cut at `width` with an ellipsis
    /// like [`crate::ui::widgets::paint_elided`]: the previews of the
    /// conversation list, where egui's own text would draw a square for
    /// every emoji the system has no outline for (#4974: 🫶 on macOS).
    /// `left_center` is the row's left and the middle of its letters; the
    /// pictures take the side [`emoji_side`] gives `font.size`, as in
    /// `inline`. Returns true when the text was cut.
    pub fn elided_row(
        &mut self,
        ui: &egui::Ui,
        text: &str,
        font: egui::FontId,
        color: egui::Color32,
        left_center: egui::Pos2,
        width: f32,
    ) -> bool {
        if text.is_empty() {
            return false;
        }
        if !self.available() || super::bidi::has_rtl(text) || !text.chars().any(|c| self.has(c)) {
            return super::widgets::paint_elided(ui, text, left_center, width, font, color);
        }
        // less room than the ellipsis itself: nothing readable to paint
        if width < font.size {
            return true;
        }
        let s = emoji_side(font.size) * super::fonts::scale(ui.ctx());
        let full = s * ui.ctx().pixels_per_point() > DECODED as f32;
        // the text split into runs and pictures, as `inline` walks it
        enum Piece<'a> {
            Text(&'a str, std::sync::Arc<egui::Galley>),
            Emoji(egui::TextureHandle),
        }
        let layout = |t: &str| ui.fonts_mut(|f| f.layout_no_wrap(t.to_owned(), font.clone(), color));
        let mut pieces = Vec::new();
        let mut total = 0.0;
        let mut start = 0;
        for (i, c) in text.char_indices() {
            // the row is full: what follows is cut, so neither laid out nor
            // decoded (a long message of emoji is walked at every frame)
            if total > width {
                break;
            }
            // variation selector / zero-width joiner: part of the previous emoji
            if joins_previous(c) {
                if i > start {
                    let galley = layout(&text[start..i]);
                    total += galley.size().x;
                    pieces.push(Piece::Text(&text[start..i], galley));
                }
                start = i + c.len_utf8();
                continue;
            }
            if self.has(c)
                && let Some(t) = self.texture_sized(ui.ctx(), c, full)
            {
                if i > start {
                    let galley = layout(&text[start..i]);
                    total += galley.size().x;
                    pieces.push(Piece::Text(&text[start..i], galley));
                }
                pieces.push(Piece::Emoji(t));
                total += s;
                start = i + c.len_utf8();
            }
        }
        if start < text.len() && total <= width {
            let galley = layout(&text[start..]);
            total += galley.size().x;
            pieces.push(Piece::Text(&text[start..], galley));
        }
        let ellipsis = layout("…");
        let last = left_center.x + width;
        // the ellipsis' room is kept aside when the row does not fit, so that
        // a picture cut at the edge still leaves a mark that it was cut
        let budget = if total <= width { last } else { last - ellipsis.size().x };
        let mut x = left_center.x;
        for piece in &pieces {
            match piece {
                Piece::Text(t, galley) => {
                    if x + galley.size().x > budget {
                        // the room left, the ellipsis' own included
                        let cut = super::widgets::elided_galley(ui, egui::RichText::new(*t).font(font.clone()).color(color), budget - x);
                        super::widgets::paint_row_text(ui.painter(), cut, x, left_center.y, color);
                        return true;
                    }
                    super::widgets::paint_row_text(ui.painter(), galley.clone(), x, left_center.y, color);
                    x += galley.size().x;
                }
                Piece::Emoji(t) => {
                    if x + s > budget {
                        if x + ellipsis.size().x <= last {
                            super::widgets::paint_row_text(ui.painter(), ellipsis.clone(), x, left_center.y, color);
                        }
                        return true;
                    }
                    egui::Image::new(t).paint_at(
                        ui,
                        egui::Rect::from_center_size(egui::pos2(x + s * 0.5, left_center.y), egui::vec2(s, s)),
                    );
                    x += s;
                }
            }
        }
        false
    }

    /// A wrapping text field (the conversation input) whose emoji show in
    /// colour, as in the history. egui's text only has one-colour glyphs, so
    /// the emoji are laid out blank (same size as in `inline`) and their
    /// images drawn over them: editing, cursor and selection stay egui's.
    /// `build` sets the field up (id, hint, width).
    /// Return the editing state so callers can select a completed trigger.
    pub fn text_field(
        &mut self,
        ui: &mut egui::Ui,
        text: &mut String,
        build: impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_>,
    ) -> egui::text_edit::TextEditOutput {
        // without emoji, egui's own layout
        if !text.chars().any(|c| self.has(c)) {
            let edit = egui::TextEdit::multiline(text).desired_rows(1).return_key(None);
            return build(edit).show(ui);
        }
        // what TextEdit uses when given no font nor colour
        let font = egui::FontSelection::default().resolve(ui.style());
        let color = ui
            .visuals()
            .override_text_color
            .unwrap_or_else(|| ui.visuals().widgets.inactive.text_color());
        let line_height = ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing;
        // the size `inline` gives the emoji pictures
        let side = emoji_side(font.size);
        let picture_side = side * super::fonts::scale(ui.ctx());
        let format = |blank: bool| {
            let mut f = if blank {
                egui::TextFormat::simple(egui::FontId::new(side, font.family.clone()), egui::Color32::TRANSPARENT)
            } else {
                egui::TextFormat::simple(font.clone(), color)
            };
            f.line_height = Some(line_height);
            f.valign = egui::Align::Center;
            f
        };
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
            let text = text.as_str();
            let mut job = egui::text::LayoutJob {
                keep_trailing_whitespace: true,
                ..Default::default()
            };
            job.wrap.max_width = wrap_width;
            // runs of text and runs of emoji (with their variation selectors
            // and joiners, which `inline` does not draw either)
            let mut start = 0;
            let mut blank_run = false;
            for (i, c) in text.char_indices() {
                let blank = self.has(c) || joins_previous(c);
                if blank != blank_run && i > start {
                    job.append(&text[start..i], 0.0, format(blank_run));
                    start = i;
                }
                blank_run = blank;
            }
            if start < text.len() {
                job.append(&text[start..], 0.0, format(blank_run));
            }
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let edit = egui::TextEdit::multiline(text).desired_rows(1).return_key(None);
        let out = build(edit.layouter(&mut layouter)).show(ui);
        let painter = ui.painter().with_clip_rect(out.text_clip_rect);
        // A glyph's `chr` is the first character of its shaped cluster: the
        // variation selector of ❤️ (U+2764 U+FE0F) is a glyph of its own
        // that also says ❤, and had a second picture. egui keeps one glyph
        // per character, so the text tells which character each glyph is.
        let mut chars = out.galley.text().chars();
        for placed in &out.galley.rows {
            let mid_y = out.galley_pos.y + placed.pos.y + placed.row.size.y / 2.0;
            let visible = mid_y + picture_side >= out.text_clip_rect.top() && mid_y - picture_side <= out.text_clip_rect.bottom();
            for (g, c) in placed.row.glyphs.iter().zip(&mut chars) {
                if !visible || !self.has(c) {
                    continue;
                }
                if let Some(t) = self.texture(ui.ctx(), c) {
                    let mid_x = out.galley_pos.x + placed.pos.x + g.pos.x + g.advance_width / 2.0;
                    let size = t.size_vec2() * (picture_side / t.size_vec2().max_elem());
                    painter.image(
                        t.id(),
                        egui::Rect::from_center_size(egui::pos2(mid_x, mid_y), size),
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        crate::ui::widgets::PICTURE_TINT,
                    );
                }
            }
            if placed.ends_with_newline {
                chars.next(); // egui omits a hard newline from the row's glyphs
            }
        }
        out
    }

    /// A text already laid out by egui, painted with its colour emoji.
    ///
    /// egui's text only draws glyphs with an outline, so a colour emoji is
    /// the "no glyph" square ([`Emoji::has`] is the font of pictures). The
    /// glyph is made transparent and the picture drawn over it, as
    /// `text_field` does for a field: the galley, its wrapping and the
    /// character boxes its callers use stay the ones egui laid out (the
    /// nearby chat lines above the bar, #5097).
    ///
    /// `alpha` fades the pictures; a caller whose painter is already faded
    /// (`Painter::multiply_opacity`) passes 1.0.
    pub fn paint_galley(
        &mut self,
        painter: &egui::Painter,
        origin: egui::Pos2,
        galley: std::sync::Arc<egui::Galley>,
        size: f32,
        color: egui::Color32,
        alpha: f32,
    ) {
        self.paint_galley_shadowed(painter, origin, galley, size, color, alpha, None);
    }

    /// [`Emoji::paint_galley`] with a drop shadow under the text: the same
    /// galley offset by `shadow.0` in the colour `shadow.1`, drawn first
    /// and without the "no glyph" squares of the pictures (the floating
    /// text of objects, `floating_text::paint`).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_galley_shadowed(
        &mut self,
        painter: &egui::Painter,
        origin: egui::Pos2,
        galley: std::sync::Arc<egui::Galley>,
        size: f32,
        color: egui::Color32,
        alpha: f32,
        shadow: Option<(egui::Vec2, egui::Color32)>,
    ) {
        // `cleared`: squares made transparent under the pictures, which the
        // shadow's colour must not bring back
        let paint = |galley: std::sync::Arc<egui::Galley>, cleared: bool| {
            if let Some((offset, shade)) = shadow {
                let under = if cleared { without_cleared(&galley) } else { galley.clone() };
                painter.galley_with_override_text_color(origin + offset, under, shade);
            }
            painter.galley(origin, galley, color);
        };
        let alpha = alpha.clamp(0.0, 1.0);
        if !self.available() || alpha <= 0.0 {
            paint(galley, false);
            return;
        }
        let s = emoji_side(size) * super::fonts::scale(painter.ctx());
        let full = s * painter.ctx().pixels_per_point() > DECODED as f32;
        // The glyphs egui keeps are one per character (as `text_field`
        // relies on); the glyph's `chr` alone cannot tell the variation
        // selector of ❤️ from the heart it points at. A row's hard newline
        // is not one of the row's glyphs.
        let mut pictures = Vec::new();
        let mut clears = Vec::new();
        let mut chars = galley.text().chars();
        for (row, placed) in galley.rows.iter().enumerate() {
            for (i, glyph) in placed.row.glyphs.iter().enumerate() {
                let Some(c) = chars.next() else { break };
                if galley.elided && glyph.chr == '…' && c != '…' {
                    continue;
                }
                let picture = !joins_previous(c) && self.has(c);
                if picture {
                    pictures.push((
                        c,
                        egui::pos2(
                            origin.x + placed.pos.x + glyph.pos.x + glyph.advance_width * 0.5,
                            origin.y + placed.pos.y + placed.row.size.y * 0.5,
                        ),
                        // no wider than the glyph's cell: the picture would
                        // cover the colon or letter after the name (a line
                        // above the bar)
                        glyph.advance_width,
                    ));
                }
                if picture || joins_previous(c) {
                    clears.push((row, i));
                }
            }
            if placed.ends_with_newline {
                chars.next();
            }
        }
        if pictures.is_empty() {
            paint(galley, false);
            return;
        }
        // the square egui drew under each picture, made invisible (its
        // vertices alone: the row and every character box stay put)
        let mut galley = galley;
        {
            let galley = std::sync::Arc::make_mut(&mut galley);
            for (row, i) in clears {
                let Some(placed) = galley.rows.get_mut(row) else { continue };
                let row = std::sync::Arc::make_mut(&mut placed.row);
                let end = row.visuals.glyph_vertex_range.end as u32;
                let Some(glyph) = row.glyphs.get(i) else { continue };
                let to = row.glyphs.get(i + 1).map_or(end, |next| next.first_vertex);
                for v in row
                    .visuals
                    .mesh
                    .vertices
                    .get_mut(glyph.first_vertex as usize..to as usize)
                    .unwrap_or_default()
                {
                    v.color = egui::Color32::TRANSPARENT;
                }
            }
        }
        paint(galley, true);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        for (c, at, advance) in pictures {
            if let Some(t) = self.texture_sized(painter.ctx(), c, full) {
                let side = if advance > 0.0 { s.min(advance) } else { s };
                painter.image(
                    t.id(),
                    egui::Rect::from_center_size(at, egui::vec2(side, side)),
                    uv,
                    super::widgets::PICTURE_TINT.gamma_multiply(alpha),
                );
            }
        }
    }

    /// A clickable emoji in the rect of `resp`, the picker's and the recent
    /// row's: the pill under the pointer, the picture, a small star on a
    /// `favorite`, its shortcode. Also whether its right-click menu asked to
    /// add it to the favourites or remove it. That menu is the emoji's
    /// alone: in the chat bar it does not end with the chat block's settings
    /// (the human's request, 2026-11-27).
    fn cell(&mut self, ui: &egui::Ui, p: &Palette, c: char, favorite: bool, resp: egui::Response) -> (egui::Response, bool) {
        let rect = resp.rect;
        if resp.hovered() {
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
        }
        if let Some(t) = self.texture(ui.ctx(), c) {
            // keep the image's proportions: the 2D font's bitmaps are wider
            // than tall (136 × 128)
            let slot = rect.shrink(3.0);
            let size = t.size_vec2();
            let ir = egui::Rect::from_center_size(slot.center(), size * (slot.width() / size.x).min(slot.height() / size.y));
            ui.painter().image(
                t.id(),
                ir,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                crate::ui::widgets::PICTURE_TINT,
            );
        }
        if favorite && let Some(t) = super::icons::global("star-filled") {
            let star = egui::Rect::from_min_size(rect.right_bottom() - egui::Vec2::splat(10.0), egui::Vec2::splat(9.0));
            ui.painter().image(
                t.id(),
                star,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                p.amber,
            );
        }
        let mut toggle = false;
        {
            let _alone = super::toolbar::native_context::Outside::new(ui.ctx());
            super::menu::context_menu(&resp, p, |ui| {
                toggle = super::menu::check(ui, p, "star-filled", aurora_i18n::tr!("ui-emoji-favorite"), favorite, true);
            });
        }
        // tooltip: shortcode to type it in chat
        let s = c.to_string();
        let info = emojis::get(&s).or_else(|| emojis::get(&format!("{s}\u{FE0F}")));
        let resp = match info {
            Some(e) => match e.shortcode() {
                Some(code) => resp.on_hover_text(format!(":{code}:  {}", e.name())),
                None => resp.on_hover_text(e.name()),
            },
            None => resp,
        };
        (resp, toggle)
    }

    /// Emoji picker grid. Opened, its search takes the keyboard (typing
    /// filters at once) and keeps it while nothing else has it; Escape is
    /// taken here, before the search field or anything after the picker sees
    /// it, and returned for the caller to close the picker.
    /// `favorites` are the account's: their stars and the star tab.
    pub fn picker(&mut self, ui: &mut egui::Ui, p: &Palette, icons: &super::icons::Icons, favorites: &[char]) -> Picked {
        let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let opened = self.shown_pass.is_none_or(|last| last + 1 < pass);
        self.shown_pass = Some(pass);
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(OPEN_ID), pass));
        let escape = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if !self.available() {
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("ui-emoji-noto-emoji-font-not-found"))
                    .size(12.0)
                    .color(p.muted),
            );
            return Picked {
                escape,
                ..Picked::default()
            };
        }
        let mut chosen = None;
        let mut favorite = None;
        ui.horizontal(|ui| {
            let favorites_tab = [(aurora_i18n::tr!("ui-emoji-favorites"), "star-filled")];
            let tabs = categories().iter().map(|(label, icon, _)| (*label, *icon)).chain(favorites_tab);
            for (i, (label, icon)) in tabs.enumerate() {
                let sel = self.tab == i;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
                if sel {
                    ui.painter()
                        .rect_filled(rect, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.3));
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
                }
                if let Some(t) = icons.get(icon) {
                    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
                    ui.painter().image(
                        t.id(),
                        r,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        if sel { p.ink } else { p.muted },
                    );
                }
                if resp.on_hover_text(label).clicked() {
                    self.tab = i;
                }
            }
        });
        let search = crate::ui::widgets::search_text_edit(ui, p, &mut self.query, |edit| {
            edit.id(egui::Id::unique(SEARCH_ID))
                .hint_text(aurora_i18n::tr!("ui-emoji-search-emoji-name-or-code"))
                .desired_width(f32::INFINITY)
        });
        // (a click on a tab or a picture leaves the keyboard nowhere: back
        // to the search, so typing still filters)
        if opened || ui.ctx().memory(|m| m.focused().is_none()) {
            search.request_focus();
        }
        crate::ui::widgets::divider(ui, p);
        let q = self.query.trim().trim_matches(':').to_lowercase();
        let on_favorites = q.is_empty() && self.tab == FAVORITES_TAB;
        let list: Vec<char> = if on_favorites {
            favorites.iter().copied().filter(|c| self.in_font(*c)).collect()
        } else if q.is_empty() {
            self.lists.get(self.tab).cloned().unwrap_or_default()
        } else {
            // search every category: English Unicode name and gemoji shortcodes
            let face = self.face.as_ref();
            emojis::iter()
                .filter(|e| e.skin_tone().is_none_or(|t| t == emojis::SkinTone::Default))
                .filter(|e| e.name().to_lowercase().contains(&q) || e.shortcodes().any(|s| s.contains(&q)))
                .filter_map(|e| single_char(e.as_str()))
                .filter(|c| face.is_some_and(|f| f.glyph_index(*c).is_some()))
                .take(400)
                .collect()
        };
        let cols = 9usize;
        let cell = 30.0;
        let rows = list.len().div_ceil(cols);
        crate::ui::scroll_area::ScrollArea::vertical()
            .max_height(220.0)
            // a short list of favourites leaves the tabs under the pointer
            .auto_shrink([false, !on_favorites])
            .show_rows(ui, cell, rows, |ui, range| {
                if on_favorites && list.is_empty() {
                    ui.label(
                        egui::RichText::new(aurora_i18n::tr!("ui-emoji-no-favorites"))
                            .size(12.0)
                            .color(p.muted),
                    );
                }
                for r in range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for c in list.iter().skip(r * cols).take(cols) {
                            let (_, resp) = ui.allocate_exact_size(egui::vec2(cell, cell), egui::Sense::click());
                            let (resp, toggle) = self.cell(ui, p, *c, favorites.contains(c), resp);
                            if resp.clicked() {
                                chosen = Some(*c);
                            }
                            if toggle {
                                favorite = Some(*c);
                            }
                        }
                    });
                }
            });
        Picked { chosen, escape, favorite }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::elide_tests::Frames;

    #[test]
    fn the_favorites_tab_follows_the_categories() {
        assert_eq!(categories().len(), FAVORITES_TAB);
    }

    /// On the emoji list, they are pictures in chat, as in Firestorm and
    /// Alchemy (#6686), and text in a script's dialog. The Symbols tab offers them, so they can
    /// become favourites: they must stay reachable, or a favourite could never
    /// be removed.
    #[test]
    fn listed_symbols_are_pictures_in_chat_and_stay_in_the_favorites() {
        let mut emoji = Emoji::load();
        for c in ['©', '®', '™', '‼', '⁉', 'ℹ'] {
            assert!(emoji.has(c), "{c} is a picture in chat");
            assert!(!emoji.script_dialog(|e| e.has(c)), "{c} is text in a script's dialog");
            assert!(emoji.in_font(c), "{c} is a picture in the picker");
        }
        // not emoji alone: a keycap's digit and its mark, a letter, a triangle
        for c in ['1', '#', '*', 'a', '\u{20E3}', '⏴', '►'] {
            assert!(!emoji.has(c), "{c:?} is text");
        }
    }

    /// #6686: a script's dialog draws the symbols its text fonts have as
    /// text, as Firestorm does (▶ and ◀ as "next" / "back" buttons), where
    /// chat draws them as pictures; the variation selectors change nothing,
    /// as there.
    #[test]
    fn a_script_dialog_draws_text_symbols_as_text() {
        let mut emoji = Emoji::load();
        for c in ['▶', '◀', '✔', '✖', '♥', '☺', '↔', '⌚', '☕', '⚡', '❤'] {
            assert!(emoji.has(c), "{c} is a picture in chat");
            assert!(!emoji.script_dialog(|e| e.has(c)), "{c} is text in a script's dialog");
        }
        // no text font of Firestorm has them, or from U+1F000: pictures in both
        for c in [
            '⭐', '⏱', '⏩', '❓', '❗', '⚽', '⛔', '✅', '✨', '❌', '➕', '⏰', '😀', '🔥', '🕊', '🌡',
        ] {
            assert!(emoji.has(c), "{c} is a picture in chat");
            assert!(emoji.script_dialog(|e| e.has(c)), "{c} is a picture in a script's dialog");
        }
        for c in SCRIPT_PICTURES {
            assert!(emoji.in_font(c), "{c} has a picture in the font");
        }
        assert!(!emoji.script, "the dialog's rule ends with it");
        assert_eq!(painted("▶ 25B6", true).0, 0, "a button's triangle is text");
        assert_eq!(painted("▶\u{FE0F} +FE0F", true).0, 0, "U+FE0F does not change it");
        assert_eq!(painted("✅\u{FE0E} 😀\u{FE0E}", true).0, 2, "nor does U+FE0E");
        assert_eq!(painted("▶ ◀", false).0, 2, "pictures in chat");
        assert!(emoji.only_emoji("▶\u{FE0E}"), "U+FE0E is no character of its own");
    }

    /// The dialog of a hunting game's HUD, asked for on the feedback board with
    /// a picture of it: the emoji of each line is in colour, its stars and
    /// arrows are text.
    #[test]
    fn a_hud_dialog_shows_each_of_its_emoji_in_colour() {
        for line in [
            "🔰 Net",
            "🔆 Mode",
            "🍯 Nectar",
            "🧪 Potion",
            "🦋 Companion",
            "⏱\u{FE0F} Hunt Time",
            "⭐ XP",
            "💎 Value",
            "🔺 Don't Click",
            "🐝",
            "🔧 Net Options",
        ] {
            assert_eq!(painted(line, true).0, 1, "{line}");
        }
        assert_eq!(painted("☆ Next Hunt ☆ → ←", true).0, 0, "text symbols");
    }

    /// A script's dialog draws no emoji as a missing glyph: one that no text
    /// face of every install has is a picture, as Firestorm's
    /// `LLFontFreetype::addGlyph` takes it from its emoji font last.
    #[test]
    fn a_script_dialog_draws_no_emoji_as_a_missing_glyph() {
        let mut emoji = Emoji::load();
        for c in ['⏯', '❣', '✍', '⛰'] {
            assert!(emoji.script_dialog(|e| e.has(c)), "{c} has no text glyph: a picture");
        }
        for c in SCRIPT_PICTURES {
            assert!(emoji.dialog_pictures.contains(&c), "{c} stays a picture");
        }
        assert!(!emoji.dialog_pictures.contains(&'▶'), "a text face has the triangle");
        assert!(emoji.dialog_pictures.is_sorted(), "sorted for the search");
    }

    /// A picture is copied with the selectors and joiners that follow it,
    /// though nothing draws them: copied and pasted, ❤️ and 😀︎ stay what
    /// they were, and a sequence keeps its joiners.
    #[test]
    fn a_picture_is_copied_with_its_selectors_and_joiners() {
        let text = "\u{1F600}\u{FE0E} x \u{2764}\u{FE0F}\u{200D}\u{1F525} end";
        assert_eq!(&text[..with_joiners(text, 4)], "\u{1F600}\u{FE0E}");
        let heart = text.find('\u{2764}').expect("the heart");
        assert_eq!(&text[heart..with_joiners(text, heart + 3)], "\u{2764}\u{FE0F}\u{200D}");
        let fire = text.find('\u{1F525}').expect("the fire");
        assert_eq!(with_joiners(text, fire + 4), fire + 4, "nothing joins the space after it");
        assert_eq!(with_joiners(text, text.len()), text.len());
    }

    /// A conversation's line drawn by `inline`, in a script's dialog or not:
    /// what it records for the selection and the copy, and the texts it
    /// paints.
    fn drawn(text: &str, script: bool) -> (crate::ui::chat::select::Row, Vec<String>) {
        let mut frames = Frames::new();
        let mut emoji = Emoji::load();
        let draw = |frames: &mut Frames, emoji: &mut Emoji| {
            let texts = frames.run(Vec::new(), |ui| {
                crate::ui::chat::select::row(ui, 1, None, true, |ui| {
                    let mut line = |emoji: &mut Emoji| emoji.inline(ui, text, 13.0, egui::Color32::WHITE, false);
                    if script { emoji.script_dialog(line) } else { line(emoji) }
                });
            });
            (crate::ui::chat::select::take_drawn(), texts)
        };
        // two passes: a picture's texture is only ready for the second one
        draw(&mut frames, &mut emoji);
        let (mut rows, texts) = draw(&mut frames, &mut emoji);
        assert_eq!(rows.len(), 1, "one line drawn");
        (rows.remove(0), texts.into_iter().map(|t| t.source).collect())
    }

    /// A line records every character of the message for its copy, the
    /// selectors and joiners nothing draws included, after a picture or a
    /// letter.
    #[test]
    fn a_line_records_its_selectors_for_the_copy() {
        for text in [
            "\u{1F600}\u{FE0E} x \u{1F525} end",
            "\u{2764}\u{FE0F}\u{200D}\u{1F525} and 1\u{FE0F}\u{20E3}",
            "\u{25B6}\u{FE0E} next \u{25C0}\u{FE0F} back",
        ] {
            assert_eq!(drawn(text, false).0.text, text, "in chat");
            assert_eq!(drawn(text, true).0.text, text, "in a script's dialog");
        }
    }

    /// A drag over a symbol drawn as text copies the selector after it,
    /// which nothing draws: the symbol's end is after it.
    #[test]
    fn a_drag_over_a_symbol_copies_its_selector() {
        use crate::ui::chat::select;
        let rows = [drawn("\u{25B6}\u{FE0E}", true).0];
        let (start, text) = select::hit(&rows, rows[0].rect.left_center()).expect("the symbol's start");
        let end_pos = rows[0].rect.right_center() - egui::vec2(0.5, 0.0);
        let (end, _) = select::hit(&rows, end_pos).expect("the symbol's end");
        assert_eq!((start.at, end.at), (0, 2), "the selector is inside the drag");
        let mut selection = select::Selection::default();
        selection.start_at(start, text);
        selection.extend_to(end, text);
        assert_eq!(selection.copy_text([1], |_| (String::new(), String::new())), "\u{25B6}\u{FE0E}");
    }

    /// A double click on a word or a symbol drawn as text selects it with
    /// the selector after it, from either half of its characters: never the
    /// selector alone, nor the word before a punctuation mark.
    #[test]
    fn a_double_click_selects_a_word_with_its_selector() {
        use crate::ui::chat::select;
        // the text, what its first and its last character select
        for (text, first, last) in [
            ("hello\u{FE0E}", 0..6, 0..6),
            ("\u{25BA}\u{FE0F}", 0..2, 0..2),
            ("a!\u{FE0E}", 0..1, 1..3),
        ] {
            let rows = [drawn(text, false).0];
            let r = rows[0].rect;
            for (x, whole) in [(r.left() + 1.0, first), (r.right() - 0.5, last)] {
                let (_, range, _) = select::word_at(&rows, egui::pos2(x, r.center().y)).expect("the word");
                assert_eq!(range, whole, "{text:?} at {x}");
            }
        }
    }

    /// A zero-width joiner between two letters stays in their run, which
    /// egui shapes whole and draws no joiner in, even on a line that has a
    /// picture.
    #[test]
    fn a_joiner_between_letters_stays_in_their_run() {
        let text = "\u{0628}\u{200D}\u{0628} \u{1F600}";
        let (row, texts) = drawn(text, false);
        assert_eq!(row.text, text);
        assert!(texts.iter().any(|t| t.contains("\u{0628}\u{200D}\u{0628}")), "one run: {texts:?}");
    }

    fn escape() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Emoji alone, spaces and variation selectors aside, up to the limit:
    /// large; any letter, digit or punctuation, or too many: the text's size.
    #[test]
    fn only_emoji_messages_are_large() {
        let emoji = Emoji::load();
        for text in ["😀", " 😀 ", "😀😂👍", "❤️", "❤\u{FE0F} 🔥", "👍🏽", &"🎉".repeat(JUMBO_MAX)] {
            assert!(emoji.only_emoji(text), "{text:?} is emoji alone");
            assert_eq!(emoji.message_size(text, 13.5), 13.5 * JUMBO_SCALE);
        }
        for text in ["", "   ", "hi 😀", "😀!", "1", ":)", "😀 a", &"🎉".repeat(JUMBO_MAX + 1)] {
            assert!(!emoji.only_emoji(text), "{text:?} is not emoji alone");
            assert_eq!(emoji.message_size(text, 13.5), 13.5);
        }
    }

    /// The emoji pictures `text_field` paints for `text`, and the characters
    /// of its laid-out glyphs.
    fn field_pictures(text: &str) -> (usize, Vec<char>) {
        let ctx = egui::Context::default();
        let mut emoji = Emoji::load();
        let mut text = text.to_owned();
        let mut glyphs = Vec::new();
        let mut pictures = 0;
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    let out = emoji.text_field(ui, &mut text, |edit| edit.desired_width(400.0));
                    glyphs = out.galley.rows.iter().flat_map(|r| r.row.glyphs.iter().map(|g| g.chr)).collect();
                },
            );
            pictures = output
                .shapes
                .iter()
                .filter(|s| matches!(&s.shape, egui::epaint::Shape::Mesh(m) if m.texture_id != egui::TextureId::default()))
                .count();
            output.textures_delta.clear();
        }
        (pictures, glyphs)
    }

    /// ❤️ is U+2764 and its variation selector: one picture, as 😀.
    #[test]
    fn the_field_draws_one_picture_per_emoji() {
        for (text, expected) in [
            ("a 😀 :b", 1),
            ("a\n✌️ b ❤️", 2),
            ("a \u{2764}\u{FE0F} :b", 1),
            ("\u{2764}\u{FE0F}\u{2764}\u{FE0F}", 2),
            ("\u{2764} x", 1),
            ("\u{2764}\u{FE0E} \u{1F600}\u{FE0E}", 2),
        ] {
            let (pictures, glyphs) = field_pictures(text);
            assert_eq!(pictures, expected, "{text:?}: glyphs {glyphs:?}");
        }
    }

    /// The pictures of a preview row drawn by `elided_row`, and what the
    /// text beside them shows.
    fn row(text: &str, width: f32) -> (usize, bool, String) {
        let mut frames = Frames::new();
        let mut emoji = Emoji::load();
        let mut cut = false;
        let draw = |frames: &mut Frames, emoji: &mut Emoji, cut: &mut bool| {
            frames.shapes(Vec::new(), |ui| {
                *cut = emoji.elided_row(
                    ui,
                    text,
                    egui::FontId::proportional(11.0),
                    egui::Color32::WHITE,
                    egui::pos2(0.0, 10.0),
                    width,
                );
            })
        };
        // two passes: a picture's texture is only ready for the second one
        draw(&mut frames, &mut emoji, &mut cut);
        let shapes = draw(&mut frames, &mut emoji, &mut cut);
        let textured = |shape: &egui::Shape| match shape {
            // `painter.image` (a mesh), `Image::paint_at` (a textured rect)
            egui::epaint::Shape::Mesh(m) => m.texture_id != egui::TextureId::default(),
            egui::epaint::Shape::Rect(r) => r.brush.as_ref().is_some_and(|b| b.fill_texture_id != egui::TextureId::default()),
            _ => false,
        };
        let pictures = shapes.iter().filter(|s| textured(s)).count();
        let shown = shapes
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::Text(t) => Some(
                    t.galley
                        .rows
                        .iter()
                        .flat_map(|r| r.row.glyphs.iter().map(|g| g.chr))
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect();
        (pictures, cut, shown)
    }

    /// A preview shows its emoji as pictures (not the square egui's fonts
    /// draw for one they lack, #4974), and cuts a long text as the plain
    /// path does.
    #[test]
    fn a_preview_draws_its_emoji_as_pictures() {
        let loaded = Emoji::load();
        assert!(loaded.available(), "the emoji font is loaded");
        assert!(loaded.has('🫶'), "the font draws the heart hands");
        assert_eq!(row("Anya : 🫶", 200.0).0, 1, "the heart hands is a picture");
        assert_eq!(row("🫶", 200.0).0, 1, "an emoji alone too");
        let (pictures, cut, shown) = row("Anya : 🫶", 20.0);
        assert!(cut, "the text is cut");
        assert_eq!(pictures, 0, "the emoji did not fit");
        assert!(shown.ends_with('…'), "the cut text ends with an ellipsis: {shown:?}");
        // cut at a picture: those that fit, then the ellipsis in the room kept for it
        let (pictures, cut, shown) = row("🫶🫶🫶🫶🫶🫶🫶🫶🫶🫶", 40.0);
        assert!(cut, "the row of pictures is cut");
        assert!((1..10).contains(&pictures), "the pictures that fit: {pictures}");
        assert_eq!(shown, "…", "the ellipsis follows the last picture");
        assert_eq!(row("plain words", 200.0).0, 0, "no emoji, no picture");
    }

    /// Opened, the picker's search has the keyboard and what is typed
    /// filters; Escape is the picker's alone (nothing drawn after it sees
    /// the key) and the search keeps its text; opened again, the search takes
    /// the keyboard again.
    #[test]
    fn the_search_takes_the_keyboard_and_escape_is_the_pickers() {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = Emoji::load();
        let field = egui::Id::unique("field");
        let mut text = String::new();
        let mut frame = |frames: &mut Frames, emoji: &mut Emoji, open: bool, events: Vec<egui::Event>| {
            let mut picked = Picked::default();
            let mut seen_after = false;
            frames.run(events, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(field));
                if open {
                    picked = emoji.picker(ui, &p, &icons, &[]);
                }
                seen_after = ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
            (picked, seen_after)
        };
        frames.ctx.memory_mut(|m| m.request_focus(field));
        frame(&mut frames, &mut emoji, false, vec![]);
        // opened: the search has the keyboard and typing filters
        frame(&mut frames, &mut emoji, true, vec![]);
        frame(&mut frames, &mut emoji, true, vec![]);
        assert!(frames.ctx.memory(|m| m.has_focus(egui::Id::unique(SEARCH_ID))));
        assert!(picker_open(&frames.ctx));
        frame(&mut frames, &mut emoji, true, vec![egui::Event::Text("heart".into())]);
        assert_eq!(emoji.query, "heart");
        // Escape: returned, consumed, the search unchanged
        let (picked, seen_after) = frame(&mut frames, &mut emoji, true, vec![escape()]);
        assert!(picked.escape && picked.chosen.is_none());
        assert!(!seen_after, "Escape reached what is drawn after the picker");
        assert_eq!(emoji.query, "heart");
        // closed, then opened again: the keyboard goes to the search again
        frames.ctx.memory_mut(|m| m.request_focus(field));
        frame(&mut frames, &mut emoji, false, vec![]);
        frame(&mut frames, &mut emoji, false, vec![]);
        assert!(!picker_open(&frames.ctx));
        assert!(frames.ctx.memory(|m| m.has_focus(field)));
        frame(&mut frames, &mut emoji, true, vec![]);
        frame(&mut frames, &mut emoji, true, vec![]);
        assert!(frames.ctx.memory(|m| m.has_focus(egui::Id::unique(SEARCH_ID))));
    }

    /// The pictures `paint_galley` draws for a text laid out by egui, and the
    /// characters of its galley (which must stay the text's).
    fn painted_galley(text: &str) -> (usize, String) {
        painted(text, false)
    }

    /// `painted_galley`, in a script's dialog (its buttons) or not.
    fn painted(text: &str, script: bool) -> (usize, String) {
        let mut frames = Frames::new();
        let mut emoji = Emoji::load();
        let mut shown = String::new();
        let draw = |frames: &mut Frames, emoji: &mut Emoji, shown: &mut String| {
            frames.shapes(Vec::new(), |ui| {
                let galley = crate::ui::bidi::no_wrap(ui.ctx(), text.to_owned(), egui::FontId::proportional(13.0), egui::Color32::WHITE);
                shown.clear();
                shown.push_str(galley.text());
                let paint = |emoji: &mut Emoji| emoji.paint_galley(ui.painter(), egui::Pos2::ZERO, galley, 13.0, egui::Color32::WHITE, 1.0);
                if script { emoji.script_dialog(paint) } else { paint(emoji) }
            })
        };
        // two passes: a picture's texture is only ready for the second one
        draw(&mut frames, &mut emoji, &mut shown);
        let shapes = draw(&mut frames, &mut emoji, &mut shown);
        let textured = |shape: &egui::Shape| match shape {
            egui::epaint::Shape::Mesh(m) => m.texture_id != egui::TextureId::default(),
            egui::epaint::Shape::Rect(r) => r.brush.as_ref().is_some_and(|b| b.fill_texture_id != egui::TextureId::default()),
            _ => false,
        };
        (shapes.iter().filter(|s| textured(s)).count(), shown.clone())
    }

    /// A text egui laid out (a nearby-chat toast, #5097) shows its emoji as
    /// pictures, and keeps the characters of its galley for the link and
    /// sender boxes its callers take from it.
    #[test]
    fn a_laid_out_line_draws_its_emoji_as_pictures() {
        let loaded = Emoji::load();
        assert!(loaded.available(), "the emoji font is loaded");
        assert!(loaded.has('🫶'), "the font draws the heart hands");
        assert_eq!(painted_galley("Anya : 🫶").0, 1, "the heart hands is a picture");
        assert_eq!(painted_galley("🫶").0, 1, "an emoji alone too");
        assert_eq!(painted_galley("plain words").0, 0, "no emoji, no picture");
        assert_eq!(painted_galley("❤️").0, 1, "the variation selector is not a second picture");
        assert_eq!(painted_galley("😀 a 😀").0, 2, "one picture per emoji");
        let (pictures, shown) = painted_galley("مرحبا 😀");
        assert_eq!(pictures, 1, "an emoji in a right-to-left line");
        assert!(
            shown.contains("مرحبا") && shown.contains('😀'),
            "the laid-out characters stay the text's: {shown:?}"
        );
    }
    /// The floating text's shadow (#4832) does not bring back the square
    /// under a picture: its glyph there is folded away, while the letters
    /// keep their shadow; the picture is drawn once.
    #[test]
    fn a_shadowed_text_draws_its_emoji_without_their_squares() {
        let mut frames = Frames::new();
        let mut emoji = Emoji::load();
        let draw = |frames: &mut Frames, emoji: &mut Emoji| {
            frames.shapes(Vec::new(), |ui| {
                let galley = crate::ui::bidi::no_wrap(ui.ctx(), "A 🟥".to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE);
                let shadow = Some((egui::vec2(1.0, 1.0), egui::Color32::BLACK));
                emoji.paint_galley_shadowed(ui.painter(), egui::Pos2::ZERO, galley, 12.0, egui::Color32::WHITE, 1.0, shadow);
            })
        };
        draw(&mut frames, &mut emoji);
        let shapes = draw(&mut frames, &mut emoji);
        let texts: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2, "the shadow, then the text");
        let glyphs = |t: &egui::epaint::TextShape| -> Vec<Vec<egui::epaint::Vertex>> {
            t.galley
                .rows
                .iter()
                .flat_map(|placed| {
                    let row = &placed.row;
                    let v = &row.visuals.mesh.vertices;
                    let end = row.visuals.glyph_vertex_range.end as u32;
                    row.glyphs
                        .iter()
                        .enumerate()
                        .map(|(i, g)| {
                            let to = row.glyphs.get(i + 1).map_or(end, |next| next.first_vertex);
                            v[g.first_vertex as usize..to as usize].to_vec()
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let (shadow, text) = (glyphs(texts[0]), glyphs(texts[1]));
        assert!(texts[0].override_text_color.is_some() && texts[1].override_text_color.is_none());
        // "A", the space, the square
        let square = text.iter().rposition(|g| !g.is_empty()).expect("the square's glyph");
        assert!(
            text[square].iter().all(|v| v.color == egui::Color32::TRANSPARENT),
            "the square is hidden"
        );
        assert!(
            shadow[square].iter().all(|v| v.pos == egui::Pos2::ZERO),
            "the square's shadow is folded away"
        );
        let area = |g: &[egui::epaint::Vertex]| {
            let r = egui::Rect::from_points(&g.iter().map(|v| v.pos).collect::<Vec<_>>());
            r.width() * r.height()
        };
        assert!(area(&shadow[0]) > 0.0, "the letter keeps its shadow");
        let pictures = shapes
            .iter()
            .filter(|shape| match shape {
                egui::Shape::Mesh(m) => m.texture_id != egui::TextureId::default(),
                egui::Shape::Rect(r) => r.brush.as_ref().is_some_and(|b| b.fill_texture_id != egui::TextureId::default()),
                _ => false,
            })
            .count();
        assert_eq!(pictures, 1, "the square drawn as a picture");
    }
}
