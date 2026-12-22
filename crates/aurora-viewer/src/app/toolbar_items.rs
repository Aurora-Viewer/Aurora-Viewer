//! Inventory items standing on the bars as buttons (`ui::toolbar::items`):
//! what the app gives the bars each frame, and what a click does.
//!
//! `AURORA_DEMO_ITEM_BUTTONS=1|drag|place|missing` (offline demo): the
//! run's own bars, kept until it ends and never saved. `1` ends the bottom
//! bar with the demo's first landmark and the Settings folder's "My purple
//! sky", named by "Edit button…". `drag` carries the first landmark from
//! the middle of the view (frame 700) to the end of the bottom bar (720)
//! and lets go of it there (760). `place` does the same with a landmark
//! the agent may not modify: its button names the landmark's folders and
//! name, not its asset. `missing` ends the bar with the button of a
//! landmark this inventory does not have at its place: dimmed, its tip
//! says where it was looked for.

use super::*;
use crate::ui::toolbar::items::{self, Offer, place};

/// The Landmarks folder's type.
const LANDMARKS: i32 = 3;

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
    if mode == "missing" {
        // (once the inventory has its folders: the place is looked for)
        inv.system_folder(LANDMARKS)?;
        let place = place::Place {
            system: Some(LANDMARKS),
            folders: vec!["Landmarks".into(), "Shops".into()],
            name: "The harbour shop".into(),
            ..Default::default()
        };
        let command = place::command(items::What::Landmark, &place);
        buttons.push(ui::skin::ToolButton {
            command: command.clone(),
            icon: ui::inventory::item_icon(3, 3, 0).into(),
            tooltip: place.name.clone(),
        });
        bars.item_places.insert(command, place);
    } else if mode != "drag" && mode != "place" {
        // (the demo's inventory is read a little after the first frames)
        let Offer { button: landmark, .. } = items::offer(inv, crate::demo::place::landmark_ids(0).0)?;
        let Offer { button: mut sky, .. } = items::offer(inv, crate::demo::env::editor_item())?;
        // named by "Edit button…": its item keeps its own name
        let name = std::mem::replace(&mut sky.tooltip, aurora_i18n::tr!("common-environment").into());
        bars.item_names.insert(sky.command.clone(), name);
        buttons.extend([landmark, sky]);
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
/// them to make a button, the items this account has at the places of the
/// buttons that name one, and what RLVa locks of the items' buttons.
pub(super) fn frame(
    ctx: &egui::Context,
    bars: &mut ui::toolbar::ToolbarUi,
    settings: &ui::toolbar::ToolbarSettings,
    world: &crate::world::World,
) {
    let inv = &world.inventory;
    // one entry held by the left button: a right-button drag asks its own
    // question where it is let go, a selection has no single button
    let offer = ui::inventory::drag::carried_ids(ctx)
        .filter(|ids| ids.len() == 1 && !ui::inventory::drag::right_drag(ctx))
        .and_then(|ids| Some((ids[0], items::offer(inv, ids[0])?)));
    let cargo = offer.map(|(id, Offer { button, place })| {
        // a button that names no asset lands with its item's place
        if let Some(place) = place {
            place::offer(&button.command, place);
        }
        // the item has its button already: that one moves, as it is
        (id, items::placed(settings, &button.command).cloned().unwrap_or(button))
    });
    bars.carry_item(ctx, cargo, settings.locked);
    bars.seek_items(ctx, settings, inv);
    items::publish(
        ctx,
        items::Locks {
            landmarks: !world.rlva_can_teleport_landmark(),
            environments: world.eep.rlva_locked,
        },
    );
}

impl App {
    /// `AURORA_DEMO_ITEM_BUTTONS=drag|place`: the landmark carried without
    /// a press, the pointer moved and the button let go.
    pub(super) fn toolbar_item_demo_input(&mut self, raw: &mut egui::RawInput) {
        let restricted = demo_mode() == Some("place");
        if !(restricted || demo_mode() == Some("drag")) || !(700..=760).contains(&self.frame_count) {
            return;
        }
        let ctx = self.egui_ctx.clone();
        if self.frame_count == 700 {
            let landmark = crate::demo::place::landmark_ids(0).0;
            if restricted && let Some(mut item) = self.world.inventory.items.get(&landmark).cloned() {
                // the scenario's own restriction: its landmark, no modify
                item.owner_mask &= !crate::world::inventory::actions::MODIFY;
                self.world.inventory.add_items(vec![item]);
            }
            ui::inventory::drag::demo_carry(&ctx, vec![landmark]);
        }
        // the end of the bottom bar: after its last button drawn
        let end = demo_bars(&ctx).and_then(|bars| {
            bars.buttons
                .iter()
                .flatten()
                .rev()
                .filter_map(|button| ctx.read_response(ui::bars::tool_button_id(&button.command)))
                .map(|response| ui::bar_scale::layer_rect_on_screen(&ctx, response.layer_id, response.rect))
                .find(|rect| rect.is_positive())
                .map(|rect| rect.right_center() - egui::vec2(3.0, 0.0))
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

    /// The bars the items' buttons are on: the scenario's own, or the
    /// account's.
    fn item_bars(&self) -> Option<Arc<ui::toolbar::ToolbarSettings>> {
        if demo() {
            return demo_bars(&self.egui_ctx);
        }
        self.settings.toolbar.clone().map(Arc::new)
    }

    /// A click on an inventory item's button, or its shortcut: a landmark
    /// teleports there as a favourite does (RLVa asked by the teleport), an
    /// environment becomes the agent's own. A button that names a place
    /// acts on the item this account has there now (`items::place`), and
    /// says so when it has none. The button is the viewer's own control,
    /// kept by the bars whatever became of the item: under `@setenv` it is
    /// refused as the environment windows' picks are (`request_local`), not
    /// let through as the inventory entry's "Apply only to myself"
    /// (`request_local_item`).
    pub(super) fn toolbar_item_clicked(&mut self, command: &str) {
        let Some(bars) = self.item_bars() else {
            return;
        };
        let kind = match items::resolve(&bars, &self.world.inventory, command) {
            Some(place::Found::Item(kind)) => kind,
            Some(found) => {
                self.world
                    .system_notice(items::reason(&bars, command, found), crate::world::notice_topics::Topic::Items);
                return;
            }
            None => return,
        };
        match kind {
            items::Kind::Landmark(asset) => {
                self.request_user_teleport(
                    NetCommand::TeleportLandmark(asset),
                    aurora_i18n::tr!("common-landmark").into(),
                    false,
                );
            }
            items::Kind::Environment(asset, kind) => self.world.eep.request_local(asset, kind),
        }
    }
}
