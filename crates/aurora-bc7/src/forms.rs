//! The forms of the blocks that one line does not hold: each is made of up to
//! three lines, and the lines of all the blocks go side by side whatever their
//! forms, so that every lane works. The best form of each block is written.
//!
//! Which form comes next is anybody's guess, and a wrong guess of the processor
//! costs as much as a line. So what a form asks for is read from tables, the better
//! of two forms is kept without a branch, and the blocks are written one kind after
//! the other.

pub(crate) mod lines;
#[cfg(test)]
mod tests;

use crate::{
    bits::{self, Stored},
    line_format::{LineFormat, MODE_0, MODE_1, MODE_2, MODE_4_NARROW, MODE_4_WIDE, MODE_5, MODE_6, MODE_7},
    processor::Kernels,
    tables::subset,
    texels::BATCH,
};
use lines::Requests;

/// A way to store a block: which of `KINDS`; its partition, or its channel apart (0 for the alpha, else 1 + the colour).
#[derive(Clone, Copy)]
pub(crate) struct Form {
    kind: u8,
    which: u8,
}

/// The kinds with subsets, by the order of their numbers.
pub(crate) const BY_MODE_1: u8 = 0;
pub(crate) const BY_MODE_2: u8 = 1;
pub(crate) const BY_MODE_0: u8 = 2;
pub(crate) const BY_MODE_7: u8 = 3;
/// The first of the kinds with a channel apart: this one, then `bits::FIVE`, `NARROW` and `WIDE` more.
const CHANNEL_APART: u8 = 4;
/// One line through the four channels: only for blocks with an alpha.
const TOGETHER: u8 = 7;

impl Form {
    pub(crate) const TOGETHER: Form = Form { kind: TOGETHER, which: 0 };
    pub(crate) const fn with_subsets(kind: u8, partition: u8) -> Self {
        Form { kind, which: partition }
    }
    /// `form`: one of those of `bits`.
    pub(crate) const fn channel_apart(form: usize, rotation: u8) -> Self {
        Form {
            kind: CHANNEL_APART + form as u8,
            which: rotation,
        }
    }
    /// In 16 bits, the kind in the low ones, and back.
    pub(crate) const fn code(self) -> u32 {
        self.kind as u32 | (self.which as u32) << 8
    }
    pub(crate) const fn from_code(code: u32) -> Self {
        Form {
            kind: code as u8,
            which: (code >> 8) as u8,
        }
    }
}

/// What a kind of form asks for.
struct Kind {
    /// How many lines, and how they are stored.
    lines: u8,
    format: &'static LineFormat,
    /// All ones when a channel is apart, and how that one is stored.
    apart: u32,
    own_format: &'static LineFormat,
    /// Where its sets of texels begin in `SETS`, and the bits of `which` that count there.
    sets: u8,
    partitions: u8,
}
static KINDS: [Kind; 8] = {
    const fn with_subsets(lines: u8, format: &'static LineFormat) -> Kind {
        Kind {
            lines,
            format,
            apart: 0,
            own_format: format,
            sets: if lines == 2 { 0 } else { 64 },
            partitions: 63,
        }
    }
    const fn channel_apart(formats: &'static [LineFormat; 2]) -> Kind {
        Kind {
            lines: 1,
            format: &formats[0],
            apart: !0,
            own_format: &formats[1],
            sets: 128,
            partitions: 0,
        }
    }
    [
        with_subsets(2, &MODE_1),
        with_subsets(3, &MODE_2),
        with_subsets(3, &MODE_0),
        with_subsets(2, &MODE_7),
        channel_apart(&MODE_5),
        channel_apart(&MODE_4_NARROW),
        channel_apart(&MODE_4_WIDE),
        Kind {
            lines: 1,
            format: &MODE_6,
            apart: 0,
            own_format: &MODE_6,
            sets: 128,
            partitions: 0,
        },
    ]
};

