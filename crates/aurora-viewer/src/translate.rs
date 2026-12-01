// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llimview.cpp,
//   newview/lltranslate.cpp,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llimprocessing.cpp
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local chat translation (a POC): the settings, what a run uses
//! (`AURORA_TRANSLATE_MODEL`, the demo), which lines are translated, and the
//! worker of `aurora-translate` the app drives each frame. The interface is
//! `ui/chat/translation.rs`.
//!
//! Incoming lines follow the Legacy Viewer (`TranslateChat`,
//! process_chat_from_simulator in indra/newview/llviewermessage.cpp,
//! LLIMModel::addMessage in llimview.cpp): the nearby chat of residents and
//! objects, IMs, group chats and conferences, never the system's lines nor
//! the announcements. Deliberate differences:
//! - our own lines are not translated (the Legacy Viewer translates them
//!   too): 1.5 to 3 s of CPU a line, for a text we wrote;
//! - nor the lines detected as already in the target language (whatlang,
//!   before the model), nor the scripts' error lines (machine text);
//! - only the lines that arrive after translation is turned on, in this
//!   session (an IM kept while we were offline is older);
//! - the line shows at once, its translation under it when it comes
//!   (`ui/chat/translation.rs`).
//!
//! The model is loaded with the first line or field translation after a
//! model file is set, and dropped when "Translate incoming chat" goes off;
//! with it off, the field's button keeps the model for `OUTGOING_KEEP`
//! after its last use. A model is downloaded only when the user picks one
//! of the catalogue (`catalog.rs`, `download.rs`) in Preferences, offered
//! once by a card when translation is used without one
//! (`ui/translate_offer.rs`).

pub mod catalog;
pub mod download;

use crate::ui::chat::translation::{Ask, LineKey, Status, Translations};
use crate::world::{ChatKind, ChatLine, Origin, World};
use aurora_net::ChatType;
use aurora_translate::{Config, Event, Kind, Language, Outcome, Request, Translator};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// The `TranslateLanguage` value that follows the interface language.
pub const DEFAULT_LANGUAGE: &str = "default";

/// Per-conversation override for incoming chat translation (only active while
/// global `Settings::incoming` is enabled).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationMode {
    #[default]
    Default,
    Always,
    Never,
}

fn is_default_mode(mode: &ConversationMode) -> bool {
    *mode == ConversationMode::Default
}

/// Per-conversation translation override (`None` / absent = global defaults).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ConversationRule {
    #[serde(default, skip_serializing_if = "is_default_mode")]
    pub mode: ConversationMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_language: Option<String>,
}

impl ConversationRule {
    pub fn is_empty(&self) -> bool {
        self.mode == ConversationMode::Default && self.peer_language.is_none()
    }
}

/// Preferences › Chat › Translation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// TranslateChat: incoming lines translated (off, as in the Legacy
    /// Viewer).
    pub incoming: bool,
    /// TranslateLanguage: a language code, or "default", the interface's
    /// (LLTranslate::getTranslateLanguage).
    pub language: String,
    /// Incoming languages left untranslated in addition to `language`
    /// (ISO 639-1 codes).
    pub skip_languages: Vec<String>,
    /// Show the translate button beside the conversations' fields and allow
    /// outgoing field translations (Aurora's; on by default when a model is
    /// set).
    pub outgoing: bool,
    /// The language the field's button translates into (Aurora's; the last
    /// one chosen in its menu).
    pub outgoing_language: String,
    /// The model file (a Qwen2.5 or Qwen3 instruct GGUF), on this PC; empty:
    /// none.
    pub model: String,
    /// The card that offers to download a model was shown and answered:
    /// it never comes again (Preferences keeps its Download button).
    pub download_offered: bool,
    /// Per-conversation overrides (IM / group / conference UUID -> rule).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub conversations: HashMap<uuid::Uuid, ConversationRule>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            incoming: false,
            language: DEFAULT_LANGUAGE.to_owned(),
            skip_languages: Vec::new(),
            outgoing: true,
            outgoing_language: Language::English.code().to_owned(),
            model: String::new(),
            download_offered: false,
            conversations: HashMap::new(),
        }
    }
}

impl Settings {
    /// An unknown language goes back to its default; skipped languages are
    /// normalized to canonical codes and deduplicated.
    pub fn sanitized(mut self) -> Self {
        if self.language != DEFAULT_LANGUAGE && Language::from_code(&self.language).is_none() {
            self.language = DEFAULT_LANGUAGE.to_owned();
        }
        let mut skip = Vec::with_capacity(self.skip_languages.len());
        for code in self.skip_languages {
            if let Some(lang) = Language::from_code(&code) {
                let canonical = lang.code().to_owned();
                if !skip.contains(&canonical) {
                    skip.push(canonical);
                }
            }
        }
        self.skip_languages = skip;
        if Language::from_code(&self.outgoing_language).is_none() {
            self.outgoing_language = Language::English.code().to_owned();
        }
        self.conversations.retain(|_, rule| {
            rule.peer_language = rule
                .peer_language
                .as_deref()
                .and_then(Language::from_code)
                .map(|l| l.code().to_owned());
            !rule.is_empty()
        });
        self
    }
}

