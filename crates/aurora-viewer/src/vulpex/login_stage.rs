//! Vulpex's wide login stage: the login screen of the KRS viewer
//! (krs-viewer, crates/krs-shell/src/login_screen.rs, GPL-3.0), drawn in the
//! Vulpex colours on a window of at least 1500 x 800. The selected account's
//! portrait over a slanted Copper slab, its name in large capitals, the saved
//! accounts as square chips, and a column with the grid, the start, the last
//! place and the Log in plate. A smaller window, the first account and the
//! high-contrast palette keep Aurora's cards. Credentials still go through
//! the viewer's own dialog and login path.
//!
//! The KRS screen's host-only choices (desktop session or Legacy window, the
//! last layout, a chosen picture) have no meaning in the viewer and are left
//! out; its Grid and Start values are the viewer's own selectors here.
//!
//! A child module of `ui::login::carousel` (attached with `#[path]`), so it
//! reuses the carousel's private helpers (selection, start controls, the
//! derez snapshot) instead of copying them.

use super::*;
use egui::Color32;

/// Whether the window is wide enough for the stage (`Layout::host`).
pub(super) fn wide(screen: Rect) -> bool {
    screen.width() >= 1500.0 && screen.height() >= 800.0
}

/// The brand's colours for the login screen of a wide window; None keeps
/// the theme's palette (a smaller window, or the high-contrast palette).
pub(super) fn palette(p: &Palette, screen: Rect) -> Option<Palette> {
    use crate::theme::hex;
    use vulpex_brand::colors::{APRICOT, CHALK, COPPER, GRAPHITE};
    (wide(screen) && !p.high_contrast).then(|| Palette {
        violet: hex(COPPER),
        violet_light: hex(APRICOT),
        violet_pale: hex(APRICOT),
        indigo: hex(GRAPHITE),
        indigo_light: hex(APRICOT),
        teal: hex(COPPER),
        navy: hex(GRAPHITE),
        ink: hex(CHALK),
        on_accent: hex(GRAPHITE),
        ..*p
    })
}

/// Draws the stage in place of the cards and returns its action; None when
/// the window keeps the cards.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    settings: &mut Settings,
    form: &mut LoginForm,
    info: &LoginInfo,
    progress: Option<(&str, f32)>,
    layout: &super::super::layout::Layout,
    grids_open: bool,
) -> Option<LoginAction> {
    let stage = layout.host?;
    let ctx = ui.ctx().clone();
    // The high-contrast palette keeps its own background behind its controls.
    if !p.high_contrast {
        ui.painter()
            .rect_filled(ctx.content_rect(), 0.0, crate::theme::hex(vulpex_brand::colors::GRAPHITE));
    }
    let enter = enter_pressed(&ctx, grids_open, form);
    Some(host(&ctx, p, icons, settings, form, info, progress, stage, enter))
}

fn enter_pressed(ctx: &Context, grids_open: bool, form: &LoginForm) -> bool {
    !grids_open
        && !form.signup_open
        && !egui::Popup::is_any_open(ctx)
        && !ctx.egui_wants_keyboard_input()
        && ctx.input(|i| i.modifiers == egui::Modifiers::NONE && i.key_pressed(egui::Key::Enter))
}

/// The KRS login screen's colours, from the Vulpex brand guide: Copper where
/// the KRS screen has its red, Graphite and Chalk for its dark and white.
struct Colors {
    slab: Color32,
    slab_lit: Color32,
    dark: Color32,
    panel: Color32,
    control: Color32,
    border: Color32,
    text: Color32,
    text_2: Color32,
    white: Color32,
    lit: Color32,
}

impl Colors {
    fn new() -> Self {
        use crate::theme::hex;
        use vulpex_brand::colors::{APRICOT, CHALK, COPPER, GRAPHITE};
        Self {
            slab: hex(COPPER),
            slab_lit: hex(APRICOT),
            dark: hex(GRAPHITE),
            panel: hex("#1A1A1A"),
            control: hex("#2B2B2B"),
            border: hex("#3A3A3A"),
            text: hex("#E6E6E6"),
            text_2: hex("#B8B8B8"),
            white: hex(CHALK),
            lit: hex("#FFFFFF"),
        }
    }
}