/// Every texel.
const ALL: u32 = !0;
/// The texels of each line, twice over: of the partitions in two, of those in three; then all of them.
static SETS: [[u32; 3]; 129] = {
    let mut table = [[0; 3]; 129];
    let mut i = 0;
    while i < 128 {
        let mut which = 0;
        while which < 2 + i / 64 {
            table[i][which] = subset(2 + i / 64, i % 64, which) as u32 * 0x1_0001;
            which += 1;
        }
        i += 1;
    }
    table[128][0] = ALL;
    table
};
/// All ones for the lines that a kind with that many has beside the first.
static BESIDE: [[u32; 2]; 4] = [[0, 0], [0, 0], [!0, 0], [!0, !0]];

/// Room for the lines that `BATCH` forms ask for, by eight, and for the two that a form of one line writes in vain.
const SUBSET_LINES: usize = 3 * BATCH + 8;
/// The same for the forms with one line.
const SINGLE_LINES: usize = BATCH + 8;

/// Set in the loss of a block that is off by the rule: more than any squared error.
pub(crate) const OFF: u32 = 1 << 31;
/// No form of these.
const NONE: u8 = 255;

/// The blocks being worked on, `BATCH` at the most.
pub(crate) struct Trials<'a> {
    pub(crate) blocks: &'a [*const u8],
    pub(crate) out: &'a [*mut u8],
    /// What is written there loses: the squared error of the best form so far (256 times it, the colours as they show, when the
    /// blocks have an alpha), and `OFF`.
    pub(crate) loss: [u32; BATCH],
    /// What is written there is, for the blocks that got it here.
    pub(crate) forms: [Form; BATCH],
}

impl<'a> Trials<'a> {
    pub(crate) fn new(blocks: &'a [*const u8], out: &'a [*mut u8], loss: [u32; BATCH]) -> Self {
        Trials {
            blocks,
            out,
            loss,
            forms: [Form::TOGETHER; BATCH],
        }
    }

    /// A bit for each of the first `count` blocks that is off.
    #[inline(always)]
    pub(crate) fn off(&self, count: usize) -> u64 {
        self.loss[..count]
            .iter()
            .enumerate()
            .fold(0, |off, (block, loss)| off | u64::from(loss >> 31) << block)
    }