/// The language incoming lines go into: the setting's, or the interface's
/// (`aurora_i18n::grid_language`, its first subtag), English for an
/// interface language outside the 16.
pub fn target(setting: &str, interface: &str) -> Language {
    let code = if setting.is_empty() || setting == DEFAULT_LANGUAGE {
        interface
    } else {
        setting
    };
    Language::from_code(code).unwrap_or(Language::English)
}

/// The variables of a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    /// `AURORA_TRANSLATE_MODEL`: the model file for this run.
    pub model: Option<PathBuf>,
    /// `AURORA_TRANSLATE_TOKENIZER`: a `tokenizer.json` for this run.
    pub tokenizer: Option<PathBuf>,
    /// `AURORA_DEMO_TRANSLATE`: the demo's scenario.
    pub demo: Option<String>,
    /// `AURORA_TRANSLATE_DOWNLOAD_BASE`: the models downloaded from a server
    /// of this PC (`download::test_base`).
    pub download_base: Option<String>,
    /// `AURORA_TRANSLATE_MODELS_DIR`: the folder models are downloaded to.
    pub models_dir: Option<PathBuf>,
}

impl Env {
    pub fn get() -> &'static Env {
        static ENV: std::sync::OnceLock<Env> = std::sync::OnceLock::new();
        ENV.get_or_init(|| {
            let path = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
            let base = std::env::var(download::BASE_VARIABLE).ok().filter(|v| !v.trim().is_empty());
            let download_base = base.as_deref().and_then(download::test_base);
            if base.is_some() && download_base.is_none() {
                log::warn!("translation: {} ignored: not a server of this PC", download::BASE_VARIABLE);
            }
            Env {
                model: path("AURORA_TRANSLATE_MODEL"),
                tokenizer: path("AURORA_TRANSLATE_TOKENIZER"),
                demo: std::env::var("AURORA_DEMO_TRANSLATE").ok().filter(|v| !v.is_empty()),
                download_base,
                models_dir: path("AURORA_TRANSLATE_MODELS_DIR"),
            }
        })
    }
}

/// The folder models are downloaded to in this run.
pub fn models_dir(env: &Env) -> PathBuf {
    env.models_dir.clone().unwrap_or_else(crate::settings::translate_models_dir)
}

/// Effective per-conversation override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectiveConversation {
    pub mode: ConversationMode,
    pub peer_language: Option<Language>,
}

/// What a run uses: the settings, with the variables of this launch over
/// them (never written to the settings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub incoming: bool,
    pub target: Language,
    pub skip_languages: Vec<Language>,
    pub outgoing: bool,
    pub outgoing_language: Language,
    pub conversations: HashMap<uuid::Uuid, EffectiveConversation>,
    pub model: Option<PathBuf>,
    pub tokenizer: Option<PathBuf>,
    /// The model comes from `AURORA_TRANSLATE_MODEL`.
    pub model_from_env: bool,
}

pub fn effective(s: &Settings, demo: bool, env: &Env, interface: &str) -> Effective {
    let set = s.model.trim();
    let model = env.model.clone().or_else(|| (!set.is_empty()).then(|| PathBuf::from(set)));
    let target = target(&s.language, interface);
    let mut skip_languages = Vec::with_capacity(s.skip_languages.len());
    for code in &s.skip_languages {
        if let Some(lang) = Language::from_code(code)
            && lang != target
            && !skip_languages.contains(&lang)
        {
            skip_languages.push(lang);
        }
    }
    let conversations = s
        .conversations
        .iter()
        .filter_map(|(&id, rule)| {
            let eff = EffectiveConversation {
                mode: rule.mode,
                peer_language: rule.peer_language.as_deref().and_then(Language::from_code),
            };
            (eff.mode != ConversationMode::Default || eff.peer_language.is_some()).then_some((id, eff))
        })
        .collect();
    Effective {
        // AURORA_DEMO_TRANSLATE turns incoming and outgoing on for the demo's
        // run alone
        incoming: s.incoming || (demo && env.demo.is_some()),
        target,
        skip_languages,
        outgoing: s.outgoing || (demo && env.demo.is_some()),
        outgoing_language: Language::from_code(&s.outgoing_language).unwrap_or(Language::English),
        conversations,
        model,
        tokenizer: env.tokenizer.clone(),
        model_from_env: env.model.is_some(),
    }
}

