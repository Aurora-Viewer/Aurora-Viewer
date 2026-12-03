//! The documentation pane at the right of the source: what the catalogue in
//! use says of one name, read from `reference` (the region's syntax, or the
//! bundled one; SLua's for a Lua script). Nothing is fetched and nothing is
//! invented: a name the catalogue gives no description of keeps none.

use super::Lang;

use super::reference::{self, Entry};
use super::settings::ScriptSettings;
use crate::theme::Palette;
use crate::ui::{menu, widgets};
use egui::{RichText, Vec2};

/// The width of the pane when the reader has not dragged it, and the least it
/// takes.
pub(super) const WIDTH: f32 = 288.0;
pub(super) const MIN_WIDTH: f32 = 200.0;
/// The most of the window the pane takes, dragged.
pub(super) const WIDEST: f32 = 0.45;
/// The room the list of names is given, above the help of the one in front:
/// five rows of it, of the tree's own height.
const LIST: f32 = 120.0;
/// The text column of the pane: the names of its list and the help under them
/// start this far in from its edge, as the field's own text does.
const INSET: f32 = 9.0;
/// The card's own margin, as `inventory::tree::frame` draws it: the plus keeps
/// it at the strip's right end and the field's row its inset from it.
const EDGE: f32 = 4.0;
/// A row of the names' list, the tree's own.
const ROW: f32 = 24.0;
/// The size of the pane's smallest text: the kind of an entry, a parameter,
/// a note.
const SMALL: f32 = 11.0;
/// The size of a paragraph of the help, a point over the smallest.
const TEXT: f32 = 11.5;
/// The size of a signature, in the palette's code colour.
const CODE: f32 = 12.0;
/// The air between two groups of the help: its first lines, its parameters,
/// and the wiki's link at its end.
const GROUP: f32 = 10.0;
/// The buttons of the strip -- the plus and the one that lists every tab when
/// they do not fit -- at the size the open scripts' strip draws its own, and
/// the most of itself a name takes before it is cut.
const BUTTON: f32 = 24.0;
const NAME_ROOM: f32 = 74.0;

/// What the pane has read in a window: the tabs the reader opened, the name in
/// front, and the field that filters the catalogue. A tab holds one name at a
/// time: reading another name reads it into the tab in front, and only the
/// strip's plus makes another.
#[derive(Default)]
pub(super) struct Docs {
    /// The name each tab holds; empty for a tab the reader just made.
    open: Vec<String>,
    /// The one in front.
    active: usize,
    /// The name the list last scrolled to: the tab that comes to the front
    /// brings its row into sight, and a reader who scrolls away stays there.
    scrolled: Option<String>,
    filter: String,
}

/// What a click on the strip asked for.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum TabAction {
    #[default]
    None,
    Open(usize),
    Close(usize),
    CloseOthers(usize),
    CloseAll,
    New,
}

impl Docs {
    /// Reads `name` into the tab in front. The first name the reader picks opens
    /// the pane's first tab; another name never opens one -- the strip's plus
    /// does.
    pub(super) fn visit(&mut self, name: &str, lang: Lang) {
        if name.is_empty() || reference::get(name, lang).is_none() {
            return;
        }
        if self.open.is_empty() {
            self.open.push(name.to_owned());
            self.active = 0;
        } else {
            self.open[self.active] = name.to_owned();
        }
    }

    /// The word the caret is on, while the pane follows it: it reads into the tab
    /// in front, and opens none.
    pub(super) fn follow(&mut self, name: &str, lang: Lang) {
        if self.open.is_empty() || name.is_empty() || reference::get(name, lang).is_none() {
            return;
        }
        self.open[self.active] = name.to_owned();
    }

    /// A tab of the reader's own, empty and in front: the strip's plus.
    pub(super) fn new_tab(&mut self) {
        self.open.push(String::new());
        self.active = self.open.len() - 1;
    }

    /// The name in front, when it holds one.
    fn active_name(&self) -> Option<&str> {
        self.open.get(self.active).map(String::as_str).filter(|name| !name.is_empty())
    }

