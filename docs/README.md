# Documentation

[Español](README.es.md) · [Project README](../README.md)

## Pages

| Page | What it answers |
|---|---|
| [Architecture](ARCHITECTURE.md) | Which processes run, which ports listen, and how a ledger transaction becomes an API answer. |
| [Architecture decisions](adr/README.md) | Why each choice that shapes the code was taken, what was rejected, and what it costs. |
| [Threat model](security/threat-model.md) | Every input radixd accepts, who controls it, and how it is limited and tested, phase by phase. |
| [Working on this repository](../AGENTS.md) | Where code goes, the rules each QA gate checks, and how to change something (for people and AI agents). |
| [Branches](BRANCHES.md) | One branch per phase, how a phase is closed, and how a fix reaches a closed phase. |
| [CI budget](CI-BUDGET.md) | Which workflows run, when, and how long they take (measured). |
| [Phase F1](phases/F1.md) · [Phase F2](phases/F2.md) | What each closed phase built, how it was tested, and its measurements before and after. |
| [Roadmap](../ROADMAP.md) | The phases, what is done and what comes next. |

## Glossary

| Term | Meaning here |
|---|---|
| Gateway | The official Babylon Gateway: a separate service with its own database that answers wallets and dApps. radixd replaces it. |
| Gateway-compatible API | radixd's API that answers the Gateway's routes with the same JSON, from radixd's own index. |
| Java node | The official Babylon node (`babylon-node`), run by radixd as a child process during Block A. This project uses a fork of it with small, documented additions. |
| Core API | The Java node's internal HTTP API. radixd reads the ledger through it. |
| N10a stream | The fork's Core API route `/core/stream/ledger-transactions`: the ledger as pages of transactions, receipts and proofs, read from the node's own tables. |
| index | radixd's RocksDB database of the rows the API needs, built from verified ledger pages. |
| seed | Filling an empty index from the node's own database at its current version, instead of replaying the ledger from genesis. |
| state version | The ledger's position: it grows by one with each committed transaction. |
| receipt | What a committed transaction did: fees, balance changes, created and changed entities. Stored by the node in SBOR. |
| SBOR | Radix's binary encoding of ledger data. |
| proof (signed) | A ledger proof signed by the validators; radixd checks each page against them. |
| epoch, round | Consensus time units. An epoch holds many rounds; each round commits zero or more transactions. |
| Block A, Block B | Block A (phases F0–F7) removes the Gateway; Block B (F8–F13) replaces the Java node with Rust inside radixd. |
| phase (F*N*) | One step of the roadmap, developed on its own branch `fN` and closed with the tag `fN-closed`. |
| loopback | `127.0.0.1`: reachable only from the same machine. |
