// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterland.cpp, newview/llfloaterland.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's About Land (the default; Preferences › Aurora gives Firestorm's
//! nine tabs back, `Settings::classic_about_land`), the second design of
//! 2026-12-12: the window's own glass with the parcel's picture blurred
//! over its top quarter, a header (the region line, the parcel's name, what
//! the agent is to it, the pages and "View as") over three pages,
//! "Overview" for everyone (`overview.rs`), "Manage" for the settings and
//! "People and objects" for the lists (`manage.rs`, `people.rs`). Nothing
//! of Firestorm's floater is left out and the protocol is the same. Who
//! may manage the parcel can look at it as a visitor would, and on a
//! group's land as the group's officers would ("View as").

use super::manage::Section;
use super::{LandUi, Tab, View, manage, overview, people};
use crate::theme::Palette;
use crate::ui::sheet::icon_at;
use crate::ui::widgets;
use crate::world::World;
use aurora_net::groups::BuiltinRole;
use aurora_net::{GroupMembership, ParcelInfo};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Rect, Sense, Shape, Vec2, pos2, vec2};
use std::collections::HashMap;
use uuid::Uuid;

/// The pieces the pages share with the other redesigned windows.
pub(super) use crate::ui::sheet::{cover_uv, semibold};

/// The three pages of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Overview,
    Manage,
    People,
}

impl Page {
    pub(super) const ALL: [Page; 3] = [Page::Overview, Page::Manage, Page::People];

    /// Name of the page for AURORA_DEMO_LAND, whatever the language.
    pub(super) fn key(self) -> &'static str {
        match self {
            Page::Overview => "overview",
            Page::Manage => "manage",
            Page::People => "people",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Page::Overview => aurora_i18n::tr!("ui-land-overview-tab"),
            Page::Manage => aurora_i18n::tr!("ui-land-overview-manage-tab"),
            Page::People => aurora_i18n::tr!("ui-land-people-tab"),
        }
    }

    /// Where a tab of the classic window went: its page, and on "Manage"
    /// its section (the covenant is a card of the overview).
    pub(super) fn of(tab: Tab) -> (Page, Option<Section>) {
        match tab {
            Tab::Covenant => (Page::Overview, None),
            Tab::General => (Page::Manage, Some(Section::General)),
            Tab::Objects => (Page::Manage, Some(Section::Objects)),
            Tab::Options => (Page::Manage, Some(Section::Options)),
            Tab::Media | Tab::Sound => (Page::Manage, Some(Section::Media)),
            Tab::Access => (Page::Manage, Some(Section::Access)),
            Tab::Experiences => (Page::Manage, Some(Section::Experiences)),
            Tab::Environment => (Page::Manage, Some(Section::Environment)),
        }
    }
}

/// Default size: the mockup's full size.
pub(super) const SIZE: Vec2 = Vec2::new(1240.0, 880.0);
pub(super) const MIN_SIZE: Vec2 = Vec2::new(740.0, 600.0);

/// The three layouts of the mockup (1240, 1000 and 740 px wide).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Size {
    Full,
    Medium,
    Compact,
}

impl Size {
    /// The layout for a window `width` wide.
    pub(super) fn of(width: f32) -> Size {
        if width > 1120.0 {
            Size::Full
        } else if width > 880.0 {
            Size::Medium
        } else {
            Size::Compact
        }
    }
}

/// "View as": someone else than the agent the window is drawn for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Preview {
    /// A member of the owning group in its Officers role.
    Officer,
    /// Someone without any right on the parcel.
    Visitor,
}

/// What the agent is to the parcel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// Their own land, or for a group's land a member holding every power
    /// of the group (its Owners role).
    Owner,
    /// A member of the owning group with some of its land powers.
    Officer,
    /// They can change nothing: they see what a visitor sees.
    Visitor,
}

/// isParcelModifiableByAgent with any power, as the lock banner of
/// "Manage" says it.
pub(super) fn role(v: &View) -> Role {
    let Some(parcel) = v.parcel.as_ref() else {
        return Role::Visitor;
    };
    if manage::lock_banner(v, None, "").is_some() {
        return Role::Visitor;
    }
    if parcel.owner_id == v.agent || v.god {
        return Role::Owner;
    }
    // a group's Owners role holds every power (GP_ALL_POWERS)
    let all = v.groups.iter().any(|g| g.id == parcel.group_id && g.powers == u64::MAX);
    if parcel.is_group_owned && all { Role::Owner } else { Role::Officer }
}

/// The powers of the group's Officers role: the role named so, else the
/// role holding the most powers after the Owners one. None until the
/// group's roles arrive (they are asked here), and for a group without
/// such a role.
pub(super) fn officer_powers(world: &mut World, group: Uuid) -> Option<u64> {
    let complete = world.group_data.get(&group).is_some_and(|g| g.roles_complete);
    if !complete {
        world.group_data.request_roles(group);
        return None;
    }
    let roles = &world.group_data.get(&group)?.roles;
    officers_of(roles.values().map(|r| (r.id, r.name.as_str(), r.powers)))
}

/// `officer_powers` on a role list: (id, name, powers).
pub(super) fn officers_of<'a>(roles: impl Iterator<Item = (Uuid, &'a str, u64)>) -> Option<u64> {
    let mut best: Option<u64> = None;
    for (id, name, powers) in roles {
        match BuiltinRole::of(name) {
            Some(BuiltinRole::Officers) => return Some(powers),
            Some(BuiltinRole::Owners | BuiltinRole::Everyone) => continue,
            None if id.is_nil() || powers == u64::MAX => continue,
            None => {
                if best.is_none_or(|b| powers.count_ones() > b.count_ones()) {
                    best = Some(powers);
                }
            }
        }
    }
    best
}

/// The choices of "View as", the agent's own first (None): only for who
/// may change something; the officers' view on a group's land only, for
/// its owners, once the Officers role is known.
pub(super) fn choices(parcel: &ParcelInfo, role: Role, officers_known: bool) -> Vec<Option<Preview>> {
    match role {
        Role::Visitor => Vec::new(),
        Role::Owner if parcel.is_group_owned && officers_known => vec![None, Some(Preview::Officer), Some(Preview::Visitor)],
        _ => vec![None, Some(Preview::Visitor)],
    }
}

