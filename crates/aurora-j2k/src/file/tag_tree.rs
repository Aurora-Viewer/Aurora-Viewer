//! The tag trees of the packet headers: a number for each block of a band, told level after level, each node being the smallest of those
//! under it (B.10.2 of the standard). One tells in which layer a block comes, the other how many bit-planes it lacks.
//!
//! The headers always go through the blocks in the same order, and that leaves little to look at for each. A node is told of when its first
//! block is asked about; for the others, only the node right above matters: it is known, and so are all those above it, or the header says
//! nothing of what is under it. And nothing has to be noted for a block: once its number is known it has come, and before that all that is
//! known is up to which layer the headers have told of those that have not.

use super::packet_bits::{MOST_ZEROS, PacketBits};

/// A node that is not there: what is above the root, and above the block of a band that has only one. It is known, and its number is 0.
pub const TOP: usize = 0;
/// The number 0, as the nodes hold it.
pub const KNOWN_ZERO: u8 = 1;
/// The most levels of nodes: for 256 x 256 blocks.
const LEVELS: usize = 8;

/// What a header has to know of a block, besides what the headers before it said.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    /// The node right above it, among those of the component; it is at the same place in both trees.
    pub above: u32,
    /// How many of the nodes above it have it as their first block, from that one on.
    pub first_of: u8,
    /// Bit-planes that it may have.
    pub most_planes: u8,
}

/// How many nodes a tree has over `across * down` blocks.
pub fn nodes(mut across: usize, mut down: usize) -> usize {
    let mut nodes = 0;
    while across * down > 1 {
        (across, down) = (across.div_ceil(2), down.div_ceil(2));
        nodes += across * down;
    }
    nodes
}

/// Lays out a tree over `across * down` blocks. `first`: the number of its first node; `places`: those of the blocks, row after row;
/// `parents`: for each node, the one above it.
pub fn lay_out(across: usize, down: usize, first: usize, most_planes: u8, places: &mut [Place], parents: &mut [u32]) {
    if across * down == 1 {
        places[0] = Place {
            above: TOP as u32,
            first_of: 0,
            most_planes,
        };
        return;
    }
    let levels = usize::BITS - (across.max(down) - 1).leading_zeros();
    let halved = across.div_ceil(2);
    for (row, places) in places[..across * down].chunks_exact_mut(across).enumerate() {
        let above = first + row / 2 * halved;
        for (column, place) in places.iter_mut().enumerate() {
            *place = Place {
                above: (above + column / 2) as u32,
                first_of: (column | row).trailing_zeros().min(levels) as u8,
                most_planes,
            };
        }
    }
    // the nodes in turn, level by level
    let (mut across, mut down, mut next, mut parents) = (halved, down.div_ceil(2), first, parents);
    while across * down > 1 {
        let of_level;
        (of_level, parents) = parents.split_at_mut(across * down);
        next += across * down;
        let halved = across.div_ceil(2);
        for (row, parents) in of_level.chunks_exact_mut(across).enumerate() {
            let above = next + row / 2 * halved;
            for (column, parent) in parents.iter_mut().enumerate() {
                *parent = (above + column / 2) as u32;
            }
        }
        (across, down) = (halved, down.div_ceil(2));
    }
    parents[0] = TOP as u32;
}

/// Reads what the header says of the nodes that have a block as their first one, down to the one right above it, that was not known: in
/// which layer the first of the blocks under each of them comes. It may stop before that one, when nothing has come. `told`: up to which
/// layer the headers before this one said so of all the nodes that are not known; `limit`: up to which one this one does.
#[inline(never)]
pub fn ask_above<'a>(layers: &mut [u8], parents: &[u32], mut bits: PacketBits<'a>, place: Place, told: u32, limit: u32) -> PacketBits<'a> {
    // up to the first one that is known, or that this block is not the first one of
    let (mut path, mut node, mut count) = ([0; LEVELS], place.above as usize, 0);
    while count < usize::from(place.first_of) && layers[node] == 0 {
        path[count] = node;
        count += 1;
        node = parents[node] as usize;
    }
    if layers[node] == 0 {
        return bits;
    }
    let mut least = told.max(u32::from(layers[node]) - 1);
    for &node in path[..count].iter().rev() {
        let layer;
        (bits, layer) = first_below(bits, least, limit);
        let Some(layer) = layer else { break };
        layers[node] = layer as u8 + 1;
        least = layer;
    }
    bits
}

/// A number that is `least` or more, if it is below `limit`. Once the bits are over, it is not.
#[inline(always)]
pub fn first_below(mut bits: PacketBits, mut least: u32, limit: u32) -> (PacketBits, Option<u32>) {
    while least < limit && !bits.are_over() {
        let (zeros, is_known) = bits.zeros((limit - least).min(MOST_ZEROS));
        least += zeros;
        if is_known {
            return (bits, Some(least));
        }
    }
    (bits, None)
}

/// Reads how many bit-planes all the blocks lack that are under the node right above one, and under those above it, as far as that was not
/// known. Nothing right is under a node that lacks them all, nor under any once the bits are over: they count as such ones.
#[inline(never)]
pub fn tell_above<'a>(empty: &mut [u8], parents: &[u32], mut bits: PacketBits<'a>, place: Place) -> PacketBits<'a> {
    let (mut path, mut node, mut count) = ([0; LEVELS], place.above as usize, 0);
    while empty[node] == 0 {
        path[count] = node;
        count += 1;
        node = parents[node] as usize;
    }
    let mut least = u32::from(empty[node]) - 1;
    for &node in path[..count].iter().rev() {
        least += bits.zeros(u32::from(place.most_planes) - least).0;
        empty[node] = least as u8 + 1;
    }
    bits
}
