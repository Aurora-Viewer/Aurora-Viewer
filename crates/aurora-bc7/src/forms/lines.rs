//! The lines that a batch of forms asks for: gathered by eight, fitted, laid out for `bits`.

use std::mem::MaybeUninit;

use crate::{
    bits::Stored,
    fit::{Job, Line, fit},
    fit_channel::{ChannelJob, ChannelLine, fit_channel},
    line_format::{LineFormat, LineFormats},
    texels::{EachTexel, GROUPS, LANES, Sums, Texels, load, masks, shown, sums},
    wide::Wide,
};

/// Lines to fit, by eight: the last eight are filled up with copies.
pub(crate) struct Requests<const N: usize> {
    blocks: [MaybeUninit<*const u8>; N],
    /// The texels of each, twice over.
    sets: [MaybeUninit<u32>; N],
    rotations: [MaybeUninit<u32>; N],
    formats: [MaybeUninit<&'static LineFormat>; N],
    len: usize,
}

impl<const N: usize> Requests<N> {
    #[inline(always)]
    pub(super) fn new() -> Self {
        Requests {
            blocks: [MaybeUninit::uninit(); N],
            sets: [MaybeUninit::uninit(); N],
            rotations: [MaybeUninit::uninit(); N],
            formats: [MaybeUninit::uninit(); N],
            len: 0,
        }
    }

    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The first `count` of these lines. (The others are written all the same: there is room for them.)
    #[inline(always)]
    pub(super) fn add<const S: usize>(
        &mut self,
        block: *const u8,
        sets: &[u32; S],
        rotation: u32,
        format: &'static LineFormat,
        count: usize,
    ) {
        for (at, set) in (self.len..).zip(sets) {
            self.blocks[at].write(block);
            self.sets[at].write(*set);
            self.rotations[at].write(rotation);
            self.formats[at].write(format);
        }
        self.len += count;
    }

    /// Makes the last eight whole.
    #[inline(always)]
    pub(super) fn fill(&mut self) {
        while !self.len.is_multiple_of(LANES) {
            let (at, last) = (self.len, self.len - 1);
            self.blocks[at] = self.blocks[last];
            self.sets[at] = self.sets[last];
            self.rotations[at] = self.rotations[last];
            self.formats[at] = self.formats[last];
            self.len += 1;
        }
    }
}

/// `CHANNELS`, `SHOWN` and `twice` as `fit`; with three channels that show, those are the colours, and no colour is apart.
///
/// # Safety
///
/// The instructions of `W`; 64 bytes at each block; `fill` came last.
#[inline(always)]
pub(crate) unsafe fn fit_lines<W: Wide, const CHANNELS: usize, const SHOWN: bool, const N: usize>(
    requests: &Requests<N>,
    stored: &mut Stored<N>,
    twice: bool,
) {
    struct Group<W> {
        texels: Texels<W>,
        set: EachTexel<W>,
        shown: EachTexel<W>,
        sums: Sums<W>,
        formats: LineFormats<W>,
    }
    let mut room = MaybeUninit::<[Group<W>; GROUPS]>::uninit();
    let all = requests.len / LANES;
    // SAFETY: by contract; what is read has been written just before.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        for first in (0..all).step_by(GROUPS) {
            let groups = (all - first).min(GROUPS);
            for n in 0..groups {
                let (g, at) = (room.add(n), LANES * (first + n));
                (*g).texels = load::<W>(&*requests.blocks.as_ptr().add(at).cast(), 16);
                if SHOWN {
                    for i in 0..8 {
                        (*g).shown[i] = shown((*g).texels[i][3]);
                    }
                }
                let rotations = W::load(requests.rotations.as_ptr().add(at).cast());
                for c in 0..if SHOWN && CHANNELS == 3 { 0 } else { 3 } {
                    // The colour apart leaves its place to the alpha: to 255 when that does not count; and to nothing when it
                    // does, since it is there already, the last of the four channels.
                    let apart = rotations.eq32(W::all32(c as i32 + 1));
                    for i in 0..8 {
                        let value = (*g).texels[i][c];
                        (*g).texels[i][c] = if SHOWN {
                            value.and_not(apart)
                        } else {
                            value.or(apart.and(W::all16(255)))
                        };
                    }
                }
                (*g).set = masks(W::load(requests.sets.as_ptr().add(at).cast()));
                (*g).sums = sums::<W, CHANNELS>(&(*g).texels, &(*g).set);
                (*g).formats = LineFormats::of(&*requests.formats.as_ptr().add(at).cast());
            }
            let jobs: [Job<W>; GROUPS] = std::array::from_fn(|n| {
                let g = room.add(n.min(groups - 1));
                Job {
                    texels: &(*g).texels,
                    set: &(*g).set,
                    sums: &(*g).sums,
                    format: &(*g).formats,
                    shown: if SHOWN { &(*g).shown } else { &(*g).set },
                }
            });
            let mut lines = [const { MaybeUninit::<Line<W>>::uninit() }; GROUPS];
            fit::<W, CHANNELS, SHOWN>(&jobs[..groups], &mut lines, twice);
            for (n, line) in lines[..groups].iter().enumerate() {
                let line = line.as_ptr();
                // (with three channels the endpoints of the fourth have not been written)
                let endpoints = (&raw const (*line).endpoints).cast::<[W; CHANNELS]>();
                stored.put(LANES * (first + n), &*endpoints, &(*line).indices, (*line).error, (*line).off);
            }
        }
    }
}

