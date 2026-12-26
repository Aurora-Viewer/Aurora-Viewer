//! What the packets said of the blocks of a band, in a precinct that has far more of them than the file has bytes.
//!
//! The header of a packet goes through the blocks row after row, but it has bits for two kinds of things only: the blocks that some packet
//! included, and the nodes of the tag tree that are still in doubt right under one that is not, each of which speaks for all the blocks
//! below it. Together they cover the precinct, each place once. So they are kept in a list, in the order in which a header comes to them,
//! which is that of the first block of each: reading a packet is going through the list, and each entry has a bit at least. Time and memory
//! follow the bits of the file, however many blocks it announces and however few of them hold something.
//!
//! (Going from block to block instead, as where many of them are told, asks for the way down the tree again in every row. COUNTED in
//! December 2026 on a hundred layers over the 262 144 blocks of a picture of 2048 x 2048, nearly all empty: eleven times the steps.)

use super::bits::HeaderBits;
use super::header::BandHeader;
use super::packet::Stop;
use super::states::{BlockState, NONE, Pair};
use super::tag_tree::{DEPTH, EMPTY_PLANES, number, number_below};
use crate::general::memory::{Full, grow, held, pay};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

/// A block that some packet included, or a node in doubt: the first layer of the blocks under it is not known yet, while that of the node
/// above it is.
#[derive(Clone, Copy)]
struct Entry {
    /// The first block that it speaks for: its row, 65536 times, and its column.
    place: u32,
    /// For a block, its [`BlockState`]. For a node, that of no included block: the place of the node above it in [`Band::nodes`], then its
    /// level, 1024 times.
    pair: Pair,
}

/// A node whose first layer is known.
#[derive(Clone, Copy)]
struct Node {
    /// The place of the one above it, or [`NONE`].
    above: u32,
    /// 1 more than the least number of empty planes under it, once that was read. Then it was read for all those above it.
    empty_planes: u32,
}

/// A node in doubt that a packet comes to for the first time. In the order in which it does.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Child {
    place: u32,
    level: u32,
    above: u32,
    /// The first layer that may include a block under it.
    layer: u32,
}

#[derive(Default)]
struct Band {
    /// Blocks across and down.
    blocks: (u32, u32),
    entries: Vec<Entry>,
    nodes: Vec<Node>,
    /// The first layer that may include a block under the nodes in doubt: that after the last packet that was not empty, for all of them.
    next_layer: u32,
}

/// The bands of the precincts that are so.
#[derive(Default)]
pub struct Sparse {
    bands: Vec<Band>,
    /// The entries as the packet that is read leaves them, and the nodes that are still to come.
    list: Vec<Entry>,
    children: BinaryHeap<Reverse<Child>>,
}

impl Sparse {
    pub fn clear(&mut self) {
        self.bands.clear();
    }

    /// Adds a band of `blocks` blocks, across and down, of which nothing was said yet. Gives its number.
    pub fn add(&mut self, blocks: (u32, u32), free: &mut usize) -> Result<u32, Full> {
        // the root of the tree speaks for all the blocks
        let level = blocks.0.max(blocks.1).next_power_of_two().ilog2();
        pay(free, size_of::<Entry>())?;
        let root = Entry {
            place: 0,
            pair: [NONE, level << 10],
        };
        grow(&mut self.bands, free)?;
        self.bands.push(Band {
            blocks,
            entries: vec![root],
            ..Band::default()
        });
        Ok(self.bands.len() as u32 - 1)
    }

    /// The same as `other`, in the memory that is there.
    pub fn copy_from(&mut self, other: &Sparse) {
        self.bands.resize_with(other.bands.len(), Band::default);
        for (to, from) in self.bands.iter_mut().zip(&other.bands) {
            to.entries.clone_from(&from.entries);
            to.nodes.clone_from(&from.nodes);
            (to.blocks, to.next_layer) = (from.blocks, from.next_layer);
        }
    }

    /// Bytes that it holds on to.
    pub fn held(&self) -> usize {
        let bands = self.bands.iter().map(|band| held(&band.entries) + held(&band.nodes));
        held(&self.bands) + bands.sum::<usize>() + held(&self.list) + self.children.capacity() * size_of::<Child>()
    }

    /// Bytes that a copy goes through, about: an allocation is worth some.
    pub fn weight(&self) -> usize {
        let of_band = |band: &Band| 256 + size_of_val(&band.entries[..]) + size_of_val(&band.nodes[..]);
        self.bands.iter().map(of_band).sum()
    }

    /// The blocks of rows `rows` of a band that some packet included: their numbers, row after row, and their pairs.
    pub fn included(&self, band: u32, rows: Range<u32>) -> impl DoubleEndedIterator<Item = (u32, Pair)> {
        let Band { blocks, entries, .. } = &self.bands[band as usize];
        let first = |row: u32| entries.partition_point(|entry| entry.place >> 16 < row);
        let entries = entries[first(rows.start)..first(rows.end)].iter();
        entries
            .filter(|entry| BlockState::is_included(entry.pair))
            .map(|entry| ((entry.place >> 16) * blocks.0 + (entry.place & 0xFFFF), entry.pair))
    }