/// Why a line is not translated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// Read back from a transcript or the chat server.
    History,
    Blocked,
    Own,
    /// The viewer's lines, the announcements, the cards.
    Notice,
    /// llInstantMessage: the Legacy Viewer shows it in the nearby chat
    /// without translating it (IM_FROM_TASK, indra/newview/llimprocessing.cpp).
    ObjectIm,
    /// A script's error (DEBUG_CHANNEL): machine text.
    ScriptError,
    Empty,
    /// Detected as the target language already.
    InTarget,
    /// Detected as a language the user chose not to translate.
    IgnoredLanguage,
}

/// Whether a line is translated into `target`, and why not.
#[cfg(test)]
pub fn skip(line: &ChatLine, target: Language, ignored: &[Language]) -> Option<Skip> {
    skip_with_mode(line, target, ignored, ConversationMode::Default)
}

/// [`skip`] with a per-conversation override (`ConversationMode::Never` skips
/// every line; `ConversationMode::Always` skips only non-chat / empty lines,
/// never by detected language).
pub fn skip_with_mode(line: &ChatLine, target: Language, ignored: &[Language], mode: ConversationMode) -> Option<Skip> {
    if line.origin != Origin::Live {
        return Some(Skip::History);
    }
    if line.blocked {
        return Some(Skip::Blocked);
    }
    match line.kind {
        ChatKind::Own(_) => return Some(Skip::Own),
        ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_) => return Some(Skip::Notice),
        ChatKind::ObjectIm => return Some(Skip::ObjectIm),
        ChatKind::Object(ChatType::Debug) => return Some(Skip::ScriptError),
        ChatKind::Local(_) | ChatKind::Object(_) | ChatKind::Im => {}
    }
    if !aurora_translate::lang::has_translatable_text(&line.text) {
        return Some(Skip::Empty);
    }
    match mode {
        ConversationMode::Never => Some(Skip::IgnoredLanguage),
        ConversationMode::Always => None,
        ConversationMode::Default => match aurora_translate::lang::confident(&line.text) {
            Some(lang) if lang == target => Some(Skip::InTarget),
            Some(lang) if ignored.contains(&lang) => Some(Skip::IgnoredLanguage),
            _ => None,
        },
    }
}

/// Where the reading of each conversation's lines stands: the lines are
/// numbered by their `LineClock`, read once each, from when translation was
/// turned on.
#[derive(Debug, Default)]
pub struct Scan {
    since: Option<SystemTime>,
    /// By conversation (None: the nearby chat): the clock's token and the
    /// number of the next line to read.
    read: HashMap<Option<uuid::Uuid>, (u64, u64)>,
}

impl Scan {
    pub fn start(&mut self, now: SystemTime) {
        if self.since.is_none() {
            self.since = Some(now);
            self.read.clear();
        }
    }

    pub fn stop(&mut self) {
        self.since = None;
        self.read.clear();
    }

    /// The lines of a conversation not read yet. A new conversation, or one
    /// renumbered (history put in), is read from its start: the lines older
    /// than the start of the scan are left, the ones read already are known
    /// by their key (`Service::known`).
    pub fn take<'a>(
        &mut self,
        conversation: Option<uuid::Uuid>,
        lines: &'a VecDeque<ChatLine>,
        clock: crate::world::transcripts::LineClock,
    ) -> impl Iterator<Item = &'a ChatLine> + use<'a> {
        let since = self.since;
        let end = clock.first + lines.len() as u64;
        let from = match (since, self.read.get(&conversation)) {
            (None, _) => end,
            (Some(_), Some(&(token, next))) if token == clock.token => next,
            _ => clock.first,
        };
        if since.is_some() {
            self.read.insert(conversation, (clock.token, end));
        }
        let skip = from.saturating_sub(clock.first).min(lines.len() as u64) as usize;
        lines.iter().skip(skip).filter(move |l| since.is_some_and(|s| l.time >= s))
    }

    /// Forgets the conversations that closed.
    pub fn retain(&mut self, open: impl Fn(&Option<uuid::Uuid>) -> bool) {
        self.read.retain(|k, _| open(k));
    }
}

/// Whether translation is `used` (incoming on, a field's request) with no
/// model file: none `set`, or not `there` (asked only then: the disk is
/// read at most once a second). A model of `AURORA_TRANSLATE_MODEL` is the
/// run's own choice: never offered another.
fn needs_model(used: bool, from_env: bool, set: bool, there: impl FnOnce() -> bool) -> bool {
    used && !from_env && (!set || !there())
}

/// Request ids, unique in the run (never 0).
pub fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// With "Translate incoming chat" off, the model stays this long after the
/// field's button last used it.
pub const OUTGOING_KEEP: Duration = Duration::from_secs(10 * 60);

/// A dropped model's pool threads end on their own: their heaps are given
/// back (`allocator::collect`, which takes the heaps of the threads that
/// ended) this long after.
const RELEASE_AFTER: Duration = Duration::from_secs(1);

