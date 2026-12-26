//! Blocks whose colours and alpha both vary. Two forms are made of each, and the
//! better one is kept: one line through the four channels (mode 6), and the alpha
//! apart from the colours, in the one of modes 4 and 5 that the sums foretell to be
//! the best. Those that this leaves poor are looked at again: of all the other
//! forms, two lines through the four channels (mode 7) included, they get the one to
//! three that promise the most, as long as they stay poor; and at need the best one
//! so far, made better. Those that are off even so get the next forms.
//!
//! An alpha of 0 or 255 comes out as it is whatever the form: a cut-out has to stay
//! one. Errors are counted as they show (`texels::shown`), 256 times the squared
//! ones.

use std::mem::MaybeUninit;

use crate::{
    bits::{self, Stored},
    fit::{Job, Line, fit},
    fit_channel::{ChannelJob, ChannelLine, fit_channel},
    foretell::{AsShown, IN_TWO, WITH_ALPHA, partitions},
    forms::{BY_MODE_7, Form, OFF, Trials},
    line_format::{LineFormat, LineFormats, MODE_4_NARROW, MODE_4_WIDE, MODE_5, MODE_6},
    processor::Kernels,
    texels::{BATCH, EachTexel, GROUPS, LANES, Sums, Texels, load, shown, sums},
    wide::Wide,
};

/// Blocks that lose more than this get another form.
const POOR: u32 = 300 * 256;
/// The formats with the alpha apart, by the numbers of `bits`.
static ALPHA_APART: [&[LineFormat; 2]; 3] = [&MODE_5, &MODE_4_NARROW, &MODE_4_WIDE];

struct Group<W> {
    texels: Texels<W>,
    alpha: EachTexel<W>,
    shown: EachTexel<W>,
    sums: Sums<W>,
    /// How the colours are stored when the alpha is apart, and how that one is.
    formats: LineFormats<W>,
    alpha_formats: LineFormats<W>,
}

