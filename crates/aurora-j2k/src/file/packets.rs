//! The packets of a tile: which blocks each of them brings passes of, and where the bytes of these are (B.9 and B.10 of the standard).
//!
//! A texture of 1024 x 1024 has a hundred packets, half of which bring nothing: their first bits tell. The others go through their blocks
//! once, and note what comes for each in the same go. A file made to be slow gets no more than that, its layers times its blocks: 43 ms for
//! 250 layers over five components of 16384 x 16384 (December 2026).

use super::Refusal;
use super::grid::Grid;
use super::packet_bits::{Arrival, PacketBits};
use super::profile::{COMPONENTS, Header};
use super::tag_tree::{KNOWN_ZERO, Place, TOP, ask_above, first_below, tell_above};
use crate::bands::RESOLUTIONS;
use std::ops::Range;

/// The most components whose samples are of use: a fifth one is read and forgotten.
const USEFUL_COMPONENTS: usize = 4;

/// What the packets said of a block so far.
#[derive(Clone, Copy, Default)]
pub struct State {
    said: Said,
    /// The last one of its pieces. (Then, while they are put together, where the next one goes.)
    pub last: u32,
    pub length: u32,
}

/// Four numbers of a block, a byte each: they change all at once. Its passes, none as long as it has not come; its bit-planes; the bits of
/// its lengths ("Lblock"); and the pieces that its bytes come in.
#[derive(Clone, Copy, Default)]
struct Said(u32);

impl Said {
    /// Before the first packet that says something of a block.
    const NOTHING: Said = Said(3 << 16);

    /// After a packet brought some passes in one more piece.
    #[inline(always)]
    fn and(self, passes: u32, more_bits: u32) -> Said {
        Said(self.0 + passes + (more_bits << 16) + (1 << 24))
    }
}

impl State {
    const UNKNOWN: State = State {
        said: Said::NOTHING,
        last: 0,
        length: 0,
    };

    #[inline(always)]
    pub fn passes(&self) -> u32 {
        self.said.0 & 255
    }

    #[inline(always)]
    pub fn planes(&self) -> u32 {
        self.said.0 >> 8 & 255
    }

    #[inline(always)]
    fn length_bits(&self) -> u32 {
        self.said.0 >> 16 & 255
    }

    #[inline(always)]
    pub fn pieces(&self) -> u32 {
        self.said.0 >> 24
    }
}

/// What a packet brings to a block.
#[derive(Clone, Copy, Default)]
pub struct Piece {
    pub block: u32,
    /// Its bytes; there may be none.
    pub at: u32,
    pub length: u32,
    passes: u32,
}

/// What the packets of a tile said.
#[derive(Default)]
pub struct Packets {
    /// By component, then as in the grid. Those of a resolution hold what they held for another texture until it `has_come`.
    pub states: Vec<State>,
    /// By component, then as in the grid: the two trees of the bands. Of each node, its number and 1, once that is known; else 0.
    layers: Vec<u8>,
    empty_planes: Vec<u8>,
    /// In the order of the file, `count` of them; those past them are of no use.
    pieces: Vec<Piece>,
    count: usize,
    /// By component and resolution: a packet came that brought something.
    pub has_come: [[bool; RESOLUTIONS]; COMPONENTS],
    /// How many resolutions, from the coarsest on, have had all their packets.
    pub whole_resolutions: usize,
}

/// One packet.
#[derive(Clone, Copy)]
struct Packet {
    layer: u32,
    component: usize,
    resolution: usize,
    /// The layers that the packets before it said everything of, for the blocks that have not come: up to this one, not included.
    told: u32,
    /// Its blocks are to be decoded.
    is_kept: bool,
}

impl Packets {
    /// Reads the packets of `body`, up to the last one that the first `kept` levels need. Gives where it ends; `None` when the bytes stop
    /// before that.
    pub fn read(&mut self, grid: &mut Grid, header: &Header, kept: usize, body: &[u8]) -> Result<Option<usize>, Refusal> {
        self.begin(grid);
        let mut told = [[0; RESOLUTIONS]; COMPONENTS];
        let mut next = 0;
        let (outer, inner) = if header.is_by_resolution {
            (kept + 1, header.layers)
        } else {
            (header.layers, header.levels + 1)
        };
        for a in 0..outer {
            for b in 0..inner {
                let (layer, resolution) = if header.is_by_resolution { (b, a) } else { (a, b) };
                if a + 1 == outer && resolution > kept {
                    break;
                }
                if header.is_by_resolution || a + 1 == outer {
                    // those before it had their last ones
                    self.whole_resolutions = resolution;
                }
                for (component, told) in told.iter_mut().enumerate().take(grid.components) {
                    match body.get(next) {
                        None => return Ok(None),
                        // an empty packet is one bit
                        Some(0..=0x7F) => {
                            next += 1;
                            continue;
                        }
                        Some(_) => {}
                    }
                    let packet = Packet {
                        layer: layer as u32,
                        component,
                        resolution,
                        told: std::mem::replace(&mut told[resolution], layer as u8 + 1).into(),
                        is_kept: resolution <= kept && component < USEFUL_COMPONENTS,
                    };
                    match self.packet(grid, body, next, packet)? {
                        Some(end) => next = end,
                        None => return Ok(None),
                    }
                }
            }
        }
        self.whole_resolutions = kept + 1;
        Ok(Some(next))
    }

