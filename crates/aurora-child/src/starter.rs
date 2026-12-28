//! The starter thread of Linux.
//!
//! - **Its files.** The thread gets a table of its own, and everything above
//!   the three standard streams is closed in it at once: it holds no lock the
//!   viewer lets go of later, and sees nothing the viewer opens after.
//! - **The pipes** to a child are made in that table. The caller opens its
//!   ends again in the viewer's, through `/proc/self/task/<starter>/fd`, and
//!   the starter closes its own before it takes the next command: a pipe
//!   left open there would never tell the child, or the viewer, of its end.
//! - **The child** belongs to the process, not to the thread: any thread
//!   waits for it and ends it. What a child takes from the thread that
//!   starts it is the starter's: the priority of the main thread, which made
//!   it, and a life as long as the viewer's (`PR_SET_PDEATHSIG` counts from
//!   the end of that thread, not of the process).
//!
//! No other work may be given to this thread: a file number of the viewer is
//! closed here, or is another file. (That holds for the crash reports too: a
//! fault on this very thread cannot write to the files they opened before.)

use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// How long a command waits for its turn. A start takes well under a
/// millisecond: past this the starter is held by another program (a folder
/// of the network that does not answer), and the caller starts its own.
const TURN: Duration = Duration::from_millis(250);

static STARTER: OnceLock<Starter> = OnceLock::new();

pub fn start() -> io::Result<()> {
    if STARTER.get().is_none() {
        let _ = STARTER.set(Starter::new()?);
    }
    Ok(())
}

pub fn get() -> Option<&'static Starter> {
    STARTER.get()
}

/// A command that waits for its turn: whoever takes it out starts it, the
/// starter or, past [`TURN`], the caller. Never both.
type Slot = Mutex<Option<Job>>;

struct Job {
    command: Command,
    answer: Sender<Answer>,
}

struct Answer {
    command: Command,
    /// Without its pipes.
    child: io::Result<Child>,
    /// The caller's ends of its pipes (input, output, errors), by their
    /// numbers in the starter's table.
    pipes: [Option<RawFd>; 3],
    /// Dropped by the caller once it has opened them again: the starter
    /// keeps its own until then.
    _reopened: Sender<()>,
}

pub struct Starter {
    jobs: Sender<Arc<Slot>>,
    /// Its thread id, for its table in `/proc`.
    thread: libc::pid_t,
}

impl Starter {
    fn new() -> io::Result<Starter> {
        let (jobs, taken) = channel();
        let (ready, made) = channel();
        std::thread::Builder::new().name("aurora-starter".into()).spawn(move || {
            let own = own_files().and_then(|thread| Ok((thread, io::pipe()?)));
            let (thread, pipe) = match own {
                Ok(own) => own,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            let (reopened, checked) = channel::<()>();
            let _ = ready.send(Ok((thread, pipe.0.as_raw_fd(), reopened)));
            let _ = checked.recv();
            drop(pipe);
            serve(&taken);
        })?;
        let gone = |_| io::Error::other("the thread ended");
        let (thread, pipe, reopened) = made.recv().map_err(gone)??;
        let starter = Starter { jobs, thread };
        // tried once now, where a refusal costs nothing yet: a `/proc` that
        // cannot be read would fail every start with a pipe
        starter.reopen(pipe, false)?;
        drop(reopened);
        Ok(starter)
    }

    pub fn spawn(&self, command: &mut Command) -> io::Result<Child> {
        let (answer, answered) = channel();
        let job = Job {
            command: std::mem::replace(command, Command::new("")),
            answer,
        };
        let slot = Arc::new(Mutex::new(Some(job)));
        // (an error: the starter is gone, the command is still in its slot)
        let in_time = match self.jobs.send(slot.clone()) {
            Ok(()) => answered.recv_timeout(TURN).ok(),
            Err(_) => None,
        };
        let answer = match in_time {
            Some(answer) => answer,
            None => {
                // (its own statement: the lock is let go before the start)
                let waiting = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(job) = waiting {
                    *command = job.command;
                    return command.spawn();
                }
                // taken, and slow to start: waited for, like `Command::spawn`
                answered.recv().map_err(|_| io::Error::other("the starter thread ended"))?
            }
        };
        *command = answer.command;
        let mut child = answer.child?;
        let mut pipes = [None, None, None];
        for (stream, pipe) in pipes.iter_mut().enumerate() {
            let Some(number) = answer.pipes[stream] else { continue };
            match self.reopen(number, stream == 0) {
                Ok(file) => *pipe = Some(file),
                Err(error) => {
                    // too many open files: no child without its streams
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error);
                }
            }
        }
        let [input, output, errors] = pipes;
        child.stdin = input.map(Into::into);
        child.stdout = output.map(Into::into);
        child.stderr = errors.map(Into::into);
        Ok(child)
    }

