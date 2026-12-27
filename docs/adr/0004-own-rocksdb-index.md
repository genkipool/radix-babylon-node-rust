# 0004 · radixd keeps its own index in RocksDB, not in PostgreSQL

[Español](0004-own-rocksdb-index.es.md) · [Decisions](README.md)

**Status:** Accepted (F2).

## Context

The Gateway keeps balances, vaults, NFTs, metadata and history in PostgreSQL, a second server
to install, tune, back up and upgrade. radixd answers the same routes, and the goal is one
binary with nothing else to run ([0001](0001-one-binary.md)).

## Decision

The index is an embedded RocksDB database in radixd's data directory (`/var/lib/radixd/index`),
one column family per table. Each table's keys are laid out for the reads one route needs. A
stretch of the ledger is written as one atomic batch together with the cursor. Every write sets
a key to a value (never "add to"), so replaying a stretch leaves the tables identical, and a
stretch behind the cursor is skipped.

## Rejected

- **PostgreSQL, as the Gateway**: the second service, with its own upgrades and backups, that
  this project exists to remove.
- **Reading the node's own RocksDB for every answer**: ties each route to the node's internal
  format, and the node keeps no history of most of what the Gateway's routes ask for.

## Consequences

- Nothing to install beside radixd, and a crash never leaves half a batch.
- Writes go on while requests are read, so a request reads one RocksDB snapshot (`Store::view`);
  the readers of `api-compat` take only that view, never the store.
- There is no query language: each new route needs its key layout, so a table is added in the
  phase whose routes use it, with its seed and its comparison against the Gateway.
- Its costs are capped in code: the write buffers of all tables together, and the write-ahead log
  on disk (`MEMTABLE_BUDGET` and `WAL_BUDGET` in `index-store/src/store.rs`), and
  `[index] api_read_threads` for the reads.

## How it is checked

`index-store/src/store_tests.rs` (`replaying_a_stretch_changes_nothing` and the batch tests), and
`api-compat/src/http/tests/while_following.rs` for requests read while versions are committed.
The API's answers are compared with answers recorded from the mainnet Gateway
(`scripts/qa/real-data-tests.sh`).
