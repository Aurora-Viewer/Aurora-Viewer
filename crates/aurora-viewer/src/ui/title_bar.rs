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
/// Room above and below the islands on the strip.
const INSET: f32 = 2.0;
/// Height of the strip on the screens without bars.
const PLAIN: f32 = 32.0;

#[derive(Clone, Default)]
struct State {
    active: bool,
    /// The strip the top bar drew this frame, in the screen's points.
    strip: Option<Rect>,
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
    });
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
            let slot = painter.add(egui::Shape::Noop);
            painter.rect_filled(
                strip,
                egui::CornerRadius::ZERO,
                p.bar.gamma_multiply(f32::from(p.panel_alpha) / 255.0),
            );
            handle(&ui.interact(strip, Id::unique("title_bar_drag"), Sense::click_and_drag()));
            ui.allocate_rect(strip, Sense::hover());
            crate::ui::widgets::finish_bar_glass(&painter, slot, strip, p);
        });
}

/// Once a frame, after the interface: the window buttons, over everything,
/// and the plain strip on the screens without bars (`title`: the window's).
pub fn finish(ctx: &Context, p: &Palette, world: bool, maximized: bool, title: &str) {
    if !active(ctx) {
        return;
    }
    let screen = ctx.viewport_rect();
    let strip = with(ctx, |s| s.strip);
    let strip = match strip {
        Some(strip) => strip,
        None if world => {
            crate::title_bar::set_maximize_button(None);
            return;
        }
        None => {
            let strip = Rect::from_min_size(screen.min, Vec2::new(screen.width(), PLAIN));
            plain(ctx, p, strip, screen, title);
            strip
        }
    };
    controls(ctx, p, strip, screen, maximized);
}

fn plain(ctx: &Context, p: &Palette, strip: Rect, screen: Rect, title: &str) {
    egui::Area::new(Id::unique("title_bar_plain"))
        .order(egui::Order::Background)
        .constrain_to(screen)
        .fixed_pos(strip.min)
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            // no world behind to blur
            ui.painter().rect_filled(strip, egui::CornerRadius::ZERO, p.bar.to_opaque());
            handle(&ui.interact(strip, Id::unique("title_bar_drag"), Sense::click_and_drag()));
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
}

fn paint_icon(ui: &egui::Ui, name: &str, rect: Rect, tint: egui::Color32) {
    if let Some(texture) = crate::ui::icons::global(name) {
        egui::Image::new(&texture).tint(tint).paint_at(ui, rect);
    }
}

fn controls(ctx: &Context, p: &Palette, strip: Rect, screen: Rect, maximized: bool) {
    let left = strip.right() - CONTROLS;
    let slot = |i: f32| Rect::from_min_size(Pos2::new(left + BUTTON * i, strip.top()), Vec2::new(BUTTON, strip.height()));
    let area = egui::Area::new(Id::unique("title_bar_controls"))
        .order(egui::Order::Foreground)
        .constrain_to(screen)
        .fixed_pos(Pos2::new(left, strip.top()))
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            let middle = if maximized { "copy" } else { "square" };
            let buttons = [
                ("minus", Command::Minimize, aurora_i18n::tr!("title-bar-minimize")),
                (
                    middle,
                    Command::ToggleMaximize,
                    if maximized {
                        aurora_i18n::tr!("title-bar-restore")
                    } else {
                        aurora_i18n::tr!("title-bar-maximize")
                    },
                ),
                ("x", Command::Close, aurora_i18n::tr!("common-close")),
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
                let ink = if hot && close { p.on_accent } else { p.ink };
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
