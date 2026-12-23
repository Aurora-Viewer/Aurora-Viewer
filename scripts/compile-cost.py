#!/usr/bin/env python3
"""The viewer crate's compile cost: lines of LLVM IR per Rust function.

The time a build of the viewer crate spends in LLVM follows the amount of IR
rustc hands it, and most of that IR is copies of generic functions: one copy
per type they are called with, and every closure is a type of its own. This
script counts it the way cargo-llvm-lines does, with nothing to install:

1. `cargo rustc` of the viewer crate with `--emit=llvm-ir
   -Cno-prepopulate-passes`: rustc writes the IR of each codegen unit before
   LLVM optimises it (several GB). The link then fails, which is expected:
   the objects it would link are not written.
2. The copies of each function are grouped by their source location (the
   debug info of each definition), and the report lists the IR by codegen
   unit, by crate of the source, by source file, by function with all its
   copies, and the viewer's own generic functions on their own: the ones a
   thin generic shell around one `dyn` body would shrink (AGENTS.md,
   section 5, "A helper generic over a closure is a thin shell").

Usage (from the repository root):

    python scripts/compile-cost.py                     # dev profile, the default build
    python scripts/compile-cost.py --release --features xr-static-loader
                                                       # what a release build compiles
    python scripts/compile-cost.py --compare <dir>     # against an earlier run's folder
    python scripts/compile-cost.py --parse-only --keep # the kept .ll files again

The report and its CSV files go to `compile-cost/` in Cargo's target folder
(`--out`); the .ll files are deleted once read, unless `--keep`, and
`--parse-only` reads again only those of a build that reached the link. One
run at a time in a checkout: a run deletes the profile's .ll files before it
builds. `scripts/test-compile-cost.py` tests the script without a build.
Copies are counted the same in
both profiles; lines differ a little (the release profile inlines more), so
compare runs of the same profile and features. The build goes through the
build gate like any other (AGENTS.md, section 5, "Build slots"); a release
run needs about 20 GB of memory and 7 GB of disk for the IR.
"""

import argparse
import collections
import csv
import json
import os
import re
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

DEFINE = re.compile(r'^define\b[^@]*@("(?:[^"\\]|\\.)*"|[-\w.$]+)\(')
DBG = re.compile(r'!dbg !(\d+)')
META = re.compile(r'^!(\d+) = (?:distinct )?!(DISubprogram|DIFile|DINamespace|DICompositeType)\((.*)\)\s*$')
FIELD = re.compile(r'(\w+): ("(?:[^"\\]|\\.)*"|!\d+|[\w.-]+)')
# LLVM writes a backslash as \\ and other bytes as \XX
HEX = re.compile(r'\\(\\|[0-9A-Fa-f]{2})')
LEGACY_HASH = re.compile(r'17h[0-9a-f]{16}E$')
META_ID = re.compile(r'^!(\d+) = ')
REF = re.compile(r'!(\d+)')
QUOTED = re.compile(r'"(?:[^"\\]|\\.)*"')
COLOUR = re.compile(r'\x1b\[[0-9;]*m')
LINE_SUFFIX = re.compile(r':\d+$')
# in the profile folder: the .ll files of the last build that reached the link
IR_LIST = 'compile-cost-ir.txt'


def unquote(value):
    if not value.startswith('"'):
        return value
    raw = HEX.sub(lambda m: '\\' if m.group(1) == '\\' else chr(int(m.group(1), 16)), value[1:-1])
    # the hex escapes are UTF-8 bytes
    try:
        return raw.encode('latin-1').decode('utf-8')
    except (UnicodeEncodeError, UnicodeDecodeError):
        return raw


def fields(body):
    return dict(FIELD.findall(body))


def demangle_legacy(symbol):
    """_ZN3foo3bar17h0123456789abcdefE -> foo::bar, for a definition without
    debug info."""
    if not symbol.startswith('_ZN'):
        return symbol
    parts, i = [], 3
    while i < len(symbol) and symbol[i].isdigit():
        j = i
        while j < len(symbol) and symbol[j].isdigit():
            j += 1
        n = int(symbol[i:j])
        parts.append(symbol[j:j + n])
        i = j + n
    if parts and re.fullmatch(r'h[0-9a-f]{16}', parts[-1]):
        parts.pop()
    text = '::'.join(parts)
    for a, b in (('$LT$', '<'), ('$GT$', '>'), ('$u20$', ' '), ('$RF$', '&'), ('$C$', ','),
                 ('$u7b$', '{'), ('$u7d$', '}'), ('$BP$', '*'), ('..', '::')):
        text = text.replace(a, b)
    return text


