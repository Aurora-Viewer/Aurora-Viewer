//! Stereo 3D avatar name tags for VR.
//!
//! Renders nearby residents' name tags into a compact offscreen `egui` atlas
//! using the shared viewer font cache, paired with world-space head anchors so
//! `xr_frame.rs` can place crisp camera-facing billboards over each person's
//! head in both eyes whenever the VR HUD is visible.

use aurora_render::{MAX_VR_NAME_TAGS, VrNameTagBatch, VrNameTagQuad};
use egui::{Color32, FontId, Pos2, Rect, Shape, Stroke, epaint::ClippedShape};
use glam::Vec3;
use std::time::Instant;

use crate::scene::Scene;
use crate::settings::Settings;
use crate::theme::Palette;
use crate::world::World;

const ATLAS_W: u32 = 1024;
const ROW_GAP: f32 = 4.0;
const CELL_PAD_X: f32 = 12.0;
const CELL_PAD_Y: f32 = 5.0;
const NAME_FONT_SIZE: f32 = 22.0;
const SUB_FONT_SIZE: f32 = 14.0;
const MAX_CELL_W: f32 = 480.0;
const MIN_CELL_W: f32 = 72.0;
const MIN_EYE_DIST_M: f32 = 0.8;

struct TagEntry {
    head_pos: Vec3,
    distance: f32,
    name: String,
    subtitle: Option<String>,
    name_color: Color32,
    border_color: Color32,
    alpha: f32,
}

