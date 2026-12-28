# Alpha bug reports

"Report a bug", in the top bar, the Help menu and on the login screen, opens
the project's
[GitHub issue forms](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose)
in the browser. The tester needs a GitHub account, chooses the bug report
template and fills it in on GitHub. "Copy trace" and "Open report folder",
in the crash window, give the full technical details, to review before
sharing them (the full trace may contain personal paths).

## Fake fixes in the comments

**The team never hands out a fix or a tool as a download.** A test build
only ever comes from a
[release page of the repository](https://github.com/Aurora-Viewer/Aurora-Viewer/releases),
named on the issue by a team member (the "Member" badge beside their name).
A comment that offers a file to download as a "fix" or a "diagnostic tool"
(a zip on a file-sharing site, a chat attachment, a shortened link), above
all from an account you do not know, is malware: do not open it, and ask on
the issue when in doubt. So is a command to paste in PowerShell, a terminal
or the Run box (Win+R) that downloads and runs something: a team member may
ask you to start the viewer with a setting, never to download and run
anything. If you ran it: delete what it downloaded, run a full scan with
your antivirus and change the passwords saved on that PC. The Issue lure
guard workflow hides such comments (a download when a new account writes
it, a command whoever writes it) and warns the reporter
([HUMANS.md](../HUMANS.md), "Issue lure guard"); it does not catch
everything.

## Crash reports

After a crash, "Send a crash report" in the standalone window shows the
issue to publish: exactly `public-report.md` (below), preceded by what the
tester writes in "What were you doing when it happened?" (at least a few
words: publishing waits for them, since a stack alone rarely says what led
to it) and their answer to "My graphics card drivers are up to date" (the
driver found is shown beside it). Nothing is published without those
words, whatever the Preferences say. "Connect to
GitHub" starts the GitHub App's Device Flow (`crash/github.rs`): the tester
enters the code shown on github.com, in their browser; the viewer never sees
a password. "Publish on GitHub" then creates the issue in the tester's
name, with no label (the crash triage below sets the type). "Open in
browser" opens a new issue with the same title and text instead (text in
the clipboard when the link would be too long).

The authorization is kept in the system credential store (Windows
Credential Manager, entry "Aurora Viewer GitHub"), never in the settings,
the reports or the logs: an expiring user token and its refresh token,
refreshed without any client secret (allowed for the Device Flow) and
replaced at each refresh. "Forget the GitHub connection", in the crash
window or Preferences › Privacy, deletes it; the tester can also revoke the
app on github.com. A revoked or expired authorization is forgotten at the
next attempt. A creation is never retried automatically (a lost reply may
mean the issue exists); `sent.txt`, in the session folder, keeps the issue
number so a reopened window never sends twice. No server of our own and no
file upload: nothing else leaves the PC.

Preferences › Privacy › Crash reports chooses Ask (the default), Always or
Never. Always opens the crash window straight on the report to publish; it
still waits for the tester's words (a report without them could rarely be
reproduced), so nothing is ever sent by itself. Never removes the send
button: the report stays on the PC. The Legacy Viewer always sends by
default, to its own server; here a report is a public issue in the
tester's name, hence Ask.

Each crash session folder also holds `public-report.md`: what an automatic
crash report would publish (version, commit, crash kind, system, CPU, PC
memory, GPU, the stack as `module+0xoffset` with the modules' PDB
identities, the panic location inside the sources, the operating system's
error number when the panic's message names one, recognised warning
categories). It never contains raw addresses, the text of panic messages,
paths or log lines; the `<!-- aurora-crash v1 -->` marker at its top is for the
repository's crash triage.

What each part tells the one who fixes it:

- **Crash**: `Rust panic`, `Native exception 0x…`, `Startup or event loop
  failure`, `Window refused by the graphics driver` (Linux, after DLSS frame
  generation or Reflex: the driver refused the window for ten seconds and
  the viewer closed), `GPU not responding` (the graphics card still held a frame when
  the session ended, the window answering: closed from the stall notice or
  by other means; the stack is the render thread's, waiting in the driver,
  and the row "GPU not responding" says for how long), `Freeze` (the window
  was not answering when the session ended: the stacks are those of the main
  thread, then of the render thread, read while it was frozen),
  `Out of memory (N bytes)` (an allocation failed and the process failed
  fast: the size asked for and the stack of the allocation, written by the
  allocator itself before the abort; the row "Waited for that memory" says
  how long the viewer had asked again for it, up to 2 s, 0 when it did not
  wait: a size no block has, a sound device's thread, or a thread that had
  just waited. Size, wait and stack are those of the request written down:
  when several fail at the same moment, the one that ended the viewer may be
  another) or `Unexpected shutdown` (the process
  vanished with no word: killed, or a fast fail other than out of memory).
  A stack overflow is a `Native exception 0xC00000FD` with its stack,
  written by a vectored handler on the stack Windows keeps for it.
- **OS error**, under "Rust panic" with the location, when the panic's
  message printed an I/O error of the operating system (`Os { code: … }` or
  `(os error …)`): its number, and what the standard library calls it on
  that system, e.g. `10022 (InvalidInput)` on Windows (WSAEINVAL). Only the
  number is read from the message, whose text stays on the PC. It is what
  tells apart the causes of a panic such as tokio's "unexpected error when
  polling the I/O driver", whose location and stack are the same for all
  of them.
