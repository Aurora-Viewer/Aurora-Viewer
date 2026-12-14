//! The game's process: the C engine on the main thread, and what it asks of
//! the computer (`native/aurora/platform.c`), answered from the pipes to the
//! viewer. Its clock stops while the viewer pauses it, so nothing in the game
//! notices.

use crate::mixer::Mixer;
use crate::wire::{self, Command, HEIGHT, SAMPLE_RATE, WIDTH};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_int};
use std::io::{BufWriter, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn aurora_doom_start(argc: c_int, argv: *mut *mut c_char);
    fn aurora_doom_new_game(skill: c_int, episode: c_int, map: c_int);
    fn aurora_doom_save_game(slot: c_int, description: *mut c_char) -> c_int;
    fn aurora_doom_load_game(slot: c_int);
    fn aurora_doom_between_tics();
    fn aurora_doom_table(out: *mut c_int, max: c_int) -> c_int;
    fn doomgeneric_Tick();
    fn I_Quit();
}

/// evtype_t (d_event.h).
const KEY_DOWN: c_int = 0;
const KEY_UP: c_int = 1;
const MOUSE: c_int = 2;
/// Memory of the engine, in MB: its own default of 6 was for 32-bit pointers.
const MEMORY: &str = "64";
/// Most sound made at once (a fifth of a second): after a stall the game
/// goes on from now instead of catching up.
const MAX_SOUND: u64 = SAMPLE_RATE as u64 / 5;
/// Time the game has to end by itself once the viewer is gone.
const LAST_WORDS: Duration = Duration::from_secs(3);

/// The clock of the game, which a pause stops.
struct Clock {
    started: Instant,
    paused: Duration,
}

/// What waits for the game's tics. The game looks at what is held once per
/// tic: a key or a button changes once in each at most, so that a tap shorter
/// than a tic is not lost.
#[derive(Default)]
struct Events {
    waiting: VecDeque<[c_int; 4]>,
    /// The keys that changed in this tic.
    keys: Vec<c_int>,
    /// The mouse buttons held, and those that changed in this tic.
    buttons: c_int,
    flipped: c_int,
    /// How far the mouse moved in this tic: the game keeps its last event.
    moved: c_int,
}

impl Events {
    /// The next one of this tic; `None` ends it.
    fn next(&mut self) -> Option<[c_int; 4]> {
        let mut event = self.waiting.front().copied();
        match &mut event {
            Some([MOUSE, buttons, moved, _]) => {
                let flips = *buttons ^ self.buttons;
                if flips & self.flipped == 0 {
                    self.flipped |= flips;
                    self.buttons = *buttons;
                    self.moved = self.moved.saturating_add(*moved);
                    *moved = self.moved;
                } else {
                    event = None;
                }
            }
            // (a key that repeats goes down again: no change)
            Some([kind, code, ..]) => {
                let change = *code * 2 + *kind;
                if self.keys.contains(&(change ^ 1)) {
                    event = None;
                } else {
                    self.keys.push(change);
                }
            }
            None => {}
        }
        if event.is_some() {
            self.waiting.pop_front();
        } else {
            self.keys.clear();
            (self.flipped, self.moved) = (0, 0);
        }
        event
    }
}

struct Engine {
    out: BufWriter<Stdout>,
    commands: Receiver<Command>,
    events: Events,
    /// For between two tics: never in the middle of one.
    waiting: VecDeque<Command>,
    clock: Clock,
    mixer: Mixer,
    sound_sent: u64,
    /// The viewer shows the level as a model.
    table: bool,
    /// What moves, as it was sent last, and the room for the next.
    numbers: [Vec<c_int>; 2],
}

thread_local! {
    // The engine runs on one thread, and calls back on it.
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

/// `None` when the engine is not running (never, from its callbacks).
fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.with(|e| e.try_borrow_mut().ok()?.as_mut().map(f))
}

impl Engine {
    fn elapsed(&self) -> Duration {
        self.clock.started.elapsed().saturating_sub(self.clock.paused)
    }