/// The first `count` blocks, at least one of them, 64 bytes each at `blocks`, written at `out`. `loss` gets what each loses, as
/// `Trials` has it, and `forms` its form. Returns a bit for each that deserves `again`.
///
/// # Safety
///
/// The instructions of `W`; 64 bytes at each of `blocks`, room for 16 at each of `out`.
#[inline(always)]
pub(crate) unsafe fn first<W: Wide>(
    blocks: &[*const u8; BATCH],
    loss: &mut [u32; BATCH],
    out: &[*mut u8; BATCH],
    count: usize,
    forms: &mut [Form; BATCH],
) -> u64 {
    let count = count.clamp(1, BATCH);
    let groups = count.div_ceil(LANES);
    let mut room = MaybeUninit::<[Group<W>; GROUPS]>::uninit();
    // SAFETY: by contract; the memory is ours, and a step only reads what an earlier one has written for the same groups.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        let every_texel = [W::all16(-1); 8];
        for n in 0..groups {
            let g = room.add(n);
            (*g).texels = load::<W>(&*blocks.as_ptr().add(LANES * n).cast(), 16);
            for i in 0..8 {
                (*g).alpha[i] = (*g).texels[i][3];
                (*g).shown[i] = shown((*g).texels[i][3]);
            }
            (*g).sums = sums::<W, 4>(&(*g).texels, &every_texel);
        }

        // One line through the four channels.
        let mode_6 = LineFormats::all(&MODE_6);
        let mut together = [const { MaybeUninit::<Line<W>>::uninit() }; GROUPS];
        let jobs: [Job<W>; GROUPS] = std::array::from_fn(|n| {
            let g = room.add(n.min(groups - 1));
            Job {
                texels: &(*g).texels,
                set: &every_texel,
                sums: &(*g).sums,
                format: &mode_6,
                shown: &(*g).shown,
            }
        });
        fit::<W, 4, true>(&jobs[..groups], &mut together, false);

        // The alpha apart, in the form that suits the block.
        let mut form_of = [[0u32; LANES]; GROUPS];
        for (n, form_of) in form_of[..groups].iter_mut().enumerate() {
            let g = room.add(n);
            let (best, _, _) = AsShown::new(&(*g).alpha, &(*g).sums).apart(0).best();
            best.store(form_of.as_mut_ptr().cast());
            let forms = form_of.map(|form| ALPHA_APART[form as usize % ALPHA_APART.len()]);
            (*g).formats = LineFormats::of(&forms.map(|[colours, _]| colours));
            (*g).alpha_formats = LineFormats::of(&forms.map(|[_, alpha]| alpha));
        }
        let mut colours = [const { MaybeUninit::<Line<W>>::uninit() }; GROUPS];
        let jobs: [Job<W>; GROUPS] = std::array::from_fn(|n| {
            let g = room.add(n.min(groups - 1));
            Job {
                texels: &(*g).texels,
                set: &every_texel,
                sums: &(*g).sums,
                format: &(*g).formats,
                shown: &(*g).shown,
            }
        });
        fit::<W, 3, true>(&jobs[..groups], &mut colours, false);
        let mut alphas = [const { MaybeUninit::<ChannelLine<W>>::uninit() }; GROUPS];
        let jobs: [ChannelJob<W>; GROUPS] = std::array::from_fn(|n| {
            let g = room.add(n.min(groups - 1));
            ChannelJob {
                values: &(*g).alpha,
                format: &(*g).alpha_formats,
                shown: &(*g).shown,
                alpha: &(*g).alpha,
            }
        });
        fit_channel::<W, true, false>(&jobs[..groups], &mut alphas);

        // The better of the two.
        for n in 0..groups {
            // (the endpoints of the fourth channel of `colours` have not been written)
            let (together, colours) = (together[n].assume_init_ref(), colours[n].as_ptr());
            let alpha = alphas[n].assume_init_ref();
            let endpoints = &*(&raw const (*colours).endpoints).cast::<[W; 3]>();
            let error = (*colours).error.add32(alpha.error.shl32::<8>());
            let off = (*colours).off.or(alpha.off);
            // where one of the two is off, the other one; else the one that loses the least
            let apart = together
                .off
                .and_not(off)
                .or(together.error.gt32(error).and_not(together.off.xor(off)));
            let (least, least_off) = (error.when(apart, together.error), off.when(apart, together.off));
            let out = &*out.as_ptr().add(LANES * n).cast::<[*mut u8; LANES]>();
            let apart = apart.top_bits();
            let forms = &mut forms[LANES * n..][..LANES];
            forms.fill(Form::TOGETHER);
            if apart != 255 {
                bits::mode_6(&together.endpoints, &together.indices, out);
            }
            if apart != 0 {
                let (mut lines, mut own_lines) = (Stored::<LANES>::new(), Stored::<LANES>::new());
                lines.put(0, endpoints, &(*colours).indices, (*colours).error, (*colours).off);
                own_lines.put(0, &[alpha.endpoints], &alpha.indices, alpha.error, alpha.off);
                for lane in (0..LANES).filter(|lane| apart >> lane & 1 == 1) {
                    let (line, own_line) = (lines.line(lane), own_lines.line(lane));
                    let form = form_of[n][lane] as usize;
                    forms[lane] = Form::channel_apart(form, 0);
                    let block = match form {
                        bits::FIVE => bits::channel_apart::<{ bits::FIVE }>(0, line, own_line),
                        bits::NARROW => bits::channel_apart::<{ bits::NARROW }>(0, line, own_line),
                        _ => bits::channel_apart::<{ bits::WIDE }>(0, line, own_line),
                    };
                    out[lane].cast::<[u8; 16]>().write_unaligned(block.to_le_bytes());
                }
            }
            least.or(least_off.shl32::<31>()).store(loss.as_mut_ptr().add(LANES * n).cast());
        }
        // (what is off loses more than anything that is not)
        loss[..count]
            .iter()
            .enumerate()
            .fold(0, |poor, (block, loss)| poor | u64::from(*loss > POOR) << block)
    }
}

