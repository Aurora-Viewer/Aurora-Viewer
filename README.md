<div align="center">
  <img src="assets/branding/vulpex-fox.svg" width="112" height="112" alt="Vulpex fox mark">

  # Vulpex

  **Combat feedback. Team callouts. Maps worth keeping.**

  A Second Life viewer for the **Second Life Military Community (SLMC)**, built on [Aurora Viewer](https://github.com/Aurora-Viewer/Aurora-Viewer).

  **Pre-release · Offline demos available · Live-grid validation pending**

  [Explore the features](#what-vulpex-adds) · [Try the offline demo](#try-it-offline) · [Project status](#project-status)
</div>

---

Vulpex puts combat information and tactical coordination inside the viewer. Confirmed kills can appear in an on-screen feed and a session journal. A tap can call out a location without leaving mouselook; a team can keep named positions in region maps and share them later. Combat mode is **off by default**, so the rest of the viewer remains available without the combat interface.

> [!IMPORTANT]
> Vulpex is not a finished or validated combat release. The interface and simulated events have offline demos and tests; simulator event delivery, the worn helper and two-resident sharing still need live-grid checks. Do not treat demo footage as evidence that those paths work on the grid.

## What Vulpex adds

| In a fight | Between fights |
| --- | --- |
| A kill marker, optional sound and configurable feed for simulator-confirmed deaths | A combat journal with optional local JSON Lines session logs |
| Combos, streaks and rivalry medals with configurable announcements | Named marker sets that persist for each region |
| Short-lived pings, Contact/Objective/Help calls and **On my way** replies | A region map editor, JSON set exchange and PNG briefing maps |
| Ally-aware minimap colors and off-screen callout guides | Shared positions for explicitly selected teammates or your worn group |

### Combat feedback and awards

A personal kill marker and optional sound fire only for a **simulator-confirmed death credited to you**—not for damage alone. The region feed can also show other residents' kills, mark friendly fire, and distinguish self-inflicted and environmental deaths. Choose compact lines or cards; filter to everyone, yourself, or allies and yourself. Set size, opacity, lifetime and position with sample entries in test mode.

![Combat feed showing kills and awards](docs/screenshots/combat-kill-feed.gif)

Awards cover quick combos (Double through Pentakill, with less than five seconds between kills), life streaks at 10, 20, 30 and 50 kills, and Domination, Revenge and Shutdown. When several qualify on one kill, the highest-priority medal takes the banner and sound; others can appear as smaller badges. **Award Studio** lets you preview, rename, mute and customize medals with Second Life sound and texture UUIDs.

![Award Studio preview](docs/screenshots/combat-awards.gif)

The feed disappears after its display time; the **Conversations → Combat** journal keeps the received session events for review when logging is enabled. Optional JSON Lines files preserve timestamps, events and awards locally. An event gap is flagged rather than silently treating a potentially broken streak as reliable.

### Pings for the team

Tap **B** while aiming to place a location ping, or hold it to open the wheel for **Ping**, **Contact**, **Objective**, or **Help / Regroup**. An ally can tap a call to reply **On my way**; you can tap your own to cancel it. Aiming at a visible resident can automatically mark a Contact when that option is enabled. Off-screen arrows point back toward calls outside your view. The default hold time is 250 ms and a ping lasts eight seconds; both are adjustable.

![Tactical ping wheel in mouselook](docs/screenshots/combat-ping-wheel.gif)

Start with the audience set to **Only me** while learning the controls. Ally sharing can include selected residents, your worn group and visible group titles; title matching depends on what the viewer can see. Sending is region-local and requires compatible combat viewers with the necessary sharing settings and worn helper. A dispatch attempt is not the same as a teammate receiving it—an **On my way** reply identifies an actual response.

### Region maps that stay useful

A **ping** is temporary. A **marker set** is a named layout saved for a region, so positions are there when you return. Create multiple sets, duplicate a layout, and organize pins, shapes, routes, arrows, freehand lines and text into hideable or lockable layers. The full editor adds snapping, alignment, reshaping and undo/redo; smaller edits can happen on the minimap. Choose Tactical, Detailed or Clean backgrounds before export.

![Region marker editor with annotated map](docs/screenshots/combat-region-editor.png)

- **Send selected markers or the active set** to eligible teammates in the same region through **Sharing**. Recipients can save an incoming set as a copy or dismiss it.
- **Export JSON** to exchange editable markers and layers; importing creates a new set in the current region.
- **Export PNG** for a briefing, with optional scale, north indicator, legend, or transparent markers for an overlay.

Pings and marker sets **do not use identical audiences**: pings can follow your ally rules, including visible titles; sets go to explicitly selected residents and your allied worn group.

## Your first session

1. Open **Me → Advanced → Combat** or the **Combat** toolbar button. Use the separate **Combat mode** toolbar button to turn the master switch on.
2. In **Feedback**, switch on feed test mode, move the sample entries to a readable spot and turn test mode off. Configure the marker, sound and journal to taste.
3. Enable **Combat mini-map tools** and **Pings**; leave sharing at **Only me** until your layout and key binding feel right.
4. Open **Allies** to select residents or a group, then check **Sharing** before trying calls or marker transfers with someone else.
5. Create a set under **Marker sets** and open the region editor to keep positions beyond the current session.

The Combat window also has **Overview**, **Awards** and **Mini-map** pages for feature switches, medals and map appearance. Combat interface labels are available in English, French and Japanese.

![Combat window overview](docs/screenshots/combat-overview.png)

## Try it offline

This repository is the Vulpex fork. Its development tools, Cargo package and demo environment variables **still carry Aurora names**; you do not need the older `feat/combat-2` branch to run this checkout.

Clone this repository using your Forgejo access, then on Windows run `aurora-tools.cmd` to set up the development environment. See the [environment guide](HUMANS.md#installing-the-environment) and the [Linux](docs/LINUX.md) or [macOS](docs/MACOS.md) notes for other platforms. From the repository root, run in PowerShell:

```powershell
$env:AURORA_DEMO = "1"
$env:AURORA_DEMO_COMBAT = "1"
cargo run -p aurora-viewer
```

This opens a **simulated** combat session with sample events, awards, markers and pings. To focus on one surface, replace the second value with `feed-cards`, `allies`, `ping-wheel` or `callouts`. For the callouts editor, set `$env:AURORA_DEMO_OPTIONS = "combat/editor"` as well. The ping-wheel demo can use `$env:AURORA_DEMO_CAMERA = "ml"` for mouselook; check the [combat test scenarios](docs/TESTING.md#combat-20) for the current scenario options. To run the ordinary viewer, use a fresh shell without the demo variables.

## The viewer beneath

Vulpex inherits Aurora's Rust viewer and its inventory, conversations, places, building and photography tools. Aurora's [Blender LiveMesh](docs/BLENDER_LIVE.md), [animation creation](docs/ANIMATION_CREATION.md) and [experimental VR viewing](docs/VR.md) are inherited features, **not** Vulpex combat features. The fork keeps its combat implementation under `crates/aurora-viewer/src/vulpex/` to make upstream synchronization easier.

## Project status

- **Implemented for offline exploration:** combat UI, sample-event demos and tests for feedback, awards, pings and map tools.
- **Still to validate on the live grid:** death attribution and delivery from the simulator through the worn helper, two-resident pings and acknowledgements, group membership, and marker transfers.
- **Still in transition:** some executable, setup and repository documentation retains Aurora names while Vulpex is being separated and branded. The screenshots here show the current combat interface, not a fully rebranded release.

For detailed scenarios and outstanding grid checks, see [Combat 2.0 testing](docs/TESTING.md#combat-20). Do not use this pre-release as a substitute for a validated viewer in a live event.

## Credits and license

Vulpex is an independent fork built on work by the [Aurora Viewer contributors](https://github.com/Aurora-Viewer/Aurora-Viewer). It is licensed under [GPL-3.0-or-later](LICENSE), with [third-party notices](NOTICE.md). Aurora's name and wolf mark remain Aurora's; the fox is Vulpex's identity. Vulpex is **not affiliated with or endorsed by Linden Lab**.
