# Command line

Arguments of `aurora-viewer`. The `AURORA_*` variables for tests and the demo
are in [the test options](TESTING.md).

| Argument | Effect |
|---|---|
| `--title <text>` | Names the window "Aurora Viewer <version> - <text> (Dev)" and its log file |
| `--fps-limit <fps>` | Caps this instance at 1–500 fps without changing saved preferences |
| `--vr-mode=first-person\|avatar\|flycam` | Starting camera mode when used with `--vr` |
| `--vr` | Enters VR once the world shows, with a headset connected (Windows and Linux) |
| `--language <code>` | Forces the language of this instance (`en`, `fr`, `ja`, or another language added to the catalogues), without changing the saved choice |
| `--grid <name>` | Selects the login grid: `agni`, `aditi`, a saved grid name/nickname or a login URI (`--loginuri <uri>` too) |
| `--login <first> <last>` | Logs in with this account as soon as the login screen opens, with the password remembered for it (never a password on the command line) |
| `--packaged` | A package manager installs Aurora's updates, as `AURORA_PACKAGED=1` (`docs/LINUX.md`, *Updates*); the link entry Aurora registers passes it, before the link |
| `<slurl>`, `--url <slurl>` | Starts at this place, or hands it to the viewer already running; must come last |
| `-h`, `--help` | Shows the help |
| `-V`, `--version` | Prints the built version then exits, with no window, log or network |
| `--uninstall` | Removes what Aurora registered on this computer, prints it and the folders left, then exits, with no window |
| `--safe` | Starts on the safe graphics (the Potato level); your graphics settings are kept aside and the login screen offers them back |

- `--title`: adds a custom title and names the log file
  `aurora-<text>.log` (`aurora-demo-<text>.log` in demo mode).
  After login, the main window shows the build profile next to the version,
  then the custom title and the authenticated account. Returning to the login
  screen removes the account name.
- `--fps-limit`: applies an extra limit to this process, including captures
  and online sessions; a lower user preference remains effective.
- `--safe`: for graphics that leave the window black or close the viewer at
  every start, which reinstalling does not reset (the settings stay in the
  profile folder). On Windows, open the Start menu's Run (Win+R) and type the
  path of `aurora-viewer.exe` followed by ` --safe`. The Second Life viewer,
  Firestorm and Alchemy list a `--safe` argument too, which no longer does
  anything there.
- `--vr`: what the VR button's "Restart in VR" passes when the headset was
  connected after the viewer started (VR is set up at startup).
- `--language`: also accepts `--language=fr`. An unavailable language falls
  back to English; the argument is meant for demos and screenshots.
- `<slurl>`: `secondlife://Region/x/y/z`, `hop://grid:port/Region/x/y/z`,
  `x-grid-location-info://grid:port/region/Region/x/y/z`, a `maps.secondlife.com` link or a
  `secondlife:///app/…` command (`-url` as the system's link handler passes
  it). Nothing after it is read, so a link from a web page cannot add other
  options. Before login the place is the start location of the next login
  (the saved choice stays); in the world it opens the place's details; a
  command runs once in the world. When a viewer already runs, the link goes
  to it and the new process stops. On Windows, the last focused matching
  window receives it: a browser launch without `--title` reaches any online
  Aurora window, including a titled test window; an explicit `--title` or
  offline demo stays isolated. Linux matches the demo mode and `--title`.
  Preferences › Language and updates › "Open SLURL and Hypergrid links in
  Aurora" registers all three schemes for the current user (the registry on
  Windows, a desktop entry and `mimeapps.list` on Linux, see
  [docs/LINUX.md](LINUX.md#second-life-links)). Manage saved grids from
  the login grid menu or Preferences › Network and cache › Manage grids.
- `--uninstall`: what Preferences › Language and updates › "Remove Aurora
  from this computer" does, without its confirmation (see
  [Removing Aurora](FIRST_STEPS.md#removing-aurora)); it prints each part with its result,
  then the folders to delete and those of yours it saves files in, and exits
  with code 1 when a part could not be removed. On Windows, run it as `aurora-viewer.exe --uninstall | more` so
  the terminal waits for its text. With `AURORA_DEMO=1` it is a dry run that
  removes nothing.
- `--login`: the account follows the usual "remember" choices; a single
  user name is written `<name> Resident`. `--grid` alone selects the grid of
  a new account's form. Aurora takes no password on the command line, where
  the process list, the shell history and launcher logs would show it: it
  logs in with the password remembered for the account on that grid, and
  without one it stops on the account, waiting for the password to be typed.
  A third value after the name (the Firestorm form) is ignored with a
  warning.
