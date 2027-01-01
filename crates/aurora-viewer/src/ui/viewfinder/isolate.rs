//! The viewfinder's isolation panel (issue #977): what the photo shows
//! (everything, our avatar alone, or the avatars and objects chosen), the
//! list of the chosen with a cross each, the button that chooses in the
//! scene, and the transparent background. While choosing, the pointer over
//! the photo's frame names what is under it, and a click adds or removes
//! it (`app::photo_isolate`). HUDs are chosen like the rest; alone, they
//! fill the frame unless the switch says otherwise. The rule is
//! `snapshot::isolate`.

use super::controls::segmented;
use super::{Frame, Out, Viewfinder, dock_left, icon, keep_keys, side_panel, widgets};
use crate::snapshot::isolate::Mode;
use crate::theme::Palette;
use egui::{Id, Order, Pos2, Rect, Sense, Vec2};

/// What the panel and the choosing ask of the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Isolate {
    Mode(Mode),
    /// Choosing in the scene starts or stops.
    Picking(bool),
    /// A cross of the list.
    Remove(uuid::Uuid),
    /// Clear every item from the active tab's list.
    Clear,
    Transparent(bool),
    /// Hide our own avatar in `Mode::Excluded`.
    HideOwn(bool),
    /// HUDs chosen alone fill the photo's frame, or stay in their place.
    FillFrame(bool),
    /// A click while choosing, and the pointer over the frame (points).
    Click(Pos2),
    Hover(Pos2),
    /// Pointer left the pickable scene area.
    HoverNone,
    /// Pointer hovered over (or left) a row in the Show / Hide list.
    ListHover(Option<uuid::Uuid>),
}

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Avatar,
    Object,
    Hud,
}

impl RowKind {
    /// Its icon, the one the rest of the interface gives it.
    fn icon(self) -> &'static str {
        match self {
            RowKind::Avatar => "user",
            RowKind::Object => "cube",
            RowKind::Hud => "device-desktop-filled",
        }
    }
}

/// A row of the list: what is chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct IsolateRow {
    pub id: uuid::Uuid,
    pub name: String,
    pub kind: RowKind,
}

