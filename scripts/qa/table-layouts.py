#!/usr/bin/env python3
"""A table's key or value is laid out in one place: `crates/index-store/src/batch/codec`.

Refuses, in any other crate's code (not its tests), bytes joined by hand (`[..].concat()`) in
the same expression that names a `Table::`: a row put, looked up or seeded with a layout the
codec does not know. Bytes joined earlier and passed by name are not seen.

Usage: table-layouts.py [--self-test]
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
TESTS = re.compile(r"((^|/)(tests?|test_support)\.rs|_tests\.rs|/tests/)")
# From the table's name to the end of its expression: no `;` outside an array's length.
BY_HAND = re.compile(r"\bTable::\w+\s*,(?:(?!\bTable::)[^;{}]){0,300}?\]\s*\.concat\(\)")


def by_hand(text):
    """The lines naming a table whose row is joined by hand."""
    code = re.sub(r"//[^\n]*", "", text)
    return [code.count("\n", 0, m.start()) + 1 for m in BY_HAND.finditer(code)]


def self_test():
    bad = (
        "batch.put(Table::A, [x, &y[..]].concat(), v);",
        "store.lookup(\n  Table::A,\n  &[a.as_bytes(), &b].concat(),\n)?;",
        "out.push((Table::A, key(x), [&h[..], &[0]].concat()))?;",
    )
    good = (
        "batch.put(Table::A, node_entry_key(x, &y), v);",
        "store.lookup(Table::A, &key)?; let c = [a, b].concat();",
        "// Table::A, [x, y].concat()",
    )
    ok = all(by_hand(b) for b in bad) and not any(by_hand(g) for g in good)
    print(f"  self-test: {len(bad)} joins by hand caught, sound code passes" if ok else "  self-test FAILED")
    return ok


def main():
    if not self_test():
        return 1
    if "--self-test" in sys.argv:
        return 0
    found = [
        f"{path.relative_to(ROOT)}:{line}"
        for path in sorted(ROOT.glob("crates/*/src/**/*.rs"))
        if not TESTS.search(str(path.relative_to(ROOT))) and "crates/index-store/" not in str(path)
        for line in by_hand(path.read_text(encoding="utf-8"))
    ]
    for place in found:
        print(f"  a table's row joined by hand, not by index-store's codec: {place}")
    if not found:
        print("  every table's row is laid out by the codec")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
