//! What a form is said to lose is what a card shows of it.

use super::*;
use crate::tests::{
    pictures::Dice,
    reference::{Texel, is_off, read},
};
/// (any set of instructions would do that every PC has: they all give the same bits)
#[cfg(target_arch = "aarch64")]
use crate::wide::Neon as Usual;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
use crate::wide::Portable as Usual;
#[cfg(target_arch = "x86_64")]
use crate::wide::Sse2 as Usual;

/// A form at random, and a block that is of it but for that: its bits.
fn form(dice: &mut Dice, with_alpha: bool) -> (Form, u128) {
    let rest = u128::from(dice.roll()) << 64 | u128::from(dice.roll());
    let kind = if with_alpha {
        3 + dice.below(5)
    } else {
        [0, 1, 2, 4, 5, 6][dice.below(6) as usize]
    };
    let which = match kind as u8 {
        BY_MODE_0 => dice.below(16),
        TOGETHER => 0,
        CHANNEL_APART.. if with_alpha => dice.below(4),
        CHANNEL_APART.. => 1 + dice.below(3),
        _ => dice.below(64),
    };
    // (mode 4 says which of its indices are the narrow ones after its rotation)
    let (mode, head, length) = match kind as u8 {
        BY_MODE_1 => (1, which, 6),
        BY_MODE_2 => (2, which, 6),
        BY_MODE_0 => (0, which, 4),
        BY_MODE_7 => (7, which, 6),
        TOGETHER => (6, 0, 0),
        kind if usize::from(kind - CHANNEL_APART) == bits::FIVE => (5, which, 2),
        kind if usize::from(kind - CHANNEL_APART) == bits::NARROW => (4, which, 3),
        _ => (4, which | 4, 3),
    };
    let form = Form {
        kind: kind as u8,
        which: which as u8,
    };
    (form, ((rest << length | u128::from(head)) << 1 | 1) << mode)
}

/// What a block loses, as `Trials` counts it.
fn loss(source: &[Texel; 16], shown: &[Texel; 16], with_alpha: bool) -> u32 {
    let of = |channel: usize| {
        source.iter().zip(shown).fold(0, |sum, (source, shown)| {
            let missed = i32::from(source[channel]) - i32::from(shown[channel]);
            let missed = match channel {
                _ if !with_alpha => missed,
                3 => missed << 4,
                // (as its alpha shows it, rounded)
                _ => ((missed << 4) * (i32::from(source[3]).max(64) << 7) + (1 << 14)) >> 15,
            };
            sum + (missed * missed) as u32
        })
    };
    let sum: u32 = (0..if with_alpha { 4 } else { 3 }).map(of).sum();
    sum | if is_off(source, shown, with_alpha) { OFF } else { 0 }
}

/// Each block is one that its form holds, moved by up to 20 in each value: the form is off for some of them.
#[test]
fn a_form_loses_what_it_is_said_to() {
    let mut dice = Dice(67);
    let mut off = [[0; KINDS.len()]; 2];
    for round in 0..60 {
        let with_alpha = round % 2 == 1;
        let (mut forms, mut sources) = (vec![], vec![]);
        for block in 0..BATCH {
            let (form, bits) = form(&mut dice, with_alpha);
            let most = dice.below(21) as i32;
            forms.push((block as u8, form));
            sources.push(read(&bits.to_le_bytes()).map(|texel| {
                let moved = texel.map(|value| (i32::from(value) + dice.around(most)).clamp(0, 255) as u8);
                // (an alpha of 0 or 255 has to come out as it is, which not every form can do)
                [
                    moved[0],
                    moved[1],
                    moved[2],
                    if texel[3] % 255 == 0 { texel[3] } else { moved[3].clamp(1, 254) },
                ]
            }));
        }
        let found = [false, true].map(|twice| {
            let mut blocks = [[0u8; 16]; BATCH];
            let from: Vec<*const u8> = sources.iter().map(|source| source.as_ptr().cast()).collect();
            let to: Vec<*mut u8> = blocks.iter_mut().map(|block| block.as_mut_ptr()).collect();
            let mut trials = Trials::new(&from, &to, [!0; BATCH]);
            // SAFETY: every processor has these; the blocks are there, and so is the room.
            unsafe {
                if with_alpha {
                    trials.run::<Usual, true>(&forms, twice);
                } else {
                    trials.run::<Usual, false>(&forms, twice);
                }
            }
            (trials.loss, blocks)
        });
        for block in 0..BATCH {
            let kind = usize::from(forms[block].1.kind);
            for ((said, blocks), off) in found.iter().zip(&mut off) {
                let shown = read(&blocks[block]);
                assert_eq!(said[block], loss(&sources[block], &shown, with_alpha), "kind {kind}: {shown:?}");
                off[kind] += said[block] >> 31;
            }
        }
    }
    assert!(off.as_flattened().iter().all(|off| *off > 0), "{off:?} of each kind are off");
}
