# Snow textures

The detail of the snow lying on the ground (Aurora Weather;
`crates/aurora-viewer/src/scene/snow_detail.rs`, env.wgsl `snow_cover_lit`).

| File | Source | Licence |
|---|---|---|
| `snow-normal-height.png` | "Snow 007 A" from ambientCG, https://ambientcg.com/view?id=Snow007A (1K-JPG download) | CC0 1.0 |
| `snow-color-roughness.png` | the same | CC0 1.0 |
| `snow-rough-normal-height.png` | "Rough Snow Surface" by Lucas Anton Gomez, 3DTexel, https://3dtexel.com/product/rough-snow-pbr-material/ | CC0 1.0 |

The two Snow 007 A files are packed with Python and Pillow: each map
resized from 1024 × 1024 to 512 × 512 with Lanczos and saved as an 8 bit
RGBA PNG.

`snow-color-roughness.png`:

- RGB: `Snow007A_1K-JPG_Color.jpg` (sRGB), its blue tint taken out: each
  texel set to its own luminance (Pillow "L"), then a faint blue only in the
  cavities from the height map: R × (1 − 0.02 (1 − t)), G × (1 − 0.01 (1 − t)),
  t the height from its 2nd to its 98th percentile, 0 to 1.
- A: `Snow007A_1K-JPG_Roughness.jpg` (perceptual roughness).

`snow-normal-height.png`:

- RGB: `Snow007A_1K-JPG_NormalGL.jpg` (tangent space, OpenGL convention:
  +y up), its mean x, y tilt subtracted and renormalized (about 0 for this
  map).
- A: `Snow007A_1K-JPG_Displacement.jpg` (height, 1 high).

Albedo: env.wgsl `SNOW_ALBEDO` (0.972) scales the colour so its 99th
percentile luminance is 0.83 linear. `SNOW_MEAN_BASE` (env.wgsl, also in
object.wgsl's avatar snow and rt_snow.wgsl `SNOW_HIT_ALBEDO`) is this PNG's
mean linear colour times 0.972, (0.784, 0.794, 0.804), and
`SNOW_HIT_ROUGHNESS` its mean roughness, 0.715: update them with it. The
tile size (env.wgsl `SNOW_TILE`, 1.6 m) is not from the source, which states
no real size.

`snow-rough-normal-height.png`: the 2K normal map (its green turned over,
to the OpenGL convention) and height map, downscaled to 512 × 512
(Lanczos) and packed into one RGBA PNG: RGB the normal, A the height.
