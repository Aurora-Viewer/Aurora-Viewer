//! What the workshop asks of its caller: where the textures come from, where they go, and who may come and work.

use super::made::Made;
use super::order::Order;
use crate::picture::Error;

/// Where the textures come from and where they go. Called by all workers, several at once. [`Source::next`] and [`Source::over`] may make a
/// texture themselves ([`Workshop::one`](super::Workshop::one)), but the blocks that their worker has in its machine wait meanwhile.
pub trait Source: Sync {
    /// The most urgent texture that waits, under the number that the caller knows it by. `None`: nothing for now; it is asked again as soon
    /// as a worker has room, and after each [`Source::over`].
    ///
    /// A picture of more than 2048 x 2048 texels, at the size that is asked for, is made once there is nothing else to do, one such at a
    /// time, unless somebody looks at it (`Want::soon`).
    fn next(&self) -> Option<(u64, Order)>;

    /// That one is over: once for each, by the worker that ended it, while the others go on.
    fn over(&self, key: u64, made: Result<Made, Error>);

    /// This worker is asked for elsewhere: it ends the blocks that it has in hand, takes nothing more, and `Workshop::work` returns; what
    /// it has opened goes on with the others. The last one inside first ends all that is open there. Read before every block: it must cost
    /// next to nothing.
    fn leaves(&self) -> bool {
        false
    }

    /// [`Source::next`] would take a while now, a millisecond or more: the most urgent texture is on a slow disk. A worker that has blocks
    /// in hand or to start, which would wait meanwhile, does these first. It costs next to nothing either.
    fn slow(&self) -> bool {
        false
    }
}

/// Those who may come and work. A panic there counts as nobody.
pub trait Crowd: Sync {
    /// How many of them have nothing to do right now, about; those that are invited already do not count.
    fn idle(&self) -> usize;
    /// `count` of them should call `Workshop::work`: soon, late or never. Does not wait for them.
    fn invite(&self, count: usize);
}

/// No texture, and nobody to call.
pub struct Nobody;

impl Source for Nobody {
    fn next(&self) -> Option<(u64, Order)> {
        None
    }
    fn over(&self, _key: u64, _made: Result<Made, Error>) {}
}

impl Crowd for Nobody {
    fn idle(&self) -> usize {
        0
    }
    fn invite(&self, _count: usize) {}
}
