//! AURORA_TEXTURE_TRACE=<file.csv>: when each texture passes each step of its
//! way from the network to the screen. One line a step: microseconds since
//! the start, step, texture (a number, never its id), level, value. Read by
//! `scripts/texture-trace.py`, which tells how long the textures wait and
//! where.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// The streamer sees it for the first time.
    Known,
    /// Its level is another one (value: the pixels that it covers on screen).
    Wanted,
    /// A worker looks for it in the disk cache, then knows.
    Looking,
    Looked,
    /// Its request went to the fetcher (value: its key).
    Asked,
    /// The last byte of a reply arrived, on the network thread.
    Replied,
    /// A worker, or the frame, took the reply (value: its bytes).
    Taken,
    /// Its decode was handed to the jobs.
    Queued,
    /// A worker began it.
    Started,
    /// Pixels and blocks ready, before the staging memory.
    Decoded,
    /// Written in the staging memory (value: bytes).
    Staged,
    /// The frame took the result.
    Picked,
    /// Its copy to the card was recorded (value: bytes).
    Copied,
    /// That was a provisional picture (value: bytes it was made from).
    Early,
    /// A frame set it aside: no page of its size yet (value: that size).
    NoPage,
    /// Uploads that a frame left behind (value): their staging memory not
    /// given to the card yet, then those that it had no time for.
    Unready,
    Left,
    /// A frame begins to take results (value: its number).
    Frame,
    /// The main thread handed a frame to the render thread (value: its
    /// number there), which gave it to the screen.
    Handed,
    Shown,
    /// Processors kept busy by the other programs of the PC since the last
    /// such line, on average (value: hundredths). On Windows only.
    Others,
    /// The frame gave an object its geometry.
    Placed,
    /// What the jobs finished and a frame left for the next one (value).
    Behind,
    /// A step of a teleport (value: `Travel::number`).
    Travel,
    /// A teleport has it loaded (value: its side on screen at the last visit).
    Held,
    /// A worker ended a job of the pool (texture: its kind, which the log
    /// names the first time; value: microseconds that it took).
    Job,
    /// A mesh asked for its place in the staging memory (level: 1 if it got
    /// none; value: microseconds until it knew).
    MeshStaged,
}

struct Mark {
    at: Instant,
    step: Step,
    /// The texture, or the fetcher's key of a reply.
    who: u128,
    level: u8,
    value: u64,
}

struct Trace {
    start: Instant,
    marks: Mutex<Vec<Mark>>,
    file: PathBuf,
}

fn trace() -> Option<&'static Trace> {
    static TRACE: OnceLock<Option<Trace>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            let file = PathBuf::from(std::env::var_os("AURORA_TEXTURE_TRACE")?);
            std::fs::write(&file, "us,step,texture,level,value\n")
                .map_err(|e| log::warn!("texture trace: {}: {e}", file.display()))
                .ok()?;
            let _ = aurora_net::fetch::ON_REPLY.set(|key| push(Step::Replied, u128::from(key), 0, 0));
            let _ = aurora_render::ON_HANDED.set(|frame| push(Step::Handed, 0, 0, frame));
            let _ = aurora_render::ON_PRESENTED.set(|frame| push(Step::Shown, 0, 0, frame));
            Some(Trace {
                start: Instant::now(),
                marks: Mutex::default(),
                file,
            })
        })
        .as_ref()
}

fn push(step: Step, who: u128, level: u8, value: u64) {
    if let Some(t) = trace() {
        let at = Instant::now();
        t.marks.lock().unwrap_or_else(|e| e.into_inner()).push(Mark {
            at,
            step,
            who,
            level,
            value,
        });
    }
}

/// `texture` passes `step` now.
pub fn mark(step: Step, texture: &Uuid, level: u8, value: u64) {
    push(step, texture.as_u128(), level, value);
}

/// `step` is reached now, of no texture.
pub fn note(step: Step, value: u64) {
    push(step, 0, 0, value);
}

