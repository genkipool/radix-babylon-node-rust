#!/usr/bin/env python3
"""Refuses a coverage report built from files older than the run that should have made them.

A coverage run rebuilds every instrumented binary of the workspace and writes fresh profiles.
A binary or profile left by an earlier run (a `cargo llvm-cov -p <crate>` that did not rebuild
`radixd`, a `--no-clean` run) is still picked up by the report, and its lines read 0 although
the code is tested: a false gap, or a true one hidden. So every object the report reads
(`cargo llvm-cov report -v` names them with `-object`) and every `.profraw` must be at least as
new as the marker touched before the run.

Usage:
  cargo llvm-cov report -v ... 2>&1 | fresh_objects.py MARKER PROFILE_DIR
  fresh_objects.py --self-test
"""

import os
import re
import sys
import tempfile

OBJECT = re.compile(r"-object[ =](\S+)")


def stale_files(marker, report_log, profile_dir):
    """Files the report used that are older than `marker` (or missing), with why."""
    since = os.stat(marker).st_mtime
    objects = sorted(set(OBJECT.findall(report_log)))
    stale = []
    if not objects:
        stale.append(("no -object in the report's log", "(nothing to check)"))
    profiles = [
        os.path.join(profile_dir, name)
        for name in sorted(os.listdir(profile_dir))
        if name.endswith(".profraw")
    ]
    for path in objects + profiles:
        try:
            if os.stat(path).st_mtime < since:
                stale.append(("older than the run", path))
        except FileNotFoundError:
            stale.append(("missing", path))
    return stale


def self_test():
    """The check sees an old object, an old profile and a missing object, and passes fresh ones."""
    with tempfile.TemporaryDirectory() as d:
        marker = os.path.join(d, "started")
        old_obj, new_obj = os.path.join(d, "old-radixd"), os.path.join(d, "new-radixd")
        old_prof = os.path.join(d, "a.profraw")
        for path in (old_obj, old_prof, marker, new_obj):
            open(path, "w").close()
        past = os.stat(marker).st_mtime - 60
        for path in (old_obj, old_prof):
            os.utime(path, (past, past))
        log = f"llvm-cov report -object {new_obj} -object {old_obj} -object {d}/gone\n"
        found = {path for _, path in stale_files(marker, log, d)}
        assert found == {old_obj, old_prof, f"{d}/gone"}, found
        os.utime(old_obj, None)
        os.utime(old_prof, None)
        assert stale_files(marker, log.replace(f" -object {d}/gone", ""), d) == []
        assert stale_files(marker, "no objects here", d)[0][0].startswith("no -object")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        print("fresh_objects self-test: ok")
        return 0
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    stale = stale_files(sys.argv[1], sys.stdin.read(), sys.argv[2])
    for why, path in stale:
        print(f"  stale coverage input ({why}): {path}", file=sys.stderr)
    if stale:
        print("coverage report refused: rerun without -p/--no-clean so every input is fresh",
              file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