/// The lines asked or answered, so that none is asked twice.
const MAX_KNOWN: usize = 4096;

/// The working set and private bytes of the process, for the log.
fn memory() -> String {
    match crate::sys_probe::process_memory() {
        Some(m) => format!(
            "working set {} MiB, private {} MiB",
            m.working_set / (1024 * 1024),
            m.private / (1024 * 1024)
        ),
        None => "memory unknown".to_owned(),
    }
}

/// The app's side of the translation.
#[derive(Default)]
pub struct Service {
    translator: Option<Translator>,
    scan: Scan,
    /// Incoming requests under way: their conversation, line key, and text.
    incoming: HashMap<u64, (Option<uuid::Uuid>, LineKey, String)>,
    /// Every line asked (answered or not), oldest first.
    known: HashMap<LineKey, bool>,
    order: VecDeque<LineKey>,
    last_outgoing: Option<Instant>,
    /// The memory before the model's load, and whether its first
    /// translation (which packs the weights) was logged.
    before_load: Option<String>,
    first_logged: bool,
    configured: Option<Config>,
    /// The outgoing language chosen in the button's menu in the demo, for
    /// the session alone (`app/translate.rs`).
    pub session_outgoing: Option<Language>,
    /// Per-conversation overrides chosen in the demo, for the session alone.
    pub session_conversations: HashMap<uuid::Uuid, EffectiveConversation>,
    /// `AURORA_DEMO_TRANSLATE=…:off`: "Translate incoming chat" off from a
    /// frame of the scenario, for the run (the model is dropped).
    pub demo_off: bool,
    /// Whether the model file is there, and when that was last asked: the
    /// file system is read at most once a second (a share or a sleeping
    /// disk must not hold the frame).
    file_check: Option<(PathBuf, Instant, bool)>,
    /// When the memory of a dropped model is given back to the system
    /// from this thread (`RELEASE_AFTER`).
    release_at: Option<Instant>,
    /// The download of a catalogue model (`download.rs`), polled each frame
    /// by the app whatever the screen.
    pub download: download::Downloader,
    /// In the demo, the model downloaded in this run: used for the run
    /// alone, never written to the settings.
    pub session_model: Option<PathBuf>,
    /// Translation was used this frame (incoming on, a field's request)
    /// with no model file there: the card that offers a download is due,
    /// unless it was answered before.
    needs_model: bool,
    /// `AURORA_DEMO_TRANSLATE=…:offer`: the card shown for the run,
    /// whatever was answered before.
    pub demo_offer: bool,
    /// In-flight licence text fetch for the DLSS-style licence modal.
    pub license_fetch: Option<(
        &'static catalog::Model,
        tokio::sync::oneshot::Receiver<Result<String, download::Failure>>,
    )>,
}