/// The forms that a poor block may get: the alpha apart in three ways, the best way to have a colour apart, and two lines by the two
/// partitions that promise the most.
const LIKELY: usize = 3 + 1 + 2;
const COLOUR_APART: usize = 3;
const PARTITIONS: usize = 4;
/// What a block has to lose to get a second form after the first of these, then a third; and to have the best one so far made twice.
const POOR_STILL: u32 = 400 * 256;
const VERY_POOR: u32 = 800 * 256;
const WORTH_TWICE: u32 = 800 * 256;
/// Beside one line, those that a block gets that is off even so: the alpha apart in three ways, each colour in the best one, and two
/// lines by the eight best partitions of all.
const OTHERS: usize = 3 + 3 + 8;
const EACH_COLOUR: usize = 3;
const NEXT_PARTITIONS: usize = 6;

/// The likely forms of eight blocks: their codes, what each would lose, and the least that it may.
struct Likely<W> {
    forms: [W; LIKELY],
    loss: [W; LIKELY],
    hope: [W; LIKELY],
}

/// Blocks that `first` leaves poor, `BATCH` at the most; `loss` and `forms`: what they lose and what they are so far. Returns a bit
/// for each that is off after that.
///
/// # Safety
///
/// As `first`.
#[inline(always)]
pub(crate) unsafe fn again<W: Kernels>(blocks: &[*const u8], loss: &[u32; BATCH], forms: &[Form; BATCH], out: &[*mut u8]) -> u64 {
    let count = blocks.len().min(out.len()).min(BATCH);
    let mut trials = Trials::new(blocks, out, *loss);
    trials.forms = *forms;
    let mut room = MaybeUninit::<[Likely<W>; GROUPS]>::uninit();
    // SAFETY: by contract; what is read of `room` has been written just before.
    unsafe {
        let room = room.as_mut_ptr().cast::<Likely<W>>();
        for first in (0..count).step_by(2 * LANES) {
            let blocks = std::array::from_fn(|i| blocks[if first + i < count { first + i } else { first }]);
            likely(&Sixteen::load(&blocks), room.add(first / LANES));
        }
        let none = W::allf(f32::MAX);
        let (mut forms, mut len) = ([(0u8, Form::TOGETHER); 2 * BATCH], 0);
        for enough in [POOR, POOR_STILL, VERY_POOR] {
            len = 0;
            for n in 0..count.div_ceil(LANES) {
                let likely = &mut *room.add(n);
                let loss = W::load(trials.loss.as_ptr().add(LANES * n).cast());
                let is_off = loss.shr32_signed::<31>();
                let is_poor = is_off.or(loss.gt32(W::all32(enough as i32)));
                let loss = none.when(is_off, loss.to_float().mulf(W::allf(1. / 256.)));
                // of the forms that may do better than what there is, the one that would lose the least
                let (mut least, mut form) = (none, W::all32(0));
                for i in 0..LIKELY {
                    let would_lose = likely.loss[i].when(likely.hope[i].ltf(loss), none);
                    form = likely.forms[i].when(would_lose.ltf(least), form);
                    least = would_lose.minf(least);
                }
                let is_tried = is_poor.and(least.ltf(none));
                for i in 0..LIKELY {
                    let this = is_tried.and(likely.forms[i].eq32(form));
                    likely.loss[i] = none.when(this, likely.loss[i]);
                }
                let (mut lanes, is_tried) = ([0u32; LANES], is_tried.top_bits());
                form.store(lanes.as_mut_ptr().cast());
                for (lane, code) in lanes.iter().enumerate() {
                    let block = LANES * n + lane;
                    forms[len % BATCH] = (block as u8, Form::from_code(*code));
                    len += usize::from(is_tried >> lane & 1 == 1 && block < count);
                }
            }
            if enough < VERY_POOR {
                trials.run::<W, true>(&forms[..len], false);
            }
        }
        // (the third forms are made with the best ones so far: fewer lanes stay empty)
        for block in 0..count {
            forms[len % (2 * BATCH)] = (block as u8, trials.forms[block]);
            len += usize::from(trials.loss[block] > WORTH_TWICE && trials.loss[block] & OFF == 0);
        }
        trials.run::<W, true>(&forms[..len], true);
    }

    // What is off even so gets one line and all the others.
    let (mut still_off, mut len) = ([0u8; BATCH], 0);
    for block in (0..count).filter(|block| trials.loss[*block] & OFF != 0) {
        still_off[len] = block as u8;
        len += 1;
    }
    let (mut forms, mut made) = ([(0u8, Form::TOGETHER); BATCH * (1 + OTHERS)], 0);
    for some in still_off[..len].chunks(2 * LANES) {
        let blocks = std::array::from_fn(|i| blocks[usize::from(some[if i < some.len() { i } else { 0 }])]);
        let mut codes = [[0u32; 2 * LANES]; OTHERS];
        // SAFETY: by contract.
        unsafe { others(&Sixteen::<W>::load(&blocks), &mut codes) };
        for (i, block) in some.iter().enumerate() {
            let forms = &mut forms[made..][..1 + OTHERS];
            forms[0].0 = *block;
            for (form, codes) in forms[1..].iter_mut().zip(&codes) {
                *form = (*block, Form::from_code(codes[i]));
            }
            made += forms.len();
        }
    }
    // SAFETY: by contract.
    unsafe { trials.run::<W, true>(&forms[..made], true) };
    trials.off(count)
}