/// The channels apart: the alpha when `ALPHA`, else a colour; `SHOWN` as `fit_channel`.
///
/// # Safety
///
/// As `fit_lines`; `GROUPS` times eight requests at most.
#[inline(always)]
pub(crate) unsafe fn fit_channels<W: Wide, const ALPHA: bool, const SHOWN: bool, const N: usize>(
    requests: &Requests<N>,
    stored: &mut Stored<N>,
) {
    struct Group<W> {
        values: EachTexel<W>,
        formats: LineFormats<W>,
        shown: EachTexel<W>,
        alpha: EachTexel<W>,
    }
    let groups = requests.len / LANES;
    if groups == 0 {
        return;
    }
    let mut room = MaybeUninit::<[Group<W>; GROUPS]>::uninit();
    // SAFETY: as `fit_lines`.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        for n in 0..groups {
            let texels = load::<W>(&*requests.blocks.as_ptr().add(LANES * n).cast(), 16);
            let rotations = W::load(requests.rotations.as_ptr().add(LANES * n).cast());
            let (red, green) = (rotations.eq32(W::all32(1)), rotations.eq32(W::all32(2)));
            let mut group = Group {
                values: [W::all32(0); 8],
                formats: LineFormats::of(&*requests.formats.as_ptr().add(LANES * n).cast()),
                shown: [W::all32(0); 8],
                alpha: [W::all32(0); 8],
            };
            for i in 0..8 {
                group.values[i] = if ALPHA {
                    texels[i][3]
                } else {
                    texels[i][0].when(red, texels[i][1].when(green, texels[i][2]))
                };
                if SHOWN {
                    (group.alpha[i], group.shown[i]) = (texels[i][3], shown(texels[i][3]));
                }
            }
            room.add(n).write(group);
        }
        let jobs: [ChannelJob<W>; GROUPS] = std::array::from_fn(|n| {
            let g = &*room.add(n.min(groups - 1));
            ChannelJob {
                values: &g.values,
                format: &g.formats,
                shown: &g.shown,
                alpha: &g.alpha,
            }
        });
        let mut lines = [const { MaybeUninit::<ChannelLine<W>>::uninit() }; GROUPS];
        fit_channel::<W, ALPHA, SHOWN>(&jobs[..groups], &mut lines);
        for (n, line) in lines[..groups].iter().enumerate() {
            let line = line.assume_init_ref();
            // (256 times the squared errors, as those of the colours)
            let error = if ALPHA { line.error.shl32::<8>() } else { line.error };
            stored.put(LANES * n, &[line.endpoints], &line.indices, error, line.off);
        }
    }
}
