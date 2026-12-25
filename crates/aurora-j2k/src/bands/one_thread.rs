//! A whole picture on one thread: the blocks of a strip, then the strip, and so on.

#[cfg(test)]
mod tests;

use super::{Decoded, StripMaker, finish};
use crate::block::{Blocks, Cell, Job};
use crate::file::Texture;
use crate::picture::Alpha;

/// The memory of [`picture`].
#[derive(Default)]
pub struct Work {
    maker: StripMaker,
    cells: Vec<Cell>,
    decoded: Vec<Decoded>,
    /// The cells that no strip to come reads.
    free: Vec<u32>,
    /// The blocks whose cells are not free, and these.
    in_use: Vec<(u32, u32)>,
}

/// Some samples are too large for the strips ([`StripMaker::is_beyond`]): the picture is for the general path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beyond;

/// Every level of `texture` in `pixels`, by the block decoder `machine`, and the alphas of the picture if it has an alpha channel. `bytes`:
/// as given to [`Texture::read`]. After an error, what is in `pixels` is not to be used.
pub fn picture(
    texture: &Texture,
    bytes: &[u8],
    machine: &mut dyn Blocks,
    work: &mut Work,
    pixels: &mut Vec<u8>,
) -> Result<Option<Alpha>, Beyond> {
    // every byte gets written: only what is new is filled with zeros, by the system if it can
    if pixels.capacity() < texture.size() {
        *pixels = vec![0; texture.size()];
    }
    pixels.resize(texture.size(), 0);
    let Work {
        maker,
        cells,
        decoded,
        free,
        in_use,
    } = work;
    let blocks = texture.blocks();
    let most = texture.most_cells(0);
    if cells.len() < most {
        cells.resize(most, Cell::default());
    }
    free.clear();
    free.extend(0..most as u32);
    in_use.clear();
    decoded.clear();
    decoded.resize(blocks.len(), Decoded::default());
    maker.start(texture);
    let first_cell = cells.as_mut_ptr();
    let mut done = 0;
    for (i, strip) in texture.strips().iter().enumerate() {
        let jobs: Vec<Job> = (done..strip.needs)
            .map(|block| {
                let cell = free.pop().expect("as many cells as `most_cells` says");
                in_use.push((block as u32, cell));
                // SAFETY: it is below `most`.
                decoded[block].cell = unsafe { first_cell.add(cell as usize) };
                texture.job(bytes, block, decoded[block].cell)
            })
            .collect();
        // SAFETY: a cell for each block, that no strip to come reads for another one.
        unsafe { machine.run(&jobs, &mut |job, map| decoded[done + job].map = map) }
        done = strip.needs;
        if i == 0 && texture.may_be_of_one_colour() {
            // SAFETY: the blocks are over, and there is no other one.
            if let Some(colour) = unsafe { texture.one_colour(decoded) } {
                pixels.as_chunks_mut().0.fill(colour);
                return Ok(texture
                    .has_alpha()
                    .then(|| Alpha::of_one(colour[3], texture.width() * texture.height())));
            }
        }
        // SAFETY: the blocks of this strip are over, and `pixels` has room for the picture.
        unsafe { maker.next(texture, i, decoded, pixels.as_mut_ptr()) }
        in_use.retain(|&(block, cell)| {
            let is_over = usize::from(blocks[block as usize].readers.in_order[1]) == i;
            if is_over {
                free.push(cell);
            }
            !is_over
        });
    }
    // SAFETY: every strip is made, and `pixels` has room for the picture.
    unsafe { finish(texture, pixels.as_mut_ptr()) }
    if maker.is_beyond() { Err(Beyond) } else { Ok(maker.alpha()) }
}
