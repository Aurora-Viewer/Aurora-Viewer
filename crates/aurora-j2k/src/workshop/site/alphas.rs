//! What the alpha of a picture is like, as its strips tell it one after the other.

use crate::bands::Class;
use crate::picture::Alpha;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

#[derive(Default)]
pub struct Alphas {
    /// Texels below 250; from 13 to 242.
    clear: AtomicUsize,
    partial: AtomicUsize,
    /// Some are below 255.
    has_some: AtomicBool,
    /// The strips whose texels are all at 255.
    are_opaque: Vec<AtomicBool>,
}

impl Alphas {
    pub fn set(&mut self, strips: usize) {
        for counter in [&mut self.clear, &mut self.partial] {
            *counter.get_mut() = 0
        }
        *self.has_some.get_mut() = false;
        self.are_opaque.clear();
        self.are_opaque.resize_with(strips, AtomicBool::default);
    }

    /// The alpha of some rows of the picture. `None`: it has no alpha channel. Whether they are opaque everywhere.
    pub fn add(&self, alpha: Option<Alpha>) -> bool {
        let Some(alpha) = alpha.filter(|alpha| !alpha.full) else {
            return true;
        };
        self.clear.fetch_add(alpha.clear, Relaxed);
        self.partial.fetch_add(alpha.partial, Relaxed);
        self.has_some.store(true, Relaxed);
        false
    }

    /// The same for the rows of a strip.
    pub fn add_strip(&self, strip: usize, alpha: Option<Alpha>) -> bool {
        let is_opaque = self.add(alpha);
        self.are_opaque[strip].store(is_opaque, Relaxed);
        is_opaque
    }

    pub fn is_opaque(&self, strip: usize) -> bool {
        self.are_opaque[strip].load(Relaxed)
    }

    /// Some texels of a strip are not opaque; or some of the picture, for what belongs to no strip.
    pub fn is_seen_through(&self, strip: Option<usize>) -> bool {
        strip.map_or_else(|| self.has_some.load(Relaxed), |strip| !self.is_opaque(strip))
    }

    /// The class of a picture of so many texels, once all of them have told theirs.
    pub fn class(&self, texels: usize) -> Class {
        let alpha = Alpha {
            clear: self.clear.load(Relaxed),
            partial: self.partial.load(Relaxed),
            texels,
            full: !self.has_some.load(Relaxed),
        };
        alpha.class().0
    }
}
