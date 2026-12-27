//! The viewfinder's quick menu: every value of a setting in sight, one click
//! to pick it, and a tile for what is on or off, lit when it is on. What it
//! shows is plain data (`photo_rows`, `scene_tiles`…), made from the settings,
//! and `pick` and `flip` say what a click does; `show` only lays it out.
//! Aurora's own, as the viewfinder is.

use super::{
    GAP, Out, aspect_label, bold, destination_label, guide_label, keep_keys, on_off, peaking_label, regular, sounds_label, time_label,
};
use crate::snapshot::capture_360::{INVENTORY_OUTPUT, Quality};
use crate::snapshot::inventory::TextureSize;
use crate::snapshot::profile::ProfileSize;
use crate::snapshot::viewfinder::{self as vf, Peaking, Sounds};
use crate::snapshot::{Aspect, FileFormat, Guide, Resolution, Settings};
use crate::theme::Palette;
use crate::ui::snapshot::{Action, Destination, SnapshotUi, chip};
use crate::ui::widgets;
use aurora_i18n::tr;
use egui::{Align2, Id, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// A value one click picks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pick {
    Format(Aspect),
    Pano,
    /// The size, by destination: the disk's, the inventory's, the profile's
    /// or the e-mail's, a panorama's.
    Disk(Resolution),
    Texture(TextureSize),
    Side(ProfileSize),
    Panorama(Quality),
    Destination(Destination),
    File(FileFormat),
    Timer(u8),
    Time(Option<u8>),
    Guide(Guide),
    Peaking(Peaking),
    Sounds(Sounds),
    FirstPerson(bool),
}

/// A setting that is on or off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Flip {
    Quality,
    Dof,
    Huds,
    WornLights,
    Clouds,
    Freeze,
    FreezeWorld,
    LookAtCamera,
    OthersLook,
    FreeCamera,
    KeepFraming,
    ControlsList,
}

pub(super) struct Choice {
    pub label: String,
    /// A second, smaller text (a panorama's width).
    pub sub: Option<String>,
    pub on: bool,
    /// Why it cannot be picked now: greyed, and its tooltip.
    pub off: Option<&'static str>,
    pub pick: Pick,
}

pub(super) struct Row {
    pub label: &'static str,
    pub choices: Vec<Choice>,
    /// What stands there when there is nothing to choose.
    pub text: Option<String>,
}

pub(super) struct Tile {
    pub label: &'static str,
    pub on: bool,
    pub off: Option<&'static str>,
    pub flip: Flip,
}

/// What the menu needs beside the settings.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Given {
    pub window: (u32, u32),
    pub first_person: bool,
    /// Preferences allow the first person view (EnableMouselook).
    pub first_person_allowed: bool,
    /// RLVa holds the camera, or the environment.
    pub camera_held: bool,
    pub sky_held: bool,
}

fn choice(label: impl Into<String>, on: bool, pick: Pick) -> Choice {
    Choice {
        label: label.into(),
        sub: None,
        on,
        off: None,
        pick,
    }
}

fn row(label: &'static str, choices: Vec<Choice>) -> Row {
    Row {
        label,
        choices,
        text: None,
    }
}

fn fixed(label: &'static str, text: String) -> Row {
    Row {
        label,
        choices: Vec::new(),
        text: Some(text),
    }
}