def strip_generics(name):
    """`name` without its generic arguments: `f<fn() -> u32>` is `f` (the
    `>` of a return arrow closes nothing)."""
    out, depth = [], 0
    for i, ch in enumerate(name):
        if ch == '<':
            depth += 1
        elif ch == '>' and depth and not (i and name[i - 1] == '-'):
            depth -= 1
        elif not depth:
            out.append(ch)
    return ''.join(out)


def short_path(directory, filename):
    """A source path as the report shows it: relative to the repository,
    `<crate>-<version>/…` for a dependency, `std:<crate>/…` for the standard
    library."""
    absolute = len(filename) > 1 and (filename[1] == ':' or filename.startswith(('/', '\\')))
    path = (filename if absolute else directory.rstrip('/\\') + '/' + filename).replace('\\', '/')
    low = path.lower()
    root = ROOT.replace('\\', '/').rstrip('/').lower() + '/'
    if low.startswith(root):
        return path[len(root):]
    # ~/.cargo/registry/src/<index>/<crate-version>/…, or a remapped
    # …/registry/<hash>/<crate-version>/…
    k = low.find('/registry/')
    if k >= 0:
        parts = path[k + len('/registry/'):].split('/')
        skip = 2 if parts[0].lower() == 'src' else 1
        return '/'.join(parts[skip:]) or path
    k = low.find('/git/checkouts/')
    if k >= 0:
        return git_path(path[k + len('/git/checkouts/'):].split('/')) or path
    k = low.find('/library/')
    if k >= 0 and ('rustc' in low or 'rustlib' in low):
        return 'std:' + path[k + len('/library/'):]
    k = low.find('/crates/')
    if k >= 0:
        return path[k + 1:]
    return path


def git_path(parts):
    """`<repository>-<hash>/<revision>/<crate folder>/src/…` of a Git
    dependency as `<crate>@<revision>/src/…`: its crate is the folder above
    `src`, or the repository when the crate is at its root."""
    if len(parts) < 3:
        return ''
    repository = re.sub(r'-[0-9a-f]{16}$', '', parts[0])
    revision, rest = parts[1], parts[2:]
    if 'src' in rest:
        at = rest.index('src')
    else:
        at = 1 if len(rest) > 1 else 0  # build.rs and the like, at the crate's root
    crate = rest[at - 1] if at else repository
    return f'{crate}@{revision}/' + '/'.join(rest[at:])


def origin(path):
    if path.startswith('std:'):
        return 'std:' + path[4:].split('/', 1)[0]
    if path.startswith('crates/'):
        return path.split('/')[1]
    if path.startswith('target/'):
        return 'build output'
    head = path.split('/', 1)[0]
    if '@' in head:
        return head.split('@', 1)[0]
    m = re.match(r'(.+?)-\d+\.\d+', head)
    return m.group(1) if m else head


def parse(path):
    """The definitions of one .ll file (symbol, lines, debug id) and its
    debug metadata. Stops the script on a file cut short."""
    funcs, meta = [], {}
    current, start, dbg = None, 0, None
    flags, last_id, used, line = False, -1, -1, '\n'
    with open(path, 'r', encoding='utf-8', errors='replace') as f:
        for n, line in enumerate(f):
            if current is not None:
                if line.startswith('}'):
                    funcs.append((current, n - start + 1, dbg))
                    current = None
                continue
            first = line[:1]
            if first == 'd' and line.startswith('define'):
                m = DEFINE.match(line)
                if m:
                    current, start = m.group(1).strip('"'), n
                    d = DBG.search(line)
                    dbg = d.group(1) if d else None
            elif first == '!':
                m = META.match(line)
                if m:
                    meta[m.group(1)] = (m.group(2), m.group(3))
                    # the nodes the report reads point forward too (a
                    # subprogram to its file and scope)
                    refs = REF.findall(QUOTED.sub('', m.group(3)))
                    used = max(used, max(map(int, refs), default=-1))
                m = META_ID.match(line)
                if m:
                    last_id = max(last_id, int(m.group(1)))
                elif line.startswith('!llvm.module.flags'):
                    flags = True
    used = max(used, max((int(d) for _, _, d in funcs if d is not None), default=-1))
    check_complete(path, current, flags, last_id, used, line)
    return funcs, meta


