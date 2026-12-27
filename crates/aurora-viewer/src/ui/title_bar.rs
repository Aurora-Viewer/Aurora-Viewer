//! The viewer's own title bar (`crate::title_bar`): the strip the top bar
//! sits on, with the minimize, maximize and close buttons at its right end.
//!
//! In the world, the top bar draws its row on the strip ([`row`] for the
//! islands, [`beside_controls`] for the full-width bar) and leaves the
//! buttons their room. The screens without bars (login, loading) get a plain
//! strip with the window's title, kept out of their content by egui's safe
//! area ([`insets`]). Hidden with the top bar, in mouselook or with the
//! interface: Alt+F4 and Alt+Space still reach the window then.

use crate::theme::Palette;
use crate::title_bar::Command;
use crate::ui::{bar_scale, bars::islands};
use egui::{Context, Id, Pos2, Rect, Response, Sense, Vec2};

/// Width of a window button, that of Windows'.
const BUTTON: f32 = 46.0;
/// The three of them.
const CONTROLS: f32 = BUTTON * 3.0;
/// Room kept empty beside them: the address bar stretches, and would leave
/// nothing of the bar to move the window by.
const GRIP: f32 = 48.0;
const ICON: f32 = 15.0;
const MINIMIZE: &str = "minus";
const MAXIMIZE: &str = "square";
const RESTORE: &str = "copy";
const CLOSE: &str = "x";
/// Room above and below the islands on the strip.
const INSET: f32 = 2.0;
/// Height of the strip on the screens without bars.
const PLAIN: f32 = 32.0;

#[derive(Clone, Default)]
struct State {
    active: bool,
    /// The strip the top bar drew this frame, in the screen's points.
    strip: Option<Rect>,
    /// How much a screen drawn over the bars hides them (the teleport
    /// screen, 0 to 1).
    cover: f32,
    commands: Vec<Command>,
}

fn with<R>(ctx: &Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default(Id::unique("title_bar_state"))))
}

/// Before the frame: whether the viewer draws its title bar.
pub fn begin(ctx: &Context, active: bool) {
    with(ctx, |s| {
        s.active = active;
        s.strip = None;
        s.cover = 0.0;
    });
}

/// A screen covers the bars this frame, at `alpha`: the plain strip is drawn
/// over it, or nothing would be left to move the window by.
pub fn cover(ctx: &Context, alpha: f32) {
    with(ctx, |s| s.cover = alpha);
}

/// What a screen that covers the bars keeps of `rect` for its content, under
/// the plain strip drawn over it.
pub fn under_plain(ctx: &Context, mut rect: Rect) -> Rect {
    if active(ctx) {
        rect.min.y = rect.min.y.max(ctx.viewport_rect().top() + PLAIN);
    }
    rect
}

/// What of `rect`, in the bars' points, is under the strip.
pub fn under_strip(ctx: &Context, mut rect: Rect) -> Rect {
    if let Some(strip) = with(ctx, |s| s.strip) {
        rect.min.y = rect.min.y.max(bar_scale::to_local(ctx, strip).bottom());
    }
    rect
}

pub fn active(ctx: &Context) -> bool {
    with(ctx, |s| s.active)
}

/// What the plain strip takes from the content of a screen without bars.
pub fn insets(active: bool, bars: bool) -> egui::SafeAreaInsets {
    egui::SafeAreaInsets(egui::epaint::MarginF32 {
        top: if active && !bars { PLAIN } else { 0.0 },
        ..egui::epaint::MarginF32::ZERO
    })
}

/// What the bar asked of the window since the last call.
pub fn take_commands(ctx: &Context) -> Vec<Command> {
    with(ctx, |s| std::mem::take(&mut s.commands))
}

/// Bottom of the strip this frame, for the windows to stay under it.
pub fn strip_bottom(ctx: &Context) -> Option<f32> {
    with(ctx, |s| s.strip.map(|strip| strip.bottom()))
}

fn ask(ctx: &Context, command: Command) {
    with(ctx, |s| s.commands.push(command));
}

/// The sense of the bar's empty background: dragged, it moves the window.
pub fn sense(ctx: &Context) -> Sense {
    if active(ctx) { Sense::click_and_drag() } else { Sense::click() }
}

/// The empty background as a title bar: a drag moves the window, a double
/// click maximizes or restores it.
pub fn handle(background: &Response) {
    let ctx = &background.ctx;
    if !active(ctx) {
        return;
    }
    if background.drag_started_by(egui::PointerButton::Primary) {
        ask(ctx, Command::Drag);
    }
    if background.double_clicked() {
        ask(ctx, Command::ToggleMaximize);
    }
}

/// What lies on the bar and is no control (a gap, the face of a block), as
/// its empty background: not while the interface is customized, where a drag
/// moves the block.
pub fn handle_over(part: &Response) {
    if !crate::ui::toolbar::ToolbarUi::intercepting(&part.ctx) {
        handle(part);
    }
}

