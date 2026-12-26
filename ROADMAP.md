# Roadmap

[Español](ROADMAP.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who wants to know what is done and what comes next.

Status as of 2026-12-26. Legend: ✅ done · 🔄 in progress · ⏳ not started.

## Phases

The work has two blocks. **Block A** removes the need for the Radix Gateway: `radixd` runs the
Babylon Java node (official, or this project's small fork) as a child process and adds the indexer,
a Gateway-compatible API, history export and peer-to-peer access. **Block B** then replaces the Java
node, piece by piece, with Rust inside the same binary, without changing the CLI, the configuration
or the operator's data. Both downloads (Java-backed and pure Rust) will stay available side by side.

### Block A: no Gateway

| Phase | What it delivers | Status |
|---|---|---|
| F0 | Baseline measurements of real nodes, recordings of Gateway answers, project scaffolding | ✅ |
| [F1](docs/phases/F1.md) | `radixd` as a single binary that installs, configures and supervises a lighter Java node, with memory under control | ✅ |
| [F2](docs/phases/F2.md) | Ingestion and the index: read and verify the ledger stream, derive balances, vaults and NFTs, seed the index from a node's state | ✅ |
| [F3](docs/phases/F3.md) | Gateway-compatible API (existing apps work by changing only the URL), transaction submission, public mode with per-client limits | 🔄 |
| F4 | Export of the ledger history to Parquet with indexes, automatic upload to the operator's chosen storage, and an API over it | ⏳ |
| F5 | iroh: access without certificates or open ports, P2P distribution of history segments, own relays, approval of dangerous node actions in the operator's Radix Wallet | ⏳ |
| F6 | Clients (wallets, connector, dApp toolkit, `radix-community` web) that no longer need a central URL | ⏳ |
| F7 | Native reads in the node, optional indexer, retirement of the Gateway | ⏳ |

### Block B: the node in Rust

| Phase | What it delivers | Status |
|---|---|---|
| F8 | Sans-IO test base, recording and shadow comparison against the Java node | ⏳ |
| F9 | Network-free pieces in Rust (vertex store, safety rules, mempool relay, configuration) called from Java | ⏳ |
| F10 | Ledger sync in Rust | ⏳ |
| F11 | P2P network in Rust, byte-for-byte compatible with Java nodes | ⏳ |
| F12 | Consensus in Rust: shadow mode first, then following mainnet, then voting | ⏳ |
| F13 | No JVM in the Rust variant; full node within a 4 GB memory budget | ⏳ |
| F14 | iroh/QUIC transport between Rust nodes (added; TCP always stays) | ⏳ |

What each phase built, how it was tested and its limits are in its page, linked in the table. What
changes when `radixd` is updated: [change log](CHANGELOG.md).
