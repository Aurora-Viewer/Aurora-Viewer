// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local machine translation in the conversations (a POC; the model runs in
//! `aurora-translate`, the app's side is `crate::translate`).
//!
//! - **Incoming**: a line shows at once, and its translation comes under it
//!   when the model has answered, muted, with a mark that says it is a
//!   machine translation made on this PC; the original always stays. The
//!   Legacy Viewer holds the line until its web service answers and appends
//!   the translation in parentheses (`translateSuccess`,
//!   indra/newview/llviewermessage.cpp): with 1.5 to 3 s a line here, holding
//!   it would delay the chat itself. The translation is display only: plain
//!   text with its emoji, never parsed for links or commands, and never
//!   written to the transcripts.
//! - **Outgoing** (an Aurora addition: the Legacy Viewer has none): the
//!   field's button translates what is typed into the chosen language and
//!   puts the translation in the field, to read and edit; nothing is sent by
//!   itself, and the same button (or its menu) puts the original back. A
//!   change of the text while the model works drops its answer. The text
//!   sent is the field's, with nothing added.

use super::{ChatUi, LineEnv};
use crate::theme::Palette;
use crate::world::ChatLine;
use aurora_translate::Language;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

/// The translations kept for the lines on screen: about the conversations'
/// bound (`world::MAX_CHAT`) twice.
const MAX_SHOWN: usize = 4096;

/// A line, for its translation: who wrote it, its text (hashed: the entry
/// keeps the text itself, compared on lookup), the target language. A line
/// said again by the same sender, or the copy of an IM in the nearby chat,
/// shares the translation: decoding is greedy, the answer the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LineKey {
    source: uuid::Uuid,
    text: u64,
    target: Language,
}

impl LineKey {
    pub fn of(line: &ChatLine, target: Language) -> Self {
        let mut h = std::hash::DefaultHasher::new();
        line.text.hash(&mut h);
        LineKey {
            source: line.source,
            text: h.finish(),
            target,
        }
    }
}

/// What Preferences › Chat › Translation says of the model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Translation off and no model loaded.
    #[default]
    Off,
    /// No model file chosen.
    NoModel,
    /// The file chosen is not there.
    MissingFile,
    /// Configured, loaded with the first line.
    NotLoaded,
    Loading,
    Ready,
    Error(String),
}

impl Status {
    /// The status line of Preferences › Chat › Translation.
    pub fn text(&self) -> String {
        use aurora_i18n::tr;
        match self {
            Status::Off => tr!("ui-chat-translate-status-off").to_owned(),
            Status::NoModel => tr!("ui-chat-translate-status-no-model").to_owned(),
            Status::MissingFile => tr!("ui-chat-translate-status-missing").to_owned(),
            Status::NotLoaded => tr!("ui-chat-translate-status-not-loaded").to_owned(),
            Status::Loading => tr!("ui-chat-translate-status-loading").to_owned(),
            Status::Ready => tr!("ui-chat-translate-status-ready").to_owned(),
            Status::Error(why) => tr!("ui-chat-translate-status-error", reason = why.as_str()),
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Status::Error(_) | Status::MissingFile)
    }
}

/// A translation the field asks for, or drops; taken by the app each frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Translate { id: u64, text: String, target: Language },
    Cancel(u64),
}

/// A field's translation under way.
#[derive(Clone, Debug)]
struct Pending {
    id: u64,
    /// The field's text when it was asked: another text drops the answer.
    draft: String,
    /// What stays in front untranslated (a channel, `/me`).
    prefix: String,
    /// The answer, once it came.
    answer: Option<Result<String, ()>>,
}

/// The original of a translation put in the field, for its restore.
#[derive(Clone, Debug)]
struct Preview {
    original: String,
    translated: String,
}

#[derive(Clone, Debug, Default)]
struct Field {
    pending: Option<Pending>,
    preview: Option<Preview>,
}

