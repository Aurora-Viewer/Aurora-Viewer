# Aurora 3D

`aurora-3d.glb` is a test file of the importer: a self-contained GLB with
a mesh, a material and an embedded PNG texture (2,342 triangles), which the
import tests load from disk. It is only read by tests and is not built into
the viewer.

The scene, nodes and meshes are named **Aurora 3D**. The material, textures,
images, buffers, buffer views, accessors and samplers share that prefix.

# Spinning cat

`spinning-cat.glb` is "Oiiaioooooiai Cat" by Zhuier
(https://sketchfab.com/3d-models/oiiaioooooiai-cat-30d27bf7fb224849b76e208a6eccdb36),
under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/): 15,774
triangles, one morph target (the cat flattened into a loaf) and its spin
animation.

Changes from the author's file: the 4096 x 4096 PNG colour texture is
reduced to 1024 x 1024 and stored as a JPEG, and the `.gltf`, its `.bin`
and the texture are packed into one GLB. The geometry, the morph target and
the animation are untouched. The author, the source and the licence stay in
the file's `asset.extras`, with a note of these changes.

The viewer reads the mesh, its morph target and its texture
(`crates/aurora-viewer/src/scene/spinning_cat.rs`); it moves the cat itself.
