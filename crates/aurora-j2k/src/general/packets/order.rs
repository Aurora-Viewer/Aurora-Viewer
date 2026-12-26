//! The five orders in which the packets of a tile may come, and the changes from one to another.
//!
//! A file may change the order of its packets thousands of times, over thousands of components, and each change passes over the packets
//! that came before. None of them is ever looked at again here. All the precincts of a resolution of a component give their layers at the
//! same change, so that how many it gave says all; and a tree of minima ([`Given`]) finds those that have some left without a look at the
//! others. What is left costs what its packets do, and each of these is a byte at least.

use super::Packets;
use super::packet::{Place, Source, Stop};
use crate::codestream::{Progression, Stretch};
use crate::general::geometry::Geometry;
use crate::general::memory::{grow, held, pay};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

/// Steps that a place on the reference grid costs, and a part that is to be put in order among others.
const PLACE_STEPS: u64 = 16;
const SORT_STEPS: u64 = 16;

/// A resolution of a component, and the first of its layers that did not come yet.
#[derive(Clone, Copy)]
struct Part {
    /// Its number among those of the [`super::Geometry`].
    component: u32,
    resolution: u32,
    from: u32,
}

impl Part {
    fn by_resolution(&self) -> (u32, u32) {
        (self.resolution, self.component)
    }

    fn by_component(&self) -> (u32, u32) {
        (self.component, self.resolution)
    }
}

/// Whether an order comes to all the components of a resolution before the next one, among the packets of a layer or of a place.
fn is_by_resolution(progression: Progression) -> bool {
    !matches!(progression, Progression::Pcrl | Progression::Cprl)
}

/// How many layers each resolution of each component gave.
struct Given {
    /// Components, made up to a power of two.
    width: usize,
    /// For each resolution, `2 * width` numbers: the second one is the least of all, numbers `2 * n` and `2 * n + 1` are those that number
    /// `n` is the least of, and the last `width` are those of the components.
    least: Vec<u16>,
}

/// More layers than any file has. What has no packet gave them all.
const ALL: u16 = u16::MAX;

impl Given {
    /// Nothing yet, for the resolutions that have packets. Takes the memory out of `free`.
    fn new(geometry: &Geometry, source: &mut Source, free: &mut usize) -> Result<Given, Stop> {
        let width = geometry.components.len().next_power_of_two();
        let size = 2 * width * geometry.most_resolutions as usize;
        pay(free, size * size_of::<u16>())?;
        source.spend(size as u64 / 8)?;
        let mut least = vec![ALL; size];
        for (index, component) in geometry.components.iter().enumerate() {
            let own = geometry.resolutions(index);
            source.spend(own.len() as u64)?;
            for (resolution, _) in (component.lowest..).zip(own).filter(|(_, own)| own.precincts.0 > 0) {
                least[2 * width * resolution as usize + width + index] = 0;
            }
        }
        for tree in least.chunks_exact_mut(2 * width) {
            for node in (1..width).rev() {
                tree[node] = tree[2 * node].min(tree[2 * node + 1]);
            }
        }
        Ok(Given { width, least })
    }

    /// Adds to `parts` those `components` that gave less than `layers` layers of a resolution: from now on they gave them. Says how many
    /// steps it took.
    fn take(&mut self, resolution: u32, components: &Range<u32>, layers: u16, parts: &mut Vec<Part>) -> u64 {
        let size = 2 * self.width;
        let tree = self.least.get_mut(size * resolution as usize..size * (resolution as usize + 1));
        let mut each = |component: u32, from: u16| {
            parts.push(Part {
                component,
                resolution,
                from: from.into(),
            });
        };
        tree.map_or(0, |tree| raise(tree, 1, 0..self.width as u32, components, layers, &mut each))
    }
}

/// Raises to `layers` the numbers of `wanted` that are below, among those under `node`, which are those of `all`.
fn raise(tree: &mut [u16], node: usize, all: Range<u32>, wanted: &Range<u32>, layers: u16, each: &mut impl FnMut(u32, u16)) -> u64 {
    if tree[node] >= layers || all.end <= wanted.start || wanted.end <= all.start {
        return 1;
    }
    if all.len() == 1 {
        each(all.start, tree[node]);
        tree[node] = layers;
        return 1;
    }
    let middle = all.start.midpoint(all.end);
    let steps = raise(tree, 2 * node, all.start..middle, wanted, layers, each);
    let steps = steps + raise(tree, 2 * node + 1, middle..all.end, wanted, layers, each);
    tree[node] = tree[2 * node].min(tree[2 * node + 1]);
    steps + 1
}