/// The full-width bar as a title bar, under what is drawn on it after.
pub fn grip(ui: &egui::Ui, bar: Rect) {
    if active(ui.ctx()) {
        handle(&ui.interact(bar, Id::unique("title_bar_drag"), Sense::click_and_drag()));
    }
}

/// The islands' row on the strip, `height` high, in the bars' points: the
/// strip is drawn under it. None without the viewer's own title bar.
pub fn row(ctx: &Context, p: &Palette, height: f32) -> Option<Rect> {
    if !active(ctx) {
        return None;
    }
    let screen = bar_scale::screen(ctx);
    let strip = Rect::from_min_size(screen.min, Vec2::new(screen.width(), height + INSET * 2.0));
    with_strip(ctx, strip);
    backdrop(ctx, p, strip, screen);
    let right = beside_controls(ctx, strip).right() - islands::MARGIN;
    Some(Rect::from_min_max(
        Pos2::new(strip.left() + islands::MARGIN, strip.top() + INSET),
        Pos2::new(right, strip.bottom() - INSET),
    ))
}

/// What the window buttons leave of `bar`, in the bars' points, `bar` being
/// the strip itself.
pub fn beside_controls(ctx: &Context, bar: Rect) -> Rect {
    if !active(ctx) {
        return bar;
    }
    with_strip(ctx, bar);
    let taken = bar_scale::to_local(ctx, Rect::from_min_size(Pos2::ZERO, Vec2::new(CONTROLS + GRIP, 0.0))).width();
    Rect::from_min_max(bar.min, Pos2::new((bar.right() - taken).max(bar.left()), bar.bottom()))
}

fn with_strip(ctx: &Context, strip: Rect) {
    let strip = bar_scale::to_screen(ctx, strip);
    with(ctx, |s| s.strip = Some(strip));
}

/// The face of the full-width bars.
fn face(p: &Palette) -> egui::Frame {
    crate::ui::bars::bar_frame(p).inner_margin(egui::Margin::ZERO)
}

/// The strip's face, the full-width bars' glass, under the windows.
fn backdrop(ctx: &Context, p: &Palette, strip: Rect, screen: Rect) {
    egui::Area::new(Id::unique("title_bar_backdrop"))
        .order(egui::Order::Background)
        .constrain_to(screen)
        .fixed_pos(strip.min)
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            let painter = ui.painter().clone();
            painter.add(face(p).paint(strip));
            let slot = painter.add(egui::Shape::Noop);
            handle(&ui.interact(strip, Id::unique("title_bar_drag"), Sense::click_and_drag()));
            ui.allocate_rect(strip, Sense::hover());
            crate::ui::widgets::finish_bar_glass(&painter, slot, strip, p);
        });
}

/// Once a frame, after the interface: the window buttons, over everything,
/// and the plain strip on the screens without bars or that cover them
/// (`title`: the window's).
pub fn finish(ctx: &Context, p: &Palette, world: bool, maximized: bool, title: &str) {
    if !active(ctx) {
        return;
    }
    let screen = ctx.viewport_rect();
    let (bar, cover) = with(ctx, |s| (s.strip, s.cover));
    let without_bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), PLAIN));
    let strip = bar.filter(|_| cover <= 0.5).unwrap_or(without_bar);
    if !world {
        plain(ctx, p, strip, screen, title, None);
    } else if cover > 0.0 {
        plain(ctx, p, without_bar, screen, title, Some(cover));
    } else if bar.is_none() {
        crate::title_bar::set_maximize_button(None);
        return;
    }
    // hidden with the bars, they come and go with the screen over them
    let alpha = if world && bar.is_none() { cover } else { 1.0 };
    controls(ctx, p, strip, screen, maximized, alpha);
}

/// The strip without a bar, over the screen that hides it at `cover`.
fn plain(ctx: &Context, p: &Palette, strip: Rect, screen: Rect, title: &str, cover: Option<f32>) {
    let (id, order) = match cover {
        Some(_) => ("title_bar_covering", egui::Order::Foreground),
        None => ("title_bar_plain", egui::Order::Background),
    };
    let alpha = cover.unwrap_or(1.0);
    let area = egui::Area::new(Id::unique(id))
        .order(order)
        // (as the teleport screen, which lets the clicks through then)
        .interactable(alpha > 0.5)
        .constrain_to(screen)
        .fixed_pos(strip.min)
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            // no world behind to blur
            ui.painter().add(face(p).fill(p.bar.to_opaque()).paint(strip));
            handle(&ui.interact(strip, Id::unique((id, "drag")), Sense::click_and_drag()));
            ui.allocate_rect(strip, Sense::hover());
            let left = strip.left() + islands::MARGIN;
            let icon = Rect::from_center_size(Pos2::new(left + ICON / 2.0, strip.center().y), Vec2::splat(ICON));
            paint_icon(ui, "wolf", icon, p.ink);
            crate::ui::widgets::paint_elided(
                ui,
                title,
                Pos2::new(icon.right() + islands::MARGIN, strip.center().y),
                (strip.right() - CONTROLS - icon.right() - islands::MARGIN * 2.0).max(0.0),
                egui::FontId::proportional(12.0),
                p.muted,
            );
        });
    if cover.is_some() {
        // over the screen, which a click on it raises
        ctx.move_to_top(area.response.layer_id);
    }
}

