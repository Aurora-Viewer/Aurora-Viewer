//! Every option of Part 1 by its name, each on a plain picture that nothing else makes special.

use super::block::{BYPASS, CAUSAL, PREDICTABLE, RESET, SYMBOLS, TERMINATE};
use super::options::{Boxes, Change, Component, Content, Options, Place, Quantiser, Steps, Style};
use super::rect::Rect;
use super::within;
use crate::witness::blocks::Dice;

type Apply = Box<dyn Fn(&mut Options, &mut Dice) + Send + Sync>;

pub struct Choice {
    pub name: String,
    apply: Apply,
}

#[derive(Default)]
struct Choices(Vec<Choice>);

impl Choices {
    fn add(&mut self, name: impl Into<String>, apply: impl Fn(&mut Options, &mut Dice) + Send + Sync + 'static) {
        self.0.push(Choice {
            name: name.into(),
            apply: Box::new(apply),
        });
    }

    fn add_picture(&mut self) {
        self.add("a corner elsewhere", |options, dice| {
            let corner = (within(dice, 1..=40), within(dice, 1..=40));
            options.move_to(corner, (0, 0));
        });
        self.add("the corners of the picture and of the tiles elsewhere", |options, dice| {
            let corner = (within(dice, 1..=40), within(dice, 1..=40));
            let of_tiles = (within(dice, 0..=corner.0), within(dice, 0..=corner.1));
            options.move_to(corner, of_tiles);
        });
        self.add("a corner that every level halves", |options, _| options.move_to((64, 128), (0, 0)));
        self.add("4 tiles", |options, _| {
            options.tile_size = (options.tile_size.0.div_ceil(2), options.tile_size.1.div_ceil(2));
        });
        self.add("small tiles", |options, dice| {
            let side = within(dice, 9..=30);
            options.tile_size = (side, side + 5);
        });
        self.add("tiles of 64 x 64", |options, _| options.tile_size = (64, 64));
        self.add("a tile far larger than the picture", |options, _| {
            options.tile_size = (u32::MAX.into(), u32::MAX.into())
        });
        self.add("1 x 1", |options, _| options.resize(1, 1));
        self.add("1 wide", |options, dice| options.resize(1, within(dice, 2..=90)));
        self.add("1 high", |options, dice| options.resize(within(dice, 2..=90), 1));
        // (long ones are made row after row, the others all at once)
        for (name, width, height) in [
            ("1 wide in an odd column", 1, 40),
            ("1 high in an odd row", 40, 1),
            ("1 wide and 4100 high in an odd column", 1, 4100),
            ("1 high and 4100 wide in an odd row", 4100, 1),
        ] {
            self.add(name, move |options, _| {
                options.resize(width, height);
                options.move_to((7, 7), (0, 0));
            });
        }
        self.add("2 to 5 a side", |options, dice| {
            options.resize(within(dice, 2..=5), within(dice, 2..=5))
        });
        self.add("256 x 256", |options, _| options.resize(256, 256));
        self.add("noise", |options, _| options.content = Content::Noise);
        self.add("one colour", |options, _| options.content = Content::OneValue);
    }

    fn add_components(&mut self) {
        for count in [1, 2, 4, 5, 9, 257] {
            self.add(format!("{count} components"), move |options, _| {
                options.components = vec![options.components[0].clone(); count];
            });
        }
        for depth in [1, 2, 4, 7, 9, 12, 16, 17, 24, 28, 31, 32, 33, 38] {
            self.add(format!("{depth} bits"), move |options, _| {
                options.components.iter_mut().for_each(|component| component.depth = depth);
            });
        }
        self.add("depths that differ", |options, dice| {
            let depths = options.components.iter_mut().map(|component| &mut component.depth);
            depths.for_each(|depth| *depth = within(dice, 1..=16) as u32);
        });
        self.add("signed", |options, _| {
            options.components.iter_mut().for_each(|component| component.is_signed = true);
        });
        self.add("one component signed", |options, dice| {
            let one = dice.below(options.components.len());
            options.components[one].is_signed = true;
        });
        let of_all: [(&str, [(u64, u64); 3]); 6] = [
            ("colours subsampled 2 x 2", [(1, 1), (2, 2), (2, 2)]),
            ("colours subsampled 2 x 1", [(1, 1), (2, 1), (2, 1)]),
            ("colours subsampled 3 x 1 and 1 x 4", [(1, 1), (3, 1), (1, 4)]),
            ("all the components subsampled", [(2, 3); 3]),
            ("the first component subsampled", [(2, 2), (1, 1), (1, 1)]),
            ("one sample for 255", [(1, 1), (1, 1), (255, 255)]),
        ];
        for (name, steps) in of_all {
            self.add(name, move |options, _| {
                let own = options.components.iter_mut().map(|component| &mut component.step);
                own.zip(steps).for_each(|(own, step)| *own = step);
            });
        }
        self.add("colours that are mixed", |options, _| options.mixes_colours = true);
    }

