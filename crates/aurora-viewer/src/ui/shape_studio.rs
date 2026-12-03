// Ported from MCD Next (MCDUnreal/Source/MCDNext/MCDAppearance.cpp, docs/MCD-APPEARANCE.md),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! The Shape Studio: the Aurora style of the shape editor
//! (`Settings::classic_shape_editor` off), MCD Next's studio mode drawn with
//! Aurora's widgets. A glass panel on the left (the header card, twelve
//! categories with pictograms and change counters, a search over every
//! slider, the slider rows), an action bar under the avatar (undo, redo,
//! hold to compare, revert, save), a camera pill on the right (Auto, Face,
//! Upper, Full, Turn, Background) with the pose bar under it (AO, Standard, A,
//! T), and over the world (`scene`) the dimmed
//! background, the glowing region, the hover pin, the height ruler and the
//! viewfinder. It edits the same draft as the Legacy style
//! (`ui/shape.rs`), under the same rights, and saves the same way.

mod advanced;
mod pictogram;
mod scene;

use super::shape::{Action, dialogs, request_close};
use super::widgets::{self, ActionKind};
use crate::shape_editor::{
    State,
    studio::{self, CamTarget, Cat, Region},
};
use crate::theme::Palette;
use crate::world::World;
use egui::{Align2, Color32, Id, Pos2, Rect, RichText, Sense, Vec2};
use glam::Vec3;
use std::collections::HashMap;

pub use scene::JOINTS;

/// The panel's width (MCD: 410) and its distance from the work area's
/// edge.
const PANEL_W: f32 = 410.0;
const MARGIN: f32 = 14.0;
/// The camera pill's width and the room it keeps on the right.
const PILL_W: f32 = 64.0;
const PILL_ROOM: f32 = 96.0;
/// The category rail's width.
const RAIL_W: f32 = 66.0;

/// What the Studio needs of the frame: the projection of the world, our
/// avatar's joints (`scene::JOINTS`) and the camera.
pub struct Frame<'a> {
    pub projector: &'a super::hud::Projector,
    pub joints: &'a HashMap<&'static str, Vec3>,
    pub eye: Vec3,
    pub focus: Vec3,
    /// Aurora's Avatar Studio has the view: only the way back shows.
    pub suspended: bool,
    /// Now, in seconds since 1970 (the drafts' time).
    pub unix_now: i64,
}

/// The Studio's window (a floater: moved, resized, minimized, remembered).
/// It stays in the viewer's window (`widgets::STAYS_INSIDE`).
pub(crate) const PANEL_ID: &str = "shape_studio";
/// Its smallest size: the rail, a slider row and the header still fit.
const PANEL_MIN: Vec2 = Vec2::new(380.0, 460.0);

/// Where the panel is now (its default place before it was ever shown).
fn panel_rect(ctx: &egui::Context) -> Rect {
    let work = super::layout::work_area(ctx);
    egui::AreaState::load(ctx, Id::unique(PANEL_ID))
        .filter(|a| a.size.is_some())
        .map(|a| a.rect())
        .unwrap_or_else(|| {
            Rect::from_min_size(
                work.min + Vec2::splat(MARGIN),
                Vec2::new(PANEL_W, (work.height() - 2.0 * MARGIN).max(PANEL_MIN.y)),
            )
        })
}

/// The free area beside the panel, where the avatar stands (MCD: the
/// camera centres the avatar there): right of the panel when it is on the
/// left half, else left of it; the camera pill keeps its room on the right.
pub fn free_area(ctx: &egui::Context) -> Rect {
    let work = super::layout::work_area(ctx);
    let panel = panel_rect(ctx);
    let right = work.right() - PILL_ROOM;
    let (left, right) = if panel.center().x < work.center().x {
        ((panel.right() + MARGIN).min(right - 200.0), right)
    } else {
        (work.left(), (panel.left() - MARGIN).max(work.left() + 200.0))
    };
    Rect::from_min_max(Pos2::new(left, work.top()), Pos2::new(right, work.bottom()))
}

/// The avatar's stature as the editor shows it: the body size of the
/// draft's shape plus LLPanelEditWearable's 0.195 m (as the Legacy style).
pub fn stature(world: &World, params: &std::collections::BTreeMap<i32, f32>) -> f32 {
    let lib = &world.avatar_lib;
    let weights = lib.shape_params.weights_with(world.server_visual_params(), params);
    let shape = lib.shape_params.shape_weights(weights, &lib.rig);
    let (_, height) = crate::scene::shape::body_size(&lib.rig, &shape.local_pos, &shape.scale);
    height + 0.195
}

/// `stature` for a frame: the camera and the height ruler ask for it every
/// frame, and each computation rebuilds every weight and the skeleton. It
/// is recomputed only when the draft's weights or the server's change.
pub fn stature_cached(cache: &mut Option<(u64, f32)>, world: &World, params: &std::collections::BTreeMap<i32, f32>) -> f32 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    world.server_visual_params().hash(&mut hasher);
    for (id, weight) in params {
        id.hash(&mut hasher);
        weight.to_bits().hash(&mut hasher);
    }
    let key = hasher.finish();
    match *cache {
        Some((k, height)) if k == key => height,
        _ => {
            let height = stature(world, params);
            *cache = Some((key, height));
            height
        }
    }
}

