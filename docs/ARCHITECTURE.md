# Architecture

[Español](ARCHITECTURE.es.md) · [Docs index](README.md)

This page describes `radixd` as it is built today (Block A of the roadmap: the Java node
still runs, and `radixd` replaces the Babylon Gateway next to it). Every port and path
below is the default. radixd's own settings are in `radixd.toml`; the Java node's ports are in the
node's `.config`, and `radix-cli api set` changes them.

## Processes

One binary has two names: `radixd` (the service) and `radix-cli` (the operator's commands).
`radixd run` is the service under systemd. It starts the Java node as a child process, watches it,
fills and follows the index, and serves the APIs.

How the node is run, all in one machine but the other nodes:

```mermaid
%%{init: {"flowchart": {"nodeSpacing": 22, "rankSpacing": 32}}}%%
flowchart TB
    ops["radix-cli, for the operator<br/>radix-cli mcp, for an AI agent"]
    adm["radixd: admin socket"]
    sup["radixd: supervisor, metrics<br/>starts, stops, checks and<br/>measures the node"]
    java["Java node<br/>babylon-node fork"]
    peers(["other Radix nodes"])

    ops --> adm
    adm -- "orders" --> sup
    sup --> java
    java <-- "P2P 30000" --> peers

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class adm,sup radixd
    class java node
    class ops,peers outside
```

How an answer is made, from the node's ledger to a wallet:

```mermaid
%%{init: {"flowchart": {"nodeSpacing": 22, "rankSpacing": 32}}}%%
flowchart TB
    java["Java node and<br/>its ledger (RocksDB)"]
    sync["radixd: sync<br/>verifies<br/>each page"]
    seed["seed, child<br/>process, only if<br/>the index is empty"]
    store[("index<br/>RocksDB")]
    api["radixd: Gateway-<br/>compatible API"]
    clients(["wallets and dApps"])

    java -- "stream<br/>pages" --> sync
    java -. "read only" .-> seed
    sync -- "verified<br/>batches" --> store
    seed -. "first<br/>rows" .-> store
    store -- "rows" --> api
    java <-- "previews,<br/>submissions,<br/>transaction<br/>contents" --> api
    api <--> clients

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class sync,seed,store,api radixd
    class java node
    class clients outside
```

Blue: `radixd` and its index. Amber: the Java node and its ledger. Grey: who uses them.

| Piece and its code | What it does |
|---|---|
| **supervisor**<br>`crates/supervisor` | Decides when to start, restart and stop the Java node. It reads the node's health from the System API. On stop it waits up to 60 s before it kills the node. |
| **sync**<br>`crates/sync`<br>`crates/ledger-source`<br>`crates/stream-client` | Reads the node's ledger as pages of the N10a stream. Download, checks and indexing overlap. |
| **checks and decoding**<br>`crates/ledger-types`<br>`crates/ingest` | Decodes each receipt (SBOR) and, before anything is indexed, checks that the hashes of each page rebuild the ledger roots it states, going on from those already indexed. The validators' signatures over those roots are not checked yet. |
| **manifest rules**<br>`crates/manifest` | Reads a user transaction's manifest without running it: its classes, and the accounts, badges and resources it uses, by the rules of the toolkit the Gateway asks. |
| **indexer**<br>`crates/indexer`<br>`crates/index-store` | Turns verified receipts into one batch of index rows. The batch and the cursor are written in one atomic RocksDB write, so a crash never leaves half a batch. |
| **seed**<br>`crates/state-seed` | Fills an empty index from the node's own database at its current version ([time and peak measured in F3](phases/F3.md#4-measurements-before-and-after)), instead of replaying the ledger from genesis. It runs only when the index is empty, in a child process, and opens the node's database read-only. Why: [ADR 0005](adr/0005-seed-from-node-db.md). |
| **Gateway-compatible API**<br>`crates/api-compat` | Answers every route of the Gateway in the Gateway's JSON: the ledger's state from the index; previews, submissions and the content of transactions from the node ([which route asks what](phases/F3.md#every-route-of-the-gateway-api)). |
| **administration**<br>`crates/admin-core`<br>`crates/mcp`<br>`crates/cli` | `radix-cli node restart\|stop\|start` and every MCP action are requests over the admin socket: the service decides and records each one in an audit log first. Commands that edit files (`config set`, `api set`, `update`, snapshots, `init`) act directly, with the file permissions of the user who runs them. |
| **configuration and text**<br>`crates/config`<br>`crates/i18n` | `radixd.toml` holds every radixd setting. Every sentence an operator reads comes from a language catalog. |
| **history export (prototype)**<br>`crates/history-export` | `radix-cli export run` writes the N10a stream to Parquet segments. It is not part of `radixd run` yet (roadmap F4). |

## Ports and sockets

By default nothing but the node's P2P port listens on the network. Everything else listens on
loopback (`127.0.0.1`) or on a Unix socket.

```mermaid
flowchart LR
    net(["network"])
    here(["processes of<br/>this machine"])
    p2p["30000 P2P (Java)"]
    pub["5209 Gateway-compatible API<br/>for other machines (radixd)"]
    lj["127.0.0.1, Java node<br/>3333 Core API<br/>3334 System API<br/>3335 Prometheus<br/>3336 Engine State API"]
    lr["127.0.0.1, radixd<br/>5208 Gateway-compatible API<br/>3338 metrics"]
    sock["/run/radixd/admin.sock<br/>Unix socket, mode 0600 (radixd)"]
    net <--> p2p
    net -. "only with<br/>public_http = true" .-> pub
    here --> lj
    here --> lr
    here --> sock

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class pub,lr,sock radixd
    class p2p,lj node
    class net,here outside
```

| Listener and its default address | Who uses it, and whether it can be opened to the network |
|---|---|
| **P2P (Java)**<br>`0.0.0.0:30000` | **Used by:** other Radix nodes<br>**Can be opened:** it is the only listener meant for the network. |
| **Core API (Java)**<br>`127.0.0.1:3333` | **Used by:** `radixd` (stream pages, previews, submissions, transactions) and `radix-cli` (making a snapshot, exporting the history)<br>**Can be opened:** yes: `radix-cli api set` with `--yes`, after it says what the API exposes. `radix-cli api` shows where each API listens. |
| **System API (Java)**<br>`127.0.0.1:3334` | **Used by:** `radixd` (the node's health, and whether it is level with the network) and `radix-cli` (checks, the node's identity, updates, snapshots and what an AI agent asks)<br>**Can be opened:** yes, as above. |
| **Prometheus (Java)**<br>`127.0.0.1:3335` | **Used by:** `radixd` (adds it to its own metrics) and `radix-cli` (the report of `doctor`, and what an AI agent asks)<br>**Can be opened:** yes, as above. |
| **Engine State API (Java)**<br>`127.0.0.1:3336` | **Used by:** nothing in radixd; tools that read the ledger's current state<br>**Can be opened:** yes, as above. |
| **Gateway-compatible API**<br>`127.0.0.1:5208` (`[index] api_bind`) | **Used by:** wallets, dApps and tools on this machine<br>**Can be opened:** not this address: the configuration check refuses any that is not loopback. Other machines get the one below. |
| **Gateway-compatible API for others**<br>closed; `[::]:5209` (`[public] bind`) with `public_http = true` | **Used by:** wallets, dApps and reverse proxies on other machines<br>**Can be opened:** yes: that is what `public_http` does. Each client has a [share of the work](guides/configuration.md#public-the-api-for-other-machines). HTTPS with your certificate; without one, in clear. |
| **metrics**<br>`127.0.0.1:3338` (`[metrics] bind`) | **Used by:** Prometheus on this machine<br>**Can be opened:** not yet: loopback only, until the endpoint can ask for a token. |
| **admin socket**<br>`/run/radixd/admin.sock` | **Used by:** `radix-cli`, `radix-cli mcp`<br>**Can be opened:** no. It is a Unix socket: never on the network. Mode 0600; the caller's identity comes from the kernel (`SO_PEERCRED`). |

The limits on each listener (connections, request size, read threads) and why they hold are in
the [threat model](security/threat-model.md).

## From the ledger to an API answer

```mermaid
flowchart TB
    java["Java node"]
    sync["radixd: sync<br/>checks each page"]
    store[("index<br/>RocksDB")]
    api["radixd: API"]
    client(["wallet or dApp"])

    sync -- "1. asks from<br/>its cursor" --> java
    java -- "2. page of<br/>transactions" --> sync
    sync -- "3. one atomic batch:<br/>rows and cursor" --> store
    client -- "4. request" --> api
    api -- "5. reads rows at<br/>that version" --> store
    api -- "6. JSON" --> client

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class sync,store,api radixd
    class java node
    class client outside
```

1. `sync` asks the node for the next page from its cursor (at most 1,000 transactions per page).
2. A page is used only if it starts where it was asked, has no gaps, stays under the size cap, and
   its hashes rebuild the ledger roots it states. Nothing of a refused page is kept; the refusal is
   reported (once an hour while it repeats).
3. The indexer writes the page's rows and the new cursor in one atomic batch.
4. This request is answered from the index alone; [some routes ask the node too](phases/F3.md#every-route-of-the-gateway-api). A request may name a past point of the ledger
   (`at_ledger_state`: a state version, an epoch and round, an epoch, or a time); the index keeps
   one row per consensus round to find the matching state version, within the last 8,000,000
   versions ([F2 §2](phases/F2.md#2-what-was-built)); older points are refused.

## Where data lives

| Data and its default path | Owner, and whether it contains secrets |
|---|---|
| **node ledger**<br>set by `init` or imported from babylon-nodecli | **Owner:** node's user<br>**Secrets:** no (public ledger). |
| **node key**<br>`work/keystore.ks` in the node's folder made by `init` (beside `node.config` if an older `init` made it); an imported node keeps its own | **Owner:** node's user<br>**Secrets:** yes. Its password is read at each start (`systemd-ask-password` or a credential file) and never written to `radixd.toml`, logs or metrics. |
| **node releases**<br>`dist` in the node's folder, or a folder of root's beside radixd's state folder ([when](security/threat-model.md#files-root-edits)) | **Owner:** root<br>**Secrets:** no. |
| **index**<br>`/var/lib/radixd/index` | **Owner:** node's user, mode 0700 under systemd<br>**Secrets:** no (public ledger data). |
| **audit log**<br>`/var/lib/radixd/admin-audit.jsonl` | **Owner:** node's user<br>**Secrets:** no; it records who asked for which action. |
| **configuration**<br>`radixd.toml` | **Owner:** the operator<br>**Secrets:** no: secrets go in credential files, never in the TOML. |

## The Java node fork

In Block A, `radixd` runs a small fork of `babylon-node` v1.4.x, kept on the branches `radixd-f1`
and `radixd-f2` of [genkipool/babylon-node](https://github.com/genkipool/babylon-node). No
release of the fork is published yet: [build it](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/build.md)
from `radixd-f2` and give the result to `radix-cli init --dist=DIR`, which refuses a `DIR` without
`bin/core` or `libcorerust.so`. `init --version=…` downloads the official release instead.

- **The N10a stream route, `/core/stream/ledger-transactions` ([ADR
  0003](adr/0003-n10a-stream.md)).** The index's only source. Without it (the official release):
  the index cannot follow the ledger: `init --version` turns it off; after `update apply` to an
  official release it stops: set `index.enabled = false`.
- **`RADIX_NODE_KEYSTORE_PASSWORD_FILE`.** The node reads the key's password from the credential
  file, so the password itself never sits in its environment (`[java] keystore_password_file`).
  Without it (the official release): leave that key unset: `radixd` hands the password itself to
  the node in its environment.
- **A validated cache of protocol updates and the external IP lookup off the start path.**
  Start-up after the first start much faster ([F1
  §4](phases/F1.md#4-measurements-before-and-after)). Without it (the official release): the node
  starts as slowly as before.
- **The WAL kept where the official build reads it.** Either build opens the other's database,
  pruned or not ([what was
  tested](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/return-to-the-official-node.md)).
- **History pruning, off unless the operator sets it and gives permission, with
  `history_pruning_status.json`.** Room on disk; `radix-cli storage status` shows its progress.
  Without it (the official release): the node keeps all its history.

Every change, the settings it brings and how to go back to the official node are in the fork's own
page, [What this fork changes](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/radixd-fork.md).

`radix-cli update apply` installs official releases, which replace the fork until it is rebuilt
on that release; `update check` says so.

## Why it is built this way

The [architecture decisions](adr/README.md) explain why `radixd` is built this way. There is one page
for each decision: what was chosen, which other options were rejected, and what the drawbacks are.

## What changes in later phases

- F4–F7 (Block A): history in Parquet, iroh endpoints, and clients that need no central URL. See the [roadmap](../ROADMAP.md).
- F8–F13 (Block B): the Java node is replaced, piece by piece, by Rust inside the same `radixd`
  process. The command line, the configuration and the data stay the same. F14 adds iroh/QUIC
  between Rust nodes.
