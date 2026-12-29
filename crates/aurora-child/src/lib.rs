//! Every program the viewer starts is started here.
//!
//! On Linux a program starts with a copy of the viewer's open files, and
//! the kernel closes those marked close-on-exec as the program begins to
//! run. For the file of an AMD graphics card that close waits, without a
//! time limit, until all the work the viewer has handed to the card is done
//! (`amdgpu_flush`, `drm_sched_entity_flush`). While the frames keep the
//! card busy that moment never comes: the program never runs, and on recent
//! kernels the thread that starts it hangs with it.
//!
//! So one thread, made by [`start`] before the card is opened, starts them
//! all: it has an open-file table of its own (`starter.rs`), without the
//! card's file. Before [`start`], where the system refuses such a thread,
//! or when it does not answer, a program is started on the calling thread,
//! as on Windows and macOS.
//!
//! The commands and the children are the standard library's. Two things
//! differ from calling it directly:
//!
//! - a stream that is not set is inherited, for [`output`] too: set the
//!   three of them;
//! - a stream is never an open file of the viewer (`Stdio::from`): its
//!   number means nothing in the starter's table.
//!
//! `tests/no_bypass.rs` fails when production code starts a program around
//! this.

use std::io;
use std::process::{Child, Command, ExitStatus, Output};

#[cfg(target_os = "linux")]
mod starter;

/// Makes the thread that starts the programs. To be called once, before the
/// graphics card is opened. An error says why there is none: the programs
/// are then started on the calling thread.
pub fn start() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    starter::start()?;
    Ok(())
}

/// `Command::spawn`.
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    #[cfg(target_os = "linux")]
    if let Some(starter) = starter::get() {
        return starter.spawn(command);
    }
    command.spawn()
}

/// `Command::status`: starts the program and waits for its end.
pub fn status(command: &mut Command) -> io::Result<ExitStatus> {
    spawn(command)?.wait()
}

/// `Command::output`: starts the program, waits for its end and gives what
/// it wrote to the streams that are piped.
pub fn output(command: &mut Command) -> io::Result<Output> {
    spawn(command)?.wait_with_output()
}