    fn add_coding(&mut self) {
        for levels in [0, 1, 2, 6, 10, 32] {
            self.add(format!("{levels} levels"), move |options, _| options.style.levels = levels);
        }
        for block in [(2, 2), (3, 5), (4, 4), (5, 5), (6, 4), (7, 5), (8, 4), (10, 2), (2, 10)] {
            let (width, height) = (1 << block.0, 1 << block.1);
            self.add(format!("blocks of {width} x {height}"), move |options, _| {
                options.style.block = block;
                if width.max(height) > 64 {
                    // (with a whole one in it)
                    options.style.levels = 0;
                    options.resize(width + 9, height + 9);
                }
            });
        }
        for (name, block_style) in [
            ("around the coder", BYPASS),
            ("contexts that start again", RESET),
            ("each pass ended", TERMINATE),
            ("nothing seen of the stripe below", CAUSAL),
            ("a predictable end", PREDICTABLE),
            ("symbols at the end of the planes", SYMBOLS),
            ("around the coder, each pass ended", BYPASS | TERMINATE),
            ("all that makes the passes independent", RESET | TERMINATE | CAUSAL),
            (
                "around the coder, blind to the stripe below, with symbols",
                BYPASS | CAUSAL | SYMBOLS,
            ),
            ("the six styles", 63),
        ] {
            self.add(name, move |options, _| options.style.block_style = block_style);
        }
        self.add("precincts of 8 to 32", |options, _| {
            options.cut_into_precincts(|resolution| (3 + resolution.min(2), 3 + resolution.min(1)));
        });
        self.add("precincts of 256 x 64", |options, _| options.cut_into_precincts(|_| (8, 6)));
        self.add("precincts of 1 and 2", |options, _| {
            options.resize(24, 17);
            options.cut_into_precincts(|resolution| (resolution.min(1), resolution.min(1)));
        });
        self.add("steps that follow from one", |options, _| options.quantise(Steps::Derived, 0.5));
        self.add("exponents alone", |options, _| options.quantise(Steps::None, 0.5));
        self.add("coarse steps", |options, _| options.quantise(Steps::EachBand, 9.0));
        self.add("7 guard bits", |options, _| options.quantiser.guard_bits = 7);
        self.add("no guard bit", |options, _| {
            // for a picture that keeps to an eighth of its range
            (options.quantiser.guard_bits, options.spare_bits) = (0, 3);
        });
        self.add("a region of interest", |options, _| options.interest = [0, 2].into());
        self.add("a region of interest of 3 bits", |options, _| {
            // (few enough planes for a machine, if it could be told of the region)
            options.components.iter_mut().for_each(|component| component.depth = 3);
            options.interest = [0, 2].into();
        });
        self.add("a region of interest that the tiles tell", |options, _| {
            (options.interest, options.interest_in_tiles) = ([0].into(), true);
        });
        self.add("a region of interest 255 planes up", |options, _| {
            (options.interest, options.extra_shift) = ([0].into(), 255);
        });
    }