- **Thread**, when a long-lived background thread the session cannot do
  without panicked (network runtime, texture pages, frees, disk caches,
  chat history): the viewer ends the session at its next frame instead of
  going on without it, and the report adds the thread's name to the
  panic's stack.
- **Exit code**, when the watcher saw the end, with its usual meaning:
  `0x00000001` is what Task Manager's End task gives (often after a
  freeze), `0xCFFFFFFF` that Windows ended a viewer it judged not
  responding (the "Close the program" of a window marked "Not
  responding"), `0xC0000409` a fast fail (abort, out of memory),
  `0xC00000FD` a stack overflow.
- **End of session**, when the watcher did not see it (it stopped with the
  viewer): the duration then comes from the last sign of life (`alive.txt`,
  every 5 s), and a Windows start right after it says the system went down
  (system crash, power loss). A shutdown or restart of Windows itself is
  heard by the watcher and never reported. On Linux, a viewer stopped by
  SIGTERM, SIGHUP or SIGINT (log out, shutdown, a closed terminal, Ctrl+C)
  is not reported either. Nor is a new version that an update's helper
  ended before its first frame and rolled back, the previous version
  coming back with its "did not complete" notice; a rollback that could
  not restore the previous version is still reported. On Linux, where no
  watcher outlives the viewer, a kernel line `Killed process <pid>` of the
  out-of-memory killer, for the session's own process and dated from its
  start on, or from its last sign of life when a clock set back during the
  session dates the start later (its pid may have been another's before),
  among the kernel records read for "OS GPU reset records" (`journalctl`,
  or `dmesg` when the journal gives no kernel line and the system has not
  restarted since),
  makes it read "seen in the kernel log: the out-of-memory killer ended the
  viewer", "at its memory limit (control group)" when the kernel names one.
  After a restart only the journal is read, up to the next boot's start,
  and with systemd 251 or later only the session's own boot, picked from
  the list of boots (every boot up to the next one's start when it has no
  line in the window and its journal ended before the window, or the list
  gives no end). Where that list cannot be read in half a second (systemd
  before 251), or no boot in it started before the session's end, the
  query reads every boot up to the current one's start. The kernel line
  stays local. No such line says nothing: the journal may be unreadable
  to the user with `dmesg` restricted, the line pushed out by 1,000 later
  kernel lines or outside the window, the viewer in a container with its
  own process numbers, and systemd-oomd's kills are not kernel lines.
  On Windows, an offline demo viewer of an automated test (title tagged
  `[AUTOMATION - DO NOT TOUCH]`) that the test harness stopped from outside
  (exit code 0xFFFFFFFF or 1) is not reported either, when it shows no sign
  of a problem of its own: it was healthy until then (its window answered,
  the watchdog saw no freeze, and it never lost its GPU). A crash, a freeze
  the watchdog saw, a GPU loss or a window that never answered in such a
  viewer is reported.
- **Windows restart**, **Windows error record**, **Windows hang record**
  (Windows only, when Windows recorded them; read from its event log with
  the OS GPU reset records, under the same two-second budget,
  `crash/windows_end.rs`). They say what Windows recorded and when, not
  what caused the end; the time is counted from the end of the session, or
  from its last sign of life when the watcher did not see the end:
  - **Windows restart**, when the watcher did not see the end and
    Windows started again within 180 s of the session's last sign of life
    (the End of session row's "Windows started again right after"): after
    how long, and how the boot before had ended, from the next boot's
    records (from its start, Kernel-General 12, to 15 minutes after it,
    before any later start):
    - "bugcheck 0x116 (VIDEO_TDR_FAILURE)": Kernel-Power 41's code, or the
      BugCheck record Windows Error Reporting files once it read the dump;
      a short list of usual bugchecks is named, others are given by code.
      0x116, 0x117 and 0x119 point at the video driver, 0x1A and 0x50 at
      memory, 0x124 at the hardware;
    - "an unclean shutdown with no bugcheck code": power loss, a hard
      hang, the reset button, or a bugcheck Windows could not write; "the
      power button held" when Windows noted it;
    - "Windows had recorded that it was shutting down" (Kernel-General
      13): a shutdown or a restart asked of Windows, by the user or an
      update, that the watcher did not hear. It says that it began, not
      that it went to its end;
    - "no record found of how it had stopped": Windows does not always
      write one, so it tells nothing either way.

    The report is built at the viewer's next start: a BugCheck record
    Windows had not filed by then is not seen.
  - **Windows error record**: Windows' "Application Error" record (1000)
    of the session's own process (the viewer's executable, its pid and
    its exact creation time: a pid is reused, not that), written for
    a fault no handler of the viewer saw, a fast fail above all (exit
    code `0xC0000409`): the exception code, the module's file name, its
    version and the offset of the fault in it ("0xC0000409 in
    aurora-viewer.exe 0.9.15.50 at +0x9eb96c1, recorded 1 s before the
    end"); an offset in `aurora-viewer.exe` can be read against that
    version's symbols. The module is the one the fault was in, loaded in
    the viewer: a driver or an overlay as well as the viewer itself.
    Where Windows Error Reporting is on, its BEX record adds the fast
    fail's code: 7 a fatal application exit (what an abort of Rust or of
    the C runtime gives, though any module may ask for it), 2 a stack
    buffer overrun, 5 an invalid argument, 10 Control Flow
    Guard. That record names no process: it is taken only after the
    session's own fast fail, at the same module and offset, within two
    minutes, and left out when another process of the viewer failed at
    that place in the window or two such records disagree. Windows may
    file it after the report is built: the row then has no such code.
  - **Windows hang record**: Windows' "Application Hang" record (1002)
    of the session's process, closed as not responding (exit code
    `0xCFFFFFFF`), with its kind (the top-level window idle, waiting to
    quiesce, or waiting on another process or thread; "kind not known"
    for a text the viewer does not know, such as one in another language).

  No row is no proof that nothing happened: the log may be refused, full
  or slower than the budget. The paths, user names, report ids and the
  rest of each record stay in the event log, and no other program's
  records are kept; a record of another shape is left out.
- **Window**: answering until the end, or not answering for the last N s.
  A window that came out of a freeze in the last 60 s reads "answering
  again M s before the end, after not answering for about N s": Windows
  may still end a window it took for hung after it answers again (exit
  code `0xCFFFFFFF`), and without it the report would say it answered
  until the end. Such a report also gives the stacks of that freeze (the
  main and render threads', as last read while it lasted: they are read
  again every 15 s, "what held it"), kept when the window answered again;
  the crash stays an unexpected shutdown. With a freeze or a GPU stall at
  the end, even one whose stacks could not be read, they are left out. The end is when the watcher saw the viewer stop; with no
  watcher (Linux) it is the viewer's last note, written every 5 s, so M
  can read up to 5 s low (0 for a session ended within 5 s of the window
  answering again).
- **Startup step** (window never shown only): how far the start went
  before the session ended: before the renderer, opening the graphics
  card, making the render pipelines (with the count made, of about as
  many as the last start on that card made), or renderer ready with no
  frame shown yet. A start that showed no window for 90 s also has its
  main and render threads' stacks saved, read again every 15 s while it
  waits; the report gives the last ones under `### Stack`.
- **Stack walk**: how the walk of the first stack ended. `finished`: down
  to the thread's start, or as far as the system's own walk went (on
  Linux, a frame in no module is not looked for there). `stopped early`: on purpose,
  with the reason (the frame limit, a frame base or a frame outside the
  stack, a stack that did not move, a frame in no module, which has no
  unwind table to go on from, no return address, not unwound past the
  caller), so frames below it may be missing. `cut short`: the crash handler stopped while
  writing the stack (it crashed in turn, or the process was ended), so the
  frames shown, if any, are only its first ones. No row: a viewer that did not say,
  or a stack written without it (the Linux freeze sampler).
- **GPU device lost**: the renderer's device-lost callback fired (driver
  reset, GPU removed).
