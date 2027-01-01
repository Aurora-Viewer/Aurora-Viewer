//! What was drawn since it was last asked: the command palette draws the
//! control of a row through its page and learns here what Enter would do on
//! it.

use egui::{Context, Id};

/// The first of each kind.
#[derive(Clone, Copy, Default)]
pub(crate) struct Drawn {
    /// A switch or a check box.
    pub switch: Option<Id>,
    /// What a click opens a list or the color picker with.
    pub opener: Option<Id>,
}

fn place() -> Id {
    Id::unique("the first controls drawn")
}

pub(super) fn note_switch(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Drawn>(place()).switch.get_or_insert(id);
    });
}

pub(super) fn note_opener(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Drawn>(place()).opener.get_or_insert(id);
    });
}

/// What was drawn since the last call.
pub(crate) fn take_drawn(ctx: &Context) -> Drawn {
    ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Drawn>(place())))
}
