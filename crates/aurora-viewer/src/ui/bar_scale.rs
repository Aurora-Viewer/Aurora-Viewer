//! The bars' own scale (Preferences › Interface › Bar scale), beside the
//! windows' one, which is egui's zoom. Aurora's own: Firestorm's
//! UIScaleFactor (LLViewerWindow::calcDisplayScale) scales the whole
//! interface at once.
//!
//! egui has one zoom per window, so the bars are drawn at the windows' zoom
//! in layers of their own, which egui scales by `ratio` (the bars' scale
//! over the windows'): `Context::set_transform_layer`, which also maps the
//! pointer back for those layers. The shapes are vectors, scaled before they
//! are tessellated, so they stay sharp. Text would not: a galley's glyphs
//! are rasterized for the size it was laid out at, and a scaled galley only
//! stretches them. So [`scope`] lays the bars' text out again at
//! `ratio` times its size, then shrinks the result by as much, so that the
//! layer's scale gives it back the size it is shown at, with glyphs
//! rasterized at that size.
//!
//! What a scope scales:
//! - its *local* layers, laid out in the bars' own points (the screen
//!   divided by `ratio`): the one [`show`] lays the panels of the classic
//!   bars out in, and the areas the bars place themselves (the islands, the
//!   floating blocks; [`mark_local`] for those over the windows). egui
//!   scales them from the screen's origin.
//! - the popups, menus and tooltips egui opens from them: egui places those
//!   in the screen's points, next to their widget (`Popup` maps the widget's
//!   rect through the layer's transform). They are scaled from their corner
//!   nearest the pointer when they opened (the corner at their widget), or
//!   nearest the control they were placed at by hand ([`popup_from`]), and
//!   kept on the screen.
//!
//! At a ratio of 1 nothing is scaled and nothing changes: the bars draw as
//! they always did.

use egui::emath::TSTransform;
use egui::epaint::text::{Galley, LayoutJob};
use egui::{Context, Id, LayerId, Order, Pos2, Rect, Shape, Ui, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Under this distance from 1, the bars are at the windows' scale.
const SAME: f32 = 0.001;

#[derive(Clone, Default)]
struct State {
    /// The bars' scale over the windows'.
    ratio: f32,
    /// Scopes open now (a scope can hold another).
    depth: u32,
    /// The layers laid out in the bars' own points, seen this frame or the
    /// one before.
    local: HashSet<LayerId>,
    /// The layers given a transform this frame, and the frame before (a
    /// layer no longer drawn loses its transform).
    scaled: HashSet<LayerId>,
    scaled_before: HashSet<LayerId>,
    /// The corner each popup is scaled from, chosen when it opened: whether
    /// it is the right one, and the bottom one.
    corners: HashMap<LayerId, (bool, bool)>,
    /// Where the popups placed by hand this frame belong ([`popup_from`]).
    anchors: HashMap<LayerId, Pos2>,
    /// The windows' layers, this frame and the one before: never the bars'.
    windows: HashSet<LayerId>,
    windows_before: HashSet<LayerId>,
    /// How many shapes of each layer were scaled this frame: a layer two
    /// scopes draw in has each shape's text laid out again once.
    done: HashMap<LayerId, usize>,
}

impl State {
    /// `layer`, drawn in by the bars, is laid out in their own points: marked
    /// so, or one of the areas they place under the popups. The root's layer
    /// (the world's labels, the HUD) and the windows are never the bars',
    /// whatever the bars paint on them.
    fn bars_own(&self, layer: LayerId) -> bool {
        let window = layer == LayerId::background() || self.windows.contains(&layer) || self.windows_before.contains(&layer);
        self.local.contains(&layer) || (!window && matches!(layer.order, Order::Background | Order::Middle))
    }
}

fn state_id() -> Id {
    Id::unique("bar_scale_state")
}

/// `f` runs under egui's lock: it must not call the context.
fn with_state<R>(ctx: &Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|d| {
        f(d.get_temp_mut_or_insert_with(state_id(), || State {
            ratio: 1.0,
            ..State::default()
        }))
    })
}

fn same(ratio: f32) -> bool {
    (ratio - 1.0).abs() < SAME
}

/// The bars' scale over the windows' (egui's zoom), set with the zoom.
pub fn set_ratio(ctx: &Context, ratio: f32) {
    let ratio = if ratio.is_finite() && ratio > 0.0 { ratio } else { 1.0 };
    with_state(ctx, |s| s.ratio = ratio);
}

/// The bars' scale over the windows'; 1 when they are the same.
pub fn ratio(ctx: &Context) -> f32 {
    with_state(ctx, |s| s.ratio)
}