def check_complete(path, current, flags, last_id, used, last_line):
    """A module LLVM finished writing ends with its named metadata
    (`!llvm.module.flags`) and then its numbered nodes, in order: a file cut
    short (rustc killed, disk full) lacks them, or some of the nodes its
    functions point to (`used`, the highest one the report reads: a
    function's subprogram, and the file and scopes that subprogram points
    to, which may come after it). Cargo's own exit code cannot tell, it fails
    at the link anyway."""
    problems = []
    if current is not None:
        problems.append(f'{current} cut short')
    if not flags:
        problems.append('no !llvm.module.flags')
    if used > last_id:
        problems.append(f'metadata node !{used} missing, the last one is !{last_id}')
    if not last_line.endswith('\n'):
        problems.append('its last line cut short')
    if problems:
        sys.exit(f'{path}: incomplete IR (' + '; '.join(problems) + '); the .ll files are kept')


def describe(dbg, meta, cache):
    """(source file, line, full name) of the subprogram `dbg`."""
    if dbg is None:
        return None
    hit = cache.get(dbg)
    if hit is not None:
        return hit
    entry = meta.get(dbg)
    if not entry or entry[0] != 'DISubprogram':
        return None
    f = fields(entry[1])
    name = unquote(f.get('name', '?'))
    path, line = '?', f.get('line', '0')
    file_entry = meta.get(f.get('file', '').lstrip('!'))
    if file_entry:
        ff = fields(file_entry[1])
        path = short_path(unquote(ff.get('directory', '""')), unquote(ff.get('filename', '""')))
    scope, sid, guard = [], f.get('scope', '').lstrip('!'), 0
    while sid and guard < 40:
        s = meta.get(sid)
        if not s or s[0] not in ('DINamespace', 'DICompositeType'):
            break
        sf = fields(s[1])
        scope.append(strip_generics(unquote(sf.get('name', '"?"'))))
        sid = sf.get('scope', '').lstrip('!')
        guard += 1
    full = '::'.join(reversed(scope)) + ('::' if scope else '') + strip_generics(name)
    hit = (path, line, full)
    cache[dbg] = hit
    return hit


def ir_files(profile_dir, since=0.0):
    """The viewer crate's .ll files of a profile, written after `since`:
    under `target/<profile>`, or `target/<triple>/<profile>` when a Cargo
    build target is set (`build.target`, CARGO_BUILD_TARGET); in `deps`, or
    in `build/aurora-viewer/<hash>/out` with Cargo's newer build folder
    layout."""
    target, profile = os.path.split(profile_dir)
    roots = [profile_dir]
    if os.path.isdir(target):
        roots += [os.path.join(target, d, profile) for d in sorted(os.listdir(target))
                  if os.path.isdir(os.path.join(target, d, profile))]
    found = []
    for root in roots:
        for sub in ('deps', os.path.join('build', 'aurora-viewer')):
            for dirpath, _, names in os.walk(os.path.join(root, sub)):
                for name in names:
                    if name.startswith('aurora_viewer') and name.endswith('.ll'):
                        path = os.path.join(dirpath, name)
                        if os.path.getmtime(path) >= since:
                            found.append(path)
    return sorted(found)


def target_dir():
    """Cargo's target folder: the repository's `target/`, unless
    CARGO_TARGET_DIR or a Cargo config moves it (`cargo metadata` follows
    both)."""
    command = ['cargo', 'metadata', '--format-version', '1', '--no-deps']
    try:
        done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True,
                              encoding='utf-8', errors='replace')
        return json.loads(done.stdout)['target_directory']
    except OSError as e:
        sys.exit(f'cargo not found: {e}')
    except (ValueError, KeyError, TypeError):
        sys.stderr.write(done.stderr)
        sys.exit(f'`{" ".join(command)}` exited with {done.returncode} without the target folder: see its errors above')


