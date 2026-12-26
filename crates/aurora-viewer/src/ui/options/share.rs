//! Preferences › Language and updates › Share: the windows of a share code
//! (`settings/share.rs` says what one holds). "Share…" picks the pages and
//! copies the code; "Import…" takes a pasted code, lists every change page
//! by page, old value then new, and applies the settings ticked only once
//! the user confirms. The last import can be undone in the same session.

use super::{OptionsResult, OptionsUi, Page};
use crate::settings::Settings;
use crate::settings::registry::Locks;
use crate::settings::share::{self, Catalog, Code, LOOKS, Plan, Refused, SHARED_PAGES};
use crate::theme::Palette;
use crate::ui::scroll_area::ScrollArea;
use crate::ui::widgets;
use aurora_i18n::tr;
use egui::{RichText, Vec2};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The pages of Preferences and their rows' labels, taken when a window
/// opens (in the interface's language at that time).
struct Rows {
    catalog: Catalog,
    labels: HashMap<String, String>,
}

impl Rows {
    fn new() -> Rows {
        let rows = super::setting_pages();
        let labels = rows.iter().map(|(_, path, label)| (path.clone(), label.clone())).collect();
        Rows {
            catalog: Catalog::new(rows.into_iter().map(|(page, path, _)| (page, path))),
            labels,
        }
    }

    /// A setting's label: its row's, or the row of the map it is in, with
    /// the rest of its path.
    fn label(&self, key: &str) -> String {
        if let Some(label) = self.labels.get(key) {
            return label.clone();
        }
        let mut at = key;
        while let Some((head, _)) = at.rsplit_once('.') {
            if let Some(label) = self.labels.get(head) {
                return format!("{label} › {}", &key[head.len() + 1..]);
            }
            at = head;
        }
        key.to_owned()
    }
}

/// The Share window.
struct Export {
    rows: Rows,
    pages: BTreeSet<&'static str>,
    counts: BTreeMap<&'static str, usize>,
    name: String,
    text: String,
    dirty: bool,
    copied: bool,
}

/// The Import window.
struct Import {
    rows: Rows,
    text: String,
    code: Result<Code, Refused>,
    plan: Plan,
    locks: Locks,
    reset_others: bool,
    /// The settings left unticked, by path.
    unticked: BTreeSet<String>,
    dirty: bool,
}

/// The last import, while it can be undone: the values it replaced.
struct Undo {
    before: Vec<share::Change>,
}

#[derive(Default)]
pub struct State {
    session: Option<crate::settings::interface_account::Session>,
    export: Option<Export>,
    import: Option<Import>,
    undo: Option<Undo>,
    pub status: String,
    /// `AURORA_DEMO_OPTIONS=system:share` (false) or `system:share-import`
    /// (true, with a sample code pasted): the window to open.
    pub demo: Option<bool>,
}

impl State {
    pub(crate) fn session_ended(&mut self) {
        *self = Self::default();
    }

    /// A logout or a new login invalidates the whole import, including
    /// deferred Undo entries and any preview still showing the old values.
    pub(super) fn sync_session(&mut self, s: &Settings) {
        let session = s.interface_account.as_ref().map(|binding| binding.session());
        if self.session != session {
            *self = Self {
                session,
                ..Self::default()
            };
        }
    }

    pub fn open_export(&mut self, s: &Settings) {
        let rows = Rows::new();
        let counts = share::counts(s, &rows.catalog);
        // the looks to start with, or every page changed when the looks are
        // all defaults
        let mut pages: BTreeSet<&'static str> = LOOKS.iter().copied().filter(|p| counts.contains_key(p)).collect();
        if pages.is_empty() {
            pages = counts.keys().copied().collect();
        }
        self.status.clear();
        self.export = Some(Export {
            rows,
            pages,
            counts,
            name: String::new(),
            text: String::new(),
            dirty: true,
            copied: false,
        });
    }

    pub fn open_import(&mut self) {
        self.status.clear();
        self.import = Some(Import {
            rows: Rows::new(),
            text: String::new(),
            code: Err(Refused::NotACode),
            plan: Plan::default(),
            locks: Locks::default(),
            reset_others: false,
            unticked: BTreeSet::new(),
            dirty: false,
        });
    }

    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }
}

fn page_of(key: &str) -> Option<Page> {
    Page::ALL.into_iter().find(|p| p.key() == key)
}

