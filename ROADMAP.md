# Roadmap

[Español](ROADMAP.es.md) · [README](README.md)

Status as of 2026-12-18. Legend: ✅ done · 🔄 in progress · ⏳ not started.

## Phases

The work has two blocks. **Block A** removes the need for the Radix Gateway: `radixd` runs the
official Java node as a child process and adds the indexer, a Gateway-compatible API, history
export and peer-to-peer access. **Block B** then replaces the Java node, piece by piece, with Rust
inside the same binary, without changing the CLI, the configuration or the operator's data. Both
downloads (Java-backed and pure Rust) will stay available side by side.

Every phase closes only when the full QA (`scripts/qa/all.sh`) is green.

### Block A: no Gateway

| Phase | What it delivers | Status |
|---|---|---|
| F0 | Baseline measurements of real nodes, recordings of Gateway answers, project scaffolding | ✅ |
| F1 | `radixd` as a single binary that installs, configures and supervises a lighter Java node, with memory under control | ✅ code done; 🔄 7-day endurance runs |
| F2 | Ingestion and indexes: read and verify the ledger stream, derive balances, vaults and NFTs, seed the indexes from a node's state | ✅ code done (branch `f2`); node build running on the production mainnet node |
| F3 | Gateway-compatible API (existing apps work by changing only the URL), transaction submission, public mode | 🔄 |
| F4 | Export of the ledger history to Parquet with indexes, automatic upload to the operator's chosen storage, and an API over it | ⏳ |
| F5 | iroh: access without certificates or open ports, P2P distribution of history segments, own relays | ⏳ |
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

## Done so far

### F0
- Seven-day measurement campaign of a mainnet full node and a Stokenet validator (memory, CPU,
  disk I/O, API load) with the harness in `bench/`.
- Recordings of real Gateway answers for every route the clients use, kept outside this repository
  and used as the conformance suite.

### F1 (this branch, `main`)
- Single `radixd` binary: `init`, `run`, `config`, `systemd`, `import`, `key info`, `doctor`,
  `status`, `node`, `storage`, `api`, `update`, `ledger snapshot` (see `radixd help`).
- Supervision of the Java node: start, health checks, clean stop, restart, update with automatic
  roll-back, snapshots with manifests.
- Hardened systemd unit (`systemd-analyze security`: 1.6 OK); `RemoveIPC` only for a user of the
  node's own.
- Memory: lighter Java profile measured on a mainnet full node copy at ~2.6–2.9 GiB against
  9.5 GiB with the stock 16 GB heap; `radixd` itself ~12 MiB.
- Admin socket and metrics bounded against slow or abusive clients.
- Spanish and English messages.
- QA: formatting, clippy, tests, coverage, mutation testing, leak checks, supply chain, secrets,
  personal data and memory budget gates.

Still open in F1: the 7-day endurance runs with an 8 GB and a 4.5 GB memory limit, and a 24 h
memory sample with swap.

### F2 and the start of F3 (branch `f2`, closed 18 Dec 2026 at tag `f2-closed`; F3 continues on branch `f3`)
- Ledger stream reader with verification of hashes and signatures; fees, tips, fungible and
  non-fungible balances identical to the node's, from genesis.
- Index store, indexer and sync pipeline; seeding the indexes from a node's state (a mainnet seed
  takes about 1.5 h and under 2.5 GiB of memory).
- Gateway-compatible routes, identical to the Gateway on the recorded answers; live, the only
  differences left come from receipts the node has already pruned:
  `status/*`, `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids}`,
  `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`,
  `state/entity/page/metadata`, `state/account/page/{resource-preferences,authorized-depositors}`,
  `state/account-locker/page/vaults`, `state/account-lockers/touched-at`,
  `state/package/page/{blueprints,codes}`, `transaction/construction`,
  and reads at past ledger versions, chosen by state version, timestamp, epoch, or epoch and round;
  a read before an entity existed answers 404 "Entity not found", as the Gateway does.
- `radixd run` opens the index, follows the node's tip (about 0.1 s behind it) and serves the API
  from the same process, on loopback by default.
- An empty index is seeded from the node's own database before following the tip (about 1 h 41 min
  for mainnet instead of some 80 h from genesis through the Core API); `[index] start = "genesis"`
  keeps the slow path, and `doctor` says beforehand which one will run.
- Validators can build `radixd` without the index: 9.26 MB instead of 20.76 MB, and about 6 MiB
  of memory at rest instead of 14 MiB.
- Requests are read and refused as the mainnet Gateway (1.10.7) does, in one place: the same
  type conversions, error paths and texts, and cursors; keys given as programmatic JSON
  (`key_json`) are read and encoded as the Gateway and its toolkit do.
- `state/entity/details` for accounts, identities, components, pools, validators, account lockers
  and resources, with total supply, minted and burned amounts derived from mint and burn events
  since genesis; still missing: package code/blueprints/schemas, two-way dApp links and access
  controller state.
- Node build F2 (fork branch `radixd-f2`), running on our mainnet full node since 18 Dec 2026 and
  named `v1.4.0.0-radixd.0.2.0`: the ledger stream is served in base64, so a recent page of 1000
  transactions is 6.20 MB instead of 9.23 MB in hex, and the indexer follows the node directly,
  level with its tip (0 versions behind) with about 200 MiB of memory.
- API reads run on a bounded pool of threads (`[index] api_read_threads`, half the cores by
  default), so heavy requests can no longer take every core from the node: under a heavy load,
  with 4 threads, 4.1 cores and 115 MiB instead of 7.7 cores and 352 MiB, at the cost of a third
  of that route's requests per second.
- F3 (branch `f3`), heavy routes first: index lookups reuse one iterator per request; `state/entity/details`
  with 20 addresses serves 18 % more requests per second (p99 84 → 71 ms), a large account 25 %
  more and `state/key-value-store/keys` 55 % more.
