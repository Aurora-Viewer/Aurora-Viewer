# Notices — Aurora Viewer

Copyright © 2026 the Aurora Viewer contributors (the authors in the project's
Git history).

Aurora Viewer is free software: you can redistribute it and/or modify it under
the terms of the **GNU General Public License, version 3 or (at your option) any
later version** (see [LICENSE](LICENSE)). A modified version must keep these
notices, including where the viewer shows them in its About window, and say
that it was modified (sections 4 and 5 of the licence).

Craeton is one of the Aurora Viewer contributors, for code that the Git history
shows under another name: the owner's name on the link and menu cards of
scripts, the site shown on links and web pages, the saved objects kept per grid
and the check of an object before paying it, the viewer side of the web pages,
and the patches of the media plugins ("Media plugins" below).

The licence covers the code and Aurora's own assets (the third-party files
named under "Second Life viewer artwork" and "Bundled assets" keep their own
licences); it grants no right to the name
"Aurora Viewer" or to the Aurora logo as trademarks. What a modified version may
do with them is in [TRADEMARKS.md](TRADEMARKS.md).

Aurora Viewer is not provided, endorsed or supported by Linden Research, Inc.
("Linden Lab"), The Phoenix Firestorm Project, Inc. or the Alchemy Viewer
Project. Second Life® is a trademark of Linden Research, Inc.

## Code derived from the Second Life viewer, Firestorm and Alchemy

Many parts of this program are Rust ports of the Second Life viewer
(Copyright © Linden Research, Inc.), of the Firestorm viewer
(Copyright © The Phoenix Firestorm Project, Inc.) and of the Alchemy viewer
(Copyright © Alchemy Viewer Project and the authors its files name), mostly
distributed under the GNU Lesser General Public License, version 2.1 only.
Each ported file opens with the copyright notices and licences of the
original sources it ports or follows. The exceptions, code under another
licence, are named with their licence in the Licence column of "Authors of
the ported code" below, and their notices are kept in sections of their own
further down (the pose stand, the desktop notifications, the stream title
display, the chat bar's command line and the LSL preprocessor, the contact
set windows, the currency symbol of OpenSim grids, and the third-party code
that some of the sources carry).