/// The next precinct of a resolution of a component, in the order in which they come: by their places on the reference grid, from top to
/// bottom, then from left to right; those at the same place in the order of the parts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Next {
    row_place: u64,
    column_place: u64,
    /// The number of its part.
    part: usize,
    row: u32,
    column: u32,
}

#[derive(Clone, Copy)]
enum Side {
    Across,
    Down,
}

impl Packets {
    /// Reads the packets of the tile: those of each stretch, but those that came with an earlier one.
    pub fn in_order(&mut self, stretches: &[Stretch], source: &mut Source) -> Result<(), Stop> {
        let mut parts = vec![];
        if let [stretch] = stretches {
            self.list(stretch, &mut parts, source)?;
            self.stretch(&mut parts, stretch, source)?;
        } else {
            let mut given = Given::new(&self.geometry, source, &mut self.told.free)?;
            // no more than all of them at a time
            let listed = (0..self.geometry.components.len()).map(|component| self.geometry.resolutions(component).len());
            let most = listed.sum();
            pay(&mut self.told.free, most * size_of::<Part>())?;
            parts.reserve_exact(most);
            for stretch in stretches {
                parts.clear();
                let (components, resolutions) = self.wanted(stretch);
                let layers = stretch.layers.min(source.packaging.layers) as u16;
                let steps = resolutions.map(|resolution| given.take(resolution, &components, layers, &mut parts));
                source.spend(4 + steps.sum::<u64>())?;
                self.stretch(&mut parts, stretch, source)?;
            }
            self.told.free += held(&given.least);
        }
        self.told.free += held(&parts);
        Ok(())
    }

    /// The components of a stretch, by their numbers among those of the [`Geometry`], which are not all those of the file; and its
    /// resolutions.
    fn wanted(&self, stretch: &Stretch) -> (Range<u32>, Range<u32>) {
        let own = &self.geometry.components;
        let index = |number: u32| own.partition_point(|component| component.number < number) as u32;
        let resolutions = stretch.resolutions.start..stretch.resolutions.end.min(self.geometry.most_resolutions);
        (index(stretch.components.start)..index(stretch.components.end), resolutions)
    }

    /// Lists the parts of the only stretch of a tile that have packets, in the order in which it comes to them. Those that come after more
    /// packets than the tile has bytes are left out: a hundred bytes may announce half a million of them.
    fn list(&mut self, stretch: &Stretch, parts: &mut Vec<Part>, source: &mut Source) -> Result<(), Stop> {
        let (components, resolutions) = self.wanted(stretch);
        let is_by_resolution = is_by_resolution(stretch.progression);
        let (slow, fast) = if is_by_resolution {
            (resolutions, components)
        } else {
            (components, resolutions)
        };
        // (in the order of places, the first packets of all of them may come before the second one of any)
        let most = if stretch.progression == Progression::Pcrl {
            usize::MAX
        } else {
            source.byte_count()
        };
        for slow in slow {
            if parts.len() > most {
                break;
            }
            source.spend(fast.len() as u64)?;
            for fast in fast.clone() {
                let (component, resolution) = if is_by_resolution { (fast, slow) } else { (slow, fast) };
                let own = &self.geometry.components[component as usize];
                let is_listed = (own.lowest..=own.levels).contains(&resolution);
                if is_listed && self.geometry.resolution(component as usize, resolution).precincts.0 > 0 {
                    grow(parts, &mut self.told.free)?;
                    parts.push(Part {
                        component,
                        resolution,
                        from: 0,
                    });
                }
            }
        }
        Ok(())
    }

    /// Reads the layers that some parts have left: they come by resolution, then by component, or in the order of the only stretch.
    fn stretch(&mut self, parts: &mut [Part], stretch: &Stretch, source: &mut Source) -> Result<(), Stop> {
        let of_resolution = |one: &Part, other: &Part| one.resolution == other.resolution;
        let of_component = |one: &Part, other: &Part| one.component == other.component;
        let layers = stretch.layers.min(source.packaging.layers);
        source.spend(SORT_STEPS * parts.len() as u64)?;
        if !is_by_resolution(stretch.progression) {
            parts.sort_unstable_by_key(Part::by_component);
        }
        match stretch.progression {
            Progression::Lrcp => self.by_layer(parts, layers, source),
            Progression::Rlcp => parts
                .chunk_by_mut(of_resolution)
                .try_for_each(|some| self.by_layer(some, layers, source)),
            Progression::Rpcl => parts
                .chunk_by(of_resolution)
                .try_for_each(|some| self.by_place(some, layers, source)),
            Progression::Pcrl => self.by_place(parts, layers, source),
            Progression::Cprl => parts
                .chunk_by(of_component)
                .try_for_each(|some| self.by_place(some, layers, source)),
        }
    }

