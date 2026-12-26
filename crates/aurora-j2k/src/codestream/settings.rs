//! How a tile and its components are coded: the COD, COC, QCD, QCC, RGN and POC segments, of the main header or of a tile's.

use super::block_style::BlockStyle;
use super::fields::Fields;
use super::markers::{COC, COD, POC, QCC, QCD, RGN};
use super::quantiser::Quantiser;
use crate::picture::Error::{self, Damaged};
use std::collections::BTreeMap;
use std::ops::Range;

/// The segments that both kinds of headers may hold, and that change how the packets are read.
pub const SETTINGS: [u16; 6] = [COD, COC, QCD, QCC, RGN, POC];
/// The most levels that Part 1 allows.
const LEVELS: u8 = 32;

/// In which order the packets of a tile come: Layers, Resolutions, Components and Positions, from the slowest to the fastest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progression {
    Lrcp,
    Rlcp,
    Rpcl,
    Pcrl,
    Cprl,
}

impl Progression {
    fn read(fields: &mut Fields) -> Result<Progression, Error> {
        use Progression::*;
        [Lrcp, Rlcp, Rpcl, Pcrl, Cprl]
            .get(usize::from(fields.u8()?))
            .copied()
            .ok_or(Damaged("the order of the packets"))
    }
}

/// What all the components of a tile share.
#[derive(Debug, Clone, Copy)]
pub struct Packaging {
    pub progression: Progression,
    pub layers: u32,
    /// The first three components are a luma and two chromas.
    pub has_colour_transform: bool,
    /// SOP markers may start the packets, EPH markers end their headers.
    pub has_sop: bool,
    pub has_eph: bool,
}

/// How a component is cut and coded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coding {
    /// How many times its picture was halved.
    pub levels: u32,
    /// log2 of the columns and of the rows of a block.
    pub block_size: (u32, u32),
    pub style: BlockStyle,
    /// The lossless wavelet, on whole numbers.
    pub is_reversible: bool,
    /// log2 of the sides of a precinct, by resolution. None is given: the largest, for all.
    precincts: Vec<(u32, u32)>,
}

impl Coding {
    fn read(fields: &mut Fields, has_precincts: bool) -> Result<Coding, Error> {
        let levels = fields.u8()?;
        let block_size = (u32::from(fields.u8()? & 15) + 2, u32::from(fields.u8()? & 15) + 2);
        // 4096 samples in all, at most (and 1024 a side, for no side is below 4)
        if levels > LEVELS || block_size.0 + block_size.1 > 12 {
            return Err(Damaged("the size of the blocks"));
        }
        let style = BlockStyle::from_bits(fields.u8()?).ok_or(Damaged("the block coder"))?;
        let is_reversible = match fields.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Damaged("the wavelet")),
        };
        let mut precincts = vec![];
        if has_precincts {
            for resolution in 0..=levels {
                let sides = fields.u8()?;
                let (width, height) = (u32::from(sides & 15), u32::from(sides >> 4));
                // above the lowest resolution a precinct is halved in each band: it has two samples a side at least
                if resolution > 0 && (width == 0 || height == 0) {
                    return Err(Damaged("the size of the precincts"));
                }
                precincts.push((width, height));
            }
        }
        Ok(Coding {
            levels: levels.into(),
            block_size,
            style,
            is_reversible,
            precincts,
        })
    }

    /// log2 of the sides of the precincts of a resolution.
    pub fn precinct_size(&self, resolution: u32) -> (u32, u32) {
        self.precincts.get(resolution as usize).copied().unwrap_or((15, 15))
    }
}

/// A stretch of packets in an order of its own: an entry of a POC segment.
#[derive(Debug, Clone)]
pub struct Stretch {
    pub resolutions: Range<u32>,
    pub components: Range<u32>,
    /// Packets of the layers below that one, but those that an earlier stretch gave.
    pub layers: u32,
    pub progression: Progression,
}

/// The settings that one header gives. A component may have its own, that count before those for all of them.
#[derive(Debug, Clone)]
pub struct Settings {
    pub packaging: Option<Packaging>,
    coding: Option<Coding>,
    codings: BTreeMap<u32, Coding>,
    quantiser: Option<Quantiser>,
    quantisers: BTreeMap<u32, Quantiser>,
    region_shifts: BTreeMap<u32, u32>,
    stretches: Vec<Stretch>,
}

/// Those of a tile whose headers say nothing.
pub static NO_SETTINGS: Settings = Settings::NONE;

impl Default for Settings {
    fn default() -> Self {
        Settings::NONE
    }
}

impl Settings {
    /// Those of a header that says nothing.
    pub const NONE: Settings = Settings {
        packaging: None,
        coding: None,
        codings: BTreeMap::new(),
        quantiser: None,
        quantisers: BTreeMap::new(),
        region_shifts: BTreeMap::new(),
        stretches: vec![],
    };