/// Whether the code that runs now draws in the bars' own points.
pub fn inside(ctx: &Context) -> bool {
    with_state(ctx, |s| s.depth > 0 && !same(s.ratio))
}

/// The screen in the points the code that runs now lays out in: the bars'
/// inside a scope, the windows' elsewhere.
pub fn screen(ctx: &Context) -> Rect {
    let screen = ctx.content_rect();
    if inside(ctx) { scaled(screen, 1.0 / ratio(ctx)) } else { screen }
}

/// A position of the screen (the pointer's) in the points the code that
/// runs now lays out in.
pub fn local_pos(ctx: &Context, pos: Pos2) -> Pos2 {
    if inside(ctx) { pos / ratio(ctx) } else { pos }
}

/// A movement of the pointer on the screen in the points the code that runs
/// now lays out in.
pub fn local_delta(ctx: &Context, delta: Vec2) -> Vec2 {
    if inside(ctx) { delta / ratio(ctx) } else { delta }
}

/// The pointer (egui's interact position) in the points the code that runs
/// now lays out in.
pub fn pointer(ctx: &Context) -> Option<Pos2> {
    ctx.pointer_interact_pos().map(|pos| local_pos(ctx, pos))
}

/// The pointer's latest position, in the points the code that runs now lays
/// out in.
pub fn pointer_latest(ctx: &Context) -> Option<Pos2> {
    ctx.pointer_latest_pos().map(|pos| local_pos(ctx, pos))
}

/// The pointer over `layer`, in that layer's own points (a popup's are the
/// screen's, scaled from its corner).
pub fn pointer_in(ctx: &Context, layer: LayerId) -> Option<Pos2> {
    let pos = ctx.pointer_interact_pos()?;
    Some(ctx.layer_transform_from_global(layer).map_or(pos, |from| from * pos))
}

/// The layer under `pos`, laid out in the points the code that runs now
/// lays out in (egui's `layer_id_at` takes the screen's).
pub fn layer_at(ctx: &Context, pos: Pos2) -> Option<LayerId> {
    ctx.layer_id_at(if inside(ctx) { pos * ratio(ctx) } else { pos })
}

/// A rect laid out in the bars' points, on the screen (at the windows'
/// points): for what the bars leave to the rest of the interface.
pub fn to_screen(ctx: &Context, rect: Rect) -> Rect {
    if inside(ctx) { scaled(rect, ratio(ctx)) } else { rect }
}

/// A coordinate laid out in the bars' points (an edge), on the screen.
pub fn to_screen_coord(ctx: &Context, coord: f32) -> f32 {
    if inside(ctx) { coord * ratio(ctx) } else { coord }
}

/// A rect of the screen (at the windows' points) in the points the code
/// that runs now lays out in.
pub fn to_local(ctx: &Context, rect: Rect) -> Rect {
    if inside(ctx) { scaled(rect, 1.0 / ratio(ctx)) } else { rect }
}

/// A position laid out in the bars' points, on the screen: where egui
/// places a popup given a position (it maps a widget's rect itself).
pub fn to_screen_pos(ctx: &Context, pos: Pos2) -> Pos2 {
    if inside(ctx) { pos * ratio(ctx) } else { pos }
}

/// A rect of `layer`, on the screen: for a popup anchored by hand to
/// something in a scaled layer. Through the layer's transform, if it has
/// one; while the bars draw, their own layers are at [`ratio`] already in
/// the frame that gives them their transform.
pub fn layer_rect_on_screen(ctx: &Context, layer: LayerId, rect: Rect) -> Rect {
    if inside(ctx) && with_state(ctx, |s| s.bars_own(layer)) {
        return scaled(rect, ratio(ctx));
    }
    ctx.layer_transform_to_global(layer).map_or(rect, |to| to.mul_rect(rect))
}

/// `rect`'s coordinates multiplied by `by`, from the screen's origin.
pub fn scaled(rect: Rect, by: f32) -> Rect {
    Rect::from_min_max((rect.min.to_vec2() * by).to_pos2(), (rect.max.to_vec2() * by).to_pos2())
}

/// An area the bars place themselves, in their own points, over the windows
/// (Order::Foreground, Order::Tooltip), or a layer they paint on that is no
/// area: scaled from the screen's origin like the bars, where it would
/// otherwise be taken for a popup egui placed, or left out. The bars' areas
/// under the windows (Order::Middle, Order::Background) are found on their
/// own.
pub fn mark_local(ctx: &Context, layer: LayerId) {
    with_state(ctx, |s| {
        if s.depth > 0 {
            s.local.insert(layer);
        }
    });
}

