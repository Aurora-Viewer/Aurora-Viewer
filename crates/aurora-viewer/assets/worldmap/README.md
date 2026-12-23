# World map sectors

`atlas-agni-1.0.json`: **ATLAS Agni 1.0** by **Veyrn Ashrynthal** (Persistence
Lab), 394 named sectors of Second Life's main grid (Agni), dated 2026-12-17.
It is the author's `ATLAS_394_v1.0.json`, unchanged (SHA-256
`6ab21ebabb12afddfaf7bcf7b98658a429ce460e7b3698ddfe705a5768e425a6`).

The sectors are the community's names for areas of the grid: about fifteen
are Linden Lab's own (Sansara, Heterocera, Jeogeot, Bellisseria…), the others
were named by the author (rows A to N, from the stars at the top to the deepest
abyss at the bottom). They are not Linden Lab's geography, and say nothing of
who owns a region, who may enter it or whether a teleport there is safe.

The viewer builds the file into its executable and draws it on the world map
(`crates/aurora-viewer/src/ui/worldmap/sectors.rs`): the sectors' borders and
names, and the sector under the pointer in the map's tooltip, on Agni only.
Nothing of it is sent to the grid.

`crates/aurora-viewer/src/ui/worldmap/fixtures/atlas-agni-1.0-cases.csv` is the
author's own acceptance test of the data (`ATLAS_Recette_XY_v1.0.csv` of the
ATLAS Aurora kit 1.0, unchanged, its column names in French): 417 positions,
every sector, the atlas's edges and both sides of a border.

Both files are under the Creative Commons Attribution 4.0 licence
(https://creativecommons.org/licenses/by/4.0/), as their author published them
on 2026-12-19: "I publish ATLAS Agni 1.0 (ATLAS_394_v1.0.json and its test file
ATLAS_Recette_XY_v1.0.csv) under CC BY 4.0, credited to Veyrn Ashrynthal." The
author remains their owner. A version of the viewer that keeps or changes them
keeps this credit and the licence's link, and says what it changed.

A new edition of the atlas replaces the file as published, with its new name,
digest and acceptance cases, after a review of the three together, and once its
author has said its licence: the words above name the edition 1.0 only.
