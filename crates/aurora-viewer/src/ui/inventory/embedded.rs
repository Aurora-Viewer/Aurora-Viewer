// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/lltexteditor.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llpreviewtexture.cpp, newview/llpreviewtexture.h,
//   newview/llviewertexteditor.cpp, newview/llviewertexteditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inline inventory segments, following LLEmbeddedItemSegment and
//! LLViewerTextEditor::handleDragAndDrop (Firestorm, LGPL 2.1).
//! Each attachment occupies one character, so selection, undo and deletion
//! use egui's editor while the icon and name reserve their actual width.

use super::*;
use aurora_net::inventory::notecard::Notecard;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};

/// The native key handler must leave Ctrl+S to the focused document editor.
pub fn save_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| {
        ctx.data(|d| d.get_temp::<u64>(id.with("document_save_frame")))
            .is_some_and(|frame| frame + 1 >= ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT))
    })
}

#[derive(Default)]
pub(super) struct EditorResult {
    pub changed: bool,
    pub save: bool,
    pub open: Option<char>,
    pub copy: Option<char>,
    /// an embedded object dragged out of the text, to rez in the world
    pub drag: Option<char>,
    pub drop: Option<(usize, Uuid)>,
    #[cfg(test)]
    galley: Option<std::sync::Arc<egui::Galley>>,
    #[cfg(test)]
    text_clip_rect: Option<egui::Rect>,
}

#[derive(Clone)]
struct Clipboard {
    text: String,
    card: Notecard,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Appearance<'a> {
    #[default]
    Classic,
    Source,
    CodeSource(
        Option<&'a super::markdown::Rendered>,
        &'a super::super::scripts::settings::ScriptSettings,
    ),
    Markdown(&'a super::markdown::Rendered, &'a super::super::scripts::settings::ScriptSettings),
}

pub(super) fn clipboard(ctx: &egui::Context, id: egui::Id, source: &mut Notecard, text: &str, editable: bool) {
    if !ctx.memory(|m| m.has_focus(id)) {
        return;
    }
    let key = egui::Id::unique("notecard_attachment_clipboard");
    let copying = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut)));
    let pasting = editable && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
    if !copying && !pasting {
        return;
    }
    if copying
        && let Some(state) = egui::TextEdit::load_state(ctx, id)
        && let Some(range) = state.cursor.char_range()
    {
        let [start, end] = range.sorted_cursors();
        let selected: String = text.chars().skip(start.index.0).take(end.index.0 - start.index.0).collect();
        if !selected.is_empty() {
            ctx.data_mut(|data| {
                data.insert_temp(
                    key,
                    Clipboard {
                        text: selected,
                        card: source.clone(),
                    },
                )
            });
        }
    }
    let clip = ctx.data_mut(|data| data.get_temp::<Clipboard>(key));
    ctx.input_mut(|input| {
        for event in &mut input.events {
            if editable
                && let egui::Event::Paste(pasted) = event
                && pasted
                    .chars()
                    .any(|c| c as u32 >= aurora_net::inventory::notecard::FIRST_EMBEDDED_CHAR)
            {
                if let Some(clip) = clip.as_ref().filter(|clip| clip.text == *pasted) {
                    *pasted = source.paste(pasted, &clip.card).unwrap_or_default();
                } else {
                    // Unverified system clipboard markers must never point to an
                    // unrelated item of this card, even when indices coincide.
                    pasted.retain(|c| (c as u32) < aurora_net::inventory::notecard::FIRST_EMBEDDED_CHAR);
                }
            }
        }
    });
}

