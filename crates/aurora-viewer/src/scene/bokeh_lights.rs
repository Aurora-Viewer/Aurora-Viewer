//! The points of the studio's bokeh lights (`snapshot::placed_lights::cloud`):
//! small full-bright balls of the viewer's own, added to the lists of the frame.
//! As solid shapes they are hidden by what is before them, and the lens, the
//! upscalers and the parts of a photo take them for any lamp of the scene; the
//! lens's mask has them too while it draws discs (`super::lens_lights`). In the
//! water and in a mirror they are small dots, like lamps. They cast no shadow
//! and no light.

use super::CullView;
use crate::snapshot::placed_lights::cloud::Glow;
use aurora_render::{DrawCmd, DrawLists, DrawRecord, MeshAlloc, Renderer, ShadowCaster, Vertex, flags};
use glam::{Mat4, Vec3};

#[derive(Default)]
pub struct BokehLights {
    ball: Option<MeshAlloc>,
    /// The record of each point of the frame, and which one it is.
    records: Vec<((u64, u32), u32)>,
}

impl BokehLights {
    /// Add `glows` to the frame's `lists`; to the lens's mask too with `lens`.
    pub(super) fn append(&mut self, renderer: &mut Renderer, lists: &mut DrawLists, view: &CullView, glows: &[Glow], lens: bool) {
        if self.ball.is_none() && !glows.is_empty() {
            let (vertices, indices) = ball();
            self.ball = renderer.upload_mesh(&vertices, &indices);
        }
        // (no room for it: tried again at the next frame)
        let glows = if self.ball.is_some() { glows } else { &[] };
        for (_, id) in self.records.drain(glows.len().min(self.records.len())..) {
            renderer.records.free(id);
        }
        let Some(ball) = self.ball else { return };
        for (i, glow) in glows.iter().enumerate() {
            let look = record(glow);
            // Each point keeps its record: what moves is told from it. One that
            // comes after a cloud switched off is now where another was: it
            // starts anew, or it would seem to come from there.
            let id = match self.records.get_mut(i) {
                Some((which, id)) if *which == glow.which => {
                    renderer.records.set_if_changed(*id, look);
                    *id
                }
                Some(other) => {
                    renderer.records.free(other.1);
                    *other = (glow.which, renderer.records.alloc(look));
                    other.1
                }
                None => {
                    let id = renderer.records.alloc(look);
                    self.records.push((glow.which, id));
                    id
                }
            };
            let cmd = DrawCmd {
                index_count: ball.index_count,
                first_index: ball.index_offset,
                base_vertex: ball.vertex_offset as i32,
                record: id,
                bounds: glow.at.extend(glow.radius).to_array(),
            };
            list(lists, view, glow, cmd, lens);
        }
    }

    /// Everything goes, of the renderer it was made on.
    pub(super) fn clear(&mut self, renderer: &mut Renderer) {
        for (_, id) in self.records.drain(..) {
            renderer.records.free(id);
        }
        if let Some(ball) = self.ball.take() {
            renderer.free_mesh(ball);
        }
    }
}

/// One point's draws: what is out of the view may be seen in the water.
fn list(lists: &mut DrawLists, view: &CullView, glow: &Glow, cmd: DrawCmd, lens: bool) {
    if view.sphere_visible(glow.at, glow.radius) {
        lists.opaque.push(cmd);
        if lens {
            lists.lens_lights.push(cmd);
        }
    }
    lists.reflection.push(ShadowCaster {
        cmd,
        center: glow.at,
        radius: glow.radius,
        alpha: false,
        two_sided: false,
    });
}

fn record(glow: &Glow) -> DrawRecord {
    // (a face's colour is sRGB, and has no top: these are brighter than white)
    let color = glow.color.to_array().map(|v| {
        let v = v.max(0.0);
        if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    });
    let mut record = DrawRecord {
        model: (Mat4::from_translation(glow.at) * Mat4::from_scale(Vec3::splat(glow.radius))).to_cols_array_2d(),
        base_color: [color[0], color[1], color[2], 1.0],
        ..Default::default()
    };
    record.flags[0] = flags::FULLBRIGHT;
    record
}