/// The conversations' translation state, kept in `ChatUi`.
pub struct Translations {
    shown: HashMap<LineKey, (String, String)>,
    order: VecDeque<LineKey>,
    /// The language lines are translated into, for their lookup.
    pub target: Option<Language>,
    /// Global incoming translation switch (when false, per-conversation
    /// translation options are hidden in IM/group menus).
    pub incoming_enabled: bool,
    /// The field's button is shown (a model file is set).
    pub button: bool,
    /// The language the button translates into (Preferences, and the
    /// button's menu).
    pub outgoing: Language,
    /// Per-conversation overrides (`Service::frame` updates this each frame).
    pub conversations: HashMap<uuid::Uuid, crate::translate::EffectiveConversation>,
    fields: HashMap<Option<uuid::Uuid>, Field>,
    /// Taken by the app each frame.
    pub asks: Vec<Ask>,
    /// A language chosen in the button's menu, to save.
    pub chosen: Option<Language>,
    /// A per-conversation override chosen in the header menu, to save.
    pub chosen_conversation: Option<(uuid::Uuid, crate::translate::EffectiveConversation)>,
    /// The menu's "Translation settings…".
    pub open_settings: bool,
    /// `AURORA_DEMO_TRANSLATE=…:menu`: the button is right clicked
    /// (`demo_events`).
    pub demo_menu: bool,
    /// `AURORA_DEMO_TRANSLATE=…:outgoing`: this text is translated in the
    /// nearby chat's field once it is shown.
    pub demo_outgoing: Option<String>,
}

impl Default for Translations {
    fn default() -> Self {
        Translations {
            shown: HashMap::new(),
            order: VecDeque::new(),
            target: None,
            incoming_enabled: false,
            button: false,
            outgoing: Language::English,
            conversations: HashMap::new(),
            fields: HashMap::new(),
            asks: Vec::new(),
            chosen: None,
            chosen_conversation: None,
            open_settings: false,
            demo_menu: false,
            demo_outgoing: None,
        }
    }
}

impl Translations {
    /// Outgoing translation target for `conversation`, preferring its
    /// configured peer language when one is set.
    pub fn outgoing_for(&self, conversation: Option<uuid::Uuid>) -> Language {
        conversation
            .and_then(|id| self.conversations.get(&id))
            .and_then(|c| c.peer_language)
            .unwrap_or(self.outgoing)
    }

    /// The translation of a line, when it came and may be shown.
    pub fn shown(&self, line: &ChatLine) -> Option<&str> {
        let key = LineKey::of(line, self.target?);
        self.shown
            .get(&key)
            .filter(|(original, _)| *original == line.text)
            .map(|(_, t)| t.as_str())
    }

    pub fn has(&self, key: &LineKey) -> bool {
        self.shown.contains_key(key)
    }

    /// Keeps a line's translation, the oldest let go past the bound.
    pub fn show(&mut self, key: LineKey, original: String, translation: String) {
        if self.shown.insert(key, (original, translation)).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MAX_SHOWN {
            if let Some(old) = self.order.pop_front() {
                self.shown.remove(&old);
            }
        }
    }

    /// A field's translation is under way.
    pub fn busy(&self, conversation: Option<uuid::Uuid>) -> bool {
        self.fields.get(&conversation).is_some_and(|f| f.pending.is_some())
    }

    /// A field's translation is under way, in any conversation.
    pub fn any_busy(&self) -> bool {
        self.fields.values().any(|f| f.pending.is_some())
    }

    /// The answer to a field's request (`Err`: none to show).
    pub fn outgoing_done(&mut self, id: u64, answer: Result<String, ()>) {
        for field in self.fields.values_mut() {
            if let Some(p) = field.pending.as_mut().filter(|p| p.id == id) {
                p.answer = Some(answer);
                return;
            }
        }
    }

    /// Asks for the translation of a field's `draft`; false when it has
    /// nothing to translate (a command, no word).
    pub fn ask(&mut self, conversation: Option<uuid::Uuid>, draft: &str) -> bool {
        let Some((prefix, body)) = aurora_translate::prompt::outgoing_parts(draft) else {
            return false;
        };
        let id = crate::translate::next_id();
        self.asks.push(Ask::Translate {
            id,
            text: body.trim_end().to_owned(),
            target: self.outgoing_for(conversation),
        });
        let field = self.fields.entry(conversation).or_default();
        if let Some(old) = field.pending.replace(Pending {
            id,
            draft: draft.to_owned(),
            prefix: prefix.to_owned(),
            answer: None,
        }) {
            self.asks.push(Ask::Cancel(old.id));
        }
        true
    }

