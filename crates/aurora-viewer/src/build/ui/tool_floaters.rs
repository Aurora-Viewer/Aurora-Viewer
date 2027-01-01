//! The Aurora style's tool windows: Camera, Move, Create and Land, each
//! with its panel (tools.rs) in a window of its own (build/tool_windows.rs
//! has the rules). The window of the tool in use says so in its title; a
//! press in a window makes its tool the one in use, in the Create window
//! only a click on a shape.

use super::{Env, INSPECTOR_ID, common, compact};
use crate::build::{BuildSettings, BuildTool, Mods, Tool};
use crate::theme::Palette;
use crate::ui::widgets::{self, Floater};
use crate::world::World;
use egui::Vec2;

/// The tool windows but Edit's (the inspector): Camera, Move, Create, Land.
pub(crate) const TOOL_WINDOWS: [&str; 4] = ["build_tool_camera", "build_tool_move", "build_tool_create", "build_tool_land"];

pub(super) fn floater_id(which: Tool) -> &'static str {
    match which {
        Tool::Focus => TOOL_WINDOWS[0],
        Tool::Grab => TOOL_WINDOWS[1],
        Tool::Create => TOOL_WINDOWS[2],
        Tool::Land => TOOL_WINDOWS[3],
        Tool::Edit => INSPECTOR_ID,
    }
}

/// Runs `step`, a button, menu entry or shortcut of the user's
/// (`BuildTool::bar_click`, Escape): the build windows it closes open
/// inside the viewer's window the next time, as with their cross.
pub(crate) fn user_step(ctx: &egui::Context, tool: &mut BuildTool, step: impl FnOnce(&mut BuildTool)) {
    const ALL: [Tool; 5] = [Tool::Edit, Tool::Focus, Tool::Grab, Tool::Create, Tool::Land];
    // the main window under Edit
    let shown = |tool: &BuildTool| {
        ALL.map(|which| match which {
            Tool::Edit => tool.lit(None),
            _ => tool.open && tool.tool_window_open(which),
        })
    };
    let prev_tool = tool.tool;
    let before = shown(tool);
    step(tool);
    let mut focused_any = false;
    for ((which, was), is) in ALL.into_iter().zip(before).zip(shown(tool)) {
        if was && !is {
            widgets::closed_by_user(ctx, floater_id(which));
        } else if !was && is {
            widgets::focus_floater_if_keyboard(ctx, floater_id(which));
            focused_any = true;
        }
    }
    if !focused_any && tool.open && tool.tool != prev_tool {
        let target = if tool.ui.legacy() { INSPECTOR_ID } else { floater_id(tool.tool) };
        widgets::focus_floater_if_keyboard(ctx, target);
    }
}

/// The size a tool window first opens at: its panel without a scroll bar
/// (the Create window's height follows its content).
fn default_size(which: Tool) -> Vec2 {
    match which {
        Tool::Focus | Tool::Grab => Vec2::new(280.0, 190.0),
        Tool::Create => Vec2::new(300.0, 440.0),
        _ => Vec2::new(330.0, 560.0),
    }
}

/// Whether a press started in window `id` this frame, on top of what is
/// under the pointer there.
pub(super) fn pressed_in(ctx: &egui::Context, id: &str) -> bool {
    let Some(pos) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None }) else {
        return false;
    };
    ctx.layer_id_at(pos).is_some_and(|layer| layer.id == egui::Id::unique(id))
}

pub(super) fn show(
    ctx: &egui::Context,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    s: &mut BuildSettings,
    mods: Mods,
    env: &mut Env,
) {
    let screen = ctx.content_rect();
    // first opened beside the main window, one below the other
    let beside = ctx
        .memory(|m| m.area_rect(egui::Id::unique(INSPECTOR_ID)))
        .map_or(screen.left() + 370.0, |rect| rect.right() + 8.0);
    for which in [Tool::Focus, Tool::Grab, Tool::Create, Tool::Land] {
        if !tool.tool_window_open(which) {
            continue;
        }
        let id = floater_id(which);
        let (_, title) = compact::window_heading(which);
        let slot = match which {
            Tool::Focus => 0.0,
            Tool::Grab => 1.0,
            Tool::Create => 2.0,
            _ => 3.0,
        };
        let mut floater = Floater::new(id, title, egui::pos2(beside, 40.0 + 36.0 * slot), default_size(which))
            .help(aurora_i18n::tr!("build-compact-help"))
            .silent();
        floater.min_size = Vec2::new(240.0, 140.0);
        // The Create window as tall as what it shows (human request,
        // 2026-11-24): no scroll bar, its height following its shapes and
        // its options, shown or hidden, and only its width resized.
        let fits = which == Tool::Create;
        floater = if fits { floater.width_only() } else { floater.steady_size() };
        if tool.tool == which {
            floater = floater.title_state(p.violet, aurora_i18n::tr!("build-tool-in-use"));
        }
        let mut open = true;
        floater.show(ctx, p, &mut open, |ui| {
            common::typography(ui);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            if fits {
                compact::tool_panel(ui, p, tool, world, s, mods, env, which);
                return;
            }
            // laid out at the width it keeps once the scroll bar shows: a
            // panel that grows taller as it narrows would make it come and
            // go (#1092)
            let width = widgets::scrolled_width(ui).max(1.0);
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("build_tool_window", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    compact::tool_panel(ui, p, tool, world, s, mods, env, which);
                });
        });
        if !open {
            tool.close_tool_window(which, world, s);
        } else if which != Tool::Create && pressed_in(ctx, id) {
            // (the Create window: a shape clicked, compact::tool_panel)
            tool.activate(which);
        }
    }
}
