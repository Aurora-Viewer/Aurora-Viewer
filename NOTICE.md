# Notices — Aurora Viewer

Copyright © 2026 the Aurora Viewer contributors (the authors in the project's
Git history).

Aurora Viewer is free software: you can redistribute it and/or modify it under
the terms of the **GNU General Public License, version 3 or (at your option) any
later version** (see [LICENSE](LICENSE)). A modified version must keep these
notices, including where the viewer shows them in its About window, and say
that it was modified (sections 4 and 5 of the licence).

The licence covers the code and the assets; it grants no right to the name
"Aurora Viewer" or to the Aurora logo as trademarks. What a modified version may
do with them is in [TRADEMARKS.md](TRADEMARKS.md).

Aurora Viewer is not provided, endorsed or supported by Linden Research, Inc.
("Linden Lab") or The Phoenix Firestorm Project, Inc. Second Life® is a
trademark of Linden Research, Inc.

## Code derived from the Second Life viewer and Firestorm

Many parts of this program are Rust ports of the Second Life viewer
(Copyright © Linden Research, Inc.) and of the Firestorm viewer
(Copyright © The Phoenix Firestorm Project, Inc.), both distributed under the
GNU Lesser General Public License, version 2.1 only. Each ported file opens
with the copyright notices and licences of the original sources it ports or
follows. The exceptions, code under another licence, are named with their
licence in the Licence column of "Authors of the ported code" below, and
their notices are kept in sections of their own further down (the pose
stand, the desktop notifications, the stream title display, the chat bar's
command line and the LSL preprocessor, the contact set windows, the currency
symbol of OpenSim grids, and the third-party code that some of the sources
carry).

