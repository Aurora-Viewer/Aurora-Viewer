//! The strings are read back by the decoder of the standard, and are as short as they can be.

use super::*;
use crate::witness::arithmetic::{self as standard, Decoder};
use crate::witness::blocks::Dice;
use std::ops::Range;

/// The passes of a block: the decisions of each.
type Passes = Vec<Vec<u8>>;

/// The number that the standard's coder has for the context of a decision.
fn context(decision: u8) -> usize {
    match decision & !ONE {
        RUN_LENGTH => standard::RUN_LENGTH,
        UNIFORM => standard::UNIFORM,
        refined @ REFINED.. => 14 + usize::from(refined - REFINED),
        other => other.into(),
    }
}

/// Whether the standard's decoder finds these passes in `string`.
fn reads(string: &[u8], passes: &[Vec<u8>]) -> bool {
    let mut decoder = Decoder::new(string);
    let mut right = |decision: u8| decoder.decision(context(decision)) == u32::from(decision >> 7);
    passes.iter().flatten().all(|&decision| right(decision))
}

/// What the coding of a block has left.
#[derive(Clone)]
struct Left {
    bytes: Vec<u8>,
    passes: Vec<PassEnd>,
    state: CoderState,
}

/// Some passes of each block, one block after the other.
struct Given<'a> {
    blocks: &'a [Passes],
    /// Which passes, by block. Before them, those of `before` are over.
    wanted: Vec<Range<usize>>,
    before: Vec<Option<Left>>,
    next: usize,
    after: Vec<Option<Left>>,
    /// The bytes of each block, and how many of them each pass needs.
    finished: Vec<(Vec<u8>, Vec<u32>)>,
}

impl<'a> Given<'a> {
    fn all(blocks: &'a [Passes]) -> Self {
        Given {
            blocks,
            wanted: blocks.iter().map(|passes| 0..passes.len()).collect(),
            before: vec![None; blocks.len()],
            next: 0,
            after: vec![None; blocks.len()],
            finished: vec![Default::default(); blocks.len()],
        }
    }
}

impl Source for Given<'_> {
    fn next(&mut self, decisions: &mut Decisions) -> Option<u32> {
        let block = (self.next..self.blocks.len()).find(|&block| !self.wanted[block].is_empty())?;
        self.next = block + 1;
        decisions.begin(self.wanted[block].start, 1000);
        let passes = &self.blocks[block][self.wanted[block].clone()];
        passes.iter().for_each(|pass| decisions.push(pass));
        Some(block as u32)
    }

    fn resume(&self, block: u32, string: &mut CodeString) -> CoderState {
        string.clear();
        self.before[block as usize].as_ref().map_or(CoderState::FIRST, |left| {
            string.restore(&left.bytes, &left.passes);
            left.state
        })
    }

    fn done(&mut self, block: u32, string: &mut CodeString, state: CoderState) {
        let (mut bytes, mut passes) = (vec![], vec![]);
        string.save(&mut bytes, &mut passes);
        let before = self.after[block as usize].replace(Left { bytes, passes, state });
        assert!(before.is_none(), "block {block} is over twice");
        let (bytes, lengths) = &mut self.finished[block as usize];
        // (what others have written there stays)
        bytes.extend([7, 0xFF]);
        string.finish(bytes, lengths);
        assert_eq!(bytes.drain(..2).as_slice(), [7, 0xFF]);
    }
}

/// The coders, with their instructions, and whether they take few blocks at a time.
fn coders() -> impl Iterator<Item = (Instructions, bool)> {
    Instructions::all()
        .into_iter()
        .flat_map(|instructions| [(instructions, false), (instructions, true)])
}

