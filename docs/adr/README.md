# Architecture decisions

[Español](README.es.md) · [Docs index](../README.md)

Each page explains one important decision about how `radixd` is built: why it was made, which options
were rejected, and what the drawbacks are. If you want to propose changing one, read its page first.
[Architecture](../ARCHITECTURE.md) describes what `radixd` is like; these pages explain why.

| # | Decision | Status |
|---|---|---|
| [0001](0001-one-binary.md) | One binary, two names: `radixd` and `radix-cli` | Accepted |
| [0002](0002-java-node-as-child.md) | Block A runs the Java node as a child process | Accepted |
| [0003](0003-n10a-stream.md) | The ledger is read from the node's own tables (N10a stream) | Accepted |
| [0004](0004-own-rocksdb-index.md) | radixd keeps its own index in RocksDB, not in PostgreSQL | Accepted |
| [0005](0005-seed-from-node-db.md) | An empty index is seeded from the node's database | Accepted |
| [0006](0006-crate-layers.md) | Crates are layered, and the lowest ones do no I/O | Accepted |