impl Service {
    /// One frame: the worker follows the settings, new lines are asked,
    /// answers are handed to the interface. Never waits.
    pub fn frame(&mut self, world: &World, ui: &mut Translations, eff: &Effective, ctx: &egui::Context) {
        if !eff.outgoing {
            self.last_outgoing = None;
            ui.cancel_outgoing();
        }
        let config = eff.model.as_ref().map(|model| Config {
            model: model.clone(),
            tokenizer: eff.tokenizer.clone(),
        });
        let has_outgoing_ask = eff.outgoing && ui.asks.iter().any(|a| matches!(a, Ask::Translate { .. }));
        let outgoing =
            eff.outgoing && (has_outgoing_ask || ui.any_busy() || self.last_outgoing.is_some_and(|t| t.elapsed() < OUTGOING_KEEP));
        let wanted = config.filter(|_| eff.incoming || outgoing);
        if wanted.is_some() && self.translator.is_none() {
            let wake = ctx.clone();
            // (the memory the model leaves goes back to the system: the
            // worker's own heap, and those of its pool's ended threads)
            match Translator::start(move || wake.request_repaint(), crate::allocator::collect) {
                Ok(t) => self.translator = Some(t),
                Err(e) => log::warn!("translation: the worker thread cannot start ({e})"),
            }
        }
        if self.configured != wanted {
            match &wanted {
                Some(c) => log::info!(
                    "translation: model {} ({}), {}",
                    c.model.display(),
                    if eff.model_from_env {
                        "AURORA_TRANSLATE_MODEL"
                    } else if self.session_model.is_some() && self.session_model == eff.model {
                        "downloaded in this run"
                    } else {
                        "Preferences"
                    },
                    memory()
                ),
                None if self.configured.is_some() => log::info!("translation: off"),
                None => {}
            }
            self.before_load = None;
            self.first_logged = false;
            self.configured = wanted.clone();
        }
        if let Some(t) = &self.translator {
            t.configure(wanted.clone());
        }

        // the lines come in
        if eff.incoming && wanted.is_some() {
            if !self.incoming.is_empty() {
                let cancelled: Vec<u64> = self
                    .incoming
                    .iter()
                    .filter(|(_, (conv, _, _))| {
                        conv.and_then(|id| eff.conversations.get(&id))
                            .is_some_and(|c| c.mode == ConversationMode::Never)
                    })
                    .map(|(&id, _)| id)
                    .collect();
                for id in cancelled {
                    if let Some(t) = &self.translator {
                        t.cancel(id);
                    }
                    if let Some((_, key, _)) = self.incoming.remove(&id) {
                        self.known.remove(&key);
                    }
                }
            }
            self.scan.start(SystemTime::now());
            self.read_lines(world, ui, eff.target, &eff.skip_languages, &eff.conversations);
        } else {
            self.scan.stop();
            if !self.incoming.is_empty() {
                if let Some(t) = &self.translator {
                    for &id in self.incoming.keys() {
                        t.cancel(id);
                    }
                }
                for (_, (_, key, _)) in self.incoming.drain() {
                    self.known.remove(&key);
                }
            }
        }

        // the fields' requests
        let asks = std::mem::take(&mut ui.asks);
        let asked = eff.outgoing && asks.iter().any(|a| matches!(a, Ask::Translate { .. }));
        if asked {
            self.note_load();
        }
        let model = eff.model.clone();
        self.needs_model = needs_model(eff.incoming || asked, eff.model_from_env, model.is_some(), || {
            model.as_deref().is_some_and(|m| self.model_exists(m))
        });
        for ask in asks {
            match (ask, &self.translator) {
                (Ask::Translate { id, text, target }, Some(t)) if eff.outgoing && wanted.is_some() => {
                    self.last_outgoing = Some(Instant::now());
                    t.submit(Request {
                        id,
                        kind: Kind::Outgoing,
                        text,
                        target,
                        skip: Vec::new(),
                    });
                }
                (Ask::Translate { id, .. }, _) => ui.outgoing_done(id, Err(())),
                (Ask::Cancel(id), Some(t)) => t.cancel(id),
                (Ask::Cancel(_), None) => {}
            }
        }

        // the answers
        if let Some(t) = &self.translator {
            for event in t.poll() {
                self.answer(event, ui, eff.incoming, &eff.conversations);
            }
        }
        // the memory of the pool's threads that ended with the model
        if self.release_at.is_some_and(|at| Instant::now() >= at) {
            self.release_at = None;
            crate::allocator::collect();
            log::info!("translation: memory given back, {}", memory());
        }

        ui.target = eff.incoming.then_some(eff.target);
        ui.incoming_enabled = eff.incoming;
        ui.button = eff.outgoing && eff.model.is_some();
        ui.outgoing = eff.outgoing_language;
        ui.conversations.clone_from(&eff.conversations);
    }

    /// The memory before the model's load, when it loads now.
    fn note_load(&mut self) {
        if self.before_load.is_none()
            && self
                .translator
                .as_ref()
                .is_some_and(|t| t.status() == aurora_translate::Status::Idle)
        {
            self.before_load = Some(memory());
        }
    }

    fn read_lines(
        &mut self,
        world: &World,
        ui: &mut Translations,
        target: Language,
        skip_languages: &[Language],
        conversations: &HashMap<uuid::Uuid, EffectiveConversation>,
    ) {
        let mut ask = Vec::new();
        {
            let mut read = |conversation: Option<uuid::Uuid>, lines, clock| {
                let mode = conversation
                    .and_then(|id| conversations.get(&id))
                    .map_or(ConversationMode::Default, |r| r.mode);
                for line in self.scan.take(conversation, lines, clock) {
                    let key = LineKey::of(line, target);
                    if ui.has(&key) || self.known.contains_key(&key) {
                        continue;
                    }
                    match skip_with_mode(line, target, skip_languages, mode) {
                        None => ask.push((conversation, key, line.text.clone(), mode == ConversationMode::Always)),
                        Some(Skip::InTarget | Skip::IgnoredLanguage) => {
                            self.known.insert(key, true);
                            self.order.push_back(key);
                        }
                        Some(_) => {}
                    }
                }
            };
            read(None, &world.chat, world.chat_clock);
            for s in &world.social.ims {
                read(Some(s.other), &s.lines, s.clock);
            }
        }
        self.scan
            .retain(|c| c.is_none_or(|id| world.social.ims.iter().any(|s| s.other == id)));
        if !ask.is_empty() {
            self.note_load();
        }
        let Some(t) = &self.translator else {
            return;
        };
        for (conversation, key, text, always) in ask {
            if self.known.contains_key(&key) {
                continue;
            }
            let id = next_id();
            self.known.insert(key, false);
            self.order.push_back(key);
            self.incoming.insert(id, (conversation, key, text.clone()));
            t.submit(Request {
                id,
                kind: Kind::Incoming,
                text,
                target,
                skip: if always { Vec::new() } else { skip_languages.to_vec() },
            });
        }
        while self.order.len() > MAX_KNOWN {
            if let Some(old) = self.order.pop_front() {
                self.known.remove(&old);
            }
        }
    }

