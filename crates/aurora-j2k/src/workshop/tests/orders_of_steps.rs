//! Small models of the workshop, whose states can all be visited: why nothing is ever forgotten.

use std::collections::HashSet;
use std::hash::Hash;

/// All the states that lead on from the first one, and whether each one that leads nowhere is a good end.
fn explore<S: Clone + Eq + Hash>(first: S, next: impl Fn(&S) -> Vec<S>, is_good_end: impl Fn(&S) -> bool) -> (usize, bool) {
    let mut seen = HashSet::from([first.clone()]);
    let mut waiting = vec![first];
    let mut are_good = true;
    while let Some(state) = waiting.pop() {
        let after = next(&state);
        are_good &= !after.is_empty() || is_good_end(&state);
        waiting.extend(after.into_iter().filter(|state| seen.insert(state.clone())));
    }
    (seen.len(), are_good)
}

/// One thing that a worker does and that the others see at once.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Step {
    /// A block less for this strip.
    BlockOver(usize),
    /// This piece is ready.
    Free(usize),
    /// A strip less before the end of the picture.
    StripOver,
    /// A piece less before the texture is over.
    PieceOver,
    /// It takes a piece that is ready.
    Look,
}

/// A worker: the blocks in its machine, and what it is about to do, the next step last.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
struct Worker {
    blocks: Vec<u8>,
    steps: Vec<Step>,
    is_gone: bool,
}

/// A texture of two strips. Its pieces: these strips, 0 and 1, the end of the picture, 2, the packs of the strips, 3 and 4, the last pack,
/// 5.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Texture {
    blocks_left: [u8; 2],
    strips_left: u8,
    pieces_left: u8,
    ready: u8,
    times_given: u8,
    workers: Vec<Worker>,
}

/// All that may happen next if that worker does its next step. `looks_again`: before it leaves.
fn after_a_step(texture: &Texture, worker: usize, looks_again: bool) -> Vec<Texture> {
    let mut next = texture.clone();
    let own = &mut next.workers[worker];
    if own.is_gone {
        return vec![];
    }
    let Some(step) = own.steps.pop() else {
        // a block of its machine ends: the first strip reads blocks 0 to 2, the second one 2 to 4
        let Some(block) = own.blocks.pop() else {
            own.is_gone = true;
            return vec![next];
        };
        let is_last = own.blocks.is_empty();
        let reads = [(1, block >= 2), (0, block <= 2)];
        own.steps
            .extend(reads.into_iter().filter(|strip| strip.1).map(|strip| Step::BlockOver(strip.0)));
        let mut looks = next.clone();
        looks.workers[worker].steps.insert(0, Step::Look);
        return match (is_last, looks_again) {
            (true, true) => vec![looks],
            (true, false) => vec![next],
            // with other blocks in hand it may leave the pieces to the others for now
            (false, _) => vec![looks, next],
        };
    };
    match step {
        Step::BlockOver(strip) => {
            next.blocks_left[strip] -= 1;
            if next.blocks_left[strip] == 0 {
                own.steps.push(Step::Free(strip));
            }
        }
        Step::Free(piece) => next.ready |= 1 << piece,
        Step::StripOver => {
            next.strips_left -= 1;
            if next.strips_left == 0 {
                own.steps.push(Step::Free(2));
            }
        }
        Step::PieceOver => {
            next.pieces_left -= 1;
            next.times_given += u8::from(next.pieces_left == 0);
        }
        Step::Look if next.ready != 0 => {
            let piece = next.ready.trailing_zeros() as usize;
            next.ready &= next.ready - 1;
            own.steps.extend([Step::Look, Step::PieceOver]);
            match piece {
                0 | 1 => own.steps.extend([Step::StripOver, Step::Free(3 + piece)]),
                2 => own.steps.push(Step::Free(5)),
                _ => {}
            }
        }
        Step::Look => {}
    }
    vec![next]
}

/// How many states three workers go through, and whether every way through them ends with the texture given away, once.
fn a_texture_in_three_hands(look_again: bool) -> (usize, bool) {
    let worker = |blocks: &[u8]| Worker {
        blocks: blocks.to_vec(),
        ..Worker::default()
    };
    let first = Texture {
        blocks_left: [3, 3],
        strips_left: 2,
        pieces_left: 6,
        ready: 0,
        times_given: 0,
        workers: vec![worker(&[0, 3]), worker(&[1, 4]), worker(&[2])],
    };
    let next = |texture: &Texture| (0..3).flat_map(|worker| after_a_step(texture, worker, look_again)).collect();
    explore(first, next, |texture| texture.times_given == 1 && texture.ready == 0)
}

#[test]
fn a_texture_is_given_once_in_every_order_of_steps() {
    let (states, are_good) = a_texture_in_three_hands(true);
    assert!(states > 1000 && are_good, "{states} states");
    // (and the search finds what it is made for: workers that leave without a last look forget pieces)
    assert!(!a_texture_in_three_hands(false).1);
}

/// What a worker is about to do when some are asked for elsewhere.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum About {
    /// Puts what is its own on the board.
    ToShare,
    /// Leaves if another one stays (`Stay::goes`).
    ToGo,
    ToLook,
    /// Has found nothing, and stays no longer (`Stay::ends`).
    ToEnd,
    ToLookAgain,
    Gone,
}

/// How much there is to do on the board, how many stay, and the workers.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Shop {
    board: u8,
    staying: u8,
    workers: [About; 4],
}

/// The orders in which four workers leave, two of them asked for elsewhere with something of their own: how many states, and whether
/// nothing is ever left behind. `goes_alone`: one leaves though nobody else stays. `looks_once`: one that has found nothing does not look
/// again.
fn four_that_leave(goes_alone: bool, looks_once: bool) -> (usize, bool) {
    let after = |shop: &Shop, worker: usize| {
        let mut next = shop.clone();
        next.workers[worker] = match shop.workers[worker] {
            About::ToShare => {
                next.board += 1;
                About::ToGo
            }
            About::ToGo if shop.staying > 1 || goes_alone => {
                next.staying -= 1;
                About::Gone
            }
            About::ToGo => About::ToLook,
            About::ToLook if shop.board > 0 => {
                next.board -= 1;
                About::ToLook
            }
            About::ToLook => About::ToEnd,
            About::ToEnd => {
                next.staying -= 1;
                if looks_once { About::Gone } else { About::ToLookAgain }
            }
            About::ToLookAgain if shop.board > 0 => {
                next.staying += 1;
                About::ToLook
            }
            About::ToLookAgain => About::Gone,
            About::Gone => return None,
        };
        Some(next)
    };
    let first = Shop {
        board: 1,
        staying: 4,
        workers: [About::ToShare, About::ToShare, About::ToLook, About::ToLook],
    };
    let next = |shop: &Shop| (0..4).filter_map(|worker| after(shop, worker)).collect();
    explore(first, next, |shop| shop.board == 0 && shop.staying == 0)
}

#[test]
fn whoever_leaves_forgets_nothing() {
    let (states, are_good) = four_that_leave(false, false);
    assert!(states > 100 && are_good, "{states} states");
    assert!(!four_that_leave(true, false).1 && !four_that_leave(false, true).1);
}
