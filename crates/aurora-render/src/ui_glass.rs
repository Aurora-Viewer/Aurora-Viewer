//! Frosted window surfaces. One cached GPU blur of the scene is shared by
//! every visible window; only each rounded window rectangle samples it.
//!
//! The world's labels (`ui_world`) are drawn under the HUD attachments, and
//! the windows over them: the labels sample a blur of the scene alone, made
//! where they are, and the windows a blur of the scene with its labels and
//! the HUD attachments. Preferences › Accessibility › Disable glass
//! (`set_ui_blur`) skips the blur; the viewer also makes surfaces opaque.

use std::sync::Arc;

#[derive(Clone, Copy)]
struct Region {
    radius: f32,
    opacity: f32,
    /// Brightness kept of the blurred scene (1: as it is).
    shade: f32,
    /// A 45° square inside the rectangle, `radius` unused.
    diamond: bool,
    /// An ellipse in the rectangle that fades from its middle to its edge
    /// (`glass_soft`), `radius` unused.
    soft: bool,
    /// It shows the interface drawn under it too (`glass_panel_over`), and
    /// is this plain face where that blur cannot be made.
    over: Option<egui::Color32>,
}

/// Insert below a window's contents. The viewer resolves the final rectangle
/// after layout, so moving/resizing never samples last frame's position.
pub fn glass_panel(rect: egui::Rect, radius: f32, tint: egui::Color32) -> egui::Shape {
    glass_panel_faded(rect, radius, tint, 1.0)
}

/// `glass_panel` whose blur shows through at `opacity` (0 to 1), for a
/// surface that fades in or out; `tint` carries its own alpha.
pub fn glass_panel_faded(rect: egui::Rect, radius: f32, tint: egui::Color32, opacity: f32) -> egui::Shape {
    egui::Shape::Vec(vec![
        glass_region(rect, radius, opacity, 1.0),
        egui::Shape::rect_filled(rect, radius, tint),
    ])
}

/// `glass_panel_faded` whose blur takes the interface drawn under it too,
/// not the scene alone: for a menu over an opaque part of a window, through
/// which the scene must not show. Where it cannot be made (under a modal's
/// blur, on a surface that cannot be copied, out of video memory), the plain
/// `face` stands in for it under the tint.
pub fn glass_panel_over(rect: egui::Rect, radius: f32, tint: egui::Color32, opacity: f32, face: egui::Color32) -> egui::Shape {
    egui::Shape::Vec(vec![
        blur_region(super::ui_blur::enabled(), rect, radius, opacity, 1.0, false, Some(face)),
        egui::Shape::rect_filled(rect, radius, tint),
    ])
}

/// The blur alone, at `opacity`, for a surface that draws its own tint over
/// it (the avatar name plates, whose pill is a mesh of its own). `shade`
/// (0 to 1) is the brightness kept of the blurred scene: under a light tint,
/// it keeps a small surface readable over a white wall or a bright sky
/// without making it more opaque over the rest.
pub fn glass_region(rect: egui::Rect, radius: f32, opacity: f32, shade: f32) -> egui::Shape {
    region(rect, radius, opacity, shade, false)
}

/// `glass_region` in the shape of a 45° square touching the middle of each
/// side of `rect` (the contact-set markers).
pub fn glass_diamond(rect: egui::Rect, opacity: f32, shade: f32) -> egui::Shape {
    region(rect, 0.0, opacity, shade, true)
}

/// The blur alone in an ellipse filling `rect`, whole in its middle and gone
/// at its edge: what lies behind a moment (`ui_moment`) softens with no
/// outline of its own.
pub fn glass_soft(rect: egui::Rect, opacity: f32) -> egui::Shape {
    if !super::ui_blur::enabled() {
        return egui::Shape::Noop;
    }
    egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(Region {
            radius: 0.0,
            opacity: opacity.clamp(0.0, 1.0),
            shade: 1.0,
            diamond: false,
            soft: true,
            over: None,
        }),
    })
}

fn region(rect: egui::Rect, radius: f32, opacity: f32, shade: f32, diamond: bool) -> egui::Shape {
    blur_region(super::ui_blur::enabled(), rect, radius, opacity, shade, diamond, None)
}