- **Risk factors** (GPU loss or stall only): what was stacked up, from
  what the report already has: the heavy effects first (contact shadows,
  GTAO, SSR…), video-memory headroom of 10 % or less, an overlay hook, a
  region change in the last 60 s, then the preset, driver and session
  length. The driver is the Vulkan driver's version, else the version
  Windows lists for it (Intel's Vulkan driver gives none), and is left out
  when neither is known. A list, not a diagnosis: no rating comes with it, since the order
  is a guess at weight and no crash statistics back it yet.
- **GPU work at the loss**: the frame last submitted to the card and the
  last one it finished, each with its age at the loss, and what that says:
  a hang (the last frame not finished 0.5 s or more after its submission:
  the driver reset the card while it ran, and a real hang on an RTX 5070 Ti
  was declared 1.1 s after; or the card finishing nothing for 0.5 s or
  more while an earlier frame waited, however fresh the last submission,
  in words of its own that name no frame), a fault the driver found in a
  frame's work (the loss within 0.1 s of the submission and the card not
  having gone 0.1 s without finishing anything while a frame waited, or
  after the frame ended), or undecided between the two. Frame numbers and ages only. It describes the loss that began
  the end of the session: the first of the last losses less than five
  minutes apart, not a recovery's new device lost after it.
- **GPU work at the later losses**: when the viewer recovered (or tried
  to) and the card was lost again, each later loss in the same words,
  numbered (`loss 2: …`). "nothing submitted yet (lost while starting)"
  there is a recovery whose new device was lost before its first frame.