    /// Closes one tab: the one after it takes the front, or the last one at
    /// the strip's end. The strip always keeps one.
    fn close(&mut self, at: usize) {
        if at >= self.open.len() || self.open.len() == 1 {
            return;
        }
        self.open.remove(at);
        if self.open.is_empty() {
            self.active = 0;
        } else if self.active > at {
            self.active -= 1;
        } else if self.active >= self.open.len() {
            self.active = self.open.len() - 1;
        }
    }

    /// Keeps only the tab at `at`.
    fn close_others(&mut self, at: usize) {
        if at >= self.open.len() {
            return;
        }
        let kept = self.open[at].clone();
        self.open.clear();
        self.open.push(kept);
        self.active = 0;
    }

    fn close_all(&mut self) {
        // the strip keeps the tab in front
        if self.open.len() > 1 {
            let kept = self.open.remove(self.active);
            self.open.clear();
            self.open.push(kept);
            self.active = 0;
        }
    }

    /// The strip above the card, on the window's surface as the open scripts'
    /// strip is: a tab for each name the pane holds, drawn with the same pill,
    /// and the plus that makes another, the list of the names the strip cannot
    /// show standing beside it. The tab in front takes the card's own surface
    /// below it; the strip keeps one tab, so there is always one, and its
    /// buttons never leave the card's band.
    fn strip(&mut self, ui: &mut egui::Ui, p: &Palette, card: egui::Rect, background: egui::Color32) {
        let font = widgets::control_font(ui, 12.0);
        let height = ui.spacing().interact_size.y.max(24.0);
        let active = self.active;
        let closable = self.open.len() > 1;
        let mut asked = TabAction::None;
        let (band, _) = ui.allocate_exact_size(Vec2::new(card.width(), height), egui::Sense::hover());
        let labels: Vec<String> = self
            .open
            .iter()
            .map(|name| {
                if name.is_empty() {
                    aurora_i18n::tr!("script-docs-title").to_string()
                } else {
                    name.clone()
                }
            })
            .collect();
        // a name keeps the room of its cross and a readable share of the band
        let name_room = (band.width() - EDGE - BUTTON - 3.0 - NAME_ROOM).max(56.0);
        let widths: Vec<f32> = labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let pill = widgets::TabPill {
                    label: label.as_str(),
                    room: name_room,
                    icon: None,
                    star: None,
                    active: index == active,
                    closable,
                };
                widgets::tab_pill_width(ui, &font, &pill)
            })
            .collect();
        let used = widths.iter().sum::<f32>() + 3.0 * labels.len().saturating_sub(1) as f32;
        let (tabs_room, overflow) = Self::strip_room(band.width(), used);
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(band)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let ui = &mut row;
        ui.spacing_mut().item_spacing.x = 3.0;
        // the plus, at the card's right end, as far in as the card's own margin
        ui.add_space(EDGE);
        let tip = aurora_i18n::tr!("script-docs-new");
        if widgets::icon_button_sized_response(ui, p, "plus", tip, true, BUTTON).clicked() {
            asked = TabAction::New;
        }
        // the names past the room are listed beside the plus, so that neither
        // button leaves the card's band
        if overflow {
            let tip = aurora_i18n::tr!("script-tabs-all");
            let button = widgets::icon_button_sized_response(ui, p, "chevron-down", tip, true, BUTTON);
            let mut chosen = None;
            menu::dropdown(&button, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                for (index, label) in labels.iter().enumerate() {
                    if menu::check(ui, p, "book-filled", label.as_str(), index == active, true) {
                        chosen = Some(index);
                    }
                }
            });
            if let Some(at) = chosen {
                asked = TabAction::Open(at);
            }
        }
        // the tabs take the rest, from the card's left edge: the one in front
        // takes its face, and a strip narrower than they are scrolls to it
        ui.allocate_ui_with_layout(
            Vec2::new(tabs_room, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("script_docs_tabs")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .auto_shrink([false, true])
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.horizontal(|ui| {
                            for (index, label) in labels.iter().enumerate() {
                                let pill = widgets::TabPill {
                                    label: label.as_str(),
                                    room: name_room,
                                    icon: None,
                                    star: None,
                                    active: index == active,
                                    closable,
                                };
                                let (rect, response, closed) = widgets::tab_pill(ui, p, &pill, height, &font, background);
                                // a narrow strip follows the tab that comes to the front
                                if index == active {
                                    ui.scroll_to_rect(rect, None);
                                }
                                if closed {
                                    asked = TabAction::Close(index);
                                } else if response.clicked() {
                                    asked = TabAction::Open(index);
                                }
                                if closable {
                                    menu::context_menu_of_button(&response, p, |ui| {
                                        if menu::item(ui, p, "x", aurora_i18n::tr!("common-close")) {
                                            asked = TabAction::Close(index);
                                        }
                                        if menu::item(ui, p, "tabs", aurora_i18n::tr!("script-docs-close-others")) {
                                            asked = TabAction::CloseOthers(index);
                                        }
                                        if menu::item(ui, p, "circle-x", aurora_i18n::tr!("script-docs-close-all")) {
                                            asked = TabAction::CloseAll;
                                        }
                                    });
                                }
                            }
                        });
                    });
            },
        );
        match asked {
            TabAction::None => {}
            TabAction::Open(at) => self.active = at,
            TabAction::Close(at) => self.close(at),
            TabAction::CloseOthers(at) => self.close_others(at),
            TabAction::CloseAll => self.close_all(),
            TabAction::New => self.new_tab(),
        }
    }

    /// The room the names have in the strip, and whether they need the list of
    /// them: the plus keeps the card's own margin at the right end, the list
    /// stands beside it, and the tabs take what is left inside the band.
    fn strip_room(band: f32, used: f32) -> (f32, bool) {
        let fits = band - EDGE - BUTTON - 3.0;
        let overflow = used > fits;
        let room = fits - if overflow { BUTTON + 3.0 } else { 0.0 };
        (room.max(40.0), overflow)
    }

    /// Draws the pane, and says whether a setting it shows was changed.
    pub(super) fn pane(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings, lang: Lang) -> bool {
        let mut changed = false;
        // the name a click or Enter asked for, read once the pane is drawn
        let mut go: Option<String> = None;
        // the pane keeps a tab: a window with nothing read shows one, empty
        if self.open.is_empty() {
            self.new_tab();
        }
        // the pane's room, taken before anything is drawn in it; the card fills
        // it, as the tree's panel fills its column: the row's own air keeps it
        // off the source, and the window's edge is its edge
        let card = ui.available_rect_before_wrap();
        // taken before anything is drawn in it
        ui.allocate_exact_size(card.size(), egui::Sense::hover());
        let mut stack = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(card)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let ui = &mut stack;
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
        self.strip(ui, p, card, settings.color(super::settings::ColorRole::Background, p));
        // the strip's row and the card below it touch, as the script tabs touch
        // the source: no air between them, and the card starts where the source
        // does
        super::super::inventory::tree::frame_flush_top(ui, p, |ui| {
            // the panel reaches the window's bottom, as the tree's does
            ui.set_min_height(ui.available_height());
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 6.0);
            // the field and the toggle that makes the pane follow the caret's
            // word share one row: the toggle is the field's own height, so
            // that the pair reads as one control, lit while it follows
            let font = egui::TextStyle::Body.resolve(ui.style());
            let toggle = ui
                .fonts_mut(|fonts| fonts.layout_no_wrap("H".into(), font, egui::Color32::TRANSPARENT))
                .size()
                .y
                + 4.0;
            let room = (ui.available_width() - INSET - toggle - ui.spacing().item_spacing.x).max(80.0);
            let row = ui.horizontal(|ui| {
                ui.add_space(INSET);
                let field = widgets::search_text_edit(ui, p, &mut self.filter, |edit| {
                    edit.desired_width(room).hint_text(aurora_i18n::tr!("script-docs-search-hint"))
                });
                let tip = aurora_i18n::tr!("script-docs-follow-hint");
                let follows = widgets::icon_toggle_sized(ui, p, "current-location-filled", tip, settings.help_follows_cursor, toggle);
                if follows {
                    settings.help_follows_cursor = !settings.help_follows_cursor;
                }
                (field, follows)
            });
            let (field, follows) = row.inner;
            changed |= follows;
            let found = matches(&self.filter, lang);
            // Enter opens the first name the field leaves
            if field.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Some(entry) = found.first()
            {
                go = Some(entry.name.clone());
            }
            widgets::divider(ui, p);
            // the tab in front, after the strip read this frame's clicks: its
            // row comes into sight when it does
            let active = self.active_name().map(str::to_owned);
            let follow = active.as_deref() != self.scrolled.as_deref();
            self.scrolled = active.clone();
            egui::ScrollArea::vertical()
                .id_salt("script_docs_list")
                .max_height(LIST)
                .max_width(ui.available_width())
                .show(ui, |ui| {
                    // the tree's rows, their names on the pane's text column: the
                    // hovered or chosen row is lit across the whole width
                    ui.spacing_mut().interact_size.y = ROW;
                    ui.spacing_mut().button_padding = egui::vec2(INSET, 1.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if found.is_empty() {
                        column(ui, |ui| {
                            widgets::quiet_note(ui, p, aurora_i18n::tr!("script-docs-no-match").as_ref())
                        });
                        return;
                    }
                    for entry in &found {
                        let chosen = active.as_deref() == Some(entry.name.as_str());
                        let row = widgets::search_list_item(ui, chosen, &entry.name);
                        if chosen && follow {
                            ui.scroll_to_rect(row.rect, None);
                        }
                        if row.clicked() {
                            go = Some(entry.name.clone());
                        }
                    }
                });
            widgets::divider(ui, p);
            egui::ScrollArea::vertical()
                .id_salt("script_docs_entry")
                .max_height(ui.available_height())
                .max_width(ui.available_width())
                .show(ui, |ui| {
                    if let Some(entry) = active.as_deref().and_then(|name| reference::get(name, lang)) {
                        if let Some(name) = entry_help(ui, p, entry, lang) {
                            go = Some(name);
                        }
                    } else if let Some(name) = &active {
                        // the language changed under a name the other one writes
                        let said = aurora_i18n::tr!("script-docs-not-found", name = name.as_str());
                        column(ui, |ui| widgets::quiet_note(ui, p, said.as_ref()));
                    } else {
                        column(ui, |ui| widgets::quiet_note(ui, p, aurora_i18n::tr!("script-docs-empty").as_ref()));
                    }
                });
        });
        if let Some(name) = go {
            self.visit(&name, lang);
        }
        changed
    }
}

