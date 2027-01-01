//! The "Studio lights" page of the viewfinder's light panel, and the window
//! with the same page in the world and in the Avatar Studio
//! (`snapshot::placed_lights`): a row per light around (`head`), as LiveMesh's
//! objects. The light selected is the row open, one at a time or none: its
//! kind, whether it is kept on, its brightness, colour, reach, size and beam,
//! what it stays with and where it stands around the subject.
//!
//! The sliders around the subject are the main way to place it: a front
//! light stands beside the camera or behind it, where no handle can be
//! grabbed without losing the framing. The light open here also has the
//! build tools' move handles while it is in view (`app::placed_lights`).
//!
//! With the Director open on a track that has light changes, the window works
//! on the track's own lights ([`OnTrack`]): what is set of how strong a light
//! is and of its colour belongs to the light change selected, and has a mark
//! and an x to leave it as it was; the rest is the light's, for the whole
//! track.

mod head;

use crate::director::lights::MAX_CHANGES;
use crate::director::lights::desk::{Marks, Side};
use crate::snapshot::gobos;
use crate::snapshot::placed_lights::cloud;
use crate::snapshot::placed_lights::{self as placed, Kind, LightTexture, Orbit, PlacedLight, PlacedLights, Space, Stage, Stays, Tint};
use crate::theme::Palette;
use crate::ui::snapshot::{chip, chip_width, level_row, level_switch, tall_level_row};
use crate::ui::texture_picker::TexturePicker;
use crate::ui::widgets;
use crate::world::World;
use crate::world::inventory::actions;
use aurora_i18n::tr;
use egui::{Align, Layout, Rect, RichText, Stroke};
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use uuid::Uuid;

/// What the points of a bokeh light are seen through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lens {
    /// The photo's lens makes discs of them.
    Discs,
    /// It blurs them alone: its highlights are at 0.
    Plain,
    /// The photo's depth of field is off.
    Off,
    /// The photo mode is closed.
    Away,
    /// The picture is of its subject alone, on an empty background.
    CutOut,
}

/// What the section is given of the stage on screen, its places in render
/// space.
#[derive(Debug, Clone, Copy)]
pub struct PlacedView {
    pub stage: Stage,
    pub eye: Vec3,
    /// What a light is aimed at when it is added, moved to the camera or
    /// aimed again: the subject in focus, else our avatar.
    pub subject: Vec3,
    /// RLVa holds the scene's light: the lights are out.
    pub locked: bool,
    /// The shadows are on, the photo's or Preferences': a spot or a softbox
    /// casts them.
    pub shadows: bool,
    /// The sun casts some: without `shadows`, the projectors' alone are off.
    pub sun_shadows: bool,
    /// Those of a softbox are soft here (`App::placed_soft`).
    pub soft: bool,
    /// The world's lights are left out now (`App::placed_only`).
    pub world_out: bool,
    /// The photo mode is open.
    pub photo: bool,
    pub lens: Lens,
    /// The lights are those of the Director's track, laid in the place of the
    /// user's own.
    pub track: Option<OnTrack>,
}

/// The Director's track whose lights the page is about
/// (`director::lights::desk`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnTrack {
    /// The light change they are edited for, and its time (seconds). None:
    /// they are only looked at, as they are at the playhead.
    pub change: Option<(usize, f64)>,
    /// What that change sets.
    pub marks: Marks,
    /// How many lights the track has, around or not.
    pub lights: usize,
    /// How many of the user's own around are not among them.
    pub lacking: usize,
    /// It has as many light changes as it can.
    pub full: bool,
    /// How many times something was undone, or done again.
    pub steps: u32,
}

/// What the page asks of the track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackAsk {
    /// A light change at the playhead.
    AddChange,
    /// The user's own lights around, copied into the track.
    TakeMine,
    /// The change leaves that side of the light of this slot as it was.
    Unset(u8, Side),
}

/// What the page asks of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Asked {
    /// The settings of the lights and of their shadows (`App::light_settings`).
    pub settings: bool,
    pub track: Option<TrackAsk>,
}

impl PlacedView {
    /// The Avatar Studio is on screen.
    fn studio(&self) -> bool {
        self.stage.podium.is_some()
    }

    /// The camera and the subject, in the space of what a light stays with.
    fn seen_from(&self, space: &Space) -> Seen {
        Seen {
            eye: space.store(self.eye),
            subject: space.store(self.subject),
        }
    }
}

/// The camera and the subject as a light measures them.
#[derive(Debug, Clone, Copy)]
struct Seen {
    eye: [f64; 3],
    subject: [f64; 3],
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
        light.texture = if let Some(gobo) = gobos::find(&asset) {
            Some(LightTexture::Gobo(gobo))
        } else if world.local_assets.contains_key(&asset) {
            Some(LightTexture::Local(asset))
        } else {
            // (a link's own texture, for the light not to lose it with the
            // link; "None" has no item)
            let item = self.picker.chosen_item(asset);
            item.map(|id| LightTexture::Item(actions::original(&world.inventory, id).unwrap_or(id)))
        };
    }
}

/// The window of the lights, in the world and in the Avatar Studio.
pub const WINDOW: &str = "studio_lights";
/// The area that takes the pointer for the handles of a light in the world.
pub const HANDLES: &str = "vf_placed_handles";
/// As wide inside as the light panel, which the page is drawn for.
const WINDOW_SIZE: egui::Vec2 = egui::vec2(384.0, 560.0);
/// Under the Studio's bar.
const WINDOW_TOP: f32 = 104.0;

/// The page in a window of its own, at the right of the stage the first time.
pub fn window(
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
    lights: &mut PlacedLights,
    view: &PlacedView,
    textures: &mut Textures,
) -> Asked {
    let screen = ctx.content_rect();
    let left = (screen.right() - WINDOW_SIZE.x - 16.0).max(screen.left());
    let pos = egui::pos2(left, screen.top() + WINDOW_TOP);
    let mut floater = widgets::Floater::new(WINDOW, tr!("photo-placed-title"), pos, WINDOW_SIZE);
    floater.min_size = egui::vec2(340.0, 200.0);
    let mut asked = Asked::default();
    floater.show(ctx, p, open, |ui| {
        let width = widgets::scrolled_width(ui);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("studio_lights_page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(width);
                asked = section(ui, p, lights, view, textures);
            });
    });
    asked
}

/// What the page shows and chooses a spot's texture with.
pub struct Textures<'a> {
    pub shown: Option<&'a ShownTexture>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    pub pick: &'a mut TexturePick,
}

/// What a light's settings ask of the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Remove,
    /// To stay with something else, from where it is.
    Stay(Stays),
    /// The light change to leave that side of it as it was.
    Unset(Side),
}

/// The side of the x of a row that a light change sets.
const UNSET: f32 = 18.0;

/// A line under what it tells of.
pub(in crate::ui) fn hint(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(p.muted)).wrap());
}

/// The page, and what it asks for.
pub(super) fn section(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView, textures: &mut Textures) -> Asked {
    // (each set of lights has controls of its own: a slider held, or a number
    // being typed, does not go on into the light in the same place of another
    // one as the page changes from the one to the other; nor into the same one
    // after something was undone, which it would do again)
    let set = view.track.map(|track| (track.change.map(|(index, _)| index), track.steps));
    ui.push_id(("studio_lights_of", set), |ui| page(ui, p, lights, view, textures))
        .inner
}

fn page(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView, textures: &mut Textures) -> Asked {
    let mut asked = Asked::default();
    ui.spacing_mut().item_spacing.y = 6.0;
    let track = view.track;
    // (without a light change, the track's lights are only looked at)
    let edits = track.is_none_or(|t| t.change.is_some());
    // what the change sets, for the marks: at the Start, all is what they are
    let marks = track.filter(|t| t.change.is_some_and(|(i, _)| i > 0)).map(|t| t.marks);
    ui.add_enabled_ui(!view.locked, |ui| {
        if let Some(track) = &track {
            asked.track = track_head(ui, p, track);
        }
        let around = lights.here(&view.stage).count();
        // (a track has eight at most, those out of view included)
        let count = track.map_or(around, |t| t.lights);
        asked.settings = header(ui, p, lights, view, count, edits);
        if track.is_some() {
            if count == 0 {
                hint(ui, p, tr!("studio-lights-track-empty"));
            }
        } else if around == 0 {
            hint(
                ui,
                p,
                if view.studio() {
                    tr!("avatar-studio-lights-empty")
                } else if view.photo {
                    tr!("photo-placed-none")
                } else {
                    tr!("studio-lights-none")
                },
            );
        } else if around > placed::MAX {
            hint(ui, p, &tr!("studio-lights-nearest", most = placed::MAX));
        }
        elsewhere(ui, p, lights, view);
        // (above the lights' rows: it is there without any. In the world
        // alone no picture is made: its lamps stay)
        if track.is_none() && (view.studio() || view.photo) {
            let only = if view.studio() {
                tr!("avatar-studio-lights-only-hint")
            } else {
                tr!("photo-placed-only-hint")
            };
            level_switch(ui, p, tr!("photo-placed-only"), only, &mut lights.only);
        }
        let mut pressed = None;
        let mut asked_of = None;
        let room = lights.kept().count() < placed::MAX_KEPT;
        for light in &mut lights.lights {
            let Some(space) = view.stage.space(light.stays).filter(|_| view.stage.has(light)) else {
                continue;
            };
            let slot = light.slot;
            let open = edits && lights.selected == Some(slot);
            let marks = marks.map(|marks| [Side::Strength, Side::Color].map(|side| marks.get(slot, side)));
            let seen = view.seen_from(&space);
            let row = card(ui, p, open, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let distance = light.orbit(seen.eye).distance;
                let head = ui.add_enabled_ui(edits, |ui| head::show(ui, p, light, distance, open));
                if let Some(press) = head.inner {
                    pressed = Some((slot, press));
                }
                if open && let Some(ask) = opened(ui, p, light, view, &seen, room, marks, textures) {
                    asked_of = Some((slot, ask));
                }
            });
            let revealed = ui.data_mut(|d| {
                let revealed = d.get_temp::<u8>(reveal_id()) == Some(slot);
                if revealed {
                    d.remove::<u8>(reveal_id());
                }
                revealed
            });
            if revealed {
                // (the head, then as much of the rest as there is room for)
                let room = ui.clip_rect().height();
                let part = row.with_max_y(row.bottom().min(row.top() + room));
                ui.scroll_to_rect(part, None);
            }
        }
        match pressed {
            Some((slot, head::Press::Open)) if lights.selected == Some(slot) => lights.selected = None,
            Some((slot, head::Press::Open)) => {
                lights.selected = Some(slot);
                reveal(ui.ctx(), slot);
            }
            Some((slot, head::Press::Switch)) => {
                if let Some(light) = lights.light_mut(slot) {
                    light.on = !light.on;
                }
            }
            None => {}
        }
        match asked_of {
            Some((slot, Ask::Remove)) => lights.remove(slot),
            Some((slot, Ask::Stay(stays))) => lights.stay(&view.stage, slot, stays),
            Some((slot, Ask::Unset(side))) => asked.track = Some(TrackAsk::Unset(slot, side)),
            None => {}
        }
    })
    .response
    .on_disabled_hover_text(tr!("rlva-blocked"));
    asked
}