    /// Follows a field's text this frame: an answer to the same text
    /// replaces it (true: the caret goes to its end), an edit drops the
    /// request, a text sent or cleared forgets the original.
    pub fn follow(&mut self, conversation: Option<uuid::Uuid>, draft: &mut String) -> bool {
        let Some(field) = self.fields.get_mut(&conversation) else {
            return false;
        };
        let mut replaced = false;
        if let Some(p) = field.pending.take() {
            if *draft != p.draft {
                // edited while the model worked: its answer would be stale
                if p.answer.is_none() {
                    self.asks.push(Ask::Cancel(p.id));
                }
            } else {
                match p.answer {
                    None => field.pending = Some(p),
                    Some(Ok(translation)) => {
                        let translated = format!("{}{}", p.prefix, translation.trim());
                        field.preview = Some(Preview {
                            original: std::mem::replace(draft, translated.clone()),
                            translated,
                        });
                        replaced = true;
                    }
                    Some(Err(())) => {}
                }
            }
        }
        if draft.trim().is_empty() && field.pending.is_none() {
            field.preview = None;
        }
        if field.pending.is_none() && field.preview.is_none() {
            self.fields.remove(&conversation);
        }
        replaced
    }

    /// The original of a translation put in the field, while it is kept.
    fn original(&self, conversation: Option<uuid::Uuid>) -> Option<&str> {
        self.fields
            .get(&conversation)
            .and_then(|f| f.preview.as_ref())
            .map(|p| p.original.as_str())
    }

    /// The field shows the translation as it came, unedited.
    fn showing_translation(&self, conversation: Option<uuid::Uuid>, draft: &str) -> bool {
        self.fields
            .get(&conversation)
            .and_then(|f| f.preview.as_ref())
            .is_some_and(|p| p.translated == draft)
    }

    /// Puts the original back in the field.
    fn restore(&mut self, conversation: Option<uuid::Uuid>, draft: &mut String) -> bool {
        let Some(original) = self
            .fields
            .get_mut(&conversation)
            .and_then(|f| f.preview.take())
            .map(|p| p.original)
        else {
            return false;
        };
        *draft = original;
        true
    }

    /// Lit: a translation under way or in the field.
    pub fn lit(&self, conversation: Option<uuid::Uuid>, draft: &str) -> bool {
        self.busy(conversation) || self.showing_translation(conversation, draft)
    }

    /// Cancels any pending outgoing translations and clears stored originals
    /// (called when outgoing translation is turned off).
    pub fn cancel_outgoing(&mut self) {
        self.asks.retain(|a| matches!(a, Ask::Cancel(_)));
        for field in self.fields.values_mut() {
            if let Some(p) = field.pending.take() {
                self.asks.push(Ask::Cancel(p.id));
            }
            field.preview = None;
        }
        self.fields.clear();
    }
}

/// The text a translation shows: an emote is its sender's name and the
/// translated action, in italics, as the line itself (`line_body`).
fn shown_text(translation: &str, name: &str) -> (String, bool) {
    if translation.starts_with("/me ") || translation.starts_with("/me'") {
        (format!("{name}{}", &translation[3..]), true)
    } else {
        (translation.to_owned(), false)
    }
}

/// The side of the machine translation's mark.
const MARK: f32 = 13.0;

/// Under a line's text: its translation, when it has come.
pub(super) fn under_line(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, name: &str) {
    let Some(translation) = env.translations.and_then(|t| t.shown(line)) else {
        return;
    };
    let p = env.p;
    let (text, italics) = shown_text(translation, name);
    let size = crate::ui::fonts::chat_size(ui.ctx(), 12.5);
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let row_h = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
        let (rect, mark) = ui.allocate_exact_size(egui::vec2(MARK, row_h), egui::Sense::hover());
        super::thread::paint_icon(
            ui.painter(),
            "language",
            egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(MARK)),
            p.muted_dim,
        );
        mark.on_hover_text(aurora_i18n::tr!("ui-chat-translation-mark"));
        ui.vertical(|ui| {
            env.emoji.rich_text(ui, &text, size, p.muted, italics);
        });
    });
    row.response.on_hover_text(aurora_i18n::tr!("ui-chat-translation-mark"));
}

