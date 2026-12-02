//! Inventory items standing on the bars as buttons (`ui::toolbar::items`):
//! what the app gives the bars each frame, and what a click does.
//!
//! `AURORA_DEMO_ITEM_BUTTONS=1|drag` (offline demo): the run's own bars, kept
//! until it ends and never saved. `1` ends the bottom bar with the demo's
//! first landmark, the Settings folder's "My purple sky" named by "Edit
//! button…" and a landmark that is not in the inventory. `drag` carries the
//! first landmark from the middle of the view (frame 700) to the end of the
//! bottom bar (720) and lets go of it there (760).

use super::*;
use crate::ui::toolbar::items::{self, Kind};
use uuid::Uuid;

fn demo_mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        if std::env::var("AURORA_DEMO").as_deref() != Ok("1") {
            return None;
        }
        let mode = std::env::var("AURORA_DEMO_ITEM_BUTTONS").ok()?.trim().to_owned();
        (!mode.is_empty() && mode != "0").then_some(mode)
    })
    .as_deref()
}

/// Whether the scenario runs: its bars replace the saved ones for the run.
pub(super) fn demo() -> bool {
    demo_mode().is_some()
}

fn demo_bars_id() -> egui::Id {
    egui::Id::unique("toolbar_item_buttons_demo")
}

fn demo_bars(ctx: &egui::Context) -> Option<Arc<ui::toolbar::ToolbarSettings>> {
    ctx.data(|data| data.get_temp(demo_bars_id()))
}

/// The scenario's bars: as the run left them, or made from the saved ones
/// (`base`) once the demo inventory has the items of its buttons.
pub(super) fn demo_toolbar(
    ctx: &egui::Context,
    inv: &crate::world::inventory::Inventory,
    base: &ui::toolbar::ToolbarSettings,
    layout: &ui::skin::Layout,
) -> Option<ui::toolbar::ToolbarSettings> {
    let mode = demo_mode()?;
    if let Some(kept) = demo_bars(ctx) {
        return Some((*kept).clone());
    }
    let mut bars = base.clone();
    bars.compose_top();
    bars.locked = false;
    let mut buttons = bars.buttons(layout).to_vec();
    if mode != "drag" {
        let landmark = items::button(inv, crate::demo::place::landmark_ids(0).0)?;
        let mut sky = items::button(inv, crate::demo::env::editor_item())?;
        let missing = ui::skin::ToolButton {
            command: items::command(Uuid::from_u128(0x0A77_0BAD)),
            icon: landmark.icon.clone(),
            tooltip: aurora_i18n::tr!("common-landmark").into(),
        };
        // named by "Edit button…": its item keeps its own name
        let name = std::mem::replace(&mut sky.tooltip, aurora_i18n::tr!("common-environment").into());
        bars.item_names.insert(sky.command.clone(), name);
        buttons.extend([landmark, sky, missing]);
    }
    bars.buttons = Some(buttons);
    bars.sanitize();
    ctx.data_mut(|data| data.insert_temp(demo_bars_id(), Arc::new(bars.clone())));
    Some(bars)
}

/// After the frame's edits: the scenario's bars as they are now, for the
/// next frame.
pub(super) fn demo_keep(ctx: &egui::Context, bars: &ui::toolbar::ToolbarSettings) {
    if demo_bars(ctx).is_some_and(|kept| *kept != *bars) {
        ctx.data_mut(|data| data.insert_temp(demo_bars_id(), Arc::new(bars.clone())));
    }
}

/// Before the bars are drawn: the inventory item a drag carries towards
/// them, the names of the items that have a button, and what each of these
/// buttons is now. Whether a button took its item's new name, to be saved.
pub(super) fn frame(
    ctx: &egui::Context,
    bars: &mut ui::toolbar::ToolbarUi,
    settings: &mut ui::toolbar::ToolbarSettings,
    world: &crate::world::World,
) -> bool {
    let inv = &world.inventory;
    // one entry held by the left button: a right-button drag asks its own
    // question where it is let go, a selection has no single button
    let cargo = ui::inventory::drag::carried_ids(ctx)
        .filter(|ids| ids.len() == 1 && !ui::inventory::drag::right_drag(ctx))
        .and_then(|ids| {
            let button = items::button(inv, ids[0])?;
            // the item has its button already: that one moves, as it is
            let button = items::placed(settings, &button.command).cloned().unwrap_or(button);
            Some((ids[0], button))
        });
    bars.carry_item(ctx, cargo, settings.locked);
    let renamed = items::sync_names(settings, inv);
    items::publish(ctx, items::live(settings, inv, world.rlva_can_teleport_landmark()));
    renamed
}

impl App {
    /// `AURORA_DEMO_ITEM_BUTTONS=drag`: the landmark carried without a
    /// press, the pointer moved and the button let go.
    pub(super) fn toolbar_item_demo_input(&mut self, raw: &mut egui::RawInput) {
        if demo_mode() != Some("drag") || !(700..=760).contains(&self.frame_count) {
            return;
        }
        let ctx = self.egui_ctx.clone();
        if self.frame_count == 700 {
            ui::inventory::drag::demo_carry(&ctx, vec![crate::demo::place::landmark_ids(0).0]);
        }
        // the end of the bottom bar: after its last button drawn
        let end = demo_bars(&ctx).and_then(|bars| {
            bars.buttons
                .iter()
                .flatten()
                .rev()
                .filter_map(|button| ctx.read_response(ui::bars::tool_button_id(&button.command)))
                .find(|response| response.rect.is_positive())
                .map(|response| response.rect.right_center() - egui::vec2(3.0, 0.0))
        });
        let pos = match end {
            Some(end) if self.frame_count >= 720 => end,
            _ => ctx.content_rect().center(),
        };
        raw.focused = true;
        raw.events.push(egui::Event::PointerMoved(pos));
        if self.frame_count == 760 {
            raw.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
        }
    }

    /// A click on an inventory item's button, or its shortcut: a landmark
    /// teleports there as a favourite does (RLVa asked by the teleport), an
    /// environment becomes the agent's own as the inventory's "Apply only to
    /// myself". Nothing for an item that is no longer there.
    pub(super) fn toolbar_item_clicked(&mut self, item: Uuid) {
        match items::action(&self.world.inventory, item) {
            Some(Kind::Landmark(asset)) => {
                self.request_user_teleport(
                    NetCommand::TeleportLandmark(asset),
                    aurora_i18n::tr!("common-landmark").into(),
                    false,
                );
            }
            Some(Kind::Environment(asset, kind)) => self.world.eep.request_local_item(asset, kind),
            None => {}
        }
    }
}