fn page_name(key: &str) -> String {
    page_of(key).map_or_else(|| key.to_owned(), |page| page.name().to_owned())
}

/// A value as the Import window shows it.
fn shown(value: &Value) -> String {
    match value {
        Value::Bool(true) => tr!("ui-options-share-on").to_owned(),
        Value::Bool(false) => tr!("ui-options-share-off").to_owned(),
        Value::Number(n) if n.is_f64() => {
            let text = format!("{:.3}", n.as_f64().unwrap_or_default());
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        Value::Number(n) => n.to_string(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(shown).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

/// A colour setting's swatch, before its numbers.
fn swatch(ui: &mut egui::Ui, value: &Value) {
    let Some(rgba) = value.as_array().filter(|a| a.len() == 4) else {
        return;
    };
    let c: Vec<u8> = rgba.iter().map(|v| v.as_u64().unwrap_or(0).min(255) as u8).collect();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let color = egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    ui.painter().rect_filled(rect, radius, color);
}

fn title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(15.0).strong().color(p.ink));
    ui.add_space(6.0);
}

fn muted(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).wrap());
}

pub(super) fn modals(ctx: &egui::Context, p: &Palette, s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult, open: bool) {
    if !open {
        st.share.export = None;
        st.share.import = None;
        return;
    }
    match st.share.demo.take() {
        Some(false) => st.share.open_export(s),
        Some(true) => {
            st.share.open_import();
            if let Some(im) = &mut st.share.import {
                im.text = demo_code(&im.rows.catalog);
                im.dirty = true;
            }
        }
        None => {}
    }
    export_modal(ctx, p, s, st);
    import_modal(ctx, p, s, st, r);
}

/// The code a friend could send: a darker, closer evening look.
fn demo_code(catalog: &Catalog) -> String {
    let mut friend = Settings::default();
    friend.draw_distance = 192.0;
    friend.vsync = !friend.vsync;
    friend.colors.chat_direct = [190, 160, 255, 255];
    friend.camera.fov = 0.9;
    share::export(&friend, catalog, LOOKS, "Cozy evening")
}

fn export_modal(ctx: &egui::Context, p: &Palette, s: &Settings, st: &mut OptionsUi) {
    let Some(ex) = &mut st.share.export else {
        return;
    };
    let mut close = false;
    let modal = widgets::Modal::new(egui::Id::unique("options_share_export")).show(ctx, |ui| {
        use widgets::{ActionKind, action_button, checkbox, primary_button_sized};
        ui.set_width(560.0);
        title(ui, p, tr!("ui-options-share-title"));
        muted(ui, p, tr!("ui-options-share-intro"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 24.0);
            if action_button(ui, p, "palette-filled", tr!("ui-options-share-looks"), ActionKind::Flat, size).clicked() {
                // the looks the user changed: a page left at its defaults
                // has nothing to say
                ex.pages = LOOKS.iter().copied().filter(|p| ex.counts.contains_key(p)).collect();
                ex.dirty = true;
            }
            if action_button(
                ui,
                p,
                "square-check-filled",
                tr!("ui-options-share-everything"),
                ActionKind::Flat,
                size,
            )
            .clicked()
            {
                ex.pages = ex.counts.keys().copied().collect();
                ex.dirty = true;
            }
            if action_button(ui, p, "x", tr!("ui-options-share-none"), ActionKind::Flat, size).clicked() {
                ex.pages.clear();
                ex.dirty = true;
            }
        });
        ui.add_space(4.0);
        // three columns: every page in sight, without a scroll
        egui::Grid::new("options_share_pages_grid")
            .num_columns(3)
            .spacing(Vec2::new(14.0, 4.0))
            .show(ui, |ui| {
                for (i, page) in SHARED_PAGES.iter().enumerate() {
                    let count = ex.counts.get(page).copied().unwrap_or(0);
                    let mut on = ex.pages.contains(page);
                    let label = tr!("ui-options-share-page", page = page_name(page), count = count);
                    let text = RichText::new(label).color(if count == 0 { p.muted } else { p.ink });
                    if checkbox(ui, p, &mut on, text).changed() {
                        if on {
                            ex.pages.insert(page);
                        } else {
                            ex.pages.remove(page);
                        }
                        ex.dirty = true;
                    }
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        ui.add_space(6.0);
        let name = ui.add(
            egui::TextEdit::singleline(&mut ex.name)
                .hint_text(tr!("ui-options-share-name"))
                .char_limit(share::MAX_NAME)
                .desired_width(f32::INFINITY),
        );
        ex.dirty |= name.changed();
        // A name edit and Copy can arrive on the same pass. Both the
        // preview and the clipboard use the choices made above.
        if ex.dirty {
            let pages: Vec<&str> = ex.pages.iter().copied().collect();
            ex.text = share::export(s, &ex.rows.catalog, &pages, &ex.name);
            ex.dirty = false;
            ex.copied = false;
        }
        ui.add_space(6.0);
        ScrollArea::vertical()
            .id_salt("options_share_text")
            .max_height(150.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut ex.text.as_str())
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
            });
        let shared: usize = ex.pages.iter().map(|p| ex.counts.get(p).copied().unwrap_or(0)).sum();
        ui.add_space(4.0);
        if ex.copied {
            muted(ui, p, &tr!("ui-options-share-copied", count = shared));
        } else {
            muted(ui, p, &tr!("ui-options-share-count", count = shared));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!ex.pages.is_empty(), |ui| {
                if primary_button_sized(ui, p, tr!("ui-options-share-copy"), Vec2::new(120.0, 26.0)).clicked() {
                    ui.ctx().copy_text(ex.text.clone());
                    ex.copied = true;
                    log::info!("settings share: code of {shared} settings copied");
                }
            });
            if action_button(ui, p, "x", tr!("common-close"), ActionKind::Flat, Vec2::new(0.0, 26.0)).clicked() {
                close = true;
            }
        });
    });
    if close || modal.should_close() {
        st.share.export = None;
    }
}

