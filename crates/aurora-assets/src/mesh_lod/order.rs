//! Stable counting sort for the edge collapses of one pass. Counting
//! happens during measurement. Both the rank and the scatter are in live
//! position order, independent of the order in which the workers finished.

use super::{Cand, NO_CAND, NONE};

// Eight exponent bits and the four leading bits of the mantissa. Only
// non-negative finite keys can win the strict comparison in measure().
const BUCKETS: usize = 1 << 12;
const SHIFT: u32 = 19;
const HALF: u32 = 1 << 16;

#[inline]
fn bucket(c: &Cand) -> usize {
    // max(-0.0, 0.0) can keep the sign bit on some targets. Remove it
    // explicitly so either representation of zero enters bucket zero.
    debug_assert!(c.key.is_finite() && c.key >= 0.0);
    (c.key.abs().to_bits() >> SHIFT) as usize
}

pub(super) struct Histogram {
    count: [u32; BUCKETS + 1],
    through: usize,
    limit: f32,
    paired: bool,
}

impl Histogram {
    #[inline]
    pub(super) fn new(live: usize, limit: f32) -> Self {
        Self {
            count: [0; BUCKETS + 1],
            through: 0,
            limit,
            // Neither the prefix sums nor the scatter cursors can carry
            // from the low half to the high half with this many positions.
            paired: live < HALF as usize,
        }
    }

    #[inline]
    pub(super) fn add(&mut self, c: Cand) {
        if c.n != NONE {
            // The rank includes every candidate. A low key need not mean
            // a low error, since the key also accounts for skin and length.
            let end = bucket(&c) + 1;
            self.count[end] += 1;
            if c.err <= self.limit {
                if self.paired {
                    self.count[end] += HALF;
                }
                self.through = self.through.max(end);
            }
        }
    }

    pub(super) fn scatter(&mut self, live: &[u32], best: &[Cand], needed: usize, sorted: &mut Vec<Cand>) -> usize {
        if self.through == 0 {
            sorted.clear();
            return 0;
        }
        let count = &mut self.count;
        for i in 0..self.through {
            count[i + 1] += count[i];
        }
        let mask = if self.paired { HALF - 1 } else { u32::MAX };
        let end = (count[self.through] & mask) as usize;

        // A rank in a later bucket has a key at least as large as every
        // key in the prefix. It can never stop this pass (PASS_BAND >= 1).
        // Only then may we omit the ineligible candidates inside it too.
        const { assert!(super::PASS_BAND >= 1.0) };
        let eligible_only = self.paired && needed >= end;
        if eligible_only {
            sorted.resize((count[self.through] >> 16) as usize, NO_CAND);
            for &u in live {
                let c = best[u as usize];
                if c.n != NONE && c.err <= self.limit {
                    let slot = &mut count[bucket(&c)];
                    sorted[(*slot >> 16) as usize] = c;
                    *slot += HALF;
                }
            }
        } else {
            // Preserve the exact rank even for an ineligible candidate in
            // the same bucket as an eligible one. Ties keep their order.
            let ceiling = f32::from_bits((self.through as u32) << SHIFT);
            sorted.resize(end, NO_CAND);
            for &u in live {
                let c = best[u as usize];
                if c.key < ceiling {
                    let slot = &mut count[bucket(&c)];
                    sorted[(*slot & mask) as usize] = c;
                    *slot += 1;
                }
            }
        }

        #[cfg(test)]
        {
            let mut reference: Vec<_> = live.iter().map(|&u| best[u as usize]).filter(|c| c.n != NONE).collect();
            reference.sort_by_key(bucket);
            let goal = |row: &[Cand]| row.get(needed).map_or(f32::INFINITY, |c| c.key * super::PASS_BAND);
            assert!(reference[end..].iter().all(|c| c.err > self.limit));
            let prefix = &reference[..end];
            if needed < end {
                assert_eq!(goal(sorted).to_bits(), goal(&reference).to_bits());
            } else {
                assert!(prefix.iter().all(|c| c.key <= goal(&reference)));
            }
            let kept = prefix.iter().filter(|c| !eligible_only || c.err <= self.limit);
            assert!(sorted.iter().map(|c| c.u).eq(kept.map(|c| c.u)));
        }
        sorted.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(best: &[Cand], limit: f32, needed: usize) -> Vec<u32> {
        let live: Vec<_> = (0..best.len() as u32).rev().collect();
        let mut bins = Histogram::new(live.len(), limit);
        for &u in &live {
            bins.add(best[u as usize]);
        }
        let mut sorted = vec![NO_CAND];
        let count = bins.scatter(&live, best, needed, &mut sorted);
        assert_eq!(count, sorted.len());
        sorted.iter().map(|c| c.u).collect()
    }

    #[test]
    fn ineligible_costs_count_for_a_rank_inside_the_prefix() {
        let row = [
            Cand {
                u: 0,
                n: 1,
                err: 0.1,
                key: 1.01,
            },
            Cand {
                u: 1,
                n: 2,
                err: 0.9,
                key: 1.02,
            },
            Cand {
                u: 2,
                n: 3,
                err: 0.7,
                key: 0.8,
            },
            Cand {
                u: 3,
                n: 4,
                err: 0.9,
                key: 2.0,
            },
            NO_CAND,
            Cand {
                u: 5,
                n: 0,
                err: 0.0,
                key: -0.0,
            },
        ];
        assert_eq!(order(&row, 0.5, 3), [5, 2, 1, 0]);
        assert_eq!(order(&row, 0.5, 4), [5, 0]);
        assert_eq!(order(&row, 0.5, 5), [5, 0]);
        assert_eq!(order(&row, f32::INFINITY, 5), [5, 2, 1, 0, 3]);
        assert!(order(&row[..5], 0.0, 0).is_empty());
    }

    #[test]
    fn counts_keep_all_bits_at_and_across_the_packed_limit() {
        for len in [65_535, 65_536] {
            let mut row: Vec<_> = (0..len)
                .map(|u| Cand {
                    u,
                    n: 0,
                    err: 0.0,
                    key: 1.0,
                })
                .collect();
            assert_eq!(order(&row, 0.0, len as usize).len(), len as usize);
            row[1].err = 0.5;
            let ids = order(&row, 0.0, len as usize);
            assert_eq!(ids.contains(&1), len == 65_536);
            assert_eq!(order(&row, 0.0, 0).len(), len as usize);
        }
    }
}
