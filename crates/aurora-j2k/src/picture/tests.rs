//! The limits of the caller, one by one.

use super::*;

/// What one picture lacked is forgotten when another one begins.
#[test]
fn a_lack_of_memory_is_of_one_picture() {
    begin();
    assert_eq!((was_short(), has_lacked_memory()), (false, false));
    assert_eq!(Error::from(Full::now()), Error::TooLarge);
    assert_eq!((was_short(), has_lacked_memory()), (true, true));
    begin();
    assert_eq!((was_short(), has_lacked_memory()), (false, false));
}

#[test]
fn each_limit_counts_by_itself() {
    let limits = Limits {
        side: 100,
        pixels: 5000,
        bytes: 1 << 20,
    };
    let any_size = Limits {
        side: u64::MAX,
        pixels: u64::MAX - 1,
        bytes: u64::MAX,
    };
    // whether it is allowed; if not, whether larger limits are worth a try
    let ask = |limits: &Limits, [width, height, bytes]: [u64; 3]| {
        begin();
        (limits.allow(width, height, bytes).is_ok(), was_short())
    };
    for size in [[100, 50, 1 << 20], [50, 100, 0], [1, 1, 4]] {
        assert_eq!(ask(&limits, size), (true, false), "{size:?}");
    }
    for size in [[101, 1, 0], [1, 101, 0]] {
        assert_eq!(ask(&limits, size), (false, false), "{size:?}");
    }
    for size in [[100, 51, 0], [51, 100, 0], [1, 1, (1 << 20) + 1]] {
        assert_eq!(ask(&limits, size), (false, true), "{size:?}");
    }
    // more pixels than a number holds, more bytes than a buffer may have
    for size in [[1 << 32, 1 << 32, 0], [1, 1, 1 << 63]] {
        assert_eq!(ask(&any_size, size), (false, true), "{size:?}");
    }
}

#[test]
fn what_the_pixels_leave_is_for_the_rest() {
    let limits = |bytes: u64| Limits {
        bytes,
        ..Limits::default()
    };
    assert_eq!(limits(100 << 20).room(30 << 20), 70 << 20);
    // never less than a texture needs
    assert_eq!(limits(100 << 20).room(90 << 20), 16 << 20);
    assert_eq!(limits(1).room(usize::MAX), 16 << 20);
}