impl Viewfinder {
    /// The panel, left of the dock.
    /// `exposed`: why the photo keeps its background (`SnapshotUi::exposed`).
    pub(super) fn isolate_panel(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        screen: Rect,
        exposed: Option<&'static str>,
        f: &Frame,
        out: &mut Vec<Out>,
    ) {
        let iso = f.isolation;
        side_panel::shell(ctx, p, "vf_isolate", screen, dock_left(screen, self.columns), &mut |ui| {
            if side_panel::title(ui, p, aurora_i18n::tr!("photo-show-hide")) {
                self.isolate = false;
                out.push(Out::Isolate(Isolate::Picking(false)));
                out.push(Out::Isolate(Isolate::ListHover(None)));
            }
            ui.add_space(6.0);
            side_panel::page(ui, screen, "vf_isolate", 0.0, &mut |ui| {
                let modes = [
                    (
                        Mode::Off,
                        aurora_i18n::tr!("photo-isolate-off"),
                        aurora_i18n::tr!("photo-isolate-off-tip"),
                    ),
                    (
                        Mode::Own,
                        aurora_i18n::tr!("photo-isolate-own"),
                        aurora_i18n::tr!("photo-isolate-own-tip"),
                    ),
                    (
                        Mode::Chosen,
                        aurora_i18n::tr!("photo-isolate-only"),
                        aurora_i18n::tr!("photo-isolate-chosen-huds-tip"),
                    ),
                    (
                        Mode::Excluded,
                        aurora_i18n::tr!("photo-isolate-excluded"),
                        aurora_i18n::tr!("photo-isolate-excluded-tip"),
                    ),
                ];
                let items: Vec<(&str, bool, &str)> = modes.iter().map(|(m, t, tip)| (*t, iso.mode == *m, *tip)).collect();
                if let Some(i) = segmented(ui, p, &items, Some(ui.available_width())) {
                    out.push(Out::Isolate(Isolate::Mode(modes[i].0)));
                }
                if iso.mode.uses_list() {
                    ui.add_space(8.0);
                    self.isolate_list(ui, p, f, out);
                    ui.add_space(6.0);
                    let (glyph, label) = if iso.picking {
                        ("check", aurora_i18n::tr!("photo-isolate-activate"))
                    } else if iso.mode == Mode::Excluded {
                        ("", aurora_i18n::tr!("photo-isolate-excluded-pick"))
                    } else {
                        ("", aurora_i18n::tr!("photo-isolate-only-pick"))
                    };
                    let kind = if iso.picking {
                        widgets::ActionKind::Primary
                    } else {
                        widgets::ActionKind::Flat
                    };
                    let gap = ui.spacing().item_spacing.x;
                    let half = ((ui.available_width() - gap) * 0.5).max(0.0);
                    let size = Vec2::new(half, 30.0);
                    ui.horizontal(|ui| {
                        let resp = widgets::action_button(ui, p, glyph, label, kind, size);
                        keep_keys(&resp);
                        if resp.clicked() {
                            out.push(Out::Isolate(Isolate::Picking(!iso.picking)));
                        }
                        let clear = ui
                            .add_enabled_ui(!f.isolate_rows.is_empty(), |ui| {
                                widgets::action_button(ui, p, "x", aurora_i18n::tr!("photo-isolate-clear"), widgets::ActionKind::Flat, size)
                            })
                            .inner
                            .on_hover_text(aurora_i18n::tr!("photo-isolate-clear-tip"));
                        keep_keys(&clear);
                        if clear.clicked() {
                            out.push(Out::Isolate(Isolate::Clear));
                        }
                    });
                }
                if iso.huds_alone() {
                    ui.add_space(8.0);
                    let mut on = iso.fill_huds;
                    let fill = widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("photo-isolate-fill"));
                    if fill.on_hover_text(aurora_i18n::tr!("photo-isolate-fill-tip")).changed() {
                        out.push(Out::Isolate(Isolate::FillFrame(on)));
                    }
                }
                if iso.mode == Mode::Excluded {
                    ui.add_space(8.0);
                    let mut on = iso.hide_own;
                    ui.add_enabled_ui(!f.capturing_photo, |ui| {
                        if widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("photo-isolate-hide-own")).changed() {
                            out.push(Out::Isolate(Isolate::HideOwn(on)));
                        }
                    });
                } else if iso.mode != Mode::Off {
                    ui.add_space(8.0);
                    let mut on = iso.transparent;
                    // (light is added to a scene: it has none to fall on)
                    let refused = exposed.filter(|_| !on);
                    ui.add_enabled_ui(refused.is_none(), |ui| {
                        if widgets::switch_labeled(ui, p, &mut on, aurora_i18n::tr!("photo-isolate-transparent")).changed() {
                            out.push(Out::Isolate(Isolate::Transparent(on)));
                        }
                    })
                    .response
                    .on_disabled_hover_text(refused.unwrap_or_default());
                }
                let hint = match (iso.mode, iso.picking) {
                    (Mode::Excluded, true) => Some(aurora_i18n::tr!("photo-isolate-excluded-pick-hint")),
                    (_, true) => Some(aurora_i18n::tr!("photo-isolate-pick-huds-hint")),
                    (Mode::Off, _) => Some(aurora_i18n::tr!("photo-show-hide-hint")),
                    (Mode::Excluded, false) => None,
                    _ if iso.transparent => Some(aurora_i18n::tr!("photo-isolate-png-hint")),
                    _ => None,
                };
                if let Some(hint) = hint {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(hint).size(11.5).color(p.muted));
                }
            });
        });
    }

    /// What is chosen, a row each with its cross.
    fn isolate_list(&mut self, ui: &mut egui::Ui, p: &Palette, f: &Frame, out: &mut Vec<Out>) {
        let excluded = f.isolation.mode == Mode::Excluded;
        let mut hovered = None;
        if f.isolate_rows.is_empty() {
            let empty = if excluded {
                aurora_i18n::tr!("photo-isolate-excluded-none")
            } else {
                aurora_i18n::tr!("photo-isolate-nothing")
            };
            ui.label(egui::RichText::new(empty).size(12.0).color(p.muted));
        } else {
            let remove_tip = if excluded {
                aurora_i18n::tr!("photo-isolate-excluded-restore")
            } else {
                aurora_i18n::tr!("photo-isolate-remove")
            };
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("vf_isolate_list")
                .max_height(170.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for row in f.isolate_rows {
                        let row_res = ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            icon(ui.painter(), row.kind.icon(), r, p.muted);
                            let cross = 26.0;
                            let room = ui.available_width() - cross - ui.spacing().item_spacing.x;
                            ui.allocate_ui_with_layout(Vec2::new(room, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_min_width(room);
                                ui.add(egui::Label::new(egui::RichText::new(&row.name).size(12.5).color(p.ink)).truncate());
                            });
                            if widgets::icon_button(ui, p, "x", remove_tip, true) {
                                out.push(Out::Isolate(Isolate::Remove(row.id)));
                            }
                        });
                        if row_res.response.contains_pointer() {
                            hovered = Some(row.id);
                        }
                    }
                });
        }
        let prev_id = ui.scope_id().with("vf_isolate_list_hover");
        let prev = ui.data(|d| d.get_temp::<Option<uuid::Uuid>>(prev_id)).flatten();
        if hovered != prev || (hovered.is_some() && f.isolation.list_hover != hovered) {
            ui.data_mut(|d| d.insert_temp(prev_id, hovered));
            out.push(Out::Isolate(Isolate::ListHover(hovered)));
        }
    }

    /// Choosing over the photo's frame: the pointer names what is under it,
    /// a click adds or removes it.
    pub(super) fn isolate_picking(&mut self, ctx: &egui::Context, p: &Palette, frame: Rect, f: &Frame, out: &mut Vec<Out>) {
        if !f.isolation.picking {
            return;
        }
        let mut hovered_at = None;
        egui::Area::new(Id::unique("vf_isolate_pick"))
            .order(Order::Middle)
            .fade_in(false)
            .fixed_pos(frame.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(frame.size(), Sense::click());
                keep_keys(&resp);
                let Some(at) = resp.hover_pos() else {
                    if f.isolate_hover.is_some() {
                        out.push(Out::Isolate(Isolate::HoverNone));
                    }
                    return;
                };
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                out.push(Out::Isolate(Isolate::Hover(at)));
                if resp.clicked() && rect.contains(at) {
                    out.push(Out::Isolate(Isolate::Click(at)));
                }
                hovered_at = Some(at);
            });
        if let (Some(at), Some((name, chosen))) = (hovered_at, &f.isolate_hover) {
            let removing = if f.isolation.mode == Mode::Excluded { !*chosen } else { *chosen };
            crate::ui::director::isolate_hover_tip(ctx, p, at, frame, name, removing);
        }
    }
}
