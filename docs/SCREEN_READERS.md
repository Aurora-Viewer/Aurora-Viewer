# Screen readers

Blind and low-vision residents use a screen reader to read and operate
applications: NVDA or Narrator on Windows, VoiceOver on macOS, Orca on
Linux. Aurora builds an AccessKit accessibility tree through egui and
hands it to the system through `egui-winit`'s AccessKit adapter on the
main window, the splash window and the crash window. On macOS the splash
uses a native window and discards the card's platform output, so
VoiceOver does not receive that AccessKit tree there.

## When the tree is built

Preferences › Accessibility › Screen reader covers the main window only.
Splash and crash windows do not follow this setting: they enable as soon
as they are asked (short-lived windows with their own egui contexts),
except the macOS splash, which has no AccessKit path.

| Setting | Behaviour |
|---|---|
| **Automatic** (default) | Remember the first AccessKit activation request, then build the tree only while a screen reader is running |
| **Always** | Keep the tree on |
| **Never** | Do not build the tree |

On Windows and macOS, other programs can ask for the tree and the
platform may never say it left. Automatic therefore does not enable at
the first request alone: only after a request, and only while the
setting is Automatic, the viewer checks about every two seconds whether
a reader is present, enables while it is, and disables when it goes
away. Always and Never do not run that check, and there is no check
before any request.

How long after a reader appears before the tree turns on:

- **Windows:** up to about four seconds. The SPI / Narrator check runs on
  a background thread every two seconds, and the main thread applies the
  result on its own two-second interval. If a reader appears just after a
  background check, both intervals can stack.
- **macOS:** up to about two seconds (`NSWorkspace` `isVoiceOverEnabled`
  on the main thread, polled at that interval).
- **Linux:** follows activate / deactivate events; there is no timed poll.

- **Windows detection:** `SystemParametersInfo` `SPI_GETSCREENREADER`,
  plus a check for a running `Narrator.exe` process in this Windows
  session only (Microsoft notes that Narrator does not set that flag).
  Both run on a background thread so the main thread is not blocked.
- **macOS detection:** `NSWorkspace` `isVoiceOverEnabled` (on the main
  thread, throttled to the poll interval).
- **Linux:** the platform already sends deactivate when the reader
  leaves; Automatic follows those activate / deactivate events.

The log records one line when the tree turns on (`AccessKit tree on`)
and one when it turns off (`AccessKit tree off`).

## Known limits

- Windows popped out of the viewer (`outside.rs`) have no AccessKit
  adapter: they share the main egui context but do not call
  `init_accesskit`, so a screen reader does not get a dedicated tree for
  those native windows.
- The macOS splash (`splash/mac.rs`) draws into a Core Animation layer of
  a native window and discards the card's AccessKit platform output:
  VoiceOver does not get the tree described for the splash on Windows
  and Linux.

## Checklist

Walk each screen below with the screen reader of the platform. Note what
is read, what is missing, and what cannot be operated (focus, activate,
type, change a slider or switch).

| Screen | What to check |
|---|---|
| Login | Account list or name/password fields, Connect, grids, news, Quit |
| Top menus | File, World, Tools, Help and their items |
| Preferences | Search, a switch, a slider, a choice, Reset |
| Nearby chat | History, input field, Send |
| Instant message | Open an IM, history, input field, Send |
| Notification | A toast or card appears and can be activated or dismissed |
| Inventory | Folders, items, context actions |
| Build | Inspector tabs and a few property controls |
| Modal dialog | Confirm / Cancel (or equivalent) |

Demo mode (`AURORA_DEMO=1`) covers most of the list once you are in the
world. For the Login row, keep `AURORA_DEMO=1` and add
`AURORA_DEMO_LOGIN=cards` or `AURORA_DEMO_LOGIN=empty` with it: the login
scenario is read only inside the demo branch, and plain `AURORA_DEMO=1`
alone opens the demo world and skips the login screen. Nearby chat, an
IM and a notification on the grid still need a human session.

## Results

Platform verification is pending. Fill a cell once that screen reader has
been checked on a build that includes the AccessKit adapter. Use:

- **ok** when the screen is readable and operable
- **partial** when some controls are missing or awkward
- **fail** when the screen is unusable
- **pending** when it has not been checked yet

| Screen | NVDA (Windows) | Narrator (Windows) | VoiceOver (macOS) | Orca (Linux) |
|---|---|---|---|---|
| Login | pending | pending | pending | pending |
| Top menus | pending | pending | pending | pending |
| Preferences | pending | pending | pending | pending |
| Nearby chat | pending | pending | pending | pending |
| Instant message | pending | pending | pending | pending |
| Notification | pending | pending | pending | pending |
| Inventory | pending | pending | pending | pending |
| Build | pending | pending | pending | pending |
| Modal dialog | pending | pending | pending | pending |

## Performance

With `AURORA_PROFILE=1`, compare a busy window (inventory, chat) in three
runs: no assistive tool attached, a screen reader attached, and an
inspection tool attached with no screen reader running (for example
Accessibility Insights or Accerciser).

For the inspection-tool run under Automatic, outcomes differ by platform:

- **Windows and macOS:** Automatic builds no tree without a detected
  reader, so the tool's activation request alone does not turn the tree
  on. Expect no `AccessKit tree on` line and an unchanged frame cost
  against the no-tool baseline.
- **Linux:** Automatic builds the tree on the activation request alone.
  If Accerciser triggers that request, expect the tree and its frame
  cost; that is not a failure.

Under Never, the frame cost must stay unchanged against the no-tool
baseline on every platform: AccessKit must not keep a tree built when
the setting forbids it.

## Follow-up

A later task improves labels, roles and focus order where this table
shows gaps. Keep notes short and factual in the cells above; longer
findings go in the related GitHub issue.