/// Over the lights of a track: which light change they are edited for and the
/// user's own that the track does not have; or that they are only looked at,
/// and the way to change them.
fn track_head(ui: &mut egui::Ui, p: &Palette, track: &OnTrack) -> Option<TrackAsk> {
    let Some((index, time)) = track.change else {
        hint(ui, p, tr!("studio-lights-track-view"));
        let add = ui.add_enabled_ui(!track.full, |ui| widgets::flat_button(ui, p, tr!("director-light-change")));
        let add = add
            .inner
            .on_hover_text(tr!("director-light-change-tip"))
            .on_disabled_hover_text(tr!("director-light-full", most = MAX_CHANGES));
        return add.clicked().then_some(TrackAsk::AddChange);
    };
    let title = RichText::new(crate::ui::director_lights::title(index, time));
    ui.add(egui::Label::new(title.font(super::bold(ui.ctx(), 12.5)).color(p.violet_light)).wrap());
    if track.lacking == 0 {
        return None;
    }
    hint(ui, p, &tr!("studio-lights-track-lacking", count = track.lacking));
    let room = track.lights < placed::MAX;
    let take = ui.add_enabled_ui(room, |ui| widgets::flat_button(ui, p, tr!("studio-lights-track-take")));
    let take = take
        .inner
        .on_hover_text(tr!("studio-lights-track-take-tip"))
        .on_disabled_hover_text(tr!("photo-placed-most", most = placed::MAX));
    take.clicked().then_some(TrackAsk::TakeMine)
}

fn reveal_id() -> egui::Id {
    egui::Id::unique("vf_placed_reveal")
}

/// The row of the light `slot` comes into view at the next frame, once it is
/// drawn open.
fn reveal(ctx: &egui::Context, slot: u8) {
    ctx.data_mut(|d| d.insert_temp(reveal_id(), slot));
    ctx.request_repaint();
}

/// A light's row, edged when it is `open`; where it is.
fn card(ui: &mut egui::Ui, p: &Palette, open: bool, body: impl FnOnce(&mut egui::Ui)) -> Rect {
    let usual = if open {
        Stroke::new(1.0, p.ink.gamma_multiply(0.16))
    } else {
        Stroke::NONE
    };
    egui::Frame::new()
        .fill(p.raised.gamma_multiply(0.35))
        .stroke(widgets::border_stroke(p, usual))
        .corner_radius(ui.visuals().window_corner_radius)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        })
        .response
        .rect
}

/// A group of rows in a well (`widgets::recess`), under its title.
pub(crate) fn group(ui: &mut egui::Ui, p: &Palette, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    group_dyn(ui, p, title, &mut widgets::dyn_once(body));
}

fn group_dyn(ui: &mut egui::Ui, p: &Palette, title: &str, body: &mut dyn FnMut(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(widgets::recess(p, p.panel))
        .stroke(widgets::border_stroke(p, Stroke::NONE))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(title).font(super::bold(ui.ctx(), 11.5)).color(p.muted));
            body(ui);
        });
}

/// The lights left in other places of the world, which none of the rows is
/// for, and the way to take them away. Those of a track played far from where
/// it was made are told of, and stay.
fn elsewhere(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView) {
    let count = lights.elsewhere(&view.stage);
    let asked = egui::Id::unique("studio_lights_remove_elsewhere");
    // (a question asked about one's own is not one about the track's)
    if count == 0 || view.track.is_some() {
        ui.data_mut(|d| d.remove_temp::<bool>(asked));
    }
    if count == 0 {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr!("studio-lights-elsewhere", count = count))
                .size(11.0)
                .color(p.muted),
        );
        if view.track.is_some() {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::flat_button(ui, p, tr!("studio-lights-elsewhere-remove")).clicked() {
                ui.data_mut(|d| d.insert_temp(asked, true));
            }
        });
    });
    if !ui.data(|d| d.get_temp::<bool>(asked)).unwrap_or(false) {
        return;
    }
    let question = crate::ui::context::Question {
        id: "studio_lights_remove",
        title: &tr!("studio-lights-elsewhere-ask", count = count),
        text: tr!("studio-lights-elsewhere-text"),
        yes: tr!("studio-lights-elsewhere-remove"),
        no: tr!("common-cancel"),
        allow_ignore: false,
    };
    if let Some(yes) = crate::ui::context::ask(ui.ctx(), p, &question, &mut false) {
        ui.data_mut(|d| d.remove_temp::<bool>(asked));
        if yes {
            lights.remove_elsewhere(&view.stage);
        }
    }
}

/// The open light's settings, under its head, and what they ask for. `room`:
/// one more light can be kept on. `marks`: which of its two sides the light
/// change of the track sets.
#[allow(clippy::too_many_arguments)]
fn opened(
    ui: &mut egui::Ui,
    p: &Palette,
    light: &mut PlacedLight,
    view: &PlacedView,
    seen: &Seen,
    room: bool,
    marks: Option<[bool; 2]>,
    textures: &mut Textures,
) -> Option<Ask> {
    let mut ask = None;
    let margin = egui::Margin {
        left: 8,
        right: 8,
        top: 0,
        bottom: 8,
    };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        type_row(ui, p, light, view, seen);
        let track = view.track.is_some();
        // (the lights of a track shine with it)
        if !track {
            keep_row(ui, p, light, room);
        }
        group(ui, p, tr!("photo-section-light"), |ui| {
            ask = shine_rows(ui, p, light, marks, track, textures).map(Ask::Unset);
        });
        group(ui, p, tr!("photo-placed-position"), |ui| {
            ask = stays_row(ui, p, light, view).map(Ask::Stay).or(ask);
            place_rows(ui, p, light, seen);
            if place_buttons(ui, p, light, seen, track) {
                ask = Some(Ask::Remove);
            }
        });
    });
    ask
}

/// "Keep on": it shines when nothing of the page is open, in the Director's
/// films too, and is back after the next login. One of the Avatar Studio is seen there alone, where they
/// all shine: it is back there.
fn keep_row(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, room: bool) {
    let told = if light.stays == Stays::Studio {
        tr!("studio-lights-keep-hint-studio")
    } else {
        tr!("studio-lights-keep-anytime-hint")
    };
    ui.add_enabled_ui(room || light.keep, |ui| {
        level_switch(ui, p, tr!("studio-lights-keep"), told, &mut light.keep);
    })
    .response
    .on_disabled_hover_text(tr!("studio-lights-keep-most", most = placed::MAX_KEPT));
}

/// What it stays with: the place it is in, or our avatar; another choice made.
fn stays_row(ui: &mut egui::Ui, p: &Palette, light: &PlacedLight, view: &PlacedView) -> Option<Stays> {
    let own = view.stage.own();
    let (place, tip) = if own == Stays::Studio {
        (tr!("avatar-studio-title"), tr!("studio-lights-stays-studio-tip"))
    } else {
        (tr!("studio-lights-stays-place"), tr!("studio-lights-stays-place-tip"))
    };
    let mut chosen = None;
    level_row(ui, p, tr!("studio-lights-stays"), None, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // (right to left: the place first)
        for (stays, label, tip) in [
            (
                Stays::Avatar,
                tr!("studio-lights-stays-avatar"),
                tr!("studio-lights-stays-avatar-tip"),
            ),
            (own, place, tip),
        ] {
            let here = light.stays == stays;
            if chip(ui, p, label, None, here, true).on_hover_text(tip).clicked() && !here {
                chosen = Some(stays);
            }
        }
    });
    chosen
}

/// Bring it to the camera, or a cloud behind the subject, aim it, take it away
/// (true), out of the whole `track` for one of its own.
fn place_buttons(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, seen: &Seen, track: bool) -> bool {
    let buttons = |ui: &mut egui::Ui| {
        if light.kind == Kind::Bokeh {
            if widgets::flat_button(ui, p, tr!("photo-placed-behind"))
                .on_hover_text(tr!("photo-placed-behind-tip"))
                .clicked()
            {
                light.bring_behind(seen.subject, seen.eye);
            }
            return;
        }
        if widgets::flat_button(ui, p, tr!("photo-placed-to-camera"))
            .on_hover_text(tr!("studio-lights-to-camera-tip"))
            .clicked()
        {
            // (with the subject of now: around the one it had, a light
            // left somewhere else would stay there)
            light.aim_at(seen.subject);
            light.move_to_camera(seen.eye);
        }
        // (a bulb shines all round: there is nothing to aim)
        if light.kind.beams()
            && widgets::flat_button(ui, p, tr!("photo-placed-aim"))
                .on_hover_text(tr!("photo-placed-aim-tip"))
                .clicked()
        {
            light.aim_at(seen.subject);
        }
    };
    ui.horizontal(|ui| {
        // (the bin alone at the right: there is no undo, but in a track)
        let tip = if track {
            tr!("studio-lights-track-remove")
        } else {
            tr!("photo-placed-remove")
        };
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let remove = widgets::icon_button(ui, p, "trash-filled", tip, true);
            ui.with_layout(Layout::left_to_right(Align::Min).with_main_wrap(true), buttons);
            remove
        })
        .inner
    })
    .inner
}

/// How many lights there are (`count`), "Add light" where they can be edited,
/// and the way to the settings they share with the lights of the world: true
/// when it is taken.
fn header(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView, count: usize, edits: bool) -> bool {
    let mut settings = false;
    ui.horizontal(|ui| {
        let told = tr!("photo-placed-count", count = count, most = placed::MAX);
        ui.label(RichText::new(told).color(p.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // (at the Start of a track, a light added is on from there)
            let tip = match view.track.and_then(|t| t.change) {
                Some((1.., _)) => tr!("studio-lights-track-add-tip"),
                _ => tr!("studio-lights-add-tip"),
            };
            let (room, why) = if edits {
                (count < placed::MAX, tr!("photo-placed-most", most = placed::MAX).to_string())
            } else {
                (false, tr!("studio-lights-track-view").to_owned())
            };
            let add = ui
                .add_enabled_ui(room, |ui| widgets::flat_button(ui, p, tr!("photo-placed-add")))
                .inner
                .on_hover_text(tip)
                .on_disabled_hover_text(why);
            let side = add.rect.height();
            settings = widgets::icon_button_sized(ui, p, "settings-filled", tr!("studio-lights-settings"), true, side);
            if add.clicked()
                && let Some(slot) = lights.add(&view.stage, view.eye, view.subject)
            {
                reveal(ui.ctx(), slot);
            }
        });
    });
    settings
}

