//! The "Studio lights" page of the viewfinder's light panel
//! (`snapshot::placed_lights`): add a light, then its kind, brightness,
//! colour, reach and beam, and where it stands around the subject.
//!
//! The sliders around the subject are the main way to place it: a front
//! light stands beside the camera or behind it, where no handle can be
//! grabbed without losing the framing. The light shown here also has the
//! build tools' move handles while it is in view (`app::placed_lights`).

mod head;

use crate::snapshot::placed_lights::{self as placed, Kind, LightTexture, Orbit, PlacedLight, PlacedLights, Tint};
use crate::theme::Palette;
use crate::ui::snapshot::{chip, row};
use crate::ui::texture_picker::TexturePicker;
use crate::ui::widgets;
use crate::world::World;
use crate::world::inventory::actions;
use aurora_i18n::tr;
use egui::{Align, Layout, RichText};
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use uuid::Uuid;

/// The lights' buttons on a row: as many as the panel is wide for, in every
/// language.
const BUTTONS_A_ROW: usize = 4;

/// What the section is given of the world, in global metres.
#[derive(Debug, Clone, Copy)]
pub struct PlacedView {
    pub eye: [f64; 3],
    /// What a light is aimed at when it is added, moved to the camera or
    /// aimed again: the subject in focus, else our avatar.
    pub subject: [f64; 3],
    /// RLVa holds the scene's light: the lights are out.
    pub locked: bool,
    /// The photo's shadows are on: a spot casts them.
    pub shadows: bool,
}

/// The texture that the spot shown projects now.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownTexture {
    pub asset: Uuid,
    /// Its item's name, or its file's.
    pub name: String,
}

/// The side of the texture's swatch.
const SWATCH: f32 = 40.0;

/// The choice of a spot's texture: the texture picker, for one light at a
/// time.
#[derive(Default)]
pub struct TexturePick {
    picker: TexturePicker,
    /// The slot of the light it was opened for, and its texture then, which
    /// Cancel gives back.
    target: Option<(u8, Option<LightTexture>)>,
    /// The swatch's picture, to be loaded.
    wanted: HashSet<Uuid>,
}

impl TexturePick {
    /// Choose the texture of `light`, which projects `shown` now.
    fn open(&mut self, light: &PlacedLight, shown: Option<Uuid>) {
        let title = tr!("photo-placed-texture-title", number = i64::from(light.slot) + 1);
        self.picker.open_items(&title, shown.unwrap_or_default(), actions::COPY);
        self.target = Some((light.slot, light.texture));
    }

    /// Demo: the picker opened on `light`.
    pub(crate) fn demo_open(&mut self, light: &PlacedLight, shown: Option<Uuid>) {
        self.open(light, shown);
    }

    #[cfg(test)]
    fn is_open(&self) -> bool {
        self.picker.open
    }

    pub fn close(&mut self) {
        self.picker.open = false;
    }

    /// The pictures the swatch and the picker show.
    pub fn wanted_images(&mut self) -> impl Iterator<Item = Uuid> {
        self.wanted.drain().chain(self.picker.wanted_images.drain())
    }

    /// An image of this PC was taken off the list.
    pub fn forget_local(&mut self, id: Uuid) {
        self.picker.forget_local_asset(id);
    }

    /// The picker while it is open: what is chosen there goes to its light at
    /// once. It closes with the `page`, and when that light is no longer the
    /// spot the page shows.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        images: &HashMap<Uuid, egui::TextureHandle>,
        lights: &mut PlacedLights,
        page: bool,
    ) {
        let Some((slot, before)) = self.target.filter(|_| self.picker.open) else {
            return;
        };
        let light = lights.current().filter(|l| page && l.slot == slot && l.kind == Kind::Spot);
        let Some(light) = light else {
            self.close();
            return;
        };
        // (not `show_live`, which knows a choice by its asset: two items may
        // hold the same one. OK has nothing to add: each choice it could
        // confirm was applied when it was made)
        self.picker.show(ctx, p, world, images);
        if self.picker.cancelled() {
            light.texture = before;
            return;
        }
        let Some(asset) = self.picker.take_preview() else {
            return;
        };
        light.texture = if world.local_assets.contains_key(&asset) {
            Some(LightTexture::Local(asset))
        } else {
            // (a link's own texture, for the light not to lose it with the
            // link; "None" has no item)
            let item = self.picker.chosen_item(asset);
            item.map(|id| LightTexture::Item(actions::original(&world.inventory, id).unwrap_or(id)))
        };
    }
}