/// A popup the bars place by hand on the screen, at a control of theirs
/// (`at`, on the screen), each frame before it is shown: it is scaled from
/// its corner nearest that control, wherever the pointer is.
pub fn popup_from(ctx: &Context, layer: LayerId, at: Pos2) {
    with_state(ctx, |s| {
        if s.depth > 0 {
            s.anchors.insert(layer, at);
        }
    });
}

/// A window's layer (`widgets::Floater`), each frame: the bars may paint on
/// it (a drop's mark) without it being theirs.
pub fn window_layer(ctx: &Context, layer: LayerId) {
    with_state(ctx, |s| {
        s.windows.insert(layer);
    });
}

/// Runs `draw`, the bars' code, in the bars' scale: what it draws in its
/// own areas and the popups it opens are scaled by [`ratio`], with their
/// text laid out again to stay sharp. At a ratio of 1, only runs it.
pub fn scope<R>(ctx: &Context, draw: impl FnOnce() -> R) -> R {
    let ratio = ratio(ctx);
    if same(ratio) {
        return draw();
    }
    let before = paint_lengths(ctx);
    with_state(ctx, |s| s.depth += 1);
    let out = draw();
    with_state(ctx, |s| s.depth -= 1);
    finish(ctx, ratio, &before);
    out
}

/// The bars of `add` that are panels of the root interface (the classic top
/// and bottom bars, the side toolbars): `add` lays them out in the layer the
/// bars share ([`share_layer`]), in the bars' points, and the room they take
/// is kept in `ui` at the windows' points, so the windows and the world are
/// laid out around them as before. At a ratio of 1, `add` lays them out in
/// `ui` itself.
pub fn show<R>(ui: &mut Ui, id: Id, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let ratio = ratio(&ctx);
    if same(ratio) {
        return scope(&ctx, || add(ui));
    }
    let outer = ui.available_rect_before_wrap();
    let clip = ui.clip_rect();
    let (out, left) = scope(&ctx, || {
        let layer = share_layer(&ctx);
        let builder = egui::UiBuilder::new().id_salt(id).layer_id(layer);
        let mut bars = ui.new_child(builder.max_rect(scaled(outer, 1.0 / ratio)));
        bars.set_clip_rect(scaled(clip, 1.0 / ratio));
        let out = add(&mut bars);
        (out, bars.available_rect_before_wrap())
    });
    reserve(ui, id, outer, scaled(left, ratio));
    out
}

/// The layer the classic bars share, this frame: one for them all, as the
/// root's is at the windows' scale, so that no bar's group covers another
/// (#7004: a group each, in an area of its own, and egui raises an area
/// shown again after being hidden; the bottom bar's, as large as the room
/// left, then took the side bars' clicks, and the order is saved with the
/// layout). It is no area: nothing raises it. egui is told of it as large as
/// the screen, as it knows the root's, so that `Context::layer_id_at` finds
/// it under the pointer, and it stays right above the root's layer, under
/// the other background areas (the chat lines, the Director), whatever order
/// a saved layout gives.
fn share_layer(ctx: &Context) -> LayerId {
    let layer = LayerId::new(Order::Background, Id::unique("bars_scaled"));
    let screen = screen(ctx);
    with_state(ctx, |s| {
        s.local.insert(layer);
    });
    ctx.memory_mut(|m| {
        let areas = m.areas_mut();
        areas.set_state(
            layer,
            egui::AreaState {
                pivot_pos: Some(screen.min),
                size: Some(screen.size()),
                ..Default::default()
            },
        );
        areas.set_sublayer(LayerId::background(), layer);
    });
    layer
}

/// What `left` leaves of `outer` on each side, taken in `ui` by panels with
/// nothing in them: the room of the bars drawn elsewhere.
fn reserve(ui: &mut Ui, id: Id, outer: Rect, left: Rect) {
    let none = egui::Frame::NONE;
    let sides = [
        (left.top() - outer.top(), egui::Panel::top(id.with("room_top"))),
        (outer.bottom() - left.bottom(), egui::Panel::bottom(id.with("room_bottom"))),
        (left.left() - outer.left(), egui::Panel::left(id.with("room_left"))),
        (outer.right() - left.right(), egui::Panel::right(id.with("room_right"))),
    ];
    for (size, panel) in sides {
        if size > 0.0 {
            panel
                .exact_size(size)
                .frame(none)
                .resizable(false)
                .show_separator_line(false)
                .show(ui, |_| {});
        }
    }
}

