# Roadmap

[Español](ROADMAP.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who wants to know what is done and what comes next.

Status as of 2026-12-25. Legend: ✅ done · 🔄 in progress · ⏳ not started.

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
| F1 | `radixd` as a single binary that installs, configures and supervises a lighter Java node, with memory under control | ✅ |
| F2 | Ingestion and the index: read and verify the ledger stream, derive balances, vaults and NFTs, seed the index from a node's state | ✅ |
| F3 | Gateway-compatible API (existing apps work by changing only the URL), transaction submission, public mode with per-client limits | 🔄 |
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

## Done so far

### F0
- Seven-day measurement campaign of a mainnet full node and a Stokenet validator (memory, CPU,
  disk I/O, API load) with the harness in `bench/`.
- Recordings of real Gateway answers for every route the clients use, kept outside this repository
  and used as the conformance suite.

### F1
- Single `radixd` binary that installs, configures, supervises and updates the Java node, with
  snapshots, a hardened systemd unit, an admin socket, an MCP server and English and Spanish
  messages. The commands are listed by `radix-cli help`.
- The Java node's memory falls by about two thirds with a lighter profile; start-up after the
  first start is much faster. Figures and method: [F1 §4](docs/phases/F1.md#4-measurements-before-and-after).

Limits: [F1 §5](docs/phases/F1.md#5-limitations).

### F2
- Ledger stream reader with verification of hashes and signatures; fees, tips, fungible and
  non-fungible balances identical to the node's, from genesis.
- Index store, indexer and sync pipeline; an empty index is seeded from the node's database in a
  child process. Figures: [F2 §4](docs/phases/F2.md#4-measurements-before-and-after).
- Resource supply totals summed from every mint and burn event since genesis, equal to the
  Gateway's for every mainnet resource ever minted or burned. A node that no longer keeps every
  receipt answers `total_supply` from the resource's state and leaves out the fungibles'
  `total_minted` and `total_burned`.

### F3 (in progress)
- Gateway-compatible API on loopback, identical to the Gateway on the recorded answers; live, every
  remaining difference has a named cause, see
  [F2 §6](docs/phases/F2.md#6-gateway-compatible-routes-to-be-completed-in-f3).
  Routes served today:
  - `status/gateway-status`, `status/network-configuration`, `transaction/construction`
  - `state/entity/details` (accounts, identities, components, pools, validators, account lockers,
    packages and resources), `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids,metadata}`
  - `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`
  - `state/package/page/{blueprints,codes}`
  - `state/account/page/{resource-preferences,authorized-depositors}`,
    `state/account-locker/page/vaults`, `state/account-lockers/touched-at`
  - `transaction/preview`, `transaction/preview-v2` (asked of the node; nothing is sent to the network)
  - `transaction/submit` (given to the node, and again while it may still be committed)
  - `transaction/status` (the commit asked of the node, which keeps it by intent; of what is not
    committed, only the transactions submitted through this `radixd` since it started are known; on a node
    that prunes, an intent older than what it keeps is `Unknown`)
  - `transaction/committed-details` (asked of the node, with every opt-in; on a node that prunes, a
    transaction older than what it keeps is not found. `previous_value` is told on both networks, as
    the mainnet Gateway does and the Stokenet one does not. Up to mainnet version 344465 the
    Gateway keeps the `manifest_classes` older rules gave; here today's rules give them all)
  - `transaction/subintent-status` (from the index, which keeps each committed subintent; an index
    seeded from a node that prunes does not know those older than what that node keeps, and
    answers `Unknown`)
  - `transaction/account-deposit-pre-validation` (from the index)
  - `stream/transactions` (found with the index and read from the node; with every filter, cursor and
    opt-in. Only what the index has marked and the node has not pruned is found: when older
    transactions may be missing, the header `radixd-history-from` gives the first version it can find
    them from. A page whose filters seldom meet, or whose transactions are very large, may end early,
    with a `next_cursor` that goes on from there)
  - `state/validators/list` (from the index)
  - `state/entity/page/schemas` (from the index)
  - `statistics/validators/uptime` (from the index, which adds up each validator's proposals epoch by
    epoch; the node is asked only for the epoch of a `from_ledger_state` older than the rounds the
    index keeps. An index seeded from a node that prunes does not have the totals from genesis: a
    request that needs them is refused with 400, never answered with a part)
  - `extensions/entities-by-role-requirement/page` and `/lookup` (from the index, which keeps every
    entity whose access rules ever asked for a badge. Only an index made from genesis has them all:
    one seeded from a node's state refuses these requests with 400, never answers with a part; filling
    them in when seeding is still to do)
  - `extensions/resource-holders/page` (from the index, which keeps what each holder has of each
    resource, whether it was made from genesis or seeded from a node's state; one made before it kept
    them refuses these requests with 400. Holders of the same amount go by the age of their global
    entity and then by address, not by the Gateway's internal row number)
  - `extensions/implicit-requirements/lookup` (from the index, which keeps the first transaction that
    made known what each implicit badge stands for: a signer's key, a global entity, a blueprint or a
    package. An index has them all when made from genesis, or seeded from a node that still keeps
    every receipt and raw transaction; any other refuses these requests with 400, never answers with
    a part)
  - reads at past ledger versions (`at_ledger_state`).
- Prototype of the F4 history export, run by hand (`radix-cli export run|verify`): N10a pages to
  Parquet segments with a manifest; not part of `radixd run` yet
  ([threat model](docs/security/threat-model.md#f3-added-surface)).
- Still missing in `state/entity/details`: two-way dApp links, native resource details and access controller
  state.
