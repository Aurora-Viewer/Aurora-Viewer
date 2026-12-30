//! What the startup splash draws, on the CPU (egui through the crash
//! window's software painter, `crash/software.rs`), whatever shows it: the
//! splash process's window (`window.rs`) or the Mac's (`mac.rs`).

use super::progress::{Bar, Step};
use crate::theme::Palette;
use crate::ui::widgets;
use egui::{RichText, Vec2};
use std::time::Duration;

/// The card's size, in points.
pub const SIZE: Vec2 = Vec2::new(420.0, 236.0);
const LOGO: f32 = 56.0;
const BAR: f32 = 300.0;

pub struct Card {
    context: egui::Context,
    palette: Palette,
    painter: crate::crash::software::Painter,
    /// What lies under the content, painted once for a size.
    background: Option<([usize; 2], Vec<u32>)>,
    /// The last frame drawn, 0x00RRGGBB, and its size.
    pixels: Vec<u32>,
    size: [usize; 2],
    logo: Option<egui::TextureHandle>,
    step: Step,
    forced: bool,
    /// Under the title: this executable's, or the one an update installs.
    version: String,
    bar: Bar,
}

impl Card {
    /// With its fonts, a few milliseconds.
    pub fn new() -> Card {
        let context = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&context, 1.0);
        // the system's fonts for the scripts the embedded ones lack
        // (Japanese)
        crate::ui::fonts::fallback::wait();
        crate::ui::fonts::apply(&context, "");
        let forced = forced_step();
        Card {
            context,
            palette: theme.palette(),
            painter: Default::default(),
            background: None,
            pixels: Vec::new(),
            size: [0, 0],
            logo: None,
            step: forced.unwrap_or(Step::Starting),
            forced: forced.is_some(),
            version: aurora_version::version().to_owned(),
            bar: Bar::default(),
        }
    }

    pub fn context(&self) -> &egui::Context {
        &self.context
    }

    /// The start's step; whether the card is to be drawn again.
    pub fn set_step(&mut self, step: Step) -> bool {
        let changed = !self.forced && step != self.step;
        if changed {
            self.step = step;
        }
        changed
    }

    /// The version under the title; whether the card is to be drawn again.
    pub fn set_version(&mut self, version: String) -> bool {
        let changed = version != self.version;
        self.version = version;
        changed
    }

    /// Draws the card `size` pixels large, and says when it changes again
    /// by itself (the bar sliding). The platform output holds the AccessKit
    /// tree when a screen reader asked for it: the splash window hands it to
    /// egui-winit so the adapter can publish the update.
    pub fn draw(&mut self, raw: egui::RawInput, size: [usize; 2]) -> (Duration, egui::PlatformOutput) {
        let context = self.context.clone();
        let mut output = context.run_ui(raw, |ui| self.content(ui));
        let ppp = output.pixels_per_point;
        let primitives = context.tessellate(output.shapes, ppp);
        self.painter.update_textures(&output.textures_delta);
        if self.background.as_ref().is_none_or(|(d, _)| *d != size) {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32) / ppp);
            let clipped = context.tessellate(background(&self.palette, &context, rect), ppp);
            let mut pixels = vec![0; size[0] * size[1]];
            self.painter.fill_and_draw(&mut pixels, size, &clipped, ppp, self.palette.navy);
            self.background = Some((size, pixels));
        }
        if let Some((_, background)) = &self.background {
            self.pixels.clone_from(background);
        }
        self.size = size;
        self.painter.draw(&mut self.pixels, size, &primitives, ppp);
        self.painter.free_textures(&output.textures_delta);
        // the painter has applied them: egui asserts, in a build with debug
        // assertions, that none is dropped unhandled
        output.textures_delta.clear();
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |o| o.repaint_delay);
        (delay, output.platform_output)
    }

    /// The last frame drawn, 0x00RRGGBB from the top left.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// `AURORA_SPLASH_CAPTURE=<file.png>`: the last frame, as the splash
    /// closes.
    pub fn capture(&self) {
        let Some(path) = std::env::var_os("AURORA_SPLASH_CAPTURE") else {
            return;
        };
        if self.pixels.is_empty() {
            return;
        }
        let rgba: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, 255])
            .collect();
        let [width, height] = self.size.map(|v| v as u32);
        if let Err(e) = image::save_buffer(path, &rgba, width, height, image::ColorType::Rgba8) {
            eprintln!("startup splash: capture not written: {e}");
        }
    }

    fn logo(&mut self) -> Option<egui::TextureHandle> {
        if self.logo.is_none() {
            let pixels = (LOGO * self.context.pixels_per_point() * 2.0).round() as u32;
            match image::load_from_memory(crate::app::logo_png()) {
                Ok(img) => {
                    let img = img.resize(pixels, pixels, image::imageops::FilterType::Triangle).to_rgba8();
                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                    self.logo = Some(self.context.load_texture("splash-logo", ci, egui::TextureOptions::LINEAR));
                }
                Err(e) => eprintln!("startup splash: logo not decoded: {e}"),
            }
        }
        self.logo.clone()
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let fraction = self.bar.advance(self.step);
        let logo = self.logo();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            ui.add_space(26.0);
            ui.vertical_centered(|ui| {
                if let Some(logo) = &logo {
                    ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(LOGO)));
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Aurora Viewer").size(19.0).strong().color(p.ink));
                ui.label(RichText::new(&self.version).size(11.0).color(p.muted_dim));
                ui.add_space(18.0);
                ui.allocate_ui(Vec2::new(BAR, 30.0), |ui| {
                    let text = format!("{{}} · {}", self.step.status());
                    widgets::progress(ui, &p, "splash", fraction, BAR, &text, None);
                });
            });
        });
    }
}