/// The same parcel seen by someone without any right on it.
pub(super) fn as_visitor(v: &View) -> View {
    View {
        agent: Uuid::max(),
        groups: Vec::new(),
        god: false,
        // nor the estate's rights (sale, release of the estate's land)
        region: v.region.clone().map(|r| super::RegionView {
            estate_manager: false,
            ..r
        }),
        ..v.clone()
    }
}

/// The same parcel seen by a member of its group with `powers` alone.
pub(super) fn as_officer(v: &View, powers: u64) -> View {
    let group = v.parcel.as_ref().map_or(Uuid::nil(), |p| p.group_id);
    View {
        agent: Uuid::max(),
        groups: vec![GroupMembership {
            id: group,
            name: String::new(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }],
        god: false,
        region: v.region.clone().map(|r| super::RegionView {
            estate_manager: false,
            ..r
        }),
        ..v.clone()
    }
}

/// What the window draws with, besides the parcel.
pub(super) struct Pictures<'a> {
    /// Textures by asset (the parcel snapshot).
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    /// Profile pictures by resident.
    pub avatars: &'a HashMap<Uuid, egui::TextureHandle>,
}

/// The band's share of the window's height.
const BAND: f32 = 0.25;
/// Its rows: the fade is drawn in this many steps.
const BAND_ROWS: usize = 16;

/// The band's opacity `t` of the way down: 60 % at the top, then
/// 0.6 (1 − t)², nothing at the bottom (the mockup's round 20).
pub(super) fn band_alpha(t: f32) -> f32 {
    0.6 * (1.0 - t.clamp(0.0, 1.0)).powi(2)
}

/// The shade behind the name `x` of the way across the band: 55 % at the
/// left edge, 30 % at 40 %, nothing from 75 %.
pub(super) fn shade_alpha(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.4 {
        0.55 - 0.25 * x / 0.4
    } else if x < 0.75 {
        0.3 * (0.75 - x) / 0.35
    } else {
        0.0
    }
}

/// Width of the band's blurred picture: enough for a smooth blur across
/// the window, small enough to make at once when the picture arrives.
const BAND_SIDE: usize = 96;

/// The parcel's picture made into the band: shrunk to `BAND_SIDE` pixels
/// across (an average of the pixels each one covers), blurred by three
/// box passes (close to a Gaussian of 2.5 px, the mockup's blur at the
/// window's width) and saturated by 1.2 as the mockup's filter.
pub(crate) fn band_image(w: usize, h: usize, rgba: &[u8]) -> egui::ColorImage {
    let (w, h) = (w.max(1), h.max(1));
    let bw = BAND_SIDE;
    let bh = ((BAND_SIDE * h) as f32 / w as f32).round().clamp(1.0, BAND_SIDE as f32 * 2.0) as usize;
    let mut px = vec![[0.0_f32; 3]; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let (x0, x1) = (bx * w / bw, ((bx + 1) * w / bw).max(bx * w / bw + 1).min(w));
            let (y0, y1) = (by * h / bh, ((by + 1) * h / bh).max(by * h / bh + 1).min(h));
            let mut sum = [0.0_f32; 3];
            let mut n = 0.0_f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    // weighed by its alpha: a see-through part is dark,
                    // as the picture shows on the window's dark card
                    if let Some(c) = rgba.get(i..i + 4) {
                        let a = f32::from(c[3]) / 255.0;
                        for k in 0..3 {
                            sum[k] += f32::from(c[k]) * a;
                        }
                        n += 1.0;
                    }
                }
            }
            px[by * bw + bx] = sum.map(|v| v / n.max(1.0));
        }
    }
    for _ in 0..3 {
        px = box_pass(&px, bw, bh, 2, true);
        px = box_pass(&px, bw, bh, 2, false);
    }
    let mut out = Vec::with_capacity(bw * bh * 4);
    for c in px {
        let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        for v in c {
            out.push((luma + (v - luma) * 1.2).round().clamp(0.0, 255.0) as u8);
        }
        out.push(255);
    }
    egui::ColorImage::from_rgba_unmultiplied([bw, bh], &out)
}

/// One box blur of `radius` along the rows (`across`) or the columns, the
/// edges repeated.
fn box_pass(px: &[[f32; 3]], w: usize, h: usize, radius: i64, across: bool) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0_f32; 3]; px.len()];
    let n = (2 * radius + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0_f32; 3];
            for d in -radius..=radius {
                let (sx, sy) = if across {
                    ((x as i64 + d).clamp(0, w as i64 - 1) as usize, y)
                } else {
                    (x, (y as i64 + d).clamp(0, h as i64 - 1) as usize)
                };
                let c = px[sy * w + sx];
                for k in 0..3 {
                    sum[k] += c[k];
                }
            }
            out[y * w + x] = sum.map(|v| v / n);
        }
    }
    out
}

