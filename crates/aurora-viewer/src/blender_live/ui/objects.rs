//! The Objects tab: the search and its View sheet, one row per object the
//! plug-in sends (a linkset's prims under their root), and the row that
//! opens in place: Quick look, where the object is and its position,
//! rotation and size, its figures, and Import.

use super::super::objects as objects_action;
use super::*;
use crate::ui::menu;

/// The side of a row's thumbnail, and the height of Quick look's view.
const THUMBNAIL: f32 = 32.0;
const QUICK_LOOK: f32 = 170.0;
/// A linked prim's row stands this far in from its root's.
const KID_INDENT: f32 = 22.0;

/// How the list is searched, sorted and filtered (the View sheet).
#[derive(Debug, Default)]
pub struct ListView {
    pub query: String,
    pub sheet: bool,
    pub sort: Sort,
    pub show: Show,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Changed,
    Triangles,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    Rigged,
    Static,
}

/// The search over the list, with Ctrl F in it, and the View button (its
/// sheet opens at the top of the list, which scrolls with it).
pub(super) fn search_row(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    if live.snapshot.is_none() {
        return;
    }
    ui.horizontal(|ui| {
        let label = aurora_i18n::tr!("livemesh-view");
        let icon = "adjustments-horizontal-filled";
        let view_w = widgets::action_button_fit(ui, icon, label);
        let height = ui.spacing().interact_size.y.max(28.0);
        let width = (ui.available_width() - view_w - ui.spacing().item_spacing.x).max(40.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        board::search(ui, p, rect, &mut live.view.query, aurora_i18n::tr!("livemesh-search-objects"));
        let response = widgets::action_button_if(ui, p, icon, label, widgets::ActionKind::Flat, Vec2::new(view_w, height), true);
        if live.view.sheet || live.view.show != Show::All {
            // open, or a filter on: outlined
            ui.painter().rect_stroke(
                response.rect,
                ui.visuals().widgets.inactive.corner_radius,
                widgets::border_stroke(p, Stroke::new(1.0, p.violet_light)),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            live.view.sheet = !live.view.sheet;
        }
    });
}

/// The View sheet: sort, which objects show, Hide all and Show all.
fn view_sheet(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let sources = live.snapshot.as_ref().map(|s| s.sources.clone()).unwrap_or_default();
    card(ui, p, None, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        note(ui, p, aurora_i18n::tr!("livemesh-sort-by"));
        let sorts = [Sort::Name, Sort::Changed, Sort::Triangles];
        let mut index = sorts.iter().position(|s| *s == live.view.sort).unwrap_or(0);
        let labels = [
            (aurora_i18n::tr!("livemesh-sort-name"), true),
            (aurora_i18n::tr!("livemesh-sort-changed"), true),
            (aurora_i18n::tr!("livemesh-sort-triangles"), true),
        ];
        if widgets::segmented(ui, p, &mut index, &labels) {
            live.view.sort = sorts[index.min(2)];
        }
        note(ui, p, aurora_i18n::tr!("livemesh-show"));
        let shows = [Show::All, Show::Rigged, Show::Static];
        let mut index = shows.iter().position(|s| *s == live.view.show).unwrap_or(0);
        let labels = [
            (aurora_i18n::tr!("livemesh-show-all"), true),
            (aurora_i18n::tr!("livemesh-show-rigged"), true),
            (aurora_i18n::tr!("livemesh-show-static"), true),
        ];
        if widgets::segmented(ui, p, &mut index, &labels) {
            live.view.show = shows[index.min(2)];
        }
        let mut shown = None;
        ui.horizontal(|ui| {
            let any = |state| sources.iter().any(|s| live.state(s.id) == state);
            if action(
                ui,
                p,
                "eye-off",
                aurora_i18n::tr!("blender-live-hide-all"),
                widgets::ActionKind::Flat,
                any(SourceState::Visible),
            )
            .clicked()
            {
                shown = Some(SourceState::Hidden);
            }
            if action(
                ui,
                p,
                "eye-filled",
                aurora_i18n::tr!("blender-live-show-all"),
                widgets::ActionKind::Flat,
                any(SourceState::Hidden),
            )
            .clicked()
            {
                shown = Some(SourceState::Visible);
            }
        });
        if let Some(state) = shown {
            // removed objects stay removed
            let kept: Vec<_> = sources
                .iter()
                .filter(|s| live.state(s.id) != SourceState::Removed)
                .map(|s| s.id)
                .collect();
            for id in kept {
                live.set_state(id, state);
            }
        }
    });
}

/// A root object and the linked prims under it, as the list shows them.
struct Group {
    root: links::Row,
    kids: Vec<links::Row>,
    /// The root is removed: its prims show as rows of their own.
    orphans: bool,
}

impl Group {
    /// The root, then its prims: what its row counts.
    fn members(&self) -> Vec<&links::Row> {
        std::iter::once(&self.root).chain(&self.kids).collect()
    }
}

/// The triangles of the rows a line counts.
fn members_triangles(members: &[&links::Row]) -> usize {
    members.iter().map(|row| triangles(&row.source)).sum()
}

/// The latest change among the rows a line counts.
fn members_changed(live: &Live, members: &[&links::Row]) -> Option<std::time::Instant> {
    members
        .iter()
        .filter_map(|row| live.changed.get(&row.source.id).map(|entry| entry.1))
        .max()
}

/// The groups of the list: removed objects left out, then the search and
/// the View sheet's filter and order.
fn groups(live: &Live) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for row in live.linkset_rows() {
        let removed = live.state(row.source.id) == SourceState::Removed;
        if row.source.link.is_none() {
            groups.push(Group {
                root: row,
                kids: Vec::new(),
                orphans: removed,
            });
        } else if removed {
            continue;
        } else if let Some(group) = groups
            .last_mut()
            .filter(|group| !group.orphans && row.source.link.is_some_and(|link| link.parent == group.root.source.id))
        {
            group.kids.push(row);
        } else {
            // a removed root's prims still show, each as a row of its own
            groups.push(Group {
                root: row,
                kids: Vec::new(),
                orphans: false,
            });
        }
    }
    groups.retain(|group| !group.orphans);
    let query = live.view.query.trim().to_lowercase();
    groups.retain(|group| {
        let rigged = group.root.source.rigged();
        let kind = match live.view.show {
            Show::All => true,
            Show::Rigged => rigged,
            Show::Static => !rigged,
        };
        kind && (query.is_empty() || group.members().iter().any(|row| row.source.name.to_lowercase().contains(&query)))
    });
    match live.view.sort {
        Sort::Name => groups.sort_by_cached_key(|group| group.root.source.name.to_lowercase()),
        // the latest change first; never changed last
        Sort::Changed => groups.sort_by_key(|group| std::cmp::Reverse(members_changed(live, &group.members()))),
        Sort::Triangles => groups.sort_by_key(|group| std::cmp::Reverse(members_triangles(&group.members()))),
    }
    groups
}

