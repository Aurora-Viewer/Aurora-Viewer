//! The palette's timers: `t 5m tea` starts one, `t` lists those that run,
//! and Enter on one of them stops it. The app asks each frame whether one
//! has ended ([`Timers::ended`]) and tells it (`app/timers.rs`). They live
//! as long as the viewer runs and are written nowhere.

use super::Action;
use super::calc::ascii;
use super::entries::{Entry, Run};
use aurora_i18n::{tr, tr_typed};
use std::time::{Duration, Instant};

/// The longest one: 99:59:59.
const LONGEST: u64 = 100 * 3600 - 1;
/// Letters of its name at most.
const NAME: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Timer {
    id: u64,
    /// What was typed after its time, or nothing.
    name: String,
    length: Duration,
    ends: Instant,
}

impl Timer {
    /// What a notice says when it ends: its title and its text.
    pub(crate) fn told(&self) -> (String, String) {
        let title = if self.name.is_empty() {
            tr!("command-search-timer-ended").to_owned()
        } else {
            tr_typed!("command-search-timer-ended-named", name = self.name.as_str())
        };
        (title, in_words(self.length))
    }

    /// Its name, else how long it is.
    fn called(&self) -> String {
        called(&self.name, self.length)
    }
}

/// The timers that run, the first to end first.
#[derive(Default)]
pub(crate) struct Timers {
    running: Vec<Timer>,
    last: u64,
    /// The notices of those that ended out of the world.
    pub(crate) untold: Vec<(String, String)>,
}

impl Timers {
    pub(crate) fn start(&mut self, length: Duration, name: String, now: Instant) {
        self.last += 1;
        let timer = Timer {
            id: self.last,
            name,
            length,
            ends: now + length,
        };
        let at = self.running.partition_point(|other| other.ends <= timer.ends);
        self.running.insert(at, timer);
    }

    /// Ends one before its time, without a word: its name, if it still ran.
    pub(crate) fn stop(&mut self, id: u64) -> Option<String> {
        let at = self.running.iter().position(|timer| timer.id == id)?;
        Some(self.running.remove(at).called())
    }

    /// Those that ended by `now`, once. Asked on every frame: it looks at the
    /// first one only.
    pub(crate) fn ended(&mut self, now: Instant) -> Vec<Timer> {
        let ended = self.running.iter().take_while(|timer| timer.ends <= now).count();
        self.running.drain(..ended).collect()
    }
}

/// What is typed asks of the timers.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    List,
    Start { length: Duration, name: String },
}

/// Whether `typed` lists the timers, whose time left changes.
pub(super) fn lists(typed: &str) -> bool {
    read(typed) == Some(Asked::List)
}

/// `AURORA_DEMO_TIMERS=5m tea;20:20`: those run from the opening on.
pub(super) fn demo(timers: &mut Timers) {
    for typed in std::env::var("AURORA_DEMO_TIMERS").unwrap_or_default().split(';') {
        if let Some(Asked::Start { length, name }) = read(&format!("t {typed}")) {
            timers.start(length, name, Instant::now());
        }
    }
}

/// The rows that answer `typed`: the timer it would start, or those that run.
pub(super) fn answers(typed: &str, timers: &Timers, now: Instant) -> Vec<Entry> {
    match read(typed) {
        None => Vec::new(),
        Some(Asked::Start { length, name }) => {
            let time = in_words(length);
            let row = if name.is_empty() {
                tr!("command-search-timer-start", time = time)
            } else {
                tr_typed!("command-search-timer-start-named", time = time, name = name.as_str())
            };
            vec![Entry::new(
                "answer:timer".to_owned(),
                "hourglass-filled",
                &row,
                tr!("command-search-timer-start-help"),
                Run::Act(Action::StartTimer { length, name }),
            )]
        }
        Some(Asked::List) => timers.running.iter().map(|timer| running(timer, now)).collect(),
    }
}

fn running(timer: &Timer, now: Instant) -> Entry {
    let mut row = Entry::new(
        format!("answer:timer:{}", timer.id),
        "hourglass-filled",
        &timer.called(),
        tr!("command-search-timer-stop-help"),
        Run::Act(Action::StopTimer(timer.id)),
    );
    let left = timer.ends.saturating_duration_since(now);
    row.keys = tr!("command-search-timer-left", time = clock(left));
    row
}

/// A timer by its name, else by its length.
fn called(name: &str, length: Duration) -> String {
    if name.is_empty() {
        tr!("command-search-timer-unnamed", time = in_words(length))
    } else {
        name.to_owned()
    }
}

/// What is said when it starts.
pub(super) fn started(length: Duration, name: &str) -> String {
    tr_typed!("command-search-timer-started", timer = called(name, length))
}

