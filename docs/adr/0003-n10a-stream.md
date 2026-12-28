# 0003 · The ledger is read from the node's own tables (N10a stream)

[Español](0003-n10a-stream.es.md) · [Decisions](README.md)

**Status:** Accepted (F1; SBOR in base64 since F2).

## Context

radixd needs every committed transaction with its receipt, and a proof that the validators
signed it. In `v1.4.0.0` the official route `/core/stream/transactions` answers with an error
unless the node keeps the `LocalTransactionExecutionIndex`. Official snapshots and validators
do not keep it, and on mainnet it takes 132.5 GB (measured on a full node).

## Decision

The fork adds one Core API route, `/core/stream/ledger-transactions` (the "N10a stream"). It
pages through tables every node already has: the raw transaction, the receipt as it is
committed on the ledger (canonical SBOR) and the identifiers, with the ledger roots. SBOR is sent in standard
base64, not hex. radixd checks that each page rebuilds those roots before it indexes anything (the F3 export
prototype does not yet, see the [threat model](../security/threat-model.md#f3-added-surface)); the validators' signatures are not checked yet.
`radixd` derives the balance changes from the receipt's state changes.

## Rejected

- **The official `/core/stream/transactions`**: needs the 132.5 GB index, so a resync or a
  special snapshot. It is kept as a reference to compare against in tests.
- **Opening the node's RocksDB from radixd for continuous reading**: a second set of caches and
  memory, and radixd tied to the node's internal format on every read. It is used once only,
  to seed ([0005](0005-seed-from-node-db.md)).

## Consequences

- Works on any node, including one started from an official snapshot, without a resync.
- Base64 pages are 67 % of the hex size, and 14 % smaller than the official route on the same
  mainnet page (measured on real mainnet pages).
- With gzip most of the gain disappears: base64 is 7 % smaller on a recent mainnet page but 17 % larger
  on the genesis page. radixd reads the stream over loopback without compression, so the
  uncompressed size is the one that counts; a compressed transfer would need its own measurement.
- What exists only in the node's local execution record (for example the fees paid) is not in
  the stream: radixd derives fees and tips from the receipt instead.
- The route is part of the fork, so it is kept small and carried to each official release.

## How it is checked

`crates/ledger-types` checks real mainnet proofs and refuses changed or malformed ones
(`proof_kinds_tests.rs`). The derived fees, tips and balances equal the node's own from
genesis ([Phase F2](../phases/F2.md)).
