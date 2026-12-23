#!/usr/bin/env python3
"""Tests of scripts/compile-cost.py, on small IR samples and a stand-in for
cargo: nothing is built, it runs in about a second.

    python scripts/test-compile-cost.py   (python3 on Linux and macOS)

Run it after a change to compile-cost.py.
"""
import argparse
import contextlib
import csv
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('compile_cost', os.path.join(HERE, 'compile-cost.py'))
cc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cc)

ROOT = cc.ROOT.replace('\\', '/')
# a module as rustc writes it, in short: two functions, its named metadata,
# then its numbered nodes; the subprogram !10 points forward to !11 and !13
IR = f"""; ModuleID = 'aurora_viewer.abc-cgu.0'
define internal void @_ZN13aurora_viewer2ui4show17h0123456789abcdefE(ptr %0) unnamed_addr #0 !dbg !10 {{
start:
  ret void, !dbg !20
}}

define void @"quoted name"() !dbg !12 {{
start:
  ret void
}}

!llvm.module.flags = !{{!0}}
!llvm.dbg.cu = !{{!1}}

!0 = !{{i32 7, !"Dwarf Version", i32 4}}
!1 = distinct !DICompileUnit(language: DW_LANG_Rust, file: !2, producer: "rustc")
!2 = !DIFile(filename: "crates/aurora-viewer/src/lib.rs", directory: "{ROOT}")
!3 = !DINamespace(name: "ui", scope: !4)
!4 = !DINamespace(name: "aurora_viewer", scope: null)
!10 = distinct !DISubprogram(name: "show<F>", scope: !3, file: !11, line: 42, type: !13, unit: !1)
!11 = !DIFile(filename: "crates/aurora-viewer/src/ui/widgets.rs", directory: "{ROOT}")
!12 = distinct !DISubprogram(name: "build!999999", scope: !4, file: !11, line: 7, unit: !1)
!13 = !DISubroutineType(types: !14)
!14 = !{{null}}
!20 = !DILocation(line: 43, scope: !10)
"""

TESTS = []


def test(fn):
    TESTS.append(fn)
    return fn


def refused(fn, *args):
    """The message of the SystemExit `fn` stops on, or None if it returns."""
    try:
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            fn(*args)
    except SystemExit as e:
        return str(e)
    return None


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'w', encoding='utf-8', newline='') as f:
        f.write(text)
    return path


@test
def generic_arguments_and_return_arrows(tmp):
    assert cc.strip_generics('show<F>') == 'show'
    assert cc.strip_generics('Vec<T>::push') == 'Vec::push'
    assert cc.strip_generics('f<fn() -> u32>') == 'f'
    assert cc.strip_generics('g<impl Fn(&u8) -> Option<u8>>::h') == 'g::h'


@test
def source_paths(tmp):
    assert cc.short_path(ROOT, 'crates/aurora-viewer/src/app.rs') == 'crates/aurora-viewer/src/app.rs'
    reg = 'C:/Users/x/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/egui-0.33.0/src'
    assert cc.short_path(reg, 'ui.rs') == 'egui-0.33.0/src/ui.rs'
    git = 'C:/Users/x/.cargo/git/checkouts/wgpu-0123456789abcdef/a1b2c3d/wgpu-core/src'
    assert cc.short_path(git, 'device.rs') == 'wgpu-core@a1b2c3d/src/device.rs'
    assert cc.origin('wgpu-core@a1b2c3d/src/device.rs') == 'wgpu-core'
    assert cc.origin('egui-0.33.0/src/ui.rs') == 'egui'
    std = '/rustc/0123456789abcdef/library/core/src'
    assert cc.short_path(std, 'option.rs') == 'std:core/src/option.rs'


@test
def a_whole_module_is_read(tmp):
    funcs, meta = cc.parse(write(os.path.join(tmp, 'a.ll'), IR))
    assert [(f, n) for f, n, _ in funcs] == [
        ('_ZN13aurora_viewer2ui4show17h0123456789abcdefE', 4), ('quoted name', 4)]
    assert cc.describe('10', meta, {}) == ('crates/aurora-viewer/src/ui/widgets.rs', '42', 'aurora_viewer::ui::show')
    # a `!` inside a quoted name is no reference to a node
    assert cc.describe('12', meta, {})[2] == 'aurora_viewer::build!999999'