/// Build an offscreen egui-tessellated atlas of visible avatar name tags for VR.
///
/// Must be called inside the active `egui` pass so any newly rasterized glyphs
/// are included in the frame's `textures_delta` upload.
#[allow(clippy::too_many_arguments)]
pub fn build_batch(
    ctx: &egui::Context,
    p: &Palette,
    world: &World,
    scene: &Scene,
    eye: Vec3,
    forward: Vec3,
    settings: &Settings,
    show_own: bool,
    avatar_tags: super::hud::AvatarTags,
    visibility: &mut super::hud::NameTagVisibility,
) -> Option<VrNameTagBatch> {
    if avatar_tags != super::hud::AvatarTags::Shown {
        visibility.clear();
        return None;
    }

    visibility.begin(settings, world.agent_id);
    let egui_now = ctx.input(|i| i.time);
    let now = Instant::now();
    let mut entries: Vec<TagEntry> = Vec::new();
    for (idx, o) in world.objects.avatars() {
        if !super::hud::label_visible(world, idx, &o.full_id) || scene.hides_loading_label(world, idx) {
            continue;
        }
        let own = o.full_id == world.agent_id;
        if own && !show_own {
            continue;
        }
        let Some((pos, _, _)) = Scene::object_transform(world, idx, now, 0) else {
            continue;
        };
        let pos = world
            .avatar_models
            .get(&o.full_id)
            .and_then(|model| world.couple_shift(o.full_id, *model))
            .map_or(pos, |shift| shift.transform_point3(pos));
        let dist = pos.distance(eye);
        if dist < MIN_EYE_DIST_M || dist > settings.name_tag_distance {
            continue;
        }
        let agent_dist = pos.distance(world.agent.position);
        if !world.rlva.nametag_visible(o.full_id, world.agent_id, agent_dist) {
            continue;
        }
        let friend = !own && world.rlva_shown_friend(&o.full_id);
        if !super::hud::name_tag_enabled(settings, own, friend) {
            continue;
        }
        let head_pos = scene.name_tag_anchor(&o.full_id, pos);
        if own && head_pos.distance(eye) < 0.75 {
            continue;
        }
        if (head_pos - eye).dot(forward) <= 0.0 {
            continue;
        }
        if !scene.portal_keeps_point(idx, head_pos) {
            continue;
        }
        let vis_alpha = visibility.alpha(o.full_id, egui_now, settings);
        if vis_alpha <= 0.0 {
            continue;
        }

        let named = world.rlva_can_name(o.full_id);
        let blocked = !own && world.is_avatar_blocked(&o.full_id);
        let names = &world.social.avatar_names;
        let (name, username, legacy) = match names.get(&o.full_id) {
            Some(n) => {
                let (main, user) = n.tag_lines(&names.options);
                (main, user, n.user_name_for_display(&names.options))
            }
            None => {
                let legacy = o.display_name().unwrap_or_else(|| aurora_i18n::tr!("status-loading-2").into());
                (legacy.clone(), None, legacy)
            }
        };
        if name.trim().is_empty() {
            continue;
        }
        let typing = settings.typing_in_name_tags && !own && world.is_typing_nearby(&o.full_id);
        let subtitle = if typing {
            Some(aurora_i18n::tr!("radar-col-typing").into())
        } else if let Some(user) = username.filter(|u| !u.is_empty()) {
            Some(user)
        } else {
            o.group_title()
                .filter(|_| named && world.group_titles.shows(own))
                .filter(|t| !t.trim().is_empty())
        };
        let is_linden = named && super::colors::is_linden(&legacy);
        let (name_color, border_color) = if blocked {
            (p.danger, p.danger.gamma_multiply(0.85))
        } else if is_linden {
            (p.indigo_light, p.indigo_light.gamma_multiply(0.85))
        } else if friend {
            (p.teal, p.teal.gamma_multiply(0.85))
        } else {
            (p.ink, p.muted_dim.gamma_multiply(0.85))
        };
        let dist_alpha = (1.0 - (dist - 40.0) / 24.0).clamp(0.45, 1.0);
        let alpha = dist_alpha * vis_alpha;
        entries.push(TagEntry {
            head_pos,
            distance: dist,
            name,
            subtitle,
            name_color,
            border_color,
            alpha,
        });
    }
    visibility.finish();

    if entries.is_empty() {
        return None;
    }
    entries.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    entries.truncate(MAX_VR_NAME_TAGS);

    let name_font = FontId::proportional(NAME_FONT_SIZE);
    let sub_font = FontId::proportional(SUB_FONT_SIZE);

    struct Packed {
        entry: TagEntry,
        rect: Rect,
        height_mult: f32,
        name_galley: std::sync::Arc<egui::Galley>,
        sub_galley: Option<std::sync::Arc<egui::Galley>>,
    }

    let mut packed: Vec<Packed> = Vec::with_capacity(entries.len());
    let mut cursor_x = ROW_GAP;
    let mut cursor_y = ROW_GAP;
    let mut row_h = 0.0_f32;
    let max_atlas_h = 2048.0_f32;

    ctx.fonts_mut(|fonts| {
        for entry in entries {
            let name_color = entry.name_color.gamma_multiply(entry.alpha);
            let name_galley = fonts.layout_no_wrap(entry.name.clone(), name_font.clone(), name_color);
            let sub_galley = entry.subtitle.as_ref().map(|sub| {
                let sub_color = p.muted.gamma_multiply(entry.alpha);
                fonts.layout_no_wrap(sub.clone(), sub_font.clone(), sub_color)
            });
            let content_w = name_galley
                .size()
                .x
                .max(sub_galley.as_ref().map_or(0.0, |g| g.size().x));
            let cell_w = (content_w + CELL_PAD_X * 2.0).clamp(MIN_CELL_W, MAX_CELL_W).ceil();
            let content_h = name_galley.size().y + sub_galley.as_ref().map_or(0.0, |g| g.size().y + 2.0);
            let cell_h = (content_h + CELL_PAD_Y * 2.0).ceil();
            if cursor_x + cell_w + ROW_GAP > ATLAS_W as f32 {
                cursor_x = ROW_GAP;
                cursor_y += row_h + ROW_GAP;
                row_h = 0.0;
            }
            if cursor_y + cell_h + ROW_GAP > max_atlas_h {
                break;
            }
            let rect = Rect::from_min_size(Pos2::new(cursor_x, cursor_y), egui::vec2(cell_w, cell_h));
            let height_mult = if sub_galley.is_some() { 1.38 } else { 1.0 };
            cursor_x += cell_w + ROW_GAP;
            row_h = row_h.max(cell_h);
            packed.push(Packed {
                entry,
                rect,
                height_mult,
                name_galley,
                sub_galley,
            });
        }
    });

    if packed.is_empty() {
        return None;
    }

    let used_h = (cursor_y + row_h + ROW_GAP).ceil() as u32;
    let atlas_h = used_h.max(64).next_power_of_two().min(2048);
    let inv_w = 1.0 / ATLAS_W as f32;
    let inv_h = 1.0 / atlas_h as f32;

    let corner = ctx.global_style().visuals.window_corner_radius;
    let mut shapes: Vec<ClippedShape> = Vec::with_capacity(packed.len() * 4);
    let mut quads: Vec<VrNameTagQuad> = Vec::with_capacity(packed.len());
    for item in packed {
        let clip = item.rect;
        let bg = p.panel.gamma_multiply(0.85 * item.entry.alpha);
        let border = item.entry.border_color.gamma_multiply(item.entry.alpha);
        shapes.push(ClippedShape {
            clip_rect: clip,
            shape: Shape::rect_filled(item.rect, corner, bg),
            transform_after_tessellation: Default::default(),
        });
        shapes.push(ClippedShape {
            clip_rect: clip,
            shape: Shape::rect_stroke(item.rect.shrink(1.0), corner, Stroke::new(1.5, border), egui::StrokeKind::Inside),
            transform_after_tessellation: Default::default(),
        });
        let cx = item.rect.center().x;
        let mut y = item.rect.top() + CELL_PAD_Y;
        let name_pos = Pos2::new(cx - item.name_galley.size().x * 0.5, y);
        shapes.push(ClippedShape {
            clip_rect: clip,
            shape: Shape::galley(name_pos, item.name_galley.clone(), p.ink),
            transform_after_tessellation: Default::default(),
        });
        y += item.name_galley.size().y + 2.0;
        if let Some(sub) = item.sub_galley {
            let sub_pos = Pos2::new(cx - sub.size().x * 0.5, y);
            shapes.push(ClippedShape {
                clip_rect: clip,
                shape: Shape::galley(sub_pos, sub, p.ink),
                transform_after_tessellation: Default::default(),
            });
        }
        quads.push(VrNameTagQuad {
            head_pos: item.entry.head_pos.to_array(),
            aspect: item.rect.width() / item.rect.height().max(1.0),
            height_mult: item.height_mult,
            uv_min: [item.rect.left() * inv_w, item.rect.top() * inv_h],
            uv_max: [item.rect.right() * inv_w, item.rect.bottom() * inv_h],
        });
    }

    let primitives = ctx.tessellate(shapes, 1.0);
    if primitives.is_empty() || quads.is_empty() {
        return None;
    }
    Some(VrNameTagBatch {
        atlas_size: [ATLAS_W, atlas_h],
        quads,
        primitives,
    })
}
