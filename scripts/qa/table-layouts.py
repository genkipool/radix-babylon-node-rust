#!/usr/bin/env python3
"""A table's key or value is laid out, and read back, in one place:
`crates/index-store/src/batch/codec`.

In any other crate's code (not its tests, not its labs) that names a `Table::`, refuses:
- bytes joined by hand (`[..].concat()`) in the same expression as the table: a row put, looked
  up or seeded with a layout the codec does not know;
- numbers turned into big-endian bytes or back, and bytes cut at a fixed place, anywhere in the
  file: how a row is read, or written in two steps, without the codec. The few that are not a
  table's row are listed in `NOT_ROWS`, each with its reason; one no longer there must go.

Bytes joined with `.concat()` earlier, in another statement, and passed by name are not seen.

Usage: table-layouts.py [--self-test]
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
TESTS = re.compile(r"((^|/)(tests?|test_support)\.rs|_tests\.rs|/tests/)")
# From the table's name to the end of its expression: no `;` outside an array's length.
BY_HAND = re.compile(r"\bTable::\w+\s*,(?:(?!\bTable::)[^;{}]){0,300}?\]\s*\.concat\(\)")
RAW = re.compile(
    r"\b(to_be_bytes|from_be_bytes|split_(first|last)_chunk|split_at(_checked)?)\b"
    r"|\.get\(([^()]*\.\.[^()]*)\)[^;]{0,80}?\btry_(into|from)\b"
)

# file -> (how many uses, why they are not a row other code reads)
NOT_ROWS = {
    "crates/api-compat/src/metadata.rs": (1, "the hash in a global address, for the native-token check"),
    "crates/indexer/src/pipeline.rs": (3, "the checkpoint's version and roots: one row, written and read only here"),
    "crates/state-seed/src/history.rs": (3, "`Spill`: the seed's own entries put aside on disk"),
    "crates/state-seed/src/kv_seed/verify.rs": (4, "the seed's own provisional rows and work keys"),
    "crates/state-seed/src/pending.rs": (2, "`Spill`: the seed's own entries put aside on disk"),
    "crates/state-seed/src/verify_versions.rs": (4, "`Spill`: the seed's own entries put aside on disk"),
}


def code_of(text):
    """The text without comments, line by line."""
    return re.sub(r"//[^\n]*", "", text)


def lines(pattern, text):
    code = code_of(text)
    return [code.count("\n", 0, m.start()) + 1 for m in pattern.finditer(code)]


def by_hand(text):
    """The lines naming a table whose row is joined by hand."""
    return lines(BY_HAND, text)


def raw(text):
    """The lines that lay out or cut bytes by hand, in a file naming a table."""
    return lines(RAW, text) if "Table::" in code_of(text) else []


def self_test():
    joined = (
        "batch.put(Table::A, [x, &y[..]].concat(), v);",
        "store.lookup(\n  Table::A,\n  &[a.as_bytes(), &b].concat(),\n)?;",
        "out.push((Table::A, key(x), [&h[..], &[0]].concat()))?;",
    )
    cut = (
        "batch.put(Table::A, k, count.to_be_bytes().to_vec());",
        "store.lookup(Table::A, e)?.map(|v| v.try_into().map(u64::from_be_bytes));",
        "for (k, _) in pieces(Table::A) { let (r, id) = k.split_first_chunk::<30>()?; }",
        "for (k, _) in pieces(Table::A) { let v = k.get(60..).and_then(|b| b.try_into().ok()); }",
    )
    good = (
        "batch.put(Table::A, node_entry_key(x, &y), v);",
        "store.lookup(Table::A, &key)?; let c = [a, b].concat();",
        "// Table::A, [x, y].concat(), n.to_be_bytes()",
        "let n = u64::from_be_bytes(bytes);",
        "store.scan(Table::A)?; let page = keys.get(start..end).unwrap_or_default();",
    )
    ok = (
        all(by_hand(b) for b in joined)
        and all(raw(c) for c in cut)
        and not any(by_hand(g) or raw(g) for g in good)
    )
    caught = len(joined) + len(cut)
    print(f"  self-test: {caught} layouts by hand caught, sound code passes" if ok else "  self-test FAILED")
    return ok


def main():
    if not self_test():
        return 1
    if "--self-test" in sys.argv:
        return 0
    found, seen = [], {}
    for path in sorted(ROOT.glob("crates/*/src/**/*.rs")):
        name = str(path.relative_to(ROOT))
        if TESTS.search(name) or name.startswith("crates/index-store/"):
            continue
        text = path.read_text(encoding="utf-8")
        found += [f"a table's row joined by hand: {name}:{line}" for line in by_hand(text)]
        cuts = raw(text)
        seen[name] = len(cuts)
        allowed = NOT_ROWS.get(name, (0, ""))[0]
        if len(cuts) > allowed:
            places = ", ".join(map(str, cuts))
            found.append(f"bytes laid out by hand beside a table ({allowed} allowed): {name}:{places}")
    for name, (allowed, _) in NOT_ROWS.items():
        if seen.get(name, 0) < allowed:
            found.append(f"NOT_ROWS allows {allowed} in {name}, which has {seen.get(name, 0)}: lower it")
    for problem in found:
        print(f"  {problem} (use index-store's codec)")
    if not found:
        print("  no table's row is joined, written or cut by hand outside the codec")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
