//! What each form of a block would cost, from its sums alone, before anything is
//! encoded: so that only the best ones are.
//!
//! A line through some texels leaves aside the energy off its axis, and a share of
//! the energy along it that depends on how many steps the indices have.

mod as_shown;
mod channel_apart;
mod partitions;
#[cfg(test)]
mod tests;

pub(crate) use as_shown::AsShown;
pub(crate) use channel_apart::{COLOUR_APART, ChannelApart, channel_apart};
pub(crate) use partitions::{ALL, Foretold, IN_TWO, Kept, OPAQUE, WITH_ALPHA, partitions};