/// The width a line's translation takes, for a bubble as wide as its widest
/// content.
pub(super) fn width(ui: &egui::Ui, env: &LineEnv, line: &ChatLine, name: &str, max: f32) -> f32 {
    let Some(translation) = env.translations.and_then(|t| t.shown(line)) else {
        return 0.0;
    };
    let (text, _) = shown_text(translation, name);
    let size = crate::ui::fonts::chat_size(ui.ctx(), 12.5);
    let galley = ui
        .painter()
        .layout(text, egui::FontId::proportional(size), egui::Color32::PLACEHOLDER, max);
    (galley.size().x + MARK + 4.0).min(max)
}

/// The field's translate button, drawn by the field's own style (`resp`,
/// lit while `Translations::lit`): a click translates the text, or puts
/// the original back while the field shows the translation; the right
/// click opens its menu (the language, the original back, the settings).
pub(super) fn button(ui: &egui::Ui, resp: &egui::Response, p: &Palette, st: &mut ChatUi, draft: &mut String, field: egui::Id) {
    let conversation = st.selected;
    let t = &mut st.translations;
    let busy = t.busy(conversation);
    if busy {
        // a small spinner on the button's corner while the model works
        let spin = egui::Rect::from_center_size(resp.rect.right_bottom() - egui::vec2(6.0, 6.0), egui::Vec2::splat(9.0));
        egui::Spinner::new().size(9.0).color(p.violet_light).paint_at(ui, spin);
    }
    let language = t.outgoing_for(conversation).native_name();
    let tip = if busy {
        aurora_i18n::tr!("ui-chat-translate-busy").to_owned()
    } else if t.showing_translation(conversation, draft) {
        aurora_i18n::tr!("ui-chat-translate-restore-tip").to_owned()
    } else {
        aurora_i18n::tr!("ui-chat-translate-tip", language = language)
    };
    if resp.clicked() {
        if busy {
            if let Some(p) = t.fields.get_mut(&conversation).and_then(|f| f.pending.take()) {
                t.asks.push(Ask::Cancel(p.id));
            }
        } else if t.showing_translation(conversation, draft) {
            t.restore(conversation, draft);
            resp.ctx.memory_mut(|m| m.request_focus(field));
        } else {
            t.ask(conversation, draft);
        }
    }
    let resp = resp.clone().on_hover_text(tip);
    if t.demo_menu {
        resp.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(DEMO_BUTTON), resp.rect));
    }
    crate::ui::menu::context_menu_of_button(&resp, p, |ui| {
        let t = &mut st.translations;
        let restorable = t.original(conversation).is_some();
        if crate::ui::menu::item_if(ui, p, "restore", aurora_i18n::tr!("ui-chat-translate-restore"), restorable)
            && t.restore(conversation, draft)
        {
            ui.ctx().memory_mut(|m| m.request_focus(field));
        }
        crate::ui::menu::separator(ui, p);
        crate::ui::menu::submenu(ui, p, "language", aurora_i18n::tr!("ui-chat-translate-into"), true, |ui| {
            let active = t.outgoing_for(conversation);
            let has_peer = conversation
                .and_then(|id| t.conversations.get(&id))
                .is_some_and(|c| c.peer_language.is_some());
            for language in Language::ALL {
                let label = format!("{} ({})", language.native_name(), language.code());
                if crate::ui::menu::check(ui, p, "", &label, active == language, true) {
                    if has_peer && let Some(id) = conversation {
                        let mut rule = t.conversations.get(&id).copied().unwrap_or_default();
                        rule.peer_language = Some(language);
                        t.conversations.insert(id, rule);
                        t.chosen_conversation = Some((id, rule));
                    } else {
                        t.outgoing = language;
                        t.chosen = Some(language);
                    }
                }
            }
        });
        if crate::ui::menu::item(ui, p, "settings-filled", aurora_i18n::tr!("ui-chat-translate-settings")) {
            t.open_settings = true;
        }
    });
}