/// The part of a picture that fills `rect` without stretching it: its
/// middle, cut to the rect's shape; a tall picture keeps its top (the face).
fn cover_uv(picture: Vec2, rect: Rect) -> Rect {
    let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    if picture.x <= 0.0 || picture.y <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return whole;
    }
    let (wanted, has) = (rect.width() / rect.height(), picture.x / picture.y);
    if has > wanted {
        let part = wanted / has;
        Rect::from_min_max(egui::pos2(0.5 - part * 0.5, 0.0), egui::pos2(0.5 + part * 0.5, 1.0))
    } else {
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, has / wanted))
    }
}

/// A rect going from one colour to another, left to right or top to bottom.
fn fade(painter: &egui::Painter, rect: Rect, from: Color32, to: Color32, across: bool) {
    let mut mesh = egui::Mesh::default();
    let (top_right, bottom_left) = if across { (to, from) } else { (from, to) };
    mesh.colored_vertex(rect.left_top(), from);
    mesh.colored_vertex(rect.right_top(), top_right);
    mesh.colored_vertex(rect.right_bottom(), to);
    mesh.colored_vertex(rect.left_bottom(), bottom_left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// A small label in capitals, letter-spaced.
fn spaced(label: &str) -> String {
    label.to_uppercase().chars().map(String::from).collect::<Vec<_>>().join(" ")
}

/// The name in capitals on one or two lines: the first name, then the rest.
fn name_lines(username: &str) -> (String, String) {
    let name = username.trim().replace('.', " ").to_uppercase();
    match name.split_once(' ') {
        Some((first, rest)) => (first.to_string(), rest.trim().to_string()),
        None => (name, String::new()),
    }
}

/// The letters shown for an account without a portrait.
fn initials(username: &str) -> String {
    let (first, rest) = name_lines(username);
    first.chars().take(1).chain(rest.chars().take(1)).collect()
}

/// The first chip shown: as many chips as fit, the selected one among them.
fn first_chip(selected: usize, fit: usize) -> usize {
    if fit == 0 { selected } else { (selected + 1).saturating_sub(fit) }
}

#[allow(clippy::too_many_arguments)]
fn host(
    ctx: &Context,
    p: &Palette,
    icons: &Icons,
    settings: &mut Settings,
    form: &mut LoginForm,
    info: &LoginInfo,
    progress: Option<(&str, f32)>,
    stage: super::super::layout::HostStage,
    enter: bool,
) -> LoginAction {
    let mut action = LoginAction::None;
    // With no account, any form opened on this stage (an answer of the grid,
    // a failed first login) is the full Add form, never the password prompt
    // of a saved account; what was typed stays.
    if form.accounts.is_empty() && form.editing {
        form.adding = true;
    }
    let selected = index_of(settings, form).unwrap_or(0);
    form.motion.stop();
    let per_page = super::super::layout::Layout::new(ctx.content_rect(), form.accounts.len()).per_page;
    let mut connect = false;
    let mut choose = None;
    let mut edited = None;
    let mut hero = Rect::NOTHING;
    let mut login_action = Rect::NOTHING;
    let c = Colors::new();
    let full = ctx.content_rect();
    let (w, h) = (full.width(), full.height());
    // one unit: a pixel of the 1080-line drawing the screen is laid out on
    let u = (h / 1080.0).max(0.4);
    let margin = 40.0 * u;
    let bottom_line = super::super::layout::host_bottom_line(full);
    let display = |size: f32| crate::vulpex::fonts::display(ctx, size);
    let rule = egui::Stroke::new(1.0, c.white.gamma_multiply(150.0 / 255.0));
    let enabled = !form.busy && form.pending_connect.is_none();
    // None before the first account: the stage then offers to add one, as the
    // KRS screen does (its plate reads "Add account")
    let account = form.accounts.get(selected).cloned();
    let portrait = account
        .as_ref()
        .and_then(|a| a.agent)
        .and_then(|agent| form.portraits.get(&agent))
        .cloned();

    egui::Area::new(Id::unique("host_hero"))
        .order(egui::Order::Background)
        .fixed_pos(full.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_clip_rect(full);
            ui.set_min_size(full.size());
            if !enabled {
                ui.disable();
            }
            let painter = ui.painter().clone();
            painter.rect_filled(full, 0.0, c.dark);

            // the slab behind the picture
            let slab_top = full.min.y + 118.0 * u;
            // at 80 % of the height, and always 4 units above the account
            // chips (the bottom line rises above the footer on a short window);
            // the slanted edge keeps its slope
            let slab_bottom = (full.min.y + h * 0.80).min(bottom_line - 136.0 * u);
            let along = (slab_bottom - slab_top) / (full.min.y + h * 0.80 - slab_top);
            let slab = vec![
                egui::pos2(full.min.x, slab_top),
                egui::pos2(full.min.x + w * 0.50, slab_top),
                egui::pos2(full.min.x + w * (0.50 - 0.16 * along), slab_bottom),
                egui::pos2(full.min.x, slab_bottom),
            ];
            painter.add(egui::Shape::convex_polygon(slab, c.slab, egui::Stroke::NONE));
            fade(
                &painter,
                Rect::from_min_max(
                    egui::pos2(full.min.x, full.min.y + h * 0.45),
                    egui::pos2(full.min.x + w * 0.50, slab_bottom),
                ),
                Color32::TRANSPARENT,
                c.dark.gamma_multiply(200.0 / 255.0),
                false,
            );

            // the portrait of the account
            let picture = Rect::from_min_max(
                egui::pos2(full.min.x + w * 0.27, full.min.y),
                egui::pos2(full.min.x + w * 0.70, bottom_line),
            );
            match &portrait {
                Some(texture) => {
                    painter.image(texture.id(), picture, cover_uv(texture.size_vec2(), picture), widgets::PICTURE_TINT);
                    let edge = w * 0.05;
                    fade(
                        &painter,
                        Rect::from_min_max(picture.min, egui::pos2(picture.min.x + edge, picture.max.y)),
                        c.dark.gamma_multiply(170.0 / 255.0),
                        Color32::TRANSPARENT,
                        true,
                    );
                    fade(
                        &painter,
                        Rect::from_min_max(egui::pos2(picture.max.x - edge, picture.min.y), picture.max),
                        Color32::TRANSPARENT,
                        c.dark,
                        true,
                    );
                    fade(
                        &painter,
                        Rect::from_min_max(egui::pos2(picture.min.x, picture.max.y - h * 0.22), picture.max),
                        Color32::TRANSPARENT,
                        c.dark,
                        false,
                    );
                }
                None => {
                    if let Some(account) = &account {
                        painter.text(
                            egui::pos2(picture.center().x, full.min.y + h * 0.36),
                            egui::Align2::CENTER_CENTER,
                            initials(&account.username),
                            display(300.0 * u),
                            c.white.gamma_multiply(26.0 / 255.0),
                        );
                    }
                }
            }

            // the top line: the name of the viewer, and two hairlines
            let top = full.min.y + 30.0 * u;
            let wordmark = vulpex_brand::NAME.to_uppercase().replace(' ', "  //  ");
            painter.text(
                egui::pos2(full.min.x + margin + 14.0 * u, top),
                egui::Align2::LEFT_CENTER,
                wordmark,
                display(26.0 * u),
                c.white,
            );
            let line_y = full.min.y + 68.0 * u;
            painter.line_segment(
                [
                    egui::pos2(full.min.x + margin, line_y),
                    egui::pos2(picture.min.x + w * 0.05, line_y),
                ],
                rule,
            );
            painter.line_segment(
                [
                    egui::pos2(picture.max.x - w * 0.02, line_y),
                    egui::pos2(full.max.x - margin, line_y),
                ],
                rule,
            );

            // the name, as large as its place allows
            // (before the first account, the invitation to add one)
            let (first, rest) = match &account {
                Some(account) => name_lines(&account.username),
                None => name_lines(aurora_i18n::tr!("login-accounts-first-title")),
            };
            let room = (w * 0.44).min(stage.hero.width());
            let mut size = 190.0 * u;
            for line in [&first, &rest] {
                let wide = painter.layout_no_wrap(line.clone(), display(size), c.white).size().x;
                if wide > room {
                    size *= room / wide;
                }
            }
            let base = full.min.y + h * 0.765;
            let lines: Vec<&String> = [&first, &rest].into_iter().filter(|l| !l.is_empty()).collect();
            for (i, line) in lines.iter().rev().enumerate() {
                let at = egui::pos2(full.min.x + margin + 16.0 * u, base - i as f32 * size * 0.92);
                painter.text(
                    at + egui::vec2(0.0, 5.0 * u),
                    egui::Align2::LEFT_BOTTOM,
                    line.as_str(),
                    display(size),
                    c.dark.gamma_multiply(150.0 / 255.0),
                );
                hero = hero.union(painter.text(at, egui::Align2::LEFT_BOTTOM, line.as_str(), display(size), c.white));
            }

            // the accounts
            let row = stage.accounts;
            let chip_w = 330.0 * u;
            let links = 420.0 * u;
            let fit = (((row.width() - links) / (chip_w + 14.0 * u)).floor().max(1.0)) as usize;
            let mut cx = row.min.x;
            for (i, other) in form.accounts.iter().enumerate().skip(first_chip(selected, fit)).take(fit) {
                let chip = Rect::from_min_size(egui::pos2(cx, row.min.y), egui::vec2(chip_w, row.height()));
                let response = ui.interact(chip, Id::unique(("vulpex_login_chip", i)), Sense::click());
                let chosen = i == selected;
                if chosen {
                    painter.rect_filled(chip, 0.0, c.panel.gamma_multiply(235.0 / 255.0));
                    painter.rect_stroke(chip, 0.0, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                    painter.rect_filled(Rect::from_min_size(chip.min, egui::vec2(8.0 * u, chip.height())), 0.0, c.slab);
                } else if response.hovered() {
                    painter.rect_filled(chip, 0.0, c.panel.gamma_multiply(150.0 / 255.0));
                }
                let thumb = Rect::from_min_size(
                    chip.min + egui::vec2(20.0 * u, 6.0 * u),
                    egui::vec2(chip.height() - 12.0 * u, chip.height() - 12.0 * u),
                );
                match other.agent.and_then(|agent| form.portraits.get(&agent)) {
                    Some(texture) => {
                        painter.image(texture.id(), thumb, cover_uv(texture.size_vec2(), thumb), widgets::PICTURE_TINT);
                    }
                    None => {
                        painter.rect_filled(thumb, 0.0, c.control);
                        painter.text(
                            thumb.center(),
                            egui::Align2::CENTER_CENTER,
                            initials(&other.username),
                            display(34.0 * u),
                            c.text,
                        );
                    }
                }
                painter.rect_stroke(thumb, 0.0, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                let mut job = egui::text::LayoutJob::simple_singleline(
                    other.username.trim().to_lowercase(),
                    egui::FontId::proportional(24.0 * u),
                    if chosen { c.white } else { c.text },
                );
                job.wrap.max_width = chip.max.x - thumb.max.x - 26.0 * u;
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let name = painter.layout_job(job);
                painter.galley(
                    egui::pos2(thumb.max.x + 16.0 * u, chip.center().y - name.size().y * 0.5),
                    name,
                    c.text,
                );
                if response.clicked() {
                    choose = Some(i);
                }
                cx += chip_w + 14.0 * u;
            }
            let link = |x: f32, label: &str, key: &str| -> (f32, bool) {
                let text = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(20.0 * u), c.text);
                let r = Rect::from_min_size(egui::pos2(x, row.min.y), egui::vec2(text.size().x + 36.0 * u, row.height()));
                let response = ui.interact(r, Id::unique(("vulpex_login_link", key)), Sense::click());
                painter.line_segment(
                    [egui::pos2(r.min.x, r.min.y + 26.0 * u), egui::pos2(r.min.x, r.max.y - 26.0 * u)],
                    egui::Stroke::new(1.0, c.border),
                );
                painter.text(
                    egui::pos2(r.min.x + 20.0 * u, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(20.0 * u),
                    if response.hovered() { c.white } else { c.text_2 },
                );
                (r.max.x, response.clicked())
            };
            let add_label = format!("+  {}", aurora_i18n::tr!("login-accounts-add"));
            let (next, add) = link(cx + 6.0 * u, &add_label, "add");
            let manage = !form.accounts.is_empty() && link(next + 8.0 * u, aurora_i18n::tr!("login-accounts-manage"), "manage").1;
            if add {
                choose = Some(form.accounts.len());
            }
            if manage {
                form.managing = true;
            }

            // the column of the account: its grid, where it starts, its last place
            let column = stage.controls;
            painter.line_segment(
                [
                    egui::pos2(column.min.x - 30.0 * u, column.min.y),
                    egui::pos2(column.min.x - 30.0 * u, bottom_line - 30.0 * u),
                ],
                rule,
            );
            let mut y = match &account {
                Some(_) => {
                    let fields = ui
                        .scope_builder(
                            egui::UiBuilder::new().max_rect(Rect::from_min_max(column.min, egui::pos2(column.max.x, column.max.y))),
                            |ui| {
                                let mut changed = form.accounts[selected].clone();
                                let previous = changed.key();
                                let mut favorites = super::super::StartFavorites::of(&form.favorites, &form.start_favorite, &previous);
                                if controls(ui, &mut changed, &mut form.start_slurl, &mut favorites, &settings.grids) {
                                    edited = Some((previous.clone(), changed));
                                }
                                favorites.keep(&mut form.start_favorite, previous);
                            },
                        )
                        .response
                        .rect;
                    let y = fields.max.y + 20.0 * u;
                    painter.line_segment([egui::pos2(column.min.x, y), egui::pos2(column.max.x, y)], rule);
                    y + 38.0 * u
                }
                // the grid and the start are chosen in the Add form
                None => column.min.y,
            };

            let place = Rect::from_min_size(egui::pos2(column.min.x, y), egui::vec2(column.width(), 150.0 * u));
            painter.rect_filled(place, 0.0, c.panel);
            let last_place = account.as_ref().and_then(|a| a.last_place.as_ref());
            let picture = last_place.and_then(|location| form.places.get(location));
            if let Some(texture) = picture {
                painter.image(texture.id(), place, cover_uv(texture.size_vec2(), place), widgets::PICTURE_TINT);
                fade(&painter, place, Color32::TRANSPARENT, c.dark.gamma_multiply(0.8), false);
                // a shade under the label, which a light picture would swallow
                let band = Rect::from_min_size(place.min, egui::vec2(place.width(), 56.0 * u));
                fade(&painter, band, c.dark.gamma_multiply(0.75), Color32::TRANSPARENT, false);
            }
            painter.rect_stroke(place, 0.0, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            let region = last_place.map(|place| place.region.trim()).filter(|r| !r.is_empty());
            painter.circle_filled(egui::pos2(place.min.x + 30.0 * u, place.max.y - 30.0 * u), 7.0 * u, c.slab);
            painter.text(
                egui::pos2(place.min.x + 50.0 * u, place.max.y - 30.0 * u),
                egui::Align2::LEFT_CENTER,
                region.map_or_else(|| aurora_i18n::tr!("login-accounts-place-after-visit").to_string(), str::to_string),
                egui::FontId::proportional(24.0 * u),
                if region.is_some() { c.white } else { c.text_2 },
            );
            painter.text(
                egui::pos2(place.min.x + 20.0 * u, place.min.y + 16.0 * u),
                egui::Align2::LEFT_TOP,
                spaced(aurora_i18n::tr!("login-accounts-last-place")),
                egui::FontId::proportional(13.0 * u),
                if picture.is_some() { c.white } else { c.text_2 },
            );
            y = place.max.y + 44.0 * u;

            // the Log in plate
            let button = Rect::from_min_size(egui::pos2(column.min.x, y), egui::vec2(column.width(), 100.0 * u));
            let arrow = Rect::from_min_max(egui::pos2(button.max.x - 110.0 * u, button.min.y), button.max);
            let can = enabled && (account.is_none() || form.block_reason.is_none());
            let response = ui.interact(
                button,
                Id::unique("vulpex_login_plate"),
                if can { Sense::click() } else { Sense::hover() },
            );
            let lit = can && response.hovered();
            let dim = |color: Color32| if can { color } else { color.gamma_multiply(0.5) };
            painter.rect_filled(button, 0.0, dim(if lit { c.lit } else { c.white }));
            painter.rect_filled(arrow, 0.0, dim(if lit { c.slab_lit } else { c.slab }));
            let plate = match account {
                Some(_) => aurora_i18n::tr!("ui-login-log-in"),
                None => aurora_i18n::tr!("login-accounts-add"),
            };
            // as large as the plate allows, for a longer translation
            let room = arrow.min.x - button.min.x - 64.0 * u;
            let wide = painter.layout_no_wrap(plate.to_string(), display(58.0 * u), c.dark).size().x;
            let size = if wide > room { 58.0 * u * room / wide } else { 58.0 * u };
            painter.text(
                egui::pos2(button.min.x + 44.0 * u, button.center().y),
                egui::Align2::LEFT_CENTER,
                plate,
                display(size),
                c.dark,
            );
            let (ax, ay) = (arrow.center().x, arrow.center().y);
            let shaft = egui::Stroke::new(4.0 * u, c.white);
            painter.line_segment([egui::pos2(ax - 22.0 * u, ay), egui::pos2(ax + 22.0 * u, ay)], shaft);
            painter.line_segment([egui::pos2(ax + 6.0 * u, ay - 16.0 * u), egui::pos2(ax + 22.0 * u, ay)], shaft);
            painter.line_segment([egui::pos2(ax + 6.0 * u, ay + 16.0 * u), egui::pos2(ax + 22.0 * u, ay)], shaft);
            login_action = button;
            connect = can && response.clicked();
            y = button.max.y + 26.0 * u;

            // the keys
            let key = Rect::from_min_size(egui::pos2(column.min.x + 4.0 * u, y), egui::vec2(86.0 * u, 36.0 * u));
            painter.rect_stroke(key, 0.0, egui::Stroke::new(1.0, c.text_2), egui::StrokeKind::Inside);
            painter.text(
                key.center(),
                egui::Align2::CENTER_CENTER,
                aurora_i18n::tr!("vulpex-login-enter-key"),
                egui::FontId::proportional(17.0 * u),
                c.text,
            );
            painter.text(
                egui::pos2(key.max.x + 22.0 * u, key.center().y),
                egui::Align2::LEFT_CENTER,
                match account {
                    Some(_) => aurora_i18n::tr!("vulpex-login-keys-hint"),
                    None => aurora_i18n::tr!("vulpex-login-keys-hint-add"),
                },
                egui::FontId::proportional(18.0 * u),
                c.text_2,
            );
            if let Some(reason) = form.block_reason.filter(|_| account.is_some()) {
                let mut job =
                    egui::text::LayoutJob::simple(reason.to_string(), egui::FontId::proportional(18.0 * u), p.warn, column.width());
                job.wrap.max_rows = 3;
                let said = painter.layout_job(job);
                painter.galley(egui::pos2(column.min.x + 4.0 * u, key.max.y + 16.0 * u), said, p.warn);
            }

            // the bottom line
            painter.line_segment(
                [
                    egui::pos2(full.min.x + margin, bottom_line),
                    egui::pos2(full.max.x - margin, bottom_line),
                ],
                rule,
            );
        });
    if let Some((previous, account)) = edited {
        let grid_changed = previous.0 != account.uri;
        form.accounts[selected] = account.clone();
        if grid_changed {
            select(settings, form, selected);
        } else {
            account.apply(settings);
        }
        if std::env::var_os("AURORA_DEMO").is_none() {
            crate::login_accounts::replace(&mut form.accounts, &previous, account);
        }
    }
    if let Some(index) = choose {
        if index == form.accounts.len() {
            begin_adding(settings, form);
        } else {
            select(settings, form, index);
            if form.accounts.len() > 3 {
                centre(form, index, per_page);
            }
            form.selection_shown_for = Some(form.accounts[index].key());
        }
    }
    if !form.editing && !form.managing && !form.show_info && !form.busy && !crate::ui::grids::is_open(ctx) && !egui::Popup::is_any_open(ctx)
    {
        if !ctx.egui_wants_keyboard_input() && !form.accounts.is_empty() {
            let direction = ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                    1
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                    -1
                } else {
                    0
                }
            });
            if direction != 0 {
                let next = (selected as isize + direction).rem_euclid(form.accounts.len() as isize) as usize;
                select(settings, form, next);
                if form.accounts.len() > 3 {
                    centre(form, next, per_page);
                }
                form.selection_shown_for = Some(form.accounts[next].key());
            }
        }
        if (enter || connect) && form.accounts.is_empty() {
            begin_adding(settings, form);
        } else if (enter || connect) && form.block_reason.is_none() {
            form.pending_connect = Some(selected);
            form.pending_since = Some(ctx.input(|i| i.time));
        }
    }
    if let Some(index) = form.pending_connect.take()
        && form.accounts.get(index).is_some_and(|a| a.uri == settings.login_uri())
    {
        let now = ctx.input(|i| i.time);
        if ctx.will_discard() || now - form.pending_since.unwrap_or(now) < 0.25 {
            form.pending_connect = Some(index);
        } else if form.block_reason.is_none() && (!form.password.is_empty() || form.stored.is_some()) {
            let chosen = snapshot(
                ctx,
                egui::LayerId::new(egui::Order::Background, Id::unique("host_hero")),
                hero,
                login_action,
            );
            form.transition = Some(derez::Transition::new(ctx, chosen, Vec::new()));
            form.pending_since = None;
        } else {
            form.editing = true;
        }
    }
    let chrome_action = super::super::chrome::footer(ctx, p, icons, info, false, form);
    if !matches!(chrome_action, LoginAction::None) {
        action = chrome_action;
    }
    if (form.editing || (form.busy && form.adding)) && super::super::credentials_form::dialog(ctx, p, icons, settings, form, progress) {
        action = LoginAction::Login;
    }
    if form.managing {
        super::super::manager::show(ctx, p, icons, settings, form);
    }
    action
}