    /// What a component or a tile has of its own.
    fn add_own_coding(&mut self) {
        let other = |style: &Style, block: (u32, u32)| Style {
            levels: style.levels.saturating_sub(1),
            block,
            ..style.clone()
        };
        let more = |quantiser: &Quantiser| Quantiser {
            guard_bits: quantiser.guard_bits + 1,
            ..quantiser.clone()
        };
        self.add("COC and QCC", move |options, dice| {
            let component = dice.below(options.components.len()) as u32;
            options.own_styles.insert(component, other(&options.style, (4, 5)));
            options.own_quantisers.insert(component, more(&options.quantiser));
        });
        self.add("a component with the other wavelet", |options, _| {
            let is_reversible = !options.style.is_reversible;
            let style = Style {
                is_reversible,
                ..options.style.clone()
            };
            let quantiser = Quantiser {
                steps: if is_reversible { Steps::None } else { Steps::EachBand },
                guard_bits: 3,
                finest: 0.5,
            };
            options.own_styles.insert(2, style);
            options.own_quantisers.insert(2, quantiser);
        });
        self.add("colours that are mixed, one of which has more planes", |options, _| {
            options.mixes_colours = true;
            options.components.iter_mut().for_each(|component| component.depth = 20);
            let quantiser = Quantiser {
                guard_bits: 7,
                ..options.quantiser.clone()
            };
            options.own_quantisers.insert(1, quantiser);
        });
        self.add("COD and QCD in a tile", move |options, dice| {
            options.tile_size.0 = options.tile_size.0.div_ceil(2);
            let tile = dice.below(2) as u64;
            options.tile_styles.insert((tile, None), other(&options.style, (4, 5)));
            options.tile_quantisers.insert((tile, None), more(&options.quantiser));
        });
        self.add("COC and QCC in a tile", move |options, dice| {
            options.tile_size.0 = options.tile_size.0.div_ceil(2);
            let of = (dice.below(2) as u64, Some(dice.below(3) as u32));
            options.tile_styles.insert(of, other(&options.style, (5, 4)));
            options.tile_quantisers.insert(of, more(&options.quantiser));
        });
    }

    fn add_packets(&mut self) {
        for (order, name) in (0..).zip(["LRCP", "RLCP", "RPCL", "PCRL", "CPRL"]) {
            self.add(name, move |options, _| (options.order, options.layers) = (order, 2));
        }
        for (order, name) in (2..).zip(["RPCL", "PCRL", "CPRL"]) {
            self.add(format!("{name}, precincts that the tiles cut"), move |options, _| {
                // every second tile begins with a precinct of the lowest resolution of a component, and in the middle of all the others
                options.resize(64, 64);
                options.tile_size = (16, 16);
                options.order = order;
                options.style.levels = 1;
                options.components[1].step = (2, 2);
                options.cut_into_precincts(|resolution| if resolution == 0 { (3, 3) } else { (5, 5) });
            });
        }
        for layers in [3, 20, 300] {
            self.add(format!("{layers} layers"), move |options, _| options.layers = layers);
        }
        let places = [
            ("POC in the main header", Place::MainHeader),
            ("POC in the tiles", Place::Tiles),
            ("POC in the tile-parts", Place::Parts),
        ];
        for (name, place) in places {
            self.add(name, move |options, _| {
                let stretch = |resolutions, components, layers, order| Change {
                    resolutions,
                    components,
                    layers,
                    order,
                };
                options.layers = 3;
                options.changes = vec![
                    stretch(0..2, 0..3, 2, 1),
                    stretch(0..4, 0..2, 3, 4),
                    stretch(1..33, 2..3, 2, 3),
                    stretch(0..33, 0..3, 3, 2),
                ];
                options.changes_in = place;
            });
        }
        self.add("SOP", |options, _| options.has_sop = true);
        self.add("SOP before some packets", |options, _| {
            (options.has_sop, options.leaves_sop_out) = (true, true)
        });
        self.add("EPH", |options, _| options.has_eph = true);
        self.add("PPM", |options, _| options.packed_headers = Place::MainHeader);
        self.add("PPT", |options, _| options.packed_headers = Place::Tiles);
        self.add("passes left out", |options, _| (options.cuts_passes, options.layers) = (true, 3));
        self.add("pieces that end in FF", |options, _| {
            (options.ends_in_ff, options.layers) = (true, 4)
        });
    }