@test
def a_module_cut_anywhere_is_refused_or_read_whole(tmp):
    whole = cc.parse(write(os.path.join(tmp, 'whole.ll'), IR))
    accepted = 0
    for i in range(len(IR)):
        path = write(os.path.join(tmp, 'cut.ll'), IR[:i])
        result = []
        if refused(lambda: result.append(cc.parse(path))) is None:
            # only the nodes the report never reads may be missing
            assert result[0] == whole, f'cut at {i} read differently'
            accepted += 1
    # the cuts after !13 and after !14, nodes the report never reads
    assert accepted == 2, accepted


@test
def each_sign_of_a_cut_module(tmp):
    cut_function = IR[:IR.index('start:')]
    no_flags = IR.replace('!llvm.module.flags = !{!0}\n', '')
    forward_node_missing = IR[:IR.index('!11 = ')]
    last_line_cut = IR[:-4]
    for name, text, sign in (('function', cut_function, 'cut short'),
                             ('flags', no_flags, 'no !llvm.module.flags'),
                             ('forward', forward_node_missing, 'metadata node !13 missing'),
                             ('last line', last_line_cut, 'last line cut short')):
        message = refused(cc.parse, write(os.path.join(tmp, name + '.ll'), text))
        assert message and sign in message, (name, message)


class FakeCargo:
    """Stands in for subprocess.Popen: writes the IR, says `lines` on its
    error output and exits with `code`."""

    def __init__(self, deps, lines, code, ir=IR):
        self.deps, self.lines, self.code, self.ir = deps, lines, code, ir

    def __call__(self, command, **kwargs):
        write(os.path.join(self.deps, 'aurora_viewer-0123.aurora_viewer.abc-cgu.0.rcgu.ll'), self.ir)
        self.stderr = iter(self.lines)
        return self

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False

    def wait(self):
        return self.code


@contextlib.contextmanager
def cargo(tmp, lines=(), code=0, triple=''):
    """cargo in `tmp`, writing under `target/<triple>/debug` when a build
    target is set."""
    target = os.path.join(tmp, 'target')
    popen, target_dir = cc.subprocess.Popen, cc.target_dir
    cc.subprocess.Popen = FakeCargo(os.path.join(target, triple, 'debug', 'deps'), list(lines), code)
    cc.target_dir = lambda: target
    try:
        yield target
    finally:
        cc.subprocess.Popen, cc.target_dir = popen, target_dir


def run(*argv):
    sys.argv = ['compile-cost.py', *argv]
    return refused(cc.main)


@test
def a_build_counts_only_when_it_reached_the_link(tmp):
    args = argparse.Namespace(release=False, features=None)
    profile = os.path.join(tmp, 'target', 'debug')
    listing = os.path.join(profile, cc.IR_LIST)
    link = '\x1b[0m\x1b[1m\x1b[38;5;9merror\x1b[0m: linking with `link.exe` failed: exit code: 1181\n'
    for lines, code, ok in (([], 0, True), ([link], 1, True),
                            (['error: could not compile `aurora-viewer`\n'], 101, False)):
        with cargo(tmp, lines, code):
            message = refused(cc.build, args, profile)
        assert (message is None) == ok, (code, message)
        assert os.path.isfile(listing) == ok, code


@test
def parse_only_reads_the_last_finished_build_only(tmp):
    with cargo(tmp) as target:
        assert run('--keep') is None
        out = os.path.join(target, 'compile-cost')
        assert os.path.isfile(os.path.join(out, 'summary.json'))
        assert run('--parse-only', '--out', os.path.join(tmp, 'again')) is None
        cc.subprocess.Popen.code = 101  # a failed build leaves its IR
        assert run('--keep') is not None
        assert 'no IR of a finished build' in run('--parse-only', '--out', os.path.join(tmp, 'b'))
    with cargo(tmp) as target:
        assert run('--keep') is None
        listing = os.path.join(target, 'debug', cc.IR_LIST)
        with open(listing, encoding='utf-8') as f:
            os.remove(f.readline().strip())
        assert 'are gone' in run('--parse-only', '--out', os.path.join(tmp, 'c'))
    with cargo(tmp) as target:
        assert run() is None  # without --keep the IR and its list go
        assert not os.path.exists(os.path.join(target, 'debug', cc.IR_LIST))


@test
def a_cargo_build_target_is_followed(tmp):
    with cargo(tmp, triple='x86_64-pc-windows-msvc') as target:
        assert run('--keep') is None
        listing = os.path.join(target, 'debug', cc.IR_LIST)
        with open(listing, encoding='utf-8') as f:
            assert 'x86_64-pc-windows-msvc' in f.read()
        assert run('--parse-only', '--out', os.path.join(tmp, 'again')) is None