/// The list's rows as ids: each top row with the prims nested under it.
#[cfg(test)]
pub(in crate::blender_live) fn row_ids(live: &Live) -> Vec<(Uuid, Vec<Uuid>)> {
    groups(live)
        .iter()
        .map(|group| (group.root.source.id, group.kids.iter().map(|kid| kid.source.id).collect()))
        .collect()
}

/// The opened row's Prims or Joints figure, for the top row of `id`.
#[cfg(test)]
pub(in crate::blender_live) fn second_figure(live: &Live, id: Uuid) -> Option<String> {
    let groups = groups(live);
    let group = groups.iter().find(|group| group.root.source.id == id)?;
    row_figures(live, &group.members()).into_iter().nth(1).map(|figure| figure.0)
}

pub(super) fn show(live: &mut Live, ui: &mut egui::Ui, p: &Palette, can_upload: bool) {
    let all_removed = live
        .snapshot
        .as_ref()
        .is_none_or(|s| s.sources.iter().all(|source| live.state(source.id) == SourceState::Removed));
    let nothing_sent = live.snapshot.as_ref().is_none_or(|s| s.sources.is_empty());
    if nothing_sent && not_sent_count(live) == 0 {
        empty(live, ui, p);
        return;
    }
    // the open row goes with its object: removed, or no longer sent
    if let Some(open) = live.quick_look
        && live
            .snapshot
            .as_ref()
            .is_none_or(|s| !s.sources.iter().any(|source| source.id == open) || live.state(open) == SourceState::Removed)
    {
        live.quick_look = None;
    }
    // in the scrolled list, so that a short window keeps its rows in reach
    if live.view.sheet {
        view_sheet(live, ui, p);
    }
    if all_removed && !nothing_sent {
        note(ui, p, aurora_i18n::tr!("blender-live-empty"));
    }
    let groups = groups(live);
    if groups.is_empty() && !all_removed {
        // the search, or the View sheet's filter when there is none
        note(
            ui,
            p,
            if live.view.query.trim().is_empty() {
                aurora_i18n::tr!("livemesh-no-match-filter")
            } else {
                aurora_i18n::tr!("livemesh-no-match")
            },
        );
    }
    for group in &groups {
        let id = group.root.source.id;
        ui.push_id(id, |ui| {
            let kids_id = ui.make_persistent_id(("blender_live_kids", id));
            let kids_open = ui.ctx().data(|d| d.get_temp::<bool>(kids_id)).unwrap_or(true);
            let caret = (!group.kids.is_empty()).then_some(kids_open);
            if row(live, ui, p, &group.members(), caret, false, can_upload) {
                ui.ctx().data_mut(|d| d.insert_temp(kids_id, !kids_open));
            }
            if kids_open {
                for kid in &group.kids {
                    ui.push_id(kid.source.id, |ui| row(live, ui, p, &[kid], None, true, can_upload));
                }
            }
        });
    }
    not_sent(live, ui, p);
}

