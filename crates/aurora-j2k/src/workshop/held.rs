//! Who still needs a texture in the making.

use super::site::Site;
use super::stock::Stock;
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::sync::Arc;

/// A texture in the making, held by whoever works on it, looks for work in it or has it as its picture: its bytes, its memory and its
/// counters live as long as he does. The last one gives all of it back, for the next texture.
pub struct Held {
    #[expect(
        clippy::redundant_allocation,
        reason = "the box is what serves again, when the last holder gets it out of there"
    )]
    site: ManuallyDrop<Arc<Box<Site>>>,
    stock: &'static Stock,
}

impl Held {
    /// One that nobody else holds, and that is empty.
    pub fn new(stock: &'static Stock) -> Held {
        Held {
            site: ManuallyDrop::new(Arc::new(stock.site())),
            stock,
        }
    }

    /// `None`: somebody else holds it too.
    pub fn alone(&mut self) -> Option<&mut Site> {
        Arc::get_mut(&mut self.site).map(|site| &mut **site)
    }

    pub fn is_same(&self, other: &Held) -> bool {
        Arc::ptr_eq(&self.site, &other.site)
    }
}

impl Clone for Held {
    fn clone(&self) -> Held {
        Held {
            site: self.site.clone(),
            stock: self.stock,
        }
    }
}

impl Deref for Held {
    type Target = Site;

    fn deref(&self) -> &Site {
        &self.site
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: nobody touches it after its drop.
        let site = unsafe { ManuallyDrop::take(&mut self.site) };
        // (of several that let go at the same time, one is the last)
        if let Some(mut site) = Arc::into_inner(site) {
            site.clear(&mut self.stock.cells());
            self.stock.put_site(site);
        }
    }
}