    fn add_file(&mut self) {
        self.add("tile-parts in a row", |options, dice| {
            (options.parts, options.layers) = (2 + dice.below(5), 3);
        });
        self.add("tile-parts in turn", |options, dice| {
            options.tile_size.0 = options.tile_size.0.div_ceil(2);
            (options.parts, options.layers, options.takes_turns) = (2 + dice.below(5), 3, true);
        });
        self.add("a last tile-part without a length", |options, _| options.is_open = true);
        self.add("PLT, PLM and TLM", |options, _| options.has_lengths = true);
        self.add("COM, CRG and unknown markers", |options, _| {
            (options.has_notes, options.has_unknown_markers) = (true, true);
        });
        self.add("a profile", |options, _| options.profile = 2);
        for (name, boxes) in [
            ("JP2", Boxes::Plain),
            ("JP2 with a long box", Boxes::Long),
            ("JP2 with an open box", Boxes::Open),
            ("JP2 with all its boxes", Boxes::Many),
        ] {
            self.add(name, move |options, _| options.boxes = boxes);
        }
    }
}

impl Options {
    /// The same picture elsewhere, still in one tile.
    fn move_to(&mut self, corner: (u64, u64), tile_start: (u64, u64)) {
        let (width, height) = (self.place.width() as u64, self.place.height() as u64);
        self.place = Rect::new(corner.0..corner.0 + width, corner.1..corner.1 + height);
        self.tile_start = tile_start;
        self.tile_size = (self.place.columns.end - tile_start.0, self.place.rows.end - tile_start.1);
    }

    /// Another picture, still in one tile.
    fn resize(&mut self, width: u64, height: u64) {
        self.place = Rect::new(0..width, 0..height);
        self.tile_size = (width, height);
    }

    fn cut_into_precincts(&mut self, sides: impl Fn(u32) -> (u32, u32)) {
        self.style.precincts = (0..=self.style.levels).map(sides).collect();
    }

    /// Steps for the irreversible wavelet; the other one has none.
    fn quantise(&mut self, steps: Steps, finest: f64) {
        if !self.style.is_reversible {
            (self.quantiser.steps, self.quantiser.finest) = (steps, finest);
        }
    }

    /// Makes room for the deepest samples: an exponent is 31 at most, and a packet brings 164 passes at most.
    fn make_room(&mut self) {
        self.most_bits = 33;
        let missing = |component: &Component| {
            let needed = component.depth.min(self.most_bits) + 5;
            needed.saturating_sub((component.depth + 3).min(31))
        };
        let least = self.components.iter().map(missing).max().unwrap_or(0);
        if self.spare_bits == 0 {
            let quantisers = self.quantisers_mut();
            quantisers.for_each(|quantiser| quantiser.guard_bits = quantiser.guard_bits.max(least));
        }
        self.layers = self.layers.max(self.layers_needed());
    }
}

pub fn all() -> Vec<Choice> {
    let mut choices = Choices::default();
    choices.add_picture();
    choices.add_components();
    choices.add_coding();
    choices.add_own_coding();
    choices.add_packets();
    choices.add_file();
    choices.0
}

impl Choice {
    /// Three components of 8 bits, 21 to 90 a side, 3 levels, and that choice.
    pub fn options(&self, seed: u64, is_reversible: bool) -> Options {
        let dice = &mut Dice::new(seed);
        let mut options = Options {
            seed,
            ..Options::default()
        };
        options.resize(within(dice, 21..=90), within(dice, 21..=90));
        options.style.is_reversible = is_reversible;
        options.quantiser.steps = if is_reversible { Steps::None } else { Steps::EachBand };
        (self.apply)(&mut options, dice);
        options.make_room();
        options
    }
}

/// The options that a choice makes, by its name.
pub fn named(name: &str, seed: u64, is_reversible: bool) -> Options {
    let choice = all().into_iter().find(|choice| choice.name == name);
    choice
        .unwrap_or_else(|| panic!("no choice is named {name}"))
        .options(seed, is_reversible)
}