/// The layers a scope's code may have drawn in: those shown in this frame or
/// the last (every area, popup and tooltip is one). egui's whole list
/// (`Memory::layer_ids`) also holds the tooltips and popups shown long ago:
/// walking it twice a scope cost 13 ms a frame at 15,000 layers, 53 ms at
/// 40,000, in a bench of egui alone (#6602). `AURORA_UI_LAYERS=all` walks it
/// all, as before.
fn drawn_layers(ctx: &Context) -> Vec<LayerId> {
    if crate::ui::layout::keep_all_layers() {
        return ctx.memory(|m| m.layer_ids().collect());
    }
    ctx.memory(|m| m.areas().visible_layer_ids().into_iter().collect())
}

/// How many shapes each layer held before a scope.
fn paint_lengths(ctx: &Context) -> HashMap<LayerId, usize> {
    let layers = drawn_layers(ctx);
    ctx.graphics(|g| {
        layers
            .into_iter()
            .map(|layer| (layer, g.get(layer).map_or(0, |list| list.next_idx().0)))
            .collect()
    })
}

/// After a scope: each layer it drew in gets its scale, and its new text is
/// laid out again.
fn finish(ctx: &Context, ratio: f32, before: &HashMap<LayerId, usize>) {
    let mut layers = drawn_layers(ctx);
    let (marked, done) = with_state(ctx, |s| (s.local.clone(), s.done.clone()));
    let mut seen: HashSet<LayerId> = layers.iter().copied().collect();
    layers.extend(marked.into_iter().filter(|layer| seen.insert(*layer)));
    let grown: Vec<(LayerId, usize, usize)> = ctx.graphics(|g| {
        layers
            .iter()
            .filter_map(|&layer| {
                let start = before.get(&layer).copied().unwrap_or(0).max(done.get(&layer).copied().unwrap_or(0));
                let end = g.get(layer).map_or(0, |list| list.next_idx().0);
                (end > start).then_some((layer, start, end))
            })
            .collect()
    });
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let screen = ctx.content_rect();
    let pixels_per_point = ctx.pixels_per_point();
    for (layer, start, end) in grown {
        let rect = ctx.memory(|m| m.area_rect(layer.id));
        let transform = with_state(ctx, |s| {
            if s.bars_own(layer) {
                s.local.insert(layer);
                return Some(TSTransform::from_scaling(ratio));
            }
            if !matches!(layer.order, Order::Foreground | Order::Tooltip) {
                // a window's layer the bars painted on: not theirs
                return None;
            }
            let rect = rect?;
            let corner = match s.anchors.get(&layer) {
                Some(at) => nearest_corner(rect, Some(*at)),
                None => *s.corners.entry(layer).or_insert_with(|| nearest_corner(rect, pointer)),
            };
            Some(popup_transform(rect, corner, ratio, screen, pixels_per_point))
        });
        let Some(transform) = transform else { continue };
        ctx.set_transform_layer(layer, transform);
        with_state(ctx, |s| {
            s.scaled.insert(layer);
            s.done.insert(layer, end);
        });
        sharpen(ctx, layer, start, end, ratio);
    }
}

/// Once a frame, after the bars: the layers no longer scaled lose their
/// transform, and what the bars no longer draw is forgotten.
pub fn end_frame(ctx: &Context) {
    let stale: Vec<LayerId> = with_state(ctx, |s| {
        let stale = s.scaled_before.difference(&s.scaled).copied().collect();
        let scaled = std::mem::take(&mut s.scaled);
        s.local.retain(|layer| scaled.contains(layer));
        s.corners.retain(|layer, _| scaled.contains(layer));
        s.scaled_before = scaled;
        s.windows_before = std::mem::take(&mut s.windows);
        s.done.clear();
        s.anchors.clear();
        stale
    });
    for layer in stale {
        ctx.set_transform_layer(layer, TSTransform::IDENTITY);
    }
}

/// The corner of a popup nearest the pointer: the side of its widget.
fn nearest_corner(rect: Rect, pointer: Option<Pos2>) -> (bool, bool) {
    pointer.map_or((false, false), |p| {
        (
            (p.x - rect.left()).abs() > (p.x - rect.right()).abs(),
            (p.y - rect.top()).abs() > (p.y - rect.bottom()).abs(),
        )
    })
}