/// What the page shows and chooses a spot's texture with.
pub(super) struct Textures<'a> {
    pub shown: Option<&'a ShownTexture>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    pub pick: &'a mut TexturePick,
}

/// The page.
pub(super) fn section(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView, textures: &mut Textures) {
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.add_enabled_ui(!view.locked, |ui| {
        header(ui, p, lights, view);
        if lights.lights.is_empty() {
            let hint = RichText::new(tr!("photo-placed-none")).size(11.0).color(p.muted);
            ui.add(egui::Label::new(hint).wrap());
            return;
        }
        for some in lights.lights.chunks(BUTTONS_A_ROW) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for l in some {
                    let label = tr!("photo-placed-number", number = i64::from(l.slot) + 1);
                    if chip(ui, p, &label, None, lights.selected == Some(l.slot), true).clicked() {
                        lights.selected = Some(l.slot);
                    }
                }
            });
        }
        let Some(light) = lights.current() else {
            return;
        };
        let slot = light.slot;
        shine_rows(ui, p, light, view, textures);
        place_rows(ui, p, light, view);
        let mut remove = false;
        ui.horizontal(|ui| {
            if widgets::flat_button(ui, p, tr!("photo-placed-to-camera"))
                .on_hover_text(tr!("photo-placed-to-camera-tip"))
                .clicked()
            {
                // (with the subject of now: around the one it had, a light
                // left somewhere else would stay there)
                light.aim_at(view.subject);
                light.move_to_camera(view.eye);
            }
            if widgets::flat_button(ui, p, tr!("photo-placed-aim"))
                .on_hover_text(tr!("photo-placed-aim-tip"))
                .clicked()
            {
                light.aim_at(view.subject);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                remove = widgets::icon_button(ui, p, "trash-filled", tr!("photo-placed-remove"), true);
            });
        });
        if remove {
            lights.remove(slot);
        }
    })
    .response
    .on_disabled_hover_text(tr!("rlva-blocked"));
}

/// How many lights there are, and "Add light".
fn header(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView) {
    ui.horizontal(|ui| {
        let count = tr!("photo-placed-count", count = lights.lights.len(), most = placed::MAX);
        ui.label(RichText::new(count).color(p.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let room = lights.lights.len() < placed::MAX;
            let add = ui
                .add_enabled_ui(room, |ui| widgets::flat_button(ui, p, tr!("photo-placed-add")))
                .inner
                .on_hover_text(tr!("photo-placed-add-tip"))
                .on_disabled_hover_text(tr!("photo-placed-most", most = placed::MAX));
            if add.clicked() {
                lights.add(view.eye, view.subject);
            }
        });
    });
}

