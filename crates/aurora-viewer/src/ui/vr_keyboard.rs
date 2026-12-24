//! Toggleable floating on-screen keyboard for VR.
//!
//! automatically pops up when a text input receives focus (staying dismissed if
//! manually closed until focus changes), can be resized up to 6x with locked
//! aspect ratio via the `-`/`+` buttons, and injects paired
//! `egui::Event::Text` / `egui::Event::Key` events while preserving focus.

use aurora_i18n::tr;
use egui::{Align2, Color32, Event, Key, Modifiers, Pos2, Rect, Stroke, Vec2};

use crate::theme::Palette;
use crate::ui::widgets;

const KEY_H: f32 = 38.0;
const KEY_W: f32 = 40.0;
const KEY_GAP: f32 = 4.0;
// Base inner layout dimensions (all 5 rows aligned identically to 688 x 206 pt).
const BASE_W: f32 = 688.0;
const BASE_H: f32 = 240.0;
const MIN_SCALE: f32 = 0.60;
const MAX_SCALE: f32 = 6.0;
const DEFAULT_SCALE: f32 = 1.15;
const SCALE_STEP: f32 = 0.25;
const MAX_SUGGESTIONS: usize = 3;

/// Original frequency-ordered English, conversation, Second Life, and VR word
/// list (4+ characters) authored for Aurora Viewer under GPL-3.0-or-later.
const COMMON_WORDS_RAW: &str = include_str!("vr_keyboard_words.txt");

#[derive(Clone, Debug)]
enum KbAction {
    Char(char, char),
    Key(Key, Modifiers),
    Suggestion { prefix: String, word: String },
    Shift,
    Caps,
    Clear,
    ScaleDown,
    ScaleUp,
    Close,
}

pub struct VrKeyboard {
    pub open: bool,
    pub shift: bool,
    pub caps: bool,
    pub scale: f32,
    current_word: String,
    masked_password: bool,
    last_focus: Option<egui::Id>,
    dismissed_for: Option<egui::Id>,
    was_wants_keyboard: bool,
    opened_by_focus: bool,
    unfocused_frames: u8,
    had_kb_interaction: bool,
    hit_targets: Vec<(Rect, KbAction)>,
    hover_pos: [Option<Pos2>; 2],
    last_press_seq: [u64; 2],
    suppress_egui_hand: [bool; 2],
    pending: Vec<Event>,
}

impl Default for VrKeyboard {
    fn default() -> Self {
        Self {
            open: false,
            shift: false,
            caps: false,
            scale: DEFAULT_SCALE,
            current_word: String::new(),
            masked_password: false,
            last_focus: None,
            dismissed_for: None,
            was_wants_keyboard: false,
            opened_by_focus: false,
            unfocused_frames: 0,
            had_kb_interaction: false,
            hit_targets: Vec::new(),
            hover_pos: [None; 2],
            last_press_seq: [0; 2],
            suppress_egui_hand: [false; 2],
            pending: Vec::new(),
        }
    }
}

/// Clamp keyboard scale so the keyboard preserves its exact aspect ratio and
/// fits inside `canvas_size` while still allowing very large sizes (up to 6x).
pub fn clamp_keyboard_scale(scale: f32, canvas_size: Vec2) -> f32 {
    let max_fit_x = ((canvas_size.x - 48.0).max(BASE_W * MIN_SCALE)) / BASE_W;
    let max_fit_y = ((canvas_size.y - 110.0).max(BASE_H * MIN_SCALE)) / BASE_H;
    let max_allowed = max_fit_x.min(max_fit_y).clamp(MIN_SCALE, MAX_SCALE);
    scale.clamp(MIN_SCALE, max_allowed)
}

impl VrKeyboard {
    /// Automatically open the keyboard when a text input becomes focused.
    /// Closing it manually keeps it closed for that field until focus moves
    /// away or to a different field.
    pub fn update_auto_open(&mut self, ctx: &egui::Context) {
        let masked = ctx.output(|o| o.ime.as_ref().is_some_and(|ime| ime.purpose == egui::IMEPurpose::Password));
        self.set_masked_password(masked);
        let wants = ctx.text_edit_focused();
        let focused = ctx.memory(|m| m.focused());
        self.update_auto_open_state(wants, focused);
    }

    /// Suppress word buffering and prediction while a masked password field is
    /// focused (mirroring `password_ime::apply`).
    pub fn set_masked_password(&mut self, masked: bool) {
        self.masked_password = masked;
        if masked {
            self.invalidate_word_buffer();
        }
    }

