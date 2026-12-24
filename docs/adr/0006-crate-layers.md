# 0006 · Crates are layered, and the lowest ones do no I/O

[Español](0006-crate-layers.es.md) · [Decisions](README.md)

**Status:** Accepted (F3).

## Context

The workspace has many crates and will grow through Block B. Without a rule, any crate can come to
depend on any other: a change then reaches places nobody expects, cycles appear, and code that
decides (is this page valid? which rows does this receipt change?) ends up mixed with code that
reads disks and sockets, where it can only be tested slowly.

## Decision

Every crate belongs to one layer, lowest first: base, stream, parts, derive, index, services, app
(`scripts/qa/architecture.txt`). A crate's normal dependencies are crates of a lower layer only;
its tests may also use its own layer. `ledger-source`, `ledger-types` and `ingest` do no I/O:
the outside crates they use come from a closed list. The test corpus (`testdata`) is only ever a
test dependency.

## Rejected

- **A rule written only in a document**: it is broken the first time nobody looks; here a gate
  fails the QA.
- **One crate per directory with no order**: cycles are refused by Cargo only once they exist,
  and nothing stops a pure crate from starting to read files.

## Consequences

- Code that decides is tested with plain values, fast and without a node; the same crates can be
  called from the Rust node in Block B.
- A new crate must first be placed in a layer, which makes its purpose explicit.
- Moving code between layers is a visible change to `architecture.txt`, reviewed like code.
- `stream` (F3) holds `ledger-source` alone, below `parts`: the history export, a part, reads the
  ledger through it, with the same page checks as the follow reader instead of a copy of them.
- `stream-client` (F3, a part) is the stream's one HTTP client: `ledger-source` does no I/O and
  `sync` is only built with the index, so the export and the follower share the POST loop there.

## How it is checked

Gate **Architecture** (`scripts/qa/architecture.py`) reads the real dependency graph from
`cargo metadata`. Its self-test feeds it graphs that break each rule, and must see each one fail.