/// The band's two meshes over `rect` (the window's rect): the blurred
/// picture (`tex`, cut to cover the band) and the shade over its left, both
/// fading downwards. They stay inside the window's 1 px border, so its
/// smooth edge still shows, follow the round of its top corners (`radius`)
/// row by row, and end in a 1 px fringe that fades to nothing: meshes have
/// no anti-aliasing of their own, the fringe is theirs.
fn band_meshes(p: &Palette, rect: Rect, tex: egui::TextureId, tex_size: [usize; 2], radius: f32) -> [Mesh; 2] {
    let full = rect;
    let rect = Rect::from_min_max(rect.min + vec2(BORDER, BORDER), pos2(rect.right() - BORDER, rect.bottom()));
    let r = (radius - BORDER).max(0.0);
    let uv = cover_uv(tex_size[0], tex_size[1], full.size());
    let uv_at = |pos: Pos2| {
        let f = (pos - full.min) / full.size();
        pos2(uv.min.x + f.x * uv.width(), uv.min.y + f.y * uv.height())
    };
    // the rows: the fringe above, the round of the corners, then the fade
    let mut rows: Vec<(f32, bool)> = vec![(rect.top() - 1.0, true)];
    if r > 0.0 {
        rows.extend((0..CORNER_ROWS).map(|k| (rect.top() + r * k as f32 / CORNER_ROWS as f32, false)));
    }
    rows.extend(
        (0..=BAND_ROWS)
            .map(|i| rect.top() + i as f32 / BAND_ROWS as f32 * rect.height())
            .filter(|y| *y >= rect.top() + r)
            .map(|y| (y, false)),
    );
    // how far in the corner's round is at `y`
    let inset = |y: f32| {
        let dy = rect.top() + r - y;
        if dy <= 0.0 { 0.0 } else { r - (r * r - dy * dy).max(0.0).sqrt() }
    };
    let mut picture = Mesh::with_texture(tex);
    let mut shade = Mesh::default();
    for (y, fringe_row) in &rows {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        let a = if *fringe_row { 0.0 } else { band_alpha(t) };
        let (l, rr) = (rect.left() + inset(*y), rect.right() - inset(*y));
        let mid = |f: f32| (rect.left() + f * rect.width()).clamp(l, rr);
        let cols = [
            (l - 1.0, true),
            (l, false),
            (mid(0.4), false),
            (mid(0.75), false),
            (rr, false),
            (rr + 1.0, true),
        ];
        for (x, fringe_col) in cols {
            let alpha = if fringe_col { 0.0 } else { a };
            let pos = pos2(x, *y);
            let f = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            picture.vertices.push(Vertex {
                pos,
                uv: uv_at(pos),
                color: widgets::PICTURE_TINT.gamma_multiply(alpha),
            });
            shade.vertices.push(Vertex {
                pos,
                uv: WHITE_UV,
                color: p.navy.gamma_multiply(alpha / 0.6 * shade_alpha(f)),
            });
        }
    }
    let n = 6u32;
    for i in 0..rows.len() as u32 - 1 {
        for j in 0..n - 1 {
            let (a, b) = (i * n + j, i * n + j + 1);
            let (c, d) = (a + n, b + n);
            for m in [&mut picture, &mut shade] {
                m.add_triangle(a, b, d);
                m.add_triangle(a, d, c);
            }
        }
    }
    [picture, shade]
}

/// The window's border the band leaves showing.
const BORDER: f32 = 1.0;
/// The rows that draw the round of a top corner.
const CORNER_ROWS: usize = 6;

/// The parcel's picture blurred over the top quarter of the window, title
/// bar included (`Floater::backdrop`), once `App::land_band` has made it.
fn band(ui: &egui::Ui, p: &Palette, s: &mut LandUi, parcel: &ParcelInfo) {
    if parcel.snapshot_id.is_nil() {
        return;
    }
    s.wanted_images.insert(parcel.snapshot_id);
    s.band_source = Some(parcel.snapshot_id);
    let Some((slot, window)) = widgets::floater_backdrop(ui) else {
        return;
    };
    let Some((_, tex)) = s.band.as_ref().filter(|(id, _)| *id == parcel.snapshot_id) else {
        return;
    };
    let rect = Rect::from_min_size(window.min, vec2(window.width(), window.height() * BAND));
    let radius = f32::from(ui.visuals().window_corner_radius.nw);
    let [picture, shade] = band_meshes(p, rect, tex.id(), tex.size(), radius);
    let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(window);
    painter.set(slot, Shape::Vec(vec![Shape::mesh(picture), Shape::mesh(shade)]));
}

/// One choice of a switch: its icon, its label and its tooltip.
struct Choice<'a> {
    icon: Option<&'a str>,
    label: &'a str,
    tip: &'a str,
}

/// The switch of the pages and of "View as": a glass groove, a lit face
/// that slides to the choice (amber while `warn`: a preview), the labels
/// or the icons alone (`labels`). The choice clicked, if any.
#[allow(clippy::too_many_arguments)]
fn switch(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: Rect,
    id: egui::Id,
    choices: &[Choice],
    lit: usize,
    warn: bool,
    labels: bool,
) -> Option<usize> {
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, p.field.gamma_multiply(0.6));
    let n = choices.len().max(1) as f32;
    let inner = rect.shrink(2.0);
    let cell_w = inner.width() / n;
    let at = ui.ctx().animate_value_with_time(id, lit as f32, 0.24);
    let knob = Rect::from_min_size(pos2(inner.left() + at * cell_w, inner.top()), vec2(cell_w, inner.height()));
    if warn {
        ui.painter().rect(
            knob,
            radius,
            p.amber.gamma_multiply(0.22),
            egui::Stroke::new(1.0, p.amber.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_filled(knob, radius, p.ink.gamma_multiply(0.16));
    }
    let mut clicked = None;
    for (i, c) in choices.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(inner.left() + i as f32 * cell_w, inner.top()), vec2(cell_w, inner.height()));
        let resp = ui.interact(cell, id.with(i), Sense::click());
        let on = i == lit;
        let ink = if on && warn {
            p.amber
        } else if on || resp.hovered() {
            p.ink
        } else {
            p.ink.lerp_to_gamma(p.muted, 0.45)
        };
        let galley = labels.then(|| {
            let job = if on {
                semibold(ui, c.label, 12.5, ink)
            } else {
                egui::text::LayoutJob::simple_singleline(c.label.to_owned(), egui::FontId::proportional(12.5), ink)
            };
            ui.painter().layout_job(job)
        });
        let icon_w = if c.icon.is_some() { 14.0 } else { 0.0 };
        let gap = if c.icon.is_some() && galley.is_some() { 6.0 } else { 0.0 };
        let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
        let left = cell.center().x - (icon_w + gap + text_w) / 2.0;
        if let Some(icon) = c.icon {
            icon_at(ui, icon, pos2(left + 7.0, cell.center().y), 13.0, ink);
        }
        if let Some(g) = galley {
            let pos = widgets::row_text_origin(ui.painter(), &g, left + icon_w + gap, cell.center().y);
            ui.painter().galley(pos, g, ink);
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, c.label));
        let resp = if c.tip.is_empty() { resp } else { resp.on_hover_text(c.tip) };
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// The width a switch needs for its `choices`, each as wide as the widest.
fn switch_width(ui: &egui::Ui, choices: &[Choice], labels: bool, pad: f32) -> f32 {
    let widest = choices
        .iter()
        .map(|c| {
            let text = if labels {
                ui.painter().layout_job(semibold(ui, c.label, 12.5, Color32::PLACEHOLDER)).size().x
            } else {
                0.0
            };
            let icon = if c.icon.is_some() { 14.0 } else { 0.0 };
            let gap = if c.icon.is_some() && labels { 6.0 } else { 0.0 };
            icon + gap + text + pad * 2.0
        })
        .fold(0.0, f32::max);
    widest * choices.len() as f32 + 4.0
}

