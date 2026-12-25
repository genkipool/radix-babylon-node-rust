#!/usr/bin/env python3
"""New and changed code is fully covered.

Every executable line added or changed since the base commit (scripts/qa/coverage-base.txt),
committed or not, must run in the tests, except lines listed with a reason in
scripts/qa/coverage-new-code-allowed.txt. The same files as the global figure are left out:
main.rs, *tests.rs and tests/ directories. An allowed line that is no longer new and uncovered is
reported too, so the list does not rot.

Usage: new_code_coverage.py <lcov file>   (run from the repository root)
"""
import re
import subprocess
import sys

BASE_FILE = "scripts/qa/coverage-base.txt"
ALLOWED_FILE = "scripts/qa/coverage-new-code-allowed.txt"
LEFT_OUT = re.compile(r"(^|/)(main\.rs|[^/]*tests\.rs)$|(^|/)tests/")


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def base_commit():
    base = next(
        line.strip() for line in open(BASE_FILE) if line.strip() and not line.startswith("#")
    )
    if subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"]).returncode != 0:
        sys.exit(f"new-code coverage: base {base} ({BASE_FILE}) is not in this history")
    return base


def changed_lines(base):
    """{path: set of new line numbers} for .rs files, base against the working tree."""
    out, path = {}, None
    diff = git("diff", "-U0", "-M", "--diff-filter=AMR", "--no-color", base, "--", "*.rs")
    for line in diff.splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else None
        elif line.startswith("@@") and path and not LEFT_OUT.search(path):
            m = re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line)
            start, count = int(m.group(1)), int(m.group(2) or "1")
            out.setdefault(path, set()).update(range(start, start + count))
    return out


def uncovered(lcov, root):
    """{path: set of line numbers that are executable and never ran}."""
    out, path = {}, None
    for line in open(lcov):
        if line.startswith("SF:"):
            path = line[3:].strip()
            path = path[len(root) + 1 :] if path.startswith(root + "/") else None
        elif line.startswith("DA:") and path:
            number, hits = line[3:].split(",")[:2]
            if int(hits) == 0:
                out.setdefault(path, set()).add(int(number))
    return out


def allowed():
    """{(path, trimmed source line): reason}; a tab separates the three fields."""
    out = {}
    for n, line in enumerate(open(ALLOWED_FILE), 1):
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.rstrip("\n").split("\t")
        if len(fields) != 3 or not fields[2].strip():
            sys.exit(f"{ALLOWED_FILE}:{n}: want path<TAB>source line<TAB>reason")
        out[(fields[0], fields[1].strip())] = fields[2].strip()
    return out


def main():
    root = git("rev-parse", "--show-toplevel").strip()
    base = base_commit()
    changed = changed_lines(base)
    missing = uncovered(sys.argv[1], root)
    excused = allowed()
    used, fail, total, excused_lines = set(), [], 0, 0
    for path, lines in sorted(changed.items()):
        source = open(path).read().splitlines()
        for number in sorted(lines & missing.get(path, set())):
            text = source[number - 1].strip()
            if (path, text) in excused:
                used.add((path, text))
                excused_lines += 1
            else:
                fail.append(f"  {path}:{number}: {text}")
        total += len(lines)
    stale = [f"  {p}\t{t}" for (p, t) in sorted(set(excused) - used)]
    print(f"  new code {total} changed lines since {base[:9]}: {len(fail)} not covered, "
          f"{excused_lines} allowed")
    if fail:
        print("new or changed lines no test runs (test them, or list them with a reason in "
              f"{ALLOWED_FILE}):", *fail, sep="\n", file=sys.stderr)
    if stale:
        print(f"entries in {ALLOWED_FILE} that are no longer new uncovered lines:", *stale,
              sep="\n", file=sys.stderr)
    sys.exit(1 if fail or stale else 0)


if __name__ == "__main__":
    main()