/// What the tab says with nothing to list: why, and what to do.
fn empty(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let (title, text) = if live.running() {
        (
            aurora_i18n::tr!("livemesh-empty-waiting"),
            aurora_i18n::tr!("livemesh-empty-waiting-text"),
        )
    } else {
        (aurora_i18n::tr!("livemesh-empty-off"), aurora_i18n::tr!("livemesh-empty-off-text"))
    };
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
        ui.painter().rect_filled(tile, ui.visuals().window_corner_radius, p.raised);
        crate::ui::sheet::icon_at(ui, "cube-3d-sphere", tile.center(), 24.0, p.muted);
        ui.label(
            RichText::new(title)
                .size(14.0)
                .family(crate::ui::fonts::semibold(ui.ctx()))
                .color(p.ink),
        );
        ui.set_max_width(ui.available_width().min(300.0));
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).wrap());
        if action(
            ui,
            p,
            "settings-filled",
            aurora_i18n::tr!("livemesh-open-setup"),
            widgets::ActionKind::Flat,
            true,
        )
        .clicked()
        {
            live.tab = Tab::Setup;
        }
    });
}

/// One row of the list: the eye, the thumbnail, the name with its line,
/// the time; the linkset's caret and the menu. `members`: the row first,
/// then the prims it counts (a root's); `nested`: a prim under its root's
/// row. A click opens it in place, a second one closes it. True when the
/// caret was clicked.
fn row(
    live: &mut Live,
    ui: &mut egui::Ui,
    p: &Palette,
    members: &[&links::Row],
    caret: Option<bool>,
    nested: bool,
    can_upload: bool,
) -> bool {
    let row = members[0];
    let source = &row.source;
    let id = source.id;
    let open = live.quick_look == Some(id);
    let mut toggle_kids = false;
    let mut toggle_open = false;
    let face = ui.painter().add(egui::Shape::Noop);
    let inner = ui
        .horizontal(|ui| {
            if nested {
                ui.add_space(KID_INDENT);
            }
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 4,
                    right: 4,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    // (the frame takes the row's horizontal layout: its
                    // inside is a column, the line over the opened row)
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            eye(live, ui, p, id);
                            toggle_open |= thumbnail(live, ui, p, source);
                            let buttons = 20.0 + 6.0 + if caret.is_some() { 20.0 + 6.0 } else { 0.0 };
                            let width = (ui.available_width() - buttons).max(40.0);
                            toggle_open |= name_line(live, ui, p, members, width);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                row_menu(live, ui, p, source, can_upload);
                                if let Some(kids_open) = caret {
                                    toggle_kids = widgets::icon_button(
                                        ui,
                                        p,
                                        if kids_open { "chevron-down" } else { "chevron-right" },
                                        aurora_i18n::tr!("blender-live-linked-prims"),
                                        true,
                                    );
                                }
                            });
                        });
                        if open {
                            details(live, ui, p, members, can_upload);
                        }
                    });
                })
                .response
        })
        .inner;
    let rect = inner.rect;
    let hovered = ui.rect_contains_pointer(rect);
    let shape = if open {
        board::surface_shape(ui, p, rect, board::Form::Usual)
    } else if hovered {
        egui::Shape::rect_filled(rect, ui.visuals().window_corner_radius, p.raised.gamma_multiply(0.45))
    } else {
        egui::Shape::Noop
    };
    ui.painter().set(face, shape);
    if toggle_open {
        if open {
            live.quick_look = None;
        } else {
            live.quick_look = Some(id);
            live.selected = Some(id);
            live.quick_view = aurora_render::preview::View {
                distance: 2.6,
                ..thumbnail_view(p)
            };
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique("blender_live_just_opened"), id));
        }
    }
    if open
        && ui
            .ctx()
            .data_mut(|d| d.remove_temp::<Uuid>(egui::Id::unique("blender_live_just_opened")))
            == Some(id)
    {
        // just opened: bring it into view
        ui.scroll_to_rect(rect, None);
    }
    toggle_kids
}

/// The eye that shows or hides a source in the preview.
fn eye(live: &mut Live, ui: &mut egui::Ui, p: &Palette, id: Uuid) {
    let visible = live.state(id) == SourceState::Visible;
    let tip = if visible {
        aurora_i18n::tr!("livemesh-hide-object")
    } else {
        aurora_i18n::tr!("livemesh-show-object")
    };
    if widgets::icon_button(ui, p, if visible { "eye-filled" } else { "eye-off" }, tip, true) {
        live.set_state(id, if visible { SourceState::Hidden } else { SourceState::Visible });
    }
}

/// A palette colour as the preview renderer takes it (sRGB, 0..1).
fn preview_color(color: egui::Color32) -> [f32; 4] {
    color.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)
}