/// What it is, and under the types, over the whole row, that it casts no
/// shadow now: in the label's column, the types would cover the hint where
/// their names are long (Japanese). Of a cloud, that its points are small dots,
/// and what makes discs of them.
fn type_row(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, view: &PlacedView, seen: &Seen) {
    // (nothing is ray traced on the Avatar Studio's stage)
    let bulb = if view.studio() {
        tr!("avatar-studio-lights-bulb-tip")
    } else {
        tr!("photo-placed-bulb-tip")
    };
    const GAP: f32 = 4.0;
    let types = [
        (Kind::Bulb, tr!("photo-placed-bulb"), bulb),
        (Kind::Spot, tr!("photo-placed-spot"), tr!("photo-placed-spot-tip")),
        (Kind::Softbox, tr!("photo-placed-softbox"), tr!("photo-placed-softbox-tip")),
        (Kind::Bokeh, tr!("photo-placed-bokeh"), tr!("photo-placed-bokeh-tip")),
    ];
    let name = tr!("photo-placed-type");
    let body = egui::TextStyle::Body.resolve(ui.style());
    let name_w = ui.painter().layout_no_wrap(name.to_owned(), body, p.ink).size().x;
    let types_w: f32 = types.iter().map(|(_, label, _)| GAP + chip_width(ui, label, None)).sum();
    let mut choice = |ui: &mut egui::Ui, (kind, label, tip): (Kind, &str, &str)| {
        if chip(ui, p, label, None, light.kind == kind, true).on_hover_text(tip).clicked() {
            light.become_kind(kind, seen.eye);
        }
    };
    if name_w + types_w <= ui.available_width() {
        level_row(ui, p, name, None, |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            // (right to left: the bulb first, the cloud last)
            for one in types.into_iter().rev() {
                choice(ui, one);
            }
        });
    } else {
        // Larger text: laid out from the right they would run over their label,
        // then out of the panel. They go under it, on the lines they need.
        ui.label(RichText::new(name).color(p.ink));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::splat(GAP);
            for one in types {
                choice(ui, one);
            }
        });
    }
    if light.kind.beams() && !view.shadows {
        let off = if view.sun_shadows {
            tr!("studio-lights-no-projector-shadows")
        } else if view.photo {
            tr!("photo-placed-no-shadows")
        } else {
            tr!("avatar-studio-lights-no-shadows")
        };
        hint(ui, p, off);
    } else if light.kind == Kind::Softbox && !view.soft {
        hint(ui, p, tr!("studio-lights-softbox-plain"));
    } else if light.kind == Kind::Bokeh {
        match view.lens {
            Lens::Discs => {}
            Lens::Plain => hint(ui, p, tr!("photo-placed-cloud-plain")),
            Lens::Off => hint(ui, p, tr!("photo-placed-cloud-off")),
            Lens::Away => hint(ui, p, tr!("photo-placed-cloud-away")),
            Lens::CutOut => hint(ui, p, tr!("photo-placed-cloud-cut-out")),
        }
    }
}

/// A row of a side of the light that a light change can set (`said`: whether
/// it does): its label is marked then, and an x at the end of the row leaves
/// it as it was (true). The x has its room before too: no control moves at the
/// first touch.
fn said_row(ui: &mut egui::Ui, p: &Palette, label: &str, said: Option<Said>, control: impl FnOnce(&mut egui::Ui)) -> bool {
    let marked = said.is_some_and(|said| said.set);
    let named = Palette {
        ink: if marked { p.violet_light } else { p.ink },
        ..*p
    };
    let mut unset = false;
    level_row(ui, &named, label, None, |ui| {
        // (right to left)
        match said {
            Some(Said { set: true, x: true }) => {
                unset = widgets::icon_button_sized(ui, p, "x", tr!("studio-lights-track-unset"), true, UNSET);
            }
            Some(_) => {
                ui.allocate_exact_size(egui::Vec2::splat(UNSET), egui::Sense::hover());
            }
            None => {}
        }
        ui.with_layout(Layout::left_to_right(Align::Center), control);
    });
    unset
}

/// What a light change does with the side of a row.
#[derive(Debug, Clone, Copy)]
struct Said {
    /// It sets it.
    set: bool,
    /// The row has the x (the colour and the warmth are one side, with one).
    x: bool,
}

/// What the light is like, and the side a light change is to leave as it was.
/// `marks`: the sides it sets.
fn shine_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    light: &mut PlacedLight,
    marks: Option<[bool; 2]>,
    track: bool,
    textures: &mut Textures,
) -> Option<Side> {
    let said = |side: Side, x: bool| {
        marks.map(|marks| Said {
            set: marks[side as usize],
            x,
        })
    };
    let mut unset = None;
    let mut percent = light.strength() * 100.0;
    // (a cloud is only seen: it takes no light away)
    let darker = light.kind != Kind::Bokeh;
    let least = if darker { *placed::BRIGHTNESS.start() } else { 0.0 };
    let brightness = least * 100.0..=*placed::BRIGHTNESS.end() * 100.0;
    let mut changed = false;
    if said_row(ui, p, tr!("photo-placed-brightness"), said(Side::Strength, true), |ui| {
        let named = (tr!("photo-placed-brightness"), darker.then(|| tr!("photo-placed-brightness-tip")));
        // (under the slider, whose handle covers it)
        let mark = ui.painter().add(egui::Shape::Noop);
        let slider = slider_in(ui, p, named, &mut percent, brightness.clone(), ("%", 0));
        if darker {
            let zero = zero_mark(ui, p, &brightness, slider.rect);
            ui.painter().set(mark, zero);
        }
        changed = slider.changed();
    }) {
        unset = Some(Side::Strength);
    } else if changed {
        light.brightness = percent / 100.0;
    }
    // (what darkens takes every colour alike: its own waits)
    let colored = !light.darkens();
    if color_row(ui, p, "placed_light_color", &mut light.tint, colored, said(Side::Color, true)) {
        unset = Some(Side::Color);
    }
    warmth_row(ui, p, &mut light.tint, colored, said(Side::Color, false));
    if track {
        hint(ui, p, tr!("studio-lights-track-whole"));
    }
    if light.kind == Kind::Bokeh {
        cloud_rows(ui, p, &mut light.cloud);
        return unset;
    }
    slider(ui, p, tr!("photo-placed-reach"), &mut light.reach, placed::REACH, " m", 1);
    if light.kind == Kind::Softbox {
        slider(ui, p, tr!("photo-placed-size"), &mut light.size, placed::SIZE, " m", 1);
    }
    if light.kind.beams() {
        slider(ui, p, tr!("photo-placed-beam"), light.beam_mut(), placed::BEAM, "°", 0);
    }
    if light.kind == Kind::Spot {
        texture_rows(ui, p, light, textures);
    }
    unset
}

/// What a cloud of bokeh lights is like, under its brightness and its colour.
fn cloud_rows(ui: &mut egui::Ui, p: &Palette, cloud: &mut cloud::Cloud) {
    let mut percent = cloud.mix * 100.0;
    let (label, tip) = (tr!("photo-placed-cloud-mix"), tr!("photo-placed-cloud-mix-tip"));
    if slider_row(ui, p, (label, Some(tip)), &mut percent, 0.0..=100.0, ("%", 0)) {
        cloud.mix = percent / 100.0;
    }
    let mut count = f32::from(cloud.count);
    let counts = f32::from(*cloud::COUNT.start())..=f32::from(*cloud::COUNT.end());
    if slider(ui, p, tr!("photo-placed-cloud-count"), &mut count, counts, "", 0) {
        cloud.count = count.round() as u16;
    }
    slider(ui, p, tr!("photo-placed-cloud-spread"), &mut cloud.spread, cloud::SPREAD, " m", 1);
    let mut cm = cloud.point * 100.0;
    let sizes = *cloud::POINT.start() * 100.0..=*cloud::POINT.end() * 100.0;
    if slider(ui, p, tr!("photo-placed-cloud-point"), &mut cm, sizes, " cm", 1) {
        cloud.point = cm / 100.0;
    }
}

/// A light's colour, any one or a lamp's (`id`: the button's).
pub(super) fn color_rows(ui: &mut egui::Ui, p: &Palette, id: &str, tint: &mut Tint) {
    color_row(ui, p, id, tint, true, None);
    warmth_row(ui, p, tint, true, None);
}

/// Any colour, from a swatch; true when a light change is to leave it as it
/// was. It waits while the light has none (`colored`: one that darkens).
fn color_row(ui: &mut egui::Ui, p: &Palette, id: &str, tint: &mut Tint, colored: bool, said: Option<Said>) -> bool {
    said_row(ui, p, tr!("photo-placed-color"), said, |ui| {
        let [r, g, b] = placed::tint_srgb(*tint);
        let mut color = [r, g, b, 255];
        let swatch = ui.add_enabled_ui(colored, |ui| widgets::color_button(ui, p, id, &mut color, false));
        if swatch
            .inner
            .on_hover_text(tr!("photo-placed-color-tip"))
            .on_disabled_hover_text(tr!("photo-placed-shade-color-tip"))
            .changed()
        {
            *tint = Tint::Rgb([color[0], color[1], color[2]]);
        }
    })
}

/// The colour as a lamp's, from warm to cool, in a row of its own: beside the
/// swatch it passed for a slider of the colour chosen there. With such a
/// colour it has no value, and waits in the middle; moved, it takes its place.
/// It waits where it is while the light has none (`colored`: one that darkens).
fn warmth_row(ui: &mut egui::Ui, p: &Palette, tint: &mut Tint, colored: bool, said: Option<Said>) {
    let (mut kelvin, own) = match *tint {
        Tint::Kelvin(k) => (k, false),
        Tint::Rgb(_) => (placed::DAYLIGHT, true),
    };
    said_row(ui, p, tr!("photo-knob-warmth"), said, |ui| {
        slider_room(ui, p);
        let mut slider = egui::Slider::new(&mut kelvin, placed::KELVIN)
            .fixed_decimals(0)
            .clamping(egui::SliderClamping::Edits)
            .custom_parser(aurora_i18n::parse_number);
        slider = if own {
            slider.custom_formatter(|_, _| "–".to_owned())
        } else {
            slider.suffix(" K")
        };
        let moved = ui
            .add_enabled(colored, slider)
            .on_hover_text(tr!("studio-lights-warmth-tip"))
            .on_disabled_hover_text(tr!("photo-placed-shade-color-tip"));
        if moved.changed() {
            *tint = Tint::Kelvin(kelvin);
        }
    });
}

/// What a spot projects: a click on the swatch opens the picker.
fn texture_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, textures: &mut Textures) {
    let shown = textures.shown.filter(|_| light.texture.is_some());
    let asset = shown.map(|t| t.asset);
    let name = shown.map_or(tr!("photo-placed-texture-none"), |t| t.name.as_str());
    tall_level_row(ui, p, tr!("photo-placed-texture"), Some(name), SWATCH, |ui| {
        let wanted = &mut textures.pick.wanted;
        let swatch = crate::build::ui::texture_swatch(ui, p, textures.images, wanted, asset, "", SWATCH, false, true);
        if swatch.on_hover_text(tr!("studio-lights-texture-tip")).clicked() {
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

/// Where it stands around its subject, and where a beam points.
fn place_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, seen: &Seen) {
    let Orbit {
        mut around,
        mut height,
        mut distance,
    } = light.orbit(seen.eye);
    let mut moved = slider(ui, p, tr!("photo-placed-around"), &mut around, -180.0..=180.0, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-height"), &mut height, placed::HEIGHT, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-distance"), &mut distance, placed::DISTANCE, " m", 1);
    if moved {
        light.set_orbit(Orbit { around, height, distance }, seen.eye);
    }
    // (a bulb shines all round: it points nowhere)
    if light.kind.beams() {
        slider(ui, p, tr!("photo-placed-tilt"), &mut light.tilt, placed::ANGLE, "°", 0);
        slider(ui, p, tr!("photo-placed-turn"), &mut light.turn, placed::ANGLE, "°", 0);
    }
}

/// Shares the control's side of a row between a slider and its value: the
/// value's box as wide on every row, for the widest of them.
fn slider_room(ui: &mut egui::Ui, p: &Palette) {
    let widest = ["-180°", "20.0 m", "20.0 cm", "400%", "10000 K"].map(|v| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        ui.painter().layout_no_wrap(v.to_owned(), font, p.ink).size().x
    });
    let value_w = widest.into_iter().fold(0.0, f32::max) + 2.0 * ui.spacing().button_padding.x + 2.0;
    ui.spacing_mut().interact_size.x = value_w;
    ui.spacing_mut().slider_width = (ui.available_width() - value_w - ui.spacing().item_spacing.x).max(40.0);
}

/// A row with a slider and its value; true when it was moved. A value out of
/// `range` (a light aimed at another subject) shows as it is until then.
pub(super) fn slider(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    unit: &str,
    decimals: usize,
) -> bool {
    slider_row(ui, p, (label, None), value, range, (unit, decimals))
}

/// A `slider` whose tooltip says what it does, if its label does not.
fn slider_row(
    ui: &mut egui::Ui,
    p: &Palette,
    (label, tip): (&str, Option<&str>),
    value: &mut f32,
    range: RangeInclusive<f32>,
    (unit, decimals): (&str, usize),
) -> bool {
    let mut changed = false;
    level_row(ui, p, label, None, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            changed = slider_in(ui, p, (label, tip), value, range, (unit, decimals)).changed();
        });
    });
    changed
}