/// What the light is like.
fn shine_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, view: &PlacedView, textures: &mut Textures) {
    row(ui, p, tr!("photo-placed-on"), None, |ui| {
        widgets::switch(ui, p, &mut light.on);
    });
    let unshadowed = light.kind == Kind::Spot && !view.shadows;
    let hint = unshadowed.then(|| tr!("photo-placed-no-shadows"));
    row(ui, p, tr!("photo-placed-type"), hint, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // (right to left: the bulb first)
        for (kind, label, tip) in [
            (Kind::Spot, tr!("photo-placed-spot"), tr!("photo-placed-spot-tip")),
            (Kind::Bulb, tr!("photo-placed-bulb"), tr!("photo-placed-bulb-tip")),
        ] {
            if chip(ui, p, label, None, light.kind == kind, true).on_hover_text(tip).clicked() {
                light.kind = kind;
            }
        }
    });
    let mut percent = light.brightness * 100.0;
    let brightness = *placed::BRIGHTNESS.start() * 100.0..=*placed::BRIGHTNESS.end() * 100.0;
    if slider(ui, p, tr!("photo-placed-brightness"), &mut percent, brightness, "%", 0) {
        light.brightness = percent / 100.0;
    }
    row(ui, p, tr!("photo-placed-color"), None, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            // (a colour of one's own: the slider waits in the middle)
            let mut kelvin = match light.tint {
                Tint::Kelvin(k) => k,
                Tint::Rgb(_) => placed::DAYLIGHT,
            };
            let swatch = ui.spacing().interact_size.x + ui.spacing().item_spacing.x;
            ui.spacing_mut().slider_width = (ui.available_width() - swatch).max(40.0);
            let tip = tr!("photo-placed-warmth", kelvin = kelvin.round() as i64);
            let warmth = egui::Slider::new(&mut kelvin, placed::KELVIN).show_value(false);
            if ui.add(warmth).on_hover_text(tip).changed() {
                light.tint = Tint::Kelvin(kelvin);
            }
            let [r, g, b] = placed::tint_srgb(light.tint);
            let mut color = [r, g, b, 255];
            if widgets::color_button(ui, p, "placed_light_color", &mut color, false)
                .on_hover_text(tr!("photo-placed-color-tip"))
                .changed()
            {
                light.tint = Tint::Rgb([color[0], color[1], color[2]]);
            }
        });
    });
    slider(ui, p, tr!("photo-placed-reach"), &mut light.reach, placed::REACH, " m", 1);
    if light.kind == Kind::Spot {
        slider(ui, p, tr!("photo-placed-beam"), &mut light.beam, placed::BEAM, "°", 0);
        // (a bulb shines all round: it points nowhere)
        slider(ui, p, tr!("photo-placed-tilt"), &mut light.tilt, placed::ANGLE, "°", 0);
        slider(ui, p, tr!("photo-placed-turn"), &mut light.turn, placed::ANGLE, "°", 0);
        texture_rows(ui, p, light, textures);
    }
}

/// What a spot projects: a click on the swatch opens the picker.
fn texture_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, textures: &mut Textures) {
    let shown = textures.shown.filter(|_| light.texture.is_some());
    let asset = shown.map(|t| t.asset);
    let name = shown.map_or(tr!("photo-placed-texture-none"), |t| t.name.as_str());
    row(ui, p, tr!("photo-placed-texture"), Some(name), |ui| {
        let wanted = &mut textures.pick.wanted;
        let swatch = crate::build::ui::texture_swatch(ui, p, textures.images, wanted, asset, "", SWATCH, false, true);
        if swatch.on_hover_text(tr!("photo-placed-texture-tip")).clicked() {
            textures.pick.open(light, asset);
        }
    });
    if shown.is_some() {
        slider(ui, p, tr!("photo-placed-roll"), &mut light.roll, placed::ROLL, "°", 0);
        let mut percent = light.blur * 100.0;
        if slider(ui, p, tr!("photo-placed-blur"), &mut percent, 0.0..=100.0, "%", 0) {
            light.blur = percent / 100.0;
        }
    }
}

/// Where it stands around its subject.
fn place_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, view: &PlacedView) {
    let Orbit {
        mut around,
        mut height,
        mut distance,
    } = light.orbit(view.eye);
    let mut moved = slider(ui, p, tr!("photo-placed-around"), &mut around, -180.0..=180.0, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-height"), &mut height, placed::HEIGHT, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-distance"), &mut distance, placed::DISTANCE, " m", 1);
    if moved {
        light.set_orbit(Orbit { around, height, distance }, view.eye);
    }
}