/// Twice eight blocks, and what is known of them.
struct Sixteen<W> {
    texels: [Texels<W>; 2],
    as_shown: [AsShown<W>; 2],
}
impl<W: Wide> Sixteen<W> {
    /// # Safety
    ///
    /// The instructions of `W`; 64 bytes at each of `blocks`.
    #[inline(always)]
    unsafe fn load(blocks: &[*const u8; 2 * LANES]) -> Self {
        // SAFETY: by contract.
        unsafe {
            macro_rules! as_shown {
                ($texels:expr) => {{
                    let mut alpha = [W::all32(0); 8];
                    for i in 0..8 {
                        alpha[i] = $texels[i][3];
                    }
                    AsShown::new(&alpha, &sums::<W, 4>(&$texels, &[W::all16(-1); 8]))
                }};
            }
            let first = load::<W>(&*blocks.as_ptr().cast(), 16);
            let second = load::<W>(&*blocks.as_ptr().add(LANES).cast(), 16);
            Sixteen {
                as_shown: [as_shown!(first), as_shown!(second)],
                texels: [first, second],
            }
        }
    }
}

/// Two lines through the four channels by the best partitions of this table, `$ranks` of them, the best one first: for each eight of
/// the blocks, a code and what it would lose. (A macro: each table has its own type.)
macro_rules! two_lines {
    ($blocks:expr, $table:expr, $ranks:expr) => {{
        let Sixteen { texels, as_shown } = $blocks;
        let (sums, weights) = (
            [&as_shown[0].sums, &as_shown[1].sums],
            Some([as_shown[0].weight, as_shown[1].weight]),
        );
        let mut kept = MaybeUninit::uninit();
        let foretold = partitions::<W, 4, true, _, _, _, _, _>(&$table, [&texels[0], &texels[1]], sums, weights, &mut kept);
        let kept = kept.as_ptr();
        // The number of each is in the low bits of what it keeps: these count for little, some thousandths of the energy of the
        // block.
        const NUMBER: i16 = 63;
        let mut most = [W::all16(-1); $ranks];
        for (i, partition) in $table.two.iter().enumerate() {
            let mut new = (*kept).each[0][i].and(W::all16(!NUMBER)).or(W::all32(*partition));
            for most in &mut most {
                (new, *most) = (new.min16(*most), new.max16(*most));
            }
        }
        let mut found = [[(W::all32(0), W::all32(0)); $ranks]; 2];
        for (eight, found) in found.iter_mut().enumerate() {
            let rounding = as_shown[eight].rounding_of_two_lines();
            for (found, most) in found.iter_mut().zip(most) {
                macro_rules! of_eight {
                    ($sixteen:expr) => {
                        if eight == 0 {
                            $sixteen.and(W::all32(0xffff))
                        } else {
                            $sixteen.shr32::<16>()
                        }
                    };
                }
                let code = of_eight!(most.and(W::all16(NUMBER))).shl32::<8>();
                let less = of_eight!((*kept).best[0].sub16(most.and(W::all16(!NUMBER)))).to_float();
                *found = (
                    code.or(W::all32(Form::with_subsets(BY_MODE_7, 0).code() as i32)),
                    foretold[eight].error[0].addf(less.mulf(foretold[eight].unit[0])).addf(rounding),
                );
            }
        }
        found
    }};
}