These ports are modified versions of that code: the Aurora Viewer
contributors translated it from C++ to Rust and changed it, from October 2026
on. The date and the author of every change to a file are in the project's
Git history (<https://github.com/Aurora-Viewer/Aurora-Viewer>).

The interface texts of `crates/aurora-i18n/locales/` that follow those viewers
take their wording, in English and in its translations, from the same
sources' `skins/default/xui/` files (Copyright © Linden Research, Inc. and The
Phoenix Firestorm Project, Inc.; those files carry no notice of their own and
fall under the sources' LICENSE, LGPL 2.1). Each catalogue says so at its top.

As permitted by section 3 of the LGPL 2.1, the copy of that code included in
this program is distributed under the GNU General Public License, version 3 or
any later version. The original code remains available under the LGPL 2.1 from
its authors:

- Second Life viewer — <https://github.com/secondlife/viewer>
- Firestorm — <https://github.com/FirestormViewer/phoenix-firestorm>
- Alchemy — <https://github.com/AlchemyViewer/Alchemy>
- Megapahit — <https://github.com/megapahit/viewer>

The Second Life message template (`crates/aurora-msg/message_template.msg`) and
the avatar definition files (`crates/aurora-viewer/assets/character/`) come from
the Second Life viewer sources (originally LGPL 2.1).
The `character/bake/` subdirectory contains the same sources' TGA skin,
clothing and visibility masks, used by the local wearable preview (see
"Second Life viewer artwork" below for these images and the avatar meshes).
The Maya plug-in's ZIP bundles the same `avatar_skeleton.xml`, as does the
Blender extension, which retains its
provenance in `blender/aurora_live/SKELETON-NOTICE.txt`.

The settings table `docs/legacy-settings.csv` lists the settings of
Firestorm's `indra/newview/app_settings/settings.xml` and quotes, in its
`legacy_comment` column, each one's description as that file words it
(Copyright © Linden Research, Inc. and The Phoenix Firestorm Project, Inc.,
written by the authors of each setting; originally LGPL 2.1, distributed here
under GPL-3.0-or-later as described above).

The terrain alpha ramp (`crates/aurora-render/src/terrain_alpha_ramp.r8`) is the
decoded 256-square linear grayscale image from Firestorm's
`indra/newview/skins/default/textures/alpha_gradient_2d.j2c` (source revision
`003e22b6`), Copyright Linden Research, Inc., originally LGPL 2.1 and distributed
here under GPL-3.0-or-later as described above, or as "Second Life viewer
artwork" below says. Rows are retained top-down.

The RLVa command parser, restriction rules, inventory conventions and camera
behaviors in `crates/aurora-viewer/src/world/rlva/` and `world/rlva.rs` follow
Firestorm's `indra/newview/rlv*.cpp` and `rlv*.h`; the outfit link comparison in
`crates/aurora-net/src/outfits.rs` follows its `sync_inventory_folder`
(`indra/newview/llviewerinventory.cpp`) and `RlvPredIsEqualOrLinkedItem`
(`rlvcommon.cpp`): Copyright © 2009-2020 Kitty Barnett, originally LGPL 2.1, distributed here under
GPL-3.0-or-later as described above. `world/rlva/legacy_strings.rs` takes the
texts of RLVa's `skins/default/xui/*/rlva_strings.xml`, which have no
copyright line in their header: like the other headerless sources, they are
credited to Linden Research, Inc. and The Phoenix Firestorm Project, Inc.,
under the sources' LICENSE (LGPL 2.1). Other files apply the same restrictions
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
  and `assets/icons/Pathfinding_*.png`, unchanged copies of the Alchemy
  viewer's `skins/alchemy/textures/icons/` images of the same names, which
  the Alchemy Viewer Project changed from the Second Life viewer's
  `skins/default/textures/icons/` ones (recoloured, the badge in their corner
  removed). Alchemy ships them with the same artwork notice.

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

The Second Life viewer, Firestorm and Alchemy sources hold code written by other
viewer projects and by individual residents, who keep the copyright on it.
The ported parts of Aurora Viewer that follow their files are listed below
(a ported file names at its top the sources it follows; one that opens with
their original copyright notices is in a row of each author these name, which
a test checks, apart from Linden Lab's staff and Kitty Barnett's RLVa files,
credited above; code with a notice of another form, such as that of AMD's FSR,
is in the sections below),
with the authors named in those files' notices. Their code is originally
LGPL 2.1 (version 2.1 only) unless the Licence column says otherwise: LGPL
2.1 "or later", or another licence, whose notice is kept in a section of its
own below. All of it is distributed here under GPL-3.0-or-later as described
above.

| Original code (`indra/`) and its authors | Ported in (`crates/`) | Licence |
|---|---|---|
| MikkTSpace and Bevy MikkTSpace, altered vertex grouping and tangent generation — Copyright © 2011 Morten S. Mikkelsen and © 2017 The mikktspace Library Developers | `aurora-viewer/src/scene/tangents/frames/edges.rs`, `aurora-mesh/src/tangents.rs` and `tangents/` | [zlib and MIT notices](#mesh-tangent-generation) |
| Region tracker, `newview/alfloaterregiontracker.cpp` — Copyright © 2014 Alchemy Viewer Project, written by Drake Arconis and Cinder Roxley | `aurora-viewer/src/world/region_tracker.rs`, `ui/region_tracker.rs` | Originally LGPL 2.1 |
| Texture uploads resized and encoded by what they hold (colour, normal map, data), `llimagej2crs/alimagej2crs.cpp` of the Alchemy viewer (https://github.com/AlchemyViewer/Alchemy) — Copyright © 2026 Rye | `aurora-assets/src/j2k/encode.rs`, `import_texture.rs`, `resize.rs`; `aurora-j2k/src/encode.rs` | Originally LGPL 2.1 |
| Cursor moves and deletions by whole characters (grapheme clusters: an emoji with its selectors and joiners), `utf8str_step_grapheme_*` / `utf8str_grapheme_align_*` in `llcommon/llstring.cpp` and their use in `llui/lltexteditor.cpp` and `llui/lltextbase.cpp` of the Alchemy viewer (https://github.com/AlchemyViewer/Alchemy) — Copyright © 2026 Rye; `lltextbase.cpp` also Copyright © 2010-2016 Kitty Barnett | `aurora-viewer/src/ui/scripts/graphemes.rs`, `aurora-viewer/src/ui/scripts/indent.rs` | Originally LGPL 2.1 |
| Alchemy's pose files, `newview/bdfloaterposer.cpp`, `bdanimator.cpp` (Alchemy Viewer) — Copyright © 2018 NiranV Dean | `aurora-viewer/src/ik_edit/poser/legacy_pose.rs` | Originally LGPL 2.1 |
| Animation overrider, `newview/aoengine.cpp`, `aoengine.h`, `aoset.cpp`, `ao.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/ao/`, `ui/ao/`, `movement.rs`, `movement/water_walk.rs`, `world/friend_join.rs` | Originally LGPL 2.1 |
| Animation overrider (further files), `newview/aoengine.cpp`, `aoengine.h`, `ao.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/app/ao.rs`, `ui/ao.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| Animation explorer, `newview/animationexplorer.cpp` — Copyright © 2013 Zi Ree | `aurora-viewer/src/app/animation_explorer.rs`, `ui/animation_explorer.rs`, `world/animation_log.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| Particle editor, `newview/particleeditor.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/app/particle_editor.rs`, `build/particle_editor.rs`, `build/ui/particles.rs`, `scene/particles.rs`, `world/rlva/interaction_parity_tests.rs`, `world/rlva/policy.rs` | Originally LGPL 2.1 |
| Pie menu, `newview/piemenu.cpp` — Copyright © 2011 Zi Ree | `aurora-viewer/src/app.rs`, `ui/context.rs`, `ui/context/pie.rs`, `ui/surface_opacity.rs` | Originally LGPL 2.1 |
| Nearby chat, `newview/fsnearbychathub.cpp`, `fsfloaternearbychat.cpp` — Copyright © 2012 Zi Ree | `aurora-net/src/message_split.rs`, `session.rs`; `aurora-viewer/src/ui/chat.rs`, `ui/bars.rs`, `ui/people.rs`, `ui/chat/`, `app/gestures.rs`, `app/chat_commands.rs`, `world/bridge.rs`, `world/transcripts.rs`, `world/blocking.rs`, `world/mod.rs`, `world/rlva/chat.rs`, `app.rs`, `demo_muted_chat.rs`, `ui/bars/clock.rs`, `ui/emoji/recent.rs`, `ui/options/pages/chat.rs`, `world/rlva_selftest/cases_chat.rs`, `keybinds.rs`, `settings.rs`, `ui/bars/chat_bar.rs` | Originally LGPL 2.1 |
| Redirect chat channel messages, `newview/fsfloaterim.cpp` (`FS:Zi`, FIRE-24133) — Zi Ree | `aurora-viewer/src/app.rs`, `ui/chat.rs` | Originally LGPL 2.1 |
| Texture tab, `newview/fspanelface.cpp` — Copyright © 2024 Zi Ree | `aurora-viewer/src/build/ui/texture.rs`, `build/ui/alpha_follow.rs`, `build/ui/texture_drop.rs`, `build/contents_drop.rs` | Originally LGPL 2.1 |
| Face selection cycling, `newview/llviewermenu.cpp`, `LLToolsSelectNextPartFace` (`FS:Zi` contributions) — Zi Ree | `aurora-viewer/src/build/ui/mod.rs` | Originally LGPL 2.1 |
| Texture tab (further files), `newview/fspanelface.cpp`, `fspanelface.h` — Copyright © 2024 Zi Ree | `aurora-viewer/src/build/material_preview.rs`, `build/texture_copy.rs`, `build/ui/floaters.rs`, `build/ui/legacy_texture.rs`, `build/ui/mod.rs`, `build/ui/texture_preview.rs`, `ui/texture_picker.rs`, `ui/texture_picker/menu_tests.rs` | Originally LGPL 2.1 |
| Omnifilter and object message filter, `newview/omnifilterengine.cpp`, `omnifilterengine.h`, `omnifilter.cpp` — Copyright © 2025 Zi Ree | `aurora-viewer/src/omnifilter.rs`, `omnifilter/file.rs`, `omnifilter/tests.rs`, `ui/omnifilter.rs`, `world/omnifilter.rs`, `world/object_im_filter.rs`, `app.rs` | Originally LGPL 2.1 |
| Quick preferences, `newview/quickprefs.cpp` — Copyright © 2011 WoLf Loonie, © 2013 Zi Ree, © 2013 Ansariel Hiller, © 2013 Cinder Biscuits | `aurora-viewer/src/ui/quick_prefs.rs`, `ui/phototools.rs`, `ui/options/phototools.rs`, `app/phototools.rs`, `ui/environment.rs`, `world/eep_photo.rs`, `world/env_select.rs`, `world/eep_env.rs`, `snapshot/light.rs` | Originally LGPL 2.1 |
| Radar (further files), `newview/fsradar.cpp`, `fsradarentry.cpp`, `fspanelradar.cpp` — Copyright © 2013 Ansariel Hiller | `aurora-viewer/src/app/chat_commands.rs`, `ui/colors.rs`, `ui/context.rs`, `ui/minimap.rs`, `ui/people.rs`, `ui_sound.rs`, `world/bridge/services.rs`, `world/rlva/privacy.rs` | Originally LGPL 2.1 |
| Radar, `newview/fsradar.cpp`, `fsradarentry.cpp`, `fspanelradar.cpp` — Copyright © 2013 Ansariel Hiller; `fsradarlistctrl.cpp` — Copyright © 2011 Arrehn Oberlander | `aurora-net/src/bridge/query.rs`; `aurora-viewer/src/world/radar.rs`, `ui/people/radar.rs`, `ui/people/nearby.rs`, `world/friend_join.rs`, `world/worldmap.rs`, `app.rs`, `app/context_menu.rs` | Originally LGPL 2.1 |
| OpenSim UDP host bakes, `newview/lltexturefetch.cpp`, `newview/llvoavatar.cpp`, `newview/llviewertexture.cpp` — Firestorm `FS:Ansariel` OpenSim compatibility and Legacy Bake changes by Ansariel Hiller | `aurora-net/src/image_udp.rs`, `aurora-viewer/src/world/mod.rs`, `scene/textures.rs` | Originally LGPL 2.1 |
| Money tracker, `newview/fsmoneytracker.cpp` — Copyright © 2011 Arrehn Oberlander, © 2015 Ansariel Hiller | `aurora-viewer/src/ui/money_tracker.rs` | Originally LGPL 2.1 |
| Asset blacklist, `newview/fsassetblacklist.cpp`, `fsassetblacklist.h`, `fsfloaterassetblacklist.cpp` — Copyright © 2012 Wolfspirit Magic, © 2016 Ansariel Hiller | `aurora-viewer/src/world/derender.rs`, `aurora-viewer/src/world/partial_blocks.rs`, `ui/blacklist.rs` | Originally LGPL 2.1 |
| Common helpers, `newview/fscommon.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/build/new_defaults.rs`, `ui/chat.rs`, `ui/emoji/recent.rs`, `world/groups.rs` | Originally LGPL 2.1 |
| Avatar render settings, `newview/fsfloateravatarrendersettings.cpp` — Copyright © 2016 Ansariel Hiller | `aurora-viewer/src/ui/avatar_render_settings.rs` | Originally LGPL 2.1 |
| Money tracker (further files), `newview/fsmoneytracker.cpp` — Copyright © 2011 Arrehn Oberlander, © 2015 Ansariel Hiller | `aurora-viewer/src/ui/chat.rs`, `ui/money_tracker/aurora.rs`, `ui/money_tracker/legacy.rs` | Originally LGPL 2.1 |
| Asset blacklist (further files), `newview/fsassetblacklist.cpp` — Copyright © 2012 Wolfspirit Magic, © 2016 Ansariel Hiller | `aurora-viewer/src/app/animation_explorer.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| Common helpers (further files), `newview/fscommon.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-net/src/build.rs`; `aurora-viewer/src/app.rs`, `app/chat_commands.rs`, `app/inventory_drag.rs`, `build/mod.rs`, `build/selection_tests.rs`, `media/filter.rs`, `ui/chat/conv_menu.rs`, `ui/contacts.rs`, `ui/context.rs`, `ui/context/group_link_tests.rs`, `ui/conversation_log.rs`, `ui/people.rs`, `world/attention.rs` | Originally LGPL 2.1 |
| Group titles, `newview/fsfloatergrouptitles.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/app/group_titles.rs`, `ui/group_titles.rs`, `ui/mod.rs`, `world/region_titles.rs`, `world/rlva/interaction_parity_tests.rs`, `world/rlva/policy.rs` | Originally LGPL 2.1 |
| Standalone group floater, `newview/fsfloatergroup.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/demo_group.rs`, `ui/group_profile.rs`, `ui/group_profile/tests.rs`, `ui/widgets/cascade.rs` | Originally LGPL 2.1 |
| Place details, `newview/fsfloaterplacedetails.cpp` — Copyright © 2012 Ansariel Hiller | `aurora-viewer/src/app.rs`, `app/context_menu.rs`, `ui/chat.rs`, `ui/context.rs`, `ui/place_details.rs`, `ui/places.rs`, `world/place_details.rs`, `world/rlva/policy.rs` | Originally LGPL 2.1 |
| Partial inventory, `newview/fsfloaterpartialinventory.cpp` — Copyright © 2022 Ansariel Hiller | `aurora-viewer/src/ui/inventory.rs` | Originally LGPL 2.1 |
| Favorite wearables, `newview/fsfloaterwearablefavorites.cpp` — Copyright © 2018 Ansariel Hiller | `aurora-viewer/src/world/wearable_favorites.rs`, `ui/appearance/wearable_favorites.rs`, `app/wearable_favorites.rs` | Originally LGPL 2.1 |
| Stream title, `newview/fsfloaterstreamtitle.cpp` — Copyright © 2022 Ansariel Hiller; `streamtitledisplay.cpp` — Copyright © 2010 Katharine Berry, © 2013 Cinder Roxley | `aurora-viewer/src/stream_title.rs`, `ui/stream_title.rs`, `app.rs` | Originally LGPL 2.1; `streamtitledisplay.cpp`: BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Stream title display" below) |
| Desktop notifications, `newview/growlmanager.cpp` — Copyright © 2010 Katharine Berry; `growlnotifierwin.cpp` — Copyright © 2009 Greg Hendrickson (LordGregGreg Back); `desktopnotifierlinux.cpp` — Copyright © 2010 Discrete Dreamscape | `aurora-viewer/src/system_notify.rs`, `app/attention.rs`, `world/attention.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Desktop notifications" below) |
| Search, `newview/fsfloatersearch.cpp` — Copyright © 2012 Cinder Roxley | `aurora-net/src/search.rs`; `aurora-viewer/src/ui/search.rs`, `ui/search/details.rs`, `world/search.rs` | Originally LGPL 2.1 |
| Desktop notifications (further files), `newview/growlmanager.cpp` — Copyright © 2010 Katharine Berry | `aurora-viewer/src/world/mod.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Desktop notifications" below) |
| Search (further files), `newview/fsfloatersearch.cpp` — Copyright © 2012 Cinder Roxley | `aurora-net/src/session_search.rs`; `aurora-viewer/src/app.rs`, `grids.rs`, `ui/search/aurora.rs`, `ui/web_view.rs`, `world/names.rs` | Originally LGPL 2.1 |
| Avatar search menu, `newview/fsavatarsearchmenu.cpp` — Copyright © 2014 Ansariel Hiller | `aurora-viewer/src/ui/context.rs`, `ui/context/search_menu_tests.rs` | Originally LGPL 2.1 |
| Avatar menus and lists, `newview/fscontactsfriendsmenu.cpp`, `fsnamelistavatarmenu.cpp`, `fsradarmenu.cpp`, `fsscrolllistctrl.cpp`, `llui/fsregistrarutils.cpp` — Copyright © 2013-2015 Ansariel Hiller | `aurora-viewer/src/ui/context.rs`, `ui/avatar_marks.rs`, `ui/contacts.rs`, `ui/people.rs`, `ui/context/multi.rs`, `ui/context/entries.rs`, `ui/context/radar_menu_tests.rs`, `ui/area_search/selection.rs`, `ui/people/rows.rs`, `ui/people/nearby.rs`, `ui/people/radar.rs` | Originally LGPL 2.1 |
| Chat input, `newview/fsnearbychatcontrol.cpp` — Copyright © 2012 Zi Ree | `aurora-viewer/src/keybinds.rs`, `settings.rs`, `ui/bars/chat_bar.rs`, `ui/bars/dock.rs`, `ui/chat.rs`, `ui/chat/input.rs`, `ui/chat/shortcuts.rs`, `ui/chat/suggest.rs` | Originally LGPL 2.1 |
| Viewer data and object import, `newview/fsdata.cpp` — Copyright © 2011-2013 Techwolf Lupindo, portions © 2011 Wolfspirit Magic, © 2012 Ansariel Hiller; `fsfloaterimport.cpp` — Copyright © 2012-2013 Techwolf Lupindo | `aurora-viewer/src/app/about.rs`, `build/mod.rs` | Originally LGPL 2.1 |
| Autoreplace settings window, `newview/llfloaterautoreplacesettings.h` — Copyright © 2011 LordGregGreg Back | `aurora-viewer/src/autoreplace.rs`, `autoreplace/tests.rs`, `ui/options/pages/spelling.rs` | Originally LGPL 2.1 or later |
| Joint rotation manipulator, `newview/fsmaniprotatejoint.cpp`, `fsmaniprotatejoint.h` — Copyright © 2025 Beq Janus | `aurora-viewer/src/ik_edit/gizmo.rs`, `ik_edit/gizmo/tests.rs`, `ik_edit/poser/data.rs`, `ik_edit/poser/subjects.rs` | Originally LGPL 2.1 |
| Object export, `newview/daeexport.cpp` — Copyright © 2013 Latif Khalifa, with Cinder Biscuits; `fsexportperms.cpp` — Copyright © 2013 Cinder Biscuits | `aurora-viewer/src/build/export/`, `build/ui/export.rs`, `app/object_export.rs`, `world/inventory/actions.rs` | Originally LGPL 2.1 or later |
| Contact sets (further files), `newview/lggcontactsets.cpp` — Copyright © 2011 Greg Hendrickson (LordGregGreg Back) | `aurora-viewer/src/ui/hud.rs`, `ui/people/sheet.rs`, `world/mod.rs`, `world/names.rs`, `world/rlva/privacy.rs`, `world/status.rs` | Originally LGPL 2.1 or later |
| Contact set windows (further files), `newview/fspanelcontactsets.cpp` — Copyright © 2013 Cinder Roxley | `aurora-viewer/src/ui/people/sheet.rs` | Boost Software License 1.0, retained alongside this GPL-3.0-or-later adaptation (section "Contact set windows" below) |
| Contact sets, `newview/lggcontactsets.cpp` — Copyright © 2011 Greg Hendrickson (LordGregGreg Back); `fspanelcontactsets.cpp`, `fsfloatercontactsetconfiguration.cpp`, `fsfloateraddtocontactset.cpp` — Copyright © 2013 Cinder Roxley | `aurora-viewer/src/world/contact_sets.rs`, `world/contact_sets/`, `ui/contacts.rs`, `ui/contacts/`, `ui/people/sets.rs`, `ui/people/sets/`, `ui/context.rs`, `ui/context/entries.rs`, `ui/colors.rs` | `lggcontactsets.cpp`: originally LGPL 2.1 or later; Cinder Roxley's three files: Boost Software License 1.0, retained alongside this GPL-3.0-or-later adaptation (section "Contact set windows" below) |
| Poser, `newview/fsfloaterposer.cpp`, `fsposeranimator.cpp`, `fsjointpose.h`, `fsjointpose.cpp` — Copyright © 2024 Angeldark Raymaker | `aurora-viewer/src/ik_edit/poser.rs`, `ik_edit/poser/`, `scene/avatar_studio.rs` | Originally LGPL 2.1 |
| Area search, `newview/fsareasearch.cpp` — Copyright © 2012 Techwolf Lupindo | `aurora-viewer/src/app/area_search.rs`, `app/interest_list.rs`, `ui/area_search.rs`, `ui/area_search/`, `settings/area_search.rs`, `build/property_query.rs` | Originally LGPL 2.1 |
| Local mesh, `newview/vjlocalmesh.cpp` — Copyright © 2022 Vaalith Jinn | `aurora-viewer/src/blender_live/protocol.rs`, `aurora-viewer/src/imports/local.rs`, `aurora-viewer/src/imports/local/scene.rs`, `aurora-viewer/src/app/imports.rs` | Originally LGPL 2.1 |
| Poser (further files), `newview/fsfloaterposer.cpp`, `fsposeranimator.cpp` — Copyright © 2024 Angeldark Raymaker | `aurora-viewer/src/app.rs`, `camera/settings.rs`, `ik_edit/clip.rs`, `ik_edit/clip/together.rs` | Originally LGPL 2.1 |
| Area search (further files), `newview/fsareasearch.cpp` — Copyright © 2012 Techwolf Lupindo | `aurora-viewer/src/world/rlva/editing.rs`, `world/rlva/policy.rs`, `world/rlva/sitting.rs` | Originally LGPL 2.1 |
| Grids and SLURLs, `newview/fsgridhandler.cpp`, `fsslurl.cpp` — with modifications Copyright © 2012 arminweatherwax | `aurora-net/src/login.rs`; `aurora-viewer/src/grids.rs`, `slurl.rs`, `legacy_profile.rs`, `app/buy_currency.rs`, `app/external_links.rs`, `snapshot/profile.rs`, `world/inventory/actions.rs`, `world/legacy_lists.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| Media lists, `newview/floatermedialists.cpp` — Copyright © 2011 Sione Lomu | `aurora-viewer/src/media/filter.rs`, `ui/media_filter.rs` | Originally LGPL 2.1 |
| Simulator features, `newview/lfsimfeaturehandler.cpp` — Copyright © 2013 Liru Færs | `aurora-net/src/session.rs`, `types.rs`; `aurora-viewer/src/app.rs`, `app/buy_currency.rs`, `app/object_export.rs`, `build/mod.rs`, `grid_status.rs`, `grids.rs`, `slurl.rs`, `ui/avatar_welcome.rs`, `ui/chat/suggest.rs`, `ui/destinations.rs`, `world/inventory/actions.rs`, `world/mod.rs`, `world/radar.rs` | Originally LGPL 2.1 or later |
| Region settings of Aurora-Sim based grids, `newview/llpanelopenregionsettings.cpp` — Copyright © 2011 Patrick Sapinski, Matthew Beardmore | `aurora-net/src/open_region.rs`; `aurora-viewer/src/ui/region/opensim.rs` | Originally LGPL 2.1 |
| Interface sounds, `newview/fspanelpreferenceuisounds.cpp` — Copyright © 2026 Firestorm Viewer Project, written by PanteraPolnocy after ideas of Zi Ree | `aurora-viewer/src/ui_sound.rs`, `ui/options/pages/sound.rs` | Originally LGPL 2.1 |
| Avatar alignment (Compass, Face nearest avatar), `newview/fsfloateravataralign.cpp` — Copyright © 2026 Ayane Lyla, written by Chanayane (as its author line says) | `aurora-net/src/types.rs`; `aurora-viewer/src/avatar_align.rs`, `app/avatar_align.rs`, `ui/avatar_align.rs`, `world/body.rs` | Originally LGPL 2.1 |
| Chat bar command line, `newview/chatbar_as_cmdline.cpp` — Copyright © 2010 Modular Systems | `aurora-viewer/src/cmdline/`, `app/chat_commands.rs`, `camera/mod.rs`, `world/rlva/interaction_parity_tests.rs`, `world/rlva/policy.rs`, `world/rlva/sitting.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Chat bar command line" below) |
| LSL preprocessor, `newview/fslslpreproc.cpp`, `fslslpreproc.h` — Copyright © 2010 Modular Systems | `aurora-viewer/src/ui/scripts/preprocessor/`, `app/scripts.rs` | BSD-3-Clause, retained alongside this GPL-3.0-or-later adaptation (section "Chat bar command line" below) |
| Calculator, `llmath/llcalc.cpp`, `llcalcparser.h` — Copyright © 2008 Aimee Walton | `aurora-viewer/src/cmdline/calc.rs` | Originally LGPL 2.1 |
| Search and replace, `newview/llfloatersearchreplace.cpp` — Copyright © 2010-2013 Kitty Barnett | `aurora-viewer/src/ui/scripts/dialogs.rs`, `ui/scripts/focus.rs`, `ui/inventory/find.rs`, `ui/chat/find.rs`, `ui/find_shortcut.rs` | Originally LGPL 2.1 |
| Script recovery, `newview/llfloaterscriptrecover.cpp` — Copyright © 2011-2012 Kitty Barnett | `aurora-net/src/session/asset_imports.rs`, `types.rs`; `aurora-viewer/src/app/script_recovery.rs`, `ui/scripts/recovery.rs` | Originally LGPL 2.1 |
| RLVa visual effects, `newview/rlveffects.cpp`, `llvisualeffect.cpp`, `app_settings/shaders/class1/deferred/rlvF.glsl` — Copyright © 2018-2021 Kitty Barnett | `aurora-render/src/rlva.rs`, `rlva/overlay.rs`, `shaders/rlva.wgsl`; `aurora-viewer/src/world/rlva/effects.rs` | Originally LGPL 2.1 |
| Minimap world map overlay (Catznip, `[SL:KB] - Patch: World-MinimapOverlay`): the region's map tiles, `LLViewerRegion::getWorldMapTiles` in `newview/llviewerregion.cpp` and the tile overlay of `LLNetMap` in `newview/llnetmap.cpp` — by Kitty Barnett | `aurora-viewer/src/ui/map_tiles.rs`, `ui/minimap.rs` | Originally LGPL 2.1 |
| Wet look, drips and avatar splashes, `newview/rdwetlook.cpp`, `newview/rdwetdrip.cpp`, `newview/rdwatercontact.cpp`, `newview/rdwatersplash.cpp`, `app_settings/shaders/class1/deferred/rdWetLookF.glsl` (PyKat Resident's Radiance Viewer, ported with the author's permission) — Copyright © 2026 PyKat Resident | `aurora-viewer/src/scene/avatar_wet.rs`, `scene/avatar_drip.rs`, `scene/water_contacts.rs`; `aurora-render/src/shaders/object.wgsl`, `shaders/env.wgsl` | Originally LGPL 2.1 |
| Pose stand, `newview/fsfloaterposestand.cpp`, `fsfloaterposestand.h`, `fspose.cpp`, `fspose.h` — by Cinder Roxley | `aurora-viewer/src/pose_stand.rs`, `ui/pose_stand.rs`, `app/pose_stand.rs`, `app/avatar_health.rs`, `app.rs` | Beer-Ware Licence (Revision 42) |
| Contents delete confirmation, `newview/llinventoryfunctions.cpp` — Copyright (C) 2010 Linden Research, Inc.; `newview/llpanelobjectinventory.cpp`, `llui/llfolderview.cpp` — Copyright (C) 2026 Linden Research, Inc.; `newview/skins/default/xui/en/notifications.xml`, `newview/skins/default/xui/en/strings.xml` — Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc. | `aurora-viewer/src/build/ui/contents_delete.rs` | Originally LGPL 2.1 |
| Area search menu and block list menu, `newview/fsareasearchmenu.cpp`, `fsblocklistmenu.cpp`, `fspanelblocklist.cpp` — Copyright © 2014 Ansariel Hiller; radar window and console helpers, `newview/fsfloaterradar.cpp`, `fsconsoleutils.cpp` — Copyright © 2013 Ansariel Hiller | `aurora-viewer/src/ui/area_search.rs`, `ui/area_search/tests.rs`, `ui/people.rs`, `ui/people/blocked.rs`, `app.rs` | Originally LGPL 2.1 |
| Group chat blocks, `newview/exogroupmutelist.cpp`, `exogroupmutelist.h` — Copyright © 2012 Katharine Berry | `aurora-viewer/src/ui/contacts.rs`, `ui/context.rs`, `ui/group_profile/home.rs`, `world/groups.rs`, `world/mutes.rs` | Originally LGPL 2.1 |
| Group chat snoozes, the `FS:Ansariel` changes of `newview/llimview.cpp`, `llgroupactions.cpp` and `fsfloaterim.cpp` — original code by Kitty Barnett (Catznip viewer), adapted by Ansariel Hiller, with a patch by Sei Lisa | `aurora-viewer/src/world/groups.rs`, `ui/chat/snooze.rs` | Originally LGPL 2.1 |
| Progressive draw distance, the `FS:Ansariel` changes of `newview/llagent.cpp`, `llstartup.cpp` and `llviewerdisplay.cpp` — written by Techwolf Lupindo for Phoenix, ported to Firestorm by Ansariel Hiller, originally based on SpeedRez by Henri Beauchamp | `aurora-viewer/src/settings/draw_stepping.rs`, `app/draw_stepping.rs` | Originally LGPL 2.1 |
| LSL bridge script, `newview/fs_resources/EBEDD1D2-A320-43f5-88CF-DD47BBCA5DFB.lsltxt` — by Tozh Taurog, Arrehn Oberlander and Tonya Souther | `aurora-viewer/src/world/bridge/bridge.lsl`, `world/bridge/query.lsl`; `aurora-net/src/bridge/query.rs` | Originally LGPL 2.1 |
| The viewer side of the LSL bridge, `newview/fslslbridge.cpp`, `fslslbridge.h` — Copyright © 2011-2017 The Phoenix Firestorm Project, written by Tozh Taurog | `aurora-viewer/src/world/bridge.rs`; `aurora-net/src/bridge.rs` | Originally LGPL 2.1 |
| Selection and give beams, `newview/lggbeammaps.cpp`, `lggbeammaps.h` — Copyright © 2011 LordGregGreg Back | `aurora-viewer/src/world/beams.rs`, `demo_beams.rs` | WTFPL, version 2 (its notice asks for nothing to be kept) |
| Currency symbol of OpenSim grids, `llcommon/tea.cpp`, `tea.h` — Copyright © 2012 arminweatherwax | `aurora-i18n/src/lib.rs`; `aurora-viewer/src/app/buy_currency.rs` | Boost Software License 1.0, retained alongside this GPL-3.0-or-later adaptation (section "Currency symbol" below) |
| Irradiance filtering, `newview/app_settings/shaders/class2/interface/irradianceGenF.glsl`, derived there from the Khronos glTF Sample Viewer's `ibl_filtering.frag` (The Khronos Group), with the Hammersley points by Holger Dammertz | `aurora-render/src/shaders/probe_filter.wgsl` | Originally LGPL 2.1; the Sample Viewer's code Apache-2.0 (section "Apache License 2.0 code" below), the Hammersley points CC BY 3.0 (section "Hammersley points" below) |
| Khronos PBR Neutral tone mapper (The Khronos Group, KhronosGroup/ToneMapping), as `newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl` ships it | `aurora-render/src/shaders/post.wgsl`, `shaders/preview.wgsl` | Apache-2.0, retained alongside this GPL-3.0-or-later adaptation (section "Apache License 2.0 code" below) |
| ACES tone curve fitted by Stephen Hill, from `ACES.hlsl` of BakingLab (TheRealMJP/BakingLab, by MJP and David Neubelt) — Copyright © 2016 MJP, as `newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl` ships it | `aurora-render/src/shaders/post.wgsl` | MIT, retained alongside this GPL-3.0-or-later adaptation (section "MIT notices" below) |
| Physically based shading, `newview/app_settings/shaders/class1/deferred/deferredUtil.glsl`, `class1/interface/radianceGenF.glsl`, parts taken from Sascha Willems' Vulkan glTF PBR — Copyright © 2018 Sascha Willems | `aurora-render/src/shaders/common.wgsl`, `shaders/env.wgsl`, `shaders/object.wgsl`, `shaders/probe_filter.wgsl` | Originally LGPL 2.1; the parts by Sascha Willems MIT, retained alongside this GPL-3.0-or-later adaptation (section "Vulkan glTF PBR by Sascha Willems" below) |
| Physically based shading (further files), `newview/app_settings/shaders/class1/deferred/deferredUtil.glsl`, parts taken from Sascha Willems' Vulkan glTF PBR — Copyright © 2018 Sascha Willems | `aurora-render/src/shaders/rt_light.wgsl`; `aurora-viewer/src/scene/blend_order.rs` | Originally LGPL 2.1; the parts by Sascha Willems MIT, retained alongside this GPL-3.0-or-later adaptation (section "Vulkan glTF PBR by Sascha Willems" below) |
| Triplanar mapping of the PBR terrain, `newview/app_settings/shaders/class1/deferred/pbrterrainUtilF.glsl`, adapted there from Inigo Quilez' example shader — Copyright © 2015 Inigo Quilez | `aurora-render/src/shaders/env.wgsl`, `terrain_tests.rs` | Originally LGPL 2.1; Inigo Quilez' code MIT, retained alongside this GPL-3.0-or-later adaptation (section "Triplanar mapping by Inigo Quilez" below) |
| SMAA, as Firestorm ships it in `newview/app_settings/shaders/class1/deferred/SMAA.glsl` — Copyright © 2013 Jorge Jimenez, Jose I. Echevarria, Belen Masia, Fernando Navarro and Diego Gutierrez | `aurora-render/src/shaders/smaa.wgsl` | MIT, retained alongside this GPL-3.0-or-later adaptation (section "SMAA" below) |
| Contrast adaptive sharpening (AMD FidelityFX CAS, `ffx_cas.h`), the sharpening as `newview/app_settings/shaders/class1/deferred/CASF.glsl` ships it — Copyright © 2017-2019, 2021 Advanced Micro Devices, Inc.; Copyright © 2014 Michal Drobot | `aurora-render/src/shaders/post.wgsl`, `shaders/rlva_resolution.wgsl` | MIT, retained alongside this GPL-3.0-or-later adaptation (section "AMD FidelityFX CAS" below) |
| Meshoptimizer 1.3 vertex cache ordering, `vcacheoptimizer.cpp` as shipped in meshopt 0.7.0 — Copyright (c) 2016-2026 Arseny Kapoulkine | `aurora-assets/src/mesh/order16.rs`, `aurora-mesh/src/order.rs` and `order/lanes.rs` | MIT, retained alongside this GPL-3.0-or-later adaptation (section "Mesh triangle ordering" below) |

**Contributors to the sources.** The Linden files of these sources also hold
changes by Firestorm's and Alchemy's developers and by residents, marked in
the code with their tags (`<FS:Name>`, `[RLVa:KB]`, `[SL:KB]`, `<AW: …>`…)
or credited in the viewers' commit messages ("patch by", "original code by",
"ported from Phoenix by"). Their code is covered by the notices of the files
it sits in (Firestorm's changes: Copyright © The Phoenix Firestorm Project,
Inc.; Alchemy's: Copyright © Alchemy Viewer Project). Every Aurora file that
follows one of their changes names them in its notice block ("with changes
by"); they are listed here with what Aurora follows of their work and the
files that follow it.

| Original code's contributor and the changes Aurora follows | Followed in (`crates/`) | Licence |
|---|---|---|
| Alexie Birman (patch provided): rez under land group. Their changes to `newview/skins/default/xui/en/panel_preferences_firestorm.xml`, `newview/lltoolplacer.cpp`, `newview/fscommon.cpp` | `aurora-viewer/src/build/mod.rs`, `ui/options/pages/build.rs`, `world/groups.rs` | Originally LGPL 2.1 |
| AmyLynnLaville (`FS:Amy`): favorite wearables folders. Their changes to `newview/llwearableitemslist.cpp` | `aurora-viewer/src/ui/appearance/items.rs`, `ui/appearance/wearable_favorites.rs` | Originally LGPL 2.1 |
| Angeldark Raymaker: toolbar commands of the Poser (FIRE-30873) and to stop animations (FIRE-16256). Their changes to `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| Ansariel Hiller (`FS:Ansariel`, further changes): Quick preferences: maximum complexity (FIRE-19351), maximum avatars (FIRE-19352), hover height, look-at target, LOD step, personal lighting button; estate ban of a resident; muted group chats kept in the block list (FIRE-7455); fade of chat from beyond the say range (FIRE-3572); toolbar commands. Their changes to `newview/app_settings/quick_preferences.xml`, `newview/skins/default/xui/en/floater_quickprefs.xml`, `newview/llavataractions.cpp`, `newview/skins/default/xui/en/notifications.xml`, `newview/exogroupmutelist.cpp`, `newview/llviewerchat.cpp`, `newview/app_settings/commands.xml` | `aurora-viewer/src/app/land_moderation.rs`, `ui/colors.rs`, `ui/contacts.rs`, `ui/quick_prefs.rs`, `ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| Ansariel Hiller (`FS:Ansariel`) added the mesh creator field for export in Firestorm's `newview/llmeshrepository.h` | `aurora-mesh/src/header.rs`, `aurora-mesh/tests/common/plain.rs` | Originally LGPL 2.1 |
| Ansariel Hiller (`FS:Ansariel`): progressive draw distance port; optional legacy notification well and its Close All; teleport to landing point; group access kept; experiences tab on OpenSim; notecard search button; last amount paid; no confirmation to pay oneself; place traffic and area; protected folders; clearing teleport history; Teleport/Map/Profile buttons; empty folders hidden by filter; mini-map dragging; display name reset; filter kept on search clear; screenshot refresh button; avatar markers; place buttons under RLVa; pay message under @sendim; payment confirmation; screenshot without the window; My Suitcase icons; configurable columns; view reset button; small camera window; no Block for own objects; group chat snooze; snooze duration per group; typing chevron prefix; typing animation during emotes; typing indicator options; name tag typing and distance; name tag complexity; floating text fading; name tag distance and complexity; name tag distance colours; name tag Z-offset; chat button flashing; mini-map opacity; pick radius; double-click action; prim height filter; audio stream fading; friend list name options; L$ balance hiding; the (You) label; clock format choice; unread count in the window title; Show Friends Only (FIRE-20288); double-click on scripted objects (FIRE-1765); draw distance stepping port (after Henri Beauchamp's SpeedRez); upload cost toast (FIRE-10628); complexity in Inspect; parcel stream fading (FIRE-7032); payment confirmation threshold, none to self (FIRE-16092, FIRE-24208); private point-at fix (FIRE-949); optional region restart alert; stop animations keeping script permissions (FIRE-12148); turn to selected object option (FIRE-8039); grass and tree selection port (FIRE-7802); select only locked/copyable, group-owned (FIRE-17696, FIRE-14593, FIRE-304); group-owned selection option (FIRE-304); Buy click action only when modifiable (FIRE-5273); avatar marks (FIRE-1483); block report in nearby chat (FIRE-15746); walking backwards without turning (FIRE-1385); complete names of those invited (FIRE-7923); seconds in timestamps; IMs in the nearby log (FIRE-1086); legacy IM log names; collisions in chat and to scripts (FIRE-7563, FIRE-7567); experience log days expire (FIRE-21781); friends-only rule spares group chats (FIRE-14564); group chats wait for the mute list (FIRE-24171), muted starter (FIRE-13613); invitations to joined groups (FIRE-20385); mute all group chats (FIRE-1032); announce incoming IMs (FIRE-1399); 1 m self stare (FIRE-32882); look-at lines port (FIRE-16912); never muting oneself (FIRE-8540); script count and server version notices (FIRE-2184, FIRE-1384); auto reply once per conversation; global online status change (FIRE-17317); sit on away fix (FIRE-1568); @showloc rule for teleport offers; teleport offer shows its place (FIRE-6786); object IMs in the nearby chat log (FIRE-12590); OpenSim restart notices (RESTART_X_*); whole-word keywords (FIRE-15131); viewer-to-bridge requests, current form; mouselook options (FSEnableRightclickMenuInMouselook, FSScrollWheelExitsMouselook, FSMouselookCombatFeatures); graphic preset controls list (graphic_preset_controls.xml); graphic preset controls list; COF version sync as a coroutine; region sizes on OpenSim; OpenSimExtras service addresses (search, map, destination guide, avatar picker); legacy baking kept for OpenSim (Legacy Bake); advanced object tooltips (FIRE-694, FSAdvancedTooltips); double-click walk/teleport on scripted objects (FIRE-1765); legacy baking on OpenSim (AgentSetAppearance, cached bakes); the Exodus mouselook combat, IMs announced, stream fading, mouselook menu, chat flash, no turn to selection, letter keys to chat, snooze length; inventory over UDP for OpenSim; IMs by e-mail kept for OpenSim (FIRE-1071); mesh creator from the header (DAE export); parcel UUID in About Land; radian functions in calc (FIRE-14618); floating text fade distance (FIRE-17393); profiles over UDP kept for OpenSim; Pause Clouds button; environment quick selection lists; last amount paid kept (FIRE-16812); wear folder link label (FIRE-24262, FSUrlEntryWear); scroll list sort order kept; zoom time and smoothing in camera presets; UI sounds panel improvements; per-group snooze duration (FIRE-16343); turn to selected object (FIRE-8039); fly after teleport (FIRE-5127), crouch toggle (FIRE-1554); stream title display and announce to chat; display name notices optional (FIRE-3605); permission and agent parcel filters (FIRE-15755); agent parcel filter (FIRE-15755); payment confirmation, script count, simulator version and restart notices, collision messages; COF version sync as a coroutine; later windows of a floater group opened at the stored size; derender of an object (FIRE-6970, FIRE-6998) and of an avatar; frame rate in the status bar (FIRE-14482); delete links only in Replace links (FIRE-17695); no flash for a dropped group invitation. Their changes to `llui/llfloater.cpp`, `newview/llviewerdisplay.cpp`, `newview/llfloaterland.cpp`, `newview/llpreviewnotecard.cpp`, `newview/llfloaterpay.cpp`, `newview/llpanelplaceinfo.cpp`, `newview/llinventorybridge.cpp`, `newview/llpanelteleporthistory.cpp`, `newview/llpanelplaces.cpp`, `newview/llpanellandmarks.cpp`, `newview/llnetmap.cpp`, `newview/llfloaterdisplayname.cpp`, `newview/llpanelmaininventory.cpp`, `newview/llfloaterreporter.cpp`, `newview/llviewerfoldertype.cpp`, `newview/llfloaterinspect.cpp`, `newview/llfloatercamera.cpp`, `newview/lltoastnotifypanel.cpp`, `newview/fsfloaterim.cpp`, `newview/fsnearbychathub.cpp`, `newview/skins/default/xui/en/panel_preferences_chat.xml`, `newview/llvoavatar.cpp`, `newview/llhudtext.cpp`, `newview/llimview.cpp`, `newview/llfloaterpreference.cpp`, `newview/llfloatermap.cpp`, `newview/llviewerobjectlist.cpp`, `newview/llvieweraudio.cpp`, `newview/fsfloatercontacts.cpp`, `newview/skins/default/xui/en/menu_hide_navbar.xml`, `llui/llurlentry.cpp`, `newview/llstatusbar.cpp`, `newview/llchiclet.cpp`, `newview/llviewercontrol.cpp`, `newview/lltoolpie.cpp`, `newview/llagent.cpp`, `newview/llassetuploadresponders.cpp`, `newview/llagentcamera.cpp`, `newview/llviewermessage.cpp`, `newview/lltoolselect.cpp`, `newview/lltoolplacer.cpp`, `newview/llselectmgr.cpp`, `newview/llpanelpermissions.cpp`, `newview/llmutelist.cpp`, `newview/llavataractions.cpp`, `newview/lllogchat.cpp`, `newview/llexperiencelog.cpp`, `newview/llimprocessing.cpp`, `newview/llhudeffectlookat.cpp`, `newview/fsfloaternearbychat.cpp`, `newview/fskeywords.cpp`, `newview/fslslbridge.cpp`, `newview/app_settings/settings.xml`, `newview/app_settings/graphic_preset_controls.xml`, `newview/llappearancemgr.cpp`, `newview/lfsimfeaturehandler.cpp`, `newview/llviewertexlayer.cpp`, `newview/llagentwearables.cpp`, `newview/llviewerinventory.cpp`, `newview/llmeshrepository.cpp`, `llmath/llcalcparser.h`, `newview/llavatarpropertiesprocessor.cpp`, `floater_phototools.xml`, `llui/llscrolllistctrl.cpp`, `newview/llpresetsmanager.cpp`, `newview/fspanelpreferenceuisounds.cpp`, `newview/llviewerdisplayname.cpp`, `newview/fsareasearch.cpp`, `newview/llviewermenu.cpp`, `newview/llfloaterlinkreplace.cpp`, `newview/llsyswellwindow.cpp` | `aurora-assets/src/mesh.rs`; `aurora-net/src/bridge.rs`, `caps.rs`, `inventory/operations.rs`, `local_bakes.rs`, `outfits.rs`, `outfits/categories.rs`, `profile.rs`, `region_restart.rs`, `session.rs`, `session/account.rs`, `session/asset_imports.rs`, `session/inventory_udp.rs`, `session/wearable_save.rs`, `session_land.rs`, `types.rs`, `user_info.rs`; `aurora-viewer/src/app.rs`, `app/area_search.rs`, `app/attention.rs`, `app/derender.rs`, `app/double_click.rs`, `app/draw_stepping.rs`, `app/imports.rs`, `app/inspect.rs`, `app/parcel_music.rs`, `app/pay.rs`, `app/pointing.rs`, `app/region_restart.rs`, `app/reset_skeleton.rs`, `app/selection_turn.rs`, `autopilot.rs`, `build/mod.rs`, `build/selection_tests.rs`, `build/shapes.rs`, `build/ui/general.rs`, `build/ui/tools.rs`, `camera/settings.rs`, `cmdline/calc.rs`, `demo_floating_text.rs`, `graphics_presets.rs`, `graphics_presets/saved.rs`, `hover_tips.rs`, `interaction.rs`, `keywords.rs`, `local_bakes.rs`, `scene/inspect.rs`, `screen_rate.rs`, `settings.rs`, `settings/area_search.rs`, `settings/draw_stepping.rs`, `slapp.rs`, `snapshot/light.rs`, `ui/area_search/table.rs`, `ui/avatar_marks.rs`, `ui/bars.rs`, `ui/bars/clock.rs`, `ui/bars/islands.rs`, `ui/chat.rs`, `ui/chat/conversation_options.rs`, `ui/chat/plain.rs`, `ui/chat/flash.rs`, `ui/chat/snooze.rs`, `ui/chat/typing.rs`, `ui/colors.rs`, `ui/contacts.rs`, `ui/context/entries.rs`, `ui/context/multi.rs`, `ui/controls.rs`, `ui/display_name.rs`, `ui/hud.rs`, `ui/inspect/details.rs`, `ui/inspect/mod.rs`, `ui/inventory.rs`, `ui/inventory/context_catalog.rs`, `ui/inventory/dialogs.rs`, `ui/inventory/replace_links.rs`, `ui/inventory/tree.rs`, `ui/land/access.rs`, `ui/land/mod.rs`, `ui/land/options.rs`, `ui/land/overview.rs`, `ui/land/sections.rs`, `ui/minimap.rs`, `ui/minimap/prims.rs`, `ui/nameplate.rs`, `ui/nameplate/paint.rs`, `ui/notifications.rs`, `ui/options/pages/avatars.rs`, `ui/options/pages/chat.rs`, `ui/options/pages/confirmations.rs`, `ui/options/pages/controls.rs`, `ui/options/pages/layout.rs`, `ui/options/pages/sound.rs`, `ui/pay.rs`, `ui/pay/terminal.rs`, `ui/place_details.rs`, `ui/places.rs`, `ui/places/aurora.rs`, `ui/quick_prefs.rs`, `ui/report_abuse.rs`, `ui/surface_opacity.rs`, `ui/widgets/cascade.rs`, `ui/widgets/cascade_tests.rs`, `ui_sound.rs`, `world/avatar_marks.rs`, `world/blocking.rs`, `world/body.rs`, `world/calls.rs`, `world/chat_log/format.rs`, `world/chat_log/import.rs`, `world/chat_log/names.rs`, `world/collisions.rs`, `world/derender.rs`, `world/experience_log.rs`, `world/friends_only.rs`, `world/groups.rs`, `world/im_announce.rs`, `world/inventory/actions.rs`, `world/lookat.rs`, `world/mod.rs`, `world/mutes.rs`, `world/notifications.rs`, `world/region_alerts.rs`, `world/region_restart.rs`, `world/status.rs`, `world/teleport_invites.rs`, `world/transcripts.rs` | Originally LGPL 2.1 |
| Ansariel Hiller (`FS:Ansariel`): selection and total counts in the delete confirmation, including `newview/llinventoryfunctions.cpp` and `newview/skins/default/xui/en/strings.xml` | `aurora-viewer/src/build/ui/contents_delete.rs` | Originally LGPL 2.1 |
| Arcane Portal (patch provided): improved inspect figures; improved inspect floater (FIRE-21793). Their changes to `newview/llfloaterinspect.cpp` | `aurora-viewer/src/app/inspect.rs`, `scene/inspect.rs`, `ui/inspect/details.rs`, `ui/inspect/mod.rs` | Originally LGPL 2.1 |
| Armin Weatherwax (Kokua, `FS:AW`): private lookat; OpenSim guide URL; OpenSim welcome pack URL; private point-at (from Kokua); private look-at (from Kokua); OpenSim limits in refreshLimits; OpenSim object height limit; OpenSim hollow and hole limits (opensim-limits); god mode menu colour on every grid but Second Life's beta grid (from Kokua). Their changes to `newview/llhudeffectlookat.cpp`, `newview/llfloaterdestinations.cpp`, `newview/llfloateravatarwelcomepack.cpp`, `newview/llagentcamera.cpp`, `newview/llworld.cpp`, `llmath/llvolume.cpp`, `llmath/xform.h`, `newview/llviewerwindow.cpp` | `aurora-net/src/open_region.rs`; `aurora-prim/src/volume/mod.rs`; `aurora-viewer/src/app/pointing.rs`, `build/grab.rs`, `build/manip.rs`, `build/mod.rs`, `theme.rs`, `ui/avatar_welcome.rs`, `ui/destinations.rs`, `ui/lookat_targets.rs`, `world/home.rs`, `world/lookat.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| Arrehn Oberlander (`FS:AO`, NaCl viewer): fly override; sit when away; align tool backport; texture lag protection (FIRE-713); anti-spam framework import; private local look-at (FIRE-1452); always fly (FIRE-729); radar chat channel; Invisible status (global online status); quit after being away; script info request (FIRE-3405); import of Kokua's god mode menu colour on every grid but Second Life's beta grid. Their changes to `newview/llagent.cpp`, `newview/skins/default/xui/en/panel_preferences_general.xml`, `newview/qtoolalign.cpp`, `newview/llvovolume.cpp`, `newview/NACLantispam.cpp`, `newview/llagentcamera.cpp`, `newview/fsradar.cpp`, `newview/llviewercontrol.cpp`, `newview/llappviewer.cpp`, `newview/llavataractions.cpp`, `newview/skins/default/xui/en/panel_preferences_firestorm.xml`, `newview/app_settings/settings.xml`, `newview/llviewerwindow.cpp` | `aurora-net/src/bridge/query.rs`; `aurora-viewer/src/build/align.rs`, `scene/surface_area.rs`, `settings.rs`, `theme.rs`, `ui/bars.rs`, `ui/fly_override.rs`, `ui/options/pages/chat.rs`, `ui/options/pages/protections.rs`, `world/anti_spam.rs`, `world/lookat.rs`, `world/mod.rs`, `world/radar.rs`, `world/status.rs` | Originally LGPL 2.1 |
| Beq Janus (`FS:Beq`): teleport history time zone; changed-setting marker and filter; sounds auto-unmute (FIRE-30947); friends only: toolbar, cancel on teleport (FIRE-20977); focus lock, free aim (FIRE-16728), focal point (FIRE-32023); DAE export single UV map; physics shape in edit; mesh information, LOD in edit (FIRE-21445); avatar turn speed (FIRE-29851); manual environment transition time (FIRE-29926); inviter named in the ignored ad-hoc notice (FIRE-21385); focus lock and focus point; layer data size estimate (FIRE-35987); OpenSim grid status feed (FIRE-30562); physics presets, LOD suffixes, LOD material subsets; LOD suffix presets, My preset; physics shape presets (cube, hexagon); configurable LOD suffixes; bakes on mesh on OpenSim; optional timestamps in snapshot names (FIRE-35391); OpenSim grid status feed from OpenSimExtras; hypergrid address from GridURL, also in place links (FIRE-10549); toolbar commands; UDP profiles restored for OpenSim; configurable LOD suffixes (sLODSuffix); Friends Only kept after teleport (FIRE-20977); focus point options (FIRE-16728, FIRE-32023); colours of the frame rate in the status bar; delete links only in Replace links (FIRE-17695); a region's own prim sizes on OpenSim (FIRE-29279). Their changes to `newview/llpanelteleporthistory.cpp`, `newview/llfloatersettingsdebug.cpp`, `newview/llviewermenu.cpp`, `newview/pipeline.cpp`, `newview/daeexport.cpp`, `newview/llviewerwindow.cpp`, `newview/llpanelobject.cpp`, `newview/llvoavatar.cpp`, `newview/llenvironment.cpp`, `newview/llimview.cpp`, `llimage/llimagej2c.cpp`, `newview/llfloatergridstatus.cpp`, `newview/llmodelpreview.cpp`, `newview/llfloatermodelpreview.cpp`, `newview/llagent.cpp`, `newview/llvoavatarself.cpp`, `newview/lfsimfeaturehandler.cpp`, `newview/llpanelprofile.cpp`, `llprimitive/lldaeloader.cpp`, `newview/llstatusbar.cpp`, `newview/app_settings/settings.xml`, `newview/skins/default/xui/en/panel_snapshot_local.xml`, `newview/llfloaterlinkreplace.cpp`, `newview/llagentui.cpp`, `newview/app_settings/commands.xml` | `aurora-assets/src/j2k.rs`; `aurora-net/src/local_bakes.rs`, `profile.rs`, `session.rs`, `types.rs`; `aurora-viewer/src/app/audio_mute.rs`, `app/derender.rs`, `app/dof.rs`, `build/export/mod.rs`, `build/mod.rs`, `build/ui/mesh.rs`, `dof.rs`, `grid_status.rs`, `imports/files.rs`, `imports/files/lods.rs`, `imports/mesh.rs`, `imports/ui/mesh_panel/cards.rs`, `local_bakes.rs`, `scene/mesh_inspection.rs`, `screen_rate.rs`, `settings.rs`, `slurl.rs`, `snapshot/mod.rs`, `ui/bars.rs`, `ui/bars/islands.rs`, `ui/debug_settings.rs`, `ui/inventory/replace_links.rs`, `ui/options/pages/controls.rs`, `ui/options/pages/graphics.rs`, `ui/options/pages/sound.rs`, `ui/places.rs`, `ui/places/model.rs`, `ui/snapshot.rs`, `ui/toolbar/catalogue.rs`, `world/body.rs`, `world/eep_env.rs`, `world/friends_only.rs`, `world/groups.rs`, `world/tphistory.rs` | Originally LGPL 2.1 |
| Chalice Yao (NaCl viewer): improved inspect figures; improved inspect floater (FIRE-21793); graphics crasher protection; anti-spam; mouselook zoom (_NACL_MLFovValues); right-button + wheel zoom in mouselook; crouch toggle (FIRE-1554). Their changes to `newview/llfloaterinspect.cpp`, `newview/llvovolume.cpp`, `newview/NACLantispam.cpp`, `newview/lltoolcomp.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/app/inspect.rs`, `camera/mouselook_zoom.rs`, `camera/settings.rs`, `scene/inspect.rs`, `scene/surface_area.rs`, `ui/inspect/details.rs`, `ui/inspect/mod.rs`, `ui/options/pages/controls.rs`, `world/anti_spam.rs` | Originally LGPL 2.1 |
| Chanayane (`FS:Chanayane`): camera roll from Alchemy; toolbar commands of the avatar alignment. Their changes to `newview/llfloatercamera.cpp`, `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/controls.rs`, `ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| Chaser Zaks (`FS:Chaser`): texture UUID field; look-at target limit (FIRE-23524); look-at target distance limit ("Care of Chaser Zaks"); textures applied by UUID in the picker (FIRE-14230; FIRE-24113). Their changes to `newview/lltexturectrl.cpp`, `newview/llagentcamera.cpp`, `newview/llhudeffectlookat.cpp` | `aurora-viewer/src/app.rs`, `ui/texture_picker.rs`, `wearable_editor.rs`, `world/lookat.rs` | Originally LGPL 2.1 |
| Cinder Roxley (`FS:CR`, further changes): region-local positions in place links on OpenSim (FIRE-8063); toolbar commands. Their changes to `newview/llagentui.cpp`, `newview/app_settings/commands.xml` | `aurora-viewer/src/slurl.rs`, `ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| Christopher Colosi: OpenSim multi-currency (currency-base-uri, currency); OpenSim multi-currency; OpenSim multi-currency support. Their changes to `newview/lfsimfeaturehandler.cpp` | `aurora-net/src/session.rs`, `types.rs`; `aurora-viewer/src/app/buy_currency.rs` | Originally LGPL 2.1 |
| Cinder Roxley (`FS:CR`, Alchemy viewer): predictive name completion; saved stream URLs; own attachments with RLVa; member list export; original improved inspect code; phantom prim opacity; build decimal precision; Conversations on offline messages; chat history format options; timestamp options; friend and Linden colours; contact set dot colours; Milkshake-style radar alerts; radar names by distance; flash on messages and script dialogs (FIRE-11865); undeformer id setting; rezplat size limit; upload payment toast option (FIRE-10628); original inspect floater code (FIRE-21793); build tool decimal precision; grass and tree selection (FIRE-6934); Copy Keys of root or prims (FIRE-2423); archetype XML save dialog (FIRE-8893); conversation log lifetime; per-grid chat log folders (FIRE-7343); asset blacklist obfuscation; conversations open on offline messages; per-grid account folders; flash on script dialogs; region tracker; teleport back SLURL notice; Resident name toggle (FIRE-6659); mini-map object colours (FIRE-1846); Aurora-Sim region settings (DispatchOpenRegionSettings); Aurora-Sim region settings and limits; no camera reset on movement (FIRE-8798); variable region sizes (FIRE-8046); simplified LLSyntaxIdLSL and LLKeywords; legacy search action on teleport; IM window on offline messages; stream list import and export; OpenSim export permission (PERM_EXPORT); terrain patches of var regions (32-bit patch ids); name prediction option (FSChatbarNamePrediction, FIRE-3192); map tiles of variable size regions, V3 port (FIRE-13902); name colours by relation (FIRE-1061); contact sets in People. Their changes to `newview/fsnearbychathub.cpp`, `newview/llpanellandaudio.cpp`, `newview/llviewermenu.cpp`, `newview/llpanelgrouproles.cpp`, `newview/llfloaterinspect.cpp`, `newview/llviewerobjectlist.cpp`, `newview/llpanelface.cpp`, `newview/llimview.cpp`, `newview/fschathistory.cpp`, `newview/fsfloaterim.cpp`, `newview/fsfloaternearbychat.cpp`, `newview/llviewerchat.cpp`, `newview/llnetmap.cpp`, `newview/fsradar.cpp`, `newview/llimprocessing.cpp`, `newview/chatbar_as_cmdline.cpp`, `newview/llassetuploadresponders.cpp`, `newview/llpanelobject.cpp`, `newview/lltoolplacer.cpp`, `newview/llpanelpermissions.cpp`, `newview/llvoavatar.cpp`, `newview/llconversationlog.cpp`, `llfilesystem/lldir.cpp`, `newview/fsassetblacklist.cpp`, `newview/llscriptfloater.cpp`, `newview/alfloaterregiontracker.cpp`, `newview/llviewermessage.cpp`, `llmessage/llcachename.cpp`, `newview/llfloaterregioninfo.cpp`, `newview/llagentcamera.cpp`, `newview/llsyntaxid.cpp`, `newview/llstartup.cpp`, `llinventory/llpermissionsflags.h`, `llmessage/patch_code.cpp`, `newview/app_settings/settings.xml`, `newview/llviewerregion.cpp`, `newview/llpanelpeople.cpp`, `newview/skins/default/xui/en/panel_people.xml` | `aurora-net/src/build.rs`, `estate.rs`, `lsl_syntax.rs`, `open_region.rs`, `session.rs`, `session/estate.rs`, `terrain.rs`; `aurora-viewer/src/app.rs`, `app/attention.rs`, `app/avatar_health.rs`, `app/chat_commands.rs`, `app/imports.rs`, `app/inspect.rs`, `build/mod.rs`, `build/shapes.rs`, `build/ui/general.rs`, `build/ui/mod.rs`, `build/ui/object.rs`, `build/ui/tools.rs`, `camera/mod.rs`, `camera/settings.rs`, `lsl_keywords.rs`, `scene/inspect.rs`, `settings.rs`, `settings/stream_list.rs`, `ui/chat/conversation_options.rs`, `ui/chat/plain.rs`, `ui/chat/suggest.rs`, `ui/chat/workspace.rs`, `ui/colors.rs`, `ui/context/entries.rs`, `ui/group_profile/admin_members.rs`, `ui/group_profile/members.rs`, `ui/inspect/details.rs`, `ui/inspect/mod.rs`, `ui/land/sections.rs`, `ui/land/sound.rs`, `ui/map_tiles.rs`, `ui/minimap.rs`, `ui/minimap/prims.rs`, `ui/nameplate.rs`, `ui/options/pages/build.rs`, `ui/options/pages/chat.rs`, `ui/people.rs`, `ui/people/radar.rs`, `world/appearance_xml.rs`, `world/attention.rs`, `world/chat_log/conversations.rs`, `world/chat_log/place.rs`, `world/derender.rs`, `world/groups.rs`, `world/legacy_lists.rs`, `world/mod.rs`, `world/names.rs`, `world/objects.rs`, `world/omnifilter.rs`, `world/region_tracker.rs`, `world/social.rs` | Originally LGPL 2.1 |
| Cron Stardust (patch provided): area search columns, zoom to. Their changes to `newview/fsareasearch.cpp` | `aurora-viewer/src/app/area_search.rs` | Originally LGPL 2.1 |
| Dan Threebeards (patch provided): exact position copy (FIRE-12659). Their changes to `newview/llpanelobject.cpp` | `aurora-viewer/src/build/ui/object.rs` | Originally LGPL 2.1 |
| Darl (Second Life viewer, `FS:Darl`): mute list fallback to its cached copy; restart cancellation announced on the channel. Their changes to `newview/llmutelist.cpp`, `newview/llviewermessage.cpp` | `aurora-net/src/region_restart.rs`; `aurora-viewer/src/world/mutes.rs` | Originally LGPL 2.1 |
| Drake Arconis (Alchemy viewer): region tracker, with its toolbar command. Their changes to `newview/alfloaterregiontracker.cpp`, `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/toolbar/catalogue.rs`, `world/mod.rs`, `world/region_tracker.rs` | Originally LGPL 2.1 |
| Gaia Clary (Second Life viewer, commits `3ca4bf1ac0` and `f7694d2a13`): the rotation of a collision volume in a glTF file's skin, in the skeleton's own order. Their changes to `newview/gltf/llgltfloader.cpp` | `aurora-assets/src/import_mesh/gltf_skin.rs`, `aurora-assets/src/import_mesh/parity_tests.rs` | Originally LGPL 2.1 |
| Greatfox Snowpaw (patch provided): one option per chat type key (FIRE-14973). Their changes to `newview/fsnearbychatcontrol.cpp` | `aurora-viewer/src/keybinds.rs` | Originally LGPL 2.1 |
| HadetTheUndying (Megapahit viewer#23): over-the-shoulder camera mode, its settings and preferences | `aurora-viewer/src/camera/mod.rs`, `camera/settings.rs`, `ui/options/pages/camera.rs` | Originally LGPL 2.1 |
| Hecklezz (`FS:TJ`): hidden help buttons; Conversations opacity; SL Marketplace menu entry; folder from selection on recent tabs (FIRE-35996); group search maturity; crosshair hidden without depth of field; CEF cache purge thread; group search maturity (FSSearchGroupMaturity); minimap tiles of OpenSim regions over 256 m. Their changes to `llui/llfloater.cpp`, `newview/fsfloaterimcontainer.cpp`, `newview/llviewermenu.cpp`, `newview/llinventorybridge.cpp`, `newview/fsfloatersearch.cpp`, `newview/pipeline.cpp`, `newview/llappviewer.cpp`, `newview/llnetmap.cpp`, `newview/app_settings/settings.xml` | `aurora-net/src/search.rs`; `aurora-viewer/src/dof.rs`, `media/cef_cache.rs`, `settings.rs`, `ui/marketplace.rs`, `ui/minimap.rs`, `ui/options/pages/layout.rs`, `ui/surface_opacity.rs`, `ui/widgets/title_buttons.rs`, `world/inventory/actions.rs`, `world/search.rs` | Originally LGPL 2.1 |
| Henri Beauchamp (Second Life viewer, commit `2f452d06e6`): text fonts before the emoji font for the symbols of scripted dialogs. Their changes to `llrender/llfontfreetype.cpp`, `llcommon/llstring.cpp` | `aurora-viewer/src/ui/emoji.rs` | Originally LGPL 2.1 |
| Holy Gavenkrantz (`FS:HG`): moderator name and text styles; enter-only radar reports; bandwidth command (FIRE-6340, FIRE-6567); optional gesture completion (FIRE-2716); the bandwidth row of Quick preferences brought back (FIRE-6340). Their changes to `newview/fschathistory.cpp`, `newview/fsradar.cpp`, `newview/chatbar_as_cmdline.cpp`, `newview/app_settings/settings.xml`, `newview/skins/default/xui/en/floater_quickprefs.xml` | `aurora-viewer/src/cmdline/mod.rs`, `settings.rs`, `ui/chat/conversation_options.rs`, `ui/chat/plain.rs`, `ui/options/pages/chat.rs`, `ui/people/radar.rs`, `ui/quick_prefs.rs` | Originally LGPL 2.1 |
| Ima Mechanique: LSL syntax served by the region. Their changes to `newview/llsyntaxid.cpp` | `aurora-net/src/lsl_syntax.rs`; `aurora-viewer/src/lsl_keywords.rs` | Originally LGPL 2.1 |
| JogiTE Clip (patch provided): camera kept after teleport; preferences checkbox for FSResetCameraOnTP. Their changes to `newview/skins/default/xui/en/panel_preferences_move.xml` | `aurora-viewer/src/camera/settings.rs`, `ui/options/pages/camera.rs` | Originally LGPL 2.1 |
| Kadah Coba (`FS:KC`, further changes): keyword colour of a chat line. Their changes to `newview/llviewerchat.cpp` | `aurora-viewer/src/ui/colors.rs` | Originally LGPL 2.1 |
| Kitty Barnett (Catznip viewer, `SL:KB`, `RLVa:KB`, further changes): several residents in one parcel or estate action; drops on locked attachments; mini-map colours under @shownames; hidden region in place links under @showloc. Their changes to `newview/llavataractions.cpp`, `newview/lltooldraganddrop.cpp`, `newview/llpanelobjectinventory.cpp`, `newview/llnetmap.cpp`, `newview/llslurl.cpp`, `newview/skins/default/xui/en/notifications.xml` | `aurora-viewer/src/app/land_moderation.rs`, `build/contents_drop.rs`, `slurl.rs`, `ui/colors.rs` | Originally LGPL 2.1 |
| Jonathan Yap: region restart countdown (seconds, region name, cancellation); graphics presets (LLPresetsManager); camera presets. Their changes to `newview/llviewermessage.cpp`, `newview/llpresetsmanager.cpp` | `aurora-net/src/region_restart.rs`; `aurora-viewer/src/camera/presets.rs`, `graphics_presets/saved.rs` | Originally LGPL 2.1 |
| Kadah Coba (`FS:KC`): spinner key steps; lookat names and own hiding; lookat display options; #FS folders sorting; click-to-sit blocking; flash on object IM (FIRE-19696); keyword alerts; block left-click sit; static eyes (FIRE-18250); revoke permissions on sit; pivot point controls; Copy Keys button; default size and material of new prims; toolbox expand/collapse; worn child spinners; spinner steps (Alt/Ctrl/Shift); group notices to the IM log; look-at per account, own hidden, name schemes; llOwnerSay to script debug (FIRE-15988); __UNIXTIME__ macro (FIRE-22866). Their changes to `llui/llspinctrl.cpp`, `newview/llhudeffectlookat.cpp`, `newview/skins/default/xui/en/panel_preferences_privacy.xml`, `newview/llinventorybridge.cpp`, `newview/lltoolpie.cpp`, `newview/llimprocessing.cpp`, `newview/fskeywords.cpp`, `newview/llvoavatar.cpp`, `newview/llselectmgr.cpp`, `newview/llpanelpermissions.cpp`, `newview/lltoolplacer.cpp`, `newview/llfloatertools.cpp`, `newview/llpanelobject.cpp`, `newview/llnotificationhandlerutil.cpp`, `newview/llfloaterscriptdebug.cpp`, `newview/llstartup.cpp`, `newview/fslslpreproc.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/app.rs`, `app/attention.rs`, `app/object_actions.rs`, `app/reset_skeleton.rs`, `app/revoke_on_sit.rs`, `build/manip.rs`, `build/mod.rs`, `build/ui/common.rs`, `build/ui/general.rs`, `build/ui/mod.rs`, `build/ui/object.rs`, `build/worn_tests.rs`, `keywords.rs`, `settings.rs`, `ui/color_picker.rs`, `ui/inventory/view.rs`, `ui/lookat_targets.rs`, `ui/options/pages/avatars.rs`, `ui/options/pages/controls.rs`, `ui/scripts/preprocessor/mod.rs`, `ui/widgets.rs`, `world/attention.rs`, `world/automated_chat_tests.rs`, `world/groups.rs`, `world/lookat.rs`, `world/mod.rs`, `world/script_debug.rs` | Originally LGPL 2.1 |
| Kitty Barnett (Catznip viewer, `SL:KB`, `RLVa:KB`): group chat snooze; group session ejection; take off or detach entry; folder rename lock; parcel and estate actions; zoom-in check; mini-map avatar menus; remote object name hiding; @setgroup greying; @shownames Near Me tab; @shownames in voice lists; @sendim busy reply lock; @showloc hidden region; @showloc and @tplm checks; @showloc landmark refusal; @shownames and @showloc filters; @shownames offer giver; camera preset lock; build, edit and fartouch checks; camera FOV limits; @tplocal on double-click walk; @rez, @interact on drops; delete, edit and fartouch checks; @temprun check; teleport and @showloc checks; @showloc in location strings; script view and save checks; @showloc in photo names; build mode checks; @rez check; edit checks; link checks; duplicate check; selection checks; locked contents; contents locks and previews; build check; texture toggle (@setcam_textures); attachment locks; @shownames in notices; @shownames on object names; @startim checks; IM checks; Refresh Attachments; @startim, @shownames in notices; @showloc in region messages; @showloc in SLURLs and history; script save and edit checks; @showloc in SLURLs and lures; teleport offer and request checks; chat filters in transcripts; @showloc and @tploc on the map; spell checking (LLSpellChecker, dictionaries); spell checking (dictionaries, import, removal); spell checking (word scan in line editor and text base); outfit (COF) version sync before a rebake; folder sync without AIS (sync_inventory_folder); render resolution multiplier (Catznip); group chat snooze (GroupSnoozeTime, FIRE-11724); legacy IM log names setting; selection held by the Buy windows, @interact check; COF version synced before a rebake. Their changes to `newview/fsfloaterim.cpp`, `newview/llgroupactions.cpp`, `newview/llpanelwearing.cpp`, `newview/llavataractions.cpp`, `newview/llnetmap.cpp`, `newview/llinspectremoteobject.cpp`, `newview/llgrouplist.cpp`, `newview/llfloateravatarpicker.cpp`, `newview/llavatarlist.cpp`, `newview/llfloaterpreference.cpp`, `newview/llslurl.cpp`, `newview/llfloaterworldmap.cpp`, `newview/lllocationinputctrl.cpp`, `newview/llfloaterimnearbychathandler.cpp`, `newview/llimprocessing.cpp`, `newview/llfloatercamera.cpp`, `newview/lltoolmgr.cpp`, `newview/llviewercamera.cpp`, `newview/lltoolpie.cpp`, `newview/lltooldraganddrop.cpp`, `newview/llselectmgr.cpp`, `newview/llagent.cpp`, `newview/llagentui.cpp`, `newview/llpreviewscript.cpp`, `newview/lltoolface.cpp`, `newview/llglsandbox.cpp`, `newview/llpanelobjectinventory.cpp`, `newview/llpanelcontents.cpp`, `newview/llviewerobjectlist.cpp`, `newview/lldrawpooltree.cpp`, `newview/lldrawpoolterrain.cpp`, `newview/llimview.cpp`, `newview/llattachmentsmgr.cpp`, `newview/llviewermessage.cpp`, `llui/llspellcheck.cpp`, `newview/llappearancemgr.cpp`, `newview/llviewerinventory.cpp`, `newview/llinventoryfunctions.cpp`, `newview/pipeline.cpp`, `newview/llfloaterbuy.cpp`, `newview/llfloaterbuycontents.cpp`, `newview/app_settings/settings.xml` | `aurora-net/src/caps.rs`, `outfits.rs`, `session.rs`; `aurora-render/src/rlva/resolution.rs`; `aurora-viewer/src/app.rs`, `app/camera_presets.rs`, `app/context_menu.rs`, `app/director.rs`, `app/double_click.rs`, `app/inventory_drag.rs`, `app/object_menu.rs`, `app/own_motion.rs`, `app/portals.rs`, `app/rlva_location_tests.rs`, `app/scripts.rs`, `app/snapshot.rs`, `build/bar_click_tests.rs`, `build/deep_perms.rs`, `build/delete_tests.rs`, `build/face_buttons.rs`, `build/linking.rs`, `build/manip.rs`, `build/mod.rs`, `build/selection_tests.rs`, `build/task_inventory.rs`, `build/tool_windows.rs`, `build/ui/contents.rs`, `build/ui/keyboard.rs`, `interaction.rs`, `scene/mod.rs`, `scene/plants.rs`, `scene/terrain_surface.rs`, `spelling.rs`, `spelling/dictionaries.rs`, `spelling/words.rs`, `ui/appearance/gallery.rs`, `ui/appearance/items.rs`, `ui/avatar_picker.rs`, `ui/chat.rs`, `ui/chat/console.rs`, `ui/chat/moderation.rs`, `ui/chat/offer_card.rs`, `ui/chat/snooze.rs`, `ui/context.rs`, `ui/landmark_create.rs`, `ui/minimap.rs`, `ui/options/pages/chat.rs`, `ui/people/groups.rs`, `ui/people/radar.rs`, `ui/place_details.rs`, `ui/places.rs`, `ui/remote_object.rs`, `ui/voice_controls.rs`, `ui/worldmap/overlay.rs`, `world/attachment_inventory.rs`, `world/attention.rs`, `world/automated_chat_tests.rs`, `world/calls.rs`, `world/chat_log/names.rs`, `world/groups.rs`, `world/mod.rs`, `world/notifications.rs`, `world/region_messages.rs`, `world/rlva_location_tests.rs`, `world/rlva_selftest/cases_int.rs`, `world/rlva_selftest/cases_privacy/location.rs`, `world/teleport_invites.rs`, `world/transcripts.rs`, `world/worldmap.rs` | Originally LGPL 2.1 |
| Liny Odell (`FS:LO`, Phoenix): minimap chat range rings; browser home page; camera kept after teleport; faded IM text in nearby chat; quickjump; double-click to add objects; script dialogs in mouselook; Growl notifications; chat bar command line port; Qarl's align tool port; look-at target limit (FIRE-23524); teleport cancel always shown; IMs kept out of the nearby chat log; snapshot folder kept between sessions (FIRE-22853); no camera reset on teleport (FSResetCameraOnTP); no camera reset on teleport; look-at target distance limit; Firestorm port of chatbar_as_cmdline; mapto coordinates (FIRE-23939); ignore finish animations (FSIgnoreFinishAnimation); teleport cancel button always shown (FSAlwaysShowTPCancel). Their changes to `newview/llnetmap.cpp`, `newview/llviewermenu.cpp`, `newview/skins/default/xui/en/panel_preferences_setup.xml`, `newview/skins/default/xui/en/panel_preferences_move.xml`, `newview/fschathistory.cpp`, `newview/llagent.cpp`, `newview/llinventorybridge.cpp`, `newview/growlmanager.cpp`, `newview/chatbar_as_cmdline.cpp`, `newview/qtoolalign.cpp`, `newview/llagentcamera.cpp`, `newview/llviewermessage.cpp`, `newview/fsfloaternearbychat.cpp`, `newview/llstartup.cpp`, `newview/app_settings/settings.xml`, `newview/skins/default/xui/en/panel_snapshot_local.xml`, `newview/llhudeffectlookat.cpp` | `aurora-viewer/src/app.rs`, `app/attention.rs`, `app/chat_commands.rs`, `build/align.rs`, `build/mod.rs`, `build/ui/held.rs`, `build/ui/tools.rs`, `camera/mod.rs`, `camera/settings.rs`, `cmdline/mod.rs`, `settings.rs`, `snapshot/mod.rs`, `ui/bars.rs`, `ui/chat/conversation_options.rs`, `ui/chat/plain.rs`, `ui/inventory/context.rs`, `ui/minimap.rs`, `ui/notifications.rs`, `ui/options/pages/camera.rs`, `ui/options/pages/controls.rs`, `ui/options/pages/network.rs`, `ui/snapshot.rs`, `ui/web_browser.rs`, `world/attention.rs`, `world/lookat.rs`, `world/teleport_cancel.rs`, `world/transcripts.rs` | Originally LGPL 2.1 |
| Liny Odell (`FS:LO`, further changes): Discord toolbar command. Their changes to `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| Liru Færs (Singularity Viewer): map tiles of variable size regions (FIRE-13902). Their changes to `newview/llviewerregion.cpp` | `aurora-viewer/src/ui/map_tiles.rs` | Originally LGPL 2.1 |
| Manami Hokkigai (patch provided): keyword alerts in background group chats, nearby chat, object IMs and friends' online lines (FIRE-10178). Their changes to `newview/fskeywords.cpp`, `newview/llviewermessage.cpp`, `newview/llimprocessing.cpp`, `newview/llcallingcard.cpp` | `aurora-viewer/src/world/automated_chat_tests.rs`, `world/groups.rs`, `world/mod.rs` | Originally LGPL 2.1 |
| McCabe Maxsted (InWorldz viewer): grass and tree selection (FIRE-6934). Their changes to `newview/lltoolplacer.cpp` | `aurora-viewer/src/build/mod.rs`, `build/shapes.rs`, `build/ui/tools.rs` | Originally LGPL 2.1 |
| minerjr (`FS:minerjr`, `FS:MJR`): floating text background; Copy Name menu item; Omnifilter dialog buttons (FIRE-36647, FIRE-36590); full tab label as tooltip (FIRE-36603). Their changes to `newview/llhudtext.cpp`, `newview/skins/default/xui/en/menu_inventory.xml`, `newview/llscriptfloater.cpp`, `llui/lltabcontainer.cpp`, `llui/llbutton.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/demo_floating_text.rs`, `settings.rs`, `ui/floating_text.rs`, `ui/floating_text_tests.rs`, `ui/hud.rs`, `ui/inventory/context_catalog/extra.rs`, `ui/inventory/menu_layout.rs`, `ui/options/pages/layout.rs`, `ui/widgets.rs`, `world/omnifilter.rs` | Originally LGPL 2.1 |
| Mister Acacia (patch provided): replat box (FIRE-21504). Their changes to `newview/chatbar_as_cmdline.cpp` | `aurora-viewer/src/app/chat_commands.rs` | Originally LGPL 2.1 |
| nhede Core (Angstrom Viewer): variable region sizes (adapted by Cinder Roxley); Aurora-Sim region limits in LLWorld (adapted by Cinder Roxley, FIRE-8046); terrain patches of var regions. Their changes to `newview/llviewermessage.cpp`, `newview/llworld.cpp`, `llmessage/patch_code.cpp` | `aurora-net/src/open_region.rs`, `session.rs`, `terrain.rs` | Originally LGPL 2.1 |
| Nicky Dasmijn (`FS:ND`): text paste truncation; command lines in gestures (FIRE-1624); legacy bake uploader (FSTexlayerUpload); FIRE-12216 normals for meshes without them; SDL2 key mapping (mapSDL2toWin, 616 of 646 lines); the GStreamer media plugin (`media_plugins/gstreamer10/media_plugin_gstreamer10.cpp`, Copyright (C) 2016, Linden Research, Inc. / Nicky Dasmijn), whose picture size and pixel order Aurora follows. Their changes to `llui/lltexteditor.cpp`, `newview/llgesturemgr.cpp`, `newview/llviewertexlayer.cpp`, `llprimitive/lldaeloader.cpp`, `llwindow/llkeyboardsdl2.cpp` | `aurora-assets/src/import_mesh/process.rs`; `aurora-media/src/media.rs`; `aurora-net/src/local_bakes.rs`; `aurora-viewer/src/app/gestures.rs`, `media/keys.rs`, `ui/profile.rs` | Originally LGPL 2.1 |
| NiranV Dean (Black Dragon viewer): focus point lock idea (FIRE-16728); the focus lock feature Beq's follows; the aperture range of the machinima sidebar. Their changes to `newview/pipeline.cpp`, and Black Dragon's `newview/skins/default/xui/en/panel_machinima.xml` | `aurora-viewer/src/app/dof.rs`, `dof.rs` | Originally LGPL 2.1 |
| nya (Exodus Viewer): mouselook combat trackers; mouselook combat options; lookat lines; look-at lines (FIRE-16912); mouselook combat and IFF (FIRE-12530); mouselook combat features. Their changes to `newview/llviewerwindow.cpp`, `newview/skins/default/xui/en/panel_preferences_move.xml`, `newview/llhudeffectlookat.cpp`, `newview/lltracker.cpp` | `aurora-viewer/src/app.rs`, `camera/settings.rs`, `ui/lookat_targets.rs`, `ui/mouselook_combat.rs`, `ui/options/pages/camera.rs`, `world/lookat.rs` | Originally LGPL 2.1 |
| Oren Hurvitz (`FS:Oren`): var region SLURLs (FIRE-30768). Their changes to `newview/llagentui.cpp` | `aurora-viewer/src/world/mod.rs` | Originally LGPL 2.1 |
| PanteraPolnocy (`FS:PP`): translucent menus; interface in mouselook; Transparent texture button; ban from all groups; group pinning; teleport offer rejection; friend colours by contact set; region corner beacons; Landmarks folder by default; optional IM chiclets; Description column; ban and access lists to CSV; contact sets in profiles; interface sounds panel; Conversations and Radar in mouselook; contact set icons option; radar alert sounds; radar bridge option; restore open IMs; flash on teleport requests; keyword alert sound (FIRE-9871); gestures switch (FIRE-36169); Inspect description column (FIRE-12854); region restart: no shake (FIRE-12900), chat channel; snapshot UI sound (FIRE-8190); linkset cycle buttons (FIRE-14493); chat range spheres, region corner beacons (FIRE-33085); voice calls declined (FIRE-6522); group notice text out of group chat (FIRE-10940); ad-hoc chats ignored (FIRE-11799), friends bypass (FIRE-16035); group IM sound (FIRE-3747); keyword alerts in background group chats (FIRE-10178); pinned favorite groups; inventory offer UI sound; bridge Movelock, script info, error tags; experience notice UI sound; friend online sounds (FIRE-2731), nearby chat sound (FIRE-36367); object return notice off (FIRE-6406); open IMs restored at login; region restart notices (FIRE-6307), chat channel, OpenSim sound; region-based group titles; away autoresponse (FIRE-10500); friendship requests refused (FIRE-15233); teleport offers from friends kept; teleport requests rejected (FIRE-1245); restart announced on a chat channel; ban from every manageable group; access and ban list import; punctuation in autoreplace keywords (FIRE-36304); trusted-domain links; case-sensitive and speaker's-name options (FIRE-13628, FIRE-15130); extended script info (FSScriptInfoExtended); camera and mouselook options (FSDisableMouseWheelCameraZoom, FSResetCameraOnMovement, FSShowInterfaceInMouselook); no camera reset on movement (FIRE-8798); chat type key options (FSUseCtrlShout, FSUseShiftWhisper, FSUseAltOOC); only the agent's region (FSDisableNeighbourRegionConnections); no voice from neighbouring regions; group notices in IM logs; camera reset on movement; no object return notices; open IMs restored; only the agent's region; refusal modes (group invites, friendship, teleport offers), conferences ignored, away response; RAND(min,max) in calc; dice rolls and modifiers (FIRE-13757); dice, camera paste, position tracking, output on a channel (FIRE-35479); area search links (FIRE-36702, buildSlappLink/applySlappParams); UI sounds list (fspanelpreferenceuisounds.cpp, 578 of ~625 lines); configurable UI sounds (FIRE-7556); OpenSim restart, move lock, radar, experience sounds; ad-hoc session ignoring (FIRE-11799, FIRE-16035); mention autocomplete option; refusal modes and ad-hoc options in the Online status menu; configurable IM sounds; no neighbour region connections. Their changes to `llui/llmenugl.cpp`, `newview/llagent.cpp`, `newview/lltexturectrl.cpp`, `newview/llgroupactions.cpp`, `newview/llgrouplist.cpp`, `newview/fsfavoritegroups.cpp`, `newview/llavataractions.cpp`, `newview/llavatarlistitem.cpp`, `newview/llpanelpeople.cpp`, `newview/lggcontactsets.cpp`, `newview/pipeline.cpp`, `newview/llfloatercreatelandmark.cpp`, `newview/llchicletbar.cpp`, `newview/llfloaterinspect.cpp`, `newview/fsparticipantlist.cpp`, `newview/llfloaterland.cpp`, `newview/llfloaterregioninfo.cpp`, `newview/llpanelprofile.cpp`, `newview/fspanelpreferenceuisounds.cpp`, `newview/fspanelcontactsets.cpp`, `newview/fsradar.cpp`, `newview/fsfloaterimcontainer.cpp`, `newview/llimprocessing.cpp`, `newview/fskeywords.cpp`, `newview/llgesturemgr.cpp`, `newview/llfloaterregionrestarting.cpp`, `newview/llviewerwindow.cpp`, `newview/skins/default/xui/en/floater_tools.xml`, `newview/llviewerdisplay.cpp`, `newview/llimview.cpp`, `newview/llnotificationhandlerutil.cpp`, `newview/llnotificationofferhandler.cpp`, `newview/fslslbridge.cpp`, `newview/llviewermessage.cpp`, `newview/llcallingcard.cpp`, `newview/fsgrouptitleregionmgr.cpp`, `newview/llautoreplace.cpp`, `llui/llurlentry.cpp`, `newview/fs_resources/EBEDD1D2-A320-43f5-88CF-DD47BBCA5DFB.lsltxt`, `newview/app_settings/settings.xml`, `newview/fsnearbychatcontrol.cpp`, `newview/llworld.cpp`, `newview/llvoicewebrtc.cpp`, `newview/app_settings/settings_per_account.xml`, `newview/chatbar_as_cmdline.cpp`, `newview/fsareasearch.cpp`, `newview/skins/default/xui/en/menu_viewer.xml` | `aurora-net/src/bridge/query.rs`, `estate.rs`, `groups.rs`, `region_restart.rs`, `session.rs`, `session_groups.rs`; `aurora-viewer/src/app.rs`, `app/attention.rs`, `app/gestures.rs`, `app/inspect.rs`, `app/region_restart.rs`, `app/snapshot.rs`, `autoreplace.rs`, `build/ui/legacy.rs`, `build/ui/mod.rs`, `camera/mod.rs`, `camera/settings.rs`, `cmdline/calc.rs`, `cmdline/dice.rs`, `cmdline/mod.rs`, `keybinds.rs`, `keywords.rs`, `link_trust.rs`, `settings.rs`, `settings/area_search.rs`, `settings/autoresponse_account.rs`, `ui/bars.rs`, `ui/beacons.rs`, `ui/chat/moderation.rs`, `ui/chat/thumbnails.rs`, `ui/colors.rs`, `ui/contacts.rs`, `ui/context.rs`, `ui/group_profile/notices.rs`, `ui/group_profile/tests.rs`, `ui/inspect/details.rs`, `ui/inspect/mod.rs`, `ui/interface.rs`, `ui/land/access.rs`, `ui/landmark_create.rs`, `ui/menu.rs`, `ui/options/pages/chat.rs`, `ui/options/pages/network.rs`, `ui/options/pages/sound.rs`, `ui/people.rs`, `ui/people/groups.rs`, `ui/people/radar.rs`, `ui/profile.rs`, `ui/profile/aurora.rs`, `ui/region/people.rs`, `ui/stand_fly.rs`, `ui/texture_picker.rs`, `ui_sound.rs`, `voice.rs`, `world/attention.rs`, `world/automated_chat_tests.rs`, `world/beacons.rs`, `world/calls.rs`, `world/group_notice_tests.rs`, `world/groups.rs`, `world/inventory_offers.rs`, `world/lslbridge.rs`, `world/mod.rs`, `world/object_im_filter.rs`, `world/open_ims.rs`, `world/radar.rs`, `world/region_restart.rs`, `world/region_titles.rs`, `world/status.rs` | Originally LGPL 2.1 |
| paperwork: the Phototools design (attached lights, shadow detail, SSAO, quick environments); Phototools camera smoothing slider. Their changes to `newview/skins/default/xui/en/floater_phototools.xml`, `floater_phototools.xml` | `aurora-viewer/src/camera/settings.rs`, `snapshot/light.rs` | Originally LGPL 2.1 |
| Peyton Menges (patch provided): friend online notices in nearby chat; friends online in nearby chat (OnlineOfflinetoNearbyChat). Their changes to `newview/llcallingcard.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/ui/options/pages/chat.rs`, `world/mod.rs`, `world/social.rs` | Originally LGPL 2.1 |
| Qarl Fizz: prim alignment tool. Their changes to `newview/qtoolalign.cpp` | `aurora-viewer/src/build/align.rs`, `build/mod.rs`, `build/ui/held.rs`, `build/ui/tools.rs` | Originally LGPL 2.1 |
| Rebecca Ashbourne (patch provided): sounds auto-unmute (FIRE-30947). Their changes to `newview/llviewermenu.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/app/audio_mute.rs`, `settings.rs`, `ui/options/pages/sound.rs` | Originally LGPL 2.1 |
| Revolution Smythe (Angstrom Viewer): variable region sizes (adapted by Cinder Roxley); Aurora-Sim region limits in LLWorld (adapted by Cinder Roxley, FIRE-8046); terrain patches of var regions. Their changes to `newview/llviewermessage.cpp`, `newview/llworld.cpp`, `llmessage/patch_code.cpp` | `aurora-net/src/open_region.rs`, `session.rs`, `terrain.rs` | Originally LGPL 2.1 |
| Robin Cornelius: SOCKS 5 proxy handshake; SOCKS 5 UDP associate; SOCKS 5 proxy for the viewer. Their changes to `llmessage/llproxy.cpp` | `aurora-proxy/src/lib.rs`, `socks5.rs`, `udp.rs` | Originally LGPL 2.1 |
| Rye (Second Life viewer, Alchemy viewer): the Animation Overrides folder; browser undo, redo, delete and select all; a region's keyword files read from their bytes; a microphone plugged in later taken by itself (`llwebrtc/alaudiodevicenotifier.cpp`). Their changes to `newview/aoengine.h`, `newview/llviewermedia.cpp`, `newview/llsyntaxid.cpp` | `aurora-audio/src/capture.rs`; `aurora-net/src/lsl_syntax.rs`; `aurora-viewer/src/ao/inventory.rs`, `media/keys.rs` | Originally LGPL 2.1 |
| Satomi Ahn (patch provided): MU* poses and OOC closing; typing bubbles; double-click to add clothing; name completion; notecard text search; MU* poses and OOC options (AllowMUpose, AutoCloseOOC). Their changes to `newview/fscommon.cpp`, `newview/llvoavatar.cpp`, `newview/llinventorybridge.cpp`, `newview/fsnearbychathub.cpp`, `newview/llfloatersearchreplace.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/settings.rs`, `ui/chat.rs`, `ui/chat/suggest.rs`, `ui/chat_bubbles.rs`, `ui/inventory/context.rs`, `ui/inventory/find.rs`, `ui/options/pages/chat.rs` | Originally LGPL 2.1 |
| Scratchapixel: sphereIntersect, ray-sphere intersection (no licence stated). Carried in `newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl` | `aurora-render/src/shaders/common.wgsl`, `shaders/rt_probes.wgsl` | As the Second Life viewer's shader ships it (originally LGPL 2.1); the snippet states no licence of its own |
| Sébastien Lagarde: boxIntersect, parallax-corrected cubemaps (no licence stated). Carried in `newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl` | `aurora-render/src/shaders/common.wgsl`, `shaders/rt_probes.wgsl` | As the Second Life viewer's shader ships it (originally LGPL 2.1); the snippet states no licence of its own |
| Sei Lisa (patch provided): individual prim keys (FIRE-2423); search page start never below zero (FIRE-10677); switch statements (nested, optimized, no default); FIRE-16091 snooze timed from the button press. Their changes to `newview/llpanelpermissions.cpp`, `newview/fsfloatersearch.cpp`, `newview/fslslpreproc.cpp`, `newview/llimview.cpp` | `aurora-net/src/search.rs`; `aurora-viewer/src/build/ui/mod.rs`, `ui/scripts/preprocessor/lsl.rs`, `world/groups.rs` | Originally LGPL 2.1 |
| Selo Jacobus (patch provided): contact set notice settings (FIRE-3547); objects marked (No Name) (FIRE-2434); mouselook instructions option (FSShowMouselookInstructions, FIRE-513); unnamed objects marked (FSMarkObjects); contact set notice placement (FIRE-3547); unnamed objects marked (FSMarkObjects, FIRE-2434). Their changes to `newview/app_settings/settings.xml`, `newview/llviewermessage.cpp` | `aurora-viewer/src/app.rs`, `camera/settings.rs`, `settings.rs`, `ui/contacts/set_options.rs`, `ui/options/pages/chat.rs`, `world/contact_sets.rs`, `world/contact_sets/notices.rs`, `world/mod.rs`, `world/object_name_tests.rs` | Originally LGPL 2.1 |
| Shyotl Kuhr (Singularity Viewer): map tiles of variable size regions (FIRE-13902). Their changes to `newview/llviewerregion.cpp` | `aurora-viewer/src/ui/map_tiles.rs` | Originally LGPL 2.1 |
| Sione Lomu (Phoenix): media filter. Their changes to `newview/skins/default/xui/en/panel_preferences_sound.xml` | `aurora-viewer/src/ui/options/pages/media.rs` | Originally LGPL 2.1 |
| Tankmaster Finesmith (NaCl viewer, `FS:TM`, Kokua import): Sound Explorer port; stream switch only on URL change (FIRE-7093); private point-at port; graphics crasher protection update; private look-at port; preprocessor port from the NaCl viewer; god mode menu colour on every grid but Second Life's beta grid, in the function's 2013 version; LOD maximum in Quick preferences. Their changes to `newview/NACLfloaterexploresounds.cpp`, `newview/llvieweraudio.cpp`, `newview/llagentcamera.cpp`, `newview/llvovolume.cpp`, `newview/llhudeffectlookat.cpp`, `newview/fslslpreproc.cpp`, `newview/llviewerwindow.cpp`, `newview/skins/default/xui/en/floater_quickprefs.xml` | `aurora-viewer/src/app/parcel_music.rs`, `app/pointing.rs`, `app/sound_explorer.rs`, `scene/surface_area.rs`, `theme.rs`, `ui/quick_prefs.rs`, `ui/scripts/preprocessor/clock.rs`, `ui/scripts/preprocessor/expression.rs`, `ui/scripts/preprocessor/lex.rs`, `ui/scripts/preprocessor/lsl.rs`, `ui/scripts/preprocessor/macros.rs`, `ui/scripts/preprocessor/mod.rs`, `ui/sound_explorer.rs`, `world/lookat.rs`, `world/rlva/privacy.rs` | Originally LGPL 2.1 |
| Techwolf Lupindo (Phoenix, `FS:Techwolf`): progressive draw distance; uploader and upload date; /sysinfo in a conversation; draw distance stepping on teleport (from Phoenix); default build preferences of new objects; draw distance stepping toggle. Their changes to `newview/llviewerdisplay.cpp`, `newview/llpreviewtexture.cpp`, `newview/llviewertexture.cpp`, `newview/fsfloaterim.cpp`, `newview/llagent.cpp`, `newview/fscommon.cpp`, `newview/app_settings/settings.xml` | `aurora-net/src/build.rs`; `aurora-viewer/src/app/about.rs`, `app/draw_stepping.rs`, `build/mod.rs`, `build/new_defaults.rs`, `build/selection_tests.rs`, `settings/draw_stepping.rs`, `ui/options/pages/graphics.rs`, `ui/texture_library/texture_view.rs`, `ui/texture_library/windows.rs` | Originally LGPL 2.1 |
| Testicular Slingshot (`FS:Testy`): rejected stream URL cleanup; trimmed keywords (FIRE-29244). Their changes to `newview/llpanellandaudio.cpp`, `newview/fskeywords.cpp` | `aurora-viewer/src/keywords.rs`, `ui/land/mod.rs`, `ui/land/sections.rs`, `ui/land/sound.rs` | Originally LGPL 2.1 |
| Tinker (`FS:TP`): outfit list sort order. Their changes to `newview/lloutfitslist.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/settings.rs`, `world/outfit_folders.rs` | Originally LGPL 2.1 |
| Tonya Souther (`FS:TS`): autoreplace in the chat bar; chat channel selector; media filter rework; teleport offset to avatars (FIRE-20862); attachment position limits (FIRE-8205); bridge AO switch (FIRE-962); separate autoresponses (FIRE-49); seconds in chat timestamps; bridge AO tag (FIRE-962); friend online notices in nearby chat; legacy usernames in name tags; autoresponse modes and texts (FSAutorespondMode, FSAutorespondNonFriendsMode, FSAutorespondModeResponse, FSSendMutedAvatarResponse); FIRE-787 long IMs split; FIRE-787 long chat lines split; friends online in nearby chat (OnlineOfflinetoNearbyChat); auto reply modes in Communicate > Online status (FIRE-49). Their changes to `llui/lllineeditor.cpp`, `newview/fsfloaternearbychat.cpp`, `newview/skins/default/xui/en/panel_preferences_sound.xml`, `newview/llavataractions.cpp`, `newview/llpanelobject.cpp`, `newview/fslslbridge.cpp`, `newview/llimprocessing.cpp`, `newview/lllogchat.cpp`, `newview/llcallingcard.cpp`, `newview/llvoavatar.cpp`, `newview/app_settings/settings_per_account.xml`, `newview/llimview.cpp`, `newview/fsnearbychathub.cpp`, `newview/app_settings/settings.xml`, `newview/skins/default/xui/en/menu_viewer.xml` | `aurora-net/src/message_split.rs`; `aurora-viewer/src/app/chat_commands.rs`, `build/ui/object.rs`, `settings.rs`, `settings/autoresponse_account.rs`, `ui/bars.rs`, `ui/chat/channel.rs`, `ui/options/pages/chat.rs`, `ui/options/pages/media.rs`, `ui/spelling.rs`, `world/appearance.rs`, `world/blocking.rs`, `world/chat_log/import.rs`, `world/lslbridge.rs`, `world/mod.rs`, `world/names.rs`, `world/social.rs`, `world/status.rs`, `world/worldmap.rs` | Originally LGPL 2.1 |
| Tozh Taurog (`FS:TT`): the original LSL bridge; LSL bridge; viewer-to-bridge requests (viewerToLSL); account name in the window title. Their changes to `newview/fslslbridge.cpp`, `newview/llappviewer.cpp` | `aurora-net/src/bridge.rs`; `aurora-viewer/src/app/attention.rs`, `world/bridge.rs`, `world/lslbridge.rs` | Originally LGPL 2.1 |
| Trish (`FS:Trish`): @tplocal distance (FIRE-37059). Their changes to `newview/rlvactions.cpp` | `aurora-viewer/src/app/chat_commands.rs`, `world/rlva/policy.rs` | Originally LGPL 2.1 |
| Trish (`FS:Trish`, further changes): mention picker of the nearby chat bar. Their changes to `newview/fsnearbychatcontrol.cpp` | `aurora-viewer/src/ui/chat/suggest.rs` | Originally LGPL 2.1 |
| Ubit Umarov (patch provided): bakes on mesh only with a universal; region origin for var regions in the parcel UUID request ("from Ubit Umarov"). Their changes to `newview/llagent.cpp`, `newview/llfloaterland.cpp` | `aurora-net/src/session_land.rs`; `aurora-viewer/src/local_bakes.rs` | Originally LGPL 2.1 |
| Whirly Fizzle (`FS:WF`): terraform checkbox (FIRE-6604); glow toggle in Preferences (FIRE-4460); avatar physics and name tags in Quick preferences (patch provided, FIRE-1478); bandwidth steps in Quick preferences (FIRE-7085); toolbar commands. Their changes to `newview/llfloaterland.cpp`, `newview/skins/default/xui/en/panel_preferences_graphics1.xml`, `newview/skins/default/xui/en/floater_quickprefs.xml`, `newview/app_settings/quick_preferences.xml`, `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/land/options.rs`, `ui/options/pages/graphics.rs`, `ui/quick_prefs.rs`, `ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |
| William Weaver (`FS:William_W`): Phototools 2.0 exposure control. Their changes to `floater_phototools.xml` | `aurora-viewer/src/snapshot/light.rs` | Originally LGPL 2.1 |
| WoLf Loonie (`FS:WoLf`): IM sound when not focused (play mode 3); IM sound when not focused; the Quick preferences window and its first rows. Their changes to `newview/app_settings/settings.xml`, `newview/llimview.cpp`, `newview/skins/default/xui/en/floater_quickprefs.xml` | `aurora-viewer/src/ui/options/pages/sound.rs`, `ui/quick_prefs.rs`, `ui_sound.rs` | Originally LGPL 2.1 |
| WolfGang Senizen (patch provided): __UNIXTIME__ macro (FIRE-22866). Their changes to `newview/fslslpreproc.cpp` | `aurora-viewer/src/ui/scripts/preprocessor/mod.rs` | Originally LGPL 2.1 |
| Xenhat Liamano (patch provided): temporary blocks listed (FIRE-19956). Their changes to `newview/fsassetblacklist.cpp` | `aurora-viewer/src/world/derender.rs` | Originally LGPL 2.1 |
| Zanibar (Alchemy viewer): the bokeh's highlight gain, shaped aperture and rim (spherical aberration), with their settings and defaults. Their changes to `newview/app_settings/shaders/class1/deferred/postDeferredF.glsl`, `newview/app_settings/settings_alchemy.xml` | `aurora-render/src/bokeh.rs`, `dof.rs`, `shaders/bokeh.wgsl`, `shaders/dof.wgsl`, `shaders/iris.wgsl`; `aurora-viewer/src/dof.rs` | Originally LGPL 2.1 |
| Zi Ree (`FS:Zi`): ban list filter; 12/24-hour clock; avatar hitboxes; settings backup; default Bento pose; IM tabs grouped by type; Send system information button; no stand over a ground sit; Bento idle pose restart; reset view turns avatar (FIRE-6357); attachment spinners (FIRE-3186); select faces with the same texture; walking backwards option; no-copy items not restored (FIRE-13672); Bento idle pose asked on arrival; the Omnifilter hooks; ban from every manageable group (the idea); [Alchemy] aoengine.h entry added (ROOT_AO_FOLDER); view reset turns the avatar (ResetViewTurnsAvatar, FIRE-6357); view reset turns the avatar; framing an avatar's face (FIRE-6357, FIRE-4563); Shift+Esc resets camera angles (FIRE-6591); group title in avatar tooltips; default Bento idle animation; settings backup and restore; camera position copy (cpcampos); Linux keyboard input of the CEF plugin; numpad keys; Ctrl / Shift wheel camera offsets (FIRE-5537); click on oneself keeps camera (FIRE-360); ClickOnAvatarKeepsCamera setting (FIRE-360). Their changes to `newview/llpanelgrouproles.cpp`, `newview/llstatusbar.cpp`, `newview/lldrawpoolavatar.cpp`, `newview/skins/default/xui/en/panel_preferences_backup.xml`, `newview/skins/default/xui/en/panel_preferences_firestorm.xml`, `newview/fsfloaterimcontainer.cpp`, `newview/fsfloaterim.cpp`, `newview/llagent.cpp`, `newview/llagentcamera.cpp`, `newview/llpanelobject.cpp`, `newview/llpanelface.cpp`, `newview/llvoavatar.cpp`, `newview/llinventorybridge.cpp`, `newview/llimprocessing.cpp`, `newview/llgroupactions.cpp`, `newview/aoengine.h`, `newview/llviewermenu.cpp`, `newview/lltoolpie.cpp`, `newview/llvoavatarself.cpp`, `newview/llfloaterpreference.cpp`, `newview/chatbar_as_cmdline.cpp`, `media_plugins/cef/media_plugin_cef.cpp`, `newview/app_settings/settings.xml` | `aurora-net/src/groups.rs`, `session_groups.rs`; `aurora-viewer/src/ao/inventory.rs`, `app.rs`, `app/about.rs`, `app/reset_skeleton.rs`, `app/rlva.rs`, `build/mod.rs`, `build/ui/object.rs`, `build/ui/texture.rs`, `build/worn_tests.rs`, `camera/mod.rs`, `camera/settings.rs`, `cmdline/mod.rs`, `hover_tips.rs`, `keybinds.rs`, `media/keys.rs`, `settings.rs`, `settings/backup.rs`, `ui/bars/clock.rs`, `ui/chat/conversation_options.rs`, `ui/chat/plain.rs`, `ui/debug_overlay.rs`, `ui/group_profile/administration.rs`, `ui/options/backup.rs`, `ui/options/pages/avatars.rs`, `ui/options/pages/chat.rs`, `ui/options/pages/system.rs`, `world/body.rs`, `world/inventory/actions.rs`, `world/lookat.rs`, `world/omnifilter.rs` | Originally LGPL 2.1 |
| Zwagoth Klaar (patch provided): texture lag protection. Their changes to `newview/llvovolume.cpp`, `newview/app_settings/settings.xml` | `aurora-viewer/src/scene/surface_area.rs`, `settings.rs` | Originally LGPL 2.1 |
| Zi Ree (`FS:Zi`, further changes): the list of rows of Quick preferences (FIRE-8955); object IM colour; toolbar commands. Their changes to `newview/app_settings/quick_preferences.xml`, `newview/skins/default/xui/en/floater_quickprefs.xml`, `newview/llviewerchat.cpp`, `newview/app_settings/commands.xml` | `aurora-viewer/src/ui/colors.rs`, `ui/quick_prefs.rs`, `ui/toolbar/catalogue.rs` | Originally LGPL 2.1 |

## Ideas from other viewers and projects

Some features of Aurora Viewer follow an idea first shown by another viewer
or project, written anew for Aurora, without its code. Their authors are
thanked here.

| The idea and its author | In Aurora (`crates/`) |
|---|---|
| Second camera, a small window that keeps one's own avatar in view (face or whole body) while the main camera looks elsewhere: SnowPastel's [multi-view-viewer](https://github.com/snowpastel/multi-view-viewer) | `aurora-viewer/src/camera/second.rs`, `ui/second_camera.rs`, `app/second_camera.rs`; `aurora-render/src/second_view.rs` |
| "Only My Lights", a switch that leaves out every light of the world, prims' and worn, so that one's own lights alone light a picture with the sun, the moon and the sky ("Only studio lights" in Aurora): kiss-spicoli's [KStorm](https://github.com/kiss-spicoli/KStorm) and [K-Aurora](https://github.com/kiss-spicoli/K-Aurora) | `aurora-viewer/src/snapshot/placed_lights.rs`, `app/placed_lights.rs`, `scene/lights.rs`, `ui/viewfinder/placed_lights.rs` |
| "My Lights": lights of one's own that stay on outside a photo mode, follow the avatar or stay in a place, and are saved for the account ("Keep on" and "Stays with" of the studio lights in Aurora): kiss-spicoli's [KStorm](https://github.com/kiss-spicoli/KStorm) and [K-Aurora](https://github.com/kiss-spicoli/K-Aurora), after the light rig of chanayane's [AyaneStorm](https://github.com/AyaneStorm/ayanestorm) | `aurora-viewer/src/snapshot/placed_lights.rs`, `snapshot/kept_lights.rs`, `app/placed_lights.rs`, `ui/viewfinder/placed_lights.rs` |
| Sea spray kept on the water, hopping off it, widening and flattening, and breaking up into drops as it fades: Ethan Truong's [GodotOceanWaves](https://github.com/2Retr0/GodotOceanWaves) (MIT) | `aurora-render/src/shaders/env.wgsl` (`water_spindrift_particle`, `vs_water_crest_mist`, kind 13 of `water_crash_color`) |
| Spray thrown the way a crest folds over, the eigenvector of the surface's Jacobian's smaller eigenvalue: the spray map of [Blender](https://www.blender.org)'s ocean modifier (`blenkernel/intern/ocean.cc`, from the Houdini Ocean Toolkit; GPL-2.0-or-later) | `aurora-viewer/src/scene/water_spindrift.rs` (`squeeze`) |
| Over-the-shoulder camera (`CAMERA_MODE_OTS`, `OTSEnabled` and its offsets), Megapahit viewer `newview/llagentcamera.cpp`, `llagentcamera.h`, `llagent.cpp`, `llviewermenu.cpp`, `app_settings/settings.xml`, `skins/default/xui/en/panel_preferences_move.xml` ([megapahit/viewer#23](https://github.com/megapahit/viewer/pull/23)) — by HadetTheUndying | `aurora-viewer/src/camera/mod.rs`, `camera/settings.rs`, `ui/options/pages/camera.rs` | Originally LGPL 2.1 |

## Bundled assets

| Asset | Location | License |
|---|---|---|
| Tabler Icons — Copyright © 2020-2026 Paweł Kuna | `assets/tabler-icons/`, `crates/aurora-viewer/assets/icons/tabler/`, `assets/icons/aurora/folders/` and `assets/icons/aurora/links/` (Tabler icons combined by `scripts/generate-inventory-icons.py`) | MIT ([LICENSE](assets/tabler-icons/LICENSE)) |
| Pants, skirt, underpants and undershirt icons, drawn for Aurora by Zakka in the Tabler filled style and dedicated by them to the public domain on 2026-11-20 ("I Zakka approve the use of the pants, skirt, and undies icons that I designed for the Aurora Viewer to the public domain under CC0 1.0"; "undies" came as one drawing of a set, split afterwards into the underpants and the undershirt icons); their link icons add the shortcut corner (`scripts/generate-inventory-icons.py`) | `assets/icons/aurora/clothing/`, `assets/icons/aurora/links/{pants,skirt,underpants,undershirt}-link.svg` | CC0 1.0 |
| Inter typeface, Regular and SemiBold, version 4.001 — Copyright © 2016 The Inter Project Authors | `crates/aurora-viewer/assets/fonts/` (built into the executable; the licences ship in `assets/fonts/`) | SIL Open Font License 1.1 ([LICENSE-Inter.txt](crates/aurora-viewer/assets/fonts/LICENSE-Inter.txt)) |
| Noto Sans, Regular and SemiBold, version 2.015 — Copyright 2022 The Noto Project Authors (notofonts/latin-greek-cyrillic, hinted) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-NotoSans.txt](crates/aurora-viewer/assets/fonts/LICENSE-NotoSans.txt)) |
| Roboto, Regular and Medium, version 3.011 — Copyright 2011 The Roboto Project Authors (googlefonts/roboto-3-classic, hinted) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-Roboto.txt](crates/aurora-viewer/assets/fonts/LICENSE-Roboto.txt)) |
| OpenDyslexic, Regular and Bold, version 0.910.12 — Copyright 2012-2019 Abbie Gonzalez, Reserved Font Name OpenDyslexic (antijingoist/opendyslexic, release `v0.91.12`, unmodified) | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-OpenDyslexic.txt](crates/aurora-viewer/assets/fonts/LICENSE-OpenDyslexic.txt)) |
| PromptFont, version 1.10 — Copyright 2018-2023 Yukari Hafner, 2011-2016 Severin Meyer (Shinmera/promptfont, release `v1.10`, unmodified): the game controller pictograms of Preferences › Game Controls | `crates/aurora-viewer/assets/fonts/` | SIL Open Font License 1.1 ([LICENSE-Promptfont.txt](crates/aurora-viewer/assets/fonts/LICENSE-Promptfont.txt)) |
| Noto Color Emoji font, version 2.057 — Copyright 2022 Google Inc. (googlefonts/noto-emoji, tag `v2026-09-24-unicode18_0`, built into the executable) | `assets/emoji/` | SIL Open Font License 1.1 ([LICENSE-OFL.txt](assets/emoji/LICENSE-OFL.txt)) |
| MIT KEMAR HRTF measurements, diffuse-field equalized set — Copyright 1994 MIT Media Laboratory, by Bill Gardner and Keith Martin (https://sound.media.mit.edu/resources/KEMAR.html: "provided free with no restrictions on use, provided the authors are cited"); turned into minimum-phase filters by `scripts/generate-hrtf.py` (built into the executable; origin, citation and changes in [README.md](assets/hrtf/README.md)) | `assets/hrtf/kemar.bin` | Free use with credit to the authors (their terms, quoted in the README) |
| Tycho-2 Catalogue — Høg E. et al. 2000 (A&A 355, L27; https://archive.eso.org/ASTROM/TYC-2/data/, CDS I/259); the naked-eye stars and a map of the fainter ones, made by `scripts/generate-star-catalog.py`, with V and B-V for its 50 brightest or colourless stars from the Hipparcos Catalogue (ESA 1997, ESA SP-1200) (built into the executable; origin and changes in [README.md](assets/stars/README.md)) | `assets/stars/stars.bin`, `assets/stars/milky_way.bin` | BSD-2-Clause, agreed by its lead author in 2015 ([LICENSE-TYCHO2.md](assets/stars/LICENSE-TYCHO2.md)) |
| Cloud noise textures (128^3 base, 32^3 detail, 2D curl), made by `crates/aurora-render/examples/generate_cloud_noise.rs`, a CPU port of the noise generators of `clouds.wgsl` that follows the octaves and weights of sebh/TileableVolumeNoise (Copyright (c) 2017 Sébastien Hillaire, MIT; https://github.com/sebh/TileableVolumeNoise) (built into the executable) | `assets/clouds/cloud_noise.bin` | Generated by Aurora Viewer code: GPL-3.0-or-later; the recipe's MIT notice: section "Tileable volume noise by Sébastien Hillaire" below |
| Tux, the Linux penguin, created by Larry Ewing with The GIMP; the one-colour drawing of [Simple Icons](https://simpleicons.org) (in the README only, not in the viewer) | `docs/readme/badge-platforms.svg` | The author allows use and modification when he and The GIMP are acknowledged; the drawing is CC0 1.0 |
| Aurora wolf logo and silhouette | `assets/branding/` | Part of Aurora Viewer, GPL-3.0-or-later |
| Four modern native walk/run animations, Copyright Linden Research, Inc., unmodified from Firestorm's `indra/newview/app_settings/static_assets/` at revision `f9401764e4e98aa3800749044a152cb4dcf75437` (provenance in the directory's README) | `crates/aurora-viewer/assets/animations/locomotion/` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above, or as "Second Life viewer artwork" above says |
| Photo filters of the Second Life viewer `indra/newview/app_settings/filters` (the 30 XML files unchanged, from Firestorm's sources at commit `8ffe7065`), made by Linden Lab | `crates/aurora-render/src/looks/legacy/` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Gobos by Kissmy Spicoli (a sharp circle, a soft circle and a window), made for their viewer KStorm and offered to Aurora in issue #7289 (built into the executable; origin and changes in [README.md](assets/gobos/README.md)) | `assets/gobos/kissmy-spicoli/` | CC0 1.0 (their dedication, in the README of K-Aurora's `assets/my_lights`) |
| Gobos by Sable Sunset (17 pictures: windows, leaves, water, patterns and shapes of light), made smaller and greyscale (built into the executable; origin and changes in [README.md](assets/gobos/README.md)) | `assets/gobos/sable-sunset/` | Shared with the viewer and its users by their creator, Sable Sunset, who remains their author (agreed on 2026-12-26) |
| Photo LUTs by Czar Fenris (20 looks made in Adobe Premiere Pro and DaVinci Resolve), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/czar-fenris.bin` | Shared with the viewer and its users by their creator, Czar Fenris, who remains their author (agreed on 2026-11-10) |
| Photo LUTs by Nanner Pudding (45 looks made in DaVinci Resolve), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/nanner-pudding.bin` | Shared with the viewer and its users by their creator, Nanner Pudding, who remains their author (agreed on 2026-11-10) |
| Photo LUTs by JuicyBomb (30 looks in three sets: Heritage, Muse, Retro), packed by `scripts/generate-photo-luts.py` (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/juicybomb.bin` | Shared with the viewer and its users by their creator, JuicyBomb, who remains their author (full permission to include, use and distribute them as part of the viewer, granted on 2026-11-20) |
| Photo LUTs by Sable Sunset (30 looks in three sets: Anderson, Silverscreen, Snowbound), packed as `scripts/generate-photo-luts.py` does (built into the executable; origin and changes in [README.md](assets/photo-luts/README.md)) | `assets/photo-luts/sable-sunset.bin` | Shared with the viewer and its users by their creator, Sable Sunset, who remains their author (agreed on 2026-12-26) |
| ATLAS Agni 1.0 by Veyrn Ashrynthal (Persistence Lab): 394 named sectors of Second Life's main grid, the author's `ATLAS_394_v1.0.json` of 2026-12-17, unchanged, and its 417 acceptance cases (`ATLAS_Recette_XY_v1.0.csv`, unchanged, a test fixture) (built into the executable, drawn by the world map; origin in [README.md](crates/aurora-viewer/assets/worldmap/README.md)) | `crates/aurora-viewer/assets/worldmap/atlas-agni-1.0.json`, `crates/aurora-viewer/src/ui/worldmap/fixtures/atlas-agni-1.0-cases.csv` | CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/) |
| Hand presets of the Firestorm poser, `indra/newview/app_settings/poses/hand_presets/` (Tight_Grip, Flat, Relaxed, Okay and Pointing; the joint rotations rewritten as one JSON file; built into the executable) | `crates/aurora-viewer/src/ik_edit/poser/presets.json` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Swimming and diving clips (six QAvimator BVH files) contributed by the project's maintainer, and a cannonball clip made by `scripts/author-water-cannonball.py` (built into the executable; [README.md](crates/aurora-viewer/assets/animations/swimming/README.md)) | `crates/aurora-viewer/assets/animations/swimming/` | Part of Aurora Viewer, GPL-3.0-or-later |
| LSL keyword names — Copyright (c) 2025 Linden Research, Inc. (secondlife/lsl-definitions, `lsl_keywords.xml`, which Firestorm's build copies to `indra/newview/app_settings/keywords_lsl_default.xml`; converted to JSON) | `crates/aurora-viewer/assets/lsl/keywords.json` | MIT ([LICENSE-lsl-definitions.txt](crates/aurora-viewer/assets/slua/LICENSE-lsl-definitions.txt)) |
| LSL signatures and help of the Second Life viewer's `indra/newview/app_settings/keywords_lsl_default.xml`, as Firestorm carried it in its sources until March 2026, before both took the file from secondlife/lsl-definitions (Linden Research, Inc.; the file has no notice of its own; converted to JSON) | `crates/aurora-viewer/assets/lsl/reference.json` | Originally the sources' LICENSE (LGPL 2.1), distributed here under GPL-3.0-or-later as described above |
| SLua keyword names, signatures and help — Copyright (c) 2025 Linden Research, Inc. (secondlife/lsl-definitions, release `v0.6.12`, `generated/lua_keywords_pretty.xml` with the whitespace between tags removed; built into the executable) | `crates/aurora-viewer/assets/slua/keywords_lua_default.xml` | MIT ([LICENSE-lsl-definitions.txt](crates/aurora-viewer/assets/slua/LICENSE-lsl-definitions.txt)) |
| Windlight presets of Firestorm `indra/newview/app_settings/windlight` (`days`, `skies`, `water`; XML files unchanged, commit `c33bfee2`), made by Linden Lab and by Second Life residents for the Phoenix / Firestorm viewers (their names and tags are in the preset names); the files carry no notice of their own and are distributed in the Firestorm sources under its LGPL 2.1 (`LICENSE`, `doc/LICENSE-source.txt`) | `crates/aurora-viewer/assets/windlight/windlight.zip` (built into the executable) | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| Hunspell spelling dictionaries of ten languages (wooorm/dictionaries, commit `8cfea406`, unchanged; built into the executable, the list and the origin of each in [README.md](crates/aurora-viewer/assets/dictionaries/README.md)) | `crates/aurora-viewer/assets/dictionaries/` | Their own licences, each next to its dictionary (`LICENSE.txt`) and shipped in `assets/dictionaries/`: MIT AND BSD (English), MPL-2.0 (French), GPL-2.0 OR GPL-3.0 (German), GPL-3.0 OR LGPL-3.0 OR MPL-1.1 (Spanish), GPL-3.0 OR LGPL-3.0 OR MPL-2.0 (Polish), LGPL-3.0 OR MPL-2.0 (Portuguese), BSD-3-Clause (Russian), GPL-2.0 OR LGPL-2.1 OR MPL-1.1 (Danish) |
| Second Life glossary (`sl.dic`): a list of 226 Second Life terms, one per line, taken from the `dictionaries` package Firestorm downloads at build time (its licence there: "various open source"), sorted, with "Aurora" added | `crates/aurora-viewer/assets/dictionaries/sl/` | A word list; distributed here under GPL-3.0-or-later |
| List of the top-level domains, published by the Internet Assigned Numbers Authority ([tlds-alpha-by-domain.txt](https://data.iana.org/TLD/tlds-alpha-by-domain.txt), version 2026122400; in lower case, without the names in other scripts; built into the executable) | `crates/aurora-viewer/src/ui/chat/tlds.txt` | A list of names; the file states no licence or copyright of its own |
| Auto-replace lists of Firestorm `indra/newview/app_settings/autoreplace.xml` (unchanged) | `crates/aurora-viewer/assets/autoreplace.xml` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| The Second Life viewer's open source contributors, its `doc/contributions.txt` (unchanged), shown in Help › About › Credits | `crates/aurora-viewer/assets/credits/secondlife-contributions.txt` | Originally LGPL 2.1, distributed here under GPL-3.0-or-later as described above |
| LSL preprocessor rules from Modular Systems / Firestorm `indra/newview/fslslpreproc.cpp` | `crates/aurora-viewer/src/ui/scripts/preprocessor/`, `crates/aurora-viewer/src/app/scripts.rs` | BSD-3-Clause ([notice](crates/aurora-viewer/assets/lsl/PREPROCESSOR-LICENSE.txt)), retained alongside this GPL-3.0-or-later adaptation |
| Colour and dithering code of egui-wgpu's `egui.wgsl` — Copyright © Emil Ernerfeldt and the egui contributors | `crates/aurora-render/src/shaders/labels.wgsl` | MIT OR Apache-2.0, retained alongside this GPL-3.0-or-later adaptation |
| `ScrollArea::show_rows` of egui's `containers/scroll_area.rs` — Copyright © 2018-2021 Emil Ernerfeldt | `crates/aurora-viewer/src/ui/scroll_area.rs` | MIT OR Apache-2.0, retained alongside this GPL-3.0-or-later adaptation |
| Screen space shadows of Bend Studio (`bend_sss_gpu.h`, `bend_sss_cpu.h`, as shipped in Days Gone) — Copyright © 2023 Sony Interactive Entertainment, ported to WGSL and Rust | `crates/aurora-render/src/shaders/contact_shadows.wgsl`, `crates/aurora-render/src/contact_shadows.rs` | Apache-2.0, notice retained at the top of `contact_shadows.wgsl` |
| Ground-truth ambient occlusion of Intel's XeGTAO (`XeGTAO.hlsli`, `vaGTAO.hlsl`, GameTechDev/XeGTAO), with its bent normals — Copyright © 2016-2021 Intel Corporation, ported to WGSL | `crates/aurora-render/src/shaders/gtao.wgsl`, `crates/aurora-render/src/gtao.rs` | MIT, notice retained at the top of `gtao.wgsl` |
| AMD FidelityFX Super Resolution 3.1, the upscaler (FidelityFX SDK 1.1.4, `sdk/include/FidelityFX/gpu/fsr3upscaler/` and the RCAS of `gpu/fsr1/ffx_fsr1.h`) — Copyright © 2024 Advanced Micro Devices, Inc., ported to WGSL and Rust | `crates/aurora-render/src/shaders/fsr/`, `crates/aurora-render/src/fsr.rs` | MIT ([LICENSE-FidelityFX.txt](crates/aurora-render/src/shaders/fsr/LICENSE-FidelityFX.txt)), retained alongside this GPL-3.0-or-later adaptation |
| AMD FidelityFX Frame Interpolation 1.1.3 and Optical Flow 1.1.2 (FidelityFX SDK 1.1.4, `sdk/include/FidelityFX/gpu/frameinterpolation/`, `gpu/opticalflow/`, `sdk/src/components/frameinterpolation/` and `opticalflow/`) — Copyright © 2024 Advanced Micro Devices, Inc., ported to WGSL and Rust | `crates/aurora-render/src/frame_gen.rs`, `crates/aurora-render/src/shaders/frame_gen.wgsl`, `crates/aurora-render/src/shaders/frame_gen_flow.wgsl` | MIT ([LICENSE-FidelityFX.txt](crates/aurora-render/src/shaders/fsr/LICENSE-FidelityFX.txt)), retained alongside this GPL-3.0-or-later adaptation |
| Spherical caps' intersection and cone specular occlusion of Google's Filament (`sphericalCapsIntersection`, `specularAO_Cones`, google/filament) — Copyright © 2018 The Android Open Source Project, rewritten in WGSL | `crates/aurora-render/src/shaders/common.wgsl` (`spherical_caps_intersection`, `cone_specular_occlusion`) | Apache-2.0, retained alongside this GPL-3.0-or-later adaptation |
| "Ambiance Heavy Rain Loop" by DWOBoyle (https://freesound.org/people/DWOBoyle/sounds/136971/); changed: levelled, converted to 48 kHz stereo Ogg Vorbis (built into the executable; the changes in [README.md](assets/rain/README.md)) | `assets/rain/rain-heavy.ogg` | CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/) |
| "Light Rain" by Jeffreys2 (https://freesound.org/people/Jeffreys2/sounds/137022/) and "Rain Indoor Cabin (loop)" by PhilllChabbb (https://freesound.org/people/PhilllChabbb/sounds/232731/), cut, levelled and looped (built into the executable; changes in [README.md](assets/rain/README.md)) | `assets/rain/rain-light.ogg`, `assets/rain/rain-roof.ogg` | CC0 1.0 |
| "Three mighty thunders in row" by Nimlos (https://freesound.org/people/Nimlos/sounds/522025/), cut into five clips and cleaned (built into the executable; changes in [README.md](assets/rain/README.md)) | `assets/rain/thunder-*.ogg` | CC0 1.0 |
| "Snow 004" from ambientCG (https://ambientcg.com/view?id=Snow004), downscaled and packed (built into the executable; changes in [README.md](assets/snow/README.md)) | `assets/snow/snow-normal-height.png`, `assets/snow/snow-color-roughness.png` | CC0 1.0 |
| "Foam 003" from ambientCG (https://ambientcg.com/view?id=Foam003), downscaled and packed (built into the executable; changes in [README.md](assets/water/README.md)) | `assets/water/foam-lace-height.png` | CC0 1.0 |
| "Rough Snow Surface" by Lucas Anton Gomez, 3DTexel (https://3dtexel.com/product/rough-snow-pbr-material/), downscaled and packed (built into the executable; changes in [README.md](assets/snow/README.md)) | `assets/snow/snow-rough-normal-height.png` | CC0 1.0 |
| "Oiiaioooooiai Cat" by Zhuier (https://sketchfab.com/3d-models/oiiaioooooiai-cat-30d27bf7fb224849b76e208a6eccdb36); changed: texture reduced to 1024 x 1024 and packed with the model into one GLB (built into the executable; changes in [README.md](assets/models/README.md)) | `assets/models/spinning-cat.glb` | CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/) |

Fonts keep their own license (the OFL allows bundling them with software under
any license). The license texts of the fonts are next to them.

## Media plugins

Web pages and video on media faces go through a separate pack, built by the
"Media plugins" workflow (`.github/workflows/media-plugins.yml`) and published
as the GitHub releases `media-plugins-<n>`. The viewer downloads it when media
need it and installs it in the user's data folder. Each release attaches the
license texts (`LICENSES\` in the archive) and the corresponding source of the
Linden Lab code. On Windows, video plays in the built-in browser. On Linux, it
plays through the system's GStreamer, which the pack does not include.

| Component | License |
|---|---|
| `SLPlugin.exe`, `media_plugin_cef.dll` (Windows; the packs up to 4 also `media_plugin_libvlc.dll`), `SLPlugin`, `libmedia_plugin_cef.so`, `libmedia_plugin_gstreamer.so` (Linux), built from a pinned commit of the Firestorm sources, on Windows with the patches named below | LGPL 2.1 (the commit is named in the pack's `aurora-media-plugins.json` and in the release notes) |
| `media_plugin_cef.exe` (Windows): CEF's `bootstrap.exe`, renamed | BSD-3-Clause and the licenses of Chromium's third-party code |
| The patches of `packaging/media-plugins/`, by Craeton; those for Windows are in part after Alchemy Viewer's web page host (AlchemyViewer/Alchemy 35695a1b37 and AlchemyViewer/dullahan 5bfd90bbbd, Copyright (C) 2026, Alchemy Viewer Project) | LGPL 2.1 for the Firestorm sources, MIT for Dullahan |
| Dullahan, Copyright (c) 2016, Linden Research, Inc. (built from its source with those patches on Windows and Linux; Linden Lab's prebuilt package on macOS) | MIT |
| Chromium Embedded Framework (Linden Lab's prebuilt package) | BSD-3-Clause and the licenses of Chromium's third-party code |
| LibVLC and its modules (Linden Lab's prebuilt package of VLC 3.0; macOS, and Windows in the packs up to 4) | LGPL 2.1 or later; some modules GPL 2 or later |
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

## Mesh tangent generation

Aurora's mesh tangent generator in `scene/tangents/frames/edges.rs`
includes an altered implementation of the vertex grouping and edge
ordering in Bevy MikkTSpace 1.0.0. The independent Rust implementation
in `crates/aurora-mesh/src/tangents.rs` and its submodules also follows
the MikkTSpace reference and Bevy MikkTSpace for vertex grouping,
tie breaking and summation order.
The original notices follow.

```
Copyright (C) 2011 by Morten S. Mikkelsen

This software is provided 'as-is', without any express or implied
warranty.  In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.

Copyright (c) 2017 The mikktspace Library Developers

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Mesh triangle ordering

The triangle ordering in `crates/aurora-assets/src/mesh/order16.rs`,
`crates/aurora-mesh/src/order.rs` and `order/lanes.rs` adapts `vcacheoptimizer.cpp` from meshoptimizer 1.3, bundled with meshopt
0.7.0. The original MIT notice from `meshoptimizer.h` follows.

```
Copyright (c) 2016-2026 Arseny Kapoulkine

Permission is hereby granted, free of charge, to any person
obtaining a copy of this software and associated documentation
files (the "Software"), to deal in the Software without
restriction, including without limitation the rights to use,
copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.
```

## Rust dependencies

The crates built into Aurora Viewer (see `Cargo.lock`) are under licenses
compatible with the GPL version 3 (mostly MIT and/or Apache-2.0).
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) lists each of them with its
license, and gives the license texts and the copyright notices their authors
ask to keep; the viewer shows it in Help › About, Libraries tab. It is
generated from `Cargo.lock` by `scripts/third-party-licenses.ps1`.

That list includes the native code some crates compile into the viewer, with
its own notices: libvorbis with the
aoTuV tuning and libogg (`aotuv_lancer_vorbis_sys`, `ogg_next_sys`,
BSD-3-Clause), mimalloc (`libmimalloc-sys`, MIT), AWS-LC and ring, the TLS
cryptography (`aws-lc-sys`, `ring`: ISC, Apache-2.0 and the OpenSSL and
BoringSSL notices they carry), the OpenXR loader (`openxr-sys`, Apache-2.0) and
egui's default fonts (`epaint_default_fonts`: Ubuntu Font Licence 1.0 and SIL
Open Font License 1.1).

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

## Pose stand by Cinder Roxley

The pose stand (`crates/aurora-viewer/src/pose_stand.rs`,
`ui/pose_stand.rs`, `app/pose_stand.rs`; also followed in `app.rs` and
`app/avatar_health.rs`) is a port of Firestorm's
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
`app/attention.rs`, `world/attention.rs`, `world/mod.rs`) follow Firestorm's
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
`app/chat_commands.rs`; also followed in `camera/mod.rs`,
`world/rlva/policy.rs`, `world/rlva/sitting.rs` and
`world/rlva/interaction_parity_tests.rs`) are a port of Firestorm's
`newview/chatbar_as_cmdline.cpp`, which is not LGPL: Modular Systems released
it under the 3-clause BSD licence. Its notice is kept here and at the top of
`cmdline/mod.rs`. The LSL preprocessor
(`crates/aurora-viewer/src/ui/scripts/preprocessor/`, `app/scripts.rs`), a port of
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
(`crates/aurora-viewer/src/ui/people/sets.rs`, `ui/people/sets/sidebar.rs`,
`ui/people/sheet.rs`, `ui/contacts.rs`, `ui/contacts/set_editor.rs`,
`ui/contacts/set_options.rs`, `ui/contacts/drag.rs`,
`ui/contacts/importing.rs`, `ui/contacts/quick_sort.rs`,
`ui/contacts/visuals.rs`, `ui/contacts/window_tests.rs`, `ui/colors.rs`,
`ui/context.rs`, `ui/context/entries.rs`, `world/contact_sets.rs`,
`world/contact_sets/appearance.rs`, `world/contact_sets/appearance_tests.rs`,
`world/contact_sets/importing.rs`, `world/contact_sets/notices.rs`) follow Firestorm's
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

Copyright (C) 2012 arminweatherwax (at) lavabit.com
You can use it under the following license:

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
- The resize of a texture upload (`crates/aurora-assets/src/resize.rs`),
  which follows what `encode::resize` of the pnj2k crate 0.3.0
  (<https://github.com/AlchemyViewer/pnj2k>) gives: Copyright (c) 2026 Rye
  (MIT OR Apache-2.0, used here under Apache-2.0).

## MIT notices

The code and data below are under the MIT License. Their copyright notices
are these, each with the permission notice that follows the list:

- XeGTAO: Copyright (C) 2016-2021, Intel Corporation
- AMD FidelityFX Super Resolution 3.1: Copyright (C) 2024 Advanced Micro
  Devices, Inc.
- BakingLab (the ACES fit): Copyright (c) 2016 MJP
- Tabler Icons: Copyright (c) 2020-2026 Paweł Kuna
- LSL and SLua keyword definitions (secondlife/lsl-definitions): Copyright (c)
  2025 Linden Research, Inc.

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

## egui's list rows

`ScrollArea::show_rows` of `crates/aurora-viewer/src/ui/scroll_area.rs` is
adapted from egui's own (`containers/scroll_area.rs`, egui 0.37,
<https://github.com/emilk/egui>), MIT OR Apache-2.0, used here under the MIT
License. Changed: the room a row can take ends at the edge of the view.

Copyright (c) 2018-2021 Emil Ernerfeldt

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