/// The Studio, while the shape editor is open in the Aurora style. Returns
/// the actions for the app and the sliders shown (their hint images).
pub fn show(ctx: &egui::Context, p: &Palette, world: &mut World, st: &mut State, frame: &Frame) -> (Vec<Action>, Vec<i32>) {
    let mut actions = Vec::new();
    let mut visible = Vec::new();
    if !st.open {
        return (actions, visible);
    }
    let now = ctx.input(|i| i.time);
    let had_confirmation = st.close_confirmation;
    let had_copy = st.copy_name.is_some();
    let modal = had_confirmation || had_copy;
    let mut changed = false;
    st.editing = false;
    let modify = st.draft.as_ref().is_some_and(|d| d.can_modify(world));
    if let Some((message, imported)) = st.xml.poll(st.draft.as_mut(), modify, &world.avatar_lib.shape_params) {
        st.message = message;
        changed |= imported;
        if imported && let Some((d, h)) = st.studio_parts() {
            h.commit(d);
        }
    }
    if let Some(message) = st.xml_export.poll() {
        st.message = message;
    }
    if st.studio.catalogue.is_empty() {
        st.studio.catalogue = studio::catalogue(&world.avatar_lib.shape_params);
    }
    // MCD's keys, while no text field has the keyboard: B held compares,
    // Ctrl+Z / Ctrl+Y undo and redo, Escape is Done
    let typing = ctx.egui_wants_keyboard_input();
    let mut close = false;
    if !typing && !modal && st.draft.is_some() {
        let (hold_b, undo, redo, escape) = ctx.input(|i| {
            // the shortcuts from the key presses themselves, with the
            // modifiers each one carries
            let pressed = |key: egui::Key, shift: bool| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. }
                        if *k == key && modifiers.command && modifiers.shift == shift)
                })
            };
            (
                i.key_down(egui::Key::B) && !i.modifiers.command,
                pressed(egui::Key::Z, false),
                pressed(egui::Key::Y, false) || pressed(egui::Key::Z, true),
                i.key_pressed(egui::Key::Escape),
            )
        });
        let busy = st.draft.as_ref().is_some_and(|d| d.pending.is_some()) || st.deform.saver.busy();
        // one history for the shape and Advanced Deformation, whichever
        // tab is shown
        if modify && !busy && ((undo && undo_any(st)) || (redo && redo_any(st))) {
            changed = true;
        }
        st.studio.compare_key = hold_b;
        close |= escape;
    } else {
        st.studio.compare_key = false;
    }
    let hovered_before = st.studio.hover.take();
    let mut compare_button = false;
    let mut hover = None;
    let mut drag = None;

    // ------------------------------------------------------------ Avatar Studio
    // Aurora's Avatar Studio has the view: the edits wait, one button
    // leads back
    if frame.suspended {
        egui::Area::new(Id::unique("shape_studio_back"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(
                super::layout::work_area(ctx).center().x,
                super::layout::work_area(ctx).top() + 56.0,
            ))
            .show(ctx, |ui| {
                widgets::island(ui, p, |ui| {
                    if widgets::action_button(
                        ui,
                        p,
                        "arrow-left",
                        aurora_i18n::tr!("shape-studio-back-to-studio"),
                        ActionKind::Primary,
                        Vec2::new(0.0, 30.0),
                    )
                    .clicked()
                    {
                        actions.push(Action::ShapeStudio);
                    }
                });
            });
        dialogs(ctx, p, world, st, had_copy, had_confirmation, &mut actions);
        if changed {
            st.changed(world);
        }
        return (actions, visible);
    }

    // ------------------------------------------------------------ the panel
    let work = super::layout::work_area(ctx);
    let mut open = true;
    let mut floater = widgets::Floater::new(
        PANEL_ID,
        aurora_i18n::tr!("shape-studio-title"),
        work.min + Vec2::splat(MARGIN),
        Vec2::new(PANEL_W, (work.height() - 2.0 * MARGIN).max(PANEL_MIN.y)),
    )
    .help(aurora_i18n::tr!("shape-help"));
    floater.min_size = PANEL_MIN;
    floater.show(ctx, p, &mut open, |ui| {
        toolbar(ui, p, world, st, modify, frame.unix_now, now, &mut actions, &mut changed);
        if st.draft.is_none() {
            loading(ui, p, st, &mut actions);
            return;
        }
        changed |= draft_offer(ui, p, st);
        changed |= header_card(ui, p, world, st, modify);
        ui.add_space(8.0);
        let total: usize = st.studio.catalogue.iter().map(|c| c.sliders.len()).sum();
        let hint = aurora_i18n::tr!("shape-studio-search", count = total as i64);
        widgets::search_field(ui, p, &mut st.studio.query, &hint, ui.available_width());
        ui.add_space(8.0);
        let rest = ui.available_size();
        ui.allocate_ui_with_layout(rest, egui::Layout::left_to_right(egui::Align::Min), |ui| {
            rail(ui, p, st, now, rest.y);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                let (c, h, d) = list(ui, p, st, modify, now, &mut visible);
                changed |= c;
                hover = h;
                drag = d;
            });
        });
    });
    if !open {
        close = true;
    }
    let panel = panel_rect(ctx);

    // ------------------------------------------------------------ the action bar
    let free = free_area(ctx);
    if st.draft.is_some() {
        let bar = egui::Area::new(Id::unique("shape_studio_actions"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(free.center().x, free.bottom() - 16.0))
            .show(ctx, |ui| {
                widgets::overlay(ui, p, egui::Margin::symmetric(10, 8), |ui| {
                    ui.horizontal(|ui| {
                        let (c, held) = action_bar(ui, p, world, st, modify, &mut actions, &mut close);
                        changed |= c;
                        compare_button = held;
                    });
                });
            })
            .response
            .rect;
        // the avatar turned left or right, over the bar
        egui::Area::new(Id::unique("shape_studio_turn"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(bar.center().x, bar.top() - 8.0))
            .show(ctx, |ui| {
                widgets::overlay(ui, p, egui::Margin::same(5), |ui| {
                    ui.horizontal(|ui| turn_slider(ui, p, st));
                });
            });
    }

    // ------------------------------------------------------------ the camera lock
    egui::Area::new(Id::unique("shape_studio_lock"))
        .order(egui::Order::Middle)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(free.center().x, free.top() + 16.0))
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(5), |ui| {
                camera_lock(ui, p, st);
            });
        });

    // ------------------------------------------------------------ the zoom
    // upright, beside the camera bar on the right
    egui::Area::new(Id::unique("shape_studio_zoom"))
        .order(egui::Order::Middle)
        .pivot(Align2::RIGHT_CENTER)
        .fixed_pos(Pos2::new(
            super::layout::work_area(ctx).right() - 16.0 - PILL_W - 8.0,
            free.center().y,
        ))
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(5), |ui| {
                ui.vertical_centered(|ui| zoom_slider(ui, p, st));
            });
        });

    // ------------------------------------------------------------ the camera pill
    egui::Area::new(Id::unique("shape_studio_camera"))
        .order(egui::Order::Middle)
        .pivot(Align2::RIGHT_CENTER)
        .fixed_pos(Pos2::new(super::layout::work_area(ctx).right() - 16.0, free.center().y))
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(5), |ui| {
                ui.set_width(PILL_W - 10.0);
                camera_pill(ui, p, st);
            });
            // the pose, a bar of its own under the camera's
            ui.add_space(8.0);
            widgets::overlay(ui, p, egui::Margin::same(5), |ui| {
                ui.set_width(PILL_W - 10.0);
                pose_pill(ui, p, st);
            });
        });

    // hold to compare: the button or B, while held
    let compare = compare_button || st.studio.compare_key || st.studio.demo_compare;
    if st.studio.history.set_compare(compare) {
        changed = true;
    }
    st.studio.hover = hover.or(if st.studio.demo_hold { hovered_before } else { None });
    if drag.is_some() || !st.studio.demo_hold {
        st.studio.drag = drag;
    }

    // the editor's messages (saved, refused, imported…) as MCD's toasts
    if st.message != st.studio.toast_source {
        st.studio.toast_source = st.message.clone();
        if !st.message.is_empty() {
            let message = st.message.clone();
            st.studio.say(message, now);
        }
    }

    // ------------------------------------------------------------ over the world
    scene::paint(ctx, p, world, st, frame, panel, free, now);

    if close && !modal {
        request_close(world, st);
    }
    dialogs(ctx, p, world, st, had_copy, had_confirmation, &mut actions);
    advanced::dialogs(ctx, p, st);
    if changed {
        st.changed(world);
    }
    (actions, visible)
}

/// The panel's toolbar: back to Appearance; Aurora's Avatar Studio, the
/// local drafts and the "⋯" menu (hint images, XML import / export).
#[allow(clippy::too_many_arguments)]
fn toolbar(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut State,
    modify: bool,
    unix_now: i64,
    now: f64,
    actions: &mut Vec<Action>,
    changed: &mut bool,
) {
    let busy = st.draft.as_ref().is_some_and(|d| d.pending.is_some());
    ui.horizontal(|ui| {
        if widgets::action_button(
            ui,
            p,
            "arrow-left",
            aurora_i18n::tr!("shape-studio-back"),
            ActionKind::Flat,
            Vec2::new(0.0, 28.0),
        )
        .on_hover_text(aurora_i18n::tr!("shape-studio-back-hint"))
        .clicked()
        {
            actions.push(Action::Outfit);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let import = modify && !busy && !st.xml.busy() && st.draft.is_some();
            let export = st.draft.as_ref().is_some_and(|d| d.can_export_xml(world)) && !st.xml_export.busy();
            let mut hints = false;
            let (mut do_import, mut do_export) = (false, false);
            widgets::icon_menu(ui, p, "dots", aurora_i18n::tr!("shape-studio-more"), |ui| {
                hints = super::menu::check(ui, p, "photo-filled", aurora_i18n::tr!("shape-hints"), st.hints, true);
                do_import = super::menu::item_if(ui, p, "file-import", aurora_i18n::tr!("appearance-xml-import-button"), import);
                do_export = super::menu::item_if(ui, p, "file-export", aurora_i18n::tr!("appearance-xml-export-button"), export);
            });
            if hints {
                st.hints = !st.hints;
            }
            if do_import && let Some(draft) = &st.draft {
                st.message.clear();
                st.xml.start(ui.ctx(), draft);
            }
            if do_export && let Some(draft) = &st.draft {
                st.message.clear();
                if let Err(message) = st.xml_export.start(ui.ctx(), draft, true, &world.avatar_lib.shape_params) {
                    st.message = message;
                }
            }
            *changed |= drafts_menu(ui, p, st, modify && !busy, unix_now, now);
            if widgets::action_button(
                ui,
                p,
                "man-filled",
                aurora_i18n::tr!("avatar-studio-title"),
                ActionKind::Flat,
                Vec2::new(0.0, 28.0),
            )
            .on_hover_text(aurora_i18n::tr!("shape-studio-avatar-studio-hint"))
            .clicked()
            {
                actions.push(Action::AvatarStudio);
            }
        });
    });
    ui.add_space(8.0);
}