/// The sizes of the destination, as All settings has them (the typed one
/// needs its fields: it is there only once chosen).
fn size_row(s: &Settings, panel: &SnapshotUi) -> Row {
    let label = tr!("photo-section-resolution");
    let window = || tr!("photo-resolution-window").to_owned();
    let side = |side: Option<u32>| side.map_or_else(window, |v| v.to_string());
    let choices = match panel.destination {
        Destination::Inventory if panel.pano => {
            let (w, h) = INVENTORY_OUTPUT;
            return fixed(label, format!("{w} × {h}"));
        }
        _ if panel.pano => Quality::ALL
            .into_iter()
            .map(|q| Choice {
                sub: Some(q.output().0.to_string()),
                ..choice(aurora_i18n::text(q.label_key()), s.capture_360.quality == q, Pick::Panorama(q))
            })
            .collect(),
        Destination::Disk => Resolution::ALL
            .into_iter()
            .filter(|r| *r != Resolution::Custom || s.resolution == Resolution::Custom)
            .map(|r| {
                let label = match r {
                    Resolution::Window => window(),
                    Resolution::Custom => tr!("photo-resolution-custom").to_owned(),
                    _ => r.short().unwrap_or_default().to_owned(),
                };
                choice(label, s.resolution == r, Pick::Disk(r))
            })
            .collect(),
        Destination::Inventory => TextureSize::ALL
            .into_iter()
            .map(|t| choice(side(t.side()), s.inventory_size == t, Pick::Texture(t)))
            .collect(),
        Destination::Profile | Destination::Email => {
            let now = if panel.destination == Destination::Email {
                s.postcard_size
            } else {
                s.profile_size
            };
            ProfileSize::ALL
                .into_iter()
                .map(|v| choice(side(v.side()), now == v, Pick::Side(v)))
                .collect()
        }
    };
    row(label, choices)
}

/// The photo's own: its format, size, destination, file and self-timer.
pub(super) fn photo_rows(s: &Settings, panel: &SnapshotUi) -> Vec<Row> {
    let mut formats: Vec<Choice> = Aspect::ALL
        .into_iter()
        .map(|a| choice(aspect_label(a), s.aspect == a && !panel.pano, Pick::Format(a)))
        .collect();
    formats.push(choice(tr!("photo-format-360"), panel.pano, Pick::Pano));
    // (a postcard needs its e-mail, written in All settings: it is there only
    // once chosen)
    let places = [Destination::Disk, Destination::Inventory, Destination::Profile, Destination::Email]
        .into_iter()
        .filter(|d| *d != Destination::Email || panel.destination == Destination::Email)
        .map(|d| Choice {
            off: (panel.pano && d == Destination::Profile).then(|| tr!("photo-not-in-360")),
            ..choice(destination_label(d), panel.destination == d, Pick::Destination(d))
        })
        .collect();
    let file = if panel.pano {
        fixed(tr!("photo-file-format"), tr!("photo-360-format").to_owned())
    } else {
        let files = FileFormat::ALL
            .into_iter()
            .map(|x| choice(x.label(), s.format == x, Pick::File(x)))
            .collect();
        row(tr!("photo-file-format"), files)
    };
    let timers = vf::TIMERS
        .into_iter()
        .map(|t| {
            let label = if t == 0 {
                tr!("photo-vf-timer-off").to_owned()
            } else {
                format!("{t} s")
            };
            choice(label, s.viewfinder.timer == t, Pick::Timer(t))
        })
        .collect();
    vec![
        row(tr!("photo-section-format"), formats),
        size_row(s, panel),
        row(tr!("photo-section-destination"), places),
        file,
        row(tr!("photo-vf-timer"), timers),
    ]
}

/// What is on or off in the picture and around it.
pub(super) fn scene_tiles(s: &Settings, panel: &SnapshotUi, given: &Given) -> Vec<Tile> {
    // (as in All settings: a 360° picture has none of these)
    let flat = panel.pano.then(|| tr!("photo-not-in-360"));
    let held = given.camera_held.then(|| tr!("rlva-blocked"));
    [
        (tr!("photo-quality"), s.quality && !panel.pano, flat, Flip::Quality),
        (tr!("photo-section-dof"), s.dof.enabled, flat, Flip::Dof),
        (tr!("photo-huds"), s.huds, flat, Flip::Huds),
        (tr!("photo-light-attached"), panel.light.attached_lights, None, Flip::WornLights),
        (tr!("photo-vf-clouds-frozen"), panel.light.clouds_paused, None, Flip::Clouds),
        (tr!("photo-freeze"), panel.freeze, flat, Flip::Freeze),
        (tr!("photo-freeze-world"), panel.freeze_world, flat, Flip::FreezeWorld),
        (tr!("photo-look-at-camera"), s.look_at_camera, None, Flip::LookAtCamera),
        (tr!("photo-look-others"), s.look_at_camera_others, None, Flip::OthersLook),
        (tr!("photo-free-camera"), panel.free.on, held, Flip::FreeCamera),
        (tr!("photo-vf-keep-framing"), s.viewfinder.keep_framing, None, Flip::KeepFraming),
    ]
    .into_iter()
    .map(|(label, on, off, flip)| Tile { label, on, off, flip })
    .collect()
}

