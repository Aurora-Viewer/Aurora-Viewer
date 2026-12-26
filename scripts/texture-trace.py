#!/usr/bin/env python3
"""Where the textures wait between the server and the screen.

Reads the file that a viewer started with `AURORA_TEXTURE_TRACE=<file.csv>`
writes (docs/TESTING.md): one line for each step that each texture passes.

    python scripts/texture-trace.py run.csv              # one run
    python scripts/texture-trace.py old.csv new.csv ...  # runs side by side

Compare runs of the same scene only, taken in turns (old, new, new, old): the
other programs of the PC count for much, and `others` says how much (on Windows
only).
"""

import bisect
import collections
import sys

# From one step to the next: what the texture waits for.
STEPS = [
    ("Known", "Asked", "known to asked"),
    ("Asked", "Replied", "network"),
    ("Queued", "Started", "a free worker"),
    ("Started", "Decoded", "decode"),
    ("Decoded", "Staged", "staging memory"),
    ("Staged", "Picked", "taken by a frame"),
    ("Picked", "Copied", "copied to the card"),
    ("Copied", "Shown", "on screen"),
    ("Known", "Shown", "KNOWN TO SCREEN"),
]


def share(values, part):
    """The value that `part` of them do not exceed."""
    values = sorted(values)
    return values[min(len(values) - 1, int(part * len(values)))] if values else None


def read(path):
    rows = []
    with open(path, encoding="utf-8") as f:
        next(f)
        for line in f:
            parts = line.rstrip("\n").split(",")
            if len(parts) == 5:
                rows.append((int(parts[0]), parts[1], *map(int, parts[2:])))
    rows.sort()
    return rows


def arrival(rows):
    """When the crowd comes: the first second that brings 20 new textures."""
    first = {}
    for us, step, who, *_ in rows:
        if who and step in ("Known", "Asked", "Queued"):
            first.setdefault(who, us)
    times = sorted(first.values())
    return next((a for a, b in zip(times, times[20:]) if b - a < 1e6), times[0] if times else 0)


def pictures(rows):
    """Each picture that a frame copied: the time of each of its steps."""
    handed = [(us, value) for us, step, _, _, value in rows if step == "Handed"]
    shown = {value: us for us, step, _, _, value in rows if step == "Shown"}
    seen = collections.defaultdict(dict)
    under_way = collections.defaultdict(dict)
    made = []
    for us, step, who, level, _ in rows:
        if not who:
            continue
        if step in ("Known", "Asked", "Replied"):
            seen[who].setdefault(step, us)
        elif step == "Queued":
            under_way[who][level] = dict(seen[who], Queued=us)
        elif step in ("Started", "Decoded", "Staged", "Picked"):
            under_way[who].get(level, {})[step] = us
        elif step == "Copied":
            # (one that the disk cache had ready was never queued)
            picture = under_way[who].pop(level, None) or dict(seen[who])
            picture["Copied"] = us
            i = bisect.bisect_left(handed, (us, 0))
            if i < len(handed) and handed[i][1] in shown:
                picture["Shown"] = shown[handed[i][1]]
            made.append((who, level, picture))
    return made


def report(path):
    rows = read(path)
    made = pictures(rows)
    begin = arrival(rows)
    end = max((p["Copied"] for *_, p in made), default=begin)
    frames = [us for us, step, *_ in rows if step == "Frame" and begin <= us <= end]
    spans = [(b - a) / 1e3 for a, b in zip(frames, frames[1:])]
    others = [value / 100 for us, step, _, _, value in rows if step == "Others" and begin <= us <= end]
    copies = collections.defaultdict(list)
    for who, level, picture in made:
        copies[who].append((level, picture["Copied"]))
    ready = {
        "first pixels": [min(us for _, us in c) for c in copies.values()],
        # (blurred or not, when it was made from the first bytes)
        "right size": [min(us for level, us in c if level == min(c)[0]) for c in copies.values()],
        "final picture": [max(us for _, us in c) for c in copies.values()],
    }
    out = {
        "textures": len(copies),
        "pictures": len(made),
        "provisional ones": sum(1 for r in rows if r[1] == "Early"),
        "others, processors": share(others, 0.5),
        "frame, median ms": share(spans, 0.5),
        "frame, 99 % ms": share(spans, 0.99),
        "frame, longest ms": max(spans, default=None),
    }
    for name, times in ready.items():
        for part in (0.5, 0.9, 1):
            at = share(times, part)
            out[f"{name}, {part:.0%} s"] = None if at is None else (at - begin) / 1e6
    for a, b, name in STEPS:
        took = [(p[b] - p[a]) / 1e3 for *_, p in made if a in p and b in p]
        out[f"{name}, median ms"] = share(took, 0.5)
        out[f"{name}, 90 % ms"] = share(took, 0.9)
    return out


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    runs = [report(path) for path in sys.argv[1:]]
    for i, path in enumerate(sys.argv[1:], 1):
        print(f"{i}: {path}")
    for name in runs[0]:
        cells = ["-" if r[name] is None else str(r[name]) if isinstance(r[name], int) else f"{r[name]:.2f}" for r in runs]
        print(f"{name:28}" + "".join(f"{cell:>12}" for cell in cells))


if __name__ == "__main__":
    main()