    /// A pipe of the starter's table, opened in the viewer's.
    fn reopen(&self, number: RawFd, write: bool) -> io::Result<OwnedFd> {
        OpenOptions::new()
            .read(!write)
            .write(write)
            .open(format!("/proc/self/task/{}/fd/{number}", self.thread))
            .map(OwnedFd::from)
    }
}

/// The starter's work, until the viewer ends.
fn serve(jobs: &Receiver<Arc<Slot>>) {
    for slot in jobs {
        let waiting = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(Job { mut command, answer }) = waiting else {
            continue;
        };
        let mut child = command.spawn();
        // (closed here and nowhere else: the caller's table has other files
        // under these numbers)
        let pipes: [Option<OwnedFd>; 3] = match &mut child {
            Ok(child) => [
                child.stdin.take().map(OwnedFd::from),
                child.stdout.take().map(OwnedFd::from),
                child.stderr.take().map(OwnedFd::from),
            ],
            Err(_) => [None, None, None],
        };
        let (reopened, done) = channel();
        let _ = answer.send(Answer {
            command,
            child,
            pipes: pipes.each_ref().map(|pipe| pipe.as_ref().map(OwnedFd::as_raw_fd)),
            _reopened: reopened,
        });
        // the other end is dropped, never written to
        let _ = done.recv();
        drop(pipes);
    }
}

/// Gives the calling thread a table of open files of its own, with the three
/// standard streams alone in it. Its thread id.
fn own_files() -> io::Result<libc::pid_t> {
    if !own_table_at_once() {
        own_table_by_steps()?;
    }
    // SAFETY: no argument, never fails.
    Ok(unsafe { libc::gettid() })
}

/// The first file above the three standard streams.
const FIRST: libc::c_uint = 3;

/// In one call, since Linux 5.9. Tried first: a sandbox that refuses
/// `unshare` whatever it is asked for (Flatpak's) lets this one through.
fn own_table_at_once() -> bool {
    // SAFETY: no pointer. CLOSE_RANGE_UNSHARE gives the calling thread a
    // table of its own and closes in that one alone; the thread is a new one
    // that owns no file. (By its number: the C library has the function
    // since glibc 2.34.)
    unsafe { libc::syscall(libc::SYS_close_range, FIRST, libc::c_uint::MAX, libc::CLOSE_RANGE_UNSHARE) == 0 }
}

/// Before Linux 5.9: the table first, then its files one by one.
fn own_table_by_steps() -> io::Result<()> {
    // SAFETY: no pointer; CLONE_FILES changes the calling thread alone, a
    // new one that owns no file.
    if unsafe { libc::unshare(libc::CLONE_FILES) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let numbers: Vec<RawFd> = std::fs::read_dir("/proc/thread-self/fd")?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|&number| number >= FIRST as RawFd)
        .collect();
    for number in numbers {
        // SAFETY: no pointer; the table is this thread's own since the call
        // above and nothing on this thread uses a file in it: the files the
        // viewer has open under these numbers stay open in the viewer's
        // table. (The directory just read is in the list and closed already:
        // refused, without effect.)
        unsafe { libc::close(number) };
    }
    Ok(())
}

#[cfg(test)]
mod tests;