def kept_files(profile_dir):
    """The .ll files of the last build that reached the link, for
    --parse-only: never those a failed build left."""
    listing = os.path.join(profile_dir, IR_LIST)
    if not os.path.isfile(listing):
        sys.exit(f'no IR of a finished build under {profile_dir}: run without --parse-only, with --keep')
    with open(listing, encoding='utf-8') as f:
        files = [line.rstrip('\n') for line in f if line.strip()]
    if not files or not all(os.path.isfile(p) for p in files):
        sys.exit(f'{listing} names .ll files that are gone: run without --parse-only, with --keep')
    return files


def build(args, profile_dir):
    command = ['cargo', 'rustc', '--locked', '-p', 'aurora-viewer', '--bin', 'aurora-viewer']
    if args.release:
        command.append('--release')
    if args.features:
        command += ['--features', args.features]
    command += ['--', '--emit=llvm-ir', '-Cno-prepopulate-passes', '-Cpasses=name-anon-globals']
    listing = os.path.join(profile_dir, IR_LIST)
    if os.path.exists(listing):
        os.remove(listing)
    for old in ir_files(profile_dir):
        os.remove(old)
    print('$ ' + ' '.join(command), flush=True)
    start = time.time()
    # cargo's messages go on to the terminal as they come, and are read for
    # the link: rustc links once every codegen unit is written, so a link
    # error is the only failure that leaves the whole IR
    linked = False
    with subprocess.Popen(command, cwd=ROOT, stderr=subprocess.PIPE, text=True,
                          encoding='utf-8', errors='replace') as cargo:
        for line in cargo.stderr:
            sys.stderr.write(line)
            linked = linked or COLOUR.sub('', line).startswith('error: linking with')
        code = cargo.wait()
    seconds = time.time() - start
    files = ir_files(profile_dir, start - 1)
    if not files:
        sys.exit(f'cargo exited with {code} and wrote no .ll file: see its errors above')
    if code and not linked:
        sys.exit(f'cargo exited with {code} before the link: the IR may lack codegen units, see its errors above')
    if code:
        # a rustc killed while writing leaves a cut .ll file: `parse` refuses it
        print(f'cargo exited with {code} at the link: expected, the link has no objects to link', flush=True)
    # written whole or not at all: --parse-only must never read part of it
    os.makedirs(profile_dir, exist_ok=True)
    with open(listing + '.tmp', 'w', encoding='utf-8') as f:
        f.write(''.join(p + '\n' for p in files))
    os.replace(listing + '.tmp', listing)
    return files, seconds, ' '.join(command)