    /// Whether a segment of that marker is one of them.
    pub fn have(marker: u16) -> bool {
        SETTINGS.contains(&marker)
    }

    /// Takes a segment that both kinds of headers may hold; one of another kind says nothing of the pixels. `components`: how many there
    /// are. False when something of the segment had to be put right, or when it is longer than what it says.
    pub fn take(&mut self, marker: u16, segment: &[u8], components: usize) -> Result<bool, Error> {
        let mut fields = Fields(segment);
        let mut is_sound = true;
        match marker {
            COD => {
                let flags = fields.u8()?;
                let progression = Progression::read(&mut fields)?;
                let layers = u32::from(fields.u16()?);
                let colour_transform = fields.u8()?;
                if layers == 0 || colour_transform > 1 {
                    return Err(Damaged("the coding of the tiles"));
                }
                self.packaging = Some(Packaging {
                    progression,
                    layers,
                    has_colour_transform: colour_transform == 1,
                    has_sop: flags & 2 != 0,
                    has_eph: flags & 4 != 0,
                });
                self.coding = Some(Coding::read(&mut fields, flags & 1 != 0)?);
            }
            COC => {
                let component = fields.component(components)?;
                let has_precincts = fields.u8()? & 1 != 0;
                self.codings.insert(component, Coding::read(&mut fields, has_precincts)?);
            }
            QCD => {
                let (quantiser, was_right) = Quantiser::read(&mut fields)?;
                is_sound = was_right;
                self.quantiser = Some(quantiser);
            }
            QCC => {
                let component = fields.component(components)?;
                let (quantiser, was_right) = Quantiser::read(&mut fields)?;
                is_sound = was_right;
                self.quantisers.insert(component, quantiser);
            }
            RGN => {
                let component = fields.component(components)?;
                if fields.u8()? != 0 {
                    return Err(Damaged("the kind of the region of interest"));
                }
                self.region_shifts.insert(component, fields.u8()?.into());
            }
            POC => {
                while !fields.is_empty() {
                    let (first_resolution, first_component) = (fields.u8()?, fields.component(components)?);
                    let layers = u32::from(fields.u16()?);
                    let (last_resolution, last_component) = (fields.u8()?, fields.component(components)?);
                    self.stretches.push(Stretch {
                        resolutions: first_resolution.into()..last_resolution.into(),
                        // 0 stands for all of them, where their number does not fit
                        components: first_component..if last_component == 0 { u32::MAX } else { last_component },
                        layers,
                        progression: Progression::read(&mut fields)?,
                    });
                }
            }
            _ => return Ok(true),
        }
        Ok(is_sound && fields.is_empty())
    }

    /// Adds what a later header of the same tile says: it counts before what was said until then.
    pub fn add(&mut self, later: Settings) {
        self.packaging = later.packaging.or(self.packaging);
        self.coding = later.coding.or(self.coding.take());
        self.quantiser = later.quantiser.or(self.quantiser.take());
        self.codings.extend(later.codings);
        self.quantisers.extend(later.quantisers);
        self.region_shifts.extend(later.region_shifts);
        self.stretches.extend(later.stretches);
    }

    /// How uneven its quantisers are: those of an encoder next to not at all.
    pub fn unevenness(&self) -> u32 {
        self.quantiser
            .iter()
            .chain(self.quantisers.values())
            .map(Quantiser::unevenness)
            .sum()
    }
}

/// The settings of a tile: its own, and those of the main header where it has none.
#[derive(Clone, Copy)]
pub struct TileSettings<'a> {
    pub main: &'a Settings,
    pub own: &'a Settings,
}

impl<'a> TileSettings<'a> {
    pub fn coding(&self, component: u32) -> Result<&'a Coding, Error> {
        let of = |settings: &'a Settings| settings.codings.get(&component).or(settings.coding.as_ref());
        of(self.own).or(of(self.main)).ok_or(Damaged("no coding style"))
    }

    pub fn quantiser(&self, component: u32) -> Result<&'a Quantiser, Error> {
        let of = |settings: &'a Settings| settings.quantisers.get(&component).or(settings.quantiser.as_ref());
        of(self.own).or(of(self.main)).ok_or(Damaged("no quantiser"))
    }

    /// Planes that the region of interest of a component is moved up by; 0 when it has none.
    pub fn region_shift(&self, component: u32) -> u32 {
        let of = |settings: &Settings| settings.region_shifts.get(&component).copied();
        of(self.own).or(of(self.main)).unwrap_or(0)
    }

    pub fn packaging(&self) -> Result<Packaging, Error> {
        self.own.packaging.or(self.main.packaging).ok_or(Damaged("no coding style"))
    }

    /// The stretches of its packets; empty when they all come in the order of the [`Packaging`].
    pub fn stretches(&self) -> &'a [Stretch] {
        if self.own.stretches.is_empty() {
            &self.main.stretches
        } else {
            &self.own.stretches
        }
    }
}