/// The slider of such a row and its value, in the room there is. `named`: its
/// row's label, which a screen reader says, and its tooltip.
fn slider_in(
    ui: &mut egui::Ui,
    p: &Palette,
    (label, tip): (&str, Option<&str>),
    value: &mut f32,
    range: RangeInclusive<f32>,
    (unit, decimals): (&str, usize),
) -> egui::Response {
    // (a hair under zero, as a new light may be around its subject, would
    // read "-0")
    let mut shown = if value.abs() < 0.5 * 0.1f32.powi(decimals as i32) {
        0.0
    } else {
        *value
    };
    slider_room(ui, p);
    let slider = egui::Slider::new(&mut shown, range)
        .fixed_decimals(decimals)
        .suffix(unit)
        .clamping(egui::SliderClamping::Edits)
        .custom_parser(aurora_i18n::parse_number);
    let mut moved = ui.add(slider);
    if let Some(tip) = tip {
        // (a slider without a name takes its tooltip's words for one)
        moved = moved.accessible_name(label).on_hover_text(tip);
    }
    if moved.changed() {
        *value = shown;
    }
    moved
}

/// Where `value` stands on a slider of `range` whose handle goes along `rail`.
fn rail_place(range: &RangeInclusive<f32>, value: f32, rail: egui::Rangef) -> f32 {
    egui::remap(value, range.clone(), rail.min..=rail.max)
}