    fn update_auto_open_state(&mut self, wants_keyboard: bool, focused: Option<egui::Id>) {
        if wants_keyboard {
            self.unfocused_frames = 0;
            if let Some(id) = focused {
                if self.last_focus != Some(id) {
                    self.current_word.clear();
                }
                self.last_focus = Some(id);
                let dismissed_same = self.dismissed_for == Some(id);
                if !self.open && !dismissed_same {
                    self.open = true;
                    self.opened_by_focus = true;
                } else if self.open {
                    self.opened_by_focus = true;
                }
            } else if !self.was_wants_keyboard && !self.open {
                self.open = true;
                self.opened_by_focus = true;
            }
        } else {
            self.dismissed_for = None;
            self.current_word.clear();
            if self.had_kb_interaction {
                self.unfocused_frames = 0;
            } else {
                self.unfocused_frames = self.unfocused_frames.saturating_add(1);
                if self.open && self.opened_by_focus && self.unfocused_frames >= 2 {
                    self.open = false;
                    self.opened_by_focus = false;
                    self.last_focus = None;
                    self.hit_targets.clear();
                    self.hover_pos = [None; 2];
                }
            }
        }
        self.had_kb_interaction = false;
        self.was_wants_keyboard = wants_keyboard;
    }

    fn set_open_manual(&mut self, open: bool, focused: Option<egui::Id>) {
        self.open = open;
        self.unfocused_frames = 0;
        self.opened_by_focus = false;
        if open {
            self.dismissed_for = None;
        } else {
            self.dismissed_for = focused.or(self.last_focus);
            self.hit_targets.clear();
            self.hover_pos = [None; 2];
        }
    }

    fn exec_action(&mut self, action: KbAction, canvas_size: Vec2, focused: Option<egui::Id>) -> bool {
        match action {
            KbAction::Char(lo, hi) => {
                self.press_char(lo, hi);
                true
            }
            KbAction::Key(key, mods) => {
                self.press_key(key, mods);
                true
            }
            KbAction::Suggestion { prefix, word } => {
                if self.current_word.eq_ignore_ascii_case(&prefix) {
                    self.accept_suggestion(&word);
                }
                true
            }
            KbAction::Shift => {
                self.shift = !self.shift;
                true
            }
            KbAction::Caps => {
                self.caps = !self.caps;
                true
            }
            KbAction::Clear => {
                self.press_clear();
                true
            }
            KbAction::ScaleDown => {
                self.scale = clamp_keyboard_scale(self.scale - SCALE_STEP, canvas_size);
                true
            }
            KbAction::ScaleUp => {
                self.scale = clamp_keyboard_scale(self.scale + SCALE_STEP, canvas_size);
                true
            }
            KbAction::Close => {
                self.set_open_manual(false, focused);
                false
            }
        }
    }

    /// Handle independent dual-controller typing taps directly on rising trigger edges.
    ///
    /// Both hands can hover and tap keys simultaneously (or overlap while releasing)
    /// without dropping keys or fighting over egui's single pointer. Returns `true`
    /// when `active_hand`'s egui pointer press should be suppressed to prevent double-typing.
    #[allow(clippy::too_many_arguments)]
    pub fn process_dual_hand_input(
        &mut self,
        ctx: &egui::Context,
        canvas_rect: Rect,
        hand_uvs: [Option<[f32; 2]>; 2],
        hand_primary_down: [bool; 2],
        hand_press_seq: [u64; 2],
        hand_press_uv: [Option<[f32; 2]>; 2],
        active_hand: u8,
    ) -> bool {
        let uv_to_pos = |uv: [f32; 2]| {
            Pos2::new(
                canvas_rect.left() + uv[0] * canvas_rect.width(),
                canvas_rect.top() + uv[1] * canvas_rect.height(),
            )
        };
        self.hover_pos = [hand_uvs[0].map(uv_to_pos), hand_uvs[1].map(uv_to_pos)];
        let focused = ctx.memory(|m| m.focused());
        let mut restore_focus = false;

        for idx in 0..2 {
            if !hand_primary_down[idx] {
                self.suppress_egui_hand[idx] = false;
            }
            if hand_press_seq[idx] == self.last_press_seq[idx] {
                continue;
            }
            if !self.open {
                self.last_press_seq[idx] = hand_press_seq[idx];
                continue;
            }
            let Some(uv) = hand_press_uv[idx] else {
                // Keep press pending until coherent coordinates arrive (mutex contention).
                continue;
            };
            self.last_press_seq[idx] = hand_press_seq[idx];
            let pos = uv_to_pos(uv);
            let matched = self
                .hit_targets
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(pos))
                .map(|(_, action)| action.clone());
            if let Some(action) = matched {
                self.suppress_egui_hand[idx] = true;
                self.had_kb_interaction = true;
                restore_focus |= self.exec_action(action, canvas_rect.size(), focused);
            }
        }