/// Passes that look like those of pictures, and some that do not: none or few decisions, values that are all likely or that are any.
fn made_up(dice: &mut Dice) -> Passes {
    let ones = [0, 0, 1, 3, 10, 30, 50, 90][dice.below(8)];
    let long = [0, 6, 6, 700, 700, 700][dice.below(6)];
    let decision = |dice: &mut Dice, pass: usize| {
        let context = match dice.below(16) as u8 {
            any if pass % 3 == 2 => REFINED + any % 3,
            15 => UNIFORM,
            context => context,
        };
        context | if dice.below(100) < ones { ONE } else { 0 }
    };
    (0..1 + dice.below(9))
        .map(|pass| (0..dice.below(long + 1)).map(|_| decision(dice, pass)).collect())
        .collect()
}

#[test]
fn every_pass_is_read_back_from_its_own_bytes_and_needs_them_all() {
    let mut dice = Dice::new(1);
    for turn in 0..40 {
        // fewer blocks than there are lanes, and more
        let blocks: Vec<Passes> = (0..dice.below([4, 100][turn % 2])).map(|_| made_up(&mut dice)).collect();
        let mut finished = vec![];
        for (instructions, few) in coders() {
            let mut source = Given::all(&blocks);
            Coder::default().run(instructions, few, &mut source);
            finished.push(source.finished);
            let (last, first) = (&finished[finished.len() - 1], &finished[0]);
            let wrong = (0..blocks.len()).find(|&block| last[block] != first[block]);
            assert_eq!(wrong, None, "turn {turn}, {instructions:?}, few: {few}: {} blocks", blocks.len());
        }
        for ((bytes, lengths), passes) in finished[0].iter().zip(&blocks) {
            assert_eq!(lengths.len(), passes.len());
            assert_eq!(lengths[lengths.len() - 1] as usize, bytes.len());
            assert!(lengths.is_sorted());
            for (pass, &length) in lengths.iter().enumerate() {
                let own = &bytes[..length as usize];
                assert_ne!(own.last(), Some(&0xFF));
                assert!(reads(own, &passes[..=pass]), "turn {turn}, pass {pass}, {length} bytes");
                let short = own.split_last().is_some_and(|(_, shorter)| reads(shorter, &passes[..=pass]));
                assert!(!short, "turn {turn}, pass {pass}, {length} bytes: one too many");
            }
        }
    }
}

#[test]
fn a_block_may_stop_after_any_pass_and_go_on_later() {
    let mut dice = Dice::new(2);
    for _ in 0..20 {
        let blocks: Vec<Passes> = (0..dice.below(70)).map(|_| made_up(&mut dice)).collect();
        let cuts: Vec<usize> = blocks.iter().map(|passes| dice.below(passes.len() + 1)).collect();
        for (instructions, few) in coders() {
            let mut coder = Coder::default();
            let mut whole = Given::all(&blocks);
            coder.run(instructions, few, &mut whole);
            let mut first = Given::all(&blocks);
            first.wanted.iter_mut().zip(&cuts).for_each(|(passes, &cut)| passes.end = cut);
            coder.run(instructions, few, &mut first);
            let mut rest = Given::all(&blocks);
            rest.wanted.iter_mut().zip(&cuts).for_each(|(passes, &cut)| passes.start = cut);
            rest.before = first.after;
            coder.run(instructions, few, &mut rest);
            for (block, (passes, &cut)) in blocks.iter().zip(&cuts).enumerate() {
                let last = if cut < passes.len() { &rest.finished } else { &first.finished };
                assert_eq!(last[block], whole.finished[block], "{instructions:?}, cut after {cut} passes");
                assert_eq!(last[block].1.len(), passes.len(), "{instructions:?}, cut after {cut} passes");
            }
        }
    }
}