/// The pane's text column: what `body` draws starts `INSET` in from the pane's
/// edge, as the field's own text does, and takes the rest of the width.
fn column<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(INSET);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
    })
    .inner
}

/// The help of one entry, drawn under the list. Returns the name a click in it
/// asked for, if any.
fn entry_help(ui: &mut egui::Ui, p: &Palette, entry: &Entry, lang: Lang) -> Option<String> {
    let help = help(entry, lang);
    column(ui, |ui| help_body(ui, p, &help, lang))
}

/// The lines of the help: the kind of entry and its type, the signature, what
/// it does, its parameters, then the wiki's page. Its lines sit close, its
/// groups apart.
fn help_body(ui: &mut egui::Ui, p: &Palette, help: &Help, lang: Lang) -> Option<String> {
    let mut go = None;
    ui.spacing_mut().item_spacing.y = 4.0;
    let mut open_page = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(&help.kind).size(SMALL).color(p.muted));
        if let Some(returns) = &help.returns {
            let said = aurora_i18n::tr!("script-docs-returns", returns = returns.as_str());
            ui.label(RichText::new(said).size(SMALL).color(p.muted));
        } else if let Some(type_name) = &help.data_type {
            let said = aurora_i18n::tr!("script-docs-type", type_name = type_name.as_str());
            ui.label(RichText::new(said).size(SMALL).color(p.muted));
        }
        // the examples and the caveats we do not hold are the wiki's, one click
        // away at the row's right end and never fetched here
        let tip = aurora_i18n::tr!("script-help-wiki-page");
        open_page = ui
            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::icon_button_sized(ui, p, "external-link", tip, true, 20.0)
            })
            .inner;
    });
    if open_page {
        ui.ctx().open_url(egui::OpenUrl::new_tab(help.url.clone()));
    }
    if help.deprecated {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(aurora_i18n::tr!("script-docs-deprecated")).size(SMALL).color(p.amber));
            if let Some(replaced) = &help.replaced_by {
                let said = aurora_i18n::tr!("script-docs-use-instead", name = replaced.as_str());
                let text = RichText::new(said).size(SMALL).color(ui.visuals().hyperlink_color);
                let link = ui
                    .add(egui::Label::new(text).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    go = Some(replaced.clone());
                }
            }
        });
    }
    ui.add(egui::Label::new(RichText::new(&help.signature).monospace().size(CODE).color(p.teal)).wrap());
    if let Some(text) = &help.description {
        ui.add_space(2.0);
        if let Some(name) = description(ui, p, text, lang) {
            go = Some(name);
        }
    }
    if !help.parameters.is_empty() {
        ui.add_space(GROUP - 4.0);
        widgets::collapsing(
            ui,
            p,
            "script_docs_parameters",
            aurora_i18n::tr!("script-docs-parameters"),
            true,
            |ui| {
                for (index, parameter) in help.parameters.iter().enumerate() {
                    // the parameters are apart, their own lines close
                    if index > 0 {
                        ui.add_space(2.0);
                    }
                    ui.horizontal(|ui| {
                        if parameter.name.is_empty() {
                            ui.label(RichText::new(&parameter.type_name).size(SMALL).monospace().color(p.teal));
                        } else {
                            ui.label(RichText::new(&parameter.name).size(SMALL).color(p.ink));
                            ui.label(RichText::new(&parameter.type_name).size(SMALL).monospace().color(p.teal));
                        }
                    });
                    // nothing where the definitions give no help
                    if !parameter.help.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&parameter.help).size(SMALL).color(p.muted)).wrap());
                    }
                }
            },
        );
    }
    go
}

