//! What is a light in the scene, for the discs of the photo's lens
//! (aurora-render bokeh.rs). An image does not tell a lamp from a pale wall: a
//! lamp of the grid is hardly brighter. The scene does: a face that glows, is
//! full bright or has an emissive material, and any face of a light prim. While
//! the lens draws discs (`Scene::lens_lights`) these are listed once more
//! (`DrawLists::lens_lights`), and the renderer draws them into a mask.
//!
//! Aurora's own: Alchemy, whose bokeh options the lens follows, weighs a sample
//! by how bright it is alone.

use super::{FaceDraw, ObjGpu, Pass};
use aurora_render::flags;

/// Whether a face gives a light of its own, its glow aside: from its record's
/// first `flags` and its `emissive`.
pub(super) fn shines(bits: u32, emissive: [f32; 4]) -> bool {
    bits & (flags::FULLBRIGHT | flags::EMISSIVE_MASK) != 0 || (bits & flags::PBR != 0 && emissive[..3].iter().any(|v| *v > 0.0))
}

impl FaceDraw {
    /// Whether this face of `object` is drawn and is a light.
    pub(super) fn is_light(&self, object: &ObjGpu) -> bool {
        // (the glow of an object that has just been rezzed is an effect)
        let glows = self.glow && !self.rez_glow;
        self.pass != Pass::Hidden && (self.shines || glows || object.is_light)
    }
}

impl ObjGpu {
    /// Whether one of its faces is a light, or one of `old`, those of the level
    /// of detail it is leaving (lod_fade.rs): still drawn while it fades, and the
    /// new level may not have the lamp any more.
    pub(super) fn is_lamp(&self, old: &[FaceDraw]) -> bool {
        self.faces.iter().chain(old).any(|f| f.is_light(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::tests::test_face;

    #[test]
    fn a_light_glows_shines_or_is_of_a_light_prim() {
        let plain = test_face(Pass::Opaque, false);
        let object = |face: FaceDraw, is_light: bool| ObjGpu {
            faces: vec![test_face(Pass::Opaque, false), face],
            is_light,
            ..Default::default()
        };
        let shining = FaceDraw { shines: true, ..plain };
        assert!(!object(plain, false).is_lamp(&[]));
        assert!(object(plain, true).is_lamp(&[]));
        assert!(object(test_face(Pass::Opaque, true), false).is_lamp(&[]));
        assert!(object(shining, false).is_lamp(&[]));
        // a level of detail without its lamp, while the one with it fades out
        assert!(object(plain, false).is_lamp(&[plain, shining]));
        assert!(!object(plain, false).is_lamp(&[plain]));
        // what is not drawn gives no disc, and the rez effect is no lamp
        let hidden = FaceDraw {
            shines: true,
            ..test_face(Pass::Hidden, true)
        };
        assert!(!object(hidden, false).is_lamp(&[]));
        let rezzed = FaceDraw {
            rez_glow: true,
            ..test_face(Pass::Opaque, true)
        };
        assert!(!object(rezzed, false).is_lamp(&[]));
    }

    #[test]
    fn full_bright_and_emissive_faces_shine() {
        assert!(!shines(0, [0.0; 4]) && !shines(flags::PBR, [0.0, 0.0, 0.0, 0.4]));
        assert!(shines(flags::FULLBRIGHT, [0.0; 4]) && shines(flags::EMISSIVE_MASK, [0.0; 4]));
        assert!(shines(flags::PBR, [0.0, 0.3, 0.0, 0.0]));
        // (a legacy face keeps nothing there)
        assert!(!shines(flags::LEGACY_MAT, [0.0, 0.3, 0.0, 0.0]));
    }
}
