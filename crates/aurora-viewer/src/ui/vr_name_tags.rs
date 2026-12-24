//! Stereo 3D avatar name tags for VR.
//!
//! Renders nearby residents' name tags into a compact offscreen `egui` atlas
//! using the shared viewer font cache, paired with world-space head anchors so
//! `xr_frame.rs` can place crisp camera-facing billboards over each person's
//! head in both eyes whenever the VR HUD is visible.

use aurora_render::{MAX_VR_NAME_TAGS, VrNameTagBatch, VrNameTagQuad};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Color32, FontId, Pos2, Rect, Shape, Stroke, epaint::ClippedShape};
use glam::Vec3;
use std::time::Instant;

use crate::scene::Scene;
use crate::settings::Settings;
use crate::theme::Palette;
use crate::world::World;

const ATLAS_W: u32 = 1024;
const ROW_GAP: f32 = 4.0;
const SECTION_GAP: f32 = 3.0;
const CELL_PAD_X: f32 = 12.0;
const CELL_PAD_Y: f32 = 5.0;
const NAME_FONT_SIZE: f32 = 22.0;
const SUB_FONT_SIZE: f32 = 14.0;
const MAX_CELL_W: f32 = 480.0;
const MIN_CELL_W: f32 = 72.0;
const MIN_EYE_DIST_M: f32 = 0.8;

const MAX_BUBBLE_ROWS: usize = 4;