pub(super) fn editor(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    id: egui::Id,
    text: &mut String,
    source: Option<&Notecard>,
    editable: bool,
    size: Vec2,
    appearance: Appearance<'_>,
) -> EditorResult {
    let style = if matches!(appearance, Appearance::Source | Appearance::CodeSource(..)) {
        egui::TextStyle::Monospace
    } else {
        egui::TextStyle::Body
    };
    let font = style.resolve(ui.style());
    let markdown = if let Appearance::Markdown(rendered, _) = &appearance {
        Some(*rendered)
    } else {
        None
    };
    let editable = editable && markdown.is_none();
    // Reserve a layer behind the immutable editor's transparent frame and text.
    // Native selection and cursor painting remain above the code surfaces.
    let code_background = markdown
        .filter(|rendered| !rendered.code_blocks.is_empty())
        .map(|_| ui.painter().add(egui::Shape::Noop));
    // The open find bar's matches (find.rs).
    let find = super::find::highlights(ui.ctx(), id);
    let label_font = egui::TextStyle::Body.resolve(ui.style());
    let mut labels = std::collections::HashMap::new();
    if let Some(source) = source {
        for marker in markdown.map_or(text.as_str(), |rendered| rendered.text.as_str()).chars() {
            if labels.contains_key(&marker) {
                continue;
            }
            if let Some(attachment) = source.attachment(marker) {
                let label = ui.fonts_mut(|fonts| fonts.layout_no_wrap(attachment.item.name.clone(), label_font.clone(), p.teal));
                labels.insert(marker, label);
            }
        }
    }
    // Braille blank is invisible but is not whitespace: egui must neither
    // trim an attachment at the beginning of a row nor split its width.
    let font_scale = super::super::fonts::scale(ui.ctx());
    let (blank, unit_width, line_height) = ui.fonts_mut(|fonts| {
        let blank = if fonts.has_glyph(&font, '\u{2800}') { '\u{2800}' } else { 'M' };
        let unit = egui::FontId::new(1.0, font.family.clone());
        // egui's glyph_width uses the nominal size, unlike shaped advances.
        (
            blank,
            fonts.glyph_width(&unit, blank) * font_scale,
            fonts.row_height(&font).max(fonts.row_height(&label_font)),
        )
    });
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let normal = TextFormat {
            font_id: font.clone(),
            color: p.ink,
            ..Default::default()
        };
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap_width;
        let mut append = |job: &mut LayoutJob, segment: &str, normal: TextFormat| {
            let mut start = 0;
            for (byte, marker) in segment.char_indices() {
                if let Some(label) = labels.get(&marker) {
                    job.append(&segment[start..byte], 0.0, normal.clone());
                    // One wide glyph keeps egui's character indices, wrapping and
                    // selection aligned with the one-character asset marker.
                    job.append(
                        &blank.to_string(),
                        0.0,
                        TextFormat {
                            font_id: egui::FontId::new((label.size().x + 24.0) / unit_width, font.family.clone()),
                            color: egui::Color32::TRANSPARENT,
                            line_height: Some(line_height.max(normal.font_id.size)),
                            ..normal.clone()
                        },
                    );
                    start = byte + marker.len_utf8();
                }
            }
            job.append(&segment[start..], 0.0, normal);
        };
        if let Appearance::Markdown(rendered, settings) = &appearance {
            rendered.layout(ui, p, settings, &mut append, &mut job);
        } else if let Appearance::CodeSource(Some(rendered), settings) = &appearance
            && rendered.source == buffer.as_str()
        {
            super::markdown::code::source_layout(rendered, p, settings, normal, &mut append, &mut job);
        } else {
            append(&mut job, buffer.as_str(), normal);
        }
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let show = |ui: &mut egui::Ui, buffer: &mut dyn egui::TextBuffer| {
        egui::TextEdit::multiline(buffer)
            .id(id)
            .desired_width(size.x)
            .min_size(size)
            .desired_rows(1)
            .font(style.clone())
            // #5462: Tab writes in the note instead of leaving it, as in
            // Firestorm's notecard (floater_preview_notecard.xml ignore_tab="false")
            .lock_focus(editable)
            .layouter(&mut layouter)
            .show(ui)
    };
    let mut output = if editable {
        if matches!(appearance, Appearance::CodeSource(..)) {
            let (mut output, changed) = super::super::scripts::edit_code(ui, id, text, &super::markdown::code::scope, show);
            if changed {
                output.response.mark_changed();
            }
            output
        } else {
            // LLTextEditor::handleSpecialKey: Tab pads to the next four-column
            // stop, Tab / Shift+Tab indent or outdent the selected lines; no
            // language, so no auto-indent nor comment shortcuts
            let (mut output, changed) = super::super::scripts::edit_code(ui, id, text, &|_, _| None, show);
            if changed {
                output.response.mark_changed();
            }
            output
        }
    } else {
        let text = markdown.map_or(text.as_str(), |rendered| rendered.text.as_str());
        super::super::scripts::show_code(ui, id, text, show)
    };
    // the Legacy notecard editor is spell checked and auto-replaced; not
    // the code view
    if editable && matches!(appearance, Appearance::Classic | Appearance::Source) {
        super::super::spelling::field(ui, p, &mut output, text, true);
    }
    // A selection held past the view scrolls the note, read-only views too
    // (LLViewerTextEditor is an LLTextEditor).
    crate::ui::widgets::text_drag_autoscroll(ui, &output.response);
    ui.ctx()
        .data_mut(|data| data.insert_temp(id.with("demo_rect"), output.response.rect));
    if let (Some(rendered), Some(slot)) = (markdown, code_background) {
        let rects = rendered.code_rects(
            &output.galley,
            output.galley_pos,
            output.text_clip_rect,
            ui.spacing().item_spacing.y * 0.5,
        );
        ui.painter().set(
            slot,
            egui::Shape::Vec(
                rects
                    .into_iter()
                    .map(|rect| egui::Shape::rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field))
                    .collect(),
            ),
        );
    }
    if let Some(found) = find {
        let clip = output.text_clip_rect.translate(-output.galley_pos.to_vec2());
        let focused = output.response.has_focus();
        let painter = ui.painter().with_clip_rect(output.text_clip_rect);
        for (rect, current) in super::find::rects(&output.galley, &found, clip.top(), clip.bottom()) {
            // over the text: the editor's field face is opaque. A light wash
            // keeps the glyphs readable; the match the bar went to also gets
            // an outline while the bar has the keyboard (with the keyboard
            // here, egui's own selection shows it)
            let rect = rect.translate(output.galley_pos.to_vec2());
            painter.add(egui::Shape::rect_filled(
                rect,
                egui::CornerRadius::ZERO,
                p.amber.gamma_multiply(0.3),
            ));
            if current && !focused {
                painter.add(egui::Shape::rect_stroke(
                    rect,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.5, p.amber),
                    egui::StrokeKind::Outside,
                ));
            }
        }
    }
    if super::find::take_scroll(ui.ctx(), id) {
        let cursor = output.state.cursor.char_range().unwrap_or_default().primary;
        let rect = output.galley.pos_from_cursor(cursor).translate(output.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    let mut result = EditorResult {
        changed: output.response.changed(),
        #[cfg(test)]
        galley: Some(output.galley.clone()),
        #[cfg(test)]
        text_clip_rect: Some(output.text_clip_rect),
        ..Default::default()
    };
    if output.response.has_focus() {
        let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
        ui.ctx().data_mut(|data| data.insert_temp(id.with("document_save_frame"), frame));
        result.save = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
    }
    if let Some(rendered) = markdown
        && let Some(pos) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|pos| output.text_clip_rect.contains(*pos))
    {
        let cursor = output.galley.cursor_from_pos(pos - output.galley_pos);
        let cursor_rect = output.galley.pos_from_cursor(cursor).translate(output.galley_pos.to_vec2());
        if (cursor_rect.min.x - pos.x).abs() < font.size
            && let Some((_, url)) = rendered.links.iter().find(|(range, _)| range.contains(&cursor.index.0))
            && (url.starts_with("https://") || url.starts_with("http://"))
        {
            egui::Response::clone(&output.response)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(url.as_ref());
            if output.response.clicked() {
                crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::OpenUrl(url.to_string()));
            }
        }
    }
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    if let Some(source) = source {
        for (index, marker) in markdown
            .map_or(text.as_str(), |rendered| rendered.text.as_str())
            .chars()
            .enumerate()
        {
            let Some(attachment) = source.attachment(marker) else { continue };
            let Some(label) = labels.get(&marker) else { continue };
            let mut cursor = CCursor::new(index);
            cursor.prefer_next_row = true;
            let pos = output.galley.pos_from_cursor(cursor).translate(output.galley_pos.to_vec2()).min;
            let rect = egui::Rect::from_min_size(pos, egui::vec2(label.size().x + 24.0, label.size().y));
            ui.ctx()
                .data_mut(|data| data.insert_temp(id.with(("demo_attachment", marker)), rect));
            if !output.text_clip_rect.intersects(rect) {
                continue;
            }
            if let Some(icon) = icons.get(item_icon(
                attachment.item.asset_type,
                attachment.item.inv_type,
                attachment.item.flags,
            )) {
                painter.image(
                    icon.id(),
                    egui::Rect::from_min_size(pos, Vec2::splat(16.0)),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    p.teal,
                );
            }
            painter.galley(pos + egui::vec2(20.0, 0.0), label.clone(), p.teal);
            painter.hline(pos.x + 20.0..=rect.right() - 4.0, rect.bottom(), egui::Stroke::new(0.5, p.teal));
            let response = ui.interact(
                rect.intersect(output.text_clip_rect),
                id.with(("attachment", index)),
                egui::Sense::click_and_drag(),
            );
            // handleHover begins a drag past the threshold. Only an object
            // has somewhere to go here: the world (dropObject).
            if super::drag::begins(ui, &response) && attachment.item.asset_type == 6 {
                result.drag = Some(marker);
            }
            // LLViewerTextEditor::handleMouseUp opens items on a single
            // click, never on the release of a drag.
            if response.clicked() && !super::drag::dragged_this_press(ui.ctx()) {
                result.open = Some(marker);
            }
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{}\n{}", attachment.item.name, attachment.item.desc));
            let _ = super::super::menu::context_menu(&response, p, |ui| {
                let open = ui.scope(|ui| super::super::menu::item(ui, p, "folder-open-filled", aurora_i18n::tr!("common-open")));
                ui.ctx()
                    .data_mut(|data| data.insert_temp(id.with(("demo_attachment_open", marker)), open.response.rect));
                if open.inner {
                    result.open = Some(marker);
                }
                let copy = ui.scope(|ui| super::super::menu::item(ui, p, "copy-filled", aurora_i18n::tr!("notecard-copy-inventory")));
                ui.ctx()
                    .data_mut(|data| data.insert_temp(id.with(("demo_attachment_copy", marker)), copy.response.rect));
                if copy.inner {
                    result.copy = Some(marker);
                }
            });
            // The popup is still drawn on the frame an outside click closes
            // it, so only its live state decides whether it owns that click.
            let menu_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
            // Attachment menus use a different response id than the TextEdit,
            // so the global text menu would otherwise open on top. Claim the
            // right click for this editor for the rest of the frame.
            if response.secondary_clicked() || menu_open || response.contains_pointer() {
                crate::ui::text_menu::claim_embedded_attachment(ui.ctx(), id);
            }
        }
        if editable
            && output
                .response
                .rect
                .contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(egui::Pos2::ZERO))
            && let Some(payload) = output.response.dnd_release_payload::<InvDrag>()
        {
            let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(output.galley_pos);
            // never between the parts of an emoji
            let mut cursor = output.galley.cursor_from_pos(pos - output.galley_pos);
            cursor.index = super::super::scripts::align_to_character(text, cursor.index, false);
            result.drop = Some((cursor.index.0, payload.0));
            let mut state = output.state;
            state.cursor.set_char_range(Some(CCursorRange::one(cursor + 1)));
            state.store(ui.ctx(), id);
            ui.ctx().memory_mut(|m| m.request_focus(id));
        }
    }
    result
}