@test
def the_list_of_a_build_is_written_whole_or_not_at_all(tmp):
    args = argparse.Namespace(release=False, features=None)
    profile = os.path.join(tmp, 'target', 'debug')
    replace = cc.os.replace

    def fail(*a):
        raise OSError('disk full')

    with cargo(tmp):
        cc.os.replace = fail
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                cc.build(args, profile)
            raise AssertionError('the build went on without its list')
        except OSError:
            pass
        finally:
            cc.os.replace = replace
    assert not os.path.exists(os.path.join(profile, cc.IR_LIST))


def finished_run(tmp, name, rows, summary):
    d = os.path.join(tmp, name)
    os.makedirs(d)
    with open(os.path.join(d, 'ir-functions.csv'), 'w', newline='', encoding='utf-8') as f:
        w = csv.writer(f)
        w.writerow(['lines', 'copies', 'max_lines', 'function', 'source'])
        w.writerows(rows)
    with open(os.path.join(d, 'summary.json'), 'w', encoding='utf-8') as f:
        json.dump(summary, f)
    return d


@test
def compare_matches_functions_across_line_changes(tmp):
    old = finished_run(tmp, 'old', [
        (40, 2, 20, 'a::moved', 'crates/x/src/a.rs:804'),
        (30, 1, 30, 'a::shrunk', 'crates/x/src/a.rs:10'),
        (30, 1, 30, 'a::gone', 'crates/x/src/a.rs:50'),
    ], {'lines': 100, 'functions': 3, 'copied_lines': 40})
    summary = {'lines': 55, 'functions': 3, 'copied_lines': 40}
    new = finished_run(tmp, 'new', [
        (40, 2, 20, 'a::moved', 'crates/x/src/a.rs:833'),
        (10, 1, 10, 'a::shrunk', 'crates/x/src/a.rs:12'),
        (5, 1, 5, 'a::moved', 'crates/x/src/b.rs:3'),
    ], summary)
    text = '\n'.join(cc.compare(old, new, summary, 8))
    assert 'a::moved  [crates/x/src/a.rs]' not in text, text
    assert '-20  30 -> 10, 1 -> 1  a::shrunk  [crates/x/src/a.rs]' in text, text
    assert '-30  30 -> 0, 1 -> 0  a::gone' in text, text
    lost = text[text.index('lost the most'):text.index('gained the most')]
    assert '+5' not in lost and ' 5 ' not in lost, lost
    assert '+5  0 -> 5, 0 -> 1  a::moved  [crates/x/src/b.rs]' in text, text


@test
def compare_refuses_an_unfinished_run_before_touching_the_output(tmp):
    with cargo(tmp):
        out = os.path.join(tmp, 'out')
        write(os.path.join(out, 'summary.json'), '{}')
        half = os.path.join(tmp, 'half')
        write(os.path.join(half, 'ir-functions.csv'), 'lines,copies,max_lines,function,source\n')
        for baseline in (half, os.path.join(tmp, 'none')):
            assert 'not a finished run' in run('--out', out, '--compare', baseline)
        assert 'not the --out folder' in run('--out', out, '--compare', out)
        assert os.path.isfile(os.path.join(out, 'summary.json'))
        assert not os.path.exists(os.path.join(tmp, 'target'))  # nothing built


@test
def the_target_folder_is_cargos(tmp):
    run_, json_out = cc.subprocess.run, json.dumps({'target_directory': os.path.join(tmp, 'elsewhere')})
    cc.subprocess.run = lambda *a, **k: subprocess.CompletedProcess(a, 0, json_out, '')
    try:
        assert cc.target_dir() == os.path.join(tmp, 'elsewhere')
        cc.subprocess.run = lambda *a, **k: subprocess.CompletedProcess(a, 101, '', 'error: no Cargo.toml\n')
        assert 'without the target folder' in refused(cc.target_dir)
    finally:
        cc.subprocess.run = run_


def main():
    failed = 0
    for fn in TESTS:
        with tempfile.TemporaryDirectory() as tmp:
            try:
                fn(tmp)
                print(f'ok    {fn.__name__}')
            except (Exception, SystemExit) as e:  # a refusal too: reported, then the next test runs
                failed += 1
                print(f'FAIL  {fn.__name__}: {type(e).__name__}: {e}')
    print(f'{len(TESTS) - failed} passed, {failed} failed')
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()