    fn answer(
        &mut self,
        event: Event,
        ui: &mut Translations,
        incoming_enabled: bool,
        conversations: &HashMap<uuid::Uuid, EffectiveConversation>,
    ) {
        match event {
            Event::Loaded { elapsed, tokenizer } => {
                log::info!(
                    "translation: model loaded in {} ms (tokenizer: {}), {} (before: {})",
                    elapsed.as_millis(),
                    match tokenizer {
                        aurora_translate::engine::TokenizerSource::File(p) => p.display().to_string(),
                        aurora_translate::engine::TokenizerSource::Gguf => "the model file's own".to_owned(),
                        aurora_translate::engine::TokenizerSource::GgufInsteadOf(p) => {
                            format!("the model file's own; {} left out, another model's", p.display())
                        }
                    },
                    memory(),
                    self.before_load.as_deref().unwrap_or("not measured")
                );
            }
            Event::Unloaded => {
                log::info!("translation: model dropped, {}", memory());
                self.first_logged = false;
                self.before_load = None;
                self.release_at = Some(Instant::now() + RELEASE_AFTER);
            }
            Event::Done { id, kind, outcome, timing } => {
                // (no chat text in the log: the outcome and the timings)
                let timing = timing.map_or_else(String::new, |t| {
                    format!(
                        ", {} + {} tokens, first token {} ms, {} ms in all",
                        t.prompt_tokens,
                        t.generated_tokens,
                        t.first_token.as_millis(),
                        t.total.as_millis()
                    )
                });
                let what = match kind {
                    Kind::Incoming => "line",
                    Kind::Outgoing => "field",
                };
                match &outcome {
                    Outcome::Translated(_) => log::info!("translation {id} ({what}): shown{timing}"),
                    Outcome::Discarded(why) => log::info!("translation {id} ({what}): not shown, {}{timing}", why.reason()),
                    Outcome::Failed(why) => log::warn!("translation {id} ({what}): failed ({why})"),
                    Outcome::Dropped => log::debug!("translation {id} ({what}): dropped"),
                }
                if !self.first_logged && matches!(outcome, Outcome::Translated(_) | Outcome::Discarded(_)) {
                    self.first_logged = true;
                    log::info!("translation: after the first line (weights packed), {}", memory());
                }
                match kind {
                    Kind::Incoming => {
                        let Some((conv, key, original)) = self.incoming.remove(&id) else {
                            return;
                        };
                        let blocked = conv
                            .and_then(|cid| conversations.get(&cid))
                            .is_some_and(|c| c.mode == ConversationMode::Never);
                        if !incoming_enabled || blocked {
                            self.known.remove(&key);
                            return;
                        }
                        match outcome {
                            Outcome::Translated(text) => ui.show(key, original, text),
                            // asked again if it comes again
                            Outcome::Dropped | Outcome::Failed(_) => {
                                self.known.remove(&key);
                            }
                            Outcome::Discarded(_) => {}
                        }
                    }
                    Kind::Outgoing => ui.outgoing_done(
                        id,
                        match outcome {
                            Outcome::Translated(text) => Ok(text),
                            _ => Err(()),
                        },
                    ),
                }
            }
        }
    }

    /// Translation is used without a model file: the card that offers a
    /// download may show (`app/translate.rs`).
    pub fn needs_model(&self) -> bool {
        self.needs_model && !self.download.running()
    }

    /// What Preferences says, while it is open.
    pub fn status(&mut self, eff: &Effective) -> Status {
        let Some(model) = &eff.model else {
            return Status::NoModel;
        };
        let worker = self.translator.as_ref().map(Translator::status);
        match worker {
            Some(aurora_translate::Status::Loading) => Status::Loading,
            Some(aurora_translate::Status::Ready) => Status::Ready,
            Some(aurora_translate::Status::Error(why)) => Status::Error(why),
            Some(aurora_translate::Status::Idle) => Status::NotLoaded,
            _ if !self.model_exists(model) => Status::MissingFile,
            _ if eff.incoming => Status::NotLoaded,
            _ => Status::Off,
        }
    }