pub(super) fn time_row(panel: &SnapshotUi, given: &Given) -> Row {
    let times = [None, Some(1), Some(2), Some(3), Some(4)]
        .into_iter()
        .map(|t| Choice {
            off: given.sky_held.then(|| tr!("rlva-blocked")),
            ..choice(
                t.map_or(tr!("photo-light-time-current"), |t| time_label(Some(t))),
                panel.light.env.time == t,
                Pick::Time(t),
            )
        })
        .collect();
    row(tr!("photo-vf-time"), times)
}

/// The viewfinder's own: its guide, peaking, sounds and view.
pub(super) fn viewfinder_rows(s: &Settings, given: &Given) -> Vec<Row> {
    let guides = std::iter::once(Guide::None)
        .chain(Guide::ALL)
        .map(|g| choice(guide_label(g), s.guide == g, Pick::Guide(g)))
        .collect();
    let peaks = Peaking::ALL
        .into_iter()
        .map(|k| choice(peaking_label(k), s.viewfinder.peaking == k, Pick::Peaking(k)))
        .collect();
    let now = Sounds::of(s.viewfinder.beep, s.sound);
    let sounds = Sounds::ALL
        .into_iter()
        .map(|k| choice(sounds_label(k), now == k, Pick::Sounds(k)))
        .collect();
    let mut rows = vec![
        row(tr!("photo-vf-guide"), guides),
        row(tr!("photo-vf-peaking"), peaks),
        row(tr!("photo-vf-sounds"), sounds),
    ];
    if given.first_person_allowed || given.first_person {
        let views = [false, true]
            .into_iter()
            .map(|first| {
                let label = on_off(first, tr!("photo-vf-first-person"), tr!("photo-vf-third-person"));
                choice(label, given.first_person == first, Pick::FirstPerson(first))
            })
            .collect();
        rows.push(row(tr!("photo-vf-view"), views));
    }
    rows
}

pub(super) fn controls_tile(s: &Settings) -> Tile {
    Tile {
        label: tr!("photo-vf-hints"),
        on: s.viewfinder.hints,
        off: None,
        flip: Flip::ControlsList,
    }
}

/// What a click on a value does. (`Viewfinder::show` tells what follows a
/// change of the settings or of the light.)
pub(super) fn pick(pick: Pick, s: &mut Settings, panel: &mut SnapshotUi, given: &Given, out: &mut Vec<Out>) {
    match pick {
        Pick::Format(a) => {
            s.set_aspect(a, given.window);
            // (a proportion chosen leaves the 360° format)
            if panel.pano {
                panel.set_pano(false);
                out.push(Out::Panel(Action::Changed));
            }
        }
        Pick::Pano => {
            if panel.pano {
                return;
            }
            if panel.set_pano(true) {
                out.push(Out::Panel(Action::Freeze(false)));
            }
            out.push(Out::Panel(Action::Changed));
        }
        Pick::Disk(r) => s.resolution = r,
        Pick::Texture(t) => s.inventory_size = t,
        Pick::Side(v) if panel.destination == Destination::Email => s.postcard_size = v,
        Pick::Side(v) => s.profile_size = v,
        Pick::Panorama(q) => s.capture_360.quality = q,
        Pick::Destination(d) => {
            if panel.destination != d {
                panel.destination = d;
                out.push(Out::Panel(Action::Changed));
            }
        }
        Pick::File(x) => s.format = x,
        Pick::Timer(t) => s.viewfinder.timer = t,
        Pick::Time(t) => panel.light.env.set_time(t),
        Pick::Guide(g) => s.guide = g,
        Pick::Peaking(k) => s.viewfinder.peaking = k,
        Pick::Sounds(k) => {
            let (beep, shutter) = k.split();
            s.viewfinder.beep = beep;
            s.sound = shutter;
        }
        Pick::FirstPerson(first) => {
            if first != given.first_person {
                out.push(Out::FirstPerson(first));
            }
        }
    }
}