fn paint_icon(ui: &egui::Ui, name: &str, rect: Rect, tint: egui::Color32) {
    if let Some(texture) = crate::ui::icons::global(name) {
        // the restore button's two squares lean the way of Windows' own
        let (left, right) = if name == RESTORE { (1.0, 0.0) } else { (0.0, 1.0) };
        egui::Image::new(&texture)
            .uv(Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(right, 1.0)))
            .tint(tint)
            .paint_at(ui, rect);
    }
}

fn controls(ctx: &Context, p: &Palette, strip: Rect, screen: Rect, maximized: bool, alpha: f32) {
    let left = strip.right() - CONTROLS;
    let slot = |i: f32| Rect::from_min_size(Pos2::new(left + BUTTON * i, strip.top()), Vec2::new(BUTTON, strip.height()));
    let area = egui::Area::new(Id::unique("title_bar_controls"))
        .order(egui::Order::Foreground)
        .constrain_to(screen)
        .fixed_pos(Pos2::new(left, strip.top()))
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let middle = if maximized { RESTORE } else { MAXIMIZE };
            let buttons = [
                (MINIMIZE, Command::Minimize, aurora_i18n::tr!("title-bar-minimize")),
                (
                    middle,
                    Command::ToggleMaximize,
                    if maximized {
                        aurora_i18n::tr!("title-bar-restore")
                    } else {
                        aurora_i18n::tr!("title-bar-maximize")
                    },
                ),
                (CLOSE, Command::Close, aurora_i18n::tr!("common-close")),
            ];
            for (i, (icon, command, name)) in buttons.into_iter().enumerate() {
                let rect = slot(i as f32);
                let response = ui.interact(rect, Id::unique(("title_bar_button", i)), Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                let close = command == Command::Close;
                let hot = response.hovered() || (command == Command::ToggleMaximize && crate::title_bar::maximize_hovered());
                if hot {
                    let face = if close { p.danger } else { p.raised };
                    ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, face);
                }
                let ink = if hot && close { p.navy } else { p.ink };
                paint_icon(ui, icon, Rect::from_center_size(rect.center(), Vec2::splat(ICON)), ink);
                if response.clicked() {
                    ask(ctx, command);
                }
            }
            ui.allocate_rect(Rect::from_min_max(slot(0.0).min, slot(2.0).max), Sense::hover());
        });
    // over the menus and the dialogs, as the system's buttons are
    ctx.move_to_top(area.response.layer_id);
    let px = ctx.pixels_per_point();
    let button = slot(1.0);
    crate::title_bar::set_maximize_button(Some(
        [button.left(), button.top(), button.right(), button.bottom()].map(|at| (at * px).round() as i32),
    ));
    if crate::title_bar::take_maximize_click() {
        ask(ctx, Command::ToggleMaximize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name with no icon draws nothing: the restore button was blank.
    #[test]
    fn the_window_buttons_have_their_icons() {
        for icon in [MINIMIZE, MAXIMIZE, RESTORE, CLOSE] {
            assert!(crate::ui::icons::embedded(icon), "{icon}");
        }
    }

    /// The teleport screen covers the bars and takes their clicks: the plain
    /// strip over it still moves the window, and the buttons still work.
    #[test]
    fn the_window_moves_and_closes_under_a_screen_that_covers_the_bars() {
        let p = crate::theme::Theme::default().palette();
        for (cover_at, drag, close) in [(1.0, vec![Command::Drag], vec![Command::Close]), (0.0, vec![], vec![])] {
            let ctx = Context::default();
            let frame = |events| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                    events,
                    ..Default::default()
                };
                crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    begin(ui.ctx(), true);
                    let screen = ui.ctx().viewport_rect();
                    egui::Area::new(Id::unique("covering_screen"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(screen.min)
                        .show(ui.ctx(), |ui| ui.allocate_exact_size(screen.size(), Sense::click_and_drag()));
                    cover(ui.ctx(), cover_at);
                    finish(ui.ctx(), &p, true, false, "Aurora Viewer");
                }));
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let (from, to) = (Pos2::new(400.0, 16.0), Pos2::new(440.0, 16.0));
            for events in [vec![], vec![], vec![egui::Event::PointerMoved(from)], vec![button(from, true)]] {
                frame(events);
            }
            frame(vec![egui::Event::PointerMoved(to)]);
            frame(vec![button(to, false)]);
            assert_eq!(take_commands(&ctx), drag, "covered at {cover_at}");
            let x = Pos2::new(1000.0 - BUTTON / 2.0, 16.0);
            for events in [vec![egui::Event::PointerMoved(x)], vec![button(x, true)], vec![button(x, false)]] {
                frame(events);
            }
            assert_eq!(take_commands(&ctx), close, "covered at {cover_at}");
        }
    }
}