/// A row with a slider and its value; true when it was moved. A value out of
/// `range` (a light aimed at another subject) shows as it is until then.
fn slider(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut f32, range: RangeInclusive<f32>, unit: &str, decimals: usize) -> bool {
    let mut changed = false;
    row(ui, p, label, None, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 72.0).max(40.0);
            let slider = egui::Slider::new(value, range)
                .fixed_decimals(decimals)
                .suffix(unit)
                .clamping(egui::SliderClamping::Edits)
                .custom_parser(aurora_i18n::parse_number);
            changed = ui.add(slider).changed();
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: PlacedView = PlacedView {
        eye: [256_124.0, 256_128.0, 25.0],
        subject: [256_128.0, 256_128.0, 25.0],
        locked: false,
        shadows: true,
    };

    const ITEM: Uuid = Uuid::from_u128(0x11);
    const ASSET: Uuid = Uuid::from_u128(0x12);
    const NO_COPY: Uuid = Uuid::from_u128(0x13);
    const LOCAL: Uuid = Uuid::from_u128(0x14);
    /// Another item of the texture of [`ITEM`].
    const COPY: Uuid = Uuid::from_u128(0x16);

    /// Two spots, the first shown, and an inventory with a no-transfer
    /// texture ("Blinds"), a copy of it, a no-copy one ("Leaves") and an
    /// image of this PC.
    fn studio() -> (World, PlacedLights) {
        use crate::world::inventory::{FetchState, Folder};
        use aurora_net::inventory::{InvFolder, InvItem};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (agent, root) = (Uuid::from_u128(1), Uuid::from_u128(2));
        world.agent_id = agent;
        let inv = &mut world.inventory;
        (inv.owner, inv.root) = (agent, root);
        inv.folders.insert(
            root,
            Folder {
                info: InvFolder {
                    id: root,
                    ..Default::default()
                },
                state: FetchState::Fetched,
                children: Vec::new(),
                items: vec![ITEM, NO_COPY, COPY],
                library: false,
            },
        );
        for (id, name, asset_id, owner_mask) in [
            (ITEM, "Blinds", ASSET, actions::COPY),
            (COPY, "Blinds, a copy", ASSET, actions::FULL),
            (NO_COPY, "Leaves", Uuid::from_u128(0x15), actions::TRANSFER),
        ] {
            let item = InvItem {
                id,
                parent: root,
                owner: agent,
                asset_id,
                owner_mask,
                name: name.into(),
                ..Default::default()
            };
            inv.items.insert(id, item);
        }
        world.local_assets.insert(LOCAL, ("window.png".into(), false));
        let mut lights = PlacedLights::default();
        for _ in 0..2 {
            lights.add(VIEW.eye, VIEW.subject);
        }
        lights.lights.iter_mut().for_each(|l| l.kind = Kind::Spot);
        lights.selected = Some(0);
        (world, lights)
    }

    /// The choice goes to the light at once, by its item; "None" and Cancel
    /// undo it; a texture that cannot be copied is not taken.
    #[test]
    fn a_texture_is_chosen_by_its_item_and_cancel_gives_the_old_one_back() {
        let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
        let (mut world, mut lights) = studio();
        let mut pick = TexturePick::default();
        let images = HashMap::new();
        let before = Some(LightTexture::Local(LOCAL));
        lights.lights[0].texture = before;
        pick.open(&lights.lights[0], Some(LOCAL));
        macro_rules! draw {
            () => {
                |ctx, p| pick.show(ctx, p, &mut world, &images, &mut lights, true)
            };
        }
        ui.settle(draw!());
        assert_eq!(lights.lights[0].texture, before, "opening changes nothing");
        // (open on the Local tab, where the image is; the importer's Upload
        // would open behind the photo mode)
        assert!(ui.has(tr!("common-add")) && ui.has(tr!("common-remove")) && !ui.has(tr!("import-upload")));
        ui.click(tr!("picker-inventory-tab"), draw!());
        ui.settle(draw!());
        ui.click("Leaves", draw!());
        assert_eq!(lights.lights[0].texture, before, "no copy");
        ui.click("Blinds", draw!());
        assert_eq!(lights.lights[0].texture, Some(LightTexture::Item(ITEM)));
        assert!(lights.lights[1].texture.is_none(), "the other light is left alone");
        ui.click("Blinds, a copy", draw!());
        assert_eq!(
            lights.lights[0].texture,
            Some(LightTexture::Item(COPY)),
            "the same texture, another item"
        );
        ui.click(tr!("common-none-2"), draw!());
        assert_eq!(lights.lights[0].texture, None);
        ui.click(tr!("common-cancel"), draw!());
        assert_eq!(lights.lights[0].texture, before);
        assert!(!pick.is_open());
    }

    /// A texture that is not there now (its item not loaded yet, a file taken
    /// off) shows as none, and Cancel still gives it back.
    #[test]
    fn cancel_gives_back_a_texture_that_does_not_show() {
        let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
        let (mut world, mut lights) = studio();
        let mut pick = TexturePick::default();
        let images = HashMap::new();
        let before = Some(LightTexture::Item(Uuid::from_u128(0x99)));
        lights.lights[0].texture = before;
        pick.open(&lights.lights[0], None);
        macro_rules! draw {
            () => {
                |ctx, p| pick.show(ctx, p, &mut world, &images, &mut lights, true)
            };
        }
        ui.settle(draw!());
        ui.click(tr!("common-none-2"), draw!());
        assert_eq!(lights.lights[0].texture, None);
        ui.click(tr!("common-cancel"), draw!());
        assert_eq!(lights.lights[0].texture, before);
    }

    #[test]
    fn the_picker_closes_when_its_spot_is_no_longer_shown() {
        type Change = fn(&mut PlacedLights);
        let changes: [(&str, bool, Change); 5] = [
            ("still shown", true, |_| ()),
            ("another light", false, |l| l.selected = Some(1)),
            ("a bulb now", false, |l| l.lights[0].kind = Kind::Bulb),
            ("removed", false, |l| l.remove(0)),
            ("a preset's lights", false, |l| l.replace(Vec::new())),
        ];
        for (what, open, change) in changes {
            let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
            let (mut world, mut lights) = studio();
            let mut pick = TexturePick::default();
            pick.open(&lights.lights[0], None);
            change(&mut lights);
            let before = lights.clone();
            ui.settle(|ctx, p| pick.show(ctx, p, &mut world, &HashMap::new(), &mut lights, true));
            assert_eq!(pick.is_open(), open, "{what}");
            assert_eq!(lights, before, "{what}");
        }
        // and with the page
        let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
        let (mut world, mut lights) = studio();
        let mut pick = TexturePick::default();
        pick.open(&lights.lights[0], None);
        ui.settle(|ctx, p| pick.show(ctx, p, &mut world, &HashMap::new(), &mut lights, false));
        assert!(!pick.is_open());
    }

    /// The section drawn in a panel 360 points wide; how wide it came out.
    fn draw(lights: &mut PlacedLights, view: &PlacedView) -> f32 {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut width = 0.0;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 900.0))),
                ..Default::default()
            };
            let shown = ShownTexture {
                asset: ASSET,
                name: "Blinds".into(),
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                ui.set_width(360.0);
                let mut textures = Textures {
                    shown: Some(&shown),
                    images: &HashMap::new(),
                    pick: &mut TexturePick::default(),
                };
                section(ui, &p, lights, view, &mut textures);
                width = ui.min_rect().width();
            }));
        }
        width
    }

    /// The buttons of as many lights as there can be stay in the panel.
    #[test]
    fn every_lights_button_fits_in_the_panel() {
        let mut lights = PlacedLights::default();
        let empty = draw(&mut lights, &VIEW);
        for _ in 0..placed::MAX {
            lights.add(VIEW.eye, VIEW.subject).expect("room");
        }
        assert_eq!(draw(&mut lights, &VIEW), empty);
    }

    /// Drawn and left alone, the section moves nothing: the sliders read a
    /// place worked out each frame, and must not write it back rounded.
    #[test]
    fn drawing_the_section_changes_no_light() {
        for count in [0, 1, placed::MAX] {
            let mut lights = PlacedLights::default();
            for _ in 0..count {
                lights.add(VIEW.eye, VIEW.subject);
            }
            for (i, l) in lights.lights.iter_mut().enumerate() {
                let around = 37.123 * (i as f32 + 1.0);
                l.set_orbit(
                    Orbit {
                        around,
                        height: 12.345,
                        distance: 3.217,
                    },
                    VIEW.eye,
                );
                l.kind = if i % 2 == 0 { Kind::Spot } else { Kind::Bulb };
                l.texture = Some(LightTexture::Item(ITEM));
                (l.roll, l.blur) = (12.345, 0.333);
            }
            let before = lights.clone();
            for view in [VIEW, PlacedView { locked: true, ..VIEW }, PlacedView { shadows: false, ..VIEW }] {
                draw(&mut lights, &view);
                assert_eq!(lights, before, "{count} lights, {view:?}");
            }
            // aimed at a subject farther than the sliders reach
            if let Some(l) = lights.current() {
                l.target = [256_228.0, 256_128.0, 25.0];
                let before = lights.clone();
                draw(&mut lights, &VIEW);
                assert_eq!(lights, before);
            }
        }
    }
}