    /// The layers of some parts one after the other, in each of them the parts by resolution, and all the precincts of a part.
    fn by_layer(&mut self, parts: &mut [Part], layers: u32, source: &mut Source) -> Result<(), Stop> {
        // Those that have the layer are the first ones, and there are more and more of them. (Another way would be to pass over the others
        // in each layer: a component that has only its last one left would be passed over 65534 times. And a sort that keeps the order of
        // equals asks for as much memory as the list.)
        parts.sort_unstable_by_key(|part| part.from);
        let mut count = 0;
        for layer in parts.first().map_or(0, |part| part.from)..layers {
            let more = parts[count..].iter().take_while(|part| part.from <= layer).count();
            if more > 0 {
                count += more;
                parts[..count].sort_unstable_by_key(Part::by_resolution);
            }
            for &Part { component, resolution, .. } in &parts[..count] {
                for precinct in 0..self.geometry.resolution(component as usize, resolution).precinct_count() {
                    let place = Place {
                        component,
                        resolution,
                        precinct,
                    };
                    self.packet(place, layer, source)?;
                }
            }
        }
        Ok(())
    }

    /// Where column `index` of the precincts of a resolution comes on the reference grid, or row `index`.
    fn place(&self, source: &Source, part: &Part, side: Side, index: u32) -> u64 {
        let component = &self.geometry.components[part.component as usize];
        let halvings = component.levels - part.resolution;
        let resolution = self.geometry.resolution(part.component as usize, part.resolution);
        let step = source.request.stream.grid.components[component.number as usize].step;
        let (first, size, start, step, tile_start) = match side {
            Side::Across => (
                resolution.first_precinct.0,
                resolution.precinct_size.0,
                resolution.start.0,
                step.0,
                source.tile_start.0,
            ),
            Side::Down => (
                resolution.first_precinct.1,
                resolution.precinct_size.1,
                resolution.start.1,
                step.1,
                source.tile_start.1,
            ),
        };
        let edge = u64::from(first + index) << size;
        // a precinct that the edge of the tile cuts comes with the first row or column of the tile
        if edge < u64::from(start) {
            tile_start
        } else {
            (edge << halvings) * step
        }
    }

    /// The precincts of some parts in the order of their places on the reference grid, and all the layers of each.
    fn by_place(&mut self, parts: &[Part], layers: u32, source: &mut Source) -> Result<(), Stop> {
        // The next precinct of each of them waits in a queue: a thousand components cost what their packets cost, never a look at all of
        // them for each packet
        let memory = parts.len() * size_of::<Reverse<Next>>();
        pay(&mut self.told.free, memory)?;
        let first = |part: usize| {
            Reverse(Next {
                row_place: self.place(source, &parts[part], Side::Down, 0),
                column_place: self.place(source, &parts[part], Side::Across, 0),
                part,
                row: 0,
                column: 0,
            })
        };
        let mut queue: BinaryHeap<_> = (0..parts.len()).map(first).collect();
        while let Some(Reverse(next)) = queue.pop() {
            source.spend(PLACE_STEPS)?;
            let part = &parts[next.part];
            let (across, down) = self.geometry.resolution(part.component as usize, part.resolution).precincts;
            let place = Place {
                component: part.component,
                resolution: part.resolution,
                precinct: u64::from(next.row) * u64::from(across) + u64::from(next.column),
            };
            (part.from..layers).try_for_each(|layer| self.packet(place, layer, source))?;
            if next.column + 1 < across {
                let column = next.column + 1;
                queue.push(Reverse(Next {
                    column_place: self.place(source, part, Side::Across, column),
                    column,
                    ..next
                }));
            } else if next.row + 1 < down {
                let row = next.row + 1;
                queue.push(Reverse(Next {
                    row_place: self.place(source, part, Side::Down, row),
                    column_place: self.place(source, part, Side::Across, 0),
                    row,
                    column: 0,
                    ..next
                }));
            }
        }
        self.told.free += memory;
        Ok(())
    }
}