/// What is said when it is stopped, by what [`Timers::stop`] called it.
pub(super) fn stopped(called: String) -> String {
    tr_typed!("command-search-timer-stopped", timer = called)
}

/// `t`, or `t`, a time and a name. Anything else is a search.
fn read(typed: &str) -> Option<Asked> {
    // (one sign for one: the name is taken from what was typed)
    let typed = typed.trim();
    let signs: Vec<char> = ascii(typed).chars().collect();
    if !matches!(signs.first(), Some('t' | 'T')) {
        return None;
    }
    if signs.len() == 1 {
        return Some(Asked::List);
    }
    let at = after_spaces(&signs, 1).filter(|at| *at > 1)?;
    let (seconds, end) = time(&signs, at)?;
    if signs.get(end).is_some_and(|c| !c.is_whitespace()) || !(1..=LONGEST).contains(&seconds) {
        return None;
    }
    let name: String = typed.chars().skip(end).collect();
    Some(Asked::Start {
        length: Duration::from_secs(seconds),
        name: name.trim().chars().take(NAME).collect(),
    })
}

/// The place of the next sign that is no space, from `at` on.
fn after_spaces(signs: &[char], at: usize) -> Option<usize> {
    (at..signs.len()).find(|&i| !signs[i].is_whitespace())
}

/// The seconds of the time written at `at`, and where it ends.
fn time(signs: &[char], at: usize) -> Option<(u64, usize)> {
    let end = (at..signs.len()).find(|&i| signs[i].is_whitespace()).unwrap_or(signs.len());
    if signs[at..end].contains(&':') {
        let seconds = colons(&signs[at..end].iter().collect::<String>())?;
        return Some((seconds, end));
    }
    let mut total: f64 = 0.0;
    let mut end = at;
    // (the unit before: the next one is smaller)
    let mut before: Option<Unit> = None;
    let mut next = Some(at);
    while let Some(start) = next {
        let part = number(signs, start).and_then(|(value, after)| {
            let attached = unit(signs, after);
            // (`5 min`, but `5 tea` is five minutes and a name)
            let apart = || unit(signs, after_spaces(signs, after)?).filter(|(_, to)| ends_word(signs, *to));
            match attached.or_else(apart) {
                Some((unit, to)) => Some((value, unit, to)),
                // `20`, and the minutes of `1h30`
                None if before.is_none() => Some((value, Unit::Minutes, after)),
                None if start == end => Some((value, before?.smaller()?, after)),
                None => None,
            }
        });
        let Some((value, unit, to)) = part.filter(|(_, unit, _)| before.is_none_or(|b| *unit < b)) else {
            // what follows a space is the name
            return (start > end).then(|| (total.round() as u64, end));
        };
        total += value * unit.seconds();
        before = Some(unit);
        end = to;
        next = after_spaces(signs, to).filter(|at| signs[*at].is_ascii_digit());
    }
    Some((total.round() as u64, end))
}

/// `20:20`, `1:20:20`.
fn colons(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts[0].len() > 4 {
        return None;
    }
    let mut seconds = 0;
    for (n, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: u64 = part.parse().ok()?;
        if n > 0 && (part.len() != 2 || value > 59) {
            return None;
        }
        seconds = seconds * 60 + value;
    }
    Some(seconds)
}

