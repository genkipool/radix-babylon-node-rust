# 0005 · An empty index is seeded from the node's database

[Español](0005-seed-from-node-db.es.md) · [Decisions](README.md)

**Status:** Accepted (F2). Default: `[index] start = "seed"`.

## Context

An empty index could be filled by replaying the ledger from genesis through the stream
([0003](0003-n10a-stream.md)). At about 2,000 versions per second that is about 80 hours for
the 576 million versions of mainnet (measured on a mainnet full node, December 2026).

## Decision

When the index is empty, `radixd run` starts a child process, `radixd index-seed`, that opens
the node's RocksDB once as a read-only secondary instance (with its write-ahead log), reads the
current state at one version, writes the index at that version, and exits. radixd then follows
the stream from that version. A failed seed leaves no cursor, so the index is not followed, and
is reported; radixd deletes its rows and seeds again by itself, after a pause that doubles from
1 minute up to 6 hours. A node that has no database yet, or no epoch in it, is not a failure: the
index waits for it, looking every 5 to 60 seconds. It never falls back to genesis by itself.
`start = "genesis"` keeps the slow path.

An index written by a radixd that kept other tables, or other rows in them, is not followed on:
its new tables would lack everything before the upgrade. The next start empties it and fills it
again as an empty one. What the node has pruned by then does not come back.

## Rejected

- **Replay from genesis by default**: about 80 hours on mainnet before the API can answer.
- **Seed inside the service's process**: the memory it used stayed with the service (measured
  on mainnet in [F2 §4](../phases/F2.md#4-measurements-before-and-after)).
- **Download a ready-made index**: a second artifact to produce, sign and trust, for what the
  node's own data already gives.

## Consequences

- Mainnet seed time and child-process peak: [F3 §4](../phases/F3.md#4-measurements-before-and-after).
- The seed reads the node's internal format, the one coupling that
  [0003](0003-n10a-stream.md) avoids for continuous reading. Each official node release must
  pass the seed tests before radixd supports it.
- Rows that only history could give (the sum of every mint and burn) need the node's receipts
  from genesis; a node that pruned them gives the exact supply, but a fungible's minted and burned
  totals lack what was burned before its oldest receipt ([F2 §5](../phases/F2.md#5-limitations)).
- The peak grows with the ledger; how fast is estimated in [F2 §5](../phases/F2.md#5-limitations).

## How it is checked

`crates/state-seed/tests/seed_from_node_db/` builds node databases with the node's column
families and checks every table the seed writes, and that a malformed node row is refused. A
failed seed leaving no cursor, its rows deleted and the seed tried again, and the wait for a new
node: `cli/src/index_service_tests.rs` and `cli/src/index_seed_tests.rs`. An index of another format emptied:
`index-store/src/store_format_tests.rs`.
