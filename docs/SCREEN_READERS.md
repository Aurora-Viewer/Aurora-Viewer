# Screen readers

Blind and low-vision residents use a screen reader to read and operate
applications: NVDA or Narrator on Windows, VoiceOver on macOS, Orca on
Linux. Aurora builds an AccessKit accessibility tree through egui and
hands it to the system through `egui-winit`'s AccessKit adapter on the
main window, the splash window and the crash window.

Without a screen reader attached, AccessKit stays idle: the tree is only
built and sent once a screen reader asks for it.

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

Demo mode is enough for most of the list (`AURORA_DEMO=1`). Logging in,
nearby chat, an IM and a notification on the grid still need a human
session.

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

With `AURORA_PROFILE=1`, compare a busy window (inventory, chat) with and
without a screen reader attached. Without one, the frame cost must stay
unchanged: AccessKit must not build or send a tree until asked.

## Follow-up

A later task improves labels, roles and focus order where this table
shows gaps. Keep notes short and factual in the cells above; longer
findings go in the related GitHub issue.