/// A line of text over the band, drawn once and crisp, on a soft dark
/// halo that keeps it readable on any picture: the mockup's text shadow
/// without copies of the glyphs (copies thicken and blur small text).
fn shadowed(ui: &egui::Ui, p: &Palette, galley: std::sync::Arc<egui::Galley>, pos: Pos2, ink: Color32) {
    let ink_rect = galley.mesh_bounds.translate(pos.to_vec2());
    let size = galley.size().y;
    scrim(ui, p, ink_rect, size);
    ui.painter().galley(pos, galley, ink);
}

/// The halo under text of `size` px covering `rect`: dark at its middle,
/// fading to nothing over about its height around it, with an eased edge
/// (two rings) so that no border shows.
fn scrim(ui: &egui::Ui, p: &Palette, rect: Rect, size: f32) {
    if !rect.is_finite() || rect.width() <= 0.0 {
        return;
    }
    let reach = (size * 1.2).clamp(10.0, 36.0);
    // eased: the alpha falls as (1 - s)² over five rings, so the halo has
    // no edge to see
    let rings: Vec<(Rect, f32)> = (0..=5)
        .map(|i| {
            let s = i as f32 / 5.0;
            (
                rect.expand2(vec2(reach * s.max(0.08), reach * s * 0.8)),
                SCRIM_ALPHA * (1.0 - s).powi(2),
            )
        })
        .collect();
    ui.painter().add(Shape::mesh(scrim_mesh(p.navy, &rings)));
}

/// How dark the halo is at its middle.
const SCRIM_ALPHA: f32 = 0.3;

