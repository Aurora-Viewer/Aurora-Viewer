//! One shared alpha-tested billboard for residents waiting to appear.
//! No streamed assets, shadow passes, skeletons or animation controllers.

use super::CullView;
use aurora_render::types::flags;
use aurora_render::{
    DrawCmd, DrawLists, DrawRecord, MASK_CUTOFF, MeshAlloc, MipLevel, Renderer, Vertex, build_mips_alpha_weighted, preserve_alpha_coverage,
};
use glam::{Mat4, Vec3};
use std::sync::OnceLock;

const HALF: f32 = 0.48;
const RADIUS: f32 = HALF * std::f32::consts::SQRT_2;
type Levels = Vec<(u32, u32, Vec<u8>)>;
static LOGO: OnceLock<Levels> = OnceLock::new();

/// Called by the window icon worker. Reuse its transparent PNG and keep
/// the small mip chain for the next renderer after a recovery or relog.
pub(crate) fn prepare(image: image::RgbaImage) {
    LOGO.get_or_init(|| logo_levels(image));
}

fn logo_levels(image: image::RgbaImage) -> Levels {
    let (w, h) = image.dimensions();
    let mut mips = build_mips_alpha_weighted(w, h, image.into_raw(), 16);
    // Start at 192 px from the login screen's 384 px logo.
    if mips.len() > 1 {
        mips.remove(0);
    }
    preserve_alpha_coverage(&mut mips, MASK_CUTOFF);
    mips
}

fn upload(renderer: &mut Renderer) -> Option<u32> {
    let levels: Vec<_> = LOGO
        .get()?
        .iter()
        .map(|(width, height, data)| MipLevel {
            width: *width,
            height: *height,
            data,
        })
        .collect();
    renderer.create_texture(&levels)
}

#[derive(Default)]
pub(super) struct LoadingLogos {
    mesh: Option<MeshAlloc>,
    slot: Option<u32>,
    records: Vec<u32>,
}

impl LoadingLogos {
    /// The caller applies avatar visibility rules. Only allocate the
    /// texture and quad when the first logo actually comes into view.
    pub(super) fn append(
        &mut self,
        renderer: &mut Renderer,
        lists: &mut DrawLists,
        view: &CullView,
        positions: impl IntoIterator<Item = Vec3>,
    ) {
        let mut used = 0;
        for center in positions {
            if !center.is_finite() || !view.sphere_visible(center, RADIUS) {
                continue;
            }
            if self.slot.is_none() {
                self.slot = upload(renderer);
            }
            let Some(slot) = self.slot else {
                // Retry next frame without drawing an untextured rectangle.
                break;
            };
            if self.mesh.is_none() {
                self.mesh = renderer.upload_mesh(&quad(), &[0, 1, 2, 0, 2, 3]);
            }
            let Some(mesh) = self.mesh else {
                break;
            };
            let model = placement(center, view.eye).to_cols_array_2d();
            let record = if let Some(&id) = self.records.get(used) {
                renderer.records.set_placement(id, model, None);
                id
            } else {
                let id = renderer.records.alloc(logo_record(slot, model));
                self.records.push(id);
                id
            };
            used += 1;
            lists.mask.push(DrawCmd {
                index_count: mesh.index_count,
                first_index: mesh.index_offset,
                base_vertex: mesh.vertex_offset as i32,
                record,
                bounds: center.extend(RADIUS).to_array(),
            });
        }
        for id in self.records.drain(used..) {
            renderer.records.free(id);
        }
    }

    pub(super) fn clear(&mut self, renderer: &mut Renderer) {
        for id in self.records.drain(..) {
            renderer.records.free(id);
        }
        if let Some(mesh) = self.mesh.take() {
            renderer.free_mesh(mesh);
        }
        if let Some(slot) = self.slot.take() {
            renderer.free_texture(slot);
        }
    }
}

fn logo_record(slot: u32, model: [[f32; 4]; 4]) -> DrawRecord {
    let mut record = DrawRecord {
        model,
        ..Default::default()
    };
    record.tex[0] = slot;
    record.flags[0] = flags::FULLBRIGHT | flags::ALPHA_MASK;
    record
}

fn placement(center: Vec3, eye: Vec3) -> Mat4 {
    let front = (eye - center).normalize_or(Vec3::X);
    let right = Vec3::Z.cross(front).normalize_or(Vec3::Y);
    let up = front.cross(right);
    Mat4::from_cols(front.extend(0.0), right.extend(0.0), up.extend(0.0), center.extend(1.0))
}

// The object shader flips V when reading the top-down PNG.
fn quad() -> [Vertex; 4] {
    let vertex = |y, z, u, v| Vertex::new([0.0, y, z], [1.0, 0.0, 0.0], [u, v]);
    [
        vertex(-HALF, -HALF, 0.0, 0.0),
        vertex(HALF, -HALF, 1.0, 0.0),
        vertex(HALF, HALF, 1.0, 1.0),
        vertex(-HALF, HALF, 0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_faces_the_eye_even_from_above_and_uses_the_mask_pass() {
        let center = Vec3::new(1.0, 2.0, 3.0);
        for offset in [Vec3::X, -Vec3::Z, Vec3::Z, Vec3::ZERO, Vec3::new(-2.0, 1.0, 3.0)] {
            let m = placement(center, center + offset);
            assert!(m.is_finite() && (m.determinant() - 1.0).abs() < 1e-5);
            let [a, b, c, _] = quad().map(|v| m.transform_point3(Vec3::from_array(v.pos)));
            assert!((b - a).cross(c - a).dot(offset.normalize_or(Vec3::X)) > 0.0);
            assert!((a - center).length() <= RADIUS + 1e-5);
        }
        let r = logo_record(41, Mat4::IDENTITY.to_cols_array_2d());
        assert_eq!(r.tex[0], 41);
        assert_eq!(r.flags[0], flags::ALPHA_MASK | flags::FULLBRIGHT);
        assert_eq!(r.params[3], 0.5);
    }

    #[test]
    fn branded_logo_has_visible_ink_and_transparent_holes_at_a_distance() {
        let image = image::load_from_memory(crate::app::logo_png()).unwrap();
        let levels = logo_levels(image.resize(384, 384, image::imageops::FilterType::Triangle).into_rgba8());
        assert_eq!(levels[0].0, 192);
        for (w, _, rgba) in levels.iter().take(5) {
            let ink = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= MASK_CUTOFF).count();
            assert!(ink > 0 && ink < rgba.len() / 4, "logo at {w} px");
            assert!(rgba[3] < MASK_CUTOFF, "transparent corner at {w} px");
        }
    }
}
