# First steps

Download Aurora from [the website](https://auroraviewer.com/download/). The
only official downloads are there and in this repository's
[releases](https://github.com/Aurora-Viewer/Aurora-Viewer/releases).

| System | What you need |
|---|---|
| Windows 10 / 11 | a graphics card with Vulkan support |
| Linux (x86-64) | [Installing on Linux](LINUX.md) |
| macOS on Apple Silicon (experimental) | [Installing on macOS](MACOS.md) |

> **Status:** early development (0.x). Usable for exploring, chatting and
> testing; [what is not there yet](FEATURES.md#not-there-yet).

**No account yet, or just curious?** The offline demo simulates a server on your
own computer, with no connection and no account:

- **Windows**: in the folder of the viewer, open PowerShell (Shift + right-click,
  then **Open PowerShell window here** or **Open in Terminal**) and run
  `$env:AURORA_DEMO = "1"; .\aurora-viewer.exe`
- **Linux**: `AURORA_DEMO=1 ./aurora-viewer`, in the folder of the viewer.
- **macOS**: `AURORA_DEMO=1 "/Applications/Aurora Viewer.app/Contents/MacOS/aurora-viewer"`,
  in the Terminal.

The next start without that variable is the ordinary viewer again.

## Accounts and login

The login screen shows your saved accounts as cards, each with its grid, its
start location and a picture of the last place you visited. Click a card (or
press Enter) to connect: a short password prompt appears only when needed,
then the MFA code if the grid asks for it. Left / Right, the wheel or a
horizontal drag browse more than three accounts. With no saved account, the
full login form appears directly; afterwards **Add account** opens it.

Logging in again right after a logout or a crash no longer hangs: the grid
needs a moment to end the previous session, so the login button counts down
the few seconds left (Esc cancels), then connects by itself. Other accounts
never wait.

**Manage** lists the accounts with a search: forget a password or a 2FA
authorization, remove an account, or drag the rows to reorder the cards. Each
account and grid keeps its own password (a hash in Windows Credential
Manager) and, when you tick it, a 30-day MFA authorization.

### Grids and encrypted logins

An OpenSim grid usually gives one login URI, `http://<host>:8002/`. It works,
but it is not encrypted: anyone who can see your network traffic (public
Wi-Fi, a shared network) can read your user name and your password hash, and
the hash is enough to log in as you. The viewer asks once per grid before it
sends a login that way.

Some grids also offer an encrypted address, such as `https://<host>/`,
usually without a port. Use it exactly as the grid gives it:

- `https://` with the plain port (`https://<host>:8002/`) never works: that
  port does not speak https. When it answers without encryption, the viewer
  stops and says so, and nothing is sent. When the grid publishes an `http://`
  login on that same host and port, Retrieve puts it back; if "Grid address" has
  the same `https://` mistake, correct it to `http://` first, or Retrieve cannot
  reach the grid.
- An `https://` login URI you typed yourself, on the grid's own host, stays
  when you retrieve that grid's details again, even if it publishes only its
  `http://` one (Firestorm takes the published one).

## Language

The viewer ships American, British and Australian English, French, Japanese (日本語), Simplified Chinese
(简体中文), Traditional Chinese (繁體中文), Russian (Русский), German (Deutsch),
Brazilian Portuguese (Português (Brasil)), Spanish (Español), Italian
(Italiano), Polish (Polski), Turkish (Türkçe), European Portuguese (Português
(Portugal)), Norwegian Bokmål (Norsk bokmål) and Ukrainian (Українська). It
detects the system language
by default. A choice saved in Preferences applies at once. English (US),
English (UK) and English (AU) are available independently. New Zealand,
Ireland, South Africa, India, Singapore, Hong Kong, Malaysia and Malta use
British English by default; Canada uses American English. Existing explicit
language choices are retained. Users following their system language may
automatically switch to British or Australian English after updating.
The Japanese translation covers every message, with the official Second Life
Japanese terms; it draws with Japanese interface fonts (Meiryo UI, Yu Gothic
UI or MS UI Gothic) and writes dates the Japanese way. The other languages
use the Second Life terms of the Legacy Viewer's interface in that language,
and Chinese draws with the system's Chinese fonts (Microsoft YaHei or
Microsoft JhengHei on Windows). Fluent catalogues make it possible to add a
language; see [the translation guide](TRANSLATING.md).

Find the language picker and the custom Fluent file option in
**Preferences › Language and updates**. Untranslated messages appear in
English. The "Language visible to scripts" setting is on by default, like
the Legacy Viewer. The translations are in `crates/aurora-i18n/locales/`.

## Frame limiter

The frame limiter is enabled at **60 fps by default** and can be disabled
or adjusted in Preferences › Graphics › Smoothness. Saved preferences are
preserved.

## Something went wrong?

The bug icon in the top bar, the Help menu, the login screen and the "Send a
crash report" button after a crash open the project's
[GitHub issue forms](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose)
in your browser; a GitHub account is needed. Choose the bug report template
and describe what you were doing and what happened. After a crash, "Copy
trace" and "Open report folder" in the same window give the technical
details: the full trace may contain personal paths, review it before sharing.
The bar button can be hidden in Preferences › Interface.

Ideas and feature requests go to the
[feedback board](https://feedback.aurora-viewer.org), where everyone can vote
for them.

## Where your files are

Logs are in `%LOCALAPPDATA%\Aurora\AuroraViewer\data\logs\`; each
viewer writes its own (`aurora-<pid>.log`), so several viewers open at once
do not overwrite each other's.

Conversation history (plain text, one file per conversation) is in
`%APPDATA%\Aurora\AuroraViewer\config\accounts\<account id>\chat_logs\<grid>\`;
Preferences › Chat shows the folder, turns logging off and erases it. These
files never leave the machine and are never attached to a bug report.

## Privacy

The Aurora team runs no server: the viewer talks to Linden Lab, and to other
services only for the features you use. The
[privacy policy](https://auroraviewer.com/privacy/) lists what is sent, to
whom, and what stays on your computer; it is also linked from Preferences ›
Privacy. Questions about it: [contact@aurora-viewer.org](mailto:contact@aurora-viewer.org).

## Removing Aurora

Preferences › Language and updates › "Remove Aurora from this computer"
(or `aurora-viewer --uninstall`, see [Command line](COMMAND_LINE.md)) removes
what Aurora registered outside its own folders: the `secondlife://`,
`hop://` and `x-grid-location-info://` link handler when it opens this
Aurora (another viewer's stays), the Windows notification identity, the
cache key, script history key and saved logins of the system's credential
store, and Aurora's Blender add-on. Removing the script history key makes
any sealed script revisions that remain unreadable, even if their files
are kept. It then lists Aurora's own folders that remain (settings,
cache, logs, media plugins…), each with an "Open folder" button: quit
Aurora, then delete them and the viewer. Folders of yours that Aurora saves
files in (one you chose for the chat history, your photos and films) are
named apart: they may hold other files, or be another viewer's folder, so
never delete them without looking inside.

## Next

- [Interface and toolbars](INTERFACE.md): arrange the bars, the menus and the
  windows your way.
- [Avatar](AVATAR.md): shape, hover height, animations, gestures and HUDs.
- [Photo mode](PHOTO_MODE.md).
- [All the features](FEATURES.md).
