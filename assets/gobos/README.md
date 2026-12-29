# Gobos

Pictures that a studio spot of the photo mode projects in place of its round
beam, built into the viewer (`crates/aurora-viewer/src/snapshot/gobos.rs`) and
shown in the Gobos tab of the texture picker under their maker's name. Each one
is a greyscale PNG, square (a spot lights the square of its frustum: another
shape is stretched over it) and black at its border (or the light ends in a
straight line).

A new gobo takes a name in `gobos.rs` that never changes afterwards: the camera
presets keep it.

## Kissmy Spicoli

Three pictures made by **Kissmy Spicoli** for the KLight of their viewer KStorm.
They offered them to Aurora in
[issue #7289](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/7289) on
2026-12-26, from the folder `assets/my_lights` of their viewer K-Aurora
(<https://github.com/kiss-spicoli/K-Aurora>, commit
`46960ed0b37fb90a663efe70401ffb5126e1d613`), whose README dedicates them to the
public domain (CC0 1.0, <https://creativecommons.org/publicdomain/zero/1.0/>).

| File | Their file | Changes |
|---|---|---|
| `kissmy-spicoli/sharp-circle.png` | `circle.png` | none |
| `kissmy-spicoli/soft-circle.png` | `circle-50-70.png` | none |
| `kissmy-spicoli/window.png` | `gobo-window.png` (512 x 1024) | centered on a black square of 1024 x 1024, for its panes to keep their proportions |

Before that, K-Aurora had made them smaller and greyscale (the circles were 1024
x 1024, in color).

## Sable Sunset

17 pictures made by **Sable Sunset**, who gave them to the Aurora team for the
viewer and is glad to be credited under the avatar name
Sable Sunset (agreed on 2026-12-26). The pictures remain Sable Sunset's work.

| File in `sable-sunset/` | Their file |
|---|---|
| `art-deco.png` | `geo_art_deco.png` |
| `bare-branches.png` | `branches_bare.png` |
| `bark.png` | `breakup_bark.png` |
| `beauty-dish.png` | `beauty_dish.png` |
| `clouds.png` | `clouds_fractal.png` |
| `dappled-leaves.png` | `leaves_dappled.png` |
| `dots.png` | `breakup_dots.png` |
| `flames.png` | `flame_flicker.png` |
| `georgian-window.png` | `windows_georgian.png` |
| `grain.png` | `texture_grain.png` |
| `honeycomb.png` | `hard_grid.png` |
| `moroccan-tiles.png` | `geo_moroccan.png` |
| `sixteen-panes.png` | `windows_16pane.png` |
| `star.png` | `flare_8point.png` |
| `strip-light.png` | `stripbox_falloff.png` |
| `water-ripples.png` | `caustic_water.png` |
| `window-blinds.png` | `window_blinds.png` |

Changes, from color pictures of 2048 x 2048: made 1000 x 1000 (bicubic) and
greyscale; their darkest grey (up to 16 of 255, the noise of the black parts)
made black and the others stretched from there to white; the outermost 4 pixels
faded, 60 for the Georgian window, which runs off its picture; centered on a
black square of 1024 x 1024. An eighteenth, `spot_round.png`, is left out: it is
nearly the sharp circle above.