/// The description as the reader can select it, the names in it lit and a
/// click away: returns the one clicked.
fn description(ui: &mut egui::Ui, p: &Palette, text: &str, lang: Lang) -> Option<String> {
    let lua = lang.is_lua();
    let chars: Vec<char> = text.chars().collect();
    let mut job = egui::text::LayoutJob::default();
    let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let plain = egui::TextFormat::simple(egui::FontId::proportional(TEXT), p.ink);
    let link = egui::TextFormat::simple(egui::FontId::proportional(TEXT), ui.visuals().hyperlink_color);
    let mut cursor = 0;
    let mut shown = 0;
    while cursor < chars.len() {
        // a name: its letters, numbers and underscores, and in Lua the dots
        // between two of them (a sentence's period is no part of it)
        let Some(start) = (cursor..chars.len()).find(|at| is_name_char(chars[*at])) else {
            let tail: String = chars[cursor..].iter().collect();
            job.append(&tail, 0.0, plain.clone());
            break;
        };
        if start > cursor {
            let plain_text: String = chars[cursor..start].iter().collect();
            job.append(&plain_text, 0.0, plain.clone());
            shown += start - cursor;
        }
        let mut end = start;
        while end < chars.len() && is_name_char(chars[end]) {
            end += 1;
        }
        while lua && end + 1 < chars.len() && chars[end] == '.' && is_name_char(chars[end + 1]) {
            end += 1;
            while end < chars.len() && is_name_char(chars[end]) {
                end += 1;
            }
        }
        let word: String = chars[start..end].iter().collect();
        if reference::get(&word, lang).is_some() {
            links.push((shown..shown + word.chars().count(), word.clone()));
            job.append(&word, 0.0, link.clone());
        } else {
            job.append(&word, 0.0, plain.clone());
        }
        shown += word.chars().count();
        cursor = end;
    }
    job.wrap = egui::text::TextWrapping {
        max_width: ui.available_width().max(1.0),
        ..Default::default()
    };
    // the same job the label lays out, to know where a click fell
    let galley = ui.painter().layout_job(job.clone());
    let output = ui.add(egui::Label::new(job).selectable(true).wrap());
    if output.clicked()
        && let Some(pos) = output.interact_pointer_pos()
    {
        let at = galley.cursor_from_pos(pos - output.rect.min).index.0;
        return links.iter().find(|(range, _)| range.contains(&at)).map(|(_, name)| name.clone());
    }
    None
}

