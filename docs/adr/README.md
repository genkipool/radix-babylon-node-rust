# Architecture decisions

[Español](README.es.md) · [Docs index](../README.md)

Each record here keeps one decision that shapes the code: why it was taken, what was rejected,
and what it costs. Read them before you propose to undo one; [Architecture](../ARCHITECTURE.md)
shows the result, these pages show the reasons.

| # | Decision | Status |
|---|---|---|
| [0001](0001-one-binary.md) | One binary, two names: `radixd` and `radix-cli` | Accepted |
| [0002](0002-java-node-as-child.md) | Block A runs the Java node as a child process | Accepted |
| [0003](0003-n10a-stream.md) | The ledger is read from the node's own tables (N10a stream) | Accepted |
| [0004](0004-own-rocksdb-index.md) | radixd keeps its own index in RocksDB, not in PostgreSQL | Accepted |
| [0005](0005-seed-from-node-db.md) | An empty index is seeded from the node's database | Accepted |
| [0006](0006-crate-layers.md) | Crates are layered, and the lowest ones do no I/O | Accepted |
