//! How many threads a translation takes.
//!
//! candle runs the quantized matmuls on a pool of its own (`BARRIER_POOL`,
//! candle-core's utils.rs), sized once, the first time it is used, by the
//! `CANDLE_NUM_THREADS` environment variable (else `RAYON_NUM_THREADS`, else
//! every physical core), and the rest of a forward pass on the rayon pool it
//! runs in. The worker runs every engine call inside a rayon pool of
//! [`count`] threads of its own (never the viewer's global pool, which
//! helps the frame); the variable must say the same before candle first
//! reads it. candle's pool is a process-wide `OnceLock`: once made, its
//! threads stay parked for the rest of the run, the feature turned off or
//! not.

/// At most this many: a translation line takes about 3 s on 4 threads and
/// leaves the rest of the PC to the viewer (a 1.5B model measured with
/// `examples/spike.rs`).
pub const MAX: usize = 4;

/// The environment variable candle reads.
pub const CANDLE_VARIABLE: &str = "CANDLE_NUM_THREADS";

/// Half the logical cores (hyper-threads share a core's arithmetic units),
/// at least one, at most [`MAX`].
pub fn count_for(logical: usize) -> usize {
    (logical / 2).clamp(1, MAX)
}

/// The threads of this PC.
pub fn count() -> usize {
    count_for(std::thread::available_parallelism().map_or(2, |n| n.get()))
}

/// The value the user gave `CANDLE_NUM_THREADS`, when it is a count.
fn user_value(value: Option<std::ffi::OsString>) -> Option<usize> {
    value?.to_str()?.trim().parse().ok().filter(|&n| n > 0)
}

/// The threads candle's pool has, or will have: the user's
/// `CANDLE_NUM_THREADS`, else [`count`]. The worker's own pool takes the
/// same number.
pub fn candle_count() -> usize {
    user_value(std::env::var_os(CANDLE_VARIABLE)).unwrap_or_else(count)
}

/// Sets `CANDLE_NUM_THREADS` to [`count`], unless the user set it already;
/// returns the value candle will use.
///
/// # Safety
///
/// Changes the process environment (`std::env::set_var`): no other thread
/// may exist yet, nor read or write the environment at the same time. Call
/// it among the first lines of `main`.
pub unsafe fn limit_candle() -> usize {
    if let Some(n) = user_value(std::env::var_os(CANDLE_VARIABLE)) {
        return n;
    }
    let n = count();
    // SAFETY: the caller guarantees no other thread exists yet.
    unsafe { std::env::set_var(CANDLE_VARIABLE, n.to_string()) };
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_the_logical_cores_up_to_four() {
        assert_eq!(count_for(1), 1);
        assert_eq!(count_for(2), 1);
        assert_eq!(count_for(4), 2);
        assert_eq!(count_for(6), 3);
        assert_eq!(count_for(8), 4);
        assert_eq!(count_for(20), 4);
    }

    #[test]
    fn only_a_positive_count_of_the_user_is_kept() {
        assert_eq!(user_value(Some("6".into())), Some(6));
        assert_eq!(user_value(Some(" 2 ".into())), Some(2));
        assert_eq!(user_value(Some("0".into())), None);
        assert_eq!(user_value(Some("many".into())), None);
        assert_eq!(user_value(None), None);
    }
}