fn blur_region(
    enabled: bool,
    rect: egui::Rect,
    radius: f32,
    opacity: f32,
    shade: f32,
    diamond: bool,
    over: Option<egui::Color32>,
) -> egui::Shape {
    if !enabled {
        // (no blur to stand in for: the plain face at once)
        return over.map_or(egui::Shape::Noop, |face| egui::Shape::rect_filled(rect, radius, face));
    }
    egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(Region {
            radius,
            opacity: opacity.clamp(0.0, 1.0),
            shade: shade.clamp(0.0, 1.0),
            diamond,
            soft: false,
            over,
        }),
    })
}

/// A glass region (`glass_region`, `glass_panel`'s blur) drawn `by` times
/// bigger: its rect is scaled with the shapes around it, its radius is not
/// (the viewer's bars at their own scale). Whether `shape` was one.
pub fn scale_glass_radius(shape: &mut egui::Shape, by: f32) -> bool {
    let egui::Shape::Callback(callback) = shape else {
        return false;
    };
    let Some(region) = callback.callback.downcast_ref::<Region>() else {
        return false;
    };
    callback.callback = Arc::new(Region {
        radius: region.radius * by,
        ..*region
    });
    true
}

pub(crate) fn requested(primitives: &[egui::ClippedPrimitive]) -> bool {
    primitives.iter().any(
        |p| matches!(&p.primitive, egui::epaint::Primitive::Callback(c) if c.callback.is::<Region>() && p.clip_rect.intersects(c.rect)),
    )
}

/// The pixels the visible regions of `primitives` cover together, as
/// [x, y, width, height] on a surface of `size`; None without one.
pub(crate) fn bounds(primitives: &[egui::ClippedPrimitive], scale: f32, size: [u32; 2]) -> Option<[u32; 4]> {
    bounds_of(primitives, scale, size, |_| true)
}

/// Where the first visible region that shows the interface under it
/// (`glass_panel_over`) is in `primitives`, and the pixels all of them cover:
/// what comes before is drawn, then blurred there. Read before `resolve`,
/// which turns the regions into meshes.
pub(crate) fn over(primitives: &[egui::ClippedPrimitive], scale: f32, size: [u32; 2]) -> Option<(usize, [u32; 4])> {
    let first = primitives.iter().position(|p| {
        matches!(&p.primitive, egui::epaint::Primitive::Callback(c)
            if c.callback.downcast_ref::<Region>().is_some_and(|region| region.over.is_some()) && p.clip_rect.intersects(c.rect))
    })?;
    Some((first, bounds_of(primitives, scale, size, |region| region.over.is_some())?))
}

fn bounds_of(primitives: &[egui::ClippedPrimitive], scale: f32, size: [u32; 2], counted: impl Fn(&Region) -> bool) -> Option<[u32; 4]> {
    let mut all = egui::Rect::NOTHING;
    for p in primitives {
        if let egui::epaint::Primitive::Callback(c) = &p.primitive
            && c.callback.downcast_ref::<Region>().is_some_and(&counted)
        {
            let visible = p.clip_rect.intersect(c.rect);
            if visible.is_positive() {
                all = all.union(visible);
            }
        }
    }
    let pixels = |from: f32, to: f32, limit: u32| {
        let from = ((from * scale).floor().max(0.0) as u32).min(limit);
        let to = ((to * scale).ceil().max(0.0) as u32).min(limit);
        (from < to).then(|| (from, to - from))
    };
    let (x, width) = pixels(all.left(), all.right(), size[0])?;
    let (y, height) = pixels(all.top(), all.bottom(), size[1])?;
    Some([x, y, width, height])
}

/// The regions that show the interface under them, as their plain faces: the
/// blur they ask for is not made this frame.
pub(crate) fn plain(primitives: &mut [egui::ClippedPrimitive]) {
    for primitive in primitives {
        if let egui::epaint::Primitive::Callback(c) = &primitive.primitive
            && let Some(region) = c.callback.downcast_ref::<Region>()
            && let Some(face) = region.over
        {
            let mut mesh = rounded_mesh(c.rect, region.radius, egui::TextureId::default(), egui::Vec2::splat(1.0), face);
            for vertex in &mut mesh.vertices {
                vertex.uv = egui::epaint::WHITE_UV;
            }
            primitive.primitive = egui::epaint::Primitive::Mesh(mesh);
        }
    }
}