    /// Sorts what the viewer sent: keys for the game's next tic, the rest for
    /// between two tics.
    fn receive(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Key { code, character, down } => self.events.waiting.push_back([
                    if down { KEY_DOWN } else { KEY_UP },
                    c_int::from(code),
                    if down { c_int::from(character) } else { 0 },
                    0,
                ]),
                Command::Mouse { buttons, right } => {
                    // moves of one tic add up: the game keeps the last one
                    if right != 0
                        && let Some([MOUSE, held, sum, _]) = self.events.waiting.back_mut()
                        && *held == c_int::from(buttons)
                    {
                        *sum += c_int::from(right);
                    } else {
                        self.events.waiting.push_back([MOUSE, c_int::from(buttons), c_int::from(right), 0]);
                    }
                }
                other => self.waiting.push_back(other),
            }
        }
    }

    /// The sound up to now.
    fn sound(&mut self) {
        let due = self.elapsed().as_micros() as u64 * u64::from(SAMPLE_RATE) / 1_000_000;
        let frames = due.saturating_sub(self.sound_sent).min(MAX_SOUND);
        self.sound_sent = due;
        if frames > 0 {
            let samples = self.mixer.render(frames as usize);
            sent(wire::write_sound(&mut self.out, &samples));
        }
    }

    /// What moves in the level, for the viewer's model of it.
    fn table(&mut self) {
        if !self.table {
            return;
        }
        loop {
            let [last, next] = &mut self.numbers;
            next.resize(next.capacity(), 0);
            let room = c_int::try_from(next.len()).unwrap_or(c_int::MAX);
            // SAFETY: the engine writes at most `room` numbers there, and
            // reads its level, which only its thread, this one, changes.
            let length = unsafe { aurora_doom_table(next.as_mut_ptr(), room) };
            let length = usize::try_from(length).unwrap_or(0);
            if length > next.len() {
                next.reserve(length - next.len());
                continue;
            }
            next.truncate(length);
            // (several pictures show the same moment)
            if next != last {
                sent(wire::write_moving(&mut self.out, next));
                self.numbers.swap(0, 1);
            }
            return;
        }
    }
}

/// The viewer no longer listens: it is gone. The game ends after this tic,
/// as when it is asked to, so that it saves itself.
static ALONE: AtomicBool = AtomicBool::new(false);

fn sent(result: std::io::Result<()>) {
    if result.is_err() {
        ALONE.store(true, Ordering::Relaxed);
    }
}

/// Runs the game and never returns from it when this process was started for
/// it (`crate::ARGUMENT`); `false` in the viewer's own process. The first
/// thing `main` calls: the game needs nothing of the viewer.
pub fn run_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != crate::ARGUMENT) {
        return false;
    }
    let Some(file) = args.next().and_then(|f| f.into_string().ok()) else {
        eprintln!("no game file");
        std::process::exit(2);
    };
    run(&file);
    true
}

fn run(file: &str) {
    let (to, commands) = channel();
    std::thread::spawn(move || {
        let mut from = std::io::stdin().lock();
        while let Ok(command) = Command::read(&mut from) {
            if to.send(command).is_err() {
                return;
            }
        }
        // The pipe closed: the viewer ended, or crashed.
        let _ = to.send(Command::Quit);
        std::thread::sleep(LAST_WORDS);
        std::process::exit(0);
    });
    ENGINE.with(|e| {
        *e.borrow_mut() = Some(Engine {
            out: BufWriter::with_capacity(128 * 1024, std::io::stdout()),
            commands,
            events: Events::default(),
            waiting: VecDeque::new(),
            clock: Clock {
                started: Instant::now(),
                paused: Duration::ZERO,
            },
            mixer: Mixer::default(),
            sound_sent: 0,
            table: false,
            numbers: Default::default(),
        });
    });

    // -nogui: an error goes to the log, never to a message box of its own
    let args = ["doom", "-nogui", "-nomusic", "-mb", MEMORY, "-iwad", file];
    // The engine keeps its arguments, and may write to them: they are its own
    // until the process ends.
    let mut argv: Vec<*mut c_char> = args.iter().filter_map(|a| CString::new(*a).ok()).map(CString::into_raw).collect();
    let argc = argv.len() as c_int;
    argv.push(std::ptr::null_mut());
    let argv = Box::leak(argv.into_boxed_slice());
    // SAFETY: `argc` strings the engine owns from now on, then a null, as C's
    // main receives them; called once, on the only thread that runs C.
    unsafe { aurora_doom_start(argc, argv.as_mut_ptr()) };
    loop {
        // SAFETY: the engine is started, and this is its thread; no borrow of
        // ENGINE is held.
        unsafe { doomgeneric_Tick() };
        between_tics();
    }
}