/// A ball of radius 1: an octahedron whose sides are cut in four, three times.
fn ball() -> (Vec<Vertex>, Vec<u16>) {
    const FACES: [[Vec3; 3]; 8] = [
        [Vec3::X, Vec3::Y, Vec3::Z],
        [Vec3::Y, Vec3::NEG_X, Vec3::Z],
        [Vec3::NEG_X, Vec3::NEG_Y, Vec3::Z],
        [Vec3::NEG_Y, Vec3::X, Vec3::Z],
        [Vec3::Y, Vec3::X, Vec3::NEG_Z],
        [Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z],
        [Vec3::NEG_Y, Vec3::NEG_X, Vec3::NEG_Z],
        [Vec3::X, Vec3::NEG_Y, Vec3::NEG_Z],
    ];
    let mut faces = FACES.to_vec();
    for _ in 0..3 {
        faces = faces
            .iter()
            .flat_map(|&[a, b, c]| {
                let [ab, bc, ca] = [(a, b), (b, c), (c, a)].map(|(p, q)| (p + q).normalize());
                [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
            })
            .collect();
    }
    let vertices: Vec<Vertex> = faces
        .iter()
        .flatten()
        .map(|p| Vertex::new(p.to_array(), p.to_array(), [0.5, 0.5]))
        .collect();
    let indices = (0..vertices.len() as u16).collect();
    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AHEAD: Glow = Glow {
        which: (0, 0),
        at: Vec3::new(10.0, 0.0, 0.0),
        radius: 0.03,
        color: Vec3::new(4.0, 1.0, 0.0),
    };

    #[test]
    fn a_ball_is_closed_and_faces_outward() {
        let (vertices, indices) = ball();
        assert_eq!((vertices.len(), indices.len()), (8 * 64 * 3, 8 * 64 * 3));
        let mut volume = 0.0;
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from(vertices[usize::from(i)].pos));
            assert!((b - a).cross(c - a).dot(a + b + c) > 0.0, "{a} {b} {c}");
            volume += a.dot(b.cross(c)) / 6.0;
        }
        assert!((volume / (4.0 / 3.0 * std::f32::consts::PI) - 1.0).abs() < 0.03, "{volume}");
    }

    /// Brighter than white, and the shader's sRGB gives the light back.
    #[test]
    fn a_point_is_full_bright_in_its_own_light() {
        let r = record(&AHEAD);
        assert_eq!(r.flags[0], flags::FULLBRIGHT);
        let linear = |v: f32| {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        for (channel, light) in [(0, 4.0), (1, 1.0), (2, 0.0)] {
            assert!((linear(r.base_color[channel]) - light).abs() < 1e-3, "{:?}", r.base_color);
        }
        let model = Mat4::from_cols_array_2d(&r.model);
        assert!(model.transform_point3(Vec3::X).distance(AHEAD.at + Vec3::X * 0.03) < 1e-5);
    }

    #[test]
    fn the_lens_has_the_points_in_view_and_the_water_all_of_them() {
        let lens = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        let look = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::X, Vec3::Z);
        let view = CullView::new(lens * look, Vec3::ZERO, 1000.0, 1.0);
        let cmd = DrawCmd {
            index_count: 3,
            first_index: 0,
            base_vertex: 0,
            record: 7,
            bounds: [0.0; 4],
        };
        let behind = Glow { at: -AHEAD.at, ..AHEAD };
        for lens in [false, true] {
            let mut lists = DrawLists::default();
            list(&mut lists, &view, &AHEAD, cmd, lens);
            list(&mut lists, &view, &behind, cmd, lens);
            let counts = (lists.opaque.len(), lists.lens_lights.len(), lists.reflection.len());
            assert_eq!(counts, (1, usize::from(lens), 2));
            assert!(lists.shadow_casters.is_empty() && lists.probe.is_empty());
        }
    }
}
