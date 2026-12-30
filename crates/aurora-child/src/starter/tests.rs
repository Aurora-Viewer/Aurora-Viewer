use super::*;
use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Instant;

/// The files open in the starter's table, by number.
fn held(starter: &Starter) -> Vec<(RawFd, PathBuf)> {
    let folder = format!("/proc/self/task/{}/fd", starter.thread);
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .expect("the starter's files")
        .flatten()
        .filter_map(|entry| {
            let number = entry.file_name().to_str()?.parse().ok()?;
            Some((number, std::fs::read_link(entry.path()).unwrap_or_default()))
        })
        .collect();
    files.sort();
    files
}

/// Waits for the starter to hold nothing but the standard streams: it
/// closes its ends of the pipes just after the caller has its own.
fn holds_nothing(starter: &Starter) {
    let since = Instant::now();
    loop {
        let files = held(starter);
        if files.iter().all(|(number, _)| *number < 3) {
            return;
        }
        assert!(since.elapsed() < Duration::from_secs(5), "still open: {files:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn cat() -> Command {
    let mut command = Command::new("cat");
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

/// A lock taken before the starter exists is free once the viewer lets it
/// go, and a file opened after never shows in the starter's table: that is
/// how the graphics card's stays out of the programs it starts.
#[test]
fn it_keeps_none_of_the_viewers_files() {
    let path = std::env::temp_dir().join(format!("aurora-child-lock-{}", std::process::id()));
    let lock = File::create(&path).expect("lock file");
    lock.try_lock().expect("free");
    let starter = Starter::new().expect("starter");
    let after = File::open("/dev/zero").expect("a file opened after");
    holds_nothing(&starter);
    drop(lock);
    // (a program another test starts directly has a copy of the file for a
    // moment; the starter, still there, would hold it for good)
    let again = File::open(&path).expect("lock file");
    let since = Instant::now();
    while again.try_lock().is_err() {
        assert!(since.elapsed() < Duration::from_secs(5), "held after the viewer let it go");
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = std::fs::remove_file(&path);
    drop(after);
}

/// The three pipes work, and each says its end: `cat` ends when its input
/// is closed, the reading ends when `cat` does.
#[test]
fn the_pipes_reach_the_caller_and_none_stays_open() {
    let starter = Starter::new().expect("starter");
    let mut child = starter.spawn(&mut cat()).expect("cat starts");
    holds_nothing(&starter);
    let mut input = child.stdin.take().expect("input");
    let mut output = child.stdout.take().expect("output");
    let mut errors = child.stderr.take().expect("errors");
    // more than a pipe holds
    let sent = vec![b'a'; 1 << 20];
    let writer = std::thread::spawn({
        let sent = sent.clone();
        move || input.write_all(&sent)
    });
    let mut read = Vec::new();
    output.read_to_end(&mut read).expect("read");
    writer.join().expect("writer").expect("written");
    assert!(read == sent, "{} bytes came back of {}", read.len(), sent.len());
    let mut said = String::new();
    errors.read_to_string(&mut said).expect("read");
    assert_eq!(said, "");
    assert!(child.wait().expect("ended").success());
}

/// What a program that ended at once had written is still there.
#[test]
fn the_output_of_a_program_already_gone_is_whole() {
    let starter = Starter::new().expect("starter");
    let mut command = Command::new("sh");
    command
        .args(["-c", "echo said; echo wrong >&2; exit 3"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // the command is given back as it was: started twice
    for _ in 0..2 {
        let output = starter.spawn(&mut command).and_then(Child::wait_with_output).expect("sh runs");
        assert_eq!(output.stdout, b"said\n");
        assert_eq!(output.stderr, b"wrong\n");
        assert_eq!(output.status.code(), Some(3));
    }
    holds_nothing(&starter);
}

#[test]
fn a_program_that_is_not_there_says_so_and_a_child_can_be_ended() {
    let starter = Starter::new().expect("starter");
    let missing = starter.spawn(&mut Command::new("/no/such/program")).expect_err("not there");
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    let mut child = starter.spawn(Command::new("sleep").arg("60")).expect("sleep starts");
    child.kill().expect("ended");
    assert!(!child.wait().expect("waited for").success());
}

#[test]
fn several_threads_start_at_once() {
    let starter = Starter::new().expect("starter");
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let starter = &starter;
            scope.spawn(move || {
                for turn in 0..10 {
                    let text = format!("{thread} {turn}");
                    let mut child = starter.spawn(&mut cat()).expect("cat starts");
                    child.stdin.take().expect("input").write_all(text.as_bytes()).expect("written");
                    let output = child.wait_with_output().expect("ended");
                    assert_eq!(output.stdout, text.as_bytes());
                }
            });
        }
    });
    holds_nothing(&starter);
}

/// The box of a graphics card that stopped, and a crash report, open even
/// when the starter is held by another program, or gone.
#[test]
fn a_starter_that_does_not_answer_is_done_without() {
    // held: nobody takes from the queue
    let (jobs, queue) = channel();
    let held = Starter { jobs, thread: 0 };
    let output = held.spawn(&mut cat()).and_then(Child::wait_with_output).expect("started here");
    assert!(output.status.success());
    // its turn comes at last: the command is not started a second time
    let slot: Arc<Slot> = queue.try_recv().expect("the slot was queued");
    assert!(slot.lock().expect("slot").is_none());

    let (jobs, queue) = channel();
    drop(queue);
    let gone = Starter { jobs, thread: 0 };
    let output = gone.spawn(&mut cat()).and_then(Child::wait_with_output).expect("started here");
    assert!(output.status.success());
}
