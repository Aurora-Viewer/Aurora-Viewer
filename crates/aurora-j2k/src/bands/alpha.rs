//! What the alpha of a texture is good for.

pub use crate::picture::Alpha;

/// How a texture is to be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Opaque,
    /// Each texel is there or is not.
    Mask,
    Blend,
}

/// For the counts of several threads.
impl std::ops::Add for Alpha {
    type Output = Alpha;

    fn add(self, other: Alpha) -> Alpha {
        Alpha {
            clear: self.clear + other.clear,
            partial: self.partial + other.partial,
            texels: self.texels + other.texels,
            full: self.full && other.full,
        }
    }
}

impl Alpha {
    /// The class of the texture, by the rule of the viewer, and whether its compressed form must keep the alpha.
    pub fn class(&self) -> (Class, bool) {
        if self.texels > 0 && self.partial >= self.texels.div_ceil(50) {
            (Class::Blend, true)
        } else if self.clear == 0 {
            (Class::Opaque, !self.full)
        } else if self.partial * 20 < self.clear {
            (Class::Mask, true)
        } else {
            (Class::Blend, true)
        }
    }
}
