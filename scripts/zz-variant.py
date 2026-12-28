"""Provisional, removed before the merge: writes a variant of object.wgsl.
zz-variant.py <name>; `now` puts the file back as committed."""
import pathlib
import subprocess
import sys

PATH = "crates/aurora-render/src/shaders/object.wgsl"
PACK = "    return pack2x16snorm(oct_encode(n) * 2.0 - vec2<f32>(1.0));\n"
PACK_INT = """    let e = vec2<i32>(floor(clamp(oct_encode(n) * 2.0 - vec2<f32>(1.0), vec2<f32>(-1.0), vec2<f32>(1.0)) * 32767.0 + vec2<f32>(0.5)));
    return (bitcast<u32>(e.x) & 0xffffu) | (bitcast<u32>(e.y) << 16u);
"""
UNPACK = "    let e = round(unpack2x16snorm(bits) * 32767.0);\n"
UNPACK_INT = "    let e = vec2<f32>(f32(bitcast<i32>(bits << 16u) >> 16u), f32(bitcast<i32>(bits) >> 16u));\n"
USE = "    let n = once_normal(b.y);\n"
VARIANTS = {
    "now": [],
    "pack": [(PACK, PACK_INT)],
    "unpack": [(UNPACK, UNPACK_INT)],
    "both": [(PACK, PACK_INT), (UNPACK, UNPACK_INT)],
    # every normal up if the word is zero, down if it is not
    "word": [(USE, "    let n = vec3<f32>(0.0, 0.0, select(-1.0, 1.0, b.y == 0u));\n")],
}
name = sys.argv[1]
text = subprocess.run(["git", "show", f"HEAD:{PATH}"], check=True, capture_output=True).stdout.decode("utf-8")
for old, new in VARIANTS[name]:
    assert text.count(old) == 1, old
    text = text.replace(old, new)
pathlib.Path(PATH).write_bytes(text.encode("utf-8"))
print("shader variant:", name)