/// What a click on a tile does.
pub(super) fn flip(flip: Flip, s: &mut Settings, panel: &mut SnapshotUi, out: &mut Vec<Out>) {
    let value = match flip {
        Flip::Quality => &mut s.quality,
        Flip::Dof => &mut s.dof.enabled,
        Flip::Huds => &mut s.huds,
        Flip::WornLights => &mut panel.light.attached_lights,
        Flip::Clouds => &mut panel.light.clouds_paused,
        Flip::Freeze => &mut panel.freeze,
        Flip::FreezeWorld => &mut panel.freeze_world,
        Flip::LookAtCamera => &mut s.look_at_camera,
        Flip::OthersLook => &mut s.look_at_camera_others,
        Flip::FreeCamera => &mut panel.free.on,
        Flip::KeepFraming => &mut s.viewfinder.keep_framing,
        Flip::ControlsList => &mut s.viewfinder.hints,
    };
    *value = !*value;
    if flip == Flip::Freeze {
        out.push(Out::Panel(Action::Freeze(panel.freeze)));
    }
}

/// The widest it gets, and how far it stays from the window's bottom (the
/// lens and its values) and top (the top bar).
const WIDEST: f32 = 1300.0;
const UNDER: f32 = 128.0;
const OVER: f32 = 58.0;
const MARGIN: f32 = 14.0;
/// Between two groups, two tiles.
const BETWEEN: f32 = 20.0;
const TILE_GAP: f32 = 6.0;
/// A tile's least height (two lines of text at the normal size).
const TILE_HEIGHT: f32 = 36.0;

/// The groups side by side, or one under the other.
fn columns(width: f32) -> usize {
    if width >= 1000.0 { 3 } else { 1 }
}

/// The menu, clear of the dock (`right`: its left).
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ctx: &egui::Context,
    p: &Palette,
    screen: Rect,
    right: f32,
    s: &mut Settings,
    panel: &mut SnapshotUi,
    given: &Given,
    key: &str,
    out: &mut Vec<Out>,
) {
    let left = screen.left() + GAP;
    let width = (right - left).min(WIDEST);
    // (in the middle, unless the dock is in the way)
    let center = screen.center().x.min(right - width / 2.0).max(left + width / 2.0);
    egui::Area::new(Id::unique("vf_menu"))
        .order(Order::Foreground)
        .fade_in(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(Pos2::new(center, screen.bottom() - UNDER))
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(MARGIN as i8), |ui| {
                // (the overlay's edge is outside its margin)
                let inner = width - 2.0 * MARGIN - 2.0;
                ui.set_width(inner);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr!("photo-vf-menu")).font(bold(ctx, 14.0)).color(p.ink));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(tr!("photo-vf-menu-close", key = key)).size(12.0).color(p.muted));
                    });
                });
                ui.add_space(4.0);
                let header = ui.text_style_height(&egui::TextStyle::Body) + 24.0;
                let room = (screen.height() - UNDER - OVER - 2.0 * MARGIN - header).max(80.0);
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("vf_menu_scroll")
                    .max_height(room)
                    // (it takes the height it needs up to that, whatever
                    // the menu's height was the frame before)
                    .min_scrolled_height(room)
                    .show(ui, |ui| groups(ui, p, s, panel, given, out));
            });
        });
}