/// Where `AURORA_DEMO_TRANSLATE=…:menu` finds the translate button.
const DEMO_BUTTON: &str = "translate_button_demo";

/// `AURORA_DEMO_TRANSLATE=…:menu`: a right click on the translate button
/// (`demo::translate::MENU`).
pub(super) fn demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    let at = crate::demo::translate::MENU;
    if !(at..=at + 2).contains(&frame) || !crate::demo::translate::menu() {
        return Vec::new();
    }
    let Some(rect) = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(DEMO_BUTTON))) else {
        return Vec::new();
    };
    let pos = rect.center();
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    match frame - at {
        0 => vec![egui::Event::PointerMoved(pos)],
        1 => vec![press(true)],
        _ => vec![press(false)],
    }
}

/// The field's button is shown: a model is set (Preferences › Chat ›
/// Translation, or `AURORA_TRANSLATE_MODEL`).
pub(super) fn wanted(st: &ChatUi) -> bool {
    st.translations.button
}

/// `AURORA_DEMO_TRANSLATE=…:outgoing`: the demo's text typed in the field,
/// then translated, once the field is shown.
pub(super) fn demo_type(st: &mut ChatUi, draft: &mut String) {
    if st.selected.is_none()
        && let Some(text) = st.translations.demo_outgoing.take()
    {
        *draft = text;
        let conversation = st.selected;
        st.translations.ask(conversation, draft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{ChatKind, Origin};

    fn line(source: u128, text: &str) -> ChatLine {
        ChatLine {
            time: std::time::UNIX_EPOCH,
            from: "Tess".into(),
            text: text.into(),
            kind: ChatKind::Im,
            source: uuid::Uuid::from_u128(source),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        }
    }

    fn answer(t: &mut Translations, text: &str) -> u64 {
        let id = t
            .asks
            .iter()
            .rev()
            .find_map(|a| match a {
                Ask::Translate { id, .. } => Some(*id),
                Ask::Cancel(_) => None,
            })
            .expect("a request");
        t.outgoing_done(id, Ok(text.to_owned()));
        id
    }

    #[test]
    fn a_translation_shows_under_its_own_line_only() {
        let mut t = Translations {
            target: Some(Language::English),
            ..Default::default()
        };
        let hola = line(1, "Hola");
        t.show(LineKey::of(&hola, Language::English), hola.text.clone(), "Hello".into());
        assert_eq!(t.shown(&hola), Some("Hello"));
        // the same words from someone else, or into another language
        assert_eq!(t.shown(&line(2, "Hola")), None);
        t.target = Some(Language::German);
        assert_eq!(t.shown(&hola), None);
        t.target = None;
        assert_eq!(t.shown(&hola), None);
    }

    #[test]
    fn the_oldest_translations_are_let_go() {
        let mut t = Translations::default();
        for n in 0..(MAX_SHOWN as u128 + 10) {
            let l = line(n, "x");
            t.show(LineKey::of(&l, Language::English), l.text.clone(), "y".into());
        }
        assert_eq!(t.shown.len(), MAX_SHOWN);
        assert!(!t.has(&LineKey::of(&line(0, "x"), Language::English)));
    }

    #[test]
    fn an_emote_translation_reads_as_the_line_does() {
        assert_eq!(shown_text("/me winkt", "Tess"), ("Tess winkt".to_owned(), true));
        assert_eq!(shown_text("/me's Katze", "Tess"), ("Tess's Katze".to_owned(), true));
        assert_eq!(shown_text("Hallo", "Tess"), ("Hallo".to_owned(), false));
    }

    #[test]
    fn the_answer_replaces_the_text_it_was_asked_for() {
        let mut t = Translations {
            outgoing: Language::French,
            ..Default::default()
        };
        let mut draft = "/me winkt allen zu".to_owned();
        assert!(t.ask(None, &draft));
        assert_eq!(
            t.asks,
            [Ask::Translate {
                id: match t.asks[0] {
                    Ask::Translate { id, .. } => id,
                    Ask::Cancel(_) => 0,
                },
                text: "winkt allen zu".into(),
                target: Language::French
            }]
        );
        assert!(t.busy(None) && t.lit(None, &draft));
        assert!(!t.follow(None, &mut draft), "no answer yet");
        answer(&mut t, "salue tout le monde");
        assert!(t.follow(None, &mut draft));
        assert_eq!(draft, "/me salue tout le monde");
        assert!(!t.busy(None) && t.lit(None, &draft));
        // one action back to the original
        assert!(t.restore(None, &mut draft));
        assert_eq!(draft, "/me winkt allen zu");
        assert!(!t.lit(None, &draft));
    }

    #[test]
    fn an_edit_while_translating_drops_the_answer() {
        let mut t = Translations::default();
        let mut draft = "Hallo zusammen".to_owned();
        t.ask(None, &draft);
        draft.push('!');
        assert!(!t.follow(None, &mut draft));
        assert!(matches!(t.asks.last(), Some(Ask::Cancel(_))), "{:?}", t.asks);
        assert!(!t.busy(None));
        // an answer coming late changes nothing
        answer(&mut t, "Hello everyone");
        assert!(!t.follow(None, &mut draft));
        assert_eq!(draft, "Hallo zusammen!");
    }

    #[test]
    fn an_edited_translation_keeps_its_original_until_sent() {
        let mut t = Translations::default();
        let mut draft = "Hallo".to_owned();
        t.ask(None, &draft);
        answer(&mut t, "Hello");
        t.follow(None, &mut draft);
        draft.push_str(" you");
        assert!(!t.follow(None, &mut draft));
        assert!(!t.lit(None, &draft), "no longer the translation as it came");
        assert_eq!(t.original(None), Some("Hallo"));
        // sent: the field is empty, the original forgotten
        draft.clear();
        t.follow(None, &mut draft);
        assert_eq!(t.original(None), None);
    }

    #[test]
    fn nothing_to_translate_asks_nothing() {
        let mut t = Translations::default();
        assert!(!t.ask(None, "/clear"));
        assert!(!t.ask(None, ":)"));
        assert!(t.asks.is_empty());
        // a discarded answer leaves the text as it is
        let mut draft = "Danke".to_owned();
        t.ask(Some(uuid::Uuid::from_u128(5)), &draft);
        let id = match t.asks[0] {
            Ask::Translate { id, .. } => id,
            Ask::Cancel(_) => 0,
        };
        t.outgoing_done(id, Err(()));
        assert!(!t.follow(Some(uuid::Uuid::from_u128(5)), &mut draft));
        assert_eq!(draft, "Danke");
        assert!(!t.busy(Some(uuid::Uuid::from_u128(5))));
    }

    #[test]
    fn turning_outgoing_off_cancels_pending_requests_and_clears_previews() {
        let mut t = Translations::default();
        let mut draft = "Hallo".to_owned();
        t.ask(None, &draft);
        let id = match t.asks[0] {
            Ask::Translate { id, .. } => id,
            Ask::Cancel(_) => 0,
        };
        t.cancel_outgoing();
        assert!(!t.any_busy());
        assert_eq!(t.asks, [Ask::Cancel(id)]);
        assert!(!t.follow(None, &mut draft));
        assert_eq!(draft, "Hallo");
    }

    #[test]
    fn outgoing_for_prefers_conversation_peer_language() {
        let mut t = Translations {
            outgoing: Language::English,
            ..Default::default()
        };
        let id = uuid::Uuid::from_u128(9);
        assert_eq!(t.outgoing_for(Some(id)), Language::English);
        t.conversations.insert(
            id,
            crate::translate::EffectiveConversation {
                mode: crate::translate::ConversationMode::Default,
                peer_language: Some(Language::Japanese),
            },
        );
        assert_eq!(t.outgoing_for(Some(id)), Language::Japanese);
        assert_eq!(t.outgoing_for(None), Language::English);
    }
}