fn locks(st: &OptionsUi) -> Locks {
    Locks {
        camera_preset: st.rlva_camera_preset_locked,
        camera_fov: st.rlva_camera_fov_locked,
        sendim: st.rlva_sendim_locked,
        // RLVa's own page is never shared
        restricted: false,
    }
}

fn import_modal(ctx: &egui::Context, p: &Palette, s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult) {
    let locks = locks(st);
    let Some(im) = &mut st.share.import else {
        return;
    };
    if im.dirty || im.locks != locks {
        im.locks = locks;
        im.code = Code::parse(&im.text);
        im.plan = match &im.code {
            Ok(code) => Plan::new(code, s, &im.rows.catalog, &locks, im.reset_others),
            Err(_) => Plan::default(),
        };
        im.dirty = false;
    }
    let mut apply = false;
    let mut close = false;
    let modal = widgets::Modal::new(egui::Id::unique("options_share_import")).show(ctx, |ui| {
        use widgets::{ActionKind, action_button, checkbox, primary_button_sized};
        ui.set_width(520.0);
        title(ui, p, tr!("ui-options-share-import-title"));
        muted(ui, p, tr!("ui-options-share-import-intro"));
        ui.add_space(8.0);
        ScrollArea::vertical()
            .id_salt("options_share_paste")
            .max_height(110.0)
            .show(ui, |ui| {
                let field = ui.add(
                    egui::TextEdit::multiline(&mut im.text)
                        .id(egui::Id::unique("options_share_paste_field"))
                        .font(egui::TextStyle::Monospace)
                        .hint_text(share::HEADER)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                im.dirty |= field.changed();
            });
        ui.add_space(6.0);
        match &im.code {
            Err(_) if im.text.trim().is_empty() => {}
            Err(Refused::NotACode) => muted(ui, p, tr!("ui-options-share-not-a-code")),
            Err(Refused::TooLong) => muted(ui, p, tr!("ui-options-share-too-long")),
            Ok(code) => {
                if !code.name.is_empty() {
                    ui.label(RichText::new(&code.name).size(13.5).strong().color(p.ink));
                }
                let left_out = im.plan.refused + code.skipped;
                if left_out > 0 {
                    muted(ui, p, &tr!("ui-options-share-left-out", count = left_out));
                }
                if checkbox(ui, p, &mut im.reset_others, tr!("ui-options-share-reset-others"))
                    .on_hover_text(tr!("ui-options-share-reset-others-help"))
                    .changed()
                {
                    im.dirty = true;
                }
                ui.add_space(4.0);
                if im.plan.changes.is_empty() {
                    muted(ui, p, tr!("ui-options-share-nothing"));
                } else {
                    plan_list(ui, p, im);
                }
            }
        }
        let count = im.plan.changes.iter().filter(|c| !im.unticked.contains(&c.key)).count();
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(count > 0 && !im.dirty, |ui| {
                let label = tr!("ui-options-share-apply", count = count);
                if primary_button_sized(ui, p, &label, Vec2::new(150.0, 26.0)).clicked() {
                    apply = true;
                }
            });
            if action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, Vec2::new(0.0, 26.0)).clicked() {
                close = true;
            }
        });
    });
    if apply
        && !im.dirty
        && let Ok(code) = &im.code
    {
        let fresh = Plan::new(code, s, &im.rows.catalog, &locks, im.reset_others);
        if fresh != im.plan {
            im.plan = fresh;
            ctx.request_repaint();
            return;
        }
        let ticked = |c: &share::Change| !im.unticked.contains(&c.key) && !locks.locked(&c.key);
        let before: Vec<_> = im.plan.changes.iter().filter(|c| ticked(c)).cloned().collect();
        let applied = write_settings(s, r, |s| im.plan.apply_if(s, ticked));
        let name = code.name.clone();
        st.share.import = None;
        refresh_pages(st, r, &before);
        log::info!("settings share: {applied} settings imported");
        st.share.status = if name.is_empty() {
            tr!("ui-options-share-applied", count = applied)
        } else {
            tr!("ui-options-share-applied-named", count = applied, name = name)
        };
        st.share.undo = Some(Undo { before });
    } else if close || modal.should_close() {
        st.share.import = None;
    }
}