/// The camera of a thumbnail: the preview's three-quarter view, a little
/// closer so that the object fills its square.
fn thumbnail_view(p: &Palette) -> aurora_render::preview::View {
    aurora_render::preview::View {
        distance: 2.4,
        background: preview_color(p.raised),
        ambient: [0.25; 3],
        ..Default::default()
    }
}

/// A row's live thumbnail (`thumbnail.rs`), or its empty square while it is
/// built. True when clicked: it opens the row like its name.
fn thumbnail(live: &mut Live, ui: &mut egui::Ui, p: &Palette, source: &protocol::PreparedSource) -> bool {
    let id = source.id;
    let size = Vec2::splat(THUMBNAIL);
    if source.link.is_some() {
        // the pictures are made per linkset, under its root: a prim shows
        // the link mark in their place
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
        crate::ui::sheet::icon_at(ui, "link", rect.center(), 16.0, p.muted);
        return response.on_hover_text(aurora_i18n::tr!("livemesh-row-open-tip")).clicked();
    }
    let response = match live.thumbnails.get(id) {
        Some(model) => {
            aurora_render::preview::paint_hint(ui, egui::Id::unique(("blender_live_thumbnail", id)), model, thumbnail_view(p), size)
        }
        None => {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
            response
        }
    };
    if live.thumbnails.updating(id) {
        sweep(ui, p, response.rect, live.still);
    }
    response.on_hover_text(aurora_i18n::tr!("livemesh-row-open-tip")).clicked()
}

/// How long the sweep takes to cross a thumbnail.
const SWEEP: f64 = 1.6;

/// The light that crosses a thumbnail while its update is on its way, so a
/// change in the plug-in shows on its row before its new picture. With
/// Reduce animations, a still wash in its place.
fn sweep(ui: &egui::Ui, p: &Palette, rect: egui::Rect, still: bool) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let light = p.teal.gamma_multiply(0.3);
    if still {
        painter.rect_filled(rect, ui.visuals().window_corner_radius, p.teal.gamma_multiply(0.15));
        return;
    }
    let t = ui.input(|i| i.time) % SWEEP / SWEEP;
    // ease in and out, from fully left of the picture to fully right
    let eased = (t * t * (3.0 - 2.0 * t)) as f32;
    let width = rect.width();
    let x = rect.left() - width + eased * 2.0 * width;
    // a band slanted a little, clear at its edges and lit in its middle
    let slant = rect.height() * 0.18;
    let clear = egui::Color32::TRANSPARENT;
    let mut mesh = egui::Mesh::default();
    for (dx, color) in [(0.3, clear), (0.5, light), (0.7, clear)] {
        let at = x + dx * width;
        mesh.colored_vertex(egui::pos2(at + slant, rect.top()), color);
        mesh.colored_vertex(egui::pos2(at - slant, rect.bottom()), color);
    }
    for i in [0, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(mesh);
    ui.ctx().request_repaint();
}

/// The name a list gives a source: a linked prim's number.
fn display_name(row: &links::Row) -> String {
    let source = &row.source;
    if source.link.is_some() {
        aurora_i18n::tr!("blender-object-linked-prim", number = row.number, name = source.name.as_str())
    } else {
        source.name.clone()
    }
}

/// The triangles of a source as the plug-in sent them.
fn triangles(source: &protocol::PreparedSource) -> usize {
    source.scene.models.iter().map(|model| model.triangles()).sum()
}

/// A count as a row writes it: whole under a thousand, then in thousands
/// with one decimal, in the language's decimal separator.
fn short_count(count: usize) -> String {
    if count < 1000 {
        count.to_string()
    } else {
        aurora_i18n::tr!("livemesh-thousands", count = aurora_i18n::number(count as f64 / 1000.0, 1))
    }
}