/// A worker ended a job of the pool, of the kind `name`, begun at `began`.
pub fn job(name: &'static str, began: Instant) {
    static KINDS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if trace().is_none() {
        return;
    }
    let took = began.elapsed();
    let mut kinds = KINDS.lock().unwrap_or_else(|e| e.into_inner());
    let kind = kinds.iter().position(|k| *k == name).unwrap_or_else(|| {
        kinds.push(name);
        log::info!("job kind {}: {name}", kinds.len() - 1);
        kinds.len() - 1
    });
    drop(kinds);
    push(Step::Job, kind as u128, 0, took.as_micros() as u64);
}

/// A mesh asked for its place in the staging memory at `asked`, and has it, or
/// will be copied without.
pub fn mesh_staged(asked: Instant, placed: bool) {
    push(Step::MeshStaged, 0, u8::from(!placed), asked.elapsed().as_micros() as u64);
}

/// `texture`, which covers `px` pixels, is wanted at `level`.
pub fn wanted(texture: &Uuid, level: u8, px: f32) {
    static LAST: Mutex<Option<HashMap<Uuid, u8>>> = Mutex::new(None);
    if trace().is_none() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.get_or_insert_default().insert(*texture, level) != Some(level) {
        mark(Step::Wanted, texture, level, px.round() as u64);
    }
}

/// A frame begins. Writes what was noted, every 120 frames.
pub fn frame(number: u64) {
    if trace().is_none() {
        return;
    }
    push(Step::Frame, 0, 0, number);
    outside();
    if number.is_multiple_of(120) {
        write();
    }
}

/// What the other programs take, every tenth of a second: a build may run on
/// the same PC at any time.
#[cfg(windows)]
fn outside() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|(at, _)| at.elapsed().as_millis() < 100) {
        return;
    }
    let mut times = [FILETIME::default(); 7];
    let [idle, kernel, user, made, ended, my_kernel, my_user] = &mut times;
    // SAFETY: seven valid FILETIME to write, and this process's own handle.
    unsafe {
        GetSystemTimes(idle, kernel, user);
        GetProcessTimes(GetCurrentProcess(), made, ended, my_kernel, my_user);
    }
    let [idle, kernel, user, _, _, my_kernel, my_user] = times.map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime));
    // (the kernel time of the system includes the idle one)
    let others = (kernel + user).saturating_sub(idle + my_kernel + my_user);
    let now = Instant::now();
    if let Some((at, before)) = last.replace((now, others)) {
        let took = now.duration_since(at).as_nanos() as u64 / 100;
        push(Step::Others, 0, 0, others.saturating_sub(before) * 100 / took.max(1));
    }
}

#[cfg(not(windows))]
fn outside() {}

/// Writes what was noted since the last time: every 120 frames, and as the
/// viewer ends (`main` waits for the file: saves.rs).
pub fn write() {
    static NAMES: Mutex<Option<Names>> = Mutex::new(None);
    let Some(t) = trace() else { return };
    let marks = std::mem::take(&mut *t.marks.lock().unwrap_or_else(|e| e.into_inner()));
    // (one batch after the other: a reply finds its texture by what the batch
    // of its request noted)
    crate::saves::in_turn(&t.file, move || {
        let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        let names = names.get_or_insert_default();
        let mut text = String::with_capacity(marks.len() * 40);
        for m in marks {
            let who = match m.step {
                Step::Frame | Step::Handed | Step::Shown | Step::Others | Step::MeshStaged => 0,
                Step::Job => m.who as u32,
                Step::Replied => names.by_key.get(&(m.who as u64)).copied().unwrap_or(0),
                _ => names.number(m.who),
            };
            if m.step == Step::Asked {
                names.by_key.insert(m.value, who);
            }
            use std::fmt::Write;
            let us = m.at.saturating_duration_since(t.start).as_micros();
            let _ = writeln!(text, "{us},{:?},{who},{},{}", m.step, m.level, m.value);
        }
        let file = std::fs::File::options().append(true).open(&t.file);
        if let Err(e) = file.and_then(|mut f| f.write_all(text.as_bytes())) {
            log::warn!("texture trace: {e}");
        }
    });
}

/// Numbers in place of the ids, which stay out of the file.
#[derive(Default)]
struct Names {
    by_id: HashMap<u128, u32>,
    by_key: HashMap<u64, u32>,
}

impl Names {
    fn number(&mut self, id: u128) -> u32 {
        let next = self.by_id.len() as u32 + 1;
        *self.by_id.entry(id).or_insert(next)
    }
}