/// Preserve primitive indices used by the modal blur boundary on surfaces
/// that cannot be copied. The normal tinted frame remains visible.
pub(crate) fn skip(primitives: &mut [egui::ClippedPrimitive]) {
    for primitive in primitives {
        if matches!(&primitive.primitive, egui::epaint::Primitive::Callback(c) if c.callback.is::<Region>()) {
            primitive.primitive = egui::epaint::Primitive::Mesh(egui::Mesh::default());
            // An empty mesh must not reach the draw: egui-wgpu binds the
            // index range of every mesh inside its clip, and wgpu panics on
            // an empty buffer slice. An empty clip only advances its buffers.
            primitive.clip_rect = egui::Rect::NOTHING;
        }
    }
}

pub(crate) struct Glass {
    blur: super::ui_blur::Blur,
    output: wgpu::TextureView,
    pub texture: egui::TextureId,
    /// The scene alone, blurred where the world's labels show it
    /// (`encode_under`): made with the first of them that asks for it.
    under: Option<(wgpu::TextureView, egui::TextureId)>,
    format: wgpu::TextureFormat,
    size: [u32; 2],
}

/// A blurred image the interface samples.
fn target(
    device: &wgpu::Device,
    renderer: &mut egui_wgpu::Renderer,
    label: &str,
    format: wgpu::TextureFormat,
    size: [u32; 2],
) -> (wgpu::TextureView, egui::TextureId) {
    let view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let texture = renderer.register_native_texture(device, &view, wgpu::FilterMode::Linear);
    (view, texture)
}

impl Glass {
    pub fn new(device: &wgpu::Device, renderer: &mut egui_wgpu::Renderer, format: wgpu::TextureFormat, size: [u32; 2], scale: f32) -> Self {
        let blur = super::ui_blur::Blur::new(device, format, size, scale);
        let (output, texture) = target(device, renderer, "Window glass", format, size);
        Self {
            blur,
            output,
            texture,
            under: None,
            format,
            size,
        }
    }

    pub fn matches(&self, size: [u32; 2], scale: f32) -> bool {
        self.blur.matches(size, scale)
    }

    /// The labels' target is made (`make_under`).
    pub fn has_under(&self) -> bool {
        self.under.is_some()
    }

    /// The labels' target, made on its first use.
    pub fn make_under(&mut self, device: &wgpu::Device, renderer: &mut egui_wgpu::Renderer) {
        let (format, size) = (self.format, self.size);
        self.under
            .get_or_insert_with(|| target(device, renderer, "Label glass", format, size));
    }

    pub fn free(self, renderer: &mut egui_wgpu::Renderer) {
        renderer.free_texture(&self.texture);
        if let Some((_, texture)) = &self.under {
            renderer.free_texture(texture);
        }
    }

    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, scene: &wgpu::Texture) {
        encoder.copy_texture_to_texture(
            scene.as_image_copy(),
            self.blur.source.as_image_copy(),
            wgpu::Extent3d {
                width: self.size[0],
                height: self.size[1],
                depth_or_array_layers: 1,
            },
        );
        self.blur.encode(encoder, &self.output);
    }

    /// Blur `shown`, the scene with the interface drawn so far, in `area`
    /// alone: the regions drawn from here on sample it there.
    pub fn encode_over(&self, encoder: &mut wgpu::CommandEncoder, shown: &wgpu::Texture, area: [u32; 4]) {
        let part = self.blur.part(area);
        self.copy_part(encoder, shown, part.source);
        self.blur.encode_part(encoder, &self.output, &part);
    }

    fn copy_part(&self, encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, [x, y, width, height]: [u32; 4]) {
        let origin = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin,
                ..from.as_image_copy()
            },
            wgpu::TexelCopyTextureInfo {
                origin,
                ..self.blur.source.as_image_copy()
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Blur `scene` as it is before the world's labels are drawn on it, in
    /// `area` alone (their `bounds`): the labels cover little of the screen.
    /// Returns the texture their regions sample (`resolve`).
    pub fn encode_under(
        &mut self,
        device: &wgpu::Device,
        renderer: &mut egui_wgpu::Renderer,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::Texture,
        area: [u32; 4],
    ) -> egui::TextureId {
        let (format, size) = (self.format, self.size);
        let part = self.blur.part(area);
        self.copy_part(encoder, scene, part.source);
        let (view, texture) = self
            .under
            .get_or_insert_with(|| target(device, renderer, "Label glass", format, size));
        self.blur.encode_part(encoder, view, &part);
        *texture
    }

    /// Turn the regions of `primitives` into meshes that sample `texture`.
    pub fn resolve(&self, primitives: &mut [egui::ClippedPrimitive], scale: f32, texture: egui::TextureId) {
        let screen = egui::vec2(self.size[0] as f32, self.size[1] as f32) / scale;
        for primitive in primitives {
            if let egui::epaint::Primitive::Callback(callback) = &primitive.primitive
                && let Some(region) = callback.callback.downcast_ref::<Region>()
            {
                let level = (region.shade * 255.0).round() as u8;
                let color = egui::Color32::from_gray(level).gamma_multiply(region.opacity);
                primitive.primitive = egui::epaint::Primitive::Mesh(if region.soft {
                    soft_mesh(callback.rect, texture, screen, color)
                } else if region.diamond {
                    diamond_mesh(callback.rect, texture, screen, color)
                } else {
                    rounded_mesh(callback.rect, region.radius, texture, screen, color)
                });
            }
        }
    }
}