/// "Drafts": save the edit as a local draft, load or delete one. Returns
/// whether the shape changed (a draft loaded, one undo step).
fn drafts_menu(ui: &mut egui::Ui, p: &Palette, st: &mut State, editable: bool, unix_now: i64, now: f64) -> bool {
    let dirty = st.draft.as_ref().is_some_and(|d| d.dirty());
    let mut save = false;
    let mut load = None;
    let mut delete = None;
    let mut rename = None;
    let names: Vec<(String, String)> = st
        .studio
        .drafts
        .list
        .iter()
        .map(|d| (d.title().to_owned(), crate::shape_editor::drafts::when(d.saved)))
        .collect();
    let button = match super::icons::global("history") {
        Some(t) => egui::Button::image_and_text(
            egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), Vec2::splat(14.0))).tint(p.muted),
            aurora_i18n::tr!("shape-studio-drafts"),
        ),
        None => egui::Button::new(aurora_i18n::tr!("shape-studio-drafts")),
    };
    let response = super::menu::button(ui, p, button, |ui| {
        save = super::menu::item_if(ui, p, "device-floppy-filled", aurora_i18n::tr!("shape-studio-draft-save"), dirty);
        if names.is_empty() {
            ui.label(
                RichText::new(aurora_i18n::tr!("shape-studio-drafts-none"))
                    .size(12.0)
                    .color(p.muted),
            );
            return;
        }
        super::menu::section(ui, p, aurora_i18n::tr!("shape-studio-drafts"));
        for (i, (name, when)) in names.iter().enumerate() {
            ui.horizontal(|ui| {
                if widgets::icon_button(ui, p, "trash-filled", aurora_i18n::tr!("shape-studio-draft-delete"), true) {
                    delete = Some(i);
                }
                // apart, so that a slip does not delete
                ui.add_space(4.0);
                if widgets::icon_button(ui, p, "pencil-filled", aurora_i18n::tr!("shape-studio-draft-rename"), true) {
                    rename = Some(i);
                    ui.close();
                }
                // the date stays at the row's end, greyed
                let picked = if editable {
                    super::menu::item_detail(ui, p, "history", name, when)
                } else {
                    super::menu::item_if(ui, p, "history", name, false)
                };
                if picked {
                    load = Some(i);
                }
            });
        }
    })
    .on_hover_text(aurora_i18n::tr!("shape-studio-drafts-hint"));
    // once the demo's arrival has settled (a window change closes menus)
    if st.studio.demo_drafts_menu && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) >= 700 {
        st.studio.demo_drafts_menu = false;
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&response));
    }
    let mut changed = false;
    if save && let Some(draft) = &st.draft {
        let advanced = st.deform.draft_part();
        let name = st.studio.drafts.save(draft, advanced, unix_now).name.clone();
        st.studio.say(aurora_i18n::tr!("shape-studio-draft-saved", name = name), now);
    }
    if let Some(i) = load {
        changed = load_draft(st, i, now);
    }
    if let Some(i) = delete {
        st.studio.drafts.delete(i);
        st.studio.draft_offer = None;
        st.studio.draft_rename = None;
    }
    if let Some(i) = rename
        && let Some(saved) = st.studio.drafts.list.get(i)
    {
        st.studio.draft_rename = Some((i, saved.title().to_owned()));
    }
    rename_draft(ui.ctx(), p, st);
    changed
}

/// The Rename dialog of the Drafts menu: a name of the user's own, the date
/// kept beside it.
fn rename_draft(ctx: &egui::Context, p: &Palette, st: &mut State) {
    let Some((index, name)) = st.studio.draft_rename.as_mut() else {
        return;
    };
    let index = *index;
    let mut done = None;
    let response = widgets::Modal::new(Id::unique("shape_studio_draft_rename")).show(ctx, |ui| {
        ui.set_width(350.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("shape-studio-draft-rename-title"))
                .strong()
                .size(17.0),
        );
        let field = ui.add(
            egui::TextEdit::singleline(name)
                .hint_text(aurora_i18n::tr!("shape-studio-draft-rename-hint"))
                .desired_width(f32::INFINITY),
        );
        field.request_focus();
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            done = Some(true);
        }
        ui.horizontal(|ui| {
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                done = Some(false);
            }
            if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("shape-studio-draft-rename"), Vec2::new(140.0, 30.0)).clicked() {
                done = Some(true);
            }
        });
    });
    if response.should_close() && done.is_none() {
        done = Some(false);
    }
    match done {
        Some(true) => {
            let name = name.clone();
            st.studio.drafts.rename(index, &name);
            st.studio.draft_rename = None;
        }
        Some(false) => st.studio.draft_rename = None,
        None => {}
    }
}

/// A local draft into the edited shape and Advanced Deformation, as one
/// undo step of both: undo goes back to what was there before.
fn load_draft(st: &mut State, index: usize, now: f64) -> bool {
    let Some(saved) = st.studio.drafts.list.get(index).cloned() else {
        return false;
    };
    // edits still open become their own steps first
    st.deform.end_edit();
    let Some((d, h)) = st.studio_parts() else {
        return false;
    };
    h.commit(d);
    let step = studio::next_step();
    crate::shape_editor::drafts::apply(&saved, d);
    let mut changed = h.commit_at(d, step);
    if st.deform.active {
        changed |= st.deform.load_draft(step, saved.advanced.as_ref());
    }
    st.studio.draft_offer = None;
    st.studio.say(aurora_i18n::tr!("shape-studio-draft-loaded", name = saved.name), now);
    changed
}

/// On opening, a draft of the worn shape is offered to continue.
fn draft_offer(ui: &mut egui::Ui, p: &Palette, st: &mut State) -> bool {
    let Some(index) = st.studio.draft_offer else {
        return false;
    };
    let Some(name) = st.studio.drafts.list.get(index).map(|d| d.name.clone()) else {
        st.studio.draft_offer = None;
        return false;
    };
    let now = ui.input(|i| i.time);
    let mut changed = false;
    widgets::notice(ui, p, widgets::NoticeKind::Question, |ui| {
        ui.label(aurora_i18n::tr!("shape-studio-draft-offer", name = name));
        ui.horizontal(|ui| {
            if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("shape-studio-draft-continue"), Vec2::new(120.0, 26.0)).clicked() {
                changed = load_draft(st, index, now);
            }
            if widgets::flat_button(ui, p, aurora_i18n::tr!("shape-studio-draft-dismiss")).clicked() {
                st.studio.draft_offer = None;
            }
        });
    });
    ui.add_space(8.0);
    changed
}