    /// The same for the whole band, to be changed, and how many entries that goes through.
    pub fn included_mut(&mut self, band: u32) -> (impl Iterator<Item = &mut Pair>, usize) {
        let entries = &mut self.bands[band as usize].entries;
        let count = entries.len();
        let pairs = entries.iter_mut().map(|entry| &mut entry.pair);
        (pairs.filter(|pair| BlockState::is_included(**pair)), count)
    }

    /// Reads what the header of a packet that is not empty says of a band.
    pub fn read(&mut self, band: u32, header: &mut BandHeader) -> Result<(), Stop> {
        self.list.clear();
        self.children.clear();
        let mut taken = 0;
        let read = self.walk(band, header, &mut taken);
        // where the bits stopped, the rest is as it was
        let own = &mut self.bands[band as usize];
        for entry in &own.entries[taken..] {
            grow(&mut self.list, header.free)?;
            self.list.push(*entry);
        }
        if own.entries.capacity() < self.list.len() {
            // (never both at a time)
            *header.free += held(&own.entries);
            own.entries = vec![];
            pay(header.free, self.list.len() * size_of::<Entry>())?;
            own.entries.reserve_exact(self.list.len());
        }
        own.entries.clear();
        own.entries.extend_from_slice(&self.list);
        own.next_layer = header.layer + 1;
        read
    }

    /// Goes through the entries of a band, and through what comes in the place of some of them. `taken`: how many are done with.
    fn walk(&mut self, band: u32, header: &mut BandHeader, taken: &mut usize) -> Result<(), Stop> {
        let Sparse { bands, list, children } = self;
        let Band {
            blocks,
            entries,
            nodes,
            next_layer,
        } = &mut bands[band as usize];
        loop {
            header.steps += 1;
            // whatever is under the same node comes before what is not (an entry and a child are never at the same place)
            let entry = entries.get(*taken).copied();
            let is_child = |child: &Reverse<Child>| entry.is_none_or(|entry| child.0.place < entry.place);
            let child = match (children.peek().filter(|child| is_child(child)), entry) {
                (Some(&Reverse(child)), _) => {
                    children.pop();
                    child
                }
                (None, None) => return Ok(()),
                (None, Some(Entry { place, pair })) if BlockState::is_included(pair) => {
                    let mut block = BlockState::of(pair);
                    if header.bits.bit() {
                        header.block(&mut block)?;
                    }
                    grow(list, header.free)?;
                    list.push(Entry { place, pair: block.pair() });
                    *taken += 1;
                    continue;
                }
                (
                    None,
                    Some(Entry {
                        place,
                        pair: [above, level],
                    }),
                ) => {
                    *taken += 1;
                    Child {
                        place,
                        level: level >> 10,
                        above,
                        layer: *next_layer,
                    }
                }
            };
            let Child {
                place,
                level,
                above,
                layer,
            } = child;
            let first_layer = number_below(header.bits, layer, header.layer + 1);
            let pair = match first_layer {
                None if header.bits.are_over() => return Err(Stop::Cut),
                // still in doubt
                None => [above, level << 10],
                Some(_) if level == 0 => {
                    let empty = empty_planes(nodes, above, header.bits).ok_or(Stop::Cut)?;
                    // a block with too many has nothing to show, but its neighbours may be good
                    let mut block = BlockState::new(header.planes.saturating_sub(empty));
                    header.block(&mut block)?;
                    block.pair()
                }
                Some(layer) => {
                    grow(nodes, header.free)?;
                    nodes.push(Node { above, empty_planes: 0 });
                    let (above, level) = (nodes.len() as u32 - 1, level - 1);
                    for corner in [0, 1, 1 << 16, 1 << 16 | 1] {
                        let place = place + (corner << level);
                        // the tree has no node beside the blocks or below them
                        if place & 0xFFFF < blocks.0 && place >> 16 < blocks.1 {
                            header.steps += 1;
                            grow_queue(children, header.free)?;
                            children.push(Reverse(Child {
                                place,
                                level,
                                above,
                                layer,
                            }));
                        }
                    }
                    continue;
                }
            };
            grow(list, header.free)?;
            list.push(Entry { place, pair });
        }
    }
}

/// Room for one more child.
#[inline(always)]
fn grow_queue(children: &mut BinaryHeap<Reverse<Child>>, free: &mut usize) -> Result<(), Full> {
    if children.len() == children.capacity() {
        let mut list = std::mem::take(children).into_vec();
        grow(&mut list, free)?;
        *children = BinaryHeap::from(list);
    }
    Ok(())
}

/// Reads how many planes are empty in a block under node `above`, and first under the nodes above it where that was not read yet. `None`
/// when the bits are over, or say more than any band has.
fn empty_planes(nodes: &mut [Node], above: u32, bits: &mut HeaderBits) -> Option<u32> {
    // up to the first node where it was, then down again
    let (mut unread, mut count) = ([0; DEPTH], 0);
    let (mut at, mut least) = (above, 0);
    while at != NONE {
        let node = nodes[at as usize];
        if node.empty_planes > 0 {
            least = node.empty_planes - 1;
            break;
        }
        (unread[count], count, at) = (at, count + 1, node.above);
    }
    for &at in unread[..count].iter().rev() {
        least = number(bits, least, EMPTY_PLANES)?;
        nodes[at as usize].empty_planes = least + 1;
    }
    number(bits, least, EMPTY_PLANES)
}