/// Nested rectangles, each with its alpha, as one mesh: a filled core and a
/// band between each ring and the next, the alpha blending across it.
pub(super) fn scrim_mesh(color: Color32, rings: &[(Rect, f32)]) -> Mesh {
    let mut mesh = Mesh::default();
    let corners = |r: Rect| [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    for (rect, a) in rings {
        for c in corners(*rect) {
            mesh.vertices.push(Vertex {
                pos: c,
                uv: WHITE_UV,
                color: color.gamma_multiply(*a),
            });
        }
    }
    if rings.is_empty() {
        return mesh;
    }
    // the core
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    // each band: four quads from ring i to ring i + 1
    for ring in 0..rings.len() as u32 - 1 {
        let i = ring * 4;
        let o = i + 4;
        for side in 0..4u32 {
            let (a, b) = (i + side, i + (side + 1) % 4);
            let (c, d) = (o + (side + 1) % 4, o + side);
            mesh.indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    mesh
}

/// What the agent is to the parcel, in words (the line under the name).
fn acting_line(v: &View, world: &mut World, parcel: &ParcelInfo, role: Role, preview: Option<Preview>, group: &str) -> String {
    match preview {
        Some(Preview::Visitor) => return aurora_i18n::tr!("ui-land-head-previewing-visitor").to_owned(),
        Some(Preview::Officer) => return aurora_i18n::tr!("ui-land-head-previewing-officer", group = group.to_owned()),
        None => {}
    }
    let line = if parcel.owner_id.is_nil() {
        aurora_i18n::tr!("ui-land-overview-public-land").to_owned()
    } else if parcel.owner_id == v.agent {
        if parcel.group_id.is_nil() || group.is_empty() {
            aurora_i18n::tr!("ui-land-head-you-own").to_owned()
        } else {
            aurora_i18n::tr!("ui-land-head-you-own-shared", group = group.to_owned())
        }
    } else if parcel.is_group_owned && role == Role::Owner {
        aurora_i18n::tr!("ui-land-head-managing-owner", group = group.to_owned())
    } else if parcel.is_group_owned && role == Role::Officer {
        aurora_i18n::tr!("ui-land-head-managing-officer", group = group.to_owned())
    } else {
        let owner = if parcel.is_group_owned {
            group.to_owned()
        } else {
            world.social.want_name(parcel.owner_id);
            world.social.name_in(crate::world::names::NameScope::Roster, &parcel.owner_id)
        };
        aurora_i18n::tr!("ui-land-head-visiting", owner = owner)
    };
    if parcel.status == aurora_net::land::OS_LEASE_PENDING {
        format!("{line} · {}", aurora_i18n::tr!("ui-land-general-sale-pending"))
    } else {
        line
    }
}

/// The room added at each side of the window's body, inside its margin.
const SIDE: f32 = 6.0;

/// The header's height in each layout (compact: one row, and the preview's
/// words under it while previewing).
fn head_height(size: Size, previewing: bool) -> f32 {
    match size {
        Size::Full | Size::Medium => HEAD_STACK + HEAD_BOTTOM,
        Size::Compact if previewing => 66.0,
        Size::Compact => 46.0,
    }
}

/// The words of the full header from the region line to the acting line
/// (18 + 4 + the name's line + 4 + 20): the header is no taller, so no
/// empty band sits under the title bar.
const HEAD_STACK: f32 = 18.0 + 4.0 + 36.0 * 1.25 + 4.0 + 20.0;
/// Room under the acting line, before the page.
const HEAD_BOTTOM: f32 = 4.0;

/// The parcel's name, a line it fits in (smaller in the narrower layouts).
fn name_size(size: Size) -> f32 {
    match size {
        Size::Full => 36.0,
        Size::Medium => 32.0,
        Size::Compact => 25.0,
    }
}

/// What the header was asked: a page, and who to look at the parcel as.
struct HeadChoice {
    page: Option<Page>,
    view_as: Option<Option<Preview>>,
}

/// The header under the title bar: the region line (rating, region, area),
/// the name, what the agent is to the parcel; at the right the pages and
/// "View as" (`choices`, the agent's own first).
#[allow(clippy::too_many_arguments)]
fn header(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    parcel: &ParcelInfo,
    size: Size,
    role: Role,
    pages: &[Page],
    choices: &[Option<Preview>],
    group: &str,
) -> HeadChoice {
    let preview = s.view_as;
    // renamed in place by who may (GP_LAND_CHANGE_IDENTITY), as the
    // Visibility section's name field, never while previewing
    let editable = preview.is_none() && v.can(crate::world::land::powers::LAND_CHANGE_IDENTITY);
    let full = ui.available_rect_before_wrap();
    let head = Rect::from_min_size(full.min, vec2(full.width(), head_height(size, preview.is_some())));
    ui.allocate_rect(head, Sense::hover());
    let mut out = HeadChoice { page: None, view_as: None };

    let page_choices: Vec<Choice> = pages
        .iter()
        .map(|pg| Choice {
            icon: None,
            label: pg.label(),
            tip: "",
        })
        .collect();
    let lit_page = pages.iter().position(|pg| *pg == s.page).unwrap_or(0);
    let own_label = match role {
        Role::Owner => aurora_i18n::tr!("common-owner"),
        _ => aurora_i18n::tr!("ui-land-overview-officer"),
    };
    let as_choices: Vec<Choice> = choices
        .iter()
        .map(|c| match c {
            None => Choice {
                icon: Some(if role == Role::Owner { "crown-filled" } else { "users-group" }),
                label: own_label,
                tip: aurora_i18n::tr!("ui-land-head-view-as-me-tip"),
            },
            Some(Preview::Officer) => Choice {
                icon: Some("users-group"),
                label: aurora_i18n::tr!("ui-land-overview-officer"),
                tip: aurora_i18n::tr!("ui-land-head-view-as-officer-tip"),
            },
            Some(Preview::Visitor) => Choice {
                icon: Some("world-filled"),
                label: aurora_i18n::tr!("ui-land-overview-visitor"),
                tip: aurora_i18n::tr!("ui-land-overview-view-as-tip"),
            },
        })
        .collect();
    let lit_as = choices.iter().position(|c| *c == preview).unwrap_or(0);
    let soft = p.ink.lerp_to_gamma(p.muted, 0.3);
    let line_ink = if preview.is_some() { p.amber } else { soft };
    let line_icon = if preview.is_some() { "eye-filled" } else { "user-filled" };
    let line_text = acting_line(v, world, parcel, role, preview, group);

    if size == Size::Compact {
        let row = Rect::from_min_size(head.min, vec2(head.width(), 40.0));
        // at the right: the view-as icons, then the pages
        let mut right = row.right();
        if !as_choices.is_empty() {
            let w = switch_width(ui, &as_choices, false, 9.0);
            let r = Rect::from_min_size(pos2(right - w, row.center().y - 15.0), vec2(w, 30.0));
            if let Some(i) = switch(
                ui,
                p,
                r,
                ui.scope_id().with("land-view-as"),
                &as_choices,
                lit_as,
                preview.is_some(),
                false,
            ) {
                out.view_as = Some(choices[i]);
            }
            right = r.left() - 10.0;
        }
        let w = switch_width(ui, &page_choices, true, 8.0);
        let r = Rect::from_min_size(pos2(right - w, row.center().y - 17.0), vec2(w, 34.0));
        if let Some(i) = switch(ui, p, r, ui.scope_id().with("land-pages"), &page_choices, lit_page, false, true) {
            out.page = Some(pages[i]);
        }
        let name_w = (r.left() - 16.0 - row.left()).max(40.0);
        let name_rect = Rect::from_min_size(pos2(row.left(), row.center().y - 18.0), vec2(name_w, 36.0));
        name(ui, p, s, world, parcel, name_rect, name_size(size), editable);
        if preview.is_some() {
            let line = Rect::from_min_size(pos2(head.left(), row.bottom() + 2.0), vec2(head.width(), 18.0));
            acting(ui, p, line, line_icon, &line_text, line_ink);
        }
        return out;
    }

    // at the right: the pages, "View as" under them
    let tabs_w = switch_width(ui, &page_choices, true, 14.0).max(if size == Size::Full { 380.0 } else { 310.0 });
    let bottom = head.bottom() - HEAD_BOTTOM;
    let as_row = Rect::from_min_max(pos2(head.right() - tabs_w, bottom - 26.0), pos2(head.right(), bottom));
    let tabs = Rect::from_min_size(pos2(head.right() - tabs_w, as_row.top() - 8.0 - 34.0), vec2(tabs_w, 34.0));
    if let Some(i) = switch(ui, p, tabs, ui.scope_id().with("land-pages"), &page_choices, lit_page, false, true) {
        out.page = Some(pages[i]);
    }
    let mut left_room = tabs.left();
    if !as_choices.is_empty() {
        let w = switch_width(ui, &as_choices, true, 9.0);
        let r = Rect::from_min_size(pos2(as_row.right() - w, as_row.top()), vec2(w, 26.0));
        if let Some(i) = switch(
            ui,
            p,
            r,
            ui.scope_id().with("land-view-as"),
            &as_choices,
            lit_as,
            preview.is_some(),
            true,
        ) {
            out.view_as = Some(choices[i]);
        }
        let caps = caps_galley(ui, aurora_i18n::tr!("ui-land-overview-view-as"), 11.0, soft);
        let pos = widgets::row_text_origin(ui.painter(), &caps, r.left() - 12.0 - caps.size().x, r.center().y);
        left_room = left_room.min(pos.x);
        shadowed(ui, p, caps, pos, soft);
    }

    // at the left: the region line, the name, what the agent is to it
    let left = Rect::from_min_max(head.min, pos2(left_room - 20.0, bottom));
    let line = Rect::from_min_max(pos2(left.left(), bottom - 20.0), pos2(left.right(), bottom));
    acting(ui, p, line, line_icon, &line_text, line_ink);
    let name_h = name_size(size) * 1.25;
    let name_rect = Rect::from_min_max(pos2(left.left(), line.top() - 4.0 - name_h), pos2(left.right(), line.top() - 4.0));
    name(ui, p, s, world, parcel, name_rect, name_size(size), editable);
    let region_rect = Rect::from_min_max(
        pos2(left.left(), name_rect.top() - 4.0 - 18.0),
        pos2(left.right(), name_rect.top() - 4.0),
    );
    region_line(ui, p, v, parcel, region_rect, soft);
    out
}

/// The parcel's name in large over the band: a field without a frame for
/// who may rename it (committed as the Visibility section's field is, on
/// Enter or when the focus leaves), else a label whose whole text shows on
/// hover and that a right click copies, as Firestorm's read-only name
/// field selects and copies (#5416).
#[allow(clippy::too_many_arguments)]
fn name(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &mut World, parcel: &ParcelInfo, rect: Rect, size: f32, editable: bool) {
    let family = crate::ui::fonts::semibold(ui.ctx());
    if editable {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let font = egui::FontId::new(size, family);
        // the halo of the read-only name, under the field's text
        let text_w = ui
            .painter()
            .layout_no_wrap(s.name.text.clone(), font.clone(), p.ink)
            .size()
            .x
            .min(rect.width());
        if text_w > 0.0 {
            let ink = Rect::from_center_size(pos2(rect.left() + text_w / 2.0, rect.center().y), vec2(text_w, size * 0.72));
            scrim(ui, p, ink, size);
        }
        let r = widgets::restricted_text_field(&mut child, true, &mut s.name.text, widgets::TextPolicy::PrintableNoPipe, |b, _| {
            egui::TextEdit::singleline(b)
                .desired_width(rect.width())
                .char_limit(63)
                .font(font.clone())
                .text_color(p.ink)
                .frame(egui::Frame::NONE)
        })
        .on_hover_text(aurora_i18n::tr!("ui-land-head-rename-tip"));
        // a fine line under it says it can be changed
        if r.hovered() || r.has_focus() {
            let y = r.rect.bottom() - 2.0;
            let ink = if r.has_focus() {
                p.violet_light
            } else {
                p.ink.gamma_multiply(0.35)
            };
            ui.painter().hline(r.rect.x_range(), y, egui::Stroke::new(1.0, ink));
        }
        let pending = s.name.after(&r);
        s.apply_name(world, pending);
        return;
    }
    let font = crate::ui::fonts::semibold_format(&family, size, p.ink);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &parcel.name,
        0.0,
        egui::TextFormat {
            extra_letter_spacing: -size * 0.011,
            ..font
        },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let pos = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    let shown = Rect::from_min_size(pos, galley.size());
    shadowed(ui, p, galley, pos, p.ink);
    let r = ui
        .interact(shown, ui.scope_id().with("land-name"), Sense::click())
        .on_hover_text(parcel.name.clone());
    if r.secondary_clicked() {
        ui.ctx().copy_text(parcel.name.clone());
    }
}

/// Small capitals spread apart (the mockup's captions).
pub(super) fn caps_galley(ui: &egui::Ui, text: &str, size: f32, ink: Color32) -> std::sync::Arc<egui::Galley> {
    let font = crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(ui.ctx()), size, ink);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &text.to_uppercase(),
        0.0,
        egui::TextFormat {
            extra_letter_spacing: size * 0.12,
            ..font
        },
    );
    ui.painter().layout_job(job)
}

/// The line under the name: an icon and what the agent is to the parcel.
fn acting(ui: &egui::Ui, p: &Palette, rect: Rect, icon: &str, text: &str, ink: Color32) {
    icon_at(ui, icon, pos2(rect.left() + 7.0, rect.center().y), 13.0, ink);
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(13.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 22.0);
    let galley = ui.painter().layout_job(job);
    let pos = widgets::row_text_origin(ui.painter(), &galley, rect.left() + 21.0, rect.center().y);
    shadowed(ui, p, galley, pos, ink);
}

/// The region line over the name: the rating, the region and the area; the
/// region opens Region / Estate when the agent is in it.
fn region_line(ui: &mut egui::Ui, p: &Palette, v: &View, parcel: &ParcelInfo, rect: Rect, ink: Color32) {
    let mut x = rect.left();
    if let Some(r) = v.region.as_ref() {
        let name = crate::ui::bars::maturity_name(r.sim_access);
        if !name.is_empty() {
            let badge = Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(16.0));
            widgets::paint_maturity_badge(ui.painter(), p, name, badge, widgets::inner_radius(ui.visuals()));
            x = badge.right() + 9.0;
        }
    }
    let region = v.region.as_ref().map_or("", |r| r.name.as_str());
    let area = format!("{} m²", aurora_i18n::integer(i64::from(parcel.area)));
    let text = if region.is_empty() { area } else { format!("{region} · {area}") };
    let galley = caps_galley(ui, &text, 11.0, ink);
    let pos = widgets::row_text_origin(ui.painter(), &galley, x, rect.center().y);
    let shown = Rect::from_min_size(pos, galley.size());
    shadowed(ui, p, galley, pos, ink);
    if v.same_region
        && ui
            .interact(shown, ui.scope_id().with("land-region"), Sense::click())
            .on_hover_text(aurora_i18n::tr!("ui-land-head-region-tip"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        crate::ui::region::request_open(ui.ctx());
    }
}

/// The window's body. True when the saved music streams changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    pics: &Pictures,
    streams: &mut Vec<String>,
    has_xp: bool,
) -> bool {
    // "View as" stays while no parcel is known (the window's first
    // frames): the choices below drop it once one is
    let Some(parcel) = v.parcel.clone() else {
        super::no_selection(ui, p);
        return false;
    };
    let width = widgets::floater_backdrop(ui).map_or(ui.available_width() + 24.0, |(_, r)| r.width());
    let size = Size::of(width);
    band(ui, p, s, &parcel);
    // a little more room at the sides than the window's own margin: the
    // band's picture runs to the edges, the words and cards stand off it
    let room = ui.available_rect_before_wrap();
    let inner = Rect::from_min_max(pos2(room.left() + SIDE, room.top()), pos2(room.right() - SIDE, room.bottom()));
    ui.allocate_rect(room, Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(*ui.layout()));
    let ui = &mut child;

    let me = role(v);
    let officers = if me == Role::Owner && parcel.is_group_owned {
        officer_powers(world, parcel.group_id)
    } else {
        None
    };
    let choices = choices(&parcel, me, officers.is_some());
    // the officers' view waits for the group's roles (nothing of the role
    // is shown meanwhile); any other choice not offered goes back to the
    // agent's own
    let roles_pending = me == Role::Owner
        && parcel.is_group_owned
        && officers.is_none()
        && world.group_data.get(&parcel.group_id).is_none_or(|g| !g.roles_complete);
    if !choices.contains(&s.view_as) && !(s.view_as == Some(Preview::Officer) && roles_pending) {
        s.view_as = None;
    }
    let shown = match (s.view_as, officers) {
        (Some(Preview::Visitor), _) => as_visitor(v),
        (Some(Preview::Officer), powers) => as_officer(v, powers.unwrap_or(0)),
        _ => v.clone(),
    };
    // People and objects for who may manage something there
    let pages: Vec<Page> = Page::ALL
        .into_iter()
        .filter(|pg| *pg != Page::People || role(&shown) != Role::Visitor)
        .collect();
    if !pages.contains(&s.page) {
        s.page = Page::Overview;
    }
    let groups = world.groups.groups.clone();
    let group = (!parcel.group_id.is_nil())
        .then(|| world.land.group_name(&parcel.group_id, &groups))
        .flatten()
        // a group's name may end in spaces: none before the next words
        .map(|g| g.trim().to_owned())
        .unwrap_or_default();

    let before = (s.page, s.view_as);
    let asked = header(ui, p, s, v, world, &parcel, size, me, &pages, &choices, &group);
    if let Some(page) = asked.page {
        s.page = page;
    }
    if let Some(view_as) = asked.view_as {
        s.view_as = view_as;
        // nothing of People for a visitor
        if view_as == Some(Preview::Visitor) && s.page == Page::People {
            s.page = Page::Overview;
        }
    }
    s.commit_name_for_transition(before.0, before.1, world);
    if (s.page, s.view_as) != before {
        ui.ctx().request_repaint();
    }
    ui.add_space(if size == Size::Compact { 6.0 } else { 8.0 });
    let mut streams_changed = false;
    let manages = me != Role::Visitor && s.view_as.is_none();
    match s.page {
        Page::Overview => overview::show(ui, p, s, &shown, world, pics, size, manages),
        Page::Manage => {
            let preview = s.view_as;
            streams_changed = manage::show(ui, p, s, &shown, world, pics, streams, preview, has_xp, size);
        }
        Page::People => {
            let preview = s.view_as.is_some();
            people::show(ui, p, s, &shown, world, pics, preview, size);
        }
    }
    streams_changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::land::powers;

    #[test]
    fn every_classic_tab_has_a_place() {
        for tab in Tab::ALL {
            let (page, section) = Page::of(tab);
            if tab == Tab::Covenant {
                assert_eq!(page, Page::Overview, "the covenant is a card of the overview");
            } else {
                assert_eq!(page, Page::Manage, "{tab:?}");
                assert!(section.is_some(), "{tab:?} has its section");
            }
        }
        assert_eq!(Page::of(Tab::Options).1, Some(Section::Options));
        assert_eq!(Page::of(Tab::Sound).1, Some(Section::Media));
    }

    fn member(group: Uuid, powers: u64) -> GroupMembership {
        GroupMembership {
            id: group,
            name: String::new(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }
    }

    fn view(parcel: ParcelInfo, me: Uuid, groups: Vec<GroupMembership>) -> View {
        View {
            parcel: Some(std::sync::Arc::new(parcel)),
            handle: 0,
            region: None,
            agent: me,
            god: false,
            groups,
            same_region: true,
            now: 0,
        }
    }

    fn leased(owner: Uuid, group: Uuid) -> ParcelInfo {
        ParcelInfo {
            owner_id: owner,
            group_id: group,
            is_group_owned: owner == group,
            status: aurora_net::land::OS_LEASED,
            ..Default::default()
        }
    }

    /// "View as" a visitor: the owner and an officer lose every right, and
    /// only who may change something is offered it.
    #[test]
    fn view_as_a_visitor_takes_every_right() {
        let (me, group) = (Uuid::from_u128(1), Uuid::from_u128(9));
        let owner = view(leased(me, group), me, Vec::new());
        assert_eq!(role(&owner), Role::Owner);
        assert!(!as_visitor(&owner).can(powers::LAND_OPTIONS));
        let officer = view(leased(group, group), me, vec![member(group, powers::LAND_OPTIONS)]);
        assert_eq!(role(&officer), Role::Officer);
        assert!(!as_visitor(&officer).can(powers::LAND_OPTIONS));
        assert_eq!(
            role(&view(leased(group, group), me, vec![member(group, 0)])),
            Role::Visitor,
            "a member without powers"
        );
        assert_eq!(role(&view(leased(Uuid::from_u128(5), group), me, Vec::new())), Role::Visitor);
        let god = View {
            god: true,
            ..view(leased(Uuid::from_u128(5), group), me, Vec::new())
        };
        assert!(!as_visitor(&god).can(powers::LAND_OPTIONS), "a god previews without its level");
    }

    /// The officers' view is offered on a group's land only, to its owners,
    /// once the Officers role is known; it has the role's powers alone.
    #[test]
    fn the_officers_view_is_for_group_land() {
        let (me, group) = (Uuid::from_u128(1), Uuid::from_u128(9));
        let own = leased(me, group);
        let theirs = leased(group, group);
        assert_eq!(
            choices(&own, Role::Owner, true),
            vec![None, Some(Preview::Visitor)],
            "own land: no officers"
        );
        assert_eq!(
            choices(&theirs, Role::Owner, true),
            vec![None, Some(Preview::Officer), Some(Preview::Visitor)]
        );
        assert_eq!(
            choices(&theirs, Role::Owner, false),
            vec![None, Some(Preview::Visitor)],
            "roles not known yet"
        );
        assert_eq!(choices(&theirs, Role::Officer, true), vec![None, Some(Preview::Visitor)]);
        assert!(choices(&theirs, Role::Visitor, true).is_empty());

        let group_owner = view(theirs.clone(), me, vec![member(group, u64::MAX)]);
        assert_eq!(role(&group_owner), Role::Owner, "the group's Owners role");
        let o = as_officer(&group_owner, powers::LAND_OPTIONS);
        assert!(o.can(powers::LAND_OPTIONS));
        assert!(!o.can(powers::LAND_SET_SALE_INFO));
        assert_eq!(role(&o), Role::Officer);
    }

    #[test]
    fn the_officers_role_is_found_by_name_then_by_powers() {
        let (owners, officers, builders) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let roles = [
            (Uuid::nil(), "Everyone", 3_u64),
            (owners, "Owners", u64::MAX),
            (officers, "Officers", 0b1111),
            (builders, "Builders", 0b1111_1111),
        ];
        assert_eq!(officers_of(roles.iter().copied()), Some(0b1111));
        let renamed = [
            (Uuid::nil(), "Everyone", 3_u64),
            (owners, "Owners", u64::MAX),
            (officers, "Managers", 0b1111),
            (builders, "Builders", 0b11),
        ];
        assert_eq!(
            officers_of(renamed.iter().copied()),
            Some(0b1111),
            "the most powers after the owners"
        );
        assert_eq!(officers_of([(Uuid::nil(), "Everyone", 3_u64)].into_iter()), None);
    }

    #[test]
    fn the_halo_is_a_core_and_two_eased_bands() {
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 20.0));
        let rings = [(r, 0.34), (r.expand(6.0), 0.15), (r.expand(14.0), 0.0)];
        let m = scrim_mesh(Color32::BLACK, &rings);
        assert_eq!(m.vertices.len(), 12);
        // a core (2 triangles) and two bands of four quads
        assert_eq!(m.indices.len(), 6 + 2 * 4 * 6);
        assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
        // nothing at its outer edge, so no border shows
        assert!(m.vertices[8..].iter().all(|v| v.color.a() == 0));
    }

    #[test]
    fn the_band_fades_from_sixty_percent_to_nothing() {
        assert!((band_alpha(0.0) - 0.6).abs() < 1e-6);
        assert!((band_alpha(0.5) - 0.15).abs() < 1e-6);
        assert_eq!(band_alpha(1.0), 0.0);
        assert!(band_alpha(0.25) > band_alpha(0.5), "it only lowers");
        assert!((shade_alpha(0.0) - 0.55).abs() < 1e-6);
        assert!((shade_alpha(0.4) - 0.3).abs() < 1e-6);
        assert_eq!(shade_alpha(0.8), 0.0);
    }

    #[test]
    fn the_band_covers_its_rect_and_rounds_the_corners() {
        let p = crate::theme::Theme::default().palette();
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 200.0));
        let [picture, shade] = band_meshes(&p, rect, egui::TextureId::default(), [64, 64], 7.0);
        assert_eq!(picture.indices.len(), shade.indices.len());
        assert_eq!(picture.vertices.len() % 6, 0);
        assert!(picture.indices.iter().all(|&i| (i as usize) < picture.vertices.len()));
        // the fringe row above is clear; the first drawn row sits inside the border
        assert!(picture.vertices[..6].iter().all(|v| v.color.a() == 0));
        let first = &picture.vertices[6..12];
        assert_eq!(first[1].pos.y, 21.0, "inside the 1 px border");
        assert!((first[1].pos.x - 17.0).abs() < 0.01, "the top row starts where the round does");
        // the side fringe is clear, every row
        assert!(picture.vertices.chunks(6).all(|row| row[0].color.a() == 0 && row[5].color.a() == 0));
        // the round eases in: the corner rows step in less and less
        let lefts: Vec<f32> = picture.vertices[6..].chunks(6).take(7).map(|row| row[1].pos.x).collect();
        assert!(lefts.windows(2).all(|w| w[1] <= w[0]), "{lefts:?}");
        assert!((lefts[6] - 11.0).abs() < 0.01, "past the round, at the border");
        let last = picture.vertices[picture.vertices.len() - 2].pos;
        assert_eq!(last, pos2(409.0, 220.0));
        assert!(
            picture.vertices.iter().rev().take(6).all(|v| v.color.a() == 0),
            "nothing at the bottom"
        );
    }

    #[test]
    fn a_see_through_picture_blurs_dark() {
        // lilac but fully transparent: the card shows dark there, so does the blur
        let clear = [200_u8, 180, 255, 0].repeat(64 * 32);
        let img = band_image(64, 32, &clear);
        assert!(img.pixels.iter().all(|c| c.r() == 0 && c.g() == 0 && c.b() == 0));
    }

    #[test]
    fn the_band_picture_is_smooth_and_keeps_a_flat_colour() {
        // a flat picture stays flat (the edges repeat, nothing darkens)
        let flat = [200_u8, 100, 50, 255].repeat(64 * 32);
        let img = band_image(64, 32, &flat);
        assert_eq!(img.size, [BAND_SIDE, BAND_SIDE / 2]);
        let first = img.pixels[0];
        assert!(img.pixels.iter().all(|c| *c == first));
        // a hard edge becomes a ramp a few pixels wide
        let mut split = Vec::new();
        for _y in 0..96 {
            for x in 0..96 {
                split.extend_from_slice(if x < 48 { &[0, 0, 0, 255] } else { &[255, 255, 255, 255] });
            }
        }
        let img = band_image(96, 96, &split);
        let row: Vec<u8> = (40..56).map(|x| img.pixels[48 * BAND_SIDE + x].r()).collect();
        assert!(row.windows(2).all(|w| w[0] <= w[1]), "{row:?}");
        assert!(row.iter().filter(|v| **v > 10 && **v < 245).count() >= 6, "{row:?}");
    }

    #[test]
    fn three_layouts_by_width() {
        assert_eq!(Size::of(1240.0), Size::Full);
        assert_eq!(Size::of(1000.0), Size::Medium);
        assert_eq!(Size::of(740.0), Size::Compact);
        assert_eq!(Size::of(1121.0), Size::Full);
        assert_eq!(Size::of(880.0), Size::Compact);
    }
}