fn loading(ui: &mut egui::Ui, p: &Palette, st: &State, actions: &mut Vec<Action>) {
    ui.label(
        RichText::new(if st.loading.is_some() {
            aurora_i18n::tr!("shape-loading")
        } else {
            &st.message
        })
        .color(p.muted),
    );
    if st.loading.is_none()
        && widgets::action_button(
            ui,
            p,
            "refresh",
            aurora_i18n::tr!("shape-retry"),
            ActionKind::Flat,
            Vec2::new(120.0, 30.0),
        )
        .clicked()
    {
        actions.push(Action::Retry);
    }
}

/// A small tag after a slider's name ("System only", "Female").
fn tag(ui: &mut egui::Ui, p: &Palette, text: &str, tip: Option<&str>) {
    let (galley, w) = widgets::tag_pill_layout(ui, text, p.muted);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
    widgets::paint_tag_pill(ui, galley, rect, p.muted, p.raised);
    if let Some(tip) = tip {
        response.on_hover_text(tip);
    }
}

/// The header card's two lines: the shape's name (with its rights tag) and
/// its state.
const NAME_ROW: f32 = 20.0;
const STATE_ROW: f32 = 16.0;

/// MCD `HeaderShape`'s card: the shape's name, its state (saved, or how
/// many changes are not), its rights, Female / Male.
fn header_card(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut State, modify: bool) -> bool {
    let mut changed = false;
    let Some(draft) = st.draft.as_ref() else {
        return false;
    };
    let copy = draft.can_copy(world);
    let busy = draft.pending.is_some();
    let changes = studio::changes(draft);
    let name = draft.item.name.clone();
    let male = studio::is_male(&draft.edited.params);
    let card = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 58.0));
    ui.painter()
        .rect_filled(card, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.10));
    ui.painter().rect_stroke(
        card,
        ui.visuals().window_corner_radius,
        egui::Stroke::new(1.0, p.violet.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(card.shrink2(Vec2::new(10.0, 7.0))), |ui| {
        ui.horizontal_centered(|ui| {
            pictogram::show(ui, Region::Height, 36.0, p.muted.gamma_multiply(0.6), p.violet_light);
            ui.add_space(4.0);
            let seg = widgets::segmented_size(
                ui,
                &[(aurora_i18n::tr!("shape-female"), true), (aurora_i18n::tr!("shape-male"), true)],
            );
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - seg.x - 12.0).max(80.0));
                // two tight lines centred in the card: the name, then its
                // state right under it (they hung apart, the state near the
                // card's bottom edge)
                ui.spacing_mut().item_spacing.y = 2.0;
                let block = NAME_ROW + 2.0 + STATE_ROW;
                ui.add_space(((ui.available_height() - block) * 0.5).max(0.0));
                let row = |ui: &mut egui::Ui, height: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_height(height);
                            add(ui);
                        },
                    );
                };
                let mut rights = if modify {
                    aurora_i18n::tr!("shape-studio-modify").to_owned()
                } else {
                    aurora_i18n::tr!("shape-studio-no-modify").to_owned()
                };
                if copy {
                    rights = format!("{rights} · {}", aurora_i18n::tr!("shape-studio-copy"));
                }
                let (_, tag_w) = widgets::tag_pill_layout(ui, &rights, p.muted);
                row(ui, NAME_ROW, &mut |ui| {
                    let room = (ui.available_width() - tag_w - 8.0).max(40.0);
                    ui.add_sized(
                        Vec2::new(
                            room.min(widgets::elided_galley(ui, RichText::new(&name).strong(), room).size().x),
                            18.0,
                        ),
                        egui::Label::new(RichText::new(&name).strong().color(p.ink)).truncate(),
                    );
                    tag(ui, p, &rights, (!modify).then_some(aurora_i18n::tr!("shape-readonly")));
                });
                row(ui, STATE_ROW, &mut |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    widgets::status_dot(ui, if changes > 0 { p.warn } else { p.success });
                    let state = if busy {
                        aurora_i18n::tr!("shape-saving").to_owned()
                    } else if changes > 0 {
                        aurora_i18n::tr!("shape-studio-changes", count = changes as i64)
                    } else {
                        aurora_i18n::tr!("shape-studio-saved").to_owned()
                    };
                    ui.add(egui::Label::new(RichText::new(state).size(12.0).color(p.muted)).truncate());
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut selected = usize::from(male);
                ui.add_enabled_ui(modify && !busy, |ui| {
                    if widgets::segmented(
                        ui,
                        p,
                        &mut selected,
                        &[(aurora_i18n::tr!("shape-female"), true), (aurora_i18n::tr!("shape-male"), true)],
                    ) && let Some((d, h)) = st.studio_parts()
                    {
                        changed = h.set_male(d, selected == 1);
                    }
                });
            });
        });
    });
    ui.advance_cursor_after_rect(card);
    changed
}

/// MCD `BodyShape`'s rail: the nine categories, each with its pictogram
/// and a badge counting its changes.
fn rail(ui: &mut egui::Ui, p: &Palette, st: &mut State, now: f64, height: f32) {
    let Some(draft) = st.draft.as_ref() else {
        return;
    };
    let counts: Vec<usize> = st.studio.catalogue.iter().map(|c| studio::changes_in(draft, c)).collect();
    let mut picked = None;
    ui.allocate_ui_with_layout(Vec2::new(RAIL_W, height), egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("shape_studio_rail")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(RAIL_W - 6.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, c) in st.studio.catalogue.iter().enumerate() {
                    let selected = st.studio.category == i && st.studio.query.trim().is_empty();
                    let (rect, response) = ui.allocate_exact_size(Vec2::new(RAIL_W - 6.0, 58.0), Sense::click());
                    let fill = if selected {
                        p.violet.gamma_multiply(0.18)
                    } else if response.hovered() {
                        p.raised
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
                    let icon = Rect::from_center_size(rect.center_top() + Vec2::new(0.0, 20.0), Vec2::splat(28.0));
                    pictogram::paint(
                        ui.painter(),
                        icon,
                        c.cat.icon(),
                        p.muted.gamma_multiply(0.55),
                        if selected { p.violet_light } else { p.muted },
                    );
                    ui.painter().text(
                        rect.center_bottom() - Vec2::new(0.0, 9.0),
                        Align2::CENTER_CENTER,
                        c.cat.label(),
                        egui::FontId::proportional(11.0),
                        if selected { p.ink } else { p.muted },
                    );
                    if counts[i] > 0 {
                        widgets::unread_count(
                            ui.painter(),
                            p,
                            rect.right_top() + Vec2::new(-4.0, 4.0),
                            counts[i],
                            widgets::CountSize::List,
                        );
                    }
                    if response.on_hover_text(c.cat.label()).clicked() {
                        picked = Some(i);
                    }
                }
            });
    });
    if let Some(i) = picked {
        st.studio.pick(i, now);
    }
}

