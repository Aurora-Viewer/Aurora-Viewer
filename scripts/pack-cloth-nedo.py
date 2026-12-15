"""Repack the NeDO checkpoint in NOTICE.md. Only needed to reproduce the asset.

Usage: python scripts/pack-cloth-nedo.py 2026-12-05.pt cloth-nedo.f32
Requires NumPy and PyTorch. The viewer embeds the result directly.
"""
import hashlib
import io
import sys
from pathlib import Path

import numpy as np
import torch

SOURCE = "2be06733c735120e89ad008b1a79e216290a3026db9b83d5cb6389e06b3c498f"
PACKED = "e5062717b91d88810486e271525d918b5d7fd4005320419819b164129da420ee"


def pack(raw):
    # Offsets in cloth_nedo.wgsl depend on this exact model and layer order.
    if hashlib.sha256(raw).hexdigest() != SOURCE:
        raise ValueError("Expected the published 2026-12-05.pt checkpoint")
    state = torch.load(io.BytesIO(raw), map_location="cpu", weights_only=True)
    parts = []
    for name, tensor in state["network"].items():
        v = tensor.numpy().astype("<f4")
        if v.ndim == 2:
            rows, cols = v.shape
            v = np.pad(v, ((0, -rows % 4), (0, -cols % 4)))
            # Adjacent GPU lanes evaluate successive output channels.
            v = v.reshape(len(v), -1, 4).transpose(1, 0, 2)
        elif v.ndim == 1:
            v = np.pad(v, (0, -len(v) % 4))
        else:
            raise ValueError(name)
        parts.append(v.tobytes())
    data = b"".join(parts)
    if hashlib.sha256(data).hexdigest() != PACKED:
        raise ValueError("Unexpected packed model")
    return data


if __name__ == "__main__":
    source, dest = map(Path, sys.argv[1:])
    dest.write_bytes(pack(source.read_bytes()))