/// The row's line, clickable (it opens the row): the name, the RIGGED tag,
/// the warning dot, the triangles (a linkset's prims first) and the time
/// since the plug-in last changed it.
fn name_line(live: &Live, ui: &mut egui::Ui, p: &Palette, members: &[&links::Row], width: f32) -> bool {
    let row = members[0];
    let source = &row.source;
    let name = display_name(row);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, THUMBNAIL), Sense::click());
    let response = response.on_hover_text(&name);
    let visible = live.state(source.id) == SourceState::Visible;
    let y = rect.center().y;
    let mut right = rect.right();
    // the time, at the right end
    if let Some(at) = members_changed(live, members) {
        let (text, fresh) = ago(at);
        right = board::text_ending(ui, right, y, &text, 11.0, if fresh { p.teal } else { p.muted }) - 8.0;
    }
    let meta = if row.prims > 1 && source.link.is_none() {
        aurora_i18n::tr!(
            "livemesh-row-prims",
            prims = row.prims,
            triangles = short_count(members_triangles(members))
        )
    } else {
        short_count(members_triangles(members))
    };
    right = board::text_ending(ui, right, y, &meta, 11.0, p.muted) - 8.0;
    let warn = members.iter().any(|row| texture_warning(live, row.source.id).is_some());
    if warn {
        let dot = egui::pos2(right - 3.0, y);
        ui.painter().circle_filled(dot, 3.0, p.amber);
        ui.interact(
            egui::Rect::from_center_size(dot, Vec2::splat(12.0)),
            ui.scope_id().with(("blender_live_warning_dot", source.id)),
            Sense::hover(),
        )
        .on_hover_text(aurora_i18n::tr!("blender-live-warning-textures"));
        right -= 12.0;
    }
    let tag = source.rigged().then(|| aurora_i18n::tr!("blender-live-tag-rigged").ui_upper());
    let tag_w = tag.as_ref().map_or(0.0, |tag| {
        ui.painter()
            .layout_no_wrap(tag.clone(), egui::FontId::proportional(10.0), p.ink)
            .size()
            .x
            + 14.0
    });
    let font = egui::FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx()));
    let ink = if visible { p.ink } else { p.muted };
    let name_room = (right - rect.left() - tag_w).max(20.0);
    let name_w = ui.painter().layout_no_wrap(name.clone(), font.clone(), ink).size().x.min(name_room);
    widgets::paint_elided(ui, &name, egui::pos2(rect.left(), y), name_room, font, ink);
    if let Some(tag) = tag {
        widgets::paint_row_tag(ui, p, &tag, true, rect.left() + name_w + 6.0, y);
    }
    response.clicked()
}

/// The `…` menu of a row: Import, and Edit for an object in the world.
fn row_menu(live: &mut Live, ui: &mut egui::Ui, p: &Palette, source: &protocol::PreparedSource, can_upload: bool) {
    let edit = !source.rigged() && live.source_present(source.id) && live.root(source.id).is_some();
    widgets::icon_menu(ui, p, "dots-filled", aurora_i18n::tr!("blender-live-more"), |ui| {
        if menu::item_if(ui, p, "file-upload-filled", aurora_i18n::tr!("blender-live-upload"), can_upload) {
            live.selected = Some(source.id);
            live.upload_requested = Some(source.id);
        }
        if menu::item_if(ui, p, "edit-filled", aurora_i18n::tr!("blender-object-edit"), edit) {
            live.object_action = Some((source.id, objects_action::Action::Edit));
        }
    });
}

/// The plug-in's reason when it could not read an object's textures: the row
/// says so, as the plug-in's own panel does.
fn texture_warning(live: &Live, id: Uuid) -> Option<String> {
    live.snapshot
        .as_ref()?
        .warnings
        .iter()
        .find(|w| w.kind == protocol::WarningKind::Textures && w.source == Some(id))
        .map(|w| w.reason.clone())
}

fn not_sent_count(live: &Live) -> usize {
    live.snapshot.as_ref().map_or(0, |s| {
        s.warnings.iter().filter(|w| w.kind == protocol::WarningKind::NotSent).count()
    })
}

/// The objects the plug-in could not send in this revision, each with its
/// reason: they have no row, having nothing to show.
fn not_sent(live: &Live, ui: &mut egui::Ui, p: &Palette) {
    let Some(snapshot) = live.snapshot.as_ref() else { return };
    for warning in snapshot.warnings.iter().filter(|w| w.kind == protocol::WarningKind::NotSent) {
        ui.push_id(("blender_live_not_sent", &warning.name, warning.source), |ui| {
            card(ui, p, None, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(&warning.name)
                            .size(12.5)
                            .family(crate::ui::fonts::semibold(ui.ctx()))
                            .color(p.ink),
                    )
                    .truncate(),
                );
                warning_line(ui, p, aurora_i18n::tr!("blender-live-warning-not-sent"), &warning.reason);
            });
        });
    }
}

