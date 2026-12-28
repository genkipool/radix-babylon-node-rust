# Documentation

[Español](README.es.md) · [Project README](../README.md)

## Pages

| Page | What it answers | For |
|---|---|---|
| [Architecture](ARCHITECTURE.md) | Which processes run, which ports listen, how a ledger transaction becomes an API answer, and what the Java node fork adds. | operators, reviewers, contributors |
| [What machine a node needs](guides/requirements.md) | CPU, memory, disk and network that the Java node and `radixd` use, measured, and which server to choose. | operators |
| [Install a node](guides/install.md) | How to put a node to work: from nothing, or from one `babylon-nodecli` runs. | operators |
| [Open the API to other machines](guides/open-the-api.md) | How to let wallets, dApps and web pages elsewhere use the node, with HTTPS. | operators |
| [Configuration reference](guides/configuration.md) | Every key of `radixd.toml`, what it does and its default; which keys have no effect yet. | operators |
| [Architecture decisions](adr/README.md) | Why each choice that shapes the code was taken, what was rejected, and what it costs. | reviewers, contributors |
| [Threat model](security/threat-model.md) | Every input radixd accepts, who controls it, and how it is limited and tested, phase by phase. | security reviewers, operators |
| [Security policy](../SECURITY.md) | How to report a vulnerability and what is in scope. | security reviewers |
| [Phase F0](phases/F0.md) · [Phase F1](phases/F1.md) · [Phase F2](phases/F2.md) · [Phase F3](phases/F3.md) | What each phase built, how it was tested, and its measurements before and after. | reviewers, operators |
| [Official issues](OFFICIAL-ISSUES.md) | Faults found in the official Gateway and node, and what radixd does instead. | everyone |
| [Roadmap](../ROADMAP.md) | The phases, what is done and what comes next. | everyone |
| [Change log](../CHANGELOG.md) | What changes when you update radixd, and what you have to do. | operators |
| [Contributing](../CONTRIBUTING.md) | How to check a change before proposing it. | contributors |

## Glossary

| Term | Meaning here |
|---|---|
| Gateway | The official Babylon Gateway: a separate service with its own database that answers wallets and dApps. radixd replaces it. |
| Gateway-compatible API | radixd's API that answers the Gateway's routes with the same JSON, from radixd's own index and, for previews, submissions and the content of transactions, from the node. |
| Java node | The official Babylon node (`babylon-node`), run by radixd as a child process during Block A. This project uses a fork of it with small additions, listed in [The Java node fork](ARCHITECTURE.md#the-java-node-fork). |
| Core API | The Java node's internal HTTP API. radixd reads the ledger through it. |
| N10a stream | The fork's Core API route `/core/stream/ledger-transactions`: the ledger as pages of transactions, receipts and ledger roots, read from the node's own tables. |
| index | radixd's RocksDB database of the rows the API needs, built from verified ledger pages. |
| node indexes | The Java node's own optional ledger indexes (`init --indexes=on\|off`): the execution and account indexes. Not radixd's index. |
| seed | Filling an empty index from the node's own database at its current version, instead of replaying the ledger from genesis. |
| state version | The ledger's position: it grows by one with each committed transaction. |
| receipt | What a committed transaction did: fees, balance changes, created and changed entities. Stored by the node in SBOR. |
| SBOR | Radix's binary encoding of ledger data. |
| proof (signed) | A ledger proof signed by the validators. radixd does not check them yet: it checks that each page rebuilds the ledger roots it states. |
| epoch, round | Consensus time units. An epoch holds many rounds; each round commits zero or more transactions. |
| Block A, Block B | Block A (phases F0–F7) removes the Gateway; Block B (F8–F14) replaces the Java node with Rust inside radixd (F8–F13) and adds iroh/QUIC between Rust nodes (F14). |
| phase (F*N*) | One step of the [roadmap](../ROADMAP.md), from F0 to F14. |
| loopback | `127.0.0.1`: reachable only from the same machine. |
| cursor | The index's own record of the last state version it holds, written in the same atomic write as the rows. No cursor means the index is not followed. |
| column family | A named table inside one RocksDB database; the node's database and the index each have several. |
| secondary instance | A read-only RocksDB opening of a database another process is writing, catching up from its write-ahead log; the seed reads the node's database this way. |
| audit log | `/var/lib/radixd/admin-audit.jsonl`: one line per admin action, written before the action runs. |
| MCP | Model Context Protocol: the way an AI agent calls tools. `radix-cli mcp` offers the node's reads and actions to an agent the operator starts. |
| iroh | A peer-to-peer connection library (QUIC, hole punching, relays) planned for access without certificates or open ports (F5, F14). |
| AppCDS | Java's application class-data sharing: a saved archive of loaded classes that makes the JVM start faster (`[java] class_data_archive`). |
| Kestrel | The web server of the official Gateway (ASP.NET Core); radixd copies its connection timers. |
| DNS rebinding | An attack where a web page's name is pointed at 127.0.0.1 so the browser treats a local service as the page's own origin. |