/// The slider list (MCD `RebuildList`): the category's sliders under its
/// title, or every slider that matches the search under its category's
/// name. Returns (changed, hovered slider, dragged slider).
fn list(
    ui: &mut egui::Ui,
    p: &Palette,
    st: &mut State,
    modify: bool,
    now: f64,
    visible: &mut Vec<i32>,
) -> (bool, Option<i32>, Option<i32>) {
    let mut changed = false;
    let mut hover = None;
    let mut drag = None;
    let Some(draft) = st.draft.as_ref() else {
        return (false, None, None);
    };
    let male = studio::is_male(&draft.edited.params);
    let query = st.studio.query.trim().to_lowercase();
    // (category, slider index) rows, with a heading before each category
    // of the search's hits
    let mut rows: Vec<(usize, Option<usize>)> = Vec::new();
    if query.is_empty() {
        if let Some(c) = st.studio.current() {
            let ci = st.studio.catalogue.iter().position(|x| x.cat == c.cat).unwrap_or(0);
            for (si, s) in c.sliders.iter().enumerate() {
                if studio::for_sex(s.param, male) {
                    rows.push((ci, Some(si)));
                }
            }
        }
    } else {
        for (ci, c) in st.studio.catalogue.iter().enumerate() {
            let hits: Vec<usize> = c
                .sliders
                .iter()
                .enumerate()
                .filter(|(_, s)| studio::for_sex(s.param, male) && studio::matches(s, c.cat, &query))
                .map(|(si, _)| si)
                .collect();
            if !hits.is_empty() {
                rows.push((ci, None));
                rows.extend(hits.into_iter().map(|si| (ci, Some(si))));
            }
        }
    }
    // the category's title, its count and camera, and Reset category
    if query.is_empty()
        && let Some(c) = st.studio.current()
    {
        let count = rows.len();
        let resettable = studio::changes_in(draft, c) > 0 && modify && draft.pending.is_none();
        let ids: Vec<i32> = c.sliders.iter().map(|s| s.param.id).collect();
        let mut reset = false;
        let advanced_shown = st.deform.unlocked();
        let advanced_enabled = modify && draft.pending.is_none() && !st.deform.saver.busy();
        let mut advanced_on = st.deform.enabled;
        let mut advanced_switched = false;
        let info = aurora_i18n::tr!(
            "shape-studio-category-info",
            count = count as i64,
            camera = camera_label(c.cat.camera())
        );
        // the title and Reset on one line, the count and the camera in
        // full on the next
        ui.horizontal(|ui| {
            ui.label(RichText::new(c.cat.label()).strong().size(17.0).color(p.ink));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                reset = widgets::action_button_if(
                    ui,
                    p,
                    "restore",
                    aurora_i18n::tr!("shape-studio-reset-category"),
                    ActionKind::Flat,
                    Vec2::new(0.0, 24.0),
                    resettable,
                )
                .on_hover_text(aurora_i18n::tr!("shape-studio-reset-category-hint"))
                .clicked();
                // Advanced Deformation On / Off: with and without it, its
                // values kept (an Aurora addition, at the author's request)
                ui.add_space(8.0);
                advanced_switched = advanced::switch(ui, p, &mut advanced_on, advanced_shown, advanced_enabled);
            });
        });
        ui.add(egui::Label::new(RichText::new(&info).size(11.5).color(p.muted_dim)).wrap());
        if reset && let Some((d, h)) = st.studio_parts() {
            changed |= h.revert_params(d, &ids);
        }
        if advanced_switched {
            st.deform.enabled = advanced_on;
            changed = true;
        }
        ui.add_space(4.0);
        // Advanced Deformation: the category's second tab
        if let Some(cat) = st.studio.current().map(|c| c.cat)
            && advanced::tabs(ui, p, st, cat)
        {
            if advanced::list(ui, p, st, cat, modify) {
                st.editing = true;
            }
            return (changed, None, None);
        }
    }
    if !modify {
        ui.label(RichText::new(aurora_i18n::tr!("shape-readonly")).size(12.0).color(p.warn));
    }
    if rows.is_empty() {
        ui.label(RichText::new(aurora_i18n::tr!("shape-studio-no-match", query = st.studio.query.trim().to_owned())).color(p.muted));
        return (changed, None, None);
    }
    let busy = st.draft.as_ref().is_some_and(|d| d.pending.is_some());
    let image = 64.0;
    egui::ScrollArea::vertical()
        .id_salt(("shape_studio_list", st.studio.category, query.clone()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (ci, si) in rows {
                let Some(si) = si else {
                    let cat = st.studio.catalogue[ci].cat;
                    ui.add_space(8.0);
                    ui.label(RichText::new(cat.label().to_uppercase()).size(11.0).strong().color(p.muted_dim));
                    continue;
                };
                let slider = st.studio.catalogue[ci].sliders[si];
                let cat = st.studio.catalogue[ci].cat;
                visible.push(slider.param.id);
                let out = slider_row(ui, p, st, slider, cat, modify && !busy, image, now);
                changed |= out.changed;
                if out.hovered {
                    hover = Some(slider.param.id);
                }
                if out.dragging {
                    drag = Some(slider.param.id);
                }
            }
        });
    (changed, hover, drag)
}

fn camera_label(target: CamTarget) -> &'static str {
    match target {
        CamTarget::Full => aurora_i18n::tr!("shape-studio-camera-full"),
        CamTarget::Upper => aurora_i18n::tr!("shape-studio-camera-upper"),
        CamTarget::Face => aurora_i18n::tr!("shape-studio-camera-face"),
        CamTarget::Eyes => aurora_i18n::tr!("shape-group-eyes"),
        CamTarget::Ears => aurora_i18n::tr!("shape-group-ears"),
        CamTarget::Nose => aurora_i18n::tr!("shape-group-nose"),
        CamTarget::Mouth => aurora_i18n::tr!("shape-group-mouth"),
        CamTarget::Chin => aurora_i18n::tr!("shape-group-chin"),
        CamTarget::Torso => aurora_i18n::tr!("shape-studio-cat-chest"),
        CamTarget::Legs => aurora_i18n::tr!("shape-group-legs"),
    }
}

struct RowOut {
    changed: bool,
    hovered: bool,
    dragging: bool,
}

/// MCD `SliderRow`: the pictogram, the name with a dot while it differs
/// from the saved shape and its tags, the slider with the default and the
/// saved marks, the end labels, the value field; the hint images below
/// when they are on (Aurora's).
#[allow(clippy::too_many_arguments)]
fn slider_row(
    ui: &mut egui::Ui,
    p: &Palette,
    st: &mut State,
    slider: studio::Slider,
    _cat: Cat,
    enabled: bool,
    image: f32,
    now: f64,
) -> RowOut {
    let param = slider.param;
    let (label, lo, hi) = param.labels();
    let mut out = RowOut {
        changed: false,
        hovered: false,
        dragging: false,
    };
    let Some(draft) = st.draft.as_ref() else {
        return out;
    };
    let value = studio::value(draft, param);
    let saved = studio::saved(draft, param);
    let default = studio::to_slider(param.default, param.min, param.max);
    let differs = value != saved;
    let top = ui.cursor().min;
    let width = ui.available_width();
    let mut new_value = None;
    let mut commit = false;
    let row = ui.push_id(param.id, |ui| {
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // the pictogram: the part in the accent, dimmed when only
                // the system body follows
                let lit = if slider.system_only { p.muted } else { p.violet_light };
                pictogram::show(ui, slider.region, 30.0, p.muted.gamma_multiply(0.5), lit);
                ui.vertical(|ui| {
                    ui.set_width(width - 30.0 - 60.0 - 2.0 * ui.spacing().item_spacing.x);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let name = RichText::new(label)
                            .strong()
                            .color(if slider.system_only { p.muted } else { p.ink });
                        ui.label(name);
                        // (the dot's room is always kept: the widgets after
                        // it keep their ids, a drag is not lost when it
                        // appears)
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        if differs {
                            ui.painter().circle_filled(r.center(), 3.0, p.violet_light);
                        }
                        if slider.system_only {
                            tag(
                                ui,
                                p,
                                aurora_i18n::tr!("shape-studio-system-only"),
                                Some(aurora_i18n::tr!("shape-studio-system-only-hint")),
                            );
                        } else if param.sex == 1 {
                            tag(ui, p, aurora_i18n::tr!("shape-female"), None);
                        } else if param.sex == 2 {
                            tag(ui, p, aurora_i18n::tr!("shape-male"), None);
                        }
                    });
                    let s = track(ui, p, param.id, value, saved, default, enabled);
                    if let Some(v) = s.value {
                        new_value = Some(v);
                    }
                    commit |= s.commit;
                    out.dragging = s.dragging;
                    if s.grabbed {
                        st.studio.light(slider.region, now);
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(lo).size(11.0).color(p.muted_dim));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(hi).size(11.0).color(p.muted_dim));
                        });
                    });
                });
                ui.add_enabled_ui(enabled, |ui| {
                    let mut v = value;
                    let field = ui.add_sized(Vec2::new(48.0, 26.0), egui::DragValue::new(&mut v).range(0..=100).speed(0.3));
                    if field.changed() && v != value {
                        new_value = Some(v);
                        st.studio.light(slider.region, now);
                        // a value typed is one step when the field is left
                        // (Enter, Tab, a click elsewhere), a drag of the
                        // field when it ends, an arrow key at once
                        commit |= !field.dragged() && !field.has_focus();
                    }
                    commit |= field.drag_stopped() || field.lost_focus();
                    st.editing |= field.dragged() || field.has_focus();
                });
            });
            if st.hints {
                ui.horizontal(|ui| {
                    ui.add_space(38.0);
                    for (max, text) in [(false, lo), (true, hi)] {
                        ui.vertical(|ui| {
                            if hint_image(ui, p, st, param, max, image).clicked() && enabled {
                                new_value = Some((value + if max { 1 } else { -1 }).clamp(0, 100));
                                commit = true;
                            }
                            ui.add(egui::Label::new(RichText::new(text).size(10.5).color(p.muted)).truncate());
                        });
                    }
                });
            }
            ui.add_space(6.0);
        });
    });
    let rect = Rect::from_min_max(top, Pos2::new(top.x + width, row.response.rect.bottom()));
    out.hovered = ui.rect_contains_pointer(rect) || out.dragging;
    st.editing |= out.dragging;
    if let Some(v) = new_value
        && let Some(d) = st.draft.as_mut()
        && v != studio::value(d, param)
    {
        studio::set(d, param, v);
        out.changed = true;
    }
    if commit && let Some((d, h)) = st.studio_parts() {
        h.commit(d);
    }
    out
}

