# Roadmap

[Español](ROADMAP.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who wants to know what works today, what comes next and how to tell that it is finished.

Status as of 2026-12-27. The phases go in this order; there are no dates. Nothing here has been
released yet, and what is planned can change when it is measured.

## Where it goes

Today a wallet, a dApp or an explorer needs the Babylon Gateway: a separate service with a PostgreSQL
database, at an address that everybody depends on. This project puts what they need inside the
node, in two blocks:

- **Block A: no Gateway.** `radixd` runs the Babylon Java node (official, or this project's small
  fork) as a child process. It adds the index, a Gateway-compatible API, the history as files and
  access from peer to peer.
- **Block B: no Java.** The Java node is replaced piece by piece with Rust, inside the same binary.
  The commands, the configuration and the operator's data stay the same.

Both downloads, with Java and wholly in Rust, will stay available.

## What works today

- Install, update, watch and check a node with one program ([F1](docs/phases/F1.md)).
- An index of the ledger, checked against the hashes of the ledger itself
  ([F2](docs/phases/F2.md)).
- The 36 routes of the Gateway, reads and submission: an app changes only its URL
  ([F3](docs/phases/F3.md)).
- Opening that API to other machines, with a share of the work for each client
  ([guide](docs/guides/open-the-api.md)).
- An MCP server, for an AI agent to look after the node.

It is experimental and has not been audited: not for validators yet.

## The phases at a glance

| Phase | What it delivers | Status |
|---|---|---|
| F0 | Measurements to compare with | ✅ done |
| [F1](docs/phases/F1.md) | One program that runs the node | ✅ done |
| [F2](docs/phases/F2.md) | The index | ✅ done |
| [F3](docs/phases/F3.md) | Gateway-compatible API | 🔄 last tests |
| [F4](#f4-the-whole-history-as-files) | The whole history as files | 🔄 in progress |
| [F5](#f5-nodes-reached-without-open-ports) | Nodes reached without open ports | ⏳ not started |
| [F6](#f6-wallets-and-apps-without-a-central-address) | Wallets and apps without a central address | ⏳ not started |
| [F7](#f7-the-gateway-switched-off) | The Gateway, switched off | ⏳ not started |
| [F8](#f8-a-way-to-compare-both-nodes) | A way to compare both nodes | ⏳ not started |
| [F9](#f9-first-pieces-in-rust) | First pieces in Rust | ⏳ not started |
| [F10](#f10-ledger-sync-in-rust) | Ledger sync in Rust | ⏳ not started |
| [F11](#f11-network-in-rust) | Network in Rust | ⏳ not started |
| [F12](#f12-consensus-in-rust) | Consensus in Rust | ⏳ not started |
| [F13](#f13-a-node-without-java) | A node without Java | ⏳ not started |
| [F14](#f14-a-second-transport-between-nodes) | A second transport between nodes | ⏳ not started |

What F1 to F3 built, how it was tested and its limits are in their pages. What changes on updating
`radixd` is in the [change log](CHANGELOG.md).

## Block A: no Gateway

### F3: what is missing

A real wallet and a real dApp against `radixd` on mainnet. On Stokenet it is done. The rest is in
[its page](docs/phases/F3.md#6-still-to-do-in-f3).

### F4: the whole history as files

A node may delete old history to save disk. With this phase, that history is first kept in files that
anybody can check and query, wherever each operator chooses.

- **Export** of the ledger in segments with the validators' signatures. Two nodes write the same
  segment, byte for byte.
- **Parquet tables** of transactions, events, balances, metadata and validators, with indexes to
  search by account or resource.
- **The validators' signatures checked** before anything enters the index: today it is checked against
  the ledger's hashes alone.
- **Automatic upload** to a folder, a web server, S3, archive.org or Hugging Face.
- **Old answers from those files** when the node has already deleted them, such as the uptime of a
  validator.
- **A menu on the terminal**, on running `radix-cli` alone, a manual page, and more of the commands
  open to AI agents.
- **Public or private in one step**, without restarting the node.
- **Documentation of the API** for whoever builds an app.

**Finished when** the history of Stokenet and a part of mainnet's are published in this format, an API
answers from them, and the list of validators of a real web works against a node that keeps only
recent history.

### F5: nodes reached without open ports

The connections use [iroh](https://www.iroh.computer): encrypted, straight between two machines
even behind a home router, and through a relay when there is no other way.

- **Read a node from anywhere** without a certificate, a domain or an open port.
- **Find nodes automatically**, and move to another one when one fails.
- **History shared between nodes**, instead of downloaded from one server.
- **Relays run by the operators themselves**, also for the wallet to connect to dApps.
- **Dangerous actions approved in the operator's Radix Wallet**, also when an AI agent asks for them
  from another computer.
- **Two servers for one validator:** the second takes over by itself, and the two never sign at once.
- **Limits for the node's own Core API** when it is opened to the local network.
- **Waiting for new transactions** instead of asking again and again, if it proves better when
  measured.

**Finished when** a wallet and an app read from a node behind a router with nothing open, a wallet
signs for a dApp through an operator's relay alone, and both go on when that node is turned off.

### F6: wallets and apps without a central address

The work here is in the programs that people use: the wallets for Android and iOS, the browser
connector, the dApp toolkit, the sign-in check (ROLA), the Rust SDK and the `radix-community` web.
The aim is that each takes a list of nodes, finds others and changes to another by itself.

Most of these programs are not this project's: the changes will be offered to those who keep them. If
they are not taken, there will be separate versions, marked as not the official ones.

**Finished when** balances, NFTs, staking, history, sending and signing in work on Stokenet and
mainnet with the Gateway blocked, and go on when the node in use is turned off.

### F7: the Gateway switched off

- **The node answers the essentials itself**, so that the index becomes optional.
- **Validators spend less** on data that only an API needs.
- **A bounded disk**, with history deleted only after it has been exported.

**Finished when** everything of F6 runs for 30 days without one call to the Gateway, and a mainnet node
passes seven days within the memory and disk of [the goals](#goals-with-a-number).

## Block B: the node in Rust

The aim is less memory, and one program to look after instead of two. The protocol does not change.

A mistake in consensus can stop a node or split it from the network. So each piece is first compared
with the Java node, and a full node always goes before a validator. A full node only follows the
ledger and does not vote, so it may run on mainnet early; a validator votes on a private network
first, and only then on Stokenet.

### F8: a way to compare both nodes

A simulator that repeats the same failures every time, messages recorded from real Java nodes, and a
way for Rust to run beside Java without acting. **Finished when** the same scenarios run against both.

### F9: first pieces in Rust

The parts that do not touch the network, called from Java: the store of proposed blocks, the rules
that stop a validator from voting twice, the passing on of pending transactions, and the
configuration. **Finished when** each gives the same results as its Java version. If the rules for
voting ever fail a check, the node stops voting.

### F10: ledger sync in Rust

**Finished when** a node syncs Stokenet from nothing and from a snapshot, with its speed compared with Java's.

### F11: network in Rust

Connections between nodes, byte for byte like those of Java nodes, which will not notice the
difference. **Finished when** it matches the recorded messages, talks to real Java nodes and stands up to
malformed ones.

### F12: consensus in Rust

First it works out its votes without signing and they are compared for weeks with those of Java; then it
follows mainnet as a full node; then it votes on a private network with nodes of both kinds, and on Stokenet.
**Finished when** the state is the same at every version. Voting on mainnet is not planned.

### F13: a node without Java

**Finished when** no work has gone to Java for 30 days, and a full node with its index passes seven days
within 4 GB of memory, on Stokenet and on mainnet.

### F14: a second transport between nodes

Rust nodes will also be able to talk to each other over iroh. Today's TCP connection always stays.

## Goals with a number

| Goal | Today |
|---|---|
| **Memory:** a whole node within 4 GB; with Java, twice that at most | Not met: the Java node alone goes over 4 GB while clients read many transactions ([figures](docs/guides/requirements.md#memory)). |
| **Disk:** a node of 70 GB, or 140 GB at most | Met by a mainnet node pruned to 30 days; not met with the whole history ([figures](docs/guides/requirements.md#disk)). |
| **Same answers** as the Gateway | 5,050 of 5,073 requests recorded on mainnet; the other 23 are [explained one by one](docs/phases/F3.md#5-differences-from-the-gateway). |
| **Abuse** by some clients does not leave out the rest | Met in seven hours of attacks on mainnet ([figures](docs/phases/F3.md#4-measurements-before-and-after)). |
| **No Gateway** in any wallet or app | F6 and F7. |
| **No Java** | F13. |

## Take part

What helps most now is trying `radixd` on a Stokenet full node and saying what fails:
[install](docs/guides/install.md) · [contribute](CONTRIBUTING.md) · [security](SECURITY.md).