/// The row opened: Quick look, the texture warning, how a rigged mesh is
/// worn or where a static one is, its figures, and Import.
fn details(live: &mut Live, ui: &mut egui::Ui, p: &Palette, members: &[&links::Row], can_upload: bool) {
    let source = members[0].source.clone();
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    // (a prim has no picture of its own: its root's shows the linkset)
    if source.link.is_none() {
        quick_look(live, ui, p, &source);
    }
    // the warnings of the row and of the prims it counts, by name
    for member in members {
        if let Some(reason) = texture_warning(live, member.source.id) {
            let reason = if member.source.id == source.id {
                reason
            } else {
                format!("{} · {reason}", display_name(member))
            };
            warning_line(ui, p, aurora_i18n::tr!("blender-live-warning-textures"), &reason);
        }
    }
    if source.rigged() {
        if action_row(
            ui,
            p,
            "man-filled",
            aurora_i18n::tr!("livemesh-follows-avatar"),
            aurora_i18n::tr!("livemesh-follows-avatar-text"),
            Some((
                "bone-filled",
                aurora_i18n::tr!("livemesh-check-weights"),
                widgets::ActionKind::Flat,
                true,
            )),
            None,
        ) {
            live.tab = Tab::Avatar;
        }
    } else {
        placement(live, ui, p, &source);
    }
    figures(ui, p, &row_figures(live, members));
    // the window's one violet button while the preview runs
    let kind = if live.running() {
        widgets::ActionKind::Primary
    } else {
        widgets::ActionKind::Flat
    };
    let tip = if can_upload {
        aurora_i18n::tr!("livemesh-import-tip")
    } else {
        aurora_i18n::tr!("livemesh-import-busy")
    };
    let label = aurora_i18n::tr!("blender-live-upload");
    let import = |live: &mut Live, ui: &mut egui::Ui| {
        if action(ui, p, "file-upload-filled", label, kind, can_upload)
            .on_hover_text(tip)
            .on_disabled_hover_text(tip)
            .clicked()
        {
            live.selected = Some(source.id);
            live.upload_requested = Some(source.id);
        }
    };
    // the note keeps a readable width beside the button; a narrower window
    // puts it above the button instead of squeezing it or pushing the button
    // out of sight
    let button = widgets::action_button_fit(ui, "file-upload-filled", label);
    if ui.available_width() - button - ui.spacing().item_spacing.x < 150.0 {
        note(ui, p, aurora_i18n::tr!("livemesh-import-note"));
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| import(live, ui));
        });
    } else {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                import(live, ui);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    note(ui, p, aurora_i18n::tr!("livemesh-import-note"));
                });
            });
        });
    }
}

/// The opened row's figures: triangles, joints or prims, materials, and the
/// last change.
fn row_figures(live: &Live, members: &[&links::Row]) -> Vec<(String, &'static str)> {
    let source = &members[0].source;
    let materials: usize = members.iter().map(|row| row.source.scene.materials.len()).sum();
    let changed = members_changed(live, members).map_or_else(|| "-".to_owned(), |at| ago(at).0);
    let second = if source.rigged() {
        let mut joints: Vec<&str> = source
            .scene
            .models
            .iter()
            .filter_map(|model| model.skin.as_ref())
            .flat_map(|skin| skin.names.iter().map(String::as_str))
            .collect();
        joints.sort_unstable();
        joints.dedup();
        (
            aurora_i18n::integer(joints.len() as i64),
            aurora_i18n::tr!("livemesh-figure-joints"),
        )
    } else {
        // the prims as the row's line counts them: a source sent as several
        // meshes is several prims
        let prims = if source.link.is_none() {
            members[0].prims
        } else {
            members.iter().map(|row| row.prims).sum()
        };
        (aurora_i18n::integer(prims as i64), aurora_i18n::tr!("livemesh-figure-prims"))
    };
    vec![
        (
            aurora_i18n::integer(members_triangles(members) as i64),
            aurora_i18n::tr!("livemesh-figure-triangles"),
        ),
        second,
        (
            aurora_i18n::integer(materials as i64),
            aurora_i18n::tr!("livemesh-figure-materials"),
        ),
        (changed, aurora_i18n::tr!("livemesh-figure-changed")),
    ]
}

/// Quick look: the object larger, turned by a drag, as wide as the row; a
/// rigged one bent as the Avatar tab bends ours.
fn quick_look(live: &mut Live, ui: &mut egui::Ui, p: &Palette, source: &protocol::PreparedSource) {
    let size = Vec2::new(ui.available_width(), QUICK_LOOK);
    let Some(model) = live.thumbnails.get(source.id) else {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
        // the light only while its picture is on its way: an object with
        // none to come keeps an empty view, without repainting
        if live.thumbnails.updating(source.id) {
            sweep(ui, p, rect, live.still);
        }
        return;
    };
    // the colours follow the theme; the camera is the user's
    live.quick_view.background = preview_color(p.raised);
    live.quick_view.ambient = [0.25; 3];
    let response = aurora_render::preview::paint_with_pose(
        ui,
        egui::Id::unique(("blender_live_quick_look", source.id)),
        model,
        &mut live.quick_view,
        size,
        live.quick_pose.1.clone(),
    )
    .on_hover_text(aurora_i18n::tr!("blender-live-quick-look-drag"));
    // the middle-drag pans the 3D view: not the auto-scroll of
    // Preferences › Accessibility › Scrolling in the list around it
    crate::ui::scroll_area::claim_middle(ui, &response);
    if source.rigged() && live.quick_pose.1.is_some() {
        let bend = aurora_i18n::tr!(
            "blender-live-quick-look-bend",
            elbows = live.bend.elbows.round() as i64,
            knees = live.bend.knees.round() as i64
        );
        let font = egui::FontId::proportional(11.0);
        let galley = ui.painter().layout_no_wrap(bend, font, p.teal);
        // at the bottom: the object stands in the middle and reaches the top
        let size = galley.size() + Vec2::new(14.0, 4.0);
        let pill = egui::Rect::from_min_size(response.rect.left_bottom() + Vec2::new(8.0, -8.0 - size.y), size);
        ui.painter()
            .rect_filled(pill, ui.visuals().widgets.inactive.corner_radius, p.teal.gamma_multiply(0.13));
        ui.painter().galley(pill.min + Vec2::new(7.0, 2.0), galley, p.teal);
    }
}