fn hint_image(
    ui: &mut egui::Ui,
    p: &Palette,
    st: &State,
    param: &crate::shape_editor::catalog::Param,
    max: bool,
    size: f32,
) -> egui::Response {
    let size = Vec2::splat(size);
    let response = if let Some(model) = st.models.get(&(param.id, max)) {
        let view = aurora_render::preview::View {
            yaw: param.angle.to_radians(),
            pitch: 0.0,
            distance: param.distance * if param.group == 0 { 1.6 } else { 1.32 },
            background: p.field.to_normalized_gamma_f32(),
            ambient: [0.42; 3],
            ..Default::default()
        };
        aurora_render::preview::paint_hint(ui, ui.scope_id().with(max), model.clone(), view, size)
    } else {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
        response
    };
    ui.painter().rect_stroke(
        response.rect,
        ui.visuals().window_corner_radius,
        egui::Stroke::new(1.0, if response.hovered() { p.violet_light } else { p.raised }),
        egui::StrokeKind::Inside,
    );
    response
}

struct Track {
    value: Option<i32>,
    commit: bool,
    dragging: bool,
    grabbed: bool,
}

/// MCD `SShapeSlider`: the track, the fill from the default to the value,
/// the default's mark, the saved value's yellow mark while it differs, the
/// knob gliding to the value (bigger while hovered or dragged). A press or a
/// drag sets the value (one undo step when released), a double click goes
/// back to the saved value, the wheel moves it by one.
fn track(ui: &mut egui::Ui, p: &Palette, id: i32, value: i32, saved: i32, default: i32, enabled: bool) -> Track {
    let size = Vec2::new(ui.available_width(), 20.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    // its own id: a drag holds whatever the row shows meanwhile
    let response = ui.interact(
        rect,
        Id::unique("shape_studio_track").with(id),
        if enabled { Sense::click_and_drag() } else { Sense::hover() },
    );
    let mut out = Track {
        value: None,
        commit: false,
        dragging: false,
        grabbed: false,
    };
    let inner = rect.width() - 14.0;
    let x = |pct: f32| rect.left() + 7.0 + inner.max(1.0) * pct / 100.0;
    if enabled {
        if response.drag_started() || response.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
            out.grabbed = true;
        }
        if (response.dragged() || response.is_pointer_button_down_on())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let v = ((pos.x - rect.left() - 7.0) / inner.max(1.0) * 100.0).round() as i32;
            out.value = Some(v.clamp(0, 100));
            out.dragging = true;
        }
        if response.drag_stopped() || response.clicked() {
            out.commit = true;
        }
        if response.double_clicked() {
            out.value = Some(saved);
            out.commit = true;
        }
        if response.hovered() {
            let steps: f32 = ui.ctx().input_mut(|i| {
                let steps: f32 = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y.signum()),
                        _ => None,
                    })
                    .sum();
                if steps != 0.0 {
                    i.smooth_scroll_delta = Vec2::ZERO;
                }
                steps
            });
            if steps != 0.0 {
                out.value = Some((value + steps as i32).clamp(0, 100));
                out.commit = true;
                out.grabbed = true;
            }
        }
    }
    if !ui.is_rect_visible(rect) {
        return out;
    }
    let ctx = ui.ctx();
    let shown = ctx.animate_value_with_time(response.id, value as f32, 0.08);
    let grow = ctx.animate_bool_with_time(response.id.with("grow"), enabled && (response.hovered() || response.dragged()), 0.1);
    let painter = ui.painter();
    let y = rect.center().y;
    let th = 3.0 + grow;
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 7.0, y - th * 0.5),
        Pos2::new(rect.right() - 7.0, y + th * 0.5),
    );
    painter.rect_filled(track, widgets::TRACK_RADIUS, p.ink.gamma_multiply(0.12 + 0.06 * grow));
    let (a, b) = (x(shown.min(default as f32)), x(shown.max(default as f32)));
    let accent = if enabled { p.violet } else { p.muted_dim };
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(a, track.top()), Pos2::new(b, track.bottom())),
        widgets::TRACK_RADIUS,
        accent,
    );
    let tick = |painter: &egui::Painter, at: f32, half: f32, color: Color32| {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(at - 1.0, y - half), Pos2::new(at + 1.0, y + half)),
            0.0,
            color,
        );
    };
    tick(painter, x(default as f32), 4.5, p.muted.gamma_multiply(0.8));
    if value != saved {
        tick(painter, x(saved as f32), 6.5, p.warn.gamma_multiply(0.9));
    }
    let knob = Pos2::new(x(shown), y);
    if enabled && (value != saved || grow > 0.05) {
        painter.circle_filled(knob, 9.5 + 2.5 * grow, p.violet.gamma_multiply(0.22 + 0.2 * grow));
    }
    painter.circle_filled(knob, 6.5 + 1.5 * grow, if enabled { p.ink } else { p.muted });
    out
}

/// The steps undo would take back, of the shape and of Advanced
/// Deformation (see `studio::next_step`).
fn undo_tops(st: &State) -> (Option<u64>, Option<u64>) {
    let shape = st.draft.as_ref().and_then(|d| st.studio.history.undo_top(d));
    let deform = st.deform.active.then(|| st.deform.undo_top()).flatten();
    (shape, deform)
}

fn redo_tops(st: &State) -> (Option<u64>, Option<u64>) {
    let shape = st.studio.history.redo_top();
    let deform = st.deform.active.then(|| st.deform.redo_top()).flatten();
    (shape, deform)
}

/// The newest step to undo, of either.
fn undo_top(st: &State) -> Option<u64> {
    let (shape, deform) = undo_tops(st);
    shape.max(deform)
}