These ports are modified versions of that code: the Aurora Viewer
contributors translated it from C++ to Rust and changed it, from October 2026
on. The date and the author of every change to a file are in the project's
Git history (<https://github.com/Aurora-Viewer/Aurora-Viewer>).

As permitted by section 3 of the LGPL 2.1, the copy of that code included in
this program is distributed under the GNU General Public License, version 3 or
any later version. The original code remains available under the LGPL 2.1 from
its authors:

- Second Life viewer — <https://github.com/secondlife/viewer>
- Firestorm — <https://github.com/FirestormViewer/phoenix-firestorm>

The Second Life message template (`crates/aurora-msg/message_template.msg`) and
the avatar definition files (`crates/aurora-viewer/assets/character/`) come from
the Second Life viewer sources (originally LGPL 2.1).
The `character/bake/` subdirectory contains the same sources' TGA skin,
clothing and visibility masks, used by the local wearable preview (see
"Second Life viewer artwork" below for these images and the avatar meshes).
The Maya plug-in's ZIP bundles the same `avatar_skeleton.xml`, as does the
Blender extension, which retains its
provenance in `blender/aurora_live/SKELETON-NOTICE.txt`.

The terrain alpha ramp (`crates/aurora-render/src/terrain_alpha_ramp.r8`) is the
decoded 256-square linear grayscale image from Firestorm's
`indra/newview/skins/default/textures/alpha_gradient_2d.j2c` (source revision
`003e22b6`), Copyright Linden Research, Inc., originally LGPL 2.1 and distributed
here under GPL-3.0-or-later as described above, or as "Second Life viewer
artwork" below says. Rows are retained top-down.

The RLVa command parser, restriction rules, inventory conventions and camera
behaviors in `crates/aurora-viewer/src/world/rlva/` and `world/rlva.rs` follow
Firestorm's `indra/newview/rlv*.cpp` and `rlv*.h`, and
`world/rlva/legacy_strings.rs` the texts of its
`skins/default/xui/*/rlva_strings.xml`; the outfit link comparison in
`crates/aurora-net/src/outfits.rs` follows its `sync_inventory_folder`
(`indra/newview/llviewerinventory.cpp`) and `RlvPredIsEqualOrLinkedItem`
(`rlvcommon.cpp`): Copyright © 2009-2020 Kitty Barnett, originally LGPL 2.1, distributed here under
GPL-3.0-or-later as described above. Other files apply the same restrictions
where they act (menus, windows, chat, inventory); each names the RLVa files
it follows, with their notices, at its top.

## Second Life viewer artwork

A few files taken from the Second Life viewer sources are images, meshes and
animations rather than source code:

- the avatar meshes (`*.llm`) of `crates/aurora-viewer/assets/character/` and
  the TGA skin, clothing and visibility masks of its `bake/` folder, unchanged;
- the four walk and run animations of
  `crates/aurora-viewer/assets/animations/locomotion/`, unchanged;
- the terrain alpha ramp `crates/aurora-render/src/terrain_alpha_ramp.r8`:
  the image `alpha_gradient_2d.j2c` decoded to raw 8-bit rows, top-down;
- the parcel permission and pathfinding icons `assets/icons/Parcel_*_Light.png`
  and `assets/icons/Pathfinding_*.png`, changed from the viewer's
  `skins/default/textures/icons/` images of the same names (recoloured, the
  badge in their corner removed).

They carry no notice of their own. The sources hold two: the LGPL 2.1 for the
source code (`LICENSE`, `doc/LICENSE-source.txt`), under which this file
credits them, and the one below for the viewer's artwork
(`doc/LICENSE-logos.txt`). Where it is this second notice that governs one of
these files, that file is distributed here under the Creative Commons licence
the notice names, not under the GPL, and the notice is reproduced as it asks:

COPYRIGHT AND PERMISSION NOTICE

Second Life(TM) Viewer Artwork.  Copyright (C) 2008 Linden Research, Inc.

Linden Research, Inc. ("Linden Lab") licenses the Second Life viewer
artwork and other works in the files distributed with this Notice under
the Creative Commons Attribution-Share Alike 3.0 License, available at
http://creativecommons.org/licenses/by-sa/3.0/legalcode.  For the license
summary, see http://creativecommons.org/licenses/by-sa/3.0/.

Notwithstanding the foregoing, all of Linden Lab's trademarks, including
but not limited to the Second Life brand name and Second Life Eye-in-Hand
logo, are subject to our trademark policy at
http://secondlife.com/corporate/brand/trademark/.

If you distribute any copies or adaptations of the Second Life viewer
artwork or any other works in these files, you must include this Notice
and clearly identify any changes made to the original works.  Include
this Notice and information where copyright notices are usually included,
for example, after your own copyright notice acknowledging your use of
the Second Life viewer artwork, in a text file distributed with your
program, in your application's About window, or on a credits page for
your work.

## Authors of the ported code

The Second Life viewer and Firestorm sources hold code written by other
viewer projects and by individual residents, who keep the copyright on it.
The ported parts of Aurora Viewer that follow their files are listed below
(the main files: every ported file names at its top each source it follows),
with the authors named in those files' notices. Their code is originally
LGPL 2.1 (version 2.1 only) unless the Licence column says otherwise: LGPL
2.1 "or later", or another licence, whose notice is kept in a section of its
own below. All of it is distributed here under GPL-3.0-or-later as described
above.

| Original code (`indra/`) and its authors | Ported in (`crates/`) | Licence |
|---|---|---|
| Region tracker, `newview/alfloaterregiontracker.cpp` — Copyright © 2014 Alchemy Viewer Project | `aurora-viewer/src/world/region_tracker.rs`, `ui/region_tracker.rs` | Originally LGPL 2.1 |
| Alchemy's pose files, `newview/bdfloaterposer.cpp`, `bdanimator.cpp` (Alchemy Viewer) — Copyright © 2018 NiranV Dean | `aurora-viewer/src/ik_edit/poser/legacy_pose.rs` | Originally LGPL 2.1 |
| Animation overrider, `newview/aoengine.cpp`, `aoengine.h`, `aoset.cpp`, `ao.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/ao/`, `ui/ao/`, `movement.rs`, `movement/water_walk.rs`, `world/friend_join.rs` | Originally LGPL 2.1 |
| Animation explorer, `newview/animationexplorer.cpp` — Copyright © 2013 Zi Ree | `aurora-viewer/src/app/animation_explorer.rs`, `ui/animation_explorer.rs`, `world/animation_log.rs` | Originally LGPL 2.1 |
| Particle editor, `newview/particleeditor.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/app/particle_editor.rs`, `build/particle_editor.rs`, `build/ui/particles.rs`, `scene/particles.rs` | Originally LGPL 2.1 |
| Pie menu, `newview/piemenu.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/ui/context/pie.rs` | Originally LGPL 2.1 |
| Nearby chat, `newview/fsnearbychathub.cpp`, `fsfloaternearbychat.cpp` — Copyright © 2012 Zi Ree | `aurora-net/src/message_split.rs`, `session.rs`; `aurora-viewer/src/ui/chat.rs`, `ui/chat/`, `app/gestures.rs`, `world/bridge.rs`, `world/transcripts.rs`, `world/rlva/chat.rs` | Originally LGPL 2.1 |
| Texture tab, `newview/fspanelface.cpp` — Copyright © 2024 Zi Ree | `aurora-viewer/src/build/ui/texture.rs`, `build/ui/texture_drop.rs`, `build/contents_drop.rs` | Originally LGPL 2.1 |
| Face selection cycling, `newview/llviewermenu.cpp`, `LLToolsSelectNextPartFace` (`FS:Zi` contributions) — Zi Ree | `aurora-viewer/src/build/ui/mod.rs` | Originally LGPL 2.1 |
| Omnifilter and object message filter, `newview/omnifilterengine.cpp`, `omnifilterengine.h`, `omnifilter.cpp` — Copyright © 2025 Zi Ree | `aurora-viewer/src/omnifilter.rs`, `omnifilter/file.rs`, `ui/omnifilter.rs`, `world/omnifilter.rs`, `world/object_im_filter.rs` | Originally LGPL 2.1 |
| Quick preferences, `newview/quickprefs.cpp` — Copyright © 2011 WoLf Loonie, © 2013 Zi Ree, © 2013 Ansariel Hiller, © 2013 Cinder Biscuits | `aurora-viewer/src/ui/quick_prefs.rs`, `ui/phototools.rs`, `ui/options/phototools.rs`, `app/phototools.rs`, `ui/environment.rs`, `world/eep_photo.rs`, `world/env_select.rs` | Originally LGPL 2.1 |
| Radar, `newview/fsradar.cpp`, `fsradarentry.cpp`, `fspanelradar.cpp` — Copyright © 2013 Ansariel Hiller; `fsradarlistctrl.cpp` — Copyright © 2011 Arrehn Oberlander | `aurora-net/src/bridge/query.rs`; `aurora-viewer/src/world/radar.rs`, `ui/people/radar.rs`, `ui/people/nearby.rs`, `world/friend_join.rs`, `app.rs` | Originally LGPL 2.1 |
| Money tracker, `newview/fsmoneytracker.cpp` — Copyright © 2011 Arrehn Oberlander, © 2015 Ansariel Hiller | `aurora-viewer/src/ui/money_tracker.rs` | Originally LGPL 2.1 |
| Asset blacklist, `newview/fsassetblacklist.cpp`, `fsfloaterassetblacklist.cpp` — Copyright © 2012 Wolfspirit Magic, © 2016 Ansariel Hiller | `aurora-viewer/src/world/derender.rs`, `ui/blacklist.rs` | Originally LGPL 2.1 |
| Common helpers, `newview/fscommon.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/build/new_defaults.rs`, `ui/chat.rs`, `ui/emoji/recent.rs`, `world/groups.rs` | Originally LGPL 2.1 |
| Avatar render settings, `newview/fsfloateravatarrendersettings.cpp` — Copyright © 2016 Ansariel Hiller | `aurora-viewer/src/ui/avatar_render_settings.rs` | Originally LGPL 2.1 |
| Group titles, `newview/fsfloatergrouptitles.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/ui/group_titles.rs` | Originally LGPL 2.1 |
| Standalone group floater, `newview/fsfloatergroup.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/ui/group_profile.rs` | Originally LGPL 2.1 |
| Place details, `newview/fsfloaterplacedetails.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/ui/place_details.rs`, `ui/places.rs`, `world/place_details.rs` | Originally LGPL 2.1 |
| Partial inventory, `newview/fsfloaterpartialinventory.cpp` — Copyright © 2022 Ansariel Hiller | `aurora-viewer/src/ui/inventory.rs` | Originally LGPL 2.1 |
| Favorite wearables, `newview/fsfloaterwearablefavorites.cpp` — Copyright © 2018 Ansariel Hiller | `aurora-viewer/src/world/wearable_favorites.rs`, `ui/appearance/wearable_favorites.rs`, `app/wearable_favorites.rs` | Originally LGPL 2.1 |
| Stream title, `newview/fsfloaterstreamtitle.cpp` — Copyright © 2022 Ansariel Hiller; `streamtitledisplay.cpp` — Copyright © 2010 Katharine Berry, © 2013 Cinder Roxley | `aurora-viewer/src/stream_title.rs`, `ui/stream_title.rs`, `app.rs` | Originally LGPL 2.1; `streamtitledisplay.cpp`: BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Stream title display" below) |
| Desktop notifications, `newview/growlmanager.cpp` — Copyright © 2010 Katharine Berry; `growlnotifierwin.cpp` — Copyright © 2009 Greg Hendrickson (LordGregGreg Back); `desktopnotifierlinux.cpp` — Copyright © 2010 Discrete Dreamscape | `aurora-viewer/src/system_notify.rs`, `app/attention.rs`, `world/attention.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Desktop notifications" below) |
| Search, `newview/fsfloatersearch.cpp` — Copyright © 2012 Cinder Roxley | `aurora-net/src/search.rs`; `aurora-viewer/src/ui/search.rs`, `ui/search/details.rs`, `world/search.rs` | Originally LGPL 2.1 |
| Avatar search menu, `newview/fsavatarsearchmenu.cpp` — Copyright © 2014 Ansariel Hiller | `aurora-viewer/src/ui/context.rs` | Originally LGPL 2.1 |
| Avatar menus and lists, `newview/fscontactsfriendsmenu.cpp`, `fsnamelistavatarmenu.cpp`, `fsradarmenu.cpp`, `fsscrolllistctrl.cpp`, `llui/fsregistrarutils.cpp` — Copyright © 2013-2015 Ansariel Hiller | `aurora-viewer/src/ui/context.rs`, `ui/context/multi.rs`, `ui/area_search/selection.rs` | Originally LGPL 2.1 |
| Chat input, `newview/fsnearbychatcontrol.cpp` — Copyright © 2012 Zi Ree | `aurora-viewer/src/keybinds.rs`, `settings.rs`, `ui/bars/chat_bar.rs`, `ui/bars/dock.rs`, `ui/chat.rs`, `ui/chat/input.rs`, `ui/chat/shortcuts.rs`, `ui/chat/suggest.rs` | Originally LGPL 2.1 |
| Viewer data and object import, `newview/fsdata.cpp` — Copyright © 2011-2013 Techwolf Lupindo, portions © 2011 Wolfspirit Magic, © 2012 Ansariel Hiller; `fsfloaterimport.cpp` — Copyright © 2012-2013 Techwolf Lupindo | `aurora-viewer/src/app/about.rs`, `build/mod.rs` | Originally LGPL 2.1 |
| Autoreplace settings window, `newview/llfloaterautoreplacesettings.h` — Copyright © 2011 LordGregGreg Back | `aurora-viewer/src/autoreplace.rs`, `autoreplace/tests.rs`, `ui/options/pages/spelling.rs` | Originally LGPL 2.1 or later |
| Joint rotation manipulator, `newview/fsmaniprotatejoint.cpp`, `fsmaniprotatejoint.h` — Copyright © 2025 Beq Janus | `aurora-viewer/src/ik_edit/gizmo.rs` | Originally LGPL 2.1 |
| Object export, `newview/daeexport.cpp` — Copyright © 2013 Latif Khalifa, with Cinder Biscuits; `fsexportperms.cpp` — Copyright © 2013 Cinder Biscuits | `aurora-viewer/src/build/export/`, `build/ui/export.rs`, `app/object_export.rs`, `world/inventory/actions.rs` | Originally LGPL 2.1 or later |
| Contact sets, `newview/lggcontactsets.cpp` — Copyright © 2011 Greg Hendrickson (LordGregGreg Back); `fspanelcontactsets.cpp`, `fsfloatercontactsetconfiguration.cpp`, `fsfloateraddtocontactset.cpp` — Copyright © 2013 Cinder Roxley | `aurora-viewer/src/world/contact_sets.rs`, `world/contact_sets/`, `ui/contacts.rs`, `ui/contacts/`, `ui/people/sets.rs`, `ui/people/sets/`, `ui/context.rs`, `ui/context/entries.rs`, `ui/colors.rs` | `lggcontactsets.cpp`: originally LGPL 2.1 or later; Cinder Roxley's three files: Boost Software License 1.0, retained alongside this GPL-3.0-or-later adaptation (section "Contact set windows" below) |
| Poser, `newview/fsfloaterposer.cpp`, `fsposeranimator.cpp`, `fsjointpose.h` — Copyright © 2024 Angeldark Raymaker | `aurora-viewer/src/ik_edit/poser.rs`, `ik_edit/poser/`, `scene/avatar_studio.rs` | Originally LGPL 2.1 |
| Area search, `newview/fsareasearch.cpp` — Copyright © 2012 Techwolf Lupindo | `aurora-viewer/src/app/area_search.rs`, `app/interest_list.rs`, `ui/area_search.rs`, `ui/area_search/`, `settings/area_search.rs`, `build/property_query.rs` | Originally LGPL 2.1 |
| Local mesh, `newview/vjlocalmesh.cpp` — Copyright © 2022 Vaalith Jinn | `aurora-viewer/src/blender_live/protocol.rs`, `aurora-viewer/src/imports/local.rs`, `aurora-viewer/src/imports/local/scene.rs`, `aurora-viewer/src/app/imports.rs` | Originally LGPL 2.1 |
| Grids and SLURLs, `newview/fsgridhandler.cpp`, `fsslurl.cpp` — with modifications Copyright © 2012 arminweatherwax | `aurora-viewer/src/grids.rs`, `slurl.rs` | Originally LGPL 2.1 |
| Media lists, `newview/floatermedialists.cpp` — Copyright © 2011 Sione Lomu | `aurora-viewer/src/media/filter.rs` | Originally LGPL 2.1 |
| Simulator features, `newview/lfsimfeaturehandler.cpp` — Copyright © 2013 Liru Færs | `aurora-viewer/src/grid_status.rs`, `world/inventory/actions.rs` | Originally LGPL 2.1 or later |
| Region settings of Aurora-Sim based grids, `newview/llpanelopenregionsettings.cpp` — Copyright © 2011 Patrick Sapinski, Matthew Beardmore | `aurora-net/src/open_region.rs`; `aurora-viewer/src/ui/region/opensim.rs` | Originally LGPL 2.1 |
| Interface sounds, `newview/fspanelpreferenceuisounds.cpp` — Copyright © 2026 Firestorm Viewer Project | `aurora-viewer/src/ui_sound.rs`, `ui/options/pages/sound.rs` | Originally LGPL 2.1 |
| Avatar alignment (Compass, Face nearest avatar), `newview/fsfloateravataralign.cpp` — Copyright © 2026 Ayane Lyla | `aurora-viewer/src/avatar_align.rs`, `app/avatar_align.rs`, `ui/avatar_align.rs` | Originally LGPL 2.1 |
| Chat bar command line, `newview/chatbar_as_cmdline.cpp` — Copyright © 2010 Modular Systems | `aurora-viewer/src/cmdline/`, `app/chat_commands.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Chat bar command line" below) |
| Calculator, `llmath/llcalc.cpp`, `llcalcparser.h` — Copyright © 2008 Aimee Walton | `aurora-viewer/src/cmdline/calc.rs` | Originally LGPL 2.1 |
| Search and replace, `newview/llfloatersearchreplace.cpp` — Copyright © 2010-2013 Kitty Barnett | `aurora-viewer/src/ui/scripts/dialogs.rs`, `ui/inventory/find.rs` | Originally LGPL 2.1 |
| Script recovery, `newview/llfloaterscriptrecover.cpp` — Copyright © 2011-2012 Kitty Barnett | `aurora-net/src/session/asset_imports.rs`; `aurora-viewer/src/app/script_recovery.rs`, `ui/scripts/recovery.rs` | Originally LGPL 2.1 |
| RLVa visual effects, `newview/rlveffects.cpp`, `llvisualeffect.cpp`, `app_settings/shaders/class1/deferred/rlvF.glsl` — Copyright © 2018-2021 Kitty Barnett | `aurora-render/src/rlva.rs`, `rlva/overlay.rs`, `shaders/rlva.wgsl`; `aurora-viewer/src/world/rlva/effects.rs` | Originally LGPL 2.1 |
| Minimap world map overlay (Catznip, `[SL:KB] - Patch: World-MinimapOverlay`): the region's map tiles, `LLViewerRegion::getWorldMapTiles` in `newview/llviewerregion.cpp` and the tile overlay of `LLNetMap` in `newview/llnetmap.cpp` — by Kitty Barnett | `aurora-viewer/src/ui/map_tiles.rs`, `ui/minimap.rs` | Originally LGPL 2.1 |
| Pose stand, `newview/fsfloaterposestand.cpp`, `fsfloaterposestand.h`, `fspose.cpp`, `fspose.h` — by Cinder Roxley | `aurora-viewer/src/pose_stand.rs`, `ui/pose_stand.rs`, `app/pose_stand.rs` | Beer-Ware Licence (Revision 42) |
| Area search menu and block list menu, `newview/fsareasearchmenu.cpp`, `fsblocklistmenu.cpp` — Copyright © 2014 Ansariel Hiller; radar window and console helpers, `newview/fsfloaterradar.cpp`, `fsconsoleutils.cpp` — Copyright © 2013 Ansariel Hiller | `aurora-viewer/src/ui/area_search.rs`, `ui/area_search/tests.rs`, `ui/people.rs`, `ui/people/blocked.rs`, `app.rs` | Originally LGPL 2.1 |
| Group chat blocks and snoozes, `newview/exogroupmutelist.cpp`, `exogroupmutelist.h` — Copyright © 2012 Katharine Berry | `aurora-viewer/src/world/groups.rs`, `world/mutes.rs`, `ui/context.rs`, `ui/group_profile/home.rs` | Originally LGPL 2.1 |
| Progressive draw distance, the `FS:Ansariel` changes of `newview/llagent.cpp`, `llstartup.cpp` and `llviewerdisplay.cpp`, originally based on SpeedRez by Henri Beauchamp | `aurora-viewer/src/settings/draw_stepping.rs` | Originally LGPL 2.1 |
| LSL bridge script, `newview/fs_resources/EBEDD1D2-A320-43f5-88CF-DD47BBCA5DFB.lsltxt` — by Tozh Taurog, Arrehn Oberlander and Tonya Souther | `aurora-viewer/src/world/bridge/bridge.lsl`, `world/bridge/query.lsl`; `aurora-net/src/bridge/query.rs` | Originally LGPL 2.1 |
| Selection and give beams, `newview/lggbeammaps.cpp`, `lggbeammaps.h` — Copyright © 2011 LordGregGreg Back | `aurora-viewer/src/world/beams.rs`, `demo_beams.rs` | WTFPL, version 2 (its notice asks for nothing to be kept) |
| Currency symbol of OpenSim grids, `llcommon/tea.cpp`, `tea.h` — Copyright © 2012 arminweatherwax | `aurora-i18n/src/lib.rs`; `aurora-viewer/src/app/buy_currency.rs` | Boost Software License 1.0, retained alongside this GPL-3.0-or-later adaptation (section "Currency symbol" below) |
| Irradiance filtering, `newview/app_settings/shaders/class2/interface/irradianceGenF.glsl`, derived there from the Khronos glTF Sample Viewer's `ibl_filtering.frag` (The Khronos Group), with the Hammersley points by Holger Dammertz | `aurora-render/src/shaders/probe_filter.wgsl` | Originally LGPL 2.1; the Sample Viewer's code Apache-2.0 (section "Apache License 2.0 code" below), the Hammersley points CC BY 3.0 (section "Hammersley points" below) |
| Khronos PBR Neutral tone mapper (The Khronos Group, KhronosGroup/ToneMapping), as `newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl` ships it | `aurora-render/src/shaders/post.wgsl`, `shaders/preview.wgsl` | Apache-2.0, retained alongside this GPL-3.0-or-later adaptation (section "Apache License 2.0 code" below) |
| ACES tone curve fitted by Stephen Hill, from `ACES.hlsl` of BakingLab (TheRealMJP/BakingLab, by MJP and David Neubelt) — Copyright © 2016 MJP, as `newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl` ships it | `aurora-render/src/shaders/post.wgsl` | MIT, retained alongside this GPL-3.0-or-later adaptation (section "MIT notices" below) |

## Ideas from other viewers

Some features of Aurora Viewer follow an idea first shown by another viewer,
written anew for Aurora, without its code. Their authors are thanked here.

| The idea and its author | In Aurora (`crates/`) |
|---|---|
| Second camera, a small window that keeps one's own avatar in view (face or whole body) while the main camera looks elsewhere: SnowPastel's [multi-view-viewer](https://github.com/snowpastel/multi-view-viewer) | `aurora-viewer/src/camera/second.rs`, `ui/second_camera.rs`, `app/second_camera.rs`; `aurora-render/src/second_view.rs` |

## Bundled assets

| Asset | Location | License |
|---|---|---|
| Tabler Icons — Copyright © 2020-2026 Paweł Kuna | `assets/tabler-icons/`, `crates/aurora-viewer/assets/icons/tabler/`, `assets/icons/aurora/folders/` and `assets/icons/aurora/links/` (Tabler icons combined by `scripts/generate-inventory-icons.py`) | MIT ([LICENSE](assets/tabler-icons/LICENSE)) |
| Pants, skirt, underpants and undershirt icons, drawn for Aurora by Zakka in the Tabler filled style and dedicated by them to the public domain on 2026-11-20 ("I Zakka approve the use of the pants, skirt, and undies icons that I designed for the Aurora Viewer to the public domain under CC0 1.0"; "undies" came as one drawing of a set, split afterwards into the underpants and the undershirt icons); their link icons add the shortcut corner (`scripts/generate-inventory-icons.py`) | `assets/icons/aurora/clothing/`, `assets/icons/aurora/links/{pants,skirt,underpants,undershirt}-link.svg` | CC0 1.0 |
| Inter typeface, Regular and SemiBold, version 4.001 | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-Inter.txt](crates/aurora-viewer/assets/fonts/LICENSE-Inter.txt)) |
| Noto Sans, Regular and SemiBold, version 2.015 (notofonts/latin-greek-cyrillic, hinted) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-NotoSans.txt](crates/aurora-viewer/assets/fonts/LICENSE-NotoSans.txt)) |
| Roboto, Regular and Medium, version 3.011 (googlefonts/roboto-3-classic, hinted) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-Roboto.txt](crates/aurora-viewer/assets/fonts/LICENSE-Roboto.txt)) |
| OpenDyslexic, Regular and Bold, version 0.910.12 — Copyright 2012-2019 Abbie Gonzalez, Reserved Font Name OpenDyslexic (antijingoist/opendyslexic, release `v0.91.12`, unmodified) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-OpenDyslexic.txt](crates/aurora-viewer/assets/fonts/LICENSE-OpenDyslexic.txt)) |
| PromptFont, version 1.10 — Copyright 2018-2023 Yukari Hafner, 2011-2016 Severin Meyer (Shinmera/promptfont, release `v1.10`, unmodified): the game controller pictograms of Preferences › Game Controls | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-Promptfont.txt](crates/aurora-viewer/assets/fonts/LICENSE-Promptfont.txt)) |
| Noto Color Emoji font, version 2.057 — Copyright 2022 Google Inc. (googlefonts/noto-emoji, tag `v2026-09-24-unicode18_0`, built into the executable) | `assets/emoji/` | SIL Open Font License 1.1 ([LICENSE-OFL.txt](assets/emoji/LICENSE-OFL.txt)) |
| MIT KEMAR HRTF measurements, diffuse-field equalized set — Copyright 1994 MIT Media Laboratory, by Bill Gardner and Keith Martin (https://sound.media.mit.edu/resources/KEMAR.html: "provided free with no restrictions on use, provided the authors are cited"); turned into minimum-phase filters by `scripts/generate-hrtf.py` (built into the executable; origin, citation and changes in [README.md](assets/hrtf/README.md)) | `assets/hrtf/kemar.bin` | Free use with credit to the authors (their terms, quoted in the README) |
| Tycho-2 Catalogue — Høg E. et al. 2000 (A&A 355, L27; https://archive.eso.org/ASTROM/TYC-2/data/, CDS I/259); the naked-eye stars and a map of the fainter ones, made by `scripts/generate-star-catalog.py`, with V and B-V for its 50 brightest or colourless stars from the Hipparcos Catalogue (ESA 1997, ESA SP-1200) (built into the executable; origin and changes in [README.md](assets/stars/README.md)) | `assets/stars/stars.bin`, `assets/stars/milky_way.bin` | BSD-2-Clause, agreed by its lead author in 2015 ([LICENSE-TYCHO2.md](assets/stars/LICENSE-TYCHO2.md)) |
| Cloud noise textures (128^3 base, 32^3 detail, 2D curl), made by `crates/aurora-render/examples/generate_cloud_noise.rs`, a CPU port of the noise generators of `clouds.wgsl` that follows the octaves and weights of sebh/TileableVolumeNoise (Copyright (c) 2017 Sébastien Hillaire, MIT; https://github.com/sebh/TileableVolumeNoise) (built into the executable) | `assets/clouds/cloud_noise.bin` | Generated by Aurora Viewer code: GPL-3.0-or-later; the recipe's MIT notice: section "Tileable volume noise by Sébastien Hillaire" below |
| Aurora wolf logo and silhouette | `assets/branding/` | Part of Aurora Viewer, GPL-3.0-or-later |
| Four modern native walk/run animations, Copyright Linden Research, Inc., unmodified from Firestorm's `indra/newview/app_settings/static_assets/` at revision `f9401764e4e98aa3800749044a152cb4dcf75437` (provenance in the directory's README) | `crates/aurora-viewer/assets/animations/locomotion/` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above, or as "Second Life viewer artwork" above says |
| Photo filters of the Second Life viewer `indra/newview/app_settings/filters` (the 30 XML files unchanged, from Firestorm's sources at commit `8ffe7065`), made by Linden Lab | `crates/aurora-render/src/looks/legacy/` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Photo LUTs by Czar Fenris (20 looks made in Adobe Premiere Pro and DaVinci Resolve), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/czar-fenris.bin` | Shared with the viewer and its users by their creator, Czar Fenris, who remains their author (agreed on 2026-11-10) |
| Photo LUTs by Nanner Pudding (45 looks made in DaVinci Resolve), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/nanner-pudding.bin` | Shared with the viewer and its users by their creator, Nanner Pudding, who remains their author (agreed on 2026-11-10) |
| Photo LUTs by JuicyBomb (30 looks in three sets: Heritage, Muse, Retro), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/juicybomb.bin` | Shared with the viewer and its users by their creator, JuicyBomb, who remains their author (full permission to include, use and distribute them as part of the viewer, granted on 2026-11-20) |
| Hand presets of the Firestorm poser, `indra/newview/app_settings/poses/hand_presets/` (Tight_Grip, Flat, Relaxed, Okay and Pointing; the joint rotations rewritten as one JSON file; built into the executable) | `crates/aurora-viewer/src/ik_edit/poser/presets.json` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Swimming and diving clips (six QAvimator BVH files) contributed by the project's maintainer, and a cannonball clip made by `scripts/author-water-cannonball.py` (built into the executable; [README.md](crates/aurora-viewer/assets/animations/swimming/README.md)) | `crates/aurora-viewer/assets/animations/swimming/` | Part of Aurora Viewer, GPL-3.0-or-later |
| LSL keyword names, signatures and help from Firestorm `indra/newview/app_settings/keywords_lsl_default.xml` | `crates/aurora-viewer/assets/lsl/keywords.json`, `reference.json` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| SLua keyword names, signatures and help — Copyright (c) 2025 Linden Research, Inc. (secondlife/lsl-definitions, release `v0.6.12`, `generated/lua_keywords_pretty.xml` with the whitespace between tags removed; built into the executable) | `crates/aurora-viewer/assets/slua/keywords_lua_default.xml` | MIT ([LICENSE-lsl-definitions.txt](crates/aurora-viewer/assets/slua/LICENSE-lsl-definitions.txt)) |
| Windlight presets of Firestorm `indra/newview/app_settings/windlight` (`days`, `skies`, `water`; XML files unchanged, commit `c33bfee2`), made by Linden Lab and by Second Life residents for the Phoenix / Firestorm viewers (their names and tags are in the preset names); the files carry no notice of their own and are distributed in the Firestorm sources under its LGPL 2.1 (`LICENSE`, `doc/LICENSE-source.txt`) | `crates/aurora-viewer/assets/windlight/windlight.zip` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Hunspell spelling dictionaries of ten languages (wooorm/dictionaries, commit `8cfea406`, unchanged; built into the executable, the list and the origin of each in [README.md](crates/aurora-viewer/assets/dictionaries/README.md)) | `crates/aurora-viewer/assets/dictionaries/` | Their own licences, each next to its dictionary (`LICENSE.txt`) and shipped in `assets/dictionaries/`: MIT AND BSD (English), MPL-2.0 (French), GPL-2.0 OR GPL-3.0 (German), GPL-3.0 OR LGPL-3.0 OR MPL-1.1 (Spanish), GPL-3.0 OR LGPL-3.0 OR MPL-2.0 (Polish), LGPL-3.0 OR MPL-2.0 (Portuguese), BSD-3-Clause (Russian), GPL-2.0 OR LGPL-2.1 OR MPL-1.1 (Danish) |
| Second Life glossary of Firestorm's dictionaries (`sl.dic`) and its auto-replace lists (`indra/newview/app_settings/autoreplace.xml`, unchanged) | `crates/aurora-viewer/assets/dictionaries/sl/`, `crates/aurora-viewer/assets/autoreplace.xml` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| LSL preprocessor rules from Modular Systems / Firestorm `indra/newview/fslslpreproc.cpp` | `crates/aurora-viewer/src/ui/scripts/preprocessor/` | BSD-3-Clause ([notice](crates/aurora-viewer/assets/lsl/PREPROCESSOR-LICENSE.txt)), retained alongside this GPL-3.0-or-later adaptation |
| Colour and dithering code of egui-wgpu's `egui.wgsl` — Copyright © Emil Ernerfeldt and the egui contributors | `crates/aurora-render/src/shaders/labels.wgsl` | MIT OR Apache-2.0, retained alongside this GPL-3.0-or-later adaptation |
| Screen space shadows of Bend Studio (`bend_sss_gpu.h`, `bend_sss_cpu.h`, as shipped in Days Gone) — Copyright © 2023 Sony Interactive Entertainment, ported to WGSL and Rust | `crates/aurora-render/src/shaders/contact_shadows.wgsl`, `crates/aurora-render/src/contact_shadows.rs` | Apache-2.0, notice retained at the top of `contact_shadows.wgsl` |
| Ground-truth ambient occlusion of Intel's XeGTAO (`XeGTAO.hlsli`, `vaGTAO.hlsl`, GameTechDev/XeGTAO), with its bent normals — Copyright © 2016-2021 Intel Corporation, ported to WGSL | `crates/aurora-render/src/shaders/gtao.wgsl`, `crates/aurora-render/src/gtao.rs` | MIT, notice retained at the top of `gtao.wgsl` |
| AMD FidelityFX Super Resolution 3.1, the upscaler (FidelityFX SDK 1.1.4, `sdk/include/FidelityFX/gpu/fsr3upscaler/` and the RCAS of `gpu/fsr1/ffx_fsr1.h`) — Copyright © 2024 Advanced Micro Devices, Inc., ported to WGSL and Rust | `crates/aurora-render/src/shaders/fsr/`, `crates/aurora-render/src/fsr.rs` | MIT ([LICENSE-FidelityFX.txt](crates/aurora-render/src/shaders/fsr/LICENSE-FidelityFX.txt)), retained alongside this GPL-3.0-or-later adaptation |
| AMD FidelityFX Frame Interpolation 1.1.3 and Optical Flow 1.1.2 (FidelityFX SDK 1.1.4, `sdk/include/FidelityFX/gpu/frameinterpolation/`, `gpu/opticalflow/`, `sdk/src/components/frameinterpolation/` and `opticalflow/`) — Copyright © 2024 Advanced Micro Devices, Inc., ported to WGSL and Rust | `crates/aurora-render/src/frame_gen.rs`, `crates/aurora-render/src/shaders/frame_gen.wgsl`, `crates/aurora-render/src/shaders/frame_gen_flow.wgsl` | MIT ([LICENSE-FidelityFX.txt](crates/aurora-render/src/shaders/fsr/LICENSE-FidelityFX.txt)), retained alongside this GPL-3.0-or-later adaptation |
| Spherical caps' intersection and cone specular occlusion of Google's Filament (`sphericalCapsIntersection`, `specularAO_Cones`, google/filament) — Copyright © 2018 The Android Open Source Project, rewritten in WGSL | `crates/aurora-render/src/shaders/common.wgsl` (`spherical_caps_intersection`, `cone_specular_occlusion`) | Apache-2.0, retained alongside this GPL-3.0-or-later adaptation |
| "Ambiance Heavy Rain Loop" by DWOBoyle (https://freesound.org/people/DWOBoyle/sounds/136971/); changed: levelled, converted to 48 kHz stereo Ogg Vorbis (built into the executable; the changes in [README.md](assets/rain/README.md)) | `assets/rain/rain-heavy.ogg` | CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/) |
| "Light Rain" by Jeffreys2 (https://freesound.org/people/Jeffreys2/sounds/137022/) and "Rain Indoor Cabin (loop)" by PhilllChabbb (https://freesound.org/people/PhilllChabbb/sounds/232731/), cut, levelled and looped (built into the executable; changes in [README.md](assets/rain/README.md)) | `assets/rain/rain-light.ogg`, `assets/rain/rain-roof.ogg` | CC0 1.0 |
| "Three mighty thunders in row" by Nimlos (https://freesound.org/people/Nimlos/sounds/522025/), cut into five clips and cleaned (built into the executable; changes in [README.md](assets/rain/README.md)) | `assets/rain/thunder-*.ogg` | CC0 1.0 |
| "Snow 004" from ambientCG (https://ambientcg.com/view?id=Snow004), downscaled and packed (built into the executable; changes in [README.md](assets/snow/README.md)) | `assets/snow/snow-normal-height.png`, `assets/snow/snow-color-roughness.png` | CC0 1.0 |
| "Oiiaioooooiai Cat" by Zhuier (https://sketchfab.com/3d-models/oiiaioooooiai-cat-30d27bf7fb224849b76e208a6eccdb36); changed: texture reduced to 1024 x 1024 and packed with the model into one GLB (built into the executable; changes in [README.md](assets/models/README.md)) | `assets/models/spinning-cat.glb` | CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/) |
| Constellation stick lines of the 88 constellations — Copyright (c) 2015, Olaf Frohn (d3-celestial, https://github.com/ofrohn/d3-celestial), every line end moved onto the nearest catalogue star; no names, name positions nor stroke timing (`names.json` and `drafts.json` kept empty: the names are the catalogues' `constellation-*`); each source in the folder's `credits.json`, the origin of each part in `provenance.json` (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/lines.json`, `names.json`, `drafts.json` | BSD-3-Clause (section "Constellation lines by Olaf Frohn" below) |
| The planets' names: none (each planet's entry kept empty: the names are the catalogues' `planet-*`) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/planets.json` | No content |
| The Stellarium sky culture "Chinese" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/chinese): Karrie Berglund (Digitalis Education Solutions, Inc.), from Hong Kong Space Museum star maps; Sun Shuwei, after Yi Shitong (1981); its stick lines; star positions of d3-celestial (Olaf Frohn, https://github.com/ofrohn/d3-celestial); the culture's name in other languages from the Stellarium project's translations (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/po/stellarium-skycultures-descriptions); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/chinese/` | CC BY-SA 4.0; star positions BSD-3-Clause; the translations GPL-2.0-or-later |
| The Stellarium sky culture "Egyptian" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/egyptian): Karrie Berglund (Digitalis Education Solutions, Inc.), after Juan Antonio Belmonte; misibacsi; its stick lines; star positions of d3-celestial (Olaf Frohn, https://github.com/ofrohn/d3-celestial); the culture's name in other languages from the Stellarium project's translations (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/po/stellarium-skycultures-descriptions); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/egyptian/` | GNU GPL v2.0 (as the culture's description writes it); star positions BSD-3-Clause; the translations GPL-2.0-or-later |
| The Stellarium sky culture "Inuit" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/inuit), its text and data only (not its illustrations): Karrie Berglund (Digitalis Education Solutions, Inc.), after John MacDonald; its stick lines; star positions of d3-celestial (Olaf Frohn, https://github.com/ofrohn/d3-celestial); the culture's name in other languages from the Stellarium project's translations (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/po/stellarium-skycultures-descriptions); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/inuit/` | GNU GPL v2.0 (as the culture's description writes it: "Text and data: GNU GPL v2.0"); star positions BSD-3-Clause; the translations GPL-2.0-or-later |
| The Stellarium sky culture "Japanese" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/japanese): Alexander Wolf; Lyu Haocheng, after Shibukawa Harumi (Tenmon Seisho, 1699); its stick lines; star positions of d3-celestial (Olaf Frohn, https://github.com/ofrohn/d3-celestial); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty), the culture's name too (`culture.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/japanese/` | CC BY-SA 4.0; star positions BSD-3-Clause |
| The Stellarium sky culture "Korean" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/korean): Jeong Tae-Min; Lyu Haocheng; its stick lines; star positions of d3-celestial (Olaf Frohn, https://github.com/ofrohn/d3-celestial); the culture's name in other languages from the Stellarium project's translations (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/po/stellarium-skycultures-descriptions); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/korean/` | GNU GPL v2.0 (as the culture's description writes it); star positions BSD-3-Clause; the translations GPL-2.0-or-later |
| The Stellarium sky culture "Norse (Edda)" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/norse_edda): Jakob Eyermann, with Susanne M. Hoffmann; with figures of the culture "Norse" (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/skycultures/norse) by Jonas R. Persson; their stick lines; the culture's name in other languages from the Stellarium project's translations (https://github.com/Stellarium/stellarium/tree/e233fa9b3d21e2cafe9c168e6710b627532a7dd4/po/stellarium-skycultures-descriptions); converted to sky positions and separate segments, label points at the centre of each figure's segment ends where the source gives none; no figure name (`names.json` and `drafts.json` kept empty) (built into the executable; [README.md](crates/aurora-viewer/assets/constellations/README.md)) | `crates/aurora-viewer/assets/constellations/cultures/norse-edda/` | CC BY 4.0; the "Norse" figures CC BY-SA 4.0; the translations GPL-2.0-or-later |
| Approximate positions of the major planets: the Keplerian elements of Table 1 (1800 AD to 2050 AD) and their method, by E. M. Standish and J. G. Williams, published by NASA/JPL Solar System Dynamics (https://ssd.jpl.nasa.gov/planets/approx_pos.html); numbers and formulas only, written anew (built into the executable) | `crates/aurora-viewer/src/world/planets_ephemeris.rs` | Public domain (the Solar System Dynamics FAQ, https://ssd.jpl.nasa.gov/faq.html: the data on the site are considered public domain) |
| Apparent planetary magnitudes: A. Mallama and J. L. Hilton, "Computing Apparent Planetary Magnitudes for The Astronomical Almanac", Astronomy and Computing 25 (2018) (https://arxiv.org/abs/1808.01973), the coefficients and equation forms of its Eqs. 2 to 14, without the Mars rotation and season corrections; no text or code (built into the executable) | `crates/aurora-viewer/src/world/planets_ephemeris.rs` | Published coefficients and equation forms only; the preprint is under the arXiv non-exclusive distribution licence |
| The Moon's position: the Astronomical Almanac's low-precision lunar formulae as reviewed by D. G. Simpson, NASA Goddard Space Flight Center, "An Alternative Lunar Ephemeris Model for On-Board Flight Software Use" (1998, https://ntrs.nasa.gov/api/citations/19990040527), Eqs. 1 to 13 (not the paper's own Fourier model); numbers and formulas only (built into the executable) | `crates/aurora-viewer/src/world/planets_ephemeris.rs` | NTRS record: distribution public, government public use permitted |
| Saturn's and Uranus' north poles of rotation and Uranus' flattening: NASA Goddard Space Flight Center, NSSDCA planetary fact sheets (https://nssdc.gsfc.nasa.gov/planetary/factsheet/saturnfact.html, https://nssdc.gsfc.nasa.gov/planetary/factsheet/uranusfact.html); numbers only (built into the executable) | `crates/aurora-viewer/src/world/planets_ephemeris.rs` | Not stated on the pages (read on 2026-11-25) |
| Reference positions, distances, phase angles and magnitudes for the tests, at twelve moments from 1990 to 2040 (ephemeris DE441): NASA/JPL Solar System Dynamics, Horizons system (https://ssd.jpl.nasa.gov/api/horizons.api); test data only, nothing of it is drawn | `crates/aurora-viewer/src/world/planets_reference.rs` | Public domain (the Solar System Dynamics FAQ, https://ssd.jpl.nasa.gov/faq.html) |

Fonts keep their own license (the OFL allows bundling them with software under
any license). The license texts of the fonts are next to them.

## Media plugins

Web pages and video on media faces go through a separate pack, built by the
"Media plugins" workflow (`.github/workflows/media-plugins.yml`) and published
as the GitHub releases `media-plugins-<n>`. The viewer downloads it when media
need it and installs it in the user's data folder. Each release attaches the
license texts (`LICENSES\` in the archive) and the corresponding source of the
Linden Lab code. On Linux, video plays through the system's GStreamer, which
the pack does not include.

| Component | License |
|---|---|
| `SLPlugin.exe`, `media_plugin_cef.dll`, `media_plugin_libvlc.dll` (Windows), `SLPlugin`, `libmedia_plugin_cef.so`, `libmedia_plugin_gstreamer.so` (Linux), built unmodified from a pinned commit of the Firestorm sources | LGPL 2.1 (the commit is named in the pack's `aurora-media-plugins.json` and in the release notes) |
| Chromium Embedded Framework, Dullahan (Linden Lab's prebuilt package) | BSD-3-Clause and the licenses of Chromium's third-party code |
| LibVLC and its modules (Linden Lab's prebuilt package of VLC 3.0) | LGPL 2.1 or later; some modules GPL 2 or later |
| Microsoft Visual C++ runtime (`msvcp140.dll`, `vcruntime140*.dll`) | Redistributable under the Visual Studio license terms |

## FFmpeg pack

The Director records its films with ffmpeg, a separate program. The project
builds it from source with the "FFmpeg pack" workflow
(`.github/workflows/ffmpeg-pack.yml`, `scripts/ffmpeg-pack.sh`) and publishes
it as the GitHub releases `ffmpeg-<n>`; the viewer downloads it only when the
user asks for it, and installs it in the user's data folder. Each archive
holds the license texts (`LICENSES/`) and a `README.txt` naming the versions
and commits; each release attaches the corresponding source (the four source
trees and the build script). No nonfree code is built in.

| Component | License |
|---|---|
| ffmpeg (FFmpeg/FFmpeg), built with `--enable-gpl --enable-version3` | GPL version 3 |
| x264 (videolan/x264), linked statically | GPL version 2 or later |
| libvpx (webmproject/libvpx), linked statically | BSD-3-Clause, with Google's patent grant (`PATENTS`) |
| libopus (xiph/opus), linked statically | BSD-3-Clause |

## Rust dependencies

The crates built into Aurora Viewer (see `Cargo.lock`) are under licenses
compatible with the GPL version 3 (mostly MIT and/or Apache-2.0).
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) lists each of them with its
license, and gives the license texts and the copyright notices their authors
ask to keep; the viewer shows it in Help › About, Libraries tab. It is
generated from `Cargo.lock` by `scripts/third-party-licenses.ps1`.

That list includes the native code some crates compile into the viewer, with
its own notices: OpenJPEG (`openjpeg-sys`, BSD-2-Clause), libvorbis with the
aoTuV tuning and libogg (`aotuv_lancer_vorbis_sys`, `ogg_next_sys`,
BSD-3-Clause), mimalloc (`libmimalloc-sys`, MIT), AWS-LC and ring, the TLS
cryptography (`aws-lc-sys`, `ring`: ISC, Apache-2.0 and the OpenSSL and
BoringSSL notices they carry), the OpenXR loader (`openxr-sys`, Apache-2.0) and
egui's default fonts (`epaint_default_fonts`: Ubuntu Font Licence 1.0 and SIL
Open Font License 1.1).

## JPEG 2000 decoder (neo-j2k and OpenJPEG)

The texture decoder, `crates/aurora-j2k/`, is a Rust port of neo-j2k by Anne
Skydancer (https://github.com/anne-skydancer/neo-j2k, revision `16eb836d`),
a C++ decoder derived from OpenJPEG 2.5.4
(https://github.com/uclouvain/openjpeg). Each ported file names the files it
follows and keeps their copyright notices at its top: `src/header.rs`,
`decode.rs`, `tile.rs`, `t2.rs`, `t1.rs`, `t1_luts.rs`, `dwt.rs` and `mct.rs`.
Both are under the BSD 2-Clause License; this port is distributed under
GPL-3.0-or-later with the rest of Aurora Viewer, and their notices follow.

neo-j2k:

```text
BSD 2-Clause License

Copyright (c) 2026, Anne Skydancer (neo-j2k)
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

OpenJPEG, whose code neo-j2k ports (the ported files carry these notices as
well):

```text
The copyright in this software is being made available under the 2-clauses
BSD License, included below. This software may be subject to other third
party and contributor rights, including patent rights, and no such rights
are granted under this license.

Copyright (c) 2002-2014, Universite catholique de Louvain (UCL), Belgium
Copyright (c) 2002-2014, Professor Benoit Macq
Copyright (c) 2003-2014, Antonin Descampe
Copyright (c) 2003-2009, Francois-Olivier Devaux
Copyright (c) 2005, Herve Drolon, FreeImage Team
Copyright (c) 2002-2003, Yannick Verschueren
Copyright (c) 2001-2003, David Janssens
Copyright (c) 2011-2012, Centre National d'Etudes Spatiales (CNES), France
Copyright (c) 2012, CS Systemes d'Information, France
Copyright (c) 2006-2007, Parvatha Elangovan
Copyright (c) 2008, Jerome Fimes, Communications & Systemes <jerome.fimes@c-s.fr>
Copyright (c) 2010-2011, Kaori Hagihara
Copyright (c) 2008, 2011-2012, Centre National d'Etudes Spatiales (CNES), FR
Copyright (c) 2017, IntoPIX SA <support@intopix.com>
Copyright (c) 2003-2007, Francois-Olivier Devaux
Copyright (c) 2007, Callum Lerwick <seg@haxxed.com>
Copyright (c) 2007, Jonathan Ballard <dzonatas@dzonux.net>
Copyright (c) 2012, Carl Hetherington

All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.
```

## HIDAPI

The MIT-licensed `hidapi` Rust crate bundles native HIDAPI for SpaceMouse
input. That native code is distributed here under its BSD-style license
option. Source: https://github.com/libusb/hidapi (vendored by the crate
version recorded in `Cargo.lock`).

Copyright (c) 2010, Alan Ott, Signal 11 Software
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    * Redistributions of source code must retain the above copyright notice,
      this list of conditions and the following disclaimer.
    * Redistributions in binary form must reproduce the above copyright
      notice, this list of conditions and the following disclaimer in the
      documentation and/or other materials provided with the distribution.
    * Neither the name of Signal 11 Software nor the names of its
      contributors may be used to endorse or promote products derived from
      this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.

## V-HACD

The unmodified V-HACD 4.1 header in `crates/aurora-assets/native/vhacd/`
is distributed under BSD-3-Clause. Its source revision and checksum are
recorded alongside it. The following notice also applies to its compiled
code included in Aurora Viewer:

BSD 3-Clause License

Copyright (c) 2011, Khaled Mamou (kmamou at gmail dot com)
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Sonora audio processing

Sonora 0.2 and its sonora-* components provide the pure Rust WebRTC audio
processing pipeline (AEC3, noise suppression, AGC2 and high-pass filtering).
Source: https://github.com/dignifiedquire/sonora (BSD-3-Clause).

Copyright (c) 2011, The WebRTC Project Authors. All rights reserved.
Copyright (c) 2016, Arun Raghavan and contributors. All rights reserved.
Copyright (c) 2026, dignifiedquire. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

  * Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.

  * Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in
    the documentation and/or other materials provided with the
    distribution.

  * Neither the name of Google nor the names of its contributors may
    be used to endorse or promote products derived from this software
    without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## AMD FidelityFX CAS

The world upscale in `crates/aurora-render/src/shaders/rlva_resolution.wgsl`
is derived from FidelityFX CAS's `CasFilter` scaling path:
<https://github.com/GPUOpen-Effects/FidelityFX-CAS/blob/master/ffx-cas/ffx_cas.h>.
The sharpening of `crates/aurora-render/src/shaders/post.wgsl` follows the
same filter's no-scaling path as Firestorm ships it
(`indra/newview/app_settings/shaders/class1/deferred/CASF.glsl`), whose
notice adds: Copyright (c) 2021 Advanced Micro Devices, Inc.; Copyright (c)
2014 Michal Drobot (for concepts used in "FLOAT APPROXIMATIONS").

Copyright (c) 2017-2019 Advanced Micro Devices, Inc. All rights reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

## dlss_wgpu

The wgpu side of the optional DLSS upscaler in
`crates/aurora-render/src/dlss.rs` (built only with the `dlss` feature)
follows the `dlss_wgpu` crate: <https://github.com/bevyengine/dlss_wgpu>,
dual-licensed MIT OR Apache-2.0, used here under MIT. Its notice names no
copyright holder; it is credited to the dlss_wgpu contributors.

Copyright (c) the dlss_wgpu contributors.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## NVIDIA Streamline

The `sl` module of `crates/aurora-render/src/dlss.rs` (built only with the
`dlss` feature) restates, in Rust, the names, values and structure layouts
of NVIDIA Streamline's public headers (v2.14.16: the core API and types,
the DLSS feature, the Vulkan helpers):
<https://github.com/NVIDIA-RTX/Streamline>, MIT. None of NVIDIA's binaries
is in this program: the user installs them (docs/DLSS.md).

Copyright (c) 2022-2024 NVIDIA CORPORATION. All rights reserved

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Vulkan glTF PBR by Sascha Willems

The physically based shading of `crates/aurora-render/src/shaders/common.wgsl`,
`env.wgsl`, `object.wgsl` and the prefiltered radiance of `probe_filter.wgsl`
follow Firestorm's `deferredUtil.glsl` and `radianceGenF.glsl`
(`indra/newview/app_settings/shaders/`), parts of which are taken from Sascha
Willems' Vulkan glTF reference implementation
(<https://github.com/SaschaWillems/Vulkan-glTF-PBR>), MIT License:

Copyright (c) 2018 Sascha Willems

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Triplanar mapping by Inigo Quilez

The triplanar mapping of the PBR terrain in
`crates/aurora-render/src/shaders/env.wgsl` follows Firestorm's
`pbrterrainUtilF.glsl`, adapted from Inigo Quilez' example shader
(<https://www.shadertoy.com/view/MtsGWH>), MIT License:

Copyright © 2015 Inigo Quilez

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Tileable volume noise by Sébastien Hillaire

The cloud noise generators of `crates/aurora-render/src/shaders/clouds.wgsl`
(`gen_base`, `gen_detail`) and their CPU port
`crates/aurora-render/src/clouds_noise.rs`, with the noise file it writes
(`assets/clouds/cloud_noise.bin`), follow the octaves and weights of Sébastien
Hillaire's TileableVolumeNoise
(<https://github.com/sebh/TileableVolumeNoise>), MIT License:

Copyright(c) 2017 Sébastien Hillaire

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Constellation lines by Olaf Frohn

The constellation data built into the viewer
(`crates/aurora-viewer/assets/constellations/`) takes its western stick
lines from d3-celestial (<https://github.com/ofrohn/d3-celestial>),
and the star positions behind the sky cultures' lines from its star files,
under BSD-3-Clause:

Copyright (c) 2015, Olaf Frohn
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Pose stand by Cinder Roxley

The pose stand (`crates/aurora-viewer/src/pose_stand.rs`,
`ui/pose_stand.rs`, `app/pose_stand.rs`) is a port of Firestorm's
`newview/fsfloaterposestand.cpp`, `fsfloaterposestand.h`, `fspose.cpp` and
`fspose.h`, which are not LGPL: their author released them under the Beer-Ware Licence (Revision 42),
whose only condition is to retain this notice, kept here and at the top of
the three Aurora files:

"THE BEER-WARE LICENSE" (Revision 42):
Cinder Roxley wrote this file. As long as you retain this notice you can do
whatever you want with this stuff. If we meet some day, and you think this
stuff is worth it, you can buy me a beer in return <cinder.roxley@phoenixviewer.com>

## Desktop notifications by Katharine Berry, Greg Hendrickson and Discrete Dreamscape

The system notifications (`crates/aurora-viewer/src/system_notify.rs`,
`app/attention.rs`, `world/attention.rs`) follow Firestorm's
`newview/growlmanager.cpp`, `growlnotifierwin.cpp` and
`desktopnotifierlinux.cpp`, which are not LGPL: their authors released them
under the 3-clause BSD licence. Their notices are kept here and at the top of
`world/attention.rs` (the first) and of `system_notify.rs` (the other two).

`growlmanager.cpp`:

Copyright (c) 2010 Katharine Berry All rights reserved.

Redistribution and use in source and binary forms, with or
without modification, are permitted provided that the following
conditions are met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following
disclaimer in the documentation and/or other materials provided
with the distribution.
3. Neither the name Katharine Berry nor the names of any contributors
may be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY KATHARINE BERRY AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL KATHARINE BERRY OR CONTRIBUTORS
BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
THE POSSIBILITY OF SUCH DAMAGE.

`growlnotifierwin.cpp`:

Copyright (c) 2009

Greg Hendrickson (LordGregGreg Back). All rights reserved.

Redistribution and use in source and binary forms, with or
without modification, are permitted provided that the following
conditions are met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following
disclaimer in the documentation and/or other materials provided
with the distribution.
3. Neither the name Modular Systems nor the names of its contributors
may be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY MODULAR SYSTEMS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL MODULAR SYSTEMS OR CONTRIBUTORS
BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
THE POSSIBILITY OF SUCH DAMAGE.

`desktopnotifierlinux.cpp`:

Copyright (c) 2010 Discrete Dreamscape All rights reserved.

Redistribution and use in source and binary forms, with or
without modification, are permitted provided that the following
conditions are met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following
disclaimer in the documentation and/or other materials provided
with the distribution.
3. Neither the name Discrete Dreamscape nor the names of its contributors
may be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY DISCRETE DREAMSCAPE AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL DISCRETE DREAMSCAPE OR CONTRIBUTORS
BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
THE POSSIBILITY OF SUCH DAMAGE.

## Stream title display by Katharine Berry and Cinder Roxley

The telling of the radio's title in chat (`tell_stream_title` in
`crates/aurora-viewer/src/app.rs`) follows Firestorm's
`newview/streamtitledisplay.cpp`, which is not LGPL: its authors released it
under the 3-clause BSD licence. Its notice is kept here and above that
function:

Copyright (c) 2010 Katharine Berry All rights reserved.
Copyright (c) 2013 Cinder Roxley <cinder.roxley@phoenixviewer.com>

Redistribution and use in source and binary forms, with or
without modification, are permitted provided that the following
conditions are met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following
disclaimer in the documentation and/or other materials provided
with the distribution.
3. Neither the name Katharine Berry nor the names of any contributors
may be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY KATHARINE BERRY AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL KATHARINE BERRY OR CONTRIBUTORS
BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
THE POSSIBILITY OF SUCH DAMAGE.

## Chat bar command line by Modular Systems

The chat bar's commands (`crates/aurora-viewer/src/cmdline/`,
`app/chat_commands.rs`) are a port of Firestorm's
`newview/chatbar_as_cmdline.cpp`, which is not LGPL: Modular Systems released
it under the 3-clause BSD licence. Its notice is kept here and at the top of
`cmdline/mod.rs`. The LSL preprocessor
(`crates/aurora-viewer/src/ui/scripts/preprocessor/`), a port of
`newview/fslslpreproc.cpp`, is under the same notice, word for word, also
kept in
[PREPROCESSOR-LICENSE.txt](crates/aurora-viewer/assets/lsl/PREPROCESSOR-LICENSE.txt):

Copyright (c) 2010

Modular Systems All rights reserved.

Redistribution and use in source and binary forms, with or
without modification, are permitted provided that the following
conditions are met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following
disclaimer in the documentation and/or other materials provided
with the distribution.
3. Neither the name Modular Systems nor the names of its contributors
may be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY MODULAR SYSTEMS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL MODULAR SYSTEMS OR CONTRIBUTORS
BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
THE POSSIBILITY OF SUCH DAMAGE.

## Contact set windows by Cinder Roxley

The contact sets panel, the editor of a set and the "Add to contact set" list
(`crates/aurora-viewer/src/ui/people/sets.rs`, `ui/contacts.rs`,
`ui/contacts/set_editor.rs`, `ui/context.rs`, `ui/context/entries.rs`,
`world/contact_sets/notices.rs`) follow Firestorm's
`newview/fspanelcontactsets.cpp`, `fsfloatercontactsetconfiguration.cpp` and
`fsfloateraddtocontactset.cpp`, which are not LGPL: their author released
them under the Boost Software License, Version 1.0. Its notice, the same in
the three files, is kept here and at the top of `ui/people/sets.rs` and
`ui/contacts/set_editor.rs`:

(C) 2013 Cinder Roxley @ Second Life <cinder.roxley@phoenixviewer.com>

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.

## SMAA

The anti-aliasing of `crates/aurora-render/src/shaders/smaa.wgsl` is a WGSL port
of SMAA (<https://www.iryoku.com/smaa/>) as Firestorm ships it, and
`crates/aurora-render/src/smaa/area.bin` and `search.bin` are its precomputed
lookup textures. The full notice is in
[LICENSE-SMAA.txt](crates/aurora-render/src/smaa/LICENSE-SMAA.txt):

Copyright (C) 2013 Jorge Jimenez, Jose I. Echevarria, Belen Masia, Fernando
Navarro and Diego Gutierrez. MIT License (its authors state that the notice
need not be included in binary distributions; it is kept here all the same).

## Currency symbol by arminweatherwax

The symbol an OpenSim grid or region names in place of "L$"
(`crates/aurora-i18n/src/lib.rs`, followed by
`crates/aurora-viewer/src/app/buy_currency.rs`) follows Firestorm's
`llcommon/tea.cpp` and `tea.h`, which are not LGPL: their author released
them under the Boost Software License, Version 1.0. Its notice is kept here
and at the top of `crates/aurora-i18n/src/lib.rs`:

Copyright (C) 2012 arminweatherwax

Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.

## Apache License 2.0 code

The parts below are under the Apache License, Version 2.0
(<http://www.apache.org/licenses/LICENSE-2.0>; its text is also in
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md)). All of them are
changed: rewritten in WGSL and Rust.

- Screen space shadows of Bend Studio: Copyright 2023 Sony Interactive
  Entertainment.
- Spherical caps' intersection and cone specular occlusion of Filament:
  Copyright (C) 2018 The Android Open Source Project.
- Irradiance filtering of the Khronos glTF Sample Viewer, and the Khronos
  PBR Neutral tone mapper: by The Khronos Group and their contributors.
- The OpenXR set-up (`crates/aurora-render/src/xr_device.rs`), which follows
  `examples/vulkan.rs` of the openxrs crate, by Benjamin Saunders and its
  contributors (MIT OR Apache-2.0, used here under Apache-2.0).

## MIT notices

The code and data below are under the MIT License. Their copyright notices
are these, each with the permission notice that follows the list:

- XeGTAO: Copyright (C) 2016-2021, Intel Corporation
- AMD FidelityFX Super Resolution 3.1: Copyright (C) 2024 Advanced Micro
  Devices, Inc.
- BakingLab (the ACES fit): Copyright (c) 2016 MJP
- Tabler Icons: Copyright (c) 2020-2026 Paweł Kuna
- SLua keyword definitions (secondlife/lsl-definitions): Copyright (c) 2025
  Linden Research, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Tycho-2 Catalogue

The star table and the Milky Way map (`assets/stars/`) are made from the
Tycho-2 Catalogue under the BSD 2-Clause License
([LICENSE-TYCHO2.md](assets/stars/LICENSE-TYCHO2.md)):

Copyright 2000 Høg E., Fabricius C., Makarov V.V., Urban S., Corbin T.,
Wycoff G., Bastian U., Schwekendiek P., Wicenec A.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice,
   this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.

## Hammersley points

The Hammersley points of
`crates/aurora-render/src/shaders/probe_filter.wgsl` follow, through
Firestorm's `irradianceGenF.glsl` and `radianceGenF.glsl`, "Hammersley Points
on the Hemisphere" by Holger Dammertz
(<http://holger.dammertz.org/stuff/notes_HammersleyOnHemisphere.html>),
Creative Commons Attribution 3.0
(<https://creativecommons.org/licenses/by/3.0/>). Changed: translated to
WGSL, with an adapted interface.