/// `AURORA_DEMO_SPLASH=<step>`, in demo: that step shown whatever the start
/// does.
fn forced_step() -> Option<Step> {
    std::env::var_os("AURORA_DEMO")?;
    Step::parse(&std::env::var("AURORA_DEMO_SPLASH").ok()?)
}

/// `AURORA_DEMO_SPLASH_HOLD=<seconds>`, in demo: the splash stays open at
/// least that long.
pub fn hold() -> Option<Duration> {
    std::env::var_os("AURORA_DEMO")?;
    std::env::var("AURORA_DEMO_SPLASH_HOLD")
        .ok()?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| Duration::from_secs_f32(s.min(600.0)))
}

/// The login screen's accent card over the whole window
/// (`ui/login.rs`, `glass_card`): the aurora's sky out of focus with two of
/// its lights under the panel tint, the brand line along the top, the
/// border of the overlays. Painted once: the sky stands still here.
fn background(p: &Palette, ctx: &egui::Context, rect: egui::Rect) -> Vec<egui::epaint::ClippedShape> {
    use crate::ui::aurora_bg;
    let lights = vec![
        aurora_bg::radial_glow_shape(
            rect.left_top() + Vec2::new(rect.width() * 0.18, rect.height() * 0.12),
            rect.width() * 0.95,
            p.violet,
            0.24,
        ),
        aurora_bg::radial_glow_shape(
            rect.right_bottom() - Vec2::new(rect.width() * 0.12, rect.height() * 0.14),
            rect.width() * 0.8,
            p.teal,
            0.13,
        ),
    ];
    // the moment of the sky the login screen opens on
    let mut shapes = aurora_bg::frosted_pane(p, rect, 12.0, rect, lights, 0.0);
    shapes.push(crate::ui::login::strip(
        egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), 2.0)),
        &[(0.0, p.violet), (1.0, p.teal)],
    ));
    let stroke = widgets::overlay_frame(ctx, p).stroke;
    let corners = ctx.global_style().visuals.window_corner_radius;
    shapes.push(egui::Shape::rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside));
    shapes
        .into_iter()
        .map(|shape| egui::epaint::ClippedShape {
            clip_rect: rect,
            shape,
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect};

    fn named_nodes(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
        // egui's Role::Label puts the text in value, not label
        update
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label().or_else(|| n.description()).or_else(|| n.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn draw_returns_accesskit_tree_when_enabled() {
        let mut card = Card::new();
        card.context().enable_accesskit();
        let size = [SIZE.x as usize, SIZE.y as usize];
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            ..Default::default()
        };
        // first frame may measure only; the second carries the labelled tree
        let (_delay, _) = card.draw(raw.clone(), size);
        let (_delay, platform) = card.draw(raw, size);
        let update = platform.accesskit_update.expect("splash with AccessKit enabled must emit a tree");
        let names = named_nodes(&update);
        assert!(
            names.iter().any(|n| n.contains("Aurora Viewer")),
            "splash AccessKit tree must name the title, got {names:?}"
        );
    }
}