/// Rings around the middle of `rect`, each fainter than the one inside it.
fn soft_mesh(rect: egui::Rect, texture: egui::TextureId, screen: egui::Vec2, color: egui::Color32) -> egui::Mesh {
    const RINGS: u32 = 10;
    const SIDES: u32 = 64;
    let mut mesh = egui::Mesh::with_texture(texture);
    let mut vertex = |pos: egui::Pos2, color| {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: egui::pos2(pos.x / screen.x, pos.y / screen.y),
            color,
        });
    };
    vertex(rect.center(), color);
    for ring in 1..=RINGS {
        let out = ring as f32 / RINGS as f32;
        // whole up to 0.4 of the way, then an even slope at both ends
        let t = ((1.0 - out) / 0.6).clamp(0.0, 1.0);
        let faded = color.gamma_multiply(t * t * (3.0 - 2.0 * t));
        for side in 0..SIDES {
            let angle = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            vertex(
                rect.center() + rect.size() * 0.5 * out * egui::vec2(angle.cos(), angle.sin()),
                faded,
            );
        }
    }
    let at = |ring: u32, side: u32| 1 + (ring - 1) * SIDES + side % SIDES;
    for side in 0..SIDES {
        mesh.add_triangle(0, at(1, side), at(1, side + 1));
        for ring in 1..RINGS {
            mesh.add_triangle(at(ring, side), at(ring + 1, side), at(ring + 1, side + 1));
            mesh.add_triangle(at(ring, side), at(ring + 1, side + 1), at(ring, side + 1));
        }
    }
    mesh
}