struct TagEntry {
    head_pos: Vec3,
    distance: f32,
    name: Option<String>,
    sub_lines: Vec<String>,
    bubble_lines: Vec<String>,
    bubble_typing: bool,
    bubble_opacity: f32,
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
    bubbles: Option<super::chat_bubbles::Frame<'_>>,
) -> Option<VrNameTagBatch> {
    if avatar_tags == super::hud::AvatarTags::Hidden {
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
        if dist < MIN_EYE_DIST_M {
            continue;
        }
        let agent_dist = pos.distance(world.agent.position);
        let rlva_tag = world.rlva.nametag_visible(o.full_id, world.agent_id, agent_dist);
        let friend = !own && world.rlva_shown_friend(&o.full_id);
        let chatting = bubbles
            .as_ref()
            .is_some_and(|b| super::chat_bubbles::shows(world, b, o.full_id, dist));
        let show_name = avatar_tags == super::hud::AvatarTags::Shown
            && rlva_tag
            && dist <= settings.name_tag_distance
            && super::hud::name_tag_enabled(settings, own, friend);
        if !chatting && !show_name {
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
        let vis_alpha = if chatting { 1.0 } else { vis_alpha };
        if vis_alpha <= 0.0 {
            continue;
        }

        let named = world.rlva_can_name(o.full_id);
        let blocked = !own && world.is_avatar_blocked(&o.full_id);
        let names = &world.social.avatar_names;
        let (raw_name, username, legacy) = match names.get(&o.full_id) {
            Some(n) => {
                let (main, user) = n.tag_lines(&names.options);
                (main, user, n.user_name_for_display(&names.options))
            }
            None => {
                let legacy = o.display_name().unwrap_or_else(|| aurora_i18n::tr!("status-loading-2").into());
                (legacy.clone(), None, legacy)
            }
        };
        let name = (show_name || chatting).then_some(raw_name).filter(|n| !n.trim().is_empty());
        let mut bubble_lines: Vec<String> = Vec::new();
        let mut bubble_typing = false;
        let mut bubble_opacity = 0.0_f32;
        if chatting && let Some(b) = bubbles.as_ref() {
            bubble_opacity = b.opacity.clamp(0.0, 1.0);
            bubble_typing = b.typing && if own { b.own_typing } else { world.is_typing_nearby(&o.full_id) };
            let all_lines: Vec<String> = b
                .chat
                .lines(&o.full_id, b.now)
                .map(|(u, _)| super::chat_bubbles::line_text(world, u).trim().to_owned())
                .filter(|t| !t.is_empty())
                .collect();
            let start = all_lines.len().saturating_sub(MAX_BUBBLE_ROWS);
            bubble_lines.extend(all_lines[start..].iter().cloned());
        }
        if name.is_none() && bubble_lines.is_empty() && !bubble_typing {
            continue;
        }
        let typing = settings.typing_in_name_tags && !own && world.is_typing_nearby(&o.full_id);
        let mut sub_lines: Vec<String> = Vec::new();
        if show_name {
            if typing {
                sub_lines.push(format!("({})", aurora_i18n::tr!("radar-col-typing")));
            }
            if let Some(title) = o
                .group_title()
                .filter(|_| named && world.group_titles.shows(own))
                .filter(|t| !t.trim().is_empty())
            {
                sub_lines.push(title);
            }
            if let Some(user) = username.filter(|u| !u.trim().is_empty()) {
                sub_lines.push(user);
            }
        }
        let is_linden = named && super::colors::is_linden(&legacy);
        let role = super::nameplate::Role::of(own, blocked, is_linden, friend);
        let name_color = role.name_color(p, &super::colors::get());
        let border_color = if blocked {
            p.danger
        } else if is_linden {
            p.indigo_light
        } else if friend {
            p.teal
        } else {
            p.muted_dim
        };
        let dist_alpha = (1.0 - (dist - 40.0) / 24.0).clamp(0.45, 1.0);
        let alpha = dist_alpha * vis_alpha;
        entries.push(TagEntry {
            head_pos,
            distance: dist,
            name,
            sub_lines,
            bubble_lines,
            bubble_typing,
            bubble_opacity,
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
        tag_size: Option<egui::Vec2>,
        bubble_size: Option<egui::Vec2>,
        height_mult: f32,
        name_galley: Option<std::sync::Arc<egui::Galley>>,
        sub_galleys: Vec<std::sync::Arc<egui::Galley>>,
        bubble_galleys: Vec<std::sync::Arc<egui::Galley>>,
    }

    let mut packed: Vec<Packed> = Vec::with_capacity(entries.len());
    let mut cursor_x = ROW_GAP;
    let mut cursor_y = ROW_GAP;
    let mut row_h = 0.0_f32;
    let max_atlas_h = 2048.0_f32;

    ctx.fonts_mut(|fonts| {
        for entry in entries {
            let name_color = entry.name_color.gamma_multiply(entry.alpha);
            let name_galley = entry.name.as_ref().map(|n| {
                super::bidi::layout(
                    fonts,
                    LayoutJob::simple(n.clone(), name_font.clone(), name_color, f32::INFINITY),
                    super::bidi::Base::Auto,
                )
                .galley
            });
            let sub_color = p.muted.gamma_multiply(entry.alpha);
            let sub_galleys: Vec<std::sync::Arc<egui::Galley>> = entry
                .sub_lines
                .iter()
                .map(|sub| {
                    super::bidi::layout(
                        fonts,
                        LayoutJob::simple(sub.clone(), sub_font.clone(), sub_color, f32::INFINITY),
                        super::bidi::Base::Auto,
                    )
                    .galley
                })
                .collect();
            let bubble_color = p.ink.gamma_multiply(entry.alpha);
            let mut bubble_galleys: Vec<std::sync::Arc<egui::Galley>> = Vec::new();
            let room = MAX_BUBBLE_ROWS.saturating_sub(usize::from(entry.bubble_typing));
            let mut used_rows = 0usize;
            for line in entry.bubble_lines.iter().rev() {
                if used_rows >= room {
                    break;
                }
                let mut job = LayoutJob::single_section(
                    line.clone(),
                    TextFormat {
                        font_id: sub_font.clone(),
                        color: bubble_color,
                        ..Default::default()
                    },
                );
                job.wrap = TextWrapping {
                    max_width: MAX_CELL_W - CELL_PAD_X * 2.0,
                    max_rows: room - used_rows,
                    ..Default::default()
                };
                let galley = super::bidi::layout(fonts, job, super::bidi::Base::Auto).galley;
                used_rows += galley.rows.len().max(1);
                bubble_galleys.push(galley);
            }
            bubble_galleys.reverse();
            if entry.bubble_typing {
                let dots = super::bidi::layout(
                    fonts,
                    LayoutJob::simple("...".to_owned(), sub_font.clone(), bubble_color, f32::INFINITY),
                    super::bidi::Base::Auto,
                )
                .galley;
                bubble_galleys.push(dots);
            }

            let tag_size = if name_galley.is_some() || !sub_galleys.is_empty() {
                let mut w = name_galley.as_ref().map_or(0.0, |g| g.size().x);
                for g in &sub_galleys {
                    w = w.max(g.size().x);
                }
                let mut h = 0.0_f32;
                let mut first = true;
                if let Some(g) = &name_galley {
                    h += g.size().y;
                    first = false;
                }
                for g in &sub_galleys {
                    if !first {
                        h += 2.0;
                    }
                    h += g.size().y;
                    first = false;
                }
                Some(egui::vec2(
                    (w + CELL_PAD_X * 2.0).clamp(MIN_CELL_W, MAX_CELL_W).ceil(),
                    (h + CELL_PAD_Y * 2.0).ceil(),
                ))
            } else {
                None
            };

            let bubble_size = if !bubble_galleys.is_empty() {
                let w = bubble_galleys.iter().map(|g| g.size().x).fold(0.0_f32, f32::max);
                let h =
                    bubble_galleys.iter().map(|g| g.size().y).sum::<f32>() + SECTION_GAP * bubble_galleys.len().saturating_sub(1) as f32;
                Some(egui::vec2(
                    (w + CELL_PAD_X * 2.0).clamp(MIN_CELL_W, MAX_CELL_W).ceil(),
                    (h + CELL_PAD_Y * 2.0).ceil(),
                ))
            } else {
                None
            };

            let cell_w = tag_size
                .map_or(0.0, |s| s.x)
                .max(bubble_size.map_or(0.0, |s| s.x))
                .clamp(MIN_CELL_W, MAX_CELL_W);
            let cell_h = tag_size.map_or(0.0, |s| s.y)
                + bubble_size.map_or(0.0, |s| s.y)
                + if tag_size.is_some() && bubble_size.is_some() {
                    SECTION_GAP
                } else {
                    0.0
                };
            if cell_h <= 0.0 || cell_h + ROW_GAP * 2.0 > max_atlas_h {
                continue;
            }
            let (place_x, place_y, wrapped) = if cursor_x + cell_w + ROW_GAP > ATLAS_W as f32 {
                (ROW_GAP, cursor_y + row_h + ROW_GAP, true)
            } else {
                (cursor_x, cursor_y, false)
            };
            if place_y + cell_h + ROW_GAP > max_atlas_h {
                continue;
            }
            if wrapped {
                cursor_x = ROW_GAP;
                cursor_y = place_y;
                row_h = 0.0;
            }
            let rect = Rect::from_min_size(Pos2::new(place_x, place_y), egui::vec2(cell_w, cell_h));
            let base_h = NAME_FONT_SIZE + CELL_PAD_Y * 2.0;
            let height_mult = (cell_h / base_h).clamp(1.0, 2.8);
            cursor_x += cell_w + ROW_GAP;
            row_h = row_h.max(cell_h);
            packed.push(Packed {
                entry,
                rect,
                tag_size,
                bubble_size,
                height_mult,
                name_galley,
                sub_galleys,
                bubble_galleys,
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
    // Honor the skin's surface opacity separately from visibility fading: an
    // opaque skin (`panel_alpha == 255`) stays fully opaque at full visibility.
    let surface_alpha = if p.panel_alpha == 255 {
        1.0
    } else {
        f32::from(p.panel_alpha) / 255.0
    };
    let mut shapes: Vec<ClippedShape> = Vec::with_capacity(packed.len() * 6);
    let mut quads: Vec<VrNameTagQuad> = Vec::with_capacity(packed.len());
    for item in packed {
        let clip = item.rect;
        let cx = item.rect.center().x;
        let mut section_y = item.rect.top();
        if let Some(tag_size) = item.tag_size {
            let tag_rect = Rect::from_min_size(Pos2::new((cx - tag_size.x * 0.5).round(), section_y), tag_size);
            let bg = p.panel.gamma_multiply(surface_alpha * item.entry.alpha);
            let usual_border = Stroke::new(1.5, item.entry.border_color.gamma_multiply(surface_alpha));
            let base_stroke = super::widgets::border_stroke(p, usual_border);
            let stroke = Stroke::new(base_stroke.width, base_stroke.color.gamma_multiply(item.entry.alpha));
            shapes.push(ClippedShape {
                clip_rect: clip,
                shape: Shape::rect_filled(tag_rect, corner, bg),
                transform_after_tessellation: Default::default(),
            });
            shapes.push(ClippedShape {
                clip_rect: clip,
                shape: Shape::rect_stroke(tag_rect.shrink(1.0), corner, stroke, egui::StrokeKind::Inside),
                transform_after_tessellation: Default::default(),
            });
            let mut y = tag_rect.top() + CELL_PAD_Y;
            if let Some(name_galley) = item.name_galley {
                let name_pos = Pos2::new(cx - name_galley.size().x * 0.5, y);
                y += name_galley.size().y + 2.0;
                shapes.push(ClippedShape {
                    clip_rect: clip,
                    shape: Shape::galley(name_pos, name_galley, p.ink),
                    transform_after_tessellation: Default::default(),
                });
            }
            for sub in item.sub_galleys {
                let sub_pos = Pos2::new(cx - sub.size().x * 0.5, y);
                y += sub.size().y + 2.0;
                shapes.push(ClippedShape {
                    clip_rect: clip,
                    shape: Shape::galley(sub_pos, sub, p.ink),
                    transform_after_tessellation: Default::default(),
                });
            }
            section_y = tag_rect.bottom() + SECTION_GAP;
        }
        if let Some(bubble_size) = item.bubble_size {
            let bubble_rect = Rect::from_min_size(Pos2::new((cx - bubble_size.x * 0.5).round(), section_y), bubble_size);
            if item.entry.bubble_opacity > 0.0 {
                let bubble_bg = p.bar.gamma_multiply(item.entry.bubble_opacity * item.entry.alpha);
                shapes.push(ClippedShape {
                    clip_rect: clip,
                    shape: Shape::rect_filled(bubble_rect, corner, bubble_bg),
                    transform_after_tessellation: Default::default(),
                });
            }
            let bubble_stroke = super::widgets::border_stroke(p, Stroke::NONE);
            if bubble_stroke.width > 0.0 {
                shapes.push(ClippedShape {
                    clip_rect: clip,
                    shape: Shape::rect_stroke(
                        bubble_rect.shrink(1.0),
                        corner,
                        Stroke::new(bubble_stroke.width, bubble_stroke.color.gamma_multiply(item.entry.alpha)),
                        egui::StrokeKind::Inside,
                    ),
                    transform_after_tessellation: Default::default(),
                });
            }
            let mut y = bubble_rect.top() + CELL_PAD_Y;
            for bubble in item.bubble_galleys {
                let b_pos = Pos2::new(cx - bubble.size().x * 0.5, y);
                y += bubble.size().y + SECTION_GAP;
                shapes.push(ClippedShape {
                    clip_rect: clip,
                    shape: Shape::galley(b_pos, bubble, p.ink),
                    transform_after_tessellation: Default::default(),
                });
            }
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