    /// Makes each of these forms, a block and what to try for it, and keeps for each block the best there has been, the first of
    /// those as good. `ALPHA`: the blocks have an alpha that counts, and the forms are of modes 7, 6, 5 and 4. `twice`: their lines
    /// are fitted a second time (`fit`). (Not inlined: once for all of its callers.)
    ///
    /// # Safety
    ///
    /// The instructions of `W`; 64 bytes at each block, room for 16 where it goes.
    #[inline(never)]
    pub(crate) unsafe fn run<W: Kernels, const ALPHA: bool>(&mut self, forms: &[(u8, Form)], twice: bool) {
        for forms in forms.chunks(BATCH) {
            // The lines of subsets, and those of the three channels that go together; but, when there is an alpha and it is
            // apart, those of the colours go to `colours`. The channels apart; but, when there is an alpha, a colour apart goes
            // to `colour`.
            let (mut subsets, mut colours) = (Requests::<SUBSET_LINES>::new(), Requests::<SINGLE_LINES>::new());
            let (mut own, mut colour) = (Requests::<SINGLE_LINES>::new(), Requests::<SINGLE_LINES>::new());
            // where the first line of each form is, and its channel apart
            let mut places = [[0u8; 2]; BATCH];
            for (place, (block, form)) in places.iter_mut().zip(forms) {
                let block = self.blocks[usize::from(*block)];
                let kind = &KINDS[usize::from(form.kind)];
                let rotation = u32::from(form.which) & kind.apart;
                let apart = kind.apart as usize & 1;
                let alpha_apart = apart & usize::from(ALPHA && rotation == 0);
                if ALPHA {
                    let colour_apart = apart - alpha_apart;
                    place[1] = [own.len(), colour.len()][colour_apart] as u8;
                    own.add(block, &[ALL], rotation, kind.own_format, alpha_apart);
                    colour.add(block, &[ALL], rotation, kind.own_format, colour_apart);
                } else {
                    place[1] = own.len() as u8;
                    own.add(block, &[ALL], rotation, kind.own_format, apart);
                }
            }
            own.fill();
            colour.fill();
            let mut made = Made {
                subsets: Stored::new(),
                colours: Stored::new(),
                own: Stored::new(),
                colour: Stored::new(),
            };
            // SAFETY: by contract; there is a line for each one that was asked for.
            unsafe {
                W::fit_channels::<ALPHA, false, SINGLE_LINES>(&own, &mut made.own);
                if ALPHA {
                    W::fit_channels::<false, true, SINGLE_LINES>(&colour, &mut made.colour);
                }
            }
            for (place, (block, form)) in places.iter_mut().zip(forms) {
                let block = self.blocks[usize::from(*block)];
                let kind = &KINDS[usize::from(form.kind)];
                let sets = &SETS[usize::from(kind.sets + (form.which & kind.partitions))];
                let rotation = u32::from(form.which) & kind.apart;
                let alpha_apart = kind.apart as usize & usize::from(ALPHA && rotation == 0);
                let lines = usize::from(kind.lines);
                if ALPHA {
                    place[0] = [subsets.len(), colours.len()][alpha_apart] as u8;
                    subsets.add(block, sets, rotation, kind.format, lines * (1 - alpha_apart));
                    colours.add(block, &[ALL], 0, kind.format, lines * alpha_apart);
                } else {
                    place[0] = subsets.len() as u8;
                    subsets.add(block, sets, rotation, kind.format, lines);
                }
            }
            colours.fill();
            subsets.fill();
            // SAFETY: as above.
            unsafe {
                if ALPHA {
                    W::fit_lines::<4, true, SUBSET_LINES>(&subsets, &mut made.subsets, twice);
                    W::fit_lines::<3, true, SINGLE_LINES>(&colours, &mut made.colours, twice);
                } else {
                    W::fit_lines::<3, false, SUBSET_LINES>(&subsets, &mut made.subsets, twice);
                }
                self.keep_the_best::<ALPHA>(forms, &places, &made);
            }
        }
    }