        if restore_focus && let Some(id) = self.last_focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }

        usize::from(active_hand < 2)
            .checked_mul(active_hand as usize)
            .is_some_and(|i| self.suppress_egui_hand[i])
    }

    /// Clear the tracked word prefix and discard stale suggestion targets after
    /// external edits or caret moves (physical keyboard, paste/cut, or clicking
    /// outside the VR keyboard).
    pub fn invalidate_word_buffer(&mut self) {
        self.current_word.clear();
        self.hit_targets
            .retain(|(_, action)| !matches!(action, KbAction::Suggestion { .. }));
    }

    /// Observe non-VR-keyboard input events and invalidate tracked predictions
    /// whenever physical keyboard edits, clipboard changes, or desktop clicks
    /// could alter the focused field or caret position.
    pub fn observe_external_events(&mut self, events: &[Event]) {
        let modifies = events.iter().any(|ev| {
            matches!(
                ev,
                Event::Text(_)
                    | Event::Paste(_)
                    | Event::Cut
                    | Event::Key { pressed: true, .. }
                    | Event::PointerButton { pressed: true, .. }
            )
        });
        if modifies {
            self.invalidate_word_buffer();
        }
    }

    /// Drain queued keyboard events into `raw_events` for the upcoming egui pass.
    pub fn drain_into(&mut self, ctx: &egui::Context, raw_events: &mut Vec<Event>) {
        if self.pending.is_empty() {
            return;
        }
        if let Some(id) = self.last_focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        raw_events.append(&mut self.pending);
    }

    pub fn press_char(&mut self, lower: char, shifted: char) {
        let is_letter = lower.is_ascii_alphabetic();
        let ch = if is_letter {
            if self.shift ^ self.caps { shifted } else { lower }
        } else if self.shift {
            shifted
        } else {
            lower
        };
        let mut buf = [0u8; 4];
        self.pending.push(Event::Text(ch.encode_utf8(&mut buf).to_owned()));
        if self.masked_password {
            self.current_word.clear();
        } else if ch.is_ascii_alphabetic() || ch == '\'' {
            if self.current_word.len() < 32 {
                self.current_word.push(ch);
            }
        } else {
            self.current_word.clear();
        }
        if self.shift {
            self.shift = false;
        }
    }

    /// Return up to 3 prefix-matched word predictions matching the typed casing.
    pub fn suggestions(&self) -> Vec<String> {
        if self.masked_password || self.current_word.is_empty() {
            return Vec::new();
        }
        let lower_prefix = self.current_word.to_ascii_lowercase();
        let all_upper = self.current_word.len() >= 2
            && self
                .current_word
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .all(|c| c.is_ascii_uppercase());
        let first_upper = self.current_word.chars().next().is_some_and(|c| c.is_ascii_uppercase());

        let mut out = Vec::with_capacity(MAX_SUGGESTIONS);
        for word in COMMON_WORDS_RAW.lines() {
            if word.len() <= lower_prefix.len() || !word.starts_with(&lower_prefix) {
                continue;
            }
            let formatted = if all_upper {
                word.to_ascii_uppercase()
            } else if first_upper {
                let mut chars = word.chars();
                match chars.next() {
                    Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
                    None => continue,
                }
            } else {
                word.to_owned()
            };
            if !out.iter().any(|existing| existing == &formatted) {
                out.push(formatted);
                if out.len() >= MAX_SUGGESTIONS {
                    break;
                }
            }
        }
        out
    }

    /// Emit the remaining suffix of `word` plus a trailing space and clear the word buffer.
    pub fn accept_suggestion(&mut self, word: &str) {
        if self.masked_password {
            self.current_word.clear();
            self.shift = false;
            return;
        }
        let prefix_len = self.current_word.len();
        if word.len() > prefix_len && word.is_char_boundary(prefix_len) {
            self.pending.push(Event::Text(format!("{} ", &word[prefix_len..])));
        }
        self.current_word.clear();
        self.shift = false;
    }

    pub fn press_key(&mut self, key: Key, modifiers: Modifiers) {
        match key {
            Key::Backspace if modifiers.is_none() => {
                self.current_word.pop();
            }
            Key::Enter | Key::Tab | Key::Escape | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                self.current_word.clear();
            }
            _ => {}
        }
        self.pending.push(Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
        self.pending.push(Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        });
    }

    fn press_clear(&mut self) {
        self.current_word.clear();
        self.press_key(Key::A, Modifiers::COMMAND);
        self.press_key(Key::Backspace, Modifiers::NONE);
    }

    fn key_label(&self, lower: char, shifted: char) -> String {
        let ch = if lower.is_ascii_alphabetic() {
            if self.shift ^ self.caps { shifted } else { lower }
        } else if self.shift {
            shifted
        } else {
            lower
        };
        ch.to_string()
    }

    /// Always-accessible toggle pill rendered next to the VR hint bar.
    pub fn show_toggle_button(&mut self, ctx: &egui::Context, p: &Palette, pos: Pos2) {
        let focused = ctx.memory(|m| m.focused());
        let area = egui::Area::new(egui::Id::unique("vr-keyboard-toggle"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .fade_in(false);
        area.show(ctx, |ui| {
            let radius = ui.visuals().widgets.inactive.corner_radius;
            let (bg, stroke, text_color) = if self.open {
                (p.violet.gamma_multiply(0.9), Stroke::new(1.5, p.teal), p.on_accent)
            } else {
                (p.panel.gamma_multiply(0.92), Stroke::new(1.0, p.muted_dim), p.ink)
            };
            let label = if self.open {
                tr!("vr-keyboard-hide")
            } else {
                tr!("vr-keyboard-title")
            };
            let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(text_color))
                .fill(bg)
                .stroke(stroke)
                .corner_radius(radius)
                .min_size(Vec2::new(82.0, 24.0));
            if ui.add(btn).clicked() {
                self.set_open_manual(!self.open, focused);
            }
        });
    }

    /// Draw the draggable, aspect-locked resizable floating VR keyboard inside `canvas_rect`.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, native_rect: Rect, canvas_rect: Rect) {
        if !self.open {
            return;
        }
        let focused = ctx.memory(|m| m.focused());
        if let Some(id) = focused {
            self.last_focus = Some(id);
        }

        self.scale = clamp_keyboard_scale(self.scale, canvas_rect.size());
        let s = self.scale;
        let gap = (KEY_GAP * s).max(2.0);
        let kw = KEY_W * s;
        let kh = KEY_H * s;
        let font_sz = (15.0 * s).clamp(10.0, 64.0);
        let hdr_h = (28.0 * s).clamp(24.0, 64.0);
        let hdr_font = (13.0 * s).clamp(11.0, 32.0);
        let margin = (10.0 * s).clamp(6.0, 24.0).round() as i8;

        let default_pos = Pos2::new(native_rect.center().x, native_rect.bottom() - 120.0);
        let key_fill = p.raised;
        let key_hover = p.violet.gamma_multiply(0.45);
        let special_fill = p.field;
        let active_fill = p.teal.gamma_multiply(0.85);
        let close_fill = p.danger_dim;
        let key_stroke = Stroke::new(1.0, p.muted_dim);

        let mut close_clicked = false;
        let mut restore_focus = false;
        let mut next_scale = self.scale;
        let mut interacted = false;
        let dual_hovers = self.hover_pos;
        let mut new_targets: Vec<(Rect, KbAction)> = Vec::with_capacity(64);

        let frame = widgets::overlay_frame(ctx, p)
            .stroke(Stroke::new(1.5, p.teal.gamma_multiply(0.75)))
            .inner_margin(egui::Margin::same(margin));

        let dual_hover_stroke = Stroke::new(2.0, p.teal);
        let dual_hover_fill = p.teal.gamma_multiply(0.18);
        let paint_dual_hover = |ui: &egui::Ui, rect: Rect| {
            let r = ui.visuals().widgets.inactive.corner_radius;
            if dual_hovers.iter().any(|pos| pos.is_some_and(|pt| rect.contains(pt))) {
                ui.painter().rect_filled(rect, r, dual_hover_fill);
                ui.painter().rect_stroke(rect, r, dual_hover_stroke, egui::StrokeKind::Inside);
            }
        };
        let dual_handled = self.suppress_egui_hand[0] || self.suppress_egui_hand[1];

        let area_resp = egui::Area::new(egui::Id::unique("vr-floating-keyboard"))
            .order(egui::Order::Foreground)
            .movable(true)
            .fade_in(false)
            .default_pos(default_pos)
            .pivot(Align2::CENTER_BOTTOM)
            .constrain_to(canvas_rect)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(gap);
                    let prev_hover = ui.visuals().widgets.hovered.weak_bg_fill;
                    let key_radius = ui.visuals().widgets.inactive.corner_radius;
                    ui.visuals_mut().widgets.hovered.weak_bg_fill = key_hover;
                    ui.visuals_mut().widgets.hovered.bg_fill = key_hover;

                    // Header bar: drag anywhere on it to move, `-`/`+` to scale.
                    ui.horizontal(|ui| {
                        let row_w = BASE_W * s;
                        let step_w = (32.0 * s).clamp(26.0, 74.0);
                        let pct_w = (54.0 * s).clamp(44.0, 120.0);
                        let title_w = (row_w - step_w * 2.0 - pct_w - gap * 3.0).max(80.0);

                        ui.allocate_ui_with_layout(Vec2::new(title_w, hdr_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(tr!("vr-keyboard-drag-hint")).size(hdr_font).color(p.muted));
                        });
                        let mut hdr_btn = |ui: &mut egui::Ui, label: &str, w: f32, fill: Color32, action: KbAction| -> bool {
                            let r = ui.add(
                                egui::Button::new(egui::RichText::new(label).size(hdr_font).color(p.ink))
                                    .fill(fill)
                                    .stroke(key_stroke)
                                    .corner_radius(key_radius)
                                    .min_size(Vec2::new(w, hdr_h)),
                            );
                            paint_dual_hover(ui, r.rect);
                            new_targets.push((r.rect, action));
                            !dual_handled && r.clicked()
                        };
                        if hdr_btn(ui, "-", step_w, special_fill, KbAction::ScaleDown) {
                            next_scale = clamp_keyboard_scale(self.scale - SCALE_STEP, canvas_rect.size());
                            restore_focus = true;
                            interacted = true;
                        }
                        ui.allocate_ui_with_layout(
                            Vec2::new(pct_w, hdr_h),
                            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                            |ui| {
                                ui.label(
                                    egui::RichText::new(format!("{}%", (self.scale * 100.0).round() as u32))
                                        .size(hdr_font)
                                        .color(p.teal),
                                );
                            },
                        );
                        if hdr_btn(ui, "+", step_w, special_fill, KbAction::ScaleUp) {
                            next_scale = clamp_keyboard_scale(self.scale + SCALE_STEP, canvas_rect.size());
                            restore_focus = true;
                            interacted = true;
                        }
                    });

                    // Lightweight word-prediction bar (fixed height so keys never shift).
                    let suggestions = self.suggestions();
                    let suggestion_prefix = self.current_word.clone();
                    let pred_h = (28.0 * s).clamp(24.0, 58.0);
                    let pred_font = (14.0 * s).clamp(11.0, 36.0);
                    ui.horizontal(|ui| {
                        let row_w = BASE_W * s;
                        if suggestions.is_empty() {
                            ui.allocate_ui_with_layout(
                                Vec2::new(row_w, pred_h),
                                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(tr!("vr-keyboard-suggestions-hint"))
                                            .size((12.0 * s).clamp(10.0, 26.0))
                                            .color(p.muted_dim),
                                    );
                                },
                            );
                        } else {
                            let slot_w = (row_w - gap * (MAX_SUGGESTIONS as f32 - 1.0)) / MAX_SUGGESTIONS as f32;
                            for word in &suggestions {
                                let btn = egui::Button::new(egui::RichText::new(word).size(pred_font).color(p.ink))
                                    .fill(p.bar)
                                    .stroke(Stroke::new(1.0, p.teal.gamma_multiply(0.6)))
                                    .corner_radius(key_radius)
                                    .min_size(Vec2::new(slot_w, pred_h));
                                let r = ui.add(btn);
                                paint_dual_hover(ui, r.rect);
                                new_targets.push((
                                    r.rect,
                                    KbAction::Suggestion {
                                        prefix: suggestion_prefix.clone(),
                                        word: word.clone(),
                                    },
                                ));
                                if !dual_handled && r.clicked() {
                                    self.accept_suggestion(word);
                                    restore_focus = true;
                                    interacted = true;
                                }
                            }
                        }
                    });

                    let mut key_btn = |ui: &mut egui::Ui, label: &str, w: f32, fill: Color32, text: Color32, action: KbAction| -> bool {
                        let btn = egui::Button::new(egui::RichText::new(label).size(font_sz).color(text))
                            .fill(fill)
                            .stroke(key_stroke)
                            .corner_radius(key_radius)
                            .min_size(Vec2::new(w, kh));
                        let r = ui.add(btn);
                        paint_dual_hover(ui, r.rect);
                        new_targets.push((r.rect, action));
                        !dual_handled && r.clicked()
                    };

                    // Row 1: numbers & symbols (aligned total width = 688 * s)
                    ui.horizontal(|ui| {
                        const ROW1: [(char, char); 13] = [
                            ('`', '~'),
                            ('1', '!'),
                            ('2', '@'),
                            ('3', '#'),
                            ('4', '$'),
                            ('5', '%'),
                            ('6', '^'),
                            ('7', '&'),
                            ('8', '*'),
                            ('9', '('),
                            ('0', ')'),
                            ('-', '_'),
                            ('=', '+'),
                        ];
                        for (lo, hi) in ROW1 {
                            let lbl = self.key_label(lo, hi);
                            if key_btn(ui, &lbl, kw, key_fill, p.ink, KbAction::Char(lo, hi)) {
                                self.press_char(lo, hi);
                                restore_focus = true;
                                interacted = true;
                            }
                        }
                        if key_btn(
                            ui,
                            tr!("vr-keyboard-key-bksp"),
                            116.0 * s,
                            special_fill,
                            p.ink,
                            KbAction::Key(Key::Backspace, Modifiers::NONE),
                        ) {
                            self.press_key(Key::Backspace, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                    });

                    // Row 2: Tab + QWERTY
                    ui.horizontal(|ui| {
                        if key_btn(
                            ui,
                            tr!("vr-keyboard-key-tab"),
                            74.0 * s,
                            special_fill,
                            p.ink,
                            KbAction::Key(Key::Tab, Modifiers::NONE),
                        ) {
                            self.press_key(Key::Tab, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        const ROW2: [(char, char); 13] = [
                            ('q', 'Q'),
                            ('w', 'W'),
                            ('e', 'E'),
                            ('r', 'R'),
                            ('t', 'T'),
                            ('y', 'Y'),
                            ('u', 'U'),
                            ('i', 'I'),
                            ('o', 'O'),
                            ('p', 'P'),
                            ('[', '{'),
                            (']', '}'),
                            ('\\', '|'),
                        ];
                        for (lo, hi) in ROW2 {
                            let lbl = self.key_label(lo, hi);
                            let w = if lo == '\\' { 82.0 * s } else { kw };
                            if key_btn(ui, &lbl, w, key_fill, p.ink, KbAction::Char(lo, hi)) {
                                self.press_char(lo, hi);
                                restore_focus = true;
                                interacted = true;
                            }
                        }
                    });

                    // Row 3: Caps + ASDF + Enter
                    ui.horizontal(|ui| {
                        let (caps_bg, caps_fg) = if self.caps {
                            (active_fill, p.on_accent)
                        } else {
                            (special_fill, p.ink)
                        };
                        if key_btn(ui, tr!("vr-keyboard-key-caps"), 86.0 * s, caps_bg, caps_fg, KbAction::Caps) {
                            self.caps = !self.caps;
                            restore_focus = true;
                            interacted = true;
                        }
                        const ROW3: [(char, char); 11] = [
                            ('a', 'A'),
                            ('s', 'S'),
                            ('d', 'D'),
                            ('f', 'F'),
                            ('g', 'G'),
                            ('h', 'H'),
                            ('j', 'J'),
                            ('k', 'K'),
                            ('l', 'L'),
                            (';', ':'),
                            ('\'', '"'),
                        ];
                        for (lo, hi) in ROW3 {
                            let lbl = self.key_label(lo, hi);
                            if key_btn(ui, &lbl, kw, key_fill, p.ink, KbAction::Char(lo, hi)) {
                                self.press_char(lo, hi);
                                restore_focus = true;
                                interacted = true;
                            }
                        }
                        if key_btn(
                            ui,
                            tr!("vr-keyboard-key-enter"),
                            114.0 * s,
                            active_fill,
                            p.on_accent,
                            KbAction::Key(Key::Enter, Modifiers::NONE),
                        ) {
                            self.press_key(Key::Enter, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                    });

                    // Row 4: Shift + ZXCV + Up + Shift
                    ui.horizontal(|ui| {
                        let (shift_bg, shift_fg) = if self.shift {
                            (active_fill, p.on_accent)
                        } else {
                            (special_fill, p.ink)
                        };
                        if key_btn(ui, tr!("vr-keyboard-key-shift"), 100.0 * s, shift_bg, shift_fg, KbAction::Shift) {
                            self.shift = !self.shift;
                            restore_focus = true;
                            interacted = true;
                        }
                        const ROW4: [(char, char); 10] = [
                            ('z', 'Z'),
                            ('x', 'X'),
                            ('c', 'C'),
                            ('v', 'V'),
                            ('b', 'B'),
                            ('n', 'N'),
                            ('m', 'M'),
                            (',', '<'),
                            ('.', '>'),
                            ('/', '?'),
                        ];
                        for (lo, hi) in ROW4 {
                            let lbl = self.key_label(lo, hi);
                            if key_btn(ui, &lbl, kw, key_fill, p.ink, KbAction::Char(lo, hi)) {
                                self.press_char(lo, hi);
                                restore_focus = true;
                                interacted = true;
                            }
                        }
                        if key_btn(ui, "↑", kw, special_fill, p.ink, KbAction::Key(Key::ArrowUp, Modifiers::NONE)) {
                            self.press_key(Key::ArrowUp, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, tr!("vr-keyboard-key-shift"), 100.0 * s, shift_bg, shift_fg, KbAction::Shift) {
                            self.shift = !self.shift;
                            restore_focus = true;
                            interacted = true;
                        }
                    });

                    // Row 5: Esc + Space + Arrows + Clear + Close
                    ui.horizontal(|ui| {
                        if key_btn(
                            ui,
                            tr!("vr-keyboard-key-esc"),
                            56.0 * s,
                            special_fill,
                            p.ink,
                            KbAction::Key(Key::Escape, Modifiers::NONE),
                        ) {
                            self.press_key(Key::Escape, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(
                            ui,
                            tr!("vr-keyboard-key-space"),
                            358.0 * s,
                            key_fill,
                            p.ink,
                            KbAction::Char(' ', ' '),
                        ) {
                            self.press_char(' ', ' ');
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, "←", kw, special_fill, p.ink, KbAction::Key(Key::ArrowLeft, Modifiers::NONE)) {
                            self.press_key(Key::ArrowLeft, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, "↓", kw, special_fill, p.ink, KbAction::Key(Key::ArrowDown, Modifiers::NONE)) {
                            self.press_key(Key::ArrowDown, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, "→", kw, special_fill, p.ink, KbAction::Key(Key::ArrowRight, Modifiers::NONE)) {
                            self.press_key(Key::ArrowRight, Modifiers::NONE);
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, tr!("vr-keyboard-key-clear"), 64.0 * s, special_fill, p.ink, KbAction::Clear) {
                            self.press_clear();
                            restore_focus = true;
                            interacted = true;
                        }
                        if key_btn(ui, tr!("vr-keyboard-key-close"), 66.0 * s, close_fill, p.on_accent, KbAction::Close) {
                            close_clicked = true;
                        }
                    });

                    ui.visuals_mut().widgets.hovered.weak_bg_fill = prev_hover;
                });
            });

        if area_resp.response.dragged() || (area_resp.response.hovered() && ctx.input(|i| i.pointer.any_down())) {
            interacted = true;
        }
        self.hit_targets = new_targets;
        self.had_kb_interaction |= interacted;
        self.scale = next_scale;
        if restore_focus && let Some(id) = self.last_focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if close_clicked {
            self.set_open_manual(false, focused);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vr_keyboard_shift_caps_and_special_keys() {
        let mut kb = VrKeyboard::default();
        assert!(!kb.open);

        // One-shot shift uppercases a single letter and auto-releases.
        kb.shift = true;
        kb.press_char('a', 'A');
        assert!(!kb.shift, "shift must auto-release after one key");
        kb.press_char('b', 'B');

        // Shift also shifts punctuation; Caps only affects letters.
        kb.shift = true;
        kb.press_char('1', '!');
        kb.caps = true;
        kb.press_char('1', '!');
        kb.press_char('c', 'C');

        let texts: Vec<_> = kb
            .pending
            .drain(..)
            .filter_map(|e| match e {
                Event::Text(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["A", "b", "!", "1", "C"]);

        // Special key emits paired press & release events.
        kb.press_key(Key::Enter, Modifiers::NONE);
        assert_eq!(kb.pending.len(), 2);
        assert!(matches!(
            kb.pending[0],
            Event::Key {
                key: Key::Enter,
                pressed: true,
                ..
            }
        ));
        assert!(matches!(
            kb.pending[1],
            Event::Key {
                key: Key::Enter,
                pressed: false,
                ..
            }
        ));

        // Clear queues Ctrl+A and Backspace pairs.
        kb.pending.clear();
        kb.press_clear();
        assert_eq!(kb.pending.len(), 4);

        // Aspect-locked scale clamp supports very large cylinder canvases and respects bounds.
        let huge = Vec2::new(6000.0, 2000.0);
        assert_eq!(clamp_keyboard_scale(10.0, huge), MAX_SCALE);
        assert_eq!(clamp_keyboard_scale(0.1, huge), MIN_SCALE);
        assert!((clamp_keyboard_scale(4.0, huge) - 4.0).abs() < 1e-4);

        // Smaller canvas clamps proportionally so the keyboard stays inside.
        let small = Vec2::new(1500.0, 800.0);
        let max_s = clamp_keyboard_scale(6.0, small);
        assert!(BASE_W * max_s <= small.x && BASE_H * max_s <= small.y);
    }

    #[test]
    fn vr_keyboard_auto_opens_on_text_input_and_respects_manual_close() {
        let mut kb = VrKeyboard::default();
        let chat = egui::Id::unique("chat");
        let search = egui::Id::unique("search");

        // Focusing a text field auto-opens the keyboard.
        kb.update_auto_open_state(true, Some(chat));
        assert!(kb.open);

        // Closing manually keeps it closed while the same text field stays focused.
        kb.set_open_manual(false, Some(chat));
        assert!(!kb.open);
        kb.update_auto_open_state(true, Some(chat));
        assert!(!kb.open);

        // Focusing a different text field auto-opens it again.
        kb.update_auto_open_state(true, Some(search));
        assert!(kb.open);

        // Closing, clicking away, and clicking back into the same field re-opens it.
        kb.set_open_manual(false, Some(search));
        kb.update_auto_open_state(false, None);
        kb.update_auto_open_state(true, Some(search));
        assert!(kb.open);
    }

    #[test]
    fn vr_keyboard_word_prediction_matches_preserves_case_and_accepts() {
        let mut kb = VrKeyboard::default();
        assert!(kb.suggestions().is_empty());

        kb.press_char('h', 'H');
        kb.press_char('e', 'E');
        let s = kb.suggestions();
        assert!(!s.is_empty() && s.len() <= MAX_SUGGESTIONS);
        assert!(s.iter().all(|w| w.starts_with("he") && w.len() > 2));

        // Title case preservation + accept emits remaining suffix with trailing space.
        kb.current_word.clear();
        kb.shift = true;
        kb.press_char('h', 'H');
        kb.press_char('e', 'E');
        kb.press_char('l', 'L');
        let s = kb.suggestions();
        assert!(s.iter().any(|w| w == "Hello"), "expected Hello in {s:?}");
        kb.pending.clear();
        kb.accept_suggestion("Hello");
        assert!(kb.current_word.is_empty());
        assert_eq!(kb.pending.len(), 1);
        assert!(matches!(&kb.pending[0], Event::Text(t) if t == "lo "));

        // Backspace updates prefix, Space/Enter/Clear reset it.
        kb.press_char('t', 'T');
        kb.press_char('h', 'H');
        kb.press_key(Key::Backspace, Modifiers::NONE);
        assert_eq!(kb.current_word, "t");
        kb.press_char(' ', ' ');
        assert!(kb.current_word.is_empty());
        kb.press_char('w', 'W');
        kb.press_key(Key::Enter, Modifiers::NONE);
        assert!(kb.current_word.is_empty());
        kb.press_char('a', 'A');
        kb.press_clear();
        assert!(kb.current_word.is_empty());

        // Uppercase prefix produces uppercase suggestions.
        kb.caps = true;
        kb.press_char('t', 'T');
        kb.press_char('h', 'H');
        let upper = kb.suggestions();
        assert!(!upper.is_empty() && upper.iter().all(|w| w == &w.to_ascii_uppercase()));
    }

    #[test]
    fn vr_keyboard_dictionary_invariants() {
        let mut seen = std::collections::HashSet::new();
        for word in COMMON_WORDS_RAW.lines() {
            assert!(word.len() >= 4, "word shorter than 4 chars: {word:?}");
            assert!(
                word.bytes().all(|b| b.is_ascii_lowercase() || b == b'\''),
                "invalid chars in word: {word:?}"
            );
            assert!(seen.insert(word), "duplicate word in dictionary: {word:?}");
        }
        assert!(
            (2_000..=8_000).contains(&seen.len()),
            "expected 2,000..=8,000 words, got {}",
            seen.len()
        );
    }

    #[test]
    fn vr_keyboard_auto_closes_when_focus_is_lost_and_debounces_transient_blips() {
        let mut kb = VrKeyboard::default();
        let chat = egui::Id::unique("chat");

        // Auto-open when a text field gains focus.
        kb.update_auto_open_state(true, Some(chat));
        assert!(kb.open && kb.opened_by_focus);

        // A single unfocused frame (e.g. switching widgets) does not flicker-close it.
        kb.update_auto_open_state(false, None);
        assert!(kb.open);
        kb.update_auto_open_state(true, Some(chat));
        assert!(kb.open);

        // Clicking off or closing the input (2+ consecutive unfocused frames) auto-closes it.
        kb.update_auto_open_state(false, None);
        assert!(kb.open);
        kb.update_auto_open_state(false, None);
        assert!(!kb.open);

        // Opening manually with no text input focused stays open until closed or linked to a field.
        kb.set_open_manual(true, None);
        kb.update_auto_open_state(false, None);
        kb.update_auto_open_state(false, None);
        assert!(kb.open);
        kb.update_auto_open_state(false, None);
        assert!(kb.open);
    }

    #[test]
    fn vr_keyboard_dual_hand_taps_fire_both_overlapping_keys_without_double_firing() {
        let ctx = egui::Context::default();
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 1000.0));
        let mut kb = VrKeyboard {
            open: true,
            ..Default::default()
        };
        kb.hit_targets.push((
            Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(100.0, 100.0)),
            KbAction::Char('h', 'H'),
        ));
        kb.hit_targets.push((
            Rect::from_min_size(Pos2::new(500.0, 100.0), Vec2::new(100.0, 100.0)),
            KbAction::Char('i', 'I'),
        ));

        // Left hand taps 'h' while right hand simultaneously taps 'i'.
        let suppressed = kb.process_dual_hand_input(
            &ctx,
            canvas,
            [Some([0.15, 0.15]), Some([0.55, 0.15])],
            [true, true],
            [1, 1],
            [Some([0.15, 0.15]), Some([0.55, 0.15])],
            1,
        );
        assert!(suppressed, "active hand tap consumed by keyboard must suppress egui click");

        // Holding both triggers on the next frame must NOT double-type.
        let _ = kb.process_dual_hand_input(
            &ctx,
            canvas,
            [Some([0.15, 0.15]), Some([0.55, 0.15])],
            [true, true],
            [1, 1],
            [Some([0.15, 0.15]), Some([0.55, 0.15])],
            1,
        );
        let typed: String = kb
            .pending
            .drain(..)
            .filter_map(|e| match e {
                Event::Text(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(typed, "hi");
    }

    #[test]
    fn vr_keyboard_invalidates_predictions_after_physical_edit() {
        let mut kb = VrKeyboard {
            open: true,
            ..Default::default()
        };
        kb.press_char('h', 'H');
        kb.press_char('e', 'E');
        let suggestions = kb.suggestions();
        assert!(!suggestions.is_empty());
        kb.hit_targets.push((
            Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 40.0)),
            KbAction::Suggestion {
                prefix: "he".to_owned(),
                word: suggestions[0].clone(),
            },
        ));
        kb.pending.clear();

        kb.observe_external_events(&[Event::Key {
            key: Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(kb.current_word.is_empty());
        assert!(kb.suggestions().is_empty());
        assert!(kb.hit_targets.iter().all(|(_, a)| !matches!(a, KbAction::Suggestion { .. })));
        // Even if a stale suggestion action runs, its prefix check now rejects it.
        kb.exec_action(
            KbAction::Suggestion {
                prefix: "he".to_owned(),
                word: "headset".to_owned(),
            },
            Vec2::new(1000.0, 1000.0),
            None,
        );
        assert!(kb.pending.is_empty());
    }

    #[test]
    fn vr_keyboard_suppresses_word_buffer_and_suggestions_for_masked_passwords() {
        let mut kb = VrKeyboard {
            open: true,
            ..Default::default()
        };
        kb.set_masked_password(true);
        kb.press_char('p', 'P');
        kb.press_char('a', 'A');
        kb.press_char('s', 'S');
        kb.press_char('s', 'S');
        assert!(kb.current_word.is_empty());
        assert!(kb.suggestions().is_empty());
        // Characters still reach the focused field.
        let typed: String = kb
            .pending
            .drain(..)
            .filter_map(|e| match e {
                Event::Text(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(typed, "pass");
        kb.accept_suggestion("password");
        assert!(kb.pending.is_empty());
    }
}