/// The codes of the forms with this channel apart, from the number of the way to have it so.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
unsafe fn codes_apart<W: Wide>(channel: usize, form: W) -> W {
    // SAFETY: by contract.
    unsafe { form.add32(W::all32(Form::channel_apart(0, channel as u8).code() as i32)) }
}

/// What the likely forms of these blocks would lose, that of the first look aside: it is not to be made again.
///
/// # Safety
///
/// The instructions of `W`; room for two at `to`.
#[inline(always)]
unsafe fn likely<W: Wide>(blocks: &Sixteen<W>, to: *mut Likely<W>) {
    // SAFETY: by contract; what is read of `kept` has been written just before.
    unsafe {
        let none = W::allf(f32::MAX);
        let two_lines = two_lines!(blocks, WITH_ALPHA, LIKELY - PARTITIONS);
        for (eight, as_shown) in blocks.as_shown.iter().enumerate() {
            let mut likely = Likely {
                forms: [W::all32(0); LIKELY],
                loss: [none; LIKELY],
                hope: [W::allf(0.); LIKELY],
            };
            let alpha_apart = as_shown.apart(0);
            let (made, _, _) = alpha_apart.best();
            for form in 0..3 {
                let this = W::all32(form as i32);
                likely.forms[form] = codes_apart(0, this);
                likely.loss[form] = none.when(made.eq32(this), alpha_apart.loss[form]);
                likely.hope[form] = alpha_apart.hope[form];
            }
            for colour in 1..4 {
                let (form, loss, hope) = as_shown.apart(colour).best();
                let less = loss.ltf(likely.loss[COLOUR_APART]);
                likely.forms[COLOUR_APART] = codes_apart(colour, form).when(less, likely.forms[COLOUR_APART]);
                likely.hope[COLOUR_APART] = hope.when(less, likely.hope[COLOUR_APART]);
                likely.loss[COLOUR_APART] = loss.minf(likely.loss[COLOUR_APART]);
            }
            for (i, (code, loss)) in two_lines[eight].into_iter().enumerate() {
                likely.forms[PARTITIONS + i] = code;
                likely.loss[PARTITIONS + i] = loss;
            }
            to.add(eight).write(likely);
        }
    }
}

/// The codes of all the other forms.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
unsafe fn others<W: Wide>(blocks: &Sixteen<W>, codes: &mut [[u32; 2 * LANES]; OTHERS]) {
    // SAFETY: by contract; what is read of `kept` has been written just before.
    unsafe {
        let two_lines = two_lines!(blocks, IN_TWO, OTHERS - NEXT_PARTITIONS);
        for (eight, as_shown) in blocks.as_shown.iter().enumerate() {
            macro_rules! put {
                ($form:expr, $code:expr) => {
                    $code.store(codes[$form][LANES * eight..].as_mut_ptr().cast())
                };
            }
            for form in 0..3 {
                put!(form, codes_apart(0, W::all32(form as i32)));
                put!(EACH_COLOUR + form, codes_apart(1 + form, as_shown.apart(1 + form).best().0));
            }
            for (i, (code, _)) in two_lines[eight].into_iter().enumerate() {
                put!(NEXT_PARTITIONS + i, code);
            }
        }
    }
}