- **Open files at the loss** (Linux): how many files the viewer had open
  when the card was lost, against its open-file limit, and what held them
  (`812 of 1024 (sockets 690, sync files 3, files 119)`). At the limit,
  Mesa reports the descriptor it could not get as "out of memory" and the
  card is lost, so the row tells that apart from video memory that ran out
  (#2970). Counts only, never a file name.
- **Driver fault report**: what the graphics driver itself said about the
  first loss of the session (Vulkan's `VK_EXT_device_fault`, on drivers
  that offer it, NVIDIA's and Mesa's RADV among them). The viewer asks for it
  when the card is opened, which costs nothing until a loss, and reads it
  once after the loss, on a thread of its own. The row gives how many
  faulting addresses the driver gave and of which kinds (`read-invalid`,
  `write-invalid`, `execute-invalid`, `instruction pointer`) and how many
  vendor records, or why there is nothing (not offered by the driver, not
  asked for, nothing to read it with because its fence could not be made
  when the card was opened, the loss simulated, the driver's query failed,
  or not saved at the loss when the viewer could not write it then). Fixed words and counts only:
  the addresses themselves and the driver's texts go to
  `gpu-device-fault-private.txt` in the session's crash folder, on the PC,
  never into the report. Shown when the card was lost, the report itself
  keeping that the loss happened.
- **GPU pass at the first loss**: only when the viewer was asked to record its
  passes at that loss: it asks by itself after a GPU loss (one that Vulkan
  confirmed), for the rest of that session, however long, and in those started
  within seven days of the loss, until a loss recorded that way has named its
  pass, or a second one has not, unless the PC is short of memory; or with
  `AURORA_GPU_MARKERS=1`; never with `=0`. A loss that Vulkan did not confirm,
  while it recorded by itself, ends that too, until the viewer is closed and
  for the next starts. Off otherwise, as the markers cost
  a little every frame. The render pass the card stopped in at the first loss
  of the session, as for the driver's report (the GPU work row's loss can be a
  later one, after a recovery). It is
  inferred from the markers: the first pass of the frame not finished, though
  later passes can overlap it on the card. It is named from a fixed list (`the
  ray-traced passes [ray-traced]`), or reads `after the frame's last pass, or
  at the next frame's start` when the frame had ended (work outside the
  frame's passes, or the next frame lost before its first marker: the markers
  cannot tell which), or says why there is none (the driver does not offer the
  markers, the loss simulated or not confirmed by Vulkan, no pass finished,
  values no frame sent). Shown when the card was lost.
- **GPU pass at a later loss**: the same for a loss after the session's first,
  on the device the recovery opened: `loss 2: the ray-traced passes
  [ray-traced]`. A first loss that Vulkan confirmed, on a device not recording
  by itself, turns the recording on, and the loss recorded that way turns it
  off again (one that named no pass leaves it on for one more), so a report
  with this row and not the one above comes from a viewer that was not
  recording at its first loss; with neither, it was not recording at all, or
  never lost its card again. Of several later losses it is the first whose
  markers say where the card stopped (a loss soon after it runs with the safe
  graphics), else the newest whose device was asked for the markers: a loss of
  one that was not takes no other's place. The number counts every loss since
  the viewer started; the GPU work row's counts only losses less than five
  minutes apart.