    /// What a record says of block `block`, in place of the packets: its bit-planes, and where its samples are, in `length` bytes. It is no
    /// block, if there are none.
    pub fn take_kept_block(&mut self, block: usize, planes: u8, at: usize, length: usize) {
        let (at, length) = (at as u32, length as u32);
        self.states[block] = State {
            said: Said(u32::from(length > 0) | u32::from(planes) << 8 | 1 << 24),
            last: self.count as u32,
            length,
        };
        if self.pieces.len() == self.count {
            self.pieces.push(Piece::default());
        }
        self.pieces[self.count] = Piece {
            block: block as u32,
            at,
            length,
            passes: 1,
        };
        self.count += 1;
    }

    /// What came for the blocks that are kept, in the order of the file; and the states, for what puts the pieces together.
    pub fn pieces(&mut self) -> (&[Piece], &mut [State]) {
        (&self.pieces[..self.count], &mut self.states)
    }

    /// Where the bytes of a block are that has only one piece.
    pub fn only_piece(&self, state: &State) -> u32 {
        self.pieces[state.last as usize].at
    }

    /// Nothing is known yet of the blocks of a texture that has this grid.
    pub fn begin(&mut self, grid: &Grid) {
        self.count = 0;
        self.has_come = Default::default();
        self.whole_resolutions = 0;
        // what the states held does not matter: those of a resolution are cleared when it comes
        let (blocks, nodes) = (grid.blocks * grid.components, grid.nodes * grid.components);
        if self.states.len() < blocks {
            self.states = vec![State::UNKNOWN; blocks.next_power_of_two()];
        }
        if self.layers.len() < nodes {
            self.layers = vec![0; nodes.next_power_of_two()];
            self.empty_planes = self.layers.clone();
        }
        for component in 0..grid.components {
            let top = component * grid.nodes + TOP;
            (self.layers[top], self.empty_planes[top]) = (KNOWN_ZERO, KNOWN_ZERO);
        }
    }

    /// Reads the packet at `at`, whose first bit says that it is not empty. Gives where the next one starts; `None` when it is cut.
    fn packet(&mut self, grid: &mut Grid, body: &[u8], at: usize, packet: Packet) -> Result<Option<usize>, Refusal> {
        let resolution = grid.resolutions[packet.resolution];
        let blocks = resolution.first..resolution.first + resolution.blocks;
        let (first_block, first_node) = (packet.component * grid.blocks, packet.component * grid.nodes);
        if !self.has_come[packet.component][packet.resolution] {
            // As long as nothing came for a resolution, a layer that brings nothing is a zero for each of its bands, and one more for each
            // layer that was not told. Most packets of the fine resolutions in the first layers are that and no more.
            let zeros = (packet.layer + 1 - packet.told) * u32::from(resolution.bands);
            let bits = body
                .get(at..)
                .and_then(|rest| rest.first_chunk())
                .map_or(u64::MAX, |bytes| u64::from_be_bytes(*bytes));
            if (1..63).contains(&zeros) && bits << 1 >> (64 - zeros) == 0 {
                return Ok(Some(at + (zeros as usize + 1).div_ceil(8)));
            }
            self.has_come[packet.component][packet.resolution] = true;
            grid.lay_out(packet.resolution);
            self.states[first_block..][blocks.clone()].fill(State::UNKNOWN);
            let nodes = resolution.first_node..resolution.first_node + resolution.nodes;
            self.layers[first_node..][nodes.clone()].fill(0);
            self.empty_planes[first_node..][nodes].fill(0);
        }

        // a piece a block at most
        let first = self.count;
        if self.pieces.len() < first + blocks.len() {
            self.pieces.resize((first + blocks.len()).next_power_of_two(), Piece::default());
        }
        let known = Known {
            first: (first_block + blocks.start) as u32,
            states: &mut self.states[first_block..][blocks.clone()],
            places: &grid.places[blocks],
            layers: &mut self.layers[first_node..][..grid.nodes],
            empty_planes: &mut self.empty_planes[first_node..][..grid.nodes],
            parents: &grid.parents[..grid.nodes],
        };
        let mut bits = PacketBits::new(body, at);
        // the one that says that it is not empty
        bits.bit();
        let (count, length) = known.arrivals(&mut bits, packet, &mut self.pieces[first..], first as u32)?;

        let start = (!bits.are_over()).then(|| bits.end());
        let end = start.map_or(usize::MAX, |start| start + length);
        if !packet.is_kept {
            return Ok((end <= body.len()).then_some(end));
        }
        let new = first..first + count;
        self.count = new.end;
        match start {
            Some(start) if end <= body.len() => {
                for piece in &mut self.pieces[new] {
                    piece.at += start as u32;
                }
                Ok(Some(end))
            }
            _ => {
                self.keep_what_is_there(new, start, body.len());
                Ok(None)
            }
        }
    }