/// Thirty-two lanes are slower than eight for the last blocks. That these are the same strings, the other tests say.
#[cfg(target_arch = "x86_64")]
#[test]
fn many_blocks_go_through_thirty_two_lanes_and_the_last_ones_end_in_eight() {
    let mut dice = Dice::new(3);
    let blocks: Vec<Passes> = (0..40).map(|_| made_up(&mut dice)).collect();
    for (instructions, few) in coders() {
        let mut coder = Coder::default();
        coder.run(instructions, few, &mut Given::all(&blocks));
        let has_vectors = matches!(instructions, Instructions::Avx2(_));
        assert_eq!(coder.thirty_two.is_some(), has_vectors && !few, "{instructions:?}, few: {few}");
        assert!(coder.eight.have_worked(), "{instructions:?}, few: {few}");
    }
}

/// After many likely values, an unlikely one makes 15 bits at once: more than some lanes have room for. And three contexts may do that one
/// after the other.
#[test]
fn a_surprise_after_a_long_calm_is_coded_too() {
    // (as many blocks as it takes to have that happen with most of thirty-two lanes at work)
    let blocks: Vec<Passes> = (0..100)
        .map(|block| {
            let calm = [0, 6000, 30, 16_000][block % 4];
            let mut pass;
            if block % 8 == 7 {
                pass = [SIGN, SIGN + 1, SIGN + 2].repeat(calm);
                pass.extend([SIGN | ONE, (SIGN + 1) | ONE, (SIGN + 2) | ONE, UNIFORM | ONE]);
            } else {
                pass = vec![SIGN; calm];
                pass.extend([SIGN | ONE, SIGN, SIGN | ONE, UNIFORM | ONE]);
            }
            vec![pass.clone(), vec![], vec![], pass]
        })
        .collect();
    for (instructions, few) in coders() {
        let mut source = Given::all(&blocks);
        Coder::default().run(instructions, few, &mut source);
        for ((bytes, lengths), passes) in source.finished.iter().zip(&blocks) {
            assert_eq!(lengths.len(), passes.len(), "{instructions:?}, few: {few}");
            for (pass, &length) in lengths.iter().enumerate() {
                assert!(
                    reads(&bytes[..length as usize], &passes[..=pass]),
                    "{instructions:?}, few: {few}, pass {pass}"
                );
            }
        }
    }
}

/// Where only likely values come, all the bits are ones.
#[test]
fn no_string_ends_with_a_byte_that_would_look_like_a_marker() {
    let mut dice = Dice::new(4);
    let calm = |pass: usize, i: usize| if pass % 3 == 2 { REFINED + (i % 3) as u8 } else { (i % 15) as u8 };
    let blocks: Vec<Passes> = (0..12)
        .map(|_| {
            (0..9)
                .map(|pass| (0..1000 + dice.below(2000)).map(|i| calm(pass, i)).collect())
                .collect()
        })
        .collect();
    for (instructions, few) in coders() {
        let mut source = Given::all(&blocks);
        Coder::default().run(instructions, few, &mut source);
        for ((bytes, lengths), passes) in source.finished.iter().zip(&blocks) {
            assert!(bytes.contains(&0xFF), "nothing to see here");
            assert_eq!(lengths.len(), passes.len(), "{instructions:?}, few: {few}");
            for (pass, &length) in lengths.iter().enumerate() {
                let own = &bytes[..length as usize];
                assert_ne!(own.last(), Some(&0xFF), "{instructions:?}, few: {few}, pass {pass}");
                assert!(reads(own, &passes[..=pass]), "{instructions:?}, few: {few}, pass {pass}");
            }
        }
    }
}

#[test]
fn a_carry_goes_up_through_all_the_ones() {
    let mut string = CodeString::default();
    // 0 1 1 1.. and a carry into the last of them
    string.add(0x7FFF_FFFF, 32);
    for _ in 0..400 {
        string.add(0xFF_FFFF, 24);
    }
    string.add(1 << 13, 13);
    let (mut bytes, mut passes) = (vec![], vec![]);
    string.save(&mut bytes, &mut passes);
    assert_eq!(bytes.len(), 4 + 3 * 400 + 1 + 1);
    assert_eq!(bytes[0], 0x80);
    assert!(bytes[1..].iter().all(|&byte| byte == 0));
}