/// The mark at 0 of a slider of `range` drawn from the left of `rect`, its
/// value beside it: above and under the rail, where a light starts to darken.
fn zero_mark(ui: &egui::Ui, p: &Palette, range: &RangeInclusive<f32>, rect: Rect) -> egui::Shape {
    // (egui's Slider::desired_size and SliderGeometry::position_range)
    let high = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
    let aspect = match ui.visuals().handle_shape {
        egui::style::HandleShape::Circle => 1.0,
        egui::style::HandleShape::Rect { aspect_ratio } => aspect_ratio,
    };
    let handle = high / 2.5;
    let rail = egui::Rangef::new(rect.left(), rect.left() + ui.spacing().slider_width).shrink(handle * aspect);
    let x = rail_place(range, 0.0, rail);
    let y = rect.center().y;
    egui::Shape::line_segment([egui::pos2(x, y - handle), egui::pos2(x, y + handle)], Stroke::new(1.5, p.muted))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The photo mode in the world, our avatar at the subject, facing east.
    const VIEW: PlacedView = PlacedView {
        stage: Stage {
            origin: (256_000, 256_000),
            avatar: (Vec3::new(128.0, 128.0, 24.0), glam::Quat::IDENTITY),
            podium: None,
            near: Vec3::new(124.0, 128.0, 25.0),
            range: 128.0,
        },
        eye: Vec3::new(124.0, 128.0, 25.0),
        subject: Vec3::new(128.0, 128.0, 25.0),
        locked: false,
        shadows: true,
        sun_shadows: true,
        soft: true,
        world_out: false,
        photo: true,
        lens: Lens::Discs,
        track: None,
    };
    const FLOOR: Vec3 = Vec3::new(128.0, 128.0, 23.0);
    /// The Avatar Studio's window.
    const STAGE: PlacedView = PlacedView {
        stage: Stage {
            podium: Some((FLOOR, 0.0)),
            near: FLOOR,
            range: f32::INFINITY,
            ..VIEW.stage
        },
        eye: Vec3::new(132.0, 128.0, 24.2),
        subject: Vec3::new(128.0, 128.0, 24.6),
        photo: false,
        ..VIEW
    };
    /// The window in the world, without the photo mode.
    const WORLD: PlacedView = PlacedView { photo: false, ..VIEW };

    /// A new light at the camera of `view`.
    fn add(lights: &mut PlacedLights, view: &PlacedView) -> Option<u8> {
        lights.add(&view.stage, view.eye, view.subject)
    }

    /// The camera as a light of the world measures it.
    fn eye() -> [f64; 3] {
        VIEW.stage.space(Stays::Place).unwrap().store(VIEW.eye)
    }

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
            add(&mut lights, &VIEW);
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

    /// A gobo of the viewer goes to the light by its name, at once, and is
    /// found by its own name or its maker's.
    #[test]
    fn a_gobo_is_chosen_in_its_tab_and_cancel_gives_the_old_texture_back() {
        use crate::snapshot::gobos::Gobo;
        let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
        let (mut world, mut lights) = studio();
        let mut pick = TexturePick::default();
        let images = HashMap::new();
        pick.open(&lights.lights[0], None);
        macro_rules! draw {
            () => {
                |ctx, p| pick.show(ctx, p, &mut world, &images, &mut lights, true)
            };
        }
        ui.settle(draw!());
        assert!(ui.has(tr!("gobo-window")), "a light without a texture: the gobos show first");
        assert_eq!(lights.lights[0].texture, None, "opening changes nothing");
        ui.click(tr!("gobo-window"), draw!());
        assert_eq!(lights.lights[0].texture, Some(LightTexture::Gobo(Gobo::Window)));
        assert!(lights.lights[1].texture.is_none(), "the other light is left alone");
        ui.click(tr!("gobo-sharp-circle"), draw!());
        assert_eq!(lights.lights[0].texture, Some(LightTexture::Gobo(Gobo::SharpCircle)));
        assert!(pick.is_open());
        // another tab, then back
        ui.click(tr!("picker-inventory-tab"), draw!());
        ui.settle(draw!());
        assert!(ui.has("Blinds") && ui.has("Blinds, a copy") && !ui.has(tr!("gobo-soft-circle")));
        ui.click("Blinds", draw!());
        assert_eq!(lights.lights[0].texture, Some(LightTexture::Item(ITEM)));
        ui.click(tr!("picker-gobos-tab"), draw!());
        ui.settle(draw!());
        // ("Blinds" is still named beside the preview)
        assert!(!ui.has("Blinds, a copy") && ui.has(tr!("gobo-soft-circle")));
        ui.click(tr!("common-cancel"), draw!());
        assert_eq!(lights.lights[0].texture, None);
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
        let changes: [(&str, bool, Change); 7] = [
            ("still shown", true, |_| ()),
            ("another light", false, |l| l.selected = Some(1)),
            ("its row closed", false, |l| l.selected = None),
            ("a bulb now", false, |l| l.lights[0].kind = Kind::Bulb),
            ("a softbox now", false, |l| l.lights[0].kind = Kind::Softbox),
            ("removed", false, |l| l.remove(0)),
            ("a preset's lights", false, |l| assert_eq!(l.give(&VIEW.stage, Vec::new()), 0)),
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

    /// The page in a panel 360 points wide, kept from a frame to the next.
    struct Page {
        ctx: egui::Context,
        p: Palette,
        lights: PlacedLights,
        pick: TexturePick,
        /// The height it scrolls in.
        room: f32,
        /// How wide the page came out, and the part of it in sight.
        width: f32,
        sight: egui::Rect,
        /// The texts it shows whole, in the order they are drawn.
        texts: Vec<(String, egui::Rect)>,
        /// It asked for the settings of the lights, in any frame.
        settings: bool,
        /// What it asked of the track, frame after frame.
        track: Vec<TrackAsk>,
    }

    impl Page {
        fn new(lights: PlacedLights, text: f32) -> Self {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, text);
            Self {
                ctx,
                p: theme.palette(),
                lights,
                pick: TexturePick::default(),
                room: 2000.0,
                width: 0.0,
                sight: egui::Rect::NOTHING,
                texts: Vec::new(),
                settings: false,
                track: Vec::new(),
            }
        }

        fn frame(&mut self, view: &PlacedView, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 2000.0))),
                events,
                ..Default::default()
            };
            let shown = ShownTexture {
                asset: ASSET,
                name: "Blinds".into(),
            };
            let Self {
                ctx,
                p,
                lights,
                pick,
                room,
                width,
                sight,
                texts,
                settings,
                track,
            } = self;
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                ui.set_width(360.0);
                let mut textures = Textures {
                    shown: Some(&shown),
                    images: &HashMap::new(),
                    pick: &mut *pick,
                };
                let area = crate::ui::scroll_area::ScrollArea::vertical().max_height(*room);
                let out = area.show(ui, |ui| {
                    let asked = section(ui, p, lights, view, &mut textures);
                    *settings |= asked.settings;
                    track.extend(asked.track);
                    ui.min_rect().width()
                });
                (*width, *sight) = (out.inner, out.inner_rect);
            }));
            texts.clear();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape
                    && !text.galley.elided
                {
                    let place = egui::Rect::from_min_size(text.pos, text.galley.size());
                    texts.push((text.galley.text().to_owned(), place));
                }
            }
        }

        fn settle(&mut self) {
            for _ in 0..40 {
                self.frame(&VIEW, Vec::new());
            }
        }

        fn at(&self, id: egui::Id) -> egui::Rect {
            self.ctx.read_response(id).expect("drawn").rect
        }

        fn has(&self, text: &str) -> bool {
            self.texts.iter().any(|(shown, _)| shown == text)
        }

        /// Where the first text is for which `is` holds.
        fn text(&self, is: impl Fn(&str) -> bool) -> egui::Rect {
            self.texts.iter().find(|(shown, _)| is(shown)).expect("drawn").1
        }

        /// How wide `text` is, at most, in any language: these tests have no
        /// Japanese font, whose letters are as wide as they are high.
        fn width_of(&self, text: &str, font: &egui::FontId) -> f32 {
            let letter = |c: char| {
                if c.is_ascii() {
                    self.ctx.fonts_mut(|f| f.glyph_width(font, c))
                } else {
                    font.size
                }
            };
            text.chars().map(letter).sum()
        }

        /// The open light's choice of type named `text`: after its row's
        /// label, as a head may say the same before.
        fn type_at(&self, text: &str) -> egui::Rect {
            let mut row = self.texts.iter().skip_while(|(shown, _)| shown != tr!("photo-placed-type"));
            row.find(|(shown, _)| shown == text).expect("drawn").1
        }

        fn press(&mut self, id: egui::Id) {
            self.frame(&VIEW, Vec::new());
            self.frame(&VIEW, Vec::new());
            self.press_at(self.at(id).center());
        }

        fn key(&mut self, view: &PlacedView, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(
                    view,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }

        /// The slider of the row named `label` drawn to one of its ends.
        fn pull(&mut self, view: &PlacedView, label: &str, right: bool) {
            twice(self, view);
            let row = self.text(|t| t == label);
            let at = egui::pos2(self.sight.left() + 190.0, row.center().y);
            let end = egui::pos2(if right { 10_000.0 } else { -10_000.0 }, at.y);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(view, vec![egui::Event::PointerMoved(at)]);
            self.frame(view, vec![button(at, true)]);
            self.frame(view, vec![egui::Event::PointerMoved(end)]);
            self.frame(view, vec![button(end, false)]);
            self.frame(view, Vec::new());
        }

        fn press_at(&mut self, pos: egui::Pos2) {
            self.press_in(&VIEW, pos);
        }

        fn press_in(&mut self, view: &PlacedView, pos: egui::Pos2) {
            self.frame(view, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                let modifiers = egui::Modifiers::NONE;
                self.frame(
                    view,
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    }],
                );
            }
            self.frame(view, Vec::new());
        }
    }

    /// Three lights, the second a spot, the third one open.
    fn three() -> Page {
        let mut lights = PlacedLights::default();
        for _ in 0..3 {
            add(&mut lights, &VIEW);
        }
        lights.lights[1].kind = Kind::Spot;
        Page::new(lights, 1.0)
    }

    /// The window on the Director's track, the second change selected.
    const CHANGE: OnTrack = OnTrack {
        change: Some((2, 5.0)),
        marks: Marks::NONE,
        lights: 3,
        lacking: 0,
        full: false,
        steps: 0,
    };

    fn on(track: OnTrack) -> PlacedView {
        PlacedView {
            track: Some(track),
            ..WORLD
        }
    }

    fn twice(page: &mut Page, view: &PlacedView) {
        page.frame(view, Vec::new());
        page.frame(view, Vec::new());
    }

    /// The lights of a track shine with it, and with it alone.
    #[test]
    fn a_track_shows_neither_keep_on_nor_only() {
        let mut page = three();
        twice(&mut page, &VIEW);
        assert!(page.has(tr!("studio-lights-keep")) && page.has(tr!("photo-placed-only")));
        assert!(!page.has(tr!("studio-lights-track-whole")));
        for change in [0, 2] {
            let view = on(OnTrack {
                change: Some((change, 5.0)),
                ..CHANGE
            });
            twice(&mut page, &view);
            assert!(!page.has(tr!("studio-lights-keep")) && !page.has(tr!("photo-placed-only")));
            assert!(page.has(tr!("studio-lights-track-whole")) && page.has(tr!("photo-placed-reach")));
            // which change it is, at the top
            let title = crate::ui::director_lights::title(change, 5.0);
            let head = page.text(|t| t == title);
            assert!(head.bottom() < page.text(|t| t == tr!("photo-placed-add")).top(), "{change}");
        }
    }

    /// Only looked at, the track's lights are closed rows that no press moves,
    /// and the page offers a change to set them in.
    #[test]
    fn without_a_change_nothing_can_be_moved() {
        let mut page = three();
        let view = on(OnTrack { change: None, ..CHANGE });
        twice(&mut page, &view);
        assert!(page.has(tr!("studio-lights-track-view")) && page.has(&tr!("photo-placed-number", number = 3)));
        assert!(!page.has(tr!("photo-placed-brightness")), "the row of the third is closed");
        let before = page.lights.clone();
        for id in [head::eye_id(0), head::head_id(1)] {
            let at = page.at(id).center();
            page.press_in(&view, at);
        }
        let add = page.text(|t| t == tr!("photo-placed-add")).center();
        page.press_in(&view, add);
        assert_eq!(page.lights, before);
        assert!(page.track.is_empty());
        let change = page.text(|t| t == tr!("director-light-change")).center();
        page.press_in(&view, change);
        assert_eq!(page.track, [TrackAsk::AddChange]);
        // as many changes as there can be: no other
        page.track.clear();
        page.press_in(
            &on(OnTrack {
                change: None,
                full: true,
                ..CHANGE
            }),
            change,
        );
        assert!(page.track.is_empty());
    }

    /// A side the change sets has a mark and an x beside it, from the first
    /// touch on: the x asks for it to be left as it was.
    #[test]
    fn the_mark_and_its_x_come_with_the_first_touch() {
        use crate::director::Director;
        use crate::director::lights::desk::{clear_away, lay};
        let own = three().lights;
        let mut d = Director::default();
        for x in [0.0, 5.0] {
            d.add_key(crate::camera::track::Pose::from_view(Vec3::X * x, Vec3::X, Vec3::Z, 1.0));
        }
        assert_eq!(d.add_light_change(&own.lights), Some(1));
        let mut page = Page::new(PlacedLights::default(), 1.0);
        let mut open = Some(0);
        // a press on the page as the app shows it: the lights laid there, then
        // what was done to them written in the track
        let mut press = |page: &mut Page, d: &mut Director, at: Option<egui::Pos2>| {
            let view = on(OnTrack {
                change: Some((1, 3.0)),
                marks: d.track.lights.marks(1),
                ..CHANGE
            });
            let laid = lay(d, open, &mut page.lights);
            match at {
                Some(at) => page.press_in(&view, at),
                None => twice(page, &view),
            }
            clear_away(laid, d, &mut open, &mut page.lights);
        };
        press(&mut page, &mut d, None);
        let marks = |d: &Director| [Side::Strength, Side::Color].map(|side| d.track.lights.marks(1).get(0, side));
        // (the x stands at the end of the rows of the well)
        let x_of = |page: &Page, label: &str| {
            let row = page.text(|t| t == label);
            egui::pos2(page.sight.right() - 25.0, row.center().y)
        };
        let (brightness, color) = (tr!("photo-placed-brightness"), tr!("photo-placed-color"));
        // nothing to leave yet: no x there
        for label in [brightness, color] {
            let at = x_of(&page, label);
            press(&mut page, &mut d, Some(at));
        }
        assert!(page.track.is_empty());
        assert_eq!(marks(&d), [false, false], "drawn or missed, it sets nothing");
        // the slider of the brightness, then its x
        let row = page.text(|t| t == brightness);
        let slider = egui::pos2(page.sight.left() + 190.0, row.center().y);
        press(&mut page, &mut d, Some(slider));
        assert_eq!(marks(&d), [true, false]);
        press(&mut page, &mut d, None);
        assert_eq!(x_of(&page, brightness).y, row.center().y, "no row moved");
        let at = x_of(&page, color);
        press(&mut page, &mut d, Some(at));
        assert!(page.track.is_empty(), "the colour is not set");
        let at = x_of(&page, brightness);
        press(&mut page, &mut d, Some(at));
        assert_eq!(page.track, [TrackAsk::Unset(0, Side::Strength)]);
    }

    /// A slider held as the page goes on to other lights (another light change,
    /// the user's own) moves none of these: the hand was on the ones before. Nor
    /// the same ones as something is undone, which would not last.
    #[test]
    fn a_slider_held_lets_go_as_the_lights_change() {
        let to = |change| on(OnTrack { change, ..CHANGE });
        for next in [to(Some((3, 7.0))), WORLD, on(OnTrack { steps: 1, ..CHANGE })] {
            let mut page = three();
            page.lights.selected = Some(0);
            let first = to(CHANGE.change);
            twice(&mut page, &first);
            let row = page.text(|t| t == tr!("photo-placed-brightness"));
            let at = egui::pos2(page.sight.left() + 190.0, row.center().y);
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            };
            page.frame(&first, vec![egui::Event::PointerMoved(at)]);
            page.frame(&first, vec![press]);
            page.frame(&first, vec![egui::Event::PointerMoved(at + egui::vec2(10.0, 0.0))]);
            let before = page.lights.clone();
            page.frame(&first, vec![egui::Event::PointerMoved(at + egui::vec2(20.0, 0.0))]);
            assert_ne!(page.lights, before, "it is held");
            let before = page.lights.clone();
            for by in [30.0, 40.0] {
                page.frame(&next, vec![egui::Event::PointerMoved(at + egui::vec2(by, 0.0))]);
            }
            assert_eq!(page.lights, before);
        }
    }

    /// At the Start everything is what the lights are: no mark.
    #[test]
    fn the_start_has_no_x() {
        let mut page = three();
        page.lights.selected = Some(0);
        let start = on(OnTrack {
            change: Some((0, 0.0)),
            ..CHANGE
        });
        twice(&mut page, &start);
        let row = page.text(|t| t == tr!("photo-placed-brightness"));
        for x in [15.0, 25.0, 35.0] {
            page.press_in(&start, egui::pos2(page.sight.right() - x, row.center().y));
        }
        assert!(page.track.is_empty());
    }

    /// What a new Start had no room for is told beside "Take mine".
    #[test]
    fn ten_lights_around_say_that_two_are_not_in_the_track() {
        let mut page = three();
        let told = tr!("studio-lights-track-lacking", count = 2);
        let view = |lights, lacking| on(OnTrack { lights, lacking, ..CHANGE });
        twice(&mut page, &view(3, 0));
        assert!(!page.has(&told) && !page.has(tr!("studio-lights-track-take")));
        for (lights, asked) in [(placed::MAX, vec![]), (6, vec![TrackAsk::TakeMine])] {
            twice(&mut page, &view(lights, 2));
            assert!(page.has(&told));
            assert!(page.has(&tr!("photo-placed-count", count = lights, most = placed::MAX)));
            let take = page.text(|t| t == tr!("studio-lights-track-take")).center();
            page.press_in(&view(lights, 2), take);
            assert_eq!(page.track, asked, "{lights} in the track");
        }
        // nor is there room for a new one, though three alone are around
        let before = page.lights.lights.len();
        for (lights, more) in [(placed::MAX, 0), (3, 1)] {
            twice(&mut page, &view(lights, 0));
            let add = page.text(|t| t == tr!("photo-placed-add")).center();
            page.press_in(&view(lights, 0), add);
            assert_eq!(page.lights.lights.len(), before + more);
        }
    }

    /// Played far from where it was made, a track says where its lights are,
    /// and none of them is taken away from there.
    #[test]
    fn a_track_far_away_tells_of_its_lights_and_removes_none() {
        let mut page = three();
        let mut far = on(CHANGE);
        far.stage.near.z += 1000.0;
        twice(&mut page, &far);
        assert!(page.has(&tr!("studio-lights-elsewhere", count = 3)));
        assert!(!page.has(tr!("studio-lights-elsewhere-remove")) && !page.has(tr!("studio-lights-track-empty")));
        page.lights.lights.clear();
        twice(&mut page, &on(OnTrack { lights: 0, ..CHANGE }));
        assert!(page.has(tr!("studio-lights-track-empty")));
    }

    /// The question whether to remove one's own lights elsewhere goes with them:
    /// a yes given once the window has the track's would take those away.
    #[test]
    fn a_question_about_ones_own_lights_is_not_put_to_the_track() {
        let mut page = three();
        let mut own = WORLD;
        own.stage.near.z += 1000.0;
        twice(&mut page, &own);
        let pos = page.text(|t| t == tr!("studio-lights-elsewhere-remove")).center();
        page.press_in(&own, pos);
        page.frame(&own, Vec::new());
        assert!(page.has(tr!("studio-lights-elsewhere-text")));
        let mut track = on(CHANGE);
        track.stage.near.z += 1000.0;
        twice(&mut page, &track);
        assert!(!page.has(tr!("studio-lights-elsewhere-text")));
        page.key(&track, egui::Key::Enter);
        twice(&mut page, &own);
        assert!(!page.has(tr!("studio-lights-elsewhere-text")), "nor does it come back");
        assert_eq!(page.lights.lights.len(), 3);
    }

    #[test]
    fn a_click_opens_a_light_and_closes_the_other() {
        let mut page = three();
        page.press(head::head_id(0));
        assert_eq!(page.lights.selected, Some(0));
        page.press(head::head_id(0));
        assert_eq!(page.lights.selected, None);
    }

    #[test]
    fn the_eye_switches_its_light_and_opens_nothing() {
        let mut page = three();
        page.press(head::eye_id(1));
        assert!(!page.lights.lights[1].on);
        assert_eq!(page.lights.selected, Some(2));
    }

    #[test]
    fn a_press_leaves_the_keyboard_to_the_viewfinder() {
        for id in [head::head_id(0), head::eye_id(1)] {
            let mut page = three();
            page.press(id);
            assert_eq!(page.ctx.memory(|m| m.focused()), None);
        }
    }

    /// "Only studio lights" is there with no light placed too (the lamps of
    /// the place out, the sun and the sky alone), and does nothing while
    /// RLVa holds the scene's light.
    #[test]
    fn the_worlds_lights_switch_needs_no_light_and_obeys_rlva() {
        const LOCKED: PlacedView = PlacedView { locked: true, ..VIEW };
        let mut page = Page::new(PlacedLights::default(), 1.0);
        for count in 0..2 {
            page.settle();
            let row = page.text(|t| t == tr!("photo-placed-only"));
            let switch = egui::pos2(page.sight.right() - 24.0, row.center().y);
            page.press_in(&LOCKED, switch);
            assert!(!page.lights.only, "{count} lights, held by RLVa");
            page.press_in(&VIEW, switch);
            assert!(page.lights.only, "{count} lights");
            assert_eq!(page.ctx.memory(|m| m.focused()), None, "the keys stay the viewfinder's");
            page.press_in(&VIEW, switch);
            assert!(!page.lights.only, "{count} lights, off again");
            add(&mut page.lights, &VIEW);
        }
    }

    /// A bulb shines all round: it has nothing to aim, and still goes to the
    /// camera.
    #[test]
    fn only_a_beam_is_aimed() {
        for kind in [Kind::Bulb, Kind::Spot, Kind::Softbox, Kind::Bokeh] {
            let mut page = three();
            page.lights.current().expect("the third").kind = kind;
            page.frame(&VIEW, Vec::new());
            page.frame(&VIEW, Vec::new());
            assert_eq!(page.has(tr!("photo-placed-to-camera")), kind != Kind::Bokeh, "{kind:?}");
            assert_eq!(page.has(tr!("photo-placed-behind")), kind == Kind::Bokeh, "{kind:?}");
            assert_eq!(page.has(tr!("photo-placed-aim")), kind.beams(), "{kind:?}");
        }
    }

    /// The warmth has its name and its value, but for a colour of one's own:
    /// it has none then, and takes the colour's place once it is moved.
    #[test]
    fn the_warmth_has_a_row_and_gives_way_to_a_chosen_colour() {
        let mut page = three();
        let tint = |page: &mut Page| page.lights.current().expect("the third").tint;
        page.lights.current().expect("the third").tint = Tint::Kelvin(3200.0);
        page.frame(&VIEW, Vec::new());
        page.frame(&VIEW, Vec::new());
        // (the value and its unit are drawn one after the other)
        let told = page.has(tr!("photo-knob-warmth")) && page.has("3200") && page.has(" K");
        assert!(told, "{:?}", page.texts);
        let own = Tint::Rgb([150, 60, 255]);
        page.lights.current().expect("the third").tint = own;
        page.frame(&VIEW, Vec::new());
        page.frame(&VIEW, Vec::new());
        assert!(!page.has(" K") && page.has(tr!("photo-knob-warmth")), "{:?}", page.texts);
        assert_eq!(tint(&mut page), own, "drawn, it changes nothing");
        // (on the slider, at the left of the value: towards the cool)
        let value = page.text(|t| t == "–");
        page.press_at(egui::pos2(value.left() - 60.0, value.center().y));
        let moved = tint(&mut page);
        assert!(matches!(moved, Tint::Kelvin(k) if k > placed::DAYLIGHT), "{moved:?}");
    }

    /// The cog beside "Add light" asks for the settings of the lights, with
    /// a light or without, and adds none.
    #[test]
    fn the_cog_asks_for_the_light_settings() {
        for lights in [PlacedLights::default(), three().lights] {
            let mut page = Page::new(lights, 1.0);
            page.frame(&VIEW, Vec::new());
            page.frame(&VIEW, Vec::new());
            let before = page.lights.clone();
            assert!(!page.settings);
            // (from outside "Add light", whose button is wider than its text,
            // to its left)
            let add = page.text(|t| t == tr!("photo-placed-add"));
            let count = page.text(|t| t == tr!("photo-placed-count", count = before.lights.len(), most = placed::MAX));
            let mut x = add.left() - 20.0;
            while !page.settings && x > count.right() {
                page.press_at(egui::pos2(x, add.center().y));
                x -= 4.0;
            }
            assert!(page.settings);
            assert_eq!(page.lights, before);
        }
    }

    /// Below zero for what lights the subject; a cloud is only seen, and what
    /// its lamp was set to waits for it.
    #[test]
    fn the_brightness_goes_below_zero_but_not_a_clouds() {
        for (kind, least) in [(Kind::Bulb, -1.0), (Kind::Spot, -1.0), (Kind::Softbox, -1.0), (Kind::Bokeh, 0.0)] {
            let mut page = three();
            page.lights.current().expect("the third").kind = kind;
            for (right, end) in [(false, least), (true, 4.0)] {
                page.pull(&VIEW, tr!("photo-placed-brightness"), right);
                assert_eq!(page.lights.current().expect("the third").brightness, end, "{kind:?}");
            }
        }
        let mut page = three();
        let light = page.lights.current().expect("the third");
        (light.kind, light.brightness) = (Kind::Bokeh, -0.5);
        twice(&mut page, &VIEW);
        assert!(!page.has("-50") && page.has("0"), "{:?}", page.texts);
        assert_eq!(page.lights.current().expect("the third").brightness, -0.5);
        page.lights.current().expect("the third").kind = Kind::Bulb;
        twice(&mut page, &VIEW);
        assert!(page.has("-50"), "{:?}", page.texts);
    }

    /// What darkens takes every colour alike: its own waits, out of reach, for
    /// the light to be above zero again.
    #[test]
    fn the_colour_waits_while_a_light_darkens() {
        for (brightness, moves) in [(-0.5, false), (0.5, true)] {
            let mut page = three();
            page.lights.current().expect("the third").brightness = brightness;
            twice(&mut page, &VIEW);
            let before = page.texts.len();
            let row = page.text(|t| t == tr!("photo-placed-color"));
            page.press_at(egui::pos2(page.sight.left() + 160.0, row.center().y));
            page.frame(&VIEW, Vec::new());
            assert_eq!(page.texts.len() > before, moves, "its picker opens, at {brightness}");
            let mut page = three();
            page.lights.current().expect("the third").brightness = brightness;
            page.pull(&VIEW, tr!("photo-knob-warmth"), true);
            let tint = page.lights.current().expect("the third").tint;
            let hottest = Tint::Kelvin(*placed::KELVIN.end());
            assert_eq!(tint == hottest, moves, "{tint:?} at {brightness}");
            assert!(moves || tint == Tint::default());
        }
        // a light change can still leave the colour as it was
        let mut page = three();
        page.lights.current().expect("the third").brightness = -0.5;
        let view = on(OnTrack {
            marks: Marks::ALL,
            ..CHANGE
        });
        twice(&mut page, &view);
        let row = page.text(|t| t == tr!("photo-placed-color"));
        page.press_in(&view, egui::pos2(page.sight.right() - 25.0, row.center().y));
        assert_eq!(page.track, [TrackAsk::Unset(2, Side::Color)]);
    }

    /// A screen reader names a slider by its row, not by what its tooltip says.
    #[test]
    fn the_brightness_is_named_by_its_row() {
        let page = three();
        page.ctx.enable_accesskit();
        let mut lights = page.lights.clone();
        let mut names = Vec::new();
        for _ in 0..2 {
            let output = page.ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(360.0);
                let light = lights.current().expect("the third");
                let mut textures = Textures {
                    shown: None,
                    images: &HashMap::new(),
                    pick: &mut TexturePick::default(),
                };
                shine_rows(ui, &page.p, light, None, false, &mut textures);
            });
            let output = crate::ui::login::test_output(output);
            let update = output.platform_output.accesskit_update.expect("asked for");
            names = update
                .nodes
                .iter()
                .filter(|(_, node)| node.role() == egui::accesskit::Role::Slider)
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
        }
        assert!(names.iter().any(|n| n == tr!("photo-placed-brightness")), "{names:?}");
        assert!(!names.iter().any(|n| n == tr!("photo-placed-brightness-tip")), "{names:?}");
    }

    #[test]
    fn the_mark_stands_at_zero() {
        let rail = egui::Rangef::new(10.0, 110.0);
        for (value, at) in [(-100.0, 10.0), (0.0, 30.0), (400.0, 110.0)] {
            assert_eq!(rail_place(&(-100.0..=400.0), value, rail), at);
        }
    }

    /// A light a hair to the left of its subject reads 0°, and stays there.
    #[test]
    fn no_slider_reads_minus_zero() {
        let mut page = three();
        let orbit = Orbit {
            around: -0.01,
            height: -0.01,
            distance: 3.0,
        };
        page.lights.current().expect("the third").set_orbit(orbit, eye());
        let before = page.lights.clone();
        page.frame(&VIEW, Vec::new());
        page.frame(&VIEW, Vec::new());
        assert!(!page.has("-0") && page.has("0"), "{:?}", page.texts);
        assert_eq!(page.lights, before);
    }

    /// The bin is at the right edge, away from "Aim at subject": a light
    /// removed by a slip does not come back.
    #[test]
    fn the_bin_stands_alone_at_the_right() {
        for text in [1.0, 1.5] {
            let mut page = Page::new(three().lights, text);
            page.frame(&VIEW, Vec::new());
            page.frame(&VIEW, Vec::new());
            // (from the bottom: the buttons are the last row, and nothing
            // else is pressed on the way, such as the colour, whose picker
            // would cover them)
            let head = page.at(head::head_id(2));
            let mut y = page.sight.bottom();
            while page.lights.lights.len() == 3 && y > head.bottom() {
                let before = page.lights.clone();
                page.press_at(egui::pos2(head.right() - 26.0, y));
                assert!(
                    page.lights == before || page.lights.lights.len() == 2,
                    "text {text}: something else at {y}"
                );
                y -= 4.0;
            }
            assert_eq!(page.lights.lights.len(), 2, "text {text}");
        }
    }

    /// Every light there can be, each type in turn, the last one open and the
    /// others closed, with larger text, in each language: what fits follows
    /// the length of its words. The language belongs to the whole process,
    /// so this test runs again, alone, in one of its own.
    #[test]
    fn every_row_fits_in_the_panel() {
        const ALONE: &str = "AURORA_TEST_PLACED_LIGHTS_LANGUAGES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::every_row_fits_in_the_panel");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        for language in ["en", "fr", "ja"] {
            aurora_i18n::select(language, None);
            assert_eq!(aurora_i18n::language(), language);
            every_row_fits_in_the_current_language();
        }
    }

    fn every_row_fits_in_the_current_language() {
        let language = aurora_i18n::language();
        for text in [1.0, 1.5, 2.0] {
            for kind in [Kind::Bulb, Kind::Spot, Kind::Softbox, Kind::Bokeh] {
                let mut lights = PlacedLights::default();
                for _ in 0..placed::MAX {
                    add(&mut lights, &VIEW).expect("room");
                }
                for l in &mut lights.lights {
                    l.kind = kind;
                    l.texture = Some(LightTexture::Item(ITEM));
                    (l.tilt, l.turn, l.roll) = (-90.0, -90.0, -180.0);
                }
                let mut page = Page::new(lights, text);
                // (a track's page too, its rows with their marks)
                for change in [None, Some((0, 0.0)), Some((199, 3599.9))] {
                    let track = OnTrack {
                        change,
                        marks: Marks::ALL,
                        lacking: 64,
                        ..CHANGE
                    };
                    twice(&mut page, &on(track));
                    assert!(page.width <= 360.5, "{language}, {kind:?}, text {text}, {change:?}: {}", page.width);
                }
                page.frame(&VIEW, Vec::new());
                page.frame(&VIEW, Vec::new());
                assert!(page.width <= 360.5, "{language}, {kind:?}, text {text}: {}", page.width);
                // the types are beside their label, or under it
                let label = page.type_at(tr!("photo-placed-type"));
                for one in [
                    tr!("photo-placed-bulb"),
                    tr!("photo-placed-spot"),
                    tr!("photo-placed-softbox"),
                    tr!("photo-placed-bokeh"),
                ] {
                    let at = page.type_at(one);
                    let clear = at.left() - 8.0 >= label.right() || at.top() >= label.bottom();
                    assert!(clear, "{language}, text {text}: {one} at {at:?}, the label at {label:?}");
                    assert!(at.left() >= 8.0 && at.right() <= 352.0, "{language}, text {text}: {one} at {at:?}");
                }
            }
        }
    }

    /// The longest name of a type shows in a closed row, beside the longest
    /// summary: a head without the room for it leaves the type out.
    #[test]
    fn a_closed_row_has_room_for_the_name_of_a_softbox() {
        let (_, mut lights) = studio();
        lights.remove(1);
        lights.selected = None;
        let light = &mut lights.lights[0];
        (light.kind, light.brightness) = (Kind::Softbox, *placed::BRIGHTNESS.end());
        let orbit = Orbit {
            around: 40.0,
            height: 25.0,
            distance: *placed::DISTANCE.end(),
        };
        light.set_orbit(orbit, eye());
        let mut page = Page::new(lights, 1.0);
        page.frame(&VIEW, Vec::new());
        page.frame(&VIEW, Vec::new());
        let number = page.text(|t| t == tr!("photo-placed-number", number = 1));
        let kind = page.text(|t| t == tr!("photo-placed-softbox"));
        let told = page.text(|t| t.contains('%'));
        assert!(
            number.right() < kind.left() && kind.right() < told.left(),
            "{number:?}, {kind:?}, {told:?}"
        );
        // (the summary is the same in each, but for the decimal point)
        for language in ["en", "fr", "ja"] {
            let number_w = page.width_of(
                &aurora_i18n::tr_in!(language, "photo-placed-number", number = 1),
                &super::super::bold(&page.ctx, 13.0),
            );
            let kind_w = page.width_of(aurora_i18n::tr_in!(language, "photo-placed-softbox"), &super::super::regular(13.0));
            let end = number.left() + number_w + 5.0 + kind_w;
            assert!(
                end + 8.0 <= told.left(),
                "{language}: up to {end}, the summary from {}",
                told.left()
            );
        }
    }

    /// A light opened under the fold of a short screen comes into view.
    #[test]
    fn an_opened_light_is_brought_into_view() {
        let mut lights = PlacedLights::default();
        for _ in 0..placed::MAX {
            add(&mut lights, &VIEW);
        }
        lights.selected = Some(0);
        let mut page = Page::new(lights, 1.0);
        page.room = 300.0;
        page.settle();
        assert!(!page.sight.contains_rect(page.at(head::head_id(7))), "under the fold");
        reveal(&page.ctx, 7);
        page.lights.selected = Some(7);
        page.settle();
        let (sight, head) = (page.sight.expand(1.0), page.at(head::head_id(7)));
        assert!(sight.contains_rect(head), "{head:?} in {sight:?}");
    }

    /// Drawn and left alone, the section moves nothing: the sliders read a
    /// place worked out each frame, and must not write it back rounded.
    #[test]
    fn drawing_the_section_changes_no_light() {
        const KINDS: [Kind; 4] = [Kind::Bulb, Kind::Spot, Kind::Softbox, Kind::Bokeh];
        let pages = [(0, true), (1, true), (placed::MAX, true), (3, false)];
        // (the row open is that of the last light: each type in turn)
        for ((count, open), first) in pages.into_iter().flat_map(|page| [(page, 0), (page, 1), (page, 2), (page, 3)]) {
            let mut lights = PlacedLights::default();
            for _ in 0..count {
                add(&mut lights, &VIEW);
            }
            for (i, l) in lights.lights.iter_mut().enumerate() {
                let around = 37.123 * (i as f32 + 1.0);
                l.set_orbit(
                    Orbit {
                        around,
                        height: 12.345,
                        distance: 3.217,
                    },
                    eye(),
                );
                l.kind = KINDS[(i + first) % 4];
                l.cloud = cloud::Cloud {
                    count: 33,
                    spread: 7.654,
                    point: 0.0321,
                    mix: 0.4567,
                };
                (l.size, l.beam, l.softbox_beam) = (1.2345, 45.678, 91.234);
                l.texture = Some(LightTexture::Item(ITEM));
                (l.roll, l.blur) = (12.345, 0.333);
            }
            if !open {
                lights.selected = None;
            }
            let mut page = Page::new(lights, 1.0);
            let before = page.lights.clone();
            for view in [VIEW, PlacedView { locked: true, ..VIEW }, PlacedView { shadows: false, ..VIEW }] {
                page.frame(&view, Vec::new());
                page.frame(&view, Vec::new());
                assert_eq!(page.lights, before, "{count} lights from {:?}, {view:?}", KINDS[first]);
            }
            // aimed at a subject farther than the sliders reach
            if let Some(l) = page.lights.current() {
                l.target = [256_228.0, 256_128.0, 25.0];
                let before = page.lights.clone();
                page.frame(&VIEW, Vec::new());
                assert_eq!(page.lights, before);
            }
        }
    }

    /// Each stage's page says its own things: how long its lights last, and
    /// that Preferences, not a photo, has the shadows off. In the world alone
    /// the lamps of the place are never left out.
    #[test]
    fn the_studios_page_speaks_of_the_stage() {
        let mut page = Page::new(PlacedLights::default(), 1.0);
        for (view, none, only) in [
            (VIEW, tr!("photo-placed-none"), Some(tr!("photo-placed-only-hint"))),
            (WORLD, tr!("studio-lights-none"), None),
            (
                STAGE,
                tr!("avatar-studio-lights-empty"),
                Some(tr!("avatar-studio-lights-only-hint")),
            ),
        ] {
            page.frame(&view, Vec::new());
            page.frame(&view, Vec::new());
            // (wrapped or not, the galley has the whole text)
            assert!(page.has(none), "{view:?}");
            assert_eq!(page.has(tr!("photo-placed-only")), only.is_some(), "{view:?}");
            assert!(only.is_none_or(|only| page.has(only)), "{view:?}");
        }
        page.lights.show(true);
        add(&mut page.lights, &STAGE);
        page.lights.lights[0].kind = Kind::Spot;
        for (photo, sun_shadows, hint) in [
            (true, false, tr!("photo-placed-no-shadows")),
            (false, false, tr!("avatar-studio-lights-no-shadows")),
            (false, true, tr!("studio-lights-no-projector-shadows")),
        ] {
            let view = PlacedView {
                photo,
                sun_shadows,
                shadows: false,
                ..STAGE
            };
            page.frame(&view, Vec::new());
            page.frame(&view, Vec::new());
            assert!(page.has(hint), "photo mode {photo}");
        }
        // in the world a softbox's shadow is a spot's, and the page says so
        page.lights.show(false);
        add(&mut page.lights, &WORLD);
        for (kind, soft) in [(Kind::Softbox, false), (Kind::Softbox, true), (Kind::Spot, false)] {
            page.lights.current().unwrap().kind = kind;
            let view = PlacedView { soft, ..WORLD };
            page.frame(&view, Vec::new());
            page.frame(&view, Vec::new());
            let told = page.has(tr!("studio-lights-softbox-plain"));
            assert_eq!(told, kind == Kind::Softbox && !soft, "{kind:?} {soft}");
        }
    }

    /// The window has the page at the panel's width: "Add light" adds one, seen
    /// open.
    #[test]
    fn the_studios_window_adds_a_light() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let (mut lights, mut pick, mut open) = (PlacedLights::default(), TexturePick::default(), true);
        let mut frame = |lights: &mut PlacedLights, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                events,
                ..Default::default()
            };
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                let mut textures = Textures {
                    shown: None,
                    images: &HashMap::new(),
                    pick: &mut pick,
                };
                window(ui.ctx(), &p, &mut open, lights, &STAGE, &mut textures);
            }));
            let add = output.shapes.into_iter().find_map(|s| match s.shape {
                egui::Shape::Text(t) if t.galley.text() == tr!("photo-placed-add") => Some(Rect::from_min_size(t.pos, t.galley.size())),
                _ => None,
            });
            (add, ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW))))
        };
        lights.show(true);
        for _ in 0..4 {
            frame(&mut lights, Vec::new());
        }
        let (add, place) = frame(&mut lights, Vec::new());
        let (add, place) = (add.expect("the button"), place.expect("the window"));
        assert!(
            place.right() <= 1280.0 && place.left() > 640.0,
            "at the right of the stage: {place:?}"
        );
        let pos = add.center();
        frame(&mut lights, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut lights, vec![press]);
        }
        frame(&mut lights, Vec::new());
        assert_eq!((lights.lights.len(), lights.selected), (1, Some(0)));
        let [x, y, z] = lights.lights[0].position;
        assert!(
            (x - 3.6).abs() < 1e-3 && y.abs() < 1e-3 && (z - 1.24).abs() < 1e-3,
            "just before the camera, from the podium: {x} {y} {z}"
        );
    }

    /// "Keep on" and what a light stays with, by a click on each; the light
    /// does not move.
    #[test]
    fn a_light_is_kept_on_and_follows_the_avatar_by_a_click() {
        let (anytime, studio) = (tr!("studio-lights-keep-anytime-hint"), tr!("studio-lights-keep-hint-studio"));
        for (view, own, back, told) in [
            (WORLD, Stays::Place, tr!("studio-lights-stays-place"), anytime),
            (STAGE, Stays::Studio, tr!("avatar-studio-title"), studio),
        ] {
            let mut lights = PlacedLights::default();
            lights.show(own == Stays::Studio);
            add(&mut lights, &view);
            let at = |lights: &PlacedLights| {
                let l = lights.lights[0];
                view.stage.space(l.stays).unwrap().render(l.position)
            };
            let place = at(&lights);
            let mut page = Page::new(lights, 1.0);
            let press = |page: &mut Page, text: &str| {
                page.frame(&view, Vec::new());
                page.frame(&view, Vec::new());
                let pos = page.text(|t| t == text).center();
                page.press_in(&view, pos);
            };
            press(&mut page, tr!("studio-lights-stays-avatar"));
            assert_eq!(page.lights.lights[0].stays, Stays::Avatar);
            assert!(at(&page.lights).distance(place) < 1e-3);
            assert_eq!(page.lights.selected, Some(0), "still open");
            press(&mut page, back);
            assert_eq!(page.lights.lights[0].stays, own);
            assert!(at(&page.lights).distance(place) < 1e-3);
            // (in the middle of its row, as tall as what it is told by)
            let row = page.text(|t| t == tr!("studio-lights-keep")).union(page.text(|t| t == told));
            let switch = egui::pos2(page.at(head::head_id(0)).right() - 26.0, row.center().y);
            for keep in [true, false] {
                page.press_in(&view, switch);
                assert_eq!(page.lights.lights[0].keep, keep, "{view:?}");
            }
        }
    }

    /// The lights of another place have no row: their number, and a way to
    /// take them away that asks first.
    #[test]
    fn the_lights_left_elsewhere_are_told_and_removed_once_asked() {
        let far = PlacedView {
            stage: Stage {
                near: Vec3::new(124.0, 128.0, 1025.0),
                ..VIEW.stage
            },
            ..WORLD
        };
        let mut lights = PlacedLights::default();
        for keep in [true, false] {
            add(&mut lights, &VIEW);
            lights.current().unwrap().keep = keep;
        }
        let mut page = Page::new(lights, 1.0);
        let line = tr!("studio-lights-elsewhere", count = 2);
        page.frame(&WORLD, Vec::new());
        page.frame(&WORLD, Vec::new());
        assert!(!page.has(&line), "they are around");
        page.frame(&far, Vec::new());
        page.frame(&far, Vec::new());
        assert!(page.has(&line) && page.has(tr!("studio-lights-none")));
        assert!(!page.has(&tr!("photo-placed-number", number = 1)));
        let remove = |page: &mut Page| {
            let pos = page.text(|t| t == tr!("studio-lights-elsewhere-remove")).center();
            page.press_in(&far, pos);
            page.frame(&far, Vec::new());
            assert_eq!(page.lights.lights.len(), 2, "it asks first");
            assert!(page.has(tr!("studio-lights-elsewhere-text")));
        };
        remove(&mut page);
        let pos = page.text(|t| t == tr!("common-cancel")).center();
        page.press_in(&far, pos);
        page.frame(&far, Vec::new());
        page.frame(&far, Vec::new());
        assert_eq!(page.lights.lights.len(), 2);
        remove(&mut page);
        page.key(&far, egui::Key::Enter);
        page.frame(&far, Vec::new());
        assert!(page.lights.lights.is_empty());
    }

    /// Between two lit places, more than eight are around: all have a row, and
    /// the page says which shine.
    #[test]
    fn past_eight_the_page_says_that_the_nearest_shine() {
        let mut lights = PlacedLights::default();
        for _ in 0..placed::MAX {
            add(&mut lights, &VIEW);
        }
        let mut page = Page::new(lights, 1.0);
        let told = tr!("studio-lights-nearest", most = placed::MAX);
        page.settle();
        assert!(!page.has(&told));
        page.lights.lights.push(PlacedLight {
            slot: 8,
            ..page.lights.lights[0]
        });
        page.settle();
        assert!(page.has(&told) && page.has(&tr!("photo-placed-number", number = 9)));
    }

    /// Size is the softbox's own, the texture the spot's; the softbox has the
    /// beam's rows too, and takes no more width than an empty section.
    #[test]
    fn the_size_shows_for_a_softbox_alone() {
        let (_, mut lights) = studio();
        lights.remove(1);
        let mut page = Page::new(lights, 1.0);
        page.settle();
        for (label, kind) in [
            (tr!("photo-placed-bulb"), Kind::Bulb),
            (tr!("photo-placed-softbox"), Kind::Softbox),
            (tr!("photo-placed-spot"), Kind::Spot),
            (tr!("photo-placed-bokeh"), Kind::Bokeh),
        ] {
            page.press_at(page.type_at(label).center());
            page.settle();
            assert_eq!(page.lights.lights[0].kind, kind);
            assert_eq!(page.has(tr!("photo-placed-size")), kind == Kind::Softbox, "{kind:?}");
            assert_eq!(page.has(tr!("photo-placed-texture")), kind == Kind::Spot, "{kind:?}");
            for row in [tr!("photo-placed-beam"), tr!("photo-placed-tilt"), tr!("photo-placed-turn")] {
                assert_eq!(page.has(row), kind.beams(), "{kind:?}: {row}");
            }
            assert_eq!(page.has(tr!("photo-placed-reach")), kind != Kind::Bokeh, "{kind:?}");
            for row in [
                tr!("photo-placed-cloud-mix"),
                tr!("photo-placed-cloud-count"),
                tr!("photo-placed-cloud-spread"),
                tr!("photo-placed-cloud-point"),
            ] {
                assert_eq!(page.has(row), kind == Kind::Bokeh, "{kind:?}: {row}");
            }
        }

        let mut empty = Page::new(PlacedLights::default(), 1.0);
        empty.settle();
        page.lights.lights[0].kind = Kind::Softbox;
        for view in [VIEW, PlacedView { shadows: false, ..VIEW }] {
            page.frame(&view, Vec::new());
            page.frame(&view, Vec::new());
            assert_eq!(page.width, empty.width, "{view:?}");
        }
    }

    /// A click on "Bokeh" puts the light behind the subject, and says what the
    /// points are without the lens that makes discs of them. Its button brings
    /// the cloud back there from the side, as far as it was.
    #[test]
    fn a_cloud_goes_behind_the_subject_and_tells_what_its_lens_lacks() {
        let mut lights = PlacedLights::default();
        add(&mut lights, &VIEW).expect("room");
        let mut page = Page::new(lights, 1.0);
        page.settle();
        page.press_at(page.type_at(tr!("photo-placed-bokeh")).center());
        page.settle();
        let orbit = |page: &Page| page.lights.lights[0].orbit(eye());
        let behind = orbit(&page);
        assert!(behind.around.abs() > 179.0 && behind.distance > 5.0, "{behind:?}");
        for lens in [Lens::Discs, Lens::Plain, Lens::Off, Lens::Away, Lens::CutOut] {
            let view = PlacedView { lens, ..VIEW };
            page.frame(&view, Vec::new());
            page.frame(&view, Vec::new());
            for (text, of) in [
                (tr!("photo-placed-cloud-plain"), Lens::Plain),
                (tr!("photo-placed-cloud-off"), Lens::Off),
                (tr!("photo-placed-cloud-away"), Lens::Away),
                (tr!("photo-placed-cloud-cut-out"), Lens::CutOut),
            ] {
                assert_eq!(page.has(text), lens == of, "{lens:?}: {text}");
            }
        }
        let aside = Orbit {
            around: 80.0,
            height: 20.0,
            distance: 9.0,
        };
        page.lights.lights[0].set_orbit(aside, eye());
        page.settle();
        page.press_at(page.text(|t| t == tr!("photo-placed-behind")).center());
        let back = orbit(&page);
        assert!(back.around.abs() > 179.0 && (back.distance - 9.0).abs() < 1e-3, "{back:?}");
    }

    /// The four types stay beside their label: they are laid out from the
    /// right, so that too wide a row would run over it, not out of the panel.
    /// What casts no shadow while the photo's are off says so under them, a
    /// spot and a softbox, never a bulb, which casts none: on a line of its
    /// own, as the types in Japanese leave no room beside them.
    #[test]
    fn the_types_stay_off_their_label_and_say_when_they_cast_no_shadow() {
        let mut lights = PlacedLights::default();
        add(&mut lights, &VIEW).expect("room");
        let mut page = Page::new(lights, 1.0);
        for kind in [Kind::Bulb, Kind::Spot, Kind::Softbox, Kind::Bokeh] {
            page.lights.lights[0].kind = kind;
            for shadows in [true, false] {
                let view = PlacedView {
                    shadows,
                    sun_shadows: shadows,
                    ..VIEW
                };
                page.frame(&view, Vec::new());
                page.frame(&view, Vec::new());
                let types = [tr!("photo-placed-bulb"), tr!("photo-placed-spot"), tr!("photo-placed-softbox")];
                // (a chip begins 8 points before its text)
                let first = types
                    .map(|label| page.type_at(label).left() - 8.0)
                    .into_iter()
                    .fold(f32::MAX, f32::min);
                let label = page.type_at(tr!("photo-placed-type"));
                assert!(
                    first > label.right(),
                    "{kind:?}: the types from {first}, their label up to {}",
                    label.right()
                );
                let said = page.has(tr!("photo-placed-no-shadows"));
                assert_eq!(said, kind.beams() && !shadows, "{kind:?}, shadows {shadows}: the hint");
                if said {
                    // (a chip is 24 points high, its text in the middle)
                    let bottom = page.type_at(types[0]).center().y + 12.0;
                    let hint = page.type_at(tr!("photo-placed-no-shadows")).top();
                    assert!(hint >= bottom, "{kind:?}: the hint from {hint}, the types down to {bottom}");
                }
            }
        }
        let start = page.type_at(tr!("photo-placed-type")).left();
        let end = page.type_at(tr!("photo-placed-bokeh")).right() + 8.0;
        for language in ["en", "fr", "ja"] {
            let types = [
                aurora_i18n::tr_in!(language, "photo-placed-bulb"),
                aurora_i18n::tr_in!(language, "photo-placed-spot"),
                aurora_i18n::tr_in!(language, "photo-placed-softbox"),
                aurora_i18n::tr_in!(language, "photo-placed-bokeh"),
            ];
            let font = super::super::regular(12.0);
            let types_w = types.map(|label| page.width_of(label, &font) + 16.0).iter().sum::<f32>() + 3.0 * 4.0;
            let body = egui::TextStyle::Body.resolve(&page.ctx.global_style());
            let label_w = page.width_of(aurora_i18n::tr_in!(language, "photo-placed-type"), &body);
            let (first, label) = (end - types_w, start + label_w);
            assert!(first > label, "{language}: the types from {first}, their label up to {label}");
        }
    }
}