/// Where a static object is: its place and what can be done with it, then
/// its position, rotation and size. A linked prim's place is its root's.
fn placement(live: &mut Live, ui: &mut egui::Ui, p: &Palette, source: &protocol::PreparedSource) {
    use objects_action::{Action, Location};
    let Some(placement) = live.placements.get(&source.id).copied() else {
        note(ui, p, aurora_i18n::tr!("livemesh-placing"));
        return;
    };
    let location = live
        .placements
        .get(&live.linked_root(source.id))
        .map_or(placement.location, |p| p.location);
    let attached = matches!(location, Location::Attachment(_));
    let present = live.source_present(source.id);
    let status = match location {
        Location::World => aurora_i18n::tr!("blender-object-world").to_owned(),
        Location::Detached => aurora_i18n::tr!("blender-object-detached").to_owned(),
        Location::Attachment(point) => live
            .attach_choices
            .iter()
            .find(|choice| choice.0 == point)
            .map_or_else(String::new, |choice| {
                aurora_i18n::tr!("blender-object-attached", point = choice.2.as_str())
            }),
    };
    // a well, so its buttons stand out from it (the opened row is frosted)
    super::well(ui, p).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (at, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            crate::ui::sheet::icon_at(ui, "map-pin-filled", at.center(), 14.0, p.violet_light);
            ui.label(RichText::new(aurora_i18n::tr!("blender-live-where")).size(11.5).color(p.muted));
            ui.add(
                egui::Label::new(
                    RichText::new(status)
                        .size(12.5)
                        .family(crate::ui::fonts::semibold(ui.ctx()))
                        .color(p.ink),
                )
                .truncate(),
            );
        });
        if let Some(link) = source.link {
            let root = live
                .snapshot
                .as_ref()
                .and_then(|s| s.sources.iter().find(|s| s.id == link.parent))
                .map_or("", |s| s.name.as_str());
            note(ui, p, &aurora_i18n::tr!("blender-object-child-frame", root = root));
        }
        {
            // a prim's actions move its whole linkset (the app acts on
            // the root), as the old Place tab did; Edit picks the prim
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                // what can be done where it is: Edit always, the rest
                // only where it applies
                for (action_, label, shown, enabled) in [
                    (
                        Action::Edit,
                        aurora_i18n::tr!("blender-object-edit"),
                        true,
                        present && live.root(source.id).is_some(),
                    ),
                    (Action::Rez, aurora_i18n::tr!("blender-object-rez"), !present, true),
                    (Action::Derez, aurora_i18n::tr!("blender-object-derez"), present && !attached, true),
                    (Action::Drop, aurora_i18n::tr!("blender-object-drop"), present, true),
                    (Action::Detach, aurora_i18n::tr!("common-detach"), attached, true),
                ] {
                    if shown && ui.add_enabled_ui(enabled, |ui| widgets::flat_button(ui, p, label)).inner.clicked() {
                        live.object_action = Some((source.id, action_));
                    }
                }
                for hud in [false, true] {
                    let label = if hud {
                        aurora_i18n::tr!("common-attach-to-hud")
                    } else {
                        aurora_i18n::tr!("common-attach-to")
                    };
                    // a flat button like its neighbours, its menu under it
                    let response = widgets::flat_button(ui, p, label);
                    menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        crate::ui::scroll_area::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for (point, is_hud, name) in &live.attach_choices {
                                if *is_hud == hud && menu::item(ui, p, if hud { "device-desktop-filled" } else { "man-filled" }, name) {
                                    live.object_action = Some((source.id, Action::Attach(*point)));
                                }
                            }
                        });
                    });
                }
            });
        }
        transform(live, ui, p, source, placement, present);
    });
}