/// A popup egui placed at `rect` on the screen, scaled by `ratio` from its
/// `corner` and kept on the screen, on whole pixels.
fn popup_transform(rect: Rect, corner: (bool, bool), ratio: f32, screen: Rect, pixels_per_point: f32) -> TSTransform {
    let anchor = egui::pos2(
        if corner.0 { rect.right() } else { rect.left() },
        if corner.1 { rect.bottom() } else { rect.top() },
    );
    let mut translation = anchor.to_vec2() * (1.0 - ratio);
    let shown = TSTransform::new(translation, ratio).mul_rect(rect);
    // back on the screen, its left and top edges first
    let fit = |low: f32, high: f32, min: f32, max: f32| {
        if low < min {
            min - low
        } else if high > max {
            (max - high).max(min - low)
        } else {
            0.0
        }
    };
    translation.x += fit(shown.left(), shown.right(), screen.left(), screen.right());
    translation.y += fit(shown.top(), shown.bottom(), screen.top(), screen.bottom());
    let px = pixels_per_point.max(0.01);
    translation = (translation * px).round() / px;
    TSTransform::new(translation, ratio)
}

/// The text of `layer`'s shapes `start..end`, laid out again at `ratio`
/// times its size and shrunk by as much: the layer's scale shows it at its
/// size, with glyphs rasterized at it.
fn sharpen(ctx: &Context, layer: LayerId, start: usize, end: usize, ratio: f32) {
    let texts: Vec<(usize, Shape)> = ctx.graphics(|g| {
        g.get(layer).map_or_else(Vec::new, |list| {
            list.all_entries()
                .enumerate()
                .skip(start)
                .take(end - start)
                .filter(|(_, clipped)| needs_scale(&clipped.shape))
                .map(|(i, clipped)| (i, clipped.shape.clone()))
                .collect()
        })
    });
    if texts.is_empty() {
        return;
    }
    let mut layout = |job: LayoutJob| ctx.fonts_mut(|f| f.layout_job(job));
    let sharp: Vec<(usize, Shape)> = texts
        .into_iter()
        .map(|(i, mut shape)| {
            sharpen_shape(&mut shape, ratio, &mut layout);
            (i, shape)
        })
        .collect();
    ctx.graphics_mut(|g| {
        if let Some(list) = g.get_mut(layer) {
            for (i, shape) in sharp {
                list.mutate_shape(egui::layers::ShapeIdx(i), |clipped| clipped.shape = shape);
            }
        }
    });
}

/// Text, laid out again, or a glass region, whose radius the layer's scale
/// does not reach (it rides in a paint callback).
fn needs_scale(shape: &Shape) -> bool {
    match shape {
        Shape::Text(_) | Shape::Callback(_) => true,
        Shape::Vec(shapes) => shapes.iter().any(needs_scale),
        _ => false,
    }
}

/// `shape`'s text laid out again at `ratio` times its size, shrunk by as
/// much around its position.
fn sharpen_shape(shape: &mut Shape, ratio: f32, layout: &mut impl FnMut(LayoutJob) -> Arc<Galley>) {
    match shape {
        // a selection is painted into the galley (`paint_text_selection`):
        // laid out again, it would be lost, so that one stays as egui drew it
        Shape::Text(text) if painted_over(&text.galley) => {}
        Shape::Text(text) => {
            let galley = layout(scaled_job(&text.galley.job, ratio));
            let pos = text.pos;
            text.galley = galley;
            text.underline.width *= ratio;
            text.transform(TSTransform::new(pos.to_vec2() * (1.0 - 1.0 / ratio), 1.0 / ratio));
        }
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| sharpen_shape(s, ratio, layout)),
        Shape::Callback(_) => {
            aurora_render::scale_glass_radius(shape, ratio);
        }
        _ => {}
    }
}

/// Whether something was painted into `galley` after its layout (a text
/// selection adds a rect to the meshes of its rows).
fn painted_over(galley: &Galley) -> bool {
    galley.rows.iter().map(|row| row.visuals.mesh.vertices.len()).sum::<usize>() != galley.num_vertices
}

/// `job` at `ratio` times its size: its fonts, spacing, strokes and width.
fn scaled_job(job: &LayoutJob, ratio: f32) -> LayoutJob {
    let mut job = job.clone();
    job.wrap.max_width *= ratio;
    job.first_row_min_height *= ratio;
    for section in &mut job.sections {
        section.leading_space *= ratio;
        let format = &mut section.format;
        format.font_id.size *= ratio;
        format.extra_letter_spacing *= ratio;
        format.expand_bg *= ratio;
        format.underline.width *= ratio;
        format.strikethrough.width *= ratio;
        if let Some(height) = &mut format.line_height {
            *height *= ratio;
        }
    }
    job
}

#[cfg(test)]
#[path = "bar_scale_tests.rs"]
mod tests;