fn groups(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, panel: &mut SnapshotUi, given: &Given, out: &mut Vec<Out>) {
    let mut picked = None;
    let mut flipped = None;
    let mut turn = false;
    let width = ui.available_width();
    let mut group = |ui: &mut egui::Ui, n: usize| match n {
        0 => {
            title(ui, p, tr!("photo-title"));
            rows(ui, p, &photo_rows(s, panel), &mut picked);
        }
        1 => {
            title(ui, p, tr!("photo-vf-menu-scene"));
            turn = tiles(ui, p, &scene_tiles(s, panel, given), true, &mut flipped);
            rows(ui, p, &[time_row(panel, given)], &mut picked);
        }
        _ => {
            title(ui, p, tr!("photo-vf-menu-viewfinder"));
            rows(ui, p, &viewfinder_rows(s, given), &mut picked);
            tiles(ui, p, &[controls_tile(s)], false, &mut flipped);
        }
    };
    if columns(width) == 3 {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = BETWEEN;
            let one = (width - 2.0 * BETWEEN) / 3.1;
            for n in 0..3 {
                // (the photo's formats and sizes are the longest rows)
                let width = if n == 0 { one * 1.1 } else { one };
                let layout = egui::Layout::top_down(egui::Align::Min);
                ui.allocate_ui_with_layout(Vec2::new(width, 0.0), layout, |ui| {
                    ui.set_width(width);
                    group(ui, n);
                });
            }
        });
    } else {
        for n in 0..3 {
            group(ui, n);
            ui.add_space(if n < 2 { 8.0 } else { 0.0 });
        }
    }
    if let Some(value) = picked {
        pick(value, s, panel, given, out);
    }
    if let Some(value) = flipped {
        flip(value, s, panel, out);
    }
    if turn {
        out.push(Out::Panel(Action::TurnToCamera));
    }
}

fn title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.spacing_mut().item_spacing.y = 7.0;
    ui.label(egui::RichText::new(text).font(bold(ui.ctx(), 12.5)).color(p.muted));
}

/// The rows of a group: their names in a column, their values beside, on as
/// many lines as they need.
fn rows(ui: &mut egui::Ui, p: &Palette, rows: &[Row], picked: &mut Option<Pick>) {
    let name = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), regular(12.0), p.muted);
    let named = rows.iter().map(|r| name(ui, r.label).size().x).fold(0.0, f32::max).ceil() + 10.0;
    for r in rows {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // (a line is as tall as a chip: the name is level with it)
            ui.spacing_mut().interact_size.y = 24.0;
            let galley = name(ui, r.label);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(named, 24.0), Sense::hover());
            let at = widgets::row_text_origin(ui.painter(), &galley, rect.left(), rect.center().y);
            ui.painter().galley(at, galley, p.muted);
            let width = ui.available_width();
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                    if let Some(text) = &r.text {
                        ui.set_min_height(24.0);
                        ui.label(egui::RichText::new(text).size(12.0).color(p.ink));
                    }
                    for c in &r.choices {
                        let resp = chip(ui, p, &c.label, c.sub.as_deref(), c.on, c.off.is_none());
                        keep_keys(&resp);
                        if resp.clicked() && c.off.is_none() {
                            *picked = Some(c.pick);
                        }
                        if let Some(why) = c.off {
                            resp.on_hover_text(why);
                        }
                    }
                });
            });
        });
    }
}