    /// Writes the forms that lose less than what their blocks have.
    ///
    /// # Safety
    ///
    /// As `run`; `places` says which lines each form has in `made`.
    #[inline(always)]
    unsafe fn keep_the_best<const ALPHA: bool>(&mut self, forms: &[(u8, Form)], places: &[[u8; 2]; BATCH], made: &Made) {
        let mut best = [NONE; BATCH];
        for (i, ((block, form), [line, own])) in forms.iter().zip(places).enumerate() {
            let (block, line, own) = (usize::from(*block), usize::from(*line), usize::from(*own));
            let kind = &KINDS[usize::from(form.kind)];
            let apart = ALPHA && kind.apart != 0;
            let first = if apart && form.which == 0 {
                made.colours.loss(line)
            } else {
                made.subsets.loss(line)
            };
            let own = if apart && form.which != 0 {
                made.colour.loss(own)
            } else {
                made.own.loss(own)
            };
            let beside = &BESIDE[usize::from(kind.lines)];
            let losses = [
                first,
                made.subsets.loss(line + 1) & beside[0],
                made.subsets.loss(line + 2) & beside[1],
                own & kind.apart,
            ];
            // (the sum of the errors, `OFF` aside, stays below it)
            let off = losses.iter().fold(0, |off, loss| off | loss) & OFF;
            let loss = off | losses.iter().fold(0u32, |sum, loss| sum.wrapping_add(*loss)) & !OFF;
            let better = loss < self.loss[block];
            self.loss[block] = if better { loss } else { self.loss[block] };
            best[block] = if better { i as u8 } else { best[block] };
        }
        // those to be written, by kind
        let (mut chosen, mut count) = ([[0u8; BATCH]; KINDS.len()], [0usize; KINDS.len()]);
        for (i, (block, form)) in forms.iter().enumerate() {
            let kind = usize::from(form.kind) % KINDS.len();
            chosen[kind][count[kind] % BATCH] = i as u8;
            count[kind] += usize::from(best[usize::from(*block)] == i as u8);
        }
        macro_rules! write {
            ($kind:expr, |$form:ident, $place:ident| $block:expr) => {
                for i in &chosen[$kind as usize][..count[$kind as usize]] {
                    let ((block, $form), $place) = (&forms[usize::from(*i)], places[usize::from(*i)].map(usize::from));
                    let (bits, block): (u128, usize) = ($block, usize::from(*block));
                    self.out[block].cast::<[u8; 16]>().write_unaligned(bits.to_le_bytes());
                    self.forms[block] = *$form;
                }
            };
        }
        // SAFETY: by contract.
        unsafe {
            if ALPHA {
                write!(BY_MODE_7, |form, place| made.with_subsets::<7>(form, place));
                write!(TOGETHER, |form, place| {
                    let (endpoints, indices) = made.subsets.line(place[0]);
                    bits::one_line(endpoints, indices)
                });
            } else {
                write!(BY_MODE_1, |form, place| made.with_subsets::<1>(form, place));
                write!(BY_MODE_2, |form, place| made.with_subsets::<2>(form, place));
                write!(BY_MODE_0, |form, place| made.with_subsets::<0>(form, place));
            }
            write!(CHANNEL_APART + bits::FIVE as u8, |form, place| made
                .channel_apart::<{ bits::FIVE }, ALPHA>(form, place));
            write!(CHANNEL_APART + bits::NARROW as u8, |form, place| made
                .channel_apart::<{ bits::NARROW }, ALPHA>(form, place));
            write!(CHANNEL_APART + bits::WIDE as u8, |form, place| made
                .channel_apart::<{ bits::WIDE }, ALPHA>(form, place));
        }
    }
}

/// The lines of a batch of forms: see [`Trials::run`].
struct Made {
    subsets: Stored<SUBSET_LINES>,
    colours: Stored<SINGLE_LINES>,
    own: Stored<SINGLE_LINES>,
    colour: Stored<SINGLE_LINES>,
}
impl Made {
    /// The block of a form of mode `MODE`.
    ///
    /// # Safety
    ///
    /// Its lines have been made, at `place`.
    #[inline(always)]
    unsafe fn with_subsets<const MODE: usize>(&self, form: &Form, [line, _]: [usize; 2]) -> u128 {
        // SAFETY: by contract; modes 0 and 2 have three lines.
        unsafe {
            let ((first, one), (second, two)) = (self.subsets.line(line), self.subsets.line(line + 1));
            let (third, three) = if matches!(MODE, 0 | 2) {
                self.subsets.line(line + 2)
            } else {
                ([0; 2], 0)
            };
            bits::with_subsets::<MODE>(form.which.into(), [first, second, third], one | two | three)
        }
    }

    /// The block of a form of `bits`.
    ///
    /// # Safety
    ///
    /// Its lines have been made, at `place`.
    #[inline(always)]
    unsafe fn channel_apart<const FORM: usize, const ALPHA: bool>(&self, form: &Form, [line, own]: [usize; 2]) -> u128 {
        let rotation = u32::from(form.which);
        // SAFETY: by contract.
        unsafe {
            if ALPHA && rotation > 0 {
                // the alpha takes the place of the colour that is apart
                let (endpoints, indices) = self.subsets.line(line);
                let endpoints = endpoints.map(|colours| colours & 0xff_ffff | colours >> 24 << (8 * (rotation - 1)));
                bits::channel_apart::<FORM>(rotation, (endpoints, indices), self.colour.line(own))
            } else {
                let others = if ALPHA { self.colours.line(line) } else { self.subsets.line(line) };
                bits::channel_apart::<FORM>(rotation, others, self.own.line(own))
            }
        }
    }
}