def report(files, out_dir, top):
    groups = collections.defaultdict(lambda: [0, 0, 0])  # copies, lines, biggest copy
    instances = []  # lines, name, where, codegen unit
    by_file = collections.Counter()
    by_origin = collections.Counter()
    cgus = []
    total_lines = total_funcs = 0
    for path in files:
        funcs, meta = parse(path)
        cache, cgu_lines = {}, 0
        cgu = os.path.basename(path)
        for symbol, lines, dbg in funcs:
            d = describe(dbg, meta, cache)
            if d:
                where, full, src = f'{d[0]}:{d[1]}', d[2], d[0]
            else:
                full = strip_generics(demangle_legacy(LEGACY_HASH.sub('E', symbol) if symbol.startswith('_ZN') else symbol))
                where, src = '(no debug info)', '(no debug info)'
            g = groups[(full, where)]
            g[0] += 1
            g[1] += lines
            g[2] = max(g[2], lines)
            instances.append((lines, full, where, cgu))
            by_file[src] += lines
            by_origin[origin(src)] += lines
            cgu_lines += lines
        cgus.append((cgu_lines, len(funcs), cgu, os.path.getsize(path)))
        total_lines += cgu_lines
        total_funcs += len(funcs)
        print(f'{cgu}: {len(funcs)} functions, {cgu_lines} lines', flush=True)

    ranked = sorted(groups.items(), key=lambda kv: -kv[1][1])
    with open(os.path.join(out_dir, 'ir-functions.csv'), 'w', newline='', encoding='utf-8') as f:
        w = csv.writer(f)
        w.writerow(['lines', 'copies', 'max_lines', 'function', 'source'])
        for (full, where), (copies, lines, mx) in ranked:
            w.writerow([lines, copies, mx, full, where])
    with open(os.path.join(out_dir, 'ir-files.csv'), 'w', newline='', encoding='utf-8') as f:
        w = csv.writer(f)
        w.writerow(['lines', 'source_file'])
        for src, lines in by_file.most_common():
            w.writerow([lines, src])
    instances.sort(key=lambda r: -r[0])

    copied = sum(lines for _, (copies, lines, _) in groups.items() if copies > 1)
    viewer = [(k, v) for k, v in ranked if k[1].startswith('crates/') and v[0] > 1]
    viewer_copied = sum(v[1] for _, v in viewer)

    def pct(n):
        return 100.0 * n / max(1, total_lines)

    r = [f'total: {total_lines} lines of IR, {total_funcs} function definitions, {len(files)} codegen units',
         f'in functions compiled more than once: {copied} lines ({pct(copied):.1f} %);'
         f' of them, generic functions of this repository: {viewer_copied} ({pct(viewer_copied):.1f} %)',
         '', '== codegen units: lines, functions, MB']
    for lines, n, cgu, size in sorted(cgus, reverse=True):
        r.append(f'{lines:>10} {pct(lines):5.1f}% {n:>7} {size / 1e6:8.0f}  {cgu}')
    r += ['', '== crate of the source']
    for o, lines in by_origin.most_common(25):
        r.append(f'{lines:>10} {pct(lines):5.1f}%  {o}')
    r += ['', f'== source files (top {top // 2})']
    for src, lines in by_file.most_common(top // 2):
        r.append(f'{lines:>10} {pct(lines):5.1f}%  {src}')
    r += ['', f'== generic functions of this repository, all their copies (top {top}): lines, copies, biggest copy']
    for (full, where), (copies, lines, mx) in viewer[:top]:
        r.append(f'{lines:>10} {pct(lines):5.1f}% {copies:>6} {mx:>8}  {full}  [{where}]')
    r += ['', f'== every function, all its copies (top {top}): lines, copies, biggest copy']
    for (full, where), (copies, lines, mx) in ranked[:top]:
        r.append(f'{lines:>10} {pct(lines):5.1f}% {copies:>6} {mx:>8}  {full}  [{where}]')
    r += ['', f'== biggest single functions (top {top // 2}): lines, codegen unit']
    for lines, full, where, cgu in instances[:top // 2]:
        r.append(f'{lines:>10} {pct(lines):5.1f}%  {full}  [{where}]  {cgu[-30:]}')
    summary = {'lines': total_lines, 'functions': total_funcs, 'codegen_units': len(files),
               'copied_lines': copied, 'repository_generic_lines': viewer_copied}
    return r, summary


def compare(old_dir, out_dir, summary, top):
    """Lines and functions against an earlier run, and the functions that
    moved the most."""
    check_finished(old_dir)
    with open(os.path.join(old_dir, 'summary.json'), encoding='utf-8') as f:
        old = json.load(f)

    def load(d):
        # a function is its name and its file: an edit above it moves its
        # line, not what it is (same-named functions of a file differ by
        # their path, `impl$N` and `closure$N` included). Two nested
        # functions of one name in sibling blocks of the same function share
        # that key and are added up: their net change is shown, where a key
        # with the line would show every function an edit moved as changed
        rows = collections.defaultdict(lambda: [0, 0])
        with open(os.path.join(d, 'ir-functions.csv'), encoding='utf-8', newline='') as f:
            for row in csv.DictReader(f):
                r = rows[(row['function'], LINE_SUFFIX.sub('', row['source']))]
                r[0] += int(row['lines'])
                r[1] += int(row['copies'])
        return rows

    before, after = load(old_dir), load(out_dir)
    r = ['', f'== against {old_dir}']
    for key, label in (('lines', 'lines of IR'), ('functions', 'function definitions'),
                       ('copied_lines', 'lines in functions compiled more than once')):
        a, b = old.get(key, 0), summary[key]
        r.append(f'{label}: {a} -> {b} ({100.0 * (b - a) / max(1, a):+.1f} %)')
    if 'build_seconds' in old and 'build_seconds' in summary:
        r.append(f"build to IR: {old['build_seconds']:.0f} s -> {summary['build_seconds']:.0f} s")
    moved = []
    for key in set(before) | set(after):
        a, b = before.get(key, (0, 0)), after.get(key, (0, 0))
        if a[0] != b[0]:
            moved.append((b[0] - a[0], key, a, b))
    moved.sort()
    r.append(f'functions that lost the most (top {top // 2}): lines before -> after, copies before -> after')
    for delta, (full, where), a, b in moved[:top // 2]:
        if delta < 0:
            r.append(f'{delta:>10}  {a[0]} -> {b[0]}, {a[1]} -> {b[1]}  {full}  [{where}]')
    r.append(f'functions that gained the most (top {top // 4})')
    for delta, (full, where), a, b in reversed(moved[-max(1, top // 4):]):
        if delta > 0:
            r.append(f'{delta:>+10}  {a[0]} -> {b[0]}, {a[1]} -> {b[1]}  {full}  [{where}]')
    return r


def check_finished(run_dir):
    """Stops the script unless `run_dir` holds a finished run: its
    summary.json (written last) and its function table."""
    for name in ('summary.json', 'ir-functions.csv'):
        if not os.path.isfile(os.path.join(run_dir, name)):
            sys.exit(f'{run_dir}: no {name}, not a finished run (summary.json is written last)')


def same_folder(a, b):
    """Whether two paths name one folder, through a link or a junction
    too."""
    try:
        return os.path.samefile(a, b)
    except OSError:  # one of them does not exist yet
        return os.path.realpath(a) == os.path.realpath(b)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('--release', action='store_true', help='the release profile (default: dev)')
    parser.add_argument('--features', help="the viewer crate's features, as for cargo")
    parser.add_argument('--out', help="folder of the report (default: compile-cost in Cargo's target folder)")
    parser.add_argument('--top', type=int, default=80, help='rows of the longest lists')
    parser.add_argument('--keep', action='store_true', help='keep the .ll files (several GB)')
    parser.add_argument('--parse-only', action='store_true', help='read the .ll files kept by --keep again, without building')
    parser.add_argument('--compare', metavar='DIR', help="an earlier run's folder (a copy of its --out)")
    args = parser.parse_args()

    target = target_dir()
    profile_dir = os.path.join(target, 'release' if args.release else 'debug')
    args.out = args.out or os.path.join(target, 'compile-cost')
    if args.compare:
        if same_folder(args.compare, args.out):
            sys.exit('--compare needs a copy of the earlier run, not the --out folder this run rewrites')
        check_finished(args.compare)
    os.makedirs(args.out, exist_ok=True)
    # summary.json marks a finished run: gone until this one is written whole
    marker = os.path.join(args.out, 'summary.json')
    if os.path.exists(marker):
        os.remove(marker)
    seconds, command = None, None
    if args.parse_only:
        files = kept_files(profile_dir)
    else:
        files, seconds, command = build(args, profile_dir)
    lines, summary = report(files, args.out, args.top)
    if command:
        summary['command'] = command
        summary['build_seconds'] = round(seconds)
        lines.insert(0, f'{command}\nbuild to IR: {seconds:.0f} s (one build of the crate, its LLVM optimisation skipped)\n')
    if args.compare:
        lines += compare(args.compare, args.out, summary, args.top)
    with open(os.path.join(args.out, 'ir-report.txt'), 'w', encoding='utf-8') as f:
        f.write('\n'.join(lines) + '\n')
    with open(marker + '.tmp', 'w', encoding='utf-8') as f:
        json.dump(summary, f, indent=1)
    os.replace(marker + '.tmp', marker)
    if not args.keep and not args.parse_only:
        for path in files + [os.path.join(profile_dir, IR_LIST)]:
            os.remove(path)
    print('\n'.join(lines))
    print(f'\nreport: {os.path.join(args.out, "ir-report.txt")}')


if __name__ == '__main__':
    main()