/// The step undone last, of either: the oldest of the two redo steps.
/// A step either history made since drops the other's redo steps
/// (`prune_redo`), as a new edit drops them in one history.
fn redo_top(st: &State) -> Option<u64> {
    match redo_tops(st) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Drops the redo steps older than the newest step to undo: an edit made
/// since in the other history.
fn prune_redo(st: &mut State) {
    if let Some(newest) = undo_top(st) {
        st.studio.history.prune_redo(newest);
        st.deform.prune_redo(newest);
    }
}

/// Undo, across the shape and Advanced Deformation: one history for the
/// user, whichever tab is shown. A step both made together (Revert, a
/// draft loaded) is taken back in both at once.
fn undo_any(st: &mut State) -> bool {
    prune_redo(st);
    let (shape, deform) = undo_tops(st);
    let Some(top) = shape.max(deform) else {
        return false;
    };
    let mut changed = false;
    if deform == Some(top) {
        changed |= st.deform.undo();
    }
    if shape == Some(top) {
        changed |= st.studio_parts().is_some_and(|(d, h)| h.undo(d));
    }
    changed
}

/// Revert: the shape and Advanced Deformation back to the last save, as
/// one undo step of both.
fn revert_all(st: &mut State) -> bool {
    st.deform.end_edit();
    let step = studio::next_step();
    let mut changed = st.studio_parts().is_some_and(|(d, h)| h.revert(d, step));
    if st.deform.active {
        changed |= st.deform.revert(step);
    }
    changed
}

fn redo_any(st: &mut State) -> bool {
    prune_redo(st);
    let (shape, deform) = redo_tops(st);
    let Some(top) = redo_top(st) else {
        return false;
    };
    let mut changed = false;
    if deform == Some(top) {
        changed |= st.deform.redo();
    }
    if shape == Some(top) {
        changed |= st.studio_parts().is_some_and(|(d, h)| h.redo(d));
    }
    changed
}

/// MCD `ActionBar` in studio mode: undo, redo, hold to compare (B),
/// revert, save, Aurora's Save As, Done. Returns (changed, compare held).
fn action_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut State,
    modify: bool,
    actions: &mut Vec<Action>,
    close: &mut bool,
) -> (bool, bool) {
    let mut changed = false;
    prune_redo(st);
    let Some(draft) = st.draft.as_ref() else {
        return (false, false);
    };
    let busy = draft.pending.is_some() || st.deform.saver.busy();
    let can_undo = undo_top(st).is_some() && modify && !busy;
    let can_redo = redo_top(st).is_some() && modify && !busy;
    let dirty = draft.dirty();
    let changes = studio::changes(draft) > 0;
    let copy = draft.can_copy(world);
    // Advanced Deformation's changes are saved by the same Save
    let dirty = dirty || (st.deform.active && st.deform.dirty());
    let busy = busy || st.deform.saver.busy();
    let save_allowed = modify && dirty && !busy;
    let h = Vec2::new(0.0, 32.0);
    if widgets::icon_button_sized(ui, p, "arrow-back-up", aurora_i18n::tr!("shape-studio-undo"), can_undo, 32.0) {
        changed |= undo_any(st);
    }
    if widgets::icon_button_sized(ui, p, "arrow-forward-up", aurora_i18n::tr!("shape-studio-redo"), can_redo, 32.0) {
        changed |= redo_any(st);
    }
    ui.add_space(8.0);
    let compare = widgets::action_button(
        ui,
        p,
        "contrast-filled",
        aurora_i18n::tr!("shape-studio-compare"),
        // lit while held (the button or B)
        if st.studio.history.comparing() {
            ActionKind::Primary
        } else {
            ActionKind::Flat
        },
        h,
    )
    .on_hover_text(aurora_i18n::tr!("shape-studio-compare-hint"));
    let held = compare.is_pointer_button_down_on();
    if widgets::action_button_if(
        ui,
        p,
        "restore",
        aurora_i18n::tr!("shape-studio-revert"),
        ActionKind::Flat,
        h,
        (changes || (st.deform.active && st.deform.dirty())) && modify && !busy,
    )
    .on_hover_text(aurora_i18n::tr!("shape-studio-revert-hint"))
    .clicked()
    {
        changed |= revert_all(st);
    }
    ui.add_space(8.0);
    let save = widgets::action_button_if(
        ui,
        p,
        "device-floppy-filled",
        aurora_i18n::tr!("common-save"),
        ActionKind::Flat,
        h,
        save_allowed,
    );
    let tip = if busy {
        aurora_i18n::tr!("shape-saving")
    } else if !modify {
        aurora_i18n::tr!("shape-readonly")
    } else if !dirty {
        aurora_i18n::tr!("shape-studio-nothing-changed")
    } else {
        aurora_i18n::tr!("shape-studio-save-hint")
    };
    if save.on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
        actions.push(Action::Save(None));
    }
    if widgets::action_button_if(
        ui,
        p,
        "copy-filled",
        aurora_i18n::tr!("common-save-as"),
        ActionKind::Flat,
        h,
        copy && !busy,
    )
    .on_hover_text(aurora_i18n::tr!("shape-save-as"))
    .clicked()
        && let Some(draft) = &st.draft
    {
        st.copy_name = Some(draft.item.name.clone());
    }
    if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("shape-studio-done"), Vec2::new(84.0, 32.0))
        .on_hover_text(aurora_i18n::tr!("shape-studio-done-hint"))
        .clicked()
    {
        *close = true;
    }
    (changed, held)
}

/// One step of the turn slider's end buttons (degrees).
const TURN_STEP: f32 = 45.0;

/// The avatar turned on the stage, as the zoom: a slider from a half turn
/// to its right (left end) to a half turn to its left (right end), facing
/// the camera in the middle; the end buttons turn it a step. An Aurora
/// addition.
fn turn_slider(ui: &mut egui::Ui, p: &Palette, st: &mut State) {
    ui.spacing_mut().item_spacing.x = 4.0;
    if widgets::icon_button_sized(ui, p, "rotate", aurora_i18n::tr!("shape-studio-turn-left"), true, 32.0) {
        st.studio.turn(TURN_STEP);
    }
    let angle = st.studio.turn_angle();
    ui.spacing_mut().slider_width = 200.0;
    // the slider runs left to right: its value is the turn to the right
    let mut right = -angle;
    ui.add(egui::Slider::new(&mut right, -180.0..=180.0).show_value(false))
        .on_hover_text(aurora_i18n::tr!("shape-studio-turn-slider-hint"));
    if right != -angle {
        st.studio.set_turn_angle(-right);
    }
    if widgets::icon_button_sized(ui, p, "rotate-clockwise", aurora_i18n::tr!("shape-studio-turn-right"), true, 32.0) {
        st.studio.turn(-TURN_STEP);
    }
}

/// The zoom, upright as the wheel over the view: in at the top, out at the
/// bottom (as far as the whole body). An Aurora addition.
fn zoom_slider(ui: &mut egui::Ui, p: &Palette, st: &mut State) {
    ui.spacing_mut().item_spacing.y = 4.0;
    let mut closeness = st.studio.zoom_closeness();
    let before = closeness;
    if widgets::icon_button_sized(
        ui,
        p,
        "zoom-in-filled",
        aurora_i18n::tr!("shape-studio-zoom-in"),
        closeness < 1.0,
        32.0,
    ) {
        closeness = (closeness + 0.1).min(1.0);
    }
    ui.spacing_mut().slider_width = 160.0;
    ui.add(egui::Slider::new(&mut closeness, 0.0..=1.0).vertical().show_value(false))
        .on_hover_text(aurora_i18n::tr!("shape-studio-zoom-hint"));
    if widgets::icon_button_sized(
        ui,
        p,
        "zoom-out-filled",
        aurora_i18n::tr!("shape-studio-zoom-out"),
        closeness > 0.0,
        32.0,
    ) {
        closeness = (closeness - 0.1).max(0.0);
    }
    if closeness != before {
        st.studio.set_zoom_closeness(closeness);
    }
}