    /// For a packet that is cut, whose pieces are `new` and whose bytes start at `start`, if its header is whole: the pieces that are all
    /// there count, and past the first one that is not there are still those of no byte at all, passes that the bytes before them were
    /// enough for. The others stay, with nothing, and the states forget what they brought.
    #[cold]
    fn keep_what_is_there(&mut self, new: Range<usize>, start: Option<usize>, end: usize) {
        // (the byte that only follows an FF may be missing: the header said everything)
        let mut next = start.unwrap_or(end).min(end);
        for piece in &mut self.pieces[new] {
            let length = piece.length as usize;
            if start.is_some() && next + length <= end {
                piece.at = next as u32;
                next += length;
            } else {
                let state = &mut self.states[piece.block as usize];
                state.said.0 -= piece.passes;
                state.length = state.length.wrapping_sub(piece.length);
                (piece.at, piece.length) = (end as u32, 0);
                next = end;
            }
        }
    }
}

/// What is known of the blocks of a resolution, and of the nodes above them.
struct Known<'a> {
    /// The number of the first block.
    first: u32,
    states: &'a mut [State],
    places: &'a [Place],
    layers: &'a mut [u8],
    empty_planes: &'a mut [u8],
    parents: &'a [u32],
}

impl Known<'_> {
    /// Reads the header of a packet, past its first bit: what it brings goes to `pieces` and to the states of the blocks, their bytes being
    /// told as if the first one was at 0, since the header does not tell where it ends. `number`: that of the first piece. Gives how many
    /// blocks something came for, and how many bytes. Once the bits are over, nothing more comes.
    #[inline(always)]
    fn arrivals(self, bits: &mut PacketBits, packet: Packet, pieces: &mut [Piece], number: u32) -> Result<(usize, usize), Refusal> {
        let Known {
            first,
            states,
            places,
            layers,
            empty_planes,
            parents,
        } = self;
        let (told, limit) = (packet.told, packet.layer + 1);
        let (mut count, mut length) = (0, 0);
        for (block, (state, place)) in states.iter_mut().zip(places).enumerate() {
            let above = place.above as usize;
            if state.passes() > 0 {
                bits.need(32);
                if !bits.bit() {
                    continue;
                }
            } else {
                if layers[above] == 0 {
                    if place.first_of > 0 {
                        *bits = ask_above(layers, parents, *bits, *place, told, limit);
                    }
                    if layers[above] == 0 {
                        continue;
                    }
                }
                bits.need(32);
                // it comes in this layer or, among those that the headers have not told of, in one from the first that has a block near it
                // on
                let least = told.max(u32::from(layers[above]) - 1);
                let has_come = if limit - least > 32 {
                    let layer;
                    (*bits, layer) = first_below(*bits, least, limit);
                    bits.need(32);
                    layer.is_some()
                } else {
                    bits.zeros_here(limit - least).1
                };
                if !has_come {
                    continue;
                }
                if empty_planes[above] == 0 {
                    *bits = tell_above(empty_planes, parents, *bits, *place);
                }
                // the planes that it has: as many as the node above leaves it, less one for each zero; none is for nothing right
                let most = u32::from(place.most_planes) + 1 - u32::from(empty_planes[above]);
                let planes = most - bits.zeros(most).0;
                if planes == 0 {
                    if bits.are_over() {
                        break;
                    }
                    return Err(Refusal("packet header"));
                }
                state.said.0 |= planes << 8;
                bits.need(32);
            }
            // (a header that is cut goes on with zeros, and they stand for the smallest numbers: never too much because of the cut)
            let Some(arrival) = bits.arrival(state.length_bits()) else {
                return Err(Refusal("packet header"));
            };
            let Arrival {
                passes,
                more_bits,
                length: more,
            } = arrival;
            if state.passes() + passes > 3 * state.planes() - 2 {
                return Err(Refusal("packet header"));
            }
            state.said = state.said.and(passes, more_bits);
            state.last = number + count as u32;
            state.length = state.length.wrapping_add(more);
            pieces[count] = Piece {
                block: first + block as u32,
                // (they are all there when the bytes are, and there are less than 2^32 of these)
                at: length as u32,
                length: more,
                passes,
            };
            count += 1;
            length += more as usize;
        }
        Ok((count, length))
    }
}
