//! The timers in the palette.

use super::*;
use std::time::{Duration, Instant};

/// Frames until the time left is read again.
const READ_AGAIN: usize = 20;

fn minutes(count: u64) -> Duration {
    Duration::from_secs(count * 60)
}

#[test]
fn a_time_is_first_and_lit_and_enter_starts_it() {
    let mut b = Bench::new();
    b.type_in("t 5m tea");
    let time = tr!("command-search-timer-minutes", count = 5);
    assert_eq!(b.lit(), tr!("command-search-timer-start-named", time = time, name = "tea"));
    b.press(Key::Enter);
    let start = Action::StartTimer {
        length: minutes(5),
        name: "tea".to_owned(),
    };
    assert_eq!(b.action, Some(start));
    assert!(!b.search.is_open());
    assert!(b.search.usage.most_used(usage::now()).is_empty(), "what is typed is never kept");
}

#[test]
fn t_lists_the_timers_that_run_and_enter_stops_one() {
    let mut b = Bench::new();
    let now = Instant::now();
    for (length, name) in [(60, "bread"), (5, "tea")] {
        b.search.timers.start(minutes(length), name.to_owned(), now);
    }
    b.type_in("t");
    assert_eq!(b.search.list.names()[..2], ["tea", "bread"], "the first to end first");
    assert_eq!(b.lit(), "tea");
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    // (the first started)
    assert_eq!(b.action, Some(Action::StopTimer(1)));
}

/// The one lit stays lit while its time passes, and when the one before it
/// ends: Enter never stops another.
#[test]
fn a_timer_that_ends_leaves_the_list_and_the_lit_one_stays() {
    let mut b = Bench::new();
    let now = Instant::now();
    b.search.timers.start(minutes(5), "tea".to_owned(), now);
    b.search.timers.start(minutes(60), "bread".to_owned(), now);
    b.type_in("t");
    b.press(Key::ArrowDown);
    assert_eq!(b.lit(), "bread");
    assert_eq!(b.search.timers.ended(now + minutes(6)).len(), 1);
    b.idle(READ_AGAIN);
    assert_eq!(b.search.list.names()[0], "bread");
    assert_eq!(b.lit(), "bread");
    // it ends too: nothing is lit in its place
    assert_eq!(b.search.timers.ended(now + minutes(61)).len(), 1);
    b.idle(READ_AGAIN);
    assert_ne!(b.search.list.names().first().map(String::as_str), Some("bread"));
    assert_eq!(b.lit(), "");
}

#[test]
fn the_timers_run_on_while_the_palette_is_closed() {
    let mut b = Bench::new();
    b.search.timers.start(minutes(5), "tea".to_owned(), Instant::now());
    b.press(Key::Escape);
    b.search.close();
    b.search.toggle(&b.ctx, false);
    b.idle(3);
    b.type_in("t");
    assert_eq!(b.lit(), "tea");
}

#[test]
fn without_a_timer_t_is_a_letter() {
    let mut b = Bench::new();
    b.type_in("t");
    let names = b.search.list.names();
    assert!(names.len() > 5, "{names:?}");
    assert_ne!(b.lit(), "");
}