/// The camera lock: on, picking a category or a slider no longer moves the
/// camera; only this button turns it on or off. An Aurora addition.
fn camera_lock(ui: &mut egui::Ui, p: &Palette, st: &mut State) {
    let locked = st.studio.locked;
    let (icon, label, tip) = if locked {
        (
            "lock-filled",
            aurora_i18n::tr!("shape-studio-camera-locked"),
            aurora_i18n::tr!("shape-studio-camera-locked-hint"),
        )
    } else {
        (
            "lock-open",
            aurora_i18n::tr!("shape-studio-camera-lock"),
            aurora_i18n::tr!("shape-studio-camera-lock-hint"),
        )
    };
    let kind = if locked { ActionKind::Primary } else { ActionKind::Flat };
    if widgets::action_button(ui, p, icon, label, kind, Vec2::new(0.0, 30.0))
        .on_hover_text(tip)
        .clicked()
    {
        st.studio.set_locked(!locked);
    }
}

/// MCD `CameraPill`: Auto (the category's framing), Face, Upper, Full;
/// Turn (drag in the 3D view, a click turns a quarter); Background.
fn camera_pill(ui: &mut egui::Ui, p: &Palette, st: &mut State) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let auto_target = st.studio.current().map(|c| c.cat.gentle_camera()).unwrap_or(CamTarget::Full);
    let entries = [
        (
            None,
            "refresh",
            aurora_i18n::tr!("shape-studio-camera-auto"),
            aurora_i18n::tr!("shape-studio-camera-auto-hint"),
        ),
        (
            Some(CamTarget::Face),
            "mood-smile-filled",
            aurora_i18n::tr!("shape-studio-camera-face"),
            aurora_i18n::tr!("shape-studio-camera-face-hint"),
        ),
        (
            Some(CamTarget::Upper),
            "user-filled",
            aurora_i18n::tr!("shape-studio-camera-upper"),
            aurora_i18n::tr!("shape-studio-camera-upper-hint"),
        ),
        (
            Some(CamTarget::Full),
            "man-filled",
            aurora_i18n::tr!("shape-studio-camera-full"),
            aurora_i18n::tr!("shape-studio-camera-full-hint"),
        ),
    ];
    for (target, icon, label, tip) in entries {
        let chosen = st.studio.manual == target;
        let lit = chosen || (st.studio.manual.is_none() && target == Some(auto_target));
        if pill_button(ui, p, icon, label, lit, chosen).on_hover_text(tip).clicked() {
            // Auto follows the categories again
            if target.is_none() {
                st.studio.set_locked(false);
            }
            st.studio.manual = target;
            st.studio.orbit_deg = 0.0;
            st.studio.zoom = 1.0;
        }
    }
    widgets::divider(ui, p);
    if pill_button(ui, p, "rotate-360", aurora_i18n::tr!("shape-studio-turn"), false, false)
        .on_hover_text(aurora_i18n::tr!("shape-studio-turn-hint"))
        .clicked()
    {
        st.studio.orbit_deg += 90.0;
    }
    let background = st.studio.background;
    if pill_button(
        ui,
        p,
        "photo-filled",
        aurora_i18n::tr!("shape-studio-background"),
        background,
        background,
    )
    .on_hover_text(aurora_i18n::tr!("shape-studio-background-hint"))
    .clicked()
    {
        st.studio.background = !background;
        st.studio.background_changed = true;
    }
    // Aurora addition: the HUDs, hidden while the Studio is open
    let huds = st.studio.huds;
    let (icon, tip) = if huds {
        ("device-desktop-filled", aurora_i18n::tr!("shape-studio-huds-shown-hint"))
    } else {
        ("device-desktop-off", aurora_i18n::tr!("shape-studio-huds-hidden-hint"))
    };
    if pill_button(ui, p, icon, aurora_i18n::tr!("shape-studio-huds"), huds, huds)
        .on_hover_text(tip)
        .clicked()
    {
        st.studio.huds = !huds;
    }
}

/// The pose bar under the camera pill: AO (the default), Standard, A and
/// T, as icons; drawn on this viewer only (`shape_editor::pose`).
fn pose_pill(ui: &mut egui::Ui, p: &Palette, st: &mut State) {
    use crate::shape_editor::pose::Pose;
    ui.spacing_mut().item_spacing.y = 2.0;
    for pose in Pose::ALL {
        let (name, tip) = match pose {
            Pose::Ao => (
                aurora_i18n::tr!("shape-studio-pose-ao"),
                aurora_i18n::tr!("shape-studio-pose-ao-hint"),
            ),
            Pose::Standard => (
                aurora_i18n::tr!("shape-studio-pose-standard"),
                aurora_i18n::tr!("shape-studio-pose-standard-hint"),
            ),
            Pose::A => (
                aurora_i18n::tr!("shape-studio-pose-a"),
                aurora_i18n::tr!("shape-studio-pose-a-hint"),
            ),
            Pose::T => (
                aurora_i18n::tr!("shape-studio-pose-t"),
                aurora_i18n::tr!("shape-studio-pose-t-hint"),
            ),
        };
        let chosen = st.studio.pose == pose;
        let (rect, response) = ui.allocate_exact_size(Vec2::new(PILL_W - 10.0, 46.0), Sense::click());
        let fill = if chosen {
            p.violet.gamma_multiply(0.18)
        } else if response.hovered() {
            p.raised
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
        let tint = if chosen { p.violet_light } else { p.muted };
        let icon = Rect::from_center_size(rect.center_top() + Vec2::new(0.0, 16.0), Vec2::splat(22.0));
        if pose == Pose::Ao {
            // the AO's letters, as on the toolbar's AO button, are its label
            paint_icon(ui, p, "AO", rect.center(), chosen);
        } else {
            pictogram::paint_pose(ui.painter(), icon, pose, tint);
        }
        if pose != Pose::Ao {
            ui.painter().text(
                rect.center_bottom() - Vec2::new(0.0, 9.0),
                Align2::CENTER_CENTER,
                name,
                egui::FontId::proportional(10.5),
                if chosen { p.ink } else { p.muted },
            );
        }
        if response.on_hover_text(format!("{name}: {tip}")).clicked() && !chosen {
            st.studio.pose = pose;
            st.studio.pose_changed = true;
        }
    }
}

/// An icon of the pills, or the AO's letters as on the toolbar's AO button.
fn paint_icon(ui: &egui::Ui, p: &Palette, icon: &str, center: Pos2, strong: bool) {
    let tint = if strong { p.violet_light } else { p.muted };
    if icon == "AO" {
        let format = widgets::bold_format(ui, egui::FontId::proportional(13.0 / super::fonts::scale(ui.ctx())), tint);
        let galley = ui
            .painter()
            .layout_job(egui::text::LayoutJob::single_section("AO".to_owned(), format));
        if let Some(offset) = widgets::faux_bold_offset(ui) {
            widgets::paint_ink_centered(ui.painter(), galley.clone(), center + offset, tint);
        }
        widgets::paint_ink_centered(ui.painter(), galley, center, tint);
    } else {
        widgets::paint_glyph(ui.painter(), icon, center, 18.0, tint);
    }
}

fn pill_button(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, lit: bool, strong: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(PILL_W - 10.0, 46.0), Sense::click());
    let fill = if lit {
        p.violet.gamma_multiply(0.18)
    } else if response.hovered() {
        p.raised
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    paint_icon(ui, p, icon, rect.center_top() + Vec2::new(0.0, 15.0), strong);
    ui.painter().text(
        rect.center_bottom() - Vec2::new(0.0, 11.0),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if lit { p.ink } else { p.muted },
    );
    response
}

#[cfg(test)]
mod tests;