/// The changes, page by page: a tick per page (all its settings), then a
/// tick per setting, old → new.
fn plan_list(ui: &mut egui::Ui, p: &Palette, im: &mut Import) {
    ScrollArea::vertical()
        .id_salt("options_share_plan")
        .max_height(280.0)
        .show(ui, |ui| {
            for page in im.plan.pages() {
                let keys: Vec<String> = im.plan.changes.iter().filter(|c| c.page == page).map(|c| c.key.clone()).collect();
                let off = keys.iter().filter(|k| im.unticked.contains(*k)).count();
                let mut on = off < keys.len();
                let label = tr!("ui-options-share-page", page = page_name(page), count = keys.len());
                let mixed = off > 0 && off < keys.len();
                if widgets::checkbox_mixed(ui, p, &mut on, RichText::new(label).strong(), mixed).changed() {
                    for key in &keys {
                        if on {
                            im.unticked.remove(key);
                        } else {
                            im.unticked.insert(key.clone());
                        }
                    }
                }
                ui.indent(("options_share_plan_page", page), |ui| {
                    for change in im.plan.changes.iter().filter(|c| c.page == page) {
                        let mut on = !im.unticked.contains(&change.key);
                        let color = if on { p.ink } else { p.muted };
                        ui.horizontal_wrapped(|ui| {
                            let label = RichText::new(im.rows.label(&change.key)).size(12.0).color(color);
                            if widgets::checkbox(ui, p, &mut on, label).on_hover_text(&change.key).changed() {
                                if on {
                                    im.unticked.remove(&change.key);
                                } else {
                                    im.unticked.insert(change.key.clone());
                                }
                            }
                            ui.label(RichText::new(shown(&change.from)).size(12.0).color(p.muted));
                            if let Some(arrow) = crate::ui::icons::global("arrow-right") {
                                ui.add(egui::Image::new((arrow.id(), Vec2::splat(14.0))).tint(p.muted));
                            }
                            if change.key.starts_with("colors.") {
                                swatch(ui, &change.to);
                            }
                            let to = if change.reset {
                                tr!("ui-options-share-to-default", value = shown(&change.to))
                            } else {
                                shown(&change.to)
                            };
                            ui.label(RichText::new(to).size(12.0).strong().color(color));
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });
}

/// Match the Chat toggle: enabling the tab docks a detached Contacts
/// window. A write to an unrelated setting must leave it detached.
fn write_settings(s: &mut Settings, r: &mut OptionsResult, write: impl FnOnce(&mut Settings) -> usize) -> usize {
    let had_contacts = s.show_contacts_tab;
    let count = write(s);
    r.show_contacts_tab_on |= !had_contacts && s.show_contacts_tab;
    count
}

fn refresh_pages(st: &mut OptionsUi, r: &mut OptionsResult, changes: &[share::Change]) {
    let pages: BTreeSet<_> = changes.iter().map(|c| c.page).collect();
    for page in pages.into_iter().filter_map(page_of) {
        st.after_page_change(page, r);
    }
}

/// Restore only values still set to what was imported. Compare the user's
/// saved preferences, since a temporary graphics boost can change the live ones.
pub(super) fn undo(s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult) {
    st.share.sync_session(s);
    let Some(mut undo) = st.share.undo.take() else {
        return;
    };
    // a restriction that started after the import (RLVa's camera limits)
    // holds its settings: the undo leaves them as they are
    let locks = locks(st);
    let (mut ready, deferred): (Vec<_>, Vec<_>) = undo.before.into_iter().partition(|c| !locks.locked(&c.key));
    undo.before = deferred;
    // A locked entry waits until it can be read without the restriction.
    // On every retry a newer edit wins, even for a previously locked key.
    let candidates = ready.len();
    if !ready.is_empty() {
        let current: HashMap<_, _> = crate::settings::registry::entries(s, &crate::settings::registry::defaults())
            .into_iter()
            .map(|entry| (entry.key, entry.value))
            .collect();
        ready.retain(|c| current.get(&c.key) == Some(&c.to));
    }
    let kept_edits = ready.len() != candidates;
    let values: Vec<_> = ready.iter().map(|c| (c.key.as_str(), c.from.clone())).collect();
    let restored = write_settings(s, r, |s| crate::settings::registry::set_many(s, &values));
    if restored < ready.len() {
        let saved = crate::settings::registry::entries(s, &crate::settings::registry::defaults());
        ready.retain(|c| {
            let done = saved.iter().any(|e| e.key == c.key && e.value == c.from);
            if !done {
                undo.before.push(c.clone());
            }
            done
        });
    }
    refresh_pages(st, r, &ready);
    let pending = !undo.before.is_empty();
    if pending {
        st.share.undo = Some(undo);
    }
    st.share.status = match (pending, kept_edits) {
        (false, false) => tr!("ui-options-share-undone"),
        (false, true) => tr!("ui-options-share-undo-kept"),
        (true, true) => tr!("ui-options-share-undo-kept-pending"),
        (true, false) if ready.is_empty() => tr!("ui-options-share-undo-deferred"),
        (true, false) => tr!("ui-options-share-undo-partial"),
    }
    .to_owned();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ending_an_offline_demo_drops_the_preview_and_pending_undo() {
        let s = Settings::default();
        let mut state = State::default();
        state.open_import();
        state.undo = Some(Undo { before: Vec::new() });
        state.status = "imported".into();
        state.session_ended();
        state.sync_session(&s);
        assert!(state.import.is_none() && state.export.is_none());
        assert!(state.status.is_empty());
        assert!(!state.can_undo());
    }

    #[test]
    fn undo_keeps_newer_choices_both_immediately_and_after_a_lock_clears() {
        let catalog = Catalog::new([
            ("graphics", "draw_distance".into()),
            ("graphics", "max_avatars".into()),
            ("camera", "camera.fov".into()),
        ]);
        let code = Code::parse(&format!(
            "{}\ndraw_distance = 192.0\nmax_avatars = 12\ncamera.fov = 0.9",
            share::HEADER
        ))
        .unwrap();
        let mut s = Settings {
            draw_distance: 256.0,
            max_avatars: 24,
            ..Settings::default()
        };
        s.camera.fov = 1.0;
        let plan = Plan::new(&code, &s, &catalog, &Locks::default(), false);
        assert_eq!(plan.apply_if(&mut s, |_| true), 3);
        let mut st = OptionsUi::default();
        st.share.undo = Some(Undo { before: plan.changes });
        s.draw_distance = 160.0;
        st.rlva_camera_fov_locked = true;
        undo(&mut s, &mut st, &mut OptionsResult::default());
        assert_eq!((s.draw_distance, s.max_avatars, s.camera.fov), (160.0, 24, 0.9));
        assert_eq!(st.share.status, tr!("ui-options-share-undo-kept-pending"));
        assert!(st.share.can_undo());
        st.rlva_camera_fov_locked = false;
        s.camera.fov = 0.8;
        let mut r = OptionsResult::default();
        undo(&mut s, &mut st, &mut r);
        assert_eq!((s.draw_distance, s.camera.fov), (160.0, 0.8));
        assert!(!r.changed && !st.share.can_undo());
        assert_eq!(st.share.status, tr!("ui-options-share-undo-kept"));
    }

    #[test]
    fn copy_includes_a_name_edit_on_the_same_pass() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let s = Settings {
            draw_distance: 192.0,
            ..Settings::default()
        };
        let mut st = OptionsUi::default();
        st.share.open_export(&s);
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |_| export_modal(&ctx, &p, &s, &mut st)))
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        let field = ctx.memory(|m| m.focused()).expect("the name field");
        // Enter schedules the modal's primary button for the next pass.
        // Give the field focus again so that pass also edits the name.
        frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        ctx.memory_mut(|m| m.request_focus(field));
        let output = frame(vec![egui::Event::Text("Sunset".into())]);
        let ex = st.share.export.as_ref().unwrap();
        assert_eq!(ex.name, "Sunset");
        assert_eq!(Code::parse(&ex.text).unwrap().name, "Sunset");
        assert!(
            output
                .platform_output
                .commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == &ex.text))
        );
    }

    #[test]
    fn undo_belongs_to_the_interface_session_that_imported_the_values() {
        let dir = std::env::temp_dir().join(format!("aurora-share-{}", uuid::Uuid::new_v4()));
        let catalog = Catalog::new([("aurora", "classic_bars".into()), ("layout", "show_bug_report".into())]);
        let code = Code::parse(&format!("{}\nclassic_bars = true\nshow_bug_report = true", share::HEADER)).unwrap();
        for destination in ["same session", "logout", "other account", "new login"] {
            let mut s = Settings {
                classic_bars: false,
                show_bug_report: false,
                ..Settings::default()
            };
            s.select_interface_account(dir.join("first"));
            let mut st = OptionsUi::default();
            st.share.sync_session(&s);
            let plan = Plan::new(&code, &s, &catalog, &Locks::default(), false);
            assert_eq!(plan.apply_if(&mut s, |_| true), 2);
            st.share.undo = Some(Undo { before: plan.changes });
            st.share.status = "imported".into();
            // No resolved toolbar in this fixture, so logout writes no file.
            s.toolbar = None;
            match destination {
                "logout" => s.release_interface_account(),
                "other account" => {
                    s.select_interface_account(dir.join("second"));
                }
                "new login" => {
                    s.select_interface_account(dir.join("first"));
                }
                _ => {}
            }
            let mut r = OptionsResult::default();
            undo(&mut s, &mut st, &mut r);
            let restored = destination == "same session";
            assert_eq!((s.classic_bars, s.show_bug_report), (!restored, !restored), "{destination}");
            assert_eq!(r.changed, restored);
            assert!(!st.share.can_undo());
            if !restored {
                assert!(st.share.status.is_empty());
            }
        }
    }

    #[test]
    fn login_discards_a_preview_and_undo_from_before_login() {
        let mut s = Settings::default();
        let mut st = State::default();
        st.open_import();
        st.undo = Some(Undo { before: Vec::new() });
        s.select_interface_account(std::env::temp_dir().join(format!("aurora-share-{}", uuid::Uuid::new_v4())));
        st.sync_session(&s);
        assert!(st.import.is_none());
        assert!(!st.can_undo());
    }

    #[test]
    fn applying_and_undoing_scale_leave_the_unselected_auto_switch_temporary() {
        let catalog = Catalog::new([
            ("graphics", "render_scale_auto".into()),
            ("graphics", "render_scale_percent".into()),
        ]);
        for percent in [60, 80] {
            let mut s = Settings {
                render_scale_auto: true,
                render_scale_percent: 100,
                ..Settings::default()
            };
            s.hold_over(|s| (s.render_scale_auto, s.render_scale_percent) = (false, 60));
            let code = Code::parse(&format!(
                "{}\nrender_scale_auto = false\nrender_scale_percent = {percent}",
                share::HEADER
            ))
            .unwrap();
            let plan = Plan::new(&code, &s, &catalog, &Locks::default(), false);
            assert_eq!(plan.changes.len(), 2);
            let selected = |c: &share::Change| c.key == "render_scale_percent";
            let mut st = OptionsUi::default();
            st.share.undo = Some(Undo {
                before: plan.changes.iter().filter(|c| selected(c)).cloned().collect(),
            });
            assert_eq!(plan.apply_if(&mut s, selected), 1);
            assert!(!s.render_scale_auto);
            let saved = s.to_saved();
            assert_eq!((saved.render_scale_auto, saved.render_scale_percent), (true, percent));
            undo(&mut s, &mut st, &mut OptionsResult::default());
            let saved = s.to_saved();
            assert_eq!((saved.render_scale_auto, saved.render_scale_percent), (true, 100));
            // Even the one-by-one fallback is selective. A later manual
            // edit still adopts the switch as it always did.
            let values = [("render_scale_percent", json!(percent)), ("vsync", json!("invalid"))];
            assert_eq!(crate::settings::registry::set_many(&mut s, &values), 1);
            assert!(s.to_saved().render_scale_auto);
            s.render_scale_percent = 75;
            assert!(!s.to_saved().render_scale_auto);
        }
    }

    #[test]
    fn contacts_dock_only_when_apply_reset_or_undo_turns_the_tab_on() {
        let catalog = Catalog::new([("chat", "show_contacts_tab".into())]);
        for (initial, line, reset) in [
            (false, "show_contacts_tab = true", false),
            (false, "", true),
            (true, "show_contacts_tab = false", false),
        ] {
            let mut s = Settings {
                show_contacts_tab: initial,
                ..Settings::default()
            };
            let code = Code::parse(&format!("{}\npages: chat\n{line}", share::HEADER)).unwrap();
            let plan = Plan::new(&code, &s, &catalog, &Locks::default(), reset);
            let mut r = OptionsResult::default();
            assert_eq!(write_settings(&mut s, &mut r, |s| plan.apply_if(s, |_| true)), 1);
            assert_eq!(s.show_contacts_tab, !initial);
            assert_eq!(r.show_contacts_tab_on, !initial);
            let mut st = OptionsUi::default();
            st.share.undo = Some(Undo { before: plan.changes });
            let mut r = OptionsResult::default();
            undo(&mut s, &mut st, &mut r);
            assert_eq!(s.show_contacts_tab, initial);
            assert_eq!(r.show_contacts_tab_on, initial);
            assert!(!r.reset_camera);
            let mut r = OptionsResult::default();
            write_settings(&mut s, &mut r, |s| {
                crate::settings::registry::set_many(s, &[("draw_distance", json!(200.0))])
            });
            assert!(!r.show_contacts_tab_on);
        }
    }

    #[test]
    fn a_locked_camera_undo_can_be_retried_without_resetting_the_other_settings() {
        let mut st = OptionsUi::default();
        let mut s = Settings::default();
        s.camera.fov = 0.9;
        s.camera.offset_scale = 1.4;
        s.draw_distance = 192.0;
        let mut r = OptionsResult::default();
        let before = vec![
            share::Change {
                page: "camera",
                key: "camera.fov".into(),
                from: json!(1.0),
                to: json!(s.camera.fov),
                reset: false,
            },
            share::Change {
                page: "graphics",
                key: "draw_distance".into(),
                from: json!(300.0),
                to: json!(192.0),
                reset: false,
            },
        ];
        refresh_pages(&mut st, &mut r, &before);
        assert!(r.changed && !r.reset_camera);
        st.share.undo = Some(Undo { before });
        st.rlva_camera_fov_locked = true;
        undo(&mut s, &mut st, &mut r);
        assert_eq!(s.draw_distance, 300.0);
        assert_eq!(s.camera.fov, 0.9);
        assert!(st.share.can_undo());
        assert_eq!(st.share.status, tr!("ui-options-share-undo-partial"));
        s.draw_distance = 128.0;
        r = OptionsResult::default();
        undo(&mut s, &mut st, &mut r);
        assert!(!r.changed);
        assert_eq!(st.share.status, tr!("ui-options-share-undo-deferred"));
        st.rlva_camera_fov_locked = false;
        undo(&mut s, &mut st, &mut r);
        assert_eq!(s.camera.fov, 1.0);
        assert_eq!(s.camera.offset_scale, 1.4);
        assert_eq!(s.draw_distance, 128.0);
        assert!(r.changed && !r.reset_camera);
        assert!(!st.share.can_undo());
    }
}