    /// Whether the model file is there, asked again at most once a second.
    fn model_exists(&mut self, path: &std::path::Path) -> bool {
        match &self.file_check {
            Some((p, at, there)) if p == path && at.elapsed() < Duration::from_secs(1) => *there,
            _ => {
                let there = path.is_file();
                self.file_check = Some((path.to_path_buf(), Instant::now(), there));
                there
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::transcripts::LineClock;

    fn line(kind: ChatKind, text: &str) -> ChatLine {
        ChatLine {
            time: SystemTime::now(),
            from: "Tess Touch".into(),
            text: text.into(),
            kind,
            source: uuid::Uuid::from_u128(7),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        }
    }

    #[test]
    fn the_defaults_are_the_legacy_viewers() {
        let s = Settings::default();
        // TranslateChat = 0, TranslateLanguage = "default"
        assert!(!s.incoming);
        assert_eq!(s.language, "default");
        assert!(s.skip_languages.is_empty());
        assert!(s.outgoing);
        assert_eq!(s.outgoing_language, "en");
        assert!(s.model.is_empty());
        assert!(!s.download_offered, "the card has not been answered");
        assert_eq!(s.clone().sanitized(), s);
    }

    #[test]
    fn unknown_languages_go_back_to_their_default() {
        let s = Settings {
            language: "xx".into(),
            skip_languages: vec!["EN_gb".into(), "xx".into(), "en".into(), "pt-BR".into()],
            outgoing_language: "nb".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!((s.language.as_str(), s.outgoing_language.as_str()), ("default", "en"));
        assert_eq!(s.skip_languages, ["en", "pt"]);
        let s = Settings {
            language: "ja".into(),
            outgoing_language: "pt".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!((s.language.as_str(), s.outgoing_language.as_str()), ("ja", "pt"));
    }

    #[test]
    fn the_default_target_is_the_interface_language() {
        assert_eq!(target("default", "de"), Language::German);
        assert_eq!(target("", "fr"), Language::French);
        assert_eq!(target("default", "pt"), Language::Portuguese);
        // an interface language outside the 16
        assert_eq!(target("default", "nb"), Language::English);
        assert_eq!(target("ja", "de"), Language::Japanese);
    }

    #[test]
    fn the_runs_variables_lie_over_the_settings() {
        let s = Settings {
            model: "C:/models/a.gguf".into(),
            outgoing: false,
            skip_languages: vec!["en".into(), "de".into(), "fr".into(), "de".into()],
            ..Settings::default()
        };
        let plain = effective(&s, false, &Env::default(), "en");
        assert!(!plain.incoming && !plain.outgoing && !plain.model_from_env);
        assert_eq!(plain.skip_languages, [Language::German, Language::French]);
        assert_eq!(plain.model, Some(PathBuf::from("C:/models/a.gguf")));
        let env = Env {
            model: Some("D:/b.gguf".into()),
            demo: Some("1".into()),
            ..Env::default()
        };
        let demo = effective(&s, true, &env, "en");
        assert!(demo.incoming && demo.outgoing && demo.model_from_env);
        assert_eq!(demo.model, Some(PathBuf::from("D:/b.gguf")));
        // the demo's variable does nothing outside the demo
        let outside = effective(&s, false, &env, "en");
        assert!(!outside.incoming && !outside.outgoing);
        assert_eq!(effective(&Settings::default(), false, &Env::default(), "en").model, None);
    }

    #[test]
    fn residents_objects_and_ims_are_translated_never_ours_nor_notices() {
        let target = Language::English;
        let text = "Hola, ¿me puedes mandar un tp?";
        assert_eq!(skip(&line(ChatKind::Local(ChatType::Normal), text), target, &[]), None);
        assert_eq!(skip(&line(ChatKind::Local(ChatType::Shout), text), target, &[]), None);
        assert_eq!(skip(&line(ChatKind::Object(ChatType::Normal), text), target, &[]), None);
        assert_eq!(skip(&line(ChatKind::Object(ChatType::OwnerSay), text), target, &[]), None);
        assert_eq!(skip(&line(ChatKind::Im, text), target, &[]), None);
        assert_eq!(skip(&line(ChatKind::Own(ChatType::Normal), text), target, &[]), Some(Skip::Own));
        assert_eq!(skip(&line(ChatKind::System, text), target, &[]), Some(Skip::Notice));
        assert_eq!(skip(&line(ChatKind::Invite(1), text), target, &[]), Some(Skip::Notice));
        assert_eq!(skip(&line(ChatKind::ObjectIm, text), target, &[]), Some(Skip::ObjectIm));
        assert_eq!(
            skip(&line(ChatKind::Object(ChatType::Debug), text), target, &[]),
            Some(Skip::ScriptError)
        );
        let mut history = line(ChatKind::Im, text);
        history.origin = Origin::Log;
        assert_eq!(skip(&history, target, &[]), Some(Skip::History));
        let mut blocked = line(ChatKind::Local(ChatType::Normal), text);
        blocked.blocked = true;
        assert_eq!(skip(&blocked, target, &[]), Some(Skip::Blocked));
    }

    #[test]
    fn lines_without_words_or_in_the_target_are_left() {
        let im = |t| line(ChatKind::Im, t);
        assert_eq!(skip(&im("😀 :) 123"), Language::English, &[]), Some(Skip::Empty));
        assert_eq!(skip(&im(":-P"), Language::English, &[]), Some(Skip::Empty));
        assert_eq!(skip(&im("hahaha"), Language::English, &[]), Some(Skip::Empty));
        assert_eq!(skip(&im("lol :D"), Language::English, &[]), Some(Skip::Empty));
        assert_eq!(skip(&im("/me "), Language::English, &[]), Some(Skip::Empty));
        let german = "Also ich hab heute den ganzen Nachmittag damit verbracht, mein neues Haus auf der Parzelle aufzubauen.";
        assert_eq!(skip(&im(german), Language::German, &[]), Some(Skip::InTarget));
        assert_eq!(skip(&im(german), Language::English, &[]), None);
        assert_eq!(
            skip(&im(german), Language::English, &[Language::German]),
            Some(Skip::IgnoredLanguage)
        );
        assert_eq!(skip(&im(german), Language::English, &[Language::French]), None);
        assert_eq!(
            skip_with_mode(&im(german), Language::German, &[Language::German], ConversationMode::Always),
            None
        );
        assert_eq!(
            skip_with_mode(&im("Hola"), Language::English, &[], ConversationMode::Never),
            Some(Skip::IgnoredLanguage)
        );
    }

    #[test]
    fn conversation_rules_sanitize_and_apply_peer_language() {
        let id_keep = uuid::Uuid::from_u128(1);
        let id_drop = uuid::Uuid::from_u128(2);
        let s = Settings {
            conversations: HashMap::from([
                (
                    id_keep,
                    ConversationRule {
                        mode: ConversationMode::Always,
                        peer_language: Some("ES_es".into()),
                    },
                ),
                (
                    id_drop,
                    ConversationRule {
                        mode: ConversationMode::Default,
                        peer_language: Some("xx".into()),
                    },
                ),
            ]),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.conversations.len(), 1);
        assert_eq!(s.conversations[&id_keep].peer_language.as_deref(), Some("es"));
        let eff = effective(&s, false, &Env::default(), "en");
        assert_eq!(eff.conversations[&id_keep].mode, ConversationMode::Always);
        assert_eq!(eff.conversations[&id_keep].peer_language, Some(Language::Spanish));
    }

    #[test]
    fn a_model_is_offered_only_when_translation_is_used_without_one() {
        let never = || -> bool { panic!("the disk is not read") };
        // used, no model set, or one whose file is not there
        assert!(needs_model(true, false, false, never));
        assert!(needs_model(true, false, true, || false));
        assert!(!needs_model(true, false, true, || true));
        // not used: nothing offered, the disk not read
        assert!(!needs_model(false, false, false, never));
        assert!(!needs_model(false, false, true, never));
        // the run's own model (AURORA_TRANSLATE_MODEL)
        assert!(!needs_model(true, true, true, never));
    }

    #[test]
    fn each_line_is_read_once_from_the_start_of_the_scan() {
        let mut scan = Scan::default();
        let mut lines = VecDeque::new();
        let mut clock = LineClock::default();
        let mut old = line(ChatKind::Im, "before");
        old.time = SystemTime::now() - Duration::from_secs(60);
        lines.push_back(old);
        clock.pushed_back();
        // not running: nothing
        assert_eq!(scan.take(None, &lines, clock).count(), 0);
        scan.start(SystemTime::now() - Duration::from_secs(1));
        // the line older than the start is left
        assert_eq!(scan.take(None, &lines, clock).count(), 0);
        lines.push_back(line(ChatKind::Im, "one"));
        lines.push_back(line(ChatKind::Im, "two"));
        clock.pushed_back();
        let texts: Vec<_> = scan.take(None, &lines, clock).map(|l| l.text.clone()).collect();
        assert_eq!(texts, ["one", "two"]);
        assert_eq!(scan.take(None, &lines, clock).count(), 0, "read once");
        // the bound drops the oldest line: the numbers follow
        lines.pop_front();
        clock.popped_front();
        lines.push_back(line(ChatKind::Im, "three"));
        clock.pushed_back();
        let texts: Vec<_> = scan.take(None, &lines, clock).map(|l| l.text.clone()).collect();
        assert_eq!(texts, ["three"]);
        // renumbered: read again from the start (the keys tell what was asked)
        clock.renumbered();
        assert_eq!(scan.take(None, &lines, clock).count(), 3);
        // a new conversation: all its lines since the start
        assert_eq!(scan.take(Some(uuid::Uuid::from_u128(1)), &lines, clock).count(), 3);
        scan.stop();
        assert_eq!(scan.take(None, &lines, clock).count(), 0);
    }
}
