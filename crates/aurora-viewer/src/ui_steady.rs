//! `AURORA_UI_STEADY`: the interface's steady cost, its lookups done the
//! old way to compare: `0` always, `alt` one second in three (the profile's
//! line ends with `xmode=old` or `xmode=new`). The old ways: the friends
//! list walked whole for each "is this one a friend?" (`world::social`), and
//! each mini-map gathering the avatars' places for itself (`ui::minimap`).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    New,
    Old,
    Alternate,
}

fn parse(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("0" | "old") => Mode::Old,
        Some("alt") => Mode::Alternate,
        _ => Mode::New,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| parse(std::env::var("AURORA_UI_STEADY").ok().as_deref()))
}

/// The old way this second, with `AURORA_UI_STEADY=alt`.
static OLD_NOW: AtomicBool = AtomicBool::new(false);

/// `AURORA_UI_STEADY=alt`: the way of second `n` (true: the old way). None
/// without `alt`.
pub fn alternate(n: u64) -> Option<bool> {
    (mode() == Mode::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        OLD_NOW.store(old, Ordering::Relaxed);
        old
    })
}

/// The lookups are done the old way now.
pub fn old() -> bool {
    match mode() {
        Mode::New => false,
        Mode::Old => true,
        Mode::Alternate => OLD_NOW.load(Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_picks_the_way() {
        assert_eq!(parse(None), Mode::New);
        assert_eq!(parse(Some("1")), Mode::New);
        assert_eq!(parse(Some("0")), Mode::Old);
        assert_eq!(parse(Some(" alt ")), Mode::Alternate);
    }
}