fn diamond_mesh(rect: egui::Rect, texture: egui::TextureId, screen: egui::Vec2, color: egui::Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::with_texture(texture);
    // `colored_vertex` asserts an untextured mesh: the glass samples the
    // backdrop texture, so the vertices carry their screen UVs directly.
    for pos in [rect.center_top(), rect.right_center(), rect.center_bottom(), rect.left_center()] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: egui::pos2(pos.x / screen.x, pos.y / screen.y),
            color,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

fn rounded_mesh(rect: egui::Rect, radius: f32, texture: egui::TextureId, screen: egui::Vec2, color: egui::Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::with_texture(texture);
    let radius = radius.max(0.0).min(rect.width().min(rect.height()) * 0.5);
    let vertex = |pos: egui::Pos2| egui::epaint::Vertex {
        pos,
        uv: egui::pos2(pos.x / screen.x, pos.y / screen.y),
        color,
    };
    mesh.vertices.push(vertex(rect.center()));
    for (center, start) in [
        (rect.right_top() + egui::vec2(-radius, radius), -std::f32::consts::FRAC_PI_2),
        (rect.right_bottom() - egui::vec2(radius, radius), 0.0),
        (rect.left_bottom() + egui::vec2(radius, -radius), std::f32::consts::FRAC_PI_2),
        (rect.left_top() + egui::vec2(radius, radius), std::f32::consts::PI),
    ] {
        for step in 0..=8 {
            let angle = start + step as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            mesh.vertices.push(vertex(center + radius * egui::vec2(angle.cos(), angle.sin())));
        }
    }
    let last = mesh.vertices.len() as u32 - 1;
    for n in 1..=last {
        mesh.indices.extend_from_slice(&[0, n, if n == last { 1 } else { n + 1 }]);
    }
    mesh
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_glass_region_scaled_keeps_its_look_at_its_new_size() {
        let mut shape = super::blur_region(
            true,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(40.0, 20.0)),
            6.0,
            0.5,
            0.8,
            false,
            Some(egui::Color32::RED),
        );
        assert!(super::scale_glass_radius(&mut shape, 1.5));
        let egui::Shape::Callback(callback) = &shape else {
            panic!("a callback")
        };
        let region = callback.callback.downcast_ref::<super::Region>().expect("a glass region");
        assert_eq!(
            (region.radius, region.opacity, region.shade, region.diamond, region.over),
            (9.0, 0.5, 0.8, false, Some(egui::Color32::RED))
        );
        let mut other = egui::Shape::Noop;
        assert!(!super::scale_glass_radius(&mut other, 1.5));
    }

    use super::*;

    /// Glass turned off: a menu over a window still gets its plain face.
    #[test]
    fn a_menu_over_a_window_keeps_its_face_without_glass() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(40.0, 20.0));
        let shape = |over| blur_region(false, rect, 6.0, 1.0, 1.0, false, over);
        assert!(matches!(shape(Some(egui::Color32::RED)), egui::Shape::Rect(face) if face.fill == egui::Color32::RED && face.rect == rect));
        assert!(matches!(shape(None), egui::Shape::Noop));
    }

    #[test]
    fn rounded_windows_sample_their_own_screen_coordinates_at_any_dpi() {
        for scale in [1.0, 1.5, 2.0] {
            let screen = egui::vec2(1920.0, 1080.0) / scale;
            let rect = egui::Rect::from_min_size(egui::pos2(40.0, 70.0), egui::vec2(344.0, 548.0));
            let mesh = rounded_mesh(rect, 8.0, egui::TextureId::User(7), screen, egui::Color32::WHITE);
            assert!(mesh.is_valid());
            assert!(mesh.vertices.iter().all(|v| rect.expand(0.001).contains(v.pos)));
            for vertex in &mesh.vertices {
                assert!((vertex.uv.x * screen.x - vertex.pos.x).abs() < 0.001);
                assert!((vertex.uv.y * screen.y - vertex.pos.y).abs() < 0.001);
            }
            assert!(!mesh.vertices.iter().any(|v| v.pos == rect.min));
        }
    }

    #[test]
    fn soft_glass_is_whole_in_its_middle_and_gone_at_its_edge() {
        let rect = egui::Rect::from_center_size(egui::pos2(500.0, 300.0), egui::vec2(600.0, 400.0));
        let mesh = soft_mesh(rect, egui::TextureId::User(7), egui::vec2(1920.0, 1080.0), egui::Color32::WHITE);
        assert!(mesh.is_valid());
        for v in &mesh.vertices {
            let off = (v.pos - rect.center()) / (rect.size() * 0.5);
            match off.length() {
                d if d > 0.99 => assert_eq!(v.color.a(), 0),
                d if d < 0.39 => assert_eq!(v.color.a(), 255),
                _ => {}
            }
        }
    }

    #[test]
    fn a_glass_diamond_stands_on_the_middle_of_each_side() {
        let screen = egui::vec2(1920.0, 1080.0);
        let rect = egui::Rect::from_center_size(egui::pos2(500.0, 300.0), egui::Vec2::splat(28.0));
        let mesh = diamond_mesh(rect, egui::TextureId::User(7), screen, egui::Color32::WHITE);
        assert!(mesh.is_valid());
        let corners: Vec<_> = mesh.vertices.iter().map(|v| v.pos).collect();
        assert_eq!(
            corners,
            [rect.center_top(), rect.right_center(), rect.center_bottom(), rect.left_center()]
        );
        for vertex in &mesh.vertices {
            assert!((vertex.uv.x * screen.x - vertex.pos.x).abs() < 0.001);
            assert!((vertex.uv.y * screen.y - vertex.pos.y).abs() < 0.001);
        }
    }

    #[test]
    fn glass_marker_survives_tessellation_and_is_detected_only_when_visible() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.painter().add(glass_panel(ui.max_rect().shrink(10.0), 8.0, egui::Color32::BLACK));
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(requested(&primitives));
        for primitive in &mut primitives {
            primitive.clip_rect = egui::Rect::NOTHING;
        }
        assert!(!requested(&primitives));
        let count = primitives.len();
        skip(&mut primitives);
        assert_eq!(primitives.len(), count, "modal blur boundary indices stay valid");
        assert!(primitives.iter().all(|p| matches!(p.primitive, egui::epaint::Primitive::Mesh(_))));
    }

    #[test]
    fn the_bounds_of_the_visible_regions_are_whole_pixels_inside_the_surface() {
        let ctx = egui::Context::default();
        let region = |x: f32, y: f32| glass_region(egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(100.0, 20.0)), 10.0, 1.0, 1.0);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.painter().add(region(40.5, 30.0));
            ui.painter().add(region(300.0, 80.25));
            // cut by the left edge of the surface
            ui.painter().add(region(-60.0, 50.0));
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert_eq!(bounds(&primitives, 1.0, [1920, 1080]), Some([0, 30, 400, 71]));
        assert_eq!(bounds(&primitives, 1.5, [1920, 1080]), Some([0, 45, 600, 106]));
        assert_eq!(bounds(&primitives, 1.0, [350, 90]), Some([0, 30, 350, 60]));
        assert_eq!(bounds(&primitives[..0], 1.0, [1920, 1080]), None);
        for primitive in &mut primitives {
            primitive.clip_rect = egui::Rect::NOTHING;
        }
        assert_eq!(bounds(&primitives, 1.0, [1920, 1080]), None, "nothing visible");
    }

    /// What is under a menu over a window is drawn before the menu, then
    /// blurred where the menu is, and only there.
    #[test]
    fn a_menu_over_a_window_splits_the_interface_at_its_glass() {
        let ctx = egui::Context::default();
        let square = |x: f32| egui::Rect::from_min_size(egui::pos2(x, 10.0), egui::vec2(40.0, 20.0));
        let menu = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("menu"));
        let size = [400, 200];
        let frame = |with_menu: bool| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                ui.painter().add(glass_panel(square(10.0), 4.0, egui::Color32::BLACK));
                ui.painter().rect_filled(square(60.0), 0.0, egui::Color32::RED);
                if with_menu {
                    let painter = ctx.layer_painter(menu);
                    painter.add(blur_region(true, square(62.0), 4.0, 1.0, 1.0, false, Some(egui::Color32::BLUE)));
                    painter.rect_filled(square(62.0), 0.0, egui::Color32::GREEN);
                }
            });
            output.textures_delta.clear();
            ctx.tessellate(output.shapes, output.pixels_per_point)
        };
        assert!(over(&frame(false), 2.0, size).is_none(), "a window's own glass shows the scene");
        let primitives = frame(true);
        let (first, area) = over(&primitives, 2.0, size).expect("the menu's glass");
        assert_eq!(area, [124, 20, 80, 40], "the menu alone, in pixels");
        let has = |jobs: &[egui::ClippedPrimitive], color| {
            jobs.iter()
                .any(|p| matches!(&p.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == color)))
        };
        assert!(has(&primitives[..first], egui::Color32::RED));
        assert!(!has(&primitives[..first], egui::Color32::GREEN));
        assert!(has(&primitives[first..], egui::Color32::GREEN));
        // no blur of the interface this frame: the menu's plain face, and
        // the window's own glass left to `resolve`
        let mut without = primitives;
        plain(&mut without);
        assert!(has(&without[first..], egui::Color32::BLUE));
        assert!(over(&without, 2.0, size).is_none());
        assert!(requested(&without[..first]), "the window's glass is kept");
    }

    /// On a surface that cannot be copied, a visible glass panel became an
    /// empty mesh inside its clip: egui-wgpu bound its empty index range and
    /// wgpu panicked ("buffer slice can not be empty").
    #[test]
    fn a_skipped_glass_panel_is_never_drawn() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.painter().add(glass_panel(ui.max_rect().shrink(10.0), 8.0, egui::Color32::BLACK));
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(requested(&primitives), "the panel is visible");
        skip(&mut primitives);
        let mut tints = 0;
        for primitive in &primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else {
                panic!("no callback is left");
            };
            if mesh.indices.is_empty() {
                assert!(!primitive.clip_rect.is_positive(), "an empty mesh keeps an empty clip");
            } else {
                assert!(primitive.clip_rect.is_positive());
                tints += 1;
            }
        }
        assert!(tints > 0, "the tinted frame is still drawn");
    }

    #[test]
    fn disable_glass_skips_the_blur_callback() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(40.0, 20.0));
        assert!(matches!(blur_region(false, rect, 8.0, 1.0, 1.0, false, None), egui::Shape::Noop));
        assert!(matches!(
            blur_region(true, rect, 8.0, 1.0, 1.0, false, None),
            egui::Shape::Callback(_)
        ));
    }
}