pub(super) fn preview(
    ctx: &egui::Context,
    p: &Palette,
    st: &mut InventoryUi,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
) {
    // (@viewtexture refuses to open it, `App::open_notecard_attachment`; one
    // already open stays: RlvUIEnabler::filterFloaterViewXXX, rlvui.cpp,
    // validates the opening of "preview_texture" alone)
    let Some(item) = &st.attachment_preview else { return };
    let mut open = true;
    super::super::widgets::Floater::new(
        &format!("notecard_attachment_{}", st.ui_id),
        item.name.clone(),
        ctx.content_rect().center() - egui::vec2(180.0, 180.0),
        Vec2::splat(360.0),
    )
    .show(ctx, p, &mut open, |ui| {
        st.wanted_images.insert(item.asset_id);
        // The description heads the window, as in LLPreviewTexture's
        // floater_preview_texture.xml; the picture fills the rest and follows
        // the window's size, like a texture opened from the inventory (it was
        // capped at the texture's own pixel size).
        if !item.desc.is_empty() {
            ui.label(&item.desc);
        }
        let display = crate::ui::texture_library::texture_view::Display::default();
        crate::ui::texture_library::texture_view::picture(ui, p, images.get(&item.asset_id), None, &display, None);
    });
    if !open {
        st.attachment_preview = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, source: &mut Notecard, text: &mut String, editable: bool, events: Vec<egui::Event>) -> EditorResult {
        let mut result = EditorResult::default();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 400.0))),
                time: Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) as f64 * 0.1),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                clipboard(ctx, egui::Id::unique("note"), source, text, editable);
                result = editor(
                    ui,
                    &crate::theme::Theme::default().palette(),
                    &Icons::default(),
                    egui::Id::unique("note"),
                    text,
                    Some(source),
                    editable,
                    egui::vec2(600.0, 300.0),
                    Appearance::Classic,
                );
            },
        );
        let _ = headless_output(output);
        result
    }

    fn fixture() -> (Notecard, String) {
        let source = Notecard::decode(&crate::world::inventory::demo::note_asset(true)).expect("fixture");
        let text = source.text.clone();
        (source, text)
    }

    #[test]
    fn markdown_code_backgrounds_cover_whole_blocks_below_selectable_text() {
        fn flatten<'a>(shape: &'a egui::Shape, shapes: &mut Vec<&'a egui::Shape>) {
            if let egui::Shape::Vec(children) = shape {
                for child in children {
                    flatten(child, shapes);
                }
            } else {
                shapes.push(shape);
            }
        }
        let raw = "Before `inline` 🐺\n\n```lsl\ndefault {\n\n    llOwnerSay(\"A long line that wraps in a narrow preview\");\n}\n```\n\nBetween\n\n```text\nx\n```\n\n```\n```\n\nAfter";
        let rendered = super::super::markdown::Rendered::parse(raw);
        for width in [160.0, 480.0] {
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            let mut text = raw.to_owned();
            let mut result = None;
            let output = headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    result = Some(editor(
                        ui,
                        &p,
                        &Icons::default(),
                        egui::Id::unique("code_background"),
                        &mut text,
                        None,
                        false,
                        egui::vec2(width, 900.0),
                        Appearance::Markdown(&rendered, &Default::default()),
                    ));
                },
            ));
            assert_eq!(text, raw, "painting must not change the saved source");
            let result = result.expect("editor");
            let clip = result.text_clip_rect.expect("visible text bounds");
            let galley = result.galley.expect("text layout");
            let highlights: Vec<_> = galley
                .job
                .sections
                .iter()
                .filter(|section| section.format.background == p.field)
                .collect();
            assert_eq!(highlights.len(), 1, "only inline code keeps a glyph background");
            let range = &highlights[0].byte_range;
            assert_eq!(&galley.job.text[range.start.0..range.end.0], "inline");
            let mut shapes = Vec::new();
            for shape in &output.shapes {
                flatten(&shape.shape, &mut shapes);
            }
            let backgrounds: Vec<_> = shapes
                .iter()
                .enumerate()
                .filter_map(|(index, shape)| {
                    if let egui::Shape::Rect(rect) = shape
                        && rect.fill == p.field
                    {
                        Some((index, rect.rect))
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(backgrounds.len(), 3, "one rectangle for LSL, plain and empty blocks");
            let first = backgrounds[0].1;
            assert!(
                first.height() > 4.0 * egui::TextStyle::Monospace.resolve(&ctx.global_style()).size,
                "the surface must also cover blank and wrapped rows"
            );
            for (_, rect) in &backgrounds {
                assert_eq!(rect.left(), clip.left());
                assert_eq!(rect.right(), clip.right());
            }
            assert!(backgrounds.windows(2).all(|pair| pair[0].1.bottom() < pair[1].1.top()));
            let text_index = shapes
                .iter()
                .position(|shape| matches!(shape, egui::Shape::Text(_)))
                .expect("selectable text");
            assert!(
                backgrounds.iter().all(|(index, _)| *index < text_index),
                "surfaces stay below text and native selection"
            );
        }
    }

    fn key(key: egui::Key, command: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                ctrl: command,
                command,
                ..Default::default()
            },
        }
    }

    fn click(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            },
        ]
    }

    #[test]
    fn one_left_click_opens_the_attachment_directly_in_editable_and_read_only_notes() {
        for editable in [true, false] {
            for marker in ['\u{100000}', '\u{100001}', '\u{100002}'] {
                let ctx = egui::Context::default();
                let (mut source, mut text) = fixture();
                let original = text.clone();
                for _ in 0..5 {
                    frame(&ctx, &mut source, &mut text, editable, vec![]);
                }
                let attachment = ctx
                    .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique("note").with(("demo_attachment", marker))))
                    .expect("attachment");
                let pressed = frame(
                    &ctx,
                    &mut source,
                    &mut text,
                    editable,
                    click(attachment.center(), egui::PointerButton::Primary, true),
                );
                assert!(pressed.open.is_none());
                let released = frame(
                    &ctx,
                    &mut source,
                    &mut text,
                    editable,
                    click(attachment.center(), egui::PointerButton::Primary, false),
                );
                assert_eq!(released.open, Some(marker));
                assert!(released.copy.is_none());
                assert!(!egui::Popup::is_any_open(&ctx), "left click must open directly without a menu");
                assert_eq!(text, original);
                assert!(!released.changed);
            }
        }
    }

    #[test]
    fn right_click_keeps_open_and_copy_actions_in_editable_and_read_only_notes() {
        for editable in [true, false] {
            let button = egui::PointerButton::Secondary;
            for action in ["open", "copy"] {
                let ctx = egui::Context::default();
                let (mut source, mut text) = fixture();
                let original = text.clone();
                for _ in 0..5 {
                    frame(&ctx, &mut source, &mut text, editable, vec![]);
                }
                let id = egui::Id::unique("note");
                let marker = '\u{100000}';
                let attachment = ctx
                    .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
                    .expect("image");
                frame(&ctx, &mut source, &mut text, editable, click(attachment.center(), button, true));
                let result = frame(&ctx, &mut source, &mut text, editable, click(attachment.center(), button, false));
                assert!(egui::Popup::is_any_open(&ctx), "{button:?} must open the menu");
                assert!(
                    result.open.is_none() && result.copy.is_none(),
                    "opening the menu must not execute an action"
                );
                for _ in 0..2 {
                    frame(&ctx, &mut source, &mut text, editable, vec![]);
                }
                for entry in ["demo_attachment_open", "demo_attachment_copy"] {
                    assert!(ctx.data_mut(|data| data.get_temp::<egui::Rect>(id.with((entry, marker)))).is_some());
                }
                let key = if action == "open" {
                    "demo_attachment_open"
                } else {
                    "demo_attachment_copy"
                };
                let row = ctx
                    .data_mut(|data| data.get_temp::<egui::Rect>(id.with((key, marker))))
                    .expect("menu action");
                frame(
                    &ctx,
                    &mut source,
                    &mut text,
                    editable,
                    click(row.center(), egui::PointerButton::Primary, true),
                );
                let result = frame(
                    &ctx,
                    &mut source,
                    &mut text,
                    editable,
                    click(row.center(), egui::PointerButton::Primary, false),
                );
                assert_eq!(result.open, (action == "open").then_some(marker));
                assert_eq!(result.copy, (action == "copy").then_some(marker));
                assert!(!egui::Popup::is_any_open(&ctx), "selecting an action must close the menu");
                assert_eq!(text, original);
                assert!(!result.changed);
            }
        }
    }

    #[test]
    fn inventory_drop_below_the_text_uses_character_positions() {
        let ctx = egui::Context::default();
        let (mut source, mut text) = fixture();
        for _ in 0..5 {
            frame(&ctx, &mut source, &mut text, true, vec![]);
        }
        let id = egui::Id::unique("note");
        // Drag-and-drop remains available in blank space below the text.
        let rect = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with("demo_rect")))
            .expect("editor");
        let pos = rect.center();
        egui::DragAndDrop::set_payload(&ctx, InvDrag(Uuid::from_u128(8104)));
        frame(
            &ctx,
            &mut source,
            &mut text,
            true,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        let result = frame(
            &ctx,
            &mut source,
            &mut text,
            true,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert_eq!(result.drop, Some((text.chars().count(), Uuid::from_u128(8104))));
    }

    #[test]
    fn attachments_reserve_their_width_inline_and_at_wrapped_row_starts() {
        let ctx = egui::Context::default();
        let mut source = fixture().0;
        for prefix in ["", "abc", "a ".repeat(60).as_str()] {
            let mut text = format!("{prefix}\u{100000} suite");
            let result = frame(&ctx, &mut source, &mut text, true, vec![]);
            let galley = result.galley.expect("layout");
            let mut cursor = CCursor::new(prefix.chars().count());
            cursor.prefer_next_row = true;
            let start = galley.pos_from_cursor(cursor);
            let end = galley.pos_from_cursor(cursor + 1);
            let rect = ctx
                .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique("note").with(("demo_attachment", '\u{100000}'))))
                .expect("attachment");
            assert!(start.min.x >= 0.0, "attachment must not be trimmed at row start");
            assert!(
                (end.min.x - start.min.x - rect.width()).abs() < 2.0,
                "following text must clear the full label"
            );
            assert!((start.min.y - end.min.y).abs() < 1.0, "attachment is indivisible");
            assert!(start.height() < 30.0, "blank glyph must retain normal row height");
        }
    }

    #[test]
    fn deleting_and_undoing_an_attachment_preserves_its_metadata() {
        let ctx = egui::Context::default();
        let (mut source, mut text) = fixture();
        let original = text.clone();
        for _ in 0..5 {
            frame(&ctx, &mut source, &mut text, true, vec![]);
        }
        let id = egui::Id::unique("note");
        let index = text.chars().position(|c| c == '\u{100000}').expect("marker");
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(index), CCursor::new(index + 1))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        assert!(frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Backspace, false)]).changed);
        assert!(!text.contains('\u{100000}'));
        for _ in 0..5 {
            frame(&ctx, &mut source, &mut text, true, vec![]);
        }
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Z, true)]);
        assert_eq!(text, original);
        assert_eq!(
            Notecard::decode(&source.encode(&text).expect("save"))
                .expect("read")
                .attachment('\u{100000}')
                .expect("item")
                .item
                .asset_type,
            0
        );
    }

    /// The note's editor with `sample` and the cursor at `at`, focused.
    fn note_at(sample: &str, at: usize, editable: bool) -> (egui::Context, String) {
        let ctx = egui::Context::default();
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        let id = egui::Id::unique("note");
        let mut text = sample.to_owned();
        for focus in [false, false, true] {
            frame(&ctx, &mut Notecard::default(), &mut text, editable, vec![]);
            if focus {
                let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
                state.store(&ctx, id);
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        // the focus takes the arrows from the next frame on
        frame(&ctx, &mut Notecard::default(), &mut text, editable, vec![]);
        (ctx, text)
    }

    /// The ends of the note's selection: secondary, primary.
    fn selected(ctx: &egui::Context) -> (usize, usize) {
        let range = egui::TextEdit::load_state(ctx, egui::Id::unique("note"))
            .and_then(|state| state.cursor.char_range())
            .expect("cursor");
        (range.secondary.index.0, range.primary.index.0)
    }

    /// Presses and releases the left button `dx` past the cursor stop `at`.
    fn click_at(ctx: &egui::Context, text: &mut String, at: usize, dx: f32) {
        let mut card = Notecard::default();
        let shown = frame(ctx, &mut card, text, true, vec![]);
        let stop = shown.galley.expect("galley").pos_from_cursor(CCursor::new(at));
        let pos = shown.text_clip_rect.expect("text").min + stop.center().to_vec2() + egui::vec2(dx, 0.0);
        for pressed in [true, false] {
            frame(ctx, &mut card, text, true, click(pos, egui::PointerButton::Primary, pressed));
        }
    }

    #[test]
    fn the_cursor_stays_on_its_line_with_windows_line_endings() {
        // CR LF is one character, and egui's stop at a line's end is between
        // the two: it went to the start of the next line
        let sample = "abcd\r\nef\r\n\r\ngh";
        let (ctx, mut text) = note_at(sample, 1, true);
        let press = |text: &mut String, event| {
            frame(&ctx, &mut Notecard::default(), text, true, vec![event]);
            selected(&ctx).1
        };
        assert_eq!(press(&mut text, key(egui::Key::End, false)), 4);
        assert_eq!(press(&mut text, key(egui::Key::End, false)), 4, "End again stays");
        assert_eq!(press(&mut text, key(egui::Key::ArrowDown, false)), 8, "the end of a shorter line");
        assert_eq!(press(&mut text, key(egui::Key::ArrowDown, false)), 10, "an empty line");
        assert_eq!(
            press(&mut text, key(egui::Key::ArrowRight, false)),
            12,
            "Right crosses the line end"
        );
        assert_eq!(press(&mut text, key(egui::Key::ArrowLeft, false)), 10, "and Left");
        // a click past a line's end, and on the empty line
        for (line_end, dx) in [(4, 80.0), (8, 80.0), (10, 5.0)] {
            click_at(&ctx, &mut text, line_end, dx);
            assert_eq!(selected(&ctx), (line_end, line_end));
        }
        click_at(&ctx, &mut text, 4, 80.0);
        press(&mut text, egui::Event::Text("X".into()));
        assert_eq!(text, sample.replace("abcd", "abcdX"), "typed at the end of the line");
    }

    #[test]
    fn a_cursor_steps_whole_characters_around_an_input_method_at_rest() {
        let rosette = "x\u{1F3F5}\u{FE0F}y";
        let ime = |text: &str| {
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        // Wayland sends an empty preedit with nothing composed
        let (ctx, mut text) = note_at(rosette, 3, true);
        let left = key(egui::Key::ArrowLeft, false);
        frame(&ctx, &mut Notecard::default(), &mut text, true, vec![ime(""), left.clone()]);
        assert_eq!(selected(&ctx), (1, 1));
        // a click ends a composition, and no event tells of it
        let (ctx, mut text) = note_at(rosette, 3, true);
        frame(&ctx, &mut Notecard::default(), &mut text, true, vec![ime("a")]);
        assert_eq!(text, "x\u{1F3F5}\u{FE0F}ay", "composed after the emoji");
        click_at(&ctx, &mut text, 3, 0.0);
        assert_eq!(selected(&ctx), (3, 3));
        frame(&ctx, &mut Notecard::default(), &mut text, true, vec![left]);
        assert_eq!(selected(&ctx), (1, 1));
    }

    #[test]
    fn a_read_only_note_selects_whole_emoji() {
        let (ctx, mut text) = note_at("x\u{1F3F5}\u{FE0F}y", 1, false);
        let mut right = key(egui::Key::ArrowRight, false);
        if let egui::Event::Key { modifiers, .. } = &mut right {
            *modifiers = egui::Modifiers::SHIFT;
        }
        frame(&ctx, &mut Notecard::default(), &mut text, false, vec![right]);
        assert_eq!(selected(&ctx), (1, 3));
    }

    #[test]
    fn an_item_dropped_on_an_emoji_goes_beside_it() {
        let (ctx, mut text) = note_at("x\u{1F3F5}\u{FE0F}y", 0, true);
        let mut card = Notecard::default();
        let shown = frame(&ctx, &mut card, &mut text, true, vec![]);
        let galley = shown.galley.expect("galley");
        let min = shown.text_clip_rect.expect("text").min;
        let row = galley.pos_from_cursor(CCursor::new(2)).center();
        // the stop inside the emoji, wherever the font puts it
        let inside = (0..400)
            .map(|x| egui::vec2(x as f32 * 0.25, row.y))
            .find(|at| galley.cursor_from_pos(*at).index.0 == 2)
            .expect("a stop inside the emoji");
        egui::DragAndDrop::set_payload(&ctx, InvDrag(Uuid::from_u128(8104)));
        let press = click(min + egui::vec2(300.0, 200.0), egui::PointerButton::Primary, true);
        frame(&ctx, &mut card, &mut text, true, press);
        let release = click(min + inside, egui::PointerButton::Primary, false);
        let dropped = frame(&ctx, &mut card, &mut text, true, release).drop.expect("dropped");
        assert_eq!(dropped.0, 3, "after the emoji, not inside it");
    }

    #[test]
    fn the_cursor_moves_and_deletes_whole_emoji_like_alchemy() {
        // #5753: 🏵️ is U+1F3F5 U+FE0F and 👩‍💻 is U+1F469 U+200D U+1F4BB;
        // egui stepped one code point at a time, so Backspace removed only
        // the invisible selector and a click landed inside the emoji
        let ctx = egui::Context::default();
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        let id = egui::Id::unique("note");
        let mut source = Notecard::default();
        let place = |text: &mut String, sample: &str, at: usize| {
            *text = sample.to_owned();
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
            state.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        };
        let at = || {
            egui::TextEdit::load_state(&ctx, id)
                .and_then(|state| state.cursor.char_range())
                .expect("cursor")
                .primary
                .index
                .0
        };
        let mut text = String::new();
        for _ in 0..3 {
            frame(&ctx, &mut source, &mut text, true, vec![]);
        }
        for sample in ["x\u{1F3F5}\u{FE0F}y", "x\u{1F469}\u{200D}\u{1F4BB}y"] {
            let end = sample.chars().count() - 1; // before the y
            place(&mut text, sample, end);
            frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Backspace, false)]);
            assert_eq!(text, "xy", "Backspace removes the whole emoji");
            assert_eq!(at(), 1);
            place(&mut text, sample, 1);
            frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Delete, false)]);
            assert_eq!(text, "xy", "Delete removes the whole emoji");
            // the arrows step over it, both ways
            place(&mut text, sample, 1);
            frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::ArrowRight, false)]);
            assert_eq!(at(), end);
            frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::ArrowLeft, false)]);
            assert_eq!(at(), 1);
            // a cursor left inside it (a click on its invisible stop) goes to
            // its edge, and typing lands after the emoji; only a frame with
            // input aligns it (a click always brings pointer events)
            place(&mut text, sample, 2);
            frame(
                &ctx,
                &mut source,
                &mut text,
                true,
                vec![egui::Event::PointerMoved(egui::pos2(0.0, 0.0))],
            );
            assert_eq!(at(), end);
            frame(&ctx, &mut source, &mut text, true, vec![egui::Event::Text(" ".into())]);
            assert_eq!(text, sample.replace('y', " y"));
            // a move and an edit in the same frame (a low frame rate, a held
            // key): the edit lands where the move left the cursor
            let emoji = &sample[1..sample.len() - 1];
            place(&mut text, sample, end);
            frame(
                &ctx,
                &mut source,
                &mut text,
                true,
                vec![key(egui::Key::ArrowLeft, false), egui::Event::Text("a".into())],
            );
            frame(&ctx, &mut source, &mut text, true, vec![]);
            assert_eq!(text, format!("xa{emoji}y"), "typed before the emoji, not inside it");
            place(&mut text, sample, end);
            frame(
                &ctx,
                &mut source,
                &mut text,
                true,
                vec![key(egui::Key::ArrowLeft, false), key(egui::Key::Backspace, false)],
            );
            frame(&ctx, &mut source, &mut text, true, vec![]);
            assert_eq!(text, format!("{emoji}y"), "the x went, the emoji stayed whole");
            place(&mut text, sample, 0);
            frame(
                &ctx,
                &mut source,
                &mut text,
                true,
                vec![key(egui::Key::ArrowRight, false), key(egui::Key::ArrowRight, false)],
            );
            frame(&ctx, &mut source, &mut text, true, vec![]);
            assert_eq!(at(), end, "two presses: past the x, then past the whole emoji");
        }
        // a Left that `editing::keyboard` held behind a command (Ctrl+/)
        // reaches egui on the next frame and still steps over the emoji
        place(&mut text, "x\u{1F3F5}\u{FE0F}y", 4);
        frame(
            &ctx,
            &mut source,
            &mut text,
            true,
            vec![
                key(egui::Key::Backspace, false),
                key(egui::Key::Slash, true),
                key(egui::Key::ArrowLeft, false),
            ],
        );
        frame(&ctx, &mut source, &mut text, true, vec![]);
        frame(&ctx, &mut source, &mut text, true, vec![egui::Event::Text("a".into())]);
        assert_eq!(text, "xa\u{1F3F5}\u{FE0F}", "the replayed Left stopped before the emoji");
        // an input method composing an accent: its preedit range is egui's to
        // replace, not a cursor to align, or the commit types it twice
        place(&mut text, "e", 1);
        let preedit = |text: &str| {
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        frame(&ctx, &mut source, &mut text, true, vec![preedit("\u{301}")]);
        frame(
            &ctx,
            &mut source,
            &mut text,
            true,
            vec![egui::Event::PointerMoved(egui::pos2(0.0, 0.0))],
        );
        frame(&ctx, &mut source, &mut text, true, vec![preedit("\u{301}")]);
        frame(
            &ctx,
            &mut source,
            &mut text,
            true,
            vec![egui::Event::Ime(egui::ImeEvent::Commit("\u{301}".into()))],
        );
        assert_eq!(text, "e\u{301}", "the composed accent is typed once");
        // a character of one code point still steps by one
        place(&mut text, "x\u{1D400}\u{1D401}y", 3);
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Backspace, false)]);
        assert_eq!(text, "x\u{1D400}y");
        // and Backspace after spaces still removes a whole pseudo-tab
        place(&mut text, "a       b", 8);
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Backspace, false)]);
        assert_eq!(text, "a   b");
        // an accent typed after an embedded item goes alone: the item stays
        place(&mut text, "x\u{100000}\u{301}y", 3);
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Backspace, false)]);
        assert_eq!(text, "x\u{100000}y", "Backspace kept the item");
    }

    #[test]
    fn tab_indents_the_note_and_keeps_the_focus_like_firestorm() {
        // #5462: Tab moved the focus out of the note
        let ctx = egui::Context::default();
        let mut source = Notecard::default();
        let mut text = "ab\ncd".to_owned();
        for _ in 0..3 {
            frame(&ctx, &mut source, &mut text, true, vec![]);
        }
        let id = egui::Id::unique("note");
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(1))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        // a frame with the focus registers its Tab lock, as a click does
        frame(&ctx, &mut source, &mut text, true, vec![]);
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Tab, false)]);
        assert_eq!(text, "a   b\ncd", "padded to the next four-column stop");
        assert!(ctx.memory(|m| m.has_focus(id)));
        // the selected lines move by a stop, and back with Shift+Tab
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
        state.store(&ctx, id);
        frame(&ctx, &mut source, &mut text, true, vec![key(egui::Key::Tab, false)]);
        assert_eq!(text, "    a   b\n    cd");
        let shift_tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        frame(&ctx, &mut source, &mut text, true, vec![shift_tab.clone()]);
        assert_eq!(text, "a   b\ncd");
        assert!(ctx.memory(|m| m.has_focus(id)));
        // with no selection, the spaces before the cursor go back to the
        // previous stop, one at a time where text shares that stop
        text = "        x\ncd".to_owned();
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(8))));
        state.store(&ctx, id);
        frame(&ctx, &mut source, &mut text, true, vec![shift_tab.clone()]);
        assert_eq!(text, "    x\ncd");
        text = "a   b\ncd".to_owned();
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(4))));
        state.store(&ctx, id);
        frame(&ctx, &mut source, &mut text, true, vec![shift_tab]);
        assert_eq!(text, "a  b\ncd");
    }

    #[test]
    fn read_only_editor_keeps_the_text_and_rejects_inventory_drops() {
        let ctx = egui::Context::default();
        let (mut source, mut text) = fixture();
        let original = text.clone();
        for _ in 0..5 {
            frame(&ctx, &mut source, &mut text, false, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("note")));
        frame(&ctx, &mut source, &mut text, false, vec![egui::Event::Text("changed".into())]);
        assert_eq!(text, original);
        egui::DragAndDrop::set_payload(&ctx, InvDrag(Uuid::from_u128(8104)));
        let pos = egui::pos2(100.0, 100.0);
        let result = frame(
            &ctx,
            &mut source,
            &mut text,
            false,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
        );
        assert!(result.drop.is_none());
        assert_eq!(text, original);
    }

    #[test]
    fn clipboard_from_a_read_only_note_preserves_items_in_another_document() {
        let ctx = egui::Context::default();
        let (mut source, mut text) = fixture();
        for _ in 0..5 {
            frame(&ctx, &mut source, &mut text, false, vec![]);
        }
        let id = egui::Id::unique("note");
        let index = text.chars().position(|c| c == '\u{100000}').expect("image");
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor");
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(index), CCursor::new(index + 1))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, &mut source, &mut text, false, vec![egui::Event::Copy]);
        let mut other = Notecard::default();
        let mut draft = String::new();
        let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor after copy");
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(0))));
        state.store(&ctx, id);
        frame(&ctx, &mut other, &mut draft, true, vec![egui::Event::Paste("\u{100000}".into())]);
        assert_eq!(draft, "\u{100000}");
        assert_eq!(other.attachment('\u{100000}').expect("pasted image").item.asset_type, 0);
        assert!(!other.attachment('\u{100000}').expect("new item").saved);
        frame(&ctx, &mut other, &mut draft, true, vec![egui::Event::Paste("\u{100001}".into())]);
        assert_eq!(draft, "\u{100000}");
    }

    /// Run one frame of a notecard editor with the global text menu hooked,
    /// as the viewer does around the interface pass.
    fn frame_with_text_menu(
        ctx: &egui::Context,
        menu: &mut crate::ui::text_menu::TextMenu,
        source: &mut Notecard,
        text: &mut String,
        editable: bool,
        appearance: Appearance<'_>,
        events: Vec<egui::Event>,
    ) -> EditorResult {
        let mut result = EditorResult::default();
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 400.0))),
            time: Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) as f64 * 0.1),
            focused: true,
            events,
            ..Default::default()
        };
        menu.before(ctx, &mut raw.events, None);
        let p = crate::theme::Theme::default().palette();
        let output = ctx.run_ui(raw, |ui| {
            let id = egui::Id::unique("note");
            clipboard(ctx, id, source, text, editable);
            result = editor(
                ui,
                &p,
                &Icons::default(),
                id,
                text,
                Some(source),
                editable,
                egui::vec2(600.0, 300.0),
                appearance,
            );
            menu.after(ui.ctx(), &p);
        });
        let _ = headless_output(output);
        result
    }

    fn attachment_menu_entries_laid_out(ctx: &egui::Context, marker: char) -> bool {
        let id = egui::Id::unique("note");
        ctx.data_mut(|data| {
            data.get_temp::<egui::Rect>(id.with(("demo_attachment_open", marker))).is_some()
                && data.get_temp::<egui::Rect>(id.with(("demo_attachment_copy", marker))).is_some()
        })
    }

    #[test]
    fn editable_classic_attachment_right_click_keeps_text_menu_closed() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        let marker = '\u{100000}';
        let attachment = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
            .expect("attachment");
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            click(attachment.center(), egui::PointerButton::Secondary, true),
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            click(attachment.center(), egui::PointerButton::Secondary, false),
        );
        assert!(egui::Popup::is_any_open(&ctx), "attachment menu opens");
        assert!(!menu.is_open(), "global text menu must stay closed");
        for _ in 0..2 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        assert!(attachment_menu_entries_laid_out(&ctx, marker));
        assert!(!menu.is_open());
    }

    #[test]
    fn editable_code_source_attachment_right_click_keeps_text_menu_closed() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let settings = crate::ui::scripts::settings::ScriptSettings::default();
        let appearance = Appearance::CodeSource(None, &settings);
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, appearance, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, appearance, vec![]);
        let marker = '\u{100000}';
        let attachment = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
            .expect("attachment");
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            appearance,
            click(attachment.center(), egui::PointerButton::Secondary, true),
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            appearance,
            click(attachment.center(), egui::PointerButton::Secondary, false),
        );
        assert!(egui::Popup::is_any_open(&ctx), "attachment menu opens");
        assert!(!menu.is_open(), "global text menu must stay closed");
        for _ in 0..2 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, appearance, vec![]);
        }
        assert!(attachment_menu_entries_laid_out(&ctx, marker));
        assert!(!menu.is_open());
    }

    #[test]
    fn editable_classic_text_right_click_still_opens_text_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        let editor = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with("demo_rect")))
            .or_else(|| ctx.read_response(id).map(|r| r.rect))
            .expect("editor");
        // A point on the editor away from the first attachment.
        let attachments: Vec<_> = ['\u{100000}', '\u{100001}', '\u{100002}']
            .into_iter()
            .filter_map(|marker| ctx.data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker)))))
            .collect();
        let pos = egui::pos2(editor.left() + 8.0, editor.top() + 8.0);
        assert!(
            attachments.iter().all(|rect| !rect.contains(pos)),
            "pick a text point clear of attachments"
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            click(pos, egui::PointerButton::Secondary, true),
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            click(pos, egui::PointerButton::Secondary, false),
        );
        assert!(menu.is_open(), "right-click on text opens the text menu");
    }

    #[test]
    fn closing_attachment_menu_by_right_clicking_text_opens_text_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        let marker = '\u{100000}';
        let attachment = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
            .expect("attachment");
        let index = text.chars().position(|c| c == marker).expect("attachment index");
        let popup = id.with(("attachment", index)).with("popup");
        for pressed in [true, false] {
            frame_with_text_menu(
                &ctx,
                &mut menu,
                &mut source,
                &mut text,
                true,
                Appearance::Classic,
                click(attachment.center(), egui::PointerButton::Secondary, pressed),
            );
        }
        assert!(egui::Popup::is_id_open(&ctx, popup), "attachment menu opens");
        assert!(!menu.is_open(), "global text menu must stay closed");
        for _ in 0..2 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        assert!(attachment_menu_entries_laid_out(&ctx, marker));

        let editor = ctx.read_response(id).expect("editor").rect;
        let pos = egui::pos2(editor.left() + 8.0, editor.top() + 8.0);
        assert!(
            ['\u{100000}', '\u{100001}', '\u{100002}'].into_iter().all(|marker| {
                ctx.data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
                    .is_none_or(|rect| !rect.contains(pos))
            }),
            "pick a text point clear of attachments"
        );
        for pressed in [true, false] {
            frame_with_text_menu(
                &ctx,
                &mut menu,
                &mut source,
                &mut text,
                true,
                Appearance::Classic,
                click(pos, egui::PointerButton::Secondary, pressed),
            );
        }
        assert!(
            !egui::Popup::is_id_open(&ctx, popup),
            "right-click on text closes the attachment menu"
        );
        assert!(menu.is_open(), "the first right-click on text opens the text menu");
    }

    #[test]
    fn attachment_claim_expires_before_later_text_right_click() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        let marker = '\u{100000}';
        let attachment = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
            .expect("attachment");
        let index = text.chars().position(|c| c == marker).expect("attachment index");
        let popup = id.with(("attachment", index)).with("popup");
        for pressed in [true, false] {
            frame_with_text_menu(
                &ctx,
                &mut menu,
                &mut source,
                &mut text,
                true,
                Appearance::Classic,
                click(attachment.center(), egui::PointerButton::Secondary, pressed),
            );
        }
        assert!(egui::Popup::is_id_open(&ctx, popup), "attachment menu opens");
        assert!(!menu.is_open(), "global text menu must stay closed");

        let editor = ctx.read_response(id).expect("editor").rect;
        let pos = egui::pos2(editor.left() + 8.0, editor.top() + 8.0);
        assert!(
            ['\u{100000}', '\u{100001}', '\u{100002}'].into_iter().all(|marker| {
                ctx.data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
                    .is_none_or(|rect| !rect.contains(pos))
            }),
            "pick a text point clear of attachments"
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            vec![egui::Event::PointerMoved(pos)],
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            true,
            Appearance::Classic,
            vec![key(egui::Key::Escape, false)],
        );
        for _ in 0..2 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, true, Appearance::Classic, vec![]);
        }
        assert!(!egui::Popup::is_id_open(&ctx, popup), "Escape closes the attachment menu");
        assert!(!menu.is_open());

        for pressed in [true, false] {
            frame_with_text_menu(
                &ctx,
                &mut menu,
                &mut source,
                &mut text,
                true,
                Appearance::Classic,
                click(pos, egui::PointerButton::Secondary, pressed),
            );
        }
        assert!(menu.is_open(), "a later right-click on text opens the text menu");
    }

    #[test]
    fn read_only_markdown_preview_still_shows_attachment_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut menu = crate::ui::text_menu::TextMenu::default();
        let (mut source, mut text) = fixture();
        let rendered = super::super::markdown::Rendered::parse(&text);
        let settings = crate::ui::scripts::settings::ScriptSettings::default();
        let appearance = Appearance::Markdown(&rendered, &settings);
        let id = egui::Id::unique("note");
        for _ in 0..5 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, false, appearance, vec![]);
        }
        let marker = '\u{100000}';
        let attachment = ctx
            .data_mut(|data| data.get_temp::<egui::Rect>(id.with(("demo_attachment", marker))))
            .expect("attachment");
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            false,
            appearance,
            click(attachment.center(), egui::PointerButton::Secondary, true),
        );
        frame_with_text_menu(
            &ctx,
            &mut menu,
            &mut source,
            &mut text,
            false,
            appearance,
            click(attachment.center(), egui::PointerButton::Secondary, false),
        );
        assert!(egui::Popup::is_any_open(&ctx), "attachment menu opens");
        assert!(!menu.is_open(), "global text menu stays closed");
        for _ in 0..2 {
            frame_with_text_menu(&ctx, &mut menu, &mut source, &mut text, false, appearance, vec![]);
        }
        assert!(attachment_menu_entries_laid_out(&ctx, marker));
    }
}