fn between_tics() {
    // SAFETY: the engine is started, this is its thread and no tic is
    // running; no borrow of ENGINE is held.
    unsafe { aurora_doom_between_tics() };
    if ALONE.load(Ordering::Relaxed) {
        control(Command::Quit);
    }
    with(Engine::receive);
    while let Some(Some(command)) = with(|e| e.waiting.pop_front()) {
        match command {
            Command::Pause(true) => wait_for_the_viewer(),
            other => control(other),
        }
    }
}

/// What the viewer asks of the game besides its keys. Never in the middle of
/// a tic, and with no borrow of ENGINE held: the engine calls back.
fn control(command: Command) {
    match command {
        Command::NewGame { skill, episode, map } => {
            // SAFETY: the engine is started, this is its thread and no tic is
            // running (as for the three calls below).
            unsafe { aurora_doom_new_game(skill.min(4).into(), episode.into(), map.into()) };
        }
        Command::Save { slot, name } => {
            let Ok(name) = CString::new(wire::save_name(&name)) else { return };
            let name = name.into_raw();
            // SAFETY: as above; the engine copies the name at once
            // (M_StringCopy), then it is freed as it was made.
            unsafe {
                aurora_doom_save_game(slot.min(5).into(), name);
                drop(CString::from_raw(name));
            }
        }
        // SAFETY: as above.
        Command::Load { slot } => unsafe { aurora_doom_load_game(slot.min(crate::AUTOSAVE).into()) },
        // SAFETY: as above.
        Command::Quit => unsafe { I_Quit() },
        Command::Table(on) => {
            with(|e| {
                e.table = on;
                e.numbers[0].clear();
                e.table();
            });
        }
        Command::Pause(_) | Command::Key { .. } | Command::Mouse { .. } => {}
    }
}

/// Paused: nothing runs, the clock stands still. A game is saved or ended at
/// once; a new or a loaded one begins when the viewer lets it go on.
fn wait_for_the_viewer() {
    let since = Instant::now();
    // (what came with the pause is already sorted: first in, first out)
    while let Some(Ok(command)) = with(|e| e.waiting.pop_front().map_or_else(|| e.commands.recv(), Ok)) {
        match command {
            Command::Pause(true) => {}
            Command::Pause(false) => break,
            // a key held when the pause began is let go in it
            Command::Key { code, down: false, .. } => {
                with(|e| e.events.waiting.push_back([KEY_UP, c_int::from(code), 0, 0]));
            }
            Command::Key { .. } | Command::Mouse { .. } => {}
            other => control(other),
        }
    }
    with(|e| e.clock.paused += since.elapsed());
}

// What platform.c and i_timer.c call.

#[unsafe(no_mangle)]
extern "C" fn DG_GetTicksMs() -> u32 {
    with(|e| e.elapsed().as_millis() as u32).unwrap_or(0).wrapping_add(1)
}

#[unsafe(no_mangle)]
extern "C" fn DG_SleepMs(ms: u32) {
    std::thread::sleep(Duration::from_millis(ms.into()));
}