/// The position, rotation and size of a placed object, X Y Z each.
fn transform(
    live: &mut Live,
    ui: &mut egui::Ui,
    p: &Palette,
    source: &protocol::PreparedSource,
    placement: objects_action::Placement,
    present: bool,
) {
    use glam::{EulerRot, Quat, Vec3};
    use objects_action::{Action, Location};
    ui.add_enabled_ui(present && (source.link.is_none() || live.edit_linked), |ui| {
        let mut position = placement.position.to_array();
        let (z, y, x) = placement.rotation.to_euler(EulerRot::ZYX);
        // a level axis shows 0, never the "-0" a rounding leaves
        let mut rotation = [x, y, z].map(|r| if r.to_degrees().abs() < 5e-4 { 0.0 } else { r.to_degrees() });
        let mut size = (placement.size * placement.scale).to_array();
        let mut changed = false;
        let rows = [
            (
                aurora_i18n::tr!("build-ui-object-position-meters"),
                &mut position,
                0.01,
                -65536.0..=65536.0,
            ),
            (
                aurora_i18n::tr!("build-ui-object-rotation-degrees"),
                &mut rotation,
                1.0,
                -360.0..=360.0,
            ),
            (aurora_i18n::tr!("build-ui-object-size-meters"), &mut size, 0.01, 0.01..=64.0),
        ];
        // a field's width for a value, as the field shows it: in this
        // language's number format, with two decimals (a drag of 0.01) to
        // three
        let value_font = ui.style().drag_value_text_style.resolve(ui.style());
        let padding = ui.spacing().button_padding.x * 2.0 + 6.0;
        let width_of = |value: f64| {
            let text = format!("X {}", ui.style().number_formatter.format(value, 2..=3));
            ui.painter().layout_no_wrap(text, value_font.clone(), p.ink).size().x + padding
        };
        let label_font = widgets::control_font(ui, 12.5);
        let label = rows
            .iter()
            .map(|row| ui.painter().layout_no_wrap(row.0.to_owned(), label_font.clone(), p.ink).size().x)
            .fold(widgets::FORM_LABEL_W, f32::max);
        const GAP: f32 = 4.0;
        // whether the labels stand beside their fields or above them follows
        // the width only: the widest value a field accepts must fit beside
        // them. Above, the fields share the whole width, as many on a line as
        // the values shown fit, instead of pushing the row out of the window
        let widest = width_of(-65536.0);
        let shown = rows
            .iter()
            .flat_map(|row| row.1.iter())
            .map(|value| width_of(f64::from(*value)))
            .fold(0.0, f32::max);
        // the layout is kept while one of its fields is dragged or typed in:
        // the width can change under them (the list's scroll bar shows or
        // hides when a toast ends or a row arrives), and so can the values,
        // and a field that moved is a new widget, which would end the drag
        // and drop what was typed
        let memory = egui::Id::unique(("livemesh-transform", source.id));
        let held: Option<(bool, usize, Vec<egui::Id>)> = ui.data(|data| data.get_temp(memory));
        let busy = held.as_ref().is_some_and(|(.., ids)| {
            ids.iter()
                .any(|id| ui.ctx().is_being_dragged(*id) || ui.memory(|memory| memory.has_focus(*id)))
        });
        let (stacked, per_line) = match held {
            Some((stacked, per_line, _)) if busy => (stacked, per_line),
            _ => {
                let stacked = label + ui.spacing().item_spacing.x + 3.0 * widest + 2.0 * GAP > ui.available_width();
                let fit = ((ui.available_width() + GAP) / (shown + GAP)).floor() as usize;
                (stacked, if stacked { fit.clamp(1, 3) } else { 3 })
            }
        };
        let mut ids = Vec::with_capacity(9);
        for (label, values, speed, range) in rows {
            let mut add = |ui: &mut egui::Ui, width: f32, axis: &str, value: &mut f32| {
                let response = ui.add_sized(
                    Vec2::new(width, ui.spacing().interact_size.y),
                    egui::DragValue::new(value)
                        .prefix(axis)
                        .speed(speed)
                        .range(range.clone())
                        .max_decimals(3),
                );
                changed |= response.changed();
                ids.push(response.id);
            };
            let mut axes = ["X ", "Y ", "Z "].into_iter().zip(values.iter_mut()).peekable();
            if stacked {
                ui.label(RichText::new(label).font(label_font.clone()).color(p.ink));
                let width = (ui.available_width() - GAP * (per_line - 1) as f32) / per_line as f32;
                while axes.peek().is_some() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for (axis, value) in axes.by_ref().take(per_line) {
                            add(ui, width, axis, value);
                        }
                    });
                }
            } else {
                widgets::form_row(ui, p, label, |ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    // each as wide as the widest value, up to 90 px where
                    // there is room
                    let width = ((ui.available_width() - 2.0 * GAP) / 3.0).min(widest.max(90.0));
                    for (axis, value) in axes {
                        add(ui, width, axis, value);
                    }
                });
            }
        }
        ui.data_mut(|data| data.insert_temp(memory, (stacked, per_line, ids)));
        note(ui, p, aurora_i18n::tr!("blender-live-size-note"));
        if changed {
            let mut position = Vec3::from_array(position);
            if placement.parent.is_none()
                && let Location::Attachment(point) = placement.location
                && live.attach_choices.iter().any(|choice| choice.0 == point && !choice.1)
            {
                position = position.clamp_length_max(crate::build::MAX_ATTACHMENT_DIST);
            }
            live.object_action = Some((
                source.id,
                Action::Transform {
                    position,
                    rotation: Quat::from_euler(
                        EulerRot::ZYX,
                        rotation[2].to_radians(),
                        rotation[1].to_radians(),
                        rotation[0].to_radians(),
                    ),
                    scale: Vec3::from_array(size) / placement.size,
                },
            ));
        }
    });
}