fn is_name_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// The entries whose name holds `needle`, whatever its case, in the order the
/// catalogue keeps them (by name).
pub(super) fn matches(needle: &str, lang: Lang) -> Vec<&'static Entry> {
    let needle = needle.trim().to_lowercase();
    reference::all(lang)
        .iter()
        .filter(|entry| needle.is_empty() || entry.name.to_lowercase().contains(&needle))
        .collect()
}

/// One parameter of the signature, with the name and help the definitions give
/// it when the catalogue and the definitions agree on how many there are.
pub(super) struct Parameter {
    pub name: String,
    pub type_name: String,
    pub help: String,
}

/// What the pane shows of one entry: nothing more than the catalogue holds.
pub(super) struct Help {
    pub kind: String,
    /// The return type of a function that gives one (`void` is the signature's
    /// own first word, and is not repeated).
    pub returns: Option<String>,
    /// The type of a constant.
    pub data_type: Option<String>,
    pub signature: String,
    /// None where the catalogue has no description, so that the pane says
    /// nothing rather than an empty line.
    pub description: Option<String>,
    pub parameters: Vec<Parameter>,
    pub deprecated: bool,
    pub replaced_by: Option<String>,
    pub url: String,
}

pub(super) fn help(entry: &Entry, lang: Lang) -> Help {
    let returns = (entry.group == "functions")
        .then(|| entry.signature.split_whitespace().next().unwrap_or_default().to_owned())
        .filter(|word| !word.is_empty() && word != "void");
    let data_type = (entry.group == "constants" && !entry.data_type.trim().is_empty()).then(|| entry.data_type.clone());
    let parameters = crate::lsl_keywords::signature_parameters(&entry.signature)
        .into_iter()
        .enumerate()
        .map(|(index, parameter)| {
            // `integer channel`: the type the signature gives, then its name
            let (type_name, name) = match parameter.rsplit_once(char::is_whitespace) {
                Some((type_name, name)) => (type_name.trim().to_owned(), name.trim().to_owned()),
                // a type alone names nothing
                None => (parameter.trim().to_owned(), String::new()),
            };
            let help = entry.arguments.get(index).map(|argument| argument.help.clone()).unwrap_or_default();
            Parameter { name, type_name, help }
        })
        .collect();
    Help {
        kind: kind(&entry.group),
        returns,
        data_type,
        signature: entry.signature.clone(),
        description: (!entry.tooltip.trim().is_empty()).then(|| entry.tooltip.clone()),
        parameters,
        deprecated: entry.deprecated,
        replaced_by: entry.replaced_by.clone(),
        url: reference::url(&entry.name, lang),
    }
}