/// # Safety
/// `pixels` holds the whole picture, `palette` 256 colours and `status` eight
/// numbers, all valid during the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn aurora_doom_frame(pixels: *const u8, palette: *const u8, status: *const c_int) {
    // SAFETY: the caller's contract above.
    let (pixels, palette, status) = unsafe {
        (
            std::slice::from_raw_parts(pixels, WIDTH * HEIGHT),
            std::slice::from_raw_parts(palette, 256 * 3),
            *status.cast::<[c_int; 8]>(),
        )
    };
    with(|e| {
        e.sound();
        sent(wire::write_picture(&mut e.out, status, palette, pixels));
        e.table();
    });
}

/// # Safety
/// `event` has room for four numbers.
#[unsafe(no_mangle)]
unsafe extern "C" fn aurora_doom_next_event(event: *mut c_int) -> c_int {
    let next = with(|e| {
        e.receive();
        e.events.next()
    });
    let Some(Some(next)) = next else { return 0 };
    // SAFETY: the caller's contract above.
    unsafe { *event.cast::<[c_int; 4]>() = next };
    1
}

#[unsafe(no_mangle)]
extern "C" fn aurora_doom_sound_known(lump: c_int) -> c_int {
    with(|e| e.mixer.knows(lump)).unwrap_or(true).into()
}

/// # Safety
/// `data` holds `length` bytes, valid during the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn aurora_doom_sound_load(lump: c_int, data: *const u8, length: c_int) {
    let length = usize::try_from(length).unwrap_or(0);
    let bytes = if data.is_null() || length == 0 {
        &[]
    } else {
        // SAFETY: the caller's contract above.
        unsafe { std::slice::from_raw_parts(data, length) }
    };
    with(|e| e.mixer.load(lump, bytes));
}

#[unsafe(no_mangle)]
extern "C" fn aurora_doom_sound_start(lump: c_int, channel: c_int, volume: c_int, separation: c_int) {
    with(|e| e.mixer.start(lump, channel, volume, separation));
}

#[unsafe(no_mangle)]
extern "C" fn aurora_doom_sound_params(channel: c_int, volume: c_int, separation: c_int) {
    with(|e| e.mixer.adjust(channel, volume, separation));
}

#[unsafe(no_mangle)]
extern "C" fn aurora_doom_sound_stop(channel: c_int) {
    with(|e| e.mixer.stop(channel));
}

#[unsafe(no_mangle)]
extern "C" fn aurora_doom_sound_playing(channel: c_int) -> c_int {
    with(|e| e.mixer.playing(channel)).unwrap_or(false).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of each tic.
    fn tics(events: &[[c_int; 4]]) -> Vec<Vec<[c_int; 4]>> {
        let mut waiting = Events {
            waiting: events.iter().copied().collect(),
            ..Default::default()
        };
        let mut tics = Vec::new();
        while !waiting.waiting.is_empty() {
            tics.push(std::iter::from_fn(|| waiting.next()).collect());
        }
        tics
    }

    #[test]
    fn a_tap_shorter_than_a_tic_is_seen() {
        let (down, up) = ([KEY_DOWN, 162, 0, 0], [KEY_UP, 162, 0, 0]);
        let other = [KEY_DOWN, 173, 0, 0];
        assert_eq!(tics(&[down, other, up, down]), [vec![down, other], vec![up], vec![down]]);
        assert_eq!(tics(&[down, down, down]).len(), 1, "a key that repeats");
        let (press, free) = ([MOUSE, 1, 0, 0], [MOUSE, 0, 0, 0]);
        assert_eq!(tics(&[press, free, press]), [vec![press], vec![free], vec![press]]);
    }

    #[test]
    fn a_button_does_not_stop_the_mouse() {
        let tics = tics(&[[MOUSE, 0, 50, 0], [MOUSE, 1, 0, 0], [MOUSE, 1, 7, 0], [MOUSE, 0, 3, 0]]);
        assert_eq!(
            tics,
            [
                vec![[MOUSE, 0, 50, 0], [MOUSE, 1, 50, 0], [MOUSE, 1, 57, 0]],
                vec![[MOUSE, 0, 3, 0]]
            ]
        );
    }
}