/// A number at `at`, whole or with decimals, and where it ends.
fn number(signs: &[char], at: usize) -> Option<(f64, usize)> {
    let digits = |from: usize| (from..signs.len()).find(|&i| !signs[i].is_ascii_digit()).unwrap_or(signs.len());
    let whole = digits(at);
    // (longer than the longest timer in seconds)
    if whole == at || whole - at > 6 {
        return None;
    }
    let end = match signs.get(whole) {
        Some('.' | ',') if digits(whole + 1) > whole + 1 => digits(whole + 1),
        _ => whole,
    };
    let text: String = signs[at..end].iter().map(|c| if *c == ',' { '.' } else { *c }).collect();
    Some((text.parse().ok()?, end))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Unit {
    Seconds,
    Minutes,
    Hours,
}

impl Unit {
    fn seconds(self) -> f64 {
        match self {
            Self::Seconds => 1.0,
            Self::Minutes => 60.0,
            Self::Hours => 3600.0,
        }
    }

    fn smaller(self) -> Option<Self> {
        match self {
            Self::Seconds => None,
            Self::Minutes => Some(Self::Seconds),
            Self::Hours => Some(Self::Minutes),
        }
    }
}

/// The units as they are typed, whatever the interface's language: in
/// English and in French, and the signs Japanese writes.
const UNITS: [(Unit, &[&str]); 3] = [
    (Unit::Hours, &["h", "hr", "hrs", "hour", "hours", "heure", "heures"]),
    (Unit::Minutes, &["m", "mn", "min", "mins", "minute", "minutes"]),
    (Unit::Seconds, &["s", "sec", "secs", "second", "seconds", "seconde", "secondes"]),
];
const SIGNS: [(Unit, &str); 3] = [(Unit::Hours, "時間"), (Unit::Minutes, "分"), (Unit::Seconds, "秒")];

/// The unit at `at`, and where it ends.
fn unit(signs: &[char], at: usize) -> Option<(Unit, usize)> {
    let rest = signs.get(at..)?;
    for (unit, sign) in SIGNS {
        if sign.chars().enumerate().all(|(n, c)| rest.get(n) == Some(&c)) {
            return Some((unit, at + sign.chars().count()));
        }
    }
    let word: String = rest
        .iter()
        .take_while(|c| c.is_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let (unit, _) = UNITS.iter().find(|(_, words)| words.contains(&word.as_str()))?;
    Some((*unit, at + word.chars().count()))
}

fn ends_word(signs: &[char], at: usize) -> bool {
    signs.get(at).is_none_or(|c| c.is_whitespace())
}

/// `4:32`, `1:20:20`: the time left, its last second included.
fn clock(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// "20 minutes 20 seconds".
pub(super) fn in_words(length: Duration) -> String {
    let seconds = i64::try_from(length.as_secs()).unwrap_or(i64::MAX);
    let mut words = String::new();
    for part in [
        (seconds / 3600 > 0).then(|| tr!("command-search-timer-hours", count = seconds / 3600)),
        (seconds / 60 % 60 > 0).then(|| tr!("command-search-timer-minutes", count = seconds / 60 % 60)),
        (seconds % 60 > 0).then(|| tr!("command-search-timer-seconds", count = seconds % 60)),
    ]
    .into_iter()
    .flatten()
    {
        words = if words.is_empty() {
            part
        } else {
            tr!("command-search-timer-and", first = words, then = part)
        };
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seconds and the name of the timer `typed` starts.
    fn start(typed: &str) -> Option<(u64, String)> {
        match read(typed)? {
            Asked::Start { length, name } => Some((length.as_secs(), name)),
            Asked::List => None,
        }
    }

    #[test]
    fn a_time_starts_a_timer() {
        for (typed, seconds, name) in [
            ("t 20s", 20, ""),
            ("t 5m", 300, ""),
            ("T 5M", 300, ""),
            ("t 1h30m", 5400, ""),
            ("t 1h 30m", 5400, ""),
            ("t 1h30", 5400, ""),
            ("t 1h2m3s", 3723, ""),
            ("t 1m30", 90, ""),
            ("t 20:20", 1220, ""),
            ("t 1:20:20", 4820, ""),
            ("t 90:00", 5400, ""),
            ("t 0:05", 5, ""),
            ("t 20", 1200, ""),
            ("t 1.5h", 5400, ""),
            ("t 1,5h", 5400, ""),
            ("t 0.5m", 30, ""),
            ("t 5 min", 300, ""),
            ("t 90 seconds", 90, ""),
            ("t 2 heures 10 minutes", 7800, ""),
            ("  t  5m  ", 300, ""),
            ("t 5m tea", 300, "tea"),
            ("t 5 tea", 300, "tea"),
            ("t 5 min green tea", 300, "green tea"),
            ("t 1h 30m bread 2", 5400, "bread 2"),
            ("t 5m 3 eggs", 300, "3 eggs"),
            ("t 20:20 pizza", 1220, "pizza"),
            ("t 1h 30 people", 3600, "30 people"),
            ("t 5分", 300, ""),
            ("t 1時間30分 お茶", 5400, "お茶"),
            ("ｔ　２０：２０　（茶）", 1220, "（茶）"),
        ] {
            assert_eq!(start(typed), Some((seconds, name.to_owned())), "{typed}");
        }
        let long = start(&format!("t 5m {}", "é".repeat(300))).expect("a timer").1;
        assert_eq!(long.chars().count(), NAME);
    }

    #[test]
    fn anything_else_stays_a_search() {
        for typed in [
            "",
            "te",
            "tea",
            "teleport",
            "t5m",
            "t20",
            "tp 20",
            "time 5m",
            "a 5m",
            "t tea",
            "t s",
            "t 0",
            "t 0s",
            "t 0:00",
            "t 5x",
            "t 20px",
            "t 3d",
            "t 5mtea",
            "t 5-3",
            "t -5m",
            "t 1:5",
            "t 5:75",
            "t 1:75:00",
            "t 1:2:3:4",
            "t :20",
            "t 20:",
            "t 1.2.3",
            "t 5m3h",
            "t 5s30",
            "t 100h",
            "t 99999999999999999999",
            "t 9999999:00",
            "t 100:00:00",
            ":t 5m",
            "t: 5m",
            "t 1+1",
        ] {
            assert_eq!(read(typed), None, "{typed}");
        }
        assert_eq!(start("t 99h59m59s").map(|(seconds, _)| seconds), Some(LONGEST));
        for list in ["t", "T", " t ", "ｔ"] {
            assert!(lists(list), "{list}");
        }
    }

    #[test]
    fn each_timer_ends_once_and_in_its_order() {
        let mut timers = Timers::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        for (seconds, name) in [(20, "b"), (10, "a"), (20, "c"), (90, "d")] {
            timers.start(Duration::from_secs(seconds), name.to_owned(), start);
        }
        let names = |ended: Vec<Timer>| ended.into_iter().map(|timer| timer.name).collect::<Vec<_>>();
        assert!(names(timers.ended(at(9))).is_empty());
        assert_eq!(names(timers.ended(at(10))), ["a"]);
        assert!(names(timers.ended(at(10))).is_empty());
        // (a frame that came late has them all)
        assert_eq!(names(timers.ended(at(50))), ["b", "c"]);
        let last = timers.running[0].id;
        assert_eq!(timers.stop(last).as_deref(), Some("d"));
        assert_eq!(timers.stop(last), None);
        assert!(names(timers.ended(at(1000))).is_empty(), "stopped: never told");
    }

    #[test]
    fn the_time_left_ends_with_its_last_second() {
        let of = |millis| clock(Duration::from_millis(millis));
        assert_eq!(of(20_000), "0:20");
        assert_eq!(of(19_001), "0:20");
        assert_eq!(of(19_000), "0:19");
        assert_eq!(of(1), "0:01");
        assert_eq!(of(0), "0:00");
        assert_eq!(of(272_000), "4:32");
        assert_eq!(of(4_820_000), "1:20:20");
    }

    #[test]
    fn a_length_is_said_in_words() {
        let words = |seconds| in_words(Duration::from_secs(seconds));
        let one = |text: String| assert!(!text.is_empty() && !text.contains("command-search"), "{text}");
        for seconds in [1, 20, 60, 1200, 1220, 3600, 5400, 4820] {
            one(words(seconds));
        }
        assert_eq!(words(1200), tr!("command-search-timer-minutes", count = 20));
        assert_eq!(
            words(1220),
            tr!(
                "command-search-timer-and",
                first = tr!("command-search-timer-minutes", count = 20),
                then = tr!("command-search-timer-seconds", count = 20)
            )
        );
    }

    #[test]
    fn a_notice_names_its_timer() {
        let now = Instant::now();
        let mut timers = Timers::default();
        timers.start(Duration::from_secs(300), "tea".to_owned(), now);
        timers.start(Duration::from_secs(300), String::new(), now);
        let told: Vec<_> = timers.ended(now + Duration::from_secs(300)).iter().map(Timer::told).collect();
        assert!(told[0].0.contains("tea"), "{told:?}");
        assert_eq!(told[1].0, tr!("command-search-timer-ended"));
        assert_eq!(told[1].1, tr!("command-search-timer-minutes", count = 5));
    }

    /// A name stays as it was typed, `L$` included, on a grid with a money
    /// of its own.
    #[test]
    fn a_name_keeps_its_linden_dollars_on_every_grid() {
        // the money is shared by every test of a run: a process of its own
        const ALONE: &str = "AURORA_TEST_TIMER_MONEY_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::a_name_keeps_its_linden_dollars_on_every_grid");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run on its own failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run on its own ran this test:\n{stdout}");
            return;
        }
        aurora_i18n::set_currency("G$");
        assert!(tr!("ui-options-show-balance").contains("G$"), "the grid's own money");
        let (now, length, name) = (Instant::now(), Duration::from_secs(300), "L$ rent");
        let mut timers = Timers::default();
        let row = |timers: &Timers, typed: &str| answers(typed, timers, now)[0].name.clone();
        let start = row(&timers, &format!("t 5m {name}"));
        timers.start(length, name.to_owned(), now);
        let listed = row(&timers, "t");
        let stopped = stopped(timers.stop(1).expect("it runs"));
        timers.start(length, name.to_owned(), now);
        let ended = timers.ended(now + length)[0].told().0;
        for said in [start, listed, started(length, name), stopped, ended] {
            assert!(said.contains(name), "{said}");
        }
    }
}