- **GPU pass in another session**: the pass of a loss that had no report of
  its own, as the viewer recovered from it and was then closed normally: `3
  days before this report, Aurora 0.9.16, NVIDIA GeForce RTX 4080 (…), loss 2:
  the ray-traced passes [ray-traced]`, with the viewer and the card of that
  session, which can be others than this report's (`more than one card
  or driver` where the session opened several: a recovery can open another card
  than the one lost). With two such losses in one session the time is the later
  one's, and the first, if an hour or more before it, says how much earlier it
  was (`loss 1 (28 h earlier)`). The row is in every report of the seven days
  after that loss, whatever ended the session of the report: that loss, and not
  this crash, is what it speaks of. The crash triage does not group by it. Kept
  in the crash folder (`gpu-pass-kept`: times, the viewer, the card and
  numbers), the newest one alone. Where it cannot be read or kept (a file
  another program holds, a full disk), the session's folder stays, without the
  driver's addresses and texts, until a later start can read it and keeps it or
  finds a newer one kept, at the latest until the first start more than seven
  days after the loss.
- **Photo**, **Photo cost** and **Photo video memory (MB)**: the photo under
  way (or waiting for the paused 3D drawing) when the card was lost or the
  session ended, or one that ended less than 2 minutes before. What it was for (to disk, freeze frame, inventory, profile,
  e-mail, outfit picture or portrait, 360 snapshot), the picture's size and how
  many times that size it is drawn at, the part or face the card had in hand of
  how many, and since when, or how it ended and how long before. Then the
  pixels drawn at once (guard bands included), how many times taller the photo
  is than the view's image of it (the contact shadows take as many times more
  samples a pixel), the GPU time estimated for that part and the time the parts
  are planned within, the time the card took for the last one measured, and
  what costs most (contact shadows, ray tracing, anti-aliasing and its samples,
  exact blending, the photo quality). Then the video memory free before the
  photo and what the part was expected to take. A last part that never came
  back has no measured time. Each part is noted before its frame is asked, so a
  frozen render thread keeps it. When the session ended on a loss, the rows
  are the photo's at the loss that began the last run of losses, and **Photo
  after that loss** is the last one since; when it ended otherwise, after a
  recovery too, they are the last photo's. **Photo preview** and **Photo preview after that loss**
  say the same, each in one row, of the photo window's preview or the outfit
  portrait's. Numbers and fixed words only: never a file name or a place.
- **GPU recoveries**: the graphics card resets the viewer recovered from
  during the session (Preferences › Graphics, on by default), how many, and for the first
  five when in the session, how long the recovery took and whether it came
  back with the safe graphics. Only shown when the session ended badly later.
- **Renderer restarts that failed**: the starts of a new renderer that
  failed, after a graphics card reset or when the viewer reopens without
  the VR runtime: how many, how many of them gave up (the viewer then
  closes), and for the first five when in the session, why, and how it
  went on: the renderer was started again, the viewer gave up, or the
  session ended in the wait before the next start
  (`2 (1 gave up): at 310 s, the new device was lost while the renderer
  started, started again; at 312 s, the renderer's start panicked on the
  new device, gave up`). The reasons are fixed words: the new device was
  lost while the renderer started, its start panicked, no new window, no
  card opened, the card refused the device, the surface was refused, video
  memory full, a card lacking a feature. The row is there only when a
  start failed: a recovery whose first start worked has the "GPU
  recoveries" row alone. The error's own text stays on your PC.
- **Overlay hooks**: the overlay or capture programs that injected their
  hook into the viewer during the session (Discord, Steam, RivaTuner, OBS
  game capture), named from the viewer's fixed list only (Windows).
- **Overlay hooks at GPU loss**: the known hooks loaded when the first GPU
  loss of the session happened, recovered from or not, or `none loaded`
  (Windows).
- **Vulkan layers installed**: the `VK_LAYER_*` names the Vulkan loader
  lists, noted at the very start, so a crash while Vulkan starts has them
  too. A listed layer was not necessarily enabled. **Vulkan layers eligible
  (known ones)**: those of the viewer's known list that no variable or
  loader filter turned off, which still does not prove they ran.
- **GPU errors**: the errors wgpu reported, first of each in the order they
  came, with their count, ten at most: `out-of-memory`, with the call when
  the log names it (`out-of-memory in Device::create_bind_group (x2)`), or
  the wgpu operation that failed (`Queue::write_buffer (x155)`). A command
  buffer refused at `CommandEncoder::finish` or `Queue::submit` also names
  the kind of object it could not use (`Queue::submit: invalid Texture
  (x7838)`, or `destroyed Buffer`), never its label. On a GPU loss with
  none, the row says so. Their messages stay local: in the log,
  and up to 50 distinct ones with their labels, counts and age in
  `gpu-errors-private.txt`.
- **OS GPU reset records** (GPU loss or stall, or when the OS recorded
  something): what the operating system noted of a GPU reset from two
  minutes before to five minutes after the session's end (on Linux, up to
  the next boot's start when the system restarted, the current boot's when
  the list of boots cannot be read). Linux: the kernel lines of a GPU
  driver (`journalctl`, or `dmesg` when the journal gives no kernel line
  and the system has not restarted since), published as fixed labels
  (`amdgpu timeout`, `DRM reset`). Windows: Display 4101 and
  LiveKernelEvent 141 / 117 / 1a8, with their times. The row also says
  whether the query worked: collected, partial (one event channel
  unavailable), incomplete (a cap reached) or not collected and why. The
  kernel lines, event text, TDR / HAGS / MPO registry values and WATCHDOG
  dump names stay local; the registry values and dumps are read when the
  report is built and may have changed since the crash. The queries share
  one two-second budget.
- **XR runtime**: the VR runtime of the session, as a fixed name (SteamVR,
  Meta, Virtual Desktop, Monado, Windows Mixed Reality or other), and
  whether it created the Vulkan device. Only shown when one was loaded.
- **OpenXR layers kept out** (Windows): the OpenXR layers of other programs
  kept out of that session, by the viewer or by a variable the user set,
  from the viewer's own fixed list (OpenKneeboard's). It does not say that
  they are installed. Only shown beside the XR runtime.
- **Last state**: screen, frame rate, frame time, window size, graphics
  preset, memory (the viewer's working set, and what it has committed,
  resident or paged out; of that, on Windows, what its own allocator has
  committed, the blocks over 16 MB it takes from the system included: the
  rest comes from outside that allocator, such as the
  graphics driver, the libraries, thread stacks and mapped files, and the
  report doesn't say how much each has),
  the memory requests the system refused, up to that last state (how many,
  how many of them were given after the viewer waited and asked again, and
  the longest wait in ms; `0/0/0`: none by then, a later one can be missing.
  A report without the row comes from a viewer from before the wait, or from
  one that ended before its first state was written. A request given after a
  wait would not always have ended the viewer: some callers go on without the
  memory, an image import for example),
  the mesh assets in memory (how many, their MB, and the MB of those nothing
  uses any more; "not counted yet" when the session ended before the first
  count of them was finished. They are counted in passes, 2 seconds and 2
  more for every 2,048 meshes, and the number can be up to two passes old: 8
  seconds with 2,000 meshes, a minute with 28,000. Just after a teleport it
  can still be the last region's), the PC's memory (available /
  total, and on Windows the commit charge of all programs against its limit,
  RAM and page file: at the limit every allocation fails, so an out of
  memory with a viewer far below it means another program filled the PC), video
  memory used / budget (on an integrated graphics card also each memory
  apart, with its own budget, as the driver last gave them, at the loss
  itself when the card is lost: the memory set aside for it, the memory it
  shares with the PC, and any memory left out of the sum. AMD's drivers have
  one of those. Usually on Windows it is 256 MB of the card's memory that the
  processor writes to directly, where the viewer's uploads go first. Where
  AMD's driver gives none set aside, the shared row holds that memory too,
  two thirds of the whole, and the one left out is the last third. The
  memory set aside being full is no fault by itself, textures then go to the
  shared one. The sum was noted up to 2 seconds before, with the lowest
  budget of the last minute, so the first two can add up to another figure),
  the tightest video memory
  headroom of the last 60 seconds (the driver's budget less what it
  counted for the viewer, in MB, negative while the viewer was past its
  budget: a card shared with another program, where the driver moves
  memory out and the frames slow down together), texture memory pressure,
  objects, avatars, regions, as noted every 2 seconds, and the swapchain
  recreations of the last 10 seconds (window resizes among them), frozen
  when the graphics card is lost. When images of the viewer's window timed
  out, how many in the last 10 seconds and since the start (no row otherwise):
  either the driver gave the window no image to draw to for a second, or the
  card had not finished an earlier frame within a second. That frame was not
  shown. A viewer stuck this way runs at a frame a second or less. The report
  does not tell the two apart by itself: a **Last GPU frame time** near a
  second or above points to the card, but a low one settles nothing, since it
  is that of the last frame the card finished. After a loss, read **GPU work
  at the loss** too. A hidden window can do it as well, so read it with the
  window state. It also tells the cause of a GPU loss
  apart from another: the graphics switches on (shadows level, contact
  shadows, ambient occlusion, SSR, anti-aliasing, bloom, indirect light,
  probes, render scale, draw distance, VR, and photo when one was drawn in
  the last 10 seconds), every option of Preferences › Graphics (a switch's
  word when it is on, a level or an amount as its word and a number, a
  fraction in hundredths, an option only while the page lets it be chosen,
  under its switch and not greyed by another setting:
  `shadows4,shadow-soft50,…`; with the weather's quality the page's
  preset levels set; no saved profile names, parcel or place names, or
  card names), whether the GPU or the CPU sorted what to draw, the window
  state (focused, background, minimized, occluded), the latest GPU frame time,
  the longest one of the last 10 seconds with the pass that took most of it
  and its ambient occlusion and contact shadows,
  the texture uploads (count, MB), the seconds since the login began, in
  the world and since the region changed, what was still loading, how the
  loss was seen (the
  reason wgpu gave, the class of its message, the first place that saw it),
  how long the GPU held the render thread past 2 seconds (no row otherwise:
  a reset that comes sooner shows in **GPU work at the loss**), the other Aurora viewers on the card (from the viewer registry, not in demo),
  and the card's memory in use by all programs and by the others (Windows), and the web page plugins running (how many,
  and the seconds since the newest and the oldest started; 0 with none): each runs a Chromium of its own, whose GPU work
  a loss can follow. Fixed words and numbers only.
- **State at the GPU loss**: when the session ended on a GPU loss, the
  rows of the Last state that had another value at the loss that began the
  last run of losses (none in the 5 minutes before it, as the recovery counts
  them), the frame rate, memory and counts included.
  A recovery notes its new renderer, and after a second loss its safe
  graphics, so the Last state then reads the recovery's preset and
  effects, not the user's; without a recovery the section holds what the
  Last state, noted every 5 seconds, had not caught up with (the loss
  fields). The Risk factors come from this state.
- **Recent warnings and errors**: the last 20, as
  `-<seconds before the end> s | level | Rust module | kind`, repeats folded
  (`(x3)`); the messages themselves stay in the local log.

### Crash symbols

Each Windows release carries `Aurora-Viewer-vX.Y.Z-windows-x64-symbols.zip`:
the Breakpad symbol file of the exe, made by `dump_syms` from the release
build's PDB (line tables only) and stored as
`aurora_viewer.pdb/<debug id>/aurora_viewer.sym`. The debug id is the
`id=` of the `aurora_viewer` line in a report's modules: the file of the
version that crashed turns each `aurora_viewer+0xoffset` into a function
and a source line. A pull request that changes the Release workflow keeps
the file of its dry run as the run's artifact. The PDB itself is not
published. To resolve a stack by hand, unzip the file and look up, for
`offset - 1` (a return address follows its call), the `FUNC` record that
contains it and the line record under it; or use the triage script below.

### Crash triage

The Crash triage workflow (`.github/workflows/crash-triage.yml`) runs on
every new issue whose body carries the `<!-- aurora-crash v1 -->` marker.
`scripts/crash-triage.ps1` reads the issue through the API and validates
each value again (anyone can write an issue). For a released version whose
symbol file has the report's debug id, it resolves the viewer's frames,
inlined functions included, to functions and source lines. It then:

- appends a "Symbolized stack" section between
  `<!-- crash-triage:start -->` and `<!-- crash-triage:end -->` (a new run
  replaces it), ending with the crash's signature;
- computes the signature from the crash kind (panic, freeze, GPU stall, or
  the exception code) and the first three meaningful frames by name (for a
  freeze, those of the main thread), without generic arguments
  or closure numbers. The panic and exception machinery, the crash handler,
  the process start and the system modules are skipped, so the same crash
  keeps its signature across versions and offsets. Without symbols
  (development build, release older than the symbols), the signature is the
  build's debug id and its first offsets. A stack with no frame of the
  viewer at all (a thread of another program's DLL loaded in the process)
  is signed by that module's first three offsets and its debug or code ID.
  This groups the same DLL crashing at the same place across viewer builds.
  If both IDs are missing, the report needs manual duplicate triage. So
  does a stack whose "Stack walk" row is not `finished` (cut short or
  stopped early) and that leaves fewer than three frames to sign: its
  signature would rest on part of a stack only, and a duplicate found by it
  could be another crash. One with three frames or more is signed as
  usual, since the frames below the first three are not read; a report
  without the row is signed as before;
- when an open issue already has the same signature, comments there with
  the new occurrence (version, system, GPU) and closes the new issue as its
  duplicate; otherwise renames the issue `Crash: <kind> in <function>` and
  sets the Bug type;
- adds the `crash-triaged` label to the issue it signed.

A GPU loss (`GPU device lost`, `GPU device lost at startup`) or an
`Unexpected shutdown` is signed differently, since its stack shows the
driver or the last state seen, not the cause. Its signature is the card
family from the GPU row (`NVIDIA RTX 30`, `AMD RX 9000`, `AMD integrated`,
`Intel Arc`, `Apple M2`, with ` laptop` for a laptop chip) and the system
(Windows, macOS, Linux). A GPU loss adds the work the card had in hand
(`hang`, `fault`, `at startup`, from the "GPU work at the loss" row) and,
when the "GPU pass at the first loss" row names one, or else the "GPU pass
at a later loss" row (a loss after a recovery, `loss 2: ` before the same
text), the render pass the card stopped in (`pass ray-traced`, or `between
frames`). The viewer writes such a row only when it was asked to record its
passes: a report without one, or whose rows say why there is no pass, stays
in the group without a pass, and a loss at startup never has one. After a
recovery the pass and the work can be those of two different losses. An
unexpected shutdown adds how
it ended (system restarted, out-of-memory kill, viewer and watcher stopped
together, ended from outside, or the exit code) and the window (never shown,
not answering, answering). A `Freeze` or a `GPU not responding` whose "End
of session" row names the out-of-memory killer (Linux) is grouped the same
way, as an unexpected shutdown by an out-of-memory kill: its stack is where
the viewer waited while the system ran out of memory. The version, the
driver and the model inside the family stay out, so the reports of one group
land on one issue, renamed for example
`Crash: GPU device lost, NVIDIA RTX 30, hang (Windows)`. The comment of each
duplicate on it also gives its risk factors (the settings that were on), so
what tells the reports of a group apart stays visible.

The signature lives in a hidden comment, the last line of the triage
section. An open issue is a reference only when it carries the
`crash-triaged` label (the workflow or a maintainer sets it; a reporter
cannot) and that line of its own triage section has the same signature: a
`crash-signature` comment written anywhere else in a body is not read. An
issue signed before the label existed becomes a reference again once
"Run workflow" triages it again. A
closed issue is not a reference: a crash that comes back after its fix
opens a new issue. "Run workflow" with an issue number triages it again,
for example once the symbols of its version are published. Runs take
turns, one at a time: a report is never closed against a reference
that another run is triaging again. Start "Run workflow" from `main`:
a run from a branch whose workflow has no `crash-triage` concurrency
group does not wait its turn. Locally, on a
crash session's `public-report.md` and an unzipped symbol file:
`./scripts/crash-triage.ps1 -ReportFile <public-report.md> -SymbolFile <aurora_viewer.sym>`
prints the section, title and signature without writing to GitHub.
`scripts/test-crash-triage.ps1` holds the fixture tests; the workflow runs
them on the pull requests that change the triage or the viewer's list of GPU
passes (`gpu_diagnostics/model.rs`).

The issue templates are in `.github/ISSUE_TEMPLATE/`; they set the issue
type (Bug or Feature); the area labels (`chat`, `ui`, `avatar`…) are added
during triage. The disabled form below
still sends the former `bug` and `alpha` labels (`bug_report/github.rs`):
switch it to the Bug type when it is brought back.

## The built-in form (disabled)

Until 2026-10-15 these buttons opened a report form inside the viewer. It is
disabled for now; its code stays in the tree, out of the build, to be
brought back later: uncomment every line marked "Bug report form (disabled,
see main.rs)" (`main.rs` lists its files). The rest of this page describes
that form, as it works once enabled, and its GitHub setup.
`AURORA_DEMO_BUG_REPORT` has no effect while it is disabled.

The shared form can be reached from the top bar, Help and the login screen.
"Send from Aurora" is the first choice and the default mode of new reports.
The sending options are independent of the report template.
The browser mode is available without any application setup; both modes
require the tester to have a GitHub account. Without an account, a local
copy remains possible.

After a crash, the standalone window offers "Send a crash report". This
button opens the same form with a title and the data kept from the stopped
session. The tester states what they were doing, chooses the information to
publish, then authorises the sending. The language, the version and the log
come from the session that crashed, even when the window is recovered at the
next launch. The public diagnostics are unticked at first; the full traces
stay in the local `private-do-not-upload` folder of the saved copy.
An image can be attached from a file. As the viewer's GitHub authorisation
is kept in memory only, sending directly from the crash window requires a
new authorisation from the tester.

### Setting up direct sending

Create a **GitHub App**, in the developer settings of the Aurora-Viewer
organisation, then:

- turn on **Enable Device Flow**, keep the expiry of the authorisations;
- leave the callback and setup URLs empty and disable the webhook;
- repository permissions: **Issues — Read and write**, read-only metadata,
  no other permission;
- public application (**Any account**) for the testers; install it on the
  organisation with only the Aurora-Viewer repository selected;
- copy the **public Client ID** into `bug_report/github.rs::CLIENT_ID`.
  The numeric App ID is not suitable. No Client secret and no private key
  may be added to the viewer.

[Creating a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app)
and [Device Flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app#using-the-device-flow-to-generate-a-user-access-token).

The tester clicks Connect to GitHub, copies the code and authorises it
themselves on GitHub in their browser. The viewer never asks for their
password. The authorisation stays in memory for this session, eight hours at
most; it is written neither to the settings nor to the logs. An
authorisation does not trigger the sending: the tester then clicks Send
public report. Cancellation, refusal, expiry and a slow-down requested by
GitHub are handled. The creation of an issue is never retried automatically
after a lost response, to avoid duplicates.

### Data and files

The form has two steps: prepare the report, then choose how to send it.
The window offers three tabs: Description, Image and Data. It is larger
to leave room for the input fields; its dimensions stay limited to the
space available on the screen.
The four fields of Description stay visible together without scrolling the
form at the normal size. Long texts scroll in their own input area. In
Image, the controls are on the left and the preview on the right.
The tabs stay visible while scrolling. The Data tab lets the tester read
and untick each piece of automatic information. The labels and the
diagnostics follow the interface language each time they are displayed. The
typed text is kept as it is. The headings and technical values of the
exported file stay in English for the tools that read the reports. The copy
and save actions are in "More actions".
A new report starts on Description. Closing the window keeps in memory the
text, the tab, the scroll position, the checkboxes, the image and the
sending mode, including the GitHub authorisation in progress, until the end
of the viewer session.
A sending error also keeps the draft. After the issue has been published,
the link of the report and its folder stay available;
reopening the window or choosing "New report" then prepares a fresh form.
The browser does not confirm the publication to the viewer: the tester
clicks "I have published the report" after sending on GitHub to clear the
draft. Opening GitHub or saving a local copy does not clear it.
The location, the avatar name and the diagnostics are unticked at first. No SL login
state and no full settings are serialised. The public diagnostics keep only
the recognised warning / error categories: simply removing the URLs or
UUIDs would not be enough to remove the names and the free texts coming
from the network.

Screenshots are limited to the world, with or without the interface; the
login screen cannot be captured with this button. The chosen files are
limited to 16 MiB, decoded with dimension/memory limits and re-encoded as a
PNG of at most 1920 pixels a side. Metadata, path and name of the original
file are never attached. A screenshot can still contain visible names and
chat: the tester must review it.
After a first screenshot, changing "Include interface in screenshot"
takes the screenshot again automatically, without re-ticking its inclusion
if the tester had excluded it.
This option never replaces an image imported from a file.

Each save creates a folder under `data/bug-reports/`, next to `data/logs/`.
The `public` subfolder contains the chosen text and, if included,
`screenshot.png`. The `private-do-not-upload` folder contains the private
local diagnostics and must never be attached to a public issue. Nothing
leaves the PC besides the text of the issue: GitHub's API takes no
attachment, so in both modes the viewer opens the `public` folder and the
tester drags `screenshot.png` into the issue themselves. Aurora runs no
server of its own for the reports.

### Validation

`AURORA_DEMO_BUG_REPORT=1` with demo mode opens a sample report. Both
sending modes stay local, without GitHub authorisation and without opening
the browser. The `details`, `image`, `image-ui` and `direct` modes show
respectively the information with the location unticked, a screenshot of
the scene, a screenshot with the interface and the direct sending choice.
The form opens after the scene has loaded (frame 550).
`refresh` takes a screenshot without the interface then enables the option
at frame 700 and disables it at frame 900. `language` switches the already
open window to English at frame 700, then to French at frame 900, without
changing the saved preferences. To test the language manually in
Preferences, launch without the `--language` argument, which would force
the language of the process.
Test the unticked fields, the copy, the export, an image with removal then
re-adding, a screenshot with and without the interface, the resizing and
both languages. Change the text, choose Image or Data, close then reopen
from Report a bug: check that the text, the checkboxes, the image and the
tab are kept. Also test the entry from the login screen and the Help menu.

The real authorisation and the publication of a test report on GitHub are
validated by the human, with their account. Also check the cancellation and
the refusal of the authorisation. The automated tests open no real issue.
