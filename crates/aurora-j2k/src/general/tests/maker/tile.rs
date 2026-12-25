//! Where the parts of a tile are, and the order of its packets.

use super::options::{Change, Options, Place};
use super::rect::Rect;
use std::collections::BTreeMap;

pub struct Tile<'a> {
    pub options: &'a Options,
    pub number: u64,
    /// On the reference grid.
    place: Rect,
}

/// Which packet it is.
#[derive(Clone, Copy)]
pub struct PacketName {
    /// The change of the order that it comes with, by number.
    pub change: usize,
    pub layer: u32,
    pub resolution: u32,
    pub component: u32,
    pub precinct: u64,
}

impl<'a> Tile<'a> {
    pub fn new(options: &'a Options, number: u64) -> Tile<'a> {
        let place = options.tile(number);
        Tile { options, number, place }
    }

    /// A component, on its own grid.
    pub fn component(&self, component: u32) -> Rect {
        self.place.divided(self.options.components[component as usize].step)
    }

    pub fn resolution(&self, component: u32, resolution: u32) -> Rect {
        self.component(component).halved(self.levels(component) - resolution)
    }

    fn levels(&self, component: u32) -> u32 {
        self.options.style_of(self.number, component).levels
    }

    /// log2 of the sides of a precinct, and how many there are across and down.
    pub fn precincts(&self, component: u32, resolution: u32) -> ((u32, u32), (u64, u64)) {
        let sides = self.options.style_of(self.number, component).precinct(resolution);
        let Rect { columns, rows } = self.resolution(component, resolution);
        let count = |side: std::ops::Range<u64>, precinct: u32| side.end.div_ceil(1 << precinct) - (side.start >> precinct);
        let is_empty = columns.is_empty() || rows.is_empty();
        (
            sides,
            if is_empty {
                (0, 0)
            } else {
                (count(columns, sides.0), count(rows, sides.1))
            },
        )
    }

    /// How many precincts a component has in a resolution, which it may not have.
    fn precinct_count(&self, component: u32, resolution: u32) -> u64 {
        if resolution > self.levels(component) {
            return 0;
        }
        let (_, (across, down)) = self.precincts(component, resolution);
        across * down
    }

    /// The precinct that comes with a place of the reference grid, if there is one: the conditions of B.12.1.3 to B.12.1.5.
    fn precinct_at(&self, (column, row): (u64, u64), component: u32, resolution: u32) -> Option<u64> {
        if self.precinct_count(component, resolution) == 0 {
            return None;
        }
        let halvings = self.levels(component) - resolution;
        let step = self.options.components[component as usize].step;
        let (sides, (across, _)) = self.precincts(component, resolution);
        let area = self.resolution(component, resolution);
        let index = |place: u64, step: u64, side: u32, tile: u64, first: u64| {
            let starts_here = place.is_multiple_of(step << (side + halvings));
            let is_cut_there = place == tile && !(first << halvings).is_multiple_of(1 << (side + halvings));
            (starts_here || is_cut_there).then(|| (place.div_ceil(step << halvings) >> side) - (first >> side))
        };
        let down = index(row, step.1, sides.1, self.place.rows.start, area.rows.start)?;
        Some(down * across + index(column, step.0, sides.0, self.place.columns.start, area.columns.start)?)
    }

    /// The packets, in the order of the file: the loops of B.12.1, as the standard writes them.
    pub fn packets(&self) -> Vec<PacketName> {
        let options = self.options;
        let components = options.components.len() as u32;
        let whole = [Change {
            resolutions: 0..33,
            components: 0..components,
            layers: options.layers,
            order: options.order,
        }];
        let changes = if options.changes_in == Place::Nowhere {
            &whole[..]
        } else {
            &options.changes[..]
        };
        let most_levels = (0..components).map(|component| self.levels(component)).max().unwrap_or(0);
        let mut layers_sent: BTreeMap<(u32, u32, u64), u32> = BTreeMap::new();
        let mut packets = vec![];
        for (change, stretch) in changes.iter().enumerate() {
            let layers = 0..stretch.layers.min(options.layers);
            let resolutions = stretch.resolutions.start..stretch.resolutions.end.min(most_levels + 1);
            let components = stretch.components.start..stretch.components.end.min(components);
            // those that an earlier change has sent do not come again
            let mut send = |layer: u32, resolution: u32, component: u32, precinct: u64| {
                let sent = layers_sent.entry((resolution, component, precinct)).or_default();
                if *sent == layer {
                    *sent += 1;
                    packets.push(PacketName {
                        change,
                        layer,
                        resolution,
                        component,
                        precinct,
                    });
                }
            };
            // all the precincts of a layer, and all the layers of the precinct of a place
            let mut send_layer = |layer: u32, resolution: u32, component: u32| {
                (0..self.precinct_count(component, resolution)).for_each(|precinct| send(layer, resolution, component, precinct));
            };
            match stretch.order {
                0 => {
                    for layer in layers {
                        for resolution in resolutions.clone() {
                            components.clone().for_each(|component| send_layer(layer, resolution, component));
                        }
                    }
                    continue;
                }
                1 => {
                    for resolution in resolutions {
                        for layer in layers.clone() {
                            components.clone().for_each(|component| send_layer(layer, resolution, component));
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let mut send_place = |place: (u64, u64), resolution: u32, component: u32| {
                if let Some(precinct) = self.precinct_at(place, component, resolution) {
                    layers.clone().for_each(|layer| send(layer, resolution, component, precinct));
                }
            };
            match stretch.order {
                2 => {
                    for resolution in resolutions {
                        for place in self.place.places() {
                            components.clone().for_each(|component| send_place(place, resolution, component));
                        }
                    }
                }
                3 => {
                    for place in self.place.places() {
                        for component in components.clone() {
                            resolutions.clone().for_each(|resolution| send_place(place, resolution, component));
                        }
                    }
                }
                _ => {
                    for component in components {
                        for place in self.place.places() {
                            resolutions.clone().for_each(|resolution| send_place(place, resolution, component));
                        }
                    }
                }
            }
        }
        packets
    }
}