/// The tiles, three a line, or two when a text would take more than three
/// lines (larger text); `turn`: "Turn to camera" after them, a button of their
/// size. True when it is clicked.
fn tiles(ui: &mut egui::Ui, p: &Palette, tiles: &[Tile], turn: bool, flipped: &mut Option<Flip>) -> bool {
    let cells: Vec<Option<&Tile>> = tiles.iter().map(Some).chain(turn.then_some(None)).collect();
    let room = ui.available_width();
    // (all of one height: the tallest text's)
    let sized = |ui: &egui::Ui, per_line: usize| {
        let n = per_line as f32;
        let width = ((room - (n - 1.0) * TILE_GAP) / n).floor();
        let texts = cells
            .iter()
            .map(|cell| cell.map_or(tr!("photo-turn-to-camera"), |t| t.label))
            .map(|label| face_text(ui, label, width, p.ink));
        let (lines, tallest) = texts.fold((0, 0.0_f32), |(lines, tall), g| (lines.max(g.rows.len()), tall.max(g.size().y)));
        (lines, Vec2::new(width, (tallest + 6.0).ceil().max(TILE_HEIGHT)))
    };
    let (lines, mut size) = sized(ui, 3);
    let mut per_line = 3;
    if lines > 3 {
        per_line = 2;
        size = sized(ui, 2).1;
    }
    let mut turned = false;
    for line in cells.chunks(per_line) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TILE_GAP;
            for cell in line {
                match cell {
                    Some(t) => {
                        if tile(ui, p, size, t) {
                            *flipped = Some(t.flip);
                        }
                    }
                    None => turned = turn_button(ui, p, size),
                }
            }
        });
    }
    turned
}

/// "Turn to camera": something done, not a setting. The buttons' face and
/// icon, in the tiles' size.
fn turn_button(ui: &mut egui::Ui, p: &Palette, size: Vec2) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let visuals = if resp.hovered() {
        ui.visuals().widgets.hovered
    } else {
        ui.visuals().widgets.inactive
    };
    ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    let label = tr!("photo-turn-to-camera");
    face(ui, rect, Some("camera-selfie"), label, p.ink);
    keep_keys(&resp);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("photo-turn-to-camera-tip"))
        .clicked()
}

/// Where a tile's text starts, after its icon. (The icon's place is kept
/// without one: the text does not move with the tick.)
const FACE_LEFT: f32 = 26.0;

fn face_text(ui: &egui::Ui, label: &str, width: f32, ink: egui::Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout(label.to_owned(), regular(12.0), ink, width - FACE_LEFT - 6.0)
}

/// A tile's icon and its text.
fn face(ui: &egui::Ui, rect: Rect, icon: Option<&str>, label: &str, ink: egui::Color32) {
    if let Some(texture) = icon.and_then(crate::ui::icons::global) {
        let place = Rect::from_center_size(Pos2::new(rect.left() + 14.0, rect.center().y), Vec2::splat(14.0));
        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(texture.id(), place, whole, ink);
    }
    let galley = face_text(ui, label, rect.width(), ink);
    let at = Pos2::new(rect.left() + FACE_LEFT, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, ink);
}

/// A tile: ticked and lit when on; true when clicked.
fn tile(ui: &mut egui::Ui, p: &Palette, size: Vec2, t: &Tile) -> bool {
    let enabled = t.off.is_none();
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let lit = t.on && enabled;
    let fill = match (lit, enabled && resp.hovered()) {
        (true, _) => p.violet.gamma_multiply(0.3),
        (false, true) => p.raised,
        (false, false) => p.bar,
    };
    ui.painter().rect_filled(rect, radius, fill);
    if lit {
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(1.0, p.violet), StrokeKind::Inside);
    }
    let ink = match (enabled, t.on) {
        (false, _) => p.muted_dim,
        (true, true) => p.ink,
        (true, false) => p.muted,
    };
    face(ui, rect, t.on.then_some("check"), t.label, ink);
    keep_keys(&resp);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, t.on, t.label));
    let clicked = enabled && resp.clicked();
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    resp.on_hover_text(t.off.unwrap_or(t.label));
    clicked
}

#[cfg(test)]
#[path = "quick_menu_tests.rs"]
mod tests;