/// The kind of an entry, as the pane names it.
fn kind(group: &str) -> String {
    match group {
        "functions" => aurora_i18n::tr!("script-docs-kind-function").to_string(),
        "events" => aurora_i18n::tr!("script-docs-kind-event").to_string(),
        "constants" => aurora_i18n::tr!("script-docs-kind-constant").to_string(),
        "controls" => aurora_i18n::tr!("script-docs-kind-control").to_string(),
        _ => aurora_i18n::tr!("script-docs-kind-type").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The buttons of the strip stay inside the card's band: the names take
    /// what the plus and the list of them leave, never the source's air.
    #[test]
    fn the_strips_buttons_keep_inside_the_card() {
        let band = 288.0;
        // the names fit: the plus alone takes its room at the right end
        let (room, overflow) = Docs::strip_room(band, 180.0);
        assert!(!overflow);
        assert_eq!(room, band - EDGE - BUTTON - 3.0);
        // past it, the list takes the plus's room again, and both stay inside
        let used = room + 12.0;
        let (room, overflow) = Docs::strip_room(band, used);
        assert!(overflow, "the names past the room bring the list");
        assert_eq!(room + EDGE + BUTTON + 3.0 + BUTTON + 3.0, band);
        // a band too narrow for anything keeps a readable strip, never a
        // negative room
        assert!(Docs::strip_room(80.0, 400.0).0 >= 40.0);
    }

    /// The names the pane holds, in the strip's order.
    fn names(docs: &Docs) -> Vec<&str> {
        docs.open.iter().map(String::as_str).collect()
    }

    /// A name reads into the tab in front: the first name makes the pane's
    /// first tab, and another name reads there too -- only the plus makes
    /// another.
    #[test]
    fn a_name_reads_into_the_tab_in_front_and_the_plus_makes_another() {
        let mut docs = Docs::default();
        docs.visit("llSay", Lang::Lsl);
        assert_eq!(names(&docs), ["llSay"], "the first name opens the first tab");
        docs.visit("llListen", Lang::Lsl);
        assert_eq!(names(&docs), ["llListen"], "another name reads into it");
        assert_eq!(docs.active, 0);
        // the plus: a tab of its own, empty and in front
        docs.new_tab();
        assert_eq!(names(&docs), ["llListen", ""], "the plus makes the second");
        assert_eq!(docs.active, 1, "and it is in front");
        assert_eq!(docs.active_name(), None, "a tab of the reader's own holds nothing yet");
        docs.visit("llGetKey", Lang::Lsl);
        assert_eq!(names(&docs), ["llListen", "llGetKey"]);
        // a name behind the front tab comes to the front with a click, and its
        // own name
        docs.active = 0;
        assert_eq!(docs.active_name(), Some("llListen"));
        // a name the catalogue does not hold changes nothing
        docs.visit("no_such_name_at_all", Lang::Lsl);
        assert_eq!(names(&docs), ["llListen", "llGetKey"]);
        assert_eq!(docs.active_name(), Some("llListen"));
    }

    /// Closing a tab leaves the one after it in front, or the last one at the
    /// strip's end.
    #[test]
    fn closing_a_tab_leaves_the_next_one_in_front() {
        let mut docs = Docs::default();
        docs.visit("llSay", Lang::Lsl);
        docs.new_tab();
        docs.visit("llListen", Lang::Lsl);
        docs.new_tab();
        docs.visit("llSetTimerEvent", Lang::Lsl);
        assert_eq!(names(&docs), ["llSay", "llListen", "llSetTimerEvent"]);
        docs.close(1);
        assert_eq!(names(&docs), ["llSay", "llSetTimerEvent"]);
        assert_eq!(docs.active_name(), Some("llSetTimerEvent"), "the one after takes the front");
        docs.close(1);
        assert_eq!(docs.active_name(), Some("llSay"), "the last stays");
        docs.close(0);
        assert_eq!(names(&docs), ["llSay"], "the strip keeps its last tab");
        assert_eq!(docs.active_name(), Some("llSay"));
    }

    /// The caret's word reads into the tab in front and opens none: a pane
    /// that followed the cursor would otherwise make a tab a word.
    #[test]
    fn the_caret_reads_into_the_tab_in_front_and_opens_none() {
        let mut docs = Docs::default();
        docs.follow("llSay", Lang::Lsl);
        assert!(docs.open.is_empty(), "no tab under the caret alone");
        docs.visit("llGetKey", Lang::Lsl);
        docs.follow("llSay", Lang::Lsl);
        assert_eq!(names(&docs), ["llSay"], "the tab reads the caret's word");
        docs.new_tab();
        docs.follow("llListen", Lang::Lsl);
        assert_eq!(names(&docs), ["llSay", "llListen"], "and only the tab in front");
        assert_eq!(docs.active, 1);
    }

    /// The menu closes the other tabs or all of them, the one it was asked
    /// from staying in front.
    #[test]
    fn the_menu_closes_the_other_tabs_or_all_of_them() {
        let mut docs = Docs::default();
        docs.visit("llSay", Lang::Lsl);
        docs.new_tab();
        docs.visit("llListen", Lang::Lsl);
        docs.close_others(0);
        assert_eq!(names(&docs), ["llSay"]);
        assert_eq!(docs.active, 0);
        docs.close_all();
        assert_eq!(names(&docs), ["llSay"], "and the last one stays");
        assert_eq!(docs.active, 0);
    }

    /// A constant the catalogue says nothing about, for the empty case.
    fn a_constant_without_a_description(lang: Lang) -> Option<&'static Entry> {
        reference::all(lang)
            .iter()
            .find(|entry| entry.group == "constants" && entry.tooltip.trim().is_empty())
    }

    #[test]
    fn the_field_filters_the_catalogue_by_name_whatever_its_case() {
        let say = matches("say", Lang::Lsl);
        assert!(say.iter().any(|entry| entry.name == "llSay"), "LSL's llSay");
        assert!(say.iter().all(|entry| entry.name.to_lowercase().contains("say")));
        let lua = matches("LL.SAY", Lang::Lua);
        assert!(lua.iter().any(|entry| entry.name == "ll.Say"), "SLua's ll.Say");
        assert!(matches("no_such_name_anywhere", Lang::Lsl).is_empty());
        // an empty field leaves the whole catalogue, in its own order
        assert_eq!(matches("", Lang::Lsl).len(), reference::all(Lang::Lsl).len());
    }

    #[test]
    fn a_function_names_its_kind_its_return_and_its_parameters() {
        let lsl = reference::get("llSay", Lang::Lsl).expect("a documented function");
        let said = help(lsl, Lang::Lsl);
        assert_eq!(said.kind, aurora_i18n::tr!("script-docs-kind-function"));
        assert_eq!(said.returns, None, "void is the signature's own first word");
        assert!(said.description.is_some(), "its description");
        assert_eq!(said.parameters.len(), 2);
        assert_eq!(said.parameters[0].name, "channel");
        assert_eq!(said.parameters[0].type_name, "integer");
        assert!(!said.parameters[0].help.is_empty(), "what the channel is");
        assert_eq!(said.parameters[1].name, "msg");
        assert_eq!(said.url, "https://wiki.secondlife.com/wiki/llSay");
        // a function that gives a value names its type
        let key = help(reference::get("llGetKey", Lang::Lsl).expect("a function"), Lang::Lsl);
        assert_eq!(key.returns.as_deref(), Some("key"));
        // SLua names the same function with its library
        let lua = help(reference::get("ll.Say", Lang::Lua).expect("SLua's ll.Say"), Lang::Lua);
        assert_eq!(lua.kind, aurora_i18n::tr!("script-docs-kind-function"));
        assert_eq!(lua.url, "https://wiki.secondlife.com/wiki/llSay");
    }

    #[test]
    fn a_constant_without_a_description_shows_none() {
        let entry = a_constant_without_a_description(Lang::Lsl).expect("the bundled reference keeps one");
        let said = help(entry, Lang::Lsl);
        assert_eq!(said.kind, aurora_i18n::tr!("script-docs-kind-constant"));
        assert_eq!(said.description, None, "no empty paragraph in its place");
        assert!(said.data_type.is_some(), "its type is still said");
        assert!(said.parameters.is_empty());
        // and the catalogue of a region that gives it one says it
        let described = reference::all(Lang::Lsl)
            .iter()
            .find(|entry| entry.group == "constants" && !entry.tooltip.trim().is_empty())
            .expect("a described constant");
        assert!(help(described, Lang::Lsl).description.is_some());
    }

    #[test]
    fn a_deprecated_name_says_what_to_use_instead_in_the_scripts_language() {
        let lsl = help(reference::get("llSound", Lang::Lsl).expect("a deprecated call"), Lang::Lsl);
        assert!(lsl.deprecated);
        assert_eq!(lsl.replaced_by.as_deref(), Some("llPlaySound"), "as LSL writes it");
        let lua = help(reference::get("ll.Sound", Lang::Lua).expect("SLua's ll.Sound"), Lang::Lua);
        assert!(lua.deprecated);
        assert_eq!(lua.replaced_by.as_deref(), Some("ll.PlaySound"), "as Lua writes it");
        // a name the language did not keep is no entry at all
        assert!(reference::get("llSay", Lang::Lua).is_none(), "llSay is no Lua name");
        assert!(reference::get("ll.Say", Lang::Lsl).is_none(), "ll.Say is no LSL name");
    }

    #[test]
    fn a_signature_without_names_still_reads_its_types() {
        // the catalogue's own spelling, where the definitions gave none
        let entry = Entry {
            name: "llTest".into(),
            group: "functions".into(),
            data_type: String::new(),
            signature: "integer llTest(integer, string Text)".into(),
            tooltip: String::new(),
            deprecated: false,
            replaced_by: None,
            arguments: Vec::new(),
        };
        let said = help(&entry, Lang::Lsl);
        assert_eq!(said.parameters[0].type_name, "integer");
        assert_eq!(said.parameters[0].name, "", "a type alone names nothing");
        assert_eq!(said.parameters[1].name, "Text");
        assert!(said.parameters.iter().all(|parameter| parameter.help.is_empty()));
        assert_eq!(said.description, None);
        assert_eq!(said.returns.as_deref(), Some("integer"));
    }
}
